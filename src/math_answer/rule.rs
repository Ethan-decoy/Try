//! Grade completed mathematical input without depending on a window or a renderer.
use super::{Kind, Node, math_editor, notation, recognize_inline};

/// Only the first two outcomes may be recorded as a review.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Assessment {
    Correct,
    Incorrect,
    Incomplete,
    CannotAssess,
}

impl Assessment {
    pub fn grade(self) -> Option<bool> {
        match self {
            Self::Correct => Some(true),
            Self::Incorrect => Some(false),
            Self::Incomplete | Self::CannotAssess => None,
        }
    }
}

pub(crate) fn assess_edited_formula<'a>(
    latex: &str,
    reference: &str,
    allowed: impl Iterator<Item = &'a str>,
) -> Assessment {
    if latex.trim().is_empty() {
        return Assessment::Incomplete;
    }
    // A strict, complete round trip is positive evidence even if a display
    // conversion cannot represent a nested accent. Never compare previews here.
    if latex == reference
        && crate::math_latex::validate(latex).is_ok()
        && crate::math_structure::verified_identity(latex)
    {
        return Assessment::Correct;
    }
    let Ok(expected) = Formula::compile(reference) else {
        // A fallback label or alias cannot repair a broken reference.
        return Assessment::CannotAssess;
    };
    expected.assess(latex, allowed)
}

struct Formula {
    key: crate::math_structure::AnswerKey,
    missing_operand: bool,
}

impl Formula {
    fn compile(latex: &str) -> Result<Self, Assessment> {
        let node = math_editor::from_latex(latex).map_err(|_| Assessment::CannotAssess)?;
        if !node.complete() {
            return Err(Assessment::Incomplete);
        }
        node.validate().map_err(|_| Assessment::CannotAssess)?;
        Ok(Self {
            key: notation(&node).ok_or(Assessment::CannotAssess)?,
            missing_operand: missing_operand(&node),
        })
    }

    fn assess<'a>(&self, latex: &str, aliases: impl Iterator<Item = &'a str>) -> Assessment {
        let supplied = Self::compile(latex);
        if supplied.as_ref().is_ok_and(|input| input.key == self.key) {
            return Assessment::Correct;
        }
        // An explicitly authored symbol or spelling (e.g. "+" or "x+")
        // can stand alone. An actually empty fraction slot still cannot.
        let accepted = aliases.map(str::trim).any(|spelling| {
            if supplied.is_ok() && latex.trim() == spelling {
                return true;
            }
            match recognize_inline(spelling, true) {
                Some(alias) => supplied.as_ref().is_ok_and(|input| {
                    notation(&alias).as_ref() == Some(&input.key)
                        || named_atomic_script(&alias)
                            && crate::math_structure::same(latex, spelling)
                }),
                // A named literal such as transpose() has an empty argument.
                None => {
                    (supplied.is_ok() || closed_literal_call(spelling))
                        && literal_editor_spelling(latex, spelling)
                }
            }
        });
        if accepted {
            return Assessment::Correct;
        }
        match supplied {
            Err(reason) => reason,
            Ok(input) if input.missing_operand => Assessment::Incomplete,
            Ok(_) => Assessment::Incorrect,
        }
    }
}

/// A complete editor document can still end a row with an infix operator.
/// Check each expression separately, including fraction slots and grid cells.
/// A standalone superscript sign (Na⁺) and text spans are not unfinished rows.
pub(super) fn missing_operand(node: &Node) -> bool {
    if node.kind == Kind::Row
        && let Some(last) = node.children.iter().rfind(|part| part.kind != Kind::Space)
        && match last.kind {
            Kind::Literal => matches!(
                last.value.as_str(),
                "+" | "-" | "−" | "*" | "×" | "·" | "⋅" | "/" | "÷" | "=" | "<" | ">"
            ),
            Kind::Symbol => matches!(
                last.value.as_str(),
                "cdot" | "times" | "div" | "pm" | "mp" | "leq" | "geq" | "neq" | "approx"
            ),
            // The practice keyboard can emit a multiplication dot in a text wrapper.
            Kind::Text => matches!(last.value.as_str(), "·" | "⋅"),
            _ => false,
        }
    {
        return true;
    }
    node.children.iter().any(missing_operand)
}

// A term such as sp^3 is also written as a flat LaTeX letter run with a
// one-character script. Compare that spelling only for a declared alias.
fn named_atomic_script(alias: &Node) -> bool {
    matches!(alias.kind, Kind::Power | Kind::Subscript | Kind::SubSup)
        && alias.children.first().is_some_and(|base| {
            base.kind == Kind::Literal
                && base.value.len() > 1
                && base.value.bytes().all(|c| c.is_ascii_alphabetic())
        })
        && alias.children.iter().skip(1).all(|script| {
            script.kind == Kind::Literal
                && script.value.len() == 1
                && script.value.bytes().all(|c| c.is_ascii_alphanumeric())
        })
}

pub(crate) fn matches_edited_literal(latex: &str, spelling: &str) -> bool {
    closed_literal_call(spelling)
        && recognize_inline(spelling, true).is_none()
        && literal_editor_spelling(latex, spelling)
}

// Only a named empty call may be a literal answer with an empty argument.
// An author-supplied alias must never turn unfinished TeX into a review.
fn closed_literal_call(spelling: &str) -> bool {
    spelling.strip_suffix("()").is_some_and(|name| {
        name.starts_with(char::is_alphabetic)
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    })
}

fn literal_editor_spelling(latex: &str, spelling: &str) -> bool {
    if spelling.is_empty() || latex.trim().is_empty() {
        return false;
    }
    latex.trim() == spelling
        || math_editor::from_latex(latex).is_ok_and(|node| node.is_text() && node.value == spelling)
        || crate::math_structure::matches_literal_preview(latex, spelling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reliable_answers_are_distinct_from_incomplete_or_unreadable_input() {
        let check = |input, reference| assess_edited_formula(input, reference, std::iter::empty());
        assert_eq!(check(r"\frac{1}{}", "x"), Assessment::Incomplete);
        let unfinished = r"\frac{1}{}";
        assert!(!matches_edited_literal(unfinished, unfinished));
        assert_eq!(
            assess_edited_formula(unfinished, "x", [unfinished].into_iter()),
            Assessment::Incomplete
        );
        assert_eq!(check("x", r"\frac{1}{}"), Assessment::CannotAssess);
        assert_eq!(
            assess_edited_formula("x", unfinished, ["x"].into_iter()),
            Assessment::CannotAssess
        );
        assert_eq!(check("x", r"\unknown{x}"), Assessment::CannotAssess);
        assert_eq!(check("x", "y"), Assessment::Incorrect);
        assert_eq!(check("x", "x"), Assessment::Correct);
        assert_eq!(check("x", r"\frac{1}{}").grade(), None);
        assert_eq!(check(r"\frac{1}{}", "x").grade(), None);
        assert_eq!(
            check(r"\frac{\overline{x}}{y}", r"\frac{\overline{x}}{y}").grade(),
            Some(true)
        );
        assert_eq!(
            check(r"\frac{x}{y}", r"\frac{\overline{x}}{y}").grade(),
            Some(false)
        );
    }
}
