//! Sandbox-only product features. No payment credentials or provider requests.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub action: String,
    pub revision: i64,
}

pub fn billing(db: &dyn Store, user: &User, change: Option<Change>) -> Result<Value> {
    ensure(user.role == "owner", DENIED)?;
    let kind = db
        .one("SELECT kind FROM customers WHERE id=?", params![user.id])?
        .col::<String>(0)?;
    ensure(kind == "business", DENIED)?;
    let row=db.rows("SELECT action,details FROM log WHERE target=? AND action='subscription' ORDER BY seq DESC LIMIT 1",params![user.id])?.pop();
    let mut state: Value = if let Some(r) = row {
        serde_json::from_str(&r.col::<String>(1)?)?
    } else {
        json!({"plan":"Starter","revision":0,"cancel":false,"period":0,"through":null})
    };
    let at = now(db)?;
    if let Some(change) = change {
        ensure(state["revision"] == change.revision, CONFLICT)?;
        let paid = state["plan"] == "Business";
        let cancelled = state["cancel"] == true;
        let mut invoice = false;
        match change.action.as_str() {
            "subscribe" if !paid => {
                state["plan"] = json!("Business");
                invoice = true;
            }
            "cancel" if paid && !cancelled => state["cancel"] = json!(true),
            "resume" if paid && cancelled => state["cancel"] = json!(false),
            "advance" if paid && cancelled => {
                state["plan"] = json!("Starter");
                state["cancel"] = json!(false);
                state["through"] = Value::Null;
            }
            "advance" if paid => invoice = true,
            _ => return Err(CONFLICT),
        }
        if invoice {
            let start = state["through"].as_i64().unwrap_or(at).max(at);
            let through = start + 30 * 86400;
            let number = state["period"].as_i64().ok_or(BAD)? + 1;
            state["period"] = json!(number);
            state["through"] = json!(through);
            audit(
                db,
                &user.id,
                &user.id,
                "sandbox_invoice",
                json!({"number":number,"amount_pence":2900,"currency":"GBP","start":start,"through":through,"status":"simulated","plan":"Business"}),
            )?;
        }
        state["revision"] = json!(change.revision + 1);
        state["last_action"] = json!(change.action);
        audit(db, &user.id, &user.id, "subscription", state.clone())?;
    }
    let mut invoices = vec![];
    for r in db.rows(
        "SELECT details FROM log WHERE target=? AND action='sandbox_invoice' ORDER BY seq DESC",
        params![user.id],
    )? {
        invoices.push(serde_json::from_str::<Value>(&r.col::<String>(0)?)?);
    }
    Ok(json!({"sandbox":true,"state":state,"invoices":invoices,"price_pence":2900}))
}

const GATES: [(&str, &str); 8] = [
    ("entity", "Operating entity and signing authority"),
    ("scope", "Independent regulatory scope review"),
    ("partner", "Written partner acceptance and funds flow"),
    (
        "funds",
        "Reconciliation, safeguarding and insolvency review",
    ),
    (
        "controls",
        "Customer checks, fraud controls and incident response",
    ),
    ("privacy", "Privacy, retention and security assessment"),
    (
        "support",
        "Dispute handling, complaints and support ownership",
    ),
    ("pricing", "Pricing, unit economics and customer terms"),
];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    item: String,
    reference: String,
}
pub fn readiness(db: &dyn Store, user: &User, review: Option<Review>) -> Result<Value> {
    ensure(user.role == "operator", DENIED)?;
    if let Some(v) = review {
        ensure(
            GATES.iter().any(|g| g.0 == v.item)
                && v.reference.len() <= 200
                && !v.reference.chars().any(char::is_control),
            BAD,
        )?;
        audit(
            db,
            &user.id,
            &v.item,
            "readiness_note",
            json!({"reference":v.reference.trim()}),
        )?;
    }
    let mut items = vec![];
    for (id, title) in GATES {
        let r=db.rows("SELECT at,details FROM log WHERE target=? AND action='readiness_note' ORDER BY seq DESC LIMIT 1",params![id])?.pop();
        let mut item = json!({"id":id,"title":title,"reference":""});
        if let Some(r) = r {
            item["at"] = json!(r.col::<i64>(0)?);
            item["reference"] =
                serde_json::from_str::<Value>(&r.col::<String>(1)?)?["reference"].clone();
        }
        items.push(item);
    }
    let businesses = db
        .one("SELECT count(*) FROM customers WHERE kind='business'", &[])?
        .col::<i64>(0)?;
    let invoices = db
        .one(
            "SELECT count(*) FROM log WHERE action='sandbox_invoice'",
            &[],
        )?
        .col::<i64>(0)?;
    Ok(
        json!({"live_enabled":false,"decision":"NO-GO","items":items,"businesses":businesses,"invoices":invoices}),
    )
}

pub fn agents(db: &dyn Store, user: &User) -> Result<Value> {
    ensure(user.role == "owner", DENIED)?;
    let at = now(db)?;
    let day = at - at % 86400;
    let month = day
        - (time::OffsetDateTime::from_unix_timestamp(at)
            .map_err(internal)?
            .day() as i64
            - 1)
            * 86400;
    let mut agents = vec![];
    for r in db.rows("SELECT p.id,p.policy,p.digest IS NOT NULL,CAST(coalesce(sum(s.amount) FILTER(WHERE s.at>=?),0) AS BIGINT),CAST(coalesce(sum(s.amount) FILTER(WHERE s.at>=?),0) AS BIGINT),CAST(coalesce(sum(s.amount),0) AS BIGINT),count(s.deal) FROM principals p LEFT JOIN spend s ON p.id=s.agent WHERE p.owner=? AND p.role='agent' GROUP BY p.id,p.policy,p.digest ORDER BY p.id",params![day,month,user.id])?{
        let policy:Policy=serde_json::from_str(&r.col::<String>(1)?)?;
        let enabled=r.col::<bool>(2)?;
        agents.push(json!({"id":r.col::<String>(0)?,"policy":policy,"active":enabled&&policy.expires_at>at,"revoked":!enabled,"daily":r.col::<i64>(3)?,"monthly":r.col::<i64>(4)?,"total":r.col::<i64>(5)?,"orders":r.col::<i64>(6)?}));
    }
    Ok(json!(agents))
}

include!("timeline.rs");
