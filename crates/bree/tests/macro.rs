mod rules {
    bree::rules!("tests/rules");
}

use rules::billing::refunds;
use rules::free_shipping::{self, Country, Input};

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
            "free_shipping.test.luau"
        ]
    );
    let names: Vec<&str> = rules::RULES.rules.iter().map(|r| r.name).collect();
    assert_eq!(names, ["billing/refunds", "free_shipping"]);
    assert_eq!(
        <free_shipping::Rule as bree::Rule>::FINGERPRINT,
        rules::RULES.rules[1].fingerprint
    );
}
