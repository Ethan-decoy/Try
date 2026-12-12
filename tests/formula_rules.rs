//! Public grading contract for the LaTeX produced by the practice editor.
use r#try::knowledge::{Card, KnowledgePack};
use r#try::math_answer::Assessment;

fn formula(label: &str, reference: &str) -> Card {
    serde_json::from_value(serde_json::json!({
        "prompt": "Q", "answer": label, "answer_latex": reference
    }))
    .unwrap()
}

#[test]
fn a_display_spelling_cannot_extend_the_scope_of_a_power() {
    for label in ["nx¹²", "n*x^12", "(nx)^12"] {
        let card = formula(label, "nx^{12}");
        assert!(card.accepts_edited_formula(r"n\cdot x^{12}"), "{label}");
        assert_eq!(
            card.assess_edited_formula(r"\left(nx\right)^{12}"),
            Assessment::Incorrect,
            "{label}"
        );
    }
    let template =
        KnowledgePack::from_json(include_bytes!("../knowledge_packs/authoring_template.json"))
            .unwrap();
    let card = template
        .cards
        .iter()
        .find(|card| card.id.as_deref() == Some("power_derivative"))
        .unwrap();
    assert!(card.accepts_edited_formula(r"n\cdot x^{n-1}"));
    assert!(!card.accepts_edited_formula(r"\left(nx\right)^{n-1}"));
}

#[test]
fn only_explicit_aliases_can_extend_the_reference() {
    let mut card = formula("0.5", r"\frac{1}{2}");
    assert_eq!(card.assess_edited_formula("0.5"), Assessment::Incorrect);
    card.aliases.push("0.5".into());
    assert!(card.accepts_edited_formula("0.5"));
    card.answer_latex = Some(r"\frac{1}{}".into());
    assert_eq!(card.assess_edited_formula("0.5"), Assessment::CannotAssess);
}

#[test]
fn missing_operands_anywhere_keep_the_attempt_open() {
    let card = formula("x+1", "x+1");
    for input in [
        "x+",
        r"x\cdot",
        r"x\times",
        r"x\div",
        r"x+\,",
        r"\frac{x+}{2}",
        r"\sqrt{x-}",
        r"p^{n⋅}",
        r"\left(x+\right)",
        r"\begin{pmatrix}x+&y\\z&2\end{pmatrix}",
    ] {
        let assessment = card.assess_edited_formula(input);
        assert_eq!(assessment, Assessment::Incomplete, "{input}");
        assert_eq!(assessment.grade(), None);
    }
    for input in ["x", "-x", "x+-2", r"\text{x+}", "A^{+}", "x!"] {
        assert_eq!(
            card.assess_edited_formula(input),
            Assessment::Incorrect,
            "{input}"
        );
    }
}

#[test]
fn an_authored_literal_operator_is_a_valid_answer() {
    for literal in ["+", "x+"] {
        assert!(formula(literal, literal).accepts_edited_formula(literal));
        let mut card = formula("x+1", "x+1");
        card.aliases.push(literal.into());
        assert!(card.accepts_edited_formula(literal));
    }
}
