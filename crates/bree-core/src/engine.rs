use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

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

impl Bundle {
    /// The rules this bundle was compiled with, and the fingerprint of each
    /// one's types. Write it out when the application builds
    /// ([`Manifest::to_json`]), and `bree check --expect` can tell, before a
    /// rules directory is deployed, whether the application would load it.
    pub fn expected(&self) -> Manifest {
        Manifest {
            bree: crate::VERSION.to_string(),
            rules: self
                .rules
                .iter()
                .map(|r| ExpectedRule {
                    name: r.name.to_string(),
                    fingerprint: r.fingerprint.to_string(),
                })
                .collect(),
        }
    }
}

/// The rules an application was built with: each rule's name and the
/// fingerprint of its `Input` and `Output` types. [`Bundle::expected`]
/// returns it; `bree check --expect <file>` reads it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The version of Bree that computed the fingerprints.
    #[serde(default)]
    pub bree: String,
    pub rules: Vec<ExpectedRule>,
}

/// A rule an application was built with: its name and the fingerprint of
/// its `Input` and `Output` types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedRule {
    pub name: String,
    pub fingerprint: String,
}

/// How a rules directory compares to a [`Manifest`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    /// Rules that are missing or whose types changed: the application would
    /// refuse to load the directory.
    pub problems: Vec<Problem>,
    /// Rules the application was not built with. It loads them, but can
    /// only evaluate them by name until it is rebuilt.
    pub new: Vec<String>,
}

impl Comparison {
    /// Whether the application would load the rules.
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
}

impl Manifest {
    /// Pretty-printed JSON, ending in a newline.
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Read a manifest written by [`Manifest::to_json`].
    pub fn from_json(text: &str) -> Result<Manifest, String> {
        serde_json::from_str(text).map_err(|e| format!("not a Bree manifest: {e}"))
    }

    /// Compare loaded rules with this manifest. `root` labels the files in
    /// problems.
    pub fn compare(&self, rules: &RuleSet, root: &str) -> Comparison {
        Comparison {
            problems: compare(&self.rules, rules, root),
            new: rules
                .rules
                .keys()
                .filter(|name| !self.rules.iter().any(|e| &e.name == *name))
                .cloned()
                .collect(),
        }
    }
}

/// A decision: what the rule returned, and which code made it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision<O = Json> {
    pub rule: String,
    /// `sha256:` of the rule's source and every module it requires.
    pub digest: String,
    /// The fingerprint of the rule's `Input` and `Output` types: which
    /// contract the decision was made under.
    pub fingerprint: String,
    pub output: O,
}

/// A successful decision, as [`Builder::on_decide`] sees it.
#[derive(Debug)]
pub struct DecideEvent<'a> {
    pub rule: &'a str,
    /// `sha256:` of the rule's source and every module it requires.
    pub digest: &'a str,
    /// The fingerprint of the rule's `Input` and `Output` types.
    pub fingerprint: &'a str,
    /// The input, as the rule received it.
    pub input: &'a Json,
    /// The output, as the rule returned it.
    pub output: &'a Json,
    /// How long the evaluation took, checks included.
    pub duration: Duration,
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
    Embedded {
        root: &'static str,
        sources: &'static [(&'static str, &'static str)],
    },
    Files {
        root: String,
        files: Arc<BTreeMap<String, String>>,
    },
}

impl Source {
    fn root(&self) -> String {
        match self {
            Source::Dir(p) => p.display().to_string().replace('\\', "/"),
            Source::Embedded { root, .. } => root.to_string(),
            Source::Files { root, .. } => root.clone(),
        }
    }
}

/// What a reload did, for [`Builder::on_reload`].
#[derive(Debug)]
pub enum ReloadEvent<'a> {
    /// New rules are serving. `changed` lists the rules that were added or
    /// whose source changed; `removed` the rules that are gone.
    Loaded {
        changed: Vec<RuleSummary>,
        removed: Vec<String>,
    },
    /// The change was refused; the previous rules keep serving.
    Refused(&'a LoadError),
}

type Hook = Arc<dyn Fn(&ReloadEvent<'_>) + Send + Sync>;
type DecideHook = Arc<dyn Fn(&DecideEvent<'_>) + Send + Sync>;

/// Configures and loads an [`Engine`].
#[derive(Clone)]
pub struct Builder {
    source: Option<Source>,
    limits: Limits,
    reload: Option<Duration>,
    expected: Vec<ExpectedRule>,
    on_reload: Option<Hook>,
    on_decide: Option<DecideHook>,
}

impl std::fmt::Debug for Builder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Builder")
            .field("source", &self.source)
            .field("limits", &self.limits)
            .field("reload", &self.reload)
            .field("expected", &self.expected)
            .field("on_reload", &self.on_reload.is_some())
            .field("on_decide", &self.on_decide.is_some())
            .finish()
    }
}

impl Builder {
    /// Load rules from a directory on disk. Combined with [`Builder::reload_every`],
    /// edits to the directory reach a running application without a rebuild.
    pub fn dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.source = Some(Source::Dir(path.into()));
        self
    }

    /// Load rules from sources held in memory, keyed by their path under
    /// `root` (such as `shipment_eligibility.luau`). For embedders that
    /// carry their rules in the binary some other way, such as Go's
    /// `embed.FS`. `root` only labels problems.
    pub fn files(mut self, root: impl Into<String>, files: BTreeMap<String, String>) -> Self {
        self.source = Some(Source::Files {
            root: root.into(),
            files: Arc::new(files),
        });
        self
    }

    /// Refuse to load unless the rule `name` exists and its `Input` and
    /// `Output` types have this fingerprint: the types the caller was built
    /// against. [`Builder::bundle`] does this for every rule in the bundle.
    pub fn expect(mut self, name: impl Into<String>, fingerprint: impl Into<String>) -> Self {
        let name = name.into();
        self.expected.retain(|e| e.name != name);
        self.expected.push(ExpectedRule {
            name,
            fingerprint: fingerprint.into(),
        });
        self
    }

    /// Use the rules compiled into the application by `bree::rules!`: their
    /// embedded sources (unless [`Builder::dir`] is also set) and their types.
    /// Rules whose `Input` or `Output` no longer match are refused, at load
    /// and on every reload.
    pub fn bundle(mut self, bundle: &'static Bundle) -> Self {
        if self.source.is_none() {
            self.source = Some(Source::Embedded {
                root: bundle.root,
                sources: bundle.sources,
            });
        }
        self.expected = bundle
            .rules
            .iter()
            .map(|r| ExpectedRule {
                name: r.name.to_string(),
                fingerprint: r.fingerprint.to_string(),
            })
            .collect();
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

    /// Called after every reload that loads new rules or refuses a change,
    /// whether from the background thread or [`Engine::reload`]. Use it to
    /// log what happened: a refused change otherwise goes unnoticed while
    /// the previous rules keep serving.
    ///
    /// Reloads take turns, and the hook runs before the next one starts, so
    /// it must not call [`Engine::reload`] itself.
    pub fn on_reload(mut self, hook: impl Fn(&ReloadEvent<'_>) + Send + Sync + 'static) -> Self {
        self.on_reload = Some(Arc::new(hook));
        self
    }

    /// Called after every successful decision, on the thread that asked for
    /// it, with the rule, its digest and fingerprint, the input, the output
    /// and how long it took. Use it to keep a decision log. Evaluations that
    /// fail do not call it; they return their error to the caller.
    ///
    /// The hook sees the input and output as they are. Redacting personal
    /// or secret fields before storing them is up to the application. Keep
    /// the hook fast, since the caller waits for it: send slow writes to a
    /// queue or another thread. Without a hook, decisions cost nothing extra.
    pub fn on_decide(mut self, hook: impl Fn(&DecideEvent<'_>) + Send + Sync + 'static) -> Self {
        self.on_decide = Some(Arc::new(hook));
        self
    }

    /// Load the rules, type check them and run their tests. Fails with
    /// every problem found.
    pub fn build(self) -> Result<Engine, LoadError> {
        let source = self
            .source
            .unwrap_or_else(|| Source::Dir(PathBuf::from("rules")));
        let snapshot = load(read(&source), &source, self.limits, &self.expected)?;
        let inner = Inner {
            snapshot: RwLock::new(Arc::new(snapshot)),
            source,
            limits: self.limits,
            expected: self.expected,
            last_reload_error: Mutex::new(None),
            tried: Mutex::new(None),
            reloading: Mutex::new(()),
            on_reload: self.on_reload,
            on_decide: self.on_decide,
        };
        let inner = Arc::new(inner);
        if let (Some(interval), Source::Dir(_)) = (self.reload, &inner.source) {
            watch(
                Arc::downgrade(&inner),
                interval.max(Duration::from_millis(10)),
            )
            .map_err(|e| {
                LoadError(vec![Problem::new(
                    inner.source.root(),
                    format!("could not start the reload thread: {e}"),
                )])
            })?;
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
        f.debug_struct("Engine")
            .field("source", &self.inner.source)
            .field("rules", &self.rules())
            .finish()
    }
}

struct Snapshot {
    rules: Arc<RuleSet>,
    stamp: u64,
}

struct Inner {
    source: Source,
    limits: Limits,
    expected: Vec<ExpectedRule>,
    snapshot: RwLock<Arc<Snapshot>>,
    last_reload_error: Mutex<Option<String>>,
    /// The stamp of the last refused change, so the reload thread does not
    /// check and test the same broken files again every interval.
    tried: Mutex<Option<u64>>,
    /// Held for a whole reload (read, check, swap), so two reloads cannot
    /// overlap and an older read never replaces a newer one.
    reloading: Mutex<()>,
    on_reload: Option<Hook>,
    on_decide: Option<DecideHook>,
}

impl Engine {
    pub fn builder() -> Builder {
        Builder {
            source: None,
            limits: Limits::default(),
            reload: None,
            expected: Vec::new(),
            on_reload: None,
            on_decide: None,
        }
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
        let input = serde_json::to_value(input)
            .map_err(|e| EvalError::new(ErrorCode::InvalidInput, e.to_string()))?;
        self.decide_value::<R>(input)
    }

    /// Like [`Engine::decide`], for input you have as JSON, such as a request
    /// body. The input is checked against the rule's `Input` type; the output
    /// is typed.
    pub fn decide_value<R: Rule>(&self, input: Json) -> Result<Decision<R::Output>, EvalError> {
        let decision = self.evaluate_expecting(R::NAME, Some(R::FINGERPRINT), &input)?;
        let output = serde_json::from_value(decision.output)
            .map_err(|e| EvalError::new(ErrorCode::InvalidOutput, e.to_string()))?;
        Ok(Decision {
            rule: decision.rule,
            digest: decision.digest,
            fingerprint: decision.fingerprint,
            output,
        })
    }

    /// Evaluate a rule by name, refusing with `types_mismatch` unless its
    /// types have the given fingerprint. For callers with generated types in
    /// other languages.
    pub fn evaluate_expecting(
        &self,
        rule: &str,
        fingerprint: Option<&str>,
        input: &Json,
    ) -> Result<Decision<Json>, EvalError> {
        let started = self.inner.on_decide.as_ref().map(|_| Instant::now());
        let snapshot = self.inner.current();
        let info = find(&snapshot, rule)?;
        if let Some(expected) = fingerprint
            && info.fingerprint != expected
        {
            return Err(EvalError::new(
                ErrorCode::TypesMismatch,
                format!(
                    "the caller was built against the types of {rule} with fingerprint {expected}, but the loaded rule has {}; regenerate and rebuild the caller",
                    info.fingerprint
                ),
            ));
        }
        let output = runtime::evaluate(&snapshot.rules, &info, self.inner.limits, input)?;
        if let (Some(hook), Some(started)) = (&self.inner.on_decide, started) {
            hook(&DecideEvent {
                rule: &info.name,
                digest: &info.digest,
                fingerprint: &info.fingerprint,
                input,
                output: &output,
                duration: started.elapsed(),
            });
        }
        Ok(Decision {
            rule: info.name.clone(),
            digest: info.digest.clone(),
            fingerprint: info.fingerprint.clone(),
            output,
        })
    }

    /// Evaluate any rule by name, with JSON in and out.
    pub fn evaluate(&self, rule: &str, input: &Json) -> Result<Decision<Json>, EvalError> {
        self.evaluate_expecting(rule, None, input)
    }

    /// The loaded rules, by name.
    pub fn rules(&self) -> Vec<RuleSummary> {
        self.inner
            .current()
            .rules
            .rules
            .values()
            .map(|r| RuleSummary {
                name: r.name.clone(),
                digest: r.digest.clone(),
                fingerprint: r.fingerprint.clone(),
            })
            .collect()
    }

    /// Everything known about one loaded rule, types included.
    pub fn rule(&self, name: &str) -> Option<Arc<RuleInfo>> {
        self.inner.current().rules.rule(name)
    }

    /// Look for changes now. Returns `Ok(true)` when new rules were loaded.
    /// On failure the current rules stay in place.
    pub fn reload(&self) -> Result<bool, LoadError> {
        self.inner.reload(false)
    }

    /// Why the most recent reload was refused, until one succeeds.
    pub fn last_reload_error(&self) -> Option<String> {
        self.inner
            .last_reload_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn limits(&self) -> Limits {
        self.inner.limits
    }
}

fn find(snapshot: &Snapshot, name: &str) -> Result<Arc<RuleInfo>, EvalError> {
    snapshot
        .rules
        .rule(name)
        .ok_or_else(|| EvalError::new(ErrorCode::RuleNotFound, format!("no rule named {name}")))
}

/// The files a load reads, and a stamp of exactly those files.
struct Read {
    files: Result<BTreeMap<String, String>, Vec<Problem>>,
    stamp: u64,
}

fn read(source: &Source) -> Read {
    match source {
        Source::Dir(dir) => {
            let files = crate::rules::read_dir(dir);
            let stamp = stamp(&files);
            Read { files, stamp }
        }
        Source::Embedded { sources, .. } => Read {
            files: Ok(sources
                .iter()
                .map(|(p, s)| (p.to_string(), s.replace("\r\n", "\n")))
                .collect()),
            stamp: 0,
        },
        Source::Files { files, .. } => Read {
            files: Ok(crate::rules::select((**files).clone())),
            stamp: 0,
        },
    }
}

fn load(
    read: Read,
    source: &Source,
    limits: Limits,
    expected: &[ExpectedRule],
) -> Result<Snapshot, LoadError> {
    let root = source.root();
    let files = read.files.map_err(|p| LoadError::under(&root, p))?;
    let report = check_files(files, limits);
    let rules = report.into_result(&root)?;
    let problems = compare(expected, &rules, &root);
    if !problems.is_empty() {
        return Err(LoadError(problems));
    }
    Ok(Snapshot {
        rules,
        stamp: read.stamp,
    })
}

/// Rules that are missing from `rules`, or whose types differ from what the
/// application expects.
fn compare(expected: &[ExpectedRule], rules: &RuleSet, root: &str) -> Vec<Problem> {
    let mut problems = Vec::new();
    for spec in expected {
        match rules.rule(&spec.name) {
            None => problems.push(Problem::new(
                crate::join(root, &format!("{}.luau", spec.name)),
                "is missing, but this application was built with it; restore it or rebuild the application",
            )),
            Some(r) if r.fingerprint != spec.fingerprint => problems.push(Problem::new(
                crate::join(root, &r.path),
                format!(
                    "changed its Input or Output types since this application was built (fingerprint {} became {}); rebuild the application to use them",
                    spec.fingerprint, r.fingerprint
                ),
            )),
            Some(_) => {}
        }
    }
    problems
}

impl Inner {
    fn current(&self) -> Arc<Snapshot> {
        self.snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// `background` skips a change that was already refused, so a broken
    /// file is checked once rather than every interval; [`Engine::reload`]
    /// always tries again.
    fn reload(&self, background: bool) -> Result<bool, LoadError> {
        if !matches!(self.source, Source::Dir(_)) {
            return Ok(false);
        }
        // One reload at a time, from reading the files to installing them.
        // Otherwise a reload that read the files earlier could finish later
        // and replace newer rules with older ones.
        let _turn = self.reloading.lock().unwrap_or_else(|e| e.into_inner());
        let read = read(&self.source);
        let now = read.stamp;
        let previous = self.current();
        if now == previous.stamp {
            return Ok(false);
        }
        if background && *self.tried.lock().unwrap_or_else(|e| e.into_inner()) == Some(now) {
            return Ok(false);
        }
        match load(read, &self.source, self.limits, &self.expected) {
            Ok(snapshot) => {
                let event = changes(&previous.rules, &snapshot.rules);
                *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(snapshot);
                *self
                    .last_reload_error
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                *self.tried.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if let Some(hook) = &self.on_reload {
                    hook(&event);
                }
                Ok(true)
            }
            Err(error) => {
                *self
                    .last_reload_error
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(error.to_string());
                *self.tried.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
                if let Some(hook) = &self.on_reload {
                    hook(&ReloadEvent::Refused(&error));
                }
                Err(error)
            }
        }
    }
}

fn changes(before: &RuleSet, after: &RuleSet) -> ReloadEvent<'static> {
    let changed = after
        .rules
        .values()
        .filter(|r| {
            before
                .rules
                .get(&r.name)
                .is_none_or(|old| old.digest != r.digest)
        })
        .map(|r| RuleSummary {
            name: r.name.clone(),
            digest: r.digest.clone(),
            fingerprint: r.fingerprint.clone(),
        })
        .collect();
    let removed = before
        .rules
        .keys()
        .filter(|name| !after.rules.contains_key(*name))
        .cloned()
        .collect();
    ReloadEvent::Loaded { changed, removed }
}

/// Check for changes every `interval` until the engine is dropped.
fn watch(inner: Weak<Inner>, interval: Duration) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("bree-reload".into())
        .spawn(move || {
            loop {
                std::thread::sleep(interval);
                let Some(inner) = inner.upgrade() else { break };
                let _ = inner.reload(true);
            }
        })?;
    Ok(())
}

/// A hash of the files a load read, to notice changes. The directory is
/// read the way [`crate::rules::read_dir`] does, so files that are not rules
/// (`.git`, build output, editor files) neither cost anything nor count as
/// changes. Contents, not modification times: an edit within the same
/// timestamp tick, or a checkout that restores old times, still counts.
fn stamp(files: &Result<BTreeMap<String, String>, Vec<Problem>>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match files {
        Ok(files) => files.hash(&mut hasher),
        Err(problems) => problems
            .iter()
            .map(|p| (&p.file, &p.message))
            .collect::<Vec<_>>()
            .hash(&mut hasher),
    }
    hasher.finish()
}

impl CheckReport {
    /// The loaded rules if nothing failed, otherwise every problem and
    /// failed test, with paths under `root`.
    pub fn into_result(self, root: &str) -> Result<Arc<RuleSet>, LoadError> {
        let failed: Vec<Problem> = self
            .tests
            .iter()
            .filter_map(|t| {
                t.failure
                    .as_ref()
                    .map(|f| Problem::at(&t.file, f.line, t.summary()))
            })
            .collect();
        match self.rules {
            Some(rules) if self.problems.is_empty() && failed.is_empty() => Ok(rules),
            _ => Err(LoadError::under(
                root,
                self.problems.into_iter().chain(failed).collect(),
            )),
        }
    }
}
