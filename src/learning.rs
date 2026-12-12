//! Personal memory and soft selection, independent of windows and timers.
//! All clock and random inputs are supplied by the caller. Knowledge-only
//! cards must use practice::select_question and never enter this module.

use crate::fsrs6::{self, Memory};
use crate::knowledge::{AnswerMode, AppResult, Card, Library};
use crate::learning_store::{LearningStore, LoadError};
use crate::practice::{self, Question, QuestionKey};
use crate::storage::Store;
use crate::tr;
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};

mod selection;

const TIME_ADAPTER: &str = "elapsed_whole_days_v1";
const MAX_REVIEWS: usize = 4096;
const RECENT_WINDOW: usize = 8;
const COVERAGE_EVERY: u64 = 5;
const WEIGHT_FLOOR: f64 = 0.05;
const URGENCY_CAP: f64 = 4.0;
const FAILURE_BONUS: f64 = 1.0;
const MAX_TIMESTAMP: i64 = 253402300799;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Manual,
    Reminder,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Progress {
    fingerprint: String,
    memory: Memory,
    last_review_at: i64,
    last_review_sequence: u64,
    correct: bool,
    successes: u32,
    failures: u32,
    delayed_reviews: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CardProgress {
    modes: [Option<Progress>; 3],
    last_shown: Option<Presentation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Presentation {
    key: QuestionKey,
    content: String,
    at: i64,
    sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    key: QuestionKey,
    mode: AnswerMode,
    fingerprint: String,
    at: i64,
    sequence: u64,
    correct: bool,
    origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LearningState {
    format: String,
    schema_version: u32,
    model_version: String,
    time_adapter: String,
    presentations: u64,
    packs: BTreeMap<String, BTreeMap<String, CardProgress>>,
    recent: VecDeque<Presentation>,
    reviews: VecDeque<Review>,
}

impl Default for LearningState {
    fn default() -> Self {
        Self {
            format: "try_learning".into(),
            schema_version: 1,
            model_version: fsrs6::MODEL_VERSION.into(),
            time_adapter: TIME_ADAPTER.into(),
            presentations: 0,
            packs: BTreeMap::new(),
            recent: VecDeque::new(),
            reviews: VecDeque::new(),
        }
    }
}

/// Model evidence, not a calibrated confidence interval or public rank.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackSummary {
    pub participating: usize,
    pub assessed: usize,
    pub familiarity: Option<f64>,
    pub current_retrievability: Option<f64>,
    pub weakest_familiarity: Option<f64>,
    pub effective_reviews: u64,
    pub delayed_reviews: u64,
}

/// A capability for the actual card that was presented. It carries no input text.
#[derive(Clone, Debug)]
pub struct ReviewToken {
    key: QuestionKey,
    mode: AnswerMode,
    fingerprint: String,
    at: i64,
    sequence: u64,
    origin: Origin,
}

/// Computed against the still-published question. A writer needs only the
/// assessment and its learner, never the library or the user's answer text.
pub(crate) struct Assessment {
    token: ReviewToken,
    progress: Progress,
}

impl ReviewToken {
    /// Keep the presentation time and sequence when the same card changes answer mode.
    pub fn with_mode(mut self, question: &Question, mode: AnswerMode) -> Option<Self> {
        if !question.card.supports(mode)
            || self.key != question.key
            || self.fingerprint != fingerprint(&question.card, self.mode)
        {
            return None;
        }
        self.mode = mode;
        self.fingerprint = fingerprint(&question.card, mode);
        Some(self)
    }
}

/// Only answering practice activates personal selection. No timer or background
/// work is needed to retry an unavailable file.
pub struct Learner {
    store: LearningStore,
    profile: Profile,
    reconciliation: Reconciliation,
    // A prior file or a durable cleanup receipt rules out first use, even
    // while a dormant profile is unloaded or its file temporarily disappears.
    history_expected: bool,
}

/// Standalone callers may pass a different library at every step. Only the
/// session owns both sides and reconciles every content change before reuse.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reconciliation {
    OnUse,
    OnCommit,
}

enum Profile {
    Unloaded,
    Retry {
        since: i64,
        delay: i64,
    },
    Protected,
    Ready {
        state: LearningState,
        active: bool,
        pending_cleanup: bool,
    },
}

fn digest<T: Serialize>(content: &T) -> String {
    let bytes = serde_json::to_vec(content).expect("fingerprints contain only fixed JSON types");
    format!("{:x}", Sha256::digest(bytes))
}

fn fingerprint(card: &Card, mode: AnswerMode) -> String {
    let original = match mode {
        AnswerMode::Input => digest(&(
            1,
            mode,
            &card.prompt,
            &card.prompt_latex,
            &card.answer,
            &card.answer_latex,
            &card.aliases,
        )),
        AnswerMode::MultipleChoice => digest(&(
            1,
            mode,
            &card.prompt,
            &card.prompt_latex,
            &card.answer,
            &card.answer_latex,
            &card.distractors,
        )),
        AnswerMode::TrueFalse => digest(&(
            1,
            mode,
            card.true_false
                .as_ref()
                .map(|s| (&s.statement, &s.statement_latex, s.is_true)),
        )),
    };
    // Preserve existing text-only records byte-for-byte; a changed visual cue
    // invalidates progress in every mode just like a changed textual cue.
    match &card.prompt_image {
        Some(image) => digest(&(2, original, image)),
        None => original,
    }
}

fn content_stamp(card: &Card) -> String {
    digest(&(1, card))
}

fn key(pack: &str, card: &Card) -> QuestionKey {
    QuestionKey {
        pack_id: pack.into(),
        card_id: card
            .id
            .clone()
            .expect("local cards have stable identifiers"),
    }
}

fn valid_timestamp(at: i64) -> bool {
    (0..=MAX_TIMESTAMP).contains(&at)
}

fn valid_key(key: &QuestionKey) -> bool {
    valid_identifier(&key.pack_id) && valid_identifier(&key.card_id)
}

fn valid_identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl CardProgress {
    fn progress(&self, card: &Card, mode: AnswerMode) -> Option<&Progress> {
        self.modes[mode.index() as usize]
            .as_ref()
            .filter(|p| p.fingerprint == fingerprint(card, mode))
    }
}

impl LearningState {
    pub(crate) fn validate(&self) -> AppResult<()> {
        let invalid = || tr!("练习记录格式无效，请保留原文件。").to_string();
        if self.format != "try_learning"
            || self.schema_version != 1
            || self.model_version != fsrs6::MODEL_VERSION
            || self.time_adapter != TIME_ADAPTER
            || self.presentations == u64::MAX
            || self.packs.len() > 64
            || self.packs.values().map(BTreeMap::len).sum::<usize>()
                > crate::knowledge::MAX_LIBRARY_CARDS
            || self.recent.len() > RECENT_WINDOW
            || self.reviews.len() > MAX_REVIEWS
        {
            return Err(invalid());
        }
        for (pack_id, cards) in &self.packs {
            if !cards.is_empty() && !valid_identifier(pack_id) {
                return Err(invalid());
            }
            for (card_id, card) in cards {
                if !valid_identifier(card_id) {
                    return Err(invalid());
                }
                for progress in card.modes.iter().flatten() {
                    let count = u64::from(progress.successes) + u64::from(progress.failures);
                    if !progress.memory.valid()
                        || !valid_digest(&progress.fingerprint)
                        || !valid_timestamp(progress.last_review_at)
                        || progress.last_review_sequence == 0
                        || progress.last_review_sequence > self.presentations
                        || count == 0
                        || u64::from(progress.delayed_reviews) >= count
                    {
                        return Err(invalid());
                    }
                }
                if let Some(shown) = &card.last_shown
                    && (shown.key.pack_id != *pack_id
                        || shown.key.card_id != *card_id
                        || !self.valid_presentation(shown))
                {
                    return Err(invalid());
                }
            }
        }
        let mut last = 0;
        for shown in &self.recent {
            if !self.valid_presentation(shown) || shown.sequence <= last {
                return Err(invalid());
            }
            last = shown.sequence;
        }
        last = 0;
        for review in &self.reviews {
            if !valid_key(&review.key)
                || !valid_digest(&review.fingerprint)
                || !valid_timestamp(review.at)
                || review.sequence <= last
                || review.sequence > self.presentations
            {
                return Err(invalid());
            }
            last = review.sequence;
        }
        Ok(())
    }

    fn valid_presentation(&self, shown: &Presentation) -> bool {
        valid_key(&shown.key)
            && valid_digest(&shown.content)
            && valid_timestamp(shown.at)
            && shown.sequence > 0
            && shown.sequence <= self.presentations
    }

    fn card(&self, key: &QuestionKey) -> Option<&CardProgress> {
        self.packs.get(&key.pack_id)?.get(&key.card_id)
    }

    fn progress(&self, key: &QuestionKey, card: &Card, mode: AnswerMode) -> Option<&Progress> {
        self.card(key)?.progress(card, mode)
    }

    /// Prune in place. Report even changes that leave the same number of
    /// cards, such as invalidating a single mode after an answer edit.
    fn reconcile(&mut self, library: &Library) -> bool {
        if self.packs.is_empty() && self.recent.is_empty() && self.reviews.is_empty() {
            return false;
        }
        let all: BTreeMap<_, BTreeMap<_, _>> = library
            .packs
            .iter()
            .map(|pack| {
                let cards = pack
                    .cards
                    .iter()
                    .filter_map(|card| card.id.as_deref().map(|id| (id, card)))
                    .collect();
                (pack.id.as_str(), cards)
            })
            .collect();
        let lookup = |key: &QuestionKey| {
            all.get(key.pack_id.as_str())?
                .get(key.card_id.as_str())
                .copied()
        };
        let mut changed = false;
        self.packs.retain(|pack_id, cards| {
            let Some(content) = all.get(pack_id.as_str()) else {
                changed = true;
                return false;
            };
            cards.retain(|card_id, progress| {
                let Some(card) = content.get(card_id.as_str()) else {
                    changed = true;
                    return false;
                };
                for mode in AnswerMode::ALL {
                    let item = &mut progress.modes[mode.index() as usize];
                    if item
                        .as_ref()
                        .is_some_and(|p| p.fingerprint != fingerprint(card, mode))
                    {
                        *item = None;
                        changed = true;
                    }
                }
                if progress
                    .last_shown
                    .as_ref()
                    .is_some_and(|p| p.content != content_stamp(card))
                {
                    progress.last_shown = None;
                    changed = true;
                }
                true
            });
            changed |= cards.is_empty();
            !cards.is_empty()
        });
        let history_len = self.recent.len() + self.reviews.len();
        self.recent
            .retain(|p| lookup(&p.key).is_some_and(|c| p.content == content_stamp(c)));
        self.reviews.retain(|r| lookup(&r.key).is_some());
        changed || history_len != self.recent.len() + self.reviews.len()
    }

    pub fn pack_summary(&self, library: &Library, pack_id: &str, now: i64) -> PackSummary {
        let mut summary = PackSummary::default();
        let mut familiarity = 0.0;
        let mut retrieval = 0.0;
        for (pack, card) in library
            .participating_cards()
            .filter(|(p, _)| p.id == pack_id)
        {
            summary.participating += 1;
            let id = card
                .id
                .as_deref()
                .expect("participating cards have identifiers");
            let mode = library.card_answer_mode(&pack.id, id);
            if let Some(progress) = self
                .packs
                .get(&pack.id)
                .and_then(|cards| cards.get(id))
                .and_then(|state| state.progress(card, mode))
            {
                let f = f64::from(progress.memory.stability).ln_1p();
                summary.assessed += 1;
                familiarity += f;
                retrieval += fsrs6::retrievability(
                    progress.memory,
                    now.saturating_sub(progress.last_review_at),
                );
                summary.weakest_familiarity =
                    Some(summary.weakest_familiarity.map_or(f, |old| old.min(f)));
                summary.effective_reviews +=
                    u64::from(progress.successes) + u64::from(progress.failures);
                summary.delayed_reviews += u64::from(progress.delayed_reviews);
            }
        }
        if summary.assessed != 0 {
            summary.familiarity = Some(familiarity / summary.assessed as f64);
            summary.current_retrievability = Some(retrieval / summary.assessed as f64);
        }
        summary
    }
}

impl Learner {
    fn state(&self) -> Option<&LearningState> {
        match &self.profile {
            Profile::Ready {
                state,
                active: true,
                ..
            } => Some(state),
            _ => None,
        }
    }

    /// Diagnostic status; querying it does not initialize the personal profile.
    pub fn is_loaded(&self) -> bool {
        self.state().is_some()
    }

    pub fn new(store: &Store) -> Self {
        Self {
            store: LearningStore::new(store),
            profile: Profile::Unloaded,
            reconciliation: Reconciliation::OnUse,
            history_expected: false,
        }
    }

    pub(crate) fn for_session(store: &Store) -> Self {
        Self {
            reconciliation: Reconciliation::OnCommit,
            ..Self::new(store)
        }
    }

    pub(crate) fn protect_history(&mut self) {
        self.profile = Profile::Protected;
        self.history_expected = true;
    }

    pub fn choose(
        &mut self,
        library: &Library,
        previous: Option<&QuestionKey>,
        now: i64,
        rng: &mut impl Rng,
    ) -> AppResult<Option<Question>> {
        self.prepare_profile(library, now)?;
        Ok(match self.state() {
            Some(state) => state.select(library, previous, now, rng),
            None => practice::select_question(library, previous, rng),
        })
    }

    fn load_history(&mut self) -> Result<LearningState, LoadError> {
        let loaded = self.store.load_checked(!self.history_expected);
        self.history_expected = !matches!(loaded, Ok(None));
        loaded.map(Option::unwrap_or_default)
    }

    fn prepare_profile(&mut self, library: &Library, now: i64) -> AppResult<()> {
        let delay = match &mut self.profile {
            Profile::Ready { active, .. } => {
                *active = true;
                return Ok(());
            }
            Profile::Protected => return Ok(()),
            Profile::Unloaded => 0,
            Profile::Retry { since, delay } => {
                if (0..*delay).contains(&now.saturating_sub(*since)) {
                    return Ok(());
                }
                (*delay * 2).clamp(1, 60)
            }
        };
        let mut state = self.load_history().map_err(|error| {
            self.profile = match &error {
                LoadError::Unavailable(_) => Profile::Retry { since: now, delay },
                LoadError::Invalid(_) => Profile::Protected,
            };
            error.message()
        })?;
        let pending_cleanup = state.reconcile(library);
        self.profile = Profile::Ready {
            state,
            active: true,
            pending_cleanup,
        };
        Ok(())
    }

    /// Presentation cadence is in-memory until a valid answer is committed.
    /// Dismissing a card never enters the memory update or writes a result.
    pub fn presented(
        &mut self,
        question: &Question,
        mode: AnswerMode,
        now: i64,
        origin: Origin,
    ) -> Option<ReviewToken> {
        if !valid_timestamp(now) {
            return None;
        }
        let Profile::Ready {
            state,
            active: true,
            ..
        } = &mut self.profile
        else {
            return None;
        };
        let sequence = state
            .presentations
            .checked_add(1)
            .filter(|&n| n < u64::MAX)?;
        let shown = Presentation {
            key: question.key.clone(),
            content: content_stamp(&question.card),
            at: now,
            sequence,
        };
        state.presentations = sequence;
        state
            .packs
            .entry(question.key.pack_id.clone())
            .or_default()
            .entry(question.key.card_id.clone())
            .or_default()
            .last_shown = Some(shown.clone());
        state.recent.push_back(shown);
        if state.recent.len() > RECENT_WINDOW {
            state.recent.pop_front();
        }
        Some(ReviewToken {
            key: question.key.clone(),
            mode,
            fingerprint: fingerprint(&question.card, mode),
            at: now,
            sequence,
            origin,
        })
    }

    pub fn answer(
        &mut self,
        library: &Library,
        token: &ReviewToken,
        correct: bool,
        now: i64,
    ) -> AppResult<bool> {
        let Some(assessment) = self.assess_answer(library, token, correct, now)? else {
            return Ok(false);
        };
        self.record_answer(assessment)
    }

    #[cfg(test)]
    fn answer_with(
        &mut self,
        library: &Library,
        token: &ReviewToken,
        correct: bool,
        now: i64,
        save: impl FnOnce(&LearningStore, &LearningState) -> AppResult<()>,
    ) -> AppResult<bool> {
        let Some(assessment) = self.assess_answer(library, token, correct, now)? else {
            return Ok(false);
        };
        self.record_with(assessment, save)
    }

    pub(crate) fn assess_answer(
        &mut self,
        library: &Library,
        token: &ReviewToken,
        correct: bool,
        now: i64,
    ) -> AppResult<Option<Assessment>> {
        let Profile::Ready {
            state,
            active: true,
            pending_cleanup,
        } = &mut self.profile
        else {
            return Ok(None);
        };
        let Some(progress) = state.assess(library, token, correct, now)? else {
            return Ok(None);
        };
        if self.reconciliation == Reconciliation::OnUse {
            *pending_cleanup |= state.reconcile(library);
        }
        Ok(Some(Assessment {
            token: token.clone(),
            progress,
        }))
    }

    pub(crate) fn large_history(&self) -> bool {
        // Count touched cards and log entries, not imported questions. A
        // new profile with many packs still has a tiny first write.
        self.state().is_some_and(|state| {
            state.reviews.len() + state.packs.values().map(BTreeMap::len).sum::<usize>() >= 1024
        })
    }

    pub(crate) fn record_answer(&mut self, assessment: Assessment) -> AppResult<bool> {
        let existing = self.history_expected;
        let written = self.record_with(assessment, |store, state| {
            store.save_checked(state, existing)
        })?;
        self.history_expected |= written;
        Ok(written)
    }

    fn record_with(
        &mut self,
        assessment: Assessment,
        save: impl FnOnce(&LearningStore, &LearningState) -> AppResult<()>,
    ) -> AppResult<bool> {
        let Profile::Ready {
            state,
            pending_cleanup,
            ..
        } = &mut self.profile
        else {
            return Ok(false);
        };
        let token = &assessment.token;
        let progress = assessment.progress;
        let now = progress.last_review_at;
        let correct = progress.correct;
        let Some(slot) = state.mode_mut(token) else {
            // The presented card was removed, possibly followed by reimport.
            return Ok(false);
        };
        // Only this mode and the two ends of the review log change on an
        // answer. Keep those values for rollback instead of cloning all cards.
        let previous = slot.replace(progress);
        let expired = if state.reviews.len() == MAX_REVIEWS {
            state.reviews.pop_front()
        } else {
            None
        };
        state.reviews.push_back(Review {
            key: token.key.clone(),
            mode: token.mode,
            fingerprint: token.fingerprint.clone(),
            at: now,
            sequence: token.sequence,
            correct,
            origin: token.origin,
        });
        if let Err(error) = save(&self.store, state) {
            *state
                .mode_mut(token)
                .expect("saving cannot remove the reviewed card") = previous;
            state.reviews.pop_back();
            if let Some(review) = expired {
                state.reviews.push_front(review);
            }
            return Err(error);
        }
        *pending_cleanup = false;
        Ok(true)
    }
}

impl LearningState {
    fn mode_mut(&mut self, token: &ReviewToken) -> Option<&mut Option<Progress>> {
        let card = self
            .packs
            .get_mut(&token.key.pack_id)?
            .get_mut(&token.key.card_id)?;
        Some(&mut card.modes[token.mode.index() as usize])
    }

    fn assess(
        &self,
        library: &Library,
        token: &ReviewToken,
        correct: bool,
        now: i64,
    ) -> AppResult<Option<Progress>> {
        if token.sequence != self.presentations
            || self.recent.back().is_none_or(|shown| {
                shown.sequence != token.sequence || shown.key != token.key || shown.at != token.at
            })
            || self
                .reviews
                .back()
                .is_some_and(|review| review.sequence >= token.sequence)
        {
            return Ok(None);
        }
        let Some(card) = token.key.resolve(library) else {
            return Ok(None);
        };
        if fingerprint(card, token.mode) != token.fingerprint {
            return Ok(None);
        }
        let previous = self.progress(&token.key, card, token.mode);
        if previous.is_some_and(|p| p.last_review_sequence >= token.sequence) {
            return Ok(None);
        }
        if !valid_timestamp(now)
            || now < token.at
            || previous.is_some_and(|p| now < p.last_review_at)
        {
            return Err(tr!("系统时间早于上次作答，练习记录未更新。").into());
        }
        let delta = previous.map_or(0, |p| now - p.last_review_at);
        let days = u32::try_from(delta / 86400).unwrap_or(u32::MAX);
        let progress = Progress {
            fingerprint: token.fingerprint.clone(),
            memory: fsrs6::reviewed(previous.map(|p| p.memory), days, correct),
            last_review_at: now,
            last_review_sequence: token.sequence,
            correct,
            successes: previous
                .map_or(0, |p| p.successes)
                .saturating_add(u32::from(correct)),
            failures: previous
                .map_or(0, |p| p.failures)
                .saturating_add(u32::from(!correct)),
            delayed_reviews: previous
                .map_or(0, |p| p.delayed_reviews)
                .saturating_add(u32::from(days > 0)),
        };
        Ok(Some(progress))
    }
}

impl Learner {
    pub(crate) fn may_have_history(&self) -> bool {
        self.history_expected || !matches!(self.store.path().try_exists(), Ok(false))
    }

    pub(crate) fn reconcile_pending(&mut self, library: &Library) -> AppResult<()> {
        self.history_expected = true;
        self.reconcile_removal(library)
    }

    /// Ordinary settings changes and display-only practice never load history.
    /// The library is already committed. Keep its cleanup in memory even on
    /// write failure so answering cannot restore records for deleted cards.
    pub fn reconcile(&mut self, library: &Library) -> AppResult<()> {
        let Profile::Ready {
            state,
            active,
            pending_cleanup,
        } = &mut self.profile
        else {
            return Ok(());
        };
        *pending_cleanup |= state.reconcile(library);
        // A first presentation alone never creates a file. Once a history
        // exists, even a no-op cleanup must not retire a missing file's receipt.
        if self.history_expected {
            if *pending_cleanup {
                self.store.save_checked(state, true)?;
            } else {
                self.store.existing_metadata()?;
            }
        }
        *pending_cleanup = false;
        if !*active {
            self.profile = Profile::Unloaded;
        }
        Ok(())
    }

    /// A committed deletion or pack replacement must also prune a dormant
    /// profile. Keep it dormant, including while a failed write awaits retry.
    pub fn reconcile_removal(&mut self, library: &Library) -> AppResult<()> {
        match self.profile {
            Profile::Ready { .. } => return self.reconcile(library),
            Profile::Protected => return Err(tr!("练习记录格式无效，请保留原文件。").into()),
            _ => {}
        }
        let state = self.load_history().map_err(|error| {
            if matches!(error, LoadError::Unavailable(_)) {
                self.profile = Profile::Retry { since: 0, delay: 0 };
            }
            error.message()
        })?;
        self.profile = Profile::Ready {
            state,
            active: false,
            pending_cleanup: false,
        };
        self.reconcile(library)
    }

    pub fn pack_summary(&self, library: &Library, pack_id: &str, now: i64) -> PackSummary {
        self.state().map_or_else(PackSummary::default, |s| {
            s.pack_summary(library, pack_id, now)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{AnswerContent, KnowledgePack, Settings, TrueFalse};
    use rand::{SeedableRng, rngs::StdRng};

    const NOW: i64 = 1_790_000_000;

    #[test]
    fn image_only_conversion_keeps_the_learning_hash_protocol_stable() {
        // Cross-language migration tools must match serde's field order, default
        // omission and UTF-8 encoding, including formulas and Chinese aliases.
        let mut card: Card = serde_json::from_value(serde_json::json!({
            "prompt_image": "a".repeat(64), "id": "picture", "prompt": "识图",
            "answer": "sin(x)", "answer_latex": "\\sin(x)", "aliases": ["正弦", "sin x"],
            "distractors": [{"text": "cos(x)", "latex": "\\cos(x)"}, {"text": "tan(x)"}],
            "true_false": {"statement": "图像对应 sin(x)", "is_true": true, "correction": "✓"}
        }))
        .unwrap();
        assert_eq!(
            AnswerMode::ALL.map(|mode| fingerprint(&card, mode)),
            [
                "e721c073487aa760659c08adaefdb83f9992132a553c103e9cd210e178fe6121",
                "31e8e70a6a7529e21ec22e885c26dc751091ea33cc03765e67263a39139f53bf",
                "830d6afa536ed9bdd282d9edc4a41c4d17664d17b5070467589503eb58fe7380",
            ]
        );
        assert_eq!(
            content_stamp(&card),
            "1aeb9f6faa65e25f925bf93d023da69f308dbedd90adb3ff68569bd8c92683a9"
        );
        card.prompt.clear();
        assert_eq!(
            AnswerMode::ALL.map(|mode| fingerprint(&card, mode)),
            [
                "624890a386b1faddf364306eaaf68658f99cde6bc9ad591153d172f95888a577",
                "f9116cb6304a42751412651a26bac5c481418e93dafb60d0acc0796fa4aa780a",
                "830d6afa536ed9bdd282d9edc4a41c4d17664d17b5070467589503eb58fe7380",
            ]
        );
        assert_eq!(
            content_stamp(&card),
            "421a19beae337712e9834b594f096928db1ae43abd4f480609dfa25add7d4a08"
        );
    }

    fn library(sizes: &[usize]) -> Library {
        let packs: Vec<_> = sizes
            .iter()
            .enumerate()
            .map(|(p, &size)| KnowledgePack {
                format: "try".into(),
                schema_version: 1,
                id: format!("pack_{p}"),
                name: format!("Pack {p}"),
                tag: String::new(),
                description: String::new(),
                cards: (0..size)
                    .map(|c| Card {
                        prompt_image: None,
                        id: Some(format!("q{c}")),
                        prompt: format!("cue{c}"),
                        answer: format!("answer{c}"),
                        prompt_latex: None,
                        answer_latex: None,
                        aliases: vec![],
                        distractors: vec![
                            AnswerContent {
                                text: "other".into(),
                                latex: None,
                            },
                            AnswerContent {
                                text: "different".into(),
                                latex: None,
                            },
                        ],
                        true_false: Some(TrueFalse {
                            statement: format!("cue{c}"),
                            statement_latex: None,
                            is_true: true,
                            correction: format!("answer{c}"),
                            correction_latex: None,
                        }),
                    })
                    .collect(),
            })
            .collect();
        let library = Library {
            format: "try_state".into(),
            schema_version: 1,
            settings: Settings {
                enabled_pack_ids: packs.iter().map(|p| p.id.clone()).collect(),
                ..Settings::default()
            },
            packs,
        };
        library.validate().unwrap();
        library
    }

    fn question(library: &Library, card: usize) -> Question {
        let pack = &library.packs[0];
        Question {
            key: key(&pack.id, &pack.cards[card]),
            card: pack.cards[card].clone(),
        }
    }

    fn loaded(store: &Store, library: &Library) -> Learner {
        let mut learner = Learner::new(store);
        learner
            .choose(library, None, NOW, &mut StdRng::seed_from_u64(7))
            .unwrap();
        learner
    }

    fn review(
        learner: &mut Learner,
        library: &Library,
        card: usize,
        mode: AnswerMode,
        correct: bool,
        now: i64,
    ) -> ReviewToken {
        let token = learner
            .presented(&question(library, card), mode, now, Origin::Manual)
            .unwrap();
        assert!(learner.answer(library, &token, correct, now).unwrap());
        token
    }

    #[test]
    fn binary_result_commits_once_and_restarts_without_changing_content_state() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[4]);
        store.save(&library).unwrap();
        let before = std::fs::read(directory.path().join("state.json")).unwrap();
        let mut learner = loaded(&store, &library);
        assert!(!directory.path().join("learning_state.json").exists());
        let token = review(&mut learner, &library, 0, AnswerMode::Input, true, NOW);
        let saved = std::fs::read(directory.path().join("learning_state.json")).unwrap();
        assert!(!learner.answer(&library, &token, false, NOW + 1).unwrap());
        assert_eq!(
            saved,
            std::fs::read(directory.path().join("learning_state.json")).unwrap()
        );
        let restart = loaded(&store, &library);
        let summary = restart.pack_summary(&library, "pack_0", NOW + 86400 * 7);
        assert_eq!(summary.participating, 4);
        assert_eq!(summary.assessed, 1);
        assert_eq!(summary.effective_reviews, 1);
        assert!(summary.current_retrievability.unwrap() < 0.9);
        assert_eq!(
            before,
            std::fs::read(directory.path().join("state.json")).unwrap()
        );
    }

    #[test]
    fn modes_are_separate_and_content_changes_guard_summary_and_updates() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let mut library = library(&[3]);
        let mut learner = loaded(&store, &library);
        review(&mut learner, &library, 0, AnswerMode::Input, true, NOW);
        library
            .set_card_answer_mode("pack_0", "q0", AnswerMode::TrueFalse)
            .unwrap();
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 0);
        review(
            &mut learner,
            &library,
            0,
            AnswerMode::TrueFalse,
            false,
            NOW + 60,
        );
        library
            .set_card_answer_mode("pack_0", "q0", AnswerMode::Input)
            .unwrap();
        assert_eq!(
            learner
                .pack_summary(&library, "pack_0", NOW)
                .effective_reviews,
            1
        );
        let token = learner
            .presented(
                &question(&library, 0),
                AnswerMode::Input,
                NOW + 86400,
                Origin::Reminder,
            )
            .unwrap();
        library.packs[0].name = "Renamed".into();
        library.packs[0].tag = "New tag".into();
        library.packs[0].cards.reverse();
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 1);
        let card = library.packs[0]
            .cards
            .iter_mut()
            .find(|c| c.id.as_deref() == Some("q0"))
            .unwrap();
        card.answer_latex = Some("x".into());
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 0);
        assert!(!learner.answer(&library, &token, true, NOW + 86400).unwrap());
        learner.reconcile(&library).unwrap();
        let restart = loaded(&store, &library);
        assert_eq!(restart.pack_summary(&library, "pack_0", NOW).assessed, 0);
        library
            .set_card_answer_mode("pack_0", "q0", AnswerMode::TrueFalse)
            .unwrap();
        assert_eq!(restart.pack_summary(&library, "pack_0", NOW).assessed, 1);
    }

    #[test]
    fn every_math_and_judgment_field_has_a_stable_mode_specific_guard() {
        let library = library(&[1]);
        let original = &library.packs[0].cards[0];
        let mut edited = original.clone();
        edited.prompt_latex = Some("x".into());
        assert_ne!(
            fingerprint(original, AnswerMode::Input),
            fingerprint(&edited, AnswerMode::Input)
        );
        assert_ne!(
            fingerprint(original, AnswerMode::MultipleChoice),
            fingerprint(&edited, AnswerMode::MultipleChoice)
        );
        assert_eq!(
            fingerprint(original, AnswerMode::TrueFalse),
            fingerprint(&edited, AnswerMode::TrueFalse)
        );
        edited = original.clone();
        edited.distractors[0].latex = Some("y".into());
        assert_ne!(
            fingerprint(original, AnswerMode::MultipleChoice),
            fingerprint(&edited, AnswerMode::MultipleChoice)
        );
        edited = original.clone();
        edited.true_false.as_mut().unwrap().statement_latex = Some("z".into());
        assert_ne!(
            fingerprint(original, AnswerMode::TrueFalse),
            fingerprint(&edited, AnswerMode::TrueFalse)
        );
        edited = original.clone();
        edited.true_false.as_mut().unwrap().is_true = false;
        assert_ne!(
            fingerprint(original, AnswerMode::TrueFalse),
            fingerprint(&edited, AnswerMode::TrueFalse)
        );
    }

    #[test]
    fn changing_or_removing_a_picture_resets_each_mode_without_changing_text_only_hashes() {
        let library = library(&[1]);
        let original = &library.packs[0].cards[0];
        for mode in AnswerMode::ALL {
            let expected = match mode {
                AnswerMode::Input => digest(&(
                    1,
                    mode,
                    &original.prompt,
                    &original.prompt_latex,
                    &original.answer,
                    &original.answer_latex,
                    &original.aliases,
                )),
                AnswerMode::MultipleChoice => digest(&(
                    1,
                    mode,
                    &original.prompt,
                    &original.prompt_latex,
                    &original.answer,
                    &original.answer_latex,
                    &original.distractors,
                )),
                AnswerMode::TrueFalse => digest(&(
                    1,
                    mode,
                    original
                        .true_false
                        .as_ref()
                        .map(|s| (&s.statement, &s.statement_latex, s.is_true)),
                )),
            };
            assert_eq!(
                fingerprint(original, mode),
                expected,
                "Existing text-only history stays valid"
            );
            let mut changed = original.clone();
            changed.prompt_image = Some("a".repeat(64));
            let first = fingerprint(&changed, mode);
            assert_ne!(first, expected);
            changed.prompt_image = Some("b".repeat(64));
            assert_ne!(fingerprint(&changed, mode), first);
            changed.prompt_image = None;
            assert_eq!(fingerprint(&changed, mode), expected);
        }
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let mut library = library.clone();
        let mut learner = loaded(&store, &library);
        review(&mut learner, &library, 0, AnswerMode::Input, true, NOW);
        library.packs[0].cards[0].prompt_image = Some("a".repeat(64));
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 0);
        learner.reconcile(&library).unwrap();
        assert_eq!(
            loaded(&store, &library)
                .pack_summary(&library, "pack_0", NOW)
                .assessed,
            0
        );
    }

    #[test]
    fn removal_cleans_records_and_disabling_retains_them() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let mut library = library(&[2]);
        let mut learner = loaded(&store, &library);
        review(&mut learner, &library, 0, AnswerMode::Input, true, NOW);
        library.set_card_enabled("pack_0", "q0", false).unwrap();
        learner.reconcile(&library).unwrap();
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 0);
        library.set_card_enabled("pack_0", "q0", true).unwrap();
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 1);
        library.delete_card("pack_0", "q0").unwrap();
        learner.reconcile(&library).unwrap();
        let data = std::fs::read_to_string(directory.path().join("learning_state.json")).unwrap();
        assert!(!data.contains("\"q0\""));
    }

    #[test]
    fn committed_removal_prunes_history_before_identical_reimport_even_when_dormant() {
        for warm in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let store = Store::open(directory.path().into()).unwrap();
            let mut library = library(&[1, 1]);
            let pack = library.packs[0].clone();
            let path = directory.path().join("learning_state.json");
            let mut learner = Learner::new(&store);
            learner.reconcile_removal(&library).unwrap();
            assert!(!learner.is_loaded());
            assert!(!path.exists());
            let mut first = loaded(&store, &library);
            review(&mut first, &library, 0, AnswerMode::Input, true, NOW);
            drop(first);
            if warm {
                learner = loaded(&store, &library);
            }
            library.delete_pack(&pack.id).unwrap();
            learner.reconcile_removal(&library).unwrap();
            assert_eq!(learner.is_loaded(), warm);
            library.import(pack, false).unwrap();
            library.set_pack_enabled("pack_0", true).unwrap();
            let summary = loaded(&store, &library).pack_summary(&library, "pack_0", NOW);
            assert_eq!(summary.participating, 1);
            assert_eq!(summary.assessed, 0);
        }
    }

    #[test]
    fn deletion_invalidates_a_pending_answer_even_after_reimport() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let lib = library(&[2]);
        let mut learner = loaded(&store, &lib);
        let token = learner
            .presented(&question(&lib, 0), AnswerMode::Input, NOW, Origin::Manual)
            .unwrap();
        let mut deleted = lib.clone();
        deleted.delete_card("pack_0", "q0").unwrap();
        learner.reconcile_removal(&deleted).unwrap();
        assert!(!learner.answer(&lib, &token, true, NOW + 1).unwrap());
        assert!(!directory.path().join("learning_state.json").exists());
    }

    #[test]
    fn unavailable_history_during_removal_must_recover_before_practice_can_write() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let lib = library(&[1]);
        let path = directory.path().join("learning_state.json");
        let mut learner = Learner::new(&store);
        std::fs::create_dir(&path).unwrap();
        assert!(learner.reconcile_removal(&lib).is_err());
        std::fs::remove_dir(&path).unwrap();
        assert!(learner.reconcile_removal(&lib).is_err());
        let mut rng = StdRng::seed_from_u64(12);
        let (question, _) = learner
            .choose_available(&lib, None, NOW, &mut rng, |_| Ok(()))
            .unwrap();
        assert!(!learner.is_loaded());
        assert!(
            learner
                .presented(&question, AnswerMode::Input, NOW, Origin::Manual)
                .is_none()
        );
        assert!(!path.exists());
        LearningStore::new(&store)
            .save(&LearningState::default())
            .unwrap();
        learner.reconcile_removal(&lib).unwrap();
        assert!(!learner.is_loaded());
        learner
            .choose_available(&lib, None, NOW + 1, &mut rng, |_| Ok(()))
            .unwrap();
        assert!(learner.is_loaded());
    }

    #[test]
    fn initial_selection_keeps_pruning_pending_until_an_explicit_cleanup() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let mut lib = library(&[2]);
        let mut first = loaded(&store, &lib);
        review(&mut first, &lib, 0, AnswerMode::Input, true, NOW);
        let path = directory.path().join("learning_state.json");
        let before = std::fs::read(&path).unwrap();
        let original = lib.clone();
        lib.delete_card("pack_0", "q0").unwrap();
        let mut restart = loaded(&store, &lib);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        restart.reconcile_removal(&lib).unwrap();
        restart.reconcile_removal(&lib).unwrap();
        assert_eq!(
            loaded(&store, &original)
                .pack_summary(&original, "pack_0", NOW)
                .assessed,
            0
        );
    }

    #[cfg(windows)]
    #[test]
    fn failed_cleanup_cannot_resurrect_removed_progress_on_retry_or_answer() {
        use std::os::windows::fs::OpenOptionsExt;
        for warm in [true, false] {
            for retry in [true, false] {
                let directory = tempfile::tempdir().unwrap();
                let store = Store::open(directory.path().into()).unwrap();
                let mut lib = library(&[2]);
                let mut learner = loaded(&store, &lib);
                review(&mut learner, &lib, 0, AnswerMode::Input, true, NOW);
                if !warm {
                    learner = Learner::new(&store);
                }
                let original = lib.clone();
                lib.delete_card("pack_0", "q0").unwrap();
                let lock = std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(directory.path().join("learning_state.json"))
                    .unwrap();
                assert!(learner.reconcile_removal(&lib).is_err());
                assert_eq!(learner.is_loaded(), warm);
                drop(lock);
                if retry {
                    learner.reconcile_removal(&lib).unwrap();
                    assert_eq!(learner.is_loaded(), warm);
                } else {
                    learner
                        .choose(&original, None, NOW + 1, &mut StdRng::seed_from_u64(4))
                        .unwrap();
                    review(&mut learner, &original, 1, AnswerMode::Input, true, NOW + 1);
                }
                let restart = loaded(&store, &original);
                assert!(
                    restart
                        .state()
                        .unwrap()
                        .card(&question(&original, 0).key)
                        .is_none()
                );
                assert_eq!(
                    restart.pack_summary(&original, "pack_0", NOW + 1).assessed,
                    usize::from(!retry)
                );
            }
        }
    }

    #[test]
    fn transient_read_failure_recovers_without_losing_or_replaying_history() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[1]);
        let path = directory.path().join("learning_state.json");
        let mut first = loaded(&store, &library);
        review(&mut first, &library, 0, AnswerMode::Input, true, NOW);
        drop(first);
        let saved = std::fs::read(&path).unwrap();
        let mut learner = Learner::new(&store);
        let mut rng = StdRng::seed_from_u64(11);
        #[cfg(windows)]
        let lock = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap()
        };
        #[cfg(not(windows))]
        {
            std::fs::rename(&path, directory.path().join("held")).unwrap();
            std::fs::create_dir(&path).unwrap();
        }
        assert!(learner.choose(&library, None, NOW, &mut rng).is_err());
        assert!(!learner.is_loaded());
        #[cfg(windows)]
        drop(lock);
        #[cfg(not(windows))]
        {
            std::fs::remove_dir(&path).unwrap();
            std::fs::rename(directory.path().join("held"), &path).unwrap();
        }
        learner.choose(&library, None, NOW + 1, &mut rng).unwrap();
        assert_eq!(
            learner
                .pack_summary(&library, "pack_0", NOW)
                .effective_reviews,
            1
        );
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        review(&mut learner, &library, 0, AnswerMode::Input, false, NOW + 2);
        assert_eq!(
            loaded(&store, &library)
                .pack_summary(&library, "pack_0", NOW + 2)
                .effective_reviews,
            2
        );
    }

    #[test]
    fn retries_preserve_the_profile_if_the_file_disappears_during_recovery() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[1]);
        let path = directory.path().join("learning_state.json");
        let mut learner = Learner::new(&store);
        let mut rng = StdRng::seed_from_u64(7);
        std::fs::create_dir(&path).unwrap();
        assert!(learner.choose(&library, None, NOW, &mut rng).is_err());
        std::fs::remove_dir(&path).unwrap();
        assert!(learner.choose(&library, None, NOW + 1, &mut rng).is_err());
        let q = learner
            .choose(&library, None, NOW + 1, &mut rng)
            .unwrap()
            .unwrap();
        assert!(
            learner
                .presented(&q, AnswerMode::Input, NOW + 1, Origin::Manual)
                .is_none()
        );
        assert!(!path.exists());
        LearningStore::new(&store)
            .save(&LearningState::default())
            .unwrap();
        learner.choose(&library, None, NOW + 2, &mut rng).unwrap();
        assert!(learner.is_loaded());
    }

    #[test]
    fn corrupt_or_future_profiles_are_preserved_and_fallback_is_usable() {
        for bytes in [
            b"not json".as_slice(),
            br#"{"format":"try_learning","schema_version":99}"#.as_slice(),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let store = Store::open(directory.path().into()).unwrap();
            let path = directory.path().join("learning_state.json");
            std::fs::write(&path, bytes).unwrap();
            let library = library(&[2]);
            let mut learner = Learner::new(&store);
            let mut rng = StdRng::seed_from_u64(3);
            learner.reconcile(&library).unwrap();
            assert!(!learner.is_loaded());
            assert!(learner.reconcile_removal(&library).is_err());
            assert!(learner.choose(&library, None, NOW, &mut rng).is_err());
            let selected = learner
                .choose(&library, None, NOW + 86400, &mut rng)
                .unwrap()
                .unwrap();
            assert!(
                learner
                    .presented(&selected, AnswerMode::Input, NOW, Origin::Manual)
                    .is_none()
            );
            assert_eq!(bytes, std::fs::read(&path).unwrap());
        }
    }

    #[test]
    fn failed_save_does_not_commit_memory_and_can_recover() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[1]);
        let mut learner = loaded(&store, &library);
        let token = learner
            .presented(
                &question(&library, 0),
                AnswerMode::Input,
                NOW,
                Origin::Manual,
            )
            .unwrap();
        let path = directory.path().join("learning_state.json");
        std::fs::create_dir(&path).unwrap(); // Cannot atomically replace a directory with a file.
        assert!(learner.answer(&library, &token, true, NOW).is_err());
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 0);
        std::fs::remove_dir(&path).unwrap();
        assert!(learner.answer(&library, &token, true, NOW).unwrap());
        assert_eq!(
            loaded(&store, &library)
                .pack_summary(&library, "pack_0", NOW)
                .effective_reviews,
            1
        );
    }

    #[test]
    fn failed_answer_restores_existing_progress_and_both_ends_of_a_full_review_log() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let lib = library(&[1]);
        let mut learner = loaded(&store, &lib);
        review(&mut learner, &lib, 0, AnswerMode::Input, true, NOW);
        let Profile::Ready { state, .. } = &mut learner.profile else {
            unreachable!()
        };
        let first = state.reviews[0].clone();
        for sequence in 2..=MAX_REVIEWS as u64 {
            state.reviews.push_back(Review {
                sequence,
                ..first.clone()
            });
        }
        state.presentations = MAX_REVIEWS as u64;
        let token = learner
            .presented(
                &question(&lib, 0),
                AnswerMode::Input,
                NOW + 10,
                Origin::Reminder,
            )
            .unwrap();
        let before = learner.state().unwrap().clone();
        assert!(
            learner
                .answer_with(&lib, &token, false, NOW + 10, |_, candidate| {
                    candidate.validate().unwrap();
                    assert_eq!(candidate.reviews.front().unwrap().sequence, 2);
                    assert_eq!(
                        candidate.reviews.back().unwrap().sequence,
                        MAX_REVIEWS as u64 + 1
                    );
                    Err("save failed".into())
                })
                .is_err()
        );
        assert_eq!(learner.state().unwrap(), &before);
        assert!(learner.answer(&lib, &token, false, NOW + 10).unwrap());
        assert!(!learner.answer(&lib, &token, false, NOW + 10).unwrap());
    }

    #[test]
    fn clock_reversal_and_stale_session_do_not_create_false_results() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[2]);
        let mut learner = loaded(&store, &library);
        let older = learner
            .presented(
                &question(&library, 0),
                AnswerMode::Input,
                NOW,
                Origin::Manual,
            )
            .unwrap();
        let current = learner
            .presented(
                &question(&library, 1),
                AnswerMode::Input,
                NOW,
                Origin::Manual,
            )
            .unwrap();
        assert!(!learner.answer(&library, &older, true, NOW).unwrap());
        assert!(learner.answer(&library, &current, true, NOW - 1).is_err());
        assert!(!directory.path().join("learning_state.json").exists());
    }

    #[test]
    fn crossing_midnight_does_not_invent_a_day_and_delayed_success_does_strengthen() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[1]);
        let mut learner = loaded(&store, &library);
        let before_midnight = 86400 * 20000 - 60;
        review(
            &mut learner,
            &library,
            0,
            AnswerMode::Input,
            true,
            before_midnight,
        );
        let initial = learner.pack_summary(&library, "pack_0", before_midnight);
        review(
            &mut learner,
            &library,
            0,
            AnswerMode::Input,
            true,
            before_midnight + 120,
        );
        let after = learner.pack_summary(&library, "pack_0", before_midnight + 120);
        assert_eq!(initial.familiarity, after.familiarity);
        assert_eq!(after.delayed_reviews, 0);
        review(
            &mut learner,
            &library,
            0,
            AnswerMode::Input,
            true,
            before_midnight + 120 + 86400,
        );
        let after_day = learner.pack_summary(&library, "pack_0", before_midnight + 120 + 86400);
        assert!(after_day.familiarity > initial.familiarity);
        assert_eq!(after_day.delayed_reviews, 1);
    }

    #[test]
    fn seeded_selection_preserves_first_pass_weighting_and_coverage_order() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let mut lib = library(&[3, 4]);
        let mut learner = loaded(&store, &lib);
        let mut rng = StdRng::seed_from_u64(327);
        let mut previous = None;
        let mut sequence = vec![];
        for i in 0..36 {
            if i == 16 {
                lib.packs[0].cards[1].answer.push('!');
            }
            if i == 25 {
                lib.set_card_enabled("pack_1", "q2", false).unwrap();
            }
            let now = NOW + i * 10800;
            let question = learner
                .choose_available(&lib, previous.as_ref(), now, &mut rng, |_| Ok(()))
                .unwrap()
                .0;
            let token = learner
                .presented(&question, AnswerMode::Input, now, Origin::Manual)
                .unwrap();
            if i % 5 != 0 {
                assert!(
                    learner
                        .answer_with(&lib, &token, i % 3 != 0, now, |_, _| Ok(()))
                        .unwrap()
                );
            }
            sequence.push(format!(
                "{}{}",
                &question.key.pack_id[5..],
                &question.key.card_id[1..]
            ));
            previous = Some(question.key);
        }
        // Sampled with the V1 selector before the candidate preparation split.
        assert_eq!(
            sequence.join(" "),
            "10 13 00 02 11 12 01 10 12 13 02 01 13 02 00 01 01 13 11 10 02 11 10 13 12 11 01 13 11 00 02 13 02 13 10 11"
        );
    }

    #[test]
    fn sum_selection_keeps_equal_items_equal_across_different_pack_sizes() {
        let library = library(&[2, 20]);
        let state = LearningState::default();
        let mut rng = StdRng::seed_from_u64(20261013);
        let small = (0..6000)
            .filter(|_| {
                state
                    .select(&library, None, NOW, &mut rng)
                    .unwrap()
                    .key
                    .pack_id
                    == "pack_0"
            })
            .count();
        assert!((450..=650).contains(&small), "{small}"); // Expected 6000 * 2/22, not 3000.
    }

    #[test]
    fn wrong_item_gets_more_opportunities_without_becoming_a_domain_bonus() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[20]);
        let mut learner = loaded(&store, &library);
        for c in 0..20 {
            review(&mut learner, &library, c, AnswerMode::Input, c != 0, NOW);
        }
        let mut rng = StdRng::seed_from_u64(10);
        let wrong = (0..3000)
            .filter(|_| {
                learner
                    .choose(&library, None, NOW + 86400, &mut rng)
                    .unwrap()
                    .unwrap()
                    .key
                    .card_id
                    == "q0"
            })
            .count();
        assert!((800..=1300).contains(&wrong), "{wrong}"); // Uniform baseline is 150.
    }

    #[test]
    fn unanswered_first_pass_precedes_weighted_reviews() {
        for reviewed in [1, 18] {
            let directory = tempfile::tempdir().unwrap();
            let store = Store::open(directory.path().into()).unwrap();
            let library = library(&[reviewed + 2]);
            let mut learner = loaded(&store, &library);
            for card in 0..reviewed {
                review(
                    &mut learner,
                    &library,
                    card,
                    AnswerMode::Input,
                    true,
                    NOW - 10 * 86400,
                );
            }
            let mut rng = StdRng::seed_from_u64(0);
            let mut previous = None;
            let mut answered = std::collections::BTreeSet::new();
            for index in 0..2 {
                let now = NOW + index * 1800;
                let chosen = learner
                    .choose(&library, previous.as_ref(), now, &mut rng)
                    .unwrap()
                    .unwrap();
                assert!(
                    learner
                        .state()
                        .unwrap()
                        .progress(&chosen.key, &chosen.card, AnswerMode::Input)
                        .is_none(),
                    "reviewed {} selected while unanswered cards remain in a pool with {reviewed} reviewed cards",
                    chosen.key.card_id,
                );
                assert!(answered.insert(chosen.key.card_id.clone()));
                let token = learner
                    .presented(&chosen, AnswerMode::Input, now, Origin::Reminder)
                    .unwrap();
                assert!(learner.answer(&library, &token, index != 0, now).unwrap());
                previous = Some(chosen.key);
                learner = loaded(&store, &library);
            }
            assert_eq!(answered.len(), 2);
            assert_eq!(
                learner
                    .pack_summary(&library, "pack_0", NOW + 3600)
                    .assessed,
                reviewed + 2,
            );
        }
    }

    #[test]
    fn unanswered_presentations_rotate_without_completing_the_first_pass() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[20]);
        let mut learner = loaded(&store, &library);
        let mut rng = StdRng::seed_from_u64(20);
        let mut seen = std::collections::BTreeSet::new();
        let mut previous = None;
        for i in 0..100 {
            let chosen = learner
                .choose(&library, previous.as_ref(), NOW + i * 1800, &mut rng)
                .unwrap()
                .unwrap();
            assert_ne!(previous.as_ref(), Some(&chosen.key));
            seen.insert(chosen.key.card_id.clone());
            learner
                .presented(&chosen, AnswerMode::Input, NOW + i * 1800, Origin::Reminder)
                .unwrap();
            previous = Some(chosen.key);
        }
        assert_eq!(seen.len(), 20);
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 0);
        assert!(!directory.path().join("learning_state.json").exists());
    }

    #[test]
    fn new_arrivals_take_priority_then_weighted_review_resumes() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let mut library = library(&[20]);
        let mut learner = loaded(&store, &library);
        for card in 0..20 {
            review(
                &mut learner,
                &library,
                card,
                AnswerMode::Input,
                card != 0,
                NOW - 10 * 86400,
            );
        }
        let mut rng = StdRng::seed_from_u64(20);
        let mut previous = None;
        for i in 0..12 {
            let mut new = library.packs[0].cards[0].clone();
            let id = format!("new{i}");
            new.id = Some(id.clone());
            library.packs[0].cards.push(new);
            let now = NOW + i * 1800;
            let chosen = learner
                .choose(&library, previous.as_ref(), now, &mut rng)
                .unwrap()
                .unwrap();
            assert_eq!(chosen.key.card_id, id);
            let token = learner
                .presented(&chosen, AnswerMode::Input, now, Origin::Reminder)
                .unwrap();
            assert!(learner.answer(&library, &token, i % 2 == 0, now).unwrap());
            previous = Some(chosen.key);
        }
        let mut revisited_old = false;
        for i in 12..32 {
            let now = NOW + i * 1800;
            let chosen = learner
                .choose(&library, previous.as_ref(), now, &mut rng)
                .unwrap()
                .unwrap();
            assert!(
                learner
                    .state()
                    .unwrap()
                    .progress(&chosen.key, &chosen.card, AnswerMode::Input)
                    .is_some()
            );
            revisited_old |= chosen.key.card_id.starts_with('q');
            let token = learner
                .presented(&chosen, AnswerMode::Input, now, Origin::Reminder)
                .unwrap();
            assert!(learner.answer(&library, &token, true, now).unwrap());
            previous = Some(chosen.key);
        }
        assert!(revisited_old);
    }

    #[test]
    fn showing_the_last_unanswered_item_does_not_finish_the_first_pass() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let library = library(&[3]);
        let mut learner = loaded(&store, &library);
        for card in 0..2 {
            review(&mut learner, &library, card, AnswerMode::Input, false, NOW);
        }
        let saved = std::fs::read(directory.path().join("learning_state.json")).unwrap();
        let pending = question(&library, 2);
        learner
            .presented(&pending, AnswerMode::Input, NOW, Origin::Reminder)
            .unwrap();
        for now in [NOW + 1800, NOW + 3600] {
            let chosen = learner
                .choose(
                    &library,
                    Some(&pending.key),
                    now,
                    &mut StdRng::seed_from_u64(7),
                )
                .unwrap()
                .unwrap();
            assert_eq!(chosen.key, pending.key);
            assert_eq!(learner.pack_summary(&library, "pack_0", now).assessed, 2);
            assert_eq!(
                std::fs::read(directory.path().join("learning_state.json")).unwrap(),
                saved,
            );
            learner = loaded(&store, &library);
        }
    }

    #[test]
    fn first_pass_respects_selected_modes_and_participation() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let mut library = library(&[3, 1]);
        library.settings.enabled_pack_ids = vec!["pack_0".into()];
        library
            .settings
            .excluded_card_ids
            .entry("pack_0".into())
            .or_default()
            .insert("q2".into());
        let mut learner = loaded(&store, &library);
        for card in 0..2 {
            review(&mut learner, &library, card, AnswerMode::Input, true, NOW);
        }
        library
            .set_card_answer_mode("pack_0", "q0", AnswerMode::TrueFalse)
            .unwrap();
        let mut rng = StdRng::seed_from_u64(7);
        let fresh_mode = learner
            .choose(&library, None, NOW, &mut rng)
            .unwrap()
            .unwrap();
        assert_eq!(fresh_mode.key, question(&library, 0).key);
        let token = learner
            .presented(&fresh_mode, AnswerMode::TrueFalse, NOW, Origin::Reminder)
            .unwrap();
        assert!(learner.answer(&library, &token, true, NOW).unwrap());
        library
            .set_card_answer_mode("pack_0", "q0", AnswerMode::Input)
            .unwrap();
        library.settings.excluded_card_ids.clear();
        let enabled_question = learner
            .choose(&library, Some(&fresh_mode.key), NOW, &mut rng)
            .unwrap()
            .unwrap();
        assert_eq!(enabled_question.key, question(&library, 2).key);
        let token = learner
            .presented(&enabled_question, AnswerMode::Input, NOW, Origin::Reminder)
            .unwrap();
        assert!(learner.answer(&library, &token, false, NOW).unwrap());
        library.settings.enabled_pack_ids.push("pack_1".into());
        let enabled_pack = learner
            .choose(&library, Some(&enabled_question.key), NOW, &mut rng)
            .unwrap()
            .unwrap();
        assert_eq!(enabled_pack.key.pack_id, "pack_1");
        assert_eq!(learner.pack_summary(&library, "pack_0", NOW).assessed, 3);
    }

    #[test]
    fn small_pool_failures_gain_revisits_without_hiding_other_cards() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        for size in [1, 2, 3, 4, 5, 10, 50] {
            let library = library(&[size]);
            let mut totals = [0; 3];
            for seed in [1, 11, 37, 123] {
                for (failures, total) in totals.iter_mut().enumerate() {
                    let mut rng = StdRng::seed_from_u64(seed);
                    let mut learner = loaded(&store, &library);
                    let mut previous = None;
                    let mut visits = vec![0; size];
                    let mut last = vec![0; size];
                    for i in 0..size + 360 {
                        let now = NOW + i as i64 * 1800;
                        let q = learner
                            .choose(&library, previous.as_ref(), now, &mut rng)
                            .unwrap()
                            .unwrap();
                        if size > 1 {
                            assert_ne!(previous.as_ref(), Some(&q.key));
                        }
                        let k: usize = q.key.card_id[1..].parse().unwrap();
                        let token = learner
                            .presented(&q, AnswerMode::Input, now, Origin::Reminder)
                            .unwrap();
                        // Exercise the same memory updates without writing
                        // thousands of intermediate profiles to disk.
                        assert!(
                            learner
                                .answer_with(&library, &token, k >= failures, now, |_, _| Ok(()))
                                .unwrap()
                        );
                        if i >= size {
                            visits[k] += 1;
                            assert!(i - last[k] <= size * COVERAGE_EVERY as usize + RECENT_WINDOW);
                        }
                        last[k] = i;
                        previous = Some(q.key);
                    }
                    assert!(visits.iter().all(|n| *n > 0));
                    *total += visits[0];
                }
            }
            let [all_correct, one_failed, two_failed] = totals;
            if size <= 2 {
                assert_eq!(all_correct, one_failed);
            } else {
                assert!(one_failed > all_correct, "pool {size}: {totals:?}");
                assert!(two_failed > all_correct, "pool {size}: {totals:?}");
            }
        }
    }

    #[test]
    fn one_and_two_item_pools_remain_usable_and_failures_are_interleaved() {
        for size in [1, 2, 10] {
            let directory = tempfile::tempdir().unwrap();
            let store = Store::open(directory.path().into()).unwrap();
            let library = library(&[size]);
            let mut learner = loaded(&store, &library);
            let mut rng = StdRng::seed_from_u64(11);
            let mut previous = None;
            let mut failed_at = Vec::new();
            for i in 0..50 {
                let now = NOW + i * 1800;
                let chosen = learner
                    .choose(&library, previous.as_ref(), now, &mut rng)
                    .unwrap()
                    .unwrap();
                if size != 1 {
                    assert_ne!(previous.as_ref(), Some(&chosen.key));
                }
                let token = learner
                    .presented(&chosen, AnswerMode::Input, now, Origin::Reminder)
                    .unwrap();
                let failed = chosen.key.card_id == "q0";
                if failed {
                    failed_at.push(i);
                }
                learner.answer(&library, &token, !failed, now).unwrap();
                previous = Some(chosen.key);
            }
            if size == 1 {
                assert_eq!(failed_at.len(), 50);
            }
            if size == 2 {
                assert_eq!(failed_at.len(), 25);
            }
            if size == 10 {
                assert!(failed_at.len() <= 14, "{failed_at:?}");
                assert!(
                    failed_at.windows(2).all(|w| w[1] - w[0] >= 3),
                    "{failed_at:?}"
                );
            }
        }
    }

    #[test]
    #[ignore = "measures the largest supported profile in isolated temporary storage"]
    fn maximum_profile_resource_check() {
        let mut library = library(&[2000; 10]);
        for (p, pack) in library.packs.iter_mut().enumerate() {
            pack.id = format!("p{p:0>79}");
            for (c, card) in pack.cards.iter_mut().enumerate() {
                card.id = Some(format!("q{c:0>79}"));
            }
        }
        library.settings.enabled_pack_ids = library.packs.iter().map(|p| p.id.clone()).collect();
        library.validate().unwrap();
        let mut state = LearningState::default();
        for pack in &library.packs {
            for card in &pack.cards {
                let key = key(&pack.id, card);
                let mut progress = CardProgress::default();
                for mode in AnswerMode::ALL {
                    state.presentations += 1;
                    progress.modes[mode.index() as usize] = Some(Progress {
                        fingerprint: fingerprint(card, mode),
                        memory: fsrs6::reviewed(None, 0, true),
                        last_review_at: NOW,
                        last_review_sequence: state.presentations,
                        correct: true,
                        successes: 1,
                        failures: 0,
                        delayed_reviews: 0,
                    });
                }
                let shown = Presentation {
                    key: key.clone(),
                    content: content_stamp(card),
                    at: NOW,
                    sequence: state.presentations,
                };
                progress.last_shown = Some(shown.clone());
                state.recent.push_back(shown);
                if state.recent.len() > RECENT_WINDOW {
                    state.recent.pop_front();
                }
                state.reviews.push_back(Review {
                    key,
                    mode: AnswerMode::TrueFalse,
                    fingerprint: fingerprint(card, AnswerMode::TrueFalse),
                    at: NOW,
                    sequence: state.presentations,
                    correct: true,
                    origin: Origin::Reminder,
                });
                if state.reviews.len() > MAX_REVIEWS {
                    state.reviews.pop_front();
                }
                state
                    .packs
                    .entry(pack.id.clone())
                    .or_default()
                    .insert(card.id.clone().unwrap(), progress);
            }
        }
        state.validate().unwrap();
        let start = std::time::Instant::now();
        assert!(
            state
                .select(&library, None, NOW + 86400, &mut StdRng::seed_from_u64(1))
                .is_some()
        );
        let selection_ms = start.elapsed().as_secs_f64() * 1000.0;
        let start = std::time::Instant::now();
        state.reconcile(&library);
        let reconciliation_ms = start.elapsed().as_secs_f64() * 1000.0;
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().into()).unwrap();
        let persistence = LearningStore::new(&store);
        let start = std::time::Instant::now();
        persistence.save(&state).unwrap();
        let save_ms = start.elapsed().as_secs_f64() * 1000.0;
        let bytes = std::fs::metadata(persistence.path()).unwrap().len();
        assert!(bytes < crate::learning_store::MAX_LEARNING_BYTES);
        let start = std::time::Instant::now();
        assert_eq!(persistence.load().unwrap().packs.len(), 10);
        let load_ms = start.elapsed().as_secs_f64() * 1000.0;
        drop(state);
        let session =
            crate::library_session::LibrarySession::new(std::sync::Arc::new(store), library);
        let mut rng = StdRng::seed_from_u64(2);
        let mut samples = Vec::new();
        for i in 0..10 {
            let now = NOW + 86400 + i;
            let start = std::time::Instant::now();
            let draw = session.draw(None, now, &mut rng, |_: &str| Ok(())).unwrap();
            let draw_us = start.elapsed().as_micros();
            let token = session
                .presented(&draw.question, &draw.prepared, now, Origin::Manual)
                .unwrap();
            let start = std::time::Instant::now();
            if i % 2 == 0 {
                assert!(session.answer(&token, true, now).unwrap());
            } else {
                session.submit_answer(&token, true, now).unwrap();
            }
            let callback_us = start.elapsed().as_micros();
            session.flush_answers().unwrap();
            let saved_us = start.elapsed().as_micros();
            assert!(!session.answer(&token, true, now).unwrap());
            samples.push(serde_json::json!({"deferred":i % 2 != 0, "draw_us":draw_us,
                "callback_us":callback_us, "saved_us":saved_us}));
        }
        assert_eq!(
            persistence.load().unwrap().reviews.back().unwrap().at,
            NOW + 86409
        );
        let result = serde_json::json!({ "cards":20000, "mode_states":60000, "recent_reviews":MAX_REVIEWS,
            "bytes":bytes, "selection_ms":selection_ms, "reconciliation_ms":reconciliation_ms,
            "save_ms":save_ms, "load_ms":load_ms, "answers":samples });
        println!("{result}");
    }
}
