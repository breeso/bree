use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use bree::{CheckReport, Engine, Limits};
use clap::{Parser, Subcommand};

/// Bree: business rules in Luau, type checked and tested before they run.
#[derive(Parser)]
#[command(name = "bree", version, about)]
struct Cli {
    /// The rules directory.
    #[arg(long, global = true, env = "BREE_RULES", default_value = "rules")]
    rules: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Type check every rule, module and test, then run the tests. Exits 1 on any failure.
    Check {
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Evaluate a rule once and print the decision as JSON. Exits 2 if the rule makes no decision.
    Run {
        /// The rule to evaluate, such as shipment_eligibility.
        rule: String,
        /// A JSON file with the input. Reads standard input when left out.
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// Serve the HTTP API, picking up changes to the rules as they pass their checks.
    Serve {
        #[arg(long, env = "BREE_ADDR", default_value = "127.0.0.1:7171")]
        addr: std::net::SocketAddr,
        /// How often to look for changes to the rules, in milliseconds. 0 loads them once.
        #[arg(long, default_value_t = 1000)]
        reload_ms: u64,
    },
    /// Start a rules directory: an example rule, its tests, and type definitions for your editor.
    Init,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(1)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let root = cli.rules;
    match cli.command {
        Command::Check { json } => {
            let report = bree::check_dir(&root, Limits::default());
            if json {
                print_json(&report, &root);
            } else {
                print_report(&report, &root);
            }
            Ok(if report.ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }
        Command::Run { rule, input } => {
            let text = match &input {
                Some(path) => std::fs::read_to_string(path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?,
                None => {
                    let mut s = String::new();
                    std::io::stdin()
                        .read_to_string(&mut s)
                        .map_err(|e| format!("cannot read standard input: {e}"))?;
                    s
                }
            };
            let engine = Engine::open(&root).map_err(|e| e.to_string())?;
            let result = serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|e| {
                    bree::EvalError::new(
                        bree::ErrorCode::InvalidRequest,
                        format!("the input is not JSON: {e}"),
                    )
                })
                .and_then(|input| engine.evaluate(&rule, &input));
            match result {
                Ok(decision) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&decision).unwrap_or_default()
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(error) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({ "error": error }))
                            .unwrap_or_default()
                    );
                    Ok(ExitCode::from(2))
                }
            }
        }
        Command::Serve { addr, reload_ms } => {
            let mut builder = Engine::builder().dir(&root);
            if reload_ms > 0 {
                builder = builder
                    .reload_every(Duration::from_millis(reload_ms))
                    .on_reload(|event| match event {
                        bree::ReloadEvent::Loaded { changed, removed } => {
                            for rule in changed {
                                eprintln!("loaded  {} ({})", rule.name, rule.digest);
                            }
                            for name in removed {
                                eprintln!("removed {name}");
                            }
                        }
                        bree::ReloadEvent::Refused(error) => {
                            eprintln!("kept the previous rules because {error}")
                        }
                    });
            }
            let engine = builder.build().map_err(|e| e.to_string())?;
            let names: Vec<String> = engine.rules().into_iter().map(|r| r.name).collect();
            eprintln!(
                "bree {} serving {} rule{} from {} on http://{addr}",
                bree::VERSION,
                names.len(),
                plural(names.len()),
                shown(&root)
            );
            let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            runtime
                .block_on(bree_server::serve(engine, addr))
                .map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Init => init(&root),
    }
}

fn shown(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn print_report(report: &CheckReport, root: &Path) {
    let root = shown(root);
    for p in &report.problems {
        let p = bree::LoadError::under(&root, vec![p.clone()]).0.remove(0);
        println!("{p}");
    }
    let Some(rules) = &report.rules else {
        let n = report.problems.len();
        println!("\n{n} problem{}", plural(n));
        return;
    };

    // Tests by file, failures first in place.
    let mut by_file: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for t in &report.tests {
        let entry = by_file.entry(t.file.as_str()).or_default();
        match &t.failure {
            None => entry.0 += 1,
            Some(f) => {
                entry.1 += 1;
                let at = match f.line {
                    Some(line) => format!("{}:{line}", bree::join(&root, &t.file)),
                    None => bree::join(&root, &t.file),
                };
                println!("{at}: {}", t.summary());
            }
        }
    }
    if report.tests.iter().any(|t| !t.passed()) {
        println!();
    }

    let width = rules.rules.keys().map(|n| n.len()).max().unwrap_or(0);
    for name in rules.rules.keys() {
        let file = format!("{name}.test.luau");
        let status = match by_file.get(file.as_str()) {
            None => "no tests".to_string(),
            Some((passed, 0)) => format!("{passed} test{} passed", plural(*passed)),
            Some((passed, failed)) => format!("{failed} of {} tests failed", passed + failed),
        };
        let mark = match by_file.get(file.as_str()) {
            Some((_, failed)) if *failed > 0 => "FAIL",
            _ => "ok  ",
        };
        println!("{mark} {name:<width$}  {status}");
    }
    for (file, (passed, failed)) in &by_file {
        let rule = file.trim_end_matches(".test.luau");
        if !rules.rules.contains_key(rule) {
            let mark = if *failed > 0 { "FAIL" } else { "ok  " };
            println!("{mark} {file:<width$}  {passed} passed, {failed} failed");
        }
    }

    let passed = report.tests.iter().filter(|t| t.passed()).count();
    let failed = report.tests.len() - passed;
    let n = rules.rules.len();
    if failed == 0 {
        println!(
            "\n{n} rule{}, {passed} test{} passed",
            plural(n),
            plural(passed)
        );
    } else {
        println!(
            "\n{n} rule{}: {passed} test{} passed, {failed} failed",
            plural(n),
            plural(passed)
        );
    }
}

fn print_json(report: &CheckReport, root: &Path) {
    let root = shown(root);
    let rules: Vec<serde_json::Value> = report
        .rules
        .iter()
        .flat_map(|r| r.rules.values())
        .map(|r| serde_json::json!({ "name": r.name, "file": bree::join(&root, &r.path), "digest": r.digest, "fingerprint": r.fingerprint }))
        .collect();
    let problems = bree::LoadError::under(&root, report.problems.clone()).0;
    let tests: Vec<serde_json::Value> = report
        .tests
        .iter()
        .map(|t| {
            serde_json::json!({
                "file": bree::join(&root, &t.file),
                "name": t.name,
                "passed": t.passed(),
                "failure": t.failure,
            })
        })
        .collect();
    let out = serde_json::json!({ "ok": report.ok(), "rules": rules, "problems": problems, "tests": tests });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
}

const EXAMPLE_RULE: &str = r#"--!strict
-- Whether an order ships free.

export type Country = "CA" | "US"

export type Input = {
	-- The order total before tax, in cents.
	order_total_cents: integer,
	country: Country,
}

export type Output = {
	free: boolean,
}

local THRESHOLD_CENTS = { CA = 7500, US = 5000 }

return function(input: Input): Output
	if input.order_total_cents < 0 then
		invalid("order_total_cents", "must not be negative")
	end
	return { free = input.order_total_cents >= THRESHOLD_CENTS[input.country] }
end
"#;

const EXAMPLE_TEST: &str = r#"--!strict
local free_shipping = require("./free_shipping")

test("US orders ship free from $50", function()
	expect(free_shipping({ order_total_cents = 5000, country = "US" })).toEqual({ free = true })
end)

test("Canadian orders under $75 pay for shipping", function()
	expect(free_shipping({ order_total_cents = 7499, country = "CA" }).free).toBe(false)
end)

test("a negative total is rejected", function()
	expect(function()
		free_shipping({ order_total_cents = -1, country = "US" })
	end).toBeInvalid("order_total_cents")
end)
"#;

fn init(root: &Path) -> Result<ExitCode, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", shown(root)))?;
    let definitions = bree::check::editor_definitions();
    let mut files: Vec<(&str, &str)> = vec![("bree.d.luau", definitions.as_str())];
    let has_rules = std::fs::read_dir(root)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .any(|e| e.path().extension().is_some_and(|x| x == "luau"))
        })
        .unwrap_or(false);
    if !has_rules {
        files.push(("free_shipping.luau", EXAMPLE_RULE));
        files.push(("free_shipping.test.luau", EXAMPLE_TEST));
    }
    for (name, text) in files {
        let path = root.join(name);
        let existed = path.exists();
        if existed && name != "bree.d.luau" {
            println!("kept    {}", shown(&path));
            continue;
        }
        std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", shown(&path)))?;
        println!(
            "{} {}",
            if existed { "updated" } else { "wrote  " },
            shown(&path)
        );
    }
    println!("\nNext: bree check");
    Ok(ExitCode::SUCCESS)
}
