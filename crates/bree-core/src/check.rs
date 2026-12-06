//! Type checking, in-process, with the Luau type checker from `luau-analysis`.
//!
//! Every file is checked in strict mode, whether or not it says `--!strict`.
//! Rules and modules see Bree's globals (`int`, `invalid`); test files
//! also see `test` and `expect`. Each rule is also checked to return a
//! function from its `Input` to its `Output`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use luau_analysis::frontend::resolver::ModuleInfo;
use luau_analysis::module::Symbol;
use luau_analysis::{
    DefinitionEnvironment, FileResolver, Frontend, FrontendOptions, ModuleName, NullConfigResolver,
    SourceCode, SourceCodeType, TypeCheckLimits,
};
use luau_common::BString;
use luau_config::{Config, Mode};
use luau_syntax::ast::{Expression, ExpressionKind};

use crate::Problem;
use crate::runtime::resolve;

/// The globals every rule and module sees.
pub const DEFINITIONS: &str = include_str!("luau/bree.d.luau");
/// The globals test files see as well.
pub const TEST_DEFINITIONS: &str = include_str!("luau/test.d.luau");
const TEST_ENVIRONMENT: &str = "bree-test";
const SHAPE_PREFIX: &str = "__bree_shape__";

/// Definitions for editors (luau-lsp): everything rules and tests can use.
pub fn editor_definitions() -> String {
    format!("{DEFINITIONS}\n{TEST_DEFINITIONS}")
}

struct Files {
    files: Arc<BTreeMap<String, String>>,
    shapes: BTreeMap<String, String>,
}

impl FileResolver for Files {
    fn read_source(&mut self, name: &ModuleName) -> Option<SourceCode> {
        let key = String::from_utf8_lossy(name.as_ref()).to_string();
        let source = self.files.get(&key).or_else(|| self.shapes.get(&key))?;
        Some(SourceCode {
            source: BString::from(source.as_str()),
            kind: SourceCodeType::Module,
        })
    }

    fn resolve_module(
        &mut self,
        context: Option<&ModuleInfo>,
        expr: Expression<'_>,
        _limits: &TypeCheckLimits,
    ) -> Option<ModuleInfo> {
        let ExpressionKind::String { value, .. } = expr.kind() else {
            return None;
        };
        let spec = String::from_utf8_lossy(value.as_bytes()).to_string();
        let from = context.map(|c| String::from_utf8_lossy(c.name.as_ref()).to_string())?;
        let target = resolve(&from, &spec).ok()?;
        Some(ModuleInfo {
            name: BString::from(target.as_str()),
            optional: false,
        })
    }

    fn environment_for_module(&self, name: &ModuleName) -> Option<BString> {
        AsRef::<[u8]>::as_ref(name)
            .ends_with(b".test.luau")
            .then(|| BString::from(TEST_ENVIRONMENT))
    }
}

/// The virtual module that checks a rule's return type, next to the rule.
fn shape_path(rule: &str) -> String {
    match rule.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/{SHAPE_PREFIX}{file}"),
        None => format!("{SHAPE_PREFIX}{rule}"),
    }
}

/// Type check every file. `rules` are the paths of rule files.
pub(crate) fn type_check(files: &Arc<BTreeMap<String, String>>, rules: &[String]) -> Vec<Problem> {
    let mut shapes = BTreeMap::new();
    for rule in rules {
        let stem = rule
            .rsplit('/')
            .next()
            .unwrap_or(rule)
            .trim_end_matches(".luau");
        shapes.insert(
            shape_path(rule),
            format!("--!strict\nlocal Rule = require(\"./{stem}\")\nlocal _: (Rule.Input) -> Rule.Output = Rule\n"),
        );
    }
    let names: Vec<String> = files
        .keys()
        .cloned()
        .chain(shapes.keys().cloned())
        .collect();

    let mut config = Config::default();
    config.mode = Mode::Strict;
    let mut frontend = Frontend::new(
        Files {
            files: files.clone(),
            shapes,
        },
        NullConfigResolver {
            default_config: config,
        },
        FrontendOptions {
            retain_full_type_graphs: true,
            ..FrontendOptions::default()
        },
    );
    let internal = |what: &str, e: &dyn std::fmt::Display| {
        vec![Problem::new("(type checker)", format!("{what}: {e}"))]
    };
    if let Err(e) = frontend.register_builtin_globals(DefinitionEnvironment::Globals) {
        return internal("could not start", &e);
    }
    // The runtime does not install these, so a rule that uses one should
    // not type check: it would only fail when it runs.
    {
        let mut globals = frontend.global_types_mut(DefinitionEnvironment::Globals);
        let scope = globals.global_scope();
        let bindings = &mut globals.scopes_mut().get_mut(scope).bindings;
        for name in crate::runtime::REMOVED_GLOBALS {
            bindings.remove(&Symbol::global_name(name));
        }
    }
    let globals = frontend.global_scope(DefinitionEnvironment::Globals);
    match frontend.load_definition_file(globals, DEFINITIONS, "@bree", false) {
        Ok(r) if r.success => {}
        Ok(_) => return internal("could not load Bree's definitions", &"rejected"),
        Err(e) => return internal("could not load Bree's definitions", &e),
    }
    let tests = frontend.add_environment(TEST_ENVIRONMENT);
    match frontend.load_definition_file(tests, TEST_DEFINITIONS, "@bree-test", false) {
        Ok(r) if r.success => {}
        Ok(_) => return internal("could not load Bree's test definitions", &"rejected"),
        Err(e) => return internal("could not load Bree's test definitions", &e),
    }

    let mut seen = BTreeSet::new();
    let mut lines = BTreeSet::new();
    let mut problems = Vec::new();
    for name in &names {
        let module = BString::from(name.as_str());
        let result = match frontend.check(&module, None) {
            Ok(r) => r,
            Err(e) => {
                problems.push(Problem::new(name, format!("the type checker failed: {e}")));
                continue;
            }
        };
        for error in &result.errors {
            let owner = String::from_utf8_lossy(error.module_name.as_ref()).to_string();
            let line = error.location.begin.line + 1;
            let message = frontend
                .semantic_model(&error.module_name)
                .map(|m| String::from_utf8_lossy(m.error_message(error).as_ref()).to_string())
                .unwrap_or_else(|| "type error".into());
            let message = if message == "Unknown type 'integer'" {
                format!("{message}; Bree's whole-number type is int")
            } else {
                message
            };
            if !seen.insert((owner.clone(), line, message.clone())) {
                continue;
            }
            // A mistake such as a misspelled field makes the expression's
            // type `unknown`, and the checker then reports that too. The
            // first error on the line is the one to fix.
            if message.contains("'unknown'") && !lines.insert((owner.clone(), line)) {
                continue;
            }
            lines.insert((owner.clone(), line));
            match owner.split_once(SHAPE_PREFIX) {
                Some((dir, file)) => {
                    let rule = format!("{dir}{file}");
                    problems.push(Problem::new(
                        rule,
                        format!("must return a function that takes Input and returns Output, such as `return function(input: Input): Output ... end` ({message})"),
                    ));
                }
                None => problems.push(Problem::at(&owner, Some(line), message)),
            }
        }
    }
    problems
}
