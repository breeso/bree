//! Measures how long one evaluation takes, end to end, through the same
//! `Engine` every integration uses.
//!
//!     cargo run --release -p bree --example latency -- examples/laravel-rust/rules

use std::time::{Duration, Instant};

use bree::Engine;
use serde_json::json;

fn main() {
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "examples/laravel-rust/rules".into());
    let input = json!({
        "origin_postal_prefix": "M5V",
        "destination_postal_prefix": "H2X",
        "weight_grams": 2500,
        "service": "standard",
        "service_limits": [
            { "service": "standard", "max_weight_grams": 30000, "origin_prefixes": ["M", "K"], "destination_prefixes": ["H", "M", "K"] },
            { "service": "express", "max_weight_grams": 30000, "origin_prefixes": ["M"], "destination_prefixes": ["H", "M"] }
        ]
    });

    let start = Instant::now();
    let engine = Engine::open(&root).expect("the rules load");
    println!(
        "load: type check, run the tests, compile (once, at startup): {:?}",
        start.elapsed()
    );

    report("evaluate", &engine, &input);

    let reloading = Engine::builder()
        .dir(&root)
        .reload_every(Duration::from_millis(10))
        .build()
        .expect("the rules load");
    report(
        "evaluate while the reload thread checks every 10 ms",
        &reloading,
        &input,
    );

    let start = Instant::now();
    let n = 1000;
    for _ in 0..n {
        reloading.reload().unwrap();
    }
    println!(
        "one reload check with nothing changed (hash the directory): {:?}",
        start.elapsed() / n
    );
}

fn report(label: &str, engine: &Engine, input: &serde_json::Value) {
    for _ in 0..200 {
        engine.evaluate("shipment_eligibility", input).unwrap();
    }
    let mut times: Vec<Duration> = (0..5000)
        .map(|_| {
            let t = Instant::now();
            engine.evaluate("shipment_eligibility", input).unwrap();
            t.elapsed()
        })
        .collect();
    times.sort();
    let pct = |p: f64| times[((times.len() as f64 - 1.0) * p) as usize];
    println!(
        "{label}: p50 {:?}  p99 {:?}  max {:?}",
        pct(0.50),
        pct(0.99),
        times[times.len() - 1]
    );
}
