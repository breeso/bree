use laravel::testing::prelude::*;

fn parcel(weight_grams: i64) -> serde_json::Value {
    json!({
        "origin_postal_prefix": "M5V",
        "destination_postal_prefix": "H2X",
        "weight_grams": weight_grams,
        "service": "standard",
        "service_limits": [
            { "service": "standard", "max_weight_grams": 30000, "origin_prefixes": ["M", "K"], "destination_prefixes": ["H", "M", "K"] }
        ]
    })
}

#[laravel::test]
async fn a_parcel_under_the_limit_ships(app: Application) {
    app.post("/api/shipments/eligibility")
        .json(parcel(1200))
        .await
        .assert_ok()
        .assert_json_path("eligible", true)
        .assert_json_path("reason", "eligible");
}

#[laravel::test]
async fn a_parcel_over_the_limit_does_not(app: Application) {
    app.post("/api/shipments/eligibility")
        .json(parcel(30001))
        .await
        .assert_ok()
        .assert_json_path("eligible", false)
        .assert_json_path("reason", "overweight");
}

#[laravel::test]
async fn bad_input_is_a_422_listing_what_is_wrong(app: Application) {
    let mut body = parcel(1200);
    body["service"] = json!("teleport");
    body["weight"] = json!(5);
    app.post("/api/shipments/eligibility")
        .json(body)
        .await
        .assert_status(422)
        .assert_json_path("error.code", "invalid_input")
        .assert_json_path("error.violations.0.field", "service")
        .assert_json_path("error.violations.1.field", "weight");
}

#[laravel::test]
async fn a_rejected_value_names_the_field(app: Application) {
    app.post("/api/shipments/eligibility")
        .json(parcel(0))
        .await
        .assert_status(422)
        .assert_json_path("error.violations.0.field", "weight_grams")
        .assert_json_path("error.violations.0.message", "must be at least 1 gram");
}
