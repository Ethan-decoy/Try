//! Build the assessed candidate set once per draw. An unavailable image can
//! change the first pass, spacing and pack weights, so reapply those policies
//! to the remaining candidates without rehashing the library.

use super::*;

struct Candidate<'a> {
    pack: &'a str,
    card: &'a Card,
    last_correct: Option<bool>,
    last_sequence: u64,
    recent_count: usize,
    weight: f64,
}

impl LearningState {
    fn candidates<'a>(
        &self,
        library: &'a Library,
        now: i64,
        reconciliation: Reconciliation,
    ) -> Vec<Candidate<'a>> {
        let checked = reconciliation == Reconciliation::OnCommit;
        let coverage = self
            .presentations
            .saturating_add(1)
            .is_multiple_of(COVERAGE_EVERY);
        library
            .participating_cards()
            .map(|(pack, card)| {
                let id = card
                    .id
                    .as_deref()
                    .expect("participating cards have identifiers");
                let state = self.packs.get(&pack.id).and_then(|cards| cards.get(id));
                let progress = state.and_then(|p| {
                    let mode = library.card_answer_mode(&pack.id, id);
                    if checked {
                        p.modes[mode.index() as usize].as_ref()
                    } else {
                        p.progress(card, mode)
                    }
                });
                let failed = progress.is_some_and(|p| !p.correct);
                let shown = state.and_then(|p| p.last_shown.as_ref());
                // Only failed items need the recent count. A correct answer's
                // presentation order matters solely on the periodic coverage draw.
                let content = (!checked
                    && (failed || (shown.is_some() && (coverage || progress.is_none()))))
                .then(|| content_stamp(card));
                let matches = |p: &Presentation| checked || Some(&p.content) == content.as_ref();
                let last_sequence = shown.filter(|s| matches(s)).map_or(0, |s| s.sequence);
                let recent_count = if failed {
                    self.recent
                        .iter()
                        .filter(|p| p.key.pack_id == pack.id && p.key.card_id == id && matches(p))
                        .count()
                } else {
                    0
                };
                let weight = progress.map_or(1.0, |p| {
                    let days = now.saturating_sub(p.last_review_at).max(0) as f64 / 86400.0;
                    WEIGHT_FLOOR
                        + (days / fsrs6::interval_days(p.memory)).min(URGENCY_CAP)
                        + if p.correct { 0.0 } else { FAILURE_BONUS }
                });
                Candidate {
                    pack: &pack.id,
                    card,
                    last_correct: progress.map(|p| p.correct),
                    last_sequence,
                    recent_count,
                    weight,
                }
            })
            .collect()
    }

    pub(super) fn select(
        &self,
        library: &Library,
        previous: Option<&QuestionKey>,
        now: i64,
        rng: &mut impl Rng,
    ) -> Option<Question> {
        self.draw(
            &self.candidates(library, now, Reconciliation::OnUse),
            previous,
            rng,
        )
    }

    fn draw(
        &self,
        available: &[Candidate<'_>],
        previous: Option<&QuestionKey>,
        rng: &mut impl Rng,
    ) -> Option<Question> {
        if available.is_empty() {
            return None;
        }
        // Complete one valid answer in each participating card's selected mode
        // before weighted review. Merely showing a card does not assess it.
        let unanswered = available.iter().any(|c| c.last_correct.is_none());
        let mut candidates: Vec<_> = available
            .iter()
            .filter(|c| !unanswered || c.last_correct.is_none())
            .collect();
        let pool_size = candidates.len();
        let next = self.presentations.saturating_add(1);
        if candidates.len() > 1
            && let Some(previous) = previous
        {
            candidates.retain(|c| {
                previous.pack_id != c.pack
                    || Some(previous.card_id.as_str()) != c.card.id.as_deref()
            });
        }
        // In a small pool a fixed cap of two per nine presentations would
        // force a failed item below its uniform share. Allow one more than
        // its share of the preceding window, and leave room for a bonus
        // even in a three-card rotation. Larger pools keep the old limits.
        let limit = RECENT_WINDOW.div_ceil(pool_size) + 1;
        let min_spacing = (pool_size - 1).clamp(2, 3) as u64;
        let safe = |c: &&Candidate<'_>| {
            c.last_correct != Some(false)
                || (next.saturating_sub(c.last_sequence) >= min_spacing && c.recent_count < limit)
        };
        if candidates.iter().any(safe) {
            candidates.retain(safe);
        }
        // Rotate unanswered cards so dismissing one cannot hide other new
        // items. After the first pass, keep periodic oldest-item maintenance.
        // Ties use the same summed pack selection, without domain quotas.
        let oldest_only = unanswered || next.is_multiple_of(COVERAGE_EVERY);
        if oldest_only {
            let oldest = candidates.iter().map(|c| c.last_sequence).min()?;
            candidates.retain(|c| c.last_sequence == oldest);
        }
        let weight = |c: &Candidate<'_>| if oldest_only { 1.0 } else { c.weight };
        let mut packs = BTreeMap::<&str, f64>::new();
        for c in &candidates {
            *packs.entry(c.pack).or_default() += weight(c);
        }
        let total: f64 = packs.values().sum();
        let mut roll = rng.random_range(0.0..total);
        let mut chosen_pack = *packs.last_key_value()?.0;
        for (&pack, &pack_weight) in &packs {
            if roll < pack_weight {
                chosen_pack = pack;
                break;
            }
            roll -= pack_weight;
        }
        let mut roll = rng.random_range(0.0..packs[chosen_pack]);
        let mut chosen = None;
        for c in candidates.into_iter().filter(|c| c.pack == chosen_pack) {
            chosen = Some(c);
            if roll < weight(c) {
                break;
            }
            roll -= weight(c);
        }
        let chosen = chosen?;
        Some(Question {
            key: key(chosen.pack, chosen.card),
            card: chosen.card.clone(),
        })
    }
}

impl Learner {
    /// Use the same draw policy as choose, retrying only unavailable resources.
    /// If history is unavailable, permit practice without issuing review tokens.
    pub fn choose_available<T>(
        &mut self,
        library: &Library,
        previous: Option<&QuestionKey>,
        now: i64,
        rng: &mut impl Rng,
        load_image: impl FnMut(&str) -> AppResult<T>,
    ) -> AppResult<(Question, Option<T>)> {
        self.prepare_for_draw(library, now);
        self.select_available(library, previous, now, rng, load_image)
    }

    pub(crate) fn prepare_for_draw(&mut self, library: &Library, now: i64) {
        if let Err(error) = self.prepare_profile(library, now) {
            log::warn!(target: "try::learning", "event=learning_fallback reason={error}");
        }
    }

    pub(crate) fn select_available<T>(
        &self,
        library: &Library,
        previous: Option<&QuestionKey>,
        now: i64,
        rng: &mut impl Rng,
        images: impl practice::ImageSource<T>,
    ) -> AppResult<(Question, Option<T>)> {
        let Some(state) = self.state() else {
            return practice::select_available(library, previous, rng, images);
        };
        practice::with_available_image(
            state.candidates(library, now, self.reconciliation),
            |cards| state.draw(cards, previous, rng),
            |c| c.card,
            images,
        )
    }
}
