//! Bree for Laravel Rust.
//!
//! Compile your rules into the application with `bree::rules!`, register the
//! provider in `src/app.rs`, and take `Inject<Bree>` in a handler:
//!
//! ```ignore
//! pub mod rules {
//!     bree::rules!("rules");
//! }
//!
//! Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(bree_laravel::BreeServiceProvider::new(&rules::RULES));
//!     })
//! ```
//!
//! Rules evaluate in-process, in a sandbox, with no server to run. By default
//! the application uses the rules compiled into it. Set `BREE_RULES` to a
//! directory to load the rules from disk instead and pick up edits while the
//! application runs: a change is used once it type checks, passes its tests
//! and keeps the `Input` and `Output` types the application was built with.
//!
//! | Variable | Default | Meaning |
//! | --- | --- | --- |
//! | `BREE_RULES` | (empty) | A rules directory to load and watch. Empty uses the compiled-in rules. |
//! | `BREE_RELOAD_INTERVAL_MS` | `1000` | How often to look for changes in `BREE_RULES`. `0` loads once. |
//!
//! A decision runs Luau on the thread that asks for it. Most rules take a
//! fraction of a millisecond, so handlers call them directly. For a rule
//! that can run long, [`Bree::decide_async`] moves the evaluation to the
//! blocking pool so it does not hold up the handler's async worker.

use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use bree::{Builder, Bundle, Decision, Engine, EvalError, LoadError, ReloadEvent, Rule};
use laravel::config::{Config, Env, Section};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoResponse, Json, Response, StatusCode};

/// Bree's settings, read from the environment.
#[derive(Debug, Clone, Section)]
pub struct BreeConfig {
    /// A rules directory to load and watch. Empty uses the rules compiled in.
    #[env("BREE_RULES", default = "")]
    pub rules: String,
    /// How often to look for changes in `rules`, in milliseconds. `0` loads
    /// the rules once.
    #[env("BREE_RELOAD_INTERVAL_MS", default = 1000)]
    pub reload_interval_ms: u64,
}

/// The service handlers inject: `Inject<Bree>`. Derefs to [`bree::Engine`],
/// so the generated `decide` functions and [`Engine::decide`] take it as is.
#[derive(Clone, Debug)]
pub struct Bree {
    engine: Engine,
}

/// A change to the engine's [`Builder`], for [`BreeServiceProvider::configure`].
type Configure = Arc<dyn Fn(Builder) -> Builder + Send + Sync>;

impl Bree {
    /// Load the rules. The provider calls this for you.
    pub fn open(bundle: &'static Bundle, config: &BreeConfig) -> Result<Bree, LoadError> {
        Bree::open_with(bundle, config, |builder| builder)
    }

    /// Load the rules, letting `configure` change the [`Builder`] after
    /// the settings are applied: to add [`Builder::on_decide`], or set
    /// [`Builder::limits`].
    pub fn open_with(
        bundle: &'static Bundle,
        config: &BreeConfig,
        configure: impl FnOnce(Builder) -> Builder,
    ) -> Result<Bree, LoadError> {
        let mut builder = Engine::builder().bundle(bundle);
        if !config.rules.is_empty() {
            builder = builder.dir(&config.rules);
            if config.reload_interval_ms > 0 {
                builder = builder
                    .reload_every(Duration::from_millis(config.reload_interval_ms))
                    .on_reload(log_reload);
            }
        }
        Ok(Bree {
            engine: configure(builder).build()?,
        })
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// [`Engine::decide`] on the blocking pool, through
    /// `laravel::task::spawn_blocking`, so a long evaluation does not hold
    /// up the async worker that awaits it. Use it for rules that can run
    /// long, such as ones that loop over large inputs, or when a burst of
    /// requests would otherwise keep every worker busy evaluating. A short
    /// rule is quicker called directly, without the hand-off.
    ///
    /// Takes the input by value, since it moves to another thread. Call it
    /// inside the application (a handler, job or command): it needs the
    /// application's context, which it carries to the evaluation together
    /// with the tracing span.
    pub async fn decide_async<R>(&self, input: R::Input) -> Result<Decision<R::Output>, EvalError>
    where
        R: Rule + 'static,
        R::Input: Send + 'static,
        R::Output: Send + 'static,
    {
        let engine = self.engine.clone();
        blocking(move || engine.decide::<R>(&input)).await
    }

    /// [`Engine::decide_value`] on the blocking pool, as
    /// [`Bree::decide_async`] does it: JSON in, such as a request body, and
    /// typed output.
    pub async fn decide_value_async<R>(
        &self,
        input: serde_json::Value,
    ) -> Result<Decision<R::Output>, EvalError>
    where
        R: Rule + 'static,
        R::Output: Send + 'static,
    {
        let engine = self.engine.clone();
        blocking(move || engine.decide_value::<R>(input)).await
    }

    /// [`Engine::evaluate`] on the blocking pool, as [`Bree::decide_async`]
    /// does it: any rule by name, with JSON in and out.
    pub async fn evaluate_async(
        &self,
        rule: impl Into<String>,
        input: serde_json::Value,
    ) -> Result<Decision<serde_json::Value>, EvalError> {
        let engine = self.engine.clone();
        let rule = rule.into();
        blocking(move || engine.evaluate(&rule, &input)).await
    }
}

async fn blocking<T: Send + 'static>(
    evaluate: impl FnOnce() -> Result<T, EvalError> + Send + 'static,
) -> Result<T, EvalError> {
    laravel::task::spawn_blocking(evaluate)
        .await
        .unwrap_or_else(|e| {
            Err(EvalError::new(
                bree::ErrorCode::RuleError,
                format!("the evaluation panicked: {e}"),
            ))
        })
}

/// A refused change goes to the log as a warning with every problem, so an
/// edit that is not being picked up says why.
fn log_reload(event: &ReloadEvent<'_>) {
    match event {
        ReloadEvent::Loaded { changed, removed } => {
            for rule in changed {
                tracing::info!(rule = %rule.name, digest = %rule.digest, "bree: loaded {}", rule.name);
            }
            for name in removed {
                tracing::info!(rule = %name, "bree: removed {name}");
            }
        }
        ReloadEvent::Refused(error) => {
            tracing::warn!("bree: kept the previous rules because {error}");
        }
    }
}

impl Deref for Bree {
    type Target = Engine;

    fn deref(&self) -> &Engine {
        &self.engine
    }
}

/// Render a Bree error the way `bree serve` does:
/// `{ "error": { "code", "message", "violations"? } }` with the code's status,
/// such as 422 for `invalid_input`.
pub fn error_response(error: &EvalError) -> Response {
    let status =
        StatusCode::from_u16(error.code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(serde_json::json!({ "error": error }))).into_response()
}

/// Registers [`Bree`] as a singleton. The application refuses to boot if the
/// rules do not type check, fail a test, or no longer match the types it was
/// built with.
pub struct BreeServiceProvider {
    bundle: &'static Bundle,
    configure: Option<Configure>,
}

impl BreeServiceProvider {
    /// `bundle` is the `RULES` that `bree::rules!` generates.
    pub fn new(bundle: &'static Bundle) -> Self {
        BreeServiceProvider {
            bundle,
            configure: None,
        }
    }

    /// Change the engine's [`Builder`] before it loads, after the settings
    /// from the environment are applied. For example, to keep a decision
    /// log:
    ///
    /// ```ignore
    /// BreeServiceProvider::new(&rules::RULES).configure(|builder| {
    ///     builder.on_decide(|d| {
    ///         tracing::info!(rule = d.rule, digest = d.digest, fingerprint = d.fingerprint, "decided");
    ///     })
    /// })
    /// ```
    pub fn configure(
        mut self,
        configure: impl Fn(Builder) -> Builder + Send + Sync + 'static,
    ) -> Self {
        self.configure = Some(Arc::new(configure));
        self
    }
}

impl ServiceProvider for BreeServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        let bundle = self.bundle;
        let configure = self.configure.clone();
        app.singleton(move |app| {
            let configure = configure.clone();
            async move {
                let config = app.config().section::<BreeConfig>();
                Bree::open_with(bundle, config, |builder| match &configure {
                    Some(configure) => configure(builder),
                    None => builder,
                })
                .map_err(|e| laravel::abort_with(500, e.to_string()))
            }
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<Bree>().await?;
        Ok(())
    }
}
