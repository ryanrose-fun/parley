//! Approval requests and votes share the escrow transaction and append-only log.
use super::*;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoteInput {
    pub seq: i64,
    pub revision: i64,
    pub choice: String,
    #[serde(default)]
    pub note: String,
}

pub(super) fn viewer(db: &dyn Store, org: &str, id: &str) -> Result<bool> {
    Ok(org != id
        && !db
            .rows(
                "SELECT member FROM teammates WHERE org=? AND member=? AND access='viewer'",
                params![org, id],
            )?
            .is_empty())
}

pub(super) fn membership(db: &dyn Store, org: &str) -> Result<i64> {
    db.one(
        "SELECT coalesce(max(seq),0) FROM log WHERE action='membership' AND target=?",
        params![org],
    )?
    .col(0)
}

pub(super) fn independent(db: &dyn Store, org: &str, peer: &str, id: &str) -> Result<bool> {
    Ok(peer != id
        && viewer(db, org, id)?
        && db
            .rows(
                "SELECT member FROM teammates WHERE org=? AND member=?",
                params![peer, id],
            )?
            .is_empty())
}

fn eligible(v: &Value, actor: &str) -> bool {
    v["required"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|id| id == actor))
}

fn open(at: i64, created: i64, v: &Value) -> bool {
    created <= at && at - created < ttl(v)
}
fn ttl(v: &Value) -> i64 {
    v["ttl"].as_i64().unwrap_or(900)
}

fn existing(db: &dyn Store, org: &str, v: &Value, at: i64) -> Result<Option<i64>> {
    for row in db.rows("SELECT seq,details FROM log WHERE target=? AND actor=? AND action='policy_decision' AND at>? ORDER BY seq DESC",params![org,v["agent"].as_str().ok_or(BAD)?,at-ttl(v)])?{
 if serde_json::from_str::<Value>(&row.col::<String>(1)?)? == *v {return Ok(Some(row.col(0)?))}
 }
    Ok(None)
}

fn votes(db: &dyn Store, org: &str, seq: i64) -> Result<Vec<Value>> {
    let mut result = vec![];
    for row in db.rows("SELECT actor,at,details FROM log WHERE target=? AND action='approval_vote' AND seq>? ORDER BY seq",params![org,seq])?{
 let mut vote:Value=serde_json::from_str(&row.col::<String>(2)?)?;
 if vote["request"]==seq{
 vote["actor"]=json!(row.col::<String>(0)?);
 vote["at"]=json!(row.col::<i64>(1)?);
 result.push(vote);
 }
 }
    Ok(result)
}

fn status(v: &Value, log: &[Value]) -> &'static str {
    if log.iter().any(|x| x["choice"] == "withdraw") {
        return "withdrawn";
    }
    if log.iter().any(|x| x["choice"] == "decline") {
        return "declined";
    }
    let signed: BTreeSet<_> = log
        .iter()
        .filter(|x| x["choice"] == "approve")
        .filter_map(|x| x["actor"].as_str())
        .collect();
    if v["required"].as_array().is_some_and(|ids| {
        !ids.is_empty()
            && ids
                .iter()
                .all(|id| id.as_str().is_some_and(|s| signed.contains(s)))
    }) {
        "approved"
    } else {
        "pending"
    }
}

pub(super) fn resolve(db: &dyn Store, org: &str, mut v: Value) -> Result<Value> {
    if v["decision"] != "approval" {
        return Ok(v);
    }
    if let Some(seq) = existing(db, org, &v, now(db)?)? {
        let log = votes(db, org, seq)?;
        match status(&v, &log) {
            "approved" => {
                v["decision"] = json!("allow");
                v["reason"] = json!("owner_approved");
            }
            "pending" => return Ok(v),
            other => {
                v["decision"] = json!("deny");
                v["reason"] = json!(other);
            }
        }
        v["request"] = json!(seq);
    }
    Ok(v)
}

pub(super) fn log_decision(db: &dyn Store, u: &User, v: &Value) -> Result<()> {
    if v["decision"] == "approval"
        && let Some(seq) = existing(db, &u.owner, v, now(db)?)?
    {
        return audit(
            db,
            &u.id,
            &u.owner,
            "approval_retry",
            json!({"request":seq}),
        );
    }
    audit(db, &u.id, &u.owner, "policy_decision", v.clone())
}

fn current(db: &dyn Store, u: &User, b: &Book, v: &Value) -> Result<bool> {
    if v["revision"] != b.revision {
        return Ok(false);
    }
    let agent = match agent_user(db, &u.id, v["agent"].as_str().ok_or(BAD)?) {
        Ok(a) => a,
        Err(e) if e.0 == S::FORBIDDEN => return Ok(false),
        Err(e) => return Err(e),
    };
    let rec = record(db, u, v["deal"].as_str().ok_or(BAD)?)?;
    #[cfg(target_arch = "wasm32")]
    let agent = {
        let mut agent = agent;
        if rec.id.starts_with("net-") && rec.seller_owner.starts_with("peer-") && agent.id == rec.terms.buyer {
            agent.policy.as_mut().ok_or(DENIED)?.counterparties = vec![rec.seller_owner.clone()];
        }
        agent
    };
    Ok(raw_decision(db, &agent, &rec, v["action"].as_str().ok_or(BAD)?, b)? == *v)
}

pub fn handle(db: &dyn Store, u: &User, actor: &str, input: Option<VoteInput>) -> Result<Value> {
    ensure(u.role == "owner", DENIED)?;
    let b = book(db, &u.id)?;
    let at = now(db)?;
    if let Some(i) = input {
        ensure(
            matches!(i.choice.as_str(), "approve" | "decline" | "withdraw")
                && i.note.len() <= 300
                && !i.note.chars().any(char::is_control),
            BAD,
        )?;
        let row = db
            .rows(
                "SELECT at,details FROM log WHERE seq=? AND target=? AND action='policy_decision'",
                params![i.seq, u.id],
            )?
            .pop()
            .ok_or(MISSING)?;
        let v: Value = serde_json::from_str(&row.col::<String>(1)?)?;
        ensure(v["decision"] == "approval" && eligible(&v, actor), DENIED)?;
        ensure(
            i.revision == b.revision && open(at, row.col::<i64>(0)?, &v) && current(db, u, &b, &v)?,
            CONFLICT,
        )?;
        let mut log = votes(db, &u.id, i.seq)?;
        let state = status(&v, &log);
        let signed = log.iter().any(|vote| vote["actor"] == actor);
        ensure(
            if i.choice == "withdraw" {
                signed && matches!(state, "approved" | "pending")
            } else {
                !signed && state == "pending"
            },
            CONFLICT,
        )?;
        let mut vote = json!({"request":i.seq,"choice":i.choice,"note":i.note.trim(),"deal":v["deal"],"action":v["action"],"amount":v["amount"]});
        audit(db, actor, &u.id, "approval_vote", vote.clone())?;
        vote["actor"] = json!(actor);
        log.push(vote);
        let state = status(&v, &log);
        if actor == u.id {
            audit(
                db,
                actor,
                &u.id,
                "policy_review_log",
                json!({"request":i.seq,"approve":i.choice=="approve","choice":i.choice,"status":state}),
            )?;
        }
        return Ok(json!({"approved":state=="approved","status":state,"request":i.seq}));
    }
    let mut items = vec![];
    let mut executed = BTreeSet::new();
    for row in db.rows("SELECT seq,at,details FROM log WHERE target=? AND action='policy_decision' AND at>? ORDER BY seq DESC",params![u.id,at-900])?{
 let v:Value=serde_json::from_str(&row.col::<String>(2)?)?;
 if v["decision"]=="allow" && let Some(seq)=v["request"].as_i64(){executed.insert(seq);}
 if v["decision"]!="approval"||!eligible(&v,actor){continue}
 let seq=row.col::<i64>(0)?;
 let expires=row.col::<i64>(1)?+ttl(&v);
 let log=votes(db,&u.id,seq)?;
 let mut changes=vec![];
 if !executed.contains(&seq){
    let rec=record(db,u,v["deal"].as_str().ok_or(BAD)?)?;
    let live=trust::snapshot(db,&rec)?;
    for key in ["terms","currency","buyer","seller","payer","beneficiary","evidence_version","verification"]{
       if live[key]!=v["snapshot"][key]{changes.push(key);}
    }
    if v["revision"]!=b.revision{changes.push("policy");}
 }
 let state=if executed.contains(&seq){"executed"}else if expires<=at{"expired"}else if !current(db,u,&b,&v)?{"stale"}else{status(&v,&log)};
 items.push(json!({"seq":seq,"revision":v["revision"],"agent":v["agent"],"deal":v["deal"],"action":v["action"],"amount":v["amount"],"required":v["required"],"expires":expires,"status":state,"votes":log,"alert":v["alert"],"snapshot":v["snapshot"],"trust":v["trust"],"changes":changes}));
 }
    Ok(json!({"items":items,"actor":actor,"now":at}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_window_and_votes() {
        let v = json!({"ttl":60,"required":["business","reviewer"]});
        assert!(!open(99, 100, &v));
        assert!(open(159, 100, &v));
        assert!(!open(160, 100, &v));
        let owner = json!({"actor":"business","choice":"approve"});
        let mut log = vec![owner.clone(), owner];
        assert_eq!(status(&v, &log), "pending");
        log.push(json!({"actor":"reviewer","choice":"approve"}));
        assert_eq!(status(&v, &log), "approved");
        log.push(json!({"actor":"reviewer","choice":"withdraw"}));
        assert_eq!(status(&v, &log), "withdrawn");
    }
}
