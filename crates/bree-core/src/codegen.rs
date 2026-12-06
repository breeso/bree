//! Generated code for applications: Rust (for `bree::rules!`) and Go.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use crate::Problem;
use crate::rules::{RuleInfo, RuleSet};
use crate::types::{RuleTypes, Ty};

/// `service_limits` -> `ServiceLimits`.
pub fn pascal(s: &str) -> String {
    let mut out = String::new();
    for part in s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|p| !p.is_empty())
    {
        // An all-caps word is an acronym: `CA` -> `Ca`, `USD` -> `Usd`.
        let rest_lower = part.chars().all(|c| !c.is_ascii_lowercase());
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            if rest_lower {
                out.push_str(&chars.as_str().to_ascii_lowercase())
            } else {
                out.push_str(chars.as_str())
            }
        }
    }
    if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert(0, 'V');
    }
    if out.is_empty() { "Value".into() } else { out }
}

/// `orderTotal` -> `order_total`.
fn snake(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            if prev_lower {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = false;
        } else if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        } else {
            out.push('_');
            prev_lower = false;
        }
    }
    if out.chars().next().is_none_or(|c| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

/// The name of an array's items: `service_limits` -> `ServiceLimit`,
/// `boxes` -> `Box`, `categories` -> `Category`. A name that does not look
/// plural gets `Item`: `data` -> `DataItem`.
fn singular(name: &str) -> String {
    let name = pascal(name);
    let stem = |suffix: &str| name[..name.len() - suffix.len()].to_string();
    if name.len() > 4 && name.ends_with("ies") {
        return format!("{}y", stem("ies"));
    }
    for suffix in ["sses", "shes", "ches", "xes", "zes"] {
        if name.len() > suffix.len() + 1 && name.ends_with(suffix) {
            return stem("es");
        }
    }
    if name.len() > 3 && name.ends_with('s') && !name.ends_with("ss") && !name.ends_with("us") {
        return stem("s");
    }
    format!("{name}Item")
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for",
    "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
    "async", "await", "dyn", "gen", "try", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield",
];

fn rust_ident(name: &str) -> String {
    if name == "self" || name == "Self" || name == "super" || name == "crate" {
        format!("{name}_")
    } else if RUST_KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_string()
    }
}

/// A type definition in generated code.
#[derive(Debug, Clone)]
enum Def {
    Struct {
        name: String,
        doc: Option<String>,
        fields: Vec<DefField>,
    },
    Enum {
        name: String,
        doc: Option<String>,
        values: Vec<String>,
    },
}

#[derive(Debug, Clone)]
struct DefField {
    /// The JSON (and Luau) name.
    name: String,
    ty: Ty,
    doc: Option<String>,
}

/// Every type a rule's generated code needs, named: aliases keep their names,
/// inline tables and literal unions are named after where they appear.
struct Defs {
    defs: Vec<Def>,
    taken: BTreeSet<String>,
}

impl Defs {
    /// `reserved` are names the generated code uses for itself, which inline
    /// types must not take.
    fn build(types: &RuleTypes, reserved: &[&str]) -> Defs {
        let mut d = Defs {
            defs: Vec::new(),
            taken: types
                .named
                .keys()
                .cloned()
                .chain(reserved.iter().map(|r| r.to_string()))
                .collect(),
        };
        for name in &types.order {
            let named = &types.named[name];
            d.define(name, named.doc.clone(), &named.ty);
        }
        d
    }

    fn define(&mut self, name: &str, doc: Option<String>, ty: &Ty) {
        match ty {
            Ty::Object(fields) => {
                let index = self.defs.len();
                self.defs.push(Def::Struct {
                    name: name.to_string(),
                    doc,
                    fields: Vec::new(),
                });
                let mut out = Vec::new();
                for f in fields {
                    let ty = self.name_inline(name, &f.name, &f.ty);
                    out.push(DefField {
                        name: f.name.clone(),
                        ty,
                        doc: f.doc.clone(),
                    });
                }
                if let Def::Struct { fields, .. } = &mut self.defs[index] {
                    *fields = out;
                }
            }
            Ty::Literals(values) => self.defs.push(Def::Enum {
                name: name.to_string(),
                doc,
                values: values.clone(),
            }),
            _ => {}
        }
    }

    /// A free name: `candidate` if unused, else prefixed with the parent,
    /// else numbered.
    fn fresh(&mut self, candidate: &str, parent: &str) -> String {
        let mut name = candidate.to_string();
        if self.taken.contains(&name) {
            name = format!("{parent}{candidate}");
        }
        let base = name.clone();
        let mut n = 2;
        while self.taken.contains(&name) {
            name = format!("{base}{n}");
            n += 1;
        }
        self.taken.insert(name.clone());
        name
    }

    /// Replace inline tables and literal unions with named types, named after
    /// the field they appear in: `address: { ... }` becomes `Address`, and the
    /// items of `service_limits: { { ... } }` become `ServiceLimit`.
    fn name_inline(&mut self, parent: &str, field: &str, ty: &Ty) -> Ty {
        match ty {
            Ty::Object(_) | Ty::Literals(_) => {
                let name = self.fresh(&pascal(field), parent);
                self.define(&name, None, ty);
                Ty::Named(name)
            }
            Ty::Optional(inner) => Ty::Optional(Box::new(self.name_inline(parent, field, inner))),
            Ty::Array(inner) => {
                let item = match &**inner {
                    Ty::Object(_) | Ty::Literals(_) => {
                        let name = self.fresh(&singular(field), parent);
                        self.define(&name, None, inner);
                        Ty::Named(name)
                    }
                    other => self.name_inline(parent, field, other),
                };
                Ty::Array(Box::new(item))
            }
            Ty::Map(inner) => Ty::Map(Box::new(self.name_inline(
                parent,
                &format!("{field}_value"),
                inner,
            ))),
            other => other.clone(),
        }
    }
}

fn rust_type(ty: &Ty, own: &str) -> String {
    match ty {
        Ty::Boolean => "bool".into(),
        Ty::Number => "f64".into(),
        Ty::Integer => "i64".into(),
        Ty::String => "::std::string::String".into(),
        Ty::Literals(_) | Ty::Object(_) => "::bree::serde_json::Value".into(),
        Ty::Optional(inner) => format!("::core::option::Option<{}>", rust_type(inner, own)),
        Ty::Array(inner) => format!("::std::vec::Vec<{}>", rust_type(inner, "")),
        Ty::Map(inner) => format!(
            "::std::collections::BTreeMap<::std::string::String, {}>",
            rust_type(inner, "")
        ),
        Ty::Named(n) if n == own => format!("::std::boxed::Box<{n}>"),
        Ty::Named(n) => n.clone(),
    }
}

fn rust_doc(out: &mut String, indent: &str, doc: &Option<String>) {
    if let Some(doc) = doc {
        for line in doc.lines() {
            let _ = writeln!(out, "{indent}#[doc = {:?}]", format!(" {line}"));
        }
    }
}

fn rust_variant(value: &str) -> String {
    pascal(value)
}

/// Names the Rust for each rule declares besides the rule's own types.
const RUST_RESERVED: &[&str] = &["Rule"];

/// The Rust items for one rule: its types, `Rule` and `decide`. `modules`
/// are the rules in folders under this one, which become modules beside
/// these items.
fn rust_rule(
    rule: &RuleInfo,
    modules: &[&String],
    indent: &str,
    out: &mut String,
) -> Result<(), String> {
    for name in rule.types.named.keys() {
        if RUST_RESERVED.contains(&name.as_str()) {
            return Err(format!(
                "declares a type named {name}, but the Rust Bree generates for each rule has its own {name}; rename the type"
            ));
        }
        if modules.contains(&name) {
            return Err(format!(
                "declares a type named {name}, but the rule {}/{name} becomes a Rust module of that name beside it; rename the type",
                rule.name
            ));
        }
    }
    let defs = Defs::build(&rule.types, RUST_RESERVED);
    for def in &defs.defs {
        match def {
            Def::Struct { name, doc, fields } => {
                rust_doc(out, indent, doc);
                let _ = writeln!(
                    out,
                    "{indent}#[derive(Debug, Clone, PartialEq, ::bree::serde::Serialize, ::bree::serde::Deserialize)]"
                );
                let _ = writeln!(
                    out,
                    "{indent}#[serde(crate = \"::bree::serde\", deny_unknown_fields)]"
                );
                let _ = writeln!(out, "{indent}pub struct {name} {{");
                let mut used = BTreeSet::new();
                for f in fields {
                    rust_doc(out, &format!("{indent}    "), &f.doc);
                    let mut ident = snake(&f.name);
                    while !used.insert(ident.clone()) {
                        ident.push('_');
                    }
                    if ident != f.name {
                        let _ = writeln!(out, "{indent}    #[serde(rename = {:?})]", f.name);
                    }
                    if matches!(f.ty, Ty::Optional(_)) {
                        let _ = writeln!(
                            out,
                            "{indent}    #[serde(default, skip_serializing_if = \"::core::option::Option::is_none\")]"
                        );
                    }
                    let _ = writeln!(
                        out,
                        "{indent}    pub {}: {},",
                        rust_ident(&ident),
                        rust_type(&f.ty, name)
                    );
                }
                let _ = writeln!(out, "{indent}}}\n");
            }
            Def::Enum { name, doc, values } => {
                rust_doc(out, indent, doc);
                let _ = writeln!(
                    out,
                    "{indent}#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, ::bree::serde::Serialize, ::bree::serde::Deserialize)]"
                );
                let _ = writeln!(out, "{indent}#[serde(crate = \"::bree::serde\")]");
                let _ = writeln!(out, "{indent}pub enum {name} {{");
                let mut variants = BTreeSet::new();
                for v in values {
                    let variant = rust_variant(v);
                    if !variants.insert(variant.clone()) {
                        return Err(format!(
                            "the values of {name} map to the same Rust name {variant}; rename one of them"
                        ));
                    }
                    let _ = writeln!(out, "{indent}    #[serde(rename = {v:?})]");
                    let _ = writeln!(out, "{indent}    {variant},");
                }
                let _ = writeln!(out, "{indent}}}\n");
                let _ = writeln!(out, "{indent}impl {name} {{");
                let _ = writeln!(
                    out,
                    "{indent}    /// The value as it appears in Luau and JSON."
                );
                let _ = writeln!(
                    out,
                    "{indent}    pub const fn as_str(&self) -> &'static str {{"
                );
                let _ = writeln!(out, "{indent}        match self {{");
                for v in values {
                    let _ = writeln!(
                        out,
                        "{indent}            {name}::{} => {v:?},",
                        rust_variant(v)
                    );
                }
                let _ = writeln!(out, "{indent}        }}\n{indent}    }}\n{indent}}}\n");
                let _ = writeln!(out, "{indent}impl ::core::fmt::Display for {name} {{");
                let _ = writeln!(
                    out,
                    "{indent}    fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {{"
                );
                let _ = writeln!(
                    out,
                    "{indent}        f.write_str(self.as_str())\n{indent}    }}\n{indent}}}\n"
                );
            }
        }
    }
    let _ = writeln!(
        out,
        "{indent}/// `{}`, for [`Engine::decide`](::bree::Engine::decide).",
        rule.name
    );
    let _ = writeln!(out, "{indent}#[derive(Debug, Clone, Copy, PartialEq, Eq)]");
    let _ = writeln!(out, "{indent}pub struct Rule;\n");
    let _ = writeln!(out, "{indent}impl ::bree::Rule for Rule {{");
    let _ = writeln!(
        out,
        "{indent}    const NAME: &'static str = {:?};",
        rule.name
    );
    let _ = writeln!(
        out,
        "{indent}    const FINGERPRINT: &'static str = {:?};",
        rule.fingerprint
    );
    let _ = writeln!(out, "{indent}    type Input = Input;");
    let _ = writeln!(out, "{indent}    type Output = Output;");
    let _ = writeln!(out, "{indent}}}\n");
    let _ = writeln!(out, "{indent}/// Evaluate `{}`.", rule.name);
    let _ = writeln!(
        out,
        "{indent}pub fn decide(engine: &::bree::Engine, input: &Input) -> ::core::result::Result<::bree::Decision<Output>, ::bree::EvalError> {{"
    );
    let _ = writeln!(out, "{indent}    engine.decide::<Rule>(input)");
    let _ = writeln!(out, "{indent}}}");
    Ok(())
}

#[derive(Default)]
struct Tree {
    rule: Option<Arc<RuleInfo>>,
    children: BTreeMap<String, Tree>,
}

/// How generated Rust embeds the rule sources.
pub enum Embed<'a> {
    /// `include_str!` from this absolute directory, so the crate rebuilds
    /// when a rule file changes. What `bree::rules!` uses.
    Include(&'a str),
    /// String literals.
    Inline,
}

/// Generate the Rust for every rule in a set: one module per rule, with its
/// types, a `Rule` type and a `decide` function, then `RULES`, the
/// [`Bundle`](crate::Bundle) of sources and fingerprints.
pub fn rust(rules: &RuleSet, root: &str, embed: Embed<'_>) -> Result<String, Vec<Problem>> {
    let mut tree = Tree::default();
    for rule in rules.rules.values() {
        let mut node = &mut tree;
        for part in rule.name.split('/') {
            node = node.children.entry(part.to_string()).or_default();
        }
        node.rule = Some(rule.clone());
    }
    let mut out = String::new();
    let mut problems = Vec::new();
    emit(&tree, "", &mut out, &mut problems, root);

    let _ = writeln!(
        out,
        "/// The rule sources compiled into this application, and the types each was built with."
    );
    let _ = writeln!(out, "pub static RULES: ::bree::Bundle = ::bree::Bundle {{");
    let _ = writeln!(out, "    root: {root:?},");
    let _ = writeln!(out, "    sources: &[");
    for (path, source) in rules.files.iter() {
        match embed {
            Embed::Include(dir) => {
                let _ = writeln!(
                    out,
                    "        ({path:?}, ::core::include_str!({:?})),",
                    format!("{dir}/{path}")
                );
            }
            Embed::Inline => {
                let _ = writeln!(out, "        ({path:?}, {source:?}),");
            }
        }
    }
    let _ = writeln!(out, "    ],");
    let _ = writeln!(out, "    rules: &[");
    for rule in rules.rules.values() {
        let _ = writeln!(
            out,
            "        ::bree::RuleSpec {{ name: {:?}, fingerprint: {:?} }},",
            rule.name, rule.fingerprint
        );
    }
    let _ = writeln!(out, "    ],");
    let _ = writeln!(out, "}};");
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems)
    }
}

fn emit(node: &Tree, indent: &str, out: &mut String, problems: &mut Vec<Problem>, root: &str) {
    for (name, child) in &node.children {
        if let Some(rule) = &child.rule {
            let doc = rule
                .doc
                .clone()
                .or_else(|| Some(format!("The `{}` rule.", rule.name)));
            rust_doc(out, indent, &doc);
        }
        let _ = writeln!(out, "{indent}pub mod {} {{", rust_ident(name));
        let inner = format!("{indent}    ");
        let modules: Vec<&String> = child.children.keys().collect();
        if let Some(rule) = &child.rule
            && let Err(e) = rust_rule(rule, &modules, &inner, out)
        {
            problems.push(Problem::new(crate::join(root, &rule.path), e));
        }
        emit(child, &inner, out, problems, root);
        let _ = writeln!(out, "{indent}}}\n");
    }
}

/// Words Go spells in capitals: `order_id` -> `OrderID`.
const GO_INITIALISMS: &[&str] = &[
    "api", "ascii", "cpu", "css", "dns", "eof", "guid", "html", "http", "https", "id", "ip",
    "json", "lhs", "qps", "ram", "rhs", "rpc", "sku", "sla", "smtp", "sql", "ssh", "tcp", "tls",
    "ttl", "udp", "ui", "uid", "uri", "url", "utf8", "uuid", "vat", "vm", "xml",
];

/// `order_id` -> `OrderID`, `service_limits` -> `ServiceLimits`. A word
/// already in capitals stays that way, as Go spells initialisms: `"CA"` ->
/// `CA`, `"USD"` -> `USD`.
fn go_name(s: &str) -> String {
    let mut out = String::new();
    for part in s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|p| !p.is_empty())
    {
        let lower = part.to_ascii_lowercase();
        let capitals = part.len() > 1
            && part.chars().any(|c| c.is_ascii_uppercase())
            && !part.chars().any(|c| c.is_ascii_lowercase());
        if capitals || GO_INITIALISMS.contains(&lower.as_str()) {
            out.push_str(&lower.to_ascii_uppercase());
        } else {
            out.push_str(&pascal(part));
        }
    }
    if out.chars().next().is_none_or(|c| !c.is_ascii_alphabetic()) {
        out.insert(0, 'V');
    }
    out
}

/// Hands out names unique within the generated package.
struct GoNames {
    taken: BTreeSet<String>,
}

impl GoNames {
    /// Every name is free except `Rules`, the bundle the file declares.
    fn new() -> GoNames {
        GoNames {
            taken: BTreeSet::from(["Rules".to_string()]),
        }
    }

    /// The name of a rule's `bree.Rule` value: its name, or with `Rule`
    /// after it when that is taken, as `Rules` is for `rules.luau`.
    fn claim_rule(&mut self, name: String) -> String {
        if self.taken.contains(&name) {
            self.claim(format!("{name}Rule"))
        } else {
            self.claim(name)
        }
    }

    fn claim(&mut self, name: String) -> String {
        let mut unique = name.clone();
        let mut n = 2;
        while !self.taken.insert(unique.clone()) {
            unique = format!("{name}{n}");
            n += 1;
        }
        unique
    }
}

fn go_doc(out: &mut String, indent: &str, doc: &Option<String>) {
    if let Some(doc) = doc {
        for line in doc.lines() {
            if line.is_empty() {
                let _ = writeln!(out, "{indent}//");
            } else {
                let _ = writeln!(out, "{indent}// {line}");
            }
        }
    }
}

fn go_type(ty: &Ty, names: &BTreeMap<String, String>) -> String {
    match ty {
        Ty::Boolean => "bool".into(),
        Ty::Number => "float64".into(),
        Ty::Integer => "int64".into(),
        Ty::String => "string".into(),
        Ty::Literals(_) | Ty::Object(_) => "any".into(),
        Ty::Optional(inner) => match &**inner {
            // Slices and maps already have a nil.
            Ty::Array(_) | Ty::Map(_) => go_type(inner, names),
            other => format!("*{}", go_type(other, names)),
        },
        Ty::Array(inner) => format!("[]{}", go_type(inner, names)),
        Ty::Map(inner) => format!("map[string]{}", go_type(inner, names)),
        Ty::Named(n) => names.get(n).cloned().unwrap_or_else(|| n.clone()),
    }
}

/// Generate a Go file for every rule in a set, in package `package`: each
/// rule's types (prefixed with the rule's name, so rules never collide), a
/// `bree.Rule` value to evaluate it with, and `Rules`, the `bree.Bundle` of
/// embedded sources and fingerprints. `root` is the rules directory relative
/// to the generated file, `.` when the rules sit in the package directory.
pub fn go(rules: &RuleSet, package: &str, root: &str) -> String {
    let mut body = String::new();
    let mut names = GoNames::new();
    let mut needs_json = false;
    let mut specs = Vec::new();

    for rule in rules.rules.values() {
        let prefix = go_name(&rule.name);
        let defs = Defs::build(&rule.types, &[]);
        let local: BTreeMap<String, String> = defs
            .defs
            .iter()
            .map(|d| {
                let name = match d {
                    Def::Struct { name, .. } | Def::Enum { name, .. } => name,
                };
                (
                    name.clone(),
                    names.claim(format!("{prefix}{}", go_name(name))),
                )
            })
            .collect();
        let value = names.claim_rule(prefix.clone());
        let (input, output) = (&local["Input"], &local["Output"]);

        let _ = writeln!(
            body,
            "// {value} evaluates rule {:?} ({}).",
            rule.name,
            crate::join(root, &rule.path)
        );
        go_doc(&mut body, "", &rule.doc.as_ref().map(|d| format!("\n{d}")));
        let _ = writeln!(
            body,
            "var {value} = bree.Rule[{input}, {output}]{{Name: {:?}, Fingerprint: {:?}}}\n",
            rule.name, rule.fingerprint
        );
        specs.push((rule.name.clone(), rule.fingerprint.clone()));

        for def in &defs.defs {
            match def {
                Def::Struct { name, doc, fields } => {
                    let go = &local[name];
                    go_doc(&mut body, "", doc);
                    let _ = writeln!(body, "type {go} struct {{");
                    let mut used = BTreeSet::new();
                    let mut never_nil = Vec::new();
                    for f in fields {
                        go_doc(&mut body, "\t", &f.doc);
                        let mut field = go_name(&f.name);
                        while !used.insert(field.clone()) {
                            field.push('_');
                        }
                        let optional = matches!(f.ty, Ty::Optional(_));
                        let tag = if optional {
                            format!("{},omitempty", f.name)
                        } else {
                            f.name.clone()
                        };
                        let ty = go_type(&f.ty, &local);
                        let _ = writeln!(body, "\t{field} {ty} `json:{:?}`", tag);
                        if !optional && matches!(f.ty, Ty::Array(_) | Ty::Map(_)) {
                            never_nil.push((field, ty));
                        }
                    }
                    let _ = writeln!(body, "}}\n");
                    if !never_nil.is_empty() {
                        // A nil slice or map would encode as null, which the
                        // rule's types reject; send it as empty instead.
                        needs_json = true;
                        let _ = writeln!(
                            body,
                            "// MarshalJSON encodes nil slices and maps as empty ones, as the rule expects."
                        );
                        let _ = writeln!(body, "func (v {go}) MarshalJSON() ([]byte, error) {{");
                        let _ = writeln!(body, "\ttype plain {go}");
                        for (field, ty) in &never_nil {
                            let _ = writeln!(
                                body,
                                "\tif v.{field} == nil {{\n\t\tv.{field} = {ty}{{}}\n\t}}"
                            );
                        }
                        let _ = writeln!(body, "\treturn json.Marshal(plain(v))\n}}\n");
                    }
                }
                Def::Enum { name, doc, values } => {
                    let go = &local[name];
                    go_doc(&mut body, "", doc);
                    let _ = writeln!(body, "type {go} string\n");
                    let _ = writeln!(body, "const (");
                    for v in values {
                        let constant = names.claim(format!("{go}{}", go_name(v)));
                        let _ = writeln!(body, "\t{constant} {go} = {v:?}");
                    }
                    let _ = writeln!(body, ")\n");
                }
            }
        }
    }

    let mut out = String::new();
    let _ = writeln!(out, "// Code generated by bree-gen. DO NOT EDIT.\n");
    let _ = writeln!(out, "package {package}\n");
    let _ = writeln!(out, "import (\n\t\"embed\"");
    if needs_json {
        let _ = writeln!(out, "\t\"encoding/json\"");
    }
    let _ = writeln!(out, "\n\t\"github.com/breeso/bree-go\"\n)\n");
    // Each file by name, so the rules can sit in the package directory
    // itself, beside the Go that uses them.
    for path in rules.files.keys() {
        let _ = writeln!(out, "//go:embed {:?}", crate::join(root, path));
    }
    let _ = writeln!(out, "var files embed.FS\n");
    let _ = writeln!(
        out,
        "// Rules holds the rule sources embedded in this binary and the types"
    );
    let _ = writeln!(
        out,
        "// this file was generated from. Pass it to bree.Open."
    );
    let _ = writeln!(
        out,
        "var Rules = bree.Bundle{{\n\tRoot:  {root:?},\n\tFiles: files,\n\tRules: []bree.RuleSpec{{"
    );
    for (name, fingerprint) in &specs {
        let _ = writeln!(out, "\t\t{{Name: {name:?}, Fingerprint: {fingerprint:?}}},");
    }
    let _ = writeln!(out, "\t}},\n}}\n");
    out.push_str(&body);
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(pascal("service_limits"), "ServiceLimits");
        assert_eq!(pascal("2-day"), "V2Day");
        assert_eq!(pascal("CA"), "Ca");
        assert_eq!(pascal("orderTotal"), "OrderTotal");
        assert_eq!(snake("orderTotal"), "order_total");
        assert_eq!(snake("weight_grams"), "weight_grams");
        assert_eq!(singular("service_limits"), "ServiceLimit");
        assert_eq!(singular("boxes"), "Box");
        assert_eq!(singular("categories"), "Category");
        assert_eq!(singular("data"), "DataItem");
        assert_eq!(rust_ident("type"), "r#type");
        assert_eq!(go_name("order_id"), "OrderID");
        assert_eq!(go_name("billing/refunds"), "BillingRefunds");
        assert_eq!(go_name("2-day"), "V2Day");
        assert_eq!(go_name("api_url"), "APIURL");
        assert_eq!(go_name("CA"), "CA");
        assert_eq!(go_name("USD_rate"), "USDRate");
        assert_eq!(go_name("A"), "A");
        assert_eq!(go_name("changed_mind"), "ChangedMind");
    }

    fn load(files: &[(&str, &str)]) -> Arc<RuleSet> {
        crate::rules::load(
            files
                .iter()
                .map(|(p, s)| (p.to_string(), s.to_string()))
                .collect(),
        )
        .unwrap()
    }

    const RULE_FIELD: &str = "export type Input = { rule: { name: string } }\nexport type Output = { ok: boolean }\nreturn function(input: Input): Output return { ok = true } end\n";

    #[test]
    fn generated_rust_keeps_its_own_names_free() {
        // A field named `rule` holding a table would become `struct Rule`,
        // beside the generated `Rule`.
        let code = rust(&load(&[("check.luau", RULE_FIELD)]), "rules", Embed::Inline).unwrap();
        assert!(code.contains("pub struct InputRule {"), "{code}");
        assert!(code.contains("pub rule: InputRule,"), "{code}");
        assert_eq!(code.matches("pub struct Rule;").count(), 1);

        // A type the rule names itself cannot be renamed: it is refused.
        let named = "export type Rule = { name: string }\nexport type Input = { rule: Rule }\nexport type Output = { ok: boolean }\nreturn function(input: Input): Output return { ok = true } end\n";
        let problems = rust(&load(&[("check.luau", named)]), "rules", Embed::Inline).unwrap_err();
        assert_eq!(
            problems[0].to_string(),
            "rules/check.luau: declares a type named Rule, but the Rust Bree generates for each rule has its own Rule; rename the type"
        );

        // So is a type named like a rule in the folder beside it.
        let parent = "export type refunds = { n: number }\nexport type Input = { r: refunds }\nexport type Output = { ok: boolean }\nreturn function(input: Input): Output return { ok = true } end\n";
        let problems = rust(
            &load(&[
                ("billing.luau", parent),
                ("billing/refunds.luau", RULE_FIELD),
            ]),
            "rules",
            Embed::Inline,
        )
        .unwrap_err();
        assert!(
            problems[0]
                .to_string()
                .contains("the rule billing/refunds becomes a Rust module of that name"),
            "{:?}",
            problems
        );
    }

    #[test]
    fn a_rule_named_rules_does_not_take_the_bundle_name_in_go() {
        let plain = "export type Input = { n: number }
export type Output = { ok: boolean }
return function(input: Input): Output return { ok = true } end
";
        let code = go(&load(&[("rules.luau", plain)]), "rules", ".");
        assert!(code.contains("var Rules = bree.Bundle{"), "{code}");
        assert!(
            code.contains("var RulesRule = bree.Rule[RulesInput, RulesOutput]"),
            "{code}"
        );
        assert_eq!(code.matches("var Rules ").count(), 1);
    }
}
