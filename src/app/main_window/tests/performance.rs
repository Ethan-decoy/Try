//! Measure synchronous desktop work without opening a native window.
//! No machine-dependent timing assertions in the default test suite.
use super::*;
use crate::test_support::paint;
use std::time::Instant;

#[test]
#[ignore = "times real library callbacks and software rendering on temporary profiles"]
fn desktop_library_latency_small() {
    measure_library(5, 4);
}

#[test]
#[ignore = "times the maximum number of cards on a temporary profile"]
fn desktop_library_latency_large() {
    measure_library(10, 2000);
}

fn measure_library(packs: usize, rows: usize) {
    let mut library = Library::default();
    let sample = &library.packs[1];
    library.packs = (0..packs)
        .map(|p| {
            let mut pack = sample.clone();
            pack.id = format!("pack_{p}");
            pack.name = format!("Words {p}");
            pack.cards = (0..rows)
                .map(|i| {
                    let mut card = sample.cards[i % sample.cards.len()].clone();
                    card.id = Some(format!("c{i}"));
                    card.prompt = format!("Word {i}");
                    card
                })
                .collect();
            pack
        })
        .collect();
    library.settings.enabled_pack_ids = library.packs.iter().map(|p| p.id.clone()).collect();
    library.settings.interface_animations = false;
    let adapter = crate::test_support::software_window();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path().to_owned()).unwrap();
    store.save(&library).unwrap();
    let floating = Rc::new(FloatingWindow::new(&library.settings));
    drop(library);
    let app = App::from_session(LibrarySession::open(store).unwrap(), floating).unwrap();
    let window = MainWindow::new().unwrap();
    app.main_window.replace(Some(window.clone_strong()));
    bindings::connect(&app, &window);
    app.refresh();
    adapter.set_size(slint::PhysicalSize::new(880, 640));
    window.show().unwrap();
    paint(&adapter);
    paint(&adapter);
    let mut samples = Vec::new();
    for i in 0..7 {
        let measure = |action: &mut dyn FnMut()| {
            let start = Instant::now();
            action();
            let callback = start.elapsed();
            paint(&adapter);
            [callback.as_micros(), start.elapsed().as_micros()]
        };
        let refresh = measure(&mut || app.refresh());
        let select = measure(&mut || window.invoke_select_pack((i + 1) % 2));
        assert_eq!(window.get_selected_index(), (i + 1) % 2);
        let toggle = measure(&mut || window.invoke_toggle_card(0, (i / 2) % 2 != 0));
        assert_eq!(
            window.get_cards().row_data(0).unwrap().enabled,
            (i / 2) % 2 != 0
        );
        window.set_current_tab(1);
        paint(&adapter);
        let interval = measure(&mut || assert!(window.invoke_set_interval(30 + i + 1)));
        let tags = measure(&mut || window.invoke_set_show_pack_tags(i % 2 != 0));
        let saved = app.store.load().unwrap();
        assert_eq!(saved.settings.interval_minutes as i32, 30 + i + 1);
        assert_eq!(saved.settings.show_pack_tags, i % 2 != 0);
        window.invoke_select_pack(window.get_selected_index());
        paint(&adapter);
        samples.push(serde_json::json!({
                "refresh": refresh, "select": select, "toggle": toggle, "interval": interval, "tags": tags,
            }));
    }
    println!(
        "{}",
        serde_json::json!({"cards":packs*rows, "callback_and_paint_us":samples})
    );
    window.hide().unwrap();
}
