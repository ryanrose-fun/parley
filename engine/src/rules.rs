#[path = "approvals.rs"]
pub mod approvals;
#[path = "trust.rs"]
pub mod trust;
use super::*;
use std::collections::BTreeMap;
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    level: Option<u8>,
    frozen: bool,
    verification: bool,
    deadline: bool,
    department: Option<String>,
    blocked: Vec<String>,
    allowed: Vec<String>,
    categories: Vec<String>,
    order: Option<i64>,
    hourly: Option<i64>,
    daily: Option<i64>,
    monthly: Option<i64>,
    held: Option<i64>,
    reserve: Option<i64>,
    fee_bps: Option<i64>,
    approval: Option<i64>,
    velocity: Option<i64>,
    split: Option<i64>,
    inspection: Option<i64>,
    weekdays: Vec<u8>,
    start_hour: Option<u8>,
    end_hour: Option<u8>,
    starts_at: Option<i64>,
    ends_at: Option<i64>,
    new_supplier: Option<i64>,
    supplier_percent: Option<i64>,
    supplier_held: Option<i64>,
    dispute_stop: Option<i64>,
    unusual_percent: Option<i64>,
    reviewers: Vec<String>,
    review_above: Option<i64>,
    review_minutes: Option<i64>,
    trust_limits: bool,
    idle_days: Option<i64>,
    price_tolerance_bps: Option<i64>,
    fee_tolerance: Option<i64>,
}
#[derive(Default, Deserialize, Serialize)]
struct Book {
    revision: i64,
    rules: BTreeMap<String, Rule>,
}
#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Preview {
        revision: i64,
        scope: String,
        rule: Rule,
        agent: String,
        deal: String,
    },
    Compare {
        seq: i64,
    },
    Restore {
        revision: i64,
        seq: i64,
    },
    Save {
        revision: i64,
        scope: String,
        rule: Rule,
    },
    Remove {
        revision: i64,
        scope: String,
    },
    Simulate {
        agent: String,
        deal: String,
        action: String,
    },
    Review {
        revision: i64,
        seq: i64,
        approve: bool,
    },
}
fn book(db: &dyn Store, owner: &str) -> Result<Book> {
    let Some(row)=db.rows("SELECT details FROM log WHERE actor=? AND target=? AND action='policy_version' ORDER BY seq DESC LIMIT 1",params![owner,owner])?.pop() else{return Ok(Book::default())};
    Ok(serde_json::from_str(&row.col::<String>(0)?)?)
}
fn agent_user(db: &dyn Store, owner: &str, id: &str) -> Result<User> {
    let r=db.rows("SELECT policy FROM principals WHERE id=? AND owner=? AND role='agent' AND digest IS NOT NULL",params![id,owner])?.pop().ok_or(DENIED)?;
    let p: Policy = serde_json::from_str(&r.col::<String>(0)?)?;
    ensure(p.expires_at > now(db)?, DENIED)?;
    Ok(User {
        id: id.into(),
        owner: owner.into(),
        role: "agent".into(),
        policy: Some(p),
    })
}
fn record(db: &dyn Store, u: &User, id: &str) -> Result<Record> {
    let v = agreement(db, u, id, Op::Read)?;
    Ok(serde_json::from_value(v)?)
}
fn install(db: &dyn Store, u: &User, b: &mut Book, scope: String, r: Rule) -> Result<()> {
    ensure(
        r.idle_days.is_none_or(|n| (1..=365).contains(&n))
            && r.price_tolerance_bps
                .is_none_or(|n| (0..=10000).contains(&n))
            && r.fee_tolerance
                .is_none_or(|n| (0..=9_000_000_000_000).contains(&n))
            && r.weekdays.len() <= 7
            && r.weekdays.iter().all(|n| (1..=7).contains(n))
            && match (r.start_hour, r.end_hour) {
                (None, None) => true,
                (Some(a), Some(z)) => a < 24 && z <= 24 && a != z && z > 0,
                _ => false,
            }
            && r.starts_at.zip(r.ends_at).is_none_or(|(a, z)| a < z)
            && r.supplier_percent
                .is_none_or(|n| (0..=100).contains(&n) && r.monthly.is_some())
            && r.unusual_percent.is_none_or(|n| (100..=10000).contains(&n))
            && r.dispute_stop.is_none_or(|n| n > 0),
        BAD,
    )?;
    ensure(
        r.reviewers.len() <= 8
            && r.review_minutes.is_none_or(|n| (1..=15).contains(&n))
            && r.review_above
                .is_none_or(|n| n >= 0 && !r.reviewers.is_empty()),
        BAD,
    )?;
    let mut seen = std::collections::BTreeSet::new();
    for id in &r.reviewers {
        ensure(
            valid(id) && seen.insert(id) && approvals::viewer(db, &u.id, id)?,
            BAD,
        )?;
    }
    let (kind, key) = scope.split_once(':').unwrap_or(("", ""));
    ensure(
        scope == "org" || (matches!(kind, "agent" | "dept" | "deal") && valid(key)),
        BAD,
    )?;
    if kind == "agent" {
        agent_user(db, &u.id, key)?;
    }
    if kind == "deal" {
        record(db, u, key)?;
    }
    ensure(
        r.department
            .as_ref()
            .is_none_or(|v| kind == "agent" && valid(v))
            && r.level.is_none_or(|v| v <= 5)
            && r.fee_bps.is_none_or(|v| v <= 100)
            && [
                r.order,
                r.hourly,
                r.daily,
                r.monthly,
                r.held,
                r.reserve,
                r.fee_bps,
                r.approval,
                r.velocity,
                r.split,
                r.inspection,
                r.starts_at,
                r.ends_at,
                r.new_supplier,
                r.supplier_held,
                r.dispute_stop,
            ]
            .into_iter()
            .flatten()
            .all(|n| (0..=9_000_000_000_000).contains(&n))
            && [&r.allowed, &r.blocked, &r.categories]
                .into_iter()
                .all(|v| v.len() <= 64 && v.iter().all(|x| valid(x))),
        BAD,
    )?;
    if let Some(d) = &r.department {
        ensure(b.rules.contains_key(&format!("dept:{d}")), BAD)?;
    }
    b.rules.insert(scope, r);
    ensure(b.rules.len() <= 128, BAD)?;

    Ok(())
}
fn snapshot(db: &dyn Store, u: &User, seq: i64) -> Result<Book> {
    let row=db.rows("SELECT details FROM log WHERE seq=? AND action='policy_version' AND target=? AND actor=?",params![seq,u.id,u.id])?.pop().ok_or(MISSING)?;
    Ok(serde_json::from_str(&row.col::<String>(0)?)?)
}
pub fn manage_rules(db: &dyn Store, u: &User, c: Option<Command>) -> Result<Value> {
    ensure(u.role == "owner", DENIED)?;
    let mut b = book(db, &u.id)?;
    match c {
        Some(Command::Save {
            revision,
            scope,
            rule: r,
        }) => {
            ensure(revision == b.revision, CONFLICT)?;
            install(db, u, &mut b, scope, r)?;
        }
        Some(Command::Preview {
            revision,
            scope,
            rule,
            agent,
            deal,
        }) => {
            ensure(revision == b.revision, CONFLICT)?;
            let a = agent_user(db, &u.id, &agent)?;
            let rec = record(db, u, &deal)?;
            ensure(rec.terms.buyer == agent, BAD)?;
            let current = evaluate(db, &a, &rec, "funded", &b)?;
            install(db, u, &mut b, scope, rule)?;
            b.revision += 1;
            return Ok(json!({"current":current,"draft":evaluate(db,&a,&rec,"funded",&b)?}));
        }
        Some(Command::Compare { seq }) => {
            let prior = snapshot(db, u, seq)?;
            let mut changes = BTreeMap::new();
            for key in prior.rules.keys().chain(b.rules.keys()) {
                let old = json!(prior.rules.get(key));
                let current = json!(b.rules.get(key));
                if old != current {
                    changes.insert(key, json!({"previous":old,"current":current}));
                }
            }
            return Ok(json!({"revision":b.revision,"previous":prior.revision,"changes":changes}));
        }
        Some(Command::Restore { revision, seq }) => {
            ensure(revision == b.revision, CONFLICT)?;
            let prior = snapshot(db, u, seq)?;
            ensure(prior.revision < b.revision, CONFLICT)?;
            // Restoring an old version cannot silently resume frozen agents.
            for (key, rule) in &b.rules {
                if rule.frozen {
                    ensure(prior.rules.get(key).is_some_and(|r| r.frozen), CONFLICT)?;
                }
            }
            b.rules = prior.rules;
            audit(
                db,
                &u.id,
                &u.id,
                "policy_restore",
                json!({"from":prior.revision,"to":revision+1}),
            )?;
        }
        Some(Command::Remove { revision, scope }) => {
            ensure(revision == b.revision, CONFLICT)?;
            if let Some(d) = scope.strip_prefix("dept:") {
                ensure(
                    !b.rules.values().any(|r| r.department.as_deref() == Some(d)),
                    CONFLICT,
                )?;
            }
            ensure(b.rules.remove(&scope).is_some(), MISSING)?;
        }
        Some(Command::Simulate {
            agent,
            deal,
            action,
        }) => {
            let a = agent_user(db, &u.id, &agent)?;
            ensure(
                matches!(
                    action.as_str(),
                    "accepted"
                        | "funded"
                        | "released"
                        | "refunded"
                        | "submitted"
                        | "disputed"
                        | "expired"
                        | "cancelled"
                ),
                BAD,
            )?;
            let rec = record(db, u, &deal)?;
            ensure(rec.terms.buyer == agent || rec.terms.seller == agent, BAD)?;
            return evaluate(db, &a, &rec, &action, &b);
        }
        Some(Command::Review {
            revision,
            seq,
            approve,
        }) => {
            return approvals::handle(
                db,
                u,
                &u.id,
                Some(approvals::VoteInput {
                    seq,
                    revision,
                    choice: if approve { "approve" } else { "decline" }.into(),
                    note: String::new(),
                }),
            );
        }
        None => {
            let mut history = vec![];
            for row in db.rows("SELECT seq,at,action,details FROM log WHERE target=? AND action IN ('policy_version','policy_decision','policy_review_log') ORDER BY seq DESC LIMIT 50",params![u.id])?{
 let v:Value=serde_json::from_str(&row.col::<String>(3)?)?;
 history.push(json!({"seq":row.col::<i64>(0)?,"at":row.col::<i64>(1)?,"event":row.col::<String>(2)?,"details":v}));
 }
            let mut versions = vec![];
            for row in db.rows("SELECT seq,at,details FROM log WHERE actor=? AND target=? AND action='policy_version' ORDER BY seq DESC LIMIT 20",params![u.id,u.id])? {
                let old:Book=serde_json::from_str(&row.col::<String>(2)?)?;
                versions.push(json!({"seq":row.col::<i64>(0)?,"at":row.col::<i64>(1)?,"revision":old.revision}));
            }
            return Ok(json!({"book":b,"history":history,"versions":versions}));
        }
    }
    b.revision += 1;
    audit(db, &u.id, &u.id, "policy_version", json!(b))?;
    Ok(json!(b))
}
/// The hosted API exposes only the authenticated agent's matching scopes.
#[cfg(target_arch = "wasm32")]
pub fn assigned(db: &dyn Store, user: &User) -> Result<Value> {
    ensure(user.policy.is_some(), DENIED)?;
    let mut b = book(db, &user.owner)?;
    let dept = department(&b, &user.id).map(|id| format!("dept:{id}"));
    let agent = format!("agent:{}", user.id);
    b.rules
        .retain(|key, _| key == "org" || *key == agent || Some(key) == dept.as_ref());
    Ok(
        json!({"sandbox":true,"agent":user.id,"grant":user.policy,"revision":b.revision,"scopes":b.rules,
              "route":db.binding(&user.owner)?,"workspace_funding_limit_pence":db.ceiling()}),
    )
}

#[cfg(target_arch = "wasm32")]
pub fn check_action(db: &dyn Store, user: &User, id: &str, action: &str) -> Result<Value> {
    ensure(user.policy.is_some(), DENIED)?;
    ensure(
        matches!(
            action,
            "accepted"
                | "submitted"
                | "funded"
                | "released"
                | "disputed"
                | "refunded"
                | "cancelled"
                | "expired"
        ),
        BAD,
    )?;
    let rec = record(db, user, id)?;
    let result = evaluate(db, user, &rec, action, &book(db, &user.owner)?)?;
    Ok(
        json!({"sandbox":true,"deal":id,"action":action,"decision":result["decision"],"reason":result["reason"],"scope":result["scope"],"revision":result["revision"],"amount_pence":result["amount"]}),
    )
}

fn department<'a>(b: &'a Book, id: &str) -> Option<&'a str> {
    b.rules.get(&format!("agent:{id}"))?.department.as_deref()
}
#[derive(Default)]
struct Usage {
    hour: i128,
    day: i128,
    month: i128,
    held: i128,
    count: i128,
    same: i128,
    supplier_month: i128,
    supplier_open: i128,
    disputes: i128,
    completed: i128,
    paid: i128,
}
fn usage(
    db: &dyn Store,
    b: &Book,
    u: &User,
    rec: &Record,
    at: i64,
) -> Result<BTreeMap<String, Usage>> {
    let day = at - at % 86400;
    let month = day
        - (time::OffsetDateTime::from_unix_timestamp(at)
            .map_err(internal)?
            .day() as i64
            - 1)
            * 86400;
    let mut out = BTreeMap::new();
    for row in db.rows("SELECT s.agent,s.at,s.amount,a.record FROM spend s JOIN principals p ON p.id=s.agent JOIN agreements a ON s.deal=a.id WHERE p.owner=?",params![u.owner])?{
 let agent=row.col::<String>(0)?;let t=row.col::<i64>(1)?;let n=row.col::<i64>(2)? as i128;
 let old:Record=serde_json::from_str(&row.col::<String>(3)?)?;
 let mut keys=vec!["org".to_string(),format!("agent:{agent}"),format!("deal:{}",old.id)];
 if let Some(d)=department(b,&agent){keys.push(format!("dept:{d}"));}
 for k in keys{
 if !b.rules.contains_key(&k){continue}
 let x=out.entry(k).or_insert_with(Usage::default);
 if old.seller_owner==rec.seller_owner{
    if t>=month{x.supplier_month+=n}
    if old.events.iter().any(|e|e.action=="disputed"&&e.at>at-86400){x.disputes+=1}
    match old.events.last().map(|e|e.action.as_str()){
      Some("released")=>{x.completed+=1;x.paid+=n},
      Some("funded"|"submitted"|"disputed")=>x.supplier_open+=n,
      _=>{}
    }
 }
 if t>=month{x.month+=n}
 if t>=day{x.day+=n}
 if t>at-3600{x.hour+=n}
 if t>at-60{x.count+=1;if old.seller_owner==rec.seller_owner{x.same+=n}}
 if old.events.last().is_some_and(|e|matches!(e.action.as_str(),"funded"|"submitted"|"disputed")){x.held+=n}
 }
 }
    Ok(out)
}
fn within_schedule(x: &Rule, at: i64) -> bool {
    let mut day = at.div_euclid(86400);
    let hour = (at.rem_euclid(86400) / 3600) as u8;
    if let (Some(start), Some(end)) = (x.start_hour, x.end_hour) {
        if start < end {
            if hour < start || hour >= end {
                return false;
            }
        } else if hour < end {
            day -= 1
        } else if hour < start {
            return false;
        }
    }
    x.weekdays.is_empty() || x.weekdays.contains(&((day + 3).rem_euclid(7) as u8 + 1))
}
fn unusual(x: &Rule, s: &Usage, n: i128) -> bool {
    x.unusual_percent
        .is_some_and(|pct| s.completed >= 3 && n * s.completed * 100 > s.paid * pct as i128)
}
fn supplier_limit(x: &Rule, s: &Usage, n: i128) -> Option<&'static str> {
    if x.dispute_stop
        .is_some_and(|limit| s.disputes >= limit as i128)
    {
        return Some("supplier_disputes");
    }
    if x.new_supplier
        .is_some_and(|limit| s.completed == 0 && s.supplier_open + n > limit as i128)
    {
        return Some("new_supplier_limit");
    }
    if x.supplier_held
        .is_some_and(|limit| s.supplier_open + n > limit as i128)
    {
        return Some("supplier_exposure");
    }
    if x.supplier_percent
        .zip(x.monthly)
        .is_some_and(|(pct, cap)| (s.supplier_month + n) * 100 > pct as i128 * cap as i128)
    {
        return Some("supplier_concentration");
    }
    None
}
fn evaluate(db: &dyn Store, u: &User, r: &Record, a: &str, b: &Book) -> Result<Value> {
    approvals::resolve(db, &u.owner, raw_decision(db, u, r, a, b)?)
}
#[cfg(target_arch = "wasm32")]
pub fn partner_check(db: &dyn Store, record: Value, action: &str) -> Result<Value> {
    let r: Record = serde_json::from_value(record)?;
    let b = book(db, "seller")?;
    if action != "resolution" {
        let mut agent = agent_user(db, "seller", "rose-bakery")?;
        agent.policy.as_mut().ok_or(DENIED)?.counterparties = vec![r.buyer_owner.clone()];
        return raw_decision(db, &agent, &r, action, &b);
    }
    // A dispute position is a human decision, independent of agent lifetime.
    ensure(r.events.last().is_some_and(|e| e.action == "disputed"), CONFLICT)?;
    let mut keys = vec!["org".to_string(), "agent:rose-bakery".to_string(), format!("deal:{}",r.id)];
    if let Some(d) = department(&b, "rose-bakery") {
        keys.push(format!("dept:{d}"));
    }
    let mut required = std::collections::BTreeSet::from(["seller".to_string()]);
    let mut minutes = 15;
    for rule in keys.iter().filter_map(|k| b.rules.get(k)) {
        minutes = minutes.min(rule.review_minutes.unwrap_or(15));
        if r.terms.amount_pence > rule.review_above.unwrap_or(0) {
            for id in &rule.reviewers {
                ensure(approvals::independent(db, "seller", &r.buyer_owner, id)?, DENIED)?;
                required.insert(id.clone());
            }
        }
    }
    Ok(json!({"decision":if required.len()>1 {"approval"} else {"allow"},
        "revision":b.revision,"required":required,"ttl":minutes*60,
        "membership_version":approvals::membership(db,"seller")?}))
}
fn raw_decision(db: &dyn Store, u: &User, r: &Record, a: &str, b: &Book) -> Result<Value> {
    let p = u.policy.as_ref().ok_or(DENIED)?;
    let t = &r.terms;
    let at = now(db)?;
    let last = r.events.last().ok_or(CONFLICT)?;
    // A rotated key or a restored grant must never inherit an outstanding approval.
    let grant_version=db.one("SELECT coalesce(max(seq),0) FROM log WHERE target=? AND action IN ('policy','rotated','renewed','revoked')",params![u.id])?.col::<i64>(0)?;
    let mut v = json!({"grant_version":grant_version,"revision":b.revision,"agent":u.id,"deal":r.id,"action":a,"amount":t.amount_pence,"state":last.action,"grant":p,"decision":"allow","reason":"within_limits","scope":"grant"});
    macro_rules! stop {
        ($d:expr,$why:expr,$key:expr) => {{
            v["decision"] = json!($d);
            v["reason"] = json!($why);
            v["scope"] = json!($key);
            return Ok(v);
        }};
    }
    let buyer = match r.authorize(u, a) {
        Ok(x) => x,
        Err(_) => stop!("deny", "outside_grant", "grant"),
    };
    if a != "proposed" && !r.permits_transition(a, at)? {
        stop!("deny", "invalid_transition", "agreement")
    }
    let (peer, owner) = if buyer {
        (&t.seller, &r.seller_owner)
    } else {
        (&t.buyer, &r.buyer_owner)
    };
    let money = matches!(a, "funded" | "released" | "refunded");
    if money {
        v["snapshot"] = trust::snapshot(db, r)?;
    }
    let mut approval = (money && t.amount_pence > p.approval_above).then_some("grant".to_string());
    let mut required = std::collections::BTreeSet::from([u.owner.clone()]);
    let mut minutes = 15;
    let mut verify = None;
    let mut keys = vec![
        "org".to_string(),
        format!("agent:{}", u.id),
        format!("deal:{}", r.id),
    ];
    if let Some(d) = department(b, &u.id) {
        keys.push(format!("dept:{d}"));
    }
    let stats = if a == "funded"
        && keys.iter().filter_map(|k| b.rules.get(k)).any(|x| {
            [
                x.hourly,
                x.daily,
                x.monthly,
                x.held,
                x.velocity,
                x.split,
                x.new_supplier,
                x.supplier_percent,
                x.supplier_held,
                x.dispute_stop,
                x.unusual_percent,
            ]
            .iter()
            .any(Option::is_some)
        }) {
        usage(db, b, u, r, at)?
    } else {
        BTreeMap::new()
    };
    let balance = if a == "funded" {
        db.one(
            "SELECT balance FROM principals WHERE id=?",
            params![u.owner],
        )?
        .col::<i64>(0)?
    } else {
        0
    };
    for key in &keys {
        if b.rules.get(key).is_some_and(|x| x.frozen) {
            stop!("freeze", "suspended", key)
        }
    }
    let history = if a == "funded"
        && keys
            .iter()
            .filter_map(|k| b.rules.get(k))
            .any(|x| x.trust_limits || x.price_tolerance_bps.is_some() || x.fee_tolerance.is_some())
    {
        let h = trust::history(db, r, &v["snapshot"]["beneficiary"])?;
        v["trust"] = json!(h);
        Some(h)
    } else {
        None
    };
    for key in keys {
        let Some(x) = b.rules.get(&key) else { continue };
        if let Some(days) = x.idle_days
            && !trust::active(db, &u.id, at, days)?
        {
            stop!("freeze", "inactive_agent", key)
        }
        if let Some(h) = &history {
            let why = if x.trust_limits && h.open_disputes > 0 {
                Some("active_supplier_dispute")
            } else if x.trust_limits && h.changed {
                Some("beneficiary_changed")
            } else if x.trust_limits && t.amount_pence > h.limit {
                Some("trust_limit")
            } else if x.price_tolerance_bps.is_some_and(|pct| {
                h.reference
                    .is_none_or(|base| trust::over(t.amount_pence, base, pct))
            }) {
                Some("price_review")
            } else if x
                .fee_tolerance
                .is_some_and(|cap| h.reference_fee.is_none_or(|base| t.fee_pence - base > cap))
            {
                Some("fee_review")
            } else {
                None
            };
            if let Some(why) = why {
                approval = Some(key.clone());
                v["alert"] = json!({"reason":why,"scope":key});
            }
        }
        if matches!(a, "funded" | "accepted" | "proposed") {
            if x.starts_at.is_some_and(|start| at < start) || x.ends_at.is_some_and(|end| at >= end)
            {
                stop!("deny", "outside_mandate", key)
            }
            if !within_schedule(x, at) {
                stop!("deny", "outside_schedule", key)
            }
        }
        minutes = minutes.min(x.review_minutes.unwrap_or(15));
        if money && !x.reviewers.is_empty() && t.amount_pence > x.review_above.unwrap_or(0) {
            for id in &x.reviewers {
                if !approvals::independent(db, &u.owner, owner, id)? {
                    stop!("deny", "reviewer_unavailable", key)
                }
                required.insert(id.clone());
            }
            approval = Some(key.clone());
        }
        let level = x.level.unwrap_or(5);
        if level < 2
            || (level == 2 && !matches!(a, "proposed" | "accepted" | "cancelled"))
            || (level < 5 && a == "disputed")
        {
            stop!("deny", "autonomy", key)
        }
        if x.blocked.contains(peer)
            || x.blocked.contains(owner)
            || (!x.allowed.is_empty() && !x.allowed.contains(peer) && !x.allowed.contains(owner))
        {
            stop!("deny", "counterparty", key)
        }
        if !x.categories.is_empty() && !x.categories.contains(&t.category) {
            stop!("deny", "category", key)
        }
        if x.order.is_some_and(|n| t.amount_pence > n) {
            stop!("deny", "order_limit", key)
        }
        if x.fee_bps
            .is_some_and(|n| t.fee_pence as i128 * 10000 > n as i128 * t.amount_pence as i128)
        {
            stop!("deny", "fee_limit", key)
        }
        if x.deadline && t.deadline.is_none() {
            stop!("deny", "deadline_required", key)
        }
        if x.verification
            && matches!(a, "proposed" | "accepted" | "funded" | "released")
            && t.verification.is_none()
        {
            verify = Some(key.clone())
        }
        if a == "released" && x.inspection.is_some_and(|n| at - last.at < n) {
            stop!("deny", "inspection_period", key)
        }
        if money && (level == 3 || x.approval.is_some_and(|n| t.amount_pence > n)) {
            approval = Some(key.clone())
        }
        if a == "funded" {
            let empty = Usage::default();
            let s = stats.get(&key).unwrap_or(&empty);
            let n = t.amount_pence as i128;
            if let Some(reason) = supplier_limit(x, s, n) {
                stop!("deny", reason, key)
            }
            if unusual(x, s, n) {
                approval = Some(key.clone());
                v["alert"] = json!({"reason":"unusual_amount","completed":s.completed,"average_pence":s.paid/s.completed,"scope":key});
            }
            for (cap, value, reason) in [
                (x.hourly, s.hour + n, "hourly"),
                (x.daily, s.day + n, "daily"),
                (x.monthly, s.month + n, "monthly"),
                (x.held, s.held + n, "held"),
                (x.velocity, s.count + 1, "velocity"),
                (x.split, s.same + n, "supplier_minute_limit"),
            ] {
                if cap.is_some_and(|limit| value > limit as i128) {
                    stop!("deny", reason, key)
                }
            }
            if x.reserve.is_some_and(|min| balance - t.amount_pence < min) {
                stop!("deny", "reserve", key)
            }
        }
    }
    if a == "funded" {
        #[cfg(target_arch = "wasm32")]
        {
            for name in ["payer", "beneficiary"] {
                let route = &v["snapshot"][name]["accounts"];
                if route["paused"] == true {
                    stop!("deny", "route_paused", name)
                }
                if route["expires_at"].as_i64().is_some_and(|end| at >= end) {
                    stop!("deny", "route_expired", name)
                }
                if route["limit_pence"].as_i64().is_some_and(|cap| t.amount_pence > cap) {
                    stop!("deny", "route_limit", name)
                }
            }
            let used: i64 = db
                .one("SELECT coalesce(sum(amount),0) FROM spend", &[])?
                .col(0)?;
            if t.amount_pence > db.ceiling() - used {
                stop!("deny", "budget_exceeded", "workspace")
            }
        }
        if balance < t.amount_pence {
            stop!("deny", "insufficient_funds", "account")
        }
        if let Err(e) = p
            .budget(db, &u.id, t.amount_pence)
            .and_then(|_| r.risk(db, at))
        {
            if e.0 != S::FORBIDDEN {
                return Err(e);
            }
            stop!("deny", e.1, "grant")
        }
    }
    if let Some(k) = verify {
        stop!("verification", "contract_required", k)
    }
    if a == "released"
        && t.verification.is_some()
        && !r.decision.as_ref().is_some_and(|d| d.failures.is_empty())
    {
        stop!("verification", "verification_required", "contract")
    }
    if let Some(k) = approval {
        v["decision"] = json!("approval");
        v["reason"] = json!("owner_required");
        v["scope"] = json!(k);
        if required.len() > 1 {
            v["membership_version"] = json!(approvals::membership(db, &u.owner)?);
            v["peer_version"] = json!(approvals::membership(db, owner)?);
        }
        v["required"] = json!(required);
        v["ttl"] = json!(minutes * 60);
    }
    Ok(v)
}
pub(super) fn enforce(db: &dyn Store, u: &User, r: &Record, a: &str) -> Result<()> {
    if u.policy.is_none() {
        return Ok(());
    }
    let v = evaluate(db, u, r, a, &book(db, &u.owner)?)?;
    approvals::log_decision(db, u, &v)?;
    let reason = v["reason"].as_str().unwrap_or_default();
    match v["decision"].as_str() {
        Some("allow") => Ok(()),
        Some("approval") => Err(Error(S::FORBIDDEN, "owner_required")),
        Some("verification") => Err(Error(S::CONFLICT, "verification_required")),
        Some("freeze") => Err(Error(S::FORBIDDEN, "policy_frozen")),
        _ => Err(match reason {
            "budget_exceeded" => Error(S::FORBIDDEN, "budget_exceeded"),
            "velocity_owner_review" => Error(S::FORBIDDEN, "velocity_owner_review"),
            "duplicate_owner_review" => Error(S::FORBIDDEN, "duplicate_owner_review"),
            "insufficient_funds" => Error(S::CONFLICT, "insufficient_funds"),
            _ => Error(S::FORBIDDEN, "policy_denied"),
        }),
    }
}

#[cfg(test)]
mod supplier_tests {
    use super::*;
    #[test]
    fn overnight() {
        let r = Rule {
            weekdays: vec![4],
            start_hour: Some(22),
            end_hour: Some(2),
            ..Rule::default()
        };
        // The Unix epoch was a Thursday.
        assert!(!within_schedule(&r, 21 * 3600));
        assert!(within_schedule(&r, 22 * 3600));
        assert!(within_schedule(&r, 25 * 3600));
        assert!(!within_schedule(&r, 26 * 3600));
        assert!(!within_schedule(&r, 46 * 3600));
    }
    #[test]
    fn supplier_thresholds() {
        let mut r = Rule {
            new_supplier: Some(500),
            supplier_held: Some(700),
            monthly: Some(3000),
            supplier_percent: Some(25),
            unusual_percent: Some(200),
            dispute_stop: Some(2),
            ..Rule::default()
        };
        let mut s = Usage {
            supplier_open: 200,
            ..Usage::default()
        };
        assert_eq!(supplier_limit(&r, &s, 300), None);
        assert_eq!(supplier_limit(&r, &s, 301), Some("new_supplier_limit"));
        s.completed = 3;
        s.paid = 600;
        assert!(!unusual(&r, &s, 400));
        assert!(unusual(&r, &s, 401));
        assert_eq!(supplier_limit(&r, &s, 501), Some("supplier_exposure"));
        s.supplier_month = 350;
        assert_eq!(supplier_limit(&r, &s, 400), None);
        assert_eq!(supplier_limit(&r, &s, 401), Some("supplier_concentration"));
        s.disputes = 2;
        assert_eq!(supplier_limit(&r, &s, 1), Some("supplier_disputes"));
        r.unusual_percent = None;
        assert!(!unusual(&r, &s, 500));
    }
}
