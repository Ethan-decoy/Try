//! Drafts can remain in settings while an editor, tray command or update is active.
use super::*;
use crate::test_support::{key, paint};
use slint::platform::{Key, WindowEvent};
use std::os::windows::fs::OpenOptionsExt;

fn enabled_library() -> Library {
    let mut library = Library::default();
    library.settings.quiet_hours.enabled = true;
    library
}

fn edit_start(window: &MainWindow, text: &str) {
    window.set_quiet_start(text.into());
    window.invoke_edit_quiet_range(window.get_quiet_start(), window.get_quiet_end());
}

fn block_save(app: &App) -> std::fs::File {
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(app.store.directory().join("state.json"))
        .unwrap()
}

#[test]
fn tray_quit_finds_a_hidden_draft_and_returns_to_the_invalid_range() {
    let (_dir, app, window, adapter) = open_profile(enabled_library());
    adapter.set_size(slint::PhysicalSize::new(880, 640));
    window.show().unwrap();
    let before = app.store.load().unwrap();
    window.set_current_tab(1);
    edit_start(&window, "22:4");
    assert!(window.get_quiet_time_dirty());
    window.set_settings_section(2);
    window.set_current_tab(0);
    assert!(app.has_pending_update_edits());
    app.tray.invoke_quit_app();
    paint(&adapter);
    assert!(matches!(app.pending_leave.get(), Some(LeaveAction::Quit)));
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_some());
    assert!(!window.get_leave_pending());
    assert_eq!(window.get_current_tab(), 1);
    assert_eq!(window.get_settings_section(), 0);
    assert_eq!(window.get_quiet_start(), "22:4");
    assert!(!window.get_quiet_time_error().is_empty());
    assert_eq!(app.store.load().unwrap(), before);

    edit_start(&window, "22:45");
    assert!(!window.get_quiet_time_dirty());
    assert!(!app.has_pending_update_edits());
    assert_eq!(
        app.store.load().unwrap().settings.quiet_hours.start_minute,
        22 * 60 + 45
    );
    window.invoke_go_background();
    assert!(app.main_window.borrow().is_none());
}

#[test]
fn completed_time_conflicts_follow_the_language_without_losing_the_draft() {
    let (_dir, app, window, _) = open_profile(enabled_library());
    window.invoke_choose_language(1);
    let saved = app.store.load().unwrap().settings.quiet_hours;
    edit_start(&window, "08:0");
    assert!(window.get_quiet_time_error().is_empty());
    edit_start(&window, "08:00");
    assert!(!window.get_quiet_time_error().is_empty());
    window.invoke_choose_language(2);
    assert_eq!(window.get_quiet_start(), "08:00");
    assert!(window.get_quiet_time_dirty());
    assert_eq!(
        window.get_quiet_time_error(),
        "Quiet hours must have different start and end times."
    );
    assert_eq!(app.store.load().unwrap().settings.quiet_hours, saved);
}

#[test]
fn failed_leave_focuses_the_invalid_end_and_escape_restores_only_unsaved_times() {
    let (_dir, app, window, adapter) = open_profile(enabled_library());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.set_current_tab(1);
    edit_start(&window, "20:15");
    let saved = app.store.load().unwrap();
    let summary = window.get_quiet_summary();
    assert!(summary.contains("20:15"));
    window.set_quiet_end("07:6".into());
    window.invoke_edit_quiet_range(window.get_quiet_start(), window.get_quiet_end());
    window.set_settings_section(2);
    window.set_current_tab(0);
    window.invoke_go_background();
    paint(&adapter);
    window.invoke_save_and_leave();
    paint(&adapter);
    assert_eq!(window.get_current_tab(), 1);
    assert_eq!(window.get_quiet_summary(), summary);
    assert!(!window.get_quiet_time_error().is_empty());

    key(&window, &adapter, Key::End);
    key(&window, &adapter, Key::Backspace);
    assert_eq!(window.get_quiet_end(), "07:");
    window.invoke_go_background();
    paint(&adapter);
    assert!(window.get_leave_pending());
    key(&window, &adapter, Key::Escape);
    assert!(!window.get_leave_pending());
    // Holding Escape must not both close the dialog and discard the draft.
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressRepeated {
            text: Key::Escape.into(),
        });
    paint(&adapter);
    assert_eq!(window.get_quiet_end(), "07:");
    key(&window, &adapter, Key::Escape);
    assert_eq!(window.get_quiet_start(), "20:15");
    assert_eq!(window.get_quiet_end(), "08:00");
    assert!(window.get_quiet_time_error().is_empty());
    assert!(!window.get_quiet_time_dirty());
    assert!(!app.has_pending_update_edits());
    assert_eq!(app.store.load().unwrap(), saved);
}

#[test]
fn a_failed_custom_pause_keeps_its_value_for_retry_and_preserves_other_drafts() {
    let (_dir, app, window, adapter) = open_profile(enabled_library());
    adapter.set_size(slint::PhysicalSize::new(880, 640));
    window.show().unwrap();
    window.set_current_tab(1);
    edit_start(&window, "23:");
    paint(&adapter);
    let lock = block_save(&app);
    window.invoke_show_pause_details();
    paint(&adapter);
    key(&window, &adapter, Key::DownArrow);
    key(&window, &adapter, Key::Return);
    assert_eq!(window.get_pause_minutes(), 0);
    assert!(window.get_message_is_error());
    assert!(window.get_quiet_time_dirty());
    drop(lock);
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressRepeated {
            text: Key::Return.into(),
        });
    paint(&adapter);
    assert_eq!(window.get_pause_minutes(), 0);
    key(&window, &adapter, Key::Return);
    assert_eq!(window.get_pause_minutes(), 179);
    assert!(!window.get_message_is_error());
    assert_eq!(window.get_quiet_start(), "23:");
    assert!(window.get_quiet_time_dirty());
}

#[test]
fn rejected_time_edits_retry_on_enter_but_not_when_tabbing_to_revert() {
    let (_dir, app, window, adapter) = open_profile(enabled_library());
    adapter.set_size(slint::PhysicalSize::new(720, 480));
    window.show().unwrap();
    window.set_current_tab(1);
    paint(&adapter);
    window.invoke_focus_quiet_range(false);
    paint(&adapter);
    let saved = app.store.load().unwrap();
    let lock = block_save(&app);
    edit_start(&window, "23:30");
    paint(&adapter);
    assert!(!window.get_quiet_time_error().is_empty());
    assert!(window.get_message().is_empty());
    drop(lock);

    key(&window, &adapter, Key::Tab);
    key(&window, &adapter, Key::Tab);
    assert!(window.get_quiet_time_dirty());
    assert_eq!(app.store.load().unwrap(), saved);
    key(&window, &adapter, Key::Return);
    assert!(!window.get_quiet_time_dirty());
    assert_eq!(window.get_quiet_start(), "22:00");
    assert_eq!(app.store.load().unwrap(), saved);

    let lock = block_save(&app);
    edit_start(&window, "23:30");
    assert!(window.get_quiet_time_dirty());
    drop(lock);
    key(&window, &adapter, Key::Return);
    assert!(!window.get_quiet_time_dirty());
    assert!(window.get_quiet_time_error().is_empty());
    assert_eq!(
        app.store.load().unwrap().settings.quiet_hours.start_minute,
        23 * 60 + 30
    );
}

#[test]
fn save_and_leave_retries_a_failed_range_without_creating_a_blank_card() {
    let (_dir, app, window, _) = open_profile(enabled_library());
    let before = app.store.load().unwrap();
    let lock = block_save(&app);
    edit_start(&window, "23:15");
    assert!(window.get_quiet_time_dirty());
    assert!(!window.get_quiet_time_error().is_empty());
    window.invoke_go_background();
    assert!(window.get_leave_pending());
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_some());
    assert!(app.has_pending_update_edits());
    assert_eq!(window.get_quiet_start(), "23:15");
    drop(lock);
    assert_eq!(app.store.load().unwrap(), before);
    window.invoke_add_card();
    assert!(window.get_editor_visible());
    window.invoke_go_background();
    window.invoke_save_and_leave();
    assert!(app.main_window.borrow().is_none());
    let saved = app.store.load().unwrap();
    assert_eq!(saved.packs, before.packs);
    assert_eq!(saved.settings.quiet_hours.start_minute, 23 * 60 + 15);
}

#[test]
fn judgment_confirmation_resumes_into_quiet_hours_validation() {
    let mut library = enabled_library();
    library.packs[0].cards[0] = serde_json::from_value(serde_json::json!({
        "id":"linked", "prompt":"Test?", "answer":"✓",
        "true_false":{"statement":"Test?", "is_true":true, "correction":"✓"}
    }))
    .unwrap();
    let (_dir, app, window, _) = open_profile(library);
    let before = app.store.load().unwrap();
    edit_start(&window, "2");
    window.invoke_edit_card(0);
    window.invoke_set_editor_answer_mode(2);
    window.invoke_select_truth(false);
    window.invoke_go_background();
    window.invoke_save_and_leave();
    assert!(!window.get_judgment_confirmation().is_empty());
    assert_eq!(app.store.load().unwrap(), before);
    window.invoke_resolve_judgment(1);
    assert!(app.main_window.borrow().is_some());
    assert!(!window.get_editor_visible());
    assert_eq!(window.get_current_tab(), 1);
    assert_eq!(window.get_quiet_start(), "2");
    assert!(window.get_quiet_time_dirty());
    assert!(app.has_pending_update_edits());
    window.invoke_go_background();
    window.invoke_cancel_leave();
    assert_eq!(window.get_quiet_start(), "2");
    window.invoke_go_background();
    window.invoke_discard_and_leave();
    assert!(app.main_window.borrow().is_none());
    assert!(!app.has_pending_update_edits());
    let saved = app.store.load().unwrap();
    assert_eq!(saved.packs[0].cards[0].answer, "✕");
    assert_eq!(saved.settings.quiet_hours, before.settings.quiet_hours);
}

#[test]
fn a_failed_toggle_does_not_create_an_invisible_text_draft() {
    let (_dir, app, window, _) = open_profile(Library::default());
    let lock = block_save(&app);
    window.invoke_set_quiet_enabled(true);
    assert!(window.get_message_is_error());
    assert!(!window.get_quiet_hours_enabled());
    assert!(!window.get_quiet_time_dirty());
    assert!(!app.has_pending_update_edits());
    drop(lock);
    window.invoke_set_quiet_enabled(true);
    edit_start(&window, "22:");
    assert!(app.has_pending_update_edits());
    window.invoke_set_quiet_enabled(false);
    assert!(!window.get_quiet_time_dirty());
    assert!(!app.has_pending_update_edits());
}

#[cfg(feature = "native_checks")]
#[test]
fn correcting_the_last_range_wakes_a_ready_update() {
    let (dir, app, window, adapter) = open_profile(enabled_library());
    adapter.set_size(slint::PhysicalSize::new(880, 640));
    window.show().unwrap();
    window.set_current_tab(1);
    edit_start(&window, "2");
    paint(&adapter);
    *app.update_transfer.lock().unwrap() =
        UpdateTransfer::Ready(r#try::updater::ui_fixture(dir.path()).unwrap());
    app.restart_after_update();
    assert!(app.restart_update.borrow().is_none());
    assert!(app.main_window.borrow().is_some());
    edit_start(&window, "23:00");
    // Flush Slint's changed handler and the deferred restart, never launching
    // the helper. The fixture owns a temporary, non-executable payload.
    for _ in 0..4 {
        slint::platform::update_timers_and_animations();
    }
    assert!(app.take_restart_update().is_some());
    assert_eq!(
        app.store.load().unwrap().settings.quiet_hours.start_minute,
        23 * 60
    );
}
