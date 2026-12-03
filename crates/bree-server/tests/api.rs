use std::path::Path;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use bree::Engine;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

fn engine() -> Engine {
    let rules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/laravel-rust/rules");
    Engine::open(rules).expect("the example rules load")
}

async fn call(
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = bree_server::router(engine())
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn parcel(weight_grams: i64) -> String {
    json!({
        "origin_postal_prefix": "M5V",
        "destination_postal_prefix": "H2X",
        "weight_grams": weight_grams,
        "service": "standard",
        "service_limits": [
            { "service": "standard", "max_weight_grams": 30000, "origin_prefixes": ["M"], "destination_prefixes": ["H"] }
        ]
    })
    .to_string()
}

#[tokio::test]
async fn health_and_rules() {
    let (status, body) = call("GET", "/v1/health", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["bree"], bree::VERSION);

    let (status, body) = call("GET", "/v1/rules", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rules"][0]["name"], "shipment_eligibility");
    assert!(
        body["rules"][0]["digest"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );

    let (status, body) = call("GET", "/v1/rules/shipment_eligibility", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["name"], "shipment_eligibility");
}

#[tokio::test]
async fn evaluates_a_rule() {
    let (status, body) = call(
        "POST",
        "/v1/rules/shipment_eligibility",
        &[],
        &parcel(30001),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rule"], "shipment_eligibility");
    assert_eq!(
        body["output"],
        json!({ "eligible": false, "reason": "overweight" })
    );
}

#[tokio::test]
async fn errors_carry_their_code_and_status() {
    let (status, body) = call("POST", "/v1/rules/shipment_eligibility", &[], &parcel(0)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "invalid_input");
    assert_eq!(
        body["error"]["violations"][0],
        json!({ "field": "weight_grams", "message": "must be at least 1 gram" })
    );

    let (status, body) = call("POST", "/v1/rules/shipment_eligibility", &[], "{not json").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_request");

    let (status, body) = call("POST", "/v1/rules/nope", &[], "{}").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "rule_not_found");

    let (status, body) = call("GET", "/v1/policies", &[], "").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "not_found");
}

#[tokio::test]
async fn a_stale_fingerprint_is_refused() {
    let fingerprint = engine().rules()[0].fingerprint.clone();
    let (status, _) = call(
        "POST",
        "/v1/rules/shipment_eligibility",
        &[("Bree-Fingerprint", &fingerprint)],
        &parcel(1200),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        "POST",
        "/v1/rules/shipment_eligibility",
        &[("Bree-Fingerprint", "0000000000000000")],
        &parcel(1200),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "types_mismatch");
}
