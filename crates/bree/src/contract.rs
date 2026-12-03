//! Versioned contracts: `contracts/v<N>/{input,output}.schema.json`.

use std::path::{Path, PathBuf};

use crate::schema::{self, Schema};
use crate::Problem;

/// One version of a policy's input and output contract.
#[derive(Debug, Clone)]
pub struct Contract {
    pub policy: String,
    pub version: u32,
    pub dir: PathBuf,
    pub input: Schema,
    pub output: Schema,
}

/// Where the generated Luau types for a contract live, relative to the policy.
pub fn types_module_path(version: u32) -> String {
    format!("contracts/v{version}/types.luau")
}

/// Parse `v3` into 3.
pub fn parse_version_dir(name: &str) -> Option<u32> {
    let digits = name.strip_prefix('v')?;
    if digits.is_empty() || digits.starts_with('0') {
        return None;
    }
    digits.parse().ok()
}

pub(crate) fn load(policy: &str, policy_dir: &Path, version: u32, problems: &mut Vec<Problem>) -> Option<Contract> {
    let dir = policy_dir.join("contracts").join(format!("v{version}"));
    let input = load_schema(&dir.join("input.schema.json"), problems);
    let output = load_schema(&dir.join("output.schema.json"), problems);
    let (input, output) = (input?, output?);
    if !matches!(input.kind, schema::Kind::Object(_)) {
        problems.push(Problem::new(dir.join("input.schema.json"), "a contract's input must be an object"));
        return None;
    }
    if !matches!(output.kind, schema::Kind::Object(_)) {
        problems.push(Problem::new(dir.join("output.schema.json"), "a contract's output must be an object"));
        return None;
    }
    Some(Contract { policy: policy.to_string(), version, dir, input, output })
}

fn load_schema(path: &Path, problems: &mut Vec<Problem>) -> Option<Schema> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            problems.push(Problem::new(path, format!("cannot read: {e}")));
            return None;
        }
    };
    let document: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            problems.push(Problem::new(path, format!("invalid JSON: {e}")));
            return None;
        }
    };
    match schema::parse(&document) {
        Ok(schema) => Some(schema),
        Err(errors) => {
            for e in errors {
                problems.push(Problem::new(path, e.to_string()));
            }
            None
        }
    }
}
