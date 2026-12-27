//! HTTPS requests arrive through the Worker. All SQL calls below run synchronously
//! inside one tenant Durable Object storage transaction.
#![allow(dead_code)]
use http::StatusCode as S;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
struct Error(S, &'static str);
fn internal<T>(_: T) -> Error {
    Error(S::INTERNAL_SERVER_ERROR, "internal")
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        BAD
    }
}
macro_rules! params {($($v:expr),* $(,)?)=>{&[$(json!($v)),*]}}
mod commerce;
mod controls;
mod network;
mod cases;
struct Row(Vec<Value>);
impl Row {
    fn col<T: serde::de::DeserializeOwned>(&self, i: usize) -> Result<T> {
        let v = self.0.get(i).ok_or_else(|| internal(()))?.clone();
        let v = if std::any::type_name::<T>() == "bool" {
            json!(v.as_i64() == Some(1))
        } else {
            v
        };
        serde_json::from_value(v).map_err(internal)
    }
}
trait Store {
    fn ceiling(&self) -> i64;
    fn run(&self, sql: &str, args: &[Value]) -> Result<usize>;
    fn rows(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>>;
    fn one(&self, sql: &str, args: &[Value]) -> Result<Row> {
        self.rows(sql, args)?.into_iter().next().ok_or(MISSING)
    }
    fn binding(&self, id: &str) -> Result<Value>;
}
struct Db(js_sys::Function, i64);
impl Db {
    fn execute(&self, sql: &str, args: &[Value], write: bool) -> Result<String> {
        self.0
            .call3(
                &JsValue::NULL,
                &sql.into(),
                &serde_json::to_string(args)?.into(),
                &write.into(),
            )
            .map_err(internal)?
            .as_string()
            .ok_or_else(|| internal(()))
    }
}
impl Store for Db {
    fn binding(&self, id: &str) -> Result<Value> {
        controls::binding(self, id)
    }
    fn ceiling(&self) -> i64 {
        self.1
    }
    fn run(&self, sql: &str, args: &[Value]) -> Result<usize> {
        serde_json::from_str(&self.execute(sql, args, true)?).map_err(internal)
    }
    fn rows(&self, sql: &str, args: &[Value]) -> Result<Vec<Row>> {
        let rows: Vec<Vec<Value>> =
            serde_json::from_str(&self.execute(sql, args, false)?).map_err(internal)?;
        Ok(rows.into_iter().map(Row).collect())
    }
}
#[path = "../../src/auth.rs"]
mod auth;
#[path = "../../src/escrow.rs"]
mod escrow;
#[path = "../../src/verify.rs"]
mod verify;
use auth::*;
use escrow::*;
include!("../../src/shared.rs");
mod reports {
    use super::*;
    include!("../../src/reconcile.rs");
    include!("../../src/timeline.rs");
}
use reports::*;
enum Op {
    Owner(Owner),
    Agent(Policy),
    Policy(Policy),
    Rotate,
    Revoke,
    Me,
    Read,
    Create(Terms),
    Act(Action),
    Verify(verify::Evidence),
    Vote(Vote),
}

const BUY: &str = "cake-buyer";
const SELL: &str = "rose-bakery";
fn policy(buy: bool, expires: i64, ceiling: i64) -> Result<Policy> {
    Ok(serde_json::from_value(json!({
    "actions":if buy{vec!["read","proposed","funded","released","disputed","cancelled","expired"]}else{vec!["read","accepted","submitted","refunded","disputed","cancelled","expired"]},
    "counterparties":[if buy{SELL}else{BUY}],"categories":["general"],
    "per_transaction":ceiling,"daily":ceiling,"monthly":ceiling,"total":ceiling,
    "approval_above":if buy{5000}else{ceiling},"expires_at":expires
    }))?)
}
fn seed(db: &dyn Store) -> Result<()> {
    if !db
        .rows("SELECT id FROM principals WHERE id='buyer'", &[])?
        .is_empty()
    {
        return Ok(());
    }
    for (owner, agent, credit) in [("buyer", BUY, db.ceiling()), ("seller", SELL, 0)] {
        issue(db, owner, owner, "owner", None, credit)?;
        issue(
            db,
            agent,
            owner,
            "agent",
            Some(&policy(agent == BUY, now(db)? + 604800, db.ceiling())?),
            0,
        )?;
    }
    db.run("UPDATE principals SET digest=NULL", &[])?;
    Ok(())
}
fn check_active(db: &dyn Store) -> Result<()> {
    ensure(
        db.one("SELECT paused FROM cloud_status WHERE id=1", &[])?
            .col::<i64>(0)?
            == 0,
        Error(S::FORBIDDEN, "workspace_paused"),
    )
}
fn redeem(db: &dyn Store, input: &Value) -> Result<Value> {
    let cmd = input["command"].as_str().ok_or(BAD)?;
    let nonce = input["nonce"].as_str().ok_or(BAD)?;
    let issued = input["issued"].as_i64().ok_or(BAD)?;
    let at = now(db)?;
    ensure((at - 599..=at).contains(&issued) && valid(nonce), UNAUTH)?;
    ensure(
        db.run(
            "INSERT OR IGNORE INTO invitations(nonce,issued) VALUES(?,?)",
            params![nonce, issued],
        )? == 1,
        CONFLICT,
    )?;
    seed(db)?;
    if matches!(cmd, "pause" | "resume") {
        ensure(
            db.run(
                "UPDATE cloud_status SET paused=?,updated=? WHERE id=1 AND updated<?",
                params![if cmd == "pause" { 1 } else { 0 }, issued, issued],
            )? == 1,
            CONFLICT,
        )?;
        audit(db, "cloud", "workspace", cmd, Value::Null)?;
        return Ok(json!({"sandbox":true,"paused":cmd=="pause"}));
    }
    let role = cmd.strip_prefix("revoke-").unwrap_or(cmd);
    let id = controls::key_id(db, role)?;
    let revoke = cmd.starts_with("revoke-");
    let ttl = input["ttl"].as_i64().ok_or(BAD)?;
    ensure((60..=604800).contains(&ttl), BAD)?;
    let until = at + ttl;
    ensure(db.run("INSERT INTO cloud_keys(id,issued,expires) VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET issued=excluded.issued,expires=excluded.expires WHERE cloud_keys.issued<excluded.issued",params![id,issued,if revoke{0}else{until}])?==1,CONFLICT)?;
    controls::refresh_member(db, id, revoke)?;
    if revoke {
        db.run("UPDATE principals SET digest=NULL WHERE id=?", params![id])?;
        audit(db, "cloud", id, "revoked", Value::Null)?;
        return Ok(json!({"sandbox":true,"revoked":role}));
    }
    check_active(db)?;
    let key = input["key"].as_str().ok_or(BAD)?;
    db.run(
        "UPDATE principals SET digest=? WHERE id=?",
        params![digest(key), id],
    )?;
    if matches!(id, BUY | SELL) || id.starts_with("agent-") {
        let mut grant: Policy = serde_json::from_str(
            &db.one("SELECT policy FROM principals WHERE id=?", params![id])?
                .col::<String>(0)?,
        )?;
        grant.expires_at = until;
        db.run(
            "UPDATE principals SET policy=? WHERE id=?",
            params![serde_json::to_string(&grant)?, id],
        )?;
    }
    audit(db, "cloud", id, "rotated", json!({"expires_at":until}))?;
    Ok(json!({"sandbox":true,"api_key":key,"id":id,"role":role,"expires_at":until}))
}
fn dispatch(db: &dyn Store, input: &Value) -> Result<Value> {
    for row in db.rows(
        "SELECT member FROM teammates JOIN cloud_keys ON member=id WHERE expires<=?",
        params![now(db)?],
    )? {
        controls::refresh_member(db, &row.col::<String>(0)?, true)?;
    }
    if let Some(op) = input["manage"].as_str() {
        let owner = input["owner"].as_str().ok_or(UNAUTH)?;
        let hash = digest(owner);
        if op == "signup" {
            ensure(
                db.run(
                    "INSERT OR IGNORE INTO workspace_owner VALUES(1,?)",
                    params![hash],
                )? == 1,
                CONFLICT,
            )?;
            seed(db)?;
            return Ok(json!({"sandbox":true,"owner_code":owner}));
        }
        ensure(
            !db.rows(
                "SELECT id FROM workspace_owner WHERE id=1 AND hash=?",
                params![hash],
            )?
            .is_empty(),
            UNAUTH,
        )?;
        check_active(db)?;
        if op == "controls" {
            return controls::admin(db, &input["body"]);
        }
        if op == "billing" {
            return commerce::report(db, &input["body"]);
        }
        if op == "status" {
            let mut roles = json!({});
            for (role, id) in [("buyer", BUY), ("seller", SELL), ("reviewer", "buyer")] {
                if let Some(row) = db
                    .rows("SELECT expires FROM cloud_keys WHERE id=?", params![id])?
                    .first()
                {
                    roles[role] = json!(row.col::<i64>(0)?);
                }
            }
            let mut identities = vec![];
            for row in db.rows("SELECT p.id,p.owner,p.role,coalesce(k.expires,0),p.policy FROM principals p LEFT JOIN cloud_keys k ON k.id=p.id WHERE p.role IN ('agent','viewer') OR p.id='seller' ORDER BY p.id",&[])?{
                let id:String=row.col(0)?;
                let role=match id.as_str(){BUY=>"buyer",SELL=>"seller","seller"=>"seller-reviewer",_=>&id};
                let expires:i64=row.col(3)?; if expires>0 { roles[role]=json!(expires); }
                let grant:Option<Policy>=row.col::<Option<String>>(4)?.map(|s|serde_json::from_str(&s)).transpose()?;
                identities.push(json!({"id":id,"owner":row.col::<String>(1)?,"role":row.col::<String>(2)?,"categories":grant.map(|p|p.categories)}));
            }
            return Ok(json!({"sandbox":true,"roles":roles,"identities":identities}));
        }
        if op == "rotate" {
            let next = input["next"].as_str().ok_or(BAD)?;
            db.run(
                "UPDATE workspace_owner SET hash=? WHERE id=1",
                params![digest(next)],
            )?;
            return Ok(json!({"sandbox":true,"owner_code":next}));
        }
        ensure(op == "keys", BAD)?;
        let cmd = input["command"].as_str().ok_or(BAD)?;
        controls::key_id(db, cmd.strip_prefix("revoke-").unwrap_or(cmd))?;
        let mut grant = input.clone();
        grant["issued"] = json!(now(db)?);
        return redeem(db, &grant);
    }
    if !input["command"].is_null() {
        return redeem(db, input);
    }
    check_active(db)?;
    if input.get("relay").is_some(){return network::trade(db,input);}
    let key = input["key"].as_str().ok_or(UNAUTH)?;
    let user = authenticate(db, &digest(key))?;
    let expires = db
        .one(
            "SELECT expires FROM cloud_keys WHERE id=?",
            params![user.id],
        )?
        .col::<i64>(0)?;
    ensure(now(db)? < expires, UNAUTH)?;
    let body = &input["body"];
    let method = input["method"].as_str().ok_or(BAD)?;
    let path = input["path"].as_str().ok_or(BAD)?;
    if method == "GET" && path == "/v1/session/me" {
        return Ok(
            json!({"id":user.id,"owner":user.owner,"role":user.role,"sandbox":true,"expires_at":expires,"policy":user.policy}),
        );
    }
    if method == "GET" && path == "/v1/policies/me" {
        return rules::assigned(db, &user);
    }
    if path == "/v1/approvals/me" {
        ensure(matches!(user.role.as_str(), "owner" | "viewer"), DENIED)?;
        let vote = if method == "POST" {
            Some(serde_json::from_value(body.clone())?)
        } else {
            ensure(method == "GET", BAD)?;
            None
        };
        return rules::approvals::handle(db, &controls::principal(&user.owner), &user.id, vote);
    }
    if method == "POST" && path == "/v1/quote" {
        ensure(user.policy.is_some(), DENIED)?;
        return commerce::quote(db, body["amount_pence"].as_i64().ok_or(BAD)?);
    }
    let parts: Vec<_> = path.split('/').collect();
    let ["", "v1", "agreements", id, rest @ ..] = parts.as_slice() else {
        return Err(MISSING);
    };
    ensure(
        valid(id)
            && !matches!(
                *id,
                "buyer" | "seller" | "cake-buyer" | "rose-bakery" | "cloud" | "workspace"
            ),
        BAD,
    )?;
    if id.starts_with("net-") {
        ensure(db.rows("SELECT id FROM agreements WHERE id=? AND json_extract(record,'$.seller_owner') NOT LIKE 'peer-%'",params![id])?.len()==1, MISSING)?;
    }
    if method == "POST" && rest == ["check"] {
        return rules::check_action(db, &user, id, body["action"].as_str().ok_or(BAD)?);
    }
    if method == "POST" && rest == ["verify"] {
        ensure(user.id == "buyer", DENIED)?;
        return agreement(
            db,
            &user,
            id,
            Op::Verify(serde_json::from_value(body.clone())?),
        );
    }
    if method == "GET" && rest == ["settlement"] {
        return controls::settlement(db, &user, id);
    }
    if method == "GET" && rest == ["timeline"] {
        return timeline(db, &user, id);
    }
    if method == "GET" && rest.is_empty() {
        return commerce::attach(db, id, agreement(db, &user, id, Op::Read)?);
    }
    ensure(user.policy.is_some(), DENIED)?;
    let mut pending_quote = None;
    let op = match (method, rest) {
        ("PUT", []) => {
            ensure(
                controls::agent_pair(db, body)?
                    && (body["verification"].is_null()
                        || body["verification"]["verifier"] == "buyer")
                    && (body.get("fee_pence").is_none() || body["fee_pence"].as_i64() == Some(0)),
                BAD,
            )?;
            let (proposal, quote) = commerce::proposal(db, id, body)?;
            pending_quote = quote;
            Op::Create(serde_json::from_value(proposal)?)
        }
        ("POST", ["actions"]) => Op::Act(serde_json::from_value(body.clone())?),
        _ => return Err(MISSING),
    };
    let result = agreement(db, &user, id, op)?;
    if let Some(q) = pending_quote {
        audit(db, "system:fees", id, "price_locked", q)?;
    }
    ensure(reconcile(db)?["balanced"] == true, CONFLICT)?;
    commerce::attach(db, id, result)
}
#[wasm_bindgen]
pub fn run(sql: js_sys::Function, request: &str) -> String {
    execute(Db(sql, 10_000), request)
}

// Only the isolated walkthrough object calls this export. Workspace requests always use run.
#[wasm_bindgen]
pub fn run_example(sql: js_sys::Function, request: &str, scenario: &str) -> String {
    let budget = match scenario {
        "enterprise" => 75_000_000,
        "construction" => 48_000_000,
        "design" => 120_000,
        "custom" => 85_000,
        "software" => 450_000,
        "freelance" => 35_000,
        _ => 10_000,
    };
    execute(Db(sql, budget), request)
}

fn execute(db: Db, request: &str) -> String {
    let result = serde_json::from_str(request)
        .map_err(|_| BAD)
        .and_then(|v| dispatch(&db, &v));
    match result{
 Ok(body)=>json!({"status":200,"body":body}).to_string(),
 Err(Error(code,reason))=>json!({"status":code.as_u16(),"body":{"error":reason},"commit":matches!(reason,"owner_required"|"policy_denied"|"policy_frozen"|"budget_exceeded"|"verification_required"|"duplicate_owner_review"|"velocity_owner_review")}).to_string()
 }
}
