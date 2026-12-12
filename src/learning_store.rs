//! The caller's Store retains the directory's single-writer lock.
use crate::knowledge::AppResult;
use crate::learning::LearningState;
use crate::storage::{Store, write_atomic};
use crate::tr;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const MAX_LEARNING_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) enum LoadError {
    Unavailable(io::Error),
    Invalid(String),
}

impl LoadError {
    pub(crate) fn message(self) -> String {
        let error = match self {
            Self::Unavailable(error) => error.to_string(),
            Self::Invalid(error) => error,
        };
        tr!("无法读取练习记录，原文件已保留：{error}", error = error)
    }
}

pub struct LearningStore {
    path: PathBuf,
}

impl LearningStore {
    pub fn new(store: &Store) -> Self {
        Self {
            path: store.directory().join("learning_state.json"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.path.exists()
    }

    pub fn load(&self) -> AppResult<LearningState> {
        self.load_checked(true)
            .map(Option::unwrap_or_default)
            .map_err(LoadError::message)
    }

    /// Only an absent file on first use means a new profile. An I/O error
    /// (including one during a retry) must never become an empty profile.
    pub(crate) fn load_checked(
        &self,
        allow_missing: bool,
    ) -> Result<Option<LearningState>, LoadError> {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if allow_missing && e.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(e) => return Err(LoadError::Unavailable(e)),
        };
        let mut bytes = Vec::with_capacity(initial_capacity(file.metadata().ok()));
        file.take(MAX_LEARNING_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(LoadError::Unavailable)?;
        if bytes.len() as u64 > MAX_LEARNING_BYTES {
            return Err(LoadError::Invalid(
                tr!("练习记录过大，请保留原文件。").into(),
            ));
        }
        let state: LearningState = serde_json::from_slice(&bytes)
            .map_err(|error| LoadError::Invalid(error.to_string()))?;
        drop(bytes);
        state.validate().map_err(LoadError::Invalid)?;
        Ok(Some(state))
    }

    pub fn save(&self, state: &LearningState) -> AppResult<()> {
        self.save_checked(state, false)
    }

    pub(crate) fn existing_metadata(&self) -> AppResult<std::fs::Metadata> {
        let info = self
            .path
            .metadata()
            .map_err(|error| LoadError::Unavailable(error).message())?;
        if !info.is_file() {
            return Err(LoadError::Unavailable(io::ErrorKind::InvalidData.into()).message());
        }
        Ok(info)
    }

    pub(crate) fn save_checked(&self, state: &LearningState, require_file: bool) -> AppResult<()> {
        state.validate()?;
        let metadata = if require_file {
            Some(self.existing_metadata()?)
        } else {
            self.path.metadata().ok()
        };
        let mut bytes = Vec::with_capacity(initial_capacity(metadata));
        serde_json::to_writer(&mut bytes, state).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_LEARNING_BYTES {
            return Err(tr!("练习记录过大，请保留原文件。").into());
        }
        write_atomic(&self.path, &bytes)
    }
}

// Most reviews only change a small part of a large profile. Reserve near the
// existing size without trusting metadata as a read limit or requiring it.
fn initial_capacity(metadata: Option<std::fs::Metadata>) -> usize {
    let previous = metadata.map_or(0, |file| file.len());
    previous.saturating_add(2048).min(MAX_LEARNING_BYTES + 1) as usize
}
