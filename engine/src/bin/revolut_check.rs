//! Independent operator diagnostic. Never linked into the Worker or settlement engine.
use parley::{Result, check};
use reqwest::{
    blocking::Client,
    header::{AUTHORIZATION, HeaderValue},
    redirect::Policy,
};
use serde::Deserialize;
use std::{
    io::{self, IsTerminal, Read},
    time::Duration,
};

const ACCOUNTS: &str = "https://sandbox-b2b.revolut.com/api/1.0/accounts";
const MAX_BYTES: u64 = 512 * 1024;

#[derive(Deserialize)]
struct Account {
    id: String,
    currency: String,
    state: String,
}
fn summary(raw: &[u8]) -> Result<(usize, usize)> {
    check(raw.len() <= MAX_BYTES as usize, "Oversize response")?;
    let accounts: Vec<Account> =
        serde_json::from_slice(raw).map_err(|_| "Unexpected account list")?;
    let mut seen = std::collections::BTreeSet::new();
    let mut active = 0;
    for a in &accounts {
        check(
            !a.id.trim().is_empty()
                && seen.insert(&a.id)
                && !a.state.is_empty()
                && !a.currency.is_empty(),
            "Invalid or duplicate account",
        )?;
        if a.currency == "GBP" && a.state == "active" {
            active += 1;
        }
    }
    Ok((accounts.len(), active))
}
fn read_accounts() -> Result<Vec<u8>> {
    check(
        !io::stdin().is_terminal(),
        "Use the private hidden prompt in ops/revolut-check.ps1",
    )?;
    let mut key = String::new();
    io::stdin().take(4097).read_to_string(&mut key)?;
    let key = key.trim();
    check(
        (16..4096).contains(&key.len())
            && key.bytes().all(|c| c.is_ascii_graphic())
            && !key.starts_with("pc_"),
        "Expected a sandbox Business API key",
    )?;
    let mut auth = HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "Invalid header")?;
    auth.set_sensitive(true);
    let client = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()?;
    let response = client
        .get(ACCOUNTS)
        .header(AUTHORIZATION, auth)
        .send()
        .map_err(|_| "Sandbox account query failed")?;
    check(
        response.status() == 200,
        "Sandbox denied the account query or returned an unexpected status",
    )?;
    let mut data = Vec::new();
    response.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    Ok(data)
}
fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mode, data) = if args.is_empty() {
        (
            "OFFLINE SAMPLE",
            br#"[{"id":"example","currency":"GBP","state":"active"}]"#.to_vec(),
        )
    } else if args == ["--sandbox-read-only"] {
        ("SANDBOX READ ONLY", read_accounts()?)
    } else {
        return Err(
            "Run without arguments for an offline sample, or use ops/revolut-check.ps1".into(),
        );
    };
    let (n, gbp) = summary(&data)?;
    println!(
        "{mode} | {n} accounts | {gbp} active GBP | payments disabled | client funds prohibited"
    );
    check(gbp > 0, "No active GBP account found")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simulated_accounts_only() {
        assert_eq!(summary(br#"[{"id":"a","currency":"GBP","state":"active","balance":123},{"id":"b","currency":"GBP","state":"inactive"},{"id":"c","currency":"EUR","state":"active"}]"#).unwrap(),(3,1));
        assert!(summary(br#"[{"id":"a","currency":"GBP","state":"active"},{"id":"a","currency":"GBP","state":"active"}]"#).is_err());
        assert!(summary(br#"{"message":"unauthorised"}"#).is_err());
        assert_eq!(
            reqwest::Url::parse(ACCOUNTS).unwrap().host_str(),
            Some("sandbox-b2b.revolut.com")
        );
    }
}
