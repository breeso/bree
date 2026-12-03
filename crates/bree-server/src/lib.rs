//! The Bree HTTP API, version 1.
//!
//! | Method | Path | Answer |
//! | --- | --- | --- |
//! | GET | `/v1/health` | `{ "status": "ok", "bree": "<version>" }` |
//! | GET | `/v1/policies` | every loaded policy and its active revision |
//! | GET | `/v1/policies/{policy}` | one policy |
//! | POST | `/v1/policies/{policy}/evaluate` | a decision, or an error envelope |
//!
//! A decision answers 200 with the policy's output and the revision that
//! produced it. Anything else answers with
//! `{ "error": { "code", "message", "violations"? } }` and the status of its
//! [`bree::ErrorCode`]: 4xx when the caller sent something wrong, 5xx when the
//! policy failed.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bree::{Engine, ErrorCode, EvalError, Request};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EvaluateBody {
    input: serde_json::Value,
    #[serde(default)]
    revision: Option<String>,
    #[serde(default)]
    contract_version: Option<u32>,
}

/// Build the router for an engine.
pub fn router(engine: Arc<Engine>) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/policies", get(policies))
        .route("/v1/policies/{policy}", get(policy))
        .route("/v1/policies/{policy}/evaluate", post(evaluate))
        .fallback(not_found)
        .with_state(engine)
}

fn error_response(error: &EvalError) -> Response {
    let status = StatusCode::from_u16(error.code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(json!({ "error": error }))).into_response()
}

async fn health(State(engine): State<Arc<Engine>>) -> Response {
    let reload_error = engine.last_reload_error();
    Json(json!({
        "status": "ok",
        "bree": bree::VERSION,
        "last_reload_error": reload_error,
    }))
    .into_response()
}

async fn policies(State(engine): State<Arc<Engine>>) -> Response {
    Json(json!({ "policies": engine.policies() })).into_response()
}

async fn policy(State(engine): State<Arc<Engine>>, Path(name): Path<String>) -> Response {
    match engine.policy(&name) {
        Some(summary) => Json(summary).into_response(),
        None => error_response(&EvalError::new(ErrorCode::PolicyNotFound, format!("no policy named `{name}` is loaded"))),
    }
}

async fn evaluate(State(engine): State<Arc<Engine>>, Path(name): Path<String>, body: Bytes) -> Response {
    let body: EvaluateBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => {
            return error_response(&EvalError::new(
                ErrorCode::InvalidRequest,
                format!("the body must be JSON like {{\"input\": {{...}}}}: {e}"),
            ));
        }
    };
    let request = Request { policy: name, input: body.input, revision: body.revision, contract_version: body.contract_version };
    let result = tokio::task::spawn_blocking(move || engine.evaluate_request(&request)).await;
    match result {
        Ok(Ok(evaluation)) => Json(evaluation).into_response(),
        Ok(Err(error)) => error_response(&error),
        Err(e) => error_response(&EvalError::new(ErrorCode::PolicyError, format!("evaluation panicked: {e}"))),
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
pub async fn serve(engine: Arc<Engine>, addr: std::net::SocketAddr) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(engine))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}
