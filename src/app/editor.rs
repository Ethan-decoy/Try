//! Question drafts and mixed text/math authoring in the main window.
use super::*;
use r#try::card_editor::{CardChange, CardEdit};
use r#try::knowledge::{Card, ContentFormat};

#[derive(Clone, PartialEq)]
pub(super) struct CardVersion {
    pub key: QuestionKey,
    pub card: Card,
    pub mode: AnswerMode,
}

impl CardVersion {
    pub fn capture(library: &Library, key: QuestionKey) -> Option<Self> {
        let card = key.resolve(library)?;
        let mode = library.card_answer_mode(&key.pack_id, &key.card_id);
        Some(Self {
            key,
            card: card.clone(),
            mode,
        })
    }

    pub fn verify(&self, library: &Library) -> AppResult<()> {
        if self.key.resolve(library) == Some(&self.card)
            && self.mode == library.card_answer_mode(&self.key.pack_id, &self.key.card_id)
        {
            Ok(())
        } else {
            Err(tr!("题目或题型已改变，请重新打开后再编辑。").into())
        }
    }
}

pub(super) struct JudgmentConfirmation {
    change: CardChange,
    version: CardVersion,
    mode: AnswerMode,
    quick: bool,
}

mod session;
pub(super) use session::EditorSession;
use session::{DraftIssue, Selection};

#[derive(Clone)]
enum EditorTarget {
    NewPack { id: String },
    NewCard { pack_id: String },
    Existing(QuestionKey),
}

// Slint owns only the live selection and text controls. Take one sample for
// each operation. All content, including inactive fields, lives in the session.
struct Controls {
    selection: Selection,
    aliases: String,
    pack_name: String,
}

impl Controls {
    fn read(window: &MainWindow) -> Self {
        Self {
            selection: Selection::read(window),
            aliases: window.get_editor_aliases().to_string(),
            pack_name: window.get_editor_pack_name().to_string(),
        }
    }
}

impl Selection {
    fn read(window: &MainWindow) -> Self {
        Self {
            choice: usize::try_from(window.get_editor_correct_choice())
                .ok()
                .filter(|&i| i < 3),
            truth: match window.get_editor_truth_choice() {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            },
        }
    }
}

struct SavePlan {
    target: EditorTarget,
    mode: AnswerMode,
    change: CardChange,
    pack_name: String,
    image_changed: bool,
}

enum SaveOutcome {
    Saved,
    AddedCard,
    AwaitingConfirmation,
}

impl App {
    pub(super) fn editor_fields(&self) -> std::cell::Ref<'_, [Field]> {
        std::cell::Ref::map(self.editor.borrow(), |session| {
            session
                .as_ref()
                .map_or(&[][..], |session| session.fields.as_slice())
        })
    }

    pub(super) fn editor_fields_mut(&self) -> std::cell::RefMut<'_, [Field]> {
        std::cell::RefMut::map(self.editor.borrow_mut(), |session| {
            session
                .as_mut()
                .map_or(&mut [][..], |session| session.fields.as_mut_slice())
        })
    }

    pub(super) fn editor_image(&self) -> Option<String> {
        self.editor.borrow().as_ref()?.image.clone()
    }

    pub(super) fn change_editor_image(&self, image: Option<String>) -> AppResult<()> {
        self.editor
            .borrow_mut()
            .as_mut()
            .ok_or(tr!("窗口已关闭。"))?
            .replace_image(image);
        // A drop can finish while a generated prompt is being edited in ƒ.
        // Keep its original field intact until Apply or Cancel resolves it.
        if !matches!(
            self.structured_math.borrow().as_ref(),
            Some((MathTarget::Content { .. }, _))
        ) {
            self.project_editor_image();
        }
        Ok(())
    }

    pub(super) fn project_editor_image(&self) {
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        let changed = self
            .editor
            .borrow_mut()
            .as_mut()
            .is_some_and(|session| session.project_image_change(Selection::read(window)));
        if changed {
            self.render_editor_preview();
            if window.get_math_active_field() == 0 {
                self.refresh_math(true);
            }
        }
    }

    pub(super) fn edited_card_key(&self) -> Option<QuestionKey> {
        self.editor.borrow().as_ref()?.card_key().cloned()
    }

    pub(super) fn editor_has_changes(&self, window: &MainWindow) -> bool {
        let controls = Controls::read(window);
        self.editor.borrow().as_ref().is_some_and(|session| {
            self.image_task
                .borrow()
                .as_ref()
                .is_some_and(|(revision, _)| *revision == self.image_revision.get())
                || self
                    .structured_math
                    .borrow()
                    .as_ref()
                    .is_some_and(|(target, session)| {
                        matches!(target, MathTarget::Content { .. }) && session.has_changes()
                    })
                || session.has_changes(controls)
        })
    }

    pub(super) fn set_editor_answer_mode(&self, index: i32) {
        if self.pending_card_delete.borrow().is_some() || self.pending_judgment.borrow().is_some() {
            return;
        }
        let Some(mode) = usize::try_from(index)
            .ok()
            .and_then(|index| AnswerMode::ALL.get(index).copied())
        else {
            return;
        };
        if !self.finish_active_field() {
            return;
        }
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else { return };
        let controls = Controls::read(window);
        {
            let mut editor = self.editor.borrow_mut();
            let Some(session) = editor.as_mut() else {
                return;
            };
            session.show(mode, controls);
        }
        window.set_editor_answer_mode(index);
        self.show_aliases(window);
        window.set_editor_error("".into());
        window.set_math_active_field(-1);
        window.invoke_reset_editor_scroll();
        self.render_editor_preview();
    }

    pub(super) fn capture_aliases(&self, window: &MainWindow) {
        let selection = Selection::read(window);
        let aliases = window.get_editor_aliases();
        if let Some(session) = self.editor.borrow_mut().as_mut() {
            session.capture_aliases(selection, aliases.as_str());
        }
    }

    pub(super) fn show_aliases(&self, window: &MainWindow) {
        let selection = Selection::read(window);
        let aliases = self
            .editor
            .borrow_mut()
            .as_mut()
            .and_then(|session| session.visible_aliases(selection));
        if let Some(aliases) = aliases {
            if !aliases.is_empty() {
                window.set_editor_extra(true);
            }
            window.set_editor_aliases(aliases.into());
        }
    }

    pub(super) fn open_editor(
        &self,
        index: Option<i32>,
        new_pack: bool,
        requested_mode: Option<AnswerMode>,
    ) {
        self.close_structured_math_for(false);
        if self.pending_delete.borrow().is_some()
            || self.pending_import.borrow().is_some()
            || self.pending_card_delete.borrow().is_some()
            || self.pending_judgment.borrow().is_some()
        {
            return;
        }
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        let library = self.library.borrow();
        let (target, draft, name, title, mode) = if new_pack {
            let id = loop {
                use rand::Rng;
                let id = format!("pack_{:016x}", rand::rng().random::<u64>());
                if !library.packs.iter().any(|p| p.id == id) {
                    break id;
                }
            };
            (
                EditorTarget::NewPack { id },
                CardDraft::default(),
                String::new(),
                tr!("新建知识包"),
                AnswerMode::Input,
            )
        } else {
            let Some(pack) = library.packs.get(self.selected_pack.get()) else {
                return;
            };
            let card = index
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| pack.cards.get(i));
            if index.is_some() && card.is_none() {
                return;
            }
            (
                if let Some(card) = card {
                    let Some(card_id) = &card.id else { return };
                    EditorTarget::Existing(QuestionKey {
                        pack_id: pack.id.clone(),
                        card_id: card_id.clone(),
                    })
                } else {
                    EditorTarget::NewCard {
                        pack_id: pack.id.clone(),
                    }
                },
                card.map(CardDraft::from).unwrap_or_default(),
                pack.name.clone(),
                if card.is_some() {
                    tr!("编辑题目")
                } else {
                    tr!("新增题目")
                },
                card.map(|card| {
                    library.card_answer_mode(&pack.id, card.id.as_deref().unwrap_or_default())
                })
                .unwrap_or_default(),
            )
        };
        let source_mode = mode;
        let mode = requested_mode.unwrap_or(mode);
        let session = EditorSession::open(target, draft, name, source_mode, mode);
        self.image_revision
            .set(self.image_revision.get().wrapping_add(1));
        let draft_image = session.image.clone();
        window.set_editor_image_loading(self.image_task.borrow().is_some());
        self.math_pending.set(false);
        self.math_paths.borrow_mut().clear();
        window.set_math_active_field(-1);
        window.set_math_error("".into());
        window.set_current_tab(0);
        window.set_editor_new_pack(new_pack);
        window.set_editor_can_delete(session.card_key().is_some());
        window.set_editor_title(title.into());
        window.set_editor_answer_mode(mode.index());
        let selection = session.initial_selection();
        window.set_editor_correct_choice(selection.choice.map_or(-1, |i| i as i32));
        window.set_editor_pack_name(session.initial_pack_name().into());
        window.set_editor_aliases(session.initial_aliases().into());
        window.set_editor_truth_choice(selection.truth.map_or(-1, |truth| i32::from(!truth)));
        window.set_editor_extra(!session.initial_aliases().is_empty());
        window.set_editor_error("".into());
        window.set_message("".into());
        self.editor.replace(Some(session));
        window.set_editor_visible(true);
        window.invoke_reset_editor_scroll();
        if self.set_editor_image(draft_image).is_err() {
            // Keep an unreadable reference removable without displaying a stale image.
            window.set_editor_has_image(true);
            Self::show_editor_picture(window, None);
            window.set_editor_image_error(tr!("无法显示题面图片。请重新添加或移除图片。").into());
        }
        self.render_editor_preview();
        // A blank card starts in its prompt. Leave existing content collapsed
        // for inspection and let a new pack start in its name field instead.
        if !new_pack && index.is_none() && mode == AnswerMode::Input {
            self.activate_content(0);
        }
    }

    pub(super) fn render_editor_preview(&self) {
        if self.editor.borrow().is_none() {
            return;
        }
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        let fields = self.editor_fields();
        let previews = fields
            .iter()
            .map(|field| {
                let mut preview = AnswerOption {
                    label: field.input().into(),
                    ..Default::default()
                };
                if !field.root.is_text()
                    && let Ok(rendered) = formula::render_node(
                        &field.root,
                        16,
                        window.get_pixel_scale(),
                        (232, 232, 232),
                    )
                {
                    preview = formula_presentation::option(preview.label, rendered);
                }
                preview
            })
            .collect::<Vec<_>>();
        if previews.len() >= 2 {
            window.set_editor_prompt_preview(previews[0].clone());
            window.set_editor_answer_preview(previews[Selection::read(window).slot() + 1].clone());
        }
        window.set_editor_fields(ModelRc::new(VecModel::from(previews)));
        drop(fields);
        drop(main);
        self.refresh_math(false);
    }

    pub(super) fn queue_row_render(self: &Rc<Self>, index: i32) {
        if let Some(window) = self.main_window.borrow().as_ref()
            && let Ok(index) = usize::try_from(index)
            && let Some(row) = window.get_cards().row_data(index)
            && ((row.formula_source.is_empty() && row.answer_formula_source.is_empty())
                || (row.rendered && (row.formula_scale - window.get_pixel_scale()).abs() < 0.001))
        {
            return;
        }
        self.pending_rows.borrow_mut().insert(index);
        if self.row_render_timer.running() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.row_render_timer
            .start(TimerMode::SingleShot, Duration::ZERO, move || {
                if let Some(app) = weak.upgrade() {
                    let rows = std::mem::take(&mut *app.pending_rows.borrow_mut());
                    for index in rows {
                        app.render_row(index);
                    }
                }
            });
    }

    pub(super) fn render_row(&self, index: i32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        let model = window.get_cards();
        let Some(model) = model.as_any().downcast_ref::<VecModel<CardRow>>() else {
            return;
        };
        let Some(mut row) = model.row_data(index) else {
            return;
        };
        if (row.formula_source.is_empty() && row.answer_formula_source.is_empty())
            || (row.rendered && (row.formula_scale - window.get_pixel_scale()).abs() < 0.001)
        {
            return;
        }
        row.rendered = true;
        row.formula_scale = window.get_pixel_scale();
        if !row.formula_source.is_empty() {
            row.preview = formula_presentation::content(
                &AnswerContent {
                    text: row.prompt.to_string(),
                    latex: Some(row.formula_source.to_string()),
                },
                12,
                window.get_pixel_scale(),
            );
        }
        if !row.answer_formula_source.is_empty() {
            row.answer_preview = formula_presentation::content(
                &AnswerContent {
                    text: row.answer.to_string(),
                    latex: Some(row.answer_formula_source.to_string()),
                },
                12,
                window.get_pixel_scale(),
            );
        }
        model.set_row_data(index, row);
        // Bound retained row bitmaps even when a large pack is scrolled through.
        let radius = ((window.get_question_area_height() / 48.0).ceil() as usize + 8).max(16);
        for old_index in 0..model.row_count() {
            if old_index.abs_diff(index) > radius
                && let Some(mut row) = model.row_data(old_index)
                && row.rendered
            {
                row.preview = AnswerOption::default();
                row.answer_preview = AnswerOption::default();
                row.rendered = false;
                model.set_row_data(old_index, row);
            }
        }
    }

    // Only leave a field after both the structured formula and its host input
    // have accepted the edit. An invalid draft stays ready for correction.
    fn finish_active_field(&self) -> bool {
        if !self.apply_content_math() {
            return false;
        }
        if self.flush_math() {
            return true;
        }
        if let Some(window) = self.main_window.borrow().as_ref() {
            window.invoke_restore_draft_focus();
        }
        false
    }

    pub(super) fn activate_content(&self, index: i32) {
        if !self.finish_active_field() {
            return;
        }
        if usize::try_from(index)
            .ok()
            .is_none_or(|i| i >= self.editor_fields().len())
        {
            return;
        }
        if let Some(window) = self.main_window.borrow().as_ref() {
            let index = if index == 1
                && self
                    .editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.mode == AnswerMode::Input)
            {
                Selection::read(window).slot() as i32 + 1
            } else {
                index
            };
            window.set_math_active_field(index);
        }
        self.refresh_math(true);
    }

    pub(super) fn set_content_formula(&self, formula: bool) {
        if !self.apply_content_math() {
            return;
        }
        // Flush a pending edit into the draft. Switching to Text can keep a
        // whole-field formula draft even while its notation is incomplete.
        self.flush_math();
        let format = if formula {
            ContentFormat::Formula
        } else {
            ContentFormat::Text
        };
        self.modify_math(|field| {
            field.set_format(format)?;
            self.math_pending.set(false);
            Ok(())
        });
    }

    pub(super) fn flush_math(&self) -> bool {
        // Switching fields cancels the debounce timer. Publish the outgoing
        // preview first, but never render the previous keystroke while typing.
        if self.editor_preview_timer.running() && !self.math_pending.get() {
            self.refresh_math(false);
        }
        self.editor_preview_timer.stop();
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return false;
        };
        let Ok(index) = usize::try_from(window.get_math_active_field()) else {
            return true;
        };
        self.capture_aliases(window);
        let mut fields = self.editor_fields_mut();
        let Some(field) = fields.get_mut(index) else {
            return false;
        };
        if !self.math_pending.get() {
            return field.error().is_none();
        }
        window.set_editor_error("".into());
        match field.update(window.get_math_input().as_str()) {
            Ok(()) => {
                drop(fields);
                if index == Selection::read(window).slot() + 1 {
                    self.show_aliases(window);
                }
                self.math_pending.set(false);
                window.set_math_error("".into());
                true
            }
            Err(error) => {
                window.set_math_error(error.into());
                false
            }
        }
    }

    pub(super) fn modify_math(&self, change: impl FnOnce(&mut Field) -> AppResult<()>) {
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        let Ok(index) = usize::try_from(window.get_math_active_field()) else {
            return;
        };
        self.capture_aliases(window);
        let mut fields = self.editor_fields_mut();
        let Some(field) = fields.get_mut(index) else {
            return;
        };
        window.set_editor_error("".into());
        if let Err(error) = change(field) {
            window.set_math_error(error.into());
            return;
        }
        window.set_math_error("".into());
        drop(fields);
        if index == Selection::read(window).slot() + 1 {
            self.show_aliases(window);
        }
        drop(main);
        self.refresh_math(true);
    }

    pub(super) fn refresh_math(&self, reset_input: bool) {
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        let Ok(index) = usize::try_from(window.get_math_active_field()) else {
            return;
        };
        let fields = self.editor_fields();
        let Some(field) = fields.get(index) else {
            return;
        };
        if reset_input {
            window.set_math_input(field.input().into());
        }
        let (position, navigation) =
            editing_state(field, window.get_math_position().revision, reset_input);
        window.set_math_position(position);
        window.set_math_navigation(navigation);
        window.set_math_error(field.error().unwrap_or_default().into());
        window.set_math_text_mode(field.accepts_text());
        window.set_math_field_formula(field.format() == ContentFormat::Formula);
        window.set_math_has_formula(!field.root.is_text());
        window.set_math_can_undo(field.can_undo());
        window.set_math_can_redo(field.can_redo());
        window.set_math_can_move_out(field.can_move_out());
        window.set_math_can_unwrap(field.can_unwrap());
        let (rows, cols) = field.grid_size().unwrap_or_default();
        window.set_math_grid_rows(rows as i32);
        window.set_math_grid_columns(cols as i32);
        if field.root.is_text() {
            window.set_math_regions(ModelRc::default());
            window.set_math_selection(MathRegion::default());
            self.math_paths.borrow_mut().clear();
            Self::publish_content_preview(
                window,
                index,
                AnswerOption {
                    label: field.root.value.clone().into(),
                    ..Default::default()
                },
            );
            return;
        }
        match formula::render_node(&field.root, 16, window.get_pixel_scale(), (232, 232, 232)) {
            Ok(rendered) => {
                let selected = rendered
                    .regions
                    .iter()
                    .filter(|region| region.path.starts_with(&field.selection))
                    .collect::<Vec<_>>();
                let selection = if field.selection.is_empty() {
                    MathRegion {
                        x: 0.0,
                        y: 0.0,
                        width: rendered.width,
                        height: rendered.height,
                    }
                } else if selected.is_empty() {
                    MathRegion::default()
                } else {
                    let left = selected.iter().map(|r| r.x).fold(f32::INFINITY, f32::min);
                    let top = selected.iter().map(|r| r.y).fold(f32::INFINITY, f32::min);
                    let right = selected.iter().map(|r| r.x + r.width).fold(0.0, f32::max);
                    let bottom = selected.iter().map(|r| r.y + r.height).fold(0.0, f32::max);
                    MathRegion {
                        x: left,
                        y: top,
                        width: right - left,
                        height: bottom - top,
                    }
                };
                window.set_math_selection(selection);
                window.set_math_regions(ModelRc::new(VecModel::from(
                    rendered
                        .regions
                        .iter()
                        .map(|region| MathRegion {
                            x: region.x,
                            y: region.y,
                            width: region.width,
                            height: region.height,
                        })
                        .collect::<Vec<_>>(),
                )));
                self.math_paths.replace(
                    rendered
                        .regions
                        .iter()
                        .map(|region| region.path.clone())
                        .collect(),
                );
                let preview = formula_presentation::option(field.root.plain().into(), rendered);
                Self::publish_content_preview(window, index, preview);
            }
            Err(error) => {
                window.set_math_preview(AnswerOption {
                    label: field.input().into(),
                    ..Default::default()
                });
                window.set_math_regions(ModelRc::default());
                window.set_math_selection(MathRegion::default());
                self.math_paths.borrow_mut().clear();
                window.set_math_error(error.into());
            }
        }
    }

    pub(super) fn publish_content_preview(
        window: &MainWindow,
        index: usize,
        preview: AnswerOption,
    ) {
        window.set_math_preview(preview.clone());
        let model = window.get_editor_fields();
        if let Some(model) = model.as_any().downcast_ref::<VecModel<AnswerOption>>() {
            model.set_row_data(index, preview.clone());
        }
        if index == 0 {
            window.set_editor_prompt_preview(preview.clone());
        }
        if index == Selection::read(window).slot() + 1 {
            window.set_editor_answer_preview(preview);
        }
    }

    pub(super) fn palette_model(tools: &[r#try::math_palette::Tool]) -> ModelRc<MathTool> {
        ModelRc::new(VecModel::from(
            tools
                .iter()
                .map(|tool| MathTool {
                    name: i18n::text(tool.name).into(),
                    command: tool.command.into(),
                })
                .collect::<Vec<_>>(),
        ))
    }

    pub(super) fn save_editor(self: &Rc<Self>) {
        if self.pending_card_delete.borrow().is_some()
            || self.pending_judgment.borrow().is_some()
            || self.image_task.borrow().is_some()
        {
            return;
        }
        let Some(window) = self
            .main_window
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        if !self.finish_active_field() {
            return;
        }
        window.invoke_reset_editor_error_area();
        match self.save_snapshot(&window) {
            Ok(outcome @ (SaveOutcome::Saved | SaveOutcome::AddedCard)) => {
                self.close_editor();
                self.refresh();
                if matches!(outcome, SaveOutcome::AddedCard) {
                    window.invoke_reveal_added_card();
                }
            }
            Ok(SaveOutcome::AwaitingConfirmation) => {}
            Err(error) => window.set_editor_error(error.into()),
        }
    }

    fn save_snapshot(self: &Rc<Self>, window: &MainWindow) -> AppResult<SaveOutcome> {
        let SavePlan {
            target,
            change,
            mode,
            pack_name,
            ..
        } = self.editor_plan(window)?;
        match &target {
            EditorTarget::NewPack { id } => {
                let pack = KnowledgePack {
                    format: "try".into(),
                    schema_version: 1,
                    id: id.clone(),
                    name: pack_name.trim().to_owned(),
                    tag: String::new(),
                    description: String::new(),
                    cards: vec![change.card],
                };
                self.commit(|library| {
                    library.import(pack, false)?;
                    let card_id = library.packs.last().unwrap().cards[0].id.clone().unwrap();
                    library.set_card_answer_mode(id, &card_id, mode)
                })?;
                self.selected_pack
                    .set(self.library.borrow().packs.len() - 1);
                window.invoke_reset_overview();
            }
            EditorTarget::Existing(key) => {
                let version = self.editor_version(key.clone())?;
                if self.request_judgment_confirmation(&version, &change, mode, false) {
                    return Ok(SaveOutcome::AwaitingConfirmation);
                }
                self.commit_card(&version, change.card, mode)?;
            }
            EditorTarget::NewCard { pack_id } => {
                self.commit(|library| library.save_edited_card(pack_id, None, change.card, mode))?;
                return Ok(SaveOutcome::AddedCard);
            }
        }
        Ok(SaveOutcome::Saved)
    }

    pub(super) fn editor_version(&self, key: QuestionKey) -> AppResult<CardVersion> {
        let version = self
            .editor
            .borrow()
            .as_ref()
            .ok_or(tr!("窗口已关闭。"))?
            .version(key)?;
        version.verify(&self.library.borrow())?;
        Ok(version)
    }

    pub(super) fn commit_card(
        self: &Rc<Self>,
        version: &CardVersion,
        card: Card,
        mode: AnswerMode,
    ) -> AppResult<()> {
        self.commit(|library| {
            version.verify(library)?;
            library.save_edited_card(&version.key.pack_id, Some(&version.key.card_id), card, mode)
        })
    }

    pub(super) fn request_judgment_confirmation(
        &self,
        version: &CardVersion,
        change: &CardChange,
        mode: AnswerMode,
        quick: bool,
    ) -> bool {
        let Some(old) = &change.keep_answer else {
            return false;
        };
        if let Some(window) = self.main_window.borrow().as_ref() {
            self.pending_judgment.replace(Some(JudgmentConfirmation {
                change: change.clone(),
                version: version.clone(),
                mode,
                quick,
            }));
            window.set_judgment_confirmation(
                tr!(
                    "判断已改为 {new}，填空和知识展示的答案仍为 {old}。要同步修改吗？",
                    new = change.card.answer,
                    old = old
                )
                .into(),
            );
        }
        true
    }

    pub(super) fn resolve_judgment(self: &Rc<Self>, link: Option<bool>) {
        let Some(pending) = self.pending_judgment.borrow_mut().take() else {
            return;
        };
        let Some(window) = self
            .main_window
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        window.set_judgment_confirmation("".into());
        let leave = self.pending_leave.take();
        let Some(link) = link else {
            window.invoke_restore_draft_focus();
            return;
        };
        if !pending.quick
            && (self.image_task.borrow().is_some()
                || !self
                    .editor_plan(&window)
                    .is_ok_and(|plan| matches!(plan.target, EditorTarget::Existing(ref key) if key == &pending.version.key)
                        && plan.change == pending.change && plan.mode == pending.mode))
        {
            window.set_editor_error(tr!("题目或题型已改变，请重新打开后再编辑。").into());
            return;
        }
        let result = self.commit_card(&pending.version, pending.change.resolve(link), pending.mode);
        if pending.quick {
            self.report_error(result);
        } else if let Err(error) = result {
            window.set_editor_error(error.into());
        } else {
            self.close_editor();
            self.refresh();
            if let Some(action) = leave {
                self.finish_leave(action);
            }
        }
    }

    // Materialize the candidate before invoking any store or UI operations.
    fn editor_plan(&self, window: &MainWindow) -> AppResult<SavePlan> {
        let controls = Controls::read(window);
        let selected_field = controls.selection.slot() + 1;
        let plan = self
            .editor
            .borrow_mut()
            .as_mut()
            .ok_or(tr!("窗口已关闭。"))?
            .plan(controls);
        // The session borrow must end before focusing a field re-enters it.
        let plan = plan.map_err(|issue| self.reveal_issue(window, selected_field, issue))?;
        if plan.image_changed
            && let Some(id) = &plan.change.card.prompt_image
        {
            self.store.media().read(id)?;
        }
        Ok(plan)
    }

    fn reveal_issue(
        &self,
        window: &MainWindow,
        selected_field: usize,
        issue: DraftIssue,
    ) -> String {
        // Never change the author's chosen practice mode to expose a hidden
        // field. Say which tab needs attention and preserve the current draft.
        let mode = window.get_editor_answer_mode();
        match issue {
            DraftIssue::PackName => {
                window.set_math_active_field(-1);
                window.invoke_focus_editor_name();
                tr!("知识包名称须为 1 至 80 个字符。").into()
            }
            DraftIssue::Field(field, message) => {
                let visible = match field {
                    0 => mode != AnswerMode::TrueFalse.index(),
                    1..=3 => {
                        mode == AnswerMode::MultipleChoice.index()
                            || (mode == AnswerMode::Input.index() && field == selected_field)
                    }
                    4 => mode == AnswerMode::TrueFalse.index(),
                    _ => false,
                };
                if visible {
                    self.activate_content(field as i32);
                    window.invoke_focus_editor_field(field as i32);
                    message
                } else if field == 0 || field == selected_field {
                    tr!("请在「填空题」中补全题目和答案。").into()
                } else if field <= 3 {
                    tr!("请在「选择题」中补齐选项，或清空两个干扰项。").into()
                } else {
                    tr!("判断题需要一个明确的陈述。").into()
                }
            }
            DraftIssue::Truth if mode != AnswerMode::TrueFalse.index() => {
                tr!("请在「判断题」中选择正误。").into()
            }
            DraftIssue::CorrectOption | DraftIssue::Truth => {
                window.set_math_active_field(-1);
                window.invoke_focus_editor_pick();
                tr!("请选择正确答案。").into()
            }
        }
    }

    pub(super) fn discard_editor(&self) {
        self.close_structured_math_for(false);
        // The worker owns only the source path and sends normalized bytes.
        // Dropping the receiver prevents stale work from blocking a new card.
        self.image_task_timer.stop();
        self.image_task.borrow_mut().take();
        self.image_revision
            .set(self.image_revision.get().wrapping_add(1));
        self.close_image_preview();
        self.editor_preview_timer.stop();
        self.pending_card_delete.borrow_mut().take();
        self.pending_judgment.borrow_mut().take();
        self.editor.borrow_mut().take();
        self.math_paths.borrow_mut().clear();
        self.math_pending.set(false);
    }

    pub(super) fn close_editor(&self) {
        self.discard_editor();
        if let Some(window) = self.main_window.borrow().as_ref() {
            window.set_card_delete_pending(false);
            window.set_judgment_confirmation("".into());
            window.set_editor_can_delete(false);
            window.set_card_delete_prompt("".into());
            window.set_editor_visible(false);
            Self::show_editor_picture(window, None);
            window.set_editor_has_image(false);
            window.set_editor_image_loading(false);
            window.set_editor_image_error("".into());
            window.set_editor_error("".into());
            window.set_editor_prompt_preview(AnswerOption::default());
            window.set_editor_answer_preview(AnswerOption::default());
            window.set_editor_fields(ModelRc::default());
            window.set_math_active_field(-1);
            window.set_math_preview(AnswerOption::default());
            window.set_math_regions(ModelRc::default());
        }
        self.collect_media();
    }
}

pub(super) fn editing_state(
    field: &Field,
    revision: i32,
    reset: bool,
) -> (FormulaPosition, FormulaNavigation) {
    let caret = field.text_selection();
    (
        FormulaPosition {
            anchor: caret.anchor as i32,
            caret: caret.focus as i32,
            bytes: field.input().len() as i32,
            revision: if reset {
                revision.wrapping_add(1)
            } else {
                revision
            },
        },
        FormulaNavigation {
            previous: field.can_navigate("previous"),
            next: field.can_navigate("next"),
            parent: field.can_navigate("parent"),
            exit: field.can_navigate("exit"),
            up: field.can_navigate("up"),
            down: field.can_navigate("down"),
            enter: field.has_trailing_structure(),
            container: !field.selected().children.is_empty() && !field.selected().accepts_prose(),
        },
    )
}
