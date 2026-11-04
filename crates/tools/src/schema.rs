//! The subset of JSON Schema the built-in tools' arguments use: `type`, `enum`, `minLength`,
//! `maxLength`, `minimum`, `maximum`, `items`, `minItems` and `maxItems`. Each refusal is one plain
//! line the model is given as its correction.

use serde_json::Value;

/// Whether `value`, given as the argument `name`, fits `schema`. A `null` counts as not given.
pub(crate) fn fits(name: &str, value: &Value, schema: &Value) -> Result<(), String> {
    if value.is_null() {
        return Ok(());
    }
    if let Some(kind) = schema.get("type").and_then(Value::as_str) {
        let ok = match kind {
            "string" => value.is_string(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "boolean" => value.is_boolean(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            _ => true,
        };
        if !ok {
            let words = match kind {
                "string" => "text",
                "integer" => "a whole number",
                "number" => "a number",
                "boolean" => "true or false",
                "array" => "a list",
                _ => "an object",
            };
            return Err(format!("{name} must be {words}"));
        }
    }
    if let Some(choices) = schema.get("enum").and_then(Value::as_array)
        && !choices.contains(value)
    {
        let names: Vec<String> = choices
            .iter()
            .map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_string))
            .collect();
        return Err(format!("{name} must be one of {}", names.join(", ")));
    }
    let limit = |key: &str| schema.get(key).and_then(Value::as_u64);
    if let Some(text) = value.as_str() {
        let n = text.chars().count() as u64;
        if let Some(min) = limit("minLength")
            && n < min
        {
            return Err(if min == 1 {
                format!("{name} must not be empty")
            } else {
                format!("{name} must be at least {min} characters")
            });
        }
        if let Some(max) = limit("maxLength")
            && n > max
        {
            return Err(format!("{name} must be at most {max} characters"));
        }
    }
    if let Some(n) = value.as_f64() {
        if let Some(min) = schema.get("minimum").and_then(Value::as_f64)
            && n < min
        {
            return Err(format!("{name} must be at least {min}"));
        }
        if let Some(max) = schema.get("maximum").and_then(Value::as_f64)
            && n > max
        {
            return Err(format!("{name} must be at most {max}"));
        }
    }
    if let Some(items) = value.as_array() {
        let n = items.len() as u64;
        if let Some(min) = limit("minItems")
            && n < min
        {
            return Err(format!("{name} must list at least {min}"));
        }
        if let Some(max) = limit("maxItems")
            && n > max
        {
            return Err(format!("{name} must list at most {max}"));
        }
        if let Some(each) = schema.get("items") {
            for (i, item) in items.iter().enumerate() {
                if item.is_null() {
                    return Err(format!("{name} item {} must not be empty", i + 1));
                }
                fits(&format!("{name} item {}", i + 1), item, each)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::fits;
    use serde_json::json;

    #[test]
    fn each_refusal_is_one_plain_line() {
        let page = json!({"type": "integer", "minimum": 1, "maximum": 10000});
        assert_eq!(fits("page", &json!(2), &page), Ok(()));
        assert_eq!(fits("page", &json!(null), &page), Ok(()));
        assert_eq!(
            fits("page", &json!("2"), &page),
            Err("page must be a whole number".into())
        );
        assert_eq!(
            fits("page", &json!(0), &page),
            Err("page must be at least 1".into())
        );
        let name = json!({"type": "string", "minLength": 1, "maxLength": 5});
        assert_eq!(
            fits("name", &json!(""), &name),
            Err("name must not be empty".into())
        );
        assert_eq!(
            fits("name", &json!("abcdef"), &name),
            Err("name must be at most 5 characters".into())
        );
        let op = json!({"type": "string", "enum": ["index", "list"]});
        assert_eq!(
            fits("op", &json!("all"), &op),
            Err("op must be one of index, list".into())
        );
        let of =
            json!({"type": "array", "minItems": 1, "maxItems": 2, "items": {"type": "string"}});
        assert_eq!(
            fits("of", &json!([]), &of),
            Err("of must list at least 1".into())
        );
        assert_eq!(
            fits("of", &json!(["a", "b", "c"]), &of),
            Err("of must list at most 2".into())
        );
        assert_eq!(
            fits("of", &json!(["a", 3]), &of),
            Err("of item 2 must be text".into())
        );
        assert_eq!(
            fits("of", &json!("N1"), &of),
            Err("of must be a list".into())
        );
    }
}
