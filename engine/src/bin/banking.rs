//! Explicit operator tool, independent of the HTTP service.
use parley::{Result, check, ops, rails::*, truelayer};
use serde::Deserialize;
use std::{collections::BTreeMap, env};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    sandbox: bool,
    providers: BTreeMap<String, Price>,
}
fn providers(file: &str) -> Result<Vec<OptionRail>> {
    let cfg: Settings = serde_json::from_slice(&std::fs::read(file)?)?;
    check(
        cfg.sandbox && !cfg.providers.is_empty(),
        "sandbox settings required",
    )?;
    let mut rails = Vec::new();
    let mut simulation = false;
    let mut remote = false;
    for (name, price) in cfg.providers {
        let provider: Box<dyn Provider> = match name.as_str() {
            "local-a" => Box::new(Local("local-a")),
            "local-b" => Box::new(Local("local-b")),
            "truelayer-offline" => Box::new(truelayer::Offline),
            "truelayer" if cfg!(feature = "truelayer-network") => {
                Box::new(truelayer::Sandbox::new()?)
            }
            _ => return Err("unknown sandbox provider".into()),
        };
        if name.starts_with("local-") || name == "truelayer-offline" {
            simulation = true
        } else {
            remote = true
        }
        rails.push(OptionRail { provider, price });
    }
    check(
        !(simulation && remote),
        "never substitute simulation for a remote sandbox",
    )?;
    Ok(rails)
}
const USAGE: &str = "banking link RAIL ACCOUNT TTL | revoke RAIL | permit RAIL AGENT CAP TOTAL TTL | approve-offline SEQ | step SETTINGS SEQ | batch SETTINGS WORKERS SEQ... | status | enqueue SEQ... | resume SEQ | drain/worker SETTINGS WORKERS STEPS_PER_SEC | health SETTINGS | dashboard PORT | snapshot";
fn main() -> Result<()> {
    let file = env::var("PARLEY_DB")?;
    let mut db = parley::open(&file)?;

    let token = env::var("PARLEY_TOKEN")?;
    let args = env::args().skip(1).collect::<Vec<_>>();
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let role = match args.first() {
        Some(&"link") | Some(&"permit") | Some(&"revoke") | Some(&"approve-offline") => "owner",
        _ => "operator",
    };
    auth(&db, &token, role)?;
    install(&db)?;
    match args.as_slice() {
        ["approve-offline", id] => approve_offline(&db, &token, id.parse()?)?,
        ["link", name, account, life] => link(&db, &token, name, account, life.parse()?)?,
        ["revoke", name] => revoke(&db, &token, name)?,
        ["permit", name, agent, cap, total, ttl] => permit(
            &db,
            &token,
            name,
            agent,
            cap.parse()?,
            total.parse()?,
            ttl.parse()?,
        )?,
        ["dashboard", port] => parley::dashboard::listen(file, port.parse()?)?,
        ["snapshot"] => println!("{}", parley::dashboard::snapshot(&db)?),
        ["health", settings] => {
            let rails = providers(settings)?;
            let n = ops::monitor(&db, &rails)?;
            println!("{n} of {} available", rails.len());
            check(n == rails.len(), "provider unavailable")?;
        }
        ["enqueue", ids @ ..] => ops::enqueue(
            &mut db,
            &ids.iter()
                .map(|s| s.parse())
                .collect::<std::result::Result<Vec<i64>, _>>()?,
        )?,
        ["resume", id] => ops::resume(&db, id.parse()?)?,
        [cmd @ ("worker" | "drain"), settings, count, rate] => ops::drain(
            &file,
            &providers(settings)?,
            count.parse()?,
            rate.parse()?,
            *cmd == "worker",
        )?,
        ["status"] => {
            let mut query=db.prepare("SELECT j.seq,j.deal,r.rail,r.fee,j.state,l.action FROM bank_jobs j JOIN bank_routes r USING(deal) JOIN log l USING(seq) ORDER BY j.seq")?;
            let mut rows = query.query([])?;
            while let Some(r) = rows.next()? {
                println!(
                    "{} {} {} {} {} quote={}p/deal",
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(3)?
                );
            }
        }
        ["batch", settings, count, ids @ ..] => {
            let rails = providers(settings)?;
            check(
                !rails.iter().any(|r| r.provider.interactive()),
                "interactive consent requires step",
            )?;
            let ids = ids
                .iter()
                .map(|s| s.parse())
                .collect::<std::result::Result<Vec<i64>, _>>()?;
            let mut phase = None;
            for id in &ids {
                let funding:bool=db.query_row("SELECT l.action='funded' FROM log l JOIN journal USING(seq) WHERE seq=? AND action!='created'",[id],|r|r.get(0))?;
                check(
                    *phase.get_or_insert(funding) == funding,
                    "split funding and settlement batches",
                )?;
            }
            parley::batch(&ids, count.parse()?, |seq| {
                let mut conn = parley::open(&file)?;
                for _ in 0..40 {
                    let state = dispatch(&mut conn, &rails, seq)?;
                    println!("Journal {seq} - {state}");
                    match state.as_str() {
                        "created" => continue,
                        "pending" => std::thread::sleep(std::time::Duration::from_secs(2)),
                        "delivered" => return Ok(()),
                        _ => return Err("transfer did not deliver".into()),
                    }
                }
                Err("delivery timeout".into())
            })?;
        }
        ["step", settings, id] => {
            println!("{}", dispatch(&mut db, &providers(settings)?, id.parse()?)?);
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
