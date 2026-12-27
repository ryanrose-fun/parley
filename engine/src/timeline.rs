pub fn timeline(db: &dyn Store, user: &User, id: &str) -> Result<Value> {
    agreement(db, user, id, Op::Read)?;
    let mut entries = vec![];
    for r in db.rows("SELECT l.seq,l.at,l.action,l.actor,j.pence,l.details FROM log l LEFT JOIN journal j USING(seq) WHERE l.target=? AND l.action IN ('proposed','accepted','funded','submitted','released','refunded','disputed','resolve_release','resolve_refund','evidence','owner_vote','escalated','cancelled','expired','verification','team_action','platform_fee') ORDER BY l.seq",params![id])?{
        let details:Value=serde_json::from_str(&r.col::<String>(5)?)?;
        entries.push(json!({"seq":r.col::<i64>(0)?,"at":r.col::<i64>(1)?,"action":r.col::<String>(2)?,"actor":r.col::<String>(3)?,"pence":r.col::<Option<i64>>(4)?,"note":details.get("note").or_else(||details.get("reason")).and_then(Value::as_str)}));
    }
    Ok(json!(entries))
}
