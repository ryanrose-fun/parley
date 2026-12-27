use super::*;

pub fn install(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;

    let v: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure(v <= 2, CONFLICT)?;
    if v < 2 {
        tx.execute_batch(
            "DROP TRIGGER IF EXISTS book_event; DROP VIEW IF EXISTS expected_postings;",
        )?;
    }
    tx.execute_batch(include_str!("ledger.sql"))?;
    if v == 0 {
        tx.execute(
            "INSERT INTO journal SELECT * FROM expected_postings ORDER BY seq",
            [],
        )?;
    }
    if v < 2 {
        tx.execute_batch("PRAGMA user_version=2;")?;
    }
    ensure(
        reconcile(&tx)?["balanced"] == true,
        Error(S::CONFLICT, "reconciliation_failed"),
    )?;
    tx.commit()?;
    Ok(())
}
include!("reconcile.rs");
pub fn report(db: &dyn Store, u: &User, id: &str, after: i64) -> Result<Value> {
    if id == "reconcile" && u.role == "operator" {
        return reconcile(db);
    }
    ensure(
        u.role == "operator" || (u.role == "owner" && u.id == id),
        DENIED,
    )?;
    let account = if u.role == "operator" && id == "journal" {
        None
    } else {
        Some(format!("owner:{id}"))
    };
    let mut entries = vec![];
    for r in db.rows("SELECT j.seq,l.at,l.target,l.action,j.debit,j.credit,j.pence FROM journal j JOIN log l USING(seq) WHERE j.seq>? AND (CAST(? AS TEXT) IS NULL OR debit=? OR credit=?) ORDER BY j.seq LIMIT 100",params![after,account,account,account])?{
      entries.push(json!({"seq":r.col::<i64>(0)?,"at":r.col::<i64>(1)?,"target":r.col::<String>(2)?,"action":r.col::<String>(3)?,"debit":r.col::<String>(4)?,"credit":r.col::<String>(5)?,"pence":r.col::<i64>(6)?}));
    }
    Ok(json!({"currency":"GBP","entries":entries}))
}
