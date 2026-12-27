//! Operator-side routing over the immutable SQLite escrow journal.
use crate::{Result, check};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) fn install_links(db: &Connection) -> Result<()> {
    db.execute_batch("
 CREATE TABLE IF NOT EXISTS bank_links(owner TEXT,rail TEXT,account TEXT,expires INTEGER,PRIMARY KEY(owner,rail));
 CREATE TABLE IF NOT EXISTS bank_link_changes(seq INTEGER PRIMARY KEY,owner TEXT NOT NULL);
 CREATE TRIGGER IF NOT EXISTS changed_link BEFORE INSERT ON bank_links WHEN NOT EXISTS(SELECT 1 FROM bank_links WHERE owner=NEW.owner AND rail=NEW.rail AND account=NEW.account AND expires>unixepoch()) BEGIN INSERT INTO bank_link_changes(owner) VALUES(NEW.owner); END;
 CREATE TRIGGER IF NOT EXISTS removed_link AFTER DELETE ON bank_links BEGIN INSERT INTO bank_link_changes(owner) VALUES(OLD.owner); END;
 CREATE TABLE IF NOT EXISTS bank_permits(owner TEXT,agent TEXT,rail TEXT,account TEXT,per_tx INTEGER,budget INTEGER,expires INTEGER,PRIMARY KEY(owner,agent,rail));
")?;
    Ok(())
}
pub fn install(db: &Connection) -> Result<()> {
    install_links(db)?;
    db.execute_batch("
 CREATE TABLE IF NOT EXISTS bank_approvals(seq INTEGER PRIMARY KEY,ref TEXT UNIQUE);
 CREATE TABLE IF NOT EXISTS bank_routes(deal TEXT PRIMARY KEY,rail TEXT,plan TEXT,fee INTEGER);
 CREATE TABLE IF NOT EXISTS bank_jobs(seq INTEGER PRIMARY KEY,deal TEXT,ref TEXT UNIQUE,state TEXT,receipt TEXT,started INTEGER DEFAULT(unixepoch()),UNIQUE(deal,seq));
 CREATE TABLE IF NOT EXISTS bank_moves(seq INTEGER PRIMARY KEY,source TEXT,destination TEXT,pence INTEGER CHECK(pence>0));
 CREATE TABLE IF NOT EXISTS external_claims(deal TEXT PRIMARY KEY);")?;
    crate::ops::install(db)?;
    // Never reroute a previously mirrored agreement.
    if db.table_exists(None, "griffin_mirror")? {
        db.execute("INSERT OR IGNORE INTO external_claims SELECT l.target FROM griffin_mirror JOIN log l USING(seq)", [])?;
    }
    Ok(())
}
pub fn auth(db: &Connection, token: &str, role: &str) -> Result<String> {
    Ok(db.query_row(
        "SELECT id FROM principals WHERE digest=? AND role=?",
        params![Sha256::digest(token.as_bytes()).as_slice(), role],
        |r| r.get(0),
    )?)
}
pub fn link(db: &Connection, token: &str, rail: &str, account: &str, ttl: i64) -> Result<()> {
    let owner = auth(db, token, "owner")?;
    check(
        !account.is_empty()
            && account.len() <= 160
            && account
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
            && (1..=2592000).contains(&ttl),
        "invalid link or lifetime",
    )?;
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM bank_permits WHERE owner=? AND rail=?",
        params![owner, rail],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO bank_links VALUES(?,?,?,unixepoch()+?)",
        params![owner, rail, account, ttl],
    )?;
    tx.commit()?;
    Ok(())
}
pub fn revoke(db: &Connection, token: &str, rail: &str) -> Result<()> {
    let owner = auth(db, token, "owner")?;
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM bank_permits WHERE owner=? AND rail=?",
        params![owner, rail],
    )?;
    tx.execute(
        "DELETE FROM bank_links WHERE owner=? AND rail=?",
        params![owner, rail],
    )?;
    tx.commit()?;
    Ok(())
}
pub fn permit(
    db: &Connection,
    token: &str,
    rail: &str,
    agent: &str,
    cap: i64,
    total: i64,
    ttl: i64,
) -> Result<()> {
    let owner = auth(db, token, "owner")?;
    check(
        cap > 0 && total >= cap && (1..=2592000).contains(&ttl),
        "bad limits",
    )?;
    check(db.execute("INSERT OR REPLACE INTO bank_permits SELECT l.owner,p.id,l.rail,l.account,?,?,unixepoch()+?
 FROM bank_links l JOIN principals p ON p.owner=l.owner WHERE l.owner=? AND l.rail=? AND l.expires>=unixepoch()+? AND p.id=? AND p.role='agent' AND p.digest IS NOT NULL AND json_extract(p.policy,'$.expires_at')>=unixepoch()+?",
 params![cap,total,ttl,owner,rail,ttl,agent,ttl])?==1,"missing consent or inactive agent")
}
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Route {
    pub buyer: String,
    pub seller: String,
    pub source: String,
    pub destination: String,
    pub pence: i64,
    pub scope: String,
    #[serde(default)]
    pub platform: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leg {
    Fund,
    Release,
    Refund,
    Fee,
}
pub struct Job<'a> {
    pub seq: i64,
    pub route: &'a Route,
    pub leg: Leg,
    pub reference: String,
    pub funding: Option<String>,
    pub receipt: Option<String>,
    pub fresh: bool,
}
pub enum Outcome {
    Created(String),
    Executed(String),
    Pending(String),
    Delivered(String),
    Failed(String),
}
pub trait Provider: Sync + Send {
    fn probe(&self) -> Result<()> {
        Ok(())
    }
    fn name(&self) -> &str;
    fn interactive(&self) -> bool {
        false
    }
    fn scope(&self) -> String;
    fn supports(&self, route: &Route) -> bool;
    fn advance(&self, db: &Connection, job: &Job<'_>) -> Result<Outcome>;
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub fixed_pence: u32,
    pub bps: u32,
    pub limit_pence: u32,
    pub latency_ms: u32,
    pub available: bool,
}
impl Price {
    fn quote(&self, p: i64) -> Option<i64> {
        if !self.available || p > self.limit_pence as i64 || p <= 0 || self.bps > 10000 {
            return None;
        }
        Some(self.fixed_pence as i64 + (p * self.bps as i64 + 9999) / 10000)
    }
}
pub struct OptionRail {
    pub provider: Box<dyn Provider>,
    pub price: Price,
}
fn account(db: &Connection, owner: &str, name: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT account FROM bank_links WHERE owner=? AND rail=? AND expires>unixepoch()",
            params![owner, name],
            |r| r.get(0),
        )
        .optional()?)
}
fn allowed(db: &Connection, route: &Route, name: &str, actor: &str, deal: &str) -> Result<bool> {
    if actor == route.buyer {
        return Ok(true);
    }
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM bank_permits m JOIN principals p ON p.id=m.agent AND p.owner=m.owner JOIN spend s ON s.agent=p.id
 WHERE m.owner=? AND m.agent=? AND m.rail=? AND m.account=? AND m.expires>unixepoch() AND m.per_tx>=? AND m.budget>=?
 AND p.role='agent' AND p.digest IS NOT NULL AND json_extract(p.policy,'$.expires_at')>unixepoch()
 AND s.deal=? AND s.amount=?)",params![route.buyer,actor,name,route.source,route.pence,route.pence,deal,route.pence],|r|r.get(0))?)
}
pub fn dispatch(db: &mut Connection, rails: &[OptionRail], seq: i64) -> Result<String> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (deal,actor,buyer,seller,pence,debit,credit):(String,String,String,String,i64,String,String)=tx.query_row(
 "SELECT l.target,l.actor,a.buyer,a.seller,j.pence,j.debit,j.credit FROM journal j JOIN expected_postings USING(seq,debit,credit,pence) JOIN log l USING(seq) JOIN party_records a ON a.id=l.target WHERE j.seq=?",[seq],
 |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)))?;
    let (gross,fee,action):(i64,i64,String)=tx.query_row("SELECT json_extract(a.record,'$.terms.amount_pence'),coalesce(json_extract(a.record,'$.terms.fee_pence'),0),l.action FROM log l JOIN agreements a ON a.id=l.target WHERE l.seq=?",[seq],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let leg = if action == "platform_fee" {
        Leg::Fee
    } else if credit == format!("escrow:{deal}") {
        Leg::Fund
    } else if credit == format!("owner:{buyer}") {
        Leg::Refund
    } else {
        Leg::Release
    };
    check(
        pence > 0
            && buyer != seller
            && match leg {
                Leg::Fund => debit == format!("owner:{buyer}"),
                Leg::Fee => {
                    credit == "owner:platform" && debit == format!("escrow:{deal}") && pence == fee
                }
                _ => {
                    debit == format!("escrow:{deal}")
                        && (leg == Leg::Refund || credit == format!("owner:{seller}"))
                }
            },
        "invalid posting",
    )?;
    let prior: Option<(String, String)> = tx
        .query_row(
            "SELECT rail,plan FROM bank_routes WHERE deal=?",
            [&deal],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (provider, route) = if let Some((name, raw)) = prior {
        let rail = rails
            .iter()
            .find(|x| x.provider.name() == name)
            .ok_or("pinned provider missing")?;
        let route: Route = serde_json::from_str(&raw)?;
        check(
            route.buyer == buyer
                && route.seller == seller
                && route.pence == gross
                && (fee == 0 || route.platform.is_some())
                && route.scope == rail.provider.scope()
                && rail.provider.supports(&route),
            "route changed",
        )?;
        (&rail.provider, route)
    } else {
        check(leg == Leg::Fund, "fund first")?;
        check(
            !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM external_claims WHERE deal=?)",
                [&deal],
                |r| r.get::<_, bool>(0),
            )?,
            "existing external payment",
        )?;
        let mut choices = Vec::new();
        for opt in rails {
            let name = opt.provider.name();
            if !crate::ops::healthy(&tx, name)? {
                continue;
            }
            let Some(cost) = opt.price.quote(pence) else {
                continue;
            };
            let (Some(source), Some(destination)) =
                (account(&tx, &buyer, name)?, account(&tx, &seller, name)?)
            else {
                continue;
            };
            let platform = if fee > 0 {
                let Some(dest) = account(&tx, "platform", name)? else {
                    continue;
                };
                if dest == source || dest == destination {
                    continue;
                }
                Some(dest)
            } else {
                None
            };
            let route = Route {
                platform,
                buyer: buyer.clone(),
                seller: seller.clone(),
                source,
                destination,
                pence,
                scope: opt.provider.scope(),
            };
            if opt.provider.supports(&route) && allowed(&tx, &route, name, &actor, &deal)? {
                choices.push(((cost, opt.price.latency_ms, name), &opt.provider, route));
            }
        }
        let ((fee, _, name), provider, route) = choices
            .into_iter()
            .min_by_key(|x| x.0)
            .ok_or("no eligible funded route or consent")?;
        if actor != buyer {
            check(tx.execute("UPDATE bank_permits SET budget=budget-? WHERE owner=? AND agent=? AND rail=? AND budget>=?",params![pence,buyer,actor,name,pence])?==1,"mandate exhausted")?;
        }
        tx.execute(
            "INSERT INTO bank_routes VALUES(?,?,?,?)",
            params![deal, name, serde_json::to_string(&route)?, fee],
        )?;
        (provider, route)
    };
    let funding = if leg == Leg::Fund {
        None
    } else {
        Some(tx.query_row("SELECT receipt FROM bank_jobs j JOIN log l USING(seq) WHERE j.deal=? AND l.action='funded' AND j.state='delivered'",[&deal],|r|r.get(0))?)
    };
    let fresh=tx.execute("INSERT INTO bank_jobs(seq,deal,ref,state,receipt) SELECT ?,?,lower(hex(randomblob(16))),'claimed',NULL WHERE NOT EXISTS(SELECT 1 FROM bank_jobs WHERE seq=?)",params![seq,deal,seq])?==1;
    let (reference, state, receipt): (String, String, Option<String>) = tx.query_row(
        "SELECT ref,state,receipt FROM bank_jobs WHERE seq=? AND deal=?",
        params![seq, deal],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if matches!(state.as_str(), "delivered" | "failed") {
        return Ok(state);
    }
    if fresh && matches!(leg, Leg::Fund | Leg::Release) {
        crate::binding::verify(
            &tx,
            &deal,
            provider.name(),
            &buyer,
            &seller,
            &route.source,
            &route.destination,
        )?;
    }
    tx.commit()?;
    let mut transfer = route;
    transfer.pence = pence;
    let job = Job {
        seq,
        route: &transfer,
        leg,
        reference,
        funding,
        receipt,
        fresh,
    };
    let (next, id) = match provider.advance(db, &job)? {
        Outcome::Created(id) => ("created", id),
        Outcome::Executed(id) => ("executed", id),
        Outcome::Delivered(id) => ("delivered", id),
        Outcome::Pending(id) => ("pending", id),
        Outcome::Failed(id) => ("failed", id),
    };
    check(
        !id.is_empty() && job.receipt.as_ref().is_none_or(|prior| *prior == id),
        "provider receipt changed",
    )?;
    check(
        db.execute(
            "UPDATE bank_jobs SET state=?,receipt=? WHERE seq=? AND state=? AND ref=?",
            params![next, id, seq, state, job.reference],
        )? == 1,
        "concurrent transition; refresh status",
    )?;
    Ok(next.into())
}
/// Two independent simulated payment networks for offline, cross-bank exercises.
pub struct Local(pub &'static str);
impl Provider for Local {
    fn name(&self) -> &str {
        self.0
    }
    fn scope(&self) -> String {
        self.0.into()
    }
    fn supports(&self, r: &Route) -> bool {
        r.source.starts_with("test-")
            && r.destination.starts_with("test-")
            && r.source != r.destination
    }
    fn advance(&self, db: &Connection, j: &Job<'_>) -> Result<Outcome> {
        let holding = format!("pool-{}", self.0);
        let (src, dst) = match j.leg {
            Leg::Fund => (&j.route.source, &holding),
            Leg::Refund => (&holding, &j.route.source),
            Leg::Release => (&holding, &j.route.destination),
            Leg::Fee => (
                &holding,
                j.route.platform.as_ref().ok_or("missing platform")?,
            ),
        };
        db.execute(
            "INSERT INTO bank_moves VALUES(?,?,?,?) ON CONFLICT(seq) DO NOTHING",
            params![j.seq, src, dst, j.route.pence],
        )?;
        check(db.query_row("SELECT EXISTS(SELECT 1 FROM bank_moves WHERE seq=? AND source=? AND destination=? AND pence=?)",params![j.seq,src,dst,j.route.pence],|r|r.get(0))?,"local replay mismatch")?;
        Ok(Outcome::Delivered(j.reference.clone()))
    }
}

pub fn approve_offline(db: &Connection, token: &str, seq: i64) -> Result<()> {
    let owner = auth(db, token, "owner")?;
    check(db.execute("INSERT INTO bank_approvals SELECT j.seq,j.ref FROM bank_jobs j JOIN bank_routes r USING(deal) JOIN log l USING(seq)
 JOIN bank_links b ON b.owner=json_extract(r.plan,'$.buyer') AND b.rail=r.rail
 WHERE j.seq=? AND b.owner=? AND b.expires>unixepoch() AND b.account=json_extract(r.plan,'$.source')
 AND l.action='funded' AND j.state='pending' AND r.rail='truelayer-offline'",params![seq,owner])?==1,"no matching pending consent")
}
