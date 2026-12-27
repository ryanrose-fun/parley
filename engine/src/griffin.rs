//! Explicit operator-only mirror of individual journal transfers into Griffin test-mode.
//! The service never imports this module or spawns this program.
use reqwest::{blocking::Client, redirect::Policy};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    organization: String,
    holding: String,
    owners: BTreeMap<String, String>,
}
#[derive(Serialize)]
struct Transfer {
    seq: i64,
    organization: String,
    source: String,
    destination: String,
    amount: String,
    reference: String,
}
fn check(ok: bool, msg: &'static str) -> Result<()> {
    if !ok {
        return Err(msg.into());
    }
    Ok(())
}
fn path(s: &str, prefix: &str) -> Result<()> {
    let id = s.strip_prefix(prefix).ok_or("unexpected provider path")?;
    check(
        (3..=128).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            && !id.contains(".."),
        "invalid provider ID",
    )
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or_else(|| "missing provider field".into())
}
trait Bank {
    fn request(&self, path: &str, body: Option<Value>) -> Result<Value>;
}
struct Griffin {
    client: Client,
    key: String,
}
impl Bank for Griffin {
    fn request(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let url = format!("https://api.griffin.com{path}");
        let read = body.is_none();
        let req = if let Some(v) = body {
            self.client.post(url).json(&v)
        } else {
            self.client.get(url)
        };
        let mut auth =
            reqwest::header::HeaderValue::from_str(&format!("GriffinAPIKey {}", self.key))?;
        auth.set_sensitive(true);
        let res = match req.header("Authorization", auth).send() {
            Err(e) if read && (e.is_timeout() || e.is_connect()) => {
                return Err(Box::new(crate::ops::RetryRead(5)));
            }
            other => other?,
        };
        if read && (res.status().as_u16() == 429 || res.status().is_server_error()) {
            let seconds = res
                .headers()
                .get("retry-after")
                .and_then(|s| s.to_str().ok())
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(5);
            check(seconds <= 300, "provider cooldown requires review")?;
            return Err(Box::new(crate::ops::RetryRead(seconds.max(1))));
        }
        check(
            res.status().is_success(),
            "provider request failed; inspect Griffin dashboard before retrying",
        )?;
        Ok(res.json()?)
    }
}
fn plan(db: &Connection, c: &Config, seq: i64) -> Result<Transfer> {
    path(&c.organization, "/v0/organizations/og.")?;
    let mut accounts = std::collections::HashSet::new();
    for a in c.owners.values().chain(std::iter::once(&c.holding)) {
        path(a, "/v0/bank/accounts/")?;
        check(accounts.insert(a), "accounts must be distinct")?;
    }
    let (debit,credit,pence):(String,String,i64)=db.query_row("SELECT debit,credit,pence FROM journal JOIN expected_postings USING(seq,debit,credit,pence) WHERE seq=?",[seq],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let account = |s: &str| -> Result<String> {
        if s.starts_with("escrow:") {
            return Ok(c.holding.clone());
        }
        let owner = s
            .strip_prefix("owner:")
            .ok_or("opening credits cannot be mirrored")?;
        c.owners
            .get(owner)
            .cloned()
            .ok_or_else(|| "missing account mapping".into())
    };
    let source = account(&debit)?;
    let destination = account(&credit)?;
    check(source != destination && pence > 0, "invalid transfer")?;
    Ok(Transfer {
        seq,
        organization: c.organization.clone(),
        source,
        destination,
        amount: format!("{}.{:02}", pence / 100, pence % 100),
        reference: format!("Parley {seq}"),
    })
}
fn step(db: &Connection, b: &dyn Bank, t: &Transfer) -> Result<String> {
    let index = b.request("/v0/index", None)?;
    check(
        index["organization-url"] == t.organization,
        "sandbox organisation mismatch",
    )?;
    let org = b.request(&t.organization, None)?;
    check(
        org["organization-mode"] == "test-mode",
        "refusing non-sandbox credentials",
    )?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS griffin_mirror(seq INTEGER PRIMARY KEY,plan TEXT NOT NULL,state TEXT NOT NULL,payment TEXT UNIQUE,submission TEXT UNIQUE);")?;
    let snapshot = serde_json::to_string(t)?;
    let prior: Option<(String, String, Option<String>, Option<String>)> = db
        .query_row(
            "SELECT plan,state,payment,submission FROM griffin_mirror WHERE seq=?",
            [t.seq],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    if let Some((saved, status, payment, submission)) = prior {
        check(saved == snapshot, "account mapping changed")?;
        match status.as_str() {
            "delivered" | "failed" => return Ok(status),
            "created" => {
                let payment = payment.ok_or("payment missing")?;
                path(&payment, "/v0/payments/pm.")?;
                check(db.execute("UPDATE griffin_mirror SET state='submitting' WHERE seq=? AND state='created'",[t.seq])?==1,"already claimed")?;
                let reply = b.request(
                    &format!("{payment}/submissions"),
                    Some(json!({"payment-scheme":"book-transfer"})),
                )?;
                let sub = field(&reply, "submission-url")?;
                path(sub, "/v0/submissions/ps.")?;
                check(reply["payment-url"] == payment, "unmatched submission")?;
                db.execute("UPDATE griffin_mirror SET submission=?,state='pending' WHERE seq=? AND state='submitting'",params![sub,t.seq])?;
                return Ok("pending".into());
            }
            "pending" => {
                let sub = submission.ok_or("missing submission")?;
                path(&sub, "/v0/submissions/ps.")?;
                let reply = b.request(&sub, None)?;
                check(
                    reply["submission-url"] == sub
                        && reply["payment-url"] == payment.ok_or("no payment")?,
                    "unexpected submission",
                )?;
                let next = match field(&reply, "submission-status")? {
                    "delivered" => "delivered",
                    "failed" => "failed",
                    "processing" | "scheduled" | "pending" => "pending",
                    _ => return Err("unknown provider state".into()),
                };
                check(
                    db.execute(
                        "UPDATE griffin_mirror SET state=? WHERE seq=? AND state='pending'",
                        params![next, t.seq],
                    )? == 1,
                    "concurrent refresh",
                )?;
                return Ok(next.into());
            }
            _ => return Err(
                "ambiguous payment attempt; inspect provider records manually, no automatic replay"
                    .into(),
            ),
        }
    }
    // A release or refund is never mirrored ahead of the original hold.
    let debit: String = db.query_row("SELECT debit FROM journal WHERE seq=?", [t.seq], |r| {
        r.get(0)
    })?;
    if debit.starts_with("escrow:") {
        let funded:String=db.query_row("SELECT plan FROM journal JOIN griffin_mirror USING(seq) WHERE credit=? AND state='delivered'",[&debit],|r|r.get(0))?;
        let p: Value = serde_json::from_str(&funded)?;
        let action: String =
            db.query_row("SELECT action FROM log WHERE seq=?", [t.seq], |r| r.get(0))?;
        if matches!(action.as_str(), "refunded" | "expired" | "resolve_refund") {
            check(
                p["source"] == t.destination,
                "refund must return to the original funding account",
            )?;
        }
        check(
            p["destination"] == t.source
                && p["organization"] == t.organization
                && p["amount"]
                    == {
                        let (gross,total):(i64,i64)=db.query_row("SELECT (SELECT pence FROM journal WHERE credit=?),sum(pence) FROM journal WHERE debit=?",params![debit,debit],|r|Ok((r.get(0)?,r.get(1)?)))?;
                        check(gross == total, "settlement sum mismatch")?;
                        format!("{}.{:02}", gross / 100, gross % 100)
                    },
            "hold mismatch",
        )?;
    }
    for a in [&t.source, &t.destination] {
        let reply = b.request(a, None)?;
        check(
            reply["account-url"] == *a && reply["account-status"] == "open",
            "account not open",
        )?;
    }
    // Persist the claim before network I/O. Ambiguous POSTs must not be repeated.
    db.execute(
        "INSERT INTO griffin_mirror(seq,plan,state) VALUES(?,?,'creating')",
        params![t.seq, snapshot],
    )?;
    let reply = b.request(
        &format!("{}/payments", t.source),
        Some(json!({
        "creditor":{"creditor-type":"griffin-bank-account","account-url":t.destination},
        "payment-amount":{"currency":"GBP","value":t.amount},"payment-reference":t.reference
        })),
    )?;
    let payment = field(&reply, "payment-url")?;
    path(payment, "/v0/payments/pm.")?;
    check(
        reply["payment-submissions-url"] == format!("{payment}/submissions")
            && reply["payment-reference"] == t.reference
            && reply["payment-amount"]["currency"] == "GBP"
            && reply["payment-amount"]["value"] == t.amount,
        "unexpected payment details",
    )?;
    db.execute(
        "UPDATE griffin_mirror SET payment=?,state='created' WHERE seq=? AND state='creating'",
        params![payment, t.seq],
    )?;
    Ok("created".into())
}
/// Legacy journals remain pinned even if only the first provider call was recorded.
pub(crate) fn legacy_guard(db: &Connection) -> Result<()> {
    db.execute_batch(" CREATE TABLE IF NOT EXISTS griffin_mirror(seq INTEGER PRIMARY KEY,plan TEXT NOT NULL,state TEXT NOT NULL,payment TEXT UNIQUE,submission TEXT UNIQUE);
 CREATE TRIGGER IF NOT EXISTS prevent_parallel_mirror BEFORE INSERT ON griffin_mirror
 WHEN EXISTS(SELECT 1 FROM bank_routes r JOIN log l ON l.target=r.deal WHERE l.seq=NEW.seq AND r.rail!='griffin')
 BEGIN SELECT RAISE(ABORT,'already routed'); END;
 INSERT OR IGNORE INTO external_claims SELECT l.target FROM griffin_mirror JOIN log l USING(seq);
 CREATE TRIGGER IF NOT EXISTS record_legacy_claim AFTER INSERT ON griffin_mirror
 BEGIN INSERT OR IGNORE INTO external_claims SELECT target FROM log WHERE seq=NEW.seq; END;")?;
    Ok(())
}
pub use crate::open;
pub struct Adapter {
    cfg: Config,
    bank: Box<dyn Bank + Sync + Send>,
}
impl Adapter {
    pub fn new(config: &str) -> Result<Self> {
        let cfg = serde_json::from_slice(&std::fs::read(config)?)?;
        let bank = Griffin {
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(15))
                .build()?,
            key: std::env::var("GRIFFIN_SANDBOX_KEY")?,
        };
        Ok(Self {
            cfg,
            bank: Box::new(bank),
        })
    }
    pub fn advance(&self, db: &Connection, seq: i64) -> Result<String> {
        let t = plan(db, &self.cfg, seq)?;
        // Recheck the recipient before creation and submission. Polling an
        // existing submission must remain possible after a link expires.
        let has_mirror: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='griffin_mirror')",
            [],
            |r| r.get(0),
        )?;
        let state: Option<String> = if has_mirror {
            db.query_row("SELECT state FROM griffin_mirror WHERE seq=?", [seq], |r| {
                r.get(0)
            })
            .optional()?
        } else {
            None
        };
        if matches!(state.as_deref(), None | Some("created")) {
            let (deal,buyer,seller,action):(String,String,String,String)=db.query_row("SELECT l.target,a.buyer,a.seller,l.action FROM log l JOIN party_records a ON a.id=l.target WHERE l.seq=?",[seq],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            if matches!(action.as_str(), "funded" | "released" | "resolve_release") {
                crate::binding::verify(
                    db,
                    &deal,
                    "griffin",
                    &buyer,
                    &seller,
                    self.cfg.owners.get(&buyer).ok_or("missing buyer")?,
                    self.cfg.owners.get(&seller).ok_or("missing seller")?,
                )?;
            }
        }
        step(db, self.bank.as_ref(), &t)
    }
}
pub fn cli() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    check(
        args.len() == 3,
        "usage: griffin plan|step CONFIG SEQ or bind CONFIG OWNER",
    )?;
    let file = std::env::var("PARLEY_DB")?;
    let db = open(&file)?;
    if args[0] == "bind" {
        let token = std::env::var("PARLEY_TOKEN")?;
        let owner = crate::rails::auth(&db, &token, "owner")?;
        check(owner == args[2], "owner mismatch")?;
        let cfg: Config = serde_json::from_slice(&std::fs::read(&args[1])?)?;
        let account = cfg.owners.get(&owner).ok_or("owner missing")?;
        path(account, "/v0/bank/accounts/")?;
        crate::rails::install_links(&db)?;
        return crate::rails::link(&db, &token, "griffin", account, 3600);
    }
    if args[0] == "plan" {
        let cfg = serde_json::from_slice(&std::fs::read(&args[1])?)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&plan(&db, &cfg, args[2].parse()?)?)?
        );
        return Ok(());
    }
    check(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='bank_routes')",
            [],
            |r| r.get::<_, bool>(0),
        )?,
        "use banking for a routed database",
    )?;
    let adapter = Adapter::new(&args[1])?;
    if args[0] == "step" && args.len() == 3 {
        println!("{}", adapter.advance(&db, args[2].parse()?)?);
        return Ok(());
    }
    Err("unknown operation".into())
}
impl crate::rails::Provider for Adapter {
    fn probe(&self) -> Result<()> {
        path(&self.cfg.organization, "/v0/organizations/og.")?;
        check(
            self.bank.request("/v0/index", None)?["organization-url"] == self.cfg.organization
                && self.bank.request(&self.cfg.organization, None)?["organization-mode"]
                    == "test-mode",
            "sandbox unavailable",
        )
    }
    fn name(&self) -> &str {
        "griffin"
    }
    fn scope(&self) -> String {
        format!("{}:{}", self.cfg.organization, self.cfg.holding)
    }
    fn supports(&self, r: &crate::rails::Route) -> bool {
        self.cfg.owners.get(&r.buyer) == Some(&r.source)
            && self.cfg.owners.get(&r.seller) == Some(&r.destination)
            && r.platform
                .as_ref()
                .is_none_or(|p| self.cfg.owners.get("platform") == Some(p))
            && r.source != r.destination
    }
    fn advance(&self, db: &Connection, j: &crate::rails::Job<'_>) -> Result<crate::rails::Outcome> {
        use crate::rails::Outcome;
        let id = format!("griffin-{}", j.seq);
        match self.advance(db, j.seq)?.as_str() {
            "delivered" => Ok(Outcome::Delivered(id)),
            "failed" => Ok(Outcome::Failed(id)),
            "created" => Ok(Outcome::Created(id)),
            _ => Ok(Outcome::Pending(id)),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    struct Fake {
        mode: &'static str,
        posts: Cell<usize>,
        fail: bool,
        status: &'static str,
    }
    impl Bank for std::sync::Mutex<Fake> {
        fn request(&self, path: &str, body: Option<Value>) -> Result<Value> {
            self.lock().unwrap().request(path, body)
        }
    }
    impl Bank for Fake {
        fn request(&self, url: &str, body: Option<Value>) -> Result<Value> {
            if let Some(v) = body {
                self.posts.set(self.posts.get() + 1);
                if self.fail {
                    return Err("timeout".into());
                }
                if url.ends_with("/payments") {
                    assert_eq!(
                        v["payment-amount"],
                        json!({"currency":"GBP","value":"4.05"})
                    );
                    assert_eq!(v["creditor"]["creditor-type"], "griffin-bank-account");
                    let pm = if url.contains("buyer") {
                        "pm.first"
                    } else {
                        "pm.second"
                    };
                    return Ok(
                        json!({"payment-url":format!("/v0/payments/{pm}"),"payment-submissions-url":format!("/v0/payments/{pm}/submissions"),"payment-reference":v["payment-reference"],"payment-amount":v["payment-amount"]}),
                    );
                }
                assert_eq!(v["payment-scheme"], "book-transfer");
                let id = if url.contains("first") {
                    "first"
                } else {
                    "second"
                };
                return Ok(
                    json!({"payment-url":format!("/v0/payments/pm.{id}"),"submission-url":format!("/v0/submissions/ps.{id}")}),
                );
            }
            if url == "/v0/index" {
                return Ok(json!({"organization-url":"/v0/organizations/og.demo"}));
            }
            if url.ends_with("og.demo") {
                return Ok(json!({"organization-mode":self.mode}));
            }
            if url.starts_with("/v0/bank/accounts/") {
                return Ok(json!({"account-url":url,"account-status":"open"}));
            }
            let id = if url.contains("first") {
                "first"
            } else {
                "second"
            };
            Ok(
                json!({"submission-url":url,"payment-url":format!("/v0/payments/pm.{id}"),"submission-status":self.status}),
            )
        }
    }
    fn setup() -> Result<(Connection, Config, Fake)> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("ledger.sql"))?;
        db.execute(
            "INSERT INTO agreements VALUES('deal',?)",
            [
                json!({"terms":{"amount_pence":405},"buyer_owner":"alice","seller_owner":"bob"})
                    .to_string(),
            ],
        )?;
        for action in ["funded", "released"] {
            db.execute(
                "INSERT INTO log(at,actor,target,action,details) VALUES(1,'alice','deal',?,'{}')",
                [action],
            )?;
        }
        let cfg = Config {
            organization: "/v0/organizations/og.demo".into(),
            holding: "/v0/bank/accounts/ba.pool".into(),
            owners: BTreeMap::from([
                ("alice".into(), "/v0/bank/accounts/ba.buyer".into()),
                ("bob".into(), "/v0/bank/accounts/ba.seller".into()),
            ]),
        };
        Ok((
            db,
            cfg,
            Fake {
                mode: "test-mode",
                posts: Cell::new(0),
                fail: false,
                status: "delivered",
            },
        ))
    }
    #[test]
    fn changed_destination_blocks_submission() -> Result<()> {
        let (db, c, b) = setup()?;
        crate::rails::install_links(&db)?;
        for (owner, id) in &c.owners {
            db.execute(
                "INSERT INTO bank_links VALUES(?,'griffin',?,unixepoch()+600)",
                params![owner, id],
            )?;
        }
        let v = json!({"decision":"allow","action":"funded","deal":"deal","snapshot":{"payer":crate::binding::snapshot(&db,"alice")?,"beneficiary":crate::binding::snapshot(&db,"bob")?}});
        db.execute("INSERT INTO log(at,actor,target,action,details) VALUES(1,'agent','alice','policy_decision',?)",[v.to_string()])?;
        let adapter = Adapter {
            cfg: c,
            bank: Box::new(std::sync::Mutex::new(b)),
        };
        assert_eq!(adapter.advance(&db, 1)?, "created");
        db.execute(
            "INSERT OR REPLACE INTO bank_links VALUES('bob','griffin','different',unixepoch()+600)",
            [],
        )?;
        assert!(
            adapter
                .advance(&db, 1)
                .unwrap_err()
                .to_string()
                .contains("account changed")
        );
        assert_eq!(
            db.query_row("SELECT state FROM griffin_mirror WHERE seq=1", [], |r| {
                r.get::<_, String>(0)
            })?,
            "created"
        );
        Ok(())
    }
    #[test]
    fn guarded_transfers() -> Result<()> {
        let (db, c, mut b) = setup()?;
        let hold = plan(&db, &c, 1)?;
        let release = plan(&db, &c, 2)?;
        assert_eq!(hold.destination, release.source);
        assert_eq!(release.destination, c.owners["bob"]);
        assert!(step(&db, &b, &release).is_err());
        for t in [hold, release] {
            assert_eq!(step(&db, &b, &t)?, "created");
            assert_eq!(step(&db, &b, &t)?, "pending");
            b.status = "processing";
            assert_eq!(step(&db, &b, &t)?, "pending");
            b.status = "delivered";
            assert_eq!(step(&db, &b, &t)?, "delivered");
            assert_eq!(step(&db, &b, &t)?, "delivered");
        }
        assert_eq!(b.posts.get(), 4);
        Ok(())
    }
    #[test]
    fn deny_live_and_ambiguous_retry() -> Result<()> {
        let (db, c, mut b) = setup()?;
        let t = plan(&db, &c, 1)?;
        b.mode = "live-mode";
        assert!(step(&db, &b, &t).is_err());
        assert_eq!(b.posts.get(), 0);
        b.mode = "test-mode";
        b.fail = true;
        assert!(step(&db, &b, &t).is_err());
        b.fail = false;
        assert!(step(&db, &b, &t).is_err());
        assert_eq!(b.posts.get(), 1);
        Ok(())
    }
    #[test]
    fn failed_funding_blocks_payout() -> Result<()> {
        let (db, c, mut b) = setup()?;
        let t = plan(&db, &c, 1)?;
        step(&db, &b, &t)?;
        step(&db, &b, &t)?;
        b.status = "failed";
        assert_eq!(step(&db, &b, &t)?, "failed");
        assert!(step(&db, &b, &plan(&db, &c, 2)?).is_err());
        assert_eq!(b.posts.get(), 2);
        Ok(())
    }
    struct BenchBank;
    impl Bank for BenchBank {
        fn request(&self, url: &str, body: Option<Value>) -> Result<Value> {
            if let Some(v) = body {
                if url.ends_with("/payments") {
                    let seq = v["payment-reference"]
                        .as_str()
                        .unwrap()
                        .split_whitespace()
                        .last()
                        .unwrap();
                    let pm = format!("/v0/payments/pm.test{seq}");
                    return Ok(
                        json!({"payment-url":pm,"payment-submissions-url":format!("{pm}/submissions"),"payment-reference":v["payment-reference"],"payment-amount":v["payment-amount"]}),
                    );
                }
                let pm = url.strip_suffix("/submissions").unwrap();
                let id = pm.split('.').next_back().unwrap();
                return Ok(
                    json!({"payment-url":pm,"submission-url":format!("/v0/submissions/ps.{id}")}),
                );
            }
            if url.contains("/submissions/") {
                let id = url.split('.').next_back().unwrap();
                std::thread::sleep(Duration::from_millis(5));
                return Ok(
                    json!({"payment-url":format!("/v0/payments/pm.{id}"),"submission-url":url,"submission-status":"delivered"}),
                );
            }
            Fake {
                mode: "test-mode",
                posts: Cell::new(0),
                fail: false,
                status: "delivered",
            }
            .request(url, None)
        }
    }
    #[test]
    #[ignore = "explicit offline load checks only"]
    fn benchmark_100_orders() -> Result<()> {
        use crate::rails::{OptionRail, Price, dispatch, install};
        for workers in [1, 4] {
            let (_, cfg, _) = setup()?;
            let path =
                std::env::temp_dir().join(format!("parley-bench-{}.db", getrandom::u64().unwrap()));
            let file = path.to_str().unwrap();
            let db = Connection::open(file)?;
            db.execute_batch(include_str!("schema.sql"))?;
            db.execute_batch(include_str!("ledger.sql"))?;
            let tx = db.unchecked_transaction()?;
            for i in 0..100 {
                let deal = format!("d{i}");
                tx.execute("INSERT INTO agreements VALUES(?,?)",params![deal,json!({"terms":{"amount_pence":500},"buyer_owner":"alice","seller_owner":"bob"}).to_string()])?;
                for action in ["funded", "released"] {
                    tx.execute("INSERT INTO log(at,actor,target,action,details) VALUES(1,'alice',?,?,'{}')",params![deal,action])?;
                }
            }
            tx.commit()?;
            install(&db)?;
            for (owner, account) in &cfg.owners {
                db.execute(
                    "INSERT INTO bank_links VALUES(?,'griffin',?,unixepoch()+3600)",
                    params![owner, account],
                )?;
            }
            let rails = [OptionRail {
                provider: Box::new(Adapter {
                    cfg,
                    bank: Box::new(BenchBank),
                }),
                price: Price {
                    fixed_pence: 1,
                    bps: 0,
                    limit_pence: 1000,
                    latency_ms: 0,
                    available: true,
                },
            }];
            for phase in [1, 2] {
                let ids = (0..100).map(|i| 2 * i + phase).collect::<Vec<_>>();
                crate::batch(&ids, workers, |seq| {
                    let mut db = open(file)?;
                    for expected in ["created", "pending", "delivered", "delivered"] {
                        check(
                            dispatch(&mut db, &rails, seq)? == expected,
                            "unexpected transfer state",
                        )?;
                    }
                    Ok(())
                })?;
            }
            assert_eq!(db.query_row("SELECT count(*) FROM griffin_mirror WHERE state='delivered' AND payment IS NOT NULL AND submission IS NOT NULL",[],|r|r.get::<_,i64>(0))?,200);
            drop(db);
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    #[test]
    fn split_and_resume_after_throttle() -> Result<()> {
        use crate::{
            ops,
            rails::{OptionRail, Price, install},
        };
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Limited(AtomicBool);
        impl Bank for Limited {
            fn request(&self, url: &str, body: Option<Value>) -> Result<Value> {
                if body.is_none() && self.0.swap(false, Ordering::SeqCst) {
                    return Err(Box::new(ops::RetryRead(3)));
                }
                BenchBank.request(url, body)
            }
        }
        let (_, mut cfg, _) = setup()?;
        cfg.owners
            .insert("platform".into(), "/v0/bank/accounts/ba.platform".into());
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("ledger.sql"))?;
        install(&db)?;
        for (owner, acct) in &cfg.owners {
            db.execute(
                "INSERT INTO bank_links VALUES(?,'griffin',?,unixepoch()+3600)",
                params![owner, acct],
            )?;
        }
        db.execute("INSERT INTO agreements VALUES('fee',?)",[json!({"terms":{"amount_pence":500,"fee_pence":3},"buyer_owner":"alice","seller_owner":"bob"}).to_string()])?;
        for a in ["funded", "released", "platform_fee"] {
            db.execute(
                "INSERT INTO log(at,actor,target,action,details) VALUES(1,'alice','fee',?,'{}')",
                [a],
            )?;
        }
        let rails = [OptionRail {
            provider: Box::new(Adapter {
                cfg,
                bank: Box::new(Limited(AtomicBool::new(true))),
            }),
            price: Price {
                fixed_pence: 1,
                bps: 0,
                latency_ms: 10,
                limit_pence: 500,
                available: true,
            },
        }];
        ops::enqueue(&mut db, &[1, 2, 3])?;
        assert!(ops::work(&mut db, &rails)?.unwrap().0);
        assert!(ops::work(&mut db, &rails)?.is_none());
        db.execute("DELETE FROM cooldown", [])?;
        for _ in 0..9 {
            db.execute("UPDATE settlement SET due=0", [])?;
            assert!(!ops::work(&mut db, &rails)?.unwrap().0);
        }
        let snap = crate::dashboard::snapshot(&db)?;
        assert_eq!(snap["held"], 0);
        assert_eq!(snap["paid"], 497);
        assert_eq!(snap["fees"], 3);
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM griffin_mirror WHERE state='delivered'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            3
        );
        Ok(())
    }
}
