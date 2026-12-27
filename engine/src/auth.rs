use super::*;
use sha2::{Digest, Sha256};
pub fn digest(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}
fn credential() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(internal)?;
    Ok(format!("parley_{:064x}", Sha256::digest(bytes)))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    initial_pence: i64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub actions: Vec<String>,
    pub counterparties: Vec<String>,
    pub categories: Vec<String>,
    pub per_transaction: i64,
    pub daily: i64,
    pub monthly: i64,
    pub total: i64,
    pub approval_above: i64,
    pub expires_at: i64,
}
pub struct User {
    pub id: String,
    pub owner: String,
    pub role: String,
    pub policy: Option<Policy>,
}
pub fn now(_db: &dyn Store) -> Result<i64> {
    #[cfg(target_arch="wasm32")]
    return Ok((js_sys::Date::now()/1000.0) as i64);
    #[cfg(not(target_arch="wasm32"))]
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(internal)?
        .as_secs() as i64)
}
impl Policy {
    fn validate(&self, db: &dyn Store) -> Result<()> {
        ensure(
            [&self.actions, &self.counterparties, &self.categories]
                .iter()
                .all(|v| !v.is_empty() && v.len() <= 64 && v.iter().all(|s| valid(s))),
            BAD,
        )?;
        ensure(
            self.actions.iter().all(|s| {
                matches!(
                    s.as_str(),
                    "read"
                        | "proposed"
                        | "accepted"
                        | "funded"
                        | "submitted"
                        | "released"
                        | "refunded"
                        | "disputed"
                        | "cancelled"
                        | "expired"
                )
            }),
            BAD,
        )?;
        ensure(
            self.expires_at > now(db)?
                && self.approval_above >= 0
                && self.per_transaction > 0
                && self.daily > 0
                && self.monthly > 0
                && self.total > 0,
            BAD,
        )
    }
    pub fn budget(&self, db: &dyn Store, id: &str, amount: i64) -> Result<()> {
        let at = now(db)?;
        let day_start = at - at % 86400;
        let month_start = day_start
            - (time::OffsetDateTime::from_unix_timestamp(at)
                .map_err(internal)?
                .day() as i64
                - 1)
                * 86400;
        let row=db.one("SELECT CAST(coalesce(sum(amount) FILTER(WHERE at>=?),0) AS BIGINT), CAST(coalesce(sum(amount) FILTER(WHERE at>=?),0) AS BIGINT), CAST(coalesce(sum(amount),0) AS BIGINT) FROM spend WHERE agent=?",params![day_start,month_start,id])?;
        let (day, month, total) = (row.col::<i64>(0)?, row.col::<i64>(1)?, row.col::<i64>(2)?);
        ensure(
            amount <= self.daily - day
                && amount <= self.monthly - month
                && amount <= self.total - total,
            Error(S::FORBIDDEN, "budget_exceeded"),
        )
    }
}
pub fn authenticate(db: &dyn Store, hash: &[u8]) -> Result<User> {
    let r = db
        .rows(
            "SELECT id,owner,role,policy FROM principals WHERE digest=?",
            params![hash],
        )?
        .pop()
        .ok_or(UNAUTH)?;
    let (id, owner, role, raw): (String, String, String, Option<String>) =
        (r.col(0)?, r.col(1)?, r.col(2)?, r.col(3)?);
    let policy: Option<Policy> = raw.map(|s| serde_json::from_str(&s)).transpose()?;
    if let Some(p) = &policy {
        ensure(p.expires_at > now(db)?, UNAUTH)?;
    }
    Ok(User {
        id,
        owner,
        role,
        policy,
    })
}
pub fn issue(
    db: &dyn Store,
    id: &str,
    owner: &str,
    role: &str,
    policy: Option<&Policy>,
    balance: i64,
) -> Result<String> {
    let token = credential()?;
    ensure(db.run("INSERT INTO principals(id,owner,role,digest,policy,balance) VALUES(?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING",params![id,owner,role,digest(&token),policy.map(serde_json::to_string).transpose()?,balance])?==1,CONFLICT)?;
    audit(
        db,
        if role == "agent" { owner } else { "operator" },
        id,
        "created",
        json!({"role":role,"policy":policy,"initial_pence":balance}),
    )?;
    Ok(token)
}
pub fn manage(db: &dyn Store, u: &User, id: &str, op: Op) -> Result<Value> {
    match op {
        Op::Owner(o) => {
            ensure(u.role == "operator", DENIED)?;
            ensure((0..=1_000_000_000_000).contains(&o.initial_pence), BAD)?;
            return Ok(json!({"id":id,"token":issue(db,id,id,"owner",None,o.initial_pence)?}));
        }
        Op::Agent(p) => {
            ensure(u.role == "owner", DENIED)?;
            p.validate(db)?;
            return Ok(json!({"id":id,"token":issue(db,id,&u.id,"agent",Some(&p),0)?}));
        }
        _ => (),
    }
    let r = db.one(
        "SELECT owner,role,digest IS NOT NULL,balance,policy FROM principals WHERE id=?",
        params![id],
    )?;
    let (owner, role, active, balance, policy): (String, String, bool, i64, Option<String>) =
        (r.col(0)?, r.col(1)?, r.col(2)?, r.col(3)?, r.col(4)?);
    let manages = u.role == "owner" && owner == u.id;
    let admin = u.role == "operator";
    let current = policy
        .as_deref()
        .map(serde_json::from_str::<Policy>)
        .transpose()?;
    let db_now = now(db)?;
    let expired = current
        .as_ref()
        .is_some_and(|grant| grant.expires_at <= db_now);
    match op {
        Op::Me => {
            ensure(manages || admin || u.id == id, DENIED)?;
            Ok(
                json!({"id":id,"owner":owner,"role":role,"credential_enabled":active && !expired,"available_pence":if role=="owner"{Some(balance)}else{None},"policy":current}),
            )
        }
        Op::Rotate => {
            ensure(manages || (admin && u.id == id), DENIED)?;
            ensure(active, CONFLICT)?;
            let token = credential()?;
            db.run(
                "UPDATE principals SET digest=? WHERE id=?",
                params![digest(&token), id],
            )?;
            audit(db, &u.id, id, "rotated", Value::Null)?;
            Ok(json!({"id":id,"token":token}))
        }
        Op::Revoke => {
            ensure(manages && role == "agent", DENIED)?;
            if active {
                db.run("UPDATE principals SET digest=NULL WHERE id=?", params![id])?;
                audit(db, &u.id, id, "revoked", Value::Null)?;
            }
            Ok(json!({"id":id,"revoked":true}))
        }
        Op::Policy(p) => {
            ensure(manages && role == "agent", DENIED)?;
            ensure(active, CONFLICT)?;
            p.validate(db)?;
            db.run(
                "UPDATE principals SET policy=? WHERE id=?",
                params![serde_json::to_string(&p)?, id],
            )?;
            audit(db, &u.id, id, "policy", json!(p))?;
            // Never reactivate a previously expired bearer key on renewal.
            if expired {
                let token = credential()?;
                db.run(
                    "UPDATE principals SET digest=? WHERE id=?",
                    params![digest(&token), id],
                )?;
                audit(db, &u.id, id, "renewed", Value::Null)?;
                return Ok(json!({"policy": p, "token": token}));
            }
            Ok(json!(p))
        }
        _ => Err(BAD),
    }
}
