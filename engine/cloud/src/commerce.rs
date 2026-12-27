//! Sandbox-only accounting. The journal owns cash movements. Statements never debit escrow.
use super::*;
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Plan {
    plan: String,
    payer: String,
    monthly: i64,
    included: i64,
    overage: i64,
    cost: i64,
    threshold: i64,
    discounted_bps: i64,
}
impl Default for Plan {
    fn default() -> Self {
        Self {
            plan: "developer".into(),
            payer: "seller".into(),
            monthly: 0,
            included: 100,
            overage: 0,
            cost: 0,
            threshold: 0,
            discounted_bps: 50,
        }
    }
}
impl Plan {
    fn validate(&self) -> Result<()> {
        ensure(
            matches!(self.payer.as_str(), "buyer" | "seller" | "split")
                && (0..=1000000).contains(&self.monthly)
                && (0..=100).contains(&self.included)
                && (0..=10000).contains(&self.overage)
                && (0..=10000).contains(&self.cost)
                && match self.plan.as_str() {
                    "developer" => {
                        self.monthly == 0
                            && self.included == 100
                            && self.overage == 0
                            && self.threshold == 0
                            && self.discounted_bps == 50
                    }
                    "business" => self.threshold == 0 && self.discounted_bps == 50,
                    "enterprise" => {
                        (1..=99).contains(&self.threshold)
                            && (1..=50).contains(&self.discounted_bps)
                    }
                    _ => false,
                },
            BAD,
        )
    }
}
fn month(db: &dyn Store) -> Result<String> {
    db.one("SELECT strftime('%Y-%m',?,'unixepoch')", params![now(db)?])?
        .col(0)
}
fn settings(db: &dyn Store) -> Result<(i64, Plan)> {
    if let Some(row) = db
        .rows(
            "SELECT seq,details FROM log WHERE action='billing_config' ORDER BY seq DESC LIMIT 1",
            &[],
        )?
        .first()
    {
        Ok((row.col(0)?, serde_json::from_str(&row.col::<String>(1)?)?))
    } else {
        Ok((0, Plan::default()))
    }
}
pub fn quote(db: &dyn Store, price: i64) -> Result<Value> {
    ensure((1..=db.ceiling()).contains(&price), BAD)?;
    let (_, p) = settings(db)?;
    let count:i64=db.one("SELECT count(*) FROM log WHERE action IN ('released','resolve_release') AND strftime('%Y-%m',at,'unixepoch')=?",params![month(db)?])?.col(0)?;
    let rate = if p.plan == "enterprise" && count >= p.threshold {
        p.discounted_bps
    } else {
        50
    };
    let fee = if rate == 50 {
        sandbox_fee(price)
    } else {
        (price * rate + 5000) / 10000
    };
    let buyer = match p.payer.as_str() {
        "buyer" => fee,
        "split" => fee / 2,
        _ => 0,
    };
    Ok(
        json!({"price_pence":price,"payer":p.payer,"rate_bps":rate,"fee_pence":fee,"buyer_fee_pence":buyer,"seller_fee_pence":fee-buyer,"buyer_total_pence":price+buyer,"seller_net_pence":price+buyer-fee}),
    )
}
fn stored(db: &dyn Store, id: &str) -> Result<Option<Value>> {
    db.rows(
        "SELECT details FROM log WHERE target=? AND action='price_locked' LIMIT 1",
        params![id],
    )?
    .first()
    .map(|row| Ok(serde_json::from_str(&row.col::<String>(0)?)?))
    .transpose()
}
pub fn proposal(db: &dyn Store, id: &str, body: &Value) -> Result<(Value, Option<Value>)> {
    let mut pending = None;
    let mut data = body.clone();
    let amount = body["amount_pence"].as_i64().ok_or(BAD)?;
    let cap = data.as_object_mut().ok_or(BAD)?.remove("max_total_pence");
    let existing = db.rows(
        "SELECT coalesce(json_extract(record,'$.terms.fee_pence'),0) FROM agreements WHERE id=?",
        params![id],
    )?;
    let (gross, fee) = if let Some(row) = existing.first() {
        if let Some(q) = stored(db, id)? {
            ensure(q["price_pence"] == amount, CONFLICT)?;
            (
                q["buyer_total_pence"].as_i64().ok_or(CONFLICT)?,
                row.col::<i64>(0)?,
            )
        } else {
            (amount, row.col(0)?)
        }
    } else {
        ensure(
            db.one("SELECT count(*) FROM agreements", &[])?
                .col::<i64>(0)?
                < 100,
            Error(S::TOO_MANY_REQUESTS, "sandbox_capacity"),
        )?;
        let q = quote(db, amount)?;
        pending = Some(q.clone());
        (
            q["buyer_total_pence"].as_i64().ok_or(BAD)?,
            q["fee_pence"].as_i64().ok_or(BAD)?,
        )
    };
    let limit = match cap {
        Some(v) => v.as_i64().ok_or(BAD)?,
        None => amount,
    };
    ensure(
        gross <= limit && gross <= db.ceiling(),
        Error(S::CONFLICT, "buyer_total_exceeds_limit"),
    )?;
    if fee > 0
        && db
            .rows("SELECT id FROM principals WHERE id='platform'", &[])?
            .is_empty()
    {
        issue(db, "platform", "platform", "owner", None, 0)?;
    }
    data["amount_pence"] = json!(gross);
    data["fee_pence"] = json!(fee);
    Ok((data, pending))
}
pub fn attach(db: &dyn Store, id: &str, mut result: Value) -> Result<Value> {
    if let Some(q) = stored(db, id)? {
        result["pricing"] = q;
    }
    Ok(result)
}

#[derive(Default, Serialize)]
struct Statement {
    period: String,
    plan: String,
    closed: bool,
    releases: i64,
    volume: i64,
    fees: i64,
    subscription: i64,
    usage: i64,
    costs: i64,
    invoice_total: i64,
    revenue: i64,
    margin: i64,
    lines: Vec<Value>,
}
// Replay immutable entries in sequence order. The first release pins that month's
// subscription and allowance. Months without a release have no invoice.
pub fn report(db: &dyn Store, body: &Value) -> Result<Value> {
    let (mut revision, mut config) = settings(db)?;
    if let Some(v) = body.get("config") {
        ensure(body["revision"] == revision, CONFLICT)?;
        let next: Plan = serde_json::from_value(v.clone())?;
        next.validate()?;
        if next != config {
            audit(db, "workspace", "workspace", "billing_config", json!(next))?;
            (revision, config) = settings(db)?;
        }
    }
    let current = month(db)?;
    let mut periods = BTreeMap::<String, (Statement, Plan)>::new();
    let mut policy = Plan::default();
    let mut total = 0;
    let mut seller_net = 0;
    // Only the last config preceding each completed release is relevant.
    let rows=db.rows("SELECT l.seq,l.target,strftime('%Y-%m',l.at,'unixepoch'),j.pence,coalesce(f.pence,0),
 (SELECT details FROM log c WHERE c.action='billing_config' AND c.seq<l.seq ORDER BY c.seq DESC LIMIT 1)
 FROM log l JOIN journal j ON j.seq=l.seq LEFT JOIN log fl ON fl.target=l.target AND fl.action='platform_fee'
 LEFT JOIN journal f ON f.seq=fl.seq WHERE l.action IN ('released','resolve_release') ORDER BY l.seq",&[])?;
    for row in rows {
        let seq: i64 = row.col(0)?;
        let id: String = row.col(1)?;
        let period: String = row.col(2)?;
        let net: i64 = row.col(3)?;
        let fee: i64 = row.col(4)?;
        if let Some(raw) = row.col::<Option<String>>(5)? {
            policy = serde_json::from_str(&raw)?;
        }
        let (s, contract) = periods.entry(period.clone()).or_insert_with(|| {
            (
                Statement {
                    period: period.clone(),
                    closed: period < current,
                    plan: policy.plan.clone(),
                    subscription: policy.monthly,
                    ..Default::default()
                },
                policy.clone(),
            )
        });
        s.releases += 1;
        let usage = if s.releases > contract.included {
            contract.overage
        } else {
            0
        };
        s.usage += usage;
        s.volume += net + fee;
        s.fees += fee;
        s.costs += policy.cost;
        s.invoice_total = s.subscription + s.usage;
        s.revenue = s.invoice_total + s.fees;
        s.margin = s.revenue - s.costs;
        s.lines.push(json!({"seq":seq,"order":id,"gross":net+fee,"net":net,"fee":fee,"usage":usage,"cost":policy.cost,"margin":fee+usage-policy.cost}));
        total += fee;
        seller_net += net;
    }
    let ledger: i64 = db
        .one(
            "SELECT coalesce(sum(balance),0) FROM principals WHERE id='platform'",
            &[],
        )?
        .col(0)?;
    ensure(total == ledger, CONFLICT)?;
    let statements: Vec<_> = periods.into_values().rev().map(|(s, _)| s).collect();
    Ok(
        json!({"sandbox":true,"currency":"GBP","period":current,"revision":revision,"config":config,"collected":total,"seller_net":seller_net,"statements":statements}),
    )
}
