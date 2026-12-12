use super::*;
use crate::app::pack_transfer::TransferRequest;
use std::os::windows::fs::OpenOptionsExt;
use r#try::learning::Learner;

#[test]
fn locked_history_during_deletion_cannot_resurrect_progress_on_reimport() {
    let (directory, app, window, _) = open_profile(Library::default());
    let original = app.store.load().unwrap();
    let pack = &original.packs[0];
    let path = directory.path().join("prior.json");
    Store::export_pack(&path, pack).unwrap();
    let now = chrono::Utc::now().timestamp();
    let mut first = Learner::new(&app.store);
    first
        .choose(&original, None, now, &mut rand::rng())
        .unwrap();
    let card = pack.cards[0].clone();
    let q = Question {
        key: QuestionKey {
            pack_id: pack.id.clone(),
            card_id: card.id.clone().unwrap(),
        },
        card,
    };
    let token = first
        .presented(&q, AnswerMode::Input, now, LearningOrigin::Manual)
        .unwrap();
    assert!(first.answer(&original, &token, true, now).unwrap());
    assert_eq!(first.pack_summary(&original, &pack.id, now).assessed, 1);
    drop(first);

    let history = directory.path().join("learning_state.json");
    let locked = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&history)
        .unwrap();
    window.invoke_select_pack(0);
    window.invoke_delete_pack();
    window.invoke_confirm_delete();
    assert!(
        !app.store
            .load()
            .unwrap()
            .packs
            .iter()
            .any(|p| p.id == pack.id)
    );
    assert!(window.get_message_is_error());
    drop(locked);

    app.start_pack_transfer(TransferRequest::Import {
        path,
        animated: false,
    });
    await_pack_transfer(&app, &window);
    assert!(!window.get_pack_transfer_failed());
    let after = app.store.load().unwrap();
    assert!(after.packs.iter().any(|p| p.id == pack.id));
    let mut learner = Learner::new(&app.store);
    learner.choose(&after, None, now, &mut rand::rng()).unwrap();
    assert_eq!(learner.pack_summary(&after, &pack.id, now).assessed, 0);
}
