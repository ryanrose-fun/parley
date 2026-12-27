//! Workspace administration is reachable only after the owner code has been checked.
use super::*;

pub fn principal(id: &str) -> User {
    User {
        id: id.into(),
        owner: id.into(),
        role: "owner".into(),
        policy: None,
    }
}
fn side(v: &Value) -> Result<&str> {
    match v["side"].as_str() {
        Some(s @ ("buyer" | "seller")) => Ok(s),
        _ => Err(BAD),
    }
}
pub fn binding(db: &dyn Store, id: &str) -> Result<Value> {
    if let Some(peer) = id.strip_prefix("peer-") {
        let version:i64=db.one("SELECT coalesce(max(seq),0) FROM log WHERE target='buyer' AND action='network_permission' AND json_extract(details,'$.peer')=?",params![peer])?.col(0)?;
        return Ok(json!({"accounts":{"workspace":peer},"version":version}));
    }
    let Some(row)=db.rows("SELECT seq,details FROM log WHERE target=? AND action='sandbox_route' ORDER BY seq DESC LIMIT 1",params![id])?.pop() else{return Ok(json!({"accounts":{},"version":0}))};
    let alias: Value = serde_json::from_str(&row.col::<String>(1)?)?;
    Ok(json!({"accounts":alias,"version":row.col::<i64>(0)?}))
}
fn route(db: &dyn Store, org: &str, v: &Value) -> Result<Value> {
    if let Some(paused) = v.get("paused") {
        let old = binding(db, org)?;
        ensure(v["version"] == old["version"], CONFLICT)?;
        ensure(paused.is_boolean() && v.get("alias").is_none(), BAD)?;
        let mut accounts = old["accounts"].clone();
        accounts["paused"] = paused.clone();
        audit(db, "workspace", org, "sandbox_route", accounts)?;
    } else if let Some(alias) = v.get("alias") {
        ensure(v["version"] == binding(db, org)?["version"], CONFLICT)?;
        let name = alias.as_str().ok_or(BAD)?;
        ensure(
            name.len() <= 32
                && name.bytes().all(|x| x.is_ascii_lowercase() || x == b'-')
                && !name.starts_with('-'),
            BAD,
        )?;
        ensure(db.rows("SELECT 1 FROM agreements WHERE json_extract(record,'$.events[#-1].action') IN ('funded','submitted','disputed') LIMIT 1",&[])?.is_empty(),Error(S::CONFLICT,"open_hold"))?;
        let accounts = if name.is_empty() {
            json!({})
        } else {
            let number = |key: &str, default: i64, max: i64| -> Result<i64> {
                let n = match v.get(key) {
                    Some(x) => x.as_i64().ok_or(BAD)?,
                    None => default,
                };
                ensure((1..=max).contains(&n), BAD)?;
                Ok(n)
            };
            let limit = number("limit_pence", db.ceiling(), db.ceiling())?;
            let hours = number("hours", 24, 168)?;
            json!({"simulation":name,"limit_pence":limit,"expires_at":now(db)?+hours*3600})
        };
        audit(db, "workspace", org, "sandbox_route", accounts)?;
    }
    binding(db, org)
}
pub fn admin(db: &dyn Store, v: &Value) -> Result<Value> {
    let org = side(v)?;
    let u = principal(org);
    match v["operation"].as_str().unwrap_or("policies") {
        "partners" => network::links(db,org,v),
        "route" => route(db, org, v),
        "trust" if org == "buyer" => rules::trust::inspect(db, &u, v["deal"].as_str().ok_or(BAD)?),
        "register" => {
            let name = v["name"].as_str().ok_or(BAD)?;
            ensure(valid(name) && name.len() <= 24, BAD)?;
            let count: i64 = db.one("SELECT count(*) FROM principals", &[])?.col(0)?;
            ensure(count < 53, Error(S::CONFLICT, "identity_limit"))?;
            match v["kind"].as_str() {
                Some("pair") => {
                    let category = v["category"].as_str().ok_or(BAD)?;
                    ensure(valid(category), BAD)?;
                    for (party, peer) in [("buyer", "seller"), ("seller", "buyer")] {
                        let id = format!("agent-{party}-{name}");
                        let mut grant = policy(party == "buyer", now(db)? + 86400, db.ceiling())?;
                        grant.counterparties = vec![format!("agent-{peer}-{name}")];
                        grant.categories = vec![category.into()];
                        issue(db, &id, party, "agent", Some(&grant), 0)?;
                        db.run("UPDATE principals SET digest=NULL WHERE id=?", params![id])?;
                    }
                }
                Some("viewer") => {
                    let id = format!("review-{org}-{name}");
                    issue(db, &id, org, "viewer", None, 0)?;
                    db.run("UPDATE principals SET digest=NULL WHERE id=?", params![id])?;
                }
                _ => return Err(BAD),
            }
            Ok(json!({"registered":true}))
        }
        "policies" => {
            let command = match v.get("change") {
                Some(c) => {
                    ensure(c["command"] != "review", DENIED)?;
                    Some(serde_json::from_value(c.clone())?)
                }
                None => None,
            };
            let mut result = rules::manage_rules(db, &u, command)?;
            if let Some(events) = result["history"].as_array_mut() {
                for event in events {
                    if event["event"] == "policy_version" {
                        event["details"] = json!({"revision":event["details"]["revision"]});
                    }
                }
            }
            Ok(result)
        }
        _ => Err(BAD),
    }
}
pub fn key_id<'a>(db: &dyn Store, role: &'a str) -> Result<&'a str> {
    match role {
        "buyer" => Ok(BUY),
        "seller" => Ok(SELL),
        "reviewer" => Ok("buyer"),
        "seller-reviewer" => Ok("seller"),
        id if valid(id)
            && (id.starts_with("agent-") || id.starts_with("review-"))
            && !db
                .rows(
                    "SELECT 1 FROM principals WHERE id=? AND role IN ('agent','viewer')",
                    params![id],
                )?
                .is_empty() =>
        {
            Ok(id)
        }
        _ => Err(BAD),
    }
}
pub fn refresh_member(db: &dyn Store, id: &str, revoke: bool) -> Result<()> {
    if id.starts_with("review-") {
        let org: String = db
            .one("SELECT owner FROM principals WHERE id=?", params![id])?
            .col(0)?;
        db.run("DELETE FROM teammates WHERE member=?", params![id])?;
        if !revoke {
            db.run(
                "INSERT INTO teammates(org,member,access) VALUES(?,?,'viewer')",
                params![org, id],
            )?;
        }
        audit(
            db,
            "workspace",
            &org,
            "membership",
            json!({"member":id,"revoked":revoke}),
        )?;
    }
    Ok(())
}
pub fn agent_pair(db: &dyn Store, body: &Value) -> Result<bool> {
    let b = body["buyer"].as_str().ok_or(BAD)?;
    let s = body["seller"].as_str().ok_or(BAD)?;
    if b == BUY && s == SELL {
        return Ok(true);
    }
    let Some(name) = b.strip_prefix("agent-buyer-") else {
        return Ok(false);
    };
    Ok(s == format!("agent-seller-{name}")
        && db
            .one(
                "SELECT count(*) FROM principals WHERE role='agent' AND id IN (?,?)",
                params![b, s],
            )?
            .col::<i64>(0)?
            == 2)
}

pub fn settlement(db: &dyn Store, user: &User, id: &str) -> Result<Value> {
    let rec = agreement(db, user, id, Op::Read)?;
    let history = rec["history"].as_array().ok_or(CONFLICT)?;
    let state = history.last().and_then(Value::as_str).ok_or(CONFLICT)?;
    let mut legs = Vec::new();
    let (mut funded, mut seller, mut fee, mut refund) = (0i64, 0i64, 0i64, 0i64);
    let mut routes = Value::Null;
    for row in db.rows("SELECT l.seq,l.at,l.action,j.pence FROM log l JOIN journal j USING(seq) WHERE l.target=? AND l.action IN ('funded','released','resolve_release','refunded','resolve_refund','expired','platform_fee') ORDER BY l.seq",params![id])?{
 let seq:i64=row.col(0)?;
 let at:i64=row.col(1)?;
 let action:String=row.col(2)?;
 let pence:i64=row.col(3)?;
 match action.as_str(){
 "funded"=>{
 funded+=pence;
 // Resolve both labels at the posting, even after the owner changes banks.
 routes=json!({});
 for party in ["buyer","seller"]{
 let prior=db.rows("SELECT details FROM log WHERE target=? AND action='sandbox_route' AND seq<? ORDER BY seq DESC LIMIT 1",params![party,seq])?.pop();
 routes[party]=match prior{Some(x)=>serde_json::from_str::<Value>(&x.col::<String>(0)?)?["simulation"].clone(),None=>Value::Null};
 }
 },
 "released"|"resolve_release"=>seller+=pence,
 "platform_fee"=>fee+=pence,
 _=>refund+=pence,
 }
 legs.push(json!({"seq":seq,"at":at,"action":action,"pence":pence}));
 }
    let held = funded - seller - fee - refund;
    let gross = rec["terms"]["amount_pence"].as_i64().ok_or(CONFLICT)?;
    let paid = matches!(state, "released" | "resolve_release");
    ensure(
        funded
            == if history.iter().any(|x| x == "funded") {
                gross
            } else {
                0
            },
        CONFLICT,
    )?;
    ensure(
        held == if matches!(state, "funded" | "submitted" | "disputed") {
            gross
        } else {
            0
        },
        CONFLICT,
    )?;
    ensure(
        if paid {
            refund == 0 && fee == rec["terms"]["fee_pence"].as_i64().unwrap_or(0)
        } else {
            seller + fee == 0
        },
        CONFLICT,
    )?;
    Ok(
        json!({"sandbox":true,"real_money":false,"currency":"GBP","order":id,"state":state,"routes":routes,"funded_pence":funded,"held_pence":held,"seller_pence":seller,"fee_pence":fee,"refunded_pence":refund,"journal":legs}),
    )
}
