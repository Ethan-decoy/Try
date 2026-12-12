//! Durable V1 profiles must stay editable when grading or media availability changes.
use std::{fs, io::Cursor};
use r#try::{
    knowledge::{AnswerMode, Library},
    learning::{Learner, Origin},
    media,
    practice::{self, PreparedQuestion},
    reminder_schedule::PracticePause,
    storage::Store,
};

#[test]
fn unavailable_first_pass_cards_do_not_starve_review_or_change_participation() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_owned()).unwrap();
    let mut lib = Library::default();
    let pack = &mut lib.packs[0];
    lib.settings.enabled_pack_ids = vec![pack.id.clone()];
    pack.cards.truncate(1);
    let mut learner = Learner::new(&store);
    let now = 1_800_000_000;
    let mut rng = rand::rng();
    let seen = learner.choose(&lib, None, now, &mut rng).unwrap().unwrap();
    let token = learner
        .presented(&seen, AnswerMode::Input, now, Origin::Manual)
        .unwrap();
    assert!(learner.answer(&lib, &token, true, now).unwrap());
    let mut missing = seen.card.clone();
    missing.prompt_image = Some("a".repeat(64));
    for id in ["missing_a", "missing_b"] {
        missing.id = Some(id.into());
        lib.packs[0].cards.push(missing.clone());
    }
    let original = lib.clone();
    let mut attempts = 0;
    let (question, image) = learner
        .choose_available(&lib, None, now + 60, &mut rng, |id| {
            attempts += 1;
            store.media().load(id)
        })
        .unwrap();
    assert_eq!(attempts, 1);
    assert_eq!(question.key, seen.key);
    assert!(image.is_none());
    assert_eq!(lib, original);
    let (repaired, image) = learner
        .choose_available(&lib, None, now + 60, &mut rng, |_| Ok(()))
        .unwrap();
    assert_ne!(repaired.key, seen.key);
    assert!(image.is_some());
    lib.packs[0].cards.remove(0);
    assert!(
        learner
            .choose_available(&lib, None, now + 60, &mut rng, |id| store.media().load(id))
            .is_err()
    );
}

#[test]
fn unavailable_images_are_tried_once_each_before_repeating_the_last_usable_card() {
    use rand::{SeedableRng, rngs::StdRng};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_owned()).unwrap();
    let mut lib = Library::default();
    let pack = &mut lib.packs[0];
    lib.settings.enabled_pack_ids = vec![pack.id.clone()];
    let mut card = pack.cards[0].clone();
    let previous = practice::QuestionKey {
        pack_id: pack.id.clone(),
        card_id: card.id.clone().unwrap(),
    };
    pack.cards.truncate(1);
    for i in 0..128 {
        card.id = Some(format!("missing_{i}"));
        card.prompt_image = Some(format!("{:064x}", i % 32));
        pack.cards.push(card.clone());
    }
    let original = lib.clone();
    let now = 1_800_000_000;
    let mut rng = StdRng::seed_from_u64(18);
    let mut learner = Learner::new(&store);
    for display in [true, false] {
        let mut seen = std::collections::BTreeSet::new();
        let load = |id: &str| {
            assert!(seen.insert(id.to_string()));
            Err::<(), _>("missing".into())
        };
        let (question, image) = if display {
            practice::select_available(&lib, Some(&previous), &mut rng, load)
        } else {
            learner.choose_available(&lib, Some(&previous), now, &mut rng, load)
        }
        .unwrap();
        assert_eq!(seen.len(), 32);
        assert_eq!(question.key, previous);
        assert_eq!(image, None);
        assert_eq!(lib, original);
        assert_eq!(learner.is_loaded(), !display);
        assert!(!dir.path().join("learning_state.json").exists());
    }
}

#[test]
fn stricter_equivalence_applies_to_new_content_without_blocking_old_profiles() {
    for correct in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_owned()).unwrap();
        let mut library = Library::default();
        let pack = &mut library.packs[0];
        let id = pack.id.clone();
        let mut card = serde_json::json!({
            "id":"v1", "prompt":"Q", "answer":"x^12", "answer_latex":"x^{12}",
            "distractors":[{"text":"x¹²","latex":"x¹²"},{"text":"z"}]
        });
        if !correct {
            card["answer"] = "z".into();
            card.as_object_mut().unwrap().remove("answer_latex");
            card["distractors"][1] = serde_json::json!({"text":"x^12","latex":"x^{12}"});
        }
        pack.cards = vec![serde_json::from_value(card).unwrap()];
        library.set_pack_enabled(&id, correct).unwrap();
        let path = dir.path().join("state.json");
        let old = serde_json::to_vec(&library).unwrap();
        fs::write(&path, &old).unwrap();
        let mut loaded = store.load().unwrap();
        assert_eq!(fs::read(&path).unwrap(), old);
        assert_eq!(loaded, library);
        let pack = loaded.packs[0].clone();
        assert!(loaded.import(pack.clone(), true).is_err());
        assert!(
            loaded
                .save_card(&id, Some("v1"), pack.cards[0].clone())
                .is_err()
        );
        if correct {
            let q =
                PreparedQuestion::new(&pack.cards[0], AnswerMode::MultipleChoice, &mut rand::rng())
                    .unwrap();
            for (i, option) in q.options.iter().enumerate() {
                assert_eq!(q.accepts_choice(i), Some(option.text != "z"));
            }
        }
        loaded.settings.feedback_seconds = 13;
        store.save(&loaded).unwrap();
        assert_eq!(store.load().unwrap(), loaded);
        let mut fixed = pack.cards[0].clone();
        fixed.distractors[0].text = "x¹⁴".into();
        fixed.distractors[0].latex = Some("x¹⁴".into());
        loaded.save_card(&id, Some("v1"), fixed).unwrap();
        loaded.packs[0].validate().unwrap();
    }
}

#[test]
fn missing_media_allows_pause_expiry_settings_and_individual_repairs() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_owned()).unwrap();
    let mut library = Library::default();
    library.packs[0].cards[0].prompt_image = Some("a".repeat(64));
    library.packs[0].cards[1].prompt_image = Some("b".repeat(64));
    library.settings.pause = PracticePause::Timed {
        until: chrono::Utc::now().timestamp() - 60,
        minutes: 10,
    };
    assert!(store.save(&library).is_err());
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_vec(&library).unwrap(),
    )
    .unwrap();
    let mut loaded = store.load().unwrap();
    assert_eq!(loaded.settings.pause, PracticePause::None);
    loaded.settings.feedback_seconds = 12;
    store.save(&loaded).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 3)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let replacement = media::normalize(bytes.get_ref()).unwrap();
    store
        .media()
        .install(&replacement.id, &replacement.png)
        .unwrap();
    loaded.packs[0].cards[0].prompt_image = Some(replacement.id);
    store.save(&loaded).unwrap();
    assert_eq!(store.load().unwrap(), loaded);
    let mut bad = loaded.clone();
    bad.packs[0].cards[2].prompt_image = Some("b".repeat(64));
    assert!(store.save(&bad).is_err());
    assert_eq!(store.load().unwrap(), loaded);
    loaded.packs[0].cards[1].prompt_image = None;
    store.save(&loaded).unwrap();
    assert_eq!(store.load().unwrap(), loaded);
}
