//! Answer input, grading, feedback and frozen problem evidence.
use super::*;
use r#try::math_answer::Assessment;
use r#try::problem_report::AnswerAttempt;

impl App {
    pub(in crate::app) fn begin_practice_interaction(&self, id: u64, origin: LearningOrigin) {
        let mut practice = self.practice.borrow_mut();
        let Some(session) = practice
            .as_mut()
            .filter(|session| session.diagnostic_id == id && session.awaiting_interaction())
        else {
            return;
        };
        session.phase = PracticePhase::active(session.prepared.knowledge_only);
        session.window.set_awaiting_interaction(false);
        if !session.prepared.knowledge_only {
            session.present(&self.library, origin);
        }
        session.window.invoke_focus_practice();
    }

    pub(in crate::app) fn edit_answer_input(&self, input: &str) {
        let practice = self.practice.borrow();
        let Some(session) = practice.as_ref().filter(|session| {
            !session.answered()
                && session.prepared.mode == AnswerMode::Input
                && !session.prepared.knowledge_only
                && !session.prepared.allows_formula_input()
        }) else {
            return;
        };
        session.input_history.borrow_mut().record(input);
        session.window.set_input_error("".into());
        session.window.set_answer_text(input.into());
    }

    pub(in crate::app) fn inline_answer_command(&self, command: &str) {
        if !matches!(command, "undo" | "redo") {
            return;
        }
        let selection = {
            let mut practice = self.practice.borrow_mut();
            let Some(session) = practice.as_mut().filter(|session| !session.answered()) else {
                return;
            };
            let Some((input, selection)) =
                session.input_history.borrow_mut().step(command == "redo")
            else {
                return;
            };
            session.window.set_answer_text(input.into());
            session.window.set_input_error("".into());

            selection
        };

        if let Some(session) = self.practice.borrow().as_ref() {
            sync_answer_position(
                session,
                selection.anchor as i32,
                selection.focus as i32,
                true,
            );
            session.window.invoke_focus_answer();
        }
    }

    pub(in crate::app) fn refresh_answer_preview(&self) {
        let practice = self.practice.borrow();
        let Some(session) = practice.as_ref() else {
            return;
        };
        let Some(latex) = session
            .last_attempt
            .as_ref()
            .and_then(|attempt| attempt.math_latex.as_deref())
        else {
            return;
        };
        // A declared text alias may have an otherwise empty formula slot.
        // Its literal label is already on the card.
        if !r#try::math_editor::from_latex(latex).is_ok_and(|node| node.complete()) {
            return;
        }
        let window = &session.window;
        let preview = formula::render(latex, 22, window.get_pixel_scale(), (232, 232, 232))
            .map(|rendered| formula_presentation::option(window.get_answer_text(), rendered))
            .unwrap_or_default();
        window.set_input_preview(preview);
    }

    pub(in crate::app) fn submit_answer(self: &Rc<Self>, input: &str) {
        let correct = {
            let mut practice = self.practice.borrow_mut();
            let Some(session) = practice
                .as_mut()
                .filter(|session| session.phase == PracticePhase::Answering)
            else {
                return;
            };
            let attempt = if session.prepared.allows_formula_input() {
                let mut active = self.structured_math.borrow_mut();
                let Some((MathTarget::Practice(id), edit)) = active.as_mut() else {
                    return;
                };
                if *id != session.diagnostic_id {
                    return;
                }
                let Some(attempt) = prepare_formula_attempt(session, edit) else {
                    return;
                };
                attempt
            } else {
                AnswerAttempt {
                    input: input.to_owned(),
                    math_latex: None,
                    keypad_expanded: false,
                }
            };
            let input_text = attempt.input.clone();
            let Some(result) = assess_input(session, attempt) else {
                return;
            };
            let Some(grade) = result.grade() else {
                let message = match result {
                    Assessment::Incomplete => tr!("请先填写完整的公式。"),
                    _ => tr!("暂时无法核对这道题的公式。请检查题目或标准答案。"),
                };
                if let Some((_, edit)) = self.structured_math.borrow_mut().as_mut() {
                    show_formula_error(session, edit, message.to_owned());
                }
                return;
            };
            session.window.set_answer_text(input_text.into());
            grade
        };
        self.close_structured_math_for(true);
        self.finish_answer(correct, None);
    }

    pub(in crate::app) fn choose_answer(self: &Rc<Self>, index: i32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let correct = self
            .practice
            .borrow()
            .as_ref()
            .and_then(|session| session.prepared.accepts_choice(index));
        if let Some(correct) = correct {
            self.finish_answer(correct, Some(index));
        }
    }

    pub(in crate::app) fn finish_answer(self: &Rc<Self>, correct: bool, choice: Option<usize>) {
        if self
            .practice
            .borrow()
            .as_ref()
            .is_none_or(|session| session.phase != PracticePhase::Answering)
        {
            return;
        }

        self.refresh_answer_preview();
        let (id, review_token) = {
            let mut session = self.practice.borrow_mut();
            let Some(session) = session.as_mut() else {
                return;
            };
            if !session.finish_answer_feedback(correct, choice) {
                return;
            }
            let mut token = session.review_token.take();
            if session.cued_input() {
                token = None;
            }
            (session.diagnostic_id, token)
        };
        if !correct {
            self.cancel_card_close();
        }
        if let Some(token) = review_token {
            if self.review_save_timer.running() {
                self.finish_review_save(None);
            }
            let outcome =
                self.library
                    .submit_answer(&token, correct, chrono::Utc::now().timestamp());
            if let Err(error) = outcome {
                self.report_review_failure(Some(id), error);
            } else if self.library.answer_pending() {
                let weak = Rc::downgrade(self);
                self.review_save_timer.start(
                    TimerMode::Repeated,
                    Duration::from_millis(50),
                    move || {
                        if let Some(app) = weak.upgrade()
                            && !app.library.answer_pending()
                        {
                            app.finish_review_save(Some(id));
                        }
                    },
                );
            } else {
                self.finish_review_save(Some(id));
            }
        }
        // An immediate error dialog can close or replace this card.
        if correct
            && self
                .practice
                .borrow()
                .as_ref()
                .is_some_and(|s| s.diagnostic_id == id)
        {
            self.arm_card_close();
        }
    }

    fn finish_review_save(self: &Rc<Self>, id: Option<u64>) {
        self.review_save_timer.stop();
        if let Err(error) = self.library.flush_answers() {
            self.report_review_failure(id, error);
        }
    }

    fn report_review_failure(self: &Rc<Self>, id: Option<u64>, error: String) {
        let affected = self
            .practice
            .borrow()
            .as_ref()
            .filter(|session| Some(session.diagnostic_id) == id)
            .map(|session| session.window.clone_strong());
        if let Some(window) = &affected {
            window.set_learning_unavailable(true);
        }
        // A late modal error must not use up the time to read the answer.
        let restart = affected.is_some()
            && self.card_close_timer.running()
            && self.main_window.borrow().is_none();
        if restart {
            self.cancel_card_close();
        }
        self.notify(&tr!("练习结果未能保存：{error}", error = error), true);
        if restart
            && self
                .practice
                .borrow()
                .as_ref()
                .is_some_and(|s| Some(s.diagnostic_id) == id)
        {
            self.arm_card_close();
        }
    }
}

fn show_formula_error(
    session: &PracticeSession,
    edit: &mut crate::structured_math::Session,
    error: String,
) {
    edit.set_validation_error(error.clone());
    session
        .window
        .global::<crate::MathInputState>()
        .set_error(error.into());
}

fn prepare_formula_attempt(
    session: &PracticeSession,
    edit: &mut crate::structured_math::Session,
) -> Option<AnswerAttempt> {
    let draft = edit.latex_source();
    if draft.trim().is_empty() {
        show_formula_error(session, edit, tr!("请输入答案").to_owned());
        return None;
    }
    let ui = session.window.global::<crate::MathInputState>();
    let (latex, input) = match edit.complete() {
        Ok(latex) => {
            let input = crate::structured_math::answer_input(&latex);
            (latex, input)
        }
        Err(error) => {
            let Some(spelling) = session.question.card.edited_literal_spelling(&draft) else {
                show_formula_error(session, edit, error);
                return None;
            };
            (draft, spelling.to_owned())
        }
    };
    Some(AnswerAttempt {
        input,
        math_latex: Some(latex),
        keypad_expanded: ui.get_keypad_expanded(),
    })
}

pub(super) fn sync_answer_position(
    session: &PracticeSession,
    anchor: i32,
    caret: i32,
    restore: bool,
) {
    let input = session.window.get_answer_text();
    let bound = |offset: i32| {
        let mut offset = (offset.max(0) as usize).min(input.len());
        while !input.as_str().is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    };
    let anchor = bound(anchor);
    let caret = bound(caret);
    session
        .input_history
        .borrow_mut()
        .set_selection(input.as_str(), anchor, caret);
    let previous = session.window.get_answer_position();
    session.window.set_answer_position(FormulaPosition {
        anchor: anchor as i32,
        caret: caret as i32,
        bytes: input.len() as i32,
        revision: previous.revision.wrapping_add(i32::from(restore)),
    });
}

// Assessment is shared by the application and offscreen record regressions.
fn assess_input(session: &mut PracticeSession, attempt: AnswerAttempt) -> Option<Assessment> {
    if session.answered()
        || session.prepared.knowledge_only
        || session.prepared.mode != AnswerMode::Input
    {
        return None;
    }
    if attempt.input.trim().is_empty() {
        session.window.set_input_error(tr!("请输入答案").into());
        return None;
    }
    let card = &session.question.card;
    let assessment = if session.prepared.allows_formula_input() {
        card.assess_edited_formula(attempt.math_latex.as_deref()?)
    } else if card.accepts(&attempt.input) {
        Assessment::Correct
    } else {
        Assessment::Incorrect
    };
    if assessment.grade().is_some() {
        session.last_attempt = Some(attempt);
    }
    Some(assessment)
}

impl PracticeSession {
    pub(super) fn cued_input(&self) -> bool {
        self.prepared.mode == AnswerMode::Input && self.answer_cues_seen
    }

    pub(super) fn present(&mut self, library: &LibrarySession, origin: LearningOrigin) {
        self.review_token = library.presented(
            &self.question,
            &self.prepared,
            chrono::Utc::now().timestamp(),
            origin,
        );
        self.window
            .set_learning_unavailable(self.review_token.is_none());
    }

    fn finish_answer_feedback(&mut self, correct: bool, choice: Option<usize>) -> bool {
        if self.phase != PracticePhase::Answering || self.prepared.knowledge_only {
            return false;
        }
        self.phase = PracticePhase::Feedback { correct };
        // Replacing a stack of choices with one answer must not move the
        // window. Keep its current height for this question only.
        if choice.is_some() && self.window.get_card_height() == 0.0 {
            let window = self.window.window();
            self.window
                .set_card_height(window.size().to_logical(window.scale_factor()).height);
        }
        self.window
            .set_selected_option(choice.map_or(-1, |index| index as i32));
        self.window.set_correct_option(
            self.prepared
                .correct_index()
                .map_or(-1, |index| index as i32),
        );
        self.window.set_feedback(if correct { 1 } else { 2 });
        // The option buttons have left the focus chain.
        self.window.invoke_focus_answer();
        true
    }
}

pub(in crate::app) fn problem_context(
    session: &PracticeSession,
    math: Option<&crate::structured_math::Session>,
) -> r#try::problem_report::ProblemContext {
    use r#try::problem_report::{Outcome, ProblemContext};
    let window = &session.window;
    let math_error = window.global::<crate::MathInputState>().get_error();
    ProblemContext {
        card: session.question.card.clone(),
        mode: session.prepared.mode,
        knowledge_only: session.prepared.knowledge_only,
        displayed_prompt: session.prepared.prompt.clone(),
        displayed_answer: session.prepared.answer.clone(),
        options: session.prepared.options.clone(),
        selected_option: usize::try_from(window.get_selected_option()).ok(),
        outcome: if session.prepared.knowledge_only {
            Outcome::Knowledge
        } else {
            match session.phase {
                PracticePhase::Feedback { correct: true } => Outcome::Correct,
                PracticePhase::Feedback { correct: false } => Outcome::Incorrect,
                _ => Outcome::Unanswered,
            }
        },
        current_input: math.map_or_else(
            || window.get_answer_text().to_string(),
            |edit| edit.source(),
        ),
        current_math_latex: math.map(|edit| edit.latex_source()),
        keypad_expanded: window
            .global::<crate::MathInputState>()
            .get_keypad_expanded(),
        last_attempt: session.last_attempt.clone(),
        input_error: if math.is_some() && !math_error.is_empty() {
            math_error.to_string()
        } else {
            window.get_input_error().to_string()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{click, key, paint, software_window};
    use crate::{PracticeAction, ProblemRecordStatus};
    use slint::PhysicalSize;
    use slint::platform::Key;
    #[cfg(target_os = "windows")]
    use r#try::math_answer;
    use r#try::problem_report::{self, Outcome};
    use r#try::window_position::PracticeCardSize;

    const MIN_CARD_SIZE: PhysicalSize =
        PhysicalSize::new(PracticeCardSize::MIN.width, PracticeCardSize::MIN.height);

    fn session(window: &PracticeWindow) -> PracticeSession {
        let card = serde_json::from_str(
            r#"{
            "id":"card-1", "prompt":"ln(x^y) = ?", "answer":"yln(x)",
            "answer_latex":"y\\ln(x)"
        }"#,
        )
        .unwrap();
        let prepared = PreparedQuestion::new(&card, AnswerMode::Input, &mut rand::rng()).unwrap();
        window.set_prompt(prepared.prompt.text.clone().into());
        window.set_standard_answer(prepared.answer.text.clone().into());
        PracticeSession {
            diagnostic_id: 7,
            window: window.clone_strong(),
            question: Question {
                key: QuestionKey {
                    pack_id: "pack-1".into(),
                    card_id: "card-1".into(),
                },
                card,
            },
            prepared,
            phase: PracticePhase::Answering,
            input_guard: None,
            review_token: None,
            answer_cues_seen: false,
            input_history: RefCell::default(),
            last_attempt: None,
            close_countdown: CloseCountdown::default(),
        }
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn dismiss_retires_the_question_immediately_and_only_finishes_its_own_window() {
        let adapter = software_window();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let library = Library::default();
        let floating = Rc::new(FloatingWindow::new(&library.settings));
        let app = App::new(store, library, floating).unwrap();
        let open = |id, motion| {
            let card = PracticeWindow::new().unwrap();
            let mut scene = session(&card);
            scene.diagnostic_id = id;
            app.bind_practice_window(&card, id, false);
            app.practice.replace(Some(scene));
            card.global::<crate::Theme>().set_motion(motion);
            card.show().unwrap();
            adapter.set_size(MIN_CARD_SIZE);
            paint(&adapter);
            card
        };
        let first = open(7, crate::MotionPreference::Full);
        assert!(first.animate_visibility(false));
        let opening_scale = first.get_frame_scale();
        first.invoke_dismiss();
        assert!(app.practice.borrow().is_none() && app.reminder_timer.running());
        assert_eq!(first.get_frame_scale(), opening_scale);
        app.hide_outgoing_practice();
        let second = open(8, crate::MotionPreference::Full);
        app.prepare_practice_math();
        let math = second.global::<crate::MathInputState>();
        math.invoke_committed("x".into());
        // Late input from the dismissed window must not change or grade card 8.
        let stale = first.global::<crate::MathInputState>();
        stale.invoke_committed("y".into());
        first.invoke_submit_answer("y".into());
        stale.invoke_dismiss();
        assert_eq!(second.get_answer_text(), "x");
        assert_eq!(second.get_feedback(), 0);
        assert!(math.get_open());
        assert_eq!(app.practice.borrow().as_ref().unwrap().diagnostic_id, 8);
        second.invoke_dismiss();
        first.invoke_dismiss_finished();
        assert_eq!(app.outgoing_practice.borrow().as_ref().unwrap().0, 8);
        second
            .global::<crate::Theme>()
            .set_motion(crate::MotionPreference::Reduced);
        paint(&adapter);
        assert!(app.outgoing_practice.borrow().is_none());

        let instant = open(9, crate::MotionPreference::Reduced);
        assert!(!instant.animate_visibility(false));
        instant.invoke_dismiss();
        assert!(app.practice.borrow().is_none() && app.outgoing_practice.borrow().is_none());
    }

    // AppKit requires a native tray on the process main thread. The card-only
    // menu test and preference round trip still run on every platform.
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn practice_menu_locks_and_unlocks_the_open_card_and_saves_the_setting() {
        let adapter = software_window();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let library = store.load().unwrap();
        let floating = Rc::new(FloatingWindow::new(&library.settings));
        let app = App::new(store, library, floating).unwrap();
        let card = PracticeWindow::new().unwrap();
        let practice = session(&card);
        app.bind_practice_menu(&card, practice.diagnostic_id);
        app.practice.replace(Some(practice));
        card.global::<crate::Theme>()
            .set_motion(crate::MotionPreference::Reduced);
        card.set_answer_text("draft".into());
        card.show().unwrap();
        adapter.set_size(MIN_CARD_SIZE);
        paint(&adapter);

        let anchor = (
            MIN_CARD_SIZE.width as f32 - 10.0,
            MIN_CARD_SIZE.height as f32 - 10.0,
        );
        card.invoke_open_context_menu(anchor.0, anchor.1);
        paint(&adapter);
        click(
            &card,
            &adapter,
            card.get_context_menu_left() + 24.0,
            card.get_context_menu_top() + 85.0,
        );
        assert!(!card.get_context_menu_open());
        assert!(card.get_card_locked());
        assert!(!card.get_move_enabled());
        assert!(app.store.load().unwrap().settings.practice_card_locked);

        card.invoke_open_context_menu(anchor.0, anchor.1);
        paint(&adapter);
        key(&card, &adapter, Key::DownArrow);
        key(&card, &adapter, Key::DownArrow);
        key(&card, &adapter, Key::Return);
        assert!(!card.get_context_menu_open());
        assert!(!card.get_card_locked());
        assert!(card.get_move_enabled());
        assert!(!app.store.load().unwrap().settings.practice_card_locked);
        assert_eq!(card.get_answer_text(), "draft");
        assert!(app.practice.borrow().is_some());
        card.hide().unwrap();
    }

    #[cfg(target_os = "windows")]
    fn practice_fixture() -> (tempfile::TempDir, Rc<App>, Question) {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let library = store.load().unwrap();
        let pack = library
            .packs
            .iter()
            .find(|p| p.id == "math_recall")
            .unwrap();
        let authored = pack.cards.first().unwrap();
        let question = Question {
            key: QuestionKey {
                pack_id: pack.id.clone(),
                card_id: authored.id.clone().unwrap(),
            },
            card: authored.clone(),
        };
        let floating = Rc::new(FloatingWindow::new(&library.settings));
        let app = App::new(store, library, floating).unwrap();
        let now = chrono::Utc::now().timestamp();
        app.library
            .draw(None, now, &mut rand::rng(), app.store.media())
            .unwrap();
        (directory, app, question)
    }

    #[cfg(target_os = "windows")]
    fn choice_session() -> (tempfile::TempDir, Rc<App>, PracticeWindow) {
        let adapter = software_window();
        let (directory, app, question) = practice_fixture();
        let window = PracticeWindow::new().unwrap();
        let mut active = session(&window);
        let mode = AnswerMode::MultipleChoice;
        active.question = question;
        active.prepared =
            PreparedQuestion::new(&active.question.card, mode, &mut rand::rng()).unwrap();
        active.answer_cues_seen = true;
        active.review_token = app.library.presented(
            &active.question,
            &active.prepared,
            chrono::Utc::now().timestamp(),
            LearningOrigin::Manual,
        );
        assert!(active.review_token.is_some());
        apply_question(&window, &active.prepared);
        app.bind_practice_window(&window, active.diagnostic_id, false);
        app.practice.replace(Some(active));
        window.show().unwrap();
        adapter.set_size(MIN_CARD_SIZE);
        window.invoke_focus_answer();
        paint(&adapter);
        (directory, app, window)
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn a_missing_review_token_is_visible_on_the_card_until_recording_recovers() {
        let _adapter = software_window();
        let (_directory, app, question) = practice_fixture();
        let window = PracticeWindow::new().unwrap();
        let mut active = session(&window);
        active.question = question;
        let blank = tempfile::tempdir().unwrap();
        let store = Store::open(blank.path().to_owned()).unwrap();
        let dormant = LibrarySession::new(Arc::new(store), Library::default());
        active.present(&dormant, LearningOrigin::Manual);
        assert!(window.get_learning_unavailable());
        active.present(&app.library, LearningOrigin::Manual);
        assert!(!window.get_learning_unavailable());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn a_late_write_error_never_marks_a_newer_card_unavailable() {
        let (_directory, app, window) = choice_session();
        let main = MainWindow::new().unwrap();
        app.main_window.replace(Some(main.clone_strong()));
        let id = app.practice.borrow().as_ref().unwrap().diagnostic_id;
        app.report_review_failure(Some(id.wrapping_sub(1)), "earlier".into());
        assert!(main.get_message().contains("earlier"));
        assert!(!window.get_learning_unavailable());
        app.report_review_failure(Some(id), "current".into());
        assert!(main.get_message().contains("current"));
        assert!(window.get_learning_unavailable());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn only_plain_digit_presses_answer_and_record_once() {
        use slint::platform::WindowEvent::{KeyPressRepeated, KeyPressed, KeyReleased};
        let (directory, _app, window) = choice_session();
        let path = directory.path().join("learning_state.json");
        let send = |event| window.window().dispatch_event(event);
        send(KeyPressed {
            text: Key::Control.into(),
        });
        send(KeyPressed { text: "1".into() });
        send(KeyReleased { text: "1".into() });
        send(KeyReleased {
            text: Key::Control.into(),
        });
        send(KeyPressRepeated { text: "2".into() });
        assert_eq!(window.get_feedback(), 0);
        assert!(!path.exists());
        send(KeyPressed { text: "1".into() });
        assert_ne!(window.get_feedback(), 0);
        let record = std::fs::read(&path).unwrap();
        send(KeyPressRepeated { text: "2".into() });
        assert_eq!(std::fs::read(path).unwrap(), record);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn feedback_waits_for_both_preview_and_resize_and_ignores_stale_dismissals() {
        let (_directory, app, window) = choice_session();
        window.set_question_image(slint::Image::from_rgba8(slint::SharedPixelBuffer::<
            slint::Rgba8Pixel,
        >::new(20, 20)));
        window.invoke_preview_question_image();
        let old = app.image_preview.borrow().as_ref().unwrap().clone_strong();
        let answer = app
            .practice
            .borrow()
            .as_ref()
            .unwrap()
            .prepared
            .correct_index()
            .unwrap();
        window.invoke_choose_answer(answer as i32);
        assert!(!app.card_close_timer.running());
        old.invoke_dismiss();
        assert!(app.card_close_timer.running());
        window.invoke_preview_question_image();
        assert!(!app.card_close_timer.running());
        old.invoke_dismiss();
        let current = app.image_preview.borrow().as_ref().unwrap().clone_strong();
        window.set_resizing(true);
        app.update_card_close_hold(7);
        current.invoke_dismiss();
        assert!(!app.card_close_timer.running());
        window.set_resizing(false);
        app.update_card_close_hold(7);
        assert!(app.card_close_timer.running());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn changing_the_live_type_saves_the_preference_without_counting_cued_recall() {
        let adapter = software_window();
        let (directory, app, question) = practice_fixture();
        let now = chrono::Utc::now().timestamp();
        let card = PracticeWindow::new().unwrap();
        card.global::<crate::Theme>()
            .set_motion(crate::MotionPreference::Reduced);
        card.show().unwrap();
        adapter.set_size(MIN_CARD_SIZE);
        let present = |id, mode| {
            app.cancel_card_close();
            card.set_feedback(0);
            let mut active = session(&card);
            active.diagnostic_id = id;
            active.question = question.clone();
            active.prepared =
                PreparedQuestion::new(&question.card, mode, &mut rand::rng()).unwrap();
            active.answer_cues_seen = mode != AnswerMode::Input;
            active.review_token =
                app.library
                    .presented(&question, &active.prepared, now, LearningOrigin::Manual);
            assert!(active.review_token.is_some());
            apply_question(&card, &active.prepared);
            app.bind_practice_menu(&card, id);
            app.practice.replace(Some(active));
            app.prepare_practice_math();
            paint(&adapter);
        };
        let saved_mode = || {
            app.store
                .load()
                .unwrap()
                .card_answer_mode(&question.key.pack_id, &question.key.card_id)
        };
        let review_path = directory.path().join("learning_state.json");
        let switch_to = |mode: AnswerMode| {
            card.invoke_practice_action(PracticeAction::SetAnswerMode, mode.index());
            paint(&adapter);
            assert_eq!(card.get_answer_mode(), mode.index());
            assert_eq!(saved_mode(), mode);
        };

        present(10, AnswerMode::Input);
        assert!(!card.get_cued_input());
        app.edit_structured_math(|math| {
            math.insert("x");
            true
        });
        assert!(card.get_input_math_mode());
        switch_to(AnswerMode::MultipleChoice);
        assert!(!card.get_input_math_mode());
        assert!(card.get_answer_text().is_empty());
        assert_eq!(card.get_options().row_count(), 3);
        switch_to(AnswerMode::TrueFalse);
        assert_eq!(
            &*card.get_prompt(),
            question.card.true_false.as_ref().unwrap().statement
        );
        assert_eq!(card.get_options().row_count(), 2);
        assert!(!review_path.exists(), "Switching alone has no grade");
        assert_eq!(app.practice.borrow().as_ref().unwrap().diagnostic_id, 10);
        app.choose_answer(0);
        assert_eq!(card.get_feedback(), 1);
        let judged = std::fs::read(&review_path).unwrap();
        let record: serde_json::Value = serde_json::from_slice(&judged).unwrap();
        assert_eq!(
            record["presentations"], 1,
            "Switching does not advance the schedule"
        );
        assert_eq!(record["reviews"][0]["mode"], "true_false");
        app.switch_practice_answer_mode(10, AnswerMode::Input)
            .unwrap();
        assert_eq!(saved_mode(), AnswerMode::TrueFalse, "Feedback is final");

        present(11, saved_mode());
        switch_to(AnswerMode::Input);
        assert!(card.get_cued_input());
        assert!(card.get_input_math_mode());
        assert_eq!(&*card.get_prompt(), question.card.prompt);
        app.edit_structured_math(|math| {
            math.insert("cos(x)");
            true
        });
        app.submit_answer("");
        assert_eq!(card.get_feedback(), 1);
        assert_eq!(std::fs::read(&review_path).unwrap(), judged);
        app.cancel_card_close();
        card.hide().unwrap();
    }

    #[test]
    fn a_stacked_choice_keeps_the_window_height_and_replaces_the_buttons() {
        let adapter = software_window();
        let window = PracticeWindow::new().unwrap();
        let mut scene = session(&window);
        let card = serde_json::from_str(
            r#"{"prompt":"Density?","answer":"mass divided by volume","aliases":["mass / volume"],
                "distractors":[{"text":"mass / volume"},{"text":"force divided by area"}]}"#,
        )
        .unwrap();
        scene.prepared =
            PreparedQuestion::new(&card, AnswerMode::MultipleChoice, &mut rand::rng()).unwrap();
        apply_question(&window, &scene.prepared);
        window.show().unwrap();
        let size = PhysicalSize::new(MIN_CARD_SIZE.width, 340);
        adapter.set_size(size);
        paint(&adapter);
        assert!(window.get_stacked_options());
        let stack_height = window.get_answer_row_height();

        // Existing packs can have an equivalent answer among the distractors.
        let selected = scene
            .prepared
            .options
            .iter()
            .position(|option| option.text == "mass / volume")
            .unwrap();
        let grade = scene.prepared.accepts_choice(selected).unwrap();
        assert!(scene.finish_answer_feedback(grade, Some(selected)));
        paint(&adapter);
        assert_eq!(window.get_feedback(), 1);
        assert_eq!(
            window.get_standard_answer().as_str(),
            "mass divided by volume"
        );
        assert_eq!(window.get_card_height(), size.height as f32);
        assert!(!window.get_stacked_options());
        assert!(window.get_answer_row_height() < stack_height);
        assert!(window.get_answer_area_height() >= window.get_answer_natural_height());
        assert_eq!(window.get_content_scroll_y(), 0.0);
        window.hide().unwrap();
    }

    #[test]
    fn a_missed_choice_preserves_the_attempt_for_problem_reports_only() {
        let adapter = software_window();
        let window = PracticeWindow::new().unwrap();
        let mut scene = session(&window);
        scene.question.card = serde_json::from_str(
            r#"{"prompt":"(sin x)′ = ?", "answer":"cos(x)", "answer_latex":"\\cos(x)",
                "distractors":[{"text":"sin(x)"},{"text":"−cos(x)"}]}"#,
        )
        .unwrap();
        scene.prepared = PreparedQuestion::new(
            &scene.question.card,
            AnswerMode::MultipleChoice,
            &mut rand::rng(),
        )
        .unwrap();
        apply_question(&window, &scene.prepared);
        window
            .global::<crate::Theme>()
            .set_motion(crate::MotionPreference::Reduced);
        window.show().unwrap();
        adapter.set_size(MIN_CARD_SIZE);
        paint(&adapter);
        let correct = scene.prepared.correct_index().unwrap();
        let chosen = (correct + 1) % 3;
        assert!(scene.finish_answer_feedback(false, Some(chosen)));
        assert_eq!(window.get_selected_option(), chosen as i32);
        assert_eq!(window.get_correct_option(), correct as i32);
        paint(&adapter);
        assert_eq!(window.get_standard_answer().as_str(), "cos(x)");
        assert!(window.get_answer_formula_width() > 0.0);
        let height = window.get_answer_area_height();
        assert!(height >= window.get_answer_formula_height());
        formula_presentation::apply_practice(&window, &scene.prepared, 2.0);
        paint(&adapter);
        assert_eq!(window.get_answer_area_height(), height);
        let report = problem_context(&scene, None);
        assert_eq!(report.selected_option, Some(chosen));
        assert_eq!(report.options, scene.prepared.options);
        assert_eq!(report.outcome, Outcome::Incorrect);
        assert!(!scene.finish_answer_feedback(true, Some(correct)));
        assert_eq!(window.get_feedback(), 2);
        window.hide().unwrap();
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn practice_input_uses_the_saved_format_when_typing_or_pasting() {
        use slint::platform::WindowEvent;

        let adapter = software_window();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let library = Library::default();
        let code = library
            .packs
            .iter()
            .flat_map(|pack| &pack.cards)
            .find(|card| card.id.as_deref() == Some("cpp_unique_pointer"))
            .unwrap()
            .clone();
        let template = r#try::knowledge::KnowledgePack::from_json(include_bytes!(
            "../../../knowledge_packs/rust_template.json"
        ))
        .unwrap();
        let transpose = template
            .cards
            .iter()
            .find(|card| card.id.as_deref() == Some("option_transpose"))
            .unwrap();
        let hybridization = library
            .packs
            .iter()
            .flat_map(|pack| &pack.cards)
            .find(|card| card.id.as_deref() == Some("methane_hybridization"))
            .unwrap()
            .clone();
        let calculus = r#try::knowledge::KnowledgePack::from_json(include_bytes!(
            "../../../knowledge_packs/authoring_template.json"
        ))
        .unwrap();
        let reciprocal = calculus
            .cards
            .iter()
            .find(|card| card.id.as_deref() == Some("reciprocal_antiderivative"))
            .unwrap();
        let product_rule = calculus
            .cards
            .iter()
            .find(|card| card.id.as_deref() == Some("product_rule"))
            .unwrap();
        let power_derivative = calculus
            .cards
            .iter()
            .find(|card| card.id.as_deref() == Some("power_derivative"))
            .unwrap();
        let mut literal = code.clone();
        literal.answer = "x_i".into();
        literal.aliases.clear();
        let mut formula = literal.clone();
        formula.answer_latex = Some("x_{i}".into());
        formula.aliases = vec!["transpose()".into()];
        let mut power = formula.clone();
        power.answer = "(u)^(n+m)".into();
        power.answer_latex = Some(r"\left(u\right)^{n+m}".into());
        power.aliases.clear();
        let mut subscript = power.clone();
        subscript.answer = "(u)_(i+1)".into();
        subscript.answer_latex = Some(r"\left(u\right)_{i+1}".into());
        let mut path = literal.clone();
        path.answer = r"src\main.rs".into();
        let mut path_with_formula_prompt = literal.clone();
        path_with_formula_prompt.prompt_latex = Some(r"f(x)=?".into());
        path_with_formula_prompt.answer = "src/main.rs".into();
        let mut literal_ratio = path_with_formula_prompt.clone();
        literal_ratio.answer = "m/s".into();
        let floating = Rc::new(FloatingWindow::new(&library.settings));
        let app = App::new(store, library, floating).unwrap();

        for (card, input, paste, structured, feedback) in [
            (&code, "std::unique_ptr", false, false, 1),
            (&code, "unique_ptr", false, false, 1),
            (&code, "unique_ptr", true, false, 1),
            (&code, "unique_{ptr}", true, false, 2),
            (transpose, "transpose()", false, false, 1),
            (&literal, "x_i", false, false, 1),
            (&literal, "x_{i}", true, false, 2),
            (&literal, "sqrt(", false, false, 2),
            (&path, r"src\main.rs", false, false, 1),
            (&path_with_formula_prompt, "src/main.rs", false, false, 1),
            (&literal_ratio, "m/s", false, false, 1),
            (&formula, "x_i", false, true, 1),
            (&formula, "x_{i}", true, true, 1),
            (&formula, "transpose()", false, true, 1),
            (&formula, "transpose()", true, true, 1),
            (&power, "(u)^n+m", false, true, 1),
            (&subscript, "(u)_i+1", false, true, 1),
            (&hybridization, "sp^3", false, true, 1),
            (&hybridization, "sp^3", true, true, 1),
            (reciprocal, "ln(abs(x))+C", false, true, 1),
            (reciprocal, "ln(abs(x))+C", true, true, 1),
            (product_rule, "u'v+uv'", false, true, 1),
            (power_derivative, r"\left(nx\right)^{n-1}", true, true, 2),
            (power_derivative, r"n\cdot x^{n-1}", true, true, 1),
        ] {
            let window = PracticeWindow::new().unwrap();
            let mut scene = session(&window);
            scene.prepared =
                PreparedQuestion::new(card, AnswerMode::Input, &mut rand::rng()).unwrap();
            scene.question.card = card.clone();
            window.set_formula_input_allowed(scene.prepared.allows_formula_input());
            window.set_prompt(scene.prepared.prompt.text.clone().into());
            window.set_standard_answer(card.answer.clone().into());
            app.bind_practice_window(&window, scene.diagnostic_id, false);
            app.practice.replace(Some(scene));
            app.prepare_practice_math();
            window.show().unwrap();
            adapter.set_size(MIN_CARD_SIZE);
            window.invoke_focus_answer();
            assert_eq!(
                window.get_input_math_mode(),
                structured,
                "before typing {input}"
            );
            let enter_text = |text: slint::SharedString| {
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text });
                paint(&adapter);
            };
            if paste {
                enter_text(input.into());
            } else {
                for ch in input.chars() {
                    enter_text(ch.to_string().into());
                }
            }
            assert_eq!(window.get_input_math_mode(), structured, "editing {input}");
            assert!(app.has_pending_update_edits(), "editing {input}");
            key(&window, &adapter, Key::Return);
            assert_eq!(window.get_feedback(), feedback, "submitting {input}");
            assert!(!app.has_pending_update_edits(), "submitted {input}");
            if !structured {
                assert_eq!(window.get_answer_text(), input, "submitted text: {input}");
                assert_eq!(window.get_input_preview().formula_width, 0.0);
            }
            app.cancel_card_close();
            window.hide().unwrap();
            app.practice.borrow_mut().take();
        }
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn empty_answers_prompt_for_input_and_leave_the_same_card_ready_to_grade() {
        use slint::platform::WindowEvent;

        let adapter = software_window();
        let (_directory, app, _) = practice_fixture();
        for formula in [false, true] {
            let window = PracticeWindow::new().unwrap();
            let mut scene = session(&window);
            scene.question.card.answer = "x".into();
            scene.question.card.answer_latex = formula.then(|| "x".into());
            scene.prepared =
                PreparedQuestion::new(&scene.question.card, AnswerMode::Input, &mut rand::rng())
                    .unwrap();
            apply_question(&window, &scene.prepared);
            app.bind_practice_window(&window, scene.diagnostic_id, false);
            app.practice.replace(Some(scene));
            app.prepare_practice_math();
            window.set_show_practice_hints(false);
            window.show().unwrap();
            adapter.set_size(MIN_CARD_SIZE);
            window.invoke_focus_practice();
            paint(&adapter);

            if !formula {
                key(&window, &adapter, Key::Space);
                assert_eq!(window.get_answer_text(), " ");
            }
            key(&window, &adapter, Key::Return);
            let message = || {
                if formula {
                    window.global::<crate::MathInputState>().get_error()
                } else {
                    window.get_input_error()
                }
            };
            assert!(!message().is_empty());
            assert_eq!(window.get_feedback(), 0);
            assert!(
                app.practice
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .last_attempt
                    .is_none()
            );
            assert!(!app.card_close_timer.running());

            window
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text: "x".into() });
            window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text: "x".into() });
            assert!(message().is_empty());
            key(&window, &adapter, Key::Return);
            assert_eq!(window.get_feedback(), 1);
            app.cancel_card_close();
            window.hide().unwrap();
            app.practice.borrow_mut().take();
        }
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn practice_keeps_a_missing_operand_editable_and_grades_only_the_completed_answer() {
        let _adapter = software_window();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let library = Library::default();
        let floating = Rc::new(FloatingWindow::new(&library.settings));
        let app = App::new(store, library, floating).unwrap();
        let window = PracticeWindow::new().unwrap();
        let mut scene = session(&window);
        scene.question.card.answer = "x+1".into();
        scene.question.card.answer_latex = Some("x+1".into());
        scene.prepared =
            PreparedQuestion::new(&scene.question.card, AnswerMode::Input, &mut rand::rng())
                .unwrap();
        formula_presentation::apply_practice(&window, &scene.prepared, 1.0);
        app.bind_practice_window(&window, scene.diagnostic_id, false);
        app.practice.replace(Some(scene));
        app.prepare_practice_math();
        let math = window.global::<crate::MathInputState>();
        math.invoke_committed("x".into());
        math.invoke_committed("+".into());
        window.invoke_submit_answer(window.get_answer_text());
        assert_eq!(window.get_feedback(), 0);
        assert!(math.get_open());
        assert!(!math.get_error().is_empty());
        assert!(app.has_pending_update_edits());
        {
            let practice = app.practice.borrow();
            let scene = practice.as_ref().unwrap();
            assert!(!scene.answered());
            assert!(scene.last_attempt.is_none());
        }
        math.invoke_committed("1".into());
        window.invoke_submit_answer(window.get_answer_text());
        assert_eq!(window.get_feedback(), 1);
        app.cancel_card_close();
        let practice = app.practice.borrow();
        let scene = practice.as_ref().unwrap();
        assert!(scene.answered());
        assert_eq!(
            scene.last_attempt.as_ref().unwrap().math_latex.as_deref(),
            Some("x+1")
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn a_broken_reference_cannot_grade_the_fallback_label_or_end_practice() {
        let _adapter = software_window();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let library = Library::default();
        let floating = Rc::new(FloatingWindow::new(&library.settings));
        let app = App::new(store, library, floating).unwrap();
        let window = PracticeWindow::new().unwrap();
        let mut scene = session(&window);
        scene.question.card.answer = "x".into();
        scene.question.card.answer_latex = Some(r"\frac{1}{}".into());
        scene.prepared =
            PreparedQuestion::new(&scene.question.card, AnswerMode::Input, &mut rand::rng())
                .unwrap();
        formula_presentation::apply_practice(&window, &scene.prepared, 1.0);
        app.bind_practice_window(&window, scene.diagnostic_id, false);
        app.practice.replace(Some(scene));
        app.prepare_practice_math();
        let math = window.global::<crate::MathInputState>();
        math.invoke_committed("x".into());
        assert!(app.has_pending_update_edits());
        window.invoke_submit_answer(window.get_answer_text());
        assert_eq!(window.get_feedback(), 0);
        assert!(math.get_open());
        assert!(!math.get_error().is_empty());
        assert_eq!(window.get_answer_text(), "x");
        let practice = app.practice.borrow();
        let scene = practice.as_ref().unwrap();
        assert!(!scene.answered());
        assert!(scene.last_attempt.is_none());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn practice_slash_opens_a_fraction_before_typing_the_denominator() {
        use slint::platform::WindowEvent;

        let adapter = software_window();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let library = Library::default();
        let floating = Rc::new(FloatingWindow::new(&library.settings));
        let app = App::new(store, library, floating).unwrap();

        let card = serde_json::from_value::<r#try::knowledge::Card>(serde_json::json!({
            "prompt": "sin(pi/6) = ?",
            "prompt_latex": r"\sin(\pi/6)=?",
            "answer": "1/2",
            "answer_latex": r"\frac{1}{2}",
        }))
        .unwrap();
        let mut with_alias = card.clone();
        with_alias.prompt = "Half of u?".into();
        with_alias.prompt_latex = None;
        with_alias.answer = "0.5u".into();
        with_alias.answer_latex = Some(r"\frac{1}{2}u".into());
        with_alias.aliases = vec!["u/2".into(), "u/二".into()];
        for (card, numerator, expected) in [
            (&card, "1", r"\frac{1}{2}"),
            (&with_alias, "u ", r"\frac{u}{2}"),
            (&with_alias, "u", r"\frac{u}{2}"),
            (&card, "(1)", r"\frac{1}{2}"),
        ] {
            let window = PracticeWindow::new().unwrap();
            let mut scene = session(&window);
            scene.prepared =
                PreparedQuestion::new(card, AnswerMode::Input, &mut rand::rng()).unwrap();
            scene.question.card = card.clone();
            window.set_formula_input_allowed(scene.prepared.allows_formula_input());
            formula_presentation::apply_practice(&window, &scene.prepared, 1.0);
            app.bind_practice_window(&window, scene.diagnostic_id, false);
            app.practice.replace(Some(scene));
            app.prepare_practice_math();
            window.show().unwrap();
            adapter.set_size(MIN_CARD_SIZE);
            window.invoke_focus_answer();
            let type_key = |text: &str| {
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
                paint(&adapter);
            };

            for character in numerator.chars() {
                type_key(&character.to_string());
            }
            type_key("/");
            assert!(
                window.get_input_math_mode(),
                "the first slash after {numerator} stayed in the text field: {}",
                window.get_answer_text()
            );
            let math = window.global::<crate::MathInputState>();
            assert!(!math.get_keypad_expanded());
            {
                let active = app.structured_math.borrow();
                let (_, edit) = active.as_ref().unwrap();
                let draft = edit.latex_source();
                assert!(draft.starts_with(r"\frac"), "{draft}");
                assert!(edit.complete().is_err(), "the denominator is still blank");
            }
            key(&window, &adapter, Key::Return);
            assert_eq!(window.get_feedback(), 0);
            assert!(!math.get_error().is_empty());
            let message = math.get_error();
            math.invoke_refresh_view();
            assert_eq!(math.get_error(), message);
            assert!(
                app.practice
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .last_attempt
                    .is_none()
            );
            type_key("2");
            assert!(math.get_error().is_empty());
            let completed = app
                .structured_math
                .borrow()
                .as_ref()
                .unwrap()
                .1
                .complete()
                .unwrap();
            assert!(
                math_answer::matches_formula(&completed, expected, &[]),
                "{numerator}/2: {completed}"
            );
            key(&window, &adapter, Key::Return);
            assert_eq!(window.get_feedback(), 1);
            app.cancel_card_close();
            window.hide().unwrap();
            app.practice.borrow_mut().take();
        }
    }

    #[test]
    fn submitted_math_is_captured_and_saved_through_the_record_menu() {
        let adapter = software_window();
        let directory = tempfile::tempdir().unwrap();
        for (index, (expression, correct, expanded)) in
            [("yln(x)", true, false), ("ln(x)", false, true)]
                .into_iter()
                .enumerate()
        {
            let store =
                Rc::new(Store::open(directory.path().join(format!("case_{index}"))).unwrap());
            let edit = crate::structured_math::Session::new(crate::structured_math::Seed::Typing(
                expression.into(),
            ))
            .unwrap();
            // The same editor export and Try conversion used before assessment.
            let latex = edit.latex_source();
            let input = crate::structured_math::answer_input(&edit.complete().unwrap());
            let window = PracticeWindow::new().unwrap();
            let scene = Rc::new(RefCell::new(session(&window)));
            window.set_answer_text(input.clone().into());
            let weak = Rc::downgrade(&scene);
            let attempt_latex = latex.clone();
            window.on_submit_answer(move |text| {
                let scene = weak.upgrade().unwrap();
                let mut scene = scene.borrow_mut();
                let result = assess_input(
                    &mut scene,
                    AnswerAttempt {
                        input: text.to_string(),
                        math_latex: Some(attempt_latex.clone()),
                        keypad_expanded: expanded,
                    },
                )
                .unwrap();
                assert!(scene.finish_answer_feedback(result.grade().unwrap(), None));
            });
            let saved = Rc::new(RefCell::new(None));
            let received = saved.clone();
            let weak = Rc::downgrade(&scene);
            let destination = store.clone();
            window.on_practice_action(move |action, _| {
                assert_eq!(action, PracticeAction::RecordProblem);
                let scene = weak.upgrade().unwrap();
                let evidence = problem_context(&scene.borrow(), None);
                let observer = scene.borrow().window.as_weak();
                // A later UI update must not change evidence already captured.
                scene
                    .borrow()
                    .window
                    .set_answer_text("changed after capture".into());
                let destination = destination.clone();
                let received = received.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    received.replace(Some(problem_report::save(&destination, &evidence).unwrap()));
                    observer
                        .upgrade()
                        .unwrap()
                        .set_problem_record_status(ProblemRecordStatus::Saved);
                });
            });
            window.show().unwrap();
            adapter.set_size(MIN_CARD_SIZE);
            window.invoke_focus_answer();
            paint(&adapter);
            key(&window, &adapter, Key::Return);
            assert!(scene.borrow().answered());
            assert_eq!(window.get_feedback(), if correct { 1 } else { 2 });
            window.invoke_open_context_menu(
                MIN_CARD_SIZE.width as f32 - 16.0,
                MIN_CARD_SIZE.height as f32 - 16.0,
            );
            paint(&adapter);
            click(
                &window,
                &adapter,
                window.get_context_menu_left() + 24.0,
                window.get_context_menu_top() + 126.0,
            );
            paint(&adapter);
            let path = saved
                .borrow()
                .clone()
                .expect("The menu command saves a real local record");
            let report: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(report["context"]["card"]["id"], "card-1");
            assert_eq!(
                report["context"]["outcome"],
                if correct { "correct" } else { "incorrect" }
            );
            assert_eq!(report["context"]["current_input"], input);
            assert_eq!(report["context"]["last_attempt"]["input"], input);
            assert_eq!(report["context"]["last_attempt"]["math_latex"], latex);
            assert_eq!(
                report["context"]["last_attempt"]["keypad_expanded"],
                expanded
            );
            assert_eq!(
                window.get_problem_record_status(),
                ProblemRecordStatus::Saved
            );
            assert!(!store.directory().join("state.json").exists());
            assert!(!store.directory().join("learning_state.json").exists());
            key(&window, &adapter, Key::Escape);
            assert!(!window.get_context_menu_open());
            assert_eq!(window.get_feedback(), if correct { 1 } else { 2 });
            window.hide().unwrap();
        }
    }

    #[test]
    fn unfinished_math_is_recordable_without_a_grade_or_submission() {
        let adapter = software_window();
        let window = PracticeWindow::new().unwrap();
        let scene = session(&window);
        let edit = crate::structured_math::Session::new(crate::structured_math::Seed::Latex(
            r"\frac{1}{}".into(),
        ))
        .unwrap();
        let error = edit.complete().unwrap_err();
        let ui = window.global::<crate::MathInputState>();
        ui.set_open(true);
        ui.set_keypad_expanded(true);
        ui.set_error(error.clone().into());
        window.show().unwrap();
        adapter.set_size(MIN_CARD_SIZE);
        paint(&adapter);
        let evidence = problem_context(&scene, Some(&edit));
        assert_eq!(evidence.outcome, Outcome::Unanswered);
        assert_eq!(evidence.input_error, error);
        assert_eq!(evidence.current_math_latex, Some(edit.latex_source()));
        assert!(evidence.keypad_expanded);
        assert!(evidence.last_attempt.is_none());
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().join("data")).unwrap();
        let path = problem_report::save(&store, &evidence).unwrap();
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(report["context"], serde_json::to_value(evidence).unwrap());
        assert!(!scene.answered());
        assert!(!store.directory().join("learning_state.json").exists());
        window.hide().unwrap();
    }
}
