use crate::Result;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::get,
};
use rusqlite::Connection;
use serde_json::{Value, json};

pub fn snapshot(db: &Connection) -> Result<Value> {
    let tx = db.unchecked_transaction()?;
    let mut providers = Vec::new();
    {
        let mut q=tx.prepare("SELECT h.rail,h.ok,h.ms,h.checked,h.failures,count(m.id),coalesce(avg(m.ms),0) FROM rail_health h LEFT JOIN bank_routes r ON r.rail=h.rail LEFT JOIN bank_jobs j ON j.deal=r.deal LEFT JOIN metrics m ON m.seq=j.seq GROUP BY h.rail ORDER BY h.rail")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            providers.push(json!({"name":r.get::<_,String>(0)?,"ok":r.get::<_,bool>(1)?,"latency":r.get::<_,i64>(2)?,"checked":r.get::<_,i64>(3)?,"failures":r.get::<_,i64>(4)?,"steps":r.get::<_,i64>(5)?,"mean":r.get::<_,f64>(6)?}));
        }
    }
    let counts=tx.query_row("SELECT count(*),count(*) FILTER(WHERE state='done'),count(*) FILTER(WHERE state IN ('review','failed','executed')) FROM settlement",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?)))?;
    let (funded,paid,fees,refund)=tx.query_row("SELECT coalesce(sum(pence) FILTER(WHERE action='funded'),0),coalesce(sum(pence) FILTER(WHERE action IN ('released','resolve_release')),0),coalesce(sum(pence) FILTER(WHERE action='platform_fee'),0),coalesce(sum(pence) FILTER(WHERE action IN ('refunded','expired','resolve_refund')),0) FROM journal JOIN log USING(seq) JOIN bank_jobs j USING(seq) WHERE j.state='delivered'",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?)))?;
    let mut stages = [0_i64; 5];
    let mut running = [0_i64; 3];
    let mut pending = [0_i64; 4];
    {
        let mut query=tx.prepare("SELECT s.stage,s.state,l.action,j.pence,b.state FROM settlement_stage s JOIN log l USING(seq) JOIN journal j USING(seq) LEFT JOIN bank_jobs b USING(seq)")?;
        let mut rows = query.query([])?;
        while let Some(r) = rows.next()? {
            let stage = r.get::<_, u8>(0)? as usize;
            stages[stage] += 1;
            if stage < 3 && r.get::<_, String>(1)? == "running" {
                running[stage] += 1
            }
            if r.get::<_, Option<String>>(4)?.as_deref() == Some("pending") {
                let i = match r.get::<_, String>(2)?.as_str() {
                    "funded" => 0,
                    "released" | "resolve_release" => 1,
                    "platform_fee" => 2,
                    _ => 3,
                };
                pending[i] += r.get::<_, i64>(3)?;
            }
        }
    }
    let (samples,first,last):(i64,i64,i64)=tx.query_row("SELECT count(*),coalesce(min(at),0),coalesce(max(at),0) FROM metrics WHERE result='done' AND at>=unixepoch()-60 AND id>coalesce((SELECT baseline FROM wave),0)",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let now: i64 = tx.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    let remaining = counts.0 - counts.1;
    let throughput = if samples >= 3 && last > first && now - last < 20 {
        Some((samples - 1) as f64 / (now - first).max(1) as f64)
    } else {
        None
    };
    let eta = if counts.2 > 0 {
        None
    } else if remaining == 0 && counts.0 > 0 {
        Some(0)
    } else {
        throughput.map(|speed| (remaining as f64 / speed).ceil() as i64)
    };
    let mut recent = vec![];
    {
        let mut q=tx.prepare("SELECT seq,CASE WHEN stage<3 THEN CASE stage WHEN 0 THEN 'creation' WHEN 1 THEN 'submission' ELSE 'confirmation' END || CASE WHEN state='running' THEN ' · active' ELSE ' · waiting' END ELSE state END,action,pence,updated FROM settlement_stage JOIN log USING(seq) JOIN journal USING(seq) ORDER BY updated DESC,seq DESC LIMIT 12")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            recent.push(json!([
                r.get::<_, i64>(0)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(4)?
            ]));
        }
    }
    let (width, rate) = tx.query_row(
        "SELECT coalesce(max(width),0),coalesce(max(rate),0) FROM scheduler",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )?;
    Ok(
        json!({"stages":stages,"active":running,"pending":{"funding":pending[0],"payouts":pending[1],"fees":pending[2],"refunds":pending[3]},"eta_seconds":eta,"transfers_per_second":throughput,"providers":providers,"recent":recent,"total":counts.0,"done":counts.1,"review":counts.2,"width":width,"rate":rate,"funded":funded,"paid":paid,"fees":fees,"refund":refund,"held":funded-paid-fees-refund}),
    )
}
pub fn serve(app: Router, port: u16, path: &str) -> Result<()> {
    tokio::runtime::Runtime::new()?.block_on(async {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        println!("Sandbox only http://{}{path}", listener.local_addr()?);
        axum::serve(listener, app).await?;
        Ok(())
    })
}
async fn data(
    State((file, token)): State<(String, String)>,
    h: HeaderMap,
) -> std::result::Result<Json<Value>, StatusCode> {
    if h.get("authorization").and_then(|v| v.to_str().ok()) != Some(token.as_str()) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    tokio::task::spawn_blocking(move || {
        crate::open(&file)
            .and_then(|db| snapshot(&db))
            .map(Json)
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}
pub fn listen(file: String, port: u16) -> Result<()> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "session unavailable")?;
    let id = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let app = Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/operations.html")) }),
        )
        .route("/snapshot", get(data))
        .with_state((file, format!("Bearer {id}")));
    serve(app, port, &format!("/#{id}"))
}
