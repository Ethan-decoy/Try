//! Confirm that the same edit reaches the same V1 card across pages, retries
//! and quick edits. Exercise real callbacks and re-read the on-disk snapshot.
use super::*;
use crate::test_support::{click, key, paint};
use slint::platform::{Key, WindowEvent};

pub(super) fn type_into_focus(window: &MainWindow, adapter: &MinimalSoftwareWindow, text: &str) {
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    paint(adapter);
}

#[test]
fn new_card_and_pack_accept_typing_without_an_extra_click() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_add_card();
    paint(&adapter);
    type_into_focus(&window, &adapter, "A question");
    assert_eq!(window.get_math_input(), "A question");
    window.invoke_cancel_editor();
    paint(&adapter);

    window.invoke_create_pack();
    paint(&adapter);
    type_into_focus(&window, &adapter, "French");
    assert_eq!(window.get_editor_pack_name(), "French");
    key(&window, &adapter, Key::Return);
    type_into_focus(&window, &adapter, "bonjour");
    assert_eq!(window.get_math_input(), "bonjour");
    assert_eq!(window.get_editor_pack_name(), "French");
    edit(&window, 1, "hello");
    save(&window);
    let saved = app.store.load().unwrap();
    let added = saved.packs.last().unwrap();
    assert_eq!(added.name, "French");
    assert_eq!(added.cards[0].prompt, "bonjour");
    assert_eq!(added.cards[0].answer, "hello");
}

fn edit(window: &MainWindow, field: i32, text: &str) {
    window.invoke_activate_content(field);
    window.set_math_input(text.into());
    window.invoke_edit_math_input(text.into());
}

fn save(window: &MainWindow) {
    window.invoke_save_editor();
    assert!(
        !window.get_editor_visible(),
        "save failed: {} {}",
        window.get_editor_error(),
        window.get_judgment_confirmation()
    );
}

#[test]
fn save_shows_the_missing_choice_and_keeps_the_selected_slot() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    let before = app.store.load().unwrap();
    window.invoke_add_card();
    window.invoke_set_editor_answer_mode(1);
    edit(&window, 1, "red");
    edit(&window, 2, "green");
    edit(&window, 0, "Sky?");
    window.set_editor_correct_choice(2);
    paint(&adapter);
    window.invoke_save_editor();
    paint(&adapter);
    assert!(window.get_editor_visible());
    assert_eq!(window.get_editor_correct_choice(), 2);
    assert_eq!(window.get_math_active_field(), 3);
    assert!(window.get_editor_error().contains('C'));
    assert!(window.get_editor_scroll_y() < 0.0);
    assert_eq!(app.store.load().unwrap(), before);
    window.set_editor_scroll_y(0.0);
    paint(&adapter);
    assert_eq!(window.get_editor_scroll_y(), 0.0);
    window.invoke_save_editor();
    paint(&adapter);
    assert!(window.get_editor_scroll_y() < 0.0);
    type_into_focus(&window, &adapter, "blue");
    assert!(window.get_editor_error().is_empty());
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.answer, "blue");
    assert_eq!(card.prompt, "Sky?");
}

#[test]
fn a_missing_judgment_can_be_picked_by_keyboard_after_save() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_add_card();
    window.invoke_set_editor_answer_mode(2);
    edit(&window, 4, "It is true.");
    paint(&adapter);
    window.invoke_save_editor();
    paint(&adapter);
    assert!(!window.get_editor_error().is_empty());
    assert_eq!(window.get_editor_truth_choice(), -1);
    key(&window, &adapter, Key::Space);
    assert_eq!(window.get_editor_truth_choice(), 0);
    assert!(window.get_editor_error().is_empty());
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.true_false.as_ref().unwrap().statement, "It is true.");
    assert!(card.true_false.as_ref().unwrap().is_true);
}

#[test]
fn saving_an_unnamed_pack_returns_to_the_name_without_overwriting_the_answer() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_create_pack();
    edit(&window, 0, "Word");
    edit(&window, 1, "Answer");
    paint(&adapter);
    window.invoke_go_background();
    paint(&adapter);
    assert!(window.get_leave_pending());
    window.invoke_save_and_leave();
    paint(&adapter);
    assert!(!window.get_leave_pending());
    assert!(!window.get_editor_error().is_empty());
    assert_eq!(window.get_editor_scroll_y(), 0.0);
    type_into_focus(&window, &adapter, "My pack");
    assert_eq!(window.get_editor_pack_name(), "My pack");
    save(&window);
    let saved = app.store.load().unwrap();
    let added = saved.packs.last().unwrap();
    assert_eq!(added.name, "My pack");
    assert_eq!(added.cards[0].answer, "Answer");
}

#[test]
fn expanding_other_answers_reveals_the_input_and_accepts_one_alias_per_line() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_create_pack();
    window.set_editor_pack_name("Verbs".into());
    edit(&window, 0, "attempt");
    edit(&window, 1, "try");
    paint(&adapter);
    window.invoke_toggle_editor_aliases();
    paint(&adapter);
    type_into_focus(&window, &adapter, "try out");
    key(&window, &adapter, Key::Return);
    type_into_focus(&window, &adapter, "give it a try");
    assert!(window.get_editor_scroll_y() < 0.0);
    assert_eq!(window.get_math_input(), "try");
    save(&window);
    let saved = app.store.load().unwrap();
    let added = &saved.packs.last().unwrap().cards[0];
    assert_eq!(added.aliases, ["try out", "give it a try"]);
}

fn save_shortcut(window: &MainWindow, adapter: &MinimalSoftwareWindow) {
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    type_into_focus(window, adapter, "s");
    window.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    paint(adapter);
}

#[test]
fn continuing_an_alias_edit_keeps_typing_out_of_the_answer() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_add_card();
    edit(&window, 0, "attempt");
    edit(&window, 1, "try");
    paint(&adapter);
    window.invoke_toggle_editor_aliases();
    paint(&adapter);
    type_into_focus(&window, &adapter, "give it");
    window.invoke_go_background();
    paint(&adapter);
    assert!(window.get_leave_pending());
    key(&window, &adapter, Key::Escape);
    assert!(!window.get_leave_pending());
    type_into_focus(&window, &adapter, " a try");
    assert_eq!(window.get_math_input(), "try");
    assert_eq!(window.get_editor_aliases(), "give it a try");
    save_shortcut(&window, &adapter);
    assert!(!window.get_editor_visible());
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.answer, "try");
    assert_eq!(card.aliases, ["give it a try"]);
}

#[test]
fn saving_before_leaving_an_alias_edit_focuses_the_missing_pack_name() {
    let (_dir, _app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_create_pack();
    edit(&window, 0, "attempt");
    edit(&window, 1, "try");
    paint(&adapter);
    window.invoke_toggle_editor_aliases();
    paint(&adapter);
    type_into_focus(&window, &adapter, "give it a try");
    window.invoke_go_background();
    paint(&adapter);
    window.invoke_save_and_leave();
    paint(&adapter);
    assert!(!window.get_leave_pending());
    assert!(!window.get_editor_error().is_empty());
    type_into_focus(&window, &adapter, "Verbs");
    assert_eq!(window.get_editor_pack_name(), "Verbs");
    assert_eq!(window.get_editor_aliases(), "give it a try");
}

#[test]
fn save_shortcut_works_after_changing_type_from_the_keyboard() {
    let (_dir, app, window, adapter) = open_profile(choice_library());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_edit_card(0);
    edit(&window, 0, "New question");
    paint(&adapter);
    click(
        &window,
        &adapter,
        window.get_question_area_left() + 36.0,
        window.get_math_viewport_top() - 24.0,
    );
    assert_eq!(window.get_editor_answer_mode(), 0);
    key(&window, &adapter, Key::RightArrow);
    assert_eq!(window.get_editor_answer_mode(), 1);
    save_shortcut(&window, &adapter);
    assert!(
        !window.get_editor_visible(),
        "{}",
        window.get_editor_error()
    );
    assert_eq!(window.get_cards().row_data(0).unwrap().answer_mode, 1);
    let saved = app.store.load().unwrap();
    assert_eq!(saved.packs[0].cards[0].prompt, "New question");
}

#[test]
fn save_shortcut_uses_current_input_and_respects_pending_actions() {
    let (_dir, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    let original = app.store.load().unwrap();
    let shortcut = || save_shortcut(&window, &adapter);

    window.invoke_add_card();
    paint(&adapter);
    type_into_focus(&window, &adapter, "Question");
    shortcut();
    assert!(window.get_editor_visible());
    assert_eq!(window.get_math_active_field(), 1);
    assert!(!window.get_editor_error().is_empty());
    type_into_focus(&window, &adapter, "Answer");
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    shortcut();
    window.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    assert!(window.get_editor_visible());
    assert_eq!(app.store.load().unwrap(), original);
    window.invoke_go_background();
    paint(&adapter);
    shortcut();
    assert!(window.get_leave_pending());
    assert_eq!(app.store.load().unwrap(), original);
    key(&window, &adapter, Key::Escape);

    window.invoke_set_content_formula(true);
    window.invoke_open_structured_math();
    paint(&adapter);
    let math = window.global::<crate::MathInputState>();
    assert!(math.get_open());
    shortcut();
    assert!(math.get_open());
    assert_eq!(app.store.load().unwrap(), original);
    math.invoke_dismiss();
    window.invoke_set_content_formula(false);
    paint(&adapter);
    shortcut();
    assert!(!window.get_editor_visible());
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.prompt, "Question");
    assert_eq!(card.answer, "Answer");
}

#[test]
fn switching_immediately_keeps_the_previous_field_visible() {
    let (_dir, app, window, _) = open_profile(choice_library());
    let before = app.store.load().unwrap();
    window.invoke_edit_card(0);
    edit(&window, 0, "New question");
    window.invoke_activate_content(1);
    assert_eq!(
        window.get_editor_fields().row_data(0).unwrap().label,
        "New question"
    );
    edit(&window, 1, "New answer");
    window.invoke_activate_content(0);
    assert_eq!(
        window.get_editor_fields().row_data(1).unwrap().label,
        "New answer"
    );
    assert_eq!(window.get_math_input(), "New question");
    window.invoke_cancel_editor();
    assert_eq!(app.store.load().unwrap(), before);
}

#[test]
fn reselecting_a_choice_restores_only_its_own_aliases() {
    let (_dir, app, window, _) = open_profile(choice_library());
    let old = app.store.load().unwrap();
    let initial = &old.packs[0].cards[0];
    for slot in [1, 2] {
        window.invoke_edit_card(0);
        window.invoke_set_editor_answer_mode(1);
        window.set_editor_correct_choice(slot);
        window.invoke_set_editor_answer_mode(0);
        assert!(window.get_editor_aliases().is_empty());
        window.set_editor_aliases("other".into());
        window.invoke_set_editor_answer_mode(1);
        assert_eq!(window.get_editor_correct_choice(), slot);
        window.set_editor_correct_choice(0);
        window.invoke_set_editor_answer_mode(0);
        assert_eq!(window.get_editor_aliases(), "first");
        save(&window);
        assert_eq!(&app.store.load().unwrap().packs[0].cards[0], initial);
    }
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(1);
    window.set_editor_correct_choice(1);
    window.invoke_set_editor_answer_mode(0);
    window.set_editor_aliases("second".into());
    window.invoke_set_editor_answer_mode(1);
    window.set_editor_correct_choice(2);
    window.invoke_set_editor_answer_mode(0);
    assert!(window.get_editor_aliases().is_empty());
    window.invoke_set_editor_answer_mode(1);
    window.set_editor_correct_choice(1);
    save(&window);
    let pack = &app.store.load().unwrap().packs[0];
    assert_eq!(pack.cards[0].answer, "B");
    assert_eq!(pack.cards[0].answer_latex.as_deref(), Some(" B "));
    assert_eq!(pack.cards[0].aliases, ["second"]);
    let file = app.store.directory().join("saved.json");
    Store::export_pack(&file, pack).unwrap();
    assert_eq!(Store::read_pack(&file).unwrap(), *pack);
}

#[test]
fn leaving_compares_aliases_of_the_final_choice_even_on_the_choice_page() {
    let mut library = choice_library();
    let pack = library.packs[0].id.clone();
    library
        .set_card_answer_mode(&pack, "question", AnswerMode::MultipleChoice)
        .unwrap();
    let (_dir, app, window, _) = open_profile(library);
    window.invoke_edit_card(0);
    window.set_editor_correct_choice(1);
    window.invoke_set_editor_answer_mode(0);
    assert!(window.get_editor_aliases().is_empty());
    window.invoke_set_editor_answer_mode(1);
    window.set_editor_correct_choice(0);
    assert!(!app.editor_has_changes(&window));

    window.invoke_set_editor_answer_mode(0);
    window.set_editor_aliases("new".into());
    window.invoke_set_editor_answer_mode(1);
    window.set_editor_correct_choice(1);
    window.invoke_set_editor_answer_mode(0);
    window.set_editor_aliases("first".into());
    window.invoke_set_editor_answer_mode(1);
    window.set_editor_correct_choice(0);
    window.invoke_go_background();
    assert!(window.get_leave_pending());
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_none());
    assert_eq!(app.store.load().unwrap().packs[0].cards[0].aliases, ["new"]);
}

#[test]
fn changed_option_drops_inherited_aliases_on_every_save_page() {
    let mut library = choice_library();
    library.packs[0].cards[0].true_false = Some(
        serde_json::from_value(serde_json::json!({
            "statement": "Test", "is_true": false, "correction": "Corrected"
        }))
        .unwrap(),
    );
    let mut expected = library.packs[0].cards[0].clone();
    expected.answer = "new".into();
    expected.aliases.clear();
    let (_dir, app, window, _) = open_profile(library);
    for mode in [2, 1, 0] {
        window.invoke_edit_card(0);
        window.invoke_set_editor_answer_mode(1);
        edit(&window, 1, "new");
        window.invoke_set_editor_answer_mode(mode);
        save(&window);
        assert_eq!(app.store.load().unwrap().packs[0].cards[0], expected);
        window.invoke_edit_card(0);
        window.invoke_set_editor_answer_mode(0);
        edit(&window, 1, "A");
        window.set_editor_aliases("first".into());
        save(&window);
        assert_eq!(
            app.store.load().unwrap().packs[0].cards[0].aliases,
            ["first"]
        );
    }
}

#[test]
fn auto_statement_tracks_the_prompt_until_manually_edited() {
    let (_dir, app, window, _) = open_profile(choice_library());
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(2);
    window.invoke_set_editor_answer_mode(0);
    edit(&window, 0, "New prompt");
    window.invoke_set_editor_answer_mode(2);
    assert_eq!(
        window.get_editor_fields().row_data(4).unwrap().label,
        "New prompt"
    );
    window.invoke_select_truth(true);
    save(&window);
    let before = app.store.load().unwrap();
    assert_eq!(
        before.packs[0].cards[0]
            .true_false
            .as_ref()
            .unwrap()
            .statement,
        "New prompt"
    );
    window.invoke_edit_card(0);
    edit(&window, 4, "");
    window.invoke_set_editor_answer_mode(0);
    edit(&window, 0, "Changed");
    window.invoke_set_editor_answer_mode(2);
    assert!(
        window
            .get_editor_fields()
            .row_data(4)
            .unwrap()
            .label
            .is_empty()
    );
    window.invoke_save_editor();
    assert!(window.get_editor_visible());
    assert!(!window.get_editor_error().is_empty());
    assert_eq!(app.store.load().unwrap(), before);
    edit(&window, 4, "Manual");
    window.invoke_set_editor_answer_mode(0);
    save(&window);
    let saved = app.store.load().unwrap();
    assert_eq!(
        saved.packs[0].cards[0]
            .true_false
            .as_ref()
            .unwrap()
            .statement,
        "Manual"
    );
}

#[test]
fn new_judgment_projects_into_fill_in_without_overwriting_authored_fields() {
    let (_dir, app, window, _) = open_profile(Library::default());
    window.invoke_add_card();
    window.invoke_set_editor_answer_mode(2);
    edit(&window, 4, "True?");
    window.invoke_select_truth(false);
    window.invoke_set_editor_answer_mode(0);
    assert_eq!(
        window.get_editor_fields().row_data(0).unwrap().label,
        "True?"
    );
    assert_eq!(window.get_editor_fields().row_data(1).unwrap().label, "✕");
    edit(&window, 0, "My own prompt");
    window.invoke_set_editor_answer_mode(2);
    window.invoke_select_truth(true);
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.answer, "✓");
    assert_eq!(card.prompt, "My own prompt");
    assert_eq!(card.true_false.as_ref().unwrap().statement, "True?");
}

#[test]
fn a_judgment_cannot_invent_a_distractor_for_an_authored_choice() {
    let (_dir, app, window, _) = open_profile(Library::default());
    window.invoke_add_card();
    window.invoke_set_editor_answer_mode(1);
    edit(&window, 0, "Which city?");
    edit(&window, 2, "Paris");
    edit(&window, 3, "Lyon");
    window.set_editor_correct_choice(1);
    window.invoke_set_editor_answer_mode(2);
    edit(&window, 4, "Paris?");
    window.invoke_select_truth(true);
    window.invoke_set_editor_answer_mode(1);
    assert!(
        window
            .get_editor_fields()
            .row_data(1)
            .unwrap()
            .label
            .is_empty()
    );
    assert_eq!(
        window.get_editor_fields().row_data(2).unwrap().label,
        "Paris"
    );
    window.invoke_save_editor();
    assert!(window.get_editor_visible());
    edit(&window, 1, "Nice");
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.answer, "Paris");
    assert_eq!(card.distractors[0].text, "Nice");
    assert_eq!(card.distractors[1].text, "Lyon");
}

#[test]
fn a_judgment_cannot_fill_the_empty_selected_choice_on_save() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let before = app.store.load().unwrap();
    window.invoke_add_card();
    window.invoke_set_editor_answer_mode(2);
    edit(&window, 4, "Paris?");
    window.invoke_select_truth(true);
    window.invoke_set_editor_answer_mode(1);
    edit(&window, 1, "London");
    edit(&window, 3, "Berlin");
    window.set_editor_correct_choice(1);
    assert!(
        window
            .get_editor_fields()
            .row_data(2)
            .unwrap()
            .label
            .is_empty()
    );
    window.invoke_save_editor();
    assert!(window.get_editor_visible());
    assert!(!window.get_editor_error().is_empty());
    assert_eq!(app.store.load().unwrap(), before);
    edit(&window, 2, "Paris");
    save(&window);
    let saved = app.store.load().unwrap();
    let result = saved.packs[0].cards.last().unwrap();
    assert_eq!(result.answer, "Paris");
    assert_eq!(result.distractors[0].text, "London");
    assert_eq!(result.distractors[1].text, "Berlin");
}

fn linked_library() -> Library {
    let mut library = Library::default();
    library.packs[0].cards[0] = serde_json::from_value(serde_json::json!({
        "id":"linked", "prompt":"Old?", "answer":"✓",
        "true_false":{"statement":"Old?", "is_true":true, "correction":"✓"}
    }))
    .unwrap();
    library
}

fn black_picture() -> r#try::media::NormalizedImage {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(12, 12)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    r#try::media::normalize(bytes.get_ref()).unwrap()
}

fn new_picture_judgment(app: &App, window: &MainWindow) -> r#try::media::NormalizedImage {
    let picture = black_picture();
    window.invoke_add_card();
    app.store
        .media()
        .install(&picture.id, &picture.png)
        .unwrap();
    app.set_editor_image(Some(picture.id.clone())).unwrap();
    window.invoke_set_editor_answer_mode(2);
    edit(window, 4, "Black?");
    window.invoke_select_truth(true);
    picture
}

fn drop_picture_while_editing_generated_prompt(app: &App, window: &MainWindow) -> String {
    window.invoke_add_card();
    window.invoke_set_editor_answer_mode(2);
    edit(window, 4, "x");
    window.invoke_set_content_formula(true);
    window.invoke_select_truth(true);
    window.invoke_set_editor_answer_mode(0);
    window.invoke_activate_content(0);
    assert_eq!(window.get_math_input(), "x");
    window.invoke_open_structured_math();
    let math = window.global::<crate::MathInputState>();
    assert!(math.get_open());
    math.invoke_key("a".into(), true, false, false);
    math.invoke_committed("y".into());
    let picture = black_picture();
    app.store
        .media()
        .install(&picture.id, &picture.png)
        .unwrap();
    app.set_editor_image(Some(picture.id.clone())).unwrap();
    assert!(math.get_open());
    picture.id
}

#[test]
fn dropping_an_image_into_a_projected_prompt_preserves_the_formula_being_typed() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let id = drop_picture_while_editing_generated_prompt(&app, &window);
    let math = window.global::<crate::MathInputState>();
    math.invoke_apply();
    assert!(!math.get_open(), "{}", math.get_error());
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.prompt_image.as_ref(), Some(&id));
    assert_eq!(card.prompt, "y");
    assert_eq!(card.true_false.as_ref().unwrap().statement, "x");
}

#[test]
fn cancelling_formula_input_after_a_drop_reconciles_the_generated_picture_prompt() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let id = drop_picture_while_editing_generated_prompt(&app, &window);
    let math = window.global::<crate::MathInputState>();
    math.invoke_dismiss();
    assert!(!math.get_open());
    assert!(window.get_math_input().is_empty());
    assert!(!window.get_math_field_formula());
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.prompt_image.as_ref(), Some(&id));
    assert!(card.prompt.is_empty());
    assert_eq!(card.true_false.as_ref().unwrap().statement, "x");
}

#[test]
fn cancelling_a_pending_drop_does_not_block_the_next_card() {
    let (dir, app, window, _) = open_profile(Library::default());
    window.invoke_add_card();
    app.import_question_image(dir.path().join("missing.png"));
    assert!(window.get_editor_image_loading());
    window.invoke_cancel_editor();
    window.invoke_add_card();
    assert!(!window.get_editor_image_loading());
    edit(&window, 0, "Q");
    edit(&window, 1, "A");
    save(&window);
    let saved = app.store.load().unwrap();
    assert_eq!(saved.packs[0].cards.last().unwrap().prompt, "Q");
}

#[test]
fn retrying_a_drop_after_a_missing_prompt_resolves_both_errors() {
    let mut library = Library::default();
    library.settings.interface_language = InterfaceLanguage::English;
    let (dir, app, window, adapter) = open_profile(library);
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.invoke_add_card();
    edit(&window, 1, "A");
    window.invoke_save_editor();
    paint(&adapter);
    let required = window.get_editor_error();
    assert!(!required.is_empty());

    let path = dir.path().join("question.png");
    let drop_image = || {
        app.import_question_image(path.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while window.get_editor_image_loading() {
            assert!(std::time::Instant::now() < deadline, "image drop timed out");
            paint(&adapter);
            std::thread::sleep(Duration::from_millis(5));
        }
        paint(&adapter);
    };
    drop_image();
    assert!(window.get_editor_image_error().starts_with("Cannot open "));
    assert_eq!(window.get_editor_error(), required);
    let picture = black_picture();
    std::fs::write(&path, picture.png).unwrap();
    drop_image();
    assert!(window.get_editor_image_error().is_empty());
    assert!(window.get_editor_error().is_empty());
    assert!(window.get_editor_picture_width() > 0.0);
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert!(card.prompt.is_empty());
    assert!(card.prompt_image.is_some());
}

#[test]
fn failed_picture_replacement_keeps_the_visible_picture_and_the_saved_reference() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let picture = new_picture_judgment(&app, &window);
    assert!(app.set_editor_image(Some("a".repeat(64))).is_err());
    assert!(window.get_editor_picture_width() > 0.0);
    save(&window);
    let saved = app.store.load().unwrap();
    assert_eq!(
        saved.packs[0].cards.last().unwrap().prompt_image.as_ref(),
        Some(&picture.id)
    );
}

#[test]
fn a_missing_original_picture_is_reported_until_removed_or_replaced() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let row = app.library.borrow().packs[0].cards.len();
    new_picture_judgment(&app, &window);
    save(&window);
    app.store.media().collect(&Default::default());
    window.invoke_edit_card(row as i32);
    assert!(window.get_editor_has_image());
    assert_eq!(window.get_editor_picture_width(), 0.0);
    assert!(!window.get_editor_image_error().is_empty());
    edit(&window, 4, "New?");
    assert!(!window.get_editor_image_error().is_empty());
    window.invoke_remove_question_image();
    assert!(!window.get_editor_has_image());
    assert!(window.get_editor_image_error().is_empty());
    save(&window);
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[row];
    assert!(card.prompt_image.is_none());
    assert_eq!(card.prompt, "New?");
}

#[test]
fn a_reopened_linked_card_respects_a_prompt_reset_to_its_original_text() {
    let library = linked_library();
    let (_dir, app, window, _) = open_profile(library);
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(2);
    edit(&window, 4, "New?");
    window.invoke_set_editor_answer_mode(0);
    edit(&window, 0, "Old?");
    save(&window);
    let saved = app.store.load().unwrap();
    let result = &saved.packs[0].cards[0];
    assert_eq!(result.prompt, "Old?");
    assert_eq!(result.true_false.as_ref().unwrap().statement, "New?");
}

#[test]
fn replacing_a_generated_answer_detaches_the_reopened_prompt() {
    let library = linked_library();
    let (_dir, app, window, _) = open_profile(library);
    window.invoke_edit_card(0);
    edit(&window, 1, "My text");
    window.invoke_set_editor_answer_mode(2);
    edit(&window, 4, "Changed?");
    window.invoke_set_editor_answer_mode(0);
    assert_eq!(
        window.get_editor_fields().row_data(0).unwrap().label,
        "Old?"
    );
    save(&window);
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[0];
    assert_eq!(card.answer, "My text");
    assert_eq!(card.prompt, "Old?");
    assert_eq!(card.true_false.as_ref().unwrap().statement, "Changed?");
}

#[test]
fn removing_an_old_judgment_picture_does_not_fill_a_cleared_prompt_at_save() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let row = app.library.borrow().packs[0].cards.len();
    new_picture_judgment(&app, &window);
    save(&window);
    let before = app.store.load().unwrap();
    window.invoke_edit_card(row as i32);
    window.invoke_remove_question_image();
    window.invoke_set_editor_answer_mode(0);
    assert_eq!(
        window.get_editor_fields().row_data(0).unwrap().label,
        "Black?"
    );
    edit(&window, 0, "");
    window.invoke_save_editor();
    assert!(window.get_editor_visible());
    assert!(!window.get_editor_error().is_empty());
    assert_eq!(app.store.load().unwrap(), before);
}

#[test]
fn generated_prompt_follows_image_changes_while_editing_the_fill_in() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let picture = new_picture_judgment(&app, &window);
    window.invoke_set_editor_answer_mode(0);
    assert!(
        window
            .get_editor_fields()
            .row_data(0)
            .unwrap()
            .label
            .is_empty()
    );
    window.invoke_remove_question_image();
    assert_eq!(
        window.get_editor_fields().row_data(0).unwrap().label,
        "Black?"
    );
    edit(&window, 0, "My prompt");
    app.store
        .media()
        .install(&picture.id, &picture.png)
        .unwrap();
    app.set_editor_image(Some(picture.id.clone())).unwrap();
    save(&window);
    let saved = app.store.load().unwrap();
    let card = saved.packs[0].cards.last().unwrap();
    assert_eq!(card.prompt, "My prompt");
    assert_eq!(card.prompt_image, Some(picture.id));
}

#[test]
fn returning_to_judgment_respects_explicitly_cleared_fill_in_fields() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let before = app.store.load().unwrap();
    for field in [0, 1] {
        window.invoke_add_card();
        window.invoke_set_editor_answer_mode(2);
        edit(&window, 4, "A fact?");
        window.invoke_select_truth(true);
        window.invoke_set_editor_answer_mode(0);
        edit(&window, field, "");
        window.invoke_set_editor_answer_mode(2);
        window.invoke_save_editor();
        assert!(window.get_editor_visible());
        assert_eq!(window.get_editor_answer_mode(), 2);
        assert_eq!(
            window.get_editor_error(),
            tr!("请在「填空题」中补全题目和答案。")
        );
        assert_eq!(app.store.load().unwrap(), before);
        window.invoke_set_editor_answer_mode(0);
        assert!(
            window
                .get_editor_fields()
                .row_data(field as usize)
                .unwrap()
                .label
                .is_empty()
        );
        window.invoke_cancel_editor();
    }
}

#[test]
fn linked_statement_preview_matches_the_saved_fill_in_prompt() {
    let library = linked_library();
    let (_dir, app, window, _) = open_profile(library);
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(2);
    edit(&window, 4, "New?");
    window.invoke_select_truth(false);
    window.invoke_set_editor_answer_mode(0);
    assert_eq!(
        window.get_editor_fields().row_data(0).unwrap().label,
        "New?"
    );
    window.invoke_save_editor();
    assert!(!window.get_judgment_confirmation().is_empty());
    window.invoke_resolve_judgment(1);
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[0];
    assert_eq!(card.prompt, "New?");
    assert_eq!(card.answer, "✕");
}

#[test]
fn judgment_image_link_is_confirmed_on_both_editing_surfaces() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let row = app.library.borrow().packs[0].cards.len();
    new_picture_judgment(&app, &window);
    save(&window);
    let initial = app.store.load().unwrap();
    let card = &initial.packs[0].cards[row];
    assert!(card.prompt.is_empty());
    assert_eq!(card.answer, "✓");
    window.invoke_edit_card(row as i32);
    window.invoke_select_truth(false);
    window.invoke_save_editor();
    assert!(window.get_judgment_confirmation().contains("✕"));
    window.invoke_resolve_judgment(-1);
    assert!(window.get_editor_visible());
    assert_eq!(app.store.load().unwrap(), initial);
    window.invoke_save_editor();
    window.invoke_resolve_judgment(1);
    assert!(!window.get_editor_visible());
    let saved = app.store.load().unwrap();
    let result = &saved.packs[0].cards[row];
    assert_eq!(result.answer, "✕");
    assert!(result.prompt.is_empty());
    assert!(!result.true_false.as_ref().unwrap().is_true);
    assert_eq!(PreparedQuestion::knowledge(result).answer.text, "✕");
    let item = window.get_cards().row_data(row).unwrap();
    assert!(
        window
            .invoke_choose_quick_answer(item.pack_id, item.id, 2, 0)
            .is_empty()
    );
    assert!(!window.get_judgment_confirmation().is_empty());
    assert_eq!(app.store.load().unwrap(), saved);
    window.invoke_resolve_judgment(1);
    assert_eq!(app.store.load().unwrap(), initial);

    window.invoke_edit_card(row as i32);
    window.invoke_remove_question_image();
    edit(&window, 4, "White?");
    save(&window);
    let saved = app.store.load().unwrap();
    assert_eq!(saved.packs[0].cards[row].prompt, "White?");
    window.invoke_edit_card(row as i32);
    window.invoke_select_truth(false);
    window.invoke_save_editor();
    window.invoke_resolve_judgment(0);
    let saved = app.store.load().unwrap();
    let independent = &saved.packs[0].cards[row];
    assert_eq!(independent.answer, "✓");
    assert!(!independent.true_false.as_ref().unwrap().is_true);
}

#[test]
fn save_before_leaving_waits_for_judgment_confirmation_and_resumes_only_on_success() {
    let mut library = Library::default();
    library.packs[0].cards[0] = serde_json::from_value(serde_json::json!({
        "id":"linked", "prompt":"Test?", "answer":"✓",
        "true_false":{"statement":"Test?", "is_true":true, "correction":"✓"}
    }))
    .unwrap();
    let (_dir, app, window, _) = open_profile(library);
    let initial = app.store.load().unwrap();
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(2);
    window.invoke_select_truth(false);
    for cancel in [true, false] {
        window.invoke_go_background();
        assert!(window.get_leave_pending());
        window.invoke_save_and_leave();
        assert!(!window.get_leave_pending());
        assert!(!window.get_judgment_confirmation().is_empty());
        assert_eq!(app.store.load().unwrap(), initial);
        window.invoke_resolve_judgment(if cancel { -1 } else { 1 });
        assert!(app.pending_leave.get().is_none());
        assert_eq!(app.main_window.borrow().is_some(), cancel);
    }
    assert_eq!(app.store.load().unwrap().packs[0].cards[0].answer, "✕");
}

#[test]
fn delete_identifies_the_displayed_judgment_and_rechecks_its_version() {
    let mut library = choice_library();
    let pack_id = library.packs[0].id.clone();
    library.packs[0].cards[0].true_false = Some(
        serde_json::from_value(serde_json::json!({
            "statement":"Visible?", "is_true":true, "correction":"✓"
        }))
        .unwrap(),
    );
    library
        .set_card_answer_mode(&pack_id, "question", AnswerMode::TrueFalse)
        .unwrap();
    let (_dir, app, window, _) = open_profile(library);
    let visible = window.get_cards().row_data(0).unwrap().prompt;
    assert_eq!(visible, "Visible?");
    window.invoke_delete_row(0);
    assert_eq!(window.get_card_delete_prompt(), visible);
    app.commit(|lib| lib.set_card_answer_mode(&pack_id, "question", AnswerMode::Input))
        .unwrap();
    let latest = app.store.load().unwrap();
    window.invoke_confirm_card_delete();
    assert!(window.get_card_delete_pending());
    assert_eq!(app.store.load().unwrap(), latest);
    window.invoke_cancel_card_delete();
    window.invoke_delete_row(0);
    assert_eq!(window.get_card_delete_prompt(), "Word");
    window.invoke_confirm_card_delete();
    assert!(!window.get_card_delete_pending());
    assert!(
        app.store.load().unwrap().packs[0]
            .cards
            .iter()
            .all(|c| c.id.as_deref() != Some("question"))
    );
}

#[test]
fn unrelated_changes_merge_but_stale_answer_drafts_cannot_overwrite() {
    let (_dir, app, window, _) = open_profile(choice_library());
    window.invoke_edit_card(0);
    edit(&window, 0, "Updated");
    app.commit(|library| {
        library.settings.feedback_seconds = 3;
        Ok(())
    })
    .unwrap();
    save(&window);
    let latest = app.store.load().unwrap();
    assert_eq!(latest.settings.feedback_seconds, 3);
    let pack = latest.packs[0].id.clone();
    window.invoke_begin_quick_answer(pack.clone().into(), "question".into());
    window.invoke_edit_card(0);
    edit(&window, 0, "Pending");
    app.commit(|library| {
        library.packs[0].cards[0].answer = "Concurrent".into();
        Ok(())
    })
    .unwrap();
    let latest = app.store.load().unwrap();
    window.invoke_save_editor();
    assert!(window.get_editor_visible());
    assert!(!window.get_editor_error().is_empty());
    assert!(
        !window
            .invoke_save_quick_answer(pack.into(), "question".into(), "Stale".into())
            .is_empty()
    );
    assert_eq!(app.store.load().unwrap(), latest);
    assert_eq!(window.get_math_input(), "Pending");
}
