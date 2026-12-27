use parley::{Result, rails::*};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
fn db() -> Result<Connection> {
    let c = Connection::open_in_memory()?;
    c.execute_batch(include_str!("../src/schema.sql"))?;
    c.execute_batch(include_str!("../src/ledger.sql"))?;
    install(&c)?;
    for n in ["alice", "bob", "bot"] {
        let agent = n == "bot";
        c.execute(
            "INSERT INTO principals VALUES(?,?,?,?,json_object('expires_at',unixepoch()+3600),0)",
            params![
                n,
                if agent { "alice" } else { n },
                if agent { "agent" } else { "owner" },
                Sha256::digest(n).as_slice()
            ],
        )?;
    }
    for name in ["local-a", "local-b"] {
        link(&c, "alice", name, "test-bankA-alice", 600)?;
        link(&c, "bob", name, "test-bankB-bob", 600)?;
    }
    Ok(c)
}
fn journal(c: &Connection, d: &str, actor: &str, end: &str) -> Result<i64> {
    c.execute("INSERT INTO agreements VALUES(?,json_object('terms',json_object('amount_pence',500),'buyer_owner','alice','seller_owner','bob'))",[d])?;
    if actor == "bot" {
        c.execute(
            "INSERT INTO spend VALUES(?,?,unixepoch(),500)",
            params![d, actor],
        )?;
    }
    for action in ["funded", end] {
        c.execute(
            "INSERT INTO log(at,actor,target,action,details) VALUES(unixepoch(),?,?,?,'{}')",
            params![actor, d, action],
        )?;
    }
    Ok(c.last_insert_rowid() - 1)
}
fn options() -> Vec<OptionRail> {
    [("local-a", 10), ("local-b", 1)]
        .into_iter()
        .map(|(n, f)| OptionRail {
            provider: Box::new(Local(n)),
            price: Price {
                fixed_pence: f,
                bps: 0,
                limit_pence: 1000,
                latency_ms: 5,
                available: true,
            },
        })
        .collect()
}
#[test]
fn cross_bank_and_replay() -> Result<()> {
    let mut c = db()?;
    let mut providers = options();
    let id = journal(&c, "sale", "alice", "released")?;
    assert!(dispatch(&mut c, &providers, id + 1).is_err());
    for _ in 0..2 {
        assert_eq!(dispatch(&mut c, &providers, id)?, "delivered");
    }
    providers[1].price.available = false;
    revoke(&c, "alice", "local-b")?;
    dispatch(&mut c, &providers, id + 1)?;
    assert_eq!(c.query_row("SELECT count(*) FROM bank_moves WHERE (source='test-bankA-alice' AND destination='pool-local-b') OR (source='pool-local-b' AND destination='test-bankB-bob')",[],|r|r.get::<_,i64>(0))?,2);
    assert!(
        c.execute(
            "INSERT INTO griffin_mirror(seq,plan,state) VALUES(?,'{}','creating')",
            [id]
        )
        .is_err()
    );
    let id = journal(&c, "refund", "alice", "resolve_refund")?;
    dispatch(&mut c, &providers, id)?;
    dispatch(&mut c, &providers, id + 1)?;
    assert_eq!(
        c.query_row(
            "SELECT destination FROM bank_moves WHERE seq=? AND source='pool-local-a'",
            [id + 1],
            |r| r.get::<_, String>(0)
        )?,
        "test-bankA-alice"
    );
    Ok(())
}
#[test]
fn consent_and_budget() -> Result<()> {
    let mut c = db()?;
    let p = options();
    assert!(link(&c, "bot", "local-a", "test-attack", 300).is_err());
    let id = journal(&c, "order", "bot", "released")?;
    assert!(dispatch(&mut c, &p, id).is_err());
    permit(&c, "alice", "local-a", "bot", 499, 500, 90)?;
    assert!(dispatch(&mut c, &p, id).is_err());
    permit(&c, "alice", "local-a", "bot", 500, 500, 90)?;
    dispatch(&mut c, &p, id)?;
    dispatch(&mut c, &p, id)?;
    let second = journal(&c, "second", "bot", "released")?;
    assert!(dispatch(&mut c, &p, second).is_err());
    permit(&c, "alice", "local-a", "bot", 500, 500, 90)?;
    revoke(&c, "alice", "local-a")?;
    assert!(dispatch(&mut c, &p, second).is_err());
    c.execute("UPDATE bank_links SET expires=0", [])?;
    let id = journal(&c, "expired", "alice", "released")?;
    assert!(dispatch(&mut c, &p, id).is_err());
    Ok(())
}
struct Timeout;
impl Provider for Timeout {
    fn name(&self) -> &str {
        "local-b"
    }
    fn scope(&self) -> String {
        "local-b".into()
    }
    fn supports(&self, _: &Route) -> bool {
        true
    }
    fn advance(&self, c: &Connection, j: &Job<'_>) -> Result<Outcome> {
        let result = Local("local-b").advance(c, j)?;
        if j.fresh {
            return Err("uncertain".into());
        }
        Ok(result)
    }
}
#[test]
fn recover_pinned_payment() -> Result<()> {
    let mut c = db()?;
    let mut p = options();
    p[1].provider = Box::new(Timeout);
    let id = journal(&c, "deal", "alice", "released")?;
    assert!(dispatch(&mut c, &p, id).is_err());
    assert!(dispatch(&mut c, &p[..1], id).is_err());
    assert!(dispatch(&mut c, &p, id + 1).is_err());
    p[0].price.fixed_pence = 0;
    assert_eq!(dispatch(&mut c, &p, id)?, "delivered");
    assert_eq!(
        c.query_row("SELECT count(*) FROM bank_moves", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn prices_limits_and_availability() -> Result<()> {
    let mut c = db()?;
    let mut p = options();
    let mut route = |deal: &str, rails: &[OptionRail]| -> Result<(String, i64)> {
        let seq = journal(&c, deal, "alice", "released")?;
        dispatch(&mut c, rails, seq)?;
        Ok(c.query_row(
            "SELECT rail,fee FROM bank_routes WHERE deal=?",
            [deal],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    };
    p[0].price.fixed_pence = 0;
    p[0].price.bps = 21;
    assert_eq!(route("round", &p)?, ("local-b".into(), 1));
    p[0].price.bps = 20;
    p[0].price.latency_ms = 1;
    assert_eq!(route("tie", &p)?, ("local-a".into(), 1));
    p[0].price.available = false;
    assert_eq!(route("outage", &p)?, ("local-b".into(), 1));
    p[1].price.limit_pence = 499;
    assert!(route("none", &p).is_err());
    Ok(())
}

#[test]
fn revoked_agent_and_legacy_guard() -> Result<()> {
    let mut c = db()?;
    let p = options();
    permit(&c, "alice", "local-a", "bot", 500, 500, 90)?;
    let id = journal(&c, "agent", "bot", "released")?;
    c.execute("UPDATE principals SET digest=NULL WHERE id='bot'", [])?;
    assert!(dispatch(&mut c, &p, id).is_err());
    let id = journal(&c, "legacy", "alice", "released")?;
    c.execute(
        "INSERT INTO griffin_mirror(seq,plan,state) VALUES(?,'{}','creating')",
        [id],
    )?;
    assert!(dispatch(&mut c, &p, id).is_err());
    Ok(())
}
#[test]
fn queue_recovery_and_health() -> Result<()> {
    use parley::{dashboard, ops};
    let mut c = db()?;
    let mut p = options();
    let id = journal(&c, "queued", "alice", "released")?;
    ops::enqueue(&mut c, &[id + 1, id, id])?;
    c.execute(
        "UPDATE settlement SET state='running',lease='gone',due=unixepoch()-1 WHERE seq=?",
        [id],
    )?;
    p[1].price.available = false;
    assert_eq!(ops::monitor(&c, &p)?, 1);
    p[1].price.available = true;
    assert!(ops::work(&mut c, &p)?.is_some());
    assert_eq!(
        c.query_row("SELECT rail FROM bank_routes", [], |r| r
            .get::<_, String>(0))?,
        "local-a"
    );
    assert_eq!(dashboard::snapshot(&c)?["held"], 500);
    assert_eq!(ops::monitor(&c, &p)?, 2);
    ops::work(&mut c, &p)?;
    let snapshot = dashboard::snapshot(&c)?;
    assert_eq!(snapshot["held"], 0);
    assert_eq!(snapshot["paid"], 500);
    assert_eq!(snapshot["done"], 2);
    assert!(ops::work(&mut c, &p)?.is_none());
    Ok(())
}

struct Staged;
impl Provider for Staged {
    fn name(&self) -> &str {
        "local-b"
    }
    fn scope(&self) -> String {
        "local-b".into()
    }
    fn supports(&self, _: &Route) -> bool {
        true
    }
    fn advance(&self, c: &Connection, j: &Job<'_>) -> Result<Outcome> {
        let state: String =
            c.query_row("SELECT state FROM bank_jobs WHERE seq=?", [j.seq], |r| {
                r.get(0)
            })?;
        let role = std::thread::current().name().unwrap_or("").to_owned();
        let id = j.reference.clone();
        let (expected, outcome) = match state.as_str() {
            "claimed" => ("create-", Outcome::Created(id)),
            "created" => ("submit-", Outcome::Pending(id)),
            "pending" => ("confirm-", Outcome::Delivered(id)),
            _ => return Err("unknown phase".into()),
        };
        parley::check(role.starts_with(expected), "wrong pool")?;
        Ok(outcome)
    }
}

#[test]
#[ignore = "explicit offline load checks only"]
fn confirmation_preempts_new_orders() -> Result<()> {
    use parley::{dashboard, ops};
    let path = std::env::temp_dir().join(format!("stage-{}.db", getrandom::u64().unwrap()));
    let mut c = db()?;
    let mut ids = vec![];
    for i in 0..20 {
        ids.push(journal(&c, &format!("sale{i}"), "alice", "released")?)
    }
    ops::enqueue(&mut c, &ids)?;
    c.execute("VACUUM INTO ?", [path.to_str().unwrap()])?;
    let mut rails = options();
    rails[1].provider = Box::new(Staged);
    ops::drain(path.to_str().unwrap(), &rails, 4, 10, false)?;
    let db = Connection::open(&path)?;
    let first: i64 = db.query_row("SELECT min(id) FROM metrics WHERE result='done'", [], |r| {
        r.get(0)
    })?;
    let last: i64 = db.query_row(
        "SELECT max(id) FROM metrics WHERE result='ready'",
        [],
        |r| r.get(0),
    )?;
    assert!(first < last);
    let snap = dashboard::snapshot(&db)?;
    assert_eq!(snap["done"], 20);
    assert_eq!(snap["eta_seconds"], 0);
    assert_eq!(snap["pending"]["funding"], 0);
    drop(db);
    std::fs::remove_file(path)?;
    Ok(())
}
#[test]
fn stage_money_and_eta() -> Result<()> {
    use parley::{dashboard, ops};
    let mut c = db()?;
    for i in 0..6 {
        let d = format!("a{i}");
        let seq = journal(&c, &d, "alice", "released")?;
        ops::enqueue(&mut c, &[seq])?;
        if i == 0 {
            continue;
        }
        let state = if i == 1 {
            "created"
        } else if i == 2 {
            "pending"
        } else {
            "delivered"
        };
        c.execute(
            "INSERT INTO bank_jobs(seq,deal,ref,state) VALUES(?,?,?,?)",
            params![seq, d, d, state],
        )?;
        if i >= 3 {
            c.execute("UPDATE settlement SET state='done' WHERE seq=?", [seq])?;
            c.execute(
                "INSERT INTO metrics(seq,ms,result,at) VALUES(?,100,'done',unixepoch()-?)",
                params![seq, 5 - i],
            )?;
        }
    }
    let snap = dashboard::snapshot(&c)?;
    assert_eq!(snap["stages"], serde_json::json!([1, 1, 1, 3, 0]));
    assert_eq!(snap["pending"]["funding"], 500);
    assert_eq!(snap["funded"], 1500);
    assert!(snap["eta_seconds"].as_i64().unwrap() >= 3);
    c.execute("UPDATE metrics SET at=at-80", [])?;
    assert!(dashboard::snapshot(&c)?["eta_seconds"].is_null());
    Ok(())
}
