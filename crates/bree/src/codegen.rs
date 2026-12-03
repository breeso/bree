//! Generate Luau types and Rust/Go bindings from a contract.
//!
//! All three generators share one naming pass, so `ServiceLimit` in Luau is
//! `ServiceLimit` in Rust and Go too. Objects and string enums become named
//! types: the root schemas are `Input` and `Output`, a schema with a `title`
//! takes its title, and anything else is named after where it appears.

use std::fmt::Write as _;

use crate::contract::Contract;
use crate::schema::{Kind, ObjectSchema, Schema};

#[derive(Debug, Clone, PartialEq)]
enum TypeRef {
    Named(String),
    Array(Box<TypeRef>),
    String,
    Integer,
    Number,
    Boolean,
}

#[derive(Debug, Clone)]
struct Field {
    name: String,
    ty: TypeRef,
    optional: bool,
    description: Option<String>,
}

#[derive(Debug, Clone)]
enum Def {
    Object { name: String, description: Option<String>, fields: Vec<Field>, closed: bool },
    Enum { name: String, description: Option<String>, values: Vec<String> },
}

impl Def {
    fn name(&self) -> &str {
        match self {
            Def::Object { name, .. } | Def::Enum { name, .. } => name,
        }
    }

    /// Structural identity, used to merge identical types that share a name.
    fn signature(&self) -> String {
        match self {
            Def::Object { fields, closed, .. } => {
                let mut s = format!("object closed={closed}");
                for f in fields {
                    let _ = write!(s, ";{}:{:?}:{}", f.name, f.ty, f.optional);
                }
                s
            }
            Def::Enum { values, .. } => format!("enum {}", values.join("|")),
        }
    }
}

/// The named types of one contract (its input and output together).
pub struct TypeTable {
    defs: Vec<Def>,
}

impl TypeTable {
    pub fn build(contract: &Contract) -> Result<TypeTable, String> {
        let mut table = TypeTable { defs: Vec::new() };
        table.walk(&contract.input, "Input", true)?;
        table.walk(&contract.output, "Output", true)?;
        Ok(table)
    }

    fn walk(&mut self, schema: &Schema, suggested: &str, root: bool) -> Result<TypeRef, String> {
        let name = if root {
            suggested.to_string()
        } else {
            schema.title.as_deref().map(pascal).unwrap_or_else(|| suggested.to_string())
        };
        match &schema.kind {
            Kind::Object(object) => self.walk_object(object, name, schema.description.clone()),
            Kind::String(s) if s.enum_values.is_some() => {
                let def = Def::Enum {
                    name: name.clone(),
                    description: schema.description.clone(),
                    values: s.enum_values.clone().unwrap_or_default(),
                };
                self.register(def)?;
                Ok(TypeRef::Named(name))
            }
            Kind::Array(array) => {
                let item = self.walk(&array.items, &singular(&name), false)?;
                Ok(TypeRef::Array(Box::new(item)))
            }
            Kind::String(_) => Ok(TypeRef::String),
            Kind::Integer(_) => Ok(TypeRef::Integer),
            Kind::Number(_) => Ok(TypeRef::Number),
            Kind::Boolean => Ok(TypeRef::Boolean),
        }
    }

    fn walk_object(&mut self, object: &ObjectSchema, name: String, description: Option<String>) -> Result<TypeRef, String> {
        let mut fields = Vec::new();
        for (prop, child) in &object.properties {
            let ty = self.walk(child, &format!("{name}{}", pascal(prop)), false)?;
            fields.push(Field {
                name: prop.clone(),
                ty,
                optional: !object.required.contains(prop),
                description: child.description.clone(),
            });
        }
        self.register(Def::Object { name: name.clone(), description, fields, closed: !object.additional_properties })?;
        Ok(TypeRef::Named(name))
    }

    fn register(&mut self, def: Def) -> Result<(), String> {
        if let Some(existing) = self.defs.iter().find(|d| d.name() == def.name()) {
            if existing.signature() == def.signature() {
                return Ok(());
            }
            return Err(format!(
                "two different types would both be named `{}`; give one of them a distinct `title`",
                def.name()
            ));
        }
        self.defs.push(def);
        Ok(())
    }
}

/// `max_weight_grams` -> `MaxWeightGrams`.
pub fn pascal(s: &str) -> String {
    s.split(|c: char| c == '_' || c == '-' || c == ' ')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            match c.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

/// The name of an array's items: `ServiceLimits` -> `ServiceLimit`,
/// `Boxes` -> `Box`, `Categories` -> `Category`. A name that does not look
/// plural gets `Item`: `Data` -> `DataItem`.
fn singular(name: &str) -> String {
    let stem = |suffix: &str| &name[..name.len() - suffix.len()];
    if name.len() > 4 && name.ends_with("ies") {
        return format!("{}y", stem("ies"));
    }
    for suffix in ["sses", "shes", "ches", "xes", "zes"] {
        if name.len() > suffix.len() + 1 && name.ends_with(suffix) {
            return stem("es").to_string();
        }
    }
    if name.len() > 3 && name.ends_with('s') && !name.ends_with("ss") && !name.ends_with("us") {
        return stem("s").to_string();
    }
    format!("{name}Item")
}

#[cfg(test)]
mod tests {
    use super::singular;

    #[test]
    fn singular_names_for_array_items() {
        assert_eq!(singular("InputServiceLimits"), "InputServiceLimit");
        assert_eq!(singular("InputBoxes"), "InputBox");
        assert_eq!(singular("InputCategories"), "InputCategory");
        assert_eq!(singular("InputAddresses"), "InputAddress");
        assert_eq!(singular("InputMatches"), "InputMatch");
        assert_eq!(singular("InputStatus"), "InputStatusItem");
        assert_eq!(singular("InputData"), "InputDataItem");
    }
}

fn header_lines(contract: &Contract, comment: &str, regenerate: &str) -> String {
    format!(
        "{comment} Code generated by bree from the {} contract, version {}. DO NOT EDIT.\n{comment} Regenerate with `{regenerate}`.\n",
        contract.policy, contract.version
    )
}

/// The Luau module that policies `require` for their input and output types.
pub fn luau(contract: &Contract) -> Result<String, String> {
    let table = TypeTable::build(contract)?;
    let mut out = String::from("--!strict\n");
    out.push_str(&header_lines(contract, "--", "bree gen"));
    for def in &table.defs {
        out.push('\n');
        match def {
            Def::Enum { name, description, values } => {
                doc(&mut out, "", "--", description);
                let union: Vec<String> = values.iter().map(|v| format!("\"{v}\"")).collect();
                let _ = writeln!(out, "export type {name} = {}", union.join(" | "));
            }
            Def::Object { name, description, fields, .. } => {
                doc(&mut out, "", "--", description);
                let _ = writeln!(out, "export type {name} = {{");
                for f in fields {
                    doc(&mut out, "\t", "--", &f.description);
                    let opt = if f.optional { "?" } else { "" };
                    let _ = writeln!(out, "\t{}: {}{opt},", f.name, luau_type(&f.ty));
                }
                out.push_str("}\n");
            }
        }
    }
    out.push_str("\nreturn {}\n");
    Ok(out)
}

fn luau_type(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Named(n) => n.clone(),
        TypeRef::Array(item) => format!("{{ {} }}", luau_type(item)),
        TypeRef::String => "string".into(),
        TypeRef::Integer | TypeRef::Number => "number".into(),
        TypeRef::Boolean => "boolean".into(),
    }
}

fn doc(out: &mut String, indent: &str, marker: &str, text: &Option<String>) {
    if let Some(text) = text {
        for line in text.lines() {
            let _ = writeln!(out, "{indent}{marker} {line}");
        }
    }
}

/// Rust bindings: serde types plus a `Contract` marker for `Engine::decide`.
pub fn rust(contract: &Contract) -> Result<String, String> {
    let table = TypeTable::build(contract)?;
    let regenerate = format!("bree bindings --policy {} --contract {} --lang rust --out <file>", contract.policy, contract.version);
    let mut out = header_lines(contract, "//", &regenerate);
    out.push_str("\nuse serde::{Deserialize, Serialize};\n");
    let _ = write!(
        out,
        "\n/// The `{policy}` contract, version {version}.\n\
         #[derive(Debug, Clone, Copy)]\n\
         pub struct Contract;\n\n\
         impl bree::Contract for Contract {{\n\
         \x20   const POLICY: &'static str = \"{policy}\";\n\
         \x20   const VERSION: u32 = {version};\n\
         \x20   type Input = Input;\n\
         \x20   type Output = Output;\n\
         }}\n",
        policy = contract.policy,
        version = contract.version
    );
    for def in &table.defs {
        out.push('\n');
        match def {
            Def::Enum { name, description, values } => {
                doc(&mut out, "", "///", description);
                out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]\n");
                let _ = writeln!(out, "pub enum {name} {{");
                for v in values {
                    let _ = writeln!(out, "    #[serde(rename = \"{v}\")]\n    {},", pascal(v));
                }
                out.push_str("}\n");
            }
            Def::Object { name, description, fields, closed } => {
                doc(&mut out, "", "///", description);
                out.push_str("#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]\n");
                if *closed {
                    out.push_str("#[serde(deny_unknown_fields)]\n");
                }
                let _ = writeln!(out, "pub struct {name} {{");
                for f in fields {
                    doc(&mut out, "    ", "///", &f.description);
                    let ty = rust_type(&f.ty);
                    if f.optional {
                        out.push_str("    #[serde(default, skip_serializing_if = \"Option::is_none\")]\n");
                        let _ = writeln!(out, "    pub {}: Option<{ty}>,", rust_field(&f.name));
                    } else {
                        let _ = writeln!(out, "    pub {}: {ty},", rust_field(&f.name));
                    }
                }
                out.push_str("}\n");
            }
        }
    }
    Ok(out)
}

fn rust_type(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Named(n) => n.clone(),
        TypeRef::Array(item) => format!("Vec<{}>", rust_type(item)),
        TypeRef::String => "String".into(),
        TypeRef::Integer => "i64".into(),
        TypeRef::Number => "f64".into(),
        TypeRef::Boolean => "bool".into(),
    }
}

fn rust_field(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for", "if", "impl",
        "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "super",
        "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await", "dyn", "gen", "try",
    ];
    if KEYWORDS.contains(&name) { format!("r#{name}") } else { name.to_string() }
}

/// Go bindings: plain structs and string enums with JSON tags, laid out the
/// way gofmt would lay them out.
pub fn go(contract: &Contract, package: &str) -> Result<String, String> {
    let table = TypeTable::build(contract)?;
    let regenerate = format!("bree bindings --policy {} --contract {} --lang go --package {package} --out <file>", contract.policy, contract.version);
    let mut out = header_lines(contract, "//", &regenerate);
    out.push('\n');
    let _ = writeln!(out, "// Package {package} holds the types of the {} contract.", contract.policy);
    let _ = writeln!(out, "package {package}\n");
    out.push_str("const (\n");
    let consts = [
        ("Policy", format!("\"{}\"", contract.policy)),
        ("ContractVersion", contract.version.to_string()),
    ];
    let width = consts.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
    for (n, v) in consts {
        let _ = writeln!(out, "\t{n:<width$} = {v}");
    }
    out.push_str(")\n");

    for def in &table.defs {
        out.push('\n');
        match def {
            Def::Enum { name, description, values } => {
                go_doc(&mut out, name, description);
                let _ = writeln!(out, "type {name} string\n");
                out.push_str("const (\n");
                let names: Vec<String> = values.iter().map(|v| format!("{name}{}", go_ident(v))).collect();
                let width = names.iter().map(|n| n.len()).max().unwrap_or(0);
                for (n, v) in names.iter().zip(values) {
                    let _ = writeln!(out, "\t{n:<width$} {name} = \"{v}\"");
                }
                out.push_str(")\n");
            }
            Def::Object { name, description, fields, .. } => {
                go_doc(&mut out, name, description);
                let _ = writeln!(out, "type {name} struct {{");
                let rows: Vec<(String, String, String)> = fields
                    .iter()
                    .map(|f| {
                        let ty = go_type(&f.ty);
                        let (ty, tag) = if f.optional {
                            let ty = if matches!(f.ty, TypeRef::Array(_)) { ty } else { format!("*{ty}") };
                            (ty, format!("`json:\"{},omitempty\"`", f.name))
                        } else {
                            (ty, format!("`json:\"{}\"`", f.name))
                        };
                        (go_ident(&f.name), ty, tag)
                    })
                    .collect();
                let nw = rows.iter().map(|r| r.0.len()).max().unwrap_or(0);
                let tw = rows.iter().map(|r| r.1.len()).max().unwrap_or(0);
                for (n, t, tag) in rows {
                    let _ = writeln!(out, "\t{n:<nw$} {t:<tw$} {tag}");
                }
                out.push_str("}\n");
            }
        }
    }
    Ok(out)
}

fn go_doc(out: &mut String, name: &str, description: &Option<String>) {
    match description {
        Some(text) => {
            for (i, line) in text.lines().enumerate() {
                if i == 0 {
                    let _ = writeln!(out, "// {name} is {}", lower_first(line));
                } else {
                    let _ = writeln!(out, "// {line}");
                }
            }
        }
        None => {
            let _ = writeln!(out, "// {name} is generated from the contract.");
        }
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn go_type(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Named(n) => n.clone(),
        TypeRef::Array(item) => format!("[]{}", go_type(item)),
        TypeRef::String => "string".into(),
        TypeRef::Integer => "int64".into(),
        TypeRef::Number => "float64".into(),
        TypeRef::Boolean => "bool".into(),
    }
}

fn go_ident(name: &str) -> String {
    const INITIALISMS: &[&str] = &["id", "url", "uri", "http", "api", "json", "ip", "sku", "uuid"];
    name.split('_')
        .filter(|p| !p.is_empty())
        .map(|p| {
            if INITIALISMS.contains(&p) {
                p.to_ascii_uppercase()
            } else {
                pascal(p)
            }
        })
        .collect()
}
