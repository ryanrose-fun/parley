mod store;
use store::Store;
mod auth;
mod customer;
mod escrow;
mod launch;
mod ledger;
mod preview;
mod product;
mod verify;
mod web;
use auth::*;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode as S},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use escrow::*;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
struct Error(S, &'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
fn internal<T: std::fmt::Display>(err: T) -> Error {
    eprintln!("Parley storage: {err}");
    Error(S::INTERNAL_SERVER_ERROR, "internal")
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        internal(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        internal(e)
    }
}
include!("shared.rs");
#[derive(Clone)]
struct App {
    pg: Option<Arc<store::PgPool>>,
    file: Arc<PathBuf>,
    slots: Arc<tokio::sync::Semaphore>,
}
impl App {
    fn sweep(&self) -> Result<usize> {
        if let Some(pg) = &self.pg {
            return pg.transaction(false, false, |db| escalate_due(db, now(db)?));
        }
        let mut c = Connection::open(self.file.as_ref())?;
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let count = escalate_due(&tx, now(&tx)?)?;
        tx.commit()?;
        Ok(count)
    }
    async fn monitor(self) {
        loop {
            let app = self.clone();
            let delay = match tokio::task::spawn_blocking(move || app.sweep()).await {
                Ok(Ok(100)) => 1,
                Ok(Ok(_)) => 60,
                _ => {
                    eprintln!("Dispute escalation sweep failed. Retrying in 60 seconds.");
                    60
                }
            };
            tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        }
    }
    fn new(file: PathBuf) -> Result<Self> {
        let db = Connection::open(&file)?;
        db.execute_batch(include_str!("schema.sql"))?;
        db.execute_batch(include_str!("customer.sql"))?;
        ledger::install(&db)?;
        Ok(Self {
            pg: None,
            file: Arc::new(file),
            slots: Arc::new(tokio::sync::Semaphore::new(16)),
        })
    }
}
enum Op {
    Trust,
    Approvals(Option<rules::approvals::VoteInput>),
    Rules(Option<rules::Command>),
    Billing(Option<product::Change>),
    Readiness(Option<product::Review>),
    Agents,
    Timeline,
    Report(customer::Filter),
    Register(customer::Profile),
    Rename(customer::Profile),
    Member(customer::Membership),
    Evidence,
    Attach(customer::Attachment),
    Inbox,
    Seen(customer::Receipt),
    Dashboard,
    Vote(Vote),
    Identity,
    Ledger(i64),
    Verify(verify::Evidence),
    Me,
    Owner(Owner),
    Agent(Policy),
    Revoke,
    Rotate,
    Policy(Policy),
    Read,
    Create(Terms),
    Act(Action),
    Audit,
}
async fn serve(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    op: Op,
) -> Result<Json<Value>> {
    ensure(valid(&id), BAD)?;
    let org = headers
        .get("x-parley-org")
        .map(|s| s.to_str().map(str::to_owned).map_err(|_| BAD))
        .transpose()?;
    let key = headers
        .get("authorization")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .or_else(|| matches!(op, Op::Register(_)).then_some(""))
        .ok_or(UNAUTH)?;
    let hash = digest(key);
    let slot = app
        .slots
        .try_acquire_owned()
        .map_err(|_| Error(S::SERVICE_UNAVAILABLE, "busy"))?;
    tokio::task::spawn_blocking(move || {
        let _permit = slot;
        let read = matches!(
            op,
            Op::Trust
                | Op::Approvals(None)
                | Op::Rules(None)
                | Op::Billing(None)
                | Op::Readiness(None)
                | Op::Agents
                | Op::Timeline
                | Op::Report(_)
                | Op::Inbox
                | Op::Evidence
                | Op::Dashboard
                | Op::Identity
                | Op::Me
                | Op::Read
                | Op::Audit
                | Op::Ledger(_)
        );
        let process = |db: &dyn Store| -> Result<Result<Json<Value>>> {
            if let Op::Register(p) = op {
                return Ok(Ok(Json(customer::register(db, &id, p)?)));
            }
            let mut user = authenticate(db, &hash)?;
            let actor = user.id.clone();
            let role = customer::scope(db, &mut user, org.as_deref(), &op)?;
            let team_write = actor != user.id
                && matches!(op, Op::Create(_) | Op::Act(_) | Op::Vote(_) | Op::Verify(_));
            let previous = if team_write {
                db.one("SELECT coalesce(max(seq),0) FROM log", &[])?
                    .col::<i64>(0)?
            } else {
                0
            };
            let value = match op {
                Op::Trust => rules::trust::inspect(db, &user, &id)?,
                Op::Approvals(c) => rules::approvals::handle(db, &user, &actor, c)?,
                Op::Rules(c) => rules::manage_rules(db, &user, c)?,
                Op::Billing(c) => product::billing(db, &user, c)?,
                Op::Readiness(c) => product::readiness(db, &user, c)?,
                Op::Agents => product::agents(db, &user)?,
                Op::Timeline => product::timeline(db, &user, &id)?,
                Op::Dashboard => customer::profile(db, &user, &actor, &role)?,
                Op::Rename(p) => customer::rename(db, &user, p)?,
                Op::Member(m) => customer::member(db, &user, &id, m)?,
                Op::Evidence => customer::evidence(db, &user, &actor, &id, None)?,
                Op::Attach(a) => customer::evidence(db, &user, &actor, &id, Some(a))?,
                Op::Report(f) => customer::report(db, &user, f)?,
                Op::Inbox => customer::inbox(db, &user, &actor, None)?,
                Op::Seen(r) => customer::inbox(db, &user, &actor, Some(r))?,
                Op::Identity => json!({"id":user.id,"role":user.role,"owner":user.owner}),
                Op::Ledger(after) => ledger::report(db, &user, &id, after)?,
                Op::Read | Op::Create(_) | Op::Act(_) | Op::Verify(_) | Op::Vote(_) => {
                    match agreement(db, &user, &id, op) {
                        Err(e)
                            if matches!(
                                e.1,
                                "velocity_owner_review"
                                    | "duplicate_owner_review"
                                    | "budget_exceeded"
                                    | "owner_required"
                                    | "policy_frozen"
                                    | "policy_denied"
                                    | "verification_required"
                            ) =>
                        {
                            // These denials happen before any spend or balance change.
                            audit(db, &user.id, &id, "risk_denial", json!(e.1))?;
                            return Ok(Err(e));
                        }
                        other => other?,
                    }
                }
                Op::Audit => audit_history(db, &user, &id)?,
                other => manage(db, &user, &id, other)?,
            };
            if team_write
                && let Some(r) = db
                    .rows(
                        "SELECT action FROM log WHERE seq>? AND target=? ORDER BY seq LIMIT 1",
                        params![previous, id],
                    )?
                    .pop()
            {
                audit(
                    db,
                    &actor,
                    &id,
                    "team_action",
                    json!({"org":user.id,"action":r.col::<String>(0)?}),
                )?;
            }
            Ok(Ok(Json(value)))
        };
        if let Some(pg) = &app.pg {
            return pg.transaction(read, false, |db| process(db))?;
        }
        let mut c = Connection::open(app.file.as_ref())?;
        let db = c.transaction_with_behavior(if read {
            rusqlite::TransactionBehavior::Deferred
        } else {
            rusqlite::TransactionBehavior::Immediate
        })?;
        let result = process(&db)?;
        db.commit()?;
        result
    })
    .await
    .map_err(internal)?
}

fn audit_history(db: &dyn Store, user: &User, id: &str) -> Result<Value> {
    ensure(user.role == "operator", DENIED)?;
    let mut events = vec![];
    for r in db.rows(
        "SELECT seq,at,actor,action,details FROM log WHERE target=? ORDER BY seq",
        params![id],
    )? {
        events.push(json!({
            "seq":r.col::<i64>(0)?, "at":r.col::<i64>(1)?,
            "actor":r.col::<String>(2)?, "action":r.col::<String>(3)?,
            "details":serde_json::from_str::<Value>(&r.col::<String>(4)?)?
        }));
    }
    Ok(json!(events))
}
fn router(app: App) -> Router {
    #[derive(Deserialize)]
    struct Page {
        #[serde(default)]
        after: i64,
    }
    Router::new()
        .merge(web::routes())
        .merge(preview::pages())
        .route("/trust/{id}", get(|s, h, p| serve(s, h, p, Op::Trust)))
        .route(
            "/approvals/{id}",
            get(|s, h, p| serve(s, h, p, Op::Approvals(None)))
                .post(|s, h, p, Json(v)| serve(s, h, p, Op::Approvals(Some(v)))),
        )
        .route(
            "/policies/{id}",
            get(|s, h, p| serve(s, h, p, Op::Rules(None)))
                .post(|s, h, p, Json(v)| serve(s, h, p, Op::Rules(Some(v)))),
        )
        .route(
            "/billing/{id}",
            get(|s, h, p| serve(s, h, p, Op::Billing(None)))
                .post(|s, h, p, Json(v)| serve(s, h, p, Op::Billing(Some(v)))),
        )
        .route(
            "/readiness/{id}",
            get(|s, h, p| serve(s, h, p, Op::Readiness(None)))
                .post(|s, h, p, Json(v)| serve(s, h, p, Op::Readiness(Some(v)))),
        )
        .route("/delegates/{id}", get(|s, h, p| serve(s, h, p, Op::Agents)))
        .route(
            "/agreements/{id}/timeline",
            get(|s, h, p| serve(s, h, p, Op::Timeline)),
        )
        .route(
            "/profile/{id}",
            put(|s, h, p, Json(v)| serve(s, h, p, Op::Rename(v))),
        )
        .route(
            "/reports/{id}",
            get(|s, h, p, axum::extract::Query(f)| serve(s, h, p, Op::Report(f))),
        )
        .route(
            "/register/{id}",
            post(|s, h, p, Json(v)| serve(s, h, p, Op::Register(v))),
        )
        .route(
            "/team/{id}",
            put(|s, h, p, Json(v)| serve(s, h, p, Op::Member(v))),
        )
        .route(
            "/agreements/{id}/evidence",
            get(|s, h, p| serve(s, h, p, Op::Evidence))
                .post(|s, h, p, Json(v)| serve(s, h, p, Op::Attach(v))),
        )
        .route(
            "/activity/{id}",
            get(|s, h, p| serve(s, h, p, Op::Inbox))
                .post(|s, h, p, Json(v)| serve(s, h, p, Op::Seen(v))),
        )
        .route(
            "/dashboard/{id}",
            get(|s, h, p| serve(s, h, p, Op::Dashboard)),
        )
        .route(
            "/agreements/{id}/vote",
            post(|s, h, p, Json(v)| serve(s, h, p, Op::Vote(v))),
        )
        .route("/session/{id}", get(|s, h, p| serve(s, h, p, Op::Identity)))
        .route(
            "/ledger/{id}",
            get(
                |s, h, p, axum::extract::Query(q): axum::extract::Query<Page>| {
                    serve(s, h, p, Op::Ledger(q.after))
                },
            ),
        )
        .route(
            "/agreements/{id}/verify",
            post(|s, h, p, Json(v)| serve(s, h, p, Op::Verify(v))),
        )
        .route(
            "/owners/{id}",
            post(|s, h, p, Json(v)| serve(s, h, p, Op::Owner(v))),
        )
        .route("/principals/{id}", get(|s, h, p| serve(s, h, p, Op::Me)))
        .route(
            "/agents/{id}",
            post(|s, h, p, Json(v)| serve(s, h, p, Op::Agent(v)))
                .put(|s, h, p, Json(v)| serve(s, h, p, Op::Policy(v)))
                .delete(|s, h, p| serve(s, h, p, Op::Revoke)),
        )
        .route(
            "/principals/{id}/rotate",
            post(|s, h, p| serve(s, h, p, Op::Rotate)),
        )
        .route(
            "/agreements/{id}",
            put(|s, h, p, Json(v)| serve(s, h, p, Op::Create(v)))
                .get(|s, h, p| serve(s, h, p, Op::Read)),
        )
        .route(
            "/agreements/{id}/actions",
            post(|s, h, p, Json(v)| serve(s, h, p, Op::Act(v))),
        )
        .route("/audit/{id}", get(|s, h, p| serve(s, h, p, Op::Audit)))
        .layer(DefaultBodyLimit::max(16384))
        .layer(axum::middleware::map_response(
            |mut r: Response| async move {
                r.headers_mut()
                    .insert("cache-control", "no-store".parse().unwrap());
                r
            },
        ))
        .layer(axum::middleware::from_fn(web::guard))
        .with_state(app)
}
#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let run = launch::command().await?;
    if matches!(run, launch::Run::Done) {
        return Ok(());
    }
    let workspace = matches!(run, launch::Run::Workspace);
    let file = if workspace {
        PathBuf::from(".parley/workspace.db")
    } else {
        std::env::var_os("PARLEY_DB")
            .map(PathBuf::from)
            .unwrap_or_else(|| "parley-v2.db".into())
    };
    let init = matches!(run, launch::Run::Init);
    let (app, key) = tokio::task::spawn_blocking(move || -> Result<_> {
        let bootstrap = |db: &dyn Store| -> Result<Option<String>> {
            ensure(ledger::reconcile(db)?["balanced"] == true, CONFLICT)?;
            if workspace
                && db
                    .rows("SELECT id FROM principals WHERE role='operator'", &[])?
                    .is_empty()
            {
                // Self-service workspaces never expose an administrator credential.
                issue(db, "operator", "operator", "operator", None, 0)?;
                db.run("UPDATE principals SET digest=NULL WHERE id='operator'", &[])?;
                return Ok(None);
            }
            if init {
                return issue(db, "operator", "operator", "operator", None, 0).map(Some);
            }
            ensure(
                !db.rows("SELECT id FROM principals WHERE role='operator'", &[])?
                    .is_empty(),
                Error(S::CONFLICT, "Run cargo run -- init first"),
            )?;
            Ok(None)
        };
        if let Ok(url) = std::env::var("PARLEY_POSTGRES") {
            let pool = store::PgPool::new(&url)?;
            let key = pool.transaction(false, true, |db| bootstrap(db))?;
            Ok((
                App {
                    file: Arc::new(file),
                    pg: Some(Arc::new(pool)),
                    slots: Arc::new(tokio::sync::Semaphore::new(16)),
                },
                key,
            ))
        } else {
            let app = App::new(file.clone())?;
            let db = Connection::open(file)?;
            let tx = db.unchecked_transaction()?;
            let key = bootstrap(&tx)?;
            tx.commit()?;
            Ok((app, key))
        }
    })
    .await?
    .map_err(|e| e.1)?;
    if let Some(key) = key {
        println!("{key}");
        return Ok(());
    }
    let port = std::env::var("PARLEY_PORT")
        .unwrap_or_else(|_| "38471".into())
        .parse::<u16>()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!(
        "Parley local sandbox http://{} | simulated GBP",
        listener.local_addr()?
    );
    tokio::spawn(app.clone().monitor());
    axum::serve(listener, router(app)).await?;
    Ok(())
}
#[cfg(test)]
mod tests;
