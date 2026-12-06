use std::path::Path;
use std::time::{Duration, Instant};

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
        body["fingerprint"],
        engine().rules()[0].fingerprint.as_str()
    );
    assert_eq!(
        body["output"],
        json!({ "eligible": false, "reason": "overweight" })
    );
    let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["rule", "digest", "fingerprint", "output"]);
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

/// A rule that spins until its time limit unless `n` is 0.
fn slow_engine(timeout: Duration) -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("spin.luau"),
        "--!strict\nexport type Input = { n: int }\nexport type Output = { n: int }\n\nreturn function(input: Input): Output\n\tif input.n > 0 then\n\t\twhile true do end\n\tend\n\treturn { n = input.n }\nend\n",
    )
    .unwrap();
    let engine = Engine::builder()
        .dir(dir.path())
        .limits(bree::Limits {
            max_steps: u64::MAX,
            timeout,
            ..bree::Limits::default()
        })
        .build()
        .unwrap();
    (dir, engine)
}

async fn post(router: &axum::Router, body: &str) -> (StatusCode, Option<String>, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/rules/spin")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let retry = response
        .headers()
        .get("retry-after")
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        retry,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_past_the_concurrency_cap_wait_then_get_503() {
    let (_dir, engine) = slow_engine(Duration::from_millis(600));
    let router = bree_server::router_with(
        engine,
        bree_server::Options {
            max_concurrent: 1,
            max_wait: Duration::from_millis(50),
        },
    );

    // One slow evaluation takes the only slot.
    let slow = tokio::spawn({
        let router = router.clone();
        async move { post(&router, r#"{"n": 1}"#).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    // The next request waits 50 ms, then is turned away.
    let started = Instant::now();
    let (status, retry, body) = post(&router, r#"{"n": 0}"#).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(started.elapsed() >= Duration::from_millis(50));
    assert_eq!(retry.as_deref(), Some("1"));
    assert_eq!(body["error"]["code"], "busy");
    assert_eq!(
        body["error"]["message"],
        "the server is already running 1 evaluation and none finished within 50 ms; try again shortly"
    );

    // Health checks do not wait for a slot.
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // The slow one ends at its time limit and frees the slot.
    let (status, _, body) = slow.await.unwrap();
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["error"]["code"], "execution_limit_exceeded");
    let (status, _, body) = post(&router, r#"{"n": 0}"#).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_that_waits_briefly_gets_the_next_free_slot() {
    let (_dir, engine) = slow_engine(Duration::from_millis(200));
    let router = bree_server::router_with(
        engine,
        bree_server::Options {
            max_concurrent: 1,
            max_wait: Duration::from_secs(5),
        },
    );
    let slow = tokio::spawn({
        let router = router.clone();
        async move { post(&router, r#"{"n": 1}"#).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, _, body) = post(&router, r#"{"n": 0}"#).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["output"], json!({ "n": 0 }));
    slow.await.unwrap();

    assert_eq!(
        bree_server::Options::default().max_wait,
        Duration::from_millis(500)
    );
    assert!(bree_server::Options::default().max_concurrent >= 1);
}
