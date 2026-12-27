//! TrueLayer Payments v3. Only fixed sandbox origins and synthetic customers.
use crate::{
    Result, check,
    rails::{Job, Leg, Outcome, Provider, Route},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p521::{
    SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer},
    pkcs8::DecodePrivateKey,
};
use reqwest::{blocking::Client, redirect::Policy};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{env, io::IsTerminal, time::Duration};
const API: &str = "https://api.truelayer-sandbox.com";
const AUTH: &str = "https://auth.truelayer-sandbox.com/connect/token";
pub struct Sandbox {
    client: Client,
    merchant: String,
    client_id: String,
    secret: String,
    kid: String,
    key: SigningKey,
}
fn valid(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
fn field<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v[name]
        .as_str()
        .ok_or_else(|| "missing TrueLayer field".into())
}
fn signed(key: &SigningKey, kid: &str, path: &str, reference: &str, body: &str) -> Result<String> {
    let header = B64.encode(serde_json::to_vec(
        &json!({"alg":"ES512","kid":kid,"tl_version":"2","tl_headers":"Idempotency-Key"}),
    )?);
    let payload = B64.encode(format!("POST {path}\nIdempotency-Key: {reference}\n{body}"));
    let signature: Signature = key
        .try_sign(format!("{header}.{payload}").as_bytes())
        .map_err(|_| "signing failed")?;
    Ok(format!("{header}..{}", B64.encode(signature.to_bytes())))
}
fn request(j: &Job<'_>, merchant: &str) -> Result<(String, Value)> {
    let amount = j.route.pence;
    let reference = format!("Parley{}", &j.reference[..12]);
    Ok(match j.leg {
        Leg::Fee => return Err("unsupported split".into()),
        Leg::Fund => (
            "/v3/payments".into(),
            json!({"amount_in_minor":amount,"currency":"GBP",
 "payment_method":{"type":"bank_transfer","provider_selection":{"type":"user_selected","scheme_selection":{"type":"user_selected","allow_remitter_fee":false}},
 "beneficiary":{"type":"merchant_account","merchant_account_id":merchant}},
 "user":{"name":"Alex Example","email":"alex@example.com"}}),
        ),
        Leg::Release => (
            "/v3/payouts".into(),
            json!({"merchant_account_id":merchant,"amount_in_minor":amount,"currency":"GBP",
 "beneficiary":{"type":"external_account","account_holder_name":"Jonathan Sandbridge","account_identifier":{"type":"sort_code_account_number","sort_code":"040668","account_number":"00000871"},"reference":reference}}),
        ),
        Leg::Refund => {
            let id = j
                .funding
                .as_deref()
                .filter(|s| valid(s))
                .ok_or("missing payment")?;
            (
                format!("/v3/payments/{id}/refunds"),
                json!({"amount_in_minor":amount,"reference":reference}),
            )
        }
    })
}
impl Sandbox {
    pub fn new() -> Result<Self> {
        let pem = std::fs::read_to_string(env::var("TL_SANDBOX_KEY_FILE")?)?;
        let private = SecretKey::from_pkcs8_pem(&pem)
            .or_else(|_| SecretKey::from_sec1_pem(&pem))
            .map_err(|_| "expected P-521 signing key")?;
        let key = SigningKey::from_bytes(&private.to_bytes()).map_err(|_| "invalid key")?;
        Ok(Self {
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(20))
                .build()?,
            merchant: env::var("TL_SANDBOX_MERCHANT")?,
            client_id: env::var("TL_SANDBOX_CLIENT_ID")?,
            secret: env::var("TL_SANDBOX_CLIENT_SECRET")?,
            kid: env::var("TL_SANDBOX_KID")?,
            key,
        })
    }
    fn token(&self) -> Result<String> {
        let response: Value = self
            .client
            .post(AUTH)
            .form(&[
                ("grant_type", "client_credentials"),
                ("scope", "payments"),
                ("client_id", &self.client_id),
                ("client_secret", &self.secret),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        Ok(field(&response, "access_token")?.into())
    }
}
impl Provider for Sandbox {
    fn interactive(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "truelayer"
    }
    fn scope(&self) -> String {
        format!("{}:{}", self.client_id, self.merchant)
    }
    fn supports(&self, r: &Route) -> bool {
        r.platform.is_none()
            && r.source == "hosted-uk"
            && r.destination == "test-040668-00000871"
            && valid(&self.merchant)
    }
    fn advance(&self, db: &Connection, j: &Job<'_>) -> Result<Outcome> {
        check(
            cfg!(feature = "truelayer-network"),
            "TrueLayer network disabled in this build",
        )?;
        let (path, body) = request(j, &self.merchant)?;
        let token = self.token()?;
        let reply: Value = if let Some(id) = &j.receipt {
            check(valid(id), "invalid receipt")?;
            self.client
                .get(format!("{API}{path}/{id}"))
                .bearer_auth(token)
                .send()?
                .error_for_status()?
                .json()?
        } else {
            check(
                j.leg != Leg::Fund || std::io::stdout().is_terminal(),
                "hosted consent needs a private interactive terminal",
            )?;
            check(
                j.fresh
                    || db.query_row(
                        "SELECT unixepoch()-started BETWEEN 0 AND 600 FROM bank_jobs WHERE seq=?",
                        [j.seq],
                        |r| r.get(0),
                    )?,
                "ambiguous request too old; check sandbox console",
            )?;
            let body = body.to_string();
            let signature = signed(&self.key, &self.kid, &path, &j.reference, &body)?;
            self.client
                .post(format!("{API}{path}"))
                .bearer_auth(token)
                .header("Content-Type", "application/json")
                .header("Idempotency-Key", &j.reference)
                .header("Tl-Signature", signature)
                .body(body)
                .send()?
                .error_for_status()?
                .json()?
        };
        let id = field(&reply, "id")?.to_owned();
        check(
            valid(&id) && j.receipt.as_ref().is_none_or(|v| *v == id),
            "unexpected resource",
        )?;
        if j.receipt.is_none() && j.leg == Leg::Fund {
            let resource = field(&reply, "resource_token")?;
            let mut url = reqwest::Url::parse("https://payment.truelayer-sandbox.com/payments")?;
            let mut fragment = reqwest::Url::parse("https://localhost/")?;
            fragment
                .query_pairs_mut()
                .append_pair("payment_id", &id)
                .append_pair("resource_token", resource)
                .append_pair("return_uri", "https://console.truelayer.com/redirect-page");
            url.set_fragment(fragment.query());
            println!("Private sandbox consent link. Do not share or log.\n{url}");
        }
        classify(j, &reply, id)
    }
}
fn classify(j: &Job<'_>, v: &Value, id: String) -> Result<Outcome> {
    if j.receipt.is_some() {
        check(
            v["amount_in_minor"] == j.route.pence
                && (v["currency"] == "GBP"
                    || (j.leg == Leg::Refund && v.get("currency").is_none())),
            "TrueLayer amount mismatch",
        )?;
    }
    Ok(match field(v, "status")? {
        "failed" | "rejected" | "cancelled" => Outcome::Failed(id),
        "settled" if j.leg == Leg::Fund && j.receipt.is_some() => Outcome::Delivered(id),
        "executed" if j.leg != Leg::Fund => Outcome::Executed(id),
        _ => Outcome::Pending(id),
    })
}
/// Synthetic TrueLayer responses, using the same request builder and state checks.
pub struct Offline;
impl Provider for Offline {
    fn interactive(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "truelayer-offline"
    }
    fn scope(&self) -> String {
        "sandbox-fixtures".to_owned()
    }
    fn supports(&self, r: &Route) -> bool {
        r.platform.is_none() && r.source == "hosted-uk" && r.destination == "test-040668-00000871"
    }
    fn advance(&self, db: &Connection, j: &Job<'_>) -> Result<Outcome> {
        let (path, body) = request(j, "test-merchant")?;
        check(
            path.starts_with("/v3/") && body["amount_in_minor"] == j.route.pence,
            "invalid offline request",
        )?;
        let id = format!("test-{}", j.reference);
        let state = match (j.leg, j.receipt.is_some()) {
            (Leg::Fund, false) => "authorization_required",
            (Leg::Fund, true) => {
                let approved: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM bank_approvals WHERE seq=? AND ref=?)",
                    rusqlite::params![j.seq, j.reference],
                    |r| r.get(0),
                )?;
                if !approved {
                    return Ok(Outcome::Pending(id));
                }
                "settled"
            }
            (_, false) => "pending",
            (_, true) => "executed",
        };
        let reply = json!({"status":state,"amount_in_minor":j.route.pence,"currency":"GBP"});
        let result = classify(j, &reply, id)?;
        if matches!(result, Outcome::Delivered(_) | Outcome::Executed(_)) {
            crate::rails::Local("truelayer-offline").advance(db, j)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signing_round_trip() -> Result<()> {
        use p521::ecdsa::{VerifyingKey, signature::Verifier};
        let secret = SecretKey::random(&mut p521::elliptic_curve::rand_core::OsRng);
        let key = SigningKey::from_bytes(&secret.to_bytes()).unwrap();
        let header = signed(&key, "fixture", "/v3/payments", "abc", "{}")?;
        let (h, s) = header.split_once("..").unwrap();
        let sig = Signature::from_slice(&B64.decode(s)?).unwrap();
        let msg = format!(
            "{h}.{}",
            B64.encode("POST /v3/payments\nIdempotency-Key: abc\n{}")
        );
        VerifyingKey::from(&key)
            .verify(msg.as_bytes(), &sig)
            .unwrap();
        Ok(())
    }
}
