use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use bree::check::{self, CheckOptions, CheckReport, Severity};
use bree::{codegen, Engine, EngineOptions, Request};
use clap::{Parser, Subcommand, ValueEnum};

/// Bree: business rules in Luau, checked against typed contracts.
#[derive(Parser)]
#[command(name = "bree", version, about)]
struct Cli {
    /// The policy directory (one subdirectory per policy).
    #[arg(long, global = true, env = "BREE_POLICIES", default_value = "policies")]
    policies: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate contracts, generated types, Luau types and fixtures. Exits 1 on any error.
    Check {
        /// Only check this policy.
        #[arg(long)]
        policy: Option<String>,
        /// Only check this revision of `--policy`.
        #[arg(long, requires = "policy")]
        revision: Option<String>,
        #[command(flatten)]
        typecheck: TypecheckArgs,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Regenerate the Luau types module of every contract.
    Gen {
        /// Report stale files and exit 1 instead of writing them.
        #[arg(long)]
        check: bool,
    },
    /// Generate typed Rust or Go bindings for one contract.
    Bindings {
        /// The policy whose contract to generate bindings for.
        #[arg(long)]
        policy: String,
        /// Contract version (default: the newest).
        #[arg(long)]
        contract: Option<u32>,
        #[arg(long, value_enum)]
        lang: Lang,
        /// Go package name.
        #[arg(long, default_value = "contract")]
        package: String,
        /// Write here instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Exit 1 if `--out` is not up to date instead of writing it.
        #[arg(long, requires = "out")]
        check: bool,
    },
    /// Evaluate a policy once and print the decision as JSON.
    Run {
        /// The policy to evaluate.
        policy: String,
        /// Input JSON file, or - for stdin.
        #[arg(long, default_value = "-")]
        input: String,
        /// Evaluate this revision instead of the active one.
        #[arg(long)]
        revision: Option<String>,
        /// Fail with contract_mismatch unless the revision implements this contract version.
        #[arg(long)]
        contract_version: Option<u32>,
    },
    /// Serve the HTTP API.
    Serve {
        #[arg(long, env = "BREE_ADDR", default_value = "127.0.0.1:7171")]
        addr: std::net::SocketAddr,
        /// How often to look for policy changes on disk, in milliseconds (0 turns reloading off).
        #[arg(long, default_value_t = 1000)]
        reload_interval_ms: u64,
    },
    /// Make a revision the active one, after checking it.
    Activate {
        /// The policy to change.
        policy: String,
        /// The revision to make active.
        revision: String,
        /// Allow a revision that implements a different contract version.
        #[arg(long)]
        allow_contract_change: bool,
        #[command(flatten)]
        typecheck: TypecheckArgs,
    },
    /// List loaded policies.
    Policies,
}

#[derive(clap::Args)]
struct TypecheckArgs {
    /// Path to luau-analyze (default: BREE_LUAU_ANALYZE, then PATH).
    #[arg(long, env = "BREE_LUAU_ANALYZE")]
    luau_analyze: Option<PathBuf>,
    /// Skip Luau type checking (reported as a warning).
    #[arg(long)]
    skip_typecheck: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Lang {
    Rust,
    Go,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("bree: {message}");
            ExitCode::from(1)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let root = cli.policies;
    match cli.command {
        Command::Check { policy, revision, typecheck, json } => {
            let options = CheckOptions { luau_analyze: typecheck.luau_analyze, policy, revision, skip_typecheck: typecheck.skip_typecheck };
            let report = check::check(&root, &options);
            if json {
                println!("{}", serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?);
            } else {
                print_report(&report);
            }
            Ok(if report.passed() { ExitCode::SUCCESS } else { ExitCode::from(1) })
        }
        Command::Gen { check } => {
            let changed = bree::generate_types(&root, check).map_err(|e| e.to_string())?;
            for path in &changed {
                println!("{} {}", if check { "stale:" } else { "wrote" }, path.display().to_string().replace('\\', "/"));
            }
            if check && !changed.is_empty() {
                eprintln!("generated types are out of date; run `bree gen`");
                return Ok(ExitCode::from(1));
            }
            if changed.is_empty() {
                println!("generated types are up to date");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Bindings { policy, contract, lang, package, out, check } => {
            let version = match contract {
                Some(v) => v,
                None => newest_contract(&root.join(&policy))?,
            };
            let contract = bree::load_contract(&root, &policy, version).map_err(|e| e.to_string())?;
            let text = match lang {
                Lang::Rust => codegen::rust(&contract),
                Lang::Go => codegen::go(&contract, &package),
            }?;
            match out {
                None => print!("{text}"),
                Some(path) if check => {
                    let current = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
                    if current != text {
                        eprintln!("{} is out of date; run `bree bindings` again", path.display());
                        return Ok(ExitCode::from(1));
                    }
                    println!("{} is up to date", path.display());
                }
                Some(path) => {
                    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                    println!("wrote {}", path.display());
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Run { policy, input, revision, contract_version } => {
            let text = if input == "-" {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
                s
            } else {
                std::fs::read_to_string(&input).map_err(|e| format!("cannot read {input}: {e}"))?
            };
            let input: serde_json::Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(e) => {
                    let error = bree::EvalError::new(bree::ErrorCode::InvalidRequest, format!("the input is not JSON: {e}"));
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "error": error })).map_err(|e| e.to_string())?);
                    return Ok(ExitCode::from(2));
                }
            };
            let engine = Engine::open(&root).map_err(|e| e.to_string())?;
            let request = Request { policy, input, revision, contract_version };
            match engine.evaluate_request(&request) {
                Ok(evaluation) => {
                    println!("{}", serde_json::to_string_pretty(&evaluation).map_err(|e| e.to_string())?);
                    Ok(ExitCode::SUCCESS)
                }
                Err(error) => {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "error": error })).map_err(|e| e.to_string())?);
                    Ok(ExitCode::from(2))
                }
            }
        }
        Command::Serve { addr, reload_interval_ms } => {
            let options = EngineOptions { reload_interval: (reload_interval_ms > 0).then(|| Duration::from_millis(reload_interval_ms)) };
            let engine = Arc::new(Engine::open_with(&root, options).map_err(|e| e.to_string())?);
            for p in engine.policies() {
                eprintln!("bree: loaded {} (revision {}, contract v{})", p.name, p.active_revision, p.contract_version);
            }
            eprintln!("bree: serving {} on http://{addr}/v1", root.display());
            let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            runtime.block_on(bree_server::serve(engine, addr)).map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Activate { policy, revision, allow_contract_change, typecheck } => {
            activate(&root, &policy, &revision, allow_contract_change, typecheck)
        }
        Command::Policies => {
            let engine = Engine::open(&root).map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&engine.policies()).map_err(|e| e.to_string())?);
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn newest_contract(policy_dir: &Path) -> Result<u32, String> {
    std::fs::read_dir(policy_dir.join("contracts"))
        .map_err(|e| format!("cannot read {}: {e}", policy_dir.join("contracts").display()))?
        .filter_map(|e| e.ok())
        .filter_map(|e| bree::contract::parse_version_dir(&e.file_name().to_string_lossy()))
        .max()
        .ok_or_else(|| format!("{} has no contracts", policy_dir.display()))
}

fn activate(root: &Path, policy: &str, revision: &str, allow_contract_change: bool, typecheck: TypecheckArgs) -> Result<ExitCode, String> {
    let mut problems = Vec::new();
    let loaded = bree::policy::load_policy(&root.join(policy), &mut problems)
        .ok_or_else(|| problems.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("\n"))?;
    let Some(target) = loaded.revisions.get(revision) else {
        return Err(format!("policy `{policy}` has no revision `{revision}`"));
    };
    let current = loaded.active();
    if current.id == target.id {
        println!("{policy}: {revision} is already active");
        return Ok(ExitCode::SUCCESS);
    }
    if current.contract_version != target.contract_version && !allow_contract_change {
        return Err(format!(
            "{revision} implements contract v{} but the active revision {} implements v{}. Clients pin a contract version, \
             so this is a breaking change: deploy clients for v{} first, then pass --allow-contract-change",
            target.contract_version, current.id, current.contract_version, target.contract_version
        ));
    }
    let options = CheckOptions { luau_analyze: typecheck.luau_analyze, skip_typecheck: typecheck.skip_typecheck, ..Default::default() };
    let report = check::check_revision(root, policy, revision, &options);
    if !report.passed() {
        print_report(&report);
        return Err(format!("{policy}@{revision} did not pass `bree check`; nothing was activated"));
    }
    bree::policy::write_active_revision(&root.join(policy), revision).map_err(|e| format!("cannot update policy.json: {e}"))?;
    println!("{policy}: {} -> {revision} ({})", current.id, target.digest);
    Ok(ExitCode::SUCCESS)
}

fn print_report(report: &CheckReport) {
    for f in &report.findings {
        let level = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let stage = serde_json::to_value(f.stage).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let scope = match (&f.policy, &f.revision) {
            (Some(p), Some(r)) => format!(" {p}@{r}"),
            (Some(p), None) => format!(" {p}"),
            _ => String::new(),
        };
        let location = match (&f.path, f.line) {
            (Some(p), Some(l)) => format!(" {p}:{l}"),
            (Some(p), None) => format!(" {p}"),
            _ => String::new(),
        };
        println!("{level}[{stage}]{scope}{location}: {}", f.message);
    }
    let errors = report.errors().count();
    println!(
        "checked {} polic{}, {} revision{}: {} fixture{} passed, {} failed; types: {}",
        report.policies.len(),
        if report.policies.len() == 1 { "y" } else { "ies" },
        report.revisions_checked,
        if report.revisions_checked == 1 { "" } else { "s" },
        report.fixtures_passed,
        if report.fixtures_passed == 1 { "" } else { "s" },
        report.fixtures_failed,
        report.typecheck.as_deref().unwrap_or("not run"),
    );
    if errors == 0 {
        println!("ok");
    } else {
        println!("FAILED: {errors} error{}", if errors == 1 { "" } else { "s" });
    }
}
