use crate::knowledge::{
    AnswerContent, AnswerMode, AppResult, Card, ContentFormat, KnowledgePack, Library,
};
use crate::tr;
use rand::{Rng, seq::SliceRandom};
use std::collections::HashSet;

/// A failed read can reveal more missing images, for example after copying
/// a profile without its media folder. The hint applies to one draw only.
pub trait ImageSource<T> {
    fn load(&mut self, id: &str) -> AppResult<T>;

    fn available_ids(&self) -> Option<HashSet<String>> {
        None
    }
}

impl<F, T> ImageSource<T> for F
where
    F: FnMut(&str) -> AppResult<T>,
{
    fn load(&mut self, id: &str) -> AppResult<T> {
        self(id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionKey {
    pub pack_id: String,
    pub card_id: String,
}

impl QuestionKey {
    pub fn resolve<'a>(&self, library: &'a Library) -> Option<&'a Card> {
        library
            .packs
            .iter()
            .find(|pack| pack.id == self.pack_id)?
            .cards
            .iter()
            .find(|card| card.id.as_deref() == Some(&self.card_id))
    }
}

#[derive(Clone, Debug)]
pub struct Question {
    pub key: QuestionKey,
    pub card: Card,
}

/// Sample participating cards uniformly, excluding the last card when another
/// is available. This policy has no UI, timers, persisted state or answer history.
pub fn select_question(
    library: &Library,
    previous: Option<&QuestionKey>,
    rng: &mut impl Rng,
) -> Option<Question> {
    select_uniform(
        &library.participating_cards().collect::<Vec<_>>(),
        previous,
        rng,
    )
}

fn select_uniform(
    cards: &[(&KnowledgePack, &Card)],
    previous: Option<&QuestionKey>,
    rng: &mut impl Rng,
) -> Option<Question> {
    if cards.is_empty() {
        return None;
    }
    let skip = previous.filter(|_| cards.len() > 1).and_then(|key| {
        cards.iter().position(|(pack, card)| {
            key.pack_id == pack.id && Some(key.card_id.as_str()) == card.id.as_deref()
        })
    });
    let choice = rng.random_range(0..cards.len() - usize::from(skip.is_some()));
    let (pack, card) = cards[choice + usize::from(skip.is_some_and(|index| choice >= index))];
    Some(Question {
        key: QuestionKey {
            pack_id: pack.id.clone(),
            card_id: card
                .id
                .clone()
                .expect("local cards have stable identifiers"),
        },
        card: card.clone(),
    })
}

/// Uniform selection for display-only practice and unavailable learning profiles.
pub fn select_available<T>(
    library: &Library,
    previous: Option<&QuestionKey>,
    rng: &mut impl Rng,
    images: impl ImageSource<T>,
) -> AppResult<(Question, Option<T>)> {
    with_available_image(
        library.participating_cards().collect(),
        |cards| select_uniform(cards, previous, rng),
        |(_, card)| card,
        images,
    )
}

/// Retry the same policy on the remaining candidates. Remove all references
/// to each failed image for this draw only, preserving candidate order.
pub(crate) fn with_available_image<C, T>(
    mut available: Vec<C>,
    mut choose: impl FnMut(&[C]) -> Option<Question>,
    card: impl Fn(&C) -> &Card,
    mut images: impl ImageSource<T>,
) -> AppResult<(Question, Option<T>)> {
    let mut last_error = None;
    while let Some(question) = choose(&available) {
        let Some(id) = question.card.prompt_image.as_deref() else {
            return Ok((question, None));
        };
        match images.load(id) {
            Ok(image) => return Ok((question, Some(image))),
            Err(error) => {
                let before = available.len();
                // Inspect the directory at most once, only after a read
                // failed. Existing files still have to decode successfully.
                let inventory = if last_error.is_none() {
                    images.available_ids()
                } else {
                    None
                };
                available.retain(|candidate| {
                    card(candidate).prompt_image.as_deref().is_none_or(|other| {
                        other != id && inventory.as_ref().is_none_or(|ids| ids.contains(other))
                    })
                });
                if available.len() == before {
                    return Err(error);
                }
                last_error = Some(error);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| tr!("请先在主窗口开启要练习的题目。").into()))
}

/// Prepared once per card. DPI changes only rasterize these contents again.
#[derive(Clone, Debug, PartialEq)]
pub struct PreparedQuestion {
    pub prompt_image: Option<String>,
    pub mode: AnswerMode,
    pub knowledge_only: bool,
    pub prompt: AnswerContent,
    pub answer: AnswerContent,
    pub options: Vec<AnswerContent>,
    correct_index: Option<usize>,
    equivalent_options: Vec<usize>,
}

impl PreparedQuestion {
    pub fn allows_formula_input(&self) -> bool {
        self.answer.format() == ContentFormat::Formula
    }

    pub fn has_prompt(&self) -> bool {
        !self.prompt.text.trim().is_empty()
            || self
                .prompt
                .latex
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn new(card: &Card, mode: AnswerMode, rng: &mut impl Rng) -> AppResult<Self> {
        let mut result = Self {
            prompt_image: card.prompt_image.clone(),
            mode,
            knowledge_only: false,
            prompt: AnswerContent {
                text: card.prompt.clone(),
                latex: card.prompt_latex.clone(),
            },
            answer: AnswerContent {
                text: card.answer.clone(),
                latex: card.answer_latex.clone(),
            },
            options: vec![],
            correct_index: None,
            equivalent_options: vec![],
        };
        match mode {
            AnswerMode::Input => {}
            AnswerMode::MultipleChoice => {
                if card.distractors.len() != 2 {
                    return Err(tr!("选择题需要两个明确的干扰项。").into());
                }
                let mut choices = vec![(true, result.answer.clone())];
                choices.extend(
                    card.distractors
                        .iter()
                        .cloned()
                        .map(|option| (false, option)),
                );
                choices.shuffle(rng);
                result.correct_index = choices.iter().position(|(correct, _)| *correct);
                result.equivalent_options = choices
                    .iter()
                    .enumerate()
                    .filter_map(|(index, (correct, option))| {
                        (!correct && card.choice_matches_answer(option)).then_some(index)
                    })
                    .collect();
                result.options = choices.into_iter().map(|(_, option)| option).collect();
            }
            AnswerMode::TrueFalse => {
                let statement = card
                    .true_false
                    .as_ref()
                    .ok_or(tr!("判断题需要一个明确的陈述。"))?;
                result.prompt = AnswerContent {
                    text: statement.statement.clone(),
                    latex: statement.statement_latex.clone(),
                };
                result.answer = AnswerContent {
                    text: if statement.is_true { "✓" } else { "✕" }.into(),
                    latex: None,
                };
                result.options = [tr!("正确"), tr!("不正确")]
                    .map(|text| AnswerContent {
                        text: text.into(),
                        latex: None,
                    })
                    .into();
                result.correct_index = Some(usize::from(!statement.is_true));
            }
        }
        Ok(result)
    }

    /// Display the canonical fact. Judgment-only cards pair their statement with ✓ / ✕.
    /// Only explicit equation slots ('= ?' or LaTeX '{?}') are replaced.
    /// Other prompts keep a separate answer rather than guessing a new sentence.
    pub fn knowledge(card: &Card) -> Self {
        let mut result = Self {
            prompt_image: card.prompt_image.clone(),
            mode: AnswerMode::Input,
            knowledge_only: true,
            prompt: AnswerContent {
                text: card.prompt.clone(),
                latex: card.prompt_latex.clone(),
            },
            answer: AnswerContent {
                text: card.answer.clone(),
                latex: card.answer_latex.clone(),
            },
            options: vec![],
            correct_index: None,
            equivalent_options: vec![],
        };
        let equation = |text: &str| {
            text.trim_end()
                .strip_suffix('?')
                .map(str::trim_end)
                .filter(|prefix| prefix.ends_with('='))
                .map(str::to_owned)
        };
        let merged = match (&card.prompt_latex, &card.answer_latex) {
            (None, None) => {
                equation(&card.prompt).map(|prefix| (format!("{prefix} {}", card.answer), None))
            }
            (Some(prompt), Some(answer))
                if card.prompt.contains('=')
                    && card.prompt.matches('?').count() == 1
                    && prompt.matches('?').count() == 1
                    && (equation(prompt).is_some() || prompt.contains("{?}")) =>
            {
                Some((
                    card.prompt.replace('?', &card.answer),
                    Some(prompt.replace('?', &format!("{{{answer}}}"))),
                ))
            }
            _ => None,
        };
        if let Some((text, latex)) = merged {
            result.prompt = AnswerContent { text, latex };
            result.answer = AnswerContent {
                text: String::new(),
                latex: None,
            };
        }
        result
    }

    pub fn accepts_choice(&self, index: usize) -> Option<bool> {
        (index < self.options.len())
            .then(|| self.correct_index == Some(index) || self.equivalent_options.contains(&index))
    }

    pub fn correct_index(&self) -> Option<usize> {
        self.correct_index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn image_only_questions_omit_the_prompt_but_retain_judgment_statements() {
        let mut card = crate::test_fixtures::regression_library().packs[0].cards[0].clone();
        card.prompt.clear();
        card.prompt_latex = None;
        card.prompt_image = Some("a".repeat(64));
        let mut rng = StdRng::seed_from_u64(7);
        for mode in [AnswerMode::Input, AnswerMode::MultipleChoice] {
            let prepared = PreparedQuestion::new(&card, mode, &mut rng).unwrap();
            assert!(!prepared.has_prompt());
            assert_eq!(prepared.prompt_image, card.prompt_image);
            assert_eq!(prepared.answer.text, card.answer);
        }
        let knowledge = PreparedQuestion::knowledge(&card);
        assert!(!knowledge.has_prompt());
        assert_eq!(knowledge.answer.text, card.answer);
        let judgment = PreparedQuestion::new(&card, AnswerMode::TrueFalse, &mut rng).unwrap();
        assert!(judgment.has_prompt());
        assert_eq!(judgment.prompt.text, card.true_false.unwrap().statement);
    }

    #[test]
    fn image_prompt_is_preserved_in_every_answer_and_knowledge_mode() {
        let mut card = crate::test_fixtures::regression_library().packs[0].cards[0].clone();
        card.prompt_image = Some("a".repeat(64));
        let mut rng = StdRng::seed_from_u64(7);
        for mode in AnswerMode::ALL {
            assert_eq!(
                PreparedQuestion::new(&card, mode, &mut rng)
                    .unwrap()
                    .prompt_image,
                card.prompt_image
            );
            assert_eq!(
                crate::card_editor::CardDraft::from(&card)
                    .into_card_for_mode(mode, 0)
                    .prompt_image,
                card.prompt_image
            );
        }
        assert_eq!(
            PreparedQuestion::knowledge(&card).prompt_image,
            card.prompt_image
        );
    }

    #[test]
    fn every_starter_domain_can_be_practiced_independently() {
        let mut library = Library::default();
        let pack_ids: Vec<_> = library.packs.iter().map(|p| p.id.clone()).collect();
        let mut rng = StdRng::seed_from_u64(41);
        for id in pack_ids {
            library.settings.enabled_pack_ids = vec![id.clone()];
            for _ in 0..12 {
                let question = select_question(&library, None, &mut rng).unwrap();
                assert_eq!(question.key.pack_id, id);
                let mode = library.card_answer_mode(&question.key.pack_id, &question.key.card_id);
                let prepared = PreparedQuestion::new(&question.card, mode, &mut rng).unwrap();
                assert!(question.card.accepts(&prepared.answer.text));
            }
        }
    }

    #[test]
    fn selection_respects_participation_and_avoids_immediate_repeat() {
        let mut library = crate::test_fixtures::regression_library();
        let mut rng = StdRng::seed_from_u64(41);
        let first = select_question(&library, None, &mut rng).unwrap();
        for _ in 0..30 {
            let next = select_question(&library, Some(&first.key), &mut rng).unwrap();
            assert_ne!(next.key, first.key);
            assert_eq!(next.key.pack_id, "test_pack");
        }
        library.set_pack_enabled("test_pack", false).unwrap();
        assert!(select_question(&library, None, &mut rng).is_none());
    }

    #[test]
    fn selection_can_repeat_the_only_participating_card() {
        let mut library = crate::test_fixtures::regression_library();
        let pack_id = library.packs[0].id.clone();
        let card_id = library.packs[0].cards[0].id.clone().unwrap();
        library.set_pack_enabled(&pack_id, false).unwrap();
        library.set_card_enabled(&pack_id, &card_id, true).unwrap();
        let mut rng = StdRng::seed_from_u64(41);
        let first = select_question(&library, None, &mut rng).unwrap();
        assert_eq!(
            select_question(&library, Some(&first.key), &mut rng)
                .unwrap()
                .key,
            first.key
        );
    }

    #[test]
    fn selection_qualifies_card_identity_with_the_pack() {
        let mut library = crate::test_fixtures::regression_library();
        library.packs[0].cards.truncate(1);
        let mut other = library.packs[0].clone();
        other.id = "other_pack".into();
        library.import(other.clone(), false).unwrap();
        let mut rng = StdRng::seed_from_u64(41);
        let first = select_question(&library, None, &mut rng).unwrap();
        let next = select_question(&library, Some(&first.key), &mut rng).unwrap();
        assert_ne!(next.key.pack_id, first.key.pack_id);
        assert_eq!(next.key.card_id, first.key.card_id);
    }

    #[test]
    fn choices_have_one_correct_answer_and_preserve_formula_pairing() {
        let library = crate::test_fixtures::regression_library();
        let mut rng = StdRng::seed_from_u64(41);
        let mut correct_positions = std::collections::HashSet::new();
        for card in &library.packs[0].cards {
            let prepared =
                PreparedQuestion::new(card, AnswerMode::MultipleChoice, &mut rng).unwrap();
            assert_eq!(prepared.options.len(), 3);
            let correct: Vec<_> = (0..3)
                .filter(|index| prepared.accepts_choice(*index) == Some(true))
                .collect();
            assert_eq!(correct.len(), 1);
            correct_positions.insert(correct[0]);
            assert_eq!(prepared.options[correct[0]].text, card.answer);
            assert_eq!(prepared.options[correct[0]].latex, card.answer_latex);
            assert_eq!(prepared.accepts_choice(3), None);
            let snapshot = prepared.clone();
            prepared.accepts_choice(correct[0]);
            assert_eq!(prepared, snapshot, "Judging never changes option order");
        }
        assert_eq!(
            correct_positions.len(),
            3,
            "Correct answers can occur in every slot"
        );
    }

    #[test]
    fn true_false_uses_the_declared_truth_and_preserves_the_symbol_for_reports() {
        let library = crate::test_fixtures::regression_library();
        let mut rng = StdRng::seed_from_u64(41);
        let mut truths = std::collections::HashSet::new();
        for card in &library.packs[0].cards {
            let prepared = PreparedQuestion::new(card, AnswerMode::TrueFalse, &mut rng).unwrap();
            let statement = card.true_false.as_ref().unwrap();
            truths.insert(statement.is_true);
            assert_eq!(prepared.prompt.text, statement.statement);
            assert_eq!(
                prepared.answer.text,
                if statement.is_true { "✓" } else { "✕" }
            );
            assert!(prepared.answer.latex.is_none());
            assert_eq!(prepared.accepts_choice(0), Some(statement.is_true));
            assert_eq!(prepared.accepts_choice(1), Some(!statement.is_true));
            assert_eq!(prepared.options.len(), 2);
        }
        assert_eq!(truths.len(), 2);
    }

    #[test]
    fn knowledge_shows_the_fact_without_false_statements_or_answer_options() {
        let library = crate::test_fixtures::regression_library();
        for card in &library.packs[0].cards {
            let original = card.clone();
            let shown = PreparedQuestion::knowledge(card);
            assert!(shown.knowledge_only);
            assert!(shown.options.is_empty());
            assert_eq!(shown.accepts_choice(0), None);
            assert!(!shown.prompt.text.contains('?'));
            assert!(shown.prompt.text.ends_with(&card.answer));
            crate::formula::validate(shown.prompt.latex.as_ref().unwrap()).unwrap();
            assert!(shown.answer.text.is_empty());
            assert_eq!(*card, original);
        }
        let mut card = library.packs[0].cards[0].clone();
        card.prompt = "尝试的英文是什么？".into();
        card.prompt_latex = None;
        card.answer = "try".into();
        card.answer_latex = None;
        let shown = PreparedQuestion::knowledge(&card);
        assert_eq!(shown.prompt.text, card.prompt);
        assert_eq!(shown.answer.text, card.answer);
    }
}
