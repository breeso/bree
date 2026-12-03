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
//! A decision answers 200 with `{ "rule", "digest", "output" }`. Anything else
//! answers `{ "error": { "code", "message", "violations"? } }` with the
//! status of its [`bree::ErrorCode`]: 4xx when the caller sent something
//! wrong, 5xx when the rule failed.
//!
//! A caller with generated types can send `Bree-Fingerprint: <fingerprint>`;
//! the server answers 409 `types_mismatch` if the rule's types have changed.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bree::{Engine, ErrorCode, EvalError};
use serde_json::json;

/// The header a typed caller sends with the fingerprint it was built against.
pub const FINGERPRINT_HEADER: &str = "bree-fingerprint";

/// Build the router for an engine.
pub fn router(engine: Engine) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/rules", get(rules))
        .route("/v1/rules/{*rule}", get(rule).post(evaluate))
        .fallback(not_found)
        .with_state(engine)
}

fn error_response(error: &EvalError) -> Response {
    let status =
        StatusCode::from_u16(error.code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(json!({ "error": error }))).into_response()
}

async fn health(State(engine): State<Engine>) -> Response {
    Json(json!({
        "status": "ok",
        "bree": bree::VERSION,
        "last_reload_error": engine.last_reload_error(),
    }))
    .into_response()
}

async fn rules(State(engine): State<Engine>) -> Response {
    Json(json!({ "rules": engine.rules() })).into_response()
}

async fn rule(State(engine): State<Engine>, Path(name): Path<String>) -> Response {
    match engine.rules().into_iter().find(|r| r.name == name) {
        Some(summary) => Json(summary).into_response(),
        None => error_response(&EvalError::new(
            ErrorCode::RuleNotFound,
            format!("no rule named {name}"),
        )),
    }
}

async fn evaluate(
    State(engine): State<Engine>,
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
    let result = tokio::task::spawn_blocking(move || {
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

async fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": { "code": "not_found", "message": "no such endpoint; the API lives under /v1" } })),
    )
        .into_response()
}

/// Serve the API until the process receives Ctrl-C.
pub async fn serve(engine: Engine, addr: std::net::SocketAddr) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(engine))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}
