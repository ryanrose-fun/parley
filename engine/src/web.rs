use super::*;
use axum::{body::Body, http::Request, middleware::Next, response::Html};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/app.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [("content-type", "text/css")],
                    include_str!("../web/style.css"),
                )
            }),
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
}

// A local sandbox has one network peer. Bound failed credentials before allocating DB workers.
static FAILURES: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
fn limited(add: bool) -> bool {
    let mut guard = FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    let slot = guard.get_or_insert_with(|| (Instant::now(), 0));
    if slot.0.elapsed() >= Duration::from_secs(10) {
        *slot = (Instant::now(), 0);
    }
    if add {
        slot.1 = slot.1.saturating_add(1);
    }
    slot.1 >= 40
}
pub async fn guard(req: Request<Body>, next: Next) -> Response {
    let headers = req.headers();
    if let Some(host) = headers.get("host") {
        let Ok(host) = host.to_str() else {
            return DENIED.into_response();
        };
        let name = host.split(':').next().unwrap_or("");
        if !matches!(name, "127.0.0.1" | "localhost")
            || headers
                .get("origin")
                .is_some_and(|o| o.as_bytes() != format!("http://{host}").as_bytes())
        {
            return DENIED.into_response();
        }
    }
    if headers.contains_key("authorization") && limited(false) {
        return Error(S::TOO_MANY_REQUESTS, "auth_cooldown").into_response();
    }
    let mut response = next.run(req).await;
    if response.status() == S::UNAUTHORIZED {
        limited(true);
    }
    for (k, v) in [
        (
            "content-security-policy",
            "default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
    ] {
        response.headers_mut().insert(k, v.parse().unwrap());
    }
    response
}
