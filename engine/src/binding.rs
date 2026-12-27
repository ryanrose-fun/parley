//! Provider-independent account bindings. Only digests enter policy records.
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub fn fingerprint(rail: &str, account: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("parley:account:{rail}\0{account}"))
    )
}
pub fn snapshot(db: &Connection, owner: &str) -> rusqlite::Result<Value> {
    let mut accounts = std::collections::BTreeMap::new();
    let table = |name: &str| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?)",
            [name],
            |r| r.get::<_, bool>(0),
        )
    };
    if table("bank_links")? {
        let mut stmt = db
            .prepare("SELECT rail,account FROM bank_links WHERE owner=? AND expires>unixepoch()")?;
        let mut rows = stmt.query([owner])?;
        while let Some(row) = rows.next()? {
            let rail = row.get::<_, String>(0)?;
            let id = fingerprint(&rail, &row.get::<_, String>(1)?);
            accounts.insert(rail, id);
        }
    }
    let version: i64 = if table("bank_link_changes")? {
        db.query_row(
            "SELECT coalesce(max(seq),0) FROM bank_link_changes WHERE owner=?",
            [owner],
            |r| r.get(0),
        )?
    } else {
        0
    };
    Ok(json!({"accounts":accounts,"version":version}))
}

pub fn verify(
    db: &Connection,
    deal: &str,
    rail: &str,
    buyer: &str,
    seller: &str,
    source: &str,
    dest: &str,
) -> crate::Result<()> {
    let raw:Option<String>=db.query_row("SELECT details FROM log WHERE target=? AND action='policy_decision' AND json_extract(details,'$.deal')=? AND json_extract(details,'$.action')='funded' AND json_extract(details,'$.decision')='allow' ORDER BY seq DESC LIMIT 1",params![buyer,deal],|row|row.get(0)).optional()?;
    if let Some(raw) = raw {
        let value: Value = serde_json::from_str(&raw)?;
        let approved = &value["snapshot"];
        for (key, id, address) in [("payer", buyer, source), ("beneficiary", seller, dest)] {
            let actual = snapshot(db, id)?;
            crate::check(
                approved[key] == actual && actual["accounts"][rail] == fingerprint(rail, address),
                "account changed or missing at approval; settlement requires review",
            )?;
        }
    }
    Ok(())
}
