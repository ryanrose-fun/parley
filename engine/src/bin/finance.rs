//! Private Parley sandbox billing desk. No network, bank credentials or payment APIs.
use parley::{Result, check};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, env, fs, path::PathBuf};
use time::OffsetDateTime;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Line {
    seq: i64,
    order: String,
    gross: i64,
    net: i64,
    fee: i64,
    usage: i64,
    cost: i64,
    margin: i64,
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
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
    lines: Vec<Line>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    schema: String,
    sandbox: bool,
    currency: String,
    workspace: String,
    period: String,
    collected: i64,
    seller_net: i64,
    statements: Vec<Statement>,
}
fn period(s: &str) -> bool {
    s.len() == 7
        && s.as_bytes()[4] == b'-'
        && s.bytes()
            .enumerate()
            .all(|(i, c)| i == 4 || c.is_ascii_digit())
        && matches!(s[5..].parse::<u8>(), Ok(1..=12))
}
fn label(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_".contains(&c))
}
fn month(t: i64) -> Result<String> {
    let d = OffsetDateTime::from_unix_timestamp(t)?;
    Ok(format!("{:04}-{:02}", d.year(), d.month() as u8))
}
impl Export {
    fn validate(&self, now: i64) -> Result<()> {
        check(
            self.sandbox
                && self.schema == "parley-finance-1"
                && self.currency == "GBP"
                && self.workspace.len() == 32
                && self
                    .workspace
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "expected a sandbox GBP workspace export",
        )?;
        check(
            period(&self.period) && self.period <= month(now)? && self.statements.len() <= 100,
            "invalid reporting period",
        )?;
        let (mut ids, mut seqs, mut months) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let (mut fees, mut net) = (0, 0);
        for s in &self.statements {
            check(
                period(&s.period)
                    && s.period <= self.period
                    && s.closed == (s.period < self.period)
                    && months.insert(&s.period),
                "bad statement period or close flag",
            )?;
            check(
                matches!(s.plan.as_str(), "developer" | "business" | "enterprise")
                    && (0..=1_000_000).contains(&s.subscription)
                    && !s.lines.is_empty()
                    && s.lines.len() <= 100,
                "invalid plan or release count",
            )?;
            let (mut volume, mut fee, mut cost, mut usage, mut last) = (0, 0, 0, 0, 0);
            for l in &s.lines {
                check(
                    label(&l.order) && ids.insert(&l.order) && seqs.insert(l.seq) && l.seq > last,
                    "duplicate or invalid order / journal",
                )?;
                last = l.seq;
                check(
                    (1..=10000).contains(&l.gross)
                        && (0..=(l.gross + 100) / 200).contains(&l.fee)
                        && l.net == l.gross - l.fee
                        && (0..=10000).contains(&l.cost)
                        && (0..=10000).contains(&l.usage)
                        && l.margin == l.fee + l.usage - l.cost,
                    "line failed reconciliation",
                )?;
                volume += l.gross;
                fee += l.fee;
                usage += l.usage;
                cost += l.cost;
            }
            let billed = s.subscription + usage;
            check(
                s.releases == s.lines.len() as i64
                    && s.volume == volume
                    && s.fees == fee
                    && s.usage == usage
                    && s.costs == cost
                    && s.invoice_total == billed
                    && s.revenue == billed + fee
                    && s.margin == billed + fee - cost
                    && (s.plan != "developer" || billed == 0),
                "statement failed reconciliation",
            )?;
            fees += fee;
            net += volume - fee;
        }
        check(
            ids.len() <= 100 && fees == self.collected && net == self.seller_net,
            "workspace journal totals do not match",
        )
    }
}
fn setup(db: &Connection) -> Result<()> {
    db.execute_batch("PRAGMA foreign_keys=ON;
 CREATE TABLE IF NOT EXISTS snapshots(n INTEGER PRIMARY KEY, workspace TEXT, period TEXT, data TEXT, at INTEGER);
 CREATE INDEX IF NOT EXISTS by_month ON snapshots(workspace,period,n);
 CREATE VIEW IF NOT EXISTS latest AS SELECT * FROM snapshots WHERE n IN(SELECT max(n) FROM snapshots GROUP BY workspace,period);
 CREATE TABLE IF NOT EXISTS invoices(id TEXT PRIMARY KEY,snapshot INTEGER UNIQUE REFERENCES snapshots(n),issued INTEGER,due INTEGER,bps INTEGER,tax INTEGER,total INTEGER);
 CREATE TABLE IF NOT EXISTS events(reference TEXT PRIMARY KEY, invoice TEXT REFERENCES invoices(id),kind TEXT,amount INTEGER,at INTEGER);")?;
    for name in ["snapshots", "invoices", "events"] {
        for op in ["UPDATE", "DELETE"] {
            db.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS {name}_{op} BEFORE {op} ON {name} BEGIN SELECT RAISE(ABORT,'append only'); END;"))?;
        }
    }
    Ok(())
}
fn import(db: &Connection, e: &Export, now: i64) -> Result<Value> {
    e.validate(now)?;
    let mut added = 0;
    let mut prior = db.prepare("SELECT period,data FROM latest WHERE workspace=?")?;
    let mut rows = prior.query([&e.workspace])?;
    while let Some(r) = rows.next()? {
        let key: String = r.get(0)?;
        let prev: Statement = serde_json::from_str(&r.get::<_, String>(1)?)?;
        let next = e
            .statements
            .iter()
            .find(|s| s.period == key)
            .ok_or("incomplete workspace history")?;
        check(
            next == &prev
                || (!prev.closed
                    && next.plan == prev.plan
                    && next.subscription == prev.subscription
                    && next.lines.starts_with(&prev.lines)),
            "stale export or changed history",
        )?;
    }
    for s in &e.statements {
        let data = serde_json::to_string(s)?;
        added+=db.execute("INSERT INTO snapshots(workspace,period,data,at) SELECT ?1,?2,?3,?4 WHERE NOT EXISTS(SELECT 1 FROM latest WHERE workspace=?1 AND period=?2 AND data=?3)",params![e.workspace,s.period,data,now])?;
    }
    Ok(json!({"snapshots_added":added,"workspace":e.workspace}))
}
fn invoice_id(w: &str, p: &str) -> String {
    format!("sim-{w}-{p}")
}
fn issue(db: &Connection, id: &str, bps: i64, days: i64, now: i64) -> Result<Value> {
    check(
        (0..=10000).contains(&bps) && (1..=365).contains(&days),
        "tax must be 0..10000 bps and payment terms 1..365 days",
    )?;
    let (n, data): (i64, String) = db.query_row(
        "SELECT n,data FROM latest WHERE 'sim-'||workspace||'-'||period=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let s: Statement = serde_json::from_str(&data)?;
    check(
        s.closed && s.invoice_total > 0,
        "requires a closed month with positive subscription or usage charges",
    )?;
    let tax = (s.invoice_total * bps + 5000) / 10000;
    let total = s.invoice_total + tax;
    db.execute(
        "INSERT OR IGNORE INTO invoices VALUES(?,?,?,?,?,?,?)",
        params![id, n, now, now + days * 86400, bps, tax, total],
    )?;
    let (issued, due, rate): (i64, i64, i64) = db.query_row(
        "SELECT issued,due,bps FROM invoices WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    check(
        rate == bps && due - issued == days * 86400,
        "invoice terms already locked",
    )?;
    Ok(
        json!({"invoice":id,"issued":issued,"due":due,"subtotal":s.invoice_total,"tax":tax,"total":total,"fees_already_collected":s.fees}),
    )
}
fn post(
    db: &Connection,
    id: &str,
    kind: &str,
    amount: i64,
    reference: &str,
    now: i64,
) -> Result<Value> {
    check(
        matches!(kind, "pay" | "credit") && amount > 0 && label(reference),
        "invalid event or reference",
    )?;
    let previous: Option<(String, String, i64)> = db
        .query_row(
            "SELECT invoice,kind,amount FROM events WHERE reference=?",
            [reference],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let due:i64=db.query_row("SELECT total-coalesce((SELECT sum(amount) FROM events WHERE invoice=?1),0) FROM invoices WHERE id=?1",[id],|r|r.get(0))?;
    if let Some((i, k, a)) = previous {
        check(
            i == id && k == kind && a == amount,
            "reference already used with different details",
        )?;
        return Ok(json!({"duplicate":true,"outstanding":due}));
    }
    check(amount <= due, "amount exceeds outstanding balance")?;
    db.execute(
        "INSERT INTO events VALUES(?,?,?,?,?)",
        params![reference, id, kind, amount, now],
    )?;
    Ok(json!({"invoice":id,"kind":kind,"outstanding":due-amount}))
}
fn report(db: &Connection, filter: &str, now: i64) -> Result<Value> {
    check(filter == "all" || period(filter), "use all or YYYY-MM")?;
    let mut q=db.prepare("SELECT workspace,period,data,i.total,i.due,i.tax,
 coalesce((SELECT sum(amount) FROM events WHERE invoice=i.id AND kind='pay'),0),
 coalesce((SELECT sum(amount) FROM events WHERE invoice=i.id AND kind='credit'),0)
 FROM latest LEFT JOIN invoices i ON i.snapshot=latest.n WHERE ?1='all' OR period=?1 ORDER BY period DESC,workspace")?;
    let mut rows = q.query([filter])?;
    let mut invoices = vec![];
    let mut workspaces = BTreeSet::new();
    let mut totals = [0i64; 12];
    while let Some(r) = rows.next()? {
        let w: String = r.get(0)?;
        let s: Statement = serde_json::from_str(&r.get::<_, String>(2)?)?;
        let total: Option<i64> = r.get(3)?;
        let due: Option<i64> = r.get(4)?;
        let tax = r.get::<_, Option<i64>>(5)?.unwrap_or(0);
        let paid: i64 = r.get(6)?;
        let credit: i64 = r.get(7)?;
        let outstanding = total.unwrap_or(0) - paid - credit;
        let late = due.is_some_and(|t| t < now) && outstanding > 0;
        let status = if !s.closed {
            "provisional"
        } else if s.invoice_total == 0 {
            "no_charge"
        } else if total.is_none() {
            "ready"
        } else if outstanding == 0 {
            "settled"
        } else if late {
            "overdue"
        } else if paid + credit > 0 {
            "partial"
        } else {
            "issued"
        };
        check(
            outstanding >= 0 && total.is_none_or(|v| v == s.invoice_total + tax),
            "invoice discrepancy",
        )?;
        for (dst, amount) in totals.iter_mut().zip([
            s.volume,
            s.fees,
            s.invoice_total,
            s.costs,
            s.revenue,
            s.margin,
            tax,
            paid,
            credit,
            outstanding,
            if late { outstanding } else { 0 },
            s.releases,
        ]) {
            *dst = dst.checked_add(amount).ok_or("report overflow")?;
        }
        invoices.push(json!({"id":invoice_id(&w,&s.period),"status":status,"plan":s.plan,"period":s.period,"workspace":w,"volume":s.volume,"fees":s.fees,"subscription":s.subscription,"usage":s.usage,"costs":s.costs,"margin_before_credits":s.margin,"subtotal":s.invoice_total,"tax":tax,"total":total,"paid":paid,"credited":credit,"outstanding":outstanding,"due":due,"days_late":if late{1+(now-due.unwrap())/86400}else{0}}));
        workspaces.insert(w);
    }
    let [
        volume,
        fees,
        subtotal,
        costs,
        revenue,
        margin,
        tax,
        paid,
        credits,
        outstanding,
        overdue,
        releases,
    ] = totals;
    Ok(
        json!({"workspaces":workspaces.len(),"period":filter,"releases":releases,"funded_on_releases":volume,"collected_fees":fees,"subscriptions_and_usage":subtotal,"estimated_costs":costs,"revenue_before_credits":revenue,"margin_before_credits":margin,"invoice_tax":tax,"payments":paid,"credits_including_tax":credits,"outstanding":outstanding,"overdue":overdue,"statements":invoices}),
    )
}
fn audit(db: &Connection, id: &str) -> Result<Value> {
    let mut q = db.prepare(
        "SELECT n,at,data FROM snapshots WHERE 'sim-'||workspace||'-'||period=? ORDER BY n",
    )?;
    let versions = q
        .query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .map(|r| -> Result<Value> {
            let (n, at, data) = r?;
            Ok(json!({"revision":n,"at":at,"statement":serde_json::from_str::<Statement>(&data)?}))
        })
        .collect::<Result<Vec<_>>>()?;
    check(!versions.is_empty(), "unknown statement")?;
    let terms=db.query_row("SELECT issued,due,bps,tax,total FROM invoices WHERE id=?",[id],|r|Ok(json!({"issued":r.get::<_,i64>(0)?,"due":r.get::<_,i64>(1)?,"tax_bps":r.get::<_,i64>(2)?,"tax":r.get::<_,i64>(3)?,"total":r.get::<_,i64>(4)?}))).optional()?;
    let mut q =
        db.prepare("SELECT at,kind,amount,reference FROM events WHERE invoice=? ORDER BY rowid")?;
    let events=q.query_map([id],|r|Ok(json!({"at":r.get::<_,i64>(0)?,"kind":r.get::<_,String>(1)?,"amount":r.get::<_,i64>(2)?,"reference":r.get::<_,String>(3)?})))?.collect::<rusqlite::Result<Vec<Value>>>()?;
    Ok(json!({"id":id,"versions":versions,"invoice":terms,"events":events}))
}
fn csv(report: &Value) -> String {
    let columns = "id,period,plan,status,volume,fees,subscription,usage,costs,margin_before_credits,tax,paid,credited,outstanding,days_late";
    let mut result = format!("sandbox,{columns}\n");
    for row in report["statements"].as_array().unwrap() {
        result.push_str("true");
        for key in columns.split(',') {
            result.push(',');
            result.push_str(
                &row[key]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| row[key].to_string()),
            );
        }
        result.push('\n');
    }
    result
}
fn sample(w: &str) -> Export {
    serde_json::from_value(json!({
 "schema":"parley-finance-1","workspace":w.repeat(32),"period":"2025-01","sandbox":true,"currency":"GBP","collected":3,"seller_net":497,
 "statements":[{"period":"2024-12","plan":"business","closed":true,"releases":1,"volume":500,"fees":3,"subscription":100,"usage":2,"costs":1,"invoice_total":102,"revenue":105,"margin":104,
 "lines":[{"seq":7,"order":"cake","gross":500,"net":497,"fee":3,"usage":2,"cost":1,"margin":4}]}]})).unwrap()
}

fn demo() -> Result<()> {
    let db = Connection::open_in_memory()?;
    setup(&db)?;
    let now = 1_735_689_600;
    let e = sample("a");
    import(&db, &e, now)?;
    let id = invoice_id(&e.workspace, "2024-12");
    issue(&db, &id, 0, 7, now)?;
    post(&db, &id, "pay", 50, "initial", now)?;
    let late = report(&db, "all", now + 86400 * 8)?;
    post(&db, &id, "credit", 2, "usage-credit", now + 86400 * 8)?;
    post(&db, &id, "pay", 50, "final", now + 86400 * 9)?;
    let summary = report(&db, "all", now + 86400 * 9)?;
    println!("Parley | in-memory sandbox | simulated GBP pence");
    println!(
        "Order 500p / seller 497p / collected fee {}p",
        summary["collected_fees"]
    );
    println!(
        "Subscription + usage {}p / overdue on day 8 {}p",
        summary["subscriptions_and_usage"], late["overdue"]
    );
    println!(
        "Payments {}p / credit {}p / outstanding {}p",
        summary["payments"], summary["credits_including_tax"], summary["outstanding"]
    );
    Ok(())
}
const HELP: &str = "Parley finance | simulated GBP pence only
finance demo (in memory only)
finance import FILE
finance report [YYYY-MM]
finance csv [YYYY-MM]
finance issue ID TAX_BPS DAYS
finance pay ID PENCE REFERENCE
finance credit ID PENCE REFERENCE
finance audit ID
Use PARLEY_FINANCE_DIR to isolate local workspaces.";
fn main() -> Result<()> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" {
        println!("{HELP}");
        return Ok(());
    }
    if args == ["demo"] {
        return demo();
    }
    let root = env::var_os("PARLEY_FINANCE_DIR")
        .map(PathBuf::from)
        .or_else(|| env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("ParleyFinance")))
        .ok_or("set PARLEY_FINANCE_DIR")?;
    check(root.is_absolute(), "use an absolute local directory")?;
    fs::create_dir_all(&root)?;
    let mut db = Connection::open(root.join("sandbox.sqlite"))?;
    setup(&db)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let cmd = args.remove(0);
    let data = match (cmd.as_str(), args.as_slice()) {
        ("import", [file]) => {
            check(fs::metadata(file)?.len() <= 1048576, "export too large")?;
            let raw = fs::read_to_string(file)?;
            import(
                &tx,
                &serde_json::from_str(raw.trim_start_matches('\u{feff}'))?,
                now,
            )?
        }
        ("report" | "csv", []) => report(&tx, "all", now)?,
        ("report" | "csv", [filter]) => report(&tx, filter, now)?,
        ("issue", [id, tax, days]) => issue(&tx, id, tax.parse()?, days.parse()?, now)?,
        ("pay" | "credit", [id, amount, reference]) => {
            post(&tx, id, &cmd, amount.parse()?, reference, now)?
        }
        ("audit", [id]) => audit(&tx, id)?,
        _ => return Err(HELP.into()),
    };
    tx.commit()?;
    if cmd == "csv" {
        print!("{}", csv(&data))
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"sandbox":true,"currency":"GBP","units":"pence","data":data})
            )?
        )
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1_735_689_600;
    fn database() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        setup(&db)?;
        Ok(db)
    }
    #[test]
    fn reject_unsafe_or_inconsistent_reports() -> Result<()> {
        let mut e = sample("a");
        e.sandbox = false;
        assert!(e.validate(NOW).is_err());
        e.sandbox = true;
        e.currency = "USD".into();
        assert!(e.validate(NOW).is_err());
        e.currency = "GBP".into();
        e.statements[0].lines[0].net = 500;
        assert!(e.validate(NOW).is_err());
        let mut e = sample("b");
        e.collected = 4;
        assert!(e.validate(NOW).is_err());
        assert!(!period("2024-13"));
        assert!(!period("2024-00"));
        Ok(())
    }
    #[test]
    fn close_once_and_freeze_history() -> Result<()> {
        let db = database()?;
        let mut e = sample("b");
        let id = invoice_id(&e.workspace, "2024-12");
        e.period = "2024-12".into();
        e.statements[0].closed = false;
        import(&db, &e, NOW)?;
        assert!(issue(&db, &id, 0, 30, NOW).is_err());
        let mut closed = sample("b");
        import(&db, &closed, NOW)?;
        assert_eq!(import(&db, &closed, NOW)?["snapshots_added"], 0);
        assert!(import(&db, &e, NOW).is_err());
        closed.statements[0].lines[0].order = "changed".into();
        assert!(import(&db, &closed, NOW).is_err());
        assert_eq!(audit(&db, &id)?["versions"].as_array().unwrap().len(), 2);
        assert!(db.execute("DELETE FROM snapshots", []).is_err());
        Ok(())
    }
    #[test]
    fn invoices_and_collections_are_separate_from_escrow() -> Result<()> {
        let db = database()?;
        let a = sample("a");
        let b = sample("b");
        import(&db, &a, NOW)?;
        import(&db, &b, NOW)?;
        let id = invoice_id(&a.workspace, "2024-12");
        let first = issue(&db, &id, 2000, 7, NOW)?;
        assert_eq!(first["total"], 122);
        assert_eq!(issue(&db, &id, 2000, 7, NOW + 1)?, first);
        assert!(issue(&db, &id, 0, 7, NOW).is_err());
        post(&db, &id, "pay", 80, "p-1", NOW)?;
        assert_eq!(post(&db, &id, "pay", 80, "p-1", NOW)?["duplicate"], true);
        assert!(post(&db, &id, "pay", 81, "p-1", NOW).is_err());
        assert!(post(&db, &id, "credit", 43, "c-1", NOW).is_err());
        let report1 = report(&db, "2024-12", NOW + 86400 * 8)?;
        assert_eq!(report1["overdue"], 42);
        assert_eq!(report1["workspaces"], 2);
        assert_eq!(report1["collected_fees"], 6);
        assert_eq!(report1["revenue_before_credits"], 210);
        assert_eq!(csv(&report1).lines().count(), 3);
        post(&db, &id, "credit", 42, "c-1", NOW + 86400 * 9)?;
        assert_eq!(report(&db, "all", NOW + 86400 * 10)?["outstanding"], 0);
        assert_eq!(audit(&db, &id)?["events"].as_array().unwrap().len(), 2);
        Ok(())
    }
}
