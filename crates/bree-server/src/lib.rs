//! The Bree HTTP API, version 1: evaluate rules from languages that cannot
//! embed the engine.
//!
//! | Method | Path | Answer |
//! | --- | --- | --- |
//! | GET | `/v1/health` | `{ "status": "ok", "bree": "<version>", "last_reload_error": ... }` |
//! | GET | `/v1/rules` | every loaded rule, with its digest and fingerprint |
//! | POST | `/v1/rules/{rule}` | the body is the input; the answer is a decision or an error |
//!
//! A rule in a folder keeps its slash: `POST /v1/rules/billing/refunds`.
//!
//! A decision answers 200 with `{ "rule", "digest", "fingerprint", "output" }`.
//! Anything else answers `{ "error": { "code", "message", "violations"? } }`
//! with the status of its [`bree::ErrorCode`]: 4xx when the caller sent
//! something wrong, 5xx when the rule failed.
//!
//! A caller with generated types can send `Bree-Fingerprint: <fingerprint>`;
//! the server answers 409 `types_mismatch` if the rule's types have changed.
//!
//! At most [`Options::max_concurrent`] evaluations run at once. A request
//! beyond that waits up to [`Options::max_wait`] for one to finish, then
//! gets 503 with the error code `busy`.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bree::{Engine, ErrorCode, EvalError};
use serde_json::json;
use tokio::sync::Semaphore;

/// The header a typed caller sends with the fingerprint it was built against.
pub const FINGERPRINT_HEADER: &str = "bree-fingerprint";

/// How the server shares the machine between requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Evaluations that may run at once. Each one keeps a thread busy and
    /// may use up to the engine's memory limit. At least 1.
    pub max_concurrent: usize,
    /// How long a request waits for a free slot before it gets 503.
    pub max_wait: Duration,
}

impl Default for Options {
    /// One evaluation per CPU, and half a second of waiting.
    fn default() -> Self {
        Options {
            max_concurrent: default_max_concurrent(),
            max_wait: Duration::from_millis(500),
        }
    }
}

/// The number of CPUs, which is how many evaluations can make progress at once.
pub fn default_max_concurrent() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

#[derive(Clone)]
struct AppState {
    engine: Engine,
    slots: Arc<Semaphore>,
    options: Options,
}

/// Build the router for an engine, with the default [`Options`].
pub fn router(engine: Engine) -> Router {
    router_with(engine, Options::default())
}

/// Build the router for an engine.
pub fn router_with(engine: Engine, options: Options) -> Router {
    let options = Options {
        max_concurrent: options.max_concurrent.max(1),
        ..options
    };
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/rules", get(rules))
        .route("/v1/rules/{*rule}", get(rule).post(evaluate))
        .fallback(not_found)
        .with_state(AppState {
            engine,
            slots: Arc::new(Semaphore::new(options.max_concurrent)),
            options,
        })
}

fn error_response(error: &EvalError) -> Response {
    let status =
        StatusCode::from_u16(error.code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(json!({ "error": error }))).into_response()
}

async fn health(State(state): State<AppState>) -> Response {
    Json(json!({
        "status": "ok",
        "bree": bree::VERSION,
        "last_reload_error": state.engine.last_reload_error(),
    }))
    .into_response()
}

async fn rules(State(state): State<AppState>) -> Response {
    Json(json!({ "rules": state.engine.rules() })).into_response()
}

async fn rule(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    match state.engine.rules().into_iter().find(|r| r.name == name) {
        Some(summary) => Json(summary).into_response(),
        None => error_response(&EvalError::new(
            ErrorCode::RuleNotFound,
            format!("no rule named {name}"),
        )),
    }
}

async fn evaluate(
    State(state): State<AppState>,
    Path(name): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let input: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return error_response(&EvalError::new(
                ErrorCode::InvalidRequest,
                format!("the body must be the rule's input as JSON: {e}"),
            ));
        }
    };
    let fingerprint = match headers.get(FINGERPRINT_HEADER).map(|v| v.to_str()) {
        None => None,
        Some(Ok(v)) => Some(v.to_string()),
        Some(Err(_)) => {
            return error_response(&EvalError::new(
                ErrorCode::InvalidRequest,
                "the Bree-Fingerprint header is not text",
            ));
        }
    };
    // Wait for a slot before taking a thread. The slot is held until the
    // evaluation ends, even if the client goes away first.
    let slot =
        match tokio::time::timeout(state.options.max_wait, state.slots.clone().acquire_owned())
            .await
        {
            Ok(Ok(slot)) => slot,
            _ => return busy(state.options),
        };
    let engine = state.engine;
    let result = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        engine.evaluate_expecting(&name, fingerprint.as_deref(), &input)
    })
    .await;
    match result {
        Ok(Ok(decision)) => Json(decision).into_response(),
        Ok(Err(error)) => error_response(&error),
        Err(e) => error_response(&EvalError::new(
            ErrorCode::RuleError,
            format!("evaluation panicked: {e}"),
        )),
    }
}

/// 503: every slot stayed busy for the whole wait.
fn busy(options: Options) -> Response {
    let message = format!(
        "the server is already running {} evaluation{} and none finished within {} ms; try again shortly",
        options.max_concurrent,
        if options.max_concurrent == 1 { "" } else { "s" },
        options.max_wait.as_millis()
    );
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::RETRY_AFTER, "1")],
        Json(json!({ "error": { "code": "busy", "message": message } })),
    )
        .into_response()
}

async fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": { "code": "not_found", "message": "no such endpoint; the API lives under /v1" } })),
    )
        .into_response()
}

/// Serve the API until the process receives Ctrl-C.
pub async fn serve(
    engine: Engine,
    addr: std::net::SocketAddr,
    options: Options,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router_with(engine, options))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}
