//! `bree check`: everything CI should refuse to ship.
//!
//! 1. Contracts parse and stay inside the supported JSON Schema subset.
//! 2. Generated Luau types match their contract (not stale).
//! 3. Every revision type-checks in strict mode with Luau's own analyzer, and
//!    its entry point has the type `(Input) -> Output` of its contract.
//! 4. Every fixture produces exactly the expected decision or error.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use regex::Regex;
use serde::Serialize;

use crate::codegen;
use crate::contract::{self, Contract};
use crate::policy::{self, Expectation, Policy, Revision};
use crate::runtime;
use crate::Problem;

/// The Luau release Bree is built and tested against.
pub const LUAU_VERSION: &str = "0.748";

#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    /// Path to `luau-analyze`. Falls back to `BREE_LUAU_ANALYZE`, then `PATH`.
    pub luau_analyze: Option<PathBuf>,
    /// Only check this policy.
    pub policy: Option<String>,
    /// Only check this revision (with `policy`).
    pub revision: Option<String>,
    /// Skip Luau type checking. The report says so; it never passes silently.
    pub skip_typecheck: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Load,
    Contract,
    Generated,
    Types,
    Fixture,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub severity: Severity,
    pub stage: Stage,
    pub policy: Option<String>,
    pub revision: Option<String>,
    /// Path relative to the policy directory root, when there is one.
    pub path: Option<String>,
    pub line: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CheckReport {
    pub policies: Vec<String>,
    pub revisions_checked: usize,
    pub fixtures_passed: usize,
    pub fixtures_failed: usize,
    pub typecheck: Option<String>,
    pub findings: Vec<Finding>,
}

impl CheckReport {
    pub fn errors(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(|f| f.severity == Severity::Error)
    }

    pub fn passed(&self) -> bool {
        self.errors().next().is_none()
    }
}

/// Check every policy under `root`.
pub fn check(root: &Path, options: &CheckOptions) -> CheckReport {
    let mut report = CheckReport::default();
    let mut dirs: Vec<PathBuf> = match std::fs::read_dir(root) {
        Ok(entries) => entries.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join("policy.json").is_file()).collect(),
        Err(e) => {
            report.findings.push(finding(Severity::Error, Stage::Load, None, None, Some(root.display().to_string()), None, format!("cannot read the policy directory: {e}")));
            return report;
        }
    };
    dirs.sort();
    if let Some(only) = &options.policy {
        dirs.retain(|d| d.file_name().is_some_and(|n| n.to_string_lossy() == *only));
        if dirs.is_empty() {
            report.findings.push(finding(Severity::Error, Stage::Load, Some(only.clone()), None, None, None, "no such policy".into()));
            return report;
        }
    }
    if dirs.is_empty() {
        report.findings.push(finding(Severity::Error, Stage::Load, None, None, Some(root.display().to_string()), None, "no policies found (a policy is a directory with a policy.json)".into()));
        return report;
    }

    let analyzer = if options.skip_typecheck {
        report.typecheck = Some("skipped (--skip-typecheck)".into());
        report.findings.push(finding(Severity::Warning, Stage::Types, None, None, None, None, "Luau type checking was skipped".into()));
        None
    } else {
        match find_analyzer(options) {
            Some(path) => {
                report.typecheck = Some(format!("luau-analyze ({})", path.display()));
                Some(path)
            }
            None => {
                report.findings.push(finding(
                    Severity::Error,
                    Stage::Types,
                    None,
                    None,
                    None,
                    None,
                    format!("luau-analyze was not found. Install Luau {LUAU_VERSION} (scripts/install-luau.sh) and put it on PATH, set BREE_LUAU_ANALYZE, or pass --luau-analyze"),
                ));
                None
            }
        }
    };

    for dir in dirs {
        check_policy(root, &dir, options, analyzer.as_deref(), &mut report);
    }
    report
}

fn finding(severity: Severity, stage: Stage, policy: Option<String>, revision: Option<String>, path: Option<String>, line: Option<u32>, message: String) -> Finding {
    Finding { severity, stage, policy, revision, path, line, message }
}

fn check_policy(root: &Path, dir: &Path, options: &CheckOptions, analyzer: Option<&Path>, report: &mut CheckReport) {
    let name = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
    report.policies.push(name.clone());
    let mut problems = Vec::new();
    let loaded = policy::load_policy(dir, &mut problems);
    for p in &problems {
        let stage = if p.path.to_string_lossy().contains("schema.json") { Stage::Contract } else { Stage::Load };
        report.findings.push(finding(Severity::Error, stage, Some(name.clone()), None, Some(shown(root, &p.path)), p.line, p.message.clone()));
    }
    let Some(policy) = loaded else { return };

    for contract in policy.contracts.values() {
        check_generated(root, &policy, contract, report);
    }

    let revisions: Vec<&Arc<Revision>> = policy
        .revisions
        .values()
        .filter(|r| options.revision.as_ref().is_none_or(|only| *only == r.id))
        .collect();
    if let Some(only) = &options.revision {
        if revisions.is_empty() {
            report.findings.push(finding(Severity::Error, Stage::Load, Some(name.clone()), Some(only.clone()), None, None, "no such revision".into()));
        }
    }
    for revision in revisions {
        report.revisions_checked += 1;
        let contract = &policy.contracts[&revision.contract_version];
        if let Some(analyzer) = analyzer {
            typecheck(root, &policy, revision, contract, analyzer, report);
        }
        run_fixtures(root, &policy, revision, contract, report);
    }
}

fn check_generated(root: &Path, policy: &Policy, contract: &Contract, report: &mut CheckReport) {
    let path = policy.dir.join(contract::types_module_path(contract.version));
    let rel = Some(shown(root, &path));
    let expected = match codegen::luau(contract) {
        Ok(text) => text,
        Err(e) => {
            report.findings.push(finding(Severity::Error, Stage::Contract, Some(policy.name.clone()), None, rel, None, e));
            return;
        }
    };
    match std::fs::read_to_string(&path) {
        Ok(actual) if normalize_newlines(&actual) == expected => {}
        Ok(_) => report.findings.push(finding(
            Severity::Error,
            Stage::Generated,
            Some(policy.name.clone()),
            None,
            rel,
            None,
            "generated types are out of date with the contract; run `bree gen`".into(),
        )),
        Err(_) => report.findings.push(finding(
            Severity::Error,
            Stage::Generated,
            Some(policy.name.clone()),
            None,
            rel,
            None,
            "generated types are missing; run `bree gen`".into(),
        )),
    }
}

/// A path as the user typed the policy root: `policies/x/revisions/r1/...`.
fn shown(root: &Path, path: &Path) -> String {
    let rel = policy::relative(root, path);
    let root = root.to_string_lossy().replace('\\', "/");
    let root = root.trim_end_matches('/');
    if root.is_empty() || root == "." { rel } else { format!("{root}/{rel}") }
}

pub(crate) fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n")
}

fn find_analyzer(options: &CheckOptions) -> Option<PathBuf> {
    if let Some(p) = &options.luau_analyze {
        return Some(p.clone());
    }
    if let Some(p) = std::env::var_os("BREE_LUAU_ANALYZE") {
        return Some(PathBuf::from(p));
    }
    let exe = if cfg!(windows) { "luau-analyze.exe" } else { "luau-analyze" };
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file())
}

fn diagnostic_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?P<file>.+?):(?P<line>\d+):(?P<col>\d+)(?:-\d+)?: \((?P<code>[A-Z]\d+)\) (?P<kind>\w+): (?P<msg>.*)$").unwrap())
}

struct Diagnostic {
    file: String,
    line: u32,
    kind: String,
    message: String,
}

/// Parse `luau-analyze --formatter=plain` output. It exits 0 even when it
/// reports type errors, so the output is the only reliable signal.
fn parse_diagnostics(output: &str, temp_root: &Path) -> Vec<Diagnostic> {
    let temp = temp_root.to_string_lossy().replace('\\', "/").to_lowercase();
    let mut out: Vec<Diagnostic> = Vec::new();
    for line in output.lines() {
        if let Some(c) = diagnostic_regex().captures(line) {
            let mut file = c["file"].replace('\\', "/");
            if file.to_lowercase().starts_with(&temp) {
                file = file[temp.len()..].trim_start_matches('/').to_string();
            }
            let file = file.trim_start_matches("./").to_string();
            out.push(Diagnostic { file, line: c["line"].parse().unwrap_or(0), kind: c["kind"].to_string(), message: c["msg"].to_string() });
        } else if let Some(last) = out.last_mut() {
            let extra = line.trim();
            if !extra.is_empty() {
                last.message.push(' ');
                last.message.push_str(extra);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|d| seen.insert((d.file.clone(), d.line, d.message.clone())));
    out
}

fn typecheck(root: &Path, policy: &Policy, revision: &Revision, contract: &Contract, analyzer: &Path, report: &mut CheckReport) {
    let fail = |report: &mut CheckReport, message: String| {
        report.findings.push(finding(Severity::Error, Stage::Types, Some(policy.name.clone()), Some(revision.id.clone()), None, None, message));
    };
    let temp = match tempfile::tempdir() {
        Ok(t) => t,
        Err(e) => return fail(report, format!("cannot create a temporary directory: {e}")),
    };
    // Check against freshly generated types, so a stale types file cannot
    // hide a mismatch between the policy and its contract.
    let types = match codegen::luau(contract) {
        Ok(t) => t,
        Err(_) => return,
    };
    let mut files: Vec<(String, String)> = revision.modules.iter().map(|(p, m)| (p.clone(), m.source.clone())).collect();
    files.retain(|(p, _)| *p != contract::types_module_path(contract.version));
    files.push((contract::types_module_path(contract.version), types));
    let harness = format!("revisions/{}/__bree_entry.luau", revision.id);
    files.push((
        harness.clone(),
        format!(
            "--!strict\nlocal Contract = require(\"../../contracts/v{v}/types\")\nlocal policy = require(\"./policy\")\nlocal _entry: (Contract.Input) -> Contract.Output = policy\n",
            v = contract.version
        ),
    ));
    for (rel, text) in &files {
        let path = temp.path().join(rel);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&path, text) {
            return fail(report, format!("cannot write {rel}: {e}"));
        }
    }
    let mut targets = vec![harness.clone()];
    targets.extend(revision.modules.keys().filter(|p| p.starts_with("revisions/")).cloned());
    let output = Command::new(analyzer)
        .current_dir(temp.path())
        .arg("--mode=strict")
        .arg("--formatter=plain")
        .args(&targets)
        .output();
    let output = match output {
        Ok(o) => o,
        Err(e) => return fail(report, format!("could not run {}: {e}", analyzer.display())),
    };
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let canonical = temp.path().canonicalize().unwrap_or_else(|_| temp.path().to_path_buf());
    let canonical = canonical.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let mut diagnostics = parse_diagnostics(&text, Path::new(&canonical));
    if diagnostics.is_empty() {
        diagnostics = parse_diagnostics(&text, temp.path());
    }
    if diagnostics.is_empty() && !output.status.success() {
        return fail(report, format!("luau-analyze failed: {}", text.trim()));
    }
    for d in diagnostics {
        let is_error = d.kind == "TypeError" || d.kind == "SyntaxError";
        let entry = policy.dir.join(revision.entry_module());
        let (path, line, message) = if d.file.ends_with("__bree_entry.luau") {
            (
                shown(root, &entry),
                None,
                format!("the entry function does not have the contract's type (Input) -> Output: {}", d.message),
            )
        } else {
            (shown(root, &policy.dir.join(&d.file)), Some(d.line), format!("{}: {}", d.kind, d.message))
        };
        report.findings.push(finding(
            if is_error { Severity::Error } else { Severity::Warning },
            Stage::Types,
            Some(policy.name.clone()),
            Some(revision.id.clone()),
            Some(path),
            line,
            message,
        ));
    }
}

fn run_fixtures(root: &Path, policy: &Policy, revision: &Arc<Revision>, contract: &Contract, report: &mut CheckReport) {
    for fixture in &revision.fixtures {
        let path = shown(root, &revision.dir.join("fixtures").join(format!("{}.json", fixture.name)));
        let result = runtime::evaluate(revision, contract, policy.limits, &fixture.input);
        let failure = match (&fixture.expect, &result) {
            (Expectation::Output(expected), Ok(actual)) if expected == actual => None,
            (Expectation::Output(expected), Ok(actual)) => Some(format!(
                "expected output {} but the policy returned {}",
                serde_json::to_string(expected).unwrap_or_default(),
                serde_json::to_string(actual).unwrap_or_default()
            )),
            (Expectation::Output(_), Err(e)) => Some(format!("expected a decision but evaluation failed with {}: {}{}", e.code, e.message, violations(e))),
            (Expectation::Error(code), Err(e)) if *code == e.code => None,
            (Expectation::Error(code), Err(e)) => Some(format!("expected error {code} but got {}: {}{}", e.code, e.message, violations(e))),
            (Expectation::Error(code), Ok(actual)) => Some(format!(
                "expected error {code} but the policy returned {}",
                serde_json::to_string(actual).unwrap_or_default()
            )),
        };
        match failure {
            None => report.fixtures_passed += 1,
            Some(message) => {
                report.fixtures_failed += 1;
                report.findings.push(finding(
                    Severity::Error,
                    Stage::Fixture,
                    Some(policy.name.clone()),
                    Some(revision.id.clone()),
                    Some(path),
                    None,
                    format!("fixture `{}`: {message}", fixture.name),
                ));
            }
        }
    }
}

fn violations(e: &crate::EvalError) -> String {
    if e.violations.is_empty() {
        return String::new();
    }
    let list: Vec<String> = e.violations.iter().map(|v| v.to_string()).collect();
    format!(" ({})", list.join("; "))
}

/// Problems that stop a revision from being activated: anything `bree check`
/// reports as an error for that revision or its policy's contracts.
pub fn check_revision(root: &Path, policy: &str, revision: &str, options: &CheckOptions) -> CheckReport {
    let options = CheckOptions { policy: Some(policy.to_string()), revision: Some(revision.to_string()), ..options.clone() };
    check(root, &options)
}

impl From<&Problem> for Finding {
    fn from(p: &Problem) -> Self {
        finding(Severity::Error, Stage::Load, None, None, Some(p.path.display().to_string()), p.line, p.message.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_formatter_output_with_continuation_lines() {
        let out = "C:/tmp/x/revisions/r1/policy.luau:5:41-51: (W0) TypeError: Expected this to be\n\t'\"ok\" | \"overweight\"'\nbut got\n\t'\"too_heavy\"'\n./revisions/r1/policy.luau:2:7-7: (W0) ImportUnused: Import 'T' is never used\n";
        let d = parse_diagnostics(out, Path::new("C:\\tmp\\x"));
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].file, "revisions/r1/policy.luau");
        assert_eq!(d[0].line, 5);
        assert_eq!(d[0].kind, "TypeError");
        assert!(d[0].message.contains("\"too_heavy\""));
        assert_eq!(d[1].kind, "ImportUnused");
    }
}
