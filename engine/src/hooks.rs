//! Signed Griffin notifications only accelerate an authenticated status read.
use crate::{Result, check};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use p521::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use rusqlite::{Connection, params};
use serde_json::Value;
use sha2::{Digest, Sha512};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const PATH: &str = "/hooks/griffin";
const COVERED: &str =
    r#"("date" "@method" "@path" "@authority" "content-type" "content-length" "content-digest")"#;
fn header<'a>(h: &'a HeaderMap, key: &str) -> Result<&'a str> {
    check(
        h.get_all(key).iter().count() == 1,
        "missing or repeated header",
    )?;
    Ok(h[key].to_str()?)
}
fn base(h: &HeaderMap, params: &str) -> Result<String> {
    Ok(format!(
        "\"date\": {}\n\"@method\": POST\n\"@path\": {PATH}\n\"@authority\": {}\n\"content-type\": {}\n\"content-length\": {}\n\"content-digest\": {}\n\"@signature-params\": {params}",
        header(h, "date")?,
        header(h, "host")?,
        header(h, "content-type")?,
        header(h, "content-length")?,
        header(h, "content-digest")?
    ))
}
fn verify(h: &HeaderMap, body: &[u8], keys: &Value, now: u64) -> Result<()> {
    let (label, params) = header(h, "signature-input")?
        .split_once('=')
        .ok_or("input")?;
    let parts = params.split(';').collect::<Vec<_>>();
    check(
        parts.len() == 5
            && parts[0] == COVERED
            && parts[4] == format!("keyid=\"{label}\"")
            && parts[3].starts_with("nonce=\"")
            && parts[3].ends_with('"')
            && parts[3].len() > 8,
        "bad parameters",
    )?;
    let created: u64 = parts[1]
        .strip_prefix("created=")
        .ok_or("created")?
        .parse()?;
    let expires: u64 = parts[2]
        .strip_prefix("expires=")
        .ok_or("expires")?
        .parse()?;
    check(
        created <= now + 30 && expires >= now && expires > created && expires - created <= 300,
        "expired",
    )?;
    check(
        header(h, "content-length")? == body.len().to_string()
            && header(h, "content-digest")?
                == format!("sha-512=:{}:", STANDARD.encode(Sha512::digest(body))),
        "digest mismatch",
    )?;
    let key = keys["keys"]
        .as_array()
        .ok_or("keys")?
        .iter()
        .find(|k| {
            k["kid"] == label
                && k["kty"] == "EC"
                && k["crv"] == "P-521"
                && k["alg"] == "ES512"
                && k["use"] == "sig"
        })
        .ok_or("unknown key")?;
    let mut point = vec![4];
    for field in ["x", "y"] {
        let v = URL_SAFE_NO_PAD.decode(key[field].as_str().ok_or("coordinate")?)?;
        check(v.len() == 66, "bad point")?;
        point.extend(v);
    }
    let sig = header(h, "signature")?
        .strip_prefix(&format!("{label}=:"))
        .and_then(|s| s.strip_suffix(':'))
        .ok_or("signature")?;
    let bytes = STANDARD.decode(sig)?;
    let signature = Signature::from_der(&bytes)
        .or_else(|_| Signature::from_slice(&bytes))
        .map_err(|_| "signature encoding")?;
    VerifyingKey::from_sec1_bytes(&point)
        .map_err(|_| "key")?
        .verify(base(h, params)?.as_bytes(), &signature)
        .map_err(|_| "signature mismatch")?;
    Ok(())
}
fn wake(db: &mut Connection, value: &Value) -> Result<()> {
    if value["event-type"] != "submission-updated" {
        return Ok(());
    }
    let id = value["event-url"]
        .as_str()
        .filter(|s| s.starts_with("/v0/events/ev."))
        .ok_or("event")?;
    let data = &value["event-payload"];
    let sub = data["submission-url"].as_str().ok_or("submission")?;
    let payment = data["payment-url"].as_str().ok_or("payment")?;
    let tx = db.transaction()?;
    if tx.execute("INSERT OR IGNORE INTO bank_events(provider,event,reference) SELECT 'griffin',?,submission FROM griffin_mirror WHERE submission=? AND payment=?",params![id,sub,payment])?==1{
 tx.execute("UPDATE settlement SET due=0 WHERE state='pending' AND seq IN (SELECT seq FROM griffin_mirror WHERE submission=? AND payment=?)",params![sub,payment])?;
 }
    tx.commit()?;
    Ok(())
}
async fn receive(
    State((file, keys)): State<(String, Arc<Value>)>,
    h: HeaderMap,
    body: Bytes,
) -> StatusCode {
    tokio::task::spawn_blocking(move || {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if verify(&h, &body, &keys, now).is_err() {
            return StatusCode::UNAUTHORIZED;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&body) else {
            return StatusCode::BAD_REQUEST;
        };
        match crate::open(&file).and_then(|mut db| wake(&mut db, &v)) {
            Ok(()) => StatusCode::NO_CONTENT,
            Err(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    })
    .await
    .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}
pub fn listen(file: String, port: u16) -> Result<()> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()?;
    let keys: Value = client
        .get("https://api.griffin.com/v0/security/public-keys")
        .send()?
        .error_for_status()?
        .json()?;
    let app = Router::new()
        .route(PATH, post(receive))
        .layer(DefaultBodyLimit::max(65536))
        .with_state((file, Arc::new(keys)));
    crate::dashboard::serve(app, port, PATH)
}
#[cfg(test)]
mod tests {
    use super::*;
    use p521::ecdsa::{SigningKey, signature::Signer};
    use serde_json::json;
    #[test]
    fn signed_submission_notification() -> Result<()> {
        let key = SigningKey::random(&mut p521::elliptic_curve::rand_core::OsRng);
        let point = VerifyingKey::from(&key).to_encoded_point(false);
        let keys = json!({"keys":[{"kid":"fixture","use":"sig","kty":"EC","alg":"ES512","crv":"P-521","x":URL_SAFE_NO_PAD.encode(point.x().unwrap()),"y":URL_SAFE_NO_PAD.encode(point.y().unwrap())}]});
        let event = json!({"event-url":"/v0/events/ev.test","event-type":"submission-updated","event-payload":{"submission-url":"sub","payment-url":"pm","submission-status":"delivered"}});
        let bytes = serde_json::to_vec(&event)?;
        let params = format!("{COVERED};created=100;expires=400;nonce=\"test\";keyid=\"fixture\"");
        let mut h = HeaderMap::new();
        h.insert("host", "sandbox.example".parse()?);
        h.insert("date", "Tue, 09 Jun 2026 12:00:00 GMT".parse()?);
        h.insert("content-type", "application/json".parse()?);
        h.insert("content-length", bytes.len().to_string().parse()?);
        h.insert(
            "content-digest",
            format!("sha-512=:{}:", STANDARD.encode(Sha512::digest(&bytes))).parse()?,
        );
        h.insert("signature-input", format!("fixture={params}").parse()?);
        let sig: Signature = key.sign(base(&h, &params)?.as_bytes());
        h.insert(
            "signature",
            format!("fixture=:{}:", STANDARD.encode(sig.to_der().as_bytes())).parse()?,
        );
        verify(&h, &bytes, &keys, 101)?;
        assert!(verify(&h, &bytes, &keys, 401).is_err());
        assert!(verify(&h, b"invalid", &keys, 101).is_err());
        h.insert("host", "other.invalid".parse()?);
        assert!(verify(&h, &bytes, &keys, 101).is_err());
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("ledger.sql"))?;
        crate::rails::install(&db)?;
        db.execute_batch("INSERT INTO log VALUES(1,0,'x','buyer','created','{\"role\":\"owner\",\"initial_pence\":5}');
 INSERT INTO settlement(seq,state,due) VALUES(1,'pending',123456);
 INSERT INTO griffin_mirror VALUES(1,'{}','pending','pm','sub');")?;
        wake(&mut db, &event)?;
        assert_eq!(
            db.query_row(
                "SELECT due FROM settlement WHERE state='pending'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        db.execute("UPDATE settlement SET due=123", [])?;
        wake(&mut db, &event)?;
        assert_eq!(
            db.query_row("SELECT due FROM settlement", [], |r| r.get::<_, i64>(0))?,
            123
        );
        Ok(())
    }
}
