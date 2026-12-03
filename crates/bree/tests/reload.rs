//! A revision activated on disk takes effect without restarting the engine,
//! and dropping the engine stops its reload thread.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bree::{Engine, EngineOptions};
use serde_json::{Value, json};

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn policies() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../policies")
}

/// Express, 22 kg: r1 allows it, r2 caps express at 20 kg.
fn express_heavy() -> Value {
    json!({
        "origin_postal_prefix": "M5V",
        "destination_postal_prefix": "H2X",
        "weight_grams": 22000,
        "service": "express",
        "service_limits": [
            { "service": "express", "max_weight_grams": 30000, "origin_prefixes": ["M"], "destination_prefixes": ["H", "M"] }
        ]
    })
}

fn set_active(root: &Path, revision: &str) {
    let path = root.join("shipment_eligibility/policy.json");
    let mut policy: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    policy["active_revision"] = json!(revision);
    std::fs::write(&path, serde_json::to_string_pretty(&policy).unwrap()).unwrap();
}

#[test]
fn activation_is_picked_up_in_the_background() {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(&policies(), dir.path());
    set_active(dir.path(), "r1");

    let engine = Engine::open_with(dir.path(), EngineOptions { reload_interval: Some(Duration::from_millis(20)) }).unwrap();
    let before = engine.evaluate("shipment_eligibility", &express_heavy()).unwrap();
    assert_eq!(before.revision, "r1");
    assert_eq!(before.output, json!({ "eligible": true, "reason": "eligible" }));

    set_active(dir.path(), "r2");

    let deadline = Instant::now() + Duration::from_secs(5);
    let after = loop {
        let evaluation = engine.evaluate("shipment_eligibility", &express_heavy()).unwrap();
        if evaluation.revision == "r2" || Instant::now() > deadline {
            break evaluation;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(after.revision, "r2");
    assert_eq!(after.output, json!({ "eligible": false, "reason": "overweight" }));
}

#[test]
fn a_broken_change_keeps_the_last_good_policies() {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(&policies(), dir.path());
    set_active(dir.path(), "r1");

    let engine = Engine::open_with(dir.path(), EngineOptions { reload_interval: Some(Duration::from_millis(20)) }).unwrap();
    set_active(dir.path(), "r404");

    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.last_reload_error().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(engine.last_reload_error().is_some(), "the bad activation should be reported");
    let evaluation = engine.evaluate("shipment_eligibility", &express_heavy()).unwrap();
    assert_eq!(evaluation.revision, "r1");
}

#[test]
fn without_an_interval_nothing_changes_until_reload() {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(&policies(), dir.path());
    set_active(dir.path(), "r1");

    let engine = Engine::open(dir.path()).unwrap();
    set_active(dir.path(), "r2");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(engine.evaluate("shipment_eligibility", &express_heavy()).unwrap().revision, "r1");

    assert!(engine.reload().unwrap());
    assert_eq!(engine.evaluate("shipment_eligibility", &express_heavy()).unwrap().revision, "r2");
}
