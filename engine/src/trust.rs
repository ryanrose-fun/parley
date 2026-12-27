//! Sandbox supplier history is private to the funding organisation.
use super::*;

#[derive(Default, Serialize)]
pub(super) struct History {
    pub completed: i64,
    pub disputed: i64,
    pub open_disputes: i64,
    pub changed: bool,
    pub reference: Option<i64>,
    pub reference_fee: Option<i64>,
    pub reference_deal: Option<String>,
    pub limit: i64,
}
fn tier(n: i64) -> i64 {
    match n {
        0 => 0,
        1..=4 => 500,
        5..=9 => 5000,
        10..=49 => 25000,
        _ => 100000,
    }
}
pub(super) fn over(current: i64, reference: i64, bps: i64) -> bool {
    current as i128 * 10000 > reference as i128 * (10000 + bps as i128)
}

pub(super) fn history(db: &dyn Store, rec: &Record, binding: &Value) -> Result<History> {
    let mut h = History::default();
    let mut last = 0;
    let mut latest_risk = 0;
    let mut released = Vec::new();
    let mut references = Vec::new();
    let mut bindings = BTreeMap::new();
    for row in db.rows(
        "SELECT details FROM log WHERE target=? AND action='policy_decision' ORDER BY seq",
        params![rec.buyer_owner],
    )? {
        let d: Value = serde_json::from_str(&row.col::<String>(0)?)?;
        if d["action"] == "funded" && d["decision"] == "allow" {
            if let Some(deal) = d["deal"].as_str() {
                bindings.insert(deal.to_owned(), d["snapshot"]["beneficiary"].clone());
            }
        }
    }
    for row in db.rows("SELECT a.record,l.seq,l.action FROM party_records a JOIN log l ON l.target=a.id WHERE a.buyer=? AND a.seller=? AND l.action IN ('released','resolve_release','disputed') ORDER BY l.seq",params![rec.buyer_owner,rec.seller_owner])?{
 let prior:Record=serde_json::from_str(&row.col::<String>(0)?)?;
 if prior.buyer_owner!=rec.buyer_owner ||prior.seller_owner!=rec.seller_owner{continue}
 let seq=row.col::<i64>(1)?;
 let action=row.col::<String>(2)?;
 if action=="disputed"{
 h.disputed+=1;
 if prior.events.last().is_some_and(|e|e.action=="disputed"){h.open_disputes+=1;}
 latest_risk=seq;
 continue
 }
 if prior.id==rec.id||prior.events.iter().any(|e|e.action=="disputed"){continue}
 let Some(previous)=bindings.get(&prior.id) else {continue};
 let matched=previous==binding;
 if !matched{last=seq;continue}
 released.push(seq);
 if prior.terms.category==rec.terms.category&&prior.terms.condition==rec.terms.condition{
 references.push((seq,prior.id,prior.terms.amount_pence,prior.terms.fee_pence));
 }
 }
    h.completed = released
        .iter()
        .filter(|&&seq| seq > last.max(latest_risk))
        .count() as i64;
    h.changed = last > 0 && released.last().copied().unwrap_or(0) < last;
    if let Some((_, deal, price, fee)) = references
        .pop()
        .filter(|(seq, ..)| *seq > last.max(latest_risk))
    {
        h.reference = Some(price);
        h.reference_fee = Some(fee);
        h.reference_deal = Some(deal);
    }
    h.limit = if h.open_disputes > 0 || h.changed {
        0
    } else {
        tier(h.completed)
    };
    Ok(h)
}

pub(super) fn active(db: &dyn Store, id: &str, at: i64, days: i64) -> Result<bool> {
    let last=db.one("SELECT coalesce(max(at),0) FROM log WHERE (target=? AND action IN ('created','renewed','policy')) OR (actor=? AND action IN ('funded','submitted','released','refunded','accepted'))",params![id,id])?.col::<i64>(0)?;
    Ok(last > 0 && at - last < days * 86400)
}

pub(super) fn snapshot(db: &dyn Store, r: &Record) -> Result<Value> {
    let revision=db.one("SELECT coalesce(max(seq),0) FROM log WHERE target=? AND action IN ('evidence','verification','submitted','disputed','owner_vote')",params![r.id])?.col::<i64>(0)?;
    Ok(
        json!({"terms":r.terms,"currency":"GBP","buyer":r.buyer_owner,"seller":r.seller_owner,"payer":db.binding(&r.buyer_owner)?,"beneficiary":db.binding(&r.seller_owner)?,"evidence_version":revision,"verification":r.decision}),
    )
}

pub fn inspect(db: &dyn Store, u: &User, id: &str) -> Result<Value> {
    ensure(u.role == "owner", DENIED)?;
    let rec = record(db, u, id)?;
    ensure(rec.buyer_owner == u.id, DENIED)?;
    let snap = snapshot(db, &rec)?;
    let h = history(db, &rec, &snap["beneficiary"])?;
    Ok(json!({"deal":id,"supplier":rec.seller_owner,"history":h,"snapshot":snap}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplier_boundaries() {
        assert_eq!(
            [0, 1, 4, 5, 9, 10, 49, 50].map(tier),
            [0, 500, 500, 5000, 5000, 25000, 25000, 100000]
        );
        assert!(!over(51000, 50000, 200));
        assert!(over(51001, 50000, 200));
        assert!(over(1, 0, 200));
        assert!(over(i64::MAX, 1, 10000));
    }
}

#[cfg(test)]
mod inactivity_tests {
    use super::*;
    #[test]
    fn trust_idle_expiry() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        db.execute_batch("INSERT INTO log(at,actor,target,action,details) VALUES (100,'owner','agent','created','{}'),(500,'agent','order','proposed','{}'),(900,'agent','order','policy_decision','{}')").unwrap();
        assert!(active(&db, "agent", 86499, 1).unwrap());
        assert!(!active(&db, "agent", 86500, 1).unwrap());
        db.execute_batch("INSERT INTO log(at,actor,target,action,details) VALUES(86501,'owner','agent','policy','{}')").unwrap();
        assert!(active(&db, "agent", 86502, 1).unwrap());
    }
}
