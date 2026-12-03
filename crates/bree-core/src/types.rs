//! What a rule's types mean outside Luau.
//!
//! A rule file declares `export type Input` and `export type Output`. Bree
//! reads those declarations, and every alias they use, into [`Ty`]: the shape
//! inputs are validated against, outputs are converted with, and Rust and Go
//! types are generated from.
//!
//! Only types that have an exact JSON meaning are allowed:
//!
//! | Luau | JSON | Rust |
//! | --- | --- | --- |
//! | `boolean` | `true` / `false` | `bool` |
//! | `number` | any number | `f64` |
//! | `integer` (a Bree alias of `number`) | a whole number, at most 2^53 | `i64` |
//! | `string` | string | `String` |
//! | `"a" \| "b"` | one of those strings | an enum |
//! | `T?` on a field | the field may be missing or `null` | `Option<T>` |
//! | `{ T }` | array | `Vec<T>` |
//! | `{ [string]: T }` | object with any keys | `BTreeMap<String, T>` |
//! | `{ name: T, ... }` | object with exactly those fields | a struct |

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

use luau_syntax::allocator::AstArena;
use luau_syntax::ast::{StatementView, Type, TypeKind};
use luau_syntax::ast_names::AstNameTable;
use luau_syntax::parser::{ParseOptions, parse};
use regex::Regex;
use sha2::{Digest, Sha256};

use crate::Problem;

/// A type that can cross between Luau and the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Boolean,
    Number,
    Integer,
    String,
    /// One of a fixed set of strings, in declaration order.
    Literals(Vec<String>),
    /// May be missing or `null`. Only appears as the type of a field.
    Optional(Box<Ty>),
    Array(Box<Ty>),
    /// `{ [string]: T }`
    Map(Box<Ty>),
    Object(Vec<Field>),
    /// A named type, looked up in [`RuleTypes::named`].
    Named(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
    /// The comment above the field, if any.
    pub doc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedType {
    pub name: String,
    pub ty: Ty,
    pub doc: Option<String>,
}

/// The types of one rule: `Input`, `Output` and every named type they use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleTypes {
    /// Every named type, `Input` and `Output` included.
    pub named: BTreeMap<String, NamedType>,
    /// Named types in the order they were first used, starting with `Input`.
    pub order: Vec<String>,
}

impl RuleTypes {
    pub fn input(&self) -> &Ty {
        &self.named["Input"].ty
    }

    pub fn output(&self) -> &Ty {
        &self.named["Output"].ty
    }

    /// Follow named types until reaching a structural one.
    pub fn resolve<'a>(&'a self, ty: &'a Ty) -> &'a Ty {
        let mut ty = ty;
        let mut hops = 0;
        while let Ty::Named(name) = ty {
            match self.named.get(name) {
                Some(n) if hops < 64 => ty = &n.ty,
                _ => break,
            }
            hops += 1;
        }
        ty
    }

    /// A digest of the shape of `Input` and `Output`: what callers and the rule
    /// must agree on. Renaming a type alias or editing a comment leaves it the
    /// same; adding, removing or retyping a field changes it.
    pub fn fingerprint(&self) -> String {
        let mut text = String::from("input=");
        self.canonical(self.input(), &mut Vec::new(), &mut text);
        text.push_str(";output=");
        self.canonical(self.output(), &mut Vec::new(), &mut text);
        let hash = Sha256::digest(text.as_bytes());
        let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
        hex
    }

    fn canonical(&self, ty: &Ty, stack: &mut Vec<String>, out: &mut String) {
        match ty {
            Ty::Boolean => out.push_str("boolean"),
            Ty::Number => out.push_str("number"),
            Ty::Integer => out.push_str("integer"),
            Ty::String => out.push_str("string"),
            Ty::Literals(values) => {
                let mut values: Vec<&String> = values.iter().collect();
                values.sort();
                let parts: Vec<String> = values.iter().map(|v| format!("{v:?}")).collect();
                out.push_str(&parts.join("|"));
            }
            Ty::Optional(inner) => {
                self.canonical(inner, stack, out);
                out.push('?');
            }
            Ty::Array(inner) => {
                out.push('{');
                self.canonical(inner, stack, out);
                out.push('}');
            }
            Ty::Map(inner) => {
                out.push_str("{[string]:");
                self.canonical(inner, stack, out);
                out.push('}');
            }
            Ty::Object(fields) => {
                let mut fields: Vec<&Field> = fields.iter().collect();
                fields.sort_by(|a, b| a.name.cmp(&b.name));
                out.push('{');
                for f in fields {
                    let _ = write!(out, "{}:", f.name);
                    self.canonical(&f.ty, stack, out);
                    out.push(',');
                }
                out.push('}');
            }
            Ty::Named(name) => {
                if let Some(depth) = stack.iter().position(|n| n == name) {
                    let _ = write!(out, "@{depth}");
                    return;
                }
                stack.push(name.clone());
                if let Some(n) = self.named.get(name) {
                    self.canonical(&n.ty, stack, out);
                }
                stack.pop();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Reading declarations

/// A type expression as written, detached from the parser's arena.
#[derive(Debug, Clone)]
enum Syn {
    Ref {
        prefix: Option<String>,
        name: String,
        generic: bool,
    },
    Table {
        props: Vec<Prop>,
        indexer: Option<(Box<Syn>, Box<Syn>)>,
    },
    Str(String),
    Nil,
    Union(Vec<Syn>),
    Group(Box<Syn>),
    Unsupported(&'static str),
}

#[derive(Debug, Clone)]
struct Prop {
    name: String,
    ty: Syn,
    line: u32,
    doc: Option<String>,
}

#[derive(Debug, Clone)]
struct Alias {
    ty: Syn,
    exported: bool,
    generic: bool,
    line: u32,
    doc: Option<String>,
}

/// The type declarations of one file.
#[derive(Debug, Clone, Default)]
pub(crate) struct Declarations {
    aliases: BTreeMap<String, Alias>,
    /// `local Name = require("./path")`: local name to require path.
    requires: BTreeMap<String, String>,
    /// The comment at the top of the file.
    pub(crate) doc: Option<String>,
}

impl Declarations {
    pub(crate) fn exports(&self, name: &str) -> bool {
        self.aliases.get(name).is_some_and(|a| a.exported)
    }
}

fn require_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?m)^\s*local\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?::[^=\n]*)?=\s*require\s*\(?\s*["']([^"']+)["']"#).unwrap()
    })
}

/// Every module path a file requires, as written.
pub(crate) fn required_paths(source: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"require\s*\(?\s*["']([^"']+)["']"#).unwrap());
    re.captures_iter(source).map(|c| c[1].to_string()).collect()
}

/// Read the type declarations of a file. Files that do not parse yield no
/// declarations; the type checker reports their syntax errors.
pub(crate) fn declarations(source: &str) -> Declarations {
    let lines: Vec<&str> = source.lines().collect();
    let mut decls = Declarations {
        doc: file_doc(&lines),
        ..Default::default()
    };
    for c in require_regex().captures_iter(source) {
        decls.requires.insert(c[1].to_string(), c[2].to_string());
    }

    let arena = AstArena::new();
    let mut names = AstNameTable::new(&arena);
    let Ok(result) = parse(source, &arena, &mut names, ParseOptions::default()) else {
        return decls;
    };
    for statement in result.root.as_slice() {
        if let StatementView::TypeAlias(alias) = statement.view() {
            let name = String::from_utf8_lossy(alias.name.bytes()).to_string();
            let line = statement.location().begin.line;
            decls.aliases.insert(
                name,
                Alias {
                    ty: syn(alias.ty, &lines),
                    exported: alias.exported,
                    generic: !alias.generics.is_empty() || !alias.generic_packs.is_empty(),
                    line: line + 1,
                    doc: doc_above(&lines, line as usize),
                },
            );
        }
    }
    decls
}

fn syn(ty: Type<'_>, lines: &[&str]) -> Syn {
    match ty.kind() {
        TypeKind::Reference {
            prefix,
            name,
            has_parameter_list,
            parameters,
            ..
        } => Syn::Ref {
            prefix: prefix.map(|p| String::from_utf8_lossy(p.bytes()).to_string()),
            name: String::from_utf8_lossy(name.bytes()).to_string(),
            generic: has_parameter_list || !parameters.is_empty(),
        },
        TypeKind::Table { props, indexer } => Syn::Table {
            props: props
                .iter()
                .map(|p| {
                    let line = p.location.begin.line;
                    Prop {
                        name: String::from_utf8_lossy(p.name.bytes()).to_string(),
                        ty: syn(p.ty, lines),
                        line: line + 1,
                        doc: doc_above(lines, line as usize),
                    }
                })
                .collect(),
            indexer: indexer.map(|i| {
                (
                    Box::new(syn(i.index_type, lines)),
                    Box::new(syn(i.result_type, lines)),
                )
            }),
        },
        TypeKind::SingletonString { value } => {
            Syn::Str(String::from_utf8_lossy(value.as_bytes()).to_string())
        }
        TypeKind::Optional => Syn::Nil,
        TypeKind::Union { types } => Syn::Union(types.iter().map(|t| syn(*t, lines)).collect()),
        TypeKind::Group { ty } => Syn::Group(Box::new(syn(ty, lines))),
        TypeKind::Function { .. } => Syn::Unsupported("function"),
        TypeKind::Typeof { .. } => Syn::Unsupported("typeof"),
        TypeKind::SingletonBool { .. } => Syn::Unsupported("boolean literal"),
        TypeKind::Intersection { .. } => Syn::Unsupported("intersection"),
        TypeKind::Error { .. } => Syn::Unsupported("malformed"),
    }
}

/// The comment lines directly above a 0-based line, without the `--`.
fn doc_above(lines: &[&str], line: usize) -> Option<String> {
    let mut collected = Vec::new();
    let mut i = line;
    while i > 0 {
        i -= 1;
        let text = lines[i].trim();
        match text.strip_prefix("--") {
            Some(rest) if !rest.starts_with('!') && !rest.starts_with('[') => {
                collected.push(rest.trim().to_string())
            }
            _ => break,
        }
    }
    collected.reverse();
    let text = collected.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The comment block at the top of a file, after any `--!` directives.
fn file_doc(lines: &[&str]) -> Option<String> {
    let mut collected = Vec::new();
    for line in lines {
        let text = line.trim();
        if text.starts_with("--!") {
            continue;
        }
        match text.strip_prefix("--") {
            Some(rest) if !rest.starts_with('[') => collected.push(rest.trim().to_string()),
            _ if text.is_empty() && collected.is_empty() => continue,
            _ => break,
        }
    }
    let text = collected.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

// ---------------------------------------------------------------------------
// Resolving

/// Resolve the `Input` and `Output` types of the rule at `path`.
pub(crate) fn rule_types(
    path: &str,
    files: &BTreeMap<String, Declarations>,
) -> Result<RuleTypes, Vec<Problem>> {
    let mut r = Resolver {
        files,
        named: BTreeMap::new(),
        origin: BTreeMap::new(),
        order: Vec::new(),
        problems: Vec::new(),
    };
    for name in ["Input", "Output"] {
        let line = files[path].aliases.get(name).map(|a| a.line);
        match r.alias(path, name, line) {
            Ok(_) if matches!(r.named.get(name).map(|n| &n.ty), Some(Ty::Object(_))) => {}
            Ok(_) => r.problems.push(Problem::at(
                path,
                line,
                format!("{name} must be a table type such as {{ field: string }}, so it can be passed as a JSON object"),
            )),
            Err(()) => {}
        }
    }
    if r.problems.is_empty() {
        Ok(RuleTypes {
            named: r.named,
            order: r.order,
        })
    } else {
        Err(r.problems)
    }
}

struct Resolver<'a> {
    files: &'a BTreeMap<String, Declarations>,
    named: BTreeMap<String, NamedType>,
    /// Which file each named type came from.
    origin: BTreeMap<String, String>,
    order: Vec<String>,
    problems: Vec<Problem>,
}

const SUPPORTED: &str = "Bree passes boolean, number, integer, string, string literals (\"a\" | \"b\"), \
optional fields (T?), arrays ({ T }), string-keyed maps ({ [string]: T }) and tables with named fields";

impl Resolver<'_> {
    /// Resolve a type alias by name. Tables and string literal unions keep
    /// their name; anything else (`type Cents = integer`) is used inline.
    fn alias(&mut self, path: &str, name: &str, line: Option<u32>) -> Result<Ty, ()> {
        if let Some(origin) = self.origin.get(name) {
            if origin == path {
                return Ok(Ty::Named(name.to_string()));
            }
            let message = format!(
                "two types named {name} are used, from {origin} and {path}; rename one of them"
            );
            self.problems.push(Problem::at(path, line, message));
            return Err(());
        }
        let Some(alias) = self.files.get(path).and_then(|d| d.aliases.get(name)) else {
            self.problems
                .push(Problem::at(path, line, format!("unknown type {name}")));
            return Err(());
        };
        if alias.generic {
            let message =
                format!("{name} is generic; types passed in or out of a rule must be concrete");
            self.problems
                .push(Problem::at(path, Some(alias.line), message));
            return Err(());
        }
        let alias = alias.clone();
        // Register the name first so recursive types resolve to themselves.
        self.origin.insert(name.to_string(), path.to_string());
        let index = self.order.len();
        self.order.push(name.to_string());
        self.named.insert(
            name.to_string(),
            NamedType {
                name: name.to_string(),
                ty: Ty::Boolean,
                doc: alias.doc.clone(),
            },
        );

        let ty = self.ty(path, &alias.ty, alias.line, false)?;
        if matches!(ty, Ty::Object(_) | Ty::Literals(_)) || name == "Input" || name == "Output" {
            self.named.get_mut(name).unwrap().ty = ty;
            Ok(Ty::Named(name.to_string()))
        } else {
            self.named.remove(name);
            self.origin.remove(name);
            self.order.remove(index);
            Ok(ty)
        }
    }

    fn ty(&mut self, path: &str, syn: &Syn, line: u32, field: bool) -> Result<Ty, ()> {
        match syn {
            Syn::Group(inner) => self.ty(path, inner, line, field),
            Syn::Ref {
                prefix: None,
                name,
                generic,
            } => {
                if *generic {
                    return self.fail(path, line, format!("{name}<...> is generic; types passed in or out of a rule must be concrete"));
                }
                let local = self
                    .files
                    .get(path)
                    .is_some_and(|d| d.aliases.contains_key(name));
                match name.as_str() {
                    _ if local => self.alias(path, name, Some(line)),
                    "boolean" => Ok(Ty::Boolean),
                    "number" => Ok(Ty::Number),
                    "integer" => Ok(Ty::Integer),
                    "string" => Ok(Ty::String),
                    "any" | "unknown" => self.fail(
                        path,
                        line,
                        format!("{name} has no fixed shape. {SUPPORTED}"),
                    ),
                    "nil" => self.fail(path, line, "nil can only appear as T? on a field".into()),
                    other => self.fail(path, line, format!("unknown type {other}")),
                }
            }
            Syn::Ref {
                prefix: Some(prefix),
                name,
                ..
            } => {
                let Some(spec) = self
                    .files
                    .get(path)
                    .and_then(|d| d.requires.get(prefix))
                    .cloned()
                else {
                    return self.fail(path, line, format!("{prefix}.{name}: {prefix} is not a local assigned from require(\"...\")"));
                };
                let target = match crate::runtime::resolve(path, &spec) {
                    Ok(t) => t,
                    Err(e) => return self.fail(path, line, e),
                };
                match self.files.get(&target) {
                    None => self.fail(path, line, format!("{prefix}.{name}: no module {target}")),
                    Some(d) if !d.exports(name) => self.fail(
                        path,
                        line,
                        format!("{target} does not export a type named {name}"),
                    ),
                    Some(_) => self.alias(&target, name, Some(line)),
                }
            }
            Syn::Str(value) => Ok(Ty::Literals(vec![value.clone()])),
            Syn::Nil => self.fail(path, line, "nil can only appear as T? on a field".into()),
            Syn::Union(members) => {
                let optional = members.iter().any(|m| matches!(m, Syn::Nil));
                let rest: Vec<&Syn> = members.iter().filter(|m| !matches!(m, Syn::Nil)).collect();
                let inner = if rest.iter().all(|m| matches!(m, Syn::Str(_))) && !rest.is_empty() {
                    let mut values: Vec<String> = Vec::new();
                    for m in &rest {
                        if let Syn::Str(v) = m
                            && !values.contains(v)
                        {
                            values.push(v.clone());
                        }
                    }
                    Ty::Literals(values)
                } else if rest.len() == 1 {
                    self.ty(path, rest[0], line, false)?
                } else {
                    return self.fail(
                        path,
                        line,
                        format!(
                            "unions can only combine string literals (\"a\" | \"b\"). {SUPPORTED}"
                        ),
                    );
                };
                if !optional {
                    return Ok(inner);
                }
                if !field {
                    return self.fail(
                        path,
                        line,
                        "T? is only allowed on a field of a table".into(),
                    );
                }
                Ok(Ty::Optional(Box::new(inner)))
            }
            Syn::Table {
                props,
                indexer: None,
            } => {
                let mut fields = Vec::new();
                for p in props {
                    let ty = self.ty(path, &p.ty, p.line, true)?;
                    fields.push(Field {
                        name: p.name.clone(),
                        ty,
                        doc: p.doc.clone(),
                    });
                }
                Ok(Ty::Object(fields))
            }
            Syn::Table {
                props,
                indexer: Some((key, value)),
            } => {
                if !props.is_empty() {
                    return self.fail(
                        path,
                        line,
                        "a table type can have named fields or an indexer, not both".into(),
                    );
                }
                let item = self.ty(path, value, line, false)?;
                match &**key {
                    Syn::Ref { prefix: None, name, .. } if name == "number" => Ok(Ty::Array(Box::new(item))),
                    Syn::Ref { prefix: None, name, .. } if name == "string" => Ok(Ty::Map(Box::new(item))),
                    _ => self.fail(path, line, format!("only {{ T }} arrays and {{ [string]: T }} maps are supported. {SUPPORTED}")),
                }
            }
            Syn::Unsupported(what) => self.fail(
                path,
                line,
                format!("{what} types cannot be passed in or out of a rule. {SUPPORTED}"),
            ),
        }
    }

    fn fail(&mut self, path: &str, line: u32, message: String) -> Result<Ty, ()> {
        self.problems.push(Problem::at(path, Some(line), message));
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types(source: &str) -> Result<RuleTypes, Vec<Problem>> {
        let mut files = BTreeMap::new();
        files.insert("rule.luau".to_string(), declarations(source));
        rule_types("rule.luau", &files)
    }

    #[test]
    fn reads_fields_literals_arrays_and_optionals() {
        let t = types(
            "--!strict\n-- A service level.\nexport type Service = \"standard\" | \"express\"\nexport type Input = {\n\t-- Grams.\n\tweight: integer,\n\tservice: Service,\n\tnotes: string?,\n\ttags: { string },\n\tprices: { [string]: number },\n}\nexport type Output = { ok: boolean }\nreturn function(input: Input): Output return { ok = true } end\n",
        )
        .unwrap();
        assert_eq!(t.order, ["Input", "Service", "Output"]);
        assert_eq!(
            t.named["Service"].ty,
            Ty::Literals(vec!["standard".into(), "express".into()])
        );
        assert_eq!(t.named["Service"].doc.as_deref(), Some("A service level."));
        let Ty::Object(fields) = t.input() else {
            panic!()
        };
        assert_eq!(fields[0].ty, Ty::Integer);
        assert_eq!(fields[0].doc.as_deref(), Some("Grams."));
        assert_eq!(fields[1].ty, Ty::Named("Service".into()));
        assert_eq!(fields[2].ty, Ty::Optional(Box::new(Ty::String)));
        assert_eq!(fields[3].ty, Ty::Array(Box::new(Ty::String)));
        assert_eq!(fields[4].ty, Ty::Map(Box::new(Ty::Number)));
    }

    #[test]
    fn scalar_aliases_are_inlined() {
        let t = types("export type Cents = integer\nexport type Input = { total: Cents }\nexport type Output = { free: boolean }\n").unwrap();
        assert!(!t.named.contains_key("Cents"));
        let Ty::Object(fields) = t.input() else {
            panic!()
        };
        assert_eq!(fields[0].ty, Ty::Integer);
    }

    #[test]
    fn rejects_types_without_a_json_meaning() {
        let e = types(
            "export type Input = { f: (number) -> number }\nexport type Output = { ok: boolean }\n",
        )
        .unwrap_err();
        assert!(e[0].message.contains("function types cannot"), "{e:?}");
        let e = types(
            "export type Input = { v: number | string }\nexport type Output = { ok: boolean }\n",
        )
        .unwrap_err();
        assert!(
            e[0].message
                .contains("unions can only combine string literals"),
            "{e:?}"
        );
        let e = types("export type Input = string\nexport type Output = { ok: boolean }\n")
            .unwrap_err();
        assert!(e[0].message.contains("Input must be a table type"), "{e:?}");
    }

    #[test]
    fn fingerprint_ignores_names_comments_and_order() {
        let a = types("export type Input = { a: integer, b: \"x\" | \"y\" }\nexport type Output = { ok: boolean }\n").unwrap();
        let b = types("type Choice = \"y\" | \"x\"\n-- doc\nexport type Input = { b: Choice, a: integer }\nexport type Output = { ok: boolean }\n").unwrap();
        let c = types("export type Input = { a: number, b: \"x\" | \"y\" }\nexport type Output = { ok: boolean }\n").unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_ne!(a.fingerprint(), c.fingerprint());
    }
}
