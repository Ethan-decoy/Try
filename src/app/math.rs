//! Host policy for structured formula sessions shared by authoring and practice.
use super::*;
use r#try::knowledge::ContentFormat;

impl App {
    pub(super) fn with_math_ui(
        &self,
        practice: bool,
        update: impl FnOnce(crate::MathInputState<'_>, &slint::Window),
    ) {
        if practice {
            if let Some(session) = self.practice.borrow().as_ref() {
                update(
                    session.window.global::<crate::MathInputState>(),
                    session.window.window(),
                );
            }
        } else if let Some(window) = self.main_window.borrow().as_ref() {
            update(window.global::<crate::MathInputState>(), window.window());
        }
    }

    pub(super) fn close_structured_math_for(&self, practice: bool) {
        let owns = self
            .structured_math
            .borrow()
            .as_ref()
            .is_some_and(|(target, _)| matches!(target, MathTarget::Practice(_)) == practice);
        if owns {
            self.close_structured_math();
        }
    }

    pub(super) fn close_structured_math(&self) {
        let active = self.structured_math.borrow_mut().take();
        if let Some((target, _)) = active {
            self.with_math_ui(matches!(target, MathTarget::Practice(_)), |ui, _| {
                ui.set_open(false);
                ui.set_practice(false);
                ui.set_keypad_expanded(false);
                ui.set_formula(crate::MathInputView::default());
                ui.set_catalog(ModelRc::default());
                ui.set_common_keys(ModelRc::default());
                ui.set_error("".into());
            });
        }
    }

    pub(super) fn dismiss_structured_math(self: &Rc<Self>) {
        let practice = self
            .structured_math
            .borrow()
            .as_ref()
            .is_some_and(|(target, _)| matches!(target, MathTarget::Practice(_)));
        if practice {
            let mut expanded = false;
            self.with_math_ui(true, |ui, _| {
                expanded = ui.get_keypad_expanded();
                ui.set_keypad_expanded(false);
                ui.set_focus_request(ui.get_focus_request() + 1);
            });
            if !expanded {
                let id = self
                    .practice
                    .borrow()
                    .as_ref()
                    .map(|session| session.diagnostic_id);
                if let Some(id) = id {
                    self.dismiss_practice(id);
                }
            }
        } else {
            self.close_structured_math();
            self.project_editor_image();
        }
    }

    pub(super) fn bind_structured_math(
        self: &Rc<Self>,
        ui: crate::MathInputState<'_>,
        practice_id: Option<u64>,
    ) {
        // The two windows share one editor. Only its current owner may send
        // edits, consume keyboard commands or dismiss a session.
        let for_owner = || {
            let weak = Rc::downgrade(self);
            move || {
                weak.upgrade().filter(|app| {
                    app.structured_math
                        .try_borrow()
                        .is_ok_and(|active| match active.as_ref() {
                            Some((MathTarget::Content { .. }, _)) => practice_id.is_none(),
                            Some((MathTarget::Practice(id), _)) => practice_id == Some(*id),
                            None => false,
                        })
                })
            }
        };
        let current = for_owner();
        ui.on_committed(move |text| {
            if let Some(app) = current() {
                app.edit_structured_math(|edit| {
                    edit.insert(text.as_str());
                    false
                });
            }
        });
        let current = for_owner();
        ui.on_key(move |text, control, shift, alt| {
            current().is_some_and(|app| {
                app.edit_structured_math(|edit| edit.key(text.as_str(), control, shift, alt))
            })
        });
        let current = for_owner();
        ui.on_seek(move |x, y, extend| {
            if let Some(app) = current() {
                app.edit_structured_math(|edit| {
                    edit.pointer(x, y, extend);
                    false
                });
            }
        });
        let current = for_owner();
        ui.on_keypad(move |token, extend| {
            if let Some(app) = current() {
                app.edit_structured_math(|edit| {
                    edit.keypad(token.as_str(), extend);
                    false
                });
            }
        });
        let current = for_owner();
        ui.on_choose_category(move |index| {
            if let Some(app) = current() {
                app.with_math_ui(practice_id.is_some(), |ui, _| {
                    ui.set_category(index);
                    ui.set_catalog(crate::structured_math::catalog(index));
                });
            }
        });
        let current = for_owner();
        ui.on_refresh_view(move || {
            if let Some(app) = current() {
                app.refresh_structured_math();
            }
        });
        let current = for_owner();
        ui.on_apply(move || {
            if let Some(app) = current() {
                if practice_id.is_some() {
                    app.with_math_ui(true, |ui, _| {
                        ui.set_keypad_expanded(false);
                        ui.set_focus_request(ui.get_focus_request() + 1);
                    });
                } else {
                    app.apply_content_math();
                }
            }
        });
        let current = for_owner();
        ui.on_dismiss(move || {
            if let Some(app) = current() {
                app.dismiss_structured_math();
            }
        });
    }

    pub(super) fn edit_structured_math(
        &self,
        edit: impl FnOnce(&mut crate::structured_math::Session) -> bool,
    ) -> bool {
        let consumed = self
            .structured_math
            .borrow_mut()
            .as_mut()
            .is_some_and(|(_, session)| edit(session));
        if let Some((MathTarget::Practice(id), edit)) = self.structured_math.borrow().as_ref()
            && let Some(practice) = self
                .practice
                .borrow()
                .as_ref()
                .filter(|session| session.diagnostic_id == *id)
        {
            practice.window.set_answer_text(edit.source().into());
        }
        self.refresh_structured_math();
        consumed
    }

    pub(super) fn refresh_structured_math(&self) {
        let active = self.structured_math.borrow();
        let Some((target, session)) = active.as_ref() else {
            return;
        };
        let dark = self.resolved_dark_theme(self.library.borrow().settings.appearance);
        self.with_math_ui(
            matches!(target, MathTarget::Practice(_)),
            |ui, window| match session.view(window.scale_factor(), dark) {
                Ok(view) => {
                    ui.set_formula(view);
                    ui.set_complete(session.complete().is_ok());
                    ui.set_error(session.error().into());
                }
                Err(error) => ui.set_error(error.into()),
            },
        );
    }

    pub(super) fn apply_content_math(&self) -> bool {
        let result = self
            .structured_math
            .borrow()
            .as_ref()
            .filter(|(target, _)| matches!(target, MathTarget::Content { .. }))
            .map(|(_, session)| session.finish_edit());
        let Some(result) = result else {
            return true;
        };
        if let Err(error) = result.and_then(|change| self.apply_structured_math(change)) {
            if let Some((_, session)) = self.structured_math.borrow_mut().as_mut() {
                session.set_validation_error(error.clone());
            }
            if let Some(window) = self.main_window.borrow().as_ref() {
                window
                    .global::<crate::MathInputState>()
                    .set_error(error.into());
                window.invoke_restore_draft_focus();
            }
            return false;
        }
        true
    }

    pub(super) fn open_content_math(self: &Rc<Self>) {
        self.flush_math();
        let target = (|| {
            let main = self.main_window.borrow();
            let index = usize::try_from(main.as_ref()?.get_math_active_field()).ok()?;
            let fields = self.editor_fields();
            let field = fields.get(index)?;
            if field.format() != ContentFormat::Formula {
                return None;
            }
            let node = field.selected();
            // Keep mixed CJK prose on the existing native text surface.
            if node.plain().chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')) {
                return None;
            }
            // Existing text spans keep their literal type, including values
            // such as "1/2". Only unsaved native input is interpreted as typing.
            let seed = if field.error().is_some() || field.input().is_empty() {
                crate::structured_math::Seed::Typing(field.input())
            } else {
                crate::structured_math::Seed::Latex(node.tex())
            };
            Some((
                MathTarget::Content {
                    index,
                    original: field.root.clone(),
                    input: field.input(),
                    path: field.selection.clone(),
                },
                seed,
            ))
        })();
        if let Some((target, seed)) = target {
            self.open_structured_math(target, seed, true);
        } else if let Some(window) = self.main_window.borrow().as_ref() {
            window.set_math_error(tr!("请先选中其中的纯公式，再打开公式输入。").into());
        }
    }

    pub(super) fn prepare_practice_math(&self) {
        let target = self
            .practice
            .borrow()
            .as_ref()
            .filter(|session| {
                !session.answered()
                    && !session.prepared.knowledge_only
                    && session.prepared.mode == AnswerMode::Input
                    && session.prepared.allows_formula_input()
            })
            .map(|session| MathTarget::Practice(session.diagnostic_id));
        if let Some(target) = target {
            self.open_structured_math(
                target,
                crate::structured_math::Seed::Typing(String::new()),
                false,
            );
        }
    }

    pub(super) fn open_structured_math(
        &self,
        target: MathTarget,
        seed: crate::structured_math::Seed,
        expanded: bool,
    ) {
        if let Some((target, _)) = self.structured_math.borrow().as_ref() {
            self.with_math_ui(matches!(target, MathTarget::Practice(_)), |ui, _| {
                ui.set_keypad_expanded(true);
                ui.set_focus_request(ui.get_focus_request() + 1);
            });
            return;
        }

        match crate::structured_math::Session::new(seed) {
            Ok(session) => {
                let practice = matches!(target, MathTarget::Practice(_));
                self.structured_math.replace(Some((target, session)));
                self.with_math_ui(practice, |ui, _| {
                    ui.set_categories(crate::structured_math::categories());
                    ui.set_common_keys(crate::structured_math::common_keys());
                    ui.set_category(0);
                    ui.set_catalog(crate::structured_math::catalog(0));
                });
                self.refresh_structured_math();
                self.with_math_ui(practice, |ui, _| {
                    ui.set_practice(practice);
                    ui.set_keypad_expanded(expanded);
                    ui.set_open(true);
                    if expanded {
                        ui.set_focus_request(ui.get_focus_request() + 1);
                    }
                });
            }
            Err(error) => {
                if matches!(target, MathTarget::Practice(_)) {
                    if let Some(session) = self.practice.borrow().as_ref() {
                        session.window.set_input_error(error.into());
                    }
                } else if let Some(window) = self.main_window.borrow().as_ref() {
                    window.set_math_error(error.into());
                }
            }
        }
    }

    fn apply_structured_math(&self, change: crate::structured_math::FieldEdit) -> AppResult<()> {
        let active = self.structured_math.borrow();
        let Some((
            MathTarget::Content {
                index,
                original,
                input,
                path,
            },
            _,
        )) = active.as_ref()
        else {
            return Err(tr!("窗口已关闭。").into());
        };
        let mut fields = self.editor_fields_mut();
        let field = fields
            .get_mut(*index)
            .filter(|field| {
                field.root == *original && field.input() == *input && field.selection == *path
            })
            .ok_or_else(|| tr!("原内容已改变，请关闭公式输入后重新打开。").to_owned())?;
        if let crate::structured_math::FieldEdit::Replace(latex) = &change {
            field.replace_formula(latex)?;
            self.math_pending.set(false);
        }
        drop(fields);
        drop(active);
        if let Some(window) = self.main_window.borrow().as_ref() {
            if matches!(change, crate::structured_math::FieldEdit::Replace(_)) {
                window.set_editor_error("".into());
            }
            // Opening ƒ already captured the previous answer's aliases.
            // Any newly typed aliases belong to the formula just accepted.
            self.capture_aliases(window);
            self.show_aliases(window);
        }
        self.close_structured_math();
        self.project_editor_image();
        self.refresh_math(true);
        Ok(())
    }
}
