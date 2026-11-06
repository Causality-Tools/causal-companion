//! A light JSON Schema check for structured answers: the subset the harness's own schemas use
//! (`type`, `properties`, `required`, `additionalProperties: false`, `items`, `enum`, `minItems`,
//! `maxItems`, `minLength`, `minimum`, `maximum`, `anyOf`). Anything else in a schema is not checked.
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
    if let Some(branches) = schema["anyOf"].as_array() {
        any_of(value, branches, at, problems);
    }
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

/// A value fits `anyOf` when it fits one branch. When it fits none, the problems are those of the
/// branch it was meant for: the one whose single-valued `enum` properties (such as `step`) it matches,
/// then the one with the fewest problems, so the retry is told what its own form still needs.
fn any_of(value: &Value, branches: &[Value], at: &str, problems: &mut Vec<String>) {
    let mut closest: Option<(usize, Vec<String>)> = None;
    for branch in branches {
        let mut found = Vec::new();
        walk(value, branch, at, &mut found);
        if found.is_empty() {
            return;
        }
        let misses = tag_misses(value, branch);
        if closest
            .as_ref()
            .is_none_or(|(m, p)| (misses, found.len()) < (*m, p.len()))
        {
            closest = Some((misses, found));
        }
    }
    problems.extend(closest.map(|(_, p)| p).unwrap_or_default());
}

/// How many of a branch's one-value `enum` properties the value holds a different value for.
fn tag_misses(value: &Value, branch: &Value) -> usize {
    let Some(props) = branch["properties"].as_object() else {
        return 0;
    };
    props
        .iter()
        .filter(|(k, p)| {
            p["enum"].as_array().is_some_and(|e| e.len() == 1)
                && value
                    .get(k.as_str())
                    .is_some_and(|v| !p["enum"].as_array().is_some_and(|e| e.contains(v)))
        })
        .count()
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

    #[test]
    fn any_of_fits_one_branch_or_names_what_the_meant_one_needs() {
        let s = json!({"anyOf": [
            {"type": "object", "required": ["step", "calls"], "additionalProperties": false,
             "properties": {"step": {"enum": ["call_tools"]}, "calls": {"type": "array", "minItems": 1}}},
            {"type": "object", "required": ["step", "claims"], "additionalProperties": false,
             "properties": {"step": {"enum": ["final_answer"]}, "claims": {"type": "array"}}}
        ]});
        assert!(check(&json!({"step": "call_tools", "calls": [1]}), &s).is_empty());
        assert!(check(&json!({"step": "final_answer", "claims": []}), &s).is_empty());
        assert_eq!(
            check(&json!({"step": "final_answer"}), &s),
            ["the answer is missing `claims`"]
        );
        assert_eq!(
            check(&json!({"step": "call_tools", "calls": []}), &s),
            ["`calls` should have at least 1 items"]
        );
    }
}
