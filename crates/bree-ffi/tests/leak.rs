//! Every string the C ABI returns is freed by the caller, so repeated calls
//! must not grow the heap. This is its own test binary because it counts
//! every allocation in the process.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::{CString, c_char};
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering};

use bree::*;
use serde_json::json;

struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_add(
            new_size as isize - layout.size() as isize,
            Ordering::Relaxed,
        );
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const PARCEL: &str = r#"{"origin_postal_prefix":"M5V","destination_postal_prefix":"H2X","weight_grams":1200,"service":"standard",
    "service_limits":[{"service":"standard","max_weight_grams":30000,"origin_prefixes":["M"],"destination_prefixes":["H"]}]}"#;

fn calls(engine: *mut BreeEngine, rule: &CString) {
    for ptr in [
        unsafe {
            bree_evaluate(
                engine,
                rule.as_ptr(),
                std::ptr::null(),
                PARCEL.as_ptr(),
                PARCEL.len(),
            )
        },
        unsafe { bree_rules(engine) },
        unsafe { bree_take_events(engine) },
    ] {
        assert!(!ptr.is_null());
        unsafe { bree_free(ptr) };
    }
}

#[test]
fn repeated_calls_do_not_grow_the_heap() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/laravel-rust/rules");
    let files: serde_json::Map<_, _> = [
        "shipment_eligibility.luau",
        "shipment_eligibility.test.luau",
    ]
    .into_iter()
    .map(|name| {
        (
            name.to_string(),
            std::fs::read_to_string(dir.join(name)).unwrap().into(),
        )
    })
    .collect();
    let options = CString::new(json!({ "root": "rules", "files": files }).to_string()).unwrap();
    let mut error: *mut c_char = std::ptr::null_mut();
    let engine = unsafe { bree_open(options.as_ptr(), &mut error) };
    assert!(!engine.is_null());
    let rule = CString::new("shipment_eligibility").unwrap();

    // Warm up anything that is allocated once and kept.
    for _ in 0..50 {
        calls(engine, &rule);
    }
    let before = LIVE.load(Ordering::Relaxed);
    for _ in 0..2_000 {
        calls(engine, &rule);
    }
    let grown = LIVE.load(Ordering::Relaxed) - before;

    unsafe { bree_close(engine) };
    // A leak of even one small string per call would be over 100 KiB here.
    assert!(
        grown < 16 * 1024,
        "the heap grew by {grown} bytes over 6,000 calls"
    );
}
