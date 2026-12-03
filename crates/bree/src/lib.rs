//! Bree: business rules written in Luau, checked against typed contracts,
//! evaluated the same way everywhere.
//!
//! ```no_run
//! use bree::Engine;
//! use serde_json::json;
//!
//! let engine = Engine::open("policies")?;
//! let decision = engine.evaluate("shipment_eligibility", &json!({
//!     "origin_postal_prefix": "M5V",
//!     "destination_postal_prefix": "H2X",
//!     "weight_grams": 1200,
//!     "service": "standard",
//!     "service_limits": [],
//! }))?;
//! println!("{} (revision {})", decision.output, decision.revision);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod check;
pub mod codegen;
pub mod contract;
mod engine;
mod error;
pub mod policy;
mod runtime;
pub mod schema;

use std::fmt;
use std::path::{Path, PathBuf};

pub use engine::{Contract, Decision, Engine, EngineOptions, Evaluation, PolicySummary, Request};
pub use error::{ErrorCode, EvalError};
pub use policy::Limits;
pub use schema::Violation;

/// The engine version, reported by the CLI and the HTTP server.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A problem with a file in the policy directory.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Problem {
    pub path: PathBuf,
    pub line: Option<u32>,
    pub message: String,
}

impl Problem {
    pub fn new(path: impl AsRef<Path>, message: impl Into<String>) -> Self {
        Problem { path: path.as_ref().to_path_buf(), line: None, message: message.into() }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display().to_string().replace('\\', "/");
        match self.line {
            Some(line) => write!(f, "{path}:{line}: {}", self.message),
            None => write!(f, "{path}: {}", self.message),
        }
    }
}

/// The policy directory could not be loaded.
#[derive(Debug, Clone)]
pub struct LoadError(pub Vec<Problem>);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the policy directory has {} problem(s):", self.0.len())?;
        for p in &self.0 {
            write!(f, "\n  {p}")?;
        }
        Ok(())
    }
}

impl std::error::Error for LoadError {}

/// Regenerate the Luau types module of every contract under `root`.
/// Returns the files that changed. With `check_only`, nothing is written.
pub fn generate_types(root: &Path, check_only: bool) -> Result<Vec<PathBuf>, LoadError> {
    let mut changed = Vec::new();
    let mut problems = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .map_err(|e| LoadError(vec![Problem::new(root, format!("cannot read: {e}"))]))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.join("policy.json").is_file())
        .collect();
    dirs.sort();
    for dir in dirs {
        let name = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
        let Ok(entries) = std::fs::read_dir(dir.join("contracts")) else { continue };
        let mut versions: Vec<u32> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| contract::parse_version_dir(&e.file_name().to_string_lossy()))
            .collect();
        versions.sort();
        for version in versions {
            let Some(c) = contract::load(&name, &dir, version, &mut problems) else { continue };
            let text = match codegen::luau(&c) {
                Ok(t) => t,
                Err(e) => {
                    problems.push(Problem::new(&c.dir, e));
                    continue;
                }
            };
            let path = dir.join(contract::types_module_path(version));
            let current = std::fs::read_to_string(&path).ok().map(|s| check::normalize_newlines(&s));
            if current.as_deref() != Some(text.as_str()) {
                if !check_only {
                    if let Err(e) = std::fs::write(&path, &text) {
                        problems.push(Problem::new(&path, format!("cannot write: {e}")));
                        continue;
                    }
                }
                changed.push(path);
            }
        }
    }
    if problems.is_empty() { Ok(changed) } else { Err(LoadError(problems)) }
}

/// Load one contract version of one policy, for generating bindings.
pub fn load_contract(root: &Path, policy: &str, version: u32) -> Result<contract::Contract, LoadError> {
    let mut problems = Vec::new();
    match contract::load(policy, &root.join(policy), version, &mut problems) {
        Some(c) => Ok(c),
        None => Err(LoadError(problems)),
    }
}
