//! The library commit and the learning file have separate atomic writes.
//! A small write-ahead record gates only reuse of affected identities. The
//! authoritative library, never the record itself, determines what to prune.
use crate::knowledge::{AppResult, Card, Library, MAX_STATE_BYTES, valid_id};
use crate::learning::Learner;
use crate::storage::{PENDING_HISTORY, Store, read_bounded, write_atomic};
use crate::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    version: u8,
    affected: BTreeMap<String, BTreeSet<String>>,
}

impl Pending {
    fn read(path: &Path) -> AppResult<Option<Self>> {
        let invalid = || {
            tr!(
                "无法核对待清理记录。请保留原文件并检查 {path}。",
                path = path.display()
            )
        };
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Ok(info) if info.is_file() => {}
            _ => return Err(invalid()),
        }
        let bytes = read_bounded(path, MAX_STATE_BYTES)?;
        let task: Self = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        if task.version != 1
            || task.affected.is_empty()
            || task.affected.iter().any(|(pack, ids)| {
                !valid_id(pack) || ids.is_empty() || ids.iter().any(|id| !valid_id(id))
            })
        {
            return Err(invalid());
        }
        Ok(Some(task))
    }

    fn write(&self, path: &Path) -> AppResult<()> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_STATE_BYTES {
            return Err(tr!("待清理的练习记录过多，请先恢复学习文件访问。").into());
        }
        write_atomic(path, &bytes)
    }
}

pub(super) struct Cleanup(PathBuf);

impl Cleanup {
    pub(super) fn finish(self, learner: &mut Learner, library: &Library) -> AppResult<()> {
        learner.reconcile_pending(library)?;
        std::fs::remove_file(self.0).map_err(|e| e.to_string())
    }
}

pub(super) fn resume(store: &Store, learner: &mut Learner, library: &Library) -> AppResult<()> {
    let path = store.directory().join(PENDING_HISTORY);
    if Pending::read(&path)?.is_some() {
        Cleanup(path).finish(learner, library)?;
    }
    Ok(())
}

fn cards(library: &Library) -> impl Iterator<Item = ((&str, &str), &Card)> {
    library.packs.iter().flat_map(|pack| {
        pack.cards
            .iter()
            .filter_map(move |card| Some(((pack.id.as_str(), card.id.as_deref()?), card)))
    })
}

pub(super) fn prepare(
    store: &Store,
    learner: &mut Learner,
    current: &Library,
    next: &Library,
) -> AppResult<Option<Cleanup>> {
    let path = store.directory().join(PENDING_HISTORY);
    let mut pending = Pending::read(&path)?;
    if pending.is_none() && !learner.may_have_history() {
        return Ok(None);
    }
    let mut old: HashMap<_, _> = cards(current).collect();
    for (key, card) in cards(next) {
        if old.get(&key) == Some(&card) {
            old.remove(&key);
        } else if pending
            .as_ref()
            .is_some_and(|p| p.affected.get(key.0).is_some_and(|ids| ids.contains(key.1)))
        {
            // The current version must retire the old record before a new one
            // with this key becomes visible. Unrelated edits are still allowed.
            Cleanup(path.clone())
                .finish(learner, current)
                .map_err(|error| {
                    tr!(
                        "旧练习记录尚未清理，请恢复文件访问后重试导入。{error}",
                        error = error
                    )
                })?;
            pending = None;
        }
    }
    if old.is_empty() {
        return Ok(pending.map(|_| Cleanup(path)));
    }
    // Both deletions and same-ID edits can invalidate old review fingerprints.
    // If the state write fails, replay against the original library is harmless.
    let mut task = pending.unwrap_or_else(|| Pending {
        version: 1,
        affected: BTreeMap::new(),
    });
    for (pack, id) in old.into_keys() {
        task.affected
            .entry(pack.to_owned())
            .or_default()
            .insert(id.to_owned());
    }
    task.write(&path)?;
    Ok(Some(Cleanup(path)))
}
