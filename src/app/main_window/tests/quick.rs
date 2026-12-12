//! Inline drafts use the real Slint focus and close callbacks on a temporary profile.
use super::*;
use crate::test_support::{click, key, paint};
use slint::platform::{Key, WindowEvent};

fn quick_profile(
    rows: usize,
) -> (
    tempfile::TempDir,
    Rc<App>,
    MainWindow,
    Rc<MinimalSoftwareWindow>,
) {
    let mut library = Library::default();
    library.packs[0].cards = (0..rows)
        .map(|index| {
            serde_json::from_value(serde_json::json!({
                "id": format!("question_{index}"),
                "prompt": format!("Word {index}"),
                "answer": format!("original{index}"),
            }))
            .unwrap()
        })
        .collect();
    let (directory, app, window, adapter) = open_profile(library);
    adapter.set_size(slint::PhysicalSize::new(880, 640));
    window.show().unwrap();
    paint(&adapter);
    (directory, app, window, adapter)
}

fn edit_answer(window: &MainWindow, adapter: &MinimalSoftwareWindow, row: usize, text: &str) {
    click(
        window,
        adapter,
        window.get_matrix_area_left() + window.get_matrix_area_width()
            - window.get_matrix_mode_width()
            - 32.0
            - window.get_matrix_answer_width() / 2.0,
        window.get_question_area_top() + 26.0 + 52.0 * row as f32,
    );
    let dispatch = |event| window.window().dispatch_event(event);
    dispatch(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    dispatch(WindowEvent::KeyPressed { text: "a".into() });
    dispatch(WindowEvent::KeyReleased { text: "a".into() });
    dispatch(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    dispatch(WindowEvent::KeyPressed { text: text.into() });
    dispatch(WindowEvent::KeyReleased { text: text.into() });
    paint(adapter);
    assert!(window.get_quick_dirty());
}

#[test]
fn quick_answers_survive_close_and_stay_with_their_card() {
    let (_directory, app, window, adapter) = quick_profile(2);
    let edit = |row, text: &str| edit_answer(&window, &adapter, row, text);
    let close = || {
        window.window().dispatch_event(WindowEvent::CloseRequested);
        paint(&adapter);
        paint(&adapter);
    };
    edit(0, "first");
    key(&window, &adapter, Key::Return);
    assert!(!window.get_quick_dirty());
    assert_eq!(app.store.load().unwrap().packs[0].cards[0].answer, "first");
    edit(0, "cancelled");
    key(&window, &adapter, Key::Escape);
    assert!(!window.get_quick_dirty());
    assert_eq!(app.store.load().unwrap().packs[0].cards[0].answer, "first");

    edit(0, " ");
    close();
    assert!(app.main_window.borrow().is_some());
    assert!(window.get_quick_dirty());
    assert_eq!(app.store.load().unwrap().packs[0].cards[0].answer, "first");
    key(&window, &adapter, Key::Escape);
    assert!(!window.get_quick_dirty());

    edit(0, "blur");
    edit(1, "close");
    assert_eq!(app.store.load().unwrap().packs[0].cards[0].answer, "blur");
    close();
    assert!(app.main_window.borrow().is_none());
    assert!(!window.get_quick_dirty());
    let saved = app.store.load().unwrap();
    assert_eq!(saved.packs[0].cards[0].answer, "blur");
    assert_eq!(saved.packs[0].cards[1].answer, "close");
}

#[test]
fn adding_to_a_long_pack_brings_the_saved_card_into_view() {
    let (_directory, app, window, adapter) = quick_profile(40);
    // At these heights the viewport ends at different offsets within
    // a row. A random list seek alone can leave the final row clipped.
    for height in [640, 634, 612] {
        let prompt = format!("Last item at {height}px");
        window.set_question_scroll_y(0.0);
        adapter.set_size(slint::PhysicalSize::new(880, height));
        paint(&adapter);
        window.invoke_add_card();
        paint(&adapter);
        for (index, text) in [(0, prompt.as_str()), (1, "new answer")] {
            window.invoke_activate_content(index);
            window.set_math_input(text.into());
            window.invoke_edit_math_input(text.into());
        }
        window.invoke_save_editor();
        assert!(
            !window.get_editor_visible(),
            "{}",
            window.get_editor_error()
        );
        for _ in 0..3 {
            paint(&adapter);
        }
        let saved = app.store.load().unwrap();
        assert_eq!(saved.packs[0].cards.last().unwrap().prompt, prompt);
        let x = window.get_question_area_left() + window.get_participation_width() + 30.0;
        // Click near the top of the new 52px row, not just its lower edge.
        let y = window.get_question_area_top() + window.get_question_area_height() - 46.0;
        click(&window, &adapter, x, y);
        assert!(window.get_editor_visible());
        window.invoke_activate_content(0);
        assert_eq!(
            window.get_math_input(),
            prompt.as_str(),
            "height = {height}"
        );
        window.invoke_cancel_editor();
        assert!(!window.get_editor_visible());
    }
}

#[test]
fn replacing_a_pack_starts_at_the_first_imported_card() {
    use crate::app::pack_transfer::TransferRequest;

    let (directory, app, window, adapter) = quick_profile(40);
    window.set_question_scroll_y(-900.0);
    paint(&adapter);
    assert!(window.get_question_scroll_y() < -300.0);
    let path = directory.path().join("replacement.json");
    let mut pack = app.store.load().unwrap().packs.remove(0);
    pack.name = "Imported".into();
    Store::export_pack(&path, &pack).unwrap();
    app.start_pack_transfer(TransferRequest::Import {
        path,
        animated: false,
    });
    await_pack_transfer(&app, &window);
    assert!(window.get_import_pending());
    window.invoke_confirm_import();
    paint(&adapter);
    assert_eq!(window.get_selected_name(), "Imported");
    assert!(window.get_question_scroll_y().abs() < 1.0);
}

#[test]
fn returning_from_settings_keeps_the_same_place_in_the_current_pack() {
    let (_directory, _app, window, adapter) = quick_profile(40);
    window.set_description_expanded(true);
    window.set_question_scroll_y(-900.0);
    paint(&adapter);
    let before = window.get_question_scroll_y();
    assert!(before < -300.0);
    window.set_current_tab(1);
    paint(&adapter);
    window.invoke_select_pack(0);
    paint(&adapter);
    assert!(window.get_description_expanded());
    assert!((before - window.get_question_scroll_y()).abs() < 1.0);

    // Leaving with an invalid quiet-hours draft reopens Settings. Correcting
    // that draft should not count as switching to another pack.
    window.set_current_tab(1);
    window.invoke_set_quiet_enabled(true);
    window.set_quiet_start("22:".into());
    window.invoke_edit_quiet_range(window.get_quiet_start(), window.get_quiet_end());
    window.invoke_select_pack(0);
    window.invoke_go_background();
    assert!(window.get_leave_pending());
    window.invoke_save_and_leave();
    paint(&adapter);
    assert_eq!(window.get_current_tab(), 1);
    window.invoke_discard_quiet_range();
    window.invoke_select_pack(0);
    paint(&adapter);
    assert!(window.get_description_expanded());
    assert!((before - window.get_question_scroll_y()).abs() < 1.0);

    window.invoke_select_pack(1);
    paint(&adapter);
    assert!(!window.get_description_expanded());
    assert!(window.get_question_scroll_y().abs() < 1.0);
}

#[test]
fn tray_switch_reveals_a_rejected_draft_and_commits_a_corrected_answer() {
    let (_directory, app, window, adapter) = quick_profile(40);
    edit_answer(&window, &adapter, 0, " ");
    key(&window, &adapter, Key::Return);
    window.set_question_scroll_y(-900.0);
    paint(&adapter);
    assert!(window.get_question_scroll_y() < -300.0);
    app.tray.invoke_set_knowledge_mode(true);
    paint(&adapter);
    paint(&adapter);
    assert!(!window.get_knowledge_only());
    assert!(window.get_quick_dirty());
    assert!(window.get_question_scroll_y().abs() < 1.0);

    edit_answer(&window, &adapter, 0, "fixed");
    app.tray.invoke_set_knowledge_mode(true);
    paint(&adapter);
    assert!(window.get_knowledge_only());
    assert!(!window.get_quick_dirty());
    let saved = app.store.load().unwrap();
    assert!(saved.settings.knowledge_only);
    assert_eq!(saved.packs[0].cards[0].answer, "fixed");
}

#[test]
fn retry_commits_quick_edits_but_exports_the_requested_snapshot() {
    use crate::app::pack_transfer::TransferRequest;

    let (directory, app, window, adapter) = quick_profile(2);
    let original = app.store.load().unwrap().packs[0].clone();
    let destination = directory.path().join("retry");
    let path = destination.join("pack.json");
    app.start_pack_transfer(TransferRequest::Export {
        path: path.clone(),
        pack: Arc::new(original.clone()),
    });
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());
    std::fs::create_dir(&destination).unwrap();
    paint(&adapter);
    edit_answer(&window, &adapter, 0, "corrected");
    window.invoke_retry_pack_transfer();
    await_pack_transfer(&app, &window);
    assert!(!window.get_quick_dirty());
    assert_eq!(
        app.store.load().unwrap().packs[0].cards[0].answer,
        "corrected"
    );
    assert_eq!(Store::read_pack(&path).unwrap(), original);
}
