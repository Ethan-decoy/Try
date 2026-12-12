use rand::{SeedableRng, rngs::StdRng};
use std::fs;
use std::sync::Arc;
use r#try::knowledge::{AnswerMode, KnowledgePack};
use r#try::learning::{Learner, Origin, ReviewToken};
use r#try::library_session::LibrarySession;
use r#try::practice::{PreparedQuestion, Question, QuestionKey};
use r#try::storage::Store;

const NOW: i64 = 1_800_000_000;
const PACK: &str = "user_pack";

fn fixture() -> (tempfile::TempDir, Arc<Store>, KnowledgePack) {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path().into()).unwrap());
    let mut library = store.load().unwrap();
    let pack = KnowledgePack::from_json(br#"{"format":"try","schema_version":1,"id":"user_pack","name":"words","cards":[{"id":"item","prompt":"one","answer":"uno"}]}"#).unwrap();
    library.import(pack.clone(), false).unwrap();
    store.save(&library).unwrap();
    let mut learner = Learner::new(&store);
    learner
        .choose(&library, None, NOW, &mut rand::rng())
        .unwrap();
    let question = Question {
        key: QuestionKey {
            pack_id: PACK.into(),
            card_id: "item".into(),
        },
        card: pack.cards[0].clone(),
    };
    let token = learner
        .presented(&question, AnswerMode::Input, NOW, Origin::Manual)
        .unwrap();
    assert!(learner.answer(&library, &token, true, NOW).unwrap());
    assert_eq!(learner.pack_summary(&library, PACK, NOW).assessed, 1);
    (directory, store, pack)
}

fn reopen(store: &Arc<Store>) -> LibrarySession {
    LibrarySession::new(store.clone(), store.load().unwrap())
}

fn recorded(store: &Store) -> usize {
    let library = store.load().unwrap();
    let mut learner = Learner::new(store);
    learner
        .choose(&library, None, NOW, &mut rand::rng())
        .unwrap();
    learner.pack_summary(&library, PACK, NOW).assessed
}

fn input_for(question: &Question) -> PreparedQuestion {
    PreparedQuestion::new(&question.card, AnswerMode::Input, &mut rand::rng()).unwrap()
}

fn large_review(store: &Arc<Store>) -> (LibrarySession, ReviewToken) {
    let session = reopen(store);
    let _ = session
        .commit(|lib| {
            let pack = lib.packs.iter_mut().find(|p| p.id == PACK).unwrap();
            for n in 0..1024 {
                let mut card = pack.cards[0].clone();
                card.id = Some(format!("card{n}"));
                pack.cards.push(card);
            }
            Ok(())
        })
        .unwrap();
    session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    let mut token = None;
    for card in &session
        .borrow()
        .packs
        .iter()
        .find(|p| p.id == PACK)
        .unwrap()
        .cards
    {
        let question = Question {
            key: QuestionKey {
                pack_id: PACK.into(),
                card_id: card.id.clone().unwrap(),
            },
            card: card.clone(),
        };
        token = session.presented(&question, &input_for(&question), NOW, Origin::Manual);
    }
    (session, token.unwrap())
}

#[test]
fn deferred_review_is_saved_once_before_closing_or_retiring_its_card() {
    let (_dir, store, _) = fixture();
    let (session, token) = large_review(&store);
    session.submit_answer(&token, true, NOW).unwrap();
    assert!(!session.answer(&token, false, NOW).unwrap());
    session.flush_answers().unwrap();
    assert_eq!(recorded(&store), 2);
    drop(session);
    let session = reopen(&store);
    session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    let question = Question {
        key: QuestionKey {
            pack_id: PACK.into(),
            card_id: "card1023".into(),
        },
        card: session
            .borrow()
            .packs
            .iter()
            .find(|p| p.id == PACK)
            .unwrap()
            .cards[1024]
            .clone(),
    };
    let token = session
        .presented(&question, &input_for(&question), NOW, Origin::Manual)
        .unwrap();
    session.submit_answer(&token, true, NOW).unwrap();
    let _ = session
        .commit(|lib| lib.delete_card(PACK, "card1023"))
        .unwrap();
    drop(session);
    assert_eq!(recorded(&store), 1);
}

#[test]
fn deferred_review_on_immediate_exit_keeps_the_profile_lock_until_saved() {
    let (_dir, store, _) = fixture();
    let (session, token) = large_review(&store);
    session.submit_answer(&token, true, NOW).unwrap();
    drop(session);
    assert_eq!(recorded(&store), 2);
}

#[test]
fn failed_deferred_review_reports_once_and_permits_retry_without_a_double_score() {
    let (dir, store, _) = fixture();
    let (session, token) = large_review(&store);
    let _ = session
        .commit_preferences(|draft| {
            draft.settings.interface_language = r#try::i18n::InterfaceLanguage::English;
            Ok(())
        })
        .unwrap();
    let path = dir.path().join("learning_state.json");
    let saved = dir.path().join("saved.json");
    fs::rename(&path, &saved).unwrap();
    session.submit_answer(&token, true, NOW).unwrap();
    assert_eq!(session.pack_summary(PACK, NOW).assessed, 1);
    assert!(
        session
            .flush_answers()
            .unwrap_err()
            .starts_with("Cannot read practice history")
    );
    session.flush_answers().unwrap();
    assert!(!path.exists());
    fs::rename(saved, path).unwrap();
    session.submit_answer(&token, true, NOW).unwrap();
    session.flush_answers().unwrap();
    assert_eq!(recorded(&store), 2);
    assert!(!session.answer(&token, false, NOW).unwrap());
}

#[test]
fn preference_edits_publish_only_after_validation_and_keep_the_packs_in_place() {
    let (dir, store, _) = fixture();
    let session = reopen(&store);
    let cards = session.borrow().packs[0].cards.as_ptr();
    let before = session.borrow().settings.clone();
    let history = fs::read(dir.path().join("learning_state.json")).unwrap();
    let commit = session
        .commit_preferences(|draft| {
            draft.settings.interval_minutes = 11;
            assert_eq!(session.borrow().settings, before);
            assert!(session.commit(|_| Ok(())).is_err());
            assert!(session.commit_preferences(|_| Ok(())).is_err());
            draft.set_card_enabled(PACK, "item", false)
        })
        .unwrap();
    assert!(!commit.cards_changed && commit.history_warning.is_none());
    assert_eq!(session.borrow().packs[0].cards.as_ptr(), cards);
    assert!(!session.borrow().is_enabled(PACK));
    assert_eq!(session.borrow().settings.interval_minutes, 11);
    let published = store.load().unwrap();
    assert!(
        session
            .commit_preferences(|draft| {
                draft.settings.interval_minutes = 0;
                Ok(())
            })
            .is_err()
    );
    assert!(
        session
            .commit_preferences(|draft| {
                draft.settings.enabled_pack_ids.push("retired".into());
                Ok(())
            })
            .is_err()
    );
    assert!(
        session
            .commit_preferences(|draft| {
                draft
                    .settings
                    .card_answer_modes
                    .entry(PACK.into())
                    .or_default()
                    .insert("item".into(), AnswerMode::TrueFalse);
                Ok(())
            })
            .is_err()
    );
    assert_eq!(*session.borrow(), published);
    assert_eq!(store.load().unwrap(), published);
    assert_eq!(
        fs::read(dir.path().join("learning_state.json")).unwrap(),
        history
    );
}

#[test]
fn failed_preferences_save_does_not_change_the_live_library_or_next_edit() {
    let (dir, store, _) = fixture();
    let session = reopen(&store);
    let path = dir.path().join("state.json");
    let saved = dir.path().join("backup.json");
    fs::rename(&path, &saved).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(
        session
            .commit_preferences(|draft| draft.set_pack_enabled(PACK, false))
            .is_err()
    );
    assert!(session.borrow().is_enabled(PACK));
    fs::remove_dir(&path).unwrap();
    fs::rename(saved, path).unwrap();
    let _ = session
        .commit_preferences(|draft| {
            draft.settings.interval_minutes = 27;
            Ok(())
        })
        .unwrap();
    assert!(store.load().unwrap().is_enabled(PACK));
    assert_eq!(*session.borrow(), store.load().unwrap());
}

#[test]
fn a_delayed_reminder_cannot_reinsert_a_retired_question() {
    let (dir, store, pack) = fixture();
    let session = reopen(&store);
    let old = Question {
        key: QuestionKey {
            pack_id: PACK.into(),
            card_id: "item".into(),
        },
        card: pack.cards[0].clone(),
    };
    let next = session
        .draw(Some(&old.key), NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap()
        .question;
    assert_ne!(next.key.pack_id, PACK);
    let mut changed = pack.clone();
    changed.cards[0].answer = "eins".into();
    let _ = session.commit(|lib| lib.import(changed, true)).unwrap();
    assert!(
        session
            .presented(&old, &input_for(&old), NOW, Origin::Reminder)
            .is_none()
    );
    let _ = session.commit(|lib| lib.delete_pack(PACK)).unwrap();
    assert!(
        session
            .presented(&old, &input_for(&old), NOW, Origin::Reminder)
            .is_none()
    );
    let token = session
        .presented(&next, &input_for(&next), NOW, Origin::Manual)
        .unwrap();
    assert!(session.answer(&token, true, NOW).unwrap());
    let data = fs::read_to_string(dir.path().join("learning_state.json")).unwrap();
    assert!(!data.contains(PACK));
}

#[test]
fn switching_modes_cannot_score_a_single_presentation_twice() {
    for reverse in [false, true] {
        let (dir, store, _) = fixture();
        let session = reopen(&store);
        session
            .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
            .unwrap();
        let question = {
            let library = session.borrow();
            let (pack, card) = library
                .participating_cards()
                .find(|(_, card)| card.supports(AnswerMode::MultipleChoice))
                .unwrap();
            Question {
                key: QuestionKey {
                    pack_id: pack.id.clone(),
                    card_id: card.id.clone().unwrap(),
                },
                card: card.clone(),
            }
        };
        let input = session
            .presented(&question, &input_for(&question), NOW, Origin::Manual)
            .unwrap();
        let choice = input
            .clone()
            .with_mode(&question, AnswerMode::MultipleChoice)
            .unwrap();
        let (first, other) = if reverse {
            (choice, input)
        } else {
            (input, choice)
        };
        assert!(session.answer(&first, true, NOW).unwrap());
        let path = dir.path().join("learning_state.json");
        let saved = fs::read(&path).unwrap();
        assert_eq!(session.answer(&other, false, NOW), Ok(false));
        assert_eq!(saved, fs::read(path).unwrap());
        let history: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        let key = serde_json::to_value(&question.key).unwrap();
        let matching: Vec<_> = history["reviews"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|review| review["key"] == key)
            .collect();
        assert_eq!(matching.len(), 1);
        assert_eq!(
            matching[0]["mode"],
            if reverse { "multiple_choice" } else { "input" }
        );
        let restart = reopen(&store);
        restart
            .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
            .unwrap();
        assert!(restart.is_learning_active());
    }
}

#[test]
fn a_tray_mode_change_only_affects_the_next_draw() {
    let (_dir, store, _) = fixture();
    let session = reopen(&store);
    let practice = session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    let _ = session
        .commit(|lib| {
            lib.settings.knowledge_only = true;
            Ok(())
        })
        .unwrap();
    let token = session
        .presented(
            &practice.question,
            &practice.prepared,
            NOW,
            Origin::Reminder,
        )
        .expect("a waiting quiz remains answerable");
    assert!(session.answer(&token, true, NOW).unwrap());
    let display = session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    assert!(display.prepared.knowledge_only);
    let _ = session
        .commit(|lib| {
            lib.settings.knowledge_only = false;
            Ok(())
        })
        .unwrap();
    assert!(
        session
            .presented(&display.question, &display.prepared, NOW, Origin::Reminder)
            .is_none()
    );
}

#[test]
fn display_only_draw_and_nested_edits_cannot_activate_or_mutate_the_profile() {
    let (dir, store, _) = fixture();
    let file = dir.path().join("learning_state.json");
    let history = fs::read(&file).unwrap();
    let session = reopen(&store);
    let _ = session
        .commit(|draft| {
            assert!(session.commit(|nested| nested.delete_pack(PACK)).is_err());
            draft.settings.knowledge_only = true;
            Ok(())
        })
        .unwrap();
    let draw = session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    assert!(draw.prepared.knowledge_only);
    assert!(
        session
            .presented(&draw.question, &draw.prepared, NOW, Origin::Manual)
            .is_none()
    );
    assert!(!session.is_learning_active());
    assert_eq!(fs::read(file).unwrap(), history);
    assert!(store.load().unwrap().packs.iter().any(|p| p.id == PACK));
}

#[test]
fn session_selection_matches_full_verification_across_edits_and_missing_images() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().into()).unwrap());
    let mut lib = store.load().unwrap();
    let pack = lib
        .packs
        .iter_mut()
        .find(|p| p.supports(AnswerMode::MultipleChoice))
        .unwrap();
    pack.cards.truncate(5);
    let id = pack.id.clone();
    let card = pack.cards[0].id.clone().unwrap();
    pack.cards[1].prompt_image = Some("a".repeat(64));
    lib.settings.enabled_pack_ids = vec![id.clone()];
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_vec(&lib).unwrap(),
    )
    .unwrap();
    let session = reopen(&store);
    let reference_dir = tempfile::tempdir().unwrap();
    let reference_store = Store::open(reference_dir.path().into()).unwrap();
    let mut reference = Learner::new(&reference_store);
    let mut left = StdRng::seed_from_u64(813);
    let mut right = left.clone();
    let mut previous = None;
    let mut image_attempts = 0;
    for i in 0..36 {
        let now = NOW + i * 3600;
        if matches!(i, 8 | 12 | 16 | 20 | 24 | 28) {
            let change = session
                .commit(|library| match i {
                    8 | 24 => library.set_card_enabled(&id, &card, i == 24),
                    12 | 28 => library.set_all_answer_modes(
                        &id,
                        if i == 12 {
                            AnswerMode::MultipleChoice
                        } else {
                            AnswerMode::Input
                        },
                    ),
                    _ => {
                        let pack = library.packs.iter_mut().find(|pack| pack.id == id).unwrap();
                        if i == 16 {
                            pack.cards[0].aliases.push("alternative".into());
                        } else {
                            pack.cards[1].prompt_image = None;
                        }
                        Ok(())
                    }
                })
                .unwrap();
            assert!(change.history_warning.is_none());
            reference.reconcile(&session.borrow()).unwrap();
        }
        let draw = session
            .draw(previous.as_ref(), now, &mut left, |_: &str| {
                image_attempts += 1;
                assert!(session.is_learning_active());
                assert!(session.pack_summary(&id, now).participating > 0);
                assert!(
                    session
                        .draw(None, now, &mut rand::rng(), |_: &str| Ok(()))
                        .is_err()
                );
                Err::<(), _>("missing".into())
            })
            .unwrap();
        let library = session.borrow();
        let (q, _) = reference
            .choose_available(&library, previous.as_ref(), now, &mut right, |_| {
                Err::<(), _>("missing".into())
            })
            .unwrap();
        assert_eq!(draw.question.key, q.key, "draw {i}");
        let mode = library.card_answer_mode(&q.key.pack_id, &q.key.card_id);
        assert_eq!(
            draw.prepared,
            PreparedQuestion::new(&q.card, mode, &mut right).unwrap()
        );
        let actual = session
            .presented(&draw.question, &draw.prepared, now, Origin::Manual)
            .unwrap();
        let expected = reference.presented(&q, mode, now, Origin::Manual).unwrap();
        if i % 6 != 0 {
            assert!(session.answer(&actual, i % 3 != 0, now).unwrap());
            assert!(
                reference
                    .answer(&library, &expected, i % 3 != 0, now)
                    .unwrap()
            );
        }
        previous = Some(q.key);
    }
    assert!(image_attempts > 0);
    assert_eq!(
        fs::read(dir.path().join("learning_state.json")).unwrap(),
        fs::read(reference_dir.path().join("learning_state.json")).unwrap()
    );
}

#[test]
fn one_missing_directory_excludes_all_unreadable_images_for_this_draw_only() {
    struct EmptyDirectory<'a>(&'a mut usize);
    impl r#try::practice::ImageSource<()> for EmptyDirectory<'_> {
        fn load(&mut self, _id: &str) -> Result<(), String> {
            *self.0 += 1;
            Err("missing directory".into())
        }
        fn available_ids(&self) -> Option<std::collections::HashSet<String>> {
            Some(Default::default())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().into()).unwrap());
    let mut lib = store.load().unwrap();
    let pack = &mut lib.packs[0];
    lib.settings.enabled_pack_ids = vec![pack.id.clone()];
    pack.cards.truncate(1);
    let previous = QuestionKey {
        pack_id: pack.id.clone(),
        card_id: pack.cards[0].id.clone().unwrap(),
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 3)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let image = r#try::media::normalize(bytes.get_ref()).unwrap();
    for i in 0..128 {
        let mut card = pack.cards[0].clone();
        card.id = Some(format!("picture_{i}"));
        card.prompt_image = Some(if i == 0 {
            image.id.clone()
        } else {
            format!("{i:064x}")
        });
        pack.cards.push(card);
    }
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_vec(&lib).unwrap(),
    )
    .unwrap();
    let session = reopen(&store);
    let mut rng = StdRng::seed_from_u64(726);
    for display in [false, true] {
        let _ = session
            .commit(|library| {
                library.settings.knowledge_only = display;
                Ok(())
            })
            .unwrap();
        let mut calls = 0;
        let fallback = session
            .draw(Some(&previous), NOW, &mut rng, EmptyDirectory(&mut calls))
            .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(fallback.question.key, previous);
        let restored = session
            .draw(Some(&previous), NOW, &mut rng, |_: &str| Ok(()))
            .unwrap();
        assert!(restored.image.is_some());
        assert_ne!(restored.question.key, previous);
    }
    let missing = session
        .draw(Some(&previous), NOW, &mut rng, store.media())
        .unwrap();
    assert_eq!(missing.question.key, previous);
    store.media().install(&image.id, &image.png).unwrap();
    let restored = session
        .draw(Some(&previous), NOW, &mut rng, store.media())
        .unwrap();
    assert_eq!(restored.question.key.card_id, "picture_0");
    assert_eq!(restored.image.unwrap().height, 3);
}

#[test]
fn a_cold_replacement_with_the_same_id_retires_the_previous_answer() {
    let (_dir, store, pack) = fixture();
    let session = reopen(&store);
    let mut other = pack.clone();
    other.cards[0].answer = "eins".into();
    let change = session.commit(|lib| lib.import(other, true)).unwrap();
    assert!(change.history_warning.is_none());
    assert!(!session.is_learning_active());
    assert!(
        session
            .commit(|lib| lib.import(pack, true))
            .unwrap()
            .history_warning
            .is_none()
    );
    assert_eq!(recorded(&store), 0);
}

#[test]
fn a_missing_library_must_not_replace_user_history_with_starter_content() {
    let (dir, store, _) = fixture();
    let path = dir.path().join("state.json");
    let history = dir.path().join("learning_state.json");
    let before = fs::read(&history).unwrap();
    fs::write(dir.path().join("pending_history.json"), b"not a receipt").unwrap();
    fs::rename(&path, dir.path().join("previous.json")).unwrap();
    assert!(store.load().is_err());
    assert!(!path.exists());
    assert_eq!(fs::read(history).unwrap(), before);
}

#[test]
fn malformed_cleanup_metadata_is_preserved_and_cannot_authorize_history_writes() {
    let (dir, store, _) = fixture();
    let path = dir.path().join("pending_history.json");
    let history = dir.path().join("learning_state.json");
    let before = fs::read(&history).unwrap();
    let mut old = store.load().unwrap();
    old.delete_pack(PACK).unwrap();
    store.save(&old).unwrap();
    fs::write(&path, b"broken").unwrap();
    let session = reopen(&store);
    assert_eq!(fs::read(history).unwrap(), before);
    assert_eq!(fs::read(path).unwrap(), b"broken");
    let saved = session
        .commit(|lib| {
            lib.settings.feedback_seconds = 2;
            Ok(())
        })
        .unwrap();
    assert!(saved.history_warning.is_none());
    assert_eq!(store.load().unwrap().settings.feedback_seconds, 2);
}

#[test]
fn pending_cleanup_waits_for_the_original_history_after_restart() {
    let (dir, store, pack) = fixture();
    let history = dir.path().join("learning_state.json");
    let held = dir.path().join("held");
    let pending = dir.path().join("pending_history.json");
    let session = reopen(&store);
    fs::rename(&history, &held).unwrap();
    fs::create_dir(&history).unwrap();
    let change = session.commit(|lib| lib.delete_pack(PACK)).unwrap();
    assert!(change.history_warning.is_some());
    let receipt = fs::read(&pending).unwrap();
    drop(session);
    fs::remove_dir(&history).unwrap();

    let session = reopen(&store);
    assert_eq!(fs::read(&pending).unwrap(), receipt);
    let draw = session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    assert!(
        session
            .presented(&draw.question, &draw.prepared, NOW, Origin::Manual)
            .is_none()
    );
    assert!(
        session
            .commit(|lib| lib.import(pack.clone(), false))
            .is_err()
    );
    assert_eq!(fs::read(&pending).unwrap(), receipt);
    assert!(!history.exists());
    fs::rename(&held, &history).unwrap();
    let change = session.commit(|lib| lib.import(pack, false)).unwrap();
    assert!(change.history_warning.is_none());
    assert!(!pending.exists());
    assert_eq!(recorded(&store), 0);
}

#[test]
fn a_loaded_history_cannot_be_retired_while_its_file_is_missing() {
    for failed_save in [false, true] {
        let (dir, store, pack) = fixture();
        let session = reopen(&store);
        let draw = session
            .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
            .unwrap();
        assert_ne!(draw.question.key.pack_id, PACK);
        let history = dir.path().join("learning_state.json");
        let held = dir.path().join("held");
        let pending = dir.path().join("pending_history.json");
        fs::rename(&history, &held).unwrap();
        if failed_save {
            fs::create_dir(&history).unwrap();
        }
        let change = session.commit(|lib| lib.delete_pack(PACK)).unwrap();
        assert!(change.history_warning.is_some());
        if failed_save {
            fs::remove_dir(&history).unwrap();
        }
        let receipt = fs::read(&pending).unwrap();
        assert!(
            session
                .commit(|lib| lib.import(pack.clone(), false))
                .is_err()
        );
        let token = session
            .presented(&draw.question, &draw.prepared, NOW, Origin::Manual)
            .unwrap();
        assert!(session.answer(&token, true, NOW).is_err());
        assert!(!history.exists());
        assert_eq!(fs::read(&pending).unwrap(), receipt);
        fs::rename(&held, &history).unwrap();
        let change = session.commit(|lib| lib.import(pack, false)).unwrap();
        assert!(change.history_warning.is_none());
        assert!(!pending.exists());
        assert_eq!(recorded(&store), 0);
        assert!(session.answer(&token, true, NOW).unwrap());
    }
}

#[test]
fn a_missing_history_keeps_the_receipt_even_when_nothing_changed_in_memory() {
    let (dir, store, _) = fixture();
    let session = reopen(&store);
    let draw = session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    let key = draw.question.key;
    assert_ne!(key.pack_id, PACK);
    let history = dir.path().join("learning_state.json");
    let held = dir.path().join("held");
    let pending = dir.path().join("pending_history.json");
    fs::rename(&history, &held).unwrap();
    let change = session
        .commit(|lib| lib.delete_card(&key.pack_id, &key.card_id))
        .unwrap();
    assert!(change.history_warning.is_some());
    assert!(pending.exists());
    assert!(!history.exists());
    drop(session);
    fs::rename(&held, &history).unwrap();
    let _session = reopen(&store);
    assert!(!pending.exists());
    assert_eq!(recorded(&store), 1);
}

#[test]
fn deleting_an_unanswered_first_card_does_not_create_a_history_or_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().into()).unwrap());
    let session = reopen(&store);
    let draw = session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    let token = session
        .presented(&draw.question, &draw.prepared, NOW, Origin::Manual)
        .unwrap();
    let key = &draw.question.key;
    let change = session
        .commit(|lib| lib.delete_card(&key.pack_id, &key.card_id))
        .unwrap();
    assert!(change.history_warning.is_none());
    assert!(!session.answer(&token, true, NOW).unwrap());
    assert!(!dir.path().join("learning_state.json").exists());
    assert!(!dir.path().join("pending_history.json").exists());
}

#[test]
#[cfg(windows)]
fn a_subsequent_answer_flushes_pending_removal_before_restart() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, store, _) = fixture();
    let session = reopen(&store);
    let next = session
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    assert_ne!(next.question.key.pack_id, PACK);
    let path = dir.path().join("learning_state.json");
    let locked = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let deleted = session.commit(|lib| lib.delete_pack(PACK)).unwrap();
    assert!(deleted.history_warning.is_some());
    drop(locked);
    let token = session
        .presented(&next.question, &next.prepared, NOW, Origin::Manual)
        .unwrap();
    assert!(session.answer(&token, true, NOW).unwrap());
    drop(session);
    let restart = reopen(&store);
    restart
        .draw(None, NOW, &mut rand::rng(), |_: &str| Ok(()))
        .unwrap();
    assert_eq!(
        restart
            .pack_summary(&next.question.key.pack_id, NOW)
            .effective_reviews,
        1
    );
    assert!(!fs::read_to_string(path).unwrap().contains(PACK));
    assert!(!dir.path().join("pending_history.json").exists());
}

#[test]
#[cfg(windows)]
fn failed_state_write_does_not_retire_progress_even_after_a_restart() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, store, _) = fixture();
    let session = reopen(&store);
    let old = store.load().unwrap();
    let locked = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(dir.path().join("state.json"))
        .unwrap();
    assert!(session.commit(|lib| lib.delete_pack(PACK)).is_err());
    assert_eq!(*session.borrow(), old);
    drop(locked);
    drop(session);
    let resumed = reopen(&store);
    assert_eq!(*resumed.borrow(), old);
    assert_eq!(recorded(&store), 1);
    assert!(!dir.path().join("pending_history.json").exists());
}

#[test]
#[cfg(windows)]
fn pending_deletion_survives_restart_and_only_blocks_reuse_of_its_ids() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, store, pack) = fixture();
    let locked = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(dir.path().join("learning_state.json"))
        .unwrap();
    let session = reopen(&store);
    let saved = session.commit(|lib| lib.delete_pack(PACK)).unwrap();
    assert!(saved.history_warning.is_some());
    assert!(dir.path().join("pending_history.json").is_file());
    drop(session);
    let session = reopen(&store);
    let mut independent = pack.clone();
    independent.id = "other".into();
    let unrelated = session
        .commit(|lib| lib.import(independent, false))
        .unwrap();
    assert!(unrelated.history_warning.is_some());
    let setting = session
        .commit(|lib| {
            lib.settings.knowledge_only = true;
            Ok(())
        })
        .unwrap();
    assert!(setting.history_warning.is_none());
    assert!(
        session
            .commit(|lib| lib.import(pack.clone(), false))
            .is_err()
    );
    assert!(store.load().unwrap().packs.iter().all(|p| p.id != PACK));
    drop(locked);
    let retried = session.commit(|lib| lib.import(pack, false)).unwrap();
    assert!(retried.history_warning.is_none());
    assert!(!dir.path().join("pending_history.json").exists());
    assert_eq!(recorded(&store), 0);
}
