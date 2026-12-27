//! Public-facing sandbox has no path to the private service's App or filesystem.
use super::*;
use axum::response::Html;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trial {
    amount_pence: i64,
    outcome: String,
}

pub fn example(amount_pence: i64, outcome: &str) -> Result<Value> {
    simulate(Trial {
        amount_pence,
        outcome: outcome.into(),
    })
}
fn simulate(t: Trial) -> Result<Value> {
    ensure(
        (100..=10000).contains(&t.amount_pence)
            && matches!(t.outcome.as_str(), "release" | "refund" | "dispute"),
        BAD,
    )?;
    let mut c = Connection::open_in_memory()?;
    c.execute_batch(include_str!("schema.sql"))?;
    ledger::install(&c)?;
    let tx = c.transaction()?;
    let person = |id: &str, n| authenticate(&tx, &digest(&issue(&tx, id, id, "owner", None, n)?));
    let buyer = person("buyer", 10000)?;
    let seller = person("studio", 0)?;
    person("platform", 0)?;
    let policy: Policy = serde_json::from_value(
        json!({"actions":["proposed","funded","read"],"counterparties":["studio"],"categories":["general"],"per_transaction":10000,"daily":10000,"monthly":10000,"total":10000,"approval_above":10000,"expires_at":now(&tx)?+600}),
    )?;
    let agent = authenticate(
        &tx,
        &digest(&issue(
            &tx,
            "buyer-agent",
            "buyer",
            "agent",
            Some(&policy),
            0,
        )?),
    )?;
    let terms: Terms = serde_json::from_value(
        json!({"buyer":"buyer-agent","seller":"studio","condition":"Submit the requested report","amount_pence":t.amount_pence,"fee_pence":sandbox_fee(t.amount_pence)}),
    )?;
    agreement(&tx, &agent, "sample", Op::Create(terms))?;
    let act = |u: &User, a: &str| {
        agreement(
            &tx,
            u,
            "sample",
            Op::Act(serde_json::from_value(
                json!({"action":a,"note":"Sandbox example"}),
            )?),
        )
    };
    act(&seller, "accepted")?;
    act(&agent, "funded")?;
    match t.outcome.as_str() {
        "refund" => {
            act(&seller, "refunded")?;
        }
        "release" => {
            act(&seller, "submitted")?;
            act(&buyer, "released")?;
        }
        _ => {
            act(&buyer, "disputed")?;
        }
    }
    let balance = |id: &str| {
        tx.one("SELECT balance FROM principals WHERE id=?", params![id])?
            .col::<i64>(0)
    };
    ensure(ledger::reconcile(&tx)?["balanced"] == true, CONFLICT)?;
    Ok(
        json!({"sandbox":true,"currency":"GBP","amount_pence":t.amount_pence,"outcome":t.outcome,"balanced":true,"buyer":balance("buyer")?,"seller":balance("studio")?,"fees":balance("platform")?,"held":10000-balance("buyer")?-balance("studio")?-balance("platform")?,"timeline":product::timeline(&tx,&buyer,"sample")?}),
    )
}
pub fn pages<T: Clone + Send + Sync + 'static>() -> Router<T> {
    let slots = Arc::new(tokio::sync::Semaphore::new(4));
    Router::new()
        .merge(launch::routes())
        .route(
            "/site",
            get(|| async { Html(include_str!("../web/site.html")) }),
        )
        .route(
            "/docs",
            get(|| async { Html(include_str!("../web/docs.html")) }),
        )
        .route(
            "/sandbox",
            get(|| async { Html(include_str!("../web/trial.html")) }),
        )
        .route(
            "/site.css",
            get(|| async {
                (
                    [("content-type", "text/css")],
                    include_str!("../web/site.css"),
                )
            }),
        )
        .route(
            "/site.js",
            get(|| async {
                (
                    [("content-type", "text/javascript")],
                    include_str!("../web/site.js"),
                )
            }),
        )
        .route(
            "/sandbox/run",
            post(move |Json(t): Json<Trial>| async move {
                let permit = slots
                    .try_acquire_owned()
                    .map_err(|_| Error(S::SERVICE_UNAVAILABLE, "busy"))?;
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    simulate(t).map(Json)
                })
                .await
                .map_err(internal)?
            }),
        )
}
pub async fn launch() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let port = std::env::var("PARLEY_PORT")
        .unwrap_or_else(|_| "38472".into())
        .parse::<u16>()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let router = pages::<()>()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/site.html")) }),
        )
        .route(
            "/mark.svg",
            get(|| async {
                (
                    [("content-type", "image/svg+xml")],
                    include_str!("../web/mark.svg"),
                )
            }),
        )
        .layer(DefaultBodyLimit::max(1024))
        .layer(axum::middleware::from_fn(web::guard));
    println!("Public sandbox preview http://{}", listener.local_addr()?);
    axum::serve(listener, router).await?;
    Ok(())
}
