//! Shared sandbox trades have a single journal in the buyer workspace.
//! Only the Worker can populate the top-level relay envelope.
use super::*;

fn address(v: &Value) -> Result<&str> {
    let s = v.as_str().ok_or(BAD)?;
    ensure(
        s.len() == 32
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        BAD,
    )?;
    Ok(s)
}
pub fn links(db: &dyn Store, side: &str, v: &Value) -> Result<Value> {
    if v.get("peer").is_some() {
        let peer = address(&v["peer"])?;
        let cap = v["cap"].as_i64().ok_or(BAD)?;
        ensure((0..=db.ceiling()).contains(&cap), BAD)?;
        let old = limit(db, side, peer)?;
        ensure(v["previous"] == old, CONFLICT)?;
        if old == 0 && cap > 0 {
            ensure(
                db.one(
                    "SELECT count(*) FROM network_links WHERE side=?",
                    params![side],
                )?
                .col::<i64>(0)?
                    < 32,
                CONFLICT,
            )?;
        }
        db.run(
            "DELETE FROM network_links WHERE side=? AND peer=?",
            params![side, peer],
        )?;
        if cap > 0 {
            db.run(
                "INSERT INTO network_links VALUES(?,?,?)",
                params![side, peer, cap],
            )?;
        }
        audit(
            db,
            "workspace",
            side,
            "network_permission",
            json!({"peer":peer,"cap":cap,"previous":old}),
        )?;
    }
    let mut peers = json!({});
    for row in db.rows(
        "SELECT peer,cap FROM network_links WHERE side=? ORDER BY peer",
        params![side],
    )? {
        peers[row.col::<String>(0)?] = json!(row.col::<i64>(1)?);
    }
    let mut receipts = vec![];
    for row in db.rows(
        "SELECT buyer,deal,pence FROM network_receipts ORDER BY rowid DESC LIMIT 20",
        &[],
    )? {
        receipts.push(json!({"buyer":row.col::<String>(0)?,"deal":row.col::<String>(1)?,"pence":row.col::<i64>(2)?}));
    }
    Ok(json!({"peers":peers,"receipts":receipts}))
}
fn limit(db: &dyn Store, side: &str, peer: &str) -> Result<i64> {
    db.one(
        "SELECT coalesce(max(cap),0) FROM network_links WHERE side=? AND peer=?",
        params![side, peer],
    )?
    .col(0)
}
fn allowed(db: &dyn Store, side: &str, peer: &str, amount: i64) -> Result<()> {
    let cap = limit(db, side, peer)?;
    ensure(cap > 0, Error(S::FORBIDDEN, "partner_not_enabled"))?;
    ensure(
        amount > 0 && amount <= cap,
        Error(S::FORBIDDEN, "partner_limit"),
    )
}
fn session(db: &dyn Store, input: &Value) -> Result<User> {
    let u = authenticate(db, &digest(input["key"].as_str().ok_or(UNAUTH)?))?;
    ensure(
        db.one("SELECT expires FROM cloud_keys WHERE id=?", params![u.id])?
            .col::<i64>(0)?
            > now(db)?,
        UNAUTH,
    )?;
    Ok(u)
}
pub fn trade(db: &dyn Store, x: &Value) -> Result<Value> {
    let b = address(&x["from"])?;
    let s = address(&x["to"])?;
    ensure(b != s, BAD)?;
    let id = x["order"].as_str().ok_or(BAD)?;
    ensure(valid(id) && id.starts_with("net-"), BAD)?;
    let body = &x["body"];
    let action = body["action"].as_str().unwrap_or("");
    let op = x["operation"].as_str().ok_or(BAD)?;
    if op == "nominate" {
        let candidate = address(&body["arbitrator_workspace"])?;
        ensure(candidate != b && candidate != s, BAD)?;
    }
    let seller_id = format!("peer-{s}");
    let buyer_id = format!("peer-{b}");
    let remote = x["seller"] == true;
    let phase = x["relay"].as_str().ok_or(BAD)?;
    if !x["judge"].is_null() {
        let judge = address(&x["judge"])?;
        ensure(
            judge != b && judge != s && matches!(op, "award" | "case"),
            DENIED,
        )?;
        if phase == "authorize" {
            ensure(session(db, x)?.id == "buyer", DENIED)?;
            return Ok(json!({"authorized":true}));
        }
        ensure(phase == "adjudicate", DENIED)?;
        return cases::arbitrate(db, x);
    }
    if phase == "authorize" {
        let u = session(db, x)?;
        ensure(
            if remote {
                match op {
                    "reviews" | "sign" => {
                        u.owner == "seller" && matches!(u.role.as_str(), "owner" | "viewer")
                    }
                    "vote" | "nominate" | "case" => u.id == "seller",
                    _ => u.id == SELL,
                }
            } else {
                u.id == BUY
                    || (u.id == "buyer"
                        && matches!(
                            op,
                            "verify" | "read" | "receipt" | "vote" | "nominate" | "case"
                        ))
            },
            DENIED,
        )?;
        if remote {
            ensure(
                matches!(
                    op,
                    "read"
                        | "receipt"
                        | "act"
                        | "check"
                        | "reviews"
                        | "sign"
                        | "vote"
                        | "nominate"
                        | "case"
                ),
                DENIED,
            )?;
            // Closed partnerships retain historical receipts and the ability to finish open holds.
            ensure(!db.rows("SELECT 1 FROM log WHERE target='seller' AND action='network_permission' AND json_extract(details,'$.peer')=? LIMIT 1",params![b])?.is_empty(),DENIED)?;
        }
        if matches!(op, "act" | "check") {
            ensure(
                if remote {
                    matches!(
                        action,
                        "accepted" | "submitted" | "refunded" | "cancelled" | "disputed"
                    )
                } else {
                    matches!(
                        action,
                        "funded" | "released" | "cancelled" | "expired" | "disputed"
                    )
                },
                DENIED,
            )?;
        }
        if op == "create"
            || (matches!(op, "check" | "act") && matches!(action, "accepted" | "funded"))
        {
            allowed(
                db,
                if remote { "seller" } else { "buyer" },
                if remote { b } else { s },
                1,
            )?;
        }
        Ok(json!({"authorized":true}))
    } else if phase == "receive" {
        let receipt = &x["receipt"];
        ensure(
            receipt["state"] == "released"
                && receipt["order"] == id
                && receipt["sandbox"] == true
                && receipt["real_money"] == false,
            BAD,
        )?;
        let amount = receipt["seller_pence"].as_i64().ok_or(BAD)?;
        ensure(amount > 0 && amount <= db.ceiling(), BAD)?;
        db.run(
            "INSERT OR IGNORE INTO network_receipts VALUES(?,?,?,?)",
            params![b, id, amount, now(db)?],
        )?;
        ensure(
            db.one(
                "SELECT pence FROM network_receipts WHERE buyer=? AND deal=?",
                params![b, id],
            )?
            .col::<i64>(0)?
                == amount,
            CONFLICT,
        )?;
        Ok(json!({"recorded":true}))
    } else if phase == "capacity" {
        let amount = x["amount"].as_i64().ok_or(BAD)?;
        allowed(db, "seller", b, amount)?;
        let binding = controls::binding(db, "seller")?;
        let route = &binding["accounts"];
        let at = now(db)?;
        ensure(
            route["paused"] != true
                && route["expires_at"].as_i64().is_none_or(|t| t > at)
                && route["limit_pence"].as_i64().is_none_or(|n| n >= amount),
            Error(S::FORBIDDEN, "seller_route_unavailable"),
        )?;
        Ok(json!({"available":true}))
    } else if phase == "review" {
        let u = session(db, x)?;
        ensure(
            remote
                && match op {
                    "sign" | "reviews" => {
                        u.owner == "seller" && matches!(u.role.as_str(), "owner" | "viewer")
                    }
                    "vote" | "nominate" => u.id == "seller",
                    _ => u.id == SELL,
                },
            DENIED,
        )?;
        let mut record = x["record"].clone();
        record["terms"]["buyer"] = json!(buyer_id);
        record["buyer_owner"] = json!(buyer_id);
        record["terms"]["seller"] = json!(SELL);
        record["seller_owner"] = json!("seller");
        if action == "accepted" {
            allowed(
                db,
                "seller",
                b,
                record["terms"]["amount_pence"].as_i64().ok_or(BAD)?,
            )?;
        }
        cases::review(db, x, &u, record)
    } else {
        ensure(phase == "order" || phase == "snapshot", BAD)?;
        let mut u = if remote {
            controls::principal(&seller_id)
        } else {
            session(db, x)?
        };
        if !remote {
            ensure(
                u.id == BUY
                    || (u.id == "buyer"
                        && matches!(
                            op,
                            "verify" | "read" | "receipt" | "vote" | "nominate" | "case"
                        )),
                DENIED,
            )?;
            if let Some(p) = u.policy.as_mut() {
                p.counterparties = vec![seller_id.clone()];
            }
        }
        let existing = db
            .rows("SELECT record FROM agreements WHERE id=?", params![id])?
            .pop();
        let mut record = Value::Null;
        if let Some(row) = existing {
            record = serde_json::from_str(&row.col::<String>(0)?)?;
            ensure(
                record["seller_owner"] == seller_id && record["terms"]["seller"] == seller_id,
                MISSING,
            )?;
        } else {
            ensure(op == "create" && !remote, MISSING)?;
        }
        if action == "accepted" && remote {
            allowed(
                db,
                "buyer",
                s,
                record["terms"]["amount_pence"].as_i64().ok_or(BAD)?,
            )?;
        }
        let mut arbitrator = cases::appointment(db, id)?;
        if phase == "snapshot" {
            return Ok(record);
        }
        if remote && op == "act" {
            ensure(
                matches!(
                    action,
                    "accepted" | "submitted" | "refunded" | "cancelled" | "disputed"
                ) && x["record"] == record,
                CONFLICT,
            )?;
        }
        if op == "nominate" {
            ensure(remote || u.id == "buyer", DENIED)?;
            if remote {
                ensure(x["record"] == record, CONFLICT)?;
            }
            return cases::nominate(db, id, &record, &u, remote, &body["arbitrator_workspace"]);
        }
        if op == "case" {
            ensure(remote || u.id == "buyer", DENIED)?;
            return cases::summary(db, id, &record);
        }
        if op == "act" && action == "disputed" {
            ensure(
                body["note"]
                    .as_str()
                    .is_some_and(|n| !n.trim().is_empty() && n.len() <= 512),
                BAD,
            )?;
        }
        if remote && op == "act" && action == "accepted" {
            ensure(
                body["arbitrator_workspace"] == arbitrator,
                Error(S::CONFLICT, "confirm_arbitrator"),
            )?;
        }
        let mut payload = body.clone();
        if (op == "create" || action == "accepted")
            && let Some(m) = payload.as_object_mut()
        {
            m.remove("arbitrator_workspace");
        }
        let result = match op {
            "vote" if remote || u.id == "buyer" => {
                if remote {
                    ensure(x["record"] == record, CONFLICT)?;
                }
                agreement(
                    db,
                    &u,
                    id,
                    Op::Vote(serde_json::from_value(cases::position(body)?)?),
                )?
            }
            "read" => agreement(db, &u, id, Op::Read)?,
            "receipt" => {
                let mut receipt = controls::settlement(db, &u, id)?;
                receipt["buyer_workspace"] = json!(b);
                receipt["seller_workspace"] = json!(s);
                if remote {
                    receipt.as_object_mut().ok_or(BAD)?.remove("routes");
                }
                return Ok(receipt);
            }
            "create" if !remote => {
                ensure(
                    body["buyer"] == BUY
                        && body["seller"] == seller_id
                        && body.get("fee_pence").is_none()
                        && (body["verification"].is_null()
                            || body["verification"]["verifier"] == "buyer"),
                    BAD,
                )?;
                let requested = &body["arbitrator_workspace"];
                if !requested.is_null() {
                    let judge = address(requested)?;
                    ensure(judge != b && judge != s, BAD)?;
                }
                if !record.is_null() {
                    ensure(&arbitrator == requested, CONFLICT)?;
                }
                let (terms, q) = commerce::proposal(db, id, &payload)?;
                allowed(db, "buyer", s, terms["amount_pence"].as_i64().ok_or(BAD)?)?;
                if db
                    .rows("SELECT 1 FROM principals WHERE id=?", params![seller_id])?
                    .is_empty()
                {
                    issue(db, &seller_id, &seller_id, "owner", None, 0)?;
                }
                let result = agreement(db, &u, id, Op::Create(serde_json::from_value(terms)?))?;
                if record.is_null() && !requested.is_null() {
                    audit(db, &u.id, id, "network_arbitrator", requested.clone())?;
                    arbitrator = requested.clone();
                }
                if let Some(q) = q {
                    audit(db, "system:fees", id, "price_locked", q)?;
                }
                result
            }
            "verify" if u.id == "buyer" => {
                return agreement(
                    db,
                    &u,
                    id,
                    Op::Verify(serde_json::from_value(body.clone())?),
                );
            }
            "check" if !remote => return rules::check_action(db, &u, id, action),
            "act" => {
                if action == "funded" {
                    allowed(
                        db,
                        "buyer",
                        s,
                        record["terms"]["amount_pence"].as_i64().ok_or(BAD)?,
                    )?;
                    ensure(x["record"] == record, CONFLICT)?;
                }
                agreement(db, &u, id, Op::Act(serde_json::from_value(payload)?))?
            }
            _ => return Err(DENIED),
        };
        ensure(reconcile(db)?["balanced"] == true, CONFLICT)?;
        let mut result = commerce::attach(db, id, result)?;
        result["arbitrator_workspace"] = arbitrator;
        result["buyer_workspace"] = json!(b);
        result["seller_workspace"] = json!(s);
        if remote {
            let map = result.as_object_mut().ok_or(BAD)?;
            map.remove("decision");
            map.remove("pricing");
        }
        Ok(result)
    }
}
