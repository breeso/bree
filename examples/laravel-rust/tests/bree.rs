//! The Bree service itself, as handlers get it.

use std::sync::{Arc, Mutex};

use app::rules::{self, shipment_eligibility};
use bree_laravel::{Bree, BreeConfig};
use laravel::testing::prelude::*;

fn parcel(weight_grams: i64) -> shipment_eligibility::Input {
    shipment_eligibility::Input {
        origin_postal_prefix: "M5V".into(),
        destination_postal_prefix: "H2X".into(),
        weight_grams,
        service: shipment_eligibility::Service::Standard,
        service_limits: vec![shipment_eligibility::ServiceLimit {
            service: shipment_eligibility::Service::Standard,
            max_weight_grams: 30000,
            origin_prefixes: vec!["M".into()],
            destination_prefixes: vec!["H".into()],
        }],
    }
}

#[laravel::test]
async fn async_decisions_match_the_plain_ones(_app: Application) {
    let bree = laravel::resolve::<Bree>().await.unwrap();

    let plain = shipment_eligibility::decide(&bree, &parcel(1200)).unwrap();
    let typed = bree
        .decide_async::<shipment_eligibility::Rule>(parcel(1200))
        .await
        .unwrap();
    assert_eq!(typed, plain);
    assert!(typed.output.eligible);
    assert_eq!(typed.fingerprint.len(), 16);

    let body = serde_json::to_value(parcel(30001)).unwrap();
    let value = bree
        .decide_value_async::<shipment_eligibility::Rule>(body.clone())
        .await
        .unwrap();
    assert_eq!(
        value.output.reason,
        shipment_eligibility::Reason::Overweight
    );
    let by_name = bree
        .evaluate_async("shipment_eligibility", body)
        .await
        .unwrap();
    assert_eq!(by_name.output["reason"], "overweight");
    assert_eq!(by_name.digest, value.digest);

    // Errors come back the same way.
    let error = bree
        .decide_async::<shipment_eligibility::Rule>(parcel(0))
        .await
        .unwrap_err();
    assert_eq!(error.code, bree::ErrorCode::InvalidInput);
    let error = bree
        .evaluate_async("nope", serde_json::json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.code, bree::ErrorCode::RuleNotFound);
}

#[laravel::test]
async fn the_builder_can_be_configured_with_a_decide_hook(_app: Application) {
    let seen: Arc<Mutex<Vec<(String, String, serde_json::Value)>>> = Arc::default();
    let log = seen.clone();
    let config = BreeConfig {
        rules: String::new(),
        reload_interval_ms: 0,
    };
    let bree = Bree::open_with(&rules::RULES, &config, |builder| {
        builder.on_decide(move |d| {
            log.lock().unwrap().push((
                d.rule.to_string(),
                d.fingerprint.to_string(),
                d.output.clone(),
            ));
        })
    })
    .unwrap();

    bree.decide_async::<shipment_eligibility::Rule>(parcel(1200))
        .await
        .unwrap();
    shipment_eligibility::decide(&bree, &parcel(30001)).unwrap();
    shipment_eligibility::decide(&bree, &parcel(0)).unwrap_err();

    let seen = seen.lock().unwrap();
    let fingerprint = <shipment_eligibility::Rule as bree::Rule>::FINGERPRINT;
    assert_eq!(
        *seen,
        [
            (
                "shipment_eligibility".to_string(),
                fingerprint.to_string(),
                serde_json::json!({ "eligible": true, "reason": "eligible" })
            ),
            (
                "shipment_eligibility".to_string(),
                fingerprint.to_string(),
                serde_json::json!({ "eligible": false, "reason": "overweight" })
            ),
        ]
    );
}

#[test]
fn the_manifest_lists_the_rules_compiled_in() {
    let manifest = rules::RULES.expected();
    assert_eq!(manifest.bree, bree::VERSION);
    assert_eq!(manifest.rules.len(), 1);
    assert_eq!(manifest.rules[0].name, "shipment_eligibility");
    assert_eq!(
        manifest.rules[0].fingerprint,
        <shipment_eligibility::Rule as bree::Rule>::FINGERPRINT
    );
}
