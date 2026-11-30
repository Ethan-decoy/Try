//! Persisted daily release-check budget and the last successful result.

use crate::knowledge::AppResult;
use crate::storage::write_atomic;
use crate::update_check::{CheckError, CheckOutcome, Release};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const STARTUP_DELAY: Duration = Duration::from_secs(30);
const INTERVAL_SECONDS: i64 = 24 * 60 * 60;
const NETWORK_RETRY_SECONDS: i64 = 60 * 60;
const MAX_CACHE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckAttempt {
    Daily,
    Retry,
    Manual,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SavedOutcome {
    Available { tag: String },
    UpToDate { checked_version: String },
    NoPublicRelease,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema_version: u32,
    attempted_at: Option<i64>,
    outcome: Option<SavedOutcome>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retry_pending: bool,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            schema_version: 1,
            attempted_at: None,
            outcome: None,
            retry_pending: false,
        }
    }
}

pub struct UpdateSchedule {
    path: PathBuf,
    current_version: String,
    record: Record,
}

impl UpdateSchedule {
    pub fn open(directory: &Path, current_version: &str, now: i64) -> Self {
        let path = directory.join("update_check_state.json");
        let record = match Self::read(&path) {
            Ok(record) => record,
            Err(error) => {
                log::warn!(target: "try::updates", "event=cache_read_failed reason={error}");
                Record::default()
            }
        };
        let mut schedule = Self {
            path,
            current_version: current_version.into(),
            record,
        };
        schedule.delay(now);
        schedule
    }

    fn read(path: &Path) -> AppResult<Record> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Record::default());
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut bytes = Vec::new();
        file.take((MAX_CACHE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > MAX_CACHE_BYTES {
            return Err("update cache exceeds size limit".into());
        }
        let record: Record = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        let outcome_valid = match &record.outcome {
            Some(SavedOutcome::Available { tag }) => {
                tag.len() <= 256 && Release::from_tag(tag).is_ok()
            }
            Some(SavedOutcome::UpToDate { checked_version }) => {
                checked_version.len() <= 80 && Version::parse(checked_version).is_ok()
            }
            _ => true,
        };
        if record.schema_version != 1
            || record.attempted_at.is_some_and(|time| time < 0)
            || (record.retry_pending && record.attempted_at.is_none())
            || !outcome_valid
        {
            return Err("invalid update cache".into());
        }
        Ok(record)
    }

    /// Clock rollback rebases the budget once, rather than postponing it indefinitely.
    pub fn delay(&mut self, now: i64) -> Duration {
        let Some(last) = self.record.attempted_at else {
            return Duration::ZERO;
        };
        let interval = if self.record.retry_pending {
            NETWORK_RETRY_SECONDS
        } else {
            INTERVAL_SECONDS
        };
        if now < last {
            self.record.attempted_at = Some(now.max(0));
            if let Err(error) = self.save() {
                log::warn!(target: "try::updates", "event=cache_clock_save_failed reason={error}");
            }
            return Duration::from_secs(interval as u64);
        }
        Duration::from_secs(interval.saturating_sub(now.saturating_sub(last)).max(0) as u64)
    }

    pub fn cached_outcome(&self) -> Option<CheckOutcome> {
        match self.record.outcome.as_ref()? {
            SavedOutcome::Available { tag } => {
                let release = Release::from_tag(tag).ok()?;
                let current = Version::parse(&self.current_version).ok()?;
                release
                    .version
                    .pre
                    .is_empty()
                    .then(|| release.outcome_for(&current))
            }
            SavedOutcome::UpToDate { checked_version }
                if checked_version == &self.current_version =>
            {
                Some(CheckOutcome::UpToDate)
            }
            SavedOutcome::NoPublicRelease => Some(CheckOutcome::NoPublicRelease),
            _ => None,
        }
    }

    /// Claim a pending retry before starting I/O, including across restarts.
    pub fn record_attempt(&mut self, now: i64, automatic: bool) -> AppResult<CheckAttempt> {
        let attempt = if !automatic {
            CheckAttempt::Manual
        } else if self.record.retry_pending
            && self
                .record
                .attempted_at
                .is_some_and(|last| now.saturating_sub(last) < INTERVAL_SECONDS)
        {
            CheckAttempt::Retry
        } else {
            CheckAttempt::Daily
        };
        self.record.retry_pending = false;
        self.record.attempted_at = Some(now.max(0));
        self.save()?;
        Ok(attempt)
    }

    pub fn record_result(
        &mut self,
        attempt: CheckAttempt,
        result: &Result<CheckOutcome, CheckError>,
    ) -> AppResult<()> {
        match result {
            Ok(outcome) => {
                self.record.retry_pending = false;
                self.record.outcome = Some(match outcome {
                    CheckOutcome::Available(release) => SavedOutcome::Available {
                        tag: release.tag().into(),
                    },
                    CheckOutcome::UpToDate => SavedOutcome::UpToDate {
                        checked_version: self.current_version.clone(),
                    },
                    CheckOutcome::NoPublicRelease => SavedOutcome::NoPublicRelease,
                });
            }
            Err(CheckError::Network) if attempt == CheckAttempt::Daily => {
                self.record.retry_pending = true;
            }
            Err(_) => return Ok(()),
        }
        self.save()
    }

    fn save(&self) -> AppResult<()> {
        let bytes = serde_json::to_vec(&self.record).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_CACHE_BYTES {
            return Err("update cache exceeds size limit".into());
        }
        write_atomic(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_budget_survives_restart_and_manual_attempts() {
        let dir = tempfile::tempdir().unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "0.1.0", 100);
        assert_eq!(schedule.delay(100), Duration::ZERO);
        assert_eq!(
            schedule.record_attempt(100, false).unwrap(),
            CheckAttempt::Manual
        );
        let mut restarted = UpdateSchedule::open(dir.path(), "0.1.0", 110);
        assert_eq!(restarted.delay(110), Duration::from_secs(86390));
        assert_eq!(restarted.delay(86499), Duration::from_secs(1));
        assert_eq!(restarted.delay(86500), Duration::ZERO);
        assert_eq!(
            restarted.record_attempt(86500, true).unwrap(),
            CheckAttempt::Daily
        );
        assert_eq!(restarted.delay(86500), Duration::from_secs(86400));
    }

    #[test]
    fn successful_hint_survives_failure_restart_and_installing_the_update() {
        let dir = tempfile::tempdir().unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "0.1.0", 100);
        let available = CheckOutcome::Available(Release::from_tag("v0.2.0").unwrap());
        let attempt = schedule.record_attempt(100, true).unwrap();
        schedule
            .record_result(attempt, &Ok(available.clone()))
            .unwrap();
        let attempt = schedule.record_attempt(101, false).unwrap();
        schedule
            .record_result(attempt, &Err(CheckError::Network))
            .unwrap();
        assert_eq!(
            UpdateSchedule::open(dir.path(), "0.1.0", 102).cached_outcome(),
            Some(available)
        );
        assert_eq!(
            UpdateSchedule::open(dir.path(), "0.2.0", 102).cached_outcome(),
            Some(CheckOutcome::UpToDate)
        );
    }

    #[test]
    fn current_and_no_release_results_are_cached_without_false_upgrade_claims() {
        let dir = tempfile::tempdir().unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "0.1.0", 100);
        schedule
            .record_result(CheckAttempt::Manual, &Ok(CheckOutcome::UpToDate))
            .unwrap();
        assert_eq!(
            UpdateSchedule::open(dir.path(), "0.1.0", 100).cached_outcome(),
            Some(CheckOutcome::UpToDate)
        );
        assert_eq!(
            UpdateSchedule::open(dir.path(), "0.0.9", 100).cached_outcome(),
            None
        );
        schedule
            .record_result(CheckAttempt::Manual, &Ok(CheckOutcome::NoPublicRelease))
            .unwrap();
        assert_eq!(
            UpdateSchedule::open(dir.path(), "0.1.0", 100).cached_outcome(),
            Some(CheckOutcome::NoPublicRelease)
        );
    }

    #[test]
    fn backward_clock_rebases_once_and_recovers_after_one_day() {
        let dir = tempfile::tempdir().unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "0.1.0", 200);
        schedule.record_attempt(200, false).unwrap();
        let mut restarted = UpdateSchedule::open(dir.path(), "0.1.0", 100);
        assert_eq!(restarted.delay(100), Duration::from_secs(86400));
        let mut again = UpdateSchedule::open(dir.path(), "0.1.0", 101);
        assert_eq!(again.delay(86500), Duration::ZERO);
    }

    #[test]
    fn invalid_or_oversized_cache_cannot_supply_download_hints() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update_check_state.json");
        for bytes in [b"broken".to_vec(), vec![b' '; MAX_CACHE_BYTES + 1], br#"{"schema_version":1,"attempted_at":100,"outcome":{"kind":"available","tag":"https://evil.example"}}"#.to_vec()] {
            std::fs::write(&path, bytes).unwrap();
            let mut schedule = UpdateSchedule::open(dir.path(), "0.1.0", 100);
            assert_eq!(schedule.cached_outcome(), None);
            assert_eq!(schedule.delay(100), Duration::ZERO);
        }
    }

    #[test]
    fn unwritable_cache_retains_in_memory_budget_without_touching_user_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update_check_state.json");
        std::fs::create_dir(&path).unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "0.1.0", 100);
        assert!(schedule.record_attempt(100, true).is_err());
        assert_eq!(schedule.delay(100), Duration::from_secs(86400));
        assert!(path.is_dir());
        assert!(!dir.path().join("state.json").exists());
    }

    #[test]
    fn daily_network_failure_allows_one_retry_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let open = |now| UpdateSchedule::open(dir.path(), "1.0.0", now);
        let mut schedule = open(100);
        let daily = schedule.record_attempt(100, true).unwrap();
        let known = CheckOutcome::Available(Release::from_tag("v1.1.0").unwrap());
        schedule.record_result(daily, &Ok(known.clone())).unwrap();
        let tomorrow = 100 + INTERVAL_SECONDS;
        let daily = schedule.record_attempt(tomorrow, true).unwrap();
        schedule
            .record_result(daily, &Err(CheckError::Network))
            .unwrap();

        let due = tomorrow + NETWORK_RETRY_SECONDS;
        let mut restarted = open(due - 1);
        assert_eq!(restarted.delay(due - 1), Duration::from_secs(1));
        assert_eq!(restarted.cached_outcome(), Some(known.clone()));
        assert_eq!(restarted.delay(due), Duration::ZERO);
        let retry = restarted.record_attempt(due, true).unwrap();
        assert_eq!(retry, CheckAttempt::Retry);
        assert_eq!(open(due).delay(due), Duration::from_secs(86400));
        restarted
            .record_result(retry, &Err(CheckError::Network))
            .unwrap();
        let mut after = open(due + 1);
        assert_eq!(after.cached_outcome(), Some(known));
        assert_eq!(after.delay(due + 1), Duration::from_secs(86399));
        assert_eq!(
            after.record_attempt(due + INTERVAL_SECONDS, true).unwrap(),
            CheckAttempt::Daily
        );
    }

    #[test]
    fn successful_retry_persists_the_new_release_and_resumes_daily_checks() {
        let dir = tempfile::tempdir().unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "1.0.0", 100);
        let daily = schedule.record_attempt(100, true).unwrap();
        schedule
            .record_result(daily, &Err(CheckError::Network))
            .unwrap();
        let due = 100 + NETWORK_RETRY_SECONDS;
        let retry = schedule.record_attempt(due, true).unwrap();
        let release = CheckOutcome::Available(Release::from_tag("v1.2.0").unwrap());
        schedule.record_result(retry, &Ok(release.clone())).unwrap();
        let mut restarted = UpdateSchedule::open(dir.path(), "1.0.0", due);
        assert_eq!(restarted.cached_outcome(), Some(release));
        assert_eq!(
            restarted.delay(due),
            Duration::from_secs(INTERVAL_SECONDS as u64)
        );
    }

    #[test]
    fn manual_checks_and_non_network_results_keep_the_daily_interval() {
        let dir = tempfile::tempdir().unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "1.0.0", 100);
        for (automatic, result) in [
            (true, Err(CheckError::RateLimited)),
            (true, Err(CheckError::InvalidResponse)),
            (false, Err(CheckError::Network)),
            (true, Ok(CheckOutcome::NoPublicRelease)),
        ] {
            let attempt = schedule.record_attempt(100, automatic).unwrap();
            schedule.record_result(attempt, &result).unwrap();
            assert_eq!(schedule.delay(100), Duration::from_secs(86400));
        }
        let daily = schedule.record_attempt(100, true).unwrap();
        schedule
            .record_result(daily, &Err(CheckError::Network))
            .unwrap();
        let manual = schedule.record_attempt(160, false).unwrap();
        assert_eq!(manual, CheckAttempt::Manual);
        schedule
            .record_result(manual, &Ok(CheckOutcome::UpToDate))
            .unwrap();
        assert_eq!(schedule.delay(160), Duration::from_secs(86400));
    }

    #[test]
    fn old_cache_and_overdue_retry_use_the_regular_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update_check_state.json");
        std::fs::write(&path, br#"{"schema_version":1,"attempted_at":100,"outcome":{"kind":"available","tag":"v1.0.0+build"}}"#).unwrap();
        let mut schedule = UpdateSchedule::open(dir.path(), "1.0.0", 101);
        assert_eq!(schedule.cached_outcome(), Some(CheckOutcome::UpToDate));
        assert_eq!(schedule.delay(101), Duration::from_secs(86399));
        let daily = schedule
            .record_attempt(100 + INTERVAL_SECONDS, true)
            .unwrap();
        schedule
            .record_result(daily, &Err(CheckError::Network))
            .unwrap();
        let much_later = 100 + 3 * INTERVAL_SECONDS;
        let mut restarted = UpdateSchedule::open(dir.path(), "1.0.0", much_later);
        assert_eq!(restarted.delay(much_later), Duration::ZERO);
        assert_eq!(
            restarted.record_attempt(much_later, true).unwrap(),
            CheckAttempt::Daily
        );
    }
}
