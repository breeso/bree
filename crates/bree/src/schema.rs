//! The JSON Schema subset that Bree contracts are written in.
//!
//! Bree accepts a documented subset of JSON Schema 2020-12 (see
//! `docs/contracts.md`). Anything outside the subset is rejected with the
//! keyword and the place it appears, rather than silently ignored, because an
//! ignored constraint is a constraint nobody enforces.

use std::collections::BTreeSet;
use std::fmt;

use regex::Regex;
use serde_json::{Map, Value};

/// One parsed contract schema (an input or an output).
#[derive(Debug, Clone)]
pub struct Schema {
    pub kind: Kind,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Object(ObjectSchema),
    Array(ArraySchema),
    String(StringSchema),
    Integer(NumberBounds),
    Number(NumberBounds),
    Boolean,
}

#[derive(Debug, Clone)]
pub struct ObjectSchema {
    /// Properties in the order the contract declares them.
    pub properties: Vec<(String, Schema)>,
    pub required: BTreeSet<String>,
    pub additional_properties: bool,
}

#[derive(Debug, Clone)]
pub struct ArraySchema {
    pub items: Box<Schema>,
    pub min_items: Option<u64>,
    pub max_items: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct StringSchema {
    pub enum_values: Option<Vec<String>>,
    pub min_length: Option<u64>,
    pub max_length: Option<u64>,
    pub pattern: Option<Pattern>,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    pub source: String,
    pub regex: Regex,
}

#[derive(Debug, Clone, Default)]
pub struct NumberBounds {
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub exclusive_minimum: Option<f64>,
    pub exclusive_maximum: Option<f64>,
}

/// A problem with a contract schema itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaError {
    /// JSON Pointer into the schema document.
    pub pointer: String,
    pub message: String,
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = if self.pointer.is_empty() { "/" } else { &self.pointer };
        write!(f, "{at}: {}", self.message)
    }
}

/// One way a value fails its schema.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Violation {
    /// JSON Pointer into the value ("" is the whole value).
    pub path: String,
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = if self.path.is_empty() { "/" } else { &self.path };
        write!(f, "{at}: {}", self.message)
    }
}

const ANNOTATIONS: &[&str] = &["title", "description", "$comment", "examples"];
const ROOT_ONLY: &[&str] = &["$schema", "$id"];
const SUPPORTED_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// Keywords that are part of JSON Schema but not of Bree's subset, with the
/// reason given back to the contract author.
fn unsupported_reason(keyword: &str) -> Option<&'static str> {
    Some(match keyword {
        "$ref" | "$defs" | "definitions" | "$anchor" | "$dynamicRef" | "$dynamicAnchor" => {
            "references are not supported yet; inline the schema and give it a `title` to name the generated type"
        }
        "oneOf" | "anyOf" | "allOf" | "not" | "if" | "then" | "else" => {
            "composition is not supported yet; split the decision into separate fields"
        }
        "const" => "use a single-value `enum` instead",
        "default" => "Bree does not fill in defaults; make the field required or optional",
        "format" => "formats are not validated; use `pattern` instead",
        "nullable" => "null is not a Bree type; leave the field out of `required` to make it optional",
        "multipleOf" | "uniqueItems" | "contains" | "minContains" | "maxContains" | "prefixItems"
        | "unevaluatedItems" | "unevaluatedProperties" | "patternProperties" | "propertyNames"
        | "dependentRequired" | "dependentSchemas" | "minProperties" | "maxProperties"
        | "contentEncoding" | "contentMediaType" | "contentSchema" | "readOnly" | "writeOnly"
        | "deprecated" => "not part of Bree's contract subset yet",
        _ => return None,
    })
}

/// Parse a contract schema document, collecting every problem rather than
/// stopping at the first one.
pub fn parse(document: &Value) -> Result<Schema, Vec<SchemaError>> {
    let mut errors = Vec::new();
    if let Some(dialect) = document.get("$schema") {
        if dialect.as_str() != Some(SUPPORTED_DIALECT) {
            errors.push(SchemaError {
                pointer: "/$schema".into(),
                message: format!("Bree contracts use JSON Schema 2020-12 (\"{SUPPORTED_DIALECT}\")"),
            });
        }
    }
    let schema = parse_node(document, "", true, &mut errors);
    match (schema, errors.is_empty()) {
        (Some(schema), true) => Ok(schema),
        _ => Err(errors),
    }
}

fn err(errors: &mut Vec<SchemaError>, pointer: &str, message: impl Into<String>) {
    errors.push(SchemaError { pointer: pointer.to_string(), message: message.into() });
}

fn escape_pointer(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

fn parse_node(node: &Value, pointer: &str, root: bool, errors: &mut Vec<SchemaError>) -> Option<Schema> {
    let Some(obj) = node.as_object() else {
        err(errors, pointer, "a schema must be a JSON object");
        return None;
    };

    let type_name = match obj.get("type") {
        Some(Value::String(t)) => t.as_str(),
        Some(Value::Array(_)) => {
            err(errors, &format!("{pointer}/type"), "a list of types is not supported; give each field one type");
            return None;
        }
        Some(_) => {
            err(errors, &format!("{pointer}/type"), "`type` must be a string");
            return None;
        }
        None => {
            err(errors, pointer, "every schema needs a `type`");
            return None;
        }
    };

    let allowed: &[&str] = match type_name {
        "object" => &["properties", "required", "additionalProperties"],
        "array" => &["items", "minItems", "maxItems"],
        "string" => &["enum", "minLength", "maxLength", "pattern"],
        "integer" | "number" => &["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"],
        "boolean" => &[],
        "null" => {
            err(errors, &format!("{pointer}/type"), "null is not a Bree type; leave the field out of `required` to make it optional");
            return None;
        }
        other => {
            err(errors, &format!("{pointer}/type"), format!("unknown type `{other}`"));
            return None;
        }
    };

    for key in obj.keys() {
        let key_ptr = format!("{pointer}/{}", escape_pointer(key));
        if key == "type" || ANNOTATIONS.contains(&key.as_str()) || allowed.contains(&key.as_str()) {
            continue;
        }
        if ROOT_ONLY.contains(&key.as_str()) {
            if !root {
                err(errors, &key_ptr, format!("`{key}` is only allowed at the top of a contract"));
            }
            continue;
        }
        let message = match unsupported_reason(key) {
            Some(reason) => format!("unsupported keyword `{key}`: {reason}"),
            None if ["properties", "required", "additionalProperties", "items", "minItems", "maxItems", "enum", "minLength", "maxLength", "pattern", "minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum"].contains(&key.as_str()) => {
                format!("`{key}` does not apply to type `{type_name}`")
            }
            None => format!("unknown keyword `{key}`"),
        };
        err(errors, &key_ptr, message);
    }

    let title = string_annotation(obj, "title", pointer, errors);
    let description = string_annotation(obj, "description", pointer, errors);

    let kind = match type_name {
        "object" => Kind::Object(parse_object(obj, pointer, errors)?),
        "array" => {
            let items = match obj.get("items") {
                Some(items) => parse_node(items, &format!("{pointer}/items"), false, errors)?,
                None => {
                    err(errors, pointer, "an array needs an `items` schema");
                    return None;
                }
            };
            Kind::Array(ArraySchema {
                items: Box::new(items),
                min_items: count(obj, "minItems", pointer, errors),
                max_items: count(obj, "maxItems", pointer, errors),
            })
        }
        "string" => Kind::String(parse_string(obj, pointer, errors)),
        "integer" => Kind::Integer(bounds(obj, pointer, errors)),
        "number" => Kind::Number(bounds(obj, pointer, errors)),
        "boolean" => Kind::Boolean,
        _ => unreachable!(),
    };

    Some(Schema { kind, title, description })
}

fn string_annotation(obj: &Map<String, Value>, key: &str, pointer: &str, errors: &mut Vec<SchemaError>) -> Option<String> {
    match obj.get(key) {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            err(errors, &format!("{pointer}/{key}"), format!("`{key}` must be a string"));
            None
        }
    }
}

fn parse_object(obj: &Map<String, Value>, pointer: &str, errors: &mut Vec<SchemaError>) -> Option<ObjectSchema> {
    let mut properties = Vec::new();
    match obj.get("properties") {
        None => {}
        Some(Value::Object(props)) => {
            for (name, child) in props {
                if !is_identifier(name) {
                    err(
                        errors,
                        &format!("{pointer}/properties/{}", escape_pointer(name)),
                        "property names must be identifiers (letters, digits and _, not starting with a digit) so every binding can name them",
                    );
                    continue;
                }
                let child_ptr = format!("{pointer}/properties/{name}");
                if let Some(schema) = parse_node(child, &child_ptr, false, errors) {
                    properties.push((name.clone(), schema));
                }
            }
        }
        Some(_) => err(errors, &format!("{pointer}/properties"), "`properties` must be an object"),
    }

    let mut required = BTreeSet::new();
    match obj.get("required") {
        None => {}
        Some(Value::Array(names)) => {
            for (i, name) in names.iter().enumerate() {
                match name.as_str() {
                    Some(name) if properties.iter().any(|(p, _)| p == name) => {
                        required.insert(name.to_string());
                    }
                    Some(name) => err(errors, &format!("{pointer}/required/{i}"), format!("`{name}` is required but not declared in `properties`")),
                    None => err(errors, &format!("{pointer}/required/{i}"), "required names must be strings"),
                }
            }
        }
        Some(_) => err(errors, &format!("{pointer}/required"), "`required` must be a list of property names"),
    }

    let additional_properties = match obj.get("additionalProperties") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            err(errors, &format!("{pointer}/additionalProperties"), "only `true` or `false` is supported");
            true
        }
    };

    Some(ObjectSchema { properties, required, additional_properties })
}

fn parse_string(obj: &Map<String, Value>, pointer: &str, errors: &mut Vec<SchemaError>) -> StringSchema {
    let enum_values = match obj.get("enum") {
        None => None,
        Some(Value::Array(values)) if !values.is_empty() => {
            let mut out = Vec::new();
            for (i, value) in values.iter().enumerate() {
                match value.as_str() {
                    Some(s) if is_identifier(s) => {
                        if out.iter().any(|v| v == s) {
                            err(errors, &format!("{pointer}/enum/{i}"), format!("`{s}` is listed twice"));
                        }
                        out.push(s.to_string());
                    }
                    Some(_) => err(
                        errors,
                        &format!("{pointer}/enum/{i}"),
                        "enum values must be identifiers (letters, digits and _) so every binding can name them",
                    ),
                    None => err(errors, &format!("{pointer}/enum/{i}"), "only string enums are supported"),
                }
            }
            Some(out)
        }
        Some(_) => {
            err(errors, &format!("{pointer}/enum"), "`enum` must be a non-empty list");
            None
        }
    };

    let pattern = match obj.get("pattern") {
        None => None,
        Some(Value::String(source)) => match Regex::new(source) {
            Ok(regex) => Some(Pattern { source: source.clone(), regex }),
            Err(e) => {
                err(errors, &format!("{pointer}/pattern"), format!("invalid pattern: {e}"));
                None
            }
        },
        Some(_) => {
            err(errors, &format!("{pointer}/pattern"), "`pattern` must be a string");
            None
        }
    };

    StringSchema {
        enum_values,
        min_length: count(obj, "minLength", pointer, errors),
        max_length: count(obj, "maxLength", pointer, errors),
        pattern,
    }
}

fn count(obj: &Map<String, Value>, key: &str, pointer: &str, errors: &mut Vec<SchemaError>) -> Option<u64> {
    match obj.get(key) {
        None => None,
        Some(v) => match v.as_u64() {
            Some(n) => Some(n),
            None => {
                err(errors, &format!("{pointer}/{key}"), format!("`{key}` must be a non-negative integer"));
                None
            }
        },
    }
}

fn bounds(obj: &Map<String, Value>, pointer: &str, errors: &mut Vec<SchemaError>) -> NumberBounds {
    let mut get = |key: &str| match obj.get(key) {
        None => None,
        Some(v) => match v.as_f64() {
            Some(n) => Some(n),
            None => {
                err(errors, &format!("{pointer}/{key}"), format!("`{key}` must be a number"));
                None
            }
        },
    };
    NumberBounds {
        minimum: get("minimum"),
        maximum: get("maximum"),
        exclusive_minimum: get("exclusiveMinimum"),
        exclusive_maximum: get("exclusiveMaximum"),
    }
}

pub(crate) fn is_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Schema {
    /// Check a value against this schema, returning every violation.
    pub fn validate(&self, value: &Value) -> Vec<Violation> {
        let mut out = Vec::new();
        self.validate_at(value, "", &mut out);
        out
    }

    fn validate_at(&self, value: &Value, path: &str, out: &mut Vec<Violation>) {
        let mut push = |message: String| out.push(Violation { path: path.to_string(), message });
        match (&self.kind, value) {
            (Kind::Object(o), Value::Object(map)) => {
                for name in &o.required {
                    if !map.contains_key(name) {
                        out.push(Violation {
                            path: format!("{path}/{name}"),
                            message: "is required".into(),
                        });
                    }
                }
                for (key, child) in map {
                    let child_path = format!("{path}/{}", escape_pointer(key));
                    match o.properties.iter().find(|(name, _)| name == key) {
                        Some((_, schema)) => schema.validate_at(child, &child_path, out),
                        None if !o.additional_properties => out.push(Violation {
                            path: child_path,
                            message: "is not allowed by the contract".into(),
                        }),
                        None => {}
                    }
                }
            }
            (Kind::Array(a), Value::Array(items)) => {
                let len = items.len() as u64;
                if let Some(min) = a.min_items.filter(|m| len < *m) {
                    push(format!("must have at least {min} items"));
                }
                if let Some(max) = a.max_items.filter(|m| len > *m) {
                    push(format!("must have at most {max} items"));
                }
                for (i, item) in items.iter().enumerate() {
                    a.items.validate_at(item, &format!("{path}/{i}"), out);
                }
            }
            (Kind::String(s), Value::String(text)) => {
                let len = text.chars().count() as u64;
                if let Some(values) = &s.enum_values {
                    if !values.iter().any(|v| v == text) {
                        push(format!("must be one of: {}", values.join(", ")));
                    }
                }
                if let Some(min) = s.min_length.filter(|m| len < *m) {
                    push(format!("must be at least {min} characters"));
                }
                if let Some(max) = s.max_length.filter(|m| len > *m) {
                    push(format!("must be at most {max} characters"));
                }
                if let Some(p) = &s.pattern {
                    if !p.regex.is_match(text) {
                        push(format!("must match the pattern {}", p.source));
                    }
                }
            }
            (Kind::Integer(b), Value::Number(n)) => match as_integer(n) {
                Some(i) => check_bounds(b, i as f64, &mut push),
                None => push("must be an integer".into()),
            },
            (Kind::Number(b), Value::Number(n)) => match n.as_f64() {
                Some(f) => check_bounds(b, f, &mut push),
                None => push("must be a number".into()),
            },
            (Kind::Boolean, Value::Bool(_)) => {}
            (kind, other) => push(format!("must be {}, got {}", kind.article_name(), describe(other))),
        }
    }
}

/// The integer a JSON number represents, if it is one (`5.0` counts).
pub(crate) fn as_integer(n: &serde_json::Number) -> Option<i64> {
    if let Some(i) = n.as_i64() {
        return Some(i);
    }
    let f = n.as_f64()?;
    (f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64).then_some(f as i64)
}

fn check_bounds(b: &NumberBounds, value: f64, push: &mut impl FnMut(String)) {
    if let Some(min) = b.minimum.filter(|m| value < *m) {
        push(format!("must be at least {}", fmt_num(min)));
    }
    if let Some(max) = b.maximum.filter(|m| value > *m) {
        push(format!("must be at most {}", fmt_num(max)));
    }
    if let Some(min) = b.exclusive_minimum.filter(|m| value <= *m) {
        push(format!("must be greater than {}", fmt_num(min)));
    }
    if let Some(max) = b.exclusive_maximum.filter(|m| value >= *m) {
        push(format!("must be less than {}", fmt_num(max)));
    }
}

fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}

impl Kind {
    fn article_name(&self) -> &'static str {
        match self {
            Kind::Object(_) => "an object",
            Kind::Array(_) => "an array",
            Kind::String(_) => "a string",
            Kind::Integer(_) => "an integer",
            Kind::Number(_) => "a number",
            Kind::Boolean => "a boolean",
        }
    }
}

fn describe(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema(v: Value) -> Schema {
        parse(&v).expect("schema parses")
    }

    #[test]
    fn reports_unsupported_keywords_with_their_location() {
        let errors = parse(&json!({
            "type": "object",
            "properties": {
                "a": { "type": "string", "format": "email" },
                "b": { "oneOf": [] , "type": "string"},
                "c": { "$ref": "#/x", "type": "string" }
            }
        }))
        .unwrap_err();
        let text: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        assert!(text.iter().any(|e| e.starts_with("/properties/a/format: unsupported keyword `format`")), "{text:?}");
        assert!(text.iter().any(|e| e.starts_with("/properties/b/oneOf: unsupported keyword `oneOf`")), "{text:?}");
        assert!(text.iter().any(|e| e.starts_with("/properties/c/$ref: unsupported keyword `$ref`")), "{text:?}");
    }

    #[test]
    fn rejects_keywords_on_the_wrong_type() {
        let errors = parse(&json!({ "type": "integer", "pattern": "x" })).unwrap_err();
        assert_eq!(errors[0].message, "`pattern` does not apply to type `integer`");
    }

    #[test]
    fn validates_nested_values() {
        let s = schema(json!({
            "type": "object",
            "required": ["n", "tags"],
            "additionalProperties": false,
            "properties": {
                "n": { "type": "integer", "minimum": 1 },
                "tags": { "type": "array", "items": { "type": "string", "enum": ["a", "b"] } }
            }
        }));
        assert!(s.validate(&json!({ "n": 2, "tags": ["a"] })).is_empty());
        assert!(s.validate(&json!({ "n": 2.0, "tags": [] })).is_empty());
        let v = s.validate(&json!({ "n": 0, "tags": ["c"], "x": 1 }));
        assert_eq!(
            v,
            vec![
                Violation { path: "/n".into(), message: "must be at least 1".into() },
                Violation { path: "/tags/0".into(), message: "must be one of: a, b".into() },
                Violation { path: "/x".into(), message: "is not allowed by the contract".into() },
            ]
        );
        let missing = s.validate(&json!({}));
        assert_eq!(missing.len(), 2);
        assert_eq!(s.validate(&json!({ "n": 1.5, "tags": [] }))[0].message, "must be an integer");
    }
}
