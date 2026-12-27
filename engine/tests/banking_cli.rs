//! End-to-end test from real HTTP journal to authenticated banking subprocesses.
use parley::{Result, check};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
};
struct Server(Child, PathBuf);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(self.1.with_file_name(format!("journal.db{suffix}")));
        }
        let _ = std::fs::remove_dir(self.1.parent().unwrap());
    }
}
#[test]
fn service_and_sandbox_cli() -> Result<()> {
    let tmp = std::env::temp_dir().join(format!(
        "parley-cli-{}-{}",
        std::process::id(),
        getrandom::u64().unwrap()
    ));
    std::fs::create_dir(&tmp)?;
    let db = tmp.join("journal.db");
    let api = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_parley"));
        cmd.env_remove("PARLEY_POSTGRES")
            .env_remove("GRIFFIN_SANDBOX_KEY")
            .env("PARLEY_DB", &db)
            .env("PARLEY_PORT", "0");
        cmd
    };
    let init = api().arg("init").output()?;
    check(init.status.success(), "init failed")?;
    let token = String::from_utf8(init.stdout)?;
    let op = token.trim();
    let mut server = Server(api().stdout(Stdio::piped()).spawn()?, db.clone());
    let line = BufReader::new(server.0.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()?;
    let base = line
        .split_whitespace()
        .find(|s| s.starts_with("http://127.0.0.1:"))
        .ok_or("no listener")?;
    let client = Client::builder().no_proxy().build()?;
    let post = |who: &str, path: &str, v: Value| -> Result<Value> {
        Ok(client
            .post(format!("{base}/{path}"))
            .bearer_auth(who)
            .json(&v)
            .send()?
            .error_for_status()?
            .json()?)
    };
    let owner = |id: &str, amount: i64| -> Result<String> {
        Ok(
            post(op, &format!("owners/{id}"), json!({"initial_pence":amount}))?["token"]
                .as_str()
                .unwrap()
                .to_string(),
        )
    };
    let buyer = owner("buyer", 1000)?;
    let seller = owner("seller", 0)?;
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        + 1200;
    let grant = post(
        &buyer,
        "agents/bot",
        json!({"actions":["proposed","funded","released","read"],"categories":["general"],"counterparties":["seller"],"per_transaction":500,"daily":1000,"monthly":1000,"total":1000,"approval_above":500,"expires_at":expires}),
    )?;
    let agent = grant["token"].as_str().unwrap();
    let cli = |who: &str, args: &[&str]| -> Result<String> {
        let res = Command::new(env!("CARGO_BIN_EXE_banking"))
            .env("PARLEY_DB", &db)
            .env("PARLEY_TOKEN", who)
            .env_remove("GRIFFIN_SANDBOX_KEY")
            .args(args)
            .output()?;
        if !res.status.success() {
            return Err(String::from_utf8_lossy(&res.stderr).into_owned().into());
        }
        Ok(String::from_utf8(res.stdout)?.trim().into())
    };
    let rail = "truelayer-offline";
    cli(&buyer, &["link", rail, "hosted-uk", "600"])?;
    cli(&seller, &["link", rail, "test-040668-00000871", "600"])?;
    cli(&buyer, &["permit", rail, "bot", "500", "1000", "300"])?;
    for (name, end) in [("sale", "released"), ("return", "refunded")] {
        let path = format!("agreements/{name}");
        client
            .put(format!("{base}/{path}"))
            .bearer_auth(agent)
            .json(&json!({"buyer":"bot","seller":"seller","amount_pence":500,"condition":name}))
            .send()?
            .error_for_status()?;
        let act = |who: &str, a: &str| post(who, &format!("{path}/actions"), json!({"action":a}));
        act(&seller, "accepted")?;
        act(agent, "funded")?;
        let latest = || -> Result<String> {
            let journal: Value = client
                .get(format!("{base}/ledger/journal"))
                .bearer_auth(op)
                .send()?
                .error_for_status()?
                .json()?;
            Ok(journal["entries"].as_array().unwrap().last().unwrap()["seq"].to_string())
        };
        let id = latest()?;
        let step = |id: &str| cli(op, &["step", "rails.truelayer.json", id]);
        assert_eq!(step(&id)?, "pending");
        assert!(cli(&seller, &["approve-offline", &id]).is_err());
        assert_eq!(step(&id)?, "pending");
        cli(&buyer, &["approve-offline", &id])?;
        assert_eq!(step(&id)?, "delivered");
        if end == "released" {
            act(&seller, "submitted")?;
            act(agent, end)?;
        } else {
            act(&seller, end)?;
        }
        let seq = latest()?;
        assert_eq!(step(&seq)?, "pending");
        assert_eq!(step(&seq)?, "executed");
        assert_eq!(step(&seq)?, "executed");
    }
    let mut dash = Command::new(env!("CARGO_BIN_EXE_banking"))
        .env("PARLEY_DB", &db)
        .env("PARLEY_TOKEN", op)
        .args(["dashboard", "0"])
        .stdout(Stdio::piped())
        .spawn()?;
    let line = BufReader::new(dash.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()?;
    let (url, secret) = line
        .split_whitespace()
        .last()
        .unwrap()
        .split_once('#')
        .unwrap();
    let response = client.get(url).send()?.text()?;
    let endpoint = format!("{url}snapshot");
    let denied = client.get(&endpoint).send()?.status();
    let snap: Value = client
        .get(&endpoint)
        .bearer_auth(secret)
        .send()?
        .error_for_status()?
        .json()?;
    dash.kill()?;
    dash.wait()?;
    assert_eq!(denied, 401);
    assert!(response.contains("Settlement operations"));
    assert_eq!(snap["funded"], 1000);
    let status = cli(op, &["status"])?;
    println!("{status}");
    assert_eq!(status.lines().count(), 4);
    let c = parley::griffin::open(db.to_str().unwrap())?;
    assert_eq!(
        c.query_row("SELECT count(*) FROM bank_moves", [], |r| r
            .get::<_, i64>(0))?,
        4
    );
    assert_eq!(c.query_row("SELECT sum(CASE WHEN source='pool-truelayer-offline' THEN -pence ELSE pence END) FROM bank_moves",[],|r|r.get::<_,i64>(0))?,0);
    let ledger: Value = client
        .get(format!("{base}/ledger/reconcile"))
        .bearer_auth(op)
        .send()?
        .error_for_status()?
        .json()?;
    assert_eq!(ledger["balanced"], true);
    Ok(())
}
