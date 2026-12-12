use serde_json::{Value, json};

/// Keep structured and legacy spellings distinct, even when their strings match.
#[derive(PartialEq)]
pub(crate) struct AnswerKey(Representation);

#[derive(PartialEq)]
enum Representation {
    Structured(Value),
    Legacy(String),
}

pub(crate) fn answer_key(tex: String) -> Option<AnswerKey> {
    // A legacy spelling might only be readable by Try. Once SMI imports the
    // formula, an unknown draft version must not degrade to text comparison.
    let Some((editor, _)) = super::import(&tex) else {
        return Some(AnswerKey(Representation::Legacy(tex)));
    };
    let mut key = super::key(&editor)?;
    normalize_products(&mut key);
    Some(AnswerKey(Representation::Structured(key)))
}

/// Answer comparison permits scalar multiplication with or without a dot.
/// Keep this separate from the lossless keys used by editing and rendering.
fn normalize_products(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for child in object.values_mut() {
                normalize_products(child);
            }
            if let Some(Value::Array(nodes)) = object.get_mut("nodes") {
                let mut factors: Vec<Value> = Vec::with_capacity(nodes.len());
                let mut previous_group = false;
                for node in nodes.iter() {
                    if !factors.last().is_some_and(function_token)
                        && let Some(body) = scalar_group(node)
                    {
                        // Parentheses delimit a factor. Keep that boundary
                        // when both sides are numeric, e.g. 2(3) versus 23.
                        if factors.last().is_some_and(numeric_symbol)
                            && body.first().is_some_and(numeric_symbol)
                        {
                            factors.push(json!({"kind":"symbol", "text":"·"}));
                        }
                        factors.extend(body.iter().cloned());
                        previous_group = true;
                    } else {
                        if previous_group
                            && factors.last().is_some_and(numeric_symbol)
                            && numeric_symbol(node)
                        {
                            factors.push(json!({"kind":"symbol", "text":"·"}));
                        }
                        factors.push(node.clone());
                        previous_group = false;
                    }
                }
                *nodes = factors;
                let mut result = Vec::with_capacity(nodes.len());
                for (index, node) in nodes.iter().enumerate() {
                    let dot = node.get("kind").and_then(Value::as_str) == Some("symbol")
                        && matches!(node.get("text").and_then(Value::as_str), Some("·" | "⋅"));
                    if dot
                        && let (Some(left), Some(right)) =
                            (index.checked_sub(1).and_then(|i| nodes.get(i)), nodes.get(index + 1))
                        && product_operand(left, false)
                        && product_operand(right, true)
                        // SMI stores digits separately: erasing this dot would
                        // merge two numbers, e.g. 2*3 into the number 23.
                        && !(numeric_symbol(left) && numeric_symbol(right))
                    {
                        continue;
                    }
                    result.push(node.clone());
                }
                *nodes = result;
            }
        }
        Value::Array(array) => array.iter_mut().for_each(normalize_products),
        _ => {}
    }
}

fn scalar_group(node: &Value) -> Option<&Vec<Value>> {
    if node.get("kind").and_then(Value::as_str) != Some("group")
        || node.get("open").and_then(Value::as_str) != Some("(")
        || node.get("close").and_then(Value::as_str) != Some(")")
        || node.get("closed").and_then(Value::as_bool) != Some(true)
    {
        return None;
    }
    let body = node.get("body")?.get("nodes")?.as_array()?;
    let atomic = body.len() == 1 && product_operand(&body[0], false) && !numeric_symbol(&body[0])
        || body.len() == 2
            && function_token(&body[0])
            && body[1].get("kind").and_then(Value::as_str) == Some("group");
    let number = !body.is_empty()
        && body.iter().all(numeric_symbol)
        && body
            .iter()
            .filter_map(|node| node.get("text")?.as_str())
            .collect::<String>()
            .parse::<f64>()
            .is_ok();
    (atomic || number).then_some(body)
}

fn function_token(node: &Value) -> bool {
    node.get("kind").and_then(Value::as_str) == Some("function")
        || node.get("kind").and_then(Value::as_str) == Some("script")
            && node
                .get("base")
                .and_then(|base| base.get("nodes"))
                .and_then(Value::as_array)
                .is_some_and(|nodes| nodes.len() == 1 && function_token(&nodes[0]))
}

fn numeric_symbol(node: &Value) -> bool {
    node.get("kind").and_then(Value::as_str) == Some("symbol")
        && node
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| {
                !text.is_empty() && text.chars().all(|c| c.is_ascii_digit() || c == '.')
            })
}

fn product_operand(node: &Value, start: bool) -> bool {
    match node.get("kind").and_then(Value::as_str) {
        Some("symbol") => node
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| {
                !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || c == '.')
            }),
        Some("function") => start,
        Some("group" | "script" | "fraction" | "root") => true,
        _ => false,
    }
}
