pub fn reconcile(db: &dyn Store) -> Result<Value> {
    let mismatch:i64=db.one("SELECT (SELECT count(*) FROM (SELECT * FROM expected_postings EXCEPT SELECT * FROM journal) a)+(SELECT count(*) FROM (SELECT * FROM journal EXCEPT SELECT * FROM expected_postings) b)",&[])?.col(0)?;
    let mut bad = vec![];
    for r in db.rows("WITH actual AS (SELECT account,CAST(sum(movement) AS BIGINT) AS amount FROM legs GROUP BY account) SELECT account,coalesce(e.amount,0),coalesce(a.amount,0) FROM expected_balances e FULL JOIN actual a USING(account) WHERE coalesce(e.amount,0)<>coalesce(a.amount,0)",&[])?{
 bad.push(json!({"account":r.col::<String>(0)?,"expected":r.col::<i64>(1)?,"actual":r.col::<i64>(2)?}));
 }
    let r = db.one(
        "SELECT count(*),CAST(coalesce(sum(pence),0) AS BIGINT) FROM journal",
        &[],
    )?;
    let count: i64 = r.col(0)?;
    let total: i64 = r.col(1)?;
    Ok(
        json!({"balanced":bad.is_empty()&&mismatch==0,"discrepancies":bad,"posting_errors":mismatch,"entries":count,"debits_pence":total,"credits_pence":total,"currency":"GBP"}),
    )
}
