//! Try's host adapter for slint-math-input. The editor has no native window.
use crate::MathInputView;
use slint_math_input::gui::MathInputController;
pub use r#try::math_editor::answer_input;
use r#try::{knowledge::AppResult, tr};

mod clipboard;
mod keypad;
pub use keypad::{catalog, categories, common_keys};

pub struct Session {
    controller: MathInputController,
    initial_latex: String,
    validation_error: Option<String>,
}

pub enum FieldEdit {
    Unchanged,
    Replace(String),
}

pub enum Seed {
    Latex(String),
    Typing(String),
}

impl Session {
    pub fn new(seed: Seed) -> AppResult<Self> {
        Self::with_clipboard(seed, clipboard::SystemClipboard::default())
    }

    fn with_clipboard(
        seed: Seed,
        access: impl slint_math_input::gui::ClipboardAccess + 'static,
    ) -> AppResult<Self> {
        let mut controller = MathInputController::with_clipboard(clipboard::normalize(access));
        if let Seed::Latex(source) = &seed
            && !source.trim().is_empty()
        {
            // import_latex is itself undoable. Load its draft into a fresh
            // editor once so Undo cannot cross the opening snapshot.
            let mut initial = slint_math_input::Editor::new();
            controller.editor = initial
                .import_latex(source)
                .and_then(|_| initial.draft())
                .and_then(|draft| slint_math_input::Editor::from_draft(&draft))
                .map_err(|error| error.to_string())?;
        }
        controller.editor.font_size = 22.0;
        controller.editor.structured_typing = true;
        if let Seed::Typing(text) = seed
            && !text.is_empty()
        {
            if let Some(latex) = clipboard::expression_latex(&text) {
                controller.error = controller.editor.paste_latex(&latex).err();
            } else {
                // Reproduce the native prefix as typing so the command's
                // literal form and earlier characters remain undoable.
                for ch in text.chars() {
                    controller.insert(&ch.to_string());
                }
            }
            if let Some(error) = &controller.error {
                return Err(error.to_string());
            }
        }
        let initial_latex = controller.editor.latex_preview();
        Ok(Self {
            controller,
            initial_latex,
            validation_error: None,
        })
    }
    fn edit<T>(&mut self, apply: impl FnOnce(&mut MathInputController) -> T) -> T {
        // A repaint or a caret move is not an edit to the submitted draft.
        let rejected = self.validation_error.as_ref().map(|_| self.latex_source());
        let result = apply(&mut self.controller);
        if rejected.is_some_and(|source| source != self.latex_source()) {
            self.validation_error = None;
        }
        result
    }
    pub fn insert(&mut self, text: &str) {
        self.edit(|controller| insert_text(controller, text));
    }
    pub fn key(&mut self, text: &str, control: bool, shift: bool, alt: bool) -> bool {
        self.edit(|controller| controller.key(text, control, shift, alt))
    }
    pub fn pointer(&mut self, x: f32, y: f32, extend: bool) {
        self.controller.pointer(x, y, extend);
    }
    pub fn keypad(&mut self, token: &str, extend: bool) {
        self.edit(|controller| controller.keypad(token, extend));
    }
    pub fn complete(&self) -> AppResult<String> {
        complete(&self.controller)
    }
    pub fn source(&self) -> String {
        answer_input(&self.controller.editor.latex_preview())
    }
    pub fn latex_source(&self) -> String {
        self.controller.editor.latex_preview()
    }
    pub fn has_changes(&self) -> bool {
        self.latex_source() != self.initial_latex
    }
    pub fn finish_edit(&self) -> AppResult<FieldEdit> {
        if !self.has_changes() {
            return Ok(FieldEdit::Unchanged);
        }
        self.complete().map(FieldEdit::Replace)
    }
    pub fn set_validation_error(&mut self, error: String) {
        self.validation_error = Some(error);
    }
    pub fn error(&self) -> String {
        self.controller
            .error
            .as_ref()
            .map(ToString::to_string)
            .or_else(|| self.validation_error.clone())
            .unwrap_or_default()
    }
    pub fn view(&self, density: f32, dark: bool) -> AppResult<MathInputView> {
        let view = self
            .controller
            .view(density.clamp(0.5, 4.0))
            .map_err(|e| e.to_string())?;
        Ok(MathInputView {
            image: theme_image(&view.image, dark),
            content_width: view.width,
            content_height: view.height,
            caret_x: view.caret.x,
            caret_y: view.caret.y,
            caret_height: view.caret.height,
            font_size: view.font_size,
            accessible_text: view.spoken.into(),
            can_undo: self.controller.editor.can_undo(),
            can_redo: self.controller.editor.can_redo(),
            has_content: !view.latex.is_empty(),
        })
    }
}

fn insert_text(controller: &mut MathInputController, text: &str) {
    // A whole expression arrives from native editing or an IME commit. Parse
    // its written grouping before inserting: replaying sqrt(3)/2 as shortcut
    // keystrokes would create parentheses inside the root and divide there.
    // Single keystrokes and unfinished structures still use the editor's live
    // structural shortcuts. Paste records one undoable edit at the selection.
    if let Some(latex) = clipboard::expression_latex(text) {
        controller.error = controller.editor.paste_latex(&latex).err();
    } else {
        controller.insert(text);
    }
}

fn complete(controller: &MathInputController) -> AppResult<String> {
    let latex = controller
        .editor
        .latex()
        .map_err(|_| tr!("请先填写完整的公式。").to_owned())?;
    if latex.trim().is_empty() {
        return Err(tr!("请先填写完整的公式。").into());
    }
    let latex = r#try::math_latex::compatible_latex(&latex).into_owned();
    // Knowledge packs deliberately have tighter limits than the general editor.
    r#try::math_latex::validate(&latex)?;
    Ok(latex)
}

fn theme_image(image: &slint::Image, dark: bool) -> slint::Image {
    if !dark {
        return image.clone();
    }
    let Some(mut pixels) = image.to_rgba8() else {
        return image.clone();
    };
    for pixel in pixels.make_mut_slice() {
        // Preserve structural selection with enough contrast for light ink.
        if i16::from(pixel.b) - i16::from(pixel.r) >= 48 {
            pixel.r = 53;
            pixel.g = 87;
            pixel.b = 123;
        } else {
            pixel.r = 232;
            pixel.g = 232;
            pixel.b = 232;
        }
    }
    slint::Image::from_rgba8(pixels)
}

#[cfg(test)]
use crate::test_support;

#[cfg(test)]
mod tests {
    use super::*;
    use slint_math_input::gui::ClipboardAccess;
    use std::{cell::RefCell, rc::Rc};
    use r#try::math_editor;

    struct TestClipboard(Rc<RefCell<String>>);

    impl ClipboardAccess for TestClipboard {
        fn read_text(&mut self) -> Result<String, slint_math_input::Error> {
            Ok(self.0.borrow().clone())
        }
        fn write_text(&mut self, text: String) -> Result<(), slint_math_input::Error> {
            *self.0.borrow_mut() = text;
            Ok(())
        }
    }

    #[test]
    fn bridge_complete_formulas_survive_paste_save_and_submission() {
        for latex in [
            r"\binom{5}{2}",
            r"\prod_{i=1}^{n}i",
            r"\overline{x}",
            r"\underbrace{x+y}_{n}",
            r"\overbrace{x+y}^{n}",
            r"\underset{n}{x}",
            r"\overset{n}{x}",
            r"2^{3}!",
            r"\frac{6}{3}!",
            r"\begin{vmatrix}a&b\\c&d\end{vmatrix}",
            r"x\text{ unit}",
            r"\text{unit}",
        ] {
            let mut session =
                Session::with_clipboard(Seed::Typing(String::new()), TestClipboard(Rc::default()))
                    .unwrap();
            session.insert(latex);
            let completed = session.complete().unwrap();
            let source = session.source();
            assert!(!source.trim().is_empty(), "{latex}");
            assert!(
                r#try::math_answer::incomplete_error(&source, true).is_none(),
                "{source}"
            );
            assert!(
                r#try::math_answer::matches_formula(&source, latex, &[]),
                "{source}: {latex}"
            );
            let mut original = slint_math_input::Editor::new();
            original.import_latex(latex).unwrap();
            assert_eq!(completed, original.latex().unwrap(), "paste: {latex}");
            let mut field = math_editor::Field::new("", "");
            field.replace_formula(&completed).unwrap();
            let (text, saved) = field.content().unwrap();
            assert!(!text.trim().is_empty(), "saved: {latex}");
            if saved.is_empty() {
                assert_eq!(text, "unit", "literal text remains plain authoring content");
            } else {
                let reopened = Session::new(Seed::Latex(saved)).unwrap();
                assert_eq!(reopened.complete().unwrap(), completed, "reopen: {latex}");
            }
            session.keypad("key:clear", false);
            assert!(session.source().is_empty(), "clear: {latex}");
            session.key("z", true, false, false);
            assert_eq!(
                session.complete().unwrap(),
                completed,
                "undo clear: {latex}"
            );
        }
    }

    #[test]
    fn direct_typing_enters_log_base_before_it_is_filled() {
        use slint::platform::Key;
        let mut session = Session::new(Seed::Typing(String::new())).unwrap();
        for ch in "log_".chars() {
            session.insert(&ch.to_string());
        }
        assert!(session.complete().is_err(), "the base is still empty");
        let base = session.controller.editor.cursor().row;
        for ch in "n+1".chars() {
            session.insert(&ch.to_string());
        }
        assert_eq!(session.controller.editor.cursor().row, base);
        session.key(&char::from(Key::Tab).to_string(), false, false, false);
        for ch in "(x)".chars() {
            session.insert(&ch.to_string());
        }
        assert_eq!(session.complete().unwrap(), r"\log_{n+1}\left(x\right)");
    }

    #[test]
    fn typed_commands_create_fields_and_preserve_written_function_calls() {
        use slint::platform::Key;
        let mut session = Session::new(Seed::Typing("log".into())).unwrap();
        assert!(session.complete().is_err());
        session.insert("2");
        session.key(&char::from(Key::Tab).to_string(), false, false, false);
        session.insert("x");
        assert_eq!(session.complete().unwrap(), r"\log_{2}\left(x\right)");
        for input in ["sqrt(3)/2", "log_2(x)", "log(x)", "sqrt(sqrt(3))/2"] {
            let mut session = Session::new(Seed::Typing(String::new())).unwrap();
            for ch in input.chars() {
                session.insert(&ch.to_string());
            }
            let latex = session.complete().unwrap();
            assert!(
                r#try::math_answer::matches_formula(input, &latex, &[]),
                "{input}: {latex}"
            );
        }
        let mut session = Session::new(Seed::Typing("log".into())).unwrap();
        session.key("z", true, false, false);
        assert_eq!(session.source(), "log");
        session.key("z", true, false, false);
        assert_eq!(session.source(), "lo");
    }

    #[test]
    fn previous_field_distinguishes_a_log_argument_from_adjacent_brackets() {
        use slint::platform::Key;
        let left = char::from(Key::LeftArrow).to_string();
        let tab = char::from(Key::Tab).to_string();
        for (original, edited) in [
            (r"\log^{2}\left(x\right)", r"\log^{2n}\left(x\right)"),
            (r"\log_{2}\left[x\right]", r"\log_{2}n\left[x\right]"),
        ] {
            let mut session = Session::new(Seed::Latex(original.into())).unwrap();
            assert!(session.key(&left, false, false, false));
            assert!(session.key(&tab, false, true, false));
            session.insert("n");
            assert_eq!(session.complete().unwrap(), edited);
            let answer = session.source();
            assert!(r#try::math_answer::matches_formula(&answer, edited, &[]));
            assert!(!r#try::math_answer::matches_formula(&answer, original, &[]));
        }
    }

    fn refresh(window: &crate::PracticeWindow, session: &Session) {
        use slint::ComponentHandle;

        window.global::<crate::MathInputState>().set_formula(
            session
                .view(window.get_pixel_scale(), window.get_dark_theme())
                .unwrap(),
        );
    }

    fn practice_input(seed: Seed) -> (crate::PracticeWindow, Rc<RefCell<Session>>) {
        use crate::{MathInputState, PracticeWindow};
        use slint::ComponentHandle;

        let window = PracticeWindow::new().unwrap();
        let session = Rc::new(RefCell::new(
            Session::with_clipboard(seed, TestClipboard(Rc::default())).unwrap(),
        ));
        let ui = window.global::<MathInputState>();
        {
            let state = session.clone();
            let weak = window.as_weak();
            ui.on_seek(move |x, y, extend| {
                let mut state = state.borrow_mut();
                state.pointer(x, y, extend);
                refresh(&weak.unwrap(), &state);
            });
        }
        {
            let state = session.clone();
            let weak = window.as_weak();
            ui.on_committed(move |text| {
                let mut state = state.borrow_mut();
                state.insert(&text);
                refresh(&weak.unwrap(), &state);
            });
        }
        {
            let state = session.clone();
            let weak = window.as_weak();
            ui.on_key(move |text, control, shift, alt| {
                let mut state = state.borrow_mut();
                let handled = state.key(&text, control, shift, alt);
                refresh(&weak.unwrap(), &state);
                handled
            });
        }
        {
            let state = session.clone();
            let weak = window.as_weak();
            ui.on_keypad(move |token, extend| {
                state.borrow_mut().keypad(&token, extend);
                refresh(&weak.unwrap(), &state.borrow());
            });
        }
        ui.set_practice(true);
        ui.set_common_keys(common_keys());
        ui.set_open(true);
        window.set_prompt("Formula".into());
        window.show().unwrap();
        refresh(&window, &session.borrow());
        window.invoke_focus_answer();
        (window, session)
    }

    #[test]
    fn dragging_one_digit_keeps_the_scrolled_formula_under_the_pointer() {
        use slint::platform::{Key, PointerEventButton, WindowEvent};
        use slint::{ComponentHandle, LogicalPosition, PhysicalSize};
        use test_support::{key, paint, software_window};

        let adapter = software_window();
        let (window, session) = practice_input(Seed::Latex("1".repeat(60)));
        for density in [1.0, 1.5, 2.0] {
            window
                .window()
                .dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: density,
                });
            adapter.set_size(PhysicalSize::new(
                (320.0 * density) as u32,
                (560.0 * density) as u32,
            ));
            key(&window, &adapter, Key::End);
            let left = window.get_input_canvas_left();
            let point = |offset| {
                let state = session.borrow();
                let editor = &state.controller.editor;
                let mut cursor = editor.cursor();
                cursor.offset = offset;
                let rect = editor.layout().caret(cursor).unwrap().rect;
                LogicalPosition::new(
                    left + rect.x,
                    window.get_input_canvas_top() + rect.y + rect.height * 0.5,
                )
            };
            // Compute both positions before the press, just like a physical drag.
            let (start, end) = (point(52), point(53));
            let button = PointerEventButton::Left;
            window.window().dispatch_event(WindowEvent::PointerPressed {
                position: start,
                button,
            });
            paint(&adapter);
            assert_eq!(session.borrow().controller.editor.cursor().offset, 52);
            assert_eq!(window.get_input_canvas_left(), left);
            window
                .window()
                .dispatch_event(WindowEvent::PointerMoved { position: end });
            paint(&adapter);
            window
                .window()
                .dispatch_event(WindowEvent::PointerReleased {
                    position: end,
                    button,
                });
            paint(&adapter);
            assert_eq!(session.borrow().controller.editor.cursor().offset, 53);
            assert_eq!(session.borrow().controller.editor.copy_latex(), "1");
            key(&window, &adapter, Key::Home);
            assert!(window.get_input_canvas_left() > left);
        }
        window.hide().unwrap();
    }

    #[test]
    fn shortcut_modifiers_and_held_keys_preserve_the_cut_fragment() {
        use slint::platform::{Key, WindowEvent};
        use slint::{ComponentHandle, PhysicalSize, SharedString};
        use test_support::{key, paint, software_window};

        let adapter = software_window();
        let (window, session) = practice_input(Seed::Latex("123".into()));
        adapter.set_size(PhysicalSize::new(320, 560));
        key(&window, &adapter, Key::End);
        let dispatch = |event| window.window().dispatch_event(event);
        let shortcut = |modifiers: &[Key], text: SharedString, repeat: bool| {
            for &key in modifiers {
                dispatch(WindowEvent::KeyPressed { text: key.into() });
            }
            dispatch(WindowEvent::KeyPressed { text: text.clone() });
            if repeat {
                dispatch(WindowEvent::KeyPressRepeated { text: text.clone() });
            }
            dispatch(WindowEvent::KeyReleased { text });
            for &key in modifiers.iter().rev() {
                dispatch(WindowEvent::KeyReleased { text: key.into() });
            }
            paint(&adapter);
        };
        shortcut(&[Key::Shift], Key::LeftArrow.into(), true);
        assert_eq!(session.borrow().controller.editor.copy_latex(), "23");
        shortcut(&[Key::Meta], "x".into(), false);
        shortcut(&[Key::Control, Key::Alt], "v".into(), false);
        assert_eq!(session.borrow().controller.editor.copy_latex(), "23");
        shortcut(&[Key::Control], "x".into(), true);
        assert_eq!(session.borrow().latex_source(), "1");
        shortcut(&[Key::Control], "v".into(), false);
        assert_eq!(session.borrow().latex_source(), "123");
        window.hide().unwrap();
    }

    #[test]
    fn holding_return_cannot_resubmit_or_close_a_wrong_answer() {
        use slint::platform::{Key, WindowEvent};
        use slint::{ComponentHandle, PhysicalSize};
        use std::cell::Cell;
        use test_support::{key, paint, software_window};

        let adapter = software_window();
        let (window, _) = practice_input(Seed::Latex("1".into()));
        adapter.set_size(PhysicalSize::new(320, 560));
        paint(&adapter);
        let submissions = Rc::new(Cell::new(0));
        let dismissed = Rc::new(Cell::new(false));
        let count = submissions.clone();
        window.on_submit_answer(move |_| count.set(count.get() + 1));
        let closed = dismissed.clone();
        window.on_dismiss(move || closed.set(true));
        let dispatch = |event| {
            window.window().dispatch_event(event);
            paint(&adapter);
        };
        dispatch(WindowEvent::KeyPressed {
            text: Key::Return.into(),
        });
        dispatch(WindowEvent::KeyPressRepeated {
            text: Key::Return.into(),
        });
        assert_eq!(submissions.get(), 1);
        window.global::<crate::MathInputState>().set_open(false);
        window.set_feedback(2);
        window.invoke_focus_answer();
        dispatch(WindowEvent::KeyPressRepeated {
            text: Key::Return.into(),
        });
        dispatch(WindowEvent::KeyReleased {
            text: Key::Return.into(),
        });
        assert!(!dismissed.get());
        key(&window, &adapter, Key::Return);
        assert!(dismissed.get());
        window.hide().unwrap();
    }

    #[test]
    fn practice_pointer_preserves_formula_boundaries() {
        use crate::MathInputState;
        use slint::platform::{Key, WindowEvent};
        use slint::{ComponentHandle, PhysicalSize};
        use test_support::{click, key, paint, software_window};

        let adapter = software_window();
        let (window, session) = practice_input(Seed::Typing(String::new()));
        let ui = window.global::<MathInputState>();
        let type_text = |text: &str| {
            for ch in text.chars() {
                let text: slint::SharedString = ch.to_string().into();
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text });
                paint(&adapter);
            }
        };

        for (density, dark, expanded) in [(1.0, false, false), (2.0, true, true)] {
            window
                .window()
                .dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: density,
                });
            adapter.set_size(PhysicalSize::new(
                (320.0 * density) as u32,
                (560.0 * density) as u32,
            ));
            window.set_dark_theme(dark);
            ui.set_keypad_expanded(expanded);
            for (source, at_end, dx, expected) in [
                (
                    r"\log_{b}\left(x\right)",
                    false,
                    0.6,
                    r"y\log_{b}\left(x\right)",
                ),
                ("x^{2}", false, 0.6, "yx^{2}"),
                (r"\mathbf{x}_{n}", false, 0.6, r"y\mathbf{x}_{n}"),
                (r"\sqrt[n]{x}", false, -0.6, r"y\sqrt[n]{x}"),
                (r"\sqrt[n]{x}", true, 0.6, r"\sqrt[n]{x}y"),
            ] {
                *session.borrow_mut() = Session::with_clipboard(
                    Seed::Latex(source.into()),
                    TestClipboard(Rc::default()),
                )
                .unwrap();
                refresh(&window, &session.borrow());
                window.invoke_focus_answer();
                key(&window, &adapter, Key::End);
                let caret = {
                    let state = session.borrow();
                    let editor = &state.controller.editor;
                    let mut target = editor.cursor();
                    if !at_end {
                        target.offset = 0;
                    }
                    editor.layout().caret(target).unwrap().rect
                };
                paint(&adapter);
                click(
                    &window,
                    &adapter,
                    window.get_input_canvas_left() + caret.x + dx,
                    window.get_input_canvas_top() + caret.y + caret.height * 0.25,
                );
                type_text("y");
                paint(&adapter);
                assert_eq!(
                    session.borrow().complete().unwrap(),
                    expected,
                    "{source}, density={density}, expanded={expanded}"
                );
                assert!(session.borrow().error().is_empty());
            }
            let start_log = || {
                *session.borrow_mut() = Session::new(Seed::Typing(String::new())).unwrap();
                refresh(&window, &session.borrow());
                window.invoke_focus_answer();
                paint(&adapter);
                if expanded {
                    click(
                        &window,
                        &adapter,
                        ui.get_keypad_left() + ui.get_keypad_width() * 3.5 / 4.0,
                        ui.get_keypad_top() + 18.0,
                    );
                } else {
                    type_text("log");
                }
            };
            start_log();
            key(&window, &adapter, Key::Backspace);
            assert_eq!(session.borrow().latex_source(), r"\log");
            key(&window, &adapter, Key::Backspace);
            assert!(!ui.get_formula().has_content);

            ui.invoke_keypad("key:undo".into(), false);
            ui.invoke_keypad("key:undo".into(), false);
            type_text("2");
            key(&window, &adapter, Key::Tab);
            type_text("x");
            assert!(ui.invoke_key(Key::Home.into(), true, false, false));
            assert!(ui.invoke_key(Key::RightArrow.into(), false, true, false));
            key(&window, &adapter, Key::Delete);
            assert_eq!(session.borrow().complete().unwrap(), r"\left(x\right)");

            for (base, expected) in [
                ("b", r"\log_{b}\left(x\right)"),
                ("b^2", r"\log_{b}^{2}\left(x\right)"),
            ] {
                for navigation in [Key::RightArrow, Key::Tab] {
                    start_log();
                    type_text(base);
                    let base_cursor = session.borrow().controller.editor.cursor();
                    key(&window, &adapter, navigation);
                    type_text("x");
                    assert_eq!(session.borrow().complete().unwrap(), expected);

                    let caret = {
                        let state = session.borrow();
                        let editor = &state.controller.editor;
                        editor.layout().caret(editor.cursor()).unwrap().rect
                    };
                    session
                        .borrow_mut()
                        .controller
                        .editor
                        .set_position(base_cursor, false)
                        .unwrap();
                    refresh(&window, &session.borrow());
                    paint(&adapter);
                    click(
                        &window,
                        &adapter,
                        window.get_input_canvas_left() + caret.x,
                        window.get_input_canvas_top() + caret.y + caret.height * 0.5,
                    );
                    type_text("y");
                    assert_eq!(
                        session.borrow().complete().unwrap(),
                        expected.replace("(x", "(xy"),
                        "{base}, navigation={navigation:?}, density={density}, expanded={expanded}"
                    );
                    assert!(session.borrow().error().is_empty());
                }
            }
        }
        // Physical Shift selection and Shift-click remain available without
        // onscreen modifier or navigation buttons.
        *session.borrow_mut() =
            Session::with_clipboard(Seed::Latex("x+y".into()), TestClipboard(Rc::default()))
                .unwrap();
        refresh(&window, &session.borrow());
        ui.set_keypad_expanded(true);
        window.invoke_focus_answer();
        key(&window, &adapter, Key::End);
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        key(&window, &adapter, Key::LeftArrow);
        window.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        assert!(session.borrow().controller.editor.has_selection());
        type_text("z");
        assert_eq!(session.borrow().complete().unwrap(), "x+z");
        key(&window, &adapter, Key::End);
        let caret = {
            let state = session.borrow();
            let editor = &state.controller.editor;
            let mut before_last = editor.cursor();
            before_last.offset -= 1;
            editor.layout().caret(before_last).unwrap().rect
        };
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        click(
            &window,
            &adapter,
            window.get_input_canvas_left() + caret.x + 0.6,
            window.get_input_canvas_top() + caret.y + caret.height * 0.5,
        );
        window.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        assert!(
            session.borrow().controller.editor.has_selection(),
            "Shift-click in the formula extends selection"
        );
        ui.set_keypad_expanded(false);
        paint(&adapter);
        assert!(
            session.borrow().controller.editor.has_selection(),
            "collapsing keeps the selected formula range"
        );
        window.hide().unwrap();
    }

    #[test]
    fn practice_formula_typing_uses_the_same_collapsed_or_expanded_editor() {
        use crate::{MathInputState, PracticeWindow};
        use slint::{
            ComponentHandle, PhysicalSize,
            platform::{Key, WindowEvent},
        };
        use test_support::{click, key, paint, software_window};
        let adapter = software_window();
        let window = PracticeWindow::new().unwrap();
        let active: Rc<RefCell<Option<Session>>> = Rc::default();
        let submissions = Rc::new(std::cell::Cell::new(0));
        {
            let submissions = submissions.clone();
            window.on_submit_answer(move |_| submissions.set(submissions.get() + 1));
        }
        let ui = window.global::<MathInputState>();
        let refresh = |window: &PracticeWindow, session: &Session| {
            window
                .global::<MathInputState>()
                .set_formula(session.view(1.0, true).unwrap());
        };
        let matches_answer = |session: &Session, expected: &str| {
            let card = r#try::knowledge::Card {
                prompt_image: None,
                id: None,
                prompt: "Formula".into(),
                answer: expected.into(),
                prompt_latex: None,
                answer_latex: Some(expected.into()),
                aliases: vec![],
                distractors: vec![],
                true_false: None,
            };
            session
                .complete()
                .is_ok_and(|latex| card.accepts_edited_formula(&latex))
        };
        let reset = |expanded| {
            let session =
                Session::with_clipboard(Seed::Typing(String::new()), TestClipboard(Rc::default()))
                    .unwrap();
            refresh(&window, &session);
            *active.borrow_mut() = Some(session);
            ui.set_open(true);
            ui.set_keypad_expanded(expanded);
            window.invoke_focus_answer();
            paint(&adapter);
        };
        {
            let weak = window.as_weak();
            let active = active.clone();
            ui.on_committed(move |text| {
                let mut active = active.borrow_mut();
                let session = active.as_mut().unwrap();
                session.insert(&text);
                refresh(&weak.unwrap(), session);
            });
        }
        {
            let weak = window.as_weak();
            let active = active.clone();
            ui.on_key(move |text, control, shift, alt| {
                let mut active = active.borrow_mut();
                let session = active.as_mut().unwrap();
                let handled = session.key(&text, control, shift, alt);
                refresh(&weak.unwrap(), session);
                handled
            });
        }
        ui.set_practice(true);
        ui.set_common_keys(common_keys());
        window.show().unwrap();
        adapter.set_size(PhysicalSize::new(320, 560));
        let type_text = |text: &str| {
            for ch in text.chars() {
                let text: slint::SharedString = ch.to_string().into();
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text });
                paint(&adapter);
            }
        };
        for expanded in [false, true] {
            reset(expanded);
            type_text("123");
            key(&window, &adapter, Key::LeftArrow);
            key(&window, &adapter, Key::LeftArrow);
            click(
                &window,
                &adapter,
                window.get_formula_button_center_x(),
                window.get_formula_button_center_y(),
            );
            assert_eq!(ui.get_keypad_expanded(), !expanded);
            type_text("0");
            assert_eq!(
                active.borrow().as_ref().unwrap().complete().unwrap(),
                "1023"
            );
            for (typed, expected) in [
                ("sqrt(3)/2", r"\frac{\sqrt{3}}{2}"),
                ("P^n+m", "P^{n+m}"),
                ("log_2(x)", r"\log_{2}\left(x\right)"),
                ("u'f'(u)", r"u^{'}f^{'}\left(u\right)"),
                ("yln(x)", r"y\ln \left(x\right)"),
                ("y*ln(x)", r"y\cdot \ln \left(x\right)"),
                ("xyln(x)", r"xy\ln \left(x\right)"),
                ("ysqrt(x)", r"y\sqrt{x}"),
                ("2ln(x)", r"2\ln \left(x\right)"),
                ("abcln(x)", r"abc\ln \left(x\right)"),
            ] {
                reset(expanded);
                type_text(typed);
                {
                    let active = active.borrow();
                    let session = active.as_ref().unwrap();
                    assert!(
                        matches_answer(session, expected),
                        "{typed}: {} != {expected}, expanded={expanded}",
                        session.latex_source()
                    );
                }
                let before = submissions.get();
                key(&window, &adapter, Key::Return);
                assert_eq!(submissions.get(), before + 1, "Enter: {typed}");
            }
            // A native paste or IME commit arrives in one event, rather than
            // passing through the individual l -> ln -> lnx prefixes.
            for (text, expected) in [
                ("lnx", r"\ln(x)"),
                ("sinx", r"\sin(x)"),
                ("ysqrt(x)", r"y\sqrt{x}"),
            ] {
                reset(expanded);
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
                paint(&adapter);
                assert!(
                    matches_answer(active.borrow().as_ref().unwrap(), expected),
                    "native commit: {text}"
                );
                let before = submissions.get();
                key(&window, &adapter, Key::Return);
                assert_eq!(
                    submissions.get(),
                    before + 1,
                    "Enter after native commit: {text}"
                );
            }
            reset(expanded);
            type_text("u'a^u");
            key(&window, &adapter, Key::RightArrow);
            type_text("lnu");
            assert!(matches_answer(
                active.borrow().as_ref().unwrap(),
                r"u'a^{u}\ln u"
            ));
            assert!(!matches_answer(
                active.borrow().as_ref().unwrap(),
                r"u'a^{u\ln u}"
            ));
            let before = submissions.get();
            key(&window, &adapter, Key::Return);
            assert_eq!(
                submissions.get(),
                before + 1,
                "Enter after leaving exponent"
            );
            for latex in [
                r"\binom{5}{2}",
                r"\prod_{i=1}^{n}i",
                r"\overline{x}",
                r"\underbrace{x+y}_{n}",
                r"2^{3}!",
                r"\begin{vmatrix}a&b\\c&d\end{vmatrix}",
            ] {
                let session = Session::with_clipboard(
                    Seed::Latex(latex.into()),
                    TestClipboard(Rc::default()),
                )
                .unwrap();
                assert!(matches_answer(&session, latex), "grade: {latex}");
                refresh(&window, &session);
                *active.borrow_mut() = Some(session);
                ui.set_open(true);
                ui.set_keypad_expanded(expanded);
                ui.set_focus_request(ui.get_focus_request() + 1);
                paint(&adapter);
                let before = submissions.get();
                key(&window, &adapter, Key::Return);
                assert_eq!(
                    submissions.get(),
                    before + 1,
                    "Enter: {latex}, expanded={expanded}"
                );
            }
            reset(expanded);
            type_text("log2");
            let cursor = active.borrow().as_ref().unwrap().controller.editor.cursor();
            ui.set_keypad_expanded(!expanded);
            paint(&adapter);
            assert_eq!(
                active.borrow().as_ref().unwrap().controller.editor.cursor(),
                cursor
            );
            key(&window, &adapter, Key::Tab);
            type_text("x");
            assert_eq!(
                active.borrow().as_ref().unwrap().complete().unwrap(),
                r"\log_{2}\left(x\right)"
            );
            let previous_field = || {
                window.window().dispatch_event(WindowEvent::KeyPressed {
                    text: Key::Shift.into(),
                });
                key(&window, &adapter, Key::Tab);
                window.window().dispatch_event(WindowEvent::KeyReleased {
                    text: Key::Shift.into(),
                });
            };
            previous_field();
            type_text("^n");
            key(&window, &adapter, Key::Tab);
            type_text("2");
            previous_field();
            type_text("+1");
            let expected = r"\log_{2}^{n+1}\left(2x\right)";
            assert_eq!(
                active.borrow().as_ref().unwrap().complete().unwrap(),
                expected
            );
            assert!(matches_answer(active.borrow().as_ref().unwrap(), expected));
            let before = submissions.get();
            key(&window, &adapter, Key::Return);
            assert_eq!(
                submissions.get(),
                before + 1,
                "Enter after editing log fields"
            );
        }
        window.hide().unwrap();
    }

    #[test]
    fn host_keyboard_and_keypad_operators_stay_in_the_exponent() {
        for keypad in [false, true] {
            let mut session = Session::new(Seed::Typing(String::new())).unwrap();
            for text in ["P", if keypad { "key:power" } else { "^" }, "n"] {
                if keypad {
                    session.keypad(text, false);
                } else {
                    session.insert(text);
                }
            }
            let inside = session.controller.editor.cursor().row;
            if keypad {
                session.keypad("+", false);
                session.keypad("m", false);
            } else {
                session.insert("+");
                session.insert("m");
            }
            assert_eq!(session.controller.editor.cursor().row, inside);
            assert_eq!(session.complete().unwrap(), "P^{n+m}");
            session.keypad("key:next", false);
            session.insert("+");
            session.insert("q");
            assert_eq!(session.complete().unwrap(), "P^{n+m}+q");
        }
    }

    #[test]
    fn leaving_a_script_keeps_following_words_outside_during_submission() {
        fn exponent_of_a(node: &r#try::math_editor::Node) -> Option<String> {
            use r#try::math_editor::Kind;
            if node.kind == Kind::Power && node.children[0].value == "a" {
                Some(node.children[1].plain())
            } else {
                node.children.iter().find_map(exponent_of_a)
            }
        }
        for prefix in ["a^u", "u'a^u"] {
            for pointer in [false, true] {
                for suffix in ["b", "lnu"] {
                    let mut session = Session::new(Seed::Typing(String::new())).unwrap();
                    for ch in prefix.chars() {
                        session.insert(&ch.to_string());
                    }
                    let inside = session.view(1.0, false).unwrap();
                    if pointer {
                        session.pointer(inside.content_width + 20.0, inside.content_height, false);
                    } else {
                        session.key(
                            &char::from(slint::platform::Key::RightArrow).to_string(),
                            false,
                            false,
                            false,
                        );
                    }
                    assert!(session.view(1.0, false).unwrap().caret_y > inside.caret_y);
                    for ch in suffix.chars() {
                        session.insert(&ch.to_string());
                    }
                    let latex = session.complete().unwrap();
                    let original = math_editor::from_latex(&latex).unwrap();
                    let answer = session.source();
                    let restored = math_editor::expression(&answer).unwrap();
                    assert_eq!(exponent_of_a(&original).as_deref(), Some("u"));
                    assert_eq!(
                        exponent_of_a(&restored).as_deref(),
                        Some("u"),
                        "{prefix}, pointer={pointer}, {suffix}: {latex} -> {answer}"
                    );
                }
            }
        }
        let mut inside = Session::new(Seed::Typing(String::new())).unwrap();
        for ch in "a^ub".chars() {
            inside.insert(&ch.to_string());
        }
        let answer = math_editor::expression(&inside.source()).unwrap();
        assert_eq!(exponent_of_a(&answer).as_deref(), Some("ub"));
    }

    #[test]
    fn view_reports_edit_history_and_clearing_preserves_undo() {
        let mut session = Session::new(Seed::Typing(String::new())).unwrap();
        let view = session.view(1.0, false).unwrap();
        assert!(!view.can_undo && !view.can_redo && !view.has_content);
        session.keypad("x", false);
        assert!(session.view(1.0, false).unwrap().can_undo);
        session.keypad("key:clear", false);
        assert!(!session.view(1.0, false).unwrap().has_content);
        session.keypad("key:undo", false);
        assert_eq!(session.complete().unwrap(), "x");
        assert!(session.view(1.0, false).unwrap().can_redo);
    }

    #[test]
    fn host_clipboard_paste_resets_vertical_navigation_column() {
        let clipboard = Rc::new(RefCell::new(r"\frac{1}{a}".to_owned()));
        let mut session =
            Session::with_clipboard(Seed::Typing("1/2".into()), TestClipboard(clipboard)).unwrap();
        let up = char::from(slint::platform::Key::UpArrow).to_string();
        assert!(session.key(&up, false, false, false));
        assert!(session.key("v", true, false, false));
        assert!(session.error().is_empty());
        assert!(session.key(&up, false, false, false));
        assert_eq!(session.controller.editor.cursor().offset, 1);
    }

    #[test]
    fn host_home_and_end_reset_vertical_navigation_column() {
        use slint::platform::Key;
        for end in [false, true] {
            let mut session = Session::new(Seed::Typing("12/34".into())).unwrap();
            if end {
                assert!(session.key(&char::from(Key::Home).to_string(), false, false, false));
            }
            for key in [
                Key::UpArrow,
                if end { Key::End } else { Key::Home },
                Key::DownArrow,
            ] {
                assert!(session.key(&char::from(key).to_string(), false, false, false));
            }
            assert_eq!(
                session.controller.editor.cursor().offset,
                if end { 2 } else { 0 }
            );
        }
    }

    #[test]
    fn copied_latex_preserves_literal_letters_and_inline_slashes() {
        for latex in ["pi", "a/b"] {
            let clipboard = Rc::new(RefCell::new(String::new()));
            let mut source = Session::with_clipboard(
                Seed::Latex(latex.into()),
                TestClipboard(clipboard.clone()),
            )
            .unwrap();
            assert!(source.key("c", true, false, false));
            let mut target = Session::with_clipboard(
                Seed::Typing(String::new()),
                TestClipboard(clipboard.clone()),
            )
            .unwrap();
            assert!(target.key("v", true, false, false));
            assert_eq!(target.complete().unwrap(), latex);
            assert!(target.key("z", true, false, false));
            target.insert(&clipboard.borrow());
            assert_eq!(target.complete().unwrap(), latex);
        }
    }

    #[test]
    fn clipboard_and_committed_expressions_share_grouping_and_undo() {
        let content = Rc::new(RefCell::new("sqrt(3)/2".to_owned()));
        let mut session =
            Session::with_clipboard(Seed::Typing("x+1".into()), TestClipboard(content.clone()))
                .unwrap();
        session.key("a", true, false, false);
        assert!(session.key("v", true, false, false));
        assert_eq!(session.complete().unwrap(), r"\frac{\sqrt{3}}{2}");
        session.key("z", true, false, false);
        assert_eq!(session.source(), "x+1");
        session.key("y", true, false, false);
        assert_eq!(session.source(), "sqrt(3)/2");
        session.key("a", true, false, false);
        session.key("x", true, false, false);
        assert_eq!(content.borrow().as_str(), r"\frac{\sqrt{3}}{2}");
        assert!(session.complete().is_err());
        session.key("v", true, false, false);
        assert_eq!(session.source(), "sqrt(3)/2");
        *content.borrow_mut() = r"\frac{".into();
        session.key("a", true, false, false);
        session.key("v", true, false, false);
        assert!(!session.error().is_empty());
        assert_eq!(
            session.source(),
            "sqrt(3)/2",
            "a failed paste preserves the formula"
        );
    }

    #[test]
    fn whole_expressions_keep_grouping_when_seeded_and_replaced() {
        let mut session = Session::new(Seed::Typing("sqrt(3)/2".into())).unwrap();
        assert_eq!(session.complete().unwrap(), r"\frac{\sqrt{3}}{2}");
        assert_eq!(session.source(), "sqrt(3)/2");
        session.key("a", true, false, false);
        session.insert("sqrt(5)/4");
        assert_eq!(session.complete().unwrap(), r"\frac{\sqrt{5}}{4}");
        session.key("z", true, false, false);
        assert_eq!(session.complete().unwrap(), r"\frac{\sqrt{3}}{2}");
    }

    #[test]
    fn host_rejects_incomplete_or_oversized_formulas_and_keeps_draft() {
        let mut controller = MathInputController::new();
        controller.insert("1/");
        let draft = controller.editor.draft().unwrap();
        assert!(complete(&controller).is_err());
        assert_eq!(controller.editor.draft().unwrap(), draft);
        controller.insert("2");
        assert_eq!(complete(&controller).unwrap(), r"\frac{1}{2}");
        controller.keypad("key:clear", false);
        controller.insert(&"x".repeat(1001));
        assert!(complete(&controller).is_err());
    }
}
