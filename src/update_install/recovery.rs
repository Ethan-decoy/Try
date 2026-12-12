//! A directory lock lasts only as long as the update helper. Keep a receipt
//! in this profile until all tracked files match the pre-update snapshot.
//! Normal startup never follows a path in the receipt or replays an update.
use super::{FileHashes, Job, PROFILE_FILES, Recovery, RestoreStep, hex, profile_hash};
use crate::knowledge::AppResult;
use crate::storage::{RECOVERY_MARKER as MARKER, Store, read_bounded};
use crate::tr;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const MAX_RECEIPT_BYTES: u64 = 256 * 1024;

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Pending {
    version: u32,
    // For display only. Compare *local* files against the hashes below.
    backup: PathBuf,
    original: FileHashes,
}

/// Called with the same exclusive lock used by the helper, before any
/// migrations, initialization of missing files or background maintenance.
pub fn verify_startup(store: &Store) -> AppResult<()> {
    let data = store.directory();
    if let Some(marker) = Pending::read(data)? {
        marker.clear_if_verified(data)?;
    }
    Ok(())
}

pub(super) fn require_idle(data: &Path) -> AppResult<()> {
    if let Some(pending) = Pending::read(data)? {
        return Err(pending.conflict());
    }
    Ok(())
}

fn marker_error(path: &Path, error: impl std::fmt::Display) -> String {
    tr!(
        "无法核对或清理更新恢复标记。请关闭占用文件的程序后重新启动 Try。若标记损坏，请先备份整个数据目录。确认已从同一份备份完整恢复数据后，才可将损坏的标记移出目录。\n{path}\n{error}",
        path = path.display(),
        error = error
    )
}

impl Pending {
    fn valid(&self) -> bool {
        self.version == 1
            && self.backup.is_absolute()
            && self.backup.ends_with("profile_backup")
            && self.original.len() == PROFILE_FILES.len()
            && PROFILE_FILES.iter().all(|name| {
                self.original
                    .get(*name)
                    .is_some_and(|value| value.as_deref().is_none_or(hex))
            })
    }

    fn read(data: &Path) -> AppResult<Option<Self>> {
        let path = data.join(MARKER);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(marker_error(&path, e)),
            Ok(info) if !info.is_file() => {
                return Err(marker_error(&path, "invalid_recovery_marker"));
            }
            Ok(_) => {}
        }
        let bytes = read_bounded(&path, MAX_RECEIPT_BYTES).map_err(|e| marker_error(&path, e))?;
        let marker: Self = serde_json::from_slice(&bytes).map_err(|e| marker_error(&path, e))?;
        if !marker.valid() {
            return Err(marker_error(&path, "invalid_recovery_marker"));
        }
        Ok(Some(marker))
    }

    fn conflict(&self) -> String {
        tr!(
            "上次更新仍在恢复，无法开始另一次更新。请重新启动 Try 核对数据。备份目录：{path}",
            path = self.backup.display()
        )
    }

    pub(super) fn protect(job: &Job, root: &Path, recovery: &Recovery) -> AppResult<Option<Self>> {
        let marker = Self {
            version: 1,
            backup: root.join("profile_backup"),
            original: recovery.original.clone(),
        };
        if !marker.valid()
            || PROFILE_FILES.iter().any(|name| {
                marker.original[*name].is_some()
                    != job.saved_files.iter().any(|saved| saved == name)
            })
        {
            return Err("invalid_recovery_manifest".into());
        }
        if let Some(existing) = Self::read(&job.data)? {
            if existing != marker {
                return Err(existing.conflict());
            }
            return Ok(Some(existing));
        }
        // A stale invocation must not put a completed profile back on hold.
        if matches!(recovery.step, RestoreStep::Complete) {
            return Ok(None);
        }
        let path = job.data.join(MARKER);
        let mut file =
            tempfile::NamedTempFile::new_in(&job.data).map_err(|e| marker_error(&path, e))?;
        serde_json::to_writer(&mut file, &marker).map_err(|e| marker_error(&path, e))?;
        file.as_file()
            .sync_all()
            .map_err(|e| marker_error(&path, e))?;
        file.persist_noclobber(&path)
            .map_err(|e| marker_error(&path, e))?;
        Ok(Some(marker))
    }

    pub(super) fn clear_if_verified(&self, data: &Path) -> AppResult<()> {
        let mut instructions = Vec::new();
        for name in PROFILE_FILES {
            let current = profile_hash(&data.join(name)).map_err(|error| tr!(
                "暂时无法核对恢复文件 {file}。请关闭占用文件的程序后重新启动 Try。备份目录：{path}\n{error}",
                file = name, path = self.backup.display(), error = error
            ))?;
            let expected = &self.original[name];
            if &current != expected {
                instructions.push(if expected.is_some() {
                    tr!("请从确认完整的备份恢复 {file}。", file = name)
                } else {
                    tr!("{file} 在更新前不存在，请将它移出数据目录。", file = name)
                });
            }
        }
        if !instructions.is_empty() {
            return Err(tr!(
                "上次更新的恢复尚未完成，Try 没有打开数据。请先复制整个数据目录，保留最近的更改。\n数据目录：{data}\n备份目录：{backup}\n{steps}\n重新启动 Try 后会再次核对文件。",
                data = data.display(),
                backup = self.backup.display(),
                steps = instructions.join("\n")
            ));
        }
        // The helper could have stopped between the last verified write and
        // removing this receipt. Never clear a different or unreadable marker.
        let path = data.join(MARKER);
        if Self::read(data)?.as_ref() != Some(self) {
            return Err(marker_error(&path, "recovery_marker_changed"));
        }
        fs::remove_file(&path).map_err(|e| marker_error(&path, e))
    }
}
