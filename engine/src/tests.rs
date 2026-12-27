use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use tower::ServiceExt;
struct Fixture {
    app: App,
    op: String,
    b: String,
    s: String,
    x: String,
    a: String,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.app.file.as_ref());
    }
}
fn policy() -> Value {
    json!({"actions":["read","proposed","funded","released","disputed","cancelled","expired"],"counterparties":["seller"],"categories":["general"],"per_transaction":500,"daily":500,"monthly":900,"total":1000,"approval_above":450,"expires_at":4102444800_i64})
}
fn terms(n: i64) -> Value {
    json!({"buyer":"bot","seller":"seller","amount_pence":n,"condition":"Report"})
}
fn key(v: Value) -> String {
    v["token"].as_str().unwrap().to_owned()
}
impl Fixture {
    async fn call(&self, k: &str, m: &str, path: &str, data: Value, expected: u16) -> Value {
        let mut req = Request::builder()
            .method(m)
            .uri(path)
            .header("content-type", "application/json");
        if !k.is_empty() {
            req = req.header("authorization", format!("Bearer {k}"))
        }
        let r = router(self.app.clone())
            .oneshot(req.body(Body::from(data.to_string())).unwrap())
            .await
            .unwrap();
        let status = r.status();
        let raw = to_bytes(r.into_body(), 65536).await.unwrap();
        assert_eq!(status.as_u16(), expected, "{m} {path} {raw:?}");
        serde_json::from_slice(&raw).unwrap()
    }
    async fn new() -> Self {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).unwrap();
        let app = App::new(
            std::env::temp_dir().join(format!("parley-{}.db", u128::from_le_bytes(bytes))),
        )
        .unwrap();
        let op = issue(
            &Connection::open(app.file.as_ref()).unwrap(),
            "operator",
            "operator",
            "operator",
            None,
            0,
        )
        .unwrap();
        let mut f = Self {
            app,
            op,
            b: String::new(),
            s: String::new(),
            x: String::new(),
            a: String::new(),
        };
        f.b = key(f
            .call(
                &f.op,
                "POST",
                "/owners/buyer",
                json!({"initial_pence":1000}),
                200,
            )
            .await);
        f.s = key(f
            .call(
                &f.op,
                "POST",
                "/owners/seller",
                json!({"initial_pence":0}),
                200,
            )
            .await);
        f.x = key(f
            .call(
                &f.op,
                "POST",
                "/owners/other",
                json!({"initial_pence":0}),
                200,
            )
            .await);
        f.a = key(f.call(&f.b, "POST", "/agents/bot", policy(), 200).await);
        f
    }
    async fn act(&self, k: &str, id: &str, a: &str, status: u16) -> Value {
        self.call(
            k,
            "POST",
            &format!("/agreements/{id}/actions"),
            json!({"action":a,"note":"test"}),
            status,
        )
        .await
    }
    async fn ready(&self, id: &str, n: i64) {
        self.call(&self.a, "PUT", &format!("/agreements/{id}"), terms(n), 200)
            .await;
        self.act(&self.s, id, "accepted", 200).await;
    }
    async fn balances(&self, b: i64, s: i64) {
        for (k, id, n) in [(&self.b, "buyer", b), (&self.s, "seller", s)] {
            assert_eq!(
                self.call(k, "GET", &format!("/principals/{id}"), Value::Null, 200)
                    .await["available_pence"],
                n
            )
        }
    }
}
#[tokio::test]
async fn authenticated_lifecycle() {
    let f = Fixture::new().await;
    f.ready("a", 400).await;
    f.call(&f.a, "PUT", "/agreements/a", terms(400), 200).await;
    f.call(&f.a, "PUT", "/agreements/a", terms(399), 409).await;
    f.act(&f.a, "a", "released", 409).await;
    for _ in 0..2 {
        f.act(&f.a, "a", "funded", 200).await;
    }
    f.balances(600, 0).await;
    f.act(&f.s, "a", "submitted", 200).await;
    f.act(&f.s, "a", "released", 403).await;
    for _ in 0..2 {
        assert_eq!(
            f.act(&f.a, "a", "released", 200).await["events"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
    }
    f.balances(600, 400).await;
    f.act(&f.s, "a", "refunded", 409).await;
    assert_eq!(
        f.call(&f.op, "GET", "/audit/a", Value::Null, 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        5
    );
}
#[tokio::test]
async fn permissions_and_rotation() {
    let f = Fixture::new().await;
    f.ready("a", 400).await;
    for (k, status) in [("", 401), ("fake", 401), (&f.x, 403)] {
        f.call(k, "GET", "/agreements/a", Value::Null, status).await;
    }
    f.call(
        &f.s,
        "POST",
        "/agreements/a/actions",
        json!({"actor":"bot","action":"funded"}),
        403,
    )
    .await;
    f.call(&f.x, "DELETE", "/agents/bot", Value::Null, 403)
        .await;
    f.call(&f.a, "POST", "/agents/child", policy(), 403).await;
    f.call(
        &f.a,
        "POST",
        "/owners/self",
        json!({"initial_pence":500}),
        403,
    )
    .await;
    let new = key(f
        .call(&f.b, "POST", "/principals/bot/rotate", Value::Null, 200)
        .await);
    f.act(&f.a, "a", "funded", 401).await;
    f.act(&new, "a", "funded", 200).await;
    f.call(&f.b, "DELETE", "/agents/bot", Value::Null, 200)
        .await;
    f.call(&f.b, "POST", "/principals/bot/rotate", Value::Null, 409)
        .await;
    f.act(&new, "a", "disputed", 401).await;
    f.act(&f.b, "a", "disputed", 200).await;
}
#[tokio::test]
async fn dispute_and_resolution() {
    for (action, b, s) in [("resolve_release", 600, 400), ("resolve_refund", 1000, 0)] {
        let f = Fixture::new().await;
        f.ready("a", 400).await;
        f.act(&f.a, "a", "funded", 200).await;
        f.act(&f.s, "a", "disputed", 200).await;
        f.act(&f.s, "a", "refunded", 409).await;
        f.act(&f.b, "a", "released", 409).await;
        f.act(&f.x, "a", action, 403).await;
        f.act(&f.op, "a", action, 200).await;
        f.act(&f.op, "a", action, 200).await;
        f.balances(b, s).await;
    }
}
#[tokio::test]
async fn atomic_limits() {
    for field in ["daily", "monthly", "total"] {
        let f = Fixture::new().await;
        let mut p = policy();
        p[field] = json!(450);
        f.call(&f.b, "PUT", "/agents/bot", p, 200).await;
        f.ready("a", 250).await;
        f.ready("b", 250).await;
        let fund = |id: &'static str| {
            let app = f.app.clone();
            let key = f.a.clone();
            async move {
                let mut headers = HeaderMap::new();
                headers.insert("authorization", format!("Bearer {key}").parse().unwrap());
                serve(
                    State(app),
                    headers,
                    Path(id.to_string()),
                    Op::Act(serde_json::from_value(json!({"action":"funded"})).unwrap()),
                )
                .await
                .err()
                .map(|e| e.1)
            }
        };
        let (a, b) = tokio::join!(fund("a"), fund("b"));
        assert!([a, b].contains(&None) && [a, b].contains(&Some("budget_exceeded")));
        f.balances(750, 0).await;
    }
}
#[tokio::test]
async fn policy_checks() {
    let f = Fixture::new().await;
    for (field, v, status) in [
        ("amount_pence", json!(0), 400),
        ("amount_pence", json!(501), 403),
        ("seller", json!("other"), 403),
        ("seller", json!("buyer"), 400),
        ("category", json!("hardware"), 403),
    ] {
        let mut t = terms(400);
        t[field] = v;
        f.call(&f.a, "PUT", "/agreements/a", t, status).await;
    }
    f.ready("a", 500).await;
    f.act(&f.a, "a", "funded", 403).await;
    f.act(&f.b, "a", "funded", 200).await;
    f.act(&f.s, "a", "submitted", 200).await;
    f.act(&f.a, "a", "released", 403).await;
    f.act(&f.b, "a", "released", 200).await;
    f.balances(500, 500).await;
}
#[tokio::test]
async fn seller_agent_and_cancellation() {
    let f = Fixture::new().await;
    let mut p = policy();
    p["actions"] = json!(["accepted", "submitted", "refunded"]);
    p["counterparties"] = json!(["bot"]);
    let k = key(f.call(&f.s, "POST", "/agents/vendor", p, 200).await);
    let mut p = policy();
    p["counterparties"] = json!(["vendor"]);
    f.call(&f.b, "PUT", "/agents/bot", p, 200).await;
    let mut t = terms(400);
    t["seller"] = json!("vendor");
    for id in ["a", "b"] {
        f.call(&f.a, "PUT", &format!("/agreements/{id}"), t.clone(), 200)
            .await;
        f.act(&k, id, "accepted", 200).await;
    }
    f.act(&f.a, "a", "cancelled", 200).await;
    f.act(&f.a, "a", "funded", 409).await;
    f.act(&f.a, "b", "funded", 200).await;
    f.act(&k, "b", "refunded", 200).await;
    f.balances(1000, 0).await;
}
#[tokio::test]
async fn deadline_and_expiry() {
    let f = Fixture::new().await;
    let mut t = terms(300);
    let mut p = policy();
    let deadline = now(&Connection::open(f.app.file.as_ref()).unwrap()).unwrap() + 2;
    t["deadline"] = json!(deadline);
    p["expires_at"] = json!(deadline);
    f.call(&f.b, "PUT", "/agents/bot", p, 200).await;
    f.call(&f.a, "PUT", "/agreements/a", t, 200).await;
    f.act(&f.s, "a", "accepted", 200).await;
    f.act(&f.a, "a", "funded", 200).await;
    f.act(&f.s, "a", "expired", 409).await;
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    f.act(&f.a, "a", "expired", 401).await;
    let status = f
        .call(&f.b, "GET", "/principals/bot", Value::Null, 200)
        .await;
    assert_eq!(status["credential_enabled"], false);
    let fresh = key(f.call(&f.b, "PUT", "/agents/bot", policy(), 200).await);
    f.call(&f.a, "GET", "/agreements/a", Value::Null, 401).await;
    f.call(&fresh, "GET", "/agreements/a", Value::Null, 200)
        .await;
    f.act(&f.s, "a", "submitted", 409).await;
    f.act(&f.b, "a", "expired", 200).await;
    f.balances(1000, 0).await;
}
#[tokio::test]
async fn settlement_race() {
    let f = Fixture::new().await;
    f.ready("a", 400).await;
    f.act(&f.a, "a", "funded", 200).await;
    f.act(&f.s, "a", "submitted", 200).await;
    let decide = |key: String, a: &'static str| {
        let app = f.app.clone();
        async move {
            let mut headers = HeaderMap::new();
            headers.insert("authorization", format!("Bearer {key}").parse().unwrap());
            serve(
                State(app),
                headers,
                Path("a".into()),
                Op::Act(serde_json::from_value(json!({"action":a})).unwrap()),
            )
            .await
            .err()
            .map(|e| e.0)
        }
    };
    let (a, b) = tokio::join!(
        decide(f.a.clone(), "released"),
        decide(f.s.clone(), "refunded")
    );
    assert!([a, b].contains(&None) && [a, b].contains(&Some(S::CONFLICT)));
    if a.is_none() {
        f.balances(600, 400).await
    } else {
        f.balances(1000, 0).await
    }
}
#[tokio::test]
async fn insufficient_funds_and_scope_changes() {
    let f = Fixture::new().await;
    f.ready("a", 400).await;
    let mut p = policy();
    p["actions"] = json!(["read"]);
    f.call(&f.b, "PUT", "/agents/bot", p, 200).await;
    f.act(&f.a, "a", "funded", 403).await;
    let mut t = terms(1001);
    t["buyer"] = json!("buyer");
    f.call(&f.b, "PUT", "/agreements/b", t, 200).await;
    f.act(&f.s, "b", "accepted", 200).await;
    f.act(&f.b, "b", "funded", 409).await;
    f.balances(1000, 0).await;
    let db = Connection::open(f.app.file.as_ref()).unwrap();
    assert!(db.execute("UPDATE log SET action='tamper'", []).is_err());
    assert!(db.execute("DELETE FROM log", []).is_err());
}
#[tokio::test]
async fn sandbox_demo() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    async fn start(app: App) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        (
            addr,
            tokio::spawn(async move { axum::serve(socket, router(app)).await.unwrap() }),
        )
    }
    async fn request(
        addr: std::net::SocketAddr,
        key: &str,
        method: &str,
        path: &str,
        data: Value,
    ) -> Value {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let body = data.to_string();
        let msg = format!(
            "{method} /{path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(msg.as_bytes()).await.unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).await.unwrap();
        let (status, payload) = reply.split_once("\r\n\r\n").unwrap();
        assert!(status.starts_with("HTTP/1.1 200"), "{status}");
        serde_json::from_str(payload).unwrap()
    }
    let f = Fixture::new().await;
    let (addr, server) = start(f.app.clone()).await;
    request(addr, &f.a, "PUT", "agreements/report", terms(400)).await;
    for (k, a) in [
        (&f.s, "accepted"),
        (&f.a, "funded"),
        (&f.s, "submitted"),
        (&f.a, "released"),
        (&f.a, "released"),
    ] {
        let out = request(
            addr,
            k,
            "POST",
            "agreements/report/actions",
            json!({"action":a}),
        )
        .await;
        println!("{}", out["history"]);
    }
    server.abort();
    let _ = server.await;
    let (addr, server) = start(App::new((*f.app.file).clone()).unwrap()).await;
    let history = request(addr, &f.op, "GET", "audit/report", Value::Null).await;
    assert_eq!(history.as_array().unwrap().len(), 5);
    assert_eq!(history[4]["action"], "released");
    f.balances(600, 400).await;
    println!("Restart verified. Buyer 600p, seller 400p. One settlement.");
    server.abort();
    let _ = server.await;
}
#[tokio::test]
async fn contract_and_ledger() {
    let f = Fixture::new().await;
    let mut t = terms(400);
    t["verification"] = json!({"verifier":"seller","rules":[{"op":"equals","field":"gbp","value":true},{"op":"at_least","field":"rows","value":2},{"op":"at_most","field":"errors","value":0},{"op":"unique_count","field":"sku","min":2}]});
    f.call(&f.a, "PUT", "/agreements/a", t.clone(), 400).await;
    t["verification"]["verifier"] = json!("other");
    f.call(&f.a, "PUT", "/agreements/a", t, 200).await;
    f.act(&f.s, "a", "accepted", 200).await;
    f.act(&f.a, "a", "funded", 200).await;
    f.act(&f.s, "a", "submitted", 200).await;
    let path = "/agreements/a/verify";
    let mut e = json!({"submission":"wrong","facts":{"sku":["a","a"],"gbp":false,"rows":"2"}});
    f.call(&f.x, "POST", path, e.clone(), 409).await;
    e["submission"] = json!("test");
    f.call(&f.s, "POST", path, e.clone(), 403).await;
    assert_eq!(
        f.call(&f.x, "POST", path, e.clone(), 200).await["failures"],
        json!([0, 1, 2, 3])
    );
    f.act(&f.a, "a", "released", 409).await;
    let good =
        json!({"submission":"test","facts":{"sku":["a","b"],"gbp":true,"rows":2,"errors":0}});
    for _ in 0..2 {
        assert_eq!(
            f.call(&f.x, "POST", path, good.clone(), 200).await["failures"],
            json!([])
        );
    }
    f.call(&f.x, "POST", path, e, 409).await;
    f.act(&f.a, "a", "released", 200).await;
    f.act(&f.a, "a", "released", 200).await;
    f.call(&f.s, "GET", "/ledger/buyer", Value::Null, 403).await;
    f.call(&f.a, "GET", "/ledger/journal", Value::Null, 403)
        .await;
    let entries = f
        .call(&f.op, "GET", "/ledger/journal", Value::Null, 200)
        .await;
    assert_eq!(entries["entries"][1]["credit"], "escrow:a");
    assert_eq!(entries["entries"][2]["credit"], "owner:seller");
    let result = f
        .call(&f.op, "GET", "/ledger/reconcile", Value::Null, 200)
        .await;
    assert_eq!(result["entries"], 3);
    assert_eq!(result["balanced"], true);
    assert_eq!(result["debits_pence"], 1800);
    assert_eq!(result["credits_pence"], 1800);
}
#[tokio::test]
async fn ledger_migration_and_drift() {
    let f = Fixture::new().await;
    f.ready("a", 200).await;
    f.act(&f.a, "a", "funded", 200).await;
    f.act(&f.b, "a", "disputed", 200).await;
    let db = Connection::open(f.app.file.as_ref()).unwrap();
    assert_eq!(
        ledger::report(
            &db,
            &authenticate(&db, &digest(&f.op)).unwrap(),
            "reconcile",
            0
        )
        .unwrap()["balanced"],
        true
    );
    f.act(&f.op, "a", "resolve_refund", 200).await;
    assert!(db.execute("DELETE FROM journal", []).is_err());
    assert!(db.execute("UPDATE journal SET pence=1", []).is_err());
    // Reconstruct the original pre-journal schema on this disposable fixture.
    db.execute_batch("DROP TRIGGER book_event; DROP TABLE journal; PRAGMA user_version=0;")
        .unwrap();
    ledger::install(&db).unwrap();
    ledger::install(&db).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM journal", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
    db.execute(
        "UPDATE principals SET balance=balance+1 WHERE id='buyer'",
        [],
    )
    .unwrap();
    assert_eq!(
        f.call(&f.op, "GET", "/ledger/reconcile", Value::Null, 200)
            .await["balanced"],
        false
    );
    assert!(ledger::install(&db).is_err());
}

#[tokio::test]
async fn owner_consensus_and_escalation() {
    for (seller, expected) in [("refund", "refunded"), ("release", "disputed")] {
        let f = Fixture::new().await;
        f.ready("a", 300).await;
        f.act(&f.a, "a", "funded", 200).await;
        f.act(&f.s, "a", "disputed", 200).await;
        let url = "/agreements/a/vote";
        let vote = json!({"outcome":"refund","reason":"Incomplete delivery"});
        for who in [&f.x, &f.a, &f.op] {
            f.call(who, "POST", url, vote.clone(), 403).await;
        }
        f.call(&f.b, "POST", url, vote.clone(), 200).await;
        f.call(&f.b, "POST", url, vote.clone(), 200).await;
        f.balances(700, 0).await;
        for _ in 0..2 {
            let out = f
                .call(
                    &f.s,
                    "POST",
                    url,
                    json!({"outcome":seller,"reason":"Reviewed"}),
                    200,
                )
                .await;
            assert_eq!(out["history"].as_array().unwrap().last().unwrap(), expected);
        }
        if expected == "disputed" {
            let board = f
                .call(&f.op, "GET", "/dashboard/me", Value::Null, 200)
                .await;
            assert_eq!(board["agreements"][0]["queue"][0], "escalated");
            f.balances(700, 0).await;
            f.act(&f.op, "a", "resolve_release", 200).await;
            f.balances(700, 300).await;
        } else {
            f.balances(1000, 0).await;
        }
    }
}
#[tokio::test]
async fn duplicate_and_velocity_require_owner() {
    let f = Fixture::new().await;
    f.ready("a", 10).await;
    f.act(&f.a, "a", "funded", 200).await;
    f.ready("b", 10).await;
    assert_eq!(
        f.act(&f.a, "b", "funded", 403).await["error"],
        "duplicate_owner_review"
    );
    for i in 11..15 {
        let id = format!("sale{i}");
        f.ready(&id, i).await;
        f.act(&f.a, &id, "funded", 200).await;
    }
    f.ready("next", 22).await;
    assert_eq!(
        f.act(&f.a, "next", "funded", 403).await["error"],
        "velocity_owner_review"
    );
    f.balances(940, 0).await;
    let dash = f.call(&f.b, "GET", "/dashboard/me", Value::Null, 200).await;
    assert_eq!(dash["alerts"].as_array().unwrap().len(), 2);
    f.call(&f.a, "GET", "/dashboard/me", Value::Null, 403).await;
    let other = f.call(&f.x, "GET", "/dashboard/me", Value::Null, 200).await;
    assert_eq!(other["agreements"], json!([]));
    assert_eq!(other["alerts"], json!([]));
    f.act(&f.b, "next", "funded", 200).await;
    f.balances(918, 0).await;
}
#[tokio::test]
async fn browser_origin_guard() {
    let f = Fixture::new().await;
    for (host, origin, status) in [
        ("evil.invalid", "http://evil.invalid", 403),
        ("127.0.0.1:38471", "https://else.invalid", 403),
        ("localhost:38471", "http://localhost:38471", 200),
    ] {
        let r = router(f.app.clone())
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("host", host)
                    .header("origin", origin)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), status);
        if status == 200 {
            assert!(r.headers().contains_key("content-security-policy"));
        }
    }
}
#[tokio::test]
async fn delegated_velocity_spans_multiple_agents() {
    let f = Fixture::new().await;
    let second = key(f.call(&f.b, "POST", "/agents/second", policy(), 200).await);
    f.ready("prior", 30).await;
    f.act(&f.a, "prior", "funded", 200).await;
    let mut t = terms(30);
    t["buyer"] = json!("second");
    f.call(&second, "PUT", "/agreements/retry", t, 200).await;
    f.act(&f.s, "retry", "accepted", 200).await;
    assert_eq!(
        f.act(&second, "retry", "funded", 403).await["error"],
        "duplicate_owner_review"
    );
    f.act(&f.s, "prior", "refunded", 200).await;
    f.act(&second, "retry", "funded", 200).await;
    f.balances(970, 0).await;
}
#[tokio::test]
async fn no_credential_disclosure_or_external_postgres() {
    assert!(store::PgPool::new("postgresql://127.0.0.2/parley").is_err());
    let f = Fixture::new().await;
    for path in ["/dashboard/me", "/audit/bot", "/principals/bot"] {
        let v = f
            .call(&f.op, "GET", path, Value::Null, 200)
            .await
            .to_string();
        assert!(!v.contains(&f.a) && !v.contains(&f.op) && !v.contains("digest"));
    }
}
#[tokio::test]
async fn timer_escalates_once_and_never_settles() {
    let f = Fixture::new().await;
    for id in ["pending", "done"] {
        f.ready(id, 100).await;
        f.act(&f.b, id, "funded", 200).await;
        f.act(&f.s, id, "disputed", 200).await;
    }
    f.act(&f.op, "done", "resolve_refund", 200).await;
    {
        let mut c = Connection::open(f.app.file.as_ref()).unwrap();
        let tx = c
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let at: i64 = tx
            .query_row(
                "SELECT at FROM log WHERE target='pending' AND action='disputed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(escalate_due(&tx, at + 86399).unwrap(), 0);
        assert_eq!(escalate_due(&tx, at + 86400).unwrap(), 1);
        assert_eq!(escalate_due(&tx, at + 86401).unwrap(), 0);
        tx.commit().unwrap();
    }
    f.balances(900, 0).await;
    for (who, outcome) in [(&f.b, "refund"), (&f.s, "release")] {
        f.call(
            who,
            "POST",
            "/agreements/pending/vote",
            json!({"outcome":outcome,"reason":"review"}),
            200,
        )
        .await;
    }
    let log = f
        .call(&f.op, "GET", "/audit/pending", Value::Null, 200)
        .await;
    assert_eq!(
        log.as_array()
            .unwrap()
            .iter()
            .filter(|e| e["action"] == "escalated")
            .count(),
        1
    );
    f.balances(900, 0).await;
}

#[tokio::test]
async fn native_fee_and_refund() {
    let f = Fixture::new().await;
    let platform = key(f
        .call(
            &f.op,
            "POST",
            "/owners/platform",
            json!({"initial_pence":0}),
            200,
        )
        .await);
    let mut t = terms(500);
    t["fee_pence"] = json!(6);
    f.call(&f.a, "PUT", "/agreements/excess", t.clone(), 400)
        .await;
    t["fee_pence"] = json!(5);
    for d in ["sale", "refund"] {
        f.call(&f.a, "PUT", &format!("/agreements/{d}"), t.clone(), 200)
            .await;
        f.act(&f.s, d, "accepted", 200).await;
        f.act(&f.b, d, "funded", 200).await;
        if d == "sale" {
            f.act(&f.s, d, "submitted", 200).await;
            for _ in 0..2 {
                f.act(&f.b, d, "released", 200).await;
            }
        } else {
            f.act(&f.s, d, "refunded", 200).await;
        }
        f.balances(500, 495).await;
        assert_eq!(
            f.call(&platform, "GET", "/principals/platform", Value::Null, 200)
                .await["available_pence"],
            5
        );
        assert_eq!(
            f.call(&f.op, "GET", "/ledger/reconcile", Value::Null, 200)
                .await["balanced"],
            true
        );
    }
}

#[test]
#[ignore = "explicit offline 1,000-order stress run"]
fn settlement_stress_1000() {
    use parley::{ops, rails::*};
    let start = std::time::Instant::now();
    let path = std::env::temp_dir().join(format!("stress-{}.db", getrandom::u64().unwrap()));
    let mut db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    ledger::install(&db).unwrap();
    install(&db).unwrap();
    let mut rails = vec![];
    for name in ["local-a", "local-b"] {
        rails.push(OptionRail {
            provider: Box::new(Local(name)),
            price: Price {
                fixed_pence: if name == "local-a" { 1 } else { 3 },
                bps: if name == "local-a" { 50 } else { 0 },
                limit_pence: 1000,
                latency_ms: 1,
                available: true,
            },
        });
    }
    let user = |id: &str, n| {
        let t = issue(&db, id, id, "owner", None, n).unwrap();
        for o in &rails {
            link(&db, &t, o.provider.name(), &format!("test-{id}"), 3600).unwrap();
        }
        authenticate(&db, &digest(&t)).unwrap()
    };
    let buyer = user("buyer", 350000);
    let seller = user("seller", 0);
    user("platform", 0);
    for i in 0..1000 {
        let tx = db.transaction().unwrap();
        let d = format!("order{i}");
        let amt = if i % 2 == 0 { 200 } else { 500 };
        agreement(&tx,&buyer,&d,Op::Create(serde_json::from_value(json!({"buyer":"buyer","seller":"seller","condition":"Test","amount_pence":amt,"fee_pence":amt/100})).unwrap())).unwrap();
        for (actor, a) in [
            (&seller, "accepted"),
            (&buyer, "funded"),
            (&seller, "submitted"),
            (&buyer, "released"),
        ] {
            agreement(
                &tx,
                actor,
                &d,
                Op::Act(serde_json::from_value(json!({"action":a})).unwrap()),
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    assert_eq!(ledger::reconcile(&db).unwrap()["balanced"], true);
    let ids = db
        .prepare("SELECT seq FROM journal WHERE debit!='asset:sandbox' ORDER BY seq")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<i64>>>()
        .unwrap();
    assert_eq!(ids.len(), 3000);
    ops::enqueue(&mut db, &ids).unwrap();
    println!("1000 contracts and queue in {:?}", start.elapsed());
    drop(db);
    ops::drain(path.to_str().unwrap(), &rails, 4, 500, false).unwrap();
    let db = Connection::open(&path).unwrap();
    for rail in ["local-a", "local-b"] {
        let (n,ms):(i64,i64)=db.query_row("SELECT count(*),sum(ms) FROM metrics JOIN bank_jobs USING(seq) JOIN bank_routes USING(deal) WHERE rail=? AND result='done'",[rail],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        println!("{rail}: {n} transfers, cumulative provider step time {ms}ms");
        assert_eq!(n, 1500);
    }
    for (id, balance) in [("buyer", -350000), ("seller", 346500), ("platform", 3500)] {
        let net:i64=db.query_row("SELECT sum(CASE WHEN destination=?1 THEN pence WHEN source=?1 THEN -pence ELSE 0 END) FROM bank_moves",[format!("test-{id}")],|r|r.get(0)).unwrap();
        assert_eq!(net, balance);
    }
    println!(
        "PASS 1000 orders, 3000 transfers, 3500p fees, zero held in {:?}",
        start.elapsed()
    );
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn customer_registration_permissions_and_inbox() {
    let f = Fixture::new().await;
    let profile = json!({"name":"Studio","kind":"business"});
    f.call("", "POST", "/register/platform", profile.clone(), 400)
        .await;
    let studio = key(f
        .call("", "POST", "/register/studio", profile.clone(), 200)
        .await);
    f.call("", "POST", "/register/studio", profile, 409).await;
    let person = key(f
        .call(
            "",
            "POST",
            "/register/teammate",
            json!({"name":"Alex","kind":"personal"}),
            200,
        )
        .await);
    f.call(
        &person,
        "PUT",
        "/team/studio",
        json!({"access":"trader"}),
        403,
    )
    .await;
    f.call(
        &studio,
        "PUT",
        "/team/teammate",
        json!({"access":"viewer"}),
        200,
    )
    .await;
    f.call(
        &studio,
        "PUT",
        "/team/teammate",
        json!({"access":"operator"}),
        400,
    )
    .await;
    f.call(&f.a, "GET", "/activity/me", Value::Null, 403).await;
    let inbox = f
        .call(&studio, "GET", "/activity/me", Value::Null, 200)
        .await;
    assert!(inbox["unread"].as_i64().unwrap() > 0);
    assert!(!inbox.to_string().contains(&studio));
    let seq = inbox["events"][0]["seq"].clone();
    let seen = f
        .call(&studio, "POST", "/activity/me", json!({"seq":seq}), 200)
        .await;
    assert_eq!(seen["unread"], 0);
    f.call(&person, "POST", "/activity/me", json!({"seq":seq}), 400)
        .await;
    f.call(
        &studio,
        "GET",
        "/reports/me?from=10&until=5",
        Value::Null,
        400,
    )
    .await;
    let dash = f
        .call(&person, "GET", "/dashboard/me", Value::Null, 200)
        .await;
    assert_eq!(dash["spaces"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn delegated_policy_review() {
    let f = Fixture::new().await;
    let path = "/policies/me";
    f.ready("purchase", 500).await;
    let simulate = json!({"command":"simulate","agent":"bot","deal":"purchase","action":"funded"});
    f.call(&f.a, "GET", path, Value::Null, 403).await;
    f.call(&f.x, "POST", path, simulate.clone(), 403).await;
    let mut rev = 0;
    for (scope, rule, expected) in [
        ("dept:ops", json!({"hourly":499}), "owner_required"),
        ("agent:bot", json!({"department":"ops"}), "hourly"),
        ("dept:ops", json!({"hourly":500,"reserve":501}), "reserve"),
        ("dept:ops", json!({"split":499}), "supplier_minute_limit"),
        ("dept:ops", json!({"blocked":["seller"]}), "counterparty"),
        ("dept:ops", json!({"level":2}), "autonomy"),
        ("dept:ops", json!({"level":3}), "owner_required"),
        (
            "deal:purchase",
            json!({"verification":true}),
            "contract_required",
        ),
        ("org", json!({"frozen":true}), "suspended"),
        ("deal:purchase", json!({}), "suspended"),
        ("org", json!({"held":500}), "owner_required"),
    ] {
        let save = json!({"command":"save","scope":scope,"revision":rev,"rule":rule});
        f.call(&f.b, "POST", path, save, 200).await;
        rev += 1;
        assert_eq!(
            f.call(&f.b, "POST", path, simulate.clone(), 200).await["reason"],
            expected
        );
        f.act(
            &f.a,
            "purchase",
            "funded",
            if expected == "contract_required" {
                409
            } else {
                403
            },
        )
        .await;
    }
    f.balances(1000, 0).await;
    let get = f.call(&f.b, "GET", path, Value::Null, 200).await;
    let request =
        json!({"command":"review","approve":true,"revision":rev,"seq":get["history"][0]["seq"]});
    f.call(&f.b, "POST", path, request.clone(), 200).await;
    f.call(&f.b, "POST", path, request.clone(), 409).await;
    f.call(
        &f.b,
        "POST",
        path,
        json!({"command":"save","scope":"org","revision":rev,"rule":{"held":499}}),
        200,
    )
    .await;
    f.call(&f.b, "POST", path, request, 409).await;
    f.act(&f.a, "purchase", "funded", 403).await;
    f.call(
        &f.b,
        "POST",
        path,
        json!({"command":"remove","scope":"org","revision":rev+1}),
        200,
    )
    .await;
    f.act(&f.a, "purchase", "funded", 403).await;
    let get = f.call(&f.b, "GET", path, Value::Null, 200).await;
    f.call(
        &f.b,
        "POST",
        path,
        json!({"command":"review","approve":true,"revision":rev+2,"seq":get["history"][0]["seq"]}),
        200,
    )
    .await;
    f.call(&f.b, "PUT", "/agents/bot", policy(), 200).await;
    f.act(&f.a, "purchase", "funded", 403).await;
    let get = f.call(&f.b, "GET", path, Value::Null, 200).await;
    f.call(
        &f.b,
        "POST",
        path,
        json!({"command":"review","approve":true,"revision":rev+2,"seq":get["history"][0]["seq"]}),
        200,
    )
    .await;
    f.act(&f.a, "purchase", "funded", 200).await;
    f.act(&f.a, "purchase", "funded", 200).await;
    f.balances(500, 0).await;
}

#[tokio::test]
async fn supplier_policy_versions() {
    let f = Fixture::new().await;
    let path = "/policies/me";
    f.ready("quote", 400).await;
    let save = |revision: i64, rule: Value| json!({"command":"save","scope":"org","revision":revision,"rule":rule});
    f.call(&f.b, "POST", path, save(0, json!({"start_hour":8})), 400)
        .await;
    f.call(
        &f.b,
        "POST",
        path,
        save(0, json!({"supplier_percent":30})),
        400,
    )
    .await;
    f.call(&f.b, "POST", path, save(0, json!({"ends_at":1})), 200)
        .await;
    f.act(&f.a, "quote", "funded", 403).await;
    let old = f.call(&f.b, "GET", path, Value::Null, 200).await["versions"][0]["seq"].clone();
    f.call(&f.b, "POST", path, save(1, json!({"frozen":true})), 200)
        .await;
    let compare = json!({"command":"compare","seq":old});
    f.call(&f.x, "POST", path, compare.clone(), 404).await;
    assert_eq!(
        f.call(&f.b, "POST", path, compare, 200).await["changes"]["org"]["current"]["frozen"],
        true
    );
    let restore = |revision: i64| json!({"command":"restore","seq":old,"revision":revision});
    f.call(&f.b, "POST", path, restore(2), 409).await;
    f.call(
        &f.b,
        "POST",
        path,
        save(2, json!({"monthly":1000,"supplier_percent":39})),
        200,
    )
    .await;
    f.act(&f.a, "quote", "funded", 403).await;
    f.call(&f.b, "POST", path, restore(2), 409).await;
    let v = f.call(&f.b, "POST", path, restore(3), 200).await;
    assert_eq!(v["revision"], 4);
    assert_eq!(v["rules"]["org"]["ends_at"], 1);
    f.balances(1000, 0).await;
}

#[tokio::test]
async fn approval_veto_and_withdrawal() {
    let f = Fixture::new().await;
    f.ready("purchase", 500).await;
    let path = "/approvals/me";
    f.act(&f.a, "purchase", "funded", 403).await;
    let pending = f.call(&f.b, "GET", path, Value::Null, 200).await;
    let seq = pending["items"][0]["seq"].clone();
    let vote = |choice: &str| json!({"seq":seq,"choice":choice,"revision":0});
    f.call(&f.b, "POST", path, vote("approve"), 200).await;
    f.call(&f.b, "POST", path, vote("withdraw"), 200).await;
    f.act(&f.a, "purchase", "funded", 403).await;
    f.call(&f.b, "POST", path, vote("approve"), 409).await;
    f.call(
        &f.b,
        "POST",
        "/policies/me",
        json!({"command":"save","scope":"org","revision":0,"rule":{"review_minutes":2}}),
        200,
    )
    .await;
    f.act(&f.a, "purchase", "funded", 403).await;
    let fresh = f.call(&f.b, "GET", path, Value::Null, 200).await;
    let id = &fresh["items"][0]["seq"];
    assert_ne!(*id, seq);
    f.call(
        &f.b,
        "POST",
        path,
        json!({"seq":id,"choice":"decline","revision":1}),
        200,
    )
    .await;
    f.act(&f.a, "purchase", "funded", 403).await;
    assert_eq!(
        f.call(&f.b, "GET", path, Value::Null, 200).await["items"][0]["status"],
        "declined"
    );
    f.balances(1000, 0).await;
}

#[tokio::test]
async fn trust_comparable_order() {
    let f = Fixture::new().await;
    f.ready("first", 200).await;
    f.act(&f.a, "first", "funded", 200).await;
    f.act(&f.s, "first", "submitted", 200).await;
    f.act(&f.a, "first", "released", 200).await;
    // Only inspect the next quote. No second payment.
    f.ready("quote", 205).await;
    let h = f.call(&f.b, "GET", "/trust/quote", Value::Null, 200).await;
    assert_eq!(h["history"]["completed"], 1);
    assert_eq!(h["history"]["limit"], 500);
    assert_eq!(h["history"]["reference"], 200);
    let path = "/policies/me";
    let preview = |bps| json!({"command":"preview","revision":0,"scope":"org","rule":{"trust_limits":true,"price_tolerance_bps":bps},"agent":"bot","deal":"quote"});
    let high = f.call(&f.b, "POST", path, preview(200), 200).await;
    assert_eq!(high["draft"]["alert"]["reason"], "price_review");
    assert_eq!(high["draft"]["decision"], "approval");
    let equal = f.call(&f.b, "POST", path, preview(250), 200).await;
    assert_eq!(equal["draft"]["decision"], "allow");
    f.balances(800, 200).await;
}
