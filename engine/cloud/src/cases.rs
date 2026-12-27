//! Case records live with the buyer journal. Private seller approvals stay at home.
use super::*;

fn last(db: &dyn Store, id: &str, action: &str) -> Result<Option<(i64, i64, Value)>> {
    db.rows(
        "SELECT seq,at,details FROM log WHERE target=? AND action=? ORDER BY seq DESC LIMIT 1",
        params![id, action],
    )?
    .pop()
    .map(|row| {
        Ok((
            row.col(0)?,
            row.col(1)?,
            serde_json::from_str(&row.col::<String>(2)?)?,
        ))
    })
    .transpose()
}
pub fn appointment(db: &dyn Store, id: &str) -> Result<Value> {
    Ok(last(db, id, "network_arbitrator")?.map_or(Value::Null, |(_, _, v)| v))
}
fn nominations(db: &dyn Store, id: &str) -> Result<Value> {
    let choice = |side: &str| -> Result<Value> {
        Ok(last(db, id, side)?.map_or(Value::Null, |(_, _, v)| v))
    };
    Ok(json!({"buyer":choice("nominate_buyer")?,"seller":choice("nominate_seller")?}))
}
pub fn nominate(
    db: &dyn Store,
    id: &str,
    record: &Value,
    user: &User,
    remote: bool,
    candidate: &Value,
) -> Result<Value> {
    let current = summary(db, id, record)?;
    ensure(current["status"] != "settled", CONFLICT)?;
    if !current["arbitrator_workspace"].is_null() {
        ensure(&current["arbitrator_workspace"] == candidate, CONFLICT)?;
        return Ok(current);
    }
    let (side, other) = if remote {
        ("seller", "buyer")
    } else {
        ("buyer", "seller")
    };
    if &current["nominations"][side] != candidate {
        audit(
            db,
            &user.id,
            id,
            &format!("nominate_{side}"),
            candidate.clone(),
        )?;
    }
    if &current["nominations"][other] == candidate {
        audit(
            db,
            "system:agreement",
            id,
            "network_arbitrator",
            candidate.clone(),
        )?;
    }
    summary(db, id, record)
}
pub fn position(body: &Value) -> Result<Value> {
    let reason = body["reason"].as_str().ok_or(BAD)?;
    ensure(
        matches!(body["outcome"].as_str(), Some("release" | "refund"))
            && !reason.trim().is_empty()
            && reason.len() <= 512
            && !reason.chars().any(char::is_control),
        BAD,
    )?;
    Ok(json!({"outcome":body["outcome"],"reason":reason}))
}
pub fn summary(db: &dyn Store, id: &str, rec: &Value) -> Result<Value> {
    let events = rec["events"].as_array().ok_or(MISSING)?;
    let disputed = events
        .iter()
        .find(|e| e["action"] == "disputed")
        .ok_or(CONFLICT)?;
    let due = disputed["at"].as_i64().ok_or(CONFLICT)? + 86400;
    let votes = &rec["votes"];
    let split = votes.as_object().is_some_and(|v| v.len() == 2);
    let pending = events.last().is_some_and(|v| v["action"] == "disputed");
    let referee = appointment(db, id)?;
    let award = last(db, id, "network_award")?.map(|(_, _, v)| v);
    Ok(
        json!({"order":id,"currency":"GBP","sandbox":true,"terms":rec["terms"],
 "events":events,"votes":votes,"verification_failures":rec["decision"]["failures"],
 "arbitrator_workspace":referee,"nominations":nominations(db,id)?,"award":award,"due_at":due,
 "status":if !pending{"settled"}else if split||now(db)?>=due{if referee.is_null(){"no_arbitrator"}else{"escalated"}}else{"awaiting_votes"}}),
    )
}
pub fn arbitrate(db: &dyn Store, x: &Value) -> Result<Value> {
    let id = x["order"].as_str().ok_or(BAD)?;
    ensure(
        !x["judge"].is_null() && appointment(db, id)? == x["judge"],
        DENIED,
    )?;
    let load = || -> Result<Value> {
        let row = db.one(
            "SELECT record FROM agreements WHERE id=? AND json_extract(record,'$.seller_owner')=?",
            params![id, format!("peer-{}", x["to"].as_str().ok_or(BAD)?)],
        )?;
        summary(db, id, &serde_json::from_str(&row.col::<String>(0)?)?)
    };
    let case = load()?;
    if x["operation"] == "case" {
        return Ok(case);
    }
    ensure(x["operation"] == "award", DENIED)?;
    let ruling = position(&x["body"])?;
    if !case["award"].is_null() {
        ensure(case["award"] == ruling, CONFLICT)?;
        return Ok(case);
    }
    ensure(
        case["status"] == "escalated",
        Error(S::CONFLICT, "not_escalated"),
    )?;
    let mut judge = controls::principal(&format!("arbiter-{}", x["judge"].as_str().ok_or(BAD)?));
    judge.role = "operator".into();
    let action = if ruling["outcome"] == "release" {
        "resolve_release"
    } else {
        "resolve_refund"
    };
    agreement(
        db,
        &judge,
        id,
        Op::Act(serde_json::from_value(
            json!({"action":action,"note":ruling["reason"]}),
        )?),
    )?;
    audit(db, &judge.id, id, "network_award", ruling)?;
    ensure(reconcile(db)?["balanced"] == true, CONFLICT)?;
    load()
}

pub fn review(db: &dyn Store, x: &Value, user: &User, record: Value) -> Result<Value> {
    let op = x["operation"].as_str().ok_or(BAD)?;
    let buyer = x["from"].as_str().ok_or(BAD)?;
    let id = x["order"].as_str().ok_or(BAD)?;
    let inbox = matches!(op, "reviews" | "sign");
    let target = format!("review:{buyer}:{id}");
    let prior = last(db, &target, "network_review")?;
    let action = if inbox {
        prior.as_ref().ok_or(MISSING)?.2["action"]
            .as_str()
            .ok_or(BAD)?
    } else if matches!(op, "vote" | "nominate") {
        "resolution"
    } else {
        x["body"]["action"].as_str().ok_or(BAD)?
    };
    let intent = if inbox {
        prior.as_ref().ok_or(MISSING)?.2["intent"].clone()
    } else if op == "nominate" {
        json!({"arbitrator_workspace":x["body"]["arbitrator_workspace"]})
    } else if op == "vote" {
        position(&x["body"])?
    } else {
        json!({"note":x["body"]["note"]})
    };
    let d = rules::partner_check(db, record.clone(), action)?;
    let basic = json!({"decision":d["decision"],"reason":d["reason"],"deal":id,"action":action});
    if d["decision"] != "approval" {
        ensure(!inbox, CONFLICT)?;
        return Ok(basic);
    }
    let now = now(db)?;
    let ttl = d["ttl"].as_i64().ok_or(CONFLICT)?;
    let required = d["required"].as_array().ok_or(CONFLICT)?;
    let mut versions = vec![];
    for actor in required {
        let row = db.one(
            "SELECT issued,expires FROM cloud_keys WHERE id=?",
            params![actor],
        )?;
        ensure(
            row.col::<i64>(1)? > now,
            Error(S::FORBIDDEN, "reviewer_unavailable"),
        )?;
        versions.push(row.col::<i64>(0)?);
    }
    // Do not store verifier facts or a foreign credential in the review log.
    let stamp = digest(
        &json!([
            d,
            versions,
            record["terms"],
            record["events"],
            record["decision"]
        ])
        .to_string(),
    );
    let description = json!({"stamp":stamp,"action":action,"intent":intent,"required":required});
    let current = prior
        .as_ref()
        .filter(|(_, at, v)| *v == description && *at <= now && now < *at + ttl);
    if current.is_none() {
        ensure(!inbox, Error(S::CONFLICT, "stale_review"))?;
        if op != "check" {
            audit(db, &user.id, &target, "network_review", description)?;
        }
        return Ok(json!({"decision":"approval","reason":"owner_required"}));
    }
    let (seq, at, _) = current.ok_or(CONFLICT)?;
    if inbox {
        ensure(required.iter().any(|v| v == &user.id), DENIED)?;
    }
    let mut votes = json!({});
    for row in db.rows("SELECT actor,details FROM log WHERE target=? AND action='network_sign' AND seq>? ORDER BY seq",params![target,seq])?{
 let vote:Value=serde_json::from_str(&row.col::<String>(1)?)?;
 votes[row.col::<String>(0)?]=vote["choice"].clone();
 }
    let status = |votes: &Value| {
        if votes
            .as_object()
            .unwrap()
            .values()
            .any(|v| v == "decline" || v == "withdraw")
        {
            "declined"
        } else if required
            .iter()
            .all(|v| votes[v.as_str().unwrap()] == "approve")
        {
            "approved"
        } else {
            "pending"
        }
    };
    if op == "sign" {
        let choice = x["body"]["choice"].as_str().ok_or(BAD)?;
        ensure(
            x["body"]["seq"] == *seq && matches!(choice, "approve" | "decline" | "withdraw"),
            CONFLICT,
        )?;
        let old = &votes[&user.id];
        if old != choice {
            ensure(
                if choice == "withdraw" {
                    old == "approve"
                } else {
                    old.is_null() && status(&votes) == "pending"
                },
                CONFLICT,
            )?;
            audit(
                db,
                &user.id,
                &target,
                "network_sign",
                json!({"seq":seq,"choice":choice}),
            )?;
            votes[&user.id] = json!(choice);
        }
    }
    let state = status(&votes);
    if inbox {
        return Ok(
            json!({"seq":seq,"expires":at+ttl,"buyer_workspace":buyer,"order":id,
 "action":action,"intent":intent,"terms":x["record"]["terms"],"events":record["events"],
 "required":required,"votes":votes,"status":state}),
        );
    }
    Ok(match state {
        "approved" => json!({"decision":"allow","reason":"owner_approved"}),
        "declined" => json!({"decision":"deny","reason":"declined"}),
        _ => json!({"decision":"approval","reason":"owner_required"}),
    })
}
