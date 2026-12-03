//! The `bree::rules!` macro. Use it through the `bree` crate.

use std::path::{Path, PathBuf};

use bree_core::codegen::{self, Embed};
use bree_core::{Limits, LoadError, Problem};
use proc_macro::{Delimiter, TokenStream, TokenTree};

/// Check a rules directory when the crate compiles, and generate its types.
///
/// ```ignore
/// mod rules {
///     bree::rules!("rules");
/// }
/// ```
///
/// The path is relative to the crate's `Cargo.toml`. At compile time the
/// macro type checks every rule, module and test in strict mode and runs
/// every test. Any type error or failed test is a compile error.
///
/// For each rule it generates a module with Rust types for the rule's
/// `Input` and `Output` (and every type they use), a `Rule` type for
/// [`Engine::decide`](bree::Engine::decide), and a `decide` function. It
/// also generates `RULES`, the rule sources embedded in the binary.
///
/// The crate rebuilds when a rule file changes. To also rebuild when a file
/// is added, add a `build.rs` with
/// `fn main() { println!("cargo::rerun-if-changed=rules"); }`.
#[proc_macro]
pub fn rules(input: TokenStream) -> TokenStream {
    let rel = match literal(input) {
        Ok(rel) => rel,
        Err(message) => return error(&message),
    };
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let root = manifest.join(&rel);
    let root_abs = root.canonicalize().unwrap_or(root.clone());
    let root_text = strip_verbatim(&root_abs);

    let report = bree_core::check_dir(&root, Limits::default());
    // Read every file so the crate rebuilds when one changes, even when
    // the rules fail to check.
    let mut out = String::new();
    if let Ok(files) = bree_core::rules::read_dir(&root) {
        for path in files.keys() {
            out.push_str(&format!(
                "const _: &str = ::core::include_str!({:?});\n",
                format!("{root_text}/{path}")
            ));
        }
    }

    let rules = match report.into_result(&rel) {
        Ok(rules) => rules,
        Err(LoadError(problems)) => {
            for p in problems {
                out.push_str(&format!("::core::compile_error!({:?});\n", p.to_string()));
            }
            return out
                .parse()
                .unwrap_or_else(|_| error("bree::rules!: could not report the problems"));
        }
    };
    match codegen::rust(&rules, &rel, Embed::Include(&root_text)) {
        Ok(code) => {
            out.push_str(&code);
            out.parse().unwrap_or_else(|e| {
                error(&format!("bree::rules!: generated code does not parse: {e}"))
            })
        }
        Err(problems) => {
            let text: Vec<String> = problems.iter().map(Problem::to_string).collect();
            error(&text.join("\n"))
        }
    }
}

fn literal(input: TokenStream) -> Result<String, String> {
    let usage = "expected a path to the rules directory: bree::rules!(\"rules\")";
    let mut tokens = input.into_iter();
    let token = match tokens.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::None => {
            g.stream().into_iter().next()
        }
        other => other,
    };
    let Some(TokenTree::Literal(lit)) = token else {
        return Err(usage.into());
    };
    if tokens.next().is_some() {
        return Err(usage.into());
    }
    let text = lit.to_string();
    let inner = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .ok_or(usage)?;
    if inner.contains('\\') {
        return Err("write the rules path with forward slashes and no escapes".into());
    }
    Ok(inner.trim_end_matches('/').to_string())
}

/// `\\?\C:\x` -> `C:/x`, for `include_str!`.
fn strip_verbatim(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\")
        .unwrap_or(&text)
        .replace('\\', "/")
}

fn error(message: &str) -> TokenStream {
    format!("::core::compile_error!({message:?});")
        .parse()
        .unwrap_or_default()
}
