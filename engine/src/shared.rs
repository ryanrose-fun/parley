const BAD: Error = Error(S::BAD_REQUEST, "invalid_input");
const DENIED: Error = Error(S::FORBIDDEN, "forbidden");
const UNAUTH: Error = Error(S::UNAUTHORIZED, "invalid_credential");
const MISSING: Error = Error(S::NOT_FOUND, "not_found");
const CONFLICT: Error = Error(S::CONFLICT, "conflict");
fn ensure(ok: bool, e: Error) -> Result<()> {
    if ok { Ok(()) } else { Err(e) }
}
fn valid(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_".contains(&c))
}
fn audit(db: &dyn Store, who: &str, target: &str, action: &str, data: Value) -> Result<()> {
    db.run(
        "INSERT INTO log(at,actor,target,action,details) VALUES(?,?,?,?,?)",
        params![now(db)?, who, target, action, data.to_string()],
    )?;
    Ok(())
}

// 50 basis points on gross pence, rounded half up without overflowing.
fn sandbox_fee(pence: i64) -> i64 {
    pence / 200 + i64::from(pence % 200 >= 100)
}
