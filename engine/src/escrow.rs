#[path = "rules.rs"]
pub mod rules;
use super::*;
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verification: Option<verify::Contract>,
    buyer: String,
    seller: String,
    amount_pence: i64,
    #[serde(default, skip_serializing_if = "zero_fee")]
    fee_pence: i64,
    condition: String,
    #[serde(default = "general")]
    category: String,
    #[serde(default)]
    deadline: Option<i64>,
}
fn zero_fee(n: &i64) -> bool {
    *n == 0
}
fn general() -> String {
    "general".into()
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub action: String,
    actor: Option<String>,
    note: Option<String>,
}
#[derive(Deserialize, Serialize)]
struct Event {
    action: String,
    actor: String,
    at: i64,
    note: Option<String>,
}
#[derive(Deserialize, Serialize)]
struct Record {
    #[serde(default)]
    votes: std::collections::BTreeMap<String, Vote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decision: Option<verify::Decision>,
    id: String,
    terms: Terms,
    buyer_owner: String,
    seller_owner: String,
    events: Vec<Event>,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Vote {
    outcome: String,
    reason: String,
}
fn owner(db: &dyn Store, id: &str) -> Result<String> {
    let row=db.one("SELECT owner,policy FROM principals WHERE id=? AND digest IS NOT NULL AND role!='operator'",params![id])?;
    if let Some(raw) = row.col::<Option<String>>(1)? {
        ensure(
            serde_json::from_str::<Policy>(&raw)?.expires_at > now(db)?,
            MISSING,
        )?;
    }
    row.col(0)
}
impl Record {
    fn queue(&self, at: i64) -> Option<(&'static str, i64)> {
        let e = self.events.last()?;
        if e.action != "disputed" {
            return None;
        }
        let due = e.at + 86400;
        Some((
            if self.votes.len() == 2 || at >= due {
                "escalated"
            } else if self
                .decision
                .as_ref()
                .is_some_and(|d| !d.failures.is_empty())
            {
                "evidence_failed"
            } else {
                "awaiting_owners"
            },
            due,
        ))
    }
    fn vote(&mut self, db: &dyn Store, u: &User, v: Vote) -> Result<Value> {
        ensure(
            u.role == "owner" && (u.id == self.buyer_owner || u.id == self.seller_owner),
            DENIED,
        )?;
        ensure(
            matches!(v.outcome.as_str(), "refund" | "release")
                && !v.reason.trim().is_empty()
                && v.reason.len() <= 512,
            BAD,
        )?;
        if let Some(old) = self.votes.get(&u.id) {
            ensure(old == &v, CONFLICT)?;
            return Ok(self.output());
        }
        ensure(
            self.events.last().is_some_and(|e| e.action == "disputed"),
            CONFLICT,
        )?;
        let action = format!("resolve_{}", v.outcome);
        audit(db, &u.id, &self.id, "owner_vote", json!(v))?;
        self.votes.insert(u.id.clone(), v);
        if self.votes.len() == 2 {
            if self.votes[&self.buyer_owner].outcome == self.votes[&self.seller_owner].outcome {
                return self.transition(
                    db,
                    u,
                    Action {
                        action,
                        actor: None,
                        note: Some("Both owners agreed".into()),
                    },
                );
            }
            if db
                .rows(
                    "SELECT seq FROM log WHERE target=? AND action='escalated'",
                    params![self.id],
                )?
                .is_empty()
            {
                audit(
                    db,
                    &u.id,
                    &self.id,
                    "escalated",
                    json!({"reason":"owner_disagreement"}),
                )?;
            }
        }
        db.run(
            "UPDATE agreements SET record=? WHERE id=?",
            params![serde_json::to_string(self)?, self.id],
        )?;
        Ok(self.output())
    }
    fn risk(&self, db: &dyn Store, at: i64) -> Result<()> {
        // Aggregate across all of a buyer's delegates, including freshly rotated keys.
        let count:i64=db.one("SELECT count(*) FROM spend s JOIN principals p ON p.id=s.agent WHERE p.owner=? AND s.at>?",params![self.buyer_owner,at-60])?.col(0)?;
        ensure(count < 5, Error(S::FORBIDDEN, "velocity_owner_review"))?;
        for row in db.rows("SELECT a.record FROM agreements a JOIN spend s ON s.deal=a.id JOIN principals p ON p.id=s.agent WHERE p.owner=? AND s.at>? AND s.amount=?",params![self.buyer_owner,at-60,self.terms.amount_pence])?{
            let prior:Record=serde_json::from_str(&row.col::<String>(0)?)?;
            if prior.events.last().is_some_and(|e| matches!(e.action.as_str(),"released"|"refunded"|"expired")){continue;} ensure(prior.seller_owner!=self.seller_owner||prior.terms.condition.trim()!=self.terms.condition.trim(),Error(S::FORBIDDEN,"duplicate_owner_review"))?;
        }
        Ok(())
    }
    fn output(&self) -> Value {
        let mut v = json!(self);
        v["history"] = json!(self.events.iter().map(|e| &e.action).collect::<Vec<_>>());
        v
    }
    fn authorize(&self, u: &User, a: &str) -> Result<bool> {
        if u.role == "operator" {
            ensure(
                matches!(a, "read" | "resolve_release" | "resolve_refund"),
                DENIED,
            )?;
            return Ok(false);
        }
        let t = &self.terms;
        let buyer = u.id == t.buyer || u.id == self.buyer_owner;
        let seller = u.id == t.seller || u.id == self.seller_owner;
        ensure(
            (buyer && u.owner == self.buyer_owner) || (seller && u.owner == self.seller_owner),
            DENIED,
        )?;
        ensure(
            match a {
                "proposed" | "funded" | "released" => buyer,
                "accepted" | "submitted" | "refunded" => seller,
                "read" | "cancelled" | "disputed" | "expired" => buyer || seller,
                "resolve_release" | "resolve_refund" => false,
                _ => return Err(BAD),
            },
            DENIED,
        )?;
        if let Some(p) = &u.policy {
            let other = if buyer { &t.seller } else { &t.buyer };
            ensure(
                p.actions.iter().any(|s| s == a)
                    && p.counterparties.contains(other)
                    && p.categories.contains(&t.category)
                    && t.amount_pence <= p.per_transaction,
                DENIED,
            )?;
        }
        Ok(buyer)
    }
    fn verify(&mut self, db: &dyn Store, u: &User, e: verify::Evidence) -> Result<Value> {
        let contract = self.terms.verification.as_ref().ok_or(CONFLICT)?;
        ensure(u.role == "owner" && u.id == contract.verifier, DENIED)?;
        let latest = self.events.last().ok_or(CONFLICT)?;
        ensure(
            latest.action == "submitted" && latest.note.as_ref() == Some(&e.submission),
            CONFLICT,
        )?;
        if let Some(prior) = &self.decision {
            if prior.evidence == e {
                return Ok(json!(prior));
            }
            ensure(!prior.failures.is_empty(), CONFLICT)?;
        }
        self.decision = Some(contract.evaluate(db, e)?);
        db.run(
            "UPDATE agreements SET record=? WHERE id=?",
            params![serde_json::to_string(self)?, self.id],
        )?;
        let result = json!(self.decision);
        audit(db, &u.id, &self.id, "verification", result.clone())?;
        Ok(result)
    }
    fn apply(&mut self, db: &dyn Store, u: &User, cmd: Action) -> Result<Value> {
        ensure(cmd.actor.as_ref().is_none_or(|s| s == &u.id), DENIED)?;
        ensure(
            cmd.note
                .as_ref()
                .is_none_or(|s| !s.trim().is_empty() && s.len() <= 2048),
            BAD,
        )?;
        let a = cmd.action.as_str();
        ensure(!matches!(a, "read" | "proposed"), BAD)?;
        self.authorize(u, a)?;
        self.transition(db, u, cmd)
    }
    fn permits_transition(&self, a: &str, at: i64) -> Result<bool> {
        let late = self.terms.deadline.is_some_and(|d| d <= at);
        let state = self.events.last().ok_or(CONFLICT)?.action.as_str();
        let transition = match a {
            "accepted" => state == "proposed" && !late,
            "cancelled" => matches!(state, "proposed" | "accepted"),
            "funded" => state == "accepted" && !late,
            "submitted" => state == "funded" && !late,
            "released" => state == "submitted",
            "refunded" | "disputed" => matches!(state, "funded" | "submitted"),
            "expired" => late && matches!(state, "proposed" | "accepted" | "funded"),
            "resolve_release" | "resolve_refund" => state == "disputed",
            _ => false,
        };
        Ok(transition)
    }
    // Callers are either a role-checked actor or two independently authenticated owners.
    fn transition(&mut self, db: &dyn Store, u: &User, cmd: Action) -> Result<Value> {
        let a = cmd.action.as_str();
        let outcome = match a {
            "resolve_release" => "released",
            "resolve_refund" => "refunded",
            s => s,
        };
        if let Some(e) = self.events.iter().find(|e| e.action == outcome) {
            ensure(e.actor == u.id && e.note == cmd.note, CONFLICT)?;
            return Ok(self.output());
        }
        let at = now(db)?;
        let state = self.events.last().ok_or(CONFLICT)?.action.as_str();
        let transition = self.permits_transition(a, at)?;
        ensure(transition, CONFLICT)?;
        rules::enforce(db, u, self, a)?;
        if self.terms.verification.is_some() {
            if a == "submitted" {
                ensure(cmd.note.is_some(), BAD)?;
            }
            if a == "released" {
                ensure(
                    self.decision
                        .as_ref()
                        .is_some_and(|d| d.failures.is_empty()),
                    Error(S::CONFLICT, "verification_required"),
                )?;
            }
        }
        if matches!(a, "resolve_release" | "resolve_refund") {
            ensure(cmd.note.is_some(), BAD)?;
        }
        let amount = self.terms.amount_pence;
        // The same write transaction covers gross spending, the hold and the event.
        if a == "funded" {
            if let Some(p) = &u.policy {
                p.budget(db, &u.id, amount)?;
                self.risk(db, at)?;
                db.run(
                    "INSERT INTO spend VALUES(?,?,?,?)",
                    params![self.id, u.id, at, amount],
                )?;
            }
            ensure(
                db.run(
                    "UPDATE principals SET balance=balance-? WHERE id=? AND balance>=?",
                    params![amount, self.buyer_owner, amount],
                )? == 1,
                Error(S::CONFLICT, "insufficient_funds"),
            )?;
        } else if matches!(outcome, "released" | "refunded")
            || (a == "expired" && state == "funded")
        {
            let fee = if outcome == "released" {
                self.terms.fee_pence
            } else {
                0
            };
            if fee > 0 {
                ensure(db.run("UPDATE principals SET balance=balance+? WHERE id='platform' AND role='owner'",params![fee])?==1,MISSING)?;
            }
            let payee = if outcome == "released" {
                &self.seller_owner
            } else {
                &self.buyer_owner
            };
            ensure(
                db.run(
                    "UPDATE principals SET balance=balance+? WHERE id=?",
                    params![amount - fee, payee],
                )? == 1,
                MISSING,
            )?;
        }
        self.events.push(Event {
            actor: u.id.clone(),
            at,
            action: outcome.into(),
            note: cmd.note,
        });
        db.run(
            "UPDATE agreements SET record=? WHERE id=?",
            params![serde_json::to_string(self)?, self.id],
        )?;
        audit(db, &u.id, &self.id, a, json!(self.events.last()))?;
        if outcome == "released" && self.terms.fee_pence > 0 {
            audit(
                db,
                "system:fees",
                &self.id,
                "platform_fee",
                json!({"pence":self.terms.fee_pence}),
            )?;
        }
        Ok(self.output())
    }
}
pub fn agreement(db: &dyn Store, u: &User, id: &str, op: Op) -> Result<Value> {
    let raw: Option<String> = db
        .rows("SELECT record FROM agreements WHERE id=?", params![id])?
        .pop()
        .map(|r| r.col(0))
        .transpose()?;
    if let Some(s) = raw {
        let mut rec: Record = serde_json::from_str(&s)?;
        match op {
            Op::Read => {
                rec.authorize(u, "read")?;
            }
            Op::Create(t) => {
                rec.authorize(u, "proposed")?;
                ensure(t == rec.terms, CONFLICT)?;
            }
            Op::Act(a) => return rec.apply(db, u, a),
            Op::Verify(e) => return rec.verify(db, u, e),
            Op::Vote(v) => return rec.vote(db, u, v),
            _ => return Err(BAD),
        }
        return Ok(rec.output());
    }
    let Op::Create(t) = op else {
        return Err(MISSING);
    };
    let at = now(db)?;
    ensure(
        valid(&t.buyer)
            && valid(&t.seller)
            && valid(&t.category)
            && t.amount_pence > 0
            && !t.condition.trim().is_empty()
            && t.condition.len() <= 2048
            && t.deadline.is_none_or(|d| d > at),
        BAD,
    )?;
    let buyer_owner = owner(db, &t.buyer)?;
    let seller_owner = owner(db, &t.seller)?;
    ensure(buyer_owner != seller_owner, BAD)?;
    ensure(t.fee_pence >= 0 && t.fee_pence <= t.amount_pence / 100, BAD)?;
    if t.fee_pence > 0 {
        ensure(
            buyer_owner != "platform"
                && seller_owner != "platform"
                && owner(db, "platform")? == "platform",
            BAD,
        )?;
    }
    if let Some(v) = &t.verification {
        v.validate(db, &seller_owner)?;
    }
    let rec = Record {
        votes: Default::default(),
        decision: None,
        id: id.into(),
        terms: t,
        buyer_owner,
        seller_owner,
        events: vec![Event {
            actor: u.id.clone(),
            at,
            action: "proposed".into(),
            note: None,
        }],
    };
    rec.authorize(u, "proposed")?;
    rules::enforce(db, u, &rec, "proposed")?;
    db.run(
        "INSERT INTO agreements VALUES(?,?)",
        params![id, serde_json::to_string(&rec)?],
    )?;
    audit(db, &u.id, id, "proposed", json!(rec.terms))?;
    Ok(rec.output())
}
/// Only called under the database writer lock. A restart or another replica
/// can repeat the scan without creating a second escalation or moving money.
pub fn escalate_due(db: &dyn Store, at: i64) -> Result<usize> {
    let due = db.rows(
        "SELECT d.target FROM log d WHERE d.action='disputed' AND d.at<=?
         AND NOT EXISTS (SELECT 1 FROM log later WHERE later.target=d.target
         AND later.seq>d.seq AND later.action IN ('escalated','resolve_refund','resolve_release'))
         ORDER BY d.seq LIMIT 100",
        params![at - 86400],
    )?;
    for row in &due {
        audit(
            db,
            "system:timer",
            &row.col::<String>(0)?,
            "escalated",
            json!({"reason":"review_overdue"}),
        )?;
    }
    Ok(due.len())
}
pub fn dashboard(db: &dyn Store, u: &User) -> Result<Value> {
    ensure(matches!(u.role.as_str(), "operator" | "owner"), DENIED)?;
    let mut agreements = vec![];
    let at = now(db)?;
    let operator = u.role == "operator";
    let records = if operator {
        db.rows("SELECT record FROM agreements ORDER BY id", &[])?
    } else {
        db.rows(
            "SELECT record FROM party_records WHERE buyer=? OR seller=? ORDER BY id",
            params![u.id, u.id],
        )?
    };
    for row in records {
        let rec: Record = serde_json::from_str(&row.col::<String>(0)?)?;
        if !operator && rec.buyer_owner != u.id && rec.seller_owner != u.id {
            continue;
        }
        let e = rec.events.last().ok_or(CONFLICT)?;
        agreements.push(json!({"id":rec.id,"buyer":rec.buyer_owner,"seller":rec.seller_owner,"amount":rec.terms.amount_pence,"fee":rec.terms.fee_pence,"buyer_agent":rec.terms.buyer,"seller_agent":rec.terms.seller,"condition":rec.terms.condition,"state":e.action,"at":e.at,"queue":rec.queue(at),"votes":rec.votes,"decision":rec.decision.as_ref().map(|d|&d.failures)}));
    }
    let mut agents = vec![];
    for r in db.rows("SELECT id,policy,digest IS NOT NULL FROM principals WHERE owner=? AND role='agent' ORDER BY id",params![u.id])?{
 let p:Policy=serde_json::from_str(&r.col::<String>(1)?)?;
 agents.push(json!({"id":r.col::<String>(0)?,"active":r.col::<bool>(2)?&&p.expires_at>at,"policy":p}));
 }
    let mut alerts = vec![];
    for r in db.rows("SELECT l.actor,l.target,l.at,l.details FROM log l JOIN principals p ON l.actor=p.id WHERE l.action='risk_denial' AND (p.owner=? OR ?='operator') ORDER BY seq DESC LIMIT 50",params![u.id,u.role])? {
 alerts.push(json!({"actor":r.col::<String>(0)?,"target":r.col::<String>(1)?,"at":r.col::<i64>(2)?,"reason":r.col::<String>(3)?}));
 }
    let balance: i64 = db
        .one("SELECT balance FROM principals WHERE id=?", params![u.id])?
        .col(0)?;
    Ok(
        json!({"id":u.id,"role":u.role,"agreements":agreements,"agents":agents,"alerts":alerts,"balance":balance,"now":at}),
    )
}
