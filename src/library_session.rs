//! A published library and its local progress. A successful save is the only
//! point at which a candidate replaces the library seen by the desktop.
mod cleanup;
mod reviews;

use crate::i18n::InterfaceLanguage;
use crate::knowledge::{AppResult, Library, Preferences};
use crate::learning::{Learner, Origin, PackSummary, ReviewToken};
use crate::practice::{self, PreparedQuestion, Question, QuestionKey};
use crate::storage::Store;
use crate::tr;
use rand::Rng;
use std::cell::{Cell, Ref, RefCell};
use std::sync::Arc;

pub struct LibrarySession {
    current: RefCell<Library>,
    saved_packs: Cell<bool>,
    store: Arc<Store>,
    learner: RefCell<Learner>,
    reviews: reviews::ReviewWriter,
}

#[must_use]
pub struct Commit {
    pub cards_changed: bool,
    pub question_display_changed: bool,
    pub language: Option<InterfaceLanguage>,
    pub history_warning: Option<String>,
}

pub struct Draw<T> {
    pub question: Question,
    pub prepared: PreparedQuestion,
    pub image: Option<T>,
}

fn busy() -> String {
    tr!("题库正在处理另一项操作，请稍后重试。").to_owned()
}

impl LibrarySession {
    pub fn open(store: Store) -> AppResult<Self> {
        let library = store.load()?;
        let session = Self::new(Arc::new(store), library);
        session.saved_packs.set(true);
        Ok(session)
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn new(store: Arc<Store>, library: Library) -> Self {
        let mut learner = Learner::for_session(&store);
        if let Err(error) = cleanup::resume(&store, &mut learner, &library) {
            log::warn!(target: "try::storage", "event=history_cleanup_pending reason={error}");
        }
        Self {
            current: RefCell::new(library),
            saved_packs: Cell::new(false),
            store,
            learner: RefCell::new(learner),
            reviews: reviews::ReviewWriter::default(),
        }
    }

    pub fn borrow(&self) -> Ref<'_, Library> {
        self.current.borrow()
    }

    /// Choose, load and prepare from one published snapshot. Merely showing
    /// knowledge must never open the learning file or start a review.
    pub fn draw<T>(
        &self,
        previous: Option<&QuestionKey>,
        now: i64,
        rng: &mut impl Rng,
        images: impl practice::ImageSource<T>,
    ) -> AppResult<Draw<T>> {
        let library = self.current.try_borrow().map_err(|_| busy())?;
        if library.settings.knowledge_only {
            let (question, image) = practice::select_available(&library, previous, rng, images)?;
            let prepared = PreparedQuestion::knowledge(&question.card);
            return Ok(Draw {
                question,
                prepared,
                image,
            });
        }
        self.finish_review();
        self.learner
            .try_borrow_mut()
            .map_err(|_| busy())?
            .prepare_for_draw(&library, now);
        // Loaders may query diagnostics. Keep a shared borrow during the
        // callback so a nested draw or answer cannot mutate this snapshot.
        let (question, image) = self
            .learner
            .borrow()
            .select_available(&library, previous, now, rng, images)?;
        let mode = library.card_answer_mode(&question.key.pack_id, &question.key.card_id);
        let prepared = PreparedQuestion::new(&question.card, mode, rng)?;
        Ok(Draw {
            question,
            prepared,
            image,
        })
    }

    /// A passive reminder may wait through a content edit before the first
    /// interaction. Never put the retired snapshot back into recent history.
    pub fn presented(
        &self,
        question: &Question,
        prepared: &PreparedQuestion,
        now: i64,
        origin: Origin,
    ) -> Option<ReviewToken> {
        let library = self.current.try_borrow().ok()?;
        // The tray preference controls the next draw, never the open card.
        if prepared.knowledge_only
            || question.key.resolve(&library)? != &question.card
            || !question.card.supports(prepared.mode)
        {
            return None;
        }
        self.finish_review();
        self.learner
            .try_borrow_mut()
            .ok()?
            .presented(question, prepared.mode, now, origin)
    }

    pub fn answer(&self, token: &ReviewToken, correct: bool, now: i64) -> AppResult<bool> {
        let library = self.current.try_borrow().map_err(|_| busy())?;
        self.finish_review();
        self.learner
            .try_borrow_mut()
            .map_err(|_| busy())?
            .answer(&library, token, correct, now)
    }

    pub fn is_learning_active(&self) -> bool {
        self.reviews.active() || self.learner.borrow().is_loaded()
    }

    pub fn pack_summary(&self, pack_id: &str, now: i64) -> PackSummary {
        self.finish_review();
        self.learner
            .borrow()
            .pack_summary(&self.current.borrow(), pack_id, now)
    }

    /// Keep the published settings visible to nested readers while editing.
    /// No callback runs while the candidate is swapped in for the atomic write.
    pub fn commit_preferences(
        &self,
        edit: impl FnOnce(&mut Preferences<'_>) -> AppResult<()>,
    ) -> AppResult<Commit> {
        let settings = {
            let current = self.current.try_borrow().map_err(|_| busy())?;
            let mut settings = current.settings.clone();
            edit(&mut Preferences {
                settings: &mut settings,
                packs: &current.packs,
            })?;
            settings
        };
        let mut current = self.current.try_borrow_mut().map_err(|_| busy())?;
        let previous = std::mem::replace(&mut current.settings, settings);
        // new() also accepts arbitrary in-memory libraries. Only reuse pack
        // validation after this session has successfully saved them once.
        let result = if self.saved_packs.get() {
            self.store.save_preferences(&current)
        } else {
            self.store.save(&current)
        };
        if let Err(error) = result {
            current.settings = previous;
            return Err(error);
        }
        self.saved_packs.set(true);
        Ok(Commit {
            cards_changed: false,
            question_display_changed: current.settings.knowledge_only != previous.knowledge_only
                || current.settings.interface_language != previous.interface_language
                || current.settings.card_answer_modes != previous.card_answer_modes,
            language: (current.settings.interface_language != previous.interface_language)
                .then_some(current.settings.interface_language),
            history_warning: None,
        })
    }

    /// Err means this edit did not commit. A warning always accompanies a
    /// successful publication and belongs to this operation alone.
    pub fn commit(&self, edit: impl FnOnce(&mut Library) -> AppResult<()>) -> AppResult<Commit> {
        // A nested read is allowed while collecting an edit. A nested writer
        // must fail *before* saving either file or replacing the outer edit.
        let next = {
            let current = self.current.try_borrow().map_err(|_| busy())?;
            let mut draft = current.clone();
            edit(&mut draft)?;
            draft
        };
        let mut current = self.current.try_borrow_mut().map_err(|_| busy())?;
        let language = (next.settings.interface_language != current.settings.interface_language)
            .then_some(next.settings.interface_language);
        let cards_changed = !current
            .packs
            .iter()
            .map(|p| (&p.id, &p.cards))
            .eq(next.packs.iter().map(|p| (&p.id, &p.cards)));
        let mut learner = if cards_changed {
            self.finish_review();
            Some(self.learner.try_borrow_mut().map_err(|_| busy())?)
        } else {
            None
        };
        let pending = if let Some(learner) = learner.as_deref_mut() {
            cleanup::prepare(&self.store, learner, &current, &next)?
        } else {
            None
        };
        self.store.save(&next)?;
        *current = next;
        self.saved_packs.set(true);
        let history = match (learner, pending) {
            (Some(mut learner), Some(task)) => task.finish(&mut learner, &current),
            (Some(mut learner), None) => learner.reconcile(&current),
            (None, _) => Ok(()),
        };
        Ok(Commit {
            cards_changed,
            question_display_changed: true,
            language,
            history_warning: history.err(),
        })
    }
}
