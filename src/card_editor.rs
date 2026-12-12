use crate::knowledge::{AnswerContent, AnswerMode, AppResult, Card, TrueFalse};
use crate::tr;

/// Stable slots live for the duration of an edit. Only the final V1 conversion
/// moves the selected slot into the answer position.
#[derive(Clone, Debug, Default)]
pub struct CardEdit {
    source: Option<Box<Card>>,
    aliases: [Option<(AnswerContent, String)>; 3],
}

impl CardEdit {
    pub fn new(source: Option<Box<Card>>) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    pub fn source(&self) -> Option<&Card> {
        self.source.as_deref()
    }

    /// V1 does not store provenance. Only the complete generated pair is
    /// eligible to follow a judgment after the card has been reopened.
    pub fn projects_judgment(&self) -> bool {
        self.source().is_none_or(generated_pair)
    }

    pub fn set_aliases(&mut self, slot: usize, answer: AnswerContent, aliases: String) {
        self.aliases[slot] = Some((answer, aliases));
    }

    /// An explicit empty string is an edit too. Changing the answer hides
    /// aliases for its previous spelling. Undo brings them back.
    pub fn aliases(&self, slot: usize, answer: &AnswerContent) -> String {
        if let Some((owner, text)) = &self.aliases[slot]
            && same_answer(owner, answer)
        {
            return text.clone();
        }
        if slot == 0
            && let Some(source) = self.source()
            && same_answer(
                &AnswerContent {
                    text: source.answer.clone(),
                    latex: source.answer_latex.clone(),
                },
                answer,
            )
        {
            return source.aliases.join("\n");
        }
        String::new()
    }

    /// The editor has already projected untouched fields. In particular, an
    /// empty prompt or answer may now be an explicit edit, not a default.
    pub fn plan(&self, mut draft: CardDraft, mode: AnswerMode, slot: usize) -> CardChange {
        draft.source = self.source.clone();
        draft.select_option(slot);
        draft.aliases = self.aliases(
            slot,
            &AnswerContent {
                text: draft.answer.clone(),
                latex: optional(draft.answer_latex.clone()),
            },
        );
        draft.plan_projected(mode)
    }
}

fn same_answer(left: &AnswerContent, right: &AnswerContent) -> bool {
    match (&left.latex, &right.latex) {
        (Some(a), Some(b)) => a == b || crate::math_answer::matches_formula(a, b, &[]),
        (None, None) => left.text.trim() == right.text.trim(),
        _ => false,
    }
}

/// V1 cannot say whether a matching ordinary answer was generated. Let
/// the author choose before overwriting a possibly independent answer.
#[derive(Clone, Debug, PartialEq)]
pub struct CardChange {
    pub card: Card,
    pub keep_answer: Option<String>,
}

impl CardChange {
    pub fn resolve(mut self, link: bool) -> Card {
        if !link && let Some(answer) = self.keep_answer {
            self.card.answer = answer;
        }
        self.card
    }
}

/// A quick edit updates the canonical answer while retaining the rest of the card.
pub fn with_answer(card: &Card, input: &str) -> AppResult<Card> {
    let input = input.trim();
    if input.is_empty() || input.chars().count() > 1000 {
        return Err(tr!("答案须为 1 至 1000 个字符。").into());
    }
    if input == card.answer.trim() {
        return Ok(card.clone());
    }
    let mut field =
        crate::math_editor::Field::new(&card.answer, card.answer_latex.as_deref().unwrap_or(""));
    field.update(input)?;
    let (text, latex) = field.content()?;
    let mut updated = card.clone();
    updated.answer = text;
    updated.answer_latex = optional(latex);
    updated.discard_stale_aliases(card);
    Ok(updated)
}

/// Text fields stay in a draft until the complete card passes library validation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardDraft {
    /// Stable author input for lossless merges, never serialized into a pack.
    pub source: Option<Box<Card>>,
    pub prompt_image: Option<String>,
    pub prompt: String,
    pub answer: String,
    pub aliases: String,
    pub prompt_latex: String,
    pub answer_latex: String,
    pub choice_one: String,
    pub choice_two: String,
    pub choice_one_latex: String,
    pub choice_two_latex: String,
    pub has_judgment: bool,
    pub statement: String,
    pub statement_latex: String,
    pub is_true: bool,
    pub correction: String,
    pub correction_latex: String,
}

impl From<&Card> for CardDraft {
    fn from(card: &Card) -> Self {
        let mut draft = Self {
            source: Some(Box::new(card.clone())),
            prompt_image: card.prompt_image.clone(),
            prompt: card.prompt.clone(),
            answer: card.answer.clone(),
            aliases: card.aliases.join("\n"),
            prompt_latex: card.prompt_latex.clone().unwrap_or_default(),
            answer_latex: card.answer_latex.clone().unwrap_or_default(),
            ..Self::default()
        };
        for (index, option) in card.distractors.iter().enumerate() {
            if index == 0 {
                draft.choice_one = option.text.clone();
                draft.choice_one_latex = option.latex.clone().unwrap_or_default();
            }
            if index == 1 {
                draft.choice_two = option.text.clone();
                draft.choice_two_latex = option.latex.clone().unwrap_or_default();
            }
        }
        if let Some(statement) = &card.true_false {
            draft.has_judgment = true;
            draft.statement = statement.statement.clone();
            draft.statement_latex = statement.statement_latex.clone().unwrap_or_default();
            draft.is_true = statement.is_true;
            draft.correction = statement.correction.clone();
            draft.correction_latex = statement.correction_latex.clone().unwrap_or_default();
        }
        draft
    }
}

fn generated_pair(source: &Card) -> bool {
    let Some(judgment) = &source.true_false else {
        return false;
    };
    ((source.prompt == judgment.statement && source.prompt_latex == judgment.statement_latex)
        || (source.prompt_image.is_some()
            && source.prompt.is_empty()
            && source.prompt_latex.is_none()))
        && source.answer == truth_symbol(judgment.is_true)
        && judgment.correction == source.answer
        && judgment.correction_latex.is_none()
        && source.answer_latex.is_none()
        && source.aliases.is_empty()
        && source.distractors.is_empty()
}

impl CardDraft {
    fn follows_judgment(&self) -> bool {
        let Some(source) = self.source.as_deref() else {
            return false;
        };
        generated_pair(source)
            && ((self.prompt == source.prompt
                && self.prompt_latex == source.prompt_latex.as_deref().unwrap_or_default())
                // The editor may have already shown this projected prompt.
                || (self.prompt == self.statement && self.prompt_latex == self.statement_latex))
            && self.answer == source.answer
            && self.answer_latex.is_empty()
            && self.aliases.is_empty()
            && self.choice_one.is_empty()
            && self.choice_two.is_empty()
    }

    pub fn into_card_for_mode(mut self, mode: AnswerMode, correct_choice: usize) -> Card {
        self.select_option(correct_choice);
        self.plan(mode).card
    }

    fn select_option(&mut self, correct_choice: usize) {
        // The selection belongs to the options, even when a different mode
        // is visible at save time.
        match correct_choice {
            1 => {
                std::mem::swap(&mut self.answer, &mut self.choice_one);
                std::mem::swap(&mut self.answer_latex, &mut self.choice_one_latex);
                self.aliases.clear();
            }
            2 => {
                std::mem::swap(&mut self.answer, &mut self.choice_two);
                std::mem::swap(&mut self.answer_latex, &mut self.choice_two_latex);
                self.aliases.clear();
            }
            _ => {}
        }
    }

    pub fn plan(mut self, mode: AnswerMode) -> CardChange {
        // Standalone drafts have no authoring session to supply defaults.
        if self.source.is_none() && mode == AnswerMode::TrueFalse {
            if self.prompt.trim().is_empty() && self.prompt_image.is_none() {
                self.prompt.clone_from(&self.statement);
                self.prompt_latex.clone_from(&self.statement_latex);
            }
            if self.answer.trim().is_empty() {
                self.answer = truth_symbol(self.is_true).into();
            }
        } else if (self.has_judgment || mode == AnswerMode::TrueFalse)
            && self.follows_judgment()
            && (!self.prompt.is_empty() || self.prompt_image.is_none())
        {
            self.prompt.clone_from(&self.statement);
            self.prompt_latex.clone_from(&self.statement_latex);
        }
        self.plan_projected(mode)
    }

    fn plan_projected(mut self, mode: AnswerMode) -> CardChange {
        let mut keep_answer = None;
        self.has_judgment |= mode == AnswerMode::TrueFalse;
        if self.has_judgment {
            // A session may have deliberately reset the projected prompt to
            // its original value. Only the authoring session knows this.
            let symbol = truth_symbol(self.is_true);
            if self.follows_judgment() && self.answer != symbol {
                keep_answer = Some(self.answer.clone());
                self.answer = symbol.into();
            }
            let generated_correction = self
                .source
                .as_ref()
                .and_then(|card| card.true_false.as_ref())
                .is_some_and(|old| {
                    old.correction == truth_symbol(old.is_true) && self.correction == old.correction
                });
            if self.correction_latex.is_empty()
                && (self.correction.trim().is_empty() || generated_correction)
            {
                self.correction = symbol.into();
            }
        }
        CardChange {
            card: self.into_card(),
            keep_answer,
        }
    }

    pub fn into_card(self) -> Card {
        let mut distractors = vec![];
        for (text, latex) in [
            (self.choice_one, self.choice_one_latex),
            (self.choice_two, self.choice_two_latex),
        ] {
            if !text.trim().is_empty() || !latex.trim().is_empty() {
                distractors.push(AnswerContent {
                    text,
                    latex: optional(latex),
                });
            }
        }
        let correction = if self.has_judgment && self.is_true && self.correction.trim().is_empty() {
            (self.statement.clone(), self.statement_latex.clone())
        } else {
            (self.correction, self.correction_latex)
        };
        // A line-oriented text box cannot distinguish a multiline alias
        // from several aliases. Keep the original array until it is edited.
        let aliases = match self.source {
            Some(source) if source.aliases.join("\n") == self.aliases => source.aliases,
            _ => self
                .aliases
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        };
        Card {
            prompt_image: self.prompt_image,
            id: None,
            prompt: self.prompt,
            answer: self.answer,
            aliases,
            prompt_latex: optional(self.prompt_latex),
            answer_latex: optional(self.answer_latex),
            distractors,
            true_false: self.has_judgment.then_some(TrueFalse {
                statement: self.statement,
                statement_latex: optional(self.statement_latex),
                is_true: self.is_true,
                correction: correction.0,
                correction_latex: optional(correction.1),
            }),
        }
    }
}

pub fn truth_symbol(is_true: bool) -> &'static str {
    if is_true { "✓" } else { "✕" }
}

fn optional(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_only_prompts_survive_editing_in_every_mode() {
        let mut card = crate::test_fixtures::regression_library().packs[0].cards[0].clone();
        card.prompt.clear();
        card.prompt_latex = None;
        card.prompt_image = Some("a".repeat(64));
        for mode in AnswerMode::ALL {
            let saved = CardDraft::from(&card).into_card_for_mode(mode, 0);
            assert!(saved.prompt.is_empty());
            assert!(saved.prompt_latex.is_none());
            assert_eq!(saved.prompt_image, card.prompt_image);
            assert_eq!(saved.answer, card.answer);
        }
    }

    #[test]
    fn existing_content_round_trips_through_an_editor_draft() {
        for original in &crate::test_fixtures::regression_library().packs[0].cards {
            let mut rebuilt = CardDraft::from(original).into_card();
            rebuilt.id = original.id.clone();
            assert_eq!(&rebuilt, original);
        }
    }

    #[test]
    fn changing_the_prompt_preserves_alias_boundaries_and_formula_source() {
        let card: Card = serde_json::from_str(
            r#"{"prompt":"Q","answer":"x","answer_latex":" x ",
                "aliases":["ab\ncd"," padded ","one\r\ntwo"],
                "distractors":[{"text":"y","latex":" y "},{"text":"z","latex":" z "}],
                "true_false":{"statement":"S","statement_latex":" S ","is_true":true,
                    "correction":"T","correction_latex":" T "}}"#,
        )
        .unwrap();
        let mut draft = CardDraft::from(&card);
        draft.prompt = "Updated".into();
        let result = draft.into_card_for_mode(AnswerMode::Input, 0);
        assert!(!result.accepts("ab"));
        assert!(result.accepts("ab\ncd"));
        assert_eq!(
            result,
            Card {
                prompt: "Updated".into(),
                ..card
            }
        );

        let mut draft = CardDraft::from(&result);
        draft.aliases = " new \n\nother".into();
        assert_eq!(draft.into_card().aliases, ["new", "other"]);
    }

    #[test]
    fn independent_symbol_answers_do_not_follow_judgment_edits() {
        for answer in ["✓", "✕"] {
            let card: Card = serde_json::from_value(serde_json::json!({
                "prompt": "Which symbol?", "answer": answer,
                "true_false": {"statement":"A different question", "is_true":false, "correction":"✕"}
            })).unwrap();
            let mut draft = CardDraft::from(&card);
            draft.is_true = true;
            draft.statement = "Updated statement".into();
            let saved = draft.into_card_for_mode(AnswerMode::TrueFalse, 0);
            assert_eq!(saved.answer, answer);
            assert_eq!(saved.prompt, card.prompt);
            assert_eq!(saved.true_false.unwrap().correction, "✓");
        }
    }

    #[test]
    fn true_statement_can_reuse_its_own_content_as_feedback() {
        let card = CardDraft {
            prompt: "A fact?".into(),
            answer: "Yes".into(),
            has_judgment: true,
            is_true: true,
            statement: "A fact is true".into(),
            ..Default::default()
        }
        .into_card();
        assert_eq!(card.true_false.unwrap().correction, "A fact is true");
    }

    #[test]
    fn selecting_a_correct_option_moves_its_formula_and_discards_old_answer_aliases() {
        let draft = CardDraft {
            prompt: "1+1=?".into(),
            answer: "3".into(),
            aliases: "three".into(),
            choice_one: "2".into(),
            choice_one_latex: "2".into(),
            choice_two: "4".into(),
            ..Default::default()
        };
        let card = draft.into_card_for_mode(AnswerMode::MultipleChoice, 1);
        assert_eq!(card.answer, "2");
        assert_eq!(card.answer_latex.as_deref(), Some("2"));
        assert!(card.aliases.is_empty());
        assert_eq!(card.distractors[0].text, "3");
        assert!(card.distractors[0].latex.is_none());
    }

    #[test]
    fn judgment_needs_only_a_statement_and_truth_choice() {
        let card = CardDraft {
            statement: "1+1=3".into(),
            is_true: false,
            ..Default::default()
        }
        .into_card_for_mode(AnswerMode::TrueFalse, 0);
        assert_eq!(card.prompt, "1+1=3");
        assert_eq!(card.answer, "✕");
        assert_eq!(card.true_false.as_ref().unwrap().correction, "✕");
        let mut pack = crate::test_fixtures::regression_library().packs[0].clone();
        pack.cards = vec![card.clone()];
        pack.validate().unwrap();

        let mut edited = CardDraft::from(&card);
        edited.statement = "1+1=2".into();
        edited.is_true = true;
        let updated = edited.into_card_for_mode(AnswerMode::TrueFalse, 0);
        assert_eq!(updated.prompt, "1+1=2");
        assert_eq!(updated.answer, "✓");
        assert_eq!(updated.true_false.unwrap().correction, "✓");

        let fact = &crate::test_fixtures::regression_library().packs[0].cards[2];
        let mut edited = CardDraft::from(fact);
        edited.is_true = !edited.is_true;
        let updated = edited.into_card_for_mode(AnswerMode::TrueFalse, 0);
        assert_eq!(updated.prompt, fact.prompt);
        assert_eq!(updated.answer, fact.answer);
    }

    #[test]
    fn quick_answers_recognize_notation_and_retain_unrelated_card_content() {
        let original = &crate::test_fixtures::regression_library().packs[0].cards[2];
        let same = with_answer(original, r"\frac{\sqrt{3}}{2}").unwrap();
        assert!(same.accepts("sqrt(3)/2"));
        assert_eq!(same.aliases, original.aliases);
        assert_eq!(same.prompt, original.prompt);
        assert_eq!(same.distractors, original.distractors);
        assert_eq!(same.true_false, original.true_false);
        assert_eq!(same.id, original.id);

        let changed = with_answer(original, "3/5").unwrap();
        assert!(changed.accepts("3/5"));
        assert!(!changed.accepts(&original.answer));
        assert!(changed.aliases.is_empty());
        assert!(changed.answer_latex.is_some());
        assert_eq!(changed.prompt_latex, original.prompt_latex);
    }

    #[test]
    fn quick_edit_preserves_the_content_format() {
        let mut card = crate::test_fixtures::regression_library().packs[0].cards[2].clone();
        card.answer_latex = None;
        for input in [r"C:\src\main.rs", "x_i", "map_err(e)", "sqrt("] {
            let saved = with_answer(&card, input).unwrap();
            assert_eq!(saved.answer, input);
            assert!(saved.answer_latex.is_none());
        }

        card.answer_latex = Some(r"\frac{1}{2}".into());
        let saved = with_answer(&card, "x_i").unwrap();
        assert!(saved.answer_latex.is_some());
        assert!(saved.accepts("x_{i}"));
        assert!(with_answer(&card, "sqrt(").is_err());
    }

    #[test]
    fn quick_answers_reject_incomplete_input_and_conflicting_choices_atomically() {
        let mut library = crate::test_fixtures::regression_library();
        let card = library.packs[0].cards[2].clone();
        for input in ["", "sqrt(", "sqrt()/2", r"\frac{1}"] {
            assert!(with_answer(&card, input).is_err(), "{input}");
        }
        assert!(with_answer(&card, &"x".repeat(1001)).is_err());
        let before = library.clone();
        let conflicting = with_answer(&card, &card.distractors[0].text).unwrap();
        assert!(
            library
                .save_card_with_mode(
                    "test_pack",
                    card.id.as_deref(),
                    conflicting,
                    AnswerMode::Input,
                )
                .is_err()
        );
        assert_eq!(library, before);
    }

    #[test]
    fn quick_text_answers_remain_text_and_unchanged_answers_keep_their_source() {
        let card = CardDraft {
            prompt: "尝试的英文？".into(),
            answer: "try".into(),
            aliases: "attempt".into(),
            ..Default::default()
        }
        .into_card();
        assert_eq!(with_answer(&card, " try ").unwrap(), card);
        let changed = with_answer(&card, "give it a try").unwrap();
        assert_eq!(changed.answer, "give it a try");
        assert!(changed.answer_latex.is_none());
        assert!(changed.aliases.is_empty());
    }
}
