//! Loading a rules directory.
//!
//! Every `.luau` file under the directory is one of:
//!
//! - a **rule**, if it exports both `Input` and `Output` types. Its name is
//!   its path without `.luau`: `rules/shipment_eligibility.luau` is
//!   `shipment_eligibility`, and `rules/billing/refunds.luau` is
//!   `billing/refunds`;
//! - a **test file**, if its name ends in `.test.luau`;
//! - a **module** otherwise: shared code that rules `require`.
//!
//! Files ending in `.d.luau` are type definitions for editors and are skipped.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use mlua::chunk::Compiler;
use sha2::{Digest, Sha256};

use crate::Problem;
use crate::check;
use crate::types::{self, Declarations, RuleTypes};

/// One rule: where it lives, its types and its digest.
#[derive(Debug, Clone)]
pub struct RuleInfo {
    /// `shipment_eligibility`, or `billing/refunds` for a rule in a folder.
    pub name: String,
    /// The file, relative to the rules directory.
    pub path: String,
    pub types: RuleTypes,
    /// A digest of the shape of `Input` and `Output`. Callers built against
    /// one fingerprint refuse rules with another.
    pub fingerprint: String,
    /// `sha256:` of the rule's source and every module it requires: which
    /// code made a decision.
    pub digest: String,
    /// The comment at the top of the rule file.
    pub doc: Option<String>,
}

/// A loaded, type checked rules directory, ready to evaluate.
#[derive(Debug)]
pub struct RuleSet {
    /// Every `.luau` file, by path relative to the rules directory.
    pub files: Arc<BTreeMap<String, String>>,
    pub(crate) bytecode: HashMap<String, Vec<u8>>,
    pub rules: BTreeMap<String, Arc<RuleInfo>>,
    /// Test files, by path.
    pub tests: Vec<String>,
}

impl RuleSet {
    pub fn rule(&self, name: &str) -> Option<Arc<RuleInfo>> {
        self.rules.get(name).cloned()
    }

    pub(crate) fn rule_at(&self, path: &str) -> Option<Arc<RuleInfo>> {
        path.strip_suffix(".luau").and_then(|name| self.rule(name))
    }
}

/// Read every `.luau` file under `root`, keyed by forward-slash relative path.
pub fn read_dir(root: &Path) -> Result<BTreeMap<String, String>, Vec<Problem>> {
    if !root.is_dir() {
        return Err(vec![Problem::new(
            root.display().to_string(),
            "no such directory",
        )]);
    }
    let mut files = BTreeMap::new();
    let mut problems = Vec::new();
    let mut seen = std::collections::HashSet::new();
    walk(root, "", &mut seen, &mut files, &mut problems);
    if problems.is_empty() {
        Ok(files)
    } else {
        Err(problems)
    }
}

fn walk(
    dir: &Path,
    prefix: &str,
    seen: &mut std::collections::HashSet<std::path::PathBuf>,
    files: &mut BTreeMap<String, String>,
    problems: &mut Vec<Problem>,
) {
    // Symlinked folders are followed, but each real folder is read once, so
    // a link that points back up the tree ends instead of looping.
    if let Ok(real) = std::fs::canonicalize(dir)
        && !seen.insert(real)
    {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            problems.push(Problem::new(
                dir.display().to_string(),
                format!("cannot read: {e}"),
            ));
            return;
        }
    };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        if path.is_dir() {
            walk(&path, &rel, seen, files, problems);
        } else if name.ends_with(".luau") && !name.ends_with(".d.luau") {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    files.insert(rel, text.replace("\r\n", "\n"));
                }
                Err(e) => problems.push(Problem::new(rel, format!("cannot read: {e}"))),
            }
        }
    }
}

/// Keep the files a rules directory is made of: `.luau` files other than
/// `.d.luau` definitions, not dotfiles and not inside dot-folders. Paths use
/// `/` and line endings become LF. For sources that did not come from
/// [`read_dir`], such as files another language embedded.
pub fn select(files: BTreeMap<String, String>) -> BTreeMap<String, String> {
    files
        .into_iter()
        .map(|(path, text)| (path.replace('\\', "/"), text))
        .filter(|(path, _)| {
            path.ends_with(".luau")
                && !path.ends_with(".d.luau")
                && !path
                    .split('/')
                    .any(|part| part.is_empty() || part.starts_with('.'))
        })
        .map(|(path, text)| (path, text.replace("\r\n", "\n")))
        .collect()
}

/// Type check and compile a set of files. Nothing is executed.
pub fn load(files: BTreeMap<String, String>) -> Result<Arc<RuleSet>, Vec<Problem>> {
    let files = Arc::new(files);
    let mut problems = Vec::new();

    let decls: BTreeMap<String, Declarations> = files
        .iter()
        .filter(|(p, _)| !p.ends_with(".test.luau"))
        .map(|(p, s)| (p.clone(), types::declarations(s)))
        .collect();
    let mut rule_paths = Vec::new();
    for (path, d) in &decls {
        match (d.exports("Input"), d.exports("Output")) {
            (true, true) => rule_paths.push(path.clone()),
            (true, false) | (false, true) => {
                let (has, missing) = if d.exports("Input") {
                    ("Input", "Output")
                } else {
                    ("Output", "Input")
                };
                problems.push(Problem::new(
                    path,
                    format!(
                        "exports {has} but not {missing}; a rule exports both, a module neither"
                    ),
                ));
            }
            (false, false) => {}
        }
    }
    for path in &rule_paths {
        let name = path.trim_end_matches(".luau");
        if let Some(bad) = name.split('/').find(|s| !is_snake_case(s)) {
            problems.push(Problem::new(
                path,
                format!("\"{bad}\" is not a valid rule name; name rule files and folders in snake_case, such as shipment_eligibility.luau"),
            ));
        }
    }

    problems.extend(check::type_check(&files, &rule_paths));
    if !problems.is_empty() {
        return Err(problems);
    }

    let mut rules = BTreeMap::new();
    for path in &rule_paths {
        match types::rule_types(path, &decls) {
            Ok(types) => {
                let name = path.trim_end_matches(".luau").to_string();
                let info = RuleInfo {
                    fingerprint: types.fingerprint(),
                    digest: digest(&files, path),
                    doc: decls[path].doc.clone(),
                    types,
                    path: path.clone(),
                    name: name.clone(),
                };
                rules.insert(name, Arc::new(info));
            }
            Err(p) => problems.extend(p),
        }
    }

    let compiler = Compiler::new().set_optimization_level(1).set_debug_level(1);
    let mut bytecode = HashMap::new();
    for (path, source) in files.iter() {
        match compiler.compile(source) {
            Ok(b) => {
                bytecode.insert(path.clone(), b);
            }
            Err(e) => problems.push(Problem::new(path, format!("does not compile: {e}"))),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    let tests = files
        .keys()
        .filter(|p| p.ends_with(".test.luau"))
        .cloned()
        .collect();
    Ok(Arc::new(RuleSet {
        files,
        bytecode,
        rules,
        tests,
    }))
}

fn is_snake_case(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some('a'..='z'))
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'))
}

/// `sha256:` over the rule file and every module it requires, transitively.
fn digest(files: &BTreeMap<String, String>, path: &str) -> String {
    let mut seen = std::collections::BTreeSet::new();
    let mut stack = vec![path.to_string()];
    while let Some(p) = stack.pop() {
        if !seen.insert(p.clone()) {
            continue;
        }
        if let Some(source) = files.get(&p) {
            for spec in types::required_paths(source) {
                if let Ok(target) = crate::runtime::resolve(&p, &spec) {
                    stack.push(target);
                }
            }
        }
    }
    let mut hasher = Sha256::new();
    for p in &seen {
        if let Some(source) = files.get(p) {
            hasher.update(p.as_bytes());
            hasher.update([0]);
            hasher.update(source.as_bytes());
            hasher.update([0]);
        }
    }
    let hash = hasher.finalize();
    format!(
        "sha256:{}",
        hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}
