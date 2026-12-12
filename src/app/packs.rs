//! Knowledge-pack participation, metadata, deletion and quick edits.
use super::*;

// Pack names and, on some systems, file names can contain line breaks.
// Preserve the original for editing and I/O, and keep ordinary spaces.
pub(super) fn single_line_label(name: &str) -> String {
    name.split(['\t', '\r', '\n', '\u{0085}', '\u{2028}', '\u{2029}'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl App {
    pub(super) fn save_pack_metadata(self: &Rc<Self>, field: PackMetadata) {
        let Some(window) = self
            .main_window
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
        else {
            return;
        };
        let id = self
            .library
            .borrow()
            .packs
            .get(self.selected_pack.get())
            .map(|pack| pack.id.clone());
        let Some(id) = id else {
            return;
        };
        let result =
            match field {
                PackMetadata::Description => self.commit(|library| {
                    library.set_pack_description(&id, window.get_description_draft().as_str())
                }),
                PackMetadata::Name => self
                    .commit(|library| library.rename_pack(&id, window.get_name_draft().as_str())),
                PackMetadata::Tag => self
                    .commit(|library| library.set_pack_tag(&id, window.get_tag_draft().as_str())),
            };
        match result {
            Ok(()) => {
                window.set_metadata_error("".into());
                match field {
                    PackMetadata::Description => window.set_description_editing(false),
                    PackMetadata::Name => window.set_name_editing(false),
                    PackMetadata::Tag => window.set_tag_editing(false),
                }
            }
            Err(error) => {
                window.set_metadata_error(error.into());
                if !window.get_leave_pending() {
                    window.invoke_restore_draft_focus();
                }
            }
        }
    }

    pub(super) fn set_pack_enabled(self: &Rc<Self>, id: &str, enabled: bool) {
        let result = self.commit_preferences(|library| library.set_pack_enabled(id, enabled));
        self.report_error(result);
    }

    pub(super) fn set_all_cards_enabled(self: &Rc<Self>, enabled: bool) {
        let id = self
            .library
            .borrow()
            .packs
            .get(self.selected_pack.get())
            .map(|pack| pack.id.clone());
        if let Some(id) = id {
            let result =
                self.commit_preferences(|library| library.set_all_cards_enabled(&id, enabled));
            self.report_error(result);
        }
    }

    pub(super) fn set_card_enabled(self: &Rc<Self>, index: i32, enabled: bool) {
        let target = self
            .library
            .borrow()
            .packs
            .get(self.selected_pack.get())
            .and_then(|pack| {
                usize::try_from(index)
                    .ok()
                    .and_then(|index| pack.cards.get(index))
                    .and_then(|card| card.id.clone())
                    .map(|id| (pack.id.clone(), id))
            });
        if let Some((pack_id, card_id)) = target {
            let result = self.commit_preferences(|library| {
                library.set_card_enabled(&pack_id, &card_id, enabled)
            });
            self.report_error(result);
        }
    }

    pub(super) fn set_card_answer_mode(self: &Rc<Self>, row: i32, index: i32) {
        let Some(mode) = usize::try_from(index)
            .ok()
            .and_then(|index| AnswerMode::ALL.get(index).copied())
        else {
            return;
        };
        let target = self
            .library
            .borrow()
            .packs
            .get(self.selected_pack.get())
            .and_then(|pack| {
                usize::try_from(row)
                    .ok()
                    .and_then(|row| pack.cards.get(row))
                    .and_then(|card| card.id.clone().map(|id| (pack.id.clone(), id)))
            });
        if let Some((pack_id, card_id)) = target {
            let result = self.commit_preferences(|library| {
                library.set_card_answer_mode(&pack_id, &card_id, mode)
            });
            self.report_error(result);
        }
    }

    fn quick_card(&self, pack_id: &str, card_id: &str) -> AppResult<editor::CardVersion> {
        if self.knowledge_only() || self.pending_judgment.borrow().is_some() {
            return Err(tr!("答题方式已改变，请重新选择答案。").into());
        }
        editor::CardVersion::capture(
            &self.library.borrow(),
            QuestionKey {
                pack_id: pack_id.into(),
                card_id: card_id.into(),
            },
        )
        .ok_or_else(|| tr!("这道题已不存在，请重新选择。").into())
    }

    pub(super) fn begin_quick_answer(&self, pack_id: &str, card_id: &str) {
        self.quick_version
            .replace(self.quick_card(pack_id, card_id).ok());
    }

    pub(super) fn save_quick_answer(
        self: &Rc<Self>,
        pack_id: &str,
        card_id: &str,
        input: &str,
    ) -> AppResult<()> {
        let version = self.quick_card(pack_id, card_id)?;
        if version.mode != AnswerMode::Input {
            return Err(tr!("答题方式已改变，请重新选择答案。").into());
        }
        if self
            .quick_version
            .borrow()
            .as_ref()
            .is_some_and(|current| current.mode == AnswerMode::Input && current != &version)
        {
            return Err(tr!("题目或题型已改变，请重新打开后再编辑。").into());
        }
        let updated = r#try::card_editor::with_answer(&version.card, input)?;
        if updated == version.card {
            return Ok(());
        }
        self.commit_card(&version, updated, version.mode)
    }

    pub(super) fn choose_quick_answer(
        self: &Rc<Self>,
        pack_id: &str,
        card_id: &str,
        mode_index: i32,
        index: i32,
    ) -> AppResult<()> {
        let version = self.quick_card(pack_id, card_id)?;
        let mode = version.mode;
        if mode.index() != mode_index {
            return Err(tr!("答题方式已改变，请重新选择答案。").into());
        }
        let mut draft = CardDraft::from(&version.card);
        let slot = match mode {
            AnswerMode::MultipleChoice if (0..3).contains(&index) => {
                if self
                    .quick_version
                    .borrow()
                    .as_ref()
                    .is_some_and(|menu| menu.mode == mode && menu != &version)
                {
                    return Err(tr!("题目或题型已改变，请重新打开后再编辑。").into());
                }
                if index == 0 {
                    return Ok(());
                }
                index as usize
            }
            AnswerMode::TrueFalse if (0..2).contains(&index) => {
                let truth = index == 0;
                if truth == draft.is_true {
                    return Ok(());
                }
                draft.is_true = truth;
                0
            }
            _ => return Err(tr!("请选择一个有效答案。").into()),
        };
        let edit = r#try::card_editor::CardEdit::new(draft.source.take());
        let change = edit.plan(draft, mode, slot);
        if self.request_judgment_confirmation(&version, &change, mode, true) {
            return Ok(());
        }
        self.commit_card(&version, change.card, mode)
    }

    pub(super) fn prepare_quick_options(&self, pack_id: &str, card_id: &str) {
        let options = self
            .quick_card(pack_id, card_id)
            .ok()
            .filter(|version| version.mode == AnswerMode::MultipleChoice)
            .map(|version| {
                self.quick_version.replace(Some(version.clone()));
                let card = version.card;
                let scale = self
                    .main_window
                    .borrow()
                    .as_ref()
                    .map_or(1.0, MainWindow::get_pixel_scale);
                std::iter::once(AnswerContent {
                    text: card.answer,
                    latex: card.answer_latex,
                })
                .chain(card.distractors)
                .map(|option| formula_presentation::content(&option, 12, scale))
                .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if let Some(window) = self.main_window.borrow().as_ref() {
            window.set_quick_options(ModelRc::new(VecModel::from(options)));
        }
    }

    pub(super) fn request_delete_card(&self) {
        if let Some(key) = self.edited_card_key() {
            self.request_delete_card_key(key);
        }
    }

    pub(super) fn request_delete_row(&self, index: i32) {
        let main = self.main_window.borrow();
        let Some(window) = main
            .as_ref()
            .filter(|window| window.get_tray_settings_available())
        else {
            return;
        };
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|i| window.get_cards().row_data(i))
        else {
            return;
        };
        self.request_delete_card_key(QuestionKey {
            pack_id: row.pack_id.to_string(),
            card_id: row.id.to_string(),
        });
    }

    fn request_delete_card_key(&self, key: QuestionKey) {
        if self.pending_card_delete.borrow().is_some() || self.pending_judgment.borrow().is_some() {
            return;
        }
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        // Use the same projection (including judgment text, knowledge mode,
        // or an image-only label) the user selected, keyed by stable IDs.
        let Some(row) = window
            .get_cards()
            .iter()
            .find(|row| row.pack_id.as_str() == key.pack_id && row.id.as_str() == key.card_id)
        else {
            return;
        };
        let version = if self.editor.borrow().is_some() {
            match self.editor_version(key) {
                Ok(version) => version,
                Err(error) => {
                    window.set_editor_error(error.into());
                    return;
                }
            }
        } else {
            let Some(version) = editor::CardVersion::capture(&self.library.borrow(), key) else {
                return;
            };
            version
        };
        self.editor_preview_timer.stop();
        self.pending_card_delete.replace(Some(version));
        window.set_card_delete_prompt(row.prompt);
        window.set_card_delete_pending(true);
        window.set_editor_error("".into());
        window.set_message("".into());
    }

    pub(super) fn cancel_delete_card(&self) {
        self.pending_card_delete.borrow_mut().take();
        if let Some(window) = self.main_window.borrow().as_ref() {
            window.set_card_delete_pending(false);
            window.set_card_delete_prompt("".into());
            window.set_editor_error("".into());
            window.set_message("".into());
        }
        self.render_editor_preview();
    }

    pub(super) fn confirm_delete_card(self: &Rc<Self>) {
        let Some(version) = self.pending_card_delete.borrow().clone() else {
            return;
        };
        let key = version.key.clone();
        let result = self.commit(|library| {
            version.verify(library)?;
            library.delete_card(&key.pack_id, &key.card_id)
        });
        if result.is_ok() {
            if self.previous_question.borrow().as_ref() == Some(&key) {
                self.previous_question.borrow_mut().take();
            }
            self.close_editor();
            log::info!(target: "try::app", "event=card_deleted remaining_cards={}", self.library.borrow().packs.iter().map(|pack| pack.cards.len()).sum::<usize>());
        }
        self.refresh();
        self.report_error(result);
    }

    pub(super) fn request_delete_pack(&self) {
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        if !window.get_tray_settings_available() {
            return;
        }
        let id = self
            .library
            .borrow()
            .packs
            .get(self.selected_pack.get())
            .map(|pack| pack.id.clone());
        let Some(id) = id else { return };
        window.set_current_tab(0);
        self.pending_delete.replace(Some(id));
        self.notify("", false);
        self.refresh();
    }

    pub(super) fn confirm_delete_pack(self: &Rc<Self>) {
        // Keep the stable pack id and confirmation until the atomic save succeeds.
        let Some(id) = self.pending_delete.borrow().clone() else {
            return;
        };
        let result = self.commit(|library| library.delete_pack(&id));
        if result.is_ok() {
            self.pending_delete.borrow_mut().take();
            if self
                .previous_question
                .borrow()
                .as_ref()
                .is_some_and(|key| key.pack_id == id)
            {
                self.previous_question.borrow_mut().take();
            }
            if let Some(window) = self.main_window.borrow().as_ref() {
                window.invoke_reset_overview();
                window.set_quick_options(ModelRc::default());
            }
            log::info!(target: "try::app", "event=pack_deleted remaining_packs={}", self.library.borrow().packs.len());
        }
        self.refresh();
        self.report_error(result);
    }
}
