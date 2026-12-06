mod rules {
    bree::rules!("tests/rules");
}

use rules::billing::refunds;
use rules::free_shipping::{self, Country, Input};
use rules::routing;

#[test]
fn generated_types_call_the_rule() {
    let engine = bree::Engine::embedded(&rules::RULES).unwrap();
    let decision = free_shipping::decide(
        &engine,
        &Input {
            order_total_cents: 8_000,
            country: Country::Ca,
            coupon: None,
        },
    )
    .unwrap();
    assert!(decision.output.free);
    assert_eq!(decision.rule, "free_shipping");
    assert_eq!(
        decision.fingerprint,
        <free_shipping::Rule as bree::Rule>::FINGERPRINT
    );

    let input = refunds::Input {
        lines: vec![
            refunds::Line {
                sku: "A1".into(),
                cents: 1200,
            },
            refunds::Line {
                sku: "B2".into(),
                cents: 300,
            },
        ],
        reason: refunds::Reason::ChangedMind,
        totals: Default::default(),
    };
    let out = engine.decide::<refunds::Rule>(&input).unwrap().output;
    assert_eq!(out.refund_cents, 1500);
    assert_eq!(
        out.restock
            .iter()
            .map(|r| r.sku.as_str())
            .collect::<Vec<_>>(),
        ["A1", "B2"]
    );
    assert_eq!(Country::Us.as_str(), "US");
    assert_eq!(refunds::Reason::ChangedMind.to_string(), "changed_mind");
}

#[test]
fn the_bundle_lists_every_file_and_fingerprint() {
    let files: Vec<&str> = rules::RULES.sources.iter().map(|(p, _)| *p).collect();
    assert_eq!(
        files,
        [
            "billing/refunds.luau",
            "free_shipping.luau",
            "free_shipping.test.luau",
            "routing.luau"
        ]
    );
    let names: Vec<&str> = rules::RULES.rules.iter().map(|r| r.name).collect();
    assert_eq!(names, ["billing/refunds", "free_shipping", "routing"]);
    assert_eq!(
        <free_shipping::Rule as bree::Rule>::FINGERPRINT,
        rules::RULES.rules[1].fingerprint
    );
}

#[test]
fn the_bundle_writes_its_manifest() {
    let manifest = rules::RULES.expected();
    assert_eq!(manifest.bree, bree::VERSION);
    let pairs: Vec<(&str, &str)> = manifest
        .rules
        .iter()
        .map(|r| (r.name.as_str(), r.fingerprint.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [
            (
                "billing/refunds",
                <refunds::Rule as bree::Rule>::FINGERPRINT
            ),
            (
                "free_shipping",
                <free_shipping::Rule as bree::Rule>::FINGERPRINT
            ),
            ("routing", <routing::Rule as bree::Rule>::FINGERPRINT),
        ]
    );
    assert_eq!(
        bree::Manifest::from_json(&manifest.to_json()).unwrap(),
        manifest
    );

    // And the manifest accepts the rules it came from.
    let engine = bree::Engine::embedded(&rules::RULES).unwrap();
    let loaded = bree::check_dir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rules"),
        bree::Limits::default(),
    );
    let comparison = manifest.compare(&loaded.rules.unwrap(), "tests/rules");
    assert!(
        comparison.ok() && comparison.new.is_empty(),
        "{comparison:?}"
    );
    assert_eq!(engine.rules().len(), 3);
}

#[test]
fn a_field_named_rule_does_not_clash_with_the_rule_type() {
    let engine = bree::Engine::embedded(&rules::RULES).unwrap();
    let input = routing::Input {
        rule: routing::InputRule {
            name: "refunds".into(),
            priority: 9,
        },
    };
    let decision = engine.decide::<routing::Rule>(&input).unwrap();
    assert_eq!(decision.output.queue, "urgent");
    assert_eq!(routing::decide(&engine, &input).unwrap(), decision);
}
