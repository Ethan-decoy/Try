//! Typed current-card commands; lifecycle and evidence capture stay with practice.
use super::*;
use crate::{PracticeAction, ProblemRecordStatus};

impl App {
    pub(super) fn bind_practice_menu(self: &Rc<Self>, window: &PracticeWindow, id: u64) {
        let weak = Rc::downgrade(self);
        window.on_context_menu_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                app.update_card_close_hold(id);
            }
        });
        let weak = Rc::downgrade(self);
        window.on_practice_action(move |action, value| {
            let Some(app) = weak.upgrade() else { return };
            // Resolve identity before closing the popup can release its owner
            // or an expired feedback timer can dismiss this particular card.
            let key = app
                .practice
                .borrow()
                .as_ref()
                .filter(|session| session.diagnostic_id == id)
                .map(|session| session.question.key.clone());
            let Some(key) = key else { return };
            let problem = (action == PracticeAction::RecordProblem)
                .then(|| app.practice_problem(id))
                .flatten();
            app.defer_tray_action(move |app| match action {
                PracticeAction::ExcludeQuestion => {
                    let result = app.commit_preferences(|library| {
                        library.set_card_enabled(&key.pack_id, &key.card_id, false)
                    });
                    if result.is_ok() {
                        app.dismiss_practice(id);
                    }
                    app.report_error(result);
                }
                PracticeAction::Pause => {
                    if [60, 120, 180].contains(&value) {
                        app.set_pause(value);
                    }
                }
                PracticeAction::CustomPause => {
                    let result = app.show_settings(true);
                    app.report_error(result);
                }
                PracticeAction::ToggleCardLock => {
                    let locked = !app.library.borrow().settings.practice_card_locked;
                    app.set_practice_card_locked(locked);
                }
                PracticeAction::SetAnswerMode => {
                    let Some(mode) = usize::try_from(value)
                        .ok()
                        .and_then(|index| AnswerMode::ALL.get(index).copied())
                    else {
                        return;
                    };
                    if let Err(error) = app.switch_practice_answer_mode(id, mode) {
                        app.notify(&error, true);
                        if let Some(session) = app
                            .practice
                            .borrow()
                            .as_ref()
                            .filter(|session| session.diagnostic_id == id)
                        {
                            session.window.invoke_focus_practice();
                        }
                    }
                }
                PracticeAction::RecordProblem => {
                    if let Some(context) = problem {
                        app.record_practice_problem(id, &context);
                    }
                }
            });
        });
    }

    fn practice_problem(&self, id: u64) -> Option<r#try::problem_report::ProblemContext> {
        let practice = self.practice.borrow();
        let session = practice
            .as_ref()
            .filter(|session| session.diagnostic_id == id)?;
        let active = self.structured_math.borrow();
        let math = active.as_ref().and_then(|(target, edit)| match target {
            MathTarget::Practice(active_id) if *active_id == id => Some(edit),
            _ => None,
        });
        Some(practice_window::problem_context(session, math))
    }

    fn record_practice_problem(&self, id: u64, context: &r#try::problem_report::ProblemContext) {
        let result = r#try::problem_report::save(&self.store, context);
        if let Err(error) = &result {
            log::warn!(target: "try::app", "event=problem_record_failed reason={error}");
        }
        let practice = self.practice.borrow();
        if let Some(session) = practice
            .as_ref()
            .filter(|session| session.diagnostic_id == id)
        {
            match result {
                Ok(_) => session
                    .window
                    .set_problem_record_status(ProblemRecordStatus::Saved),
                Err(error) => {
                    session.window.set_problem_record_error(error.into());
                    session
                        .window
                        .set_problem_record_status(ProblemRecordStatus::Failed);
                }
            }
        }
    }
}
