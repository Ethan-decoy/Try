//! Card context actions exercised without native windows or input.
mod support;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel, SharedPixelBuffer};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use support::{click, key, paint, software_window};

slint::include_modules!();

fn save_preview(name: &str, pixels: &SharedPixelBuffer<Rgb8Pixel>) {
    let Some(directory) = std::env::var_os("TRY_UI_PREVIEW_DIR") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory);
    std::fs::create_dir_all(&directory).unwrap();
    let bytes = pixels
        .as_slice()
        .iter()
        .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
        .collect();
    image::RgbImage::from_raw(pixels.width(), pixels.height(), bytes)
        .unwrap()
        .save(directory.join(format!("{name}.png")))
        .unwrap();
}

fn right_click(
    card: &PracticeWindow,
    adapter: &slint::platform::software_renderer::MinimalSoftwareWindow,
    x: f32,
    y: f32,
) {
    let position = LogicalPosition::new(x, y);
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Right,
        },
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Right,
        },
    ] {
        card.window().dispatch_event(event);
    }
    paint(adapter);
}

#[test]
fn right_click_menu_routes_commands_once_and_escape_keeps_the_card() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_prompt("Recall".into());
    card.set_standard_answer("Answer".into());
    card.set_answer_text("draft".into());
    let actions = Rc::new(RefCell::new(Vec::new()));
    let received = actions.clone();
    card.on_practice_action(move |action, minutes| received.borrow_mut().push((action, minutes)));
    let dismissals = Rc::new(Cell::new(0));
    let count = dismissals.clone();
    card.on_dismiss(move || count.set(count.get() + 1));
    let submissions = Rc::new(Cell::new(0));
    let count = submissions.clone();
    card.on_submit_answer(move |_| count.set(count.get() + 1));
    let menu_states = Rc::new(RefCell::new(Vec::new()));
    let received = menu_states.clone();
    card.on_context_menu_changed(move |opened| received.borrow_mut().push(opened));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    let before_menu = paint(&adapter);

    right_click(&card, &adapter, 8.0, 8.0);
    assert!(
        card.get_context_menu_open(),
        "A right click on the card opens its menu"
    );
    let main_menu = paint(&adapter);
    let border_x = (card.get_context_menu_left() + card.get_context_menu_width() / 2.0) as usize;
    let border_y = card.get_context_menu_top() as usize;
    let border_pixel = border_y * main_menu.width() as usize + border_x;
    assert_ne!(
        main_menu.as_slice()[border_pixel],
        before_menu.as_slice()[border_pixel],
        "The rendered popup starts at the reported anchor, including the window edge inset"
    );
    save_preview("practice_menu_dark", &main_menu);
    key(&card, &adapter, Key::Escape);
    assert!(!card.get_context_menu_open());
    assert_eq!(card.get_answer_text(), "draft");
    assert_eq!(dismissals.get(), 0);
    assert_eq!(submissions.get(), 0);
    assert!(menu_states.borrow().starts_with(&[true, false]));

    card.invoke_focus_answer();
    key(&card, &adapter, Key::Menu);
    assert!(card.get_context_menu_open());
    key(&card, &adapter, Key::Return);
    assert_eq!(&*actions.borrow(), &[(PracticeAction::ExcludeQuestion, 0)]);

    card.invoke_open_context_menu(312.0, 280.0);
    paint(&adapter);
    click(
        &card,
        &adapter,
        card.get_context_menu_left() + 20.0,
        card.get_context_menu_top() + 53.0,
    );
    save_preview("practice_pause_menu_dark", &paint(&adapter));
    assert!(card.get_context_menu_height() > 150.0);
    assert!(card.get_context_menu_left() >= 0.0 && card.get_context_menu_top() >= 0.0);
    assert!(card.get_context_menu_left() + card.get_context_menu_width() <= 320.0);
    assert!(
        card.get_context_menu_top() + card.get_context_menu_height()
            <= card.window().size().height as f32
    );
    key(&card, &adapter, Key::DownArrow);
    key(&card, &adapter, Key::Return);
    assert_eq!(
        &*actions.borrow(),
        &[
            (PracticeAction::ExcludeQuestion, 0),
            (PracticeAction::Pause, 60)
        ]
    );

    card.invoke_open_context_menu(312.0, 280.0);
    paint(&adapter);
    key(&card, &adapter, Key::DownArrow);
    key(&card, &adapter, Key::Return);
    key(&card, &adapter, Key::End);
    key(&card, &adapter, Key::Return);
    assert_eq!(
        actions.borrow().last(),
        Some(&(PracticeAction::CustomPause, 0))
    );

    card.set_feedback(2);
    card.invoke_open_context_menu(300.0, 278.0);
    paint(&adapter);
    key(&card, &adapter, Key::Escape);
    assert_eq!(
        dismissals.get(),
        0,
        "Closing the menu does not acknowledge a wrong answer"
    );
    card.invoke_open_context_menu(300.0, 278.0);
    paint(&adapter);
    click(
        &card,
        &adapter,
        card.get_context_menu_left() + 20.0,
        card.get_context_menu_top() + 126.0,
    );
    assert_eq!(
        &*actions.borrow(),
        &[
            (PracticeAction::ExcludeQuestion, 0),
            (PracticeAction::Pause, 60),
            (PracticeAction::CustomPause, 0),
            (PracticeAction::RecordProblem, 0)
        ]
    );
    assert!(
        card.get_context_menu_open(),
        "The save result remains visible in the menu"
    );
    card.set_problem_record_error("disk unavailable".into());
    card.set_problem_record_status(ProblemRecordStatus::Failed);
    key(&card, &adapter, Key::End);
    key(&card, &adapter, Key::Return);
    assert_eq!(
        actions.borrow().len(),
        5,
        "A failed local save can be retried"
    );
    card.set_problem_record_status(ProblemRecordStatus::Saved);
    save_preview("practice_problem_recorded_dark", &paint(&adapter));
    key(&card, &adapter, Key::Return);
    assert_eq!(
        actions.borrow().len(),
        5,
        "A completed save ignores repeated activation"
    );
    key(&card, &adapter, Key::Escape);
    assert_eq!(
        dismissals.get(),
        0,
        "Recording a problem does not acknowledge incorrect feedback"
    );
    assert_eq!(
        submissions.get(),
        0,
        "Management commands are not answer submissions"
    );

    card.set_knowledge_only(true);
    card.set_feedback(0);
    card.set_dark_theme(false);
    card.invoke_open_context_menu(300.0, 278.0);
    paint(&adapter);
    assert_eq!(card.get_problem_record_status(), ProblemRecordStatus::Idle);
    assert!(card.get_context_menu_open());
    save_preview("practice_menu_light", &paint(&adapter));
    key(&card, &adapter, Key::Escape);
    assert_eq!(dismissals.get(), 0);
    card.invoke_open_context_menu(300.0, 278.0);
    paint(&adapter);
    key(&card, &adapter, Key::Tab);
    key(&card, &adapter, Key::Return);
    assert!(card.get_context_menu_open());
    assert!(card.get_context_menu_height() > 150.0);
    key(&card, &adapter, Key::Escape);
    assert_eq!(actions.borrow().len(), 5);

    card.invoke_open_context_menu(300.0, 278.0);
    paint(&adapter);
    click(
        &card,
        &adapter,
        card.get_context_menu_left() + 24.0,
        card.get_context_menu_top() + 85.0,
    );
    assert!(!card.get_context_menu_open());
    assert_eq!(
        &actions.borrow()[5..],
        &[(PracticeAction::ToggleCardLock, 0)]
    );

    card.set_card_locked(true);
    card.invoke_open_context_menu(300.0, 278.0);
    paint(&adapter);
    key(&card, &adapter, Key::End);
    key(&card, &adapter, Key::UpArrow);
    key(&card, &adapter, Key::Return);
    assert!(!card.get_context_menu_open());
    assert_eq!(
        &actions.borrow()[5..],
        &[
            (PracticeAction::ToggleCardLock, 0),
            (PracticeAction::ToggleCardLock, 0)
        ]
    );
    assert_eq!(card.get_answer_text(), "draft");
    card.hide().unwrap();
}

#[test]
fn held_keys_cannot_activate_a_new_menu_or_an_unrelated_choice() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_prompt("True?".into());
    card.set_answer_mode(2);
    card.set_options(slint::ModelRc::new(slint::VecModel::from(vec![
        AnswerOption {
            label: "True".into(),
            ..Default::default()
        },
        AnswerOption {
            label: "False".into(),
            ..Default::default()
        },
    ])));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let received = actions.clone();
    card.on_practice_action(move |action, _| received.borrow_mut().push(action));
    let choice = Rc::new(Cell::new(None));
    let selected = choice.clone();
    card.on_choose_answer(move |index| selected.set(Some(index)));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.invoke_focus_practice();
    let repeat = |key: Key| {
        card.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: key.into() });
        paint(&adapter);
    };
    key(&card, &adapter, Key::Menu);
    repeat(Key::Return);
    repeat(Key::Space);
    assert!(
        actions.borrow().is_empty(),
        "Holding a key must not disable this question"
    );
    assert!(card.get_context_menu_open());
    key(&card, &adapter, Key::DownArrow);
    key(&card, &adapter, Key::Return);
    let pause_menu_height = card.get_context_menu_height();
    repeat(Key::Return);
    assert_eq!(card.get_context_menu_height(), pause_menu_height);
    key(&card, &adapter, Key::Escape);
    key(&card, &adapter, Key::Tab);
    repeat(Key::Space);
    assert_eq!(choice.get(), None);
    key(&card, &adapter, Key::Space);
    assert_eq!(choice.get(), Some(0));
    card.hide().unwrap();
}

#[test]
fn hovering_answer_type_opens_choices_and_protects_the_draft() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_prompt("hesitate".into());
    card.set_choice_available(true);
    let actions = Rc::new(RefCell::new(Vec::new()));
    let received = actions.clone();
    card.on_practice_action(move |action, value| received.borrow_mut().push((action, value)));
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    paint(&adapter);
    let click_row = |offset| {
        click(
            &card,
            &adapter,
            card.get_context_menu_left() + 22.0,
            card.get_context_menu_top() + offset,
        );
    };
    let move_to_row = |offset| {
        card.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(
                card.get_context_menu_left() + 22.0,
                card.get_context_menu_top() + offset,
            ),
        });
        paint(&adapter);
    };
    let wait_for_hover = || {
        std::thread::sleep(Duration::from_millis(260));
        paint(&adapter);
    };
    let hover_types = || {
        let top = card.get_context_menu_top();
        move_to_row(117.0);
        wait_for_hover();
        assert!(card.get_context_menu_open());
        assert_eq!(card.get_context_menu_height(), 139.0);
        assert_eq!(card.get_context_menu_top(), top);
    };

    right_click(&card, &adapter, 312.0, 280.0);
    move_to_row(117.0);
    move_to_row(85.0);
    wait_for_hover();
    assert_eq!(
        card.get_context_menu_height(),
        179.0,
        "Moving away cancels hover"
    );
    hover_types();
    assert!(actions.borrow().is_empty(), "Hover never selects a type");
    key(&card, &adapter, Key::LeftArrow);
    wait_for_hover();
    assert_eq!(
        card.get_context_menu_height(),
        179.0,
        "Back returns to the actions"
    );
    key(&card, &adapter, Key::RightArrow);
    assert_eq!(
        card.get_context_menu_height(),
        139.0,
        "Keyboard can still open the submenu"
    );
    save_preview("practice_answer_types", &paint(&adapter));
    click_row(118.0);
    assert!(card.get_context_menu_open());
    assert!(actions.borrow().is_empty(), "Judgment lacks a statement");
    click_row(54.0);
    assert!(!card.get_context_menu_open());
    assert!(
        actions.borrow().is_empty(),
        "The current type needs no write"
    );

    card.set_answer_text("draft".into());
    right_click(&card, &adapter, 312.0, 280.0);
    hover_types();
    click_row(86.0);
    assert_eq!(card.get_context_menu_height(), 120.0);
    assert!(actions.borrow().is_empty());
    key(&card, &adapter, Key::Return);
    assert!(!card.get_context_menu_open());
    assert_eq!(card.get_answer_text(), "draft");
    assert!(
        actions.borrow().is_empty(),
        "Enter defaults to keeping the draft"
    );

    right_click(&card, &adapter, 312.0, 280.0);
    hover_types();
    click_row(86.0);
    key(&card, &adapter, Key::DownArrow);
    key(&card, &adapter, Key::Return);
    assert!(!card.get_context_menu_open());
    assert_eq!(&*actions.borrow(), &[(PracticeAction::SetAnswerMode, 1)]);
    card.hide().unwrap();
}

#[test]
fn excluding_a_card_persists_and_keeps_content_and_other_participation() {
    use r#try::{
        knowledge::AnswerMode,
        learning::{Learner, Origin},
        learning_store::LearningStore,
        practice,
        storage::Store,
    };
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path().join("data")).unwrap();
    let mut library = store.load().unwrap();
    let mut learner = Learner::new(&store);
    let now = chrono::Utc::now().timestamp();
    let question = learner
        .choose(&library, None, now, &mut rand::rng())
        .unwrap()
        .unwrap();
    let target = question.key.card_id.clone();
    let pack_id = question.key.pack_id.clone();
    let token = learner
        .presented(&question, AnswerMode::Input, now, Origin::Manual)
        .unwrap();
    learner.answer(&library, &token, true, now + 1).unwrap();
    let learning_store = LearningStore::new(&store);
    let progress = learning_store.load().unwrap();
    let original_content = serde_json::to_value(&library.packs).unwrap();
    let count = library.enabled_card_count();
    library.set_card_enabled(&pack_id, &target, false).unwrap();
    store.save(&library).unwrap();
    learner.reconcile(&library).unwrap();
    assert_eq!(learning_store.load().unwrap(), progress);
    let mut restored = store.load().unwrap();
    assert_eq!(
        serde_json::to_value(&restored.packs).unwrap(),
        original_content
    );
    assert_eq!(restored.enabled_card_count(), count - 1);
    assert!(
        !restored
            .participating_cards()
            .any(|(pack, card)| pack.id == pack_id && card.id.as_deref() == Some(&target))
    );
    for _ in 0..30 {
        let question = practice::select_question(&restored, None, &mut rand::rng()).unwrap();
        assert!(question.key.pack_id != pack_id || question.key.card_id != target);
    }
    restored.set_card_enabled(&pack_id, &target, true).unwrap();
    store.save(&restored).unwrap();
    assert_eq!(store.load().unwrap().enabled_card_count(), count);
}
