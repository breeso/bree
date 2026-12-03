use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, SystemTime};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::error::{ErrorCode, EvalError};
use crate::rules::{RuleInfo, RuleSet};
use crate::runtime::{self, Limits};
use crate::{CheckReport, LoadError, Problem, check_files};

/// A rule as compiled into an application by `bree::rules!`.
///
/// Implemented by the `Rule` type the macro generates in each rule's module;
/// you do not implement it by hand.
pub trait Rule {
    /// The rule's name: its path in the rules directory without `.luau`.
    const NAME: &'static str;
    /// The fingerprint of `Input` and `Output` when the application was built.
    const FINGERPRINT: &'static str;
    type Input: Serialize;
    type Output: DeserializeOwned;
}

/// The fingerprint one rule was compiled against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleSpec {
    pub name: &'static str,
    pub fingerprint: &'static str,
}

/// What `bree::rules!` generates as `RULES`: the rule sources, embedded in
/// the binary, and the fingerprint every rule was compiled against.
#[derive(Debug)]
pub struct Bundle {
    /// The rules directory, as written in the macro call. Used in messages.
    pub root: &'static str,
    /// Every `.luau` file, by path relative to the rules directory.
    pub sources: &'static [(&'static str, &'static str)],
    pub rules: &'static [RuleSpec],
}

/// A decision: what the rule returned, and which code made it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision<O = Json> {
    pub rule: String,
    /// `sha256:` of the rule's source and every module it requires.
    pub digest: String,
    pub output: O,
}

/// A loaded rule, as listed by [`Engine::rules`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleSummary {
    pub name: String,
    pub digest: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone)]
enum Source {
    Dir(PathBuf),
    Embedded { root: &'static str, sources: &'static [(&'static str, &'static str)] },
}

impl Source {
    fn root(&self) -> String {
        match self {
            Source::Dir(p) => p.display().to_string().replace('\\', "/"),
            Source::Embedded { root, .. } => root.to_string(),
        }
    }
}

/// Configures and loads an [`Engine`].
#[derive(Debug, Clone)]
pub struct Builder {
    source: Option<Source>,
    limits: Limits,
    reload: Option<Duration>,
    expected: Vec<RuleSpec>,
}

impl Builder {
    /// Load rules from a directory on disk. Combined with [`Builder::reload_every`],
    /// edits to the directory reach a running application without a rebuild.
    pub fn dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.source = Some(Source::Dir(path.into()));
        self
    }

    /// Use the rules compiled into the application by `bree::rules!`: their
    /// embedded sources (unless [`Builder::dir`] is also set) and their types.
    /// Rules whose `Input` or `Output` no longer match are refused, at load
    /// and on every reload.
    pub fn bundle(mut self, bundle: &'static Bundle) -> Self {
        if self.source.is_none() {
            self.source = Some(Source::Embedded { root: bundle.root, sources: bundle.sources });
        }
        self.expected = bundle.rules.to_vec();
        self
    }

    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Look for changes in the rules directory this often. A change is
    /// picked up only once it type checks, passes its tests and keeps the
    /// types the application was built with; until then, the last good
    /// rules keep serving. Has no effect on embedded rules.
    pub fn reload_every(mut self, interval: Duration) -> Self {
        self.reload = Some(interval);
        self
    }

    /// Load the rules, type check them and run their tests. Fails with
    /// every problem found.
    pub fn build(self) -> Result<Engine, LoadError> {
        let source = self.source.unwrap_or_else(|| Source::Dir(PathBuf::from("rules")));
        let inner = Inner {
            snapshot: RwLock::new(Arc::new(load(&source, self.limits, &self.expected)?)),
            source,
            limits: self.limits,
            expected: self.expected,
            last_reload_error: Mutex::new(None),
        };
        let inner = Arc::new(inner);
        if let (Some(interval), Source::Dir(_)) = (self.reload, &inner.source) {
            watch(Arc::downgrade(&inner), interval.max(Duration::from_millis(10)))
                .map_err(|e| LoadError(vec![Problem::new(inner.source.root(), format!("could not start the reload thread: {e}"))]))?;
        }
        Ok(Engine { inner })
    }
}

/// Loaded rules, ready to evaluate. Cheap to clone and safe to share between
/// threads; every evaluation runs in its own sandboxed VM.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").field("source", &self.inner.source).field("rules", &self.rules()).finish()
    }
}

struct Snapshot {
    rules: Arc<RuleSet>,
    stamp: u64,
}

struct Inner {
    source: Source,
    limits: Limits,
    expected: Vec<RuleSpec>,
    snapshot: RwLock<Arc<Snapshot>>,
    last_reload_error: Mutex<Option<String>>,
}

impl Engine {
    pub fn builder() -> Builder {
        Builder { source: None, limits: Limits::default(), reload: None, expected: Vec::new() }
    }

    /// Load a rules directory once.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Engine, LoadError> {
        Engine::builder().dir(dir).build()
    }

    /// Load the rules compiled into the application by `bree::rules!`.
    pub fn embedded(bundle: &'static Bundle) -> Result<Engine, LoadError> {
        Engine::builder().bundle(bundle).build()
    }

    /// Evaluate a rule with the types `bree::rules!` generated for it.
    pub fn decide<R: Rule>(&self, input: &R::Input) -> Result<Decision<R::Output>, EvalError> {
        let input = serde_json::to_value(input).map_err(|e| EvalError::new(ErrorCode::InvalidInput, e.to_string()))?;
        self.decide_value::<R>(input)
    }

    /// Like [`Engine::decide`], for input you have as JSON, such as a request
    /// body. The input is checked against the rule's `Input` type; the output
    /// is typed.
    pub fn decide_value<R: Rule>(&self, input: Json) -> Result<Decision<R::Output>, EvalError> {
        let snapshot = self.inner.current();
        let rule = find(&snapshot, R::NAME)?;
        if rule.fingerprint != R::FINGERPRINT {
            return Err(EvalError::new(
                ErrorCode::TypesMismatch,
                format!(
                    "this application was built against the types of {} with fingerprint {}, but the loaded rule has {}; rebuild the application",
                    R::NAME,
                    R::FINGERPRINT,
                    rule.fingerprint
                ),
            ));
        }
        let output = runtime::evaluate(&snapshot.rules, &rule, self.inner.limits, &input)?;
        let output = serde_json::from_value(output).map_err(|e| EvalError::new(ErrorCode::InvalidOutput, e.to_string()))?;
        Ok(Decision { rule: rule.name.clone(), digest: rule.digest.clone(), output })
    }

    /// Evaluate any rule by name, with JSON in and out.
    pub fn evaluate(&self, rule: &str, input: &Json) -> Result<Decision<Json>, EvalError> {
        let snapshot = self.inner.current();
        let info = find(&snapshot, rule)?;
        let output = runtime::evaluate(&snapshot.rules, &info, self.inner.limits, input)?;
        Ok(Decision { rule: info.name.clone(), digest: info.digest.clone(), output })
    }

    /// The loaded rules, by name.
    pub fn rules(&self) -> Vec<RuleSummary> {
        self.inner
            .current()
            .rules
            .rules
            .values()
            .map(|r| RuleSummary { name: r.name.clone(), digest: r.digest.clone(), fingerprint: r.fingerprint.clone() })
            .collect()
    }

    /// Everything known about one loaded rule, types included.
    pub fn rule(&self, name: &str) -> Option<Arc<RuleInfo>> {
        self.inner.current().rules.rule(name)
    }

    /// Look for changes now. Returns `Ok(true)` when new rules were loaded.
    /// On failure the current rules stay in place.
    pub fn reload(&self) -> Result<bool, LoadError> {
        self.inner.reload()
    }

    /// Why the most recent reload was refused, until one succeeds.
    pub fn last_reload_error(&self) -> Option<String> {
        self.inner.last_reload_error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn limits(&self) -> Limits {
        self.inner.limits
    }
}

fn find(snapshot: &Snapshot, name: &str) -> Result<Arc<RuleInfo>, EvalError> {
    snapshot.rules.rule(name).ok_or_else(|| EvalError::new(ErrorCode::RuleNotFound, format!("no rule named {name}")))
}

fn load(source: &Source, limits: Limits, expected: &[RuleSpec]) -> Result<Snapshot, LoadError> {
    let root = source.root();
    let (files, stamp) = match source {
        Source::Dir(dir) => {
            let stamp = stamp(dir);
            let files = crate::rules::read_dir(dir).map_err(|p| LoadError::under(&root, p))?;
            (files, stamp)
        }
        Source::Embedded { sources, .. } => (sources.iter().map(|(p, s)| (p.to_string(), s.replace("\r\n", "\n"))).collect(), 0),
    };
    let report = check_files(files, limits);
    let rules = report.into_result(&root)?;
    let mut problems = Vec::new();
    for spec in expected {
        match rules.rule(spec.name) {
            None => problems.push(Problem::new(
                format!("{root}/{}.luau", spec.name),
                "is missing, but this application was built with it; restore it or rebuild the application",
            )),
            Some(r) if r.fingerprint != spec.fingerprint => problems.push(Problem::new(
                format!("{root}/{}", r.path),
                format!(
                    "changed its Input or Output types since this application was built (fingerprint {} became {}); rebuild the application to use them",
                    spec.fingerprint, r.fingerprint
                ),
            )),
            Some(_) => {}
        }
    }
    if !problems.is_empty() {
        return Err(LoadError(problems));
    }
    Ok(Snapshot { rules, stamp })
}

impl Inner {
    fn current(&self) -> Arc<Snapshot> {
        self.snapshot.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn reload(&self) -> Result<bool, LoadError> {
        let Source::Dir(dir) = &self.source else { return Ok(false) };
        if stamp(dir) == self.current().stamp {
            return Ok(false);
        }
        match load(&self.source, self.limits, &self.expected) {
            Ok(snapshot) => {
                *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(snapshot);
                *self.last_reload_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
                Ok(true)
            }
            Err(error) => {
                *self.last_reload_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(error.to_string());
                Err(error)
            }
        }
    }
}

/// Check for changes every `interval` until the engine is dropped.
fn watch(inner: Weak<Inner>, interval: Duration) -> std::io::Result<()> {
    std::thread::Builder::new().name("bree-reload".into()).spawn(move || {
        loop {
            std::thread::sleep(interval);
            let Some(inner) = inner.upgrade() else { break };
            let _ = inner.reload();
        }
    })?;
    Ok(())
}

/// A cheap summary of every file under the directory (paths, sizes and
/// modification times), to notice changes without reading contents.
fn stamp(root: &Path) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    walk(root, &mut hasher);
    hasher.finish()
}

fn walk(dir: &Path, hasher: &mut impl Hasher) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        path.hash(hasher);
        if meta.is_dir() {
            walk(&path, hasher);
        } else {
            meta.len().hash(hasher);
            meta.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).hash(hasher);
        }
    }
}

impl CheckReport {
    /// The loaded rules if nothing failed, otherwise every problem and
    /// failed test, with paths under `root`.
    pub fn into_result(self, root: &str) -> Result<Arc<RuleSet>, LoadError> {
        let failed: Vec<Problem> = self
            .tests
            .iter()
            .filter_map(|t| {
                t.failure.as_ref().map(|f| Problem::at(&t.file, f.line, format!("test \"{}\" failed: {}", t.name, f.message)))
            })
            .collect();
        match self.rules {
            Some(rules) if self.problems.is_empty() && failed.is_empty() => Ok(rules),
            _ => Err(LoadError::under(root, self.problems.into_iter().chain(failed).collect())),
        }
    }
}
