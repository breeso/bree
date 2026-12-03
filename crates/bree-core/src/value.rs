//! Moving values between JSON and Luau, checked against a rule's types.

use mlua::{Lua, Value as LuaValue};
use serde_json::{Map, Number, Value as Json};

use crate::error::Violation;
use crate::types::{RuleTypes, Ty};

/// The largest integer a Luau number holds exactly.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_992.0;

fn join(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.to_string()
    } else {
        format!("{parent}.{child}")
    }
}

fn literals(values: &[String]) -> String {
    values
        .iter()
        .map(|v| format!("\"{v}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Check a JSON value against a type. Returns every violation found.
pub(crate) fn validate(types: &RuleTypes, ty: &Ty, value: &Json) -> Vec<Violation> {
    let mut out = Vec::new();
    walk(types, ty, value, "", &mut out);
    out
}

fn walk(types: &RuleTypes, ty: &Ty, value: &Json, field: &str, out: &mut Vec<Violation>) {
    let mut fail = |message: String| {
        out.push(Violation {
            field: field.to_string(),
            message,
        })
    };
    match (types.resolve(ty), value) {
        (Ty::Optional(_), Json::Null) => {}
        (Ty::Optional(inner), v) => walk(types, inner, v, field, out),
        (Ty::Boolean, Json::Bool(_)) => {}
        (Ty::Boolean, _) => fail("must be true or false".into()),
        (Ty::String, Json::String(_)) => {}
        (Ty::String, _) => fail("must be a string".into()),
        (Ty::Number, Json::Number(_)) => {}
        (Ty::Number, _) => fail("must be a number".into()),
        (Ty::Integer, Json::Number(n)) => match n.as_f64() {
            Some(f) if f.fract() != 0.0 => fail("must be a whole number".into()),
            Some(f) if f.abs() > MAX_SAFE_INTEGER => fail("must be between -2^53 and 2^53".into()),
            Some(_) => {}
            None => fail("must be a whole number".into()),
        },
        (Ty::Integer, _) => fail("must be a whole number".into()),
        (Ty::Literals(values), Json::String(s)) if values.contains(s) => {}
        (Ty::Literals(values), _) => fail(format!("must be one of {}", literals(values))),
        (Ty::Array(item), Json::Array(items)) => {
            for (i, v) in items.iter().enumerate() {
                walk(types, item, v, &join(field, &i.to_string()), out);
            }
        }
        (Ty::Array(_), _) => fail("must be an array".into()),
        (Ty::Map(item), Json::Object(map)) => {
            for (k, v) in map {
                walk(types, item, v, &join(field, k), out);
            }
        }
        (Ty::Map(_), _) => fail("must be an object".into()),
        (Ty::Object(fields), Json::Object(map)) => {
            for f in fields {
                match map.get(&f.name) {
                    Some(v) => walk(types, &f.ty, v, &join(field, &f.name), out),
                    None if matches!(f.ty, Ty::Optional(_)) => {}
                    None => out.push(Violation {
                        field: join(field, &f.name),
                        message: "is required".into(),
                    }),
                }
            }
            for k in map.keys() {
                if !fields.iter().any(|f| &f.name == k) {
                    out.push(Violation {
                        field: join(field, k),
                        message: "is not a field of this type".into(),
                    });
                }
            }
        }
        (Ty::Object(_), _) => fail("must be an object".into()),
        (Ty::Named(_), _) => fail("refers to a type that is not defined".into()),
    }
}

/// Convert JSON to a Luau value. `null` becomes `nil`.
pub(crate) fn to_lua(lua: &Lua, value: &Json) -> mlua::Result<LuaValue> {
    Ok(match value {
        Json::Null => LuaValue::Nil,
        Json::Bool(b) => LuaValue::Boolean(*b),
        Json::Number(n) => LuaValue::Number(n.as_f64().unwrap_or(f64::NAN)),
        Json::String(s) => LuaValue::String(lua.create_string(s)?),
        Json::Array(items) => {
            let t = lua.create_table_with_capacity(items.len(), 0)?;
            for (i, item) in items.iter().enumerate() {
                t.raw_set(i + 1, to_lua(lua, item)?)?;
            }
            LuaValue::Table(t)
        }
        Json::Object(map) => {
            let t = lua.create_table_with_capacity(0, map.len())?;
            for (k, v) in map {
                t.raw_set(k.as_str(), to_lua(lua, v)?)?;
            }
            LuaValue::Table(t)
        }
    })
}

fn lua_kind(value: &LuaValue) -> &'static str {
    match value {
        LuaValue::Nil => "nil",
        LuaValue::Boolean(_) => "a boolean",
        LuaValue::Integer(_) | LuaValue::Number(_) => "a number",
        LuaValue::String(_) => "a string",
        LuaValue::Table(_) => "a table",
        LuaValue::Function(_) => "a function",
        _ => "an unsupported value",
    }
}

/// How deeply tables may nest in a value a rule returns. It matches the
/// nesting limit serde_json parses by default, so every output can be read
/// back, and it stops a cyclic table of a recursive type from recursing
/// until the stack overflows.
pub(crate) const MAX_DEPTH: usize = 128;

/// Convert a Luau value to JSON, following the type: it tells arrays from
/// objects and integers from numbers. Anything the type does not allow is
/// reported, and the result is `None`.
pub(crate) fn from_lua(
    types: &RuleTypes,
    ty: &Ty,
    value: &LuaValue,
    field: &str,
    out: &mut Vec<Violation>,
) -> Option<Json> {
    from_lua_at(types, ty, value, field, out, 0)
}

fn from_lua_at(
    types: &RuleTypes,
    ty: &Ty,
    value: &LuaValue,
    field: &str,
    out: &mut Vec<Violation>,
    depth: usize,
) -> Option<Json> {
    if depth > MAX_DEPTH {
        out.push(Violation {
            field: field.to_string(),
            message: format!(
                "is nested more than {MAX_DEPTH} tables deep; a table that contains itself never ends"
            ),
        });
        return None;
    }
    let before = out.len();
    let mut fail = |message: String| {
        out.push(Violation {
            field: field.to_string(),
            message,
        });
        None
    };
    let number = |v: &LuaValue| match v {
        LuaValue::Integer(i) => Some(*i as f64),
        LuaValue::Number(n) => Some(*n),
        _ => None,
    };
    let result = match (types.resolve(ty), value) {
        (Ty::Optional(_), LuaValue::Nil) => Some(Json::Null),
        (Ty::Optional(inner), v) => return from_lua_at(types, inner, v, field, out, depth),
        (Ty::Boolean, LuaValue::Boolean(b)) => Some(Json::Bool(*b)),
        (Ty::String, LuaValue::String(s)) => match s.to_str() {
            Ok(s) => Some(Json::String(s.to_string())),
            Err(_) => fail("must be valid UTF-8".into()),
        },
        (Ty::Literals(values), LuaValue::String(s)) => match s.to_str() {
            Ok(s) if values.iter().any(|v| v == &*s) => Some(Json::String(s.to_string())),
            _ => fail(format!("must be one of {}", literals(values))),
        },
        (Ty::Integer, v) if number(v).is_some() => {
            let n = number(v).unwrap_or_default();
            if n.fract() != 0.0 || !n.is_finite() {
                fail(format!("must be a whole number, got {n}"))
            } else if n.abs() > MAX_SAFE_INTEGER {
                fail("must be between -2^53 and 2^53".into())
            } else {
                Some(Json::Number((n as i64).into()))
            }
        }
        (Ty::Number, v) if number(v).is_some() => {
            match Number::from_f64(number(v).unwrap_or_default()) {
                Some(n) => Some(Json::Number(n)),
                None => fail("must be a finite number".into()),
            }
        }
        (Ty::Array(item), LuaValue::Table(t)) => {
            let len = t.raw_len();
            let mut extra = false;
            for pair in t.pairs::<LuaValue, LuaValue>() {
                match pair {
                    Ok((LuaValue::Integer(i), _)) if i >= 1 && (i as usize) <= len => {}
                    Ok((LuaValue::Number(n), _))
                        if n >= 1.0 && n.fract() == 0.0 && (n as usize) <= len => {}
                    _ => extra = true,
                }
            }
            if extra {
                fail("must be an array (a table with keys 1..n only)".into())
            } else {
                let mut items = Vec::with_capacity(len);
                for i in 1..=len {
                    let v: LuaValue = t.raw_get(i).unwrap_or(LuaValue::Nil);
                    items.push(
                        from_lua_at(
                            types,
                            item,
                            &v,
                            &join(field, &(i - 1).to_string()),
                            out,
                            depth + 1,
                        )
                        .unwrap_or(Json::Null),
                    );
                }
                Some(Json::Array(items))
            }
        }
        (Ty::Map(item), LuaValue::Table(t)) => {
            let mut map = Map::new();
            for pair in t.pairs::<LuaValue, LuaValue>() {
                match pair {
                    Ok((LuaValue::String(k), v)) => {
                        let k = k.to_string_lossy().to_string();
                        if let Some(v) =
                            from_lua_at(types, item, &v, &join(field, &k), out, depth + 1)
                        {
                            map.insert(k, v);
                        }
                    }
                    _ => {
                        out.push(Violation {
                            field: field.to_string(),
                            message: "must only have string keys".into(),
                        });
                    }
                }
            }
            Some(Json::Object(map))
        }
        (Ty::Object(fields), LuaValue::Table(t)) => {
            let mut map = Map::new();
            for f in fields {
                let v: LuaValue = t.raw_get(f.name.as_str()).unwrap_or(LuaValue::Nil);
                let path = join(field, &f.name);
                if v.is_nil() && !matches!(f.ty, Ty::Optional(_)) {
                    out.push(Violation {
                        field: path,
                        message: "is required".into(),
                    });
                    continue;
                }
                if v.is_nil() {
                    continue;
                }
                if let Some(json) = from_lua_at(types, &f.ty, &v, &path, out, depth + 1) {
                    map.insert(f.name.clone(), json);
                }
            }
            for (k, _) in t.pairs::<LuaValue, LuaValue>().flatten() {
                let known = matches!(&k, LuaValue::String(s) if fields.iter().any(|f| *s.to_string_lossy() == *f.name));
                if !known {
                    let name = match &k {
                        LuaValue::String(s) => s.to_string_lossy().to_string(),
                        other => format!("[{}]", lua_kind(other)),
                    };
                    out.push(Violation {
                        field: join(field, &name),
                        message: "is not a field of this type".into(),
                    });
                }
            }
            Some(Json::Object(map))
        }
        (expected, other) => {
            let expected = match expected {
                Ty::Object(_) | Ty::Map(_) => "a table",
                Ty::Array(_) => "an array",
                Ty::String | Ty::Literals(_) => "a string",
                Ty::Integer => "a whole number",
                Ty::Number => "a number",
                Ty::Boolean => "a boolean",
                Ty::Optional(_) | Ty::Named(_) => "a value",
            };
            let got = if other.is_nil() {
                "nil"
            } else {
                lua_kind(other)
            };
            fail(format!("must be {expected}, got {got}"))
        }
    };
    if out.len() > before { None } else { result }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;
    use crate::types::{Field, NamedType};

    fn types(input: Ty) -> RuleTypes {
        let mut named = BTreeMap::new();
        named.insert(
            "Input".to_string(),
            NamedType {
                name: "Input".into(),
                ty: input,
                doc: None,
            },
        );
        named.insert(
            "Output".to_string(),
            NamedType {
                name: "Output".into(),
                ty: Ty::Object(vec![]),
                doc: None,
            },
        );
        RuleTypes {
            named,
            order: vec!["Input".into(), "Output".into()],
        }
    }

    fn field(name: &str, ty: Ty) -> Field {
        Field {
            name: name.into(),
            ty,
            doc: None,
        }
    }

    #[test]
    fn reports_every_violation_with_a_dotted_field() {
        let t = types(Ty::Object(vec![
            field("weight", Ty::Integer),
            field("service", Ty::Literals(vec!["standard".into()])),
            field("note", Ty::Optional(Box::new(Ty::String))),
            field(
                "items",
                Ty::Array(Box::new(Ty::Object(vec![field("qty", Ty::Integer)]))),
            ),
        ]));
        let v = validate(
            &t,
            t.input(),
            &json!({"weight": 1.5, "service": "express", "items": [{"qty": 1}, {"qty": "2"}], "extra": 1}),
        );
        let shown: Vec<String> = v.iter().map(|v| v.to_string()).collect();
        assert_eq!(
            shown,
            [
                "weight: must be a whole number",
                "service: must be one of \"standard\"",
                "items.1.qty: must be a whole number",
                "extra: is not a field of this type"
            ]
        );
        assert!(
            validate(
                &t,
                t.input(),
                &json!({"weight": 2, "service": "standard", "items": [], "note": null})
            )
            .is_empty()
        );
    }
}
