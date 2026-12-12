use super::*;
use crate::test_support::paint;

fn new_formula_answer(window: &MainWindow) {
    window.invoke_add_card();
    window.set_math_input("Q".into());
    window.invoke_edit_math_input(window.get_math_input());
    window.invoke_activate_content(1);
    window.invoke_set_content_formula(true);
}

#[test]
fn applying_the_missing_formula_clears_the_field_error_before_saving() {
    let (_dir, app, window, _) = open_profile(Library::default());
    new_formula_answer(&window);
    window.invoke_save_editor();
    assert!(window.get_editor_visible());
    assert!(!window.get_editor_error().is_empty());
    window.invoke_open_structured_math();
    let math = window.global::<crate::MathInputState>();
    assert!(math.get_open());
    math.invoke_committed("x".into());
    math.invoke_apply();
    assert!(!math.get_open(), "{}", math.get_error());
    assert!(
        window.get_editor_error().is_empty(),
        "{}",
        window.get_editor_error()
    );
    window.invoke_save_editor();
    assert!(!window.get_editor_visible());
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.answer, "x");
    assert_eq!(card.answer_latex.as_deref(), Some("x"));
}

#[test]
fn aliases_written_during_formula_entry_belong_to_the_accepted_answer() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    new_formula_answer(&window);
    window.invoke_open_structured_math();
    let math = window.global::<crate::MathInputState>();
    math.invoke_committed("x".into());
    paint(&adapter);
    window.invoke_toggle_editor_aliases();
    paint(&adapter);
    card_edit::type_into_focus(&window, &adapter, "X");
    assert_eq!(window.get_editor_aliases(), "X");
    math.invoke_apply();
    assert!(!math.get_open());
    assert_eq!(window.get_editor_aliases(), "X");
    window.invoke_set_editor_answer_mode(1);
    window.invoke_set_editor_answer_mode(0);
    window.invoke_save_editor();
    assert!(
        !window.get_editor_visible(),
        "{}",
        window.get_editor_error()
    );
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.answer, "x");
    assert_eq!(card.aliases, ["X"]);
}

#[test]
fn cancelling_preserves_the_original_aliases_but_replacing_the_formula_does_not() {
    let mut library = Library::default();
    library.packs[0].cards[0] = serde_json::from_value(serde_json::json!({
        "id":"formula", "prompt":"Q", "answer":"x", "answer_latex":"x", "aliases":["old"]
    }))
    .unwrap();
    let (_dir, app, window, _) = open_profile(library);
    window.invoke_edit_card(0);
    window.invoke_activate_content(1);
    let math = window.global::<crate::MathInputState>();
    let replace = || {
        window.invoke_open_structured_math();
        math.invoke_key("a".into(), true, false, false);
        math.invoke_committed("y".into());
    };
    replace();
    math.invoke_dismiss();
    assert_eq!(window.get_math_input(), "x");
    assert_eq!(window.get_editor_aliases(), "old");
    replace();
    window.invoke_go_background();
    assert!(window.get_leave_pending());
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_none());
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[0];
    assert_eq!(card.answer_latex.as_deref(), Some("y"));
    assert!(card.aliases.is_empty());
}

#[test]
fn an_unfinished_formula_survives_save_and_leave_and_can_be_completed() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    let original = app.store.load().unwrap();
    new_formula_answer(&window);
    window.invoke_open_structured_math();
    let math = window.global::<crate::MathInputState>();
    math.invoke_committed("1".into());
    math.invoke_committed("/".into());
    paint(&adapter);
    assert!(!math.get_complete());
    window.invoke_go_background();
    paint(&adapter);
    assert!(window.get_leave_pending());
    window.invoke_save_and_leave();
    paint(&adapter);
    assert!(math.get_open() && !math.get_error().is_empty());
    assert!(!window.get_leave_pending());
    assert_eq!(app.store.load().unwrap(), original);
    card_edit::type_into_focus(&window, &adapter, "2");
    assert!(math.get_complete());
    window.invoke_go_background();
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_none());
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.prompt, "Q");
    assert!(card.answer_latex.as_deref().unwrap().contains("frac"));
}

#[test]
fn a_rejected_formula_reveals_the_input_again_after_manual_scrolling() {
    let (_dir, app, window, adapter) = open_profile(choice_library());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(1);
    window.invoke_activate_content(3);
    window.invoke_set_content_formula(true);
    window.invoke_open_structured_math();
    let math = window.global::<crate::MathInputState>();
    math.invoke_committed("/".into());
    assert!(math.get_open() && !math.get_complete());
    let settle = || {
        for _ in 0..3 {
            paint(&adapter);
        }
    };
    settle();
    assert!(window.get_editor_scroll_y() < -100.0);
    for _ in 0..2 {
        window.set_editor_scroll_y(0.0);
        settle();
        assert_eq!(window.get_editor_scroll_y(), 0.0);
        window.invoke_save_editor();
        settle();
        assert!(!math.get_error().is_empty());
        assert!(window.get_editor_scroll_y() < -100.0);
    }
    math.invoke_dismiss();
    window.invoke_save_editor();
    assert!(
        !window.get_editor_visible(),
        "{}",
        window.get_editor_error()
    );
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[0];
    assert_eq!(card.distractors[1].text, "C");
}

#[test]
fn opening_or_undoing_an_edit_preserves_the_authored_field() {
    let mut library = Library::default();
    let tex = r"x\text{1/2}";
    library.packs[0].cards[0] = serde_json::from_value(serde_json::json!({
        "id":"mixed", "prompt":"Q", "answer":"x1/2", "answer_latex":tex
    }))
    .unwrap();
    let (_dir, app, window, _adapter) = open_profile(library);
    let before = app.store.load().unwrap();
    window.invoke_edit_card(0);
    window.invoke_activate_content(1);
    let text_region = {
        let fields = app.editor_fields();
        app.math_paths
            .borrow()
            .iter()
            .position(|path| {
                fields[1]
                    .root
                    .at(path)
                    .is_some_and(|n| n.is_text() && n.value == "1/2")
            })
            .unwrap()
    };
    window.invoke_select_math_region(text_region as i32);
    assert_eq!(window.get_math_input(), "1/2");
    let math = window.global::<crate::MathInputState>();
    for edit in [false, true] {
        window.invoke_open_structured_math();
        assert!(math.get_open());
        assert!(!math.get_formula().can_undo);
        if edit {
            math.invoke_committed("x".into());
            assert!(math.get_formula().can_undo);
            math.invoke_key("z".into(), true, false, false);
        }
        assert!(
            !app.structured_math
                .borrow()
                .as_ref()
                .unwrap()
                .1
                .has_changes()
        );
        math.invoke_apply();
        assert!(!math.get_open());
        assert_eq!(window.get_math_input(), "1/2");
    }
    window.invoke_save_editor();
    assert!(
        !window.get_editor_visible(),
        "{}",
        window.get_editor_error()
    );
    assert_eq!(app.store.load().unwrap().packs, before.packs);
}

#[test]
fn knowledge_display_cannot_change_a_hidden_judgment() {
    let (_dir, app, window, _adapter) = open_profile(Library::default());
    window.invoke_set_card_answer_mode(1, 2);
    let before = window.get_cards().row_data(1).unwrap();
    assert_eq!(before.answer, "✕");
    window.invoke_toggle_knowledge_mode();
    let row = window.get_cards().row_data(1).unwrap();
    assert_eq!(row.answer_mode, before.answer_mode);
    assert_ne!(row.prompt, before.prompt);
    assert_ne!(row.answer, "✕");
    assert!(
        !window
            .invoke_choose_quick_answer(row.pack_id, row.id, 2, 0)
            .is_empty()
    );
    window.invoke_toggle_knowledge_mode();
    let restored = window.get_cards().row_data(1).unwrap();
    assert_eq!(restored.answer_mode, 2);
    assert_eq!(restored.answer, "✕");
    assert_eq!(restored.prompt, before.prompt);
    assert!(
        !app.store.load().unwrap().packs[0].cards[1]
            .true_false
            .as_ref()
            .unwrap()
            .is_true
    );
}
