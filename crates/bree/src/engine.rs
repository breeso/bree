use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::error::{ErrorCode, EvalError};
use crate::policy::{self, Policy};
use crate::{runtime, LoadError};

/// A typed contract, implemented by the bindings `bree bindings --lang rust`
/// generates. Use it with [`Engine::decide`].
pub trait Contract {
    const POLICY: &'static str;
    const VERSION: u32;
    type Input: Serialize;
    type Output: serde::de::DeserializeOwned;
}

/// One evaluation request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub policy: String,
    pub input: Json,
    /// Evaluate this revision instead of the active one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Fail with `contract_mismatch` unless the evaluated revision implements
    /// this contract version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_version: Option<u32>,
}

impl Request {
    pub fn new(policy: impl Into<String>, input: Json) -> Self {
        Request { policy: policy.into(), input, revision: None, contract_version: None }
    }
}

/// A decision: the policy's output plus exactly what produced it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evaluation {
    pub policy: String,
    pub contract_version: u32,
    pub revision: String,
    pub revision_digest: String,
    pub output: Json,
}

/// A decision with a typed output, from [`Engine::decide`].
#[derive(Debug, Clone, PartialEq)]
pub struct Decision<O> {
    pub output: O,
    pub policy: String,
    pub contract_version: u32,
    pub revision: String,
    pub revision_digest: String,
}

/// A loaded policy, as listed by [`Engine::policies`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicySummary {
    pub name: String,
    pub active_revision: String,
    pub active_revision_digest: String,
    pub contract_version: u32,
    pub revisions: Vec<String>,
    pub contract_versions: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct EngineOptions {
    /// Look for changes on disk this often, on a background thread, and load
    /// them if they are valid. `None` loads once.
    pub reload_interval: Option<Duration>,
}

struct Snapshot {
    policies: BTreeMap<String, Arc<Policy>>,
    fingerprint: u64,
}

struct Inner {
    root: PathBuf,
    snapshot: RwLock<Arc<Snapshot>>,
    last_reload_error: Mutex<Option<String>>,
}

/// Evaluates policies from a policy directory. The CLI, the HTTP server and
/// the Laravel Rust integration all evaluate through this type.
///
/// With a reload interval, a background thread watches the directory, so an
/// evaluation never waits on a disk scan. The thread stops when the engine is
/// dropped.
pub struct Engine {
    inner: Arc<Inner>,
}

impl Engine {
    /// Load every policy under `root`, once.
    pub fn open(root: impl AsRef<Path>) -> Result<Engine, LoadError> {
        Self::open_with(root, EngineOptions::default())
    }

    /// Load every policy under `root`. With a reload interval, a policy change
    /// on disk (such as `bree activate`) takes effect without a restart.
    pub fn open_with(root: impl AsRef<Path>, options: EngineOptions) -> Result<Engine, LoadError> {
        let root = root.as_ref().to_path_buf();
        let fingerprint = fingerprint(&root);
        let policies = policy::load_all(&root).map_err(LoadError)?;
        let inner = Arc::new(Inner {
            root,
            snapshot: RwLock::new(Arc::new(Snapshot { policies, fingerprint })),
            last_reload_error: Mutex::new(None),
        });
        if let Some(interval) = options.reload_interval {
            watch(Arc::downgrade(&inner), interval.max(Duration::from_millis(10))).map_err(|e| {
                LoadError(vec![crate::Problem {
                    path: inner.root.clone(),
                    line: None,
                    message: format!("could not start the policy reload thread: {e}"),
                }])
            })?;
        }
        Ok(Engine { inner })
    }

    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// Reload from disk if anything changed. Returns whether a new set of
    /// policies was loaded. If the new files do not load, the engine keeps
    /// serving the policies it already has and returns the problems.
    pub fn reload(&self) -> Result<bool, LoadError> {
        self.inner.reload()
    }

    /// Why the most recent reload was rejected, if it was.
    pub fn last_reload_error(&self) -> Option<String> {
        self.inner.last_reload_error.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn current(&self) -> Arc<Snapshot> {
        self.inner.current()
    }

    pub fn policies(&self) -> Vec<PolicySummary> {
        self.current().policies.values().map(|p| summarize(p)).collect()
    }

    pub fn policy(&self, name: &str) -> Option<PolicySummary> {
        self.current().policies.get(name).map(|p| summarize(p))
    }

    /// Evaluate the active revision of `policy`.
    pub fn evaluate(&self, policy: &str, input: &Json) -> Result<Evaluation, EvalError> {
        self.evaluate_request(&Request::new(policy, input.clone()))
    }

    pub fn evaluate_request(&self, request: &Request) -> Result<Evaluation, EvalError> {
        let snapshot = self.current();
        let Some(policy) = snapshot.policies.get(&request.policy) else {
            return Err(EvalError::new(ErrorCode::PolicyNotFound, format!("no policy named `{}` is loaded", request.policy)));
        };
        let revision = match &request.revision {
            None => policy.active().clone(),
            Some(id) => match policy.revisions.get(id) {
                Some(r) => r.clone(),
                None => {
                    return Err(EvalError::new(
                        ErrorCode::RevisionNotFound,
                        format!("policy `{}` has no revision `{id}`", policy.name),
                    ));
                }
            },
        };
        if let Some(wanted) = request.contract_version {
            if wanted != revision.contract_version {
                return Err(EvalError::new(
                    ErrorCode::ContractMismatch,
                    format!(
                        "the caller expects contract version {wanted}, but revision {} of `{}` implements version {}",
                        revision.id, policy.name, revision.contract_version
                    ),
                ));
            }
        }
        let contract = &policy.contracts[&revision.contract_version];
        let output = runtime::evaluate(&revision, contract, policy.limits, &request.input)?;
        Ok(Evaluation {
            policy: policy.name.clone(),
            contract_version: revision.contract_version,
            revision: revision.id.clone(),
            revision_digest: revision.digest.clone(),
            output,
        })
    }

    /// Evaluate with generated Rust bindings. The contract version is pinned
    /// to the one the bindings were generated from.
    pub fn decide<C: Contract>(&self, input: &C::Input) -> Result<Decision<C::Output>, EvalError> {
        let input = serde_json::to_value(input)
            .map_err(|e| EvalError::new(ErrorCode::InvalidRequest, format!("could not serialize the input: {e}")))?;
        self.decide_value::<C>(input)
    }

    /// Like [`Engine::decide`], for input that has not been parsed yet, such
    /// as a request body. The contract validates it, so malformed input comes
    /// back as `invalid_input` with every violation listed.
    pub fn decide_value<C: Contract>(&self, input: Json) -> Result<Decision<C::Output>, EvalError> {
        let request = Request { policy: C::POLICY.to_string(), input, revision: None, contract_version: Some(C::VERSION) };
        let evaluation = self.evaluate_request(&request)?;
        let output = serde_json::from_value(evaluation.output).map_err(|e| {
            EvalError::new(ErrorCode::InvalidOutput, format!("the output does not match the generated bindings: {e}"))
        })?;
        Ok(Decision {
            output,
            policy: evaluation.policy,
            contract_version: evaluation.contract_version,
            revision: evaluation.revision,
            revision_digest: evaluation.revision_digest,
        })
    }
}

impl Inner {
    fn current(&self) -> Arc<Snapshot> {
        self.snapshot.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn reload(&self) -> Result<bool, LoadError> {
        let current = fingerprint(&self.root);
        if current == self.current().fingerprint {
            return Ok(false);
        }
        match policy::load_all(&self.root) {
            Ok(policies) => {
                *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(Snapshot { policies, fingerprint: current });
                *self.last_reload_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
                Ok(true)
            }
            Err(problems) => {
                let error = LoadError(problems);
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

fn summarize(p: &Policy) -> PolicySummary {
    PolicySummary {
        name: p.name.clone(),
        active_revision: p.active_revision.clone(),
        active_revision_digest: p.active().digest.clone(),
        contract_version: p.active().contract_version,
        revisions: p.revisions.keys().cloned().collect(),
        contract_versions: p.contracts.keys().copied().collect(),
    }
}

/// A cheap summary of every file under the policy directory, used to notice
/// changes without re-reading file contents.
fn fingerprint(root: &Path) -> u64 {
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
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .hash(hasher);
        }
    }
}
