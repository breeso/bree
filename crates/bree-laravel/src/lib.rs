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

use std::ops::Deref;
use std::time::Duration;

use bree::{Bundle, Engine, EvalError, LoadError, ReloadEvent};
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

impl Bree {
    /// Load the rules. The provider calls this for you.
    pub fn open(bundle: &'static Bundle, config: &BreeConfig) -> Result<Bree, LoadError> {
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
            engine: builder.build()?,
        })
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }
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
}

impl BreeServiceProvider {
    /// `bundle` is the `RULES` that `bree::rules!` generates.
    pub fn new(bundle: &'static Bundle) -> Self {
        BreeServiceProvider { bundle }
    }
}

impl ServiceProvider for BreeServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        let bundle = self.bundle;
        app.singleton(async move |app| {
            let config = app.config().section::<BreeConfig>();
            Bree::open(bundle, config).map_err(|e| laravel::abort_with(500, e.to_string()))
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<Bree>().await?;
        Ok(())
    }
}
