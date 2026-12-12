use crate::knowledge::{AppResult, KnowledgePack, Library, MAX_PACK_BYTES, MAX_STATE_BYTES};
use crate::media::{self, MediaStore};
use crate::tr;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(crate) const PENDING_HISTORY: &str = "pending_history.json";
pub(crate) const RECOVERY_MARKER: &str = ".try_recovery_pending.json";
pub(crate) const PROFILE_FILES: [&str; 4] = [
    "state.json",
    "learning_state.json",
    "update_check_state.json",
    PENDING_HISTORY,
];
const LOCK_FILE: &str = "try.lock";
const MANAGED_FOLDERS: [&str; 3] = ["media", "logs", "bug_reports"];

// Decoding directly into typed fields retains duplicate field errors that
// would be lost if we extracted the embedded media via serde_json::Value.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PackDocument {
    #[serde(flatten)]
    pack: KnowledgePack,
    #[serde(default, deserialize_with = "read_embedded_media")]
    media: Option<BTreeMap<String, String>>,
}

fn read_embedded_media<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, String>>, D::Error> {
    use serde::de::{Error, MapAccess, Visitor};
    struct Media;
    impl<'de> Visitor<'de> for Media {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of image IDs to embedded PNG data")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut map = BTreeMap::new();
            while let Some((key, value)) = entries.next_entry::<String, String>()? {
                if map.len() >= 128 || map.insert(key, value).is_some() {
                    return Err(A::Error::custom(tr!("知识包包含多余或过多的图片资源。")));
                }
            }
            Ok(map)
        }
    }
    deserializer.deserialize_map(Media).map(Some)
}

// Known references, not a cache of image bytes or file health. A broken
// reference may survive an unrelated save, but must not spread to other cards.
type MediaRefs = BTreeMap<String, BTreeMap<String, String>>;

fn media_refs(library: &Library) -> MediaRefs {
    library
        .packs
        .iter()
        .filter_map(|pack| {
            let refs: BTreeMap<_, _> = pack
                .cards
                .iter()
                .enumerate()
                .filter_map(|(index, card)| {
                    let image = card.prompt_image.as_ref()?;
                    let key = card.id.clone().unwrap_or_else(|| format!("#{index}"));
                    Some((key, image.clone()))
                })
                .collect();
            (!refs.is_empty()).then(|| (pack.id.clone(), refs))
        })
        .collect()
}

pub struct Store {
    directory: PathBuf,
    _lock: File,
    committed_media: Mutex<MediaRefs>,
}

impl Store {
    pub fn open(directory: PathBuf) -> AppResult<Self> {
        fs::create_dir_all(&directory)
            .map_err(|error| tr!("无法创建本地数据目录：{error}", error = error))?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(LOCK_FILE))
            .map_err(|error| tr!("无法打开本地数据锁：{error}", error = error))?;
        lock.try_lock().map_err(|error| {
            tr!(
                "无法独占本地数据。Try 可能已在运行，请从托盘打开主窗口。\n{error}",
                error = error
            )
        })?;
        Ok(Self {
            directory,
            _lock: lock,
            committed_media: Mutex::default(),
        })
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn media(&self) -> MediaStore {
        MediaStore::new(&self.directory)
    }

    /// Embedded image bytes exist only during interchange, never in Library/state.json.
    pub fn import_pack(&self, path: &Path) -> AppResult<KnowledgePack> {
        let bytes = read_bounded(path, media::MAX_BUNDLE_BYTES)?;
        let document = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        let PackDocument { pack, media } =
            serde_json::from_slice(document).map_err(crate::knowledge::pack_json_error)?;
        if media.as_ref().is_none_or(BTreeMap::is_empty) && bytes.len() as u64 > MAX_PACK_BYTES {
            return Err(tr!("这个知识包超过 2 MiB，请拆分后再导出。").into());
        }
        pack.validate()?;
        pack.check_export_size()?;
        let images = media.unwrap_or_default();
        let referenced: BTreeSet<_> = pack
            .cards
            .iter()
            .filter_map(|c| c.prompt_image.clone())
            .collect();
        if images.len() > 128
            || images.len() != referenced.len()
            || images.keys().any(|id| !referenced.contains(id))
        {
            return Err(tr!("知识包包含多余或过多的图片资源。").into());
        }
        let mut staged = Vec::new();
        let mut total = 0;
        for id in &referenced {
            if let Some(encoded) = images.get(id) {
                if encoded.len() > (media::MAX_IMAGE_BYTES as usize).div_ceil(3) * 4 {
                    return Err(tr!("知识包图片资源过大，请拆分知识包。").into());
                }
                let png = STANDARD
                    .decode(encoded)
                    .map_err(|_| tr!("知识包图片编码无效。"))?;
                total += png.len();
                if total > media::MAX_BUNDLE_MEDIA_BYTES {
                    return Err(tr!("知识包图片资源过大，请拆分知识包。").into());
                }
                staged.push((id, png));
            } else {
                return Err(tr!("题面图片缺失，请重新添加或导入知识包。").into());
            }
        }
        for (id, png) in staged {
            self.media().install(id, &png)?;
        }
        Ok(pack)
    }

    /// A retry no longer has permission to replace whatever now occupies the path.
    pub fn export_new_pack(&self, path: &Path, pack: &KnowledgePack) -> AppResult<()> {
        self.export_portable(path, pack, WriteMode::CreateNew)
    }

    pub fn export_portable_pack(&self, path: &Path, pack: &KnowledgePack) -> AppResult<()> {
        self.export_portable(path, pack, WriteMode::Replace)
    }

    fn export_portable(&self, path: &Path, pack: &KnowledgePack, mode: WriteMode) -> AppResult<()> {
        if managed_destination(&self.directory, path)
            .map_err(|error| tr!("无法确认导出位置，请选择其他文件夹。{error}", error = error))?
        {
            return Err(
                tr!("此位置由 Try 用于保存本地数据。请为知识包选择其他文件名或文件夹。").into(),
            );
        }
        let referenced: BTreeSet<_> = pack
            .cards
            .iter()
            .filter_map(|c| c.prompt_image.clone())
            .collect();
        if referenced.is_empty() {
            return Self::export_plain(path, pack, mode);
        }
        pack.validate()?;
        pack.check_export_size()?;
        let mut images = BTreeMap::new();
        let mut total = 0;
        if referenced.len() > 128 {
            return Err(tr!("知识包包含多余或过多的图片资源。").into());
        }
        for id in referenced {
            let png = self.media().read(&id)?;
            total += png.len();
            if total > media::MAX_BUNDLE_MEDIA_BYTES {
                return Err(tr!("知识包图片资源过大，请拆分知识包。").into());
            }
            images.insert(id, STANDARD.encode(png));
        }
        let mut document = serde_json::to_value(pack).map_err(|e| e.to_string())?;
        document["media"] = serde_json::to_value(images).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&document).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > media::MAX_BUNDLE_BYTES {
            return Err(tr!("知识包图片资源过大，请拆分知识包。").into());
        }
        write_atomic_with(path, &bytes, mode)
    }

    pub fn load(&self) -> AppResult<Library> {
        let path = self.directory.join("state.json");
        if !path.try_exists().map_err(|e| e.to_string())? {
            // A missing state file is not a new installation if progress
            // survived. Initializing the starter packs would orphan it.
            if [PENDING_HISTORY, "learning_state.json"]
                .iter()
                .any(|name| self.directory.join(name).try_exists().unwrap_or(true))
            {
                return Err(tr!(
                    "找不到题库配置，已保留练习记录。请先备份数据目录，再恢复对应的 state.json。\n{path}",
                    path = self.directory.display()
                ));
            }
            let library = Library::default();
            self.save(&library)?;
            log::info!(target: "try::storage", "event=state_initialized packs={}", library.packs.len());
            return Ok(library);
        }
        let bytes = read_bounded(&path, MAX_STATE_BYTES)?;
        let mut library: Library = serde_json::from_slice(&bytes).map_err(|error| {
            tr!(
                "本地数据无法读取，原文件已保留：{error}\n{p0}",
                p0 = path.display(),
                error = error
            )
        })?;
        library.validate()?;
        let ids_changed = library.ensure_card_ids();
        *self.committed_media.lock().unwrap() = media_refs(&library);
        let modes_changed = library.migrate_legacy_answer_modes();
        let configs_changed = library.migrate_legacy_practice_configs();
        let pause_changed = if let Some(enabled) = library.settings.reminders_enabled.take() {
            if !enabled {
                library.settings.pause = crate::reminder_schedule::PracticePause::UntilResumed;
            }
            true
        } else if library
            .settings
            .pause
            .expired(chrono::Utc::now().timestamp())
        {
            library.settings.pause = crate::reminder_schedule::PracticePause::None;
            true
        } else {
            false
        };
        if ids_changed || modes_changed || configs_changed || pause_changed {
            self.save(&library)?;
            log::info!(target: "try::storage",
                "event=state_migrated ids={ids_changed} modes={modes_changed} configs={configs_changed} pause={pause_changed}"
            );
        }
        log::info!(target: "try::storage",
            "event=state_loaded packs={} enabled_cards={}",
            library.packs.len(),
            library.enabled_card_count()
        );
        Ok(library)
    }

    pub fn save(&self, library: &Library) -> AppResult<()> {
        library.validate()?;
        self.save_state(library)
    }

    /// The session owns the unchanged, previously saved pack collection.
    pub(crate) fn save_preferences(&self, library: &Library) -> AppResult<()> {
        library.validate_preferences()?;
        self.save_state(library)
    }

    fn save_state(&self, library: &Library) -> AppResult<()> {
        let current = media_refs(library);
        let mut committed = self.committed_media.lock().unwrap();
        for (pack, refs) in &current {
            let old = committed.get(pack);
            if old == Some(refs) {
                continue;
            }
            let added: BTreeSet<_> = refs
                .iter()
                .filter(|(key, id)| old.and_then(|m| m.get(*key)) != Some(*id))
                .map(|(_, id)| id)
                .collect();
            if added.is_empty() {
                continue;
            }
            let ids: BTreeSet<_> = refs.values().collect();
            if ids.len() > 128 {
                return Err(tr!("知识包包含多余或过多的图片资源。").into());
            }
            let mut total = 0;
            for id in ids {
                total += if added.contains(id) {
                    // A same-sized but damaged old file must not spread to another card.
                    self.media().read(id)?.len() as u64
                } else {
                    // Reserve the full quota for a still-missing old file.
                    self.media().size(id).unwrap_or(media::MAX_IMAGE_BYTES)
                };
            }
            if total > media::MAX_BUNDLE_MEDIA_BYTES as u64 {
                return Err(tr!("知识包图片资源过大，请拆分知识包。").into());
            }
        }
        // Keep whitespace out of the local quota and synchronous writes.
        // User-facing pack exports still use indentation when they fit.
        let bytes = serde_json::to_vec(library).map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_STATE_BYTES {
            return Err(tr!("本地数据超过首版的 16 MiB 上限，请减少知识包。").into());
        }
        let result = write_atomic(&self.directory.join("state.json"), &bytes);
        match &result {
            Ok(()) => {
                *committed = current;
                log::debug!(target: "try::storage", "event=state_saved bytes={}", bytes.len())
            }
            Err(error) => {
                log::error!(target: "try::storage", "event=state_save_failed reason={error}")
            }
        }
        result
    }

    pub fn read_pack(path: &Path) -> AppResult<KnowledgePack> {
        let pack = KnowledgePack::from_json(&read_bounded(path, MAX_PACK_BYTES)?)?;
        log::info!(target: "try::storage", "event=pack_read cards={}", pack.cards.len());
        Ok(pack)
    }

    pub fn export_pack(path: &Path, pack: &KnowledgePack) -> AppResult<()> {
        Self::export_plain(path, pack, WriteMode::Replace)
    }

    fn export_plain(path: &Path, pack: &KnowledgePack, mode: WriteMode) -> AppResult<()> {
        pack.validate()?;
        let mut bytes = serde_json::to_vec_pretty(pack).map_err(|error| error.to_string())?;
        if bytes.len() as u64 > MAX_PACK_BYTES {
            bytes = serde_json::to_vec(pack).map_err(|error| error.to_string())?;
        }
        if bytes.len() as u64 > MAX_PACK_BYTES {
            return Err(tr!("这个知识包超过 2 MiB，请拆分后再导出。").into());
        }
        let result = write_atomic_with(path, &bytes, mode);
        match &result {
            Ok(()) => log::info!(target: "try::storage",
                "event=pack_exported cards={} bytes={}",
                pack.cards.len(),
                bytes.len()
            ),
            Err(error) => {
                log::error!(target: "try::storage", "event=pack_export_failed reason={error}")
            }
        }
        result
    }
}

pub(crate) fn read_bounded(path: &Path, limit: u64) -> AppResult<Vec<u8>> {
    let file = File::open(path)
        .map_err(|error| tr!("无法打开 {p0}：{error}", p0 = path.display(), error = error))?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| tr!("无法读取 {p0}：{error}", p0 = path.display(), error = error))?;
    if bytes.len() as u64 > limit {
        return Err(tr!("{p0} 超过允许的文件大小。", p0 = path.display()));
    }
    Ok(bytes)
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn managed_entry(data: &Path, path: &Path) -> bool {
    let Some(entry) = path
        .strip_prefix(data)
        .ok()
        .and_then(|tail| tail.iter().next())
    else {
        return false;
    };
    let entry = entry.to_string_lossy();
    // Normal Win32 file names ignore trailing spaces and periods. A stream
    // suffix still refers to the file preceding the colon.
    #[cfg(windows)]
    let entry = entry
        .split(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches([' ', '.']);
    PROFILE_FILES
        .into_iter()
        .chain([LOCK_FILE, RECOVERY_MARKER])
        .chain(MANAGED_FOLDERS)
        .any(|name| {
            if cfg!(any(windows, target_os = "macos")) {
                entry.eq_ignore_ascii_case(name)
            } else {
                entry == name
            }
        })
}

fn managed_destination(data: &Path, path: &Path) -> std::io::Result<bool> {
    // Check both the selected entry (including managed folders that point
    // elsewhere) and its resolved parent. The file itself may not exist yet.
    let selected = std::path::absolute(path)?;
    if !selected
        .components()
        .any(|part| part == std::path::Component::ParentDir)
        && managed_entry(&std::path::absolute(data)?, &selected)
    {
        return Ok(true);
    }
    let data = data.canonicalize()?;
    let name = path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    if managed_entry(&data, &parent_directory(path).canonicalize()?.join(name)) {
        return Ok(true);
    }
    // Resolve existing file aliases as well, including short names on Windows.
    match path.canonicalize() {
        Ok(target) => Ok(managed_entry(&data, &target)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

enum WriteMode {
    Replace,
    CreateNew,
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    write_atomic_with(path, bytes, WriteMode::Replace)
}

fn write_atomic_with(path: &Path, bytes: &[u8], mode: WriteMode) -> AppResult<()> {
    let mut temporary = tempfile::NamedTempFile::new_in(parent_directory(path))
        .map_err(|error| tr!("无法在目标目录创建临时文件：{error}", error = error))?;
    temporary
        .write_all(bytes)
        .map_err(|error| tr!("无法写入文件：{error}", error = error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| tr!("无法保存文件：{error}", error = error))?;
    let result = match mode {
        WriteMode::Replace => temporary.persist(path),
        WriteMode::CreateNew => temporary.persist_noclobber(path),
    };
    result.map_err(|error| {
        if matches!(mode, WriteMode::CreateNew)
            && error.error.kind() == std::io::ErrorKind::AlreadyExists
        {
            return tr!("目标文件已存在。请重新导出并确认保存位置。").to_owned();
        }
        tr!(
            "无法保存到 {p0}：{error}",
            p0 = path.display(),
            error = error
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_retry_only_creates_new_files_and_explicit_export_can_replace() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path().join("data")).unwrap();
        let mut pack = Library::default().packs.remove(0);
        let file = folder.path().join("pack.json");
        store.export_new_pack(&file, &pack).unwrap();
        assert_eq!(Store::read_pack(&file).unwrap(), pack);
        fs::write(&file, b"newer file").unwrap();
        pack.name = "Edited".into();
        let error = store.export_new_pack(&file, &pack).unwrap_err();
        assert_eq!(error, tr!("目标文件已存在。请重新导出并确认保存位置。"));
        assert_eq!(fs::read(&file).unwrap(), b"newer file");
        store.export_portable_pack(&file, &pack).unwrap();
        assert_eq!(Store::read_pack(&file).unwrap(), pack);
    }

    #[test]
    fn portable_export_preserves_existing_and_absent_profile_files() {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        let store = Store::open(data.clone()).unwrap();
        let library = store.load().unwrap();
        let mut pack = library.packs[0].clone();
        pack.id = "state".into();
        for name in [
            "state.json",
            "try.lock",
            "learning_state.json",
            "pending_history.json",
            "update_check_state.json",
            ".try_recovery_pending.json",
        ] {
            let target = data.join(name);
            let before = fs::read(&target).ok();
            assert!(
                store.export_portable_pack(&target, &pack).is_err(),
                "{name}"
            );
            assert!(store.export_new_pack(&target, &pack).is_err(), "{name}");
            assert_eq!(fs::read(&target).ok(), before);
            let external = folder.path().join(name);
            store.export_portable_pack(&external, &pack).unwrap();
            assert_eq!(Store::read_pack(&external).unwrap(), pack);
        }
        assert!(Store::open(data.clone()).is_err());
        drop(store);
        assert_eq!(Store::open(data).unwrap().load().unwrap(), library);
    }

    #[test]
    fn portable_export_respects_managed_subfolders_and_allows_user_files() {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        let store = Store::open(data.clone()).unwrap();
        let pack = Library::default().packs.remove(0);
        for managed in ["media", "logs", "bug_reports"] {
            let subfolder = data.join(managed);
            fs::create_dir_all(subfolder.join("nested")).unwrap();
            let existing = subfolder.join("existing.json");
            fs::write(&existing, b"preserve").unwrap();
            assert!(store.export_portable_pack(&existing, &pack).is_err());
            assert_eq!(fs::read(&existing).unwrap(), b"preserve");
            let new = subfolder.join("nested/new.json");
            assert!(store.export_portable_pack(&new, &pack).is_err());
            assert!(!new.exists());
        }
        fs::create_dir(data.join("media_exports")).unwrap();
        assert!(
            store
                .export_portable_pack(&data.join("media_exports/../state.json"), &pack)
                .is_err()
        );
        for allowed in ["state_backup.json", "media_exports/state.json"] {
            let file = data.join(allowed);
            store.export_portable_pack(&file, &pack).unwrap();
            assert_eq!(Store::read_pack(&file).unwrap(), pack);
        }
    }

    #[test]
    #[cfg(windows)]
    fn portable_export_recognizes_windows_profile_name_aliases() {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        let store = Store::open(data.clone()).unwrap();
        let pack = Library::default().packs.remove(0);
        for name in [
            "STATE.JSON",
            "state.json. ",
            "Pending_History.JSON",
            "state.json:other",
        ] {
            let target = folder.path().join("DATA").join(name);
            assert!(
                store.export_portable_pack(&target, &pack).is_err(),
                "{name}"
            );
        }
        assert!(!data.join("state.json").exists());
    }

    #[test]
    #[cfg(unix)]
    fn portable_export_checks_the_directory_behind_a_symbolic_link() {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        let store = Store::open(data.clone()).unwrap();
        let pack = Library::default().packs.remove(0);
        let alias = folder.path().join("alias");
        std::os::unix::fs::symlink(&data, &alias).unwrap();
        assert!(
            store
                .export_portable_pack(&alias.join("state.json"), &pack)
                .is_err()
        );
        assert!(!data.join("state.json").exists());
        store
            .export_portable_pack(&alias.join("export.json"), &pack)
            .unwrap();
    }

    #[test]
    fn media_pack_is_self_contained_and_state_keeps_only_resource_ids() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let store = Store::open(source.path().join("data")).unwrap();
        let image_path = source.path().join("source.png");
        image::DynamicImage::new_rgb8(40, 20)
            .save(&image_path)
            .unwrap();
        let normalized = media::normalize_file(&image_path).unwrap();
        store
            .media()
            .install(&normalized.id, &normalized.png)
            .unwrap();
        let mut library = Library::default();
        library.packs[0].cards[0].prompt_image = Some(normalized.id.clone());
        library.packs[0].cards[0].prompt.clear();
        library.packs[0].cards[0].prompt_latex = None;
        library.packs[0].cards[1].prompt_image = Some(normalized.id.clone());
        store.save(&library).unwrap();
        fs::remove_file(&image_path).unwrap();
        assert_eq!(store.load().unwrap().packs, library.packs);
        let raw_state = fs::read_to_string(store.directory().join("state.json")).unwrap();
        assert!(!raw_state.contains("data:image"));
        assert!(!raw_state.contains(&STANDARD.encode(&normalized.png)));
        let state = store.directory().join("state.json");
        assert!(
            store
                .export_portable_pack(&state, &library.packs[0])
                .is_err()
        );
        assert_eq!(fs::read_to_string(&state).unwrap(), raw_state);
        let bundle = target.path().join("images.json");
        store.export_new_pack(&bundle, &library.packs[0]).unwrap();
        let before_retry = fs::read(&bundle).unwrap();
        let mut different = library.packs[0].clone();
        different.name = "Changed".into();
        assert!(store.export_new_pack(&bundle, &different).is_err());
        assert_eq!(fs::read(&bundle).unwrap(), before_retry);
        store
            .export_portable_pack(&bundle, &library.packs[0])
            .unwrap();
        assert_eq!(fs::read(&bundle).unwrap(), before_retry);
        let document: serde_json::Value =
            serde_json::from_slice(&fs::read(&bundle).unwrap()).unwrap();
        assert_eq!(document["media"].as_object().unwrap().len(), 1);
        let other = Store::open(target.path().join("fresh_data")).unwrap();
        let imported = other.import_pack(&bundle).unwrap();
        assert_eq!(imported, library.packs[0]);
        assert_eq!(other.media().read(&normalized.id).unwrap(), normalized.png);
        let before = fs::read(store.directory().join("state.json")).unwrap();
        let mut invalid = document.clone();
        invalid["media"][&normalized.id] = serde_json::json!(STANDARD.encode(b"corrupt"));
        fs::write(&bundle, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(store.import_pack(&bundle).is_err());
        assert_eq!(
            fs::read(store.directory().join("state.json")).unwrap(),
            before
        );
        assert_eq!(store.media().read(&normalized.id).unwrap(), normalized.png);
        invalid["cards"][0]["prompt_image"] = serde_json::json!("../../outside.png");
        fs::write(&bundle, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(other.import_pack(&bundle).is_err());
        drop(store);
        let reopened = Store::open(source.path().join("data")).unwrap();
        assert_eq!(reopened.load().unwrap().packs, library.packs);
    }

    #[test]
    fn deleting_questions_persists_and_empty_packs_export_and_reimport() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut library = store.load().unwrap();
        let original = library.packs[0].clone();
        library.settings.enabled_pack_ids = vec![original.id.clone()];
        for card in &original.cards {
            library
                .delete_card(&original.id, card.id.as_deref().unwrap())
                .unwrap();
        }
        store.save(&library).unwrap();
        drop(store);
        let store = Store::open(directory.path().to_owned()).unwrap();
        assert_eq!(store.load().unwrap(), library);
        let exported = directory.path().join("empty_pack.json");
        Store::export_pack(&exported, &library.packs[0]).unwrap();
        let imported = Store::read_pack(&exported).unwrap();
        assert_eq!(imported, library.packs[0]);
        library.import(imported, true).unwrap();
        library
            .save_card(&original.id, None, original.cards[0].clone())
            .unwrap();
        store.save(&library).unwrap();
        assert_eq!(store.load().unwrap(), library);
        assert_eq!(library.enabled_card_count(), 1);
    }

    #[test]
    fn deleting_the_last_pack_survives_reopening_and_allows_reimport() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut library = store.load().unwrap();
        let original = library.packs[0].clone();
        library.settings.interval_minutes = 47;
        let ids: Vec<_> = library.packs.iter().map(|pack| pack.id.clone()).collect();
        for id in ids {
            library.delete_pack(&id).unwrap();
        }
        store.save(&library).unwrap();
        drop(store);

        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut reloaded = store.load().unwrap();
        assert_eq!(reloaded, library);
        assert!(reloaded.packs.is_empty());
        assert_eq!(reloaded.enabled_card_count(), 0);
        assert_eq!(reloaded.settings.interval_minutes, 47);
        assert!(crate::practice::select_question(&reloaded, None, &mut rand::rng()).is_none());

        reloaded.import(original.clone(), false).unwrap();
        store.save(&reloaded).unwrap();
        assert_eq!(store.load().unwrap().packs, [original]);
        assert!(reloaded.enabled_card_count() > 0);
    }

    #[test]
    fn fixed_overrides_migrate_to_effective_question_modes_once() {
        use crate::knowledge::{AnswerMode, PracticeConfig};
        for (config, expected) in [
            (PracticeConfig::Custom, AnswerMode::TrueFalse),
            (PracticeConfig::Input, AnswerMode::Input),
            (PracticeConfig::MultipleChoice, AnswerMode::MultipleChoice),
            (PracticeConfig::TrueFalse, AnswerMode::TrueFalse),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let mut old = Library::default();
            let pack = old.packs[0].clone();
            let id = pack.cards[0].id.as_ref().unwrap();
            old.set_all_answer_modes(&pack.id, AnswerMode::TrueFalse)
                .unwrap();
            old.set_card_enabled(&pack.id, id, false).unwrap();
            old.settings.interval_minutes = 49;
            old.settings
                .pack_practice_configs
                .insert(pack.id.clone(), config);
            let store = Store::open(directory.path().to_owned()).unwrap();
            store.save(&old).unwrap();
            let mut migrated = store.load().unwrap();
            assert!(migrated.settings.pack_practice_configs.is_empty());
            assert_eq!(migrated.uniform_answer_mode(&pack.id), Some(expected));
            assert_eq!(migrated.packs, old.packs);
            assert_eq!(
                migrated.settings.excluded_card_ids,
                old.settings.excluded_card_ids
            );
            assert_eq!(migrated.settings.interval_minutes, 49);
            let changed = if expected == AnswerMode::Input {
                AnswerMode::TrueFalse
            } else {
                AnswerMode::Input
            };
            migrated
                .set_card_answer_mode(&pack.id, id, changed)
                .unwrap();
            store.save(&migrated).unwrap();
            assert_eq!(store.load().unwrap(), migrated);
        }
    }

    #[test]
    fn pack_metadata_survives_restart_and_export_without_changing_identity() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut library = store.load().unwrap();
        let original = library.packs[0].clone();
        let settings = library.settings.clone();
        library.rename_pack(&original.id, "  常见角  ").unwrap();
        library.set_pack_tag(&original.id, "  数学  ").unwrap();
        assert_eq!(library.packs[0].tag, "数学");
        library
            .set_pack_description(&original.id, "先记住常见角。\n偶尔看一眼。")
            .unwrap();
        let valid = library.clone();
        assert!(library.rename_pack(&original.id, "  ").is_err());
        for tag in ["长".repeat(25), "数学\n化学".into(), "数学\t".into()] {
            assert!(library.set_pack_tag(&original.id, &tag).is_err());
        }
        assert!(
            library
                .set_pack_description(&original.id, &"长".repeat(2001))
                .is_err()
        );
        assert_eq!(library, valid);
        store.save(&library).unwrap();
        assert_eq!(store.load().unwrap(), library);
        let path = directory.path().join("with_description.json");
        Store::export_pack(&path, &library.packs[0]).unwrap();
        assert_eq!(Store::read_pack(&path).unwrap(), library.packs[0]);
        assert_eq!(library.packs[0].id, original.id);
        assert_eq!(library.packs[0].cards, original.cards);
        assert_eq!(library.settings, settings);
    }

    #[test]
    fn legacy_data_keeps_packs_and_persists_tag_visibility_separately_from_exports() {
        let directory = tempfile::tempdir().unwrap();
        let old = Library::default();
        let mut json = serde_json::to_value(&old).unwrap();
        for pack in json["packs"].as_array_mut().unwrap() {
            pack.as_object_mut().unwrap().remove("tag");
        }
        json["settings"]
            .as_object_mut()
            .unwrap()
            .remove("show_pack_tags");
        fs::write(
            directory.path().join("state.json"),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut restored = store.load().unwrap();
        assert!(restored.settings.show_pack_tags);
        assert!(restored.packs.iter().all(|pack| pack.tag.is_empty()));
        for (previous, current) in old.packs.iter().zip(&restored.packs) {
            assert_eq!(previous.cards, current.cards);
        }
        let id = restored.packs[0].id.clone();
        restored.set_pack_tag(&id, "化学").unwrap();
        restored.settings.show_pack_tags = false;
        store.save(&restored).unwrap();
        let loaded = store.load().unwrap();
        assert!(!loaded.settings.show_pack_tags);
        let path = directory.path().join("tagged.json");
        Store::export_pack(&path, &loaded.packs[0]).unwrap();
        assert_eq!(Store::read_pack(&path).unwrap().tag, "化学");
        let exported: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(exported.get("show_pack_tags").is_none());
        restored.set_pack_tag(&id, "").unwrap();
        store.save(&restored).unwrap();
        assert!(store.load().unwrap().packs[0].tag.is_empty());
    }

    #[test]
    fn legacy_pack_modes_migrate_once_to_existing_questions() {
        use crate::knowledge::AnswerMode;
        let directory = tempfile::tempdir().unwrap();
        let mut old = Library::default();
        old.settings.enabled_pack_ids.clear();
        old.settings
            .answer_modes
            .insert(old.packs[0].id.clone(), AnswerMode::TrueFalse);
        let original_cards = old.packs[0].cards.clone();
        let mut json = serde_json::to_value(&old).unwrap();
        json["settings"]
            .as_object_mut()
            .unwrap()
            .remove("card_answer_modes");
        fs::write(
            directory.path().join("state.json"),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let migrated = store.load().unwrap();
        assert!(migrated.settings.answer_modes.is_empty());
        assert_eq!(migrated.packs[0].cards, original_cards);
        assert_eq!(
            migrated.uniform_answer_mode(&migrated.packs[0].id),
            Some(AnswerMode::TrueFalse)
        );
        assert_eq!(migrated.enabled_card_count(), 0);
        assert_eq!(
            migrated.settings.interval_minutes,
            old.settings.interval_minutes
        );
        assert_eq!(store.load().unwrap(), migrated);
        let mut mixed = migrated;
        let pack_id = mixed.packs[0].id.clone();
        let card_id = mixed.packs[0].cards[0].id.clone().unwrap();
        mixed
            .set_card_answer_mode(&pack_id, &card_id, AnswerMode::Input)
            .unwrap();
        store.save(&mixed).unwrap();
        drop(store);
        let reopened = Store::open(directory.path().to_owned()).unwrap();
        assert_eq!(
            reopened.load().unwrap(),
            mixed,
            "Restart must not reapply the old pack-wide mode"
        );
    }

    #[test]
    fn legacy_state_migrates_ids_without_enabling_disabled_packs() {
        let directory = tempfile::tempdir().unwrap();
        let mut old = Library::default();
        old.settings.enabled_pack_ids.clear();
        old.settings.interval_minutes = 47;
        for pack in &mut old.packs {
            for card in &mut pack.cards {
                card.id = None;
            }
        }
        let mut old_json = serde_json::to_value(&old).unwrap();
        old_json["settings"]
            .as_object_mut()
            .unwrap()
            .remove("excluded_card_ids");
        fs::write(
            directory.path().join("state.json"),
            serde_json::to_vec(&old_json).unwrap(),
        )
        .unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let migrated = store.load().unwrap();
        assert_eq!(migrated.enabled_card_count(), 0);
        assert_eq!(migrated.settings, old.settings);
        assert!(migrated.packs[0].cards.iter().all(|card| card.id.is_some()));
        assert_eq!(
            store.load().unwrap(),
            migrated,
            "Identifiers are saved once"
        );
    }

    #[test]
    fn edited_question_and_partial_selection_survive_restart_and_export() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut library = store.load().unwrap();
        library.settings.enabled_pack_ids.clear();
        let pack_id = library.packs[0].id.clone();
        let card_id = library.packs[0].cards[0].id.clone().unwrap();
        library.set_pack_enabled(&pack_id, false).unwrap();
        library.set_card_enabled(&pack_id, &card_id, true).unwrap();
        let mut edited = library.packs[0].cards[0].clone();
        edited.prompt = "Edited 中文 question".into();
        library.save_card(&pack_id, Some(&card_id), edited).unwrap();
        library
            .set_card_answer_mode(&pack_id, &card_id, crate::knowledge::AnswerMode::TrueFalse)
            .unwrap();
        store.save(&library).unwrap();
        drop(store);
        let reopened = Store::open(directory.path().to_owned()).unwrap();
        let restored = reopened.load().unwrap();
        assert_eq!(restored, library);
        assert_eq!(
            restored.card_answer_mode(&pack_id, &card_id),
            crate::knowledge::AnswerMode::TrueFalse
        );
        assert_eq!(restored.enabled_card_count(), 1);
        let path = directory.path().join("edited_export.json");
        Store::export_pack(&path, &library.packs[0]).unwrap();
        assert_eq!(Store::read_pack(&path).unwrap(), library.packs[0]);
    }

    #[test]
    fn display_durations_migrate_independently_and_survive_restart() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut original = store.load().unwrap();
        original.settings.feedback_seconds = 17;
        let mut legacy = serde_json::to_value(&original).unwrap();
        legacy["settings"]
            .as_object_mut()
            .unwrap()
            .remove("knowledge_seconds");
        let path = directory.path().join("state.json");
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        fs::write(&path, &legacy_bytes).unwrap();

        let mut library = store.load().unwrap();
        assert_eq!(library.settings.feedback_seconds, 17);
        assert_eq!(library.settings.knowledge_seconds, 17);
        assert_eq!(fs::read(&path).unwrap(), legacy_bytes);
        assert_eq!(library.packs, original.packs);

        library.settings.feedback_seconds = 2;
        store.save(&library).unwrap();
        assert_eq!(store.load().unwrap().settings.knowledge_seconds, 17);
        library.settings.knowledge_seconds = 25;
        store.save(&library).unwrap();
        drop(store);
        let reopened = Store::open(directory.path().to_owned()).unwrap();
        assert_eq!(reopened.load().unwrap(), library);

        let saved = fs::read(&path).unwrap();
        for (feedback, knowledge) in [(0, 25), (61, 25), (2, 0), (2, 61)] {
            let mut invalid = library.clone();
            invalid.settings.feedback_seconds = feedback;
            invalid.settings.knowledge_seconds = knowledge;
            assert!(reopened.save(&invalid).is_err());
            assert_eq!(fs::read(&path).unwrap(), saved);
        }
        for invalid_value in [serde_json::Value::Null, 0.into(), 61.into(), (-1).into()] {
            let mut invalid = serde_json::to_value(&library).unwrap();
            invalid["settings"]["knowledge_seconds"] = invalid_value;
            fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
            assert!(reopened.load().is_err(), "Invalid values must not migrate");
        }
    }

    #[test]
    fn startup_display_preferences_survive_restart() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut legacy = serde_json::to_value(store.load().unwrap()).unwrap();
        legacy["settings"]["feedback_seconds"] = 1.into();
        legacy["settings"]["knowledge_seconds"] = 15.into();
        legacy["settings"]
            .as_object_mut()
            .unwrap()
            .remove("knowledge_only");
        let path = directory.path().join("state.json");
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        fs::write(&path, &legacy_bytes).unwrap();
        let previous = store.load().unwrap();
        assert!(!previous.settings.knowledge_only);
        assert_eq!(previous.settings.feedback_seconds, 1);
        assert_eq!(previous.settings.knowledge_seconds, 15);
        assert_eq!(fs::read(&path).unwrap(), legacy_bytes);

        let mut preferences = serde_json::to_value(&previous).unwrap();
        preferences["settings"]["knowledge_only"] = true.into();
        fs::write(&path, serde_json::to_vec(&preferences).unwrap()).unwrap();
        let knowledge = store
            .load()
            .expect("The saved knowledge-display preference must be restored");
        store.save(&knowledge).unwrap();
        drop(store);

        let store = Store::open(directory.path().to_owned()).unwrap();
        let restored = store.load().unwrap();
        assert_eq!(restored, knowledge);
        assert_eq!(restored.settings.feedback_seconds, 1);
        assert_eq!(restored.settings.knowledge_seconds, 15);
        assert_eq!(
            serde_json::to_value(&restored).unwrap()["settings"]["knowledge_only"],
            true
        );
        assert_eq!(restored.packs, previous.packs);

        let mut preferences = serde_json::to_value(&restored).unwrap();
        preferences["settings"]["knowledge_only"] = false.into();
        let answer = serde_json::from_value(preferences).unwrap();
        store.save(&answer).unwrap();
        drop(store);
        let restored = Store::open(directory.path().to_owned())
            .unwrap()
            .load()
            .unwrap();
        assert_eq!(restored, answer);
        assert_eq!(restored.settings.feedback_seconds, 1);
        assert_eq!(restored.settings.knowledge_seconds, 15);
    }

    #[test]
    fn settings_and_imported_content_survive_source_removal_and_restart() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut library = store.load().unwrap();
        library.settings.interval_minutes = 45;
        library.settings.feedback_seconds = 1;
        library.settings.knowledge_seconds = 30;
        library.settings.pause = crate::reminder_schedule::PracticePause::from_minutes(
            180,
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
        library.settings.quiet_hours =
            crate::reminder_schedule::QuietHours::from_text(true, "22:30", "07:15").unwrap();
        library.settings.popup_corner = crate::window_position::PopupCorner::TopLeft;
        library.settings.popup_position = Some(crate::window_position::SavedPopupPosition {
            monitor: "left_display".into(),
            x: 80.0,
            y: 120.0,
        });
        library.settings.remember_position = false;
        assert!(library.settings.custom_popup_position().is_none());
        library
            .settings
            .set_custom_popup_position(crate::window_position::SavedPopupPosition {
                monitor: "left_display".into(),
                x: 110.0,
                y: 140.0,
            });
        library.settings.practice_card_size = Some(crate::window_position::PracticeCardSize {
            // A locked card saved at the previous minimum must still load.
            width: 280,
            height: 190,
        });
        library.settings.practice_card_locked = true;
        let mut imported = library.packs[0].clone();
        imported.id = "my_math".into();
        let source_directory = tempfile::tempdir().unwrap();
        let source = source_directory.path().join("original.json");
        Store::export_pack(&source, &imported).unwrap();
        library
            .import(Store::read_pack(&source).unwrap(), false)
            .unwrap();
        store.save(&library).unwrap();
        drop(store);

        let moved = source_directory.path().join("renamed.json");
        fs::rename(&source, &moved).unwrap();
        fs::remove_file(&moved).unwrap();
        drop(source_directory);
        let reopened = Store::open(directory.path().to_owned()).unwrap();
        let restored = reopened.load().unwrap();
        assert_eq!(
            restored.settings.custom_popup_position(),
            library.settings.popup_position.as_ref(),
        );
        assert_eq!(restored, library);
    }

    #[test]
    fn starter_content_is_created_once_without_expanding_existing_personal_libraries() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let starter = store.load().unwrap();
        assert_eq!(starter, Library::default());
        assert_eq!(store.load().unwrap(), starter);
        drop(store);

        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut existing = crate::test_fixtures::regression_library();
        existing.settings.interval_minutes = 47;
        existing.packs[0].name = "我的题库".into();
        store.save(&existing).unwrap();
        let before = fs::read(directory.path().join("state.json")).unwrap();
        drop(store);
        let store = Store::open(directory.path().to_owned()).unwrap();
        assert_eq!(store.load().unwrap(), existing);
        assert_eq!(
            fs::read(directory.path().join("state.json")).unwrap(),
            before
        );
    }

    #[test]
    fn old_disabled_reminders_become_manual_pause_and_expired_pause_is_cleared() {
        use crate::reminder_schedule::PracticePause;
        for enabled in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let store = Store::open(directory.path().to_owned()).unwrap();
            let original = Library::default();
            let mut old = serde_json::to_value(&original).unwrap();
            old["settings"]["reminders_enabled"] = enabled.into();
            old["settings"].as_object_mut().unwrap().remove("pause");
            fs::write(
                directory.path().join("state.json"),
                serde_json::to_vec(&old).unwrap(),
            )
            .unwrap();
            let restored = store.load().unwrap();
            let mut expected = original;
            expected.settings.pause = if enabled {
                PracticePause::None
            } else {
                PracticePause::UntilResumed
            };
            assert_eq!(restored, expected);
            assert_eq!(store.load().unwrap(), expected);
            assert!(
                serde_json::to_value(&expected).unwrap()["settings"]
                    .get("reminders_enabled")
                    .is_none()
            );
        }
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut library = Library::default();
        library.settings.pause = PracticePause::Timed {
            until: chrono::Utc::now().timestamp() - 1,
            minutes: 180,
        };
        store.save(&library).unwrap();
        library.settings.pause = PracticePause::None;
        assert_eq!(store.load().unwrap(), library);
        assert_eq!(store.load().unwrap(), library);
        library.settings.pause = PracticePause::UntilResumed;
        store.save(&library).unwrap();
        assert_eq!(store.load().unwrap(), library);
    }

    #[test]
    fn rejected_save_does_not_overwrite_good_data() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        let mut invalid = store.load().unwrap();
        let original = fs::read(directory.path().join("state.json")).unwrap();
        invalid.settings.interval_minutes = 0;
        assert!(store.save(&invalid).is_err());
        assert_eq!(
            fs::read(directory.path().join("state.json")).unwrap(),
            original
        );
        invalid.settings.interval_minutes = 30;
        invalid.settings.quiet_hours.start_minute = 1440;
        assert!(store.save(&invalid).is_err());
        assert_eq!(
            fs::read(directory.path().join("state.json")).unwrap(),
            original
        );
    }

    #[test]
    fn export_can_be_reimported_and_replaces_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("export.json");
        fs::write(&path, "old content").unwrap();
        let pack = Library::default().packs.remove(0);
        Store::export_pack(&path, &pack).unwrap();
        assert_eq!(Store::read_pack(&path).unwrap(), pack);
    }

    #[test]
    fn portable_and_plain_readers_agree_on_bom_duplicates_and_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_owned()).unwrap();
        let path = dir.path().join("pack.json");
        let json = r#"{"format":"try","schema_version":1,"id":"demo","name":"Demo","cards":[{"prompt":"Q","answer":"a"}]}"#;
        fs::write(&path, format!("\u{feff}{json}")).unwrap();
        assert_eq!(
            Store::read_pack(&path).unwrap(),
            store.import_pack(&path).unwrap()
        );
        for invalid in [
            json.replace(r#""answer":"a""#, r#""answer":"b","answer":"a""#),
            json.replace(r#""id":"demo""#, r#""id":"abc","id":"demo""#),
            json.replace(r#""cards":"#, r#""extra":0,"cards":"#),
            json.replace(r#""cards":"#, r#""media":null,"cards":"#),
            json.replace(r#""cards":"#, r#""media":{},"media":{},"cards":"#),
        ] {
            fs::write(&path, &invalid).unwrap();
            assert!(Store::read_pack(&path).is_err());
            assert!(store.import_pack(&path).is_err(), "{invalid}");
        }
    }

    #[test]
    fn local_limit_counts_saved_json_bytes_and_an_oversized_edit_preserves_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let mut library = Library::default();
        let mut pack = library.packs.remove(0);
        let sample: crate::knowledge::Card =
            serde_json::from_str(r#"{"prompt":"p","answer":"a"}"#).unwrap();
        pack.cards = (0..2000)
            .map(|i| {
                let mut card = sample.clone();
                card.id = Some(format!("c{i}"));
                card.prompt = "p".repeat(760);
                card
            })
            .collect();
        library.packs = (0..10)
            .map(|i| {
                let mut copy = pack.clone();
                copy.id = format!("pack_{i}");
                copy
            })
            .collect();
        library.settings.enabled_pack_ids.clear();
        assert!(serde_json::to_vec_pretty(&library).unwrap().len() as u64 > MAX_STATE_BYTES);
        let compact = serde_json::to_vec(&library).unwrap();
        assert!(compact.len() as u64 <= MAX_STATE_BYTES);
        store.save(&library).unwrap();
        assert!(store.load().unwrap() == library);
        let extra = "q".repeat(80);
        for pack in &mut library.packs {
            for card in &mut pack.cards {
                card.prompt.push_str(&extra);
            }
        }
        assert!(store.save(&library).unwrap_err().contains("16 MiB"));
        assert!(fs::read(dir.path().join("state.json")).unwrap() == compact);
    }

    #[test]
    fn pack_errors_show_a_location_or_field_without_echoing_large_values() {
        use crate::i18n::{InterfaceLanguage, activate};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let path = dir.path().join("bad.json");
        let prefix = r#"{"format":"try","schema_version":1,"id":"demo","name":"Demo","cards":"#;
        for (language, syntax, list, end) in [
            (InterfaceLanguage::Chinese, "第 2 行", "数组", "不完整"),
            (InterfaceLanguage::English, "line 2", "array", "incomplete"),
        ] {
            activate(language);
            for (json, expected) in [
                (format!("{prefix}\n[?]}}"), syntax),
                (
                    format!("{prefix}\"{}\"}}", "private_value".repeat(1024)),
                    list,
                ),
                (format!("{prefix}[{{\"prompt\":\"word\"}}]}}"), "answer"),
                (format!("{prefix}["), end),
            ] {
                fs::write(&path, json).unwrap();
                for result in [Store::read_pack(&path), store.import_pack(&path)] {
                    let error = result.unwrap_err();
                    assert!(error.len() <= 256 && !error.contains("private_value"));
                    assert!(error.contains(expected), "{error}");
                }
            }
        }
    }

    #[test]
    fn an_empty_media_map_does_not_increase_the_plain_pack_limit() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_owned()).unwrap();
        let path = dir.path().join("pack.json");
        let mut bytes = br#"{"format":"try","schema_version":1,"id":"demo","name":"Demo","cards":[],"media":{}}"#.to_vec();
        bytes.resize(MAX_PACK_BYTES as usize + 1, b' ');
        fs::write(&path, bytes).unwrap();
        assert!(store.import_pack(&path).is_err());
    }

    #[test]
    fn damaged_media_can_be_retained_but_not_assigned_to_another_card() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_owned()).unwrap();
        let mut library = Library::default();
        let id = "a".repeat(64);
        fs::create_dir(dir.path().join("media")).unwrap();
        fs::write(dir.path().join("media").join(format!("{id}.png")), b"bad").unwrap();
        library.packs[0].cards[0].prompt_image = Some(id.clone());
        fs::write(
            dir.path().join("state.json"),
            serde_json::to_vec(&library).unwrap(),
        )
        .unwrap();
        let mut library = store.load().unwrap();
        library.settings.feedback_seconds = 10;
        store.save(&library).unwrap();
        let mut bad = library.clone();
        bad.packs[0].cards[1].prompt_image = Some(id);
        assert!(store.save(&bad).is_err());
        assert_eq!(store.load().unwrap(), library);
    }

    #[test]
    fn metadata_edits_preserve_the_export_limit_and_allow_incremental_repairs() {
        let mut pack = Library::default().packs.remove(0);
        pack.id = "near_limit".into();
        pack.name = "a".into();
        pack.tag.clear();
        pack.description.clear();
        pack.cards = (0..1050)
            .map(|i| {
                serde_json::from_value(serde_json::json!({
                    "id":format!("q{i}"),"prompt":"q".repeat(1000),"answer":"a".repeat(1000)
                }))
                .unwrap()
            })
            .collect();
        // Fill the compact UTF-8 representation to exactly the limit.
        let mut excess = serde_json::to_vec(&pack).unwrap().len() - MAX_PACK_BYTES as usize;
        for card in &mut pack.cards {
            let remove = excess.min(999);
            card.prompt.truncate(1000 - remove);
            excess -= remove;
        }
        assert_eq!(
            serde_json::to_vec(&pack).unwrap().len() as u64,
            MAX_PACK_BYTES
        );
        let mut library = Library::default();
        library.import(pack.clone(), false).unwrap();
        let id = &pack.id;
        assert!(library.rename_pack(id, "新").is_err());
        assert!(library.set_pack_tag(id, "tag").is_err());
        assert!(library.set_pack_description(id, "about").is_err());
        assert_eq!(library.packs.last().unwrap(), &pack);

        // A pre-existing oversized pack remains editable in multiple steps.
        library.packs.last_mut().unwrap().description = "old description".into();
        library.set_pack_description(id, "old").unwrap();
        assert!(library.set_pack_description(id, "longer").is_err());
        let mut edited = pack.cards[0].clone();
        edited.answer.pop();
        library.save_card(id, Some("q0"), edited).unwrap();
        assert!(
            library
                .save_card(id, Some("q0"), pack.cards[0].clone())
                .is_err()
        );
        library.set_pack_description(id, "").unwrap();
        library.packs.last().unwrap().check_export_size().unwrap();
    }

    #[test]
    fn near_limit_pack_exports_to_a_reimportable_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("large_export.json");
        let mut pack = Library::default().packs.remove(0);
        pack.cards = vec![
            crate::knowledge::Card {
                prompt_image: None,
                id: None,
                prompt: "q".repeat(1000),
                answer: "a".repeat(1000),
                aliases: vec![],
                prompt_latex: None,
                answer_latex: None,
                distractors: vec![],
                true_false: None,
            };
            1030
        ];
        let compact = serde_json::to_vec(&pack).unwrap();
        assert!(compact.len() as u64 <= MAX_PACK_BYTES);
        assert!(serde_json::to_vec_pretty(&pack).unwrap().len() as u64 > MAX_PACK_BYTES);
        let imported = KnowledgePack::from_json(&compact).unwrap();
        // Import into the local library adds a stable ID per card. Reject an
        // over-budget replacement before the original pack can be displaced.
        let mut library = Library::default();
        let before = library.clone();
        assert!(library.import(imported.clone(), true).is_err());
        assert_eq!(library, before);
        Store::export_pack(&path, &imported).unwrap();
        assert!(fs::metadata(&path).unwrap().len() <= MAX_PACK_BYTES);
        assert_eq!(Store::read_pack(&path).unwrap(), imported);
    }

    #[test]
    fn corrupt_existing_state_is_reported_and_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.json");
        fs::write(&path, "broken json").unwrap();
        let store = Store::open(directory.path().to_owned()).unwrap();
        assert!(store.load().is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "broken json");
    }

    #[test]
    fn a_second_writer_cannot_open_the_same_profile() {
        let directory = tempfile::tempdir().unwrap();
        let first = Store::open(directory.path().to_owned()).unwrap();
        assert!(Store::open(directory.path().to_owned()).is_err());
        drop(first);
        assert!(Store::open(directory.path().to_owned()).is_ok());
    }
}
