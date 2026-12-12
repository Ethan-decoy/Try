//! The pinned editor is the authority for formula structure. Never accept a
//! display-parser conversion merely because both strings happen to parse.
mod comparison;
mod text_layout;

pub(crate) use comparison::{AnswerKey, answer_key};
use serde_json::{Value, json};
use slint_math_input::Editor;
pub(crate) use text_layout::native_text_layout;

pub(crate) fn is_latex(input: &str) -> bool {
    input.contains('\\') || input.contains("^{") || input.contains("_{")
}

pub(crate) fn complete(input: &str) -> bool {
    canonical(input).is_some_and(|latex| !latex.trim().is_empty())
}

pub(crate) fn pasted_latex(input: &str) -> Option<String> {
    let mut editor = Editor::new();
    editor.paste(input).ok()?;
    editor.latex().ok()
}

/// Only for explicit literal spellings. Typing and pasting a name can produce
/// different markup, including a closed empty pair of parentheses.
pub(crate) fn matches_literal_preview(latex: &str, spelling: &str) -> bool {
    use slint_math_input::Action;
    let mut editor = Editor::new();
    editor.structured_typing = true;
    if editor.apply(Action::Insert(spelling.into())).is_ok() && editor.latex_preview() == latex {
        return true;
    }
    editor.apply(Action::Clear).is_ok()
        && editor.paste(spelling).is_ok()
        && editor.latex_preview() == latex
}

pub(crate) fn canonical(input: &str) -> Option<String> {
    import(input).map(|(_, latex)| latex)
}

fn import(input: &str) -> Option<(Editor, String)> {
    if input.chars().count() > crate::math_latex::MAX_FORMULA_CHARS {
        return None;
    }
    let mut editor = Editor::new();
    editor.import_latex(input).ok()?;
    let latex = editor.latex().ok()?;
    Some((editor, latex))
}

pub(crate) fn verified_identity(input: &str) -> bool {
    import(input).is_some_and(|(editor, latex)| input == latex && editor_draft(&editor).is_some())
}

pub(crate) fn same(left: &str, right: &str) -> bool {
    let structure = |latex: &str| import(latex).and_then(|(editor, _)| key(&editor));
    match (structure(left), structure(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// Use the editor's versioned public draft format, excluding document IDs and
/// cursor/layout state. Preserve unknown formula properties rather than erase
/// them: a newly supported structure must not become equal to an empty node.
fn key(editor: &Editor) -> Option<Value> {
    let mut draft = editor_draft(editor)?;
    let mut root = draft.get_mut("state")?.get_mut("root")?.take();
    normalize(&mut root);
    Some(root)
}

fn editor_draft(editor: &Editor) -> Option<Value> {
    parse_draft(&editor.draft().ok()?)
}

fn parse_draft(source: &str) -> Option<Value> {
    let draft: Value = serde_json::from_str(source).ok()?;
    if !matches!(draft.get("version")?.as_u64()?, 1 | 2) {
        return None;
    }
    draft.get("state")?.get("root")?.get("nodes")?.as_array()?;
    Some(draft)
}

fn normalize(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("id");
            object.remove("ghost_open");
            for child in object.values_mut() {
                normalize(child);
            }
            if object.get("kind").and_then(Value::as_str) == Some("symbol")
                && object.get("text").and_then(Value::as_str) == Some("'")
            {
                object.insert("text".into(), json!("′"));
            }
            if let Some(Value::Array(nodes)) = object.get_mut("nodes") {
                let mut result: Vec<Value> = vec![];
                for node in std::mem::take(nodes) {
                    // u', u^{'} and u^{\prime} are the same derivative
                    // notation. Quotes inside a text node remain literal.
                    if is_prime(&node) && result.last().is_some_and(|n| !is_prime(n)) {
                        let mut base = result.pop().unwrap();
                        if base.get("kind").and_then(Value::as_str) == Some("script")
                            && base
                                .get("sup")
                                .and_then(|n| n.get("nodes"))
                                .and_then(Value::as_array)
                                .is_some_and(|nodes| {
                                    !nodes.is_empty() && nodes.iter().all(is_prime)
                                })
                        {
                            base["sup"]["nodes"].as_array_mut().unwrap().push(node);
                            result.push(base);
                        } else {
                            result.push(json!({"kind":"script", "base":{"nodes":[base]},
                                "sub":null, "sup":{"nodes":[node]}}));
                        }
                    } else {
                        result.push(node);
                    }
                }
                *nodes = result;
            }
        }
        Value::Array(array) => array.iter_mut().for_each(normalize),
        _ => {}
    }
}

fn is_prime(node: &Value) -> bool {
    node.get("kind").and_then(Value::as_str) == Some("symbol")
        && node.get("text").and_then(Value::as_str) == Some("′")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_or_missing_draft_structure_cannot_be_compared() {
        assert!(parse_draft(r#"{"version":3,"state":{"root":{"nodes":[]}}}"#).is_none());
        assert!(parse_draft(r#"{"version":2,"state":{"root":{}}}"#).is_none());
        assert!(verified_identity(r"\frac{1}{2}"));
        assert!(!verified_identity(r"\frac{1}{}"));
    }

    #[test]
    fn bridge_keys_keep_structure_and_ignore_document_state() {
        assert!(same(r"u'f''(u)", r"u^{\prime}f^{''}(u)"));
        assert!(same(r"a^{u}\ln u", r"{a}^{u}\ln u"));
        for (left, right) in [
            (r"\binom{5}{2}", r"\left(\frac{5}{2}\right)"),
            (r"2^{3}!", r"2^{3!}"),
            (r"\prod_{i=1}^{n}i", r"\prod_{i=1}^{m}i"),
            (r"\text{u'}", r"u'"),
        ] {
            assert!(!same(left, right), "{left} != {right}");
        }
        assert!(!same(r"\unknown", r"\unknown"));
    }
}
