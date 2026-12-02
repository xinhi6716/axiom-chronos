use serde_json::{Map, Value};
use std::{cmp::Ordering, collections::BTreeSet};

pub fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    check(schema, value, "$").map(|_| ())
}

fn has_type(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => compare(a, b) == Ordering::Equal,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| equal(a, b)))
        }
        _ => a == b,
    }
}

// serde_json's finite numbers have at most 20 significant decimal digits.
// Compare their decimal forms without rounding 64-bit integers through f64.
fn decimal(number: &serde_json::Number) -> (i128, i32) {
    let text = number.to_string();
    let (mantissa, exponent) = text
        .split_once('e')
        .map_or((text.as_str(), 0), |(mantissa, exponent)| {
            (mantissa, exponent.parse::<i32>().unwrap())
        });
    let fractional = mantissa
        .split_once('.')
        .map_or(0, |(_, part)| part.len() as i32);
    (
        mantissa.replace('.', "").parse().unwrap(),
        exponent - fractional,
    )
}

fn compare(a: &serde_json::Number, b: &serde_json::Number) -> Ordering {
    let (a, a_power) = decimal(a);
    let (b, b_power) = decimal(b);
    if a.signum() != b.signum() || a == 0 {
        return a.signum().cmp(&b.signum());
    }
    let a_order = a.abs().ilog10() as i32 + a_power;
    let b_order = b.abs().ilog10() as i32 + b_power;
    match a_order.cmp(&b_order) {
        Ordering::Equal => {
            let power = a_power.min(b_power);
            (a * 10i128.pow((a_power - power) as u32))
                .cmp(&(b * 10i128.pow((b_power - power) as u32)))
        }
        order if a < 0 => order.reverse(),
        order => order,
    }
}

fn multiple_of(value: &serde_json::Number, divisor: &serde_json::Number) -> bool {
    let (value, power) = decimal(value);
    let (divisor, divisor_power) = decimal(divisor);
    if divisor <= 0 {
        return false;
    }
    if power >= divisor_power {
        let mut remainder = value % divisor;
        for _ in divisor_power..power {
            remainder = remainder * 10 % divisor;
        }
        return remainder == 0;
    }
    if value % divisor != 0 {
        return false;
    }
    let mut quotient = value / divisor;
    for _ in power..divisor_power {
        if quotient % 10 != 0 {
            return false;
        }
        quotient /= 10;
    }
    true
}

fn length(s: &Value, n: usize, min: &str, max: &str, path: &str) -> Result<(), String> {
    for (key, below) in [(min, true), (max, false)] {
        if s[key].as_u64().is_some_and(|limit| {
            usize::try_from(limit).map_or(below, |limit| if below { n < limit } else { n > limit })
        }) {
            return Err(format!("{path}: {key} violated"));
        }
    }
    Ok(())
}

fn matches(pattern: &str, text: &str) -> Result<bool, String> {
    regex::Regex::new(pattern)
        .map(|re| re.is_match(text))
        .map_err(|e| format!("invalid schema pattern: {e}"))
}

// The returned names are the properties evaluated at this instance location.
fn check(s: &Value, v: &Value, path: &str) -> Result<BTreeSet<String>, String> {
    let fail = |message: &str| format!("{path}: {message}");
    if s == &Value::Bool(false) {
        return Err(fail("schema is false"));
    }
    if let Some(t) = s.get("type") {
        let valid = t.as_str().is_some_and(|t| has_type(v, t))
            || t.as_array().is_some_and(|types| {
                types
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|t| has_type(v, t))
            });
        if !valid {
            return Err(fail(&format!("expected {t}")));
        }
    }
    if s["enum"]
        .as_array()
        .is_some_and(|values| !values.iter().any(|candidate| equal(v, candidate)))
    {
        return Err(fail("not in enum"));
    }
    if s.get("const").is_some_and(|candidate| !equal(v, candidate)) {
        return Err(fail("does not match const"));
    }
    let mut evaluated = BTreeSet::new();
    if let Some(condition) = s.get("if") {
        let branch = match check(condition, v, path) {
            Ok(names) => {
                evaluated.extend(names);
                "then"
            }
            Err(_) => "else",
        };
        if let Some(schema) = s.get(branch) {
            evaluated.extend(check(schema, v, path)?);
        }
    }
    if s.get("not")
        .is_some_and(|schema| check(schema, v, path).is_ok())
    {
        return Err(fail("matches not"));
    }
    for keyword in ["allOf", "anyOf", "oneOf"] {
        if let Some(branches) = s[keyword].as_array() {
            let mut matched = 0;
            for branch in branches {
                match check(branch, v, path) {
                    Ok(names) => {
                        matched += 1;
                        evaluated.extend(names);
                    }
                    Err(error) if keyword == "allOf" => return Err(error),
                    Err(_) => {}
                }
            }
            if (keyword == "anyOf" && matched == 0) || (keyword == "oneOf" && matched != 1) {
                return Err(fail(&format!("{keyword} violated")));
            }
        }
    }
    if let Some(obj) = v.as_object() {
        check_object(s, v, obj, path, &mut evaluated)?;
    }
    if let Some(arr) = v.as_array() {
        length(s, arr.len(), "minItems", "maxItems", path)?;
        if let Some(items) = s.get("items") {
            for (i, item) in arr.iter().enumerate() {
                check(items, item, &format!("{path}[{i}]"))?;
            }
        }
        if let Some(contains) = s.get("contains") {
            let count = arr
                .iter()
                .filter(|item| check(contains, item, path).is_ok())
                .count();
            if s.get("minContains").is_none() && count == 0 {
                return Err(fail("contains did not match any item"));
            }
            length(s, count, "minContains", "maxContains", path)?;
        }
        if s["uniqueItems"] == true
            && arr
                .iter()
                .enumerate()
                .any(|(i, item)| arr[..i].iter().any(|other| equal(item, other)))
        {
            return Err(fail("uniqueItems violated"));
        }
    }
    if let Some(string) = v.as_str() {
        length(s, string.chars().count(), "minLength", "maxLength", path)?;
        if let Some(pattern) = s["pattern"].as_str() {
            if !matches(pattern, string)? {
                return Err(fail("pattern did not match"));
            }
        }
    }
    if let Value::Number(number) = v {
        for (key, violation, exclusive) in [
            ("minimum", Ordering::Less, false),
            ("maximum", Ordering::Greater, false),
            ("exclusiveMinimum", Ordering::Less, true),
            ("exclusiveMaximum", Ordering::Greater, true),
        ] {
            if let Value::Number(limit) = &s[key] {
                let order = compare(number, limit);
                if order != violation && !(exclusive && order == Ordering::Equal) {
                    continue;
                }
                return Err(fail(&format!("{key} violated")));
            }
        }
        if let Value::Number(divisor) = &s["multipleOf"] {
            if !multiple_of(number, divisor) {
                return Err(fail("multipleOf violated"));
            }
        }
    }
    Ok(evaluated)
}

fn require(keys: &Value, obj: &Map<String, Value>, path: &str) -> Result<(), String> {
    for key in keys
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !obj.contains_key(key) {
            return Err(format!("{path}.{key}: required"));
        }
    }
    Ok(())
}

fn check_object(
    s: &Value,
    v: &Value,
    obj: &Map<String, Value>,
    path: &str,
    evaluated: &mut BTreeSet<String>,
) -> Result<(), String> {
    length(s, obj.len(), "minProperties", "maxProperties", path)?;
    require(&s["required"], obj, path)?;
    for (key, value) in obj {
        let sub = format!("{path}.{key}");
        if let Some(names) = s.get("propertyNames") {
            check(names, &Value::String(key.clone()), &sub)?;
        }
        let mut covered = false;
        if let Some(schema) = s["properties"].get(key) {
            check(schema, value, &sub)?;
            covered = true;
        }
        if let Some(patterns) = s["patternProperties"].as_object() {
            for (pattern, schema) in patterns {
                if matches(pattern, key)? {
                    check(schema, value, &sub)?;
                    covered = true;
                }
            }
        }
        if !covered {
            if let Some(schema) = s.get("additionalProperties") {
                if schema == &Value::Bool(false) {
                    return Err(format!("{sub}: additional property"));
                }
                check(schema, value, &sub)?;
                covered = true;
            }
        }
        if covered {
            evaluated.insert(key.clone());
        }
        if let Some(keys) = s["dependentRequired"].get(key) {
            require(keys, obj, path)?;
        }
        if let Some(schema) = s["dependentSchemas"].get(key) {
            evaluated.extend(check(schema, v, path)?);
        }
    }
    if let Some(schema) = s.get("unevaluatedProperties") {
        for (key, value) in obj.iter().filter(|(key, _)| !evaluated.contains(*key)) {
            check(schema, value, &format!("{path}.{key}"))?;
        }
        evaluated.extend(obj.keys().cloned());
    }
    Ok(())
}
