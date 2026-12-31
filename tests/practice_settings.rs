//! Exercise practice settings and their card presentation with a software window.
mod support;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PlatformError, WindowAdapter};
use slint::private_unstable_api::re_exports::{
    AccessibleRole, AccessibleStringProperty, ItemRc, WindowInner,
};
use slint::{ComponentHandle, ModelRc, PhysicalSize, Rgb8Pixel, SharedPixelBuffer, VecModel};
use std::ops::ControlFlow;
use std::time::Duration;
use std::{cell::Cell, rc::Rc};
use support::{click, key, paint, software_window};

slint::include_modules!();

fn options(values: &[&str]) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        values
            .iter()
            .map(|value| (*value).into())
            .collect::<Vec<_>>(),
    ))
}

fn save_preview(name: &str, pixels: &SharedPixelBuffer<Rgb8Pixel>) {
    if let Some(directory) = std::env::var_os("TRY_UI_PREVIEW_DIR") {
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        image::save_buffer(
            directory.join(format!("{name}.png")),
            pixels.as_bytes(),
            pixels.width(),
            pixels.height(),
            image::ColorType::Rgb8,
        )
        .unwrap();
    }
}

fn footer_has_text(card: &PracticeWindow, pixels: &SharedPixelBuffer<Rgb8Pixel>) -> bool {
    let width = pixels.width() as usize;
    pixels
        .as_slice()
        .chunks_exact(width)
        .skip(card.get_answer_footer_top().ceil() as usize + 2)
        // Sample within the text column. The rounded frame also changes pixels near the corners.
        .any(|row| {
            row[width / 4..3 * width / 4]
                .windows(2)
                .any(|pair| pair[0] != pair[1])
        })
}

fn timed_window() -> (Rc<MinimalSoftwareWindow>, Rc<Cell<u64>>) {
    struct Clock {
        window: Rc<MinimalSoftwareWindow>,
        elapsed_ms: Rc<Cell<u64>>,
    }
    impl Platform for Clock {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.window.clone())
        }
        fn duration_since_start(&self) -> Duration {
            Duration::from_millis(self.elapsed_ms.get())
        }
    }

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let elapsed_ms = Rc::new(Cell::new(1000));
    slint::platform::set_platform(Box::new(Clock {
        window: window.clone(),
        elapsed_ms: elapsed_ms.clone(),
    }))
    .unwrap();
    (window, elapsed_ms)
}

#[test]
fn editor_field_expands_on_pointer_input_and_keeps_history_tools_in_formula_mode() {
    use slint::platform::WindowEvent;

    let (adapter, elapsed_ms) = timed_window();
    let main = MainWindow::new().unwrap();
    let theme = main.global::<Theme>();
    theme.set_motion(MotionPreference::Full);
    main.set_editor_visible(true);
    main.set_editor_title("新增题目".into());
    main.set_editor_fields(ModelRc::new(VecModel::from(vec![
        AnswerOption::default();
        6
    ])));
    main.set_math_text_mode(true);
    main.set_math_can_undo(true);
    main.set_math_can_redo(true);
    let weak = main.as_weak();
    main.on_activate_content(move |index| weak.upgrade().unwrap().set_math_active_field(index));
    let weak = main.as_weak();
    main.on_set_content_formula(move |formula| {
        let main = weak.upgrade().unwrap();
        main.set_math_field_formula(formula);
        main.set_math_has_formula(formula);
        main.set_math_text_mode(!formula);
    });
    let actions = Rc::new(Cell::new(0));
    let count = actions.clone();
    main.on_math_tool(move |command| {
        assert_eq!(command, "clear");
        count.set(count.get() + 1);
    });
    let count = actions.clone();
    main.on_undo_math(move |_| count.set(count.get() + 1));
    main.show().unwrap();
    main.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    adapter.set_size(PhysicalSize::new(880, 640));
    paint(&adapter);

    // The padding below the image toolbar exposes the left edge of the field.
    let color = theme.get_soft().to_argb_u8();
    let x = main.get_question_area_left().round() as usize + 8;
    let first_field = || {
        let pixels = paint(&adapter);
        let stride = pixels.width() as usize;
        let limit = pixels.height() as usize;
        let is_field = |y: usize| {
            let p = pixels.as_slice()[y * stride + x];
            (p.r, p.g, p.b) == (color.red, color.green, color.blue)
        };
        let y = (main.get_question_area_top().ceil() as usize..limit - 40)
            .find(|&y| (y..y + 40).all(is_field))
            .unwrap();
        (y, (y..limit).take_while(|&y| is_field(y)).count())
    };
    let (top, compact) = first_field();
    click(&main, &adapter, x as f32 + 22.0, top as f32 + 20.0);
    assert_eq!(main.get_math_active_field(), 0);
    assert!(first_field().1.abs_diff(compact) <= 1);
    elapsed_ms.set(1045);
    let intermediate = first_field().1;
    elapsed_ms.set(1230);
    let (top, text_height) = first_field();
    assert!(compact < intermediate && intermediate < text_height);
    assert!(text_height < 100, "a plain input has room for its field");
    save_preview("editor_field_text", &paint(&adapter));

    let right = 880.0 - 24.0 - 12.0;
    let click_history = |top: usize| {
        for offset in [100.0, 64.0, 28.0] {
            click(&main, &adapter, right - offset, top as f32 + 28.0);
        }
    };
    click_history(top);
    assert_eq!(actions.get(), 0);

    click(&main, &adapter, right - 34.0, top as f32 - 20.0);
    assert!(main.get_math_field_formula());
    assert!(first_field().1.abs_diff(text_height) <= 1);
    elapsed_ms.set(1460);
    let (top, formula_height) = first_field();
    assert!(formula_height > text_height + 100);
    save_preview("editor_field_formula", &paint(&adapter));
    click_history(top);
    assert_eq!(actions.get(), 3);

    theme.set_motion(MotionPreference::Reduced);
    paint(&adapter);
    click(&main, &adapter, right - 101.0, top as f32 - 20.0);
    assert!(!main.get_math_field_formula());
    assert_eq!(first_field().1, text_height);
    theme.set_motion(MotionPreference::Full);
    main.set_math_active_field(-1);
    paint(&adapter);
    main.invoke_restore_draft_focus();
    paint(&adapter);
    key(&main, &adapter, Key::Return);
    assert_eq!(main.get_math_active_field(), 0);
    assert_eq!(first_field().1, text_height);
}

#[test]
fn image_picker_keeps_its_vertical_bounds_across_editor_modes() {
    use slint::LogicalPosition;
    use slint::platform::{PointerEventButton, WindowEvent};

    let adapter = software_window();
    let main = MainWindow::new().unwrap();
    main.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.25 });
    main.global::<WindowFrame>().set_enabled(true);
    main.set_editor_visible(true);
    main.set_editor_title("新增题目".into());
    main.set_editor_fields(ModelRc::new(VecModel::from(vec![
        AnswerOption::default();
        6
    ])));
    let picked = Rc::new(Cell::new(false));
    let signaled = picked.clone();
    main.on_choose_question_image(move || signaled.set(true));
    main.show().unwrap();
    adapter.set_size(PhysicalSize::new(1100, 842));

    let mut bounds = Vec::new();
    for (mode, name) in ["fill", "choice", "judgment"].into_iter().enumerate() {
        main.set_editor_answer_mode(mode as i32);
        save_preview(&format!("image_picker_{name}"), &paint(&adapter));
        let x = main.get_question_area_left() + 32.0;
        let top = main.get_question_area_top().ceil() as i32;
        let bottom = top + main.get_question_area_height().floor() as i32;
        // Measure the actual hit area in logical pixels.
        let active_rows = (top..bottom)
            .filter(|&y| {
                let position = LogicalPosition::new(x, y as f32);
                main.window().dispatch_event(WindowEvent::PointerPressed {
                    position,
                    button: PointerEventButton::Left,
                });
                main.window().dispatch_event(WindowEvent::PointerReleased {
                    position,
                    button: PointerEventButton::Left,
                });
                picked.replace(false)
            })
            .collect::<Vec<_>>();
        bounds.push((*active_rows.first().unwrap(), *active_rows.last().unwrap()));
    }
    assert!(bounds.iter().all(|&area| area == bounds[0]), "{bounds:?}");
    assert_eq!(bounds[0].1 - bounds[0].0 + 1, 32);
}

#[test]
fn editor_mode_indicator_slides_only_for_accepted_pointer_switches() {
    let (adapter, elapsed_ms) = timed_window();
    let main = MainWindow::new().unwrap();
    let theme = main.global::<Theme>();
    theme.set_motion(MotionPreference::Full);
    main.set_editor_visible(true);
    main.set_editor_new_pack(true);
    main.set_editor_title("新建知识包".into());
    main.set_editor_fields(ModelRc::new(VecModel::from(vec![
        AnswerOption::default();
        6
    ])));
    let accept = Rc::new(Cell::new(true));
    let allowed = accept.clone();
    let weak = main.as_weak();
    main.on_set_editor_answer_mode(move |mode| {
        if allowed.get() {
            weak.upgrade().unwrap().set_editor_answer_mode(mode);
        }
    });
    main.show().unwrap();
    adapter.set_size(PhysicalSize::new(880, 640));

    let initial = paint(&adapter);
    let primary = theme.get_primary().to_argb_u8();
    let is_primary = |pixel: &Rgb8Pixel| {
        (pixel.r, pixel.g, pixel.b) == (primary.red, primary.green, primary.blue)
    };
    let row_width = initial.width() as usize;
    let (sample_y, first, segment_width) = initial
        .as_slice()
        .chunks_exact(row_width)
        .take(main.get_question_area_top().ceil() as usize)
        .enumerate()
        .filter_map(|(y, row)| {
            let left = row.iter().position(is_primary)?;
            let right = row.iter().rposition(is_primary)?;
            Some((y, left, right - left + 1))
        })
        .max_by_key(|(_, _, width)| *width)
        .unwrap();
    assert!(
        segment_width > 150,
        "sample the indicator instead of the Save button"
    );
    let left_at = |index: usize| (first + index * (segment_width + 4)) as f32;
    let indicator_left = || {
        paint(&adapter).as_slice()[sample_y * row_width..(sample_y + 1) * row_width]
            .iter()
            .position(is_primary)
            .unwrap() as f32
    };
    let click_mode = |index| {
        click(
            &main,
            &adapter,
            left_at(index) + segment_width as f32 / 2.0,
            sample_y as f32,
        );
    };

    click_mode(1);
    assert_eq!(main.get_editor_answer_mode(), 1);
    assert!((indicator_left() - left_at(0)).abs() < 2.0);
    elapsed_ms.set(1060);
    let moving = indicator_left();
    save_preview("editor_mode_moving", &paint(&adapter));
    assert!(
        moving > left_at(0) + 10.0 && moving < left_at(1) - 10.0,
        "expected the indicator between {} and {}, got {moving} at row {sample_y}; active animations: {}",
        left_at(0),
        left_at(1),
        main.window().has_active_animations()
    );
    click_mode(2);
    assert_eq!(main.get_editor_answer_mode(), 2);
    assert!((indicator_left() - moving).abs() < 2.0);
    elapsed_ms.set(1260);
    assert!((indicator_left() - left_at(2)).abs() < 3.0);
    save_preview("editor_mode_selected", &paint(&adapter));

    key(&main, &adapter, Key::Home);
    assert_eq!(main.get_editor_answer_mode(), 0);
    assert!((indicator_left() - left_at(0)).abs() < 2.0);
    key(&main, &adapter, Key::RightArrow);
    assert_eq!(main.get_editor_answer_mode(), 1);
    assert!((indicator_left() - left_at(1)).abs() < 3.0);
    accept.set(false);
    click_mode(0);
    assert_eq!(main.get_editor_answer_mode(), 1);
    assert!((indicator_left() - left_at(1)).abs() < 3.0);

    accept.set(true);
    click_mode(0);
    theme.set_motion(MotionPreference::Reduced);
    assert!((indicator_left() - left_at(0)).abs() < 2.0);
    click_mode(2);
    assert!((indicator_left() - left_at(2)).abs() < 3.0);
    theme.set_motion(MotionPreference::Full);
    assert!((indicator_left() - left_at(2)).abs() < 3.0);
}

#[test]
fn pointer_switch_follows_settings_tab_order() {
    let (adapter, elapsed_ms) = timed_window();
    let main = MainWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    let theme = main.global::<Theme>();
    theme.set_motion(MotionPreference::Full);
    main.set_current_tab(1);
    main.set_settings_section(1);
    main.show().unwrap();
    adapter.set_size(PhysicalSize::new(880, 640));
    paint(&adapter);

    let content_top = main.get_settings_content_top();
    let settled_left = main.get_reminder_focus_left();
    let settled_top = main.get_reminder_focus_top();
    let click_control = |role, label: &str| {
        let root = ItemRc::new_root(WindowInner::from_pub(main.window()).component());
        let center = root
            .visit_descendants(|item| {
                if item.accessible_role() == role
                    && item
                        .accessible_string_property(AccessibleStringProperty::Label)
                        .is_some_and(|text| text.as_str() == label)
                {
                    return ControlFlow::Break(item.map_to_window(item.geometry().center()));
                }
                ControlFlow::Continue(())
            })
            .unwrap_or_else(|| panic!("missing settings control {label}"));
        click(&main, &adapter, center.x, center.y);
    };
    let select_tab = |label| click_control(AccessibleRole::Tab, label);
    main.set_settings_section(0);
    paint(&adapter);
    select_tab("Card");
    assert_eq!(main.get_settings_section(), 1);
    assert!(main.window().has_active_animations());
    let from_right = main.get_reminder_focus_left();
    assert!(from_right - settled_left >= 5.0);
    assert_eq!(main.get_reminder_focus_top(), settled_top);
    elapsed_ms.set(1080);
    paint(&adapter);
    let during = main.get_reminder_focus_left();
    assert!(from_right > during && during - settled_left >= 1.0);
    select_tab("Card");
    assert_eq!(main.get_reminder_focus_left(), during);
    elapsed_ms.set(1230);
    paint(&adapter);
    assert_eq!(main.get_reminder_focus_left(), settled_left);
    assert_eq!(main.get_settings_content_top(), content_top);

    select_tab("General");
    assert_eq!(main.get_settings_section(), 2);
    select_tab("Card");
    assert_eq!(main.get_settings_section(), 1);
    assert!(settled_left - main.get_reminder_focus_left() >= 5.0);
    assert_eq!(main.get_reminder_focus_top(), settled_top);
    theme.set_motion(MotionPreference::Reduced);
    paint(&adapter);
    assert_eq!(main.get_reminder_focus_left(), settled_left);

    theme.set_motion(MotionPreference::Full);
    main.set_current_tab(0);
    paint(&adapter);
    click_control(AccessibleRole::Button, "Settings");
    assert_eq!(main.get_current_tab(), 1);
    assert_eq!(main.get_reminder_focus_left(), settled_left);
    assert_eq!(main.get_reminder_focus_top(), settled_top);

    select_tab("Card");
    key(&main, &adapter, Key::End);
    assert_eq!(main.get_settings_section(), 2);
    key(&main, &adapter, Key::LeftArrow);
    assert_eq!(main.get_settings_section(), 1);
    assert_eq!(main.get_reminder_focus_left(), settled_left);
    key(&main, &adapter, Key::Home);
    assert_eq!(main.get_settings_section(), 0);
    key(&main, &adapter, Key::LeftArrow);
    assert_eq!(main.get_settings_section(), 2);
    key(&main, &adapter, Key::RightArrow);
    assert_eq!(main.get_settings_section(), 0);
}

#[test]
fn correction_outline_contracts_and_stays_off_when_motion_is_reenabled() {
    let (window, elapsed_ms) = timed_window();
    let card = PracticeWindow::new().unwrap();
    let theme = card.global::<Theme>();
    theme.set_motion(MotionPreference::Full);
    let frame = Rc::new(Cell::new((0.0, slint::Color::default())));
    let captured = frame.clone();
    card.on_card_ripple_frame(move |outset, ink| captured.set((outset, ink)));
    card.show().unwrap();
    window.set_size(PhysicalSize::new(320, 200));
    let advance = |ms| {
        elapsed_ms.set(elapsed_ms.get() + ms);
        paint(&window);
        frame.get()
    };
    advance(0);
    card.set_feedback(2);
    advance(0);
    let (first_outset, ink) = advance(40);
    let (later_outset, later_ink) = advance(60);
    assert!(first_outset > later_outset && later_outset > 0.0);
    assert!(ink.alpha() > later_ink.alpha() && later_ink.alpha() > 0);
    assert_eq!(
        slint::Color::from_rgb_u8(ink.red(), ink.green(), ink.blue()),
        theme.get_wrong_ink()
    );
    theme.set_motion(MotionPreference::Reduced);
    assert_eq!(advance(1).1.alpha(), 0);
    theme.set_motion(MotionPreference::Full);
    assert_eq!(advance(20).1.alpha(), 0);
    card.hide().unwrap();
}

#[test]
fn card_hint_control_is_reversible() {
    let adapter = software_window();
    let main = MainWindow::new().unwrap();
    main.set_current_tab(1);
    main.set_settings_section(1);
    let weak = main.as_weak();
    main.on_set_show_practice_hints(move |enabled| weak.unwrap().set_show_practice_hints(enabled));
    main.show().unwrap();
    adapter.set_size(PhysicalSize::new(760, 530));
    paint(&adapter);
    let x = main.get_settings_left() + main.get_settings_width() - 32.0;
    let y = main.get_settings_content_top() + 168.0;
    assert!(main.get_show_practice_hints());
    click(&main, &adapter, x, y);
    assert!(!main.get_show_practice_hints());
    save_preview("card_settings", &paint(&adapter));
    click(&main, &adapter, x, y);
    assert!(main.get_show_practice_hints());
    main.hide().unwrap();
}

#[test]
fn custom_card_position_can_return_to_a_corner_while_locked() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let main = MainWindow::new().unwrap();
    main.set_current_tab(1);
    main.set_settings_section(1);
    main.set_has_custom_position(true);
    main.global::<Theme>().set_motion(MotionPreference::Reduced);
    let weak = main.as_weak();
    main.on_set_card_locked(move |locked| weak.unwrap().set_card_locked(locked));
    let corners = Rc::new(Cell::new(None));
    let chosen = corners.clone();
    let weak = main.as_weak();
    main.on_set_corner(move |corner| {
        chosen.set(Some(corner));
        let main = weak.unwrap();
        main.set_popup_corner(corner);
        main.set_has_custom_position(false);
    });
    main.show().unwrap();
    main.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    adapter.set_size(PhysicalSize::new(880, 640));
    paint(&adapter);

    let x = main.get_settings_left() + main.get_settings_width() - 36.0;
    let position_y = main.get_settings_content_top() + 24.0;
    click(&main, &adapter, x, position_y + 48.0);
    assert!(main.get_card_locked());
    click(&main, &adapter, x, position_y);
    key(&main, &adapter, Key::Return);
    assert_eq!(corners.get(), None);
    assert!(main.get_has_custom_position());

    click(&main, &adapter, x, position_y);
    key(&main, &adapter, Key::UpArrow);
    key(&main, &adapter, Key::Return);
    assert_eq!(corners.get(), Some(3));
    assert!(!main.get_has_custom_position());
    assert!(main.get_card_locked());
    main.hide().unwrap();
}

#[test]
fn practice_card_reflows_to_a_manual_size_and_locks_moving_and_resizing() {
    use slint::private_unstable_api::re_exports::{ItemTreeRc, Orientation, WindowInner};

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_resize_available(true);
    card.set_prompt(
        "A long prompt with words that wrap into multiple lines. "
            .repeat(20)
            .into(),
    );
    card.show().unwrap();
    let window = WindowInner::from_pub(card.window());
    let component = window.component();
    let layout = ItemTreeRc::borrow_pin(&component);
    let horizontal = || layout.as_ref().layout_info(Orientation::Horizontal);
    let vertical = || layout.as_ref().layout_info(Orientation::Vertical);
    let item = window.window_item().unwrap();
    let border = || item.as_pin_ref().resize_border_width().get();
    assert_eq!(horizontal().preferred_bounded(), 320.0);
    assert_eq!((horizontal().min, vertical().min), (320.0, 288.0));
    assert!(horizontal().min < horizontal().max && vertical().min < vertical().max);
    assert!(border() > 0.0);
    assert!(card.get_move_enabled());

    card.set_resizing(true);
    adapter.set_size(PhysicalSize::new(480, 320));
    card.set_pack_tag("Subject".into());
    paint(&adapter);
    assert_eq!(item.as_pin_ref().height().get(), 320.0);

    card.set_card_width(480.0);
    card.set_card_height(320.0);
    card.set_resizing(false);
    card.set_feedback(2);
    card.set_knowledge_only(true);
    paint(&adapter);
    assert_eq!(item.as_pin_ref().height().get(), 320.0);
    assert!(card.get_content_height() > card.get_visible_content_height());
    assert_eq!(horizontal().preferred_bounded(), 480.0);
    assert_eq!(vertical().preferred_bounded(), 320.0);

    card.set_card_locked(true);
    assert_eq!(border(), 0.0);
    assert!(!card.get_move_enabled());
    assert_eq!((horizontal().min, horizontal().max), (480.0, 480.0));
    assert_eq!((vertical().min, vertical().max), (320.0, 320.0));
    card.set_card_locked(false);
    assert!(border() > 0.0);
    assert!(card.get_move_enabled());
    assert!(horizontal().min < horizontal().max && vertical().min < vertical().max);

    card.set_card_width(280.0);
    card.set_card_height(190.0);
    assert_eq!(horizontal().preferred_bounded(), 320.0);
    assert_eq!(vertical().preferred_bounded(), 288.0);
    card.set_card_locked(true);
    assert_eq!((horizontal().min, horizontal().max), (320.0, 320.0));
    assert_eq!((vertical().min, vertical().max), (288.0, 288.0));
    card.hide().unwrap();
}

#[test]
fn practice_layout_waits_for_the_confirmed_height_before_drawing() {
    use slint::platform::WindowEvent;

    let (adapter, elapsed_ms) = timed_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_locked(true);
    card.set_card_height(288.0);
    let requested_height = Rc::new(Cell::new(None));
    let request = requested_height.clone();
    card.on_request_card_height(move |height| request.set(Some(height)));
    card.show().unwrap();
    card.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.25 });
    adapter.set_size(PhysicalSize::new(400, 360));

    let draw = || {
        elapsed_ms.set(elapsed_ms.get() + 1);
        slint::platform::update_timers_and_animations();
        // Use the confirmed size, as the Winit software surface does.
        let size = adapter.size();
        let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(size.width, size.height);
        adapter.request_redraw();
        assert!(adapter.draw_if_needed(|renderer| {
            renderer.render(pixels.make_mut_slice(), size.width as usize);
        }));
    };
    let layout = WindowInner::from_pub(card.window()).window_item().unwrap();
    let layout_height = || layout.as_pin_ref().height().get();

    draw();
    card.set_card_height(300.0);
    draw();
    assert_eq!(requested_height.get(), Some(300.0));
    assert_eq!(adapter.size(), PhysicalSize::new(400, 360));
    assert_eq!(layout_height(), 288.0);
    adapter.set_size(PhysicalSize::new(400, 375));
    draw();
    assert_eq!(layout_height(), 300.0);

    card.set_card_height(288.0);
    draw();
    assert_eq!(requested_height.get(), Some(288.0));
    assert_eq!(layout_height(), 300.0);
    adapter.set_size(PhysicalSize::new(400, 360));
    draw();
    assert_eq!(layout_height(), 288.0);
    card.hide().unwrap();
}

#[test]
fn minimum_card_size_leaves_the_first_formula_keys_reachable() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_resize_available(true);
    card.set_card_height(288.0);
    card.set_pack_tag("数学".into());
    card.set_prompt("sin(2x) = ?".into());
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    let math = card.global::<MathInputState>();
    math.set_practice(true);
    math.set_open(true);
    math.set_common_keys(ModelRc::new(VecModel::from(vec![MathKey {
        label: "分式".into(),
        token: "frac".into(),
        ..Default::default()
    }])));
    let pressed = Rc::new(Cell::new(false));
    let pressed_on_keypad = pressed.clone();
    card.global::<MathInputState>()
        .on_keypad(move |token, _| pressed_on_keypad.set(token == "frac"));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    card.invoke_focus_practice();
    paint(&adapter);
    click(
        &card,
        &adapter,
        card.get_formula_button_center_x(),
        card.get_formula_button_center_y(),
    );
    let math = card.global::<MathInputState>();
    assert!(math.get_open() && math.get_keypad_expanded());
    assert_eq!(card.get_content_scroll_y(), 0.0);
    let viewport_bottom = 50.0 + card.get_visible_content_height();
    assert!(math.get_keypad_top() + 36.0 <= viewport_bottom);
    click(
        &card,
        &adapter,
        math.get_keypad_left() + 16.0,
        math.get_keypad_top() + 16.0,
    );
    assert!(pressed.get());
    // Native key dispatch should leave Space with the focused formula control.
    assert!(!card.get_formula_control_focused());
    key(&card, &adapter, Key::Tab);
    assert!(card.get_formula_control_focused());
    key(&card, &adapter, Key::Space);
    assert!(!math.get_keypad_expanded());
    assert!(!card.get_formula_control_focused());
    card.hide().unwrap();
}

#[test]
fn opening_the_keypad_after_a_long_cue_reveals_the_first_row_once() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_pack_tag("Math".into());
    card.set_prompt("A long cue. ".repeat(20).into());
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    let math = card.global::<MathInputState>();
    math.set_practice(true);
    math.set_open(true);
    math.set_common_keys(ModelRc::new(VecModel::from(vec![MathKey {
        label: "Fraction".into(),
        token: "frac".into(),
        ..Default::default()
    }])));
    let pressed = Rc::new(Cell::new(false));
    let recorded = pressed.clone();
    math.on_keypad(move |token, _| recorded.set(token == "frac"));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.invoke_resume_answer_input();
    paint(&adapter);
    click(
        &card,
        &adapter,
        card.get_formula_button_center_x(),
        card.get_formula_button_center_y(),
    );
    assert!(math.get_keypad_expanded());
    save_preview("formula_after_long_cue", &paint(&adapter));
    assert!(card.get_answer_footer_top() - card.get_answer_row_height() >= 49.5);
    assert!(math.get_keypad_top() + 36.0 <= 50.0 + card.get_visible_content_height());
    click(
        &card,
        &adapter,
        math.get_keypad_left() + 16.0,
        math.get_keypad_top() + 16.0,
    );
    assert!(pressed.get());
    let position = card.get_content_scroll_y();
    key(&card, &adapter, Key::PageUp);
    assert!(card.get_content_scroll_y() > position);
    card.hide().unwrap();
}

#[test]
fn a_minimum_knowledge_card_can_scroll_to_its_answer_by_keyboard() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_knowledge_only(true);
    card.set_card_height(288.0);
    card.set_prompt(
        "A long explanation that needs several lines of the practice card. "
            .repeat(8)
            .into(),
    );
    card.set_standard_answer("The answer follows the explanation.".into());
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    card.invoke_focus_practice();
    paint(&adapter);

    let scroll_range = card.get_content_height() - card.get_visible_content_height();
    assert!(scroll_range > 0.0);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    key(&card, &adapter, Key::PageDown);
    assert!(card.get_content_scroll_y() < 0.0);
    key(&card, &adapter, Key::End);
    assert_eq!(card.get_content_scroll_y(), -scroll_range);
    key(&card, &adapter, Key::UpArrow);
    assert!(card.get_content_scroll_y() > -scroll_range);
    key(&card, &adapter, Key::Home);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    card.hide().unwrap();
}

#[test]
fn a_minimum_formula_card_shows_the_validation_error_above_the_open_keypad() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_prompt("Evaluate".into());
    card.set_show_practice_hints(false);
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    let math = card.global::<MathInputState>();
    math.set_practice(true);
    math.set_open(true);
    math.set_keypad_expanded(true);
    let submissions = Rc::new(Cell::new(0));
    let answer_submitted = submissions.clone();
    let weak = card.as_weak();
    card.on_submit_answer(move |_| {
        answer_submitted.set(answer_submitted.get() + 1);
        weak.unwrap()
            .global::<MathInputState>()
            .set_error("Complete the denominator".into());
    });
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    card.invoke_focus_practice();
    let before = paint(&adapter);
    let previous_keypad_top = math.get_keypad_top() - card.get_answer_footer_top();

    key(&card, &adapter, Key::Return);
    let after = paint(&adapter);
    assert_eq!(math.get_error(), "Complete the denominator");
    assert!(math.get_keypad_expanded());
    let keypad_displacement =
        math.get_keypad_top() - card.get_answer_footer_top() - previous_keypad_top;
    assert!(keypad_displacement > 8.0);
    let message_bottom = || card.get_answer_footer_top() + 13.0 + keypad_displacement - 8.0;
    let viewport_bottom = 24.0 + card.get_visible_content_height();
    assert!(message_bottom() <= viewport_bottom);
    assert_ne!(after.as_bytes(), before.as_bytes());

    card.set_prompt(
        "Consider the following setup before completing the missing part of the formula. "
            .repeat(6)
            .into(),
    );
    paint(&adapter);
    card.invoke_resume_answer_input();
    paint(&adapter);
    let before_error_scroll = card.get_content_scroll_y();
    assert!(before_error_scroll < 0.0);
    assert!(message_bottom() > viewport_bottom);
    key(&card, &adapter, Key::Return);
    assert_eq!(submissions.get(), 2);
    let error_scroll = card.get_content_scroll_y();
    assert!(error_scroll < before_error_scroll);
    assert!(card.get_answer_footer_top() >= 24.0);
    assert!(message_bottom() <= viewport_bottom);
    key(&card, &adapter, Key::PageUp);
    assert!(card.get_content_scroll_y() > error_scroll);
    key(&card, &adapter, Key::Return);
    assert_eq!(submissions.get(), 3);
    assert_eq!(card.get_content_scroll_y(), error_scroll);
    card.hide().unwrap();
}

#[test]
fn long_prompt_keeps_its_opening_visible_and_resumes_typing_at_the_caret() {
    use slint::LogicalPosition;
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_resize_available(true);
    card.set_card_height(288.0);
    card.set_formula_input_allowed(false);
    card.set_pack_tag("常识".into());
    card.set_prompt(
        "Coordinated Universal Time is the reference for standard clocks around the world. "
            .repeat(4)
            .into(),
    );
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    let weak = card.as_weak();
    card.on_answer_edited(move |text| weak.unwrap().set_answer_text(text));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    paint(&adapter);

    card.invoke_focus_practice();
    paint(&adapter);
    let viewport_bottom = || 50.0 + card.get_visible_content_height();
    assert_eq!(card.get_content_scroll_y(), 0.0);
    assert!(card.get_answer_footer_top() - card.get_answer_row_height() > viewport_bottom());

    card.invoke_prepare_card_shortcut();
    key(&card, &adapter, Key::Menu);
    assert!(card.get_context_menu_open());
    card.invoke_resume_answer_input();
    assert_eq!(card.get_content_scroll_y(), 0.0);
    key(&card, &adapter, Key::Escape);
    assert!(!card.get_context_menu_open());

    let type_text = |text: &str| {
        card.invoke_resume_answer_input();
        card.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        card.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        paint(&adapter);
    };
    type_text("a");
    type_text("b");
    assert_eq!(card.get_answer_text(), "ab");
    assert!(card.get_answer_footer_top() <= viewport_bottom() + 0.5);
    key(&card, &adapter, Key::LeftArrow);

    card.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(160.0, 96.0),
        delta_x: 0.0,
        delta_y: 1000.0,
    });
    paint(&adapter);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    assert!(card.get_answer_footer_top() - card.get_answer_row_height() > viewport_bottom());

    type_text("界");
    assert_eq!(card.get_answer_text(), "a界b");
    assert!(card.get_answer_footer_top() <= viewport_bottom() + 0.5);
    card.hide().unwrap();
}

fn move_to_line_edge(component: &impl ComponentHandle, adapter: &MinimalSoftwareWindow, edge: Key) {
    use slint::platform::WindowEvent;

    if !cfg!(target_vendor = "apple") {
        key(component, adapter, edge);
        return;
    }
    // Apple text fields use Command+Arrow. Slint represents Command as
    // Control in the platform events injected into the software window.
    let arrow = match edge {
        Key::Home => Key::LeftArrow,
        Key::End => Key::RightArrow,
        _ => unreachable!("expected Home or End"),
    };
    component.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(component, adapter, arrow);
    component.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

#[test]
fn long_plain_answers_keep_the_caret_editable_across_resize_and_paste() {
    use slint::platform::WindowEvent;

    let (adapter, _elapsed_ms) = timed_window();
    let card = PracticeWindow::new().unwrap();
    card.set_resize_available(true);
    card.set_card_height(288.0);
    card.set_prompt("Recall".into());
    card.set_formula_input_allowed(false);
    let weak = card.as_weak();
    card.on_answer_edited(move |text| weak.unwrap().set_answer_text(text));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    card.invoke_focus_practice();
    paint(&adapter);
    let type_text = |text: &str| {
        card.invoke_resume_answer_input();
        card.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        card.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        paint(&adapter)
    };
    let mut text = String::new();
    for _ in 0..8 {
        type_text("abcdefghij");
        text.push_str("abcdefghij");
        assert_eq!(card.get_answer_text(), text.as_str());
    }
    let long_answer = paint(&adapter);
    save_preview("long_plain_answer", &long_answer);
    let right = card.get_answer_footer_left() + card.get_answer_footer_width() - 13.0;
    check_plain_caret(&card, &adapter, &long_answer, right as usize);
    for width in [600, 320] {
        adapter.set_size(PhysicalSize::new(width, 288));
        paint(&adapter);
        key(&card, &adapter, Key::Backspace);
        text.pop();
        assert_eq!(card.get_answer_text(), text.as_str());
    }
    move_to_line_edge(&card, &adapter, Key::Home);
    let left = card.get_answer_footer_left() + 13.0;
    check_plain_caret(&card, &adapter, &paint(&adapter), left as usize);
    type_text("前");
    text.insert(0, '前');
    assert_eq!(card.get_answer_text(), text.as_str());
    move_to_line_edge(&card, &adapter, Key::End);
    check_plain_caret(&card, &adapter, &paint(&adapter), right as usize);
    let paste = "一次输入多字".repeat(12);
    save_preview("long_plain_answer_pasted", &type_text(&paste));
    text.push_str(&paste);
    key(&card, &adapter, Key::Backspace);
    text.pop();
    assert_eq!(card.get_answer_text(), text.as_str());
    card.hide().unwrap();
}

#[test]
fn a_growing_formula_keeps_the_caret_visible_after_a_long_cue() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_pack_tag("Math".into());
    card.set_prompt("A long cue. ".repeat(20).into());
    let math = card.global::<MathInputState>();
    math.set_practice(true);
    math.set_open(true);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.invoke_focus_practice();
    paint(&adapter);
    assert_eq!(
        card.get_content_scroll_y(),
        0.0,
        "Show the opening of the cue first"
    );
    card.invoke_resume_answer_input();
    paint(&adapter);
    let position = card.get_content_scroll_y();
    math.set_formula(MathInputView {
        content_height: 113.0,
        caret_y: 82.0,
        caret_height: 25.0,
        has_content: true,
        ..Default::default()
    });
    paint(&adapter);
    assert!(card.get_content_scroll_y() < position);
    assert!(!card.get_focused_answer_clipped());
    assert!(card.get_answer_footer_top() <= 50.5 + card.get_visible_content_height());
    key(&card, &adapter, Key::PageUp);
    assert!(card.get_content_scroll_y() > position);
    card.hide().unwrap();
}

fn check_plain_caret(
    card: &PracticeWindow,
    adapter: &MinimalSoftwareWindow,
    frame: &SharedPixelBuffer<Rgb8Pixel>,
    expected_x: usize,
) {
    use slint::platform::WindowEvent;

    let width = frame.width() as usize;
    let left = card.get_answer_footer_left().ceil() as usize + 3;
    let right = (card.get_answer_footer_left() + card.get_answer_footer_width()) as usize - 3;
    let top = (card.get_answer_footer_top() - card.get_answer_row_height()).ceil() as usize + 3;
    let bottom = card.get_answer_footer_top() as usize - 3;

    // Compare the input interior so the outline and platform caret color
    // cannot be mistaken for a missing or off-center caret.
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    let unfocused = paint(adapter);
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let mut painted_columns = (left..right).filter(|&x| {
        (top..bottom).any(|y| {
            let index = y * width + x;
            let shown = frame.as_slice()[index];
            let hidden = unfocused.as_slice()[index];
            shown.r.abs_diff(hidden.r) > 40
                || shown.g.abs_diff(hidden.g) > 40
                || shown.b.abs_diff(hidden.b) > 40
        })
    });
    let caret = painted_columns
        .next()
        .expect("the answer field renders a visible caret");
    assert!(
        caret.abs_diff(expected_x) <= 2 && painted_columns.all(|x| x.abs_diff(expected_x) <= 2),
        "caret at {caret}, expected {expected_x} in a {width}-pixel card"
    );
}

#[test]
fn a_picture_only_cue_leaves_room_for_the_answer_at_minimum_size() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_pack_tag("Pictures".into());
    card.set_has_prompt(false);
    card.set_formula_input_allowed(false);
    card.set_standard_answer("Blue".into());
    let blue = Rgb8Pixel {
        r: 80,
        g: 130,
        b: 190,
    };
    let mut portrait = SharedPixelBuffer::<Rgb8Pixel>::new(120, 240);
    portrait.make_mut_slice().fill(blue);
    card.set_question_image(slint::Image::from_rgb8(portrait));
    card.set_question_image_width(120.0);
    card.set_question_image_height(240.0);
    let opened = Rc::new(Cell::new(0));
    let previews = opened.clone();
    card.on_preview_question_image(move || previews.set(previews.get() + 1));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    for (name, knowledge, choice) in [
        ("picture_answer", false, false),
        ("picture_knowledge", true, false),
        ("picture_choice_correction", false, true),
    ] {
        card.set_knowledge_only(knowledge);
        if choice {
            card.set_show_pack_tags(false);
            card.set_answer_mode(1);
            card.set_options(text_options(["Red", "Blue", "Green"]));
            paint(&adapter);
            card.set_feedback(2);
        }
        let frame = paint(&adapter);
        save_preview(name, &frame);
        assert!(card.get_content_height() <= card.get_visible_content_height() + 0.5);
        let pixels = frame.as_slice();
        let height = pixels
            .chunks_exact(320)
            .filter(|row| row[160] == blue)
            .count();
        let width = pixels
            .chunks_exact(320)
            .map(|row| row.iter().filter(|pixel| **pixel == blue).count())
            .max()
            .unwrap();
        assert!(height >= 96 && height.abs_diff(width * 2) <= 2);
        click(&card, &adapter, 160.0, 100.0);
    }
    assert_eq!(opened.get(), 3);
    card.hide().unwrap();
}

#[test]
fn resized_practice_card_centers_short_answers_and_keeps_long_content_reachable() {
    use slint::LogicalPosition;
    use slint::platform::WindowEvent;

    let (adapter, _elapsed_ms) = timed_window();
    let card = PracticeWindow::new().unwrap();
    card.set_resize_available(true);
    card.set_prompt("UTC".into());
    card.set_standard_answer("协调世界时".into());
    card.set_pack_tag("常识".into());
    card.set_formula_input_allowed(false);
    card.global::<WindowFrame>().set_enabled(true);
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.show().unwrap();
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    card.invoke_focus_answer();
    card.set_resizing(true);

    let resize = |width, height| {
        adapter.set_size(PhysicalSize::new(width, height));
        paint(&adapter)
    };
    let check_caret = |frame: &SharedPixelBuffer<Rgb8Pixel>| {
        check_plain_caret(&card, &adapter, frame, frame.width() as usize / 2);
    };
    let compact = resize(320, 288);
    let compact_footer = card.get_answer_footer_top();
    assert_eq!(card.get_answer_footer_width(), 272.0);
    assert_eq!(card.get_answer_footer_left(), 24.0);
    check_caret(&compact);
    save_preview("practice_compact", &compact);

    let large = resize(834, 586);
    let wide_footer = card.get_answer_footer_top();
    let answer_width = card.get_answer_footer_width();
    assert_eq!(answer_width, 480.0);
    assert_eq!(card.get_answer_footer_left(), (834.0 - answer_width) / 2.0);
    let answer_center = wide_footer - card.get_answer_row_height() / 2.0;
    assert!((answer_center - 586.0 / 2.0).abs() < 32.0);
    check_caret(&large);
    save_preview("practice_wide", &large);

    let tall = resize(320, 586);
    assert_eq!(card.get_answer_footer_width(), 272.0);
    assert_eq!(card.get_answer_footer_top(), wide_footer);
    save_preview("practice_tall", &tall);
    resize(834, 288);
    assert_eq!(card.get_answer_footer_width(), answer_width);
    assert_eq!(card.get_answer_footer_top(), compact_footer);

    card.set_prompt(
        "Coordinated Universal Time is the common reference for clocks around the world. "
            .repeat(4)
            .into(),
    );
    resize(320, 288);
    assert!(card.get_content_height() > card.get_visible_content_height());
    card.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(160.0, 100.0),
        delta_x: 0.0,
        delta_y: -120.0,
    });
    paint(&adapter);
    assert!(card.get_content_scroll_y() < 0.0);
    let expanded = resize(834, 586);
    assert_eq!(card.get_content_height(), card.get_visible_content_height());
    assert_eq!(card.get_content_scroll_y(), 0.0);
    save_preview("practice_wide_long_prompt", &expanded);

    card.set_prompt("UTC".into());
    card.set_knowledge_only(true);
    save_preview("practice_wide_knowledge", &paint(&adapter));
    card.set_knowledge_only(false);
    card.set_answer_text("格林尼治时间".into());
    card.set_feedback(2);
    save_preview("practice_wide_correction", &paint(&adapter));
    card.set_feedback(0);
    card.set_answer_mode(1);
    card.set_options(ModelRc::new(VecModel::from(vec![
        AnswerOption {
            label: "Universal".into(),
            ..Default::default()
        },
        AnswerOption {
            label: "Local time".into(),
            ..Default::default()
        },
        AnswerOption {
            label: "Time zone".into(),
            ..Default::default()
        },
    ])));
    let wide_choices = paint(&adapter);
    assert!(!card.get_stacked_options());
    save_preview("practice_wide_choice", &wide_choices);
    resize(320, 288);
    assert!(card.get_stacked_options());

    card.set_answer_mode(0);
    card.set_answer_text("".into());
    let mut picture = SharedPixelBuffer::<Rgb8Pixel>::new(80, 160);
    picture.make_mut_slice().fill(Rgb8Pixel {
        r: 83,
        g: 124,
        b: 154,
    });
    card.set_question_image(slint::Image::from_rgb8(picture));
    card.set_question_image_width(80.0);
    card.set_question_image_height(160.0);
    let previews = Rc::new(Cell::new(0));
    let opened = previews.clone();
    card.on_preview_question_image(move || opened.set(opened.get() + 1));
    let pictured = resize(834, 586);
    let check_portrait = |frame: &SharedPixelBuffer<Rgb8Pixel>| {
        let row = frame
            .as_slice()
            .chunks_exact(frame.width() as usize)
            .find(|row| {
                row.iter()
                    .filter(|p| p.r == 83 && p.g == 124 && p.b == 154)
                    .count()
                    == 110
            })
            .expect("the 1:2 portrait renders at 110 by 220");
        assert!(!row.iter().any(|p| p.r > 240 && p.g > 240 && p.b > 240));
    };
    check_portrait(&pictured);
    let picture_y = card.get_answer_footer_top() - card.get_answer_row_height() - 20.0 - 110.0;
    click(&card, &adapter, 417.0, picture_y);
    assert_eq!(previews.get(), 1);
    save_preview("practice_wide_picture", &pictured);
    card.set_knowledge_only(true);
    check_portrait(&paint(&adapter));
    card.set_knowledge_only(false);

    card.set_question_image_width(0.0);
    card.set_question_image_height(0.0);
    card.set_formula_input_allowed(true);
    let math = card.global::<MathInputState>();
    math.set_practice(true);
    math.set_open(true);
    math.set_keypad_expanded(true);
    resize(320, 288);
    assert!(card.get_content_height() > card.get_visible_content_height());
    let formula = resize(834, 586);
    assert_eq!(math.get_keypad_width(), answer_width);
    assert!(math.get_pad_bottom() < 586.0);
    save_preview("practice_wide_formula", &formula);
    card.hide().unwrap();
}

#[test]
fn hiding_card_hints_keeps_shortcuts_and_corrections_available() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    // The software fixture also runs on images without CJK fonts.
    slint::select_bundled_translation("en").unwrap();
    card.global::<WindowFrame>().set_enabled(true);
    card.set_prompt("hesitate".into());
    card.set_standard_answer("pause".into());
    card.set_answer_text("pause".into());
    card.set_pack_tag("English".into());
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 226));
    let layout = || {
        (
            card.get_content_height(),
            card.get_visible_content_height(),
            card.get_content_scroll_y(),
            card.get_prompt_area_height(),
            card.get_answer_row_height(),
            card.get_answer_footer_top(),
        )
    };
    let check_hint_visibility = || {
        card.set_show_practice_hints(true);
        let shown = paint(&adapter);
        let original_layout = layout();
        assert!(
            footer_has_text(&card, &shown),
            "hint missing in mode {}, feedback {}, stacked {}, frame {}x{}, layout {:?}",
            card.get_answer_mode(),
            card.get_feedback(),
            card.get_stacked_options(),
            shown.width(),
            shown.height(),
            original_layout,
        );

        card.set_show_practice_hints(false);
        let hidden = paint(&adapter);
        assert_eq!(layout(), original_layout);
        assert!(!footer_has_text(&card, &hidden));
        (shown, hidden)
    };
    let (shown, hidden) = check_hint_visibility();
    let answering_height = card.get_visible_content_height();
    save_preview("fill_with_hints", &shown);
    save_preview("fill_without_hints", &hidden);
    card.set_awaiting_interaction(true);
    check_hint_visibility();
    card.set_awaiting_interaction(false);

    card.set_input_error("Complete the denominator".into());
    assert!(footer_has_text(&card, &paint(&adapter)));
    card.set_input_error("".into());
    let weak = card.as_weak();
    card.on_submit_answer(move |_| weak.unwrap().set_feedback(1));
    card.invoke_focus_answer();
    key(&card, &adapter, Key::Return);
    assert_eq!(card.get_feedback(), 1);
    assert_eq!(card.get_visible_content_height(), answering_height);

    card.set_feedback(0);
    let chosen = Rc::new(Cell::new(-1));
    let selected = chosen.clone();
    card.on_choose_answer(move |index| selected.set(index));
    for (mode, labels) in [
        (1, &["wait", "pause", "hurry"][..]),
        (
            1,
            &[
                "mass divided by volume",
                "length divided by time",
                "force divided by area",
            ][..],
        ),
        (2, &["True", "False"][..]),
    ] {
        card.set_options(ModelRc::new(VecModel::from(
            labels
                .iter()
                .map(|&label| AnswerOption {
                    label: label.into(),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )));
        card.set_answer_mode(mode);
        card.invoke_focus_answer();
        paint(&adapter);
        let height = if card.get_stacked_options() { 332 } else { 226 };
        adapter.set_size(PhysicalSize::new(320, height));
        check_hint_visibility();
        chosen.set(-1);
        card.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "2".into() });
        card.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "2".into() });
        assert_eq!(chosen.get(), 1);
    }
    card.set_selected_option(1);
    card.set_correct_option(0);
    card.set_feedback(2);
    card.invoke_focus_answer();
    check_hint_visibility();
    let dismissed = Rc::new(Cell::new(false));
    let closed = dismissed.clone();
    card.on_dismiss(move || closed.set(true));
    key(&card, &adapter, Key::Escape);
    assert!(!dismissed.get());
    key(&card, &adapter, Key::Return);
    assert!(dismissed.get());
    dismissed.set(false);
    card.set_show_practice_hints(false);
    save_preview("wrong_answer_without_hints", &paint(&adapter));
    click(
        &card,
        &adapter,
        card.window().size().width as f32 - 26.0,
        card.window().size().height as f32 - 20.0,
    );
    assert!(
        dismissed.get(),
        "the wrong-answer card can close without hints"
    );
    card.set_answer_mode(0);
    card.set_answer_text("hurry".into());
    assert!(
        footer_has_text(&card, &paint(&adapter)),
        "the submitted answer stays visible below the correction"
    );
    card.hide().unwrap();
}

#[test]
fn quiet_hours_reveal_the_saved_schedule_and_errors_in_a_short_window() {
    let adapter = software_window();
    let main = MainWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    adapter.set_size(PhysicalSize::new(720, 480));
    main.set_current_tab(1);
    main.set_quiet_summary("22:00–next day 08:00".into());
    let weak = main.as_weak();
    main.on_set_quiet_enabled(move |on| weak.unwrap().set_quiet_hours_enabled(on));
    let weak = main.as_weak();
    main.on_discard_quiet_range(move || {
        let main = weak.unwrap();
        main.set_quiet_end("08:00".into());
        main.set_quiet_time_dirty(false);
        main.set_quiet_time_error("".into());
    });
    main.show().unwrap();
    paint(&adapter);
    let center = |label: &str| {
        ItemRc::new_root(WindowInner::from_pub(main.window()).component())
            .visit_descendants(|item| {
                if item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|text| text.contains(label))
                {
                    return ControlFlow::Break(item.map_to_window(item.geometry().center()));
                }
                ControlFlow::Continue(())
            })
            .unwrap_or_else(|| panic!("missing settings item {label}"))
    };
    let activate = |label| {
        let p = center(label);
        click(&main, &adapter, p.x, p.y);
    };
    let bottom = main.get_question_area_top() + main.get_question_area_height();
    let top = center("Interval").y;
    activate("Quiet hours");
    assert!(main.get_quiet_hours_enabled());
    assert!(center("22:00–next day 08:00").y < bottom - 6.0);
    assert!(center("22:00–next day 08:00").y > center("Quiet hours start").y + 24.0);
    main.set_quiet_end("07:6".into());
    main.set_quiet_time_dirty(true);
    main.set_quiet_time_error("Enter a time in HH:mm format.".into());
    paint(&adapter);
    assert!(center("Interval").y > main.get_settings_content_top());
    assert!(center("Enter a time in HH:mm format.").y < bottom - 6.0);
    assert!(center("22:00–next day 08:00").y < bottom - 6.0);
    assert!(center("Revert").y > center("Quiet hours end").y + 24.0);
    save_preview("quiet_hours_error_minimum", &paint(&adapter));
    activate("Revert");
    assert!(!main.get_quiet_time_dirty());
    save_preview("quiet_hours_reverted_minimum", &paint(&adapter));
    activate("Quiet hours");
    assert!(!main.get_quiet_hours_enabled());
    assert_eq!(center("Interval").y, top, "the top row is reachable again");
}

#[test]
fn precise_time_typing_replaces_the_value_and_enter_respects_close_focus() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let main = MainWindow::new().unwrap();
    adapter.set_size(PhysicalSize::new(880, 640));
    let minutes = Rc::new(Cell::new(None));
    let saved = minutes.clone();
    main.on_set_pause(move |value| {
        saved.set(Some(value));
        true
    });
    main.show().unwrap();
    main.invoke_show_pause_details();
    paint(&adapter);
    key(&main, &adapter, Key::UpArrow);
    main.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    key(&main, &adapter, Key::Tab);
    main.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    key(&main, &adapter, Key::Return);
    assert_eq!(minutes.get(), None, "Enter on Close must cancel the edit");

    main.invoke_show_pause_details();
    paint(&adapter);
    for digit in ["3", "5"] {
        main.window()
            .dispatch_event(WindowEvent::KeyPressed { text: digit.into() });
        main.window()
            .dispatch_event(WindowEvent::KeyReleased { text: digit.into() });
    }
    key(&main, &adapter, Key::Return);
    assert_eq!(minutes.get(), Some(35));
}

#[test]
fn precise_time_submits_only_the_complete_integer_draft() {
    use slint::platform::WindowEvent;
    let adapter = software_window();
    let main = MainWindow::new().unwrap();
    adapter.set_size(PhysicalSize::new(880, 640));
    main.set_current_tab(1);
    main.set_feedback_seconds(8);
    let seconds = Rc::new(Cell::new(None));
    let captured = seconds.clone();
    main.on_set_feedback(move |n| {
        captured.set(Some(n));
        true
    });
    let minutes = Rc::new(Cell::new(None));
    let captured = minutes.clone();
    main.on_set_pause(move |n| {
        captured.set(Some(n));
        true
    });
    main.show().unwrap();
    paint(&adapter);
    let open_seconds = || {
        click(
            &main,
            &adapter,
            main.get_settings_left() + main.get_settings_width() - 32.0,
            main.get_settings_content_top() + 72.0,
        );
    };
    let type_text = |text: &str| {
        for ch in text.chars() {
            let text: slint::SharedString = ch.to_string().into();
            main.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            main.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
            paint(&adapter);
        }
    };
    let press = |k| key(&main, &adapter, k);
    for draft in ["61", "90", "0", "", "1.5", "1e1", "1234567890"] {
        open_seconds();
        move_to_line_edge(&main, &adapter, Key::End);
        press(Key::Backspace);
        type_text(draft);
        press(Key::Return);
        assert_eq!(seconds.get(), None, "submitted an invalid draft {draft:?}");
        if draft == "61" {
            // The popup must remain editable, with both digits intact.
            press(Key::Backspace);
            type_text("0");
            press(Key::Return);
            assert_eq!(seconds.take(), Some(60));
        } else {
            press(Key::Escape);
        }
    }
    open_seconds();
    press(Key::DownArrow);
    press(Key::Return);
    assert_eq!(seconds.get(), Some(7), "Escape discards the previous draft");
    for draft in ["1450", "2000", "1", "1440"] {
        main.invoke_show_pause_details();
        paint(&adapter);
        move_to_line_edge(&main, &adapter, Key::End);
        for _ in 0..3 {
            press(Key::Backspace);
        }
        type_text(draft);
        press(Key::Return);
        let expected = draft.parse::<i32>().ok().filter(|v| (1..=1440).contains(v));
        assert_eq!(minutes.take(), expected, "pause draft {draft}");
        if expected.is_none() {
            press(Key::Escape);
        }
    }
}

#[test]
fn correct_and_knowledge_controls_dispatch_independently() {
    let adapter = software_window();
    let main = MainWindow::new().unwrap();
    adapter.set_size(PhysicalSize::new(720, 560));
    main.set_current_tab(1);
    main.set_feedback_seconds(8);
    main.set_feedback_options(options(&["1 秒", "2 秒", "3 秒", "8 秒（自定）"]));
    main.set_feedback_selection(3);
    main.set_knowledge_seconds(8);
    main.set_knowledge_options(options(&["5 秒", "8 秒", "15 秒", "30 秒"]));
    main.set_knowledge_selection(1);

    let weak = main.as_weak();
    main.on_choose_feedback(move |index| {
        assert_eq!(index, 0);
        let main = weak.unwrap();
        main.set_feedback_seconds(1);
        main.set_feedback_selection(index);
    });
    let weak = main.as_weak();
    main.on_choose_knowledge_duration(move |index| {
        assert_eq!(index, 3);
        let main = weak.unwrap();
        main.set_knowledge_seconds(30);
        main.set_knowledge_selection(index);
    });
    let precise_knowledge = Rc::new(Cell::new(0));
    let captured = precise_knowledge.clone();
    let weak = main.as_weak();
    main.on_set_knowledge_duration(move |value| {
        captured.set(value);
        let main = weak.unwrap();
        main.set_knowledge_seconds(value);
        main.set_knowledge_options(options(&[
            "5 秒",
            "8 秒",
            "15 秒",
            "30 秒",
            "31 秒（自定）",
        ]));
        main.set_knowledge_selection(4);
        true
    });
    let precise_feedback = Rc::new(Cell::new(0));
    let captured = precise_feedback.clone();
    let weak = main.as_weak();
    main.on_set_feedback(move |value| {
        captured.set(value);
        let main = weak.unwrap();
        main.set_feedback_seconds(value);
        main.set_feedback_selection(1);
        true
    });

    main.show().unwrap();
    paint(&adapter);
    let menu_x = main.get_settings_left() + main.get_settings_width() - 120.0;
    let precise_x = main.get_settings_left() + main.get_settings_width() - 32.0;
    let content_top = main.get_settings_content_top();

    click(&main, &adapter, menu_x, content_top + 72.0);
    for _ in 0..3 {
        key(&main, &adapter, Key::UpArrow);
    }
    key(&main, &adapter, Key::Return);
    assert_eq!(main.get_feedback_seconds(), 1);
    assert_eq!(main.get_knowledge_seconds(), 8);
    assert_eq!(main.get_feedback_display(), "1 秒");

    click(&main, &adapter, menu_x, content_top + 120.0);
    for _ in 0..2 {
        key(&main, &adapter, Key::DownArrow);
    }
    key(&main, &adapter, Key::Return);
    assert_eq!(main.get_knowledge_seconds(), 30);
    assert_eq!(main.get_feedback_seconds(), 1);

    click(&main, &adapter, precise_x, content_top + 120.0);
    key(&main, &adapter, Key::UpArrow);
    key(&main, &adapter, Key::Return);
    assert_eq!(precise_knowledge.get(), 31);
    assert_eq!(main.get_knowledge_display(), "31 秒（自定）");
    assert_eq!(precise_feedback.get(), 0);
    click(&main, &adapter, precise_x, content_top + 120.0);
    key(&main, &adapter, Key::UpArrow);
    key(&main, &adapter, Key::Escape);
    assert_eq!(
        precise_knowledge.get(),
        31,
        "Escape cancels the custom draft"
    );

    click(&main, &adapter, precise_x, content_top + 72.0);
    key(&main, &adapter, Key::UpArrow);
    key(&main, &adapter, Key::Return);
    assert_eq!(precise_feedback.get(), 2);
    assert_eq!(main.get_feedback_display(), "2 秒");
    assert_eq!(main.get_knowledge_seconds(), 31);

    if std::env::var_os("TRY_UI_PREVIEW_DIR").is_some() {
        for (name, dark) in [("settings_dark", true), ("settings_light", false)] {
            main.set_dark_theme(dark);
            save_preview(name, &paint(&adapter));
        }
    }
}

#[test]
fn a_plain_enter_can_reach_an_empty_field_below_the_opening_cue() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_prompt("Read the entire cue first. ".repeat(24).into());
    card.set_formula_input_allowed(false);
    let weak = card.as_weak();
    card.on_submit_answer(move |_| weak.unwrap().set_input_error("Enter an answer".into()));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.invoke_focus_practice();
    paint(&adapter);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    assert!(card.get_focused_answer_clipped());

    // The first PageDown should move one viewport or less.
    card.invoke_prepare_card_shortcut();
    key(&card, &adapter, Key::PageDown);
    let distance = -card.get_content_scroll_y();
    assert!(distance > 0.0 && distance <= card.get_visible_content_height());
    assert!(card.get_answer_footer_top() > 24.0 + card.get_visible_content_height());

    // Simulate the native pre-dispatch reveal, then deliver Enter once.
    card.invoke_focus_new_question_type();
    paint(&adapter);
    assert!(card.get_focused_answer_clipped());
    card.invoke_resume_answer_input();
    assert!(!card.get_focused_answer_clipped());
    assert!(card.get_input_error().is_empty());
    key(&card, &adapter, Key::Return);
    assert_eq!(card.get_input_error(), "Enter an answer");
    assert!(card.get_answer_footer_top() < 24.0 + card.get_visible_content_height());

    card.set_input_error("".into());
    card.invoke_focus_new_question_type();
    paint(&adapter);
    assert!(card.get_focused_answer_clipped());
    card.invoke_open_context_menu(70.0, 70.0);
    paint(&adapter);
    assert!(!card.get_focused_answer_clipped());
    key(&card, &adapter, Key::Escape);
    assert!(card.get_input_error().is_empty());
    assert_eq!(card.get_content_scroll_y(), 0.0);
    key(&card, &adapter, Key::Return);
    assert_eq!(card.get_input_error(), "Enter an answer");
    card.hide().unwrap();
}

#[test]
fn clipped_formula_input_recovers_enter_paging_and_menu_dismissal() {
    use slint::platform::WindowEvent;

    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_prompt("Evaluate".into());
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    let math = card.global::<MathInputState>();
    math.set_practice(true);
    math.set_open(true);
    math.set_keypad_expanded(true);
    let submissions = Rc::new(Cell::new(0));
    let count = submissions.clone();
    card.on_submit_answer(move |_| count.set(count.get() + 1));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    card.invoke_focus_practice();
    paint(&adapter);
    // The symbols page is taller than the outer viewport.
    click(
        &card,
        &adapter,
        math.get_keypad_left() + math.get_keypad_width() * 0.75,
        math.get_keypad_top() - 22.0,
    );
    let scroll_to_keys = || {
        card.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(18.0, 80.0),
            delta_x: 0.0,
            delta_y: -1000.0,
        });
        paint(&adapter);
        assert!(
            card.get_answer_footer_top() < 24.0,
            "{}",
            card.get_answer_footer_top()
        );
    };
    scroll_to_keys();
    // Mirror the native pre-dispatch step for Enter.
    assert!(card.get_focused_answer_clipped());
    card.invoke_resume_answer_input();
    key(&card, &adapter, Key::Return);
    assert_eq!(submissions.get(), 1);
    assert!(math.get_keypad_expanded());
    scroll_to_keys();
    let position = card.get_content_scroll_y();
    // Another pointer event after scrolling must not lose the first key
    // or pull the viewport back to the formula.
    assert!(card.get_focused_answer_clipped());
    card.invoke_prepare_card_shortcut();
    card.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(18.0, 81.0),
    });
    paint(&adapter);
    assert_eq!(card.get_content_scroll_y(), position);
    key(&card, &adapter, Key::PageUp);
    assert!(card.get_content_scroll_y() > position);
    card.invoke_focus_practice();
    paint(&adapter);
    scroll_to_keys();
    card.invoke_open_context_menu(70.0, 70.0);
    paint(&adapter);
    key(&card, &adapter, Key::Escape);
    assert!(!card.get_context_menu_open());
    assert_eq!(submissions.get(), 1);
    key(&card, &adapter, Key::Return);
    assert_eq!(submissions.get(), 2);
    card.hide().unwrap();
}

#[test]
fn paging_from_a_short_choice_keeps_keyboard_navigation() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_prompt("Choose".into());
    card.set_answer_mode(1);
    card.set_options(ModelRc::new(VecModel::from(vec![
        AnswerOption {
            label: "First".into(),
            ..Default::default()
        },
        AnswerOption {
            label: "A much longer alternative. ".repeat(20).into(),
            ..Default::default()
        },
        AnswerOption {
            label: "Third".into(),
            ..Default::default()
        },
    ])));
    let chosen = Rc::new(Cell::new(-1));
    let selected = chosen.clone();
    card.on_choose_answer(move |index| selected.set(index));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.invoke_focus_practice();
    key(&card, &adapter, Key::Tab);
    key(&card, &adapter, Key::DownArrow);
    key(&card, &adapter, Key::Return);
    assert_eq!(chosen.get(), 0);
    key(&card, &adapter, Key::PageDown);
    assert!(card.invoke_option_center_y(0) < 0.0);
    key(&card, &adapter, Key::Home);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    card.hide().unwrap();
}

#[test]
fn tabbing_across_a_tall_option_keeps_each_choice_visible_and_actionable() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_card_height(288.0);
    card.set_pack_tag("Words".into());
    card.set_prompt("A long cue. ".repeat(20).into());
    card.set_answer_mode(1);
    card.set_options(ModelRc::new(VecModel::from(vec![
        AnswerOption {
            label: "First".into(),
            ..Default::default()
        },
        AnswerOption {
            label: "Very long alternative. ".repeat(13).into(),
            ..Default::default()
        },
        AnswerOption {
            label: "Third".into(),
            ..Default::default()
        },
    ])));
    let chosen = Rc::new(Cell::new(-1));
    let selected = chosen.clone();
    card.on_choose_answer(move |index| selected.set(index));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.invoke_focus_practice();
    key(&card, &adapter, Key::Tab);
    key(&card, &adapter, Key::Tab);
    // The middle option is taller than the viewport. Start with its first line.
    save_preview("tall_option_keyboard_focus", &paint(&adapter));
    let top = card.invoke_option_center_y(0) + 24.0 + 6.0;
    assert!((top - 50.0).abs() <= 1.0, "middle option starts at {top}");
    key(&card, &adapter, Key::Return);
    assert_eq!(chosen.get(), 1);
    key(&card, &adapter, Key::Tab);
    assert!(card.invoke_option_center_y(2) + 24.0 <= 50.5 + card.get_visible_content_height());
    key(&card, &adapter, Key::Space);
    assert_eq!(chosen.get(), 2);
    card.hide().unwrap();
}

#[test]
fn narrowing_the_card_keeps_the_visible_correction_but_respects_reading_the_cue() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.set_resize_available(true);
    card.set_card_width(640.0);
    card.set_card_height(288.0);
    card.set_pack_tag("Words".into());
    card.set_prompt("A long cue. ".repeat(20).into());
    card.set_answer_text("mistake".into());
    card.set_standard_answer("Correct answer".into());
    card.set_formula_input_allowed(false);
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(640, 288));
    card.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.set_feedback(2);
    card.invoke_focus_answer();
    paint(&adapter);
    let resize = |width| {
        card.set_resizing(true);
        paint(&adapter);
        adapter.set_size(PhysicalSize::new(width, 288));
        paint(&adapter);
        card.set_card_width(width as f32);
        card.set_resizing(false);
        paint(&adapter);
    };
    resize(320);
    save_preview("correction_after_narrowing", &paint(&adapter));
    assert!(card.get_answer_footer_top() + 20.0 <= 50.5 + card.get_visible_content_height());
    key(&card, &adapter, Key::Home);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    resize(420);
    resize(320);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    card.hide().unwrap();
}

fn has_accessible_label(card: &PracticeWindow, label: &str) -> bool {
    ItemRc::new_root(WindowInner::from_pub(card.window()).component())
        .visit_descendants(|item| {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|text| text.as_str() == label)
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .is_some()
}

fn text_options<const N: usize>(labels: [&str; N]) -> ModelRc<AnswerOption> {
    ModelRc::new(VecModel::from(
        labels
            .map(|label| AnswerOption {
                label: label.into(),
                ..Default::default()
            })
            .to_vec(),
    ))
}

#[test]
fn choice_feedback_shows_the_answer_independently_of_either_wrong_choice() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    slint::select_bundled_translation("").unwrap();
    card.global::<WindowFrame>().set_enabled(true);
    card.set_dark_theme(false);
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.set_answer_mode(1);
    card.set_pack_tag("英语词汇".into());
    card.set_prompt("hesitate".into());
    // Both the distractors and the answer must paint distinct glyphs on
    // headless runners without CJK fonts. Keep the Chinese feedback labels.
    card.set_standard_answer("pause".into());
    card.set_options(text_options(["rush", "pause", "agree"]));
    card.set_correct_option(1);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    save_preview("practice_choice", &paint(&adapter));
    assert!(has_accessible_label(&card, "rush"));
    let weak = card.as_weak();
    card.on_choose_answer(move |index| {
        let card = weak.unwrap();
        card.set_selected_option(index);
        card.set_feedback(if index == card.get_correct_option() {
            1
        } else {
            2
        });
        card.invoke_focus_answer();
    });
    let x = card.invoke_option_center_x(0);
    let y = card.invoke_option_center_y(0);
    click(&card, &adapter, x, y);
    assert_eq!(card.get_selected_option(), 0);
    let first = paint(&adapter);
    save_preview("practice_choice_correction", &first);
    card.set_feedback(0);
    paint(&adapter);
    click(&card, &adapter, card.invoke_option_center_x(2), y);
    assert_eq!(card.get_selected_option(), 2);
    let second = paint(&adapter);
    assert!(
        first.as_bytes() == second.as_bytes(),
        "the missed choice is visible"
    );
    assert!(!has_accessible_label(&card, "rush"));
    assert!(!has_accessible_label(&card, "agree"));
    assert!(has_accessible_label(&card, "答错了 · 正确答案 · pause"));
    click(&card, &adapter, x, y);
    assert_eq!(card.get_selected_option(), 2);
    card.set_options(ModelRc::default());
    assert!(
        second.as_bytes() == paint(&adapter).as_bytes(),
        "the distractors are visible"
    );
    card.set_standard_answer("wait".into());
    assert!(
        second.as_bytes() != paint(&adapter).as_bytes(),
        "the answer is missing"
    );
    card.hide().unwrap();
}

#[test]
fn judgment_feedback_separates_the_grade_from_the_truth_of_the_statement() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.global::<WindowFrame>().set_enabled(true);
    card.set_answer_mode(2);
    card.set_tag_on_right(true);
    card.set_pack_tag("英语词汇".into());
    card.set_options(text_options(["True", "False"]));
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    for (truth, prompt, symbol, conclusion) in [
        (0, "precise → 精确", "✓", "原句正确"),
        (1, "precise → 模糊", "✕", "原句有误"),
    ] {
        for (grade, result) in [(1, "答对了"), (2, "答错了")] {
            slint::select_bundled_translation("").unwrap();
            card.set_feedback(0);
            card.set_prompt(prompt.into());
            card.set_standard_answer(symbol.into());
            card.set_correct_option(truth);
            card.set_selected_option(if grade == 1 { truth } else { 1 - truth });
            paint(&adapter);
            card.set_feedback(grade);
            let frame = paint(&adapter);
            assert!(has_accessible_label(
                &card,
                &format!("{result} · {conclusion}")
            ));
            assert!(!has_accessible_label(&card, "True"));
            assert!(!has_accessible_label(&card, "False"));
            assert!(card.get_answer_area_height() >= card.get_answer_natural_height());
            assert_eq!(card.get_content_scroll_y(), 0.0);
            let name = if truth == 0 { "true" } else { "false" };
            let outcome = if grade == 1 { "correct" } else { "missed" };
            save_preview(&format!("practice_{name}_{outcome}"), &frame);
        }
    }
    slint::select_bundled_translation("en").unwrap();
    card.set_show_practice_hints(false);
    card.set_show_pack_tags(false);
    card.set_prompt("Two is an odd number.".into());
    save_preview("practice_false_english", &paint(&adapter));
    assert!(has_accessible_label(
        &card,
        "Incorrect · The statement is false"
    ));
    card.hide().unwrap();
}

#[test]
fn a_correction_reveals_the_answer_once_without_trapping_the_scroll_position() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.set_card_height(288.0);
    card.set_prompt(
        "A long cue that takes several lines to read. "
            .repeat(9)
            .into(),
    );
    card.set_standard_answer("The standard answer".into());
    card.set_answer_text("My first guess".into());
    card.set_formula_input_allowed(false);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));
    card.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    paint(&adapter);
    card.invoke_focus_practice();
    paint(&adapter);
    let top = || card.get_answer_footer_top() - card.get_answer_row_height();
    let bottom = || 24.0 + card.get_visible_content_height();
    assert!(top() > bottom());
    let correct = || {
        card.set_feedback(2);
        card.invoke_focus_answer();
        paint(&adapter)
    };
    let preview = correct();
    assert!(top() >= 24.0);
    assert!(card.get_answer_footer_top() + 20.0 <= bottom());
    save_preview("practice_long_correction", &preview);
    key(&card, &adapter, Key::Home);
    assert_eq!(card.get_content_scroll_y(), 0.0);

    // For a very long correction, start at its first line, not the last one.
    card.set_feedback(0);
    card.set_standard_answer("A line in a very long answer. ".repeat(15).into());
    paint(&adapter);
    correct();
    assert!(card.get_answer_row_height() > card.get_visible_content_height());
    assert!((top() - 24.0).abs() < 1.0);
    key(&card, &adapter, Key::End);
    assert!(card.get_answer_footer_top() + 20.0 <= bottom());

    // A tall distractor must disappear completely after submission.
    card.set_feedback(0);
    card.set_answer_mode(1);
    card.set_standard_answer("pause".into());
    card.set_options(ModelRc::new(VecModel::from(vec![
        AnswerOption {
            label: "hurry".into(),
            ..Default::default()
        },
        AnswerOption {
            label: "A much longer alternative. ".repeat(20).into(),
            ..Default::default()
        },
        AnswerOption {
            label: "pause".into(),
            ..Default::default()
        },
    ])));
    card.set_selected_option(0);
    card.set_correct_option(2);
    paint(&adapter);
    card.invoke_focus_new_question_type();
    assert!(card.get_stacked_options());
    assert!(card.get_answer_row_height() > card.get_visible_content_height());
    let chosen = Rc::new(Cell::new(-1));
    let selected = chosen.clone();
    card.on_choose_answer(move |index| selected.set(index));
    key(&card, &adapter, Key::End);
    click(
        &card,
        &adapter,
        card.invoke_option_center_x(2),
        card.invoke_option_center_y(2),
    );
    assert_eq!(chosen.get(), 2);
    card.invoke_focus_new_question_type();
    let preview = correct();
    assert!(card.get_answer_row_height() < card.get_visible_content_height());
    assert!(card.get_answer_footer_top() <= 50.5 + card.get_visible_content_height());
    assert!(top() >= 50.0);
    key(&card, &adapter, Key::Home);
    assert_eq!(card.get_content_scroll_y(), 0.0);
    save_preview("practice_stacked_feedback", &preview);
    card.hide().unwrap();
}

#[test]
fn a_recording_notice_keeps_shortcuts_visible_and_success_is_more_than_color() {
    let adapter = software_window();
    let card = PracticeWindow::new().unwrap();
    slint::select_bundled_translation("en").unwrap();
    card.global::<Theme>().set_motion(MotionPreference::Reduced);
    card.set_card_height(288.0);
    card.set_prompt("hesitate".into());
    card.set_formula_input_allowed(false);
    card.set_learning_unavailable(true);
    card.show().unwrap();
    adapter.set_size(PhysicalSize::new(320, 288));

    let with_hint = paint(&adapter);
    save_preview("practice_recording_notice", &with_hint);
    let position = card.get_answer_footer_top();
    card.set_show_practice_hints(false);
    let notice_only = paint(&adapter);
    assert!(footer_has_text(&card, &notice_only));
    assert!(notice_only.as_bytes() != with_hint.as_bytes());
    assert_eq!(card.get_answer_footer_top(), position);

    card.set_learning_unavailable(false);
    assert!(!footer_has_text(&card, &paint(&adapter)));
    card.set_input_error("Enter an answer".into());
    save_preview("practice_empty_answer", &paint(&adapter));
    card.set_input_error("".into());
    card.set_answer_text("pause".into());
    card.set_feedback(1);
    let success = paint(&adapter);
    assert!(footer_has_text(&card, &success));
    save_preview("practice_success", &success);
    card.hide().unwrap();
}
