//! At most one writer owns the learner. Never queue a second copy of a
//! profile or allow a late answer to overwrite a deletion.
use super::{LibrarySession, busy};
use crate::knowledge::AppResult;
use crate::learning::{Assessment, Learner, ReviewToken};
use crate::tr;
use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

type Write = JoinHandle<(Learner, AppResult<bool>)>;

#[derive(Default)]
pub(super) struct ReviewWriter {
    task: RefCell<Option<Write>>,
    error: RefCell<Option<String>>,
}

impl ReviewWriter {
    pub(super) fn active(&self) -> bool {
        self.task.borrow().is_some()
    }
}

impl LibrarySession {
    /// Grade against the current snapshot. Small profiles complete inline.
    /// Call flush_answers after the writer has finished to report I/O errors.
    pub fn submit_answer(&self, token: &ReviewToken, correct: bool, now: i64) -> AppResult<()> {
        let library = self.current.try_borrow().map_err(|_| busy())?;
        self.finish_review();
        let mut learner = self.learner.try_borrow_mut().map_err(|_| busy())?;
        let Some(assessment) = learner.assess_answer(&library, token, correct, now)? else {
            return Ok(());
        };
        if !learner.large_history() {
            return learner.record_answer(assessment).map(drop);
        }

        // Start the thread before handing over the learner. Resource limits
        // may prevent spawning, in which case the normal inline write is safe.
        let language = library.settings.interface_language;
        let (send, receive) = mpsc::channel::<(Learner, Assessment)>();
        let task = thread::Builder::new()
            .name("try-review".into())
            .spawn(move || {
                crate::i18n::activate(language);
                let (mut owner, assessment) =
                    receive.recv().expect("session provides one assessment");
                let result = owner.record_answer(assessment);
                (owner, result)
            });
        let Ok(task) = task else {
            return learner.record_answer(assessment).map(drop);
        };
        let owner = std::mem::replace(&mut *learner, Learner::for_session(&self.store));
        if let Err(mpsc::SendError((owner, assessment))) = send.send((owner, assessment)) {
            *learner = owner;
            return learner.record_answer(assessment).map(drop);
        }
        self.reviews.task.replace(Some(task));
        Ok(())
    }

    pub fn answer_pending(&self) -> bool {
        self.reviews
            .task
            .borrow()
            .as_ref()
            .is_some_and(|task| !task.is_finished())
    }

    /// A draw or a content edit may settle the save ahead of the UI timer.
    /// Preserve failures until the UI has a chance to report them once.
    pub(super) fn finish_review(&self) {
        let Some(task) = self.reviews.task.take() else {
            return;
        };
        let error = match task.join() {
            Ok((owner, result)) => {
                self.learner.replace(owner);
                result.err()
            }
            Err(_) => {
                self.learner.borrow_mut().protect_history();
                Some(tr!("保存练习记录时发生异常，请重启 Try 后重试。").to_owned())
            }
        };
        if let Some(error) = error {
            log::warn!(target: "try::storage", "event=review_save_failed reason={error}");
            self.reviews.error.replace(Some(error));
        }
    }

    pub fn flush_answers(&self) -> AppResult<()> {
        self.finish_review();
        self.reviews.error.take().map_or(Ok(()), Err)
    }
}

impl Drop for LibrarySession {
    fn drop(&mut self) {
        // Join before releasing Store's single-writer lock, even on an early
        // event loop exit where the desktop could not poll for completion.
        self.finish_review();
    }
}
