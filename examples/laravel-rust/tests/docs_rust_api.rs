//! The example in docs/rust.md, compiled and run. Keep the two in step.

use std::path::Path;
use std::time::Duration;

use app::shipment_eligibility::{Contract, Input, Reason, Service, ServiceLimit};
use bree::{Engine, EngineOptions};

#[test]
fn the_documented_example_runs() -> Result<(), Box<dyn std::error::Error>> {
    let policies = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../policies");
    let engine = Engine::open_with(&policies, EngineOptions { reload_interval: Some(Duration::from_secs(1)) })?;

    let decision = engine.decide::<Contract>(&Input {
        origin_postal_prefix: "M5V".into(),
        destination_postal_prefix: "H2X".into(),
        weight_grams: 2_500,
        service: Service::Standard,
        service_limits: vec![ServiceLimit {
            service: Service::Standard,
            max_weight_grams: 30_000,
            origin_prefixes: vec!["M".into()],
            destination_prefixes: vec!["H".into()],
        }],
    })?;

    let shipped = match decision.output.reason {
        Reason::Eligible => true,
        Reason::Overweight | Reason::UnsupportedLane | Reason::ServiceUnavailable => false,
    };
    assert!(shipped);
    assert!(decision.revision_digest.starts_with("sha256:"));

    fn shared<T: Send + Sync>(_: &T) {}
    shared(&engine);
    Ok(())
}
