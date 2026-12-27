//! Durable sandbox settlement queue. Provider calls never hold a queue write lock.
use crate::{
    Result, check,
    rails::{OptionRail, dispatch},
};
use rusqlite::{Connection, OptionalExtension, params};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct RetryRead(pub i64);
impl std::fmt::Display for RetryRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "provider read deferred by {}s", self.0)
    }
}
impl std::error::Error for RetryRead {}
pub fn install(db: &Connection) -> Result<()> {
    db.execute_batch("
 CREATE TABLE IF NOT EXISTS settlement(seq INTEGER PRIMARY KEY REFERENCES journal(seq),state TEXT NOT NULL DEFAULT 'ready',due INTEGER DEFAULT 0,lease TEXT,attempts INTEGER DEFAULT 0,updated INTEGER DEFAULT(unixepoch()),reason TEXT);
 CREATE INDEX IF NOT EXISTS settlement_next ON settlement(due,seq) WHERE state IN ('ready','running','pending');
 CREATE INDEX IF NOT EXISTS bank_deal_jobs ON bank_jobs(deal,state);
 CREATE TABLE IF NOT EXISTS rail_health(rail TEXT PRIMARY KEY,ok INTEGER,ms INTEGER,checked INTEGER,failures INTEGER);
 CREATE TABLE IF NOT EXISTS bank_events(provider TEXT,event TEXT,reference TEXT,received INTEGER DEFAULT(unixepoch()),PRIMARY KEY(provider,event));
 CREATE TABLE IF NOT EXISTS scheduler(id INTEGER PRIMARY KEY CHECK(id=1),width INTEGER,rate INTEGER,updated INTEGER);
 CREATE TABLE IF NOT EXISTS wave(id INTEGER PRIMARY KEY,baseline INTEGER);

 CREATE VIEW IF NOT EXISTS settlement_stage AS SELECT s.seq,s.state,s.due,s.updated,
 CASE WHEN s.state='done' THEN 3 WHEN s.state IN ('failed','review','executed') THEN 4
 WHEN j.state='pending' THEN 2 WHEN j.state='created' THEN 1 ELSE 0 END AS stage
 FROM settlement s LEFT JOIN bank_jobs j USING(seq);
 CREATE TABLE IF NOT EXISTS cooldown(id INTEGER PRIMARY KEY,until INTEGER);
 CREATE TABLE IF NOT EXISTS metrics(id INTEGER PRIMARY KEY,seq INTEGER,ms INTEGER,result TEXT,at INTEGER DEFAULT(unixepoch()));
 CREATE INDEX IF NOT EXISTS metrics_recent ON metrics(result,at);
 ")?;
    Ok(())
}
pub fn healthy(db: &Connection, rail: &str) -> Result<bool> {
    Ok(!db.query_row(
        "SELECT EXISTS(SELECT 1 FROM rail_health WHERE rail=? AND ok=0)",
        [rail],
        |r| r.get::<_, bool>(0),
    )?)
}
pub fn monitor(db: &Connection, rails: &[OptionRail]) -> Result<usize> {
    let mut count = 0;
    for r in rails {
        let start = Instant::now();
        let ok = r.price.available && r.provider.probe().is_ok();
        db.execute("INSERT INTO rail_health VALUES(?,?,?,unixepoch(),?) ON CONFLICT(rail) DO UPDATE SET ok=excluded.ok,ms=excluded.ms,checked=excluded.checked,failures=CASE WHEN excluded.ok THEN 0 ELSE failures+1 END",params![r.provider.name(),ok,start.elapsed().as_millis() as i64,!ok])?;
        if ok {
            count += 1
        }
    }
    Ok(count)
}
pub fn enqueue(db: &mut Connection, ids: &[i64]) -> Result<()> {
    check(!ids.is_empty(), "no postings")?;
    let tx = db.transaction()?;
    let idle: bool = tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM settlement WHERE state IN ('ready','running','pending'))",
        [],
        |r| r.get(0),
    )?;
    let mut added = 0;
    for seq in ids {
        check(tx.query_row("SELECT EXISTS(SELECT 1 FROM journal JOIN expected_postings USING(seq,debit,credit,pence) JOIN log USING(seq) WHERE seq=? AND action!='created')",[seq],|r|r.get(0))?,"invalid journal")?;
        added += tx.execute("INSERT OR IGNORE INTO settlement(seq) VALUES(?)", [seq])?;
    }
    if idle && added > 0 {
        tx.execute(
            "INSERT OR REPLACE INTO wave SELECT 1,coalesce(max(id),0) FROM metrics",
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}
type Claim = (i64, String, i64);
const STAGES: [&str; 3] = ["create", "submit", "confirm"];
fn claim(db: &mut Connection, preferred: usize) -> Result<Option<(usize, Claim)>> {
    // Prefer due confirmations, then submissions. A reserved turn rotates
    // through the other stages, and unused capacity is immediately borrowed.
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let next=tx.query_row("SELECT s.seq,s.stage FROM settlement_stage s JOIN log l USING(seq)
 WHERE s.state IN ('ready','running','pending') AND s.due<=unixepoch() AND NOT EXISTS(SELECT 1 FROM cooldown WHERE until>unixepoch())
 AND (l.action='funded' OR EXISTS(SELECT 1 FROM bank_jobs j JOIN log f USING(seq) WHERE j.deal=l.target AND f.action='funded' AND j.state='delivered'))
 ORDER BY (s.stage=?1) DESC,s.stage DESC,s.due,s.seq LIMIT 1",[preferred as i64],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,u8>(1)? as usize))).optional()?;
    let Some((seq, stage)) = next else {
        return Ok(None);
    };
    let job=tx.query_row("UPDATE settlement SET state='running',lease=lower(hex(randomblob(16))),due=unixepoch()+300,attempts=attempts+1,updated=unixepoch() WHERE seq=? RETURNING seq,lease,attempts",[seq],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    tx.commit()?;
    Ok(Some((stage, job)))
}
pub fn work(db: &mut Connection, rails: &[OptionRail]) -> Result<Option<(bool, u64)>> {
    let Some((_, job)) = claim(db, 2)? else {
        return Ok(None);
    };
    execute(db, rails, job).map(Some)
}
fn execute(
    db: &mut Connection,
    rails: &[OptionRail],
    (seq, lease, attempts): Claim,
) -> Result<(bool, u64)> {
    let now = Instant::now();
    let result = dispatch(db, rails, seq);
    let ms = now.elapsed().as_millis() as u64;
    let cooldown = result
        .as_ref()
        .err()
        .and_then(|e| e.downcast_ref::<RetryRead>())
        .map(|e| e.0);
    let (state, delay, reason) = match result.as_deref() {
        Err(_) if cooldown.is_some() && attempts < 10 => {
            ("pending", cooldown.unwrap_or(5), "provider read deferred")
        }
        Ok("created") => ("ready", 0, ""),
        Ok("pending") if attempts < 45 => ("pending", 2, ""),
        Ok("delivered") => ("done", 0, ""),
        Ok("failed") => ("failed", 0, "provider failed"),
        Ok("executed") => ("executed", 0, "awaiting receipt"),
        _ => ("review", 0, "inspect provider and journal before resuming"),
    };
    let tx = db.transaction()?;
    if let Some(seconds) = cooldown {
        tx.execute("INSERT INTO cooldown VALUES(1,unixepoch()+?) ON CONFLICT(id) DO UPDATE SET until=max(until,excluded.until)",[seconds])?;
    }
    check(tx.execute("UPDATE settlement SET state=?,due=unixepoch()+?,reason=?,lease=NULL,updated=unixepoch() WHERE seq=? AND lease=?",params![state,delay,reason,seq,lease])?==1,"stale worker")?;
    tx.execute(
        "INSERT INTO metrics(seq,ms,result) VALUES(?,?,?)",
        params![seq, ms as i64, state],
    )?;
    tx.commit()?;
    if let Err(e) = result
        && state == "review"
    {
        eprintln!("Journal {seq} needs review: {e}");
    }
    if state == "done" && !cfg!(test) {
        println!("Journal {seq} - delivered")
    }
    Ok((
        cooldown.is_some() || matches!(state, "review" | "failed"),
        ms,
    ))
}
pub fn resume(db: &Connection, seq: i64) -> Result<()> {
    check(db.execute("UPDATE settlement SET state='ready',attempts=0,due=0,reason=NULL WHERE seq=? AND state IN ('review','executed')",[seq])?==1,"not awaiting review")
}

struct Governor {
    width: usize,
    max: usize,
    rate: usize,
    ceiling: usize,
}
impl Governor {
    fn observe(&mut self, slow: bool) {
        if slow {
            self.width = (self.width / 2).max(1);
            self.rate = (self.rate / 2).max(1)
        } else {
            self.width = (self.width + 1).min(self.max);
            self.rate = (self.rate + 1).min(self.ceiling)
        }
    }
}
pub fn drain(file: &str, rails: &[OptionRail], max: usize, rate: usize, watch: bool) -> Result<()> {
    check(
        (1..=4).contains(&max)
            && (1..=500).contains(&rate)
            && !rails.iter().any(|r| r.provider.interactive()),
        "invalid worker settings or interactive rail",
    )?;
    let db = crate::open(file)?;
    let mut g = Governor {
        width: 1,
        max,
        rate,
        ceiling: rate,
    };
    let mut db = db;
    let start = Instant::now();
    let mut done = 0;
    std::thread::scope(|scope| -> Result<()> {
        use std::sync::mpsc;
        let (finished, results) = mpsc::channel();
        let mut senders = Vec::new();
        let mut idle = [vec![], vec![], vec![]];
        for (stage, pool) in idle.iter_mut().enumerate() {
            for i in 0..max {
                let (tx, rx) = mpsc::sync_channel::<Claim>(1);
                let index = senders.len();
                pool.push(index);
                senders.push(tx);
                let reply = finished.clone();
                let mut conn = crate::open(file)?;
                std::thread::Builder::new()
                    .name(format!("{}-{i}", STAGES[stage]))
                    .spawn_scoped(scope, move || {
                        for job in rx {
                            let out = execute(&mut conn, rails, job).map_err(|e| e.to_string());
                            if reply.send((stage, index, out)).is_err() {
                                break;
                            }
                        }
                    })?;
            }
        }
        drop(finished);
        let mut health = None;
        let mut up = 0;
        let mut active = 0usize;
        let mut issued = 0;
        let mut next = Instant::now();
        let mut last_update = None;
        let mut last_progress = Instant::now();
        loop {
            if health.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(30)) {
                up = monitor(&db, rails)?;
                health = Some(Instant::now());
            }
            if up == 0 {
                check(watch, "no healthy provider; queued work retained")?;
            }
            if last_update != Some((g.width, g.rate)) {
                db.execute(
                    "INSERT OR REPLACE INTO scheduler VALUES(1,?,?,unixepoch())",
                    params![g.width as i64, g.rate as i64],
                )?;
                last_update = Some((g.width, g.rate));
            }
            if up > 0 && active < g.width && Instant::now() >= next {
                let turn = [2, 1, 2, 0][issued % 4];
                if let Some((stage, job)) = claim(&mut db, turn)? {
                    let index = idle[stage].pop().ok_or("pool accounting")?;
                    senders[index].send(job).map_err(|_| "worker stopped")?;
                    active += 1;
                    issued += 1;
                    next = Instant::now() + Duration::from_secs_f64(1. / g.rate as f64);
                    continue;
                }
                if active == 0 && !watch {
                    let waiting:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM settlement WHERE state IN ('ready','pending','running'))",[],|r|r.get(0))?;
                    if !waiting {
                        break;
                    }
                    check(!db.query_row("SELECT EXISTS(SELECT 1 FROM settlement WHERE state IN ('failed','review'))",[],|r|r.get::<_,bool>(0))?,"manual review needed; dependent jobs retained")?;
                    check(
                        last_progress.elapsed() < Duration::from_secs(330),
                        "stalled queue; check funding or lease",
                    )?;
                }
                next = Instant::now() + Duration::from_millis(100);
            }
            let timeout = if active >= g.width || up == 0 {
                Duration::from_millis(250)
            } else {
                next.saturating_duration_since(Instant::now())
            };
            match results.recv_timeout(timeout) {
                Ok((stage, index, result)) => {
                    let (failed, ms) = result?;
                    idle[stage].push(index);
                    active -= 1;
                    done += 1;
                    last_progress = Instant::now();
                    g.observe(failed || ms > 2000);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("workers disconnected".into()),
            }
        }
        Ok(())
    })?;
    println!(
        "{done} provider steps in {:.3}s",
        start.elapsed().as_secs_f64()
    );
    check(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM settlement WHERE state!='done')",
            [],
            |r| r.get::<_, bool>(0),
        )?,
        "incomplete settlements",
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adaptive() {
        let mut g = Governor {
            width: 4,
            max: 4,
            rate: 16,
            ceiling: 16,
        };
        g.observe(true);
        assert_eq!((g.width, g.rate), (2, 8));
        g.observe(false);
        assert_eq!((g.width, g.rate), (3, 9));
    }
}
