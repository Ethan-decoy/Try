//! One lifetime for the card, its source, all six authoring fields and the
//! image. Saving and checking for changes use the same snapshot.
use super::*;
use r#try::card_editor::truth_symbol;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Selection {
    pub choice: Option<usize>,
    pub truth: Option<bool>,
}

impl Selection {
    pub fn slot(self) -> usize {
        self.choice.unwrap_or(0)
    }
}

#[derive(PartialEq)]
struct Snapshot {
    pack_name: String,
    mode: AnswerMode,
    selection: Selection,
    draft: CardDraft,
}

/// Only the draft knows which input owns a value before the selected option
/// is moved to the front and empty distractors are dropped in V1.
pub(super) enum DraftIssue {
    PackName,
    Field(usize, String),
    CorrectOption,
    Truth,
}

impl Snapshot {
    fn check_required_inputs(&self) -> Result<(), DraftIssue> {
        let draft = &self.draft;
        if self.mode == AnswerMode::TrueFalse || draft.has_judgment {
            if draft.statement.trim().is_empty() {
                return Err(DraftIssue::Field(
                    4,
                    tr!("判断题需要一个明确的陈述。").into(),
                ));
            }
            if self.selection.truth.is_none() {
                return Err(DraftIssue::Truth);
            }
        }
        if draft.prompt.trim().is_empty() && draft.prompt_image.is_none() {
            return Err(DraftIssue::Field(0, tr!("请填写题目或添加图片。").into()));
        }
        let options = [&draft.answer, &draft.choice_one, &draft.choice_two];
        let selected = self.selection.slot();
        if self.mode != AnswerMode::MultipleChoice && options[selected].trim().is_empty() {
            return Err(DraftIssue::Field(selected + 1, tr!("请填写答案。").into()));
        }
        // Non-choice cards may have no distractors, but never just one.
        if self.mode == AnswerMode::MultipleChoice
            || options
                .iter()
                .enumerate()
                .any(|(slot, value)| slot != selected && !value.trim().is_empty())
        {
            if let Some(slot) = options.iter().position(|value| value.trim().is_empty()) {
                return Err(DraftIssue::Field(
                    slot + 1,
                    tr!("请填写选项 {option}。", option = ["A", "B", "C"][slot]),
                ));
            }
            if self.mode == AnswerMode::MultipleChoice && self.selection.choice.is_none() {
                return Err(DraftIssue::CorrectOption);
            }
        }
        Ok(())
    }
}

pub(in crate::app) struct EditorSession {
    target: EditorTarget,
    edit: CardEdit,
    source_mode: AnswerMode,
    pub(super) fields: Box<[Field; 6]>,
    pub(super) image: Option<String>,
    image_projection_pending: bool,
    pub(super) mode: AnswerMode,
    new_card_id: Option<String>,
    initial: Snapshot,
    shown_aliases: String,
}

impl EditorSession {
    pub(super) fn open(
        target: EditorTarget,
        mut draft: CardDraft,
        pack_name: String,
        source_mode: AnswerMode,
        mode: AnswerMode,
    ) -> Self {
        let edit = CardEdit::new(draft.source.take());
        let selection = Selection {
            choice: (!draft.answer.trim().is_empty()).then_some(0),
            truth: draft.has_judgment.then_some(draft.is_true),
        };
        let mut session = Self {
            target,
            source_mode,
            new_card_id: edit
                .source()
                .is_none()
                .then(|| format!("card_{:032x}", rand::random::<u128>())),
            edit,
            mode,
            fields: Box::new([
                Field::new(&draft.prompt, &draft.prompt_latex),
                Field::new(&draft.answer, &draft.answer_latex),
                Field::new(&draft.choice_one, &draft.choice_one_latex),
                Field::new(&draft.choice_two, &draft.choice_two_latex),
                Field::new(&draft.statement, &draft.statement_latex),
                Field::new(&draft.correction, &draft.correction_latex),
            ]),
            image: draft.prompt_image.clone(),
            image_projection_pending: false,
            shown_aliases: draft.aliases.clone(),
            initial: Snapshot {
                pack_name,
                mode,
                selection,
                draft,
            },
        };
        session.project(selection);
        session
    }

    pub(super) fn initial_selection(&self) -> Selection {
        self.initial.selection
    }

    pub(super) fn initial_pack_name(&self) -> &str {
        &self.initial.pack_name
    }

    pub(super) fn initial_aliases(&self) -> &str {
        &self.initial.draft.aliases
    }

    pub(super) fn card_key(&self) -> Option<&QuestionKey> {
        match &self.target {
            EditorTarget::Existing(key) => Some(key),
            _ => None,
        }
    }

    pub(super) fn version(&self, key: QuestionKey) -> AppResult<CardVersion> {
        if self.card_key() != Some(&key) {
            return Err(tr!("题目或题型已改变，请重新打开后再编辑。").into());
        }
        Ok(CardVersion {
            key,
            card: self
                .edit
                .source()
                .ok_or(tr!("这道题已不存在，请重新选择。"))?
                .clone(),
            mode: self.source_mode,
        })
    }

    pub(super) fn show(&mut self, mode: AnswerMode, controls: Controls) {
        self.capture_aliases(controls.selection, &controls.aliases);
        self.mode = mode;
        self.project(controls.selection);
    }

    pub(super) fn replace_image(&mut self, image: Option<String>) {
        if self.image != image {
            self.image = image;
            self.image_projection_pending = true;
        }
    }

    pub(super) fn project_image_change(&mut self, selection: Selection) -> bool {
        if !std::mem::take(&mut self.image_projection_pending) {
            return false;
        }
        self.project(selection);
        true
    }

    fn aliases(&self, slot: usize) -> String {
        self.edit
            .aliases(slot, &option_content(&self.fields[slot + 1]))
    }

    // Capture the text before changing the answer or hiding the text box.
    // An unchanged text box, especially a hidden one, owns no new input.
    pub(super) fn capture_aliases(&mut self, selection: Selection, visible: &str) {
        if self.mode == AnswerMode::Input && self.shown_aliases != visible {
            let slot = selection.slot();
            self.shown_aliases = visible.into();
            self.edit
                .set_aliases(slot, option_content(&self.fields[slot + 1]), visible.into());
        }
    }

    pub(super) fn visible_aliases(&mut self, selection: Selection) -> Option<String> {
        if self.mode != AnswerMode::Input {
            return None;
        }
        let aliases = self.aliases(selection.slot());
        if aliases == self.shown_aliases {
            return None;
        }
        self.shown_aliases.clone_from(&aliases);
        Some(aliases)
    }

    // Run the same projection on page changes, image changes and save. An
    // authored field (including an explicit clear) always wins. No option is
    // moved, and an unselected blank option must remain blank.
    fn project(&mut self, selection: Selection) {
        let options_edited = self.fields[1..=3].iter().any(Field::is_dirty);
        let detached = self.edit.source().is_some()
            && (options_edited || !self.aliases(selection.slot()).trim().is_empty());
        let [prompt, _, _, _, statement, _] = self.fields.as_mut();
        let source = self.edit.source();
        if (self.mode == AnswerMode::TrueFalse || selection.truth.is_some())
            && source.is_none_or(|card| card.true_false.is_none())
            && !statement.is_dirty()
            && let Ok((text, latex)) = prompt.content()
        {
            project_field(statement, &text, &latex);
        }
        let Some(truth) = selection.truth else { return };
        if detached || !self.edit.projects_judgment() {
            return;
        }
        if !prompt.is_dirty()
            && let Ok((text, latex)) = statement.content()
        {
            if self.image.is_some() && source.is_none_or(|card| card.prompt.is_empty()) {
                project_field(prompt, "", "");
            } else {
                project_field(prompt, &text, &latex);
            }
        }
        // Only a new judgment without authored options has an implicit
        // answer. A selected option must always come from that exact slot.
        if source.is_none() && selection.choice.is_none() && !options_edited {
            project_field(&mut self.fields[1], truth_symbol(truth), "");
        }
    }

    fn snapshot(&self, controls: Controls) -> Result<Snapshot, DraftIssue> {
        let statement = &self.fields[4];
        let selection = controls.selection;
        let mut draft = CardDraft {
            prompt_image: self.image.clone(),
            aliases: if self.mode == AnswerMode::Input {
                controls.aliases
            } else {
                self.aliases(selection.slot())
            },
            is_true: selection.truth == Some(true),
            has_judgment: selection.truth.is_some()
                || (statement.is_dirty() && !statement.root.plain().trim().is_empty())
                || self.initial.draft.has_judgment,
            ..Default::default()
        };
        let read = |index: usize| {
            self.fields[index]
                .content()
                .map_err(|error| DraftIssue::Field(index, error))
        };
        (draft.prompt, draft.prompt_latex) = read(0)?;
        (draft.answer, draft.answer_latex) = read(1)?;
        (draft.choice_one, draft.choice_one_latex) = read(2)?;
        (draft.choice_two, draft.choice_two_latex) = read(3)?;
        if draft.has_judgment {
            (draft.statement, draft.statement_latex) = read(4)?;
            (draft.correction, draft.correction_latex) = read(5)?;
        }
        Ok(Snapshot {
            pack_name: controls.pack_name,
            mode: self.mode,
            selection,
            draft,
        })
    }

    pub(super) fn has_changes(&self, controls: Controls) -> bool {
        !self
            .snapshot(controls)
            .is_ok_and(|snapshot| snapshot == self.initial)
    }

    pub(super) fn plan(&mut self, controls: Controls) -> Result<SavePlan, DraftIssue> {
        if matches!(self.target, EditorTarget::NewPack { .. })
            && !(1..=80).contains(&controls.pack_name.trim().chars().count())
        {
            return Err(DraftIssue::PackName);
        }
        let selection = controls.selection;
        self.capture_aliases(selection, &controls.aliases);
        self.project(selection);
        let mut snapshot = self.snapshot(controls)?;
        if self.mode == AnswerMode::TrueFalse && !snapshot.draft.has_judgment {
            // An untouched seeded statement is visible but isn't an authored
            // judgment yet. Use it to direct the user to the missing choice.
            snapshot.draft.statement = self.fields[4]
                .content()
                .map_err(|error| DraftIssue::Field(4, error))?
                .0;
        }
        snapshot.check_required_inputs()?;
        let mut change = self.edit.plan(snapshot.draft, self.mode, selection.slot());
        change.card.id.clone_from(&self.new_card_id);
        Ok(SavePlan {
            target: self.target.clone(),
            mode: self.mode,
            change,
            pack_name: snapshot.pack_name,
            image_changed: self.image != self.initial.draft.prompt_image,
        })
    }
}

fn project_field(field: &mut Field, text: &str, latex: &str) {
    if field
        .content()
        .is_ok_and(|(old, old_latex)| old != text || old_latex != latex)
    {
        *field = Field::new(text, latex);
    }
}

fn option_content(field: &Field) -> AnswerContent {
    let (text, latex) = field
        .content()
        .unwrap_or_else(|_| (field.input(), String::new()));
    AnswerContent {
        text,
        latex: (!latex.trim().is_empty()).then_some(latex),
    }
}
