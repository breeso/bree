//! Prints the rules compiled into this application and the fingerprint of
//! each one's types, for `bree check --expect`:
//!
//! ```bash
//! cargo run --example bree-manifest > bree-manifest.json
//! bree --rules rules check --expect bree-manifest.json
//! ```

fn main() {
    print!("{}", app::rules::RULES.expected().to_json());
}
