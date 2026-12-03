//! Bree for Laravel Rust.
//!
//! Register the provider in `src/app.rs`:
//!
//! ```ignore
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(bree_laravel::BreeServiceProvider);
//!     })
//! ```
//!
//! Then take `Inject<Bree>` in a handler. Policies are evaluated in-process by
//! the same engine as `bree check`, `bree run` and `bree serve`; there is no
//! server to run.
//!
//! | Variable | Default | Meaning |
//! | --- | --- | --- |
//! | `BREE_POLICIES` | `policies` | The policy directory |
//! | `BREE_RELOAD_INTERVAL_MS` | `1000` | How often to pick up policy changes on disk; `0` loads once |

use std::sync::Arc;
use std::time::Duration;

use bree::{Contract, Decision, Engine, EngineOptions, EvalError, Evaluation};
use laravel::config::{Config, Env, Section};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoResponse, Json, Response, StatusCode};

/// Bree's settings, read from the environment.
#[derive(Debug, Clone, Section)]
pub struct BreeConfig {
    /// The policy directory.
    #[env("BREE_POLICIES", default = "policies")]
    pub policies: String,
    /// How often to look for policy changes on disk, in milliseconds. `0`
    /// loads the policies once at startup.
    #[env("BREE_RELOAD_INTERVAL_MS", default = 1000)]
    pub reload_interval_ms: u64,
}

/// The service handlers inject: `Inject<Bree>`.
#[derive(Clone)]
pub struct Bree {
    engine: Arc<Engine>,
}

impl Bree {
    /// Load a policy directory. The provider calls this for you.
    pub fn open(config: &BreeConfig) -> Result<Bree, bree::LoadError> {
        let options = EngineOptions {
            reload_interval: (config.reload_interval_ms > 0).then(|| Duration::from_millis(config.reload_interval_ms)),
        };
        Ok(Bree { engine: Arc::new(Engine::open_with(&config.policies, options)?) })
    }

    /// Evaluate with generated bindings, pinned to their contract version.
    pub fn decide<C: Contract>(&self, input: &C::Input) -> Result<Decision<C::Output>, EvalError> {
        self.engine.decide::<C>(input)
    }

    /// Evaluate a request body against the contract, with a typed output.
    pub fn decide_value<C: Contract>(&self, input: serde_json::Value) -> Result<Decision<C::Output>, EvalError> {
        self.engine.decide_value::<C>(input)
    }

    /// Evaluate the active revision of any policy, untyped.
    pub fn evaluate(&self, policy: &str, input: &serde_json::Value) -> Result<Evaluation, EvalError> {
        self.engine.evaluate(policy, input)
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }
}

/// Render a Bree error the way the Bree HTTP API does:
/// `{ "error": { "code", "message", "violations"? } }` with the code's status.
pub fn error_response(error: &EvalError) -> Response {
    let status = StatusCode::from_u16(error.code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(serde_json::json!({ "error": error }))).into_response()
}

/// Registers [`Bree`] as a singleton and refuses to boot if the policy
/// directory does not load.
pub struct BreeServiceProvider;

impl ServiceProvider for BreeServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(async |app| {
            let config = app.config().section::<BreeConfig>();
            Bree::open(&config).map_err(|e| laravel::abort_with(500, e.to_string()))
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<Bree>().await?;
        Ok(())
    }
}
