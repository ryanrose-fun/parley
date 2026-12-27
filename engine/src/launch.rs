//! Local entry points shipped in the standalone sandbox.
use super::*;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const HELP: &str = r#"Parley | local escrow sandbox | simulated GBP
  parley preview                 Disposable web demo on 127.0.0.1:38472
  parley demo [release|refund|dispute] [pence]
                                 One in-memory agreement, JSON receipt
  parley doctor                  Check local SQLite and embedded resources
  parley start                   Open or create .parley/workspace.db on port 38471
  parley init                    Advanced setup, prints a private operator key once
  parley serve                   Run a previously initialised database (also default)
  parley --version               Print version
  parley --help                  Show commands

Use synthetic data only. No warranty. AGPL-3.0-only or a separate commercial agreement.
Source and licence: https://github.com/ryanrose-fun/parley"#;

pub fn health() -> Value {
    json!({"service":"parley","status":"ok","sandbox":true,"currency":"GBP","version":VERSION})
}

pub fn routes<T: Clone + Send + Sync + 'static>() -> Router<T> {
    Router::new()
        .route("/healthz", get(|| async { Json(health()) }))
        .route(
            "/openapi.json",
            get(|| async {
                (
                    [("content-type", "application/json")],
                    include_str!("../distribution/openapi.json"),
                )
            }),
        )
        .route("/license", get(|| async { include_str!("../LICENSE") }))
}

pub enum Run {
    Workspace,
    Init,
    Serve,
    Done,
}
pub async fn command() -> std::result::Result<Run, Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    match args.as_slice() {
        [] | ["serve"] => return Ok(Run::Serve),
        ["init"] => return Ok(Run::Init),
        ["start"] => {
            if std::env::var_os("PARLEY_POSTGRES").is_some()
                || std::env::var_os("PARLEY_DB").is_some()
            {
                return Err("start uses a separate local workspace. Use serve for configured databases or start in a clean shell.".into());
            }
            std::fs::create_dir_all(".parley")?;
            return Ok(Run::Workspace);
        }
        ["preview"] => preview::launch().await?,
        ["--version"] | ["-V"] => println!("parley {VERSION}"),
        ["--help"] | ["-h"] | ["help"] => println!("{HELP}"),
        ["doctor"] => {
            let db = Connection::open_in_memory()?;
            db.execute_batch(include_str!("schema.sql"))?;
            db.execute_batch(include_str!("customer.sql"))?;
            ledger::install(&db).map_err(|e| e.1)?;
            let spec: Value = serde_json::from_str(include_str!("../distribution/openapi.json"))?;
            if spec["info"]["version"] != VERSION
                || ledger::reconcile(&db).map_err(|e| e.1)?["balanced"] != true
            {
                return Err("sandbox check failed".into());
            }
            println!(
                "{}",
                json!({"service":health(),"sqlite":rusqlite::version(),"ledger":"balanced","api":"ready","network_used":false})
            );
        }
        ["demo", rest @ ..] if rest.len() <= 2 => {
            let outcome = rest.first().copied().unwrap_or("release");
            let amount = rest.get(1).unwrap_or(&"500").parse::<i64>()?;
            let receipt = preview::example(amount, outcome).map_err(|e| {
                if e.0 == S::BAD_REQUEST {
                    "Use release, refund or dispute with 100 to 10000 pence"
                } else {
                    e.1
                }
            })?;
            println!("{}", serde_json::to_string_pretty(&receipt)?);
        }
        _ => return Err("Unknown command or extra arguments. Run parley --help.".into()),
    }
    Ok(Run::Done)
}
