mod card_edit;
mod commits;
mod formula;
mod performance;
mod quick;
mod quiet_hours;

use super::*;
use slint::platform::software_renderer::MinimalSoftwareWindow;

// App constructs a native tray. These callback tests run with a software window
// and a temporary profile on Windows, without opening or activating a window.
fn open_profile(
    library: Library,
) -> (
    tempfile::TempDir,
    Rc<App>,
    MainWindow,
    Rc<MinimalSoftwareWindow>,
) {
    let adapter = crate::test_support::software_window();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path().to_owned()).unwrap();
    store.save(&library).unwrap();
    let floating = Rc::new(FloatingWindow::new(&library.settings));
    let app = App::new(store, library, floating).unwrap();
    let window = MainWindow::new().unwrap();
    app.main_window.replace(Some(window.clone_strong()));
    bindings::connect(&app, &window);
    app.refresh();
    (directory, app, window, adapter)
}

#[test]
fn leaving_protects_the_draft_and_waits_for_a_successful_save() {
    use crate::test_support::{key, paint};
    use slint::platform::Key;

    let (_directory, app, window, adapter) = open_profile(Library::default());
    adapter.set_size(slint::PhysicalSize::new(880, 640));
    window.show().unwrap();
    let before = app.store.load().unwrap();
    window.invoke_create_pack();
    window.set_editor_pack_name("New draft".into());
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
    paint(&adapter);
    assert!(window.get_leave_pending());

    // Enter on the focused default action keeps the complete draft open.
    key(&window, &adapter, Key::Return);
    assert!(!window.get_leave_pending());
    assert!(window.get_editor_visible());
    assert_eq!(window.get_editor_pack_name(), "New draft");
    key(&window, &adapter, Key::Return);
    assert!(window.get_editor_visible());
    assert_eq!(app.store.load().unwrap(), before);

    window.invoke_quit_app();
    assert!(matches!(app.pending_leave.get(), Some(LeaveAction::Quit)));
    key(&window, &adapter, Key::Escape);
    assert!(app.pending_leave.get().is_none());
    window.invoke_go_background();
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_some());
    assert!(window.get_editor_visible());
    assert!(!window.get_editor_error().is_empty());
    assert_eq!(app.store.load().unwrap(), before);

    for (index, text) in [(0, "Name the colour."), (1, "blue")] {
        window.invoke_activate_content(index);
        window.set_math_input(text.into());
        window.invoke_edit_math_input(text.into());
    }
    window.invoke_go_background();
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_none());
    let saved = app.store.load().unwrap();
    let pack = saved.packs.last().unwrap();
    assert_eq!(pack.name, "New draft");
    assert_eq!(pack.cards[0].answer, "blue");
}

#[test]
fn renaming_selects_the_current_name_and_keeps_failed_edits_recoverable() {
    use crate::test_support::{key, paint};
    use slint::platform::{Key, WindowEvent};

    let (_dir, app, window, adapter) = open_profile(Library::default());
    let original = app.store.load().unwrap();
    window.show().unwrap();
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    window.invoke_begin_rename();
    paint(&adapter);
    key(&window, &adapter, Key::Backspace);
    assert!(window.get_name_draft().is_empty());
    // Activate Save from the keyboard, outside the input. An invalid name
    // must return focus to the draft, so the next keystroke can fix it.
    key(&window, &adapter, Key::Tab);
    key(&window, &adapter, Key::Tab);
    key(&window, &adapter, Key::Return);
    assert!(!window.get_metadata_error().is_empty());
    assert!(window.get_name_editing());
    window.window().dispatch_event(WindowEvent::KeyPressed {
        text: "Retry".into(),
    });
    window.window().dispatch_event(WindowEvent::KeyReleased {
        text: "Retry".into(),
    });
    paint(&adapter);
    assert!(window.get_metadata_error().is_empty());
    assert_eq!(window.get_name_draft(), "Retry");
    key(&window, &adapter, Key::Escape);
    assert!(!window.get_name_editing());
    assert_eq!(app.store.load().unwrap(), original);
}

#[test]
fn workspace_metadata_actions_keep_keyboard_control_after_leaving_the_field() {
    use crate::test_support::{key, paint};
    use slint::platform::{Key, WindowEvent};

    let mut library = Library::default();
    library.packs[0].tag = "Initial".into();
    let (_dir, app, window, adapter) = open_profile(library);
    let before = app.store.load().unwrap();
    window.show().unwrap();
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    let dispatch = |event| window.window().dispatch_event(event);
    dispatch(WindowEvent::WindowActiveChanged(true));
    let press = |command| key(&window, &adapter, command);
    window.invoke_begin_rename();
    paint(&adapter);
    press(Key::Backspace);
    press(Key::Tab);
    press(Key::Escape);
    assert!(!window.get_name_editing());
    assert_eq!(app.store.load().unwrap(), before);

    // Cancel returns focus to the pack menu. Open the next field from there.
    press(Key::DownArrow);
    press(Key::DownArrow);
    press(Key::Return);
    assert!(window.get_tag_editing());
    dispatch(WindowEvent::KeyPressed {
        text: "Final".into(),
    });
    dispatch(WindowEvent::KeyReleased {
        text: "Final".into(),
    });
    assert_eq!(window.get_tag_draft(), "Final");
    press(Key::Tab);
    dispatch(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    dispatch(WindowEvent::KeyPressed { text: "s".into() });
    dispatch(WindowEvent::KeyReleased { text: "s".into() });
    dispatch(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    paint(&adapter);
    assert!(!window.get_tag_editing());
    assert_eq!(app.store.load().unwrap().packs[0].tag, "Final");

    window.invoke_begin_description_edit();
    paint(&adapter);
    window.set_description_draft("x".repeat(2400).into());
    window.invoke_save_pack_description();
    paint(&adapter);
    assert!(!window.get_metadata_error().is_empty());
    press(Key::Tab);
    press(Key::Escape);
    assert!(!window.get_description_editing());
    assert!(window.get_metadata_error().is_empty());
    assert_eq!(
        app.store.load().unwrap().packs[0].description,
        before.packs[0].description
    );
}

#[test]
fn workspace_long_description_pages_without_scrolling_the_cards() {
    use crate::test_support::{click, key, paint};
    use slint::platform::Key;

    let mut library = Library::default();
    library.settings.interface_animations = false;
    library.packs[0].description = (0..40).map(|i| format!("Line {i}\n")).collect();
    let (_dir, _app, window, adapter) = open_profile(library);
    window
        .global::<crate::Theme>()
        .set_motion(crate::MotionPreference::Reduced);
    window.show().unwrap();
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    paint(&adapter);
    let top = window.get_matrix_area_top();
    click(
        &window,
        &adapter,
        window.get_matrix_area_left() + 24.0,
        top - 28.0,
    );
    assert!(window.get_description_expanded());
    // Compare only the expanded text area, excluding focus and scrollbar animations.
    let lines = || {
        let image = paint(&adapter);
        image
            .as_bytes()
            .chunks_exact(image.width() as usize * 3)
            .skip(top.round() as usize + 6)
            .take((window.get_matrix_area_top() - top - 24.0) as usize)
            .flat_map(|row| {
                &row[(window.get_matrix_area_left() as usize + 10) * 3
                    ..(image.width() as usize - 60) * 3]
            })
            .copied()
            .collect::<Vec<_>>()
    };
    let original = lines();
    assert!(!original.is_empty());
    let card_scroll = window.get_question_scroll_y();
    key(&window, &adapter, Key::PageDown);
    assert!(lines() != original);
    assert_eq!(window.get_question_scroll_y(), card_scroll);
    key(&window, &adapter, Key::Home);
    assert!(lines() == original);
}

#[test]
fn leaving_distinguishes_unchanged_content_from_metadata_drafts() {
    let (_directory, app, window, _) = open_profile(Library::default());
    let before = app.store.load().unwrap();
    window.invoke_begin_rename();
    window.set_name_draft("Unsaved pack name".into());
    window.invoke_go_background();
    assert!(window.get_leave_pending());
    window.invoke_discard_and_leave();
    assert!(app.main_window.borrow().is_none());
    assert_eq!(app.store.load().unwrap(), before);

    app.main_window.replace(Some(window.clone_strong()));
    window.invoke_reset_overview();
    window.invoke_edit_card(0);
    window.invoke_go_background();
    assert!(app.main_window.borrow().is_none());
    assert!(!window.get_leave_pending());
    assert_eq!(app.store.load().unwrap(), before);
}

fn await_pack_transfer(app: &Rc<App>, window: &MainWindow) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while window.get_pack_transfer_busy() {
        app.poll_pack_transfer();
        assert!(
            std::time::Instant::now() < deadline,
            "file transfer timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn switching_language_preserves_a_failed_import_and_its_retry_target() {
    use crate::app::pack_transfer::TransferRequest;

    let mut library = Library::default();
    library.settings.interface_language = InterfaceLanguage::Chinese;
    let (directory, app, window, _) = open_profile(library);
    let path = directory.path().join("broken.json");
    std::fs::write(&path, "{").unwrap();
    app.start_pack_transfer(TransferRequest::Import {
        path,
        animated: false,
    });
    await_pack_transfer(&app, &window);
    let chinese = window.get_pack_transfer_message();
    assert!(chinese.contains("不完整"));
    window.invoke_choose_language(InterfaceLanguage::English.index());
    assert!(window.get_pack_transfer_failed());
    assert!(
        window
            .get_pack_transfer_message()
            .contains("Couldn’t import")
    );
    assert!(window.get_pack_transfer_message().contains("broken.json"));
    window.invoke_choose_language(InterfaceLanguage::Chinese.index());
    assert_eq!(window.get_pack_transfer_message(), chinese);
    window.invoke_choose_language(InterfaceLanguage::English.index());
    window.invoke_retry_pack_transfer();
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_message().contains("incomplete"));
}

#[test]
fn workspace_invalid_pack_keeps_the_list_and_retry_actions_visible() {
    use crate::app::pack_transfer::TransferRequest;
    use crate::test_support::{click, paint};

    let (directory, app, window, adapter) = open_profile(Library::default());
    window.show().unwrap();
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    paint(&adapter);
    let full_height = window.get_question_area_height();
    let path = directory.path().join("bad-cards.json");
    let malformed = serde_json::json!({ "cards": "not a list" });
    std::fs::write(&path, malformed.to_string()).unwrap();
    app.start_pack_transfer(TransferRequest::Import {
        path,
        animated: false,
    });
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());
    let problem = window.get_pack_transfer_message();
    // The presentation must also tolerate long localized errors and diagnostics.
    window.set_pack_transfer_message(format!("{problem}\n{}", "More detail.\n".repeat(24)).into());
    paint(&adapter);
    paint(&adapter);
    let remaining = window.get_question_area_height();
    assert!(
        remaining >= 104.0 && remaining < full_height,
        "remaining = {remaining}, full = {full_height}"
    );
    let click_action = |inset| {
        click(
            &window,
            &adapter,
            window.get_matrix_area_left() + window.get_matrix_area_width() - inset,
            window.get_question_area_top() + window.get_question_area_height() + 32.0,
        );
    };
    click_action(70.0);
    await_pack_transfer(&app, &window);
    paint(&adapter);
    assert!(window.get_pack_transfer_failed());
    assert_eq!(window.get_pack_transfer_message(), problem);
    click_action(22.0);
    paint(&adapter);
    assert!(!window.get_pack_transfer_failed());
    assert_eq!(window.get_question_area_height(), full_height);
}

#[test]
fn pack_import_retries_and_keeps_a_failed_replacement_available() {
    use crate::app::pack_transfer::TransferRequest;
    use std::fs;

    let (directory, app, window, _) = open_profile(Library::default());
    let before = app.store.load().unwrap();
    let path = directory.path().join("import.json");
    app.start_pack_transfer(TransferRequest::Import {
        path: path.clone(),
        animated: false,
    });
    assert!(window.get_pack_transfer_busy());
    window.invoke_go_background();
    assert!(app.main_window.borrow().is_some());
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());
    assert_eq!(app.store.load().unwrap(), before);

    let mut replacement = before.packs[0].clone();
    replacement.name = "Replacement queued for review".to_owned();
    Store::export_pack(&path, &replacement).unwrap();
    window.invoke_retry_pack_transfer();
    await_pack_transfer(&app, &window);
    assert!(!window.get_pack_transfer_failed());
    assert!(window.get_import_pending());
    assert_eq!(app.store.load().unwrap(), before);

    let state = directory.path().join("state.json");
    let backup = directory.path().join("state_backup.json");
    fs::rename(&state, &backup).unwrap();
    fs::create_dir(&state).unwrap();
    window.invoke_confirm_import();
    assert!(window.get_import_pending());
    assert!(window.get_message_is_error());
    assert_eq!(*app.library.borrow(), before);
    fs::remove_dir(&state).unwrap();
    fs::rename(&backup, &state).unwrap();
    window.invoke_confirm_import();
    assert!(!window.get_import_pending());
    assert_eq!(app.store.load().unwrap().packs[0].name, replacement.name);
    assert_eq!(window.get_selected_name().as_str(), replacement.name);
}

#[test]
fn pack_export_retries_the_same_snapshot_at_the_selected_path() {
    use crate::app::pack_transfer::TransferRequest;

    let (directory, app, window, _) = open_profile(Library::default());
    let original = app.store.load().unwrap().packs[0].clone();
    let destination = directory.path().join("export");
    let path = destination.join("pack.json");
    app.start_pack_transfer(TransferRequest::Export {
        path: path.clone(),
        pack: Arc::new(original.clone()),
    });
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());
    window.invoke_select_pack(1);
    std::fs::create_dir(&destination).unwrap();
    window.invoke_retry_pack_transfer();
    await_pack_transfer(&app, &window);
    assert!(!window.get_pack_transfer_failed());
    assert_eq!(Store::read_pack(&path).unwrap(), original);
    assert_eq!(window.get_selected_index(), 1);
    assert!(window.get_message().contains(original.name.as_str()));
    assert!(window.get_message().contains("pack.json"));
}

#[test]
fn export_retry_preserves_a_new_file_and_the_original_snapshot() {
    let (directory, app, window, _) = open_profile(Library::default());
    let before = app.store.load().unwrap();
    let destination = directory.path().join("backup");
    let path = destination.join("pack.json");
    app.export_dialog_selection(path.clone(), before.packs[0].clone());
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());

    window.invoke_select_pack(1);
    std::fs::create_dir(&destination).unwrap();
    Store::export_pack(&path, &before.packs[1]).unwrap();
    let intervening = std::fs::read(&path).unwrap();
    window.invoke_retry_pack_transfer();
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());
    assert_eq!(std::fs::read(&path).unwrap(), intervening);

    std::fs::rename(&path, destination.join("keep.json")).unwrap();
    window.invoke_retry_pack_transfer();
    await_pack_transfer(&app, &window);
    assert!(!window.get_pack_transfer_failed());
    assert_eq!(Store::read_pack(&path).unwrap(), before.packs[0]);
    assert_eq!(window.get_selected_index(), 1);
}

#[test]
fn only_the_exact_dialog_destination_can_replace_an_existing_export() {
    let (directory, app, window, _) = open_profile(Library::default());
    let before = app.store.load().unwrap();
    let path = directory.path().join("backup.json");
    Store::export_pack(&path, &before.packs[1]).unwrap();

    // The dialog did not confirm overwriting the name Try adds ".json" to.
    app.export_dialog_selection(path.with_extension(""), before.packs[0].clone());
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());
    assert_eq!(Store::read_pack(&path).unwrap(), before.packs[1]);

    app.export_dialog_selection(path.clone(), before.packs[0].clone());
    await_pack_transfer(&app, &window);
    assert!(!window.get_pack_transfer_failed());
    assert_eq!(Store::read_pack(&path).unwrap(), before.packs[0]);

    // Even an explicit selection cannot turn the live profile into a pack.
    app.export_dialog_selection(directory.path().join("state.json"), before.packs[0].clone());
    await_pack_transfer(&app, &window);
    assert!(window.get_pack_transfer_failed());
    assert_eq!(app.store.load().unwrap(), before);
}

#[test]
fn quiet_hours_validate_after_editing_and_keep_the_last_saved_range() {
    let mut library = Library::default();
    library.settings.quiet_hours.enabled = true;
    let (_directory, app, window, _) = open_profile(library);
    let original = app.store.load().unwrap().settings.quiet_hours;
    window.set_quiet_start("2".into());
    window.invoke_edit_quiet_range(window.get_quiet_start(), window.get_quiet_end());
    assert!(window.get_quiet_time_error().is_empty());
    assert_eq!(app.store.load().unwrap().settings.quiet_hours, original);
    window.invoke_set_quiet_range(window.get_quiet_start(), window.get_quiet_end());
    assert!(!window.get_quiet_time_error().is_empty());
    app.refresh();
    assert_eq!(window.get_quiet_start(), "2");
    assert!(!window.get_quiet_time_error().is_empty());
    window.set_quiet_start("23:15".into());
    window.invoke_edit_quiet_range(window.get_quiet_start(), window.get_quiet_end());
    assert!(window.get_quiet_time_error().is_empty());
    assert_eq!(
        app.store.load().unwrap().settings.quiet_hours.start_minute,
        23 * 60 + 15
    );
}

#[test]
fn participation_summary_distinguishes_the_library_from_its_active_selection() {
    let mut library = Library::default();
    library.settings.interface_language = r#try::i18n::InterfaceLanguage::Chinese;
    let (_directory, app, window, _adapter) = open_profile(library);
    let mut packs = app.store.load().unwrap().packs;
    let first = packs.remove(0);
    for pack in packs {
        window.invoke_toggle_pack(pack.id.into(), false);
    }
    window.invoke_toggle_all_cards(false);
    assert_eq!(window.get_participation_summary(), "尚未选择练习题");
    assert!(!app.store.load().unwrap().packs.is_empty());
    window.invoke_toggle_card(0, true);
    assert_eq!(window.get_participation_summary(), "已选 1 个包 · 1 道题");
    window.invoke_toggle_pack(first.id.clone().into(), false);
    assert_eq!(window.get_participation_summary(), "尚未选择练习题");
    window.invoke_toggle_pack(first.id.into(), true);
    assert_eq!(window.get_participation_summary(), "已选 1 个包 · 1 道题");
}

#[test]
fn imported_pack_is_visible_even_when_the_sidebar_is_full() {
    use crate::app::pack_transfer::TransferRequest;
    use crate::test_support::paint;

    let mut library = Library::default();
    let mut pack = library.packs[0].clone();
    for i in 0..10 {
        pack.id = format!("extra_{i}");
        library.packs.push(pack.clone());
    }
    let (directory, app, window, adapter) = open_profile(library);
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    paint(&adapter);
    let path = directory.path().join("new.json");
    pack.id = "fresh_pack".into();
    pack.name = format!("Fresh{}pack", "\n".repeat(38));
    Store::export_pack(&path, &pack).unwrap();
    app.start_pack_transfer(TransferRequest::Import {
        path: path.clone(),
        animated: false,
    });
    await_pack_transfer(&app, &window);
    paint(&adapter);
    paint(&adapter);
    assert_eq!(
        app.store.load().unwrap().packs.last().unwrap().name,
        pack.name
    );
    let selected = window.get_selected_index() as usize;
    assert_eq!(
        window.get_packs().row_data(selected).unwrap().name,
        "Fresh pack"
    );
    assert_eq!(window.get_selected_name(), pack.name);
    assert!(window.get_message().contains("Fresh pack"));
    assert!(window.get_question_area_height() > window.get_pack_row_height());
    let row_top = || window.get_pack_list_offset() + selected as f32 * window.get_pack_row_stride();
    let visible = || {
        row_top() >= 0.0
            && row_top() + window.get_pack_row_height() <= window.get_pack_list_height() + 0.5
    };
    assert!(
        visible(),
        "selected {selected} at {}, row height {}, viewport {}, offset {}",
        row_top(),
        window.get_pack_row_height(),
        window.get_pack_list_height(),
        window.get_pack_list_offset()
    );

    // Scroll away, then replace the same pack. The index doesn't change.
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(
                window.get_pack_list_left() + 40.0,
                window.get_pack_list_top() + 40.0,
            ),
            delta_x: 0.0,
            delta_y: 1200.0,
        });
    paint(&adapter);
    assert!(!visible());
    app.start_pack_transfer(TransferRequest::Import {
        path,
        animated: false,
    });
    await_pack_transfer(&app, &window);
    assert!(window.get_import_pending());
    window.invoke_confirm_import();
    paint(&adapter);
    paint(&adapter);
    assert!(!window.get_import_pending());
    assert_eq!(window.get_selected_index() as usize, selected);
    assert!(visible(), "the replacement must reveal the same pack again");
}

#[test]
fn view_mode_gives_complete_equations_the_full_row_and_restores_quiz_columns() {
    use crate::test_support::{click, paint};
    use slint::platform::WindowEvent;

    let mut library = Library::default();
    library.packs[0].cards = vec![
        serde_json::from_value(serde_json::json!({
            "id": "equation",
            "prompt": "1 + 1 = ?",
            "answer": "2"
        }))
        .unwrap(),
    ];
    // A mixed pack still needs a column for standalone answers.
    let equation = library.packs[0].cards[0].clone();
    library.packs[1].cards.push(equation);
    let (_dir, app, window, adapter) = open_profile(library);
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    paint(&adapter);
    let answer_width = window.get_matrix_answer_width();
    let type_width = window.get_matrix_mode_width();
    assert!(answer_width > 0.0 && type_width > 0.0);
    window.invoke_toggle_knowledge_mode();
    paint(&adapter);
    assert_eq!(window.get_cards().row_data(0).unwrap().prompt, "1 + 1 = 2");
    assert_eq!(window.get_matrix_mode_width(), 0.0);
    assert_eq!(window.get_matrix_answer_width(), 0.0);
    window.invoke_select_pack(1);
    paint(&adapter);
    assert!(window.get_matrix_answer_width() > 0.0);
    assert_eq!(window.get_matrix_mode_width(), 0.0);
    let before = app.store.load().unwrap();
    click(
        &window,
        &adapter,
        window.get_matrix_area_left() + window.get_matrix_area_width()
            - 32.0
            - window.get_matrix_answer_width() / 2.0,
        window.get_question_area_top() + 26.0,
    );
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: "x".into() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: "x".into() });
    paint(&adapter);
    assert!(!window.get_quick_dirty());
    assert_eq!(app.store.load().unwrap(), before);
    window.invoke_toggle_knowledge_mode();
    paint(&adapter);
    assert_eq!(window.get_matrix_answer_width(), answer_width);
    assert_eq!(window.get_matrix_mode_width(), type_width);
}

#[test]
fn compact_library_browses_packs_and_saves_the_practice_mode_from_the_footer() {
    use crate::test_support::{click, key, paint};
    use slint::platform::Key;

    let mut library = Library::default();
    for index in 0..10 {
        let mut pack = library.packs[0].clone();
        pack.id = format!("navigation_{index}");
        pack.name = format!("Pack {index}");
        pack.cards.clear();
        library.packs.push(pack);
    }
    let (_directory, app, window, adapter) = open_profile(library);
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    paint(&adapter);
    let original = app.store.load().unwrap();
    let last = original.packs.len() as i32 - 1;
    click(
        &window,
        &adapter,
        window.get_pack_list_left() + 40.0,
        window.get_pack_list_top() + window.get_pack_row_height() / 2.0,
    );
    for (command, expected) in [
        (Key::DownArrow, 1),
        (Key::End, last),
        (Key::UpArrow, last - 1),
    ] {
        key(&window, &adapter, command);
        assert_eq!(window.get_selected_index(), expected);
        assert_eq!(
            window.get_selected_name().as_str(),
            original.packs[expected as usize].name
        );
    }
    // Tabbing through the rows and switches keeps the keyboard target visible
    // without selecting it, including when the window gets shorter.
    adapter.set_size(slint::PhysicalSize::new(880, 820));
    paint(&adapter);
    key(&window, &adapter, Key::Home);
    let target = 8;
    for _ in 0..target {
        key(&window, &adapter, Key::Tab);
        key(&window, &adapter, Key::Tab);
    }
    assert_eq!(window.get_selected_index(), 0);
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    paint(&adapter);
    paint(&adapter);
    let row_bottom = window.get_pack_list_offset()
        + target as f32 * window.get_pack_row_stride()
        + window.get_pack_row_height();
    assert!(row_bottom <= window.get_pack_list_height() + 0.5);
    key(&window, &adapter, Key::Return);
    assert_eq!(window.get_selected_index(), target);
    key(&window, &adapter, Key::End);
    // After jumping offscreen, the first visible row is also from the end of the list.
    click(
        &window,
        &adapter,
        window.get_pack_list_left() + 40.0,
        window.get_pack_list_top() + 20.0,
    );
    assert!(window.get_selected_index() > 0 && window.get_selected_index() < last - 1);
    key(&window, &adapter, Key::Home);
    assert_eq!(window.get_selected_index(), 0);
    assert_eq!(app.store.load().unwrap(), original);

    // At minimum width both mode choices remain exposed in a single control.
    click(
        &window,
        &adapter,
        window.get_question_area_left() + 130.0,
        450.0,
    );
    assert!(window.get_knowledge_only());
    assert!(app.store.load().unwrap().settings.knowledge_only);
    key(&window, &adapter, Key::LeftArrow);
    assert!(!window.get_knowledge_only());
    assert_eq!(app.store.load().unwrap(), original);
}

#[test]
fn selecting_a_pack_preserves_the_quiet_hours_draft() {
    use crate::test_support::{click, paint};

    let library = Library::default();
    let second_pack = library.packs[1].name.clone();
    let (_directory, app, window, adapter) = open_profile(library);
    let saved = app.store.load().unwrap();
    window.set_current_tab(1);
    window.set_quiet_start("22:4".into());
    window.invoke_set_quiet_range(window.get_quiet_start(), window.get_quiet_end());
    let error = window.get_quiet_time_error();
    assert!(!error.is_empty());
    adapter.set_size(slint::PhysicalSize::new(880, 640));
    window.show().unwrap();
    paint(&adapter);

    click(
        &window,
        &adapter,
        window.get_pack_list_left() + 40.0,
        window.get_pack_list_top() + window.get_pack_row_stride() + 20.0,
    );
    assert_eq!(window.get_current_tab(), 0);
    assert_eq!(window.get_selected_index(), 1);
    assert_eq!(window.get_selected_name().as_str(), second_pack);
    assert_eq!(window.get_quiet_start(), "22:4");
    assert_eq!(window.get_quiet_time_error(), error);
    assert_eq!(app.store.load().unwrap(), saved);
}

#[test]
fn card_hints_default_on_for_legacy_profiles_and_remember_both_choices() {
    let mut legacy = serde_json::to_value(Library::default()).unwrap();
    legacy["settings"]
        .as_object_mut()
        .unwrap()
        .remove("show_practice_hints");
    let (_directory, app, window, _) = open_profile(serde_json::from_value(legacy).unwrap());
    assert!(window.get_show_practice_hints());
    let original = app.store.load().unwrap();
    for enabled in [false, true] {
        window.invoke_set_show_practice_hints(enabled);
        let mut expected = original.clone();
        expected.settings.show_practice_hints = enabled;
        assert_eq!(app.store.load().unwrap(), expected);
        assert_eq!(window.get_show_practice_hints(), enabled);
    }
}

#[test]
fn interface_animations_default_on_for_old_profiles_and_save_immediately() {
    let mut legacy = serde_json::to_value(Library::default()).unwrap();
    legacy["settings"]
        .as_object_mut()
        .unwrap()
        .remove("interface_animations");
    let (_directory, app, window, _) = open_profile(serde_json::from_value(legacy).unwrap());
    assert!(window.get_interface_animations());
    window.invoke_set_interface_animations(false);
    assert_eq!(
        window.global::<crate::Theme>().get_motion(),
        crate::MotionPreference::Reduced
    );
    assert!(!window.get_interface_animations());
    assert!(!app.store.load().unwrap().settings.interface_animations);
    window.invoke_set_interface_animations(true);
    assert!(app.store.load().unwrap().settings.interface_animations);
    assert_eq!(
        window.global::<crate::Theme>().get_motion(),
        app.interface_motion()
    );
}

#[test]
fn untouched_card_retains_original_aliases_formulas_and_independent_symbols() {
    let mut library = Library::default();
    let original = serde_json::from_str(
        r#"{"id":"question","prompt":"Tick?","prompt_latex":" x ",
            "answer":"✓","aliases":["ab\ncd"," ✔ "],
            "true_false":{"statement":"A tick is ×.","is_true":false,"correction":"✕"}}"#,
    )
    .unwrap();
    library.packs[0].cards[0] = original;
    let (_directory, app, window, _) = open_profile(library);
    let before = app.store.load().unwrap();
    for mode in [AnswerMode::Input, AnswerMode::TrueFalse] {
        window.invoke_edit_card(0);
        window.invoke_set_editor_answer_mode(mode.index());
        window.invoke_save_editor();
        assert!(
            !window.get_editor_visible(),
            "{}",
            window.get_editor_error()
        );
        let saved = app.store.load().unwrap();
        assert_eq!(saved.packs[0], before.packs[0]);
        assert!(!saved.packs[0].cards[0].accepts("ab"));
    }
}

fn choice_library() -> Library {
    let mut library = Library::default();
    library.packs[0].cards[0] = serde_json::from_str(
        r#"{"id":"question","prompt":"Word","answer":"A","aliases":["first"],
            "distractors":[{"text":"B","latex":" B "},{"text":"C"}]}"#,
    )
    .unwrap();
    library
}

#[test]
fn judgment_save_keeps_the_selected_choice_and_its_formula() {
    let (_directory, app, window, _) = open_profile(choice_library());
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(AnswerMode::MultipleChoice.index());
    window.set_editor_correct_choice(1);
    window.invoke_set_editor_answer_mode(AnswerMode::TrueFalse.index());
    window.invoke_activate_content(4);
    window.set_math_input("Word means B".into());
    window.invoke_edit_math_input(window.get_math_input());
    window.invoke_select_truth(true);
    window.invoke_save_editor();
    assert!(
        !window.get_editor_visible(),
        "{}",
        window.get_editor_error()
    );
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[0];
    assert_eq!(card.answer, "B");
    assert_eq!(card.answer_latex.as_deref(), Some(" B "));
    assert_eq!(card.distractors[0].text, "A");
    assert!(card.aliases.is_empty());
    assert_eq!(card.true_false.as_ref().unwrap().statement, "Word means B");
    assert_eq!(
        saved.card_answer_mode(&saved.packs[0].id, "question"),
        AnswerMode::TrueFalse
    );
}

#[test]
fn input_save_keeps_a_new_false_judgment_and_edits_the_selected_option() {
    let (_directory, app, window, _) = open_profile(choice_library());
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(AnswerMode::MultipleChoice.index());
    window.set_editor_correct_choice(2);
    window.invoke_set_editor_answer_mode(AnswerMode::TrueFalse.index());
    window.invoke_activate_content(4);
    window.set_math_input("Word means B".into());
    window.invoke_edit_math_input(window.get_math_input());
    window.invoke_select_truth(false);
    window.invoke_set_editor_answer_mode(AnswerMode::Input.index());
    window.invoke_activate_content(1);
    assert_eq!(window.get_math_input(), "C");
    window.set_math_input("D".into());
    window.invoke_edit_math_input(window.get_math_input());
    window.invoke_save_editor();
    assert!(
        !window.get_editor_visible(),
        "{}",
        window.get_editor_error()
    );
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[0];
    assert_eq!(card.answer, "D");
    assert!(card.aliases.is_empty());
    assert_eq!(card.distractors[1].text, "A");
    let judgment = card.true_false.as_ref().unwrap();
    assert_eq!(judgment.statement, "Word means B");
    assert!(!judgment.is_true);
    assert_eq!(judgment.correction, "✕");
    assert_eq!(
        saved.card_answer_mode(&saved.packs[0].id, "question"),
        AnswerMode::Input
    );
}

#[test]
fn visiting_judgment_only_persists_a_seeded_statement_after_a_truth_choice() {
    let (_directory, app, window, _) = open_profile(choice_library());
    for choose in [false, true] {
        window.invoke_edit_card(0);
        window.invoke_set_editor_answer_mode(AnswerMode::TrueFalse.index());
        if choose {
            window.invoke_select_truth(false);
        }
        window.invoke_set_editor_answer_mode(AnswerMode::Input.index());
        window.invoke_save_editor();
        assert!(
            !window.get_editor_visible(),
            "{}",
            window.get_editor_error()
        );
        let saved = app.store.load().unwrap();
        let judgment = saved.packs[0].cards[0].true_false.as_ref();
        assert_eq!(
            judgment.map(|item| item.statement.as_str()),
            choose.then_some("Word")
        );
    }
}

#[test]
fn choice_answer_aliases_after_a_failed_save_match_a_direct_save() {
    let mut library = Library::default();
    let cards = ["direct", "retry"].map(|id| {
        serde_json::json!({
            "id": id, "prompt": "Color?", "answer": "red", "aliases": ["crimson"],
            "distractors": [{"text": "green"}, {"text": "yellow"}]
        })
    });
    let pack = KnowledgePack::from_json(
        &serde_json::to_vec(&serde_json::json!({
            "format": "try", "schema_version": 1, "id": "colors", "name": "Colors", "cards": cards
        }))
        .unwrap(),
    )
    .unwrap();
    library.import(pack, false).unwrap();
    let pack_index = library.packs.len() - 1;
    let (_directory, app, window, _) = open_profile(library);
    window.invoke_select_pack(pack_index as i32);
    let edit_field = |index, text: &str| {
        window.invoke_activate_content(index);
        window.set_math_input(text.into());
        window.invoke_edit_math_input(text.into());
    };
    for row in [0, 1] {
        window.invoke_edit_card(row);
        window.invoke_set_editor_answer_mode(AnswerMode::MultipleChoice.index());
        edit_field(1, "blue");
        if row == 1 {
            edit_field(2, "yellow");
            window.invoke_save_editor();
            assert!(window.get_editor_visible());
            assert!(!window.get_editor_error().is_empty());
            let unchanged = &app.store.load().unwrap().packs[pack_index].cards[1];
            assert_eq!(unchanged.answer, "red");
            assert!(unchanged.accepts("crimson"));
            edit_field(2, "green");
        }
        window.invoke_save_editor();
        assert!(
            !window.get_editor_visible(),
            "{}",
            window.get_editor_error()
        );
        let saved = &app.store.load().unwrap().packs[pack_index].cards[row as usize];
        assert_eq!(saved.answer, "blue");
        assert!(saved.accepts("blue"));
        assert!(!saved.accepts("crimson"), "stale alias for row {row}");
    }
}

#[test]
fn editor_persists_each_field_format_and_follows_the_correct_choice() {
    let (_directory, app, window, _) = open_profile(Library::default());
    let before = app.store.load().unwrap();
    let index = before.packs[0].cards.len();
    window.invoke_add_card();
    window.invoke_set_editor_answer_mode(AnswerMode::MultipleChoice.index());
    let edit = |index, value: &str, formula| {
        window.invoke_activate_content(index);
        assert!(!window.get_math_field_formula(), "new field {index}");
        window.invoke_set_content_formula(formula);
        assert_eq!(window.get_math_field_formula(), formula);
        window.set_math_input(value.into());
        window.invoke_edit_math_input(value.into());
    };
    edit(0, "x_i", false);
    edit(1, "std::unique_ptr", false);
    edit(2, "x_i", true);
    edit(3, r"C:\src\main.rs", false);
    window.set_editor_correct_choice(1);
    window.invoke_save_editor();
    assert!(
        !window.get_editor_visible(),
        "{}",
        window.get_editor_error()
    );
    let saved = app.store.load().unwrap();
    let card = &saved.packs[0].cards[index];
    assert_eq!(card.prompt, "x_i");
    assert!(card.prompt_latex.is_none());
    assert!(card.answer_latex.is_some());
    assert!(card.accepts("x_{i}"));
    assert_eq!(card.distractors[0].text, "std::unique_ptr");
    assert_eq!(card.distractors[1].text, r"C:\src\main.rs");
    assert!(card.distractors.iter().all(|choice| choice.latex.is_none()));

    window.invoke_edit_card(index as i32);
    window.invoke_activate_content(1);
    assert!(window.get_math_field_formula());
    window.invoke_set_content_formula(false);
    assert!(!window.get_math_field_formula());
    window.invoke_cancel_editor();
    assert_eq!(app.store.load().unwrap(), saved);
}

#[test]
fn practice_time_changes_preserve_quiet_hours_edits_and_reject_invalid_values() {
    let (_directory, app, window, _) = open_profile(Library::default());
    let original = app.store.load().unwrap();
    window.set_quiet_start("22:4".into());
    window.invoke_set_quiet_range(window.get_quiet_start(), window.get_quiet_end());
    assert!(!window.get_quiet_time_error().is_empty());
    window.invoke_set_feedback(4);
    window.invoke_set_knowledge_duration(17);
    window.invoke_set_interval(42);
    assert_eq!(window.get_interval_minutes(), 42);
    assert_eq!(window.get_feedback_seconds(), 4);
    assert_eq!(window.get_knowledge_seconds(), 17);
    assert_eq!(window.get_quiet_start(), "22:4");
    assert!(!window.get_quiet_time_error().is_empty());
    let mut expected = original;
    expected.settings.interval_minutes = 42;
    expected.settings.feedback_seconds = 4;
    expected.settings.knowledge_seconds = 17;
    assert_eq!(app.store.load().unwrap(), expected);

    window.invoke_set_feedback(61);
    assert!(window.get_message_is_error());
    assert_eq!(window.get_feedback_seconds(), 4);
    assert_eq!(window.get_quiet_start(), "22:4");
    assert_eq!(*app.library.borrow(), expected);
    assert_eq!(app.store.load().unwrap(), expected);

    app.close_main();
    app.reminder_timer.stop();
    app.set_feedback(5);
    app.set_knowledge_duration(18);
    assert!(!app.reminder_timer.running());
    app.set_interval(43);
    assert!(app.reminder_timer.running());
}
