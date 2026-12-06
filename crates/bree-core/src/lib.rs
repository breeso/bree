//! The Bree engine: business rules written in Luau, type checked and tested
//! before they run, evaluated in a sandbox.
//!
//! Applications use the `bree` crate, which re-exports this one together
//! with the `bree::rules!` macro.

pub mod check;
pub mod codegen;
mod engine;
mod error;
pub mod rules;
mod runtime;
pub mod testing;
pub mod types;
mod value;

use std::fmt;
use std::path::Path;
use std::sync::Arc;

pub use engine::{
    Builder, Bundle, Comparison, DecideEvent, Decision, Engine, ExpectedRule, Manifest,
    ReloadEvent, Rule, RuleSpec, RuleSummary,
};
pub use error::{ErrorCode, EvalError, Violation};
pub use rules::{RuleInfo, RuleSet};
pub use runtime::Limits;
pub use testing::{Failure, TestResult};

/// The engine version, reported by the CLI and the HTTP server.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `path` under the rules directory `root`, as problems name it: `rules/a.luau`,
/// or `a.luau` when the root is `.` or empty.
pub fn join(root: &str, path: &str) -> String {
    let root = root.trim_end_matches('/');
    if root.is_empty() || root == "." {
        path.to_string()
    } else {
        format!("{root}/{path}")
    }
}

/// A problem with a file in the rules directory: a type error, a rule whose
/// types Bree cannot pass across, a failed test.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Problem {
    pub file: String,
    pub line: Option<u32>,
    pub message: String,
}

impl Problem {
    pub fn new(file: impl AsRef<str>, message: impl Into<String>) -> Self {
        Problem {
            file: file.as_ref().replace('\\', "/"),
            line: None,
            message: message.into(),
        }
    }

    pub fn at(file: impl AsRef<str>, line: Option<u32>, message: impl Into<String>) -> Self {
        Problem {
            line,
            ..Problem::new(file, message)
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "{}:{line}: {}", self.file, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

/// The rules could not be loaded: every problem found.
#[derive(Debug, Clone)]
pub struct LoadError(pub Vec<Problem>);

impl LoadError {
    /// Problems with paths relative to the rules directory, shown under `root`.
    pub fn under(root: &str, problems: Vec<Problem>) -> LoadError {
        let root = root.trim_end_matches('/');
        let root = if root == "." { "" } else { root };
        LoadError(
            problems
                .into_iter()
                .map(|p| {
                    if root.is_empty()
                        || p.file.starts_with(root)
                        || Path::new(&p.file).is_absolute()
                        || p.file.starts_with('(')
                    {
                        p
                    } else {
                        Problem {
                            file: join(root, &p.file),
                            ..p
                        }
                    }
                })
                .collect(),
        )
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = self.0.len();
        write!(
            f,
            "the rules have {n} problem{}:",
            if n == 1 { "" } else { "s" }
        )?;
        for p in &self.0 {
            write!(f, "\n  {p}")?;
        }
        Ok(())
    }
}

impl std::error::Error for LoadError {}

/// What checking a rules directory found.
#[derive(Debug)]
pub struct CheckReport {
    /// The loaded rules, when they type check.
    pub rules: Option<Arc<RuleSet>>,
    /// Type errors and other problems loading the rules, with paths relative
    /// to the rules directory.
    pub problems: Vec<Problem>,
    /// Every test that ran.
    pub tests: Vec<TestResult>,
}

impl CheckReport {
    pub fn ok(&self) -> bool {
        self.rules.is_some() && self.problems.is_empty() && self.tests.iter().all(|t| t.passed())
    }
}

/// Type check a set of files and, if they type check, run their tests. This
/// is what `bree check`, `bree::rules!` and every load or reload of an
/// [`Engine`] do.
pub fn check_files(
    files: std::collections::BTreeMap<String, String>,
    limits: Limits,
) -> CheckReport {
    match rules::load(files) {
        Ok(rules) => {
            let tests = testing::run_tests(&rules, limits);
            CheckReport {
                rules: Some(rules),
                problems: Vec::new(),
                tests,
            }
        }
        Err(problems) => CheckReport {
            rules: None,
            problems,
            tests: Vec::new(),
        },
    }
}

/// [`check_files`] for a directory on disk.
pub fn check_dir(root: &Path, limits: Limits) -> CheckReport {
    match rules::read_dir(root) {
        Ok(files) => check_files(files, limits),
        Err(problems) => CheckReport {
            rules: None,
            problems,
            tests: Vec::new(),
        },
    }
}
