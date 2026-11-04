//! A light JSON Schema check for structured answers: the subset the harness's own schemas use
//! (`type`, `properties`, `required`, `additionalProperties: false`, `items`, `enum`, `minItems`,
//! `maxItems`, `minLength`, `minimum`, `maximum`). Anything else in a schema is not checked.
//! Problems come back in plain words, ready to send to the model on its one retry.

use serde_json::Value;

/// Every way `value` breaks `schema`, in plain words; empty when it fits.
pub fn check(value: &Value, schema: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    walk(value, schema, "the answer", &mut problems);
    problems
}

fn type_fits(value: &Value, wanted: &str) -> bool {
    match wanted {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn walk(value: &Value, schema: &Value, at: &str, problems: &mut Vec<String>) {
    match &schema["type"] {
        Value::String(t) if !type_fits(value, t) => {
            problems.push(format!("{at} should be of type {t}"));
            return;
        }
        Value::Array(ts)
            if !ts
                .iter()
                .filter_map(Value::as_str)
                .any(|t| type_fits(value, t)) =>
        {
            problems.push(format!("{at} is not of an allowed type"));
            return;
        }
        _ => {}
    }
    if let Some(options) = schema["enum"].as_array()
        && !options.contains(value)
    {
        problems.push(format!(
            "{at} should be one of {}",
            Value::Array(options.clone())
        ));
    }
    if let Some(s) = value.as_str()
        && let Some(min) = schema["minLength"].as_u64()
        && (s.chars().count() as u64) < min
    {
        problems.push(format!("{at} should be at least {min} characters long"));
    }
    if let Some(n) = value.as_f64() {
        if let Some(min) = schema["minimum"].as_f64()
            && n < min
        {
            problems.push(format!("{at} should be at least {min}"));
        }
        if let Some(max) = schema["maximum"].as_f64()
            && n > max
        {
            problems.push(format!("{at} should be at most {max}"));
        }
    }
    if let Some(items) = value.as_array() {
        if let Some(min) = schema["minItems"].as_u64()
            && (items.len() as u64) < min
        {
            problems.push(format!("{at} should have at least {min} items"));
        }
        if let Some(max) = schema["maxItems"].as_u64()
            && (items.len() as u64) > max
        {
            problems.push(format!("{at} should have at most {max} items"));
        }
        if schema["items"].is_object() {
            for (i, item) in items.iter().enumerate() {
                walk(item, &schema["items"], &format!("{at}[{i}]"), problems);
            }
        }
    }
    if let Some(obj) = value.as_object() {
        for name in schema["required"].as_array().into_iter().flatten() {
            if let Some(name) = name.as_str()
                && !obj.contains_key(name)
            {
                problems.push(format!("{at} is missing `{name}`"));
            }
        }
        let props = schema["properties"].as_object();
        for (k, v) in obj {
            match props.and_then(|p| p.get(k)) {
                Some(sub) => walk(v, sub, &format!("`{k}`"), problems),
                None if schema["additionalProperties"] == Value::Bool(false) => {
                    problems.push(format!("{at} has `{k}`, which is not allowed"));
                }
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "required": ["name", "year", "tags"],
            "additionalProperties": false,
            "properties": {
                "name": {"type": "string", "minLength": 1},
                "year": {"type": "integer", "minimum": 1000},
                "tags": {"type": "array", "minItems": 1, "items": {"enum": ["a", "b"]}}
            }
        })
    }

    #[test]
    fn a_fitting_answer_has_no_problems() {
        let v = json!({"name": "Ada", "year": 1815, "tags": ["a"]});
        assert!(check(&v, &schema()).is_empty());
    }

    #[test]
    fn each_problem_is_named_in_plain_words() {
        let v = json!({"name": "", "year": 12.5, "tags": ["c"], "extra": 1});
        let p = check(&v, &schema());
        assert!(
            p.contains(&"`name` should be at least 1 characters long".to_string()),
            "{p:?}"
        );
        assert!(
            p.contains(&"`year` should be of type integer".to_string()),
            "{p:?}"
        );
        assert!(
            p.contains(&"`tags`[0] should be one of [\"a\",\"b\"]".to_string()),
            "{p:?}"
        );
        assert!(
            p.contains(&"the answer has `extra`, which is not allowed".to_string()),
            "{p:?}"
        );
        let p = check(&json!({}), &schema());
        assert!(
            p.contains(&"the answer is missing `name`".to_string()),
            "{p:?}"
        );
    }
}
