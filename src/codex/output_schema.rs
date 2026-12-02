use crate::base::{schema, Failure, Res};
use serde_json::{json, Map, Value};

const TYPES: &[&str] = &[
    "object", "array", "string", "integer", "number", "boolean", "null",
];
const FORMATS: &[&str] = &[
    "date-time",
    "time",
    "date",
    "duration",
    "email",
    "hostname",
    "ipv4",
    "ipv6",
    "uuid",
];

pub(super) fn strict(original: &Value) -> Res<Value> {
    let name = original["title"].as_str().unwrap_or("Codex outputSchema");
    let result = prepare(original, "$", true).and_then(|sent| {
        if sent["type"] != "object" || sent.get("anyOf").is_some() {
            return Err(
                "$: strict Structured Outputs requires an object root without anyOf".into(),
            );
        }
        Ok(sent)
    });
    result.map_err(|error| Failure::new("invalid_output_schema", format!("{name} at {error}")))
}

// Check local-only branches too. Dropping a keyword from the wire requires a
// corresponding local check or an annotation with no validation semantics.
fn prepare(original: &Value, path: &str, send: bool) -> Result<Value, String> {
    let fail = |keyword: &str, message: &str| format!("{path}/{keyword}: {message}");
    if original.is_boolean() && !send {
        return Ok(Value::Null);
    }
    let fields = original
        .as_object()
        .ok_or_else(|| format!("{path}: expected a schema object"))?;
    let mut sent = Map::new();
    for (key, value) in fields {
        let at = format!("{path}/{}", escape(key));
        match key.as_str() {
            "properties" | "patternProperties" | "dependentSchemas" => {
                let children = value
                    .as_object()
                    .ok_or_else(|| fail(key, "expected a schema map"))?;
                let mut projected = Map::new();
                for (name, child) in children {
                    if key == "patternProperties" {
                        regex::Regex::new(name)
                            .map_err(|_| fail(key, "unsupported property pattern"))?;
                    }
                    let child_path = format!("{at}/{}", escape(name));
                    let child = prepare(child, &child_path, send && key == "properties")?;
                    projected.insert(name.clone(), child);
                }
                if key == "properties" {
                    sent.insert(key.clone(), Value::Object(projected));
                }
            }
            "anyOf" | "allOf" | "oneOf" => {
                let branches = value
                    .as_array()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| fail(key, "expected a nonempty array of schemas"))?;
                let projected = branches
                    .iter()
                    .enumerate()
                    .map(|(index, child)| {
                        prepare(child, &format!("{at}/{index}"), send && key == "anyOf")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if key == "anyOf" {
                    sent.insert(key.clone(), Value::Array(projected));
                }
            }
            "items"
            | "additionalProperties"
            | "if"
            | "then"
            | "else"
            | "not"
            | "contains"
            | "propertyNames"
            | "unevaluatedProperties" => {
                let projected = prepare(value, &at, send && key == "items")?;
                if key == "items" {
                    sent.insert(key.clone(), projected);
                }
            }
            "required" if names(value) => {}
            "dependentRequired" if value.as_object().is_some_and(|map| map.values().all(names)) => {
            }
            "type"
                if value.as_str().is_some_and(|t| TYPES.contains(&t))
                    || (names(value)
                        && value
                            .as_array()
                            .unwrap()
                            .iter()
                            .all(|t| TYPES.contains(&t.as_str().unwrap()))) =>
            {
                sent.insert(key.clone(), value.clone());
            }
            "enum" if value.as_array().is_some_and(|v| !v.is_empty()) => {
                sent.insert(key.clone(), value.clone());
            }
            "const" => {
                sent.insert(key.clone(), value.clone());
            }
            "title" | "description" if value.is_string() => {
                sent.insert(key.clone(), value.clone());
            }
            "pattern"
                if value
                    .as_str()
                    .is_some_and(|re| regex::Regex::new(re).is_ok()) =>
            {
                sent.insert(key.clone(), value.clone());
            }
            "format"
                if value
                    .as_str()
                    .is_some_and(|format| FORMATS.contains(&format)) =>
            {
                sent.insert(key.clone(), value.clone());
            }
            "minLength" | "maxLength" | "minItems" | "maxItems" if value.is_u64() => {
                sent.insert(key.clone(), value.clone());
            }
            "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum"
                if value.is_number() =>
            {
                sent.insert(key.clone(), value.clone());
            }
            "multipleOf" if value.as_f64().is_some_and(|n| n > 0.0) => {
                sent.insert(key.clone(), value.clone());
            }
            "minProperties" | "maxProperties" | "minContains" | "maxContains" if value.is_u64() => {
            }
            "uniqueItems" if value.is_boolean() => {}
            "default" | "examples" | "$comment" | "readOnly" | "writeOnly" | "deprecated" => {}
            "$schema" if value == "https://json-schema.org/draft/2020-12/schema" => {}
            _ => return Err(fail(key, "unsupported keyword or invalid keyword value")),
        }
    }
    if !send {
        return Ok(Value::Null);
    }

    // Some existing schemas use typeless enums. Reflect the literal types in the wire.
    if !sent.contains_key("type") && !sent.contains_key("anyOf") {
        let mut kinds: Vec<_> = sent
            .get("enum")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .chain(sent.get("const"))
            .map(literal_type)
            .collect();
        kinds.sort_unstable();
        kinds.dedup();
        if kinds.contains(&"number") {
            kinds.retain(|kind| *kind != "integer");
        }
        let kind = match kinds.as_slice() {
            [] => {
                return Err(format!(
                    "{path}: no type or anyOf for strict Structured Outputs"
                ))
            }
            [kind] => json!(kind),
            _ => json!(kinds),
        };
        sent.insert("type".into(), kind);
    }
    let kind = sent.get("type").unwrap_or(&Value::Null);
    if permits(kind, "array") && !sent.contains_key("items") {
        return Err(fail(
            "items",
            "an untyped array cannot be expressed in strict Structured Outputs",
        ));
    }
    if permits(kind, "object") {
        let extra = original.get("additionalProperties");
        if extra.is_some_and(|value| value != false)
            || (!sent.contains_key("properties") && extra.is_none())
        {
            return Err(fail(
                "additionalProperties",
                "an open object map cannot be expressed in strict Structured Outputs",
            ));
        }
        let props = sent
            .entry("properties")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .unwrap();
        if original["patternProperties"]
            .as_object()
            .is_some_and(|patterns| !patterns.is_empty())
            && !original["propertyNames"]["enum"]
                .as_array()
                .is_some_and(|names| {
                    names
                        .iter()
                        .all(|name| name.as_str().is_some_and(|name| props.contains_key(name)))
                })
        {
            return Err(fail(
                "patternProperties",
                "a pattern-defined map requires a finite propertyNames enum covered by properties",
            ));
        }
        let required = original["required"].as_array();
        if required
            .into_iter()
            .flatten()
            .any(|key| !props.contains_key(key.as_str().unwrap()))
        {
            return Err(fail("required", "a required field has no property schema"));
        }
        for (name, child) in props.iter_mut() {
            if !is_required(original, name) {
                make_nullable(child);
            }
        }
        let required: Vec<_> = props.keys().collect();
        let required = json!(required);
        sent.insert("required".into(), required);
        sent.insert("additionalProperties".into(), Value::Bool(false));
    }
    Ok(Value::Object(sent))
}

fn make_nullable(shape: &mut Value) {
    if schema::validate(shape, &Value::Null).is_ok() {
        return;
    }
    if let Some(branches) = shape.get_mut("anyOf").and_then(Value::as_array_mut) {
        branches.push(json!({"type":"null"}));
    }
    if let Some(kind) = shape["type"].as_str() {
        if kind != "null" {
            shape["type"] = json!([kind, "null"]);
        }
    } else if let Some(kinds) = shape.get_mut("type").and_then(Value::as_array_mut) {
        if !kinds.iter().any(|kind| kind == "null") {
            kinds.push(json!("null"));
        }
    }
    if let Some(constant) = shape.as_object_mut().unwrap().remove("const") {
        shape["enum"] = json!([constant, null]);
    } else if let Some(values) = shape.get_mut("enum").and_then(Value::as_array_mut) {
        if !values.iter().any(Value::is_null) {
            values.push(Value::Null);
        }
    }
}

fn names(values: &Value) -> bool {
    values
        .as_array()
        .is_some_and(|items| items.iter().all(Value::is_string))
}

fn permits(kind: &Value, candidate: &str) -> bool {
    kind == candidate
        || kind
            .as_array()
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == candidate))
}

fn escape(part: &str) -> String {
    part.replace('~', "~0").replace('/', "~1")
}

fn literal_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn is_required(shape: &Value, name: &str) -> bool {
    shape["required"]
        .as_array()
        .is_some_and(|keys| keys.iter().any(|key| key == name))
}

pub(super) fn decode(shape: &Value, sent: &Value, value: &mut Value) -> Result<(), String> {
    restore(shape, sent, value, "$")?;
    schema::validate(shape, value)
}

fn restore(shape: &Value, sent: &Value, value: &mut Value, path: &str) -> Result<(), String> {
    if let (Some(original), Some(wire)) = (shape["anyOf"].as_array(), sent["anyOf"].as_array()) {
        let mut restored = None;
        for (shape, wire) in original.iter().zip(wire) {
            if schema::validate(wire, value).is_err() {
                continue;
            }
            let mut candidate = value.clone();
            restore(shape, wire, &mut candidate, path)?;
            if schema::validate(shape, &candidate).is_err() {
                continue;
            }
            if restored
                .as_ref()
                .is_some_and(|previous| previous != &candidate)
            {
                return Err(format!("{path}: ambiguous optional fields in anyOf"));
            }
            restored = Some(candidate);
        }
        if let Some(candidate) = restored {
            *value = candidate;
        }
    }
    if let (Some(props), Some(obj)) = (shape["properties"].as_object(), value.as_object_mut()) {
        obj.retain(|key, child| {
            !(child.is_null() && props.contains_key(key) && !is_required(shape, key))
        });
        for (key, child) in obj {
            if let Some(prop) = props.get(key) {
                restore(
                    prop,
                    &sent["properties"][key],
                    child,
                    &format!("{path}/{key}"),
                )?;
            }
        }
    }
    if let (Some(items), Some(array)) = (shape.get("items"), value.as_array_mut()) {
        for (i, value) in array.iter_mut().enumerate() {
            restore(items, &sent["items"], value, &format!("{path}/{i}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/codex/strict_schema_cases.rs"]
mod tests;
