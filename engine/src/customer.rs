use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    name: String,
    kind: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Membership {
    access: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    note: String,
    reference: String,
}
#[derive(Deserialize)]
pub struct Receipt {
    seq: i64,
}

pub fn rename(db: &dyn Store, u: &User, p: Profile) -> Result<Value> {
    ensure(u.role == "owner", DENIED)?;
    let name = p.name.trim();
    ensure(
        !name.is_empty() && name.len() <= 100 && !name.chars().any(char::is_control),
        BAD,
    )?;
    ensure(
        db.run(
            "UPDATE customers SET name=? WHERE id=? AND kind=?",
            params![name, u.id, p.kind],
        )? == 1,
        MISSING,
    )?;
    audit(db, &u.id, &u.id, "profile_updated", json!({"name":name}))?;
    Ok(json!({"name":name}))
}
pub fn register(db: &dyn Store, id: &str, p: Profile) -> Result<Value> {
    let name = p.name.trim();
    ensure(
        !matches!(id, "operator" | "platform" | "system" | "me")
            && matches!(p.kind.as_str(), "personal" | "business")
            && !name.is_empty()
            && name.len() <= 100
            && !name.chars().any(char::is_control),
        BAD,
    )?;
    let token = issue(db, id, id, "owner", None, 10000)?;
    db.run(
        "INSERT INTO customers VALUES(?,?,?)",
        params![id, name, p.kind],
    )?;
    audit(db, id, id, "registered", json!({"kind":p.kind}))?;
    Ok(json!({"id":id,"token":token,"initial_pence":10000,"sandbox":true}))
}

// A team grant can never be used to administer keys, add members or impersonate agents.
pub fn scope(db: &dyn Store, user: &mut User, org: Option<&str>, op: &Op) -> Result<String> {
    let Some(org) = org.filter(|s| *s != user.id) else {
        return Ok(user.role.clone());
    };
    ensure(user.role == "owner" && valid(org), DENIED)?;
    let access = db
        .rows(
            "SELECT access FROM teammates WHERE org=? AND member=?",
            params![org, user.id],
        )?
        .pop()
        .ok_or(DENIED)?
        .col::<String>(0)?;
    let write = matches!(
        op,
        Op::Create(_) | Op::Act(_) | Op::Attach(_) | Op::Vote(_) | Op::Verify(_)
    );
    ensure(
        matches!(
            op,
            Op::Timeline
                | Op::Dashboard
                | Op::Report(_)
                | Op::Read
                | Op::Ledger(_)
                | Op::Inbox
                | Op::Seen(_)
                | Op::Evidence
                | Op::Identity
        ) || (write && access == "trader")
            || (matches!(op, Op::Approvals(_)) && access == "viewer"),
        DENIED,
    )?;
    user.id = org.into();
    user.owner = org.into();
    Ok(access)
}

pub fn profile(db: &dyn Store, u: &User, actor: &str, role: &str) -> Result<Value> {
    let mut result = dashboard(db, u)?;
    let mut spaces = vec![];
    for r in db.rows("SELECT c.id,c.name,c.kind,coalesce(t.access,'owner') FROM customers c LEFT JOIN teammates t ON c.id=t.org AND t.member=? WHERE c.id=? OR t.member=? ORDER BY c.id",params![actor,actor,actor])?{
 spaces.push(json!({"id":r.col::<String>(0)?,"name":r.col::<String>(1)?,"kind":r.col::<String>(2)?,"access":r.col::<String>(3)?}));
 }
    let mut team = vec![];
    if u.role == "owner" && actor == u.id {
        for r in db.rows(
            "SELECT member,access FROM teammates WHERE org=? ORDER BY member",
            params![u.id],
        )? {
            team.push(json!({"id":r.col::<String>(0)?,"access":r.col::<String>(1)?}));
        }
    } else if actor != u.id {
        result["agents"] = json!([]);
        result["alerts"] = json!([]);
    }
    result["team"] = json!(team);
    result["spaces"] = json!(spaces);
    result["actor"] = json!(actor);
    result["access"] = json!(role);
    Ok(result)
}

pub fn member(db: &dyn Store, u: &User, id: &str, m: Membership) -> Result<Value> {
    ensure(u.role == "owner" && u.id != id, DENIED)?;
    ensure(
        !db.rows(
            "SELECT id FROM customers WHERE id=? AND kind='business'",
            params![u.id],
        )?
        .is_empty(),
        DENIED,
    )?;
    if m.access == "remove" {
        ensure(
            db.run(
                "DELETE FROM teammates WHERE org=? AND member=?",
                params![u.id, id],
            )? == 1,
            MISSING,
        )?;
    } else {
        ensure(matches!(m.access.as_str(), "trader" | "viewer"), BAD)?;
        ensure(
            !db.rows("SELECT id FROM customers WHERE id=?", params![id])?
                .is_empty(),
            MISSING,
        )?;
        db.run("INSERT INTO teammates VALUES(?,?,?) ON CONFLICT(org,member) DO UPDATE SET access=excluded.access",params![u.id,id,m.access])?;
    }
    audit(
        db,
        &u.id,
        &u.id,
        "membership",
        json!({"member":id,"access":m.access}),
    )?;
    Ok(json!({"member":id,"access":m.access}))
}

pub fn evidence(
    db: &dyn Store,
    u: &User,
    actor: &str,
    id: &str,
    attachment: Option<Attachment>,
) -> Result<Value> {
    let record = agreement(db, u, id, Op::Read)?;
    if let Some(a) = attachment {
        ensure(
            u.role == "owner"
                && matches!(
                    record["history"]
                        .as_array()
                        .and_then(|h| h.last())
                        .and_then(Value::as_str),
                    Some("submitted" | "disputed")
                ),
            DENIED,
        )?;
        ensure(
            !a.note.trim().is_empty()
                && a.note.len() <= 4096
                && !a.reference.trim().is_empty()
                && a.reference.len() <= 256,
            BAD,
        )?;
        let item = json!({"party":u.owner,"note":a.note,"reference":a.reference});
        if db.rows("SELECT seq FROM log WHERE target=? AND actor=? AND action='evidence' AND details=?",params![id,actor,item.to_string()])?.is_empty(){
 audit(db,actor,id,"evidence",item)?;
 }
    }
    let mut items = vec![];
    for r in db.rows(
        "SELECT seq,actor,at,details FROM log WHERE target=? AND action='evidence' ORDER BY seq",
        params![id],
    )? {
        items.push(json!({"seq":r.col::<i64>(0)?,"actor":r.col::<String>(1)?,"at":r.col::<i64>(2)?,"item":serde_json::from_str::<Value>(&r.col::<String>(3)?)?}));
    }
    Ok(json!(items))
}

pub fn inbox(db: &dyn Store, u: &User, actor: &str, receipt: Option<Receipt>) -> Result<Value> {
    ensure(u.role == "owner", DENIED)?;
    let mut seen = db
        .one(
            "SELECT coalesce(max(through_seq),0) FROM inbox_reads WHERE org=? AND member=?",
            params![u.id, actor],
        )?
        .col::<i64>(0)?;
    let mut events = vec![];
    // Restrict agreement events by party and administrative events by principal.
    for r in db.rows("SELECT l.seq,l.at,l.actor,l.target,l.action,l.details FROM log l
 LEFT JOIN party_records a ON a.id=l.target LEFT JOIN principals p ON p.id=l.target
 WHERE ((a.buyer=? OR a.seller=?) AND l.action IN ('proposed','accepted','funded','submitted','released','refunded','disputed','resolve_release','resolve_refund','evidence','owner_vote','escalated','cancelled','expired','verification','team_action'))
 OR (p.owner=? AND l.action IN ('subscription','sandbox_invoice','membership','profile_updated','registered','created','rotated','revoked','renewed','policy')) ORDER BY l.seq DESC",params![u.id,u.id,u.id])?{
 let action=r.col::<String>(4)?;
 let extra=if matches!(action.as_str(),"membership"|"team_action"){serde_json::from_str::<Value>(&r.col::<String>(5)?)?}else{Value::Null};
 events.push(json!({"seq":r.col::<i64>(0)?,"at":r.col::<i64>(1)?,"actor":r.col::<String>(2)?,"target":r.col::<String>(3)?,"action":action,"extra":extra}));
 }
    if let Some(r) = receipt {
        ensure(events.iter().any(|e| e["seq"] == r.seq), BAD)?;
        seen = seen.max(r.seq);
        db.run("INSERT INTO inbox_reads VALUES(?,?,?) ON CONFLICT(org,member) DO UPDATE SET through_seq=excluded.through_seq",params![u.id,actor,seen])?;
    }
    let unread = events
        .iter()
        .take_while(|e| e["seq"].as_i64().unwrap_or_default() > seen)
        .count();
    Ok(json!({"events":events,"unread":unread,"seen":seen}))
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    q: String,
    state: String,
    side: String,
    from: Option<i64>,
    until: Option<i64>,
}
pub fn report(db: &dyn Store, u: &User, f: Filter) -> Result<Value> {
    ensure(
        f.q.len() <= 256
            && matches!(f.side.as_str(), "" | "buyer" | "seller")
            && f.from.unwrap_or(0) < f.until.unwrap_or(i64::MAX),
        BAD,
    )?;
    let query = f.q.trim().to_lowercase();
    let dash = dashboard(db, u)?;
    let mut rows = Vec::new();
    let (mut gross, mut released, mut fees, mut refunds, mut held) =
        (0_i128, 0_i128, 0_i128, 0_i128, 0_i128);
    for item in dash["agreements"].as_array().ok_or(BAD)? {
        let at = item["at"].as_i64().ok_or(BAD)?;
        if (!f.state.is_empty() && item["state"] != f.state)
            || (!f.side.is_empty() && item[&f.side] != u.id)
            || at < f.from.unwrap_or(0)
            || at >= f.until.unwrap_or(i64::MAX)
        {
            continue;
        }
        if ![
            "id",
            "buyer",
            "seller",
            "buyer_agent",
            "seller_agent",
            "condition",
            "state",
        ]
        .iter()
        .any(|k| {
            item[*k]
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains(&query))
        }) {
            continue;
        }
        let amount = i128::from(item["amount"].as_i64().ok_or(BAD)?);
        gross += amount;
        match item["state"].as_str() {
            Some("released") => {
                released += amount;
                fees += i128::from(item["fee"].as_i64().ok_or(BAD)?)
            }
            Some("refunded") => refunds += amount,
            Some("expired") => {
                if !db
                    .rows(
                        "SELECT seq FROM log WHERE target=? AND action='funded'",
                        params![item["id"].as_str().ok_or(BAD)?],
                    )?
                    .is_empty()
                {
                    refunds += amount
                }
            }
            Some("funded" | "disputed" | "submitted") => held += amount,
            _ => (),
        }
        rows.push(item);
    }
    rows.sort_by_key(|x| std::cmp::Reverse(x["at"].as_i64()));
    let summary = [gross, held, released, fees, refunds].map(|x| i64::try_from(x).map_err(|_| BAD));
    let [gross, held, released, fees, refunds] = summary;
    Ok(
        json!({"currency":"GBP","rows":rows,"gross":gross?,"held":held?,"released":released?,"fees":fees?,"refunds":refunds?}),
    )
}
