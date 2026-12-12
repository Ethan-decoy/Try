//! One-shot update helper, transactional replacement and startup acknowledgement.
//! The helper is a temporary copy of Try; no extra program ships with a release.
mod recovery;
pub use recovery::verify_startup;

use crate::knowledge::AppResult;
use crate::storage::{PROFILE_FILES, Store, read_bounded, write_atomic};
use crate::tr;
use crate::update_check::Release;
use crate::updater::{
    PackageKind, PreparedUpdate, digest_file, executable_permissions, payload_executable,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const PROFILE_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Job {
    schema: u32,
    tag: String,
    kind: PackageKind,
    target: PathBuf,
    launch_target: PathBuf,
    data: PathBuf,
    parent_pid: u32,
    nonce: String,
    payload_sha256: String,
    helper_sha256: String,
    old_sha256: String,
    saved_files: Vec<String>,
}

fn hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn read_job(path: &Path) -> AppResult<(Job, PathBuf)> {
    if path.file_name().and_then(|p| p.to_str()) != Some("job.json") {
        return Err("invalid_update_job".into());
    }
    let root =
        fs::canonicalize(path.parent().ok_or("invalid_update_job")?).map_err(|e| e.to_string())?;
    let name = root
        .file_name()
        .and_then(|p| p.to_str())
        .ok_or("invalid_update_stage")?;
    if !name.starts_with(".try_update_") || name.len() <= 12 {
        return Err("invalid_update_stage".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(32 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 32 * 1024 {
        return Err("invalid_update_job".into());
    }
    let mut job: Job = serde_json::from_slice(&bytes).map_err(|_| "invalid_update_job")?;
    job.target = fs::canonicalize(&job.target).map_err(|e| e.to_string())?;
    job.data = fs::canonicalize(&job.data).map_err(|e| e.to_string())?;
    if job.schema != 1
        || Release::from_tag(&job.tag).is_err()
        || job.parent_pid == 0
        || !hex(&job.nonce)
        || !hex(&job.payload_sha256)
        || !hex(&job.helper_sha256)
        || !hex(&job.old_sha256)
        || !job.target.is_absolute()
        || fs::canonicalize(&job.launch_target).map_err(|e| e.to_string())? != job.target
        || !job.data.is_absolute()
        || job
            .target
            .parent()
            .and_then(|p| fs::canonicalize(p).ok())
            .as_deref()
            != root.parent()
        || job.target == root
        || job.data.starts_with(&root)
        || (job.kind == PackageKind::Macos && job.data.starts_with(&job.target))
        || job.saved_files.len() > PROFILE_FILES.len()
        || job
            .saved_files
            .iter()
            .any(|p| !PROFILE_FILES.contains(&p.as_str()))
    {
        return Err("invalid_update_job".into());
    }
    Ok((job, root))
}

fn save_job(job: &Job, root: &Path) -> AppResult<()> {
    write_atomic(
        &root.join("job.json"),
        &serde_json::to_vec(job).map_err(|e| e.to_string())?,
    )
}

fn record_install_failure(data: &Path, tag: &str, stage: &str, error: &str) {
    if let Ok(store) = Store::open(data.to_owned()) {
        crate::diagnostics::record_update(
            &store,
            log::Level::Warn,
            format_args!("event=install_failed target={tag} stage={stage} reason={error}"),
        );
    }
}

pub fn record_handoff_failure(data: &Path, release: &Release, error: &str) {
    record_install_failure(data, release.tag(), "handoff", error);
}

fn clean_appimage_environment(command: &mut Command) {
    if std::env::var_os("APPIMAGE").is_some() {
        for key in ["APPIMAGE", "APPDIR", "OWD", "ARGV0", "LD_LIBRARY_PATH"] {
            command.env_remove(key);
        }
    }
}

fn hidden(command: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = command;
}

impl PreparedUpdate {
    /// Called only after the UI, data lock and log handle have been closed.
    pub fn launch(self, data: &Path) -> AppResult<()> {
        let data = fs::canonicalize(data).map_err(|e| e.to_string())?;
        if self.installation.kind == PackageKind::Macos
            && data.starts_with(&self.installation.target)
        {
            return Err(tr!("数据目录位于应用包内，请先移出再更新。").into());
        }
        let root = self.directory.path();
        let helper = root.join(self.installation.kind.helper());
        fs::copy(std::env::current_exe().map_err(|e| e.to_string())?, &helper)
            .map_err(|e| e.to_string())?;
        executable_permissions(&helper)?;
        let nonce: String = rand::random::<[u8; 32]>()
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect();
        let job = Job {
            schema: 1,
            tag: self.release.tag().to_owned(),
            kind: self.installation.kind,
            old_sha256: digest_file(&payload_executable(
                self.installation.kind,
                &self.installation.target,
            ))?,
            launch_target: if self.installation.kind == PackageKind::Windows {
                std::env::current_exe().map_err(|e| e.to_string())?
            } else {
                self.installation.target.clone()
            },
            target: self.installation.target,
            data,
            parent_pid: std::process::id(),
            nonce,
            payload_sha256: self.payload_sha256,
            helper_sha256: digest_file(&helper)?,
            saved_files: vec![],
        };
        save_job(&job, root)?;
        let mut command = Command::new(&helper);
        command
            .arg("--apply-update")
            .arg(root.join("job.json"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .current_dir(root);
        hidden(&mut command);
        // The copied Linux binary can still need the old bundle's already-known
        // libraries while its helper starts. Only the new AppImage clears them.
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let mut output = child.stdout.take().ok_or("update_helper_stdout")?;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = Vec::new();
            let result = output.by_ref().take(17).read_to_end(&mut line);
            let _ = sender.send(result.is_ok() && line == b"try-update-ready\n");
        });
        if receiver.recv_timeout(Duration::from_secs(10)) != Ok(true) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(tr!("无法启动更新，请重试。").into());
        }
        let result = child
            .stdin
            .take()
            .ok_or("update_helper_stdin")?
            .write_all(job.nonce.as_bytes())
            .map_err(|e| e.to_string());
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return result;
        }
        // The helper now owns cleanup. Keep staging through parent process exit.
        let _ = self.directory.keep();
        Ok(())
    }
}

/// Dispatch before data loading or GUI initialization; this copy never opens a tray.
pub fn helper_mode(arguments: &[OsString]) -> Option<AppResult<()>> {
    if arguments.first().is_none_or(|s| s != "--apply-update") {
        return None;
    }
    Some(if arguments.len() == 2 {
        run_helper(Path::new(&arguments[1]))
    } else {
        Err("invalid_update_arguments".into())
    })
}

fn run_helper(path: &Path) -> AppResult<()> {
    let (mut job, root) = read_job(path)?;
    if fs::canonicalize(std::env::current_exe().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?
        != fs::canonicalize(root.join(job.kind.helper())).map_err(|e| e.to_string())?
        || digest_file(&root.join(job.kind.helper()))? != job.helper_sha256
        || digest_file(&payload_executable(
            job.kind,
            &root.join(job.kind.payload()),
        ))? != job.payload_sha256
        || digest_file(&payload_executable(job.kind, &job.target))? != job.old_sha256
    {
        return Err("update_source_changed".into());
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("helper.lock"))
        .map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|e| e.to_string())?;
    write_atomic(
        &root.join("helper_pid"),
        std::process::id().to_string().as_bytes(),
    )?;
    let parent = Parent::open(job.parent_pid)?;
    std::io::stdout()
        .write_all(b"try-update-ready\n")
        .map_err(|e| e.to_string())?;
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut input = String::new();
    std::io::stdin()
        .take(65)
        .read_to_string(&mut input)
        .map_err(|e| e.to_string())?;
    if input != job.nonce {
        return Err("update_handoff_cancelled".into());
    }
    parent.wait()?;
    let mut failure = FailureAction::Report;
    let result = apply_and_start(&mut job, &root, &mut failure);
    if let Err(error) = &result {
        // Once acknowledged, this helper is responsible for a visible recovery.
        let _ = write_atomic(&root.join("failure.txt"), error.as_bytes());
        if failure == FailureAction::RestartUnchanged
            && recovery::require_idle(&job.data).is_ok()
            && digest_file(&payload_executable(job.kind, &job.target)).as_ref()
                == Ok(&job.old_sha256)
            && start_application(&job, &root, false).is_ok()
        {
            failure = FailureAction::Handled;
        }
        if failure != FailureAction::Handled {
            let description = if root.join("previous").exists() {
                tr!("旧程序和数据备份保留在：{path}", path = root.display())
            } else {
                format!("{error}\n{}", root.display())
            };
            rfd::MessageDialog::new()
                .set_title(tr!("Try · 更新未完成"))
                .set_description(description)
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
    }
    result
}

// Moving 'previous' back consumes it before *any* profile file is restored.
// Its absence must never be used as permission to launch a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FailureAction {
    Report,
    RestartUnchanged,
    Handled,
}

type FileHashes = BTreeMap<String, Option<String>>;

/// Kept beside job.json so the handoff remains readable by older releases.
#[derive(Deserialize, Serialize)]
struct Recovery {
    original: FileHashes,
    step: RestoreStep,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RestoreStep {
    Snapshot,
    Program,
    Profile { before: FileHashes, verified: usize },
    Complete,
}

impl Recovery {
    fn save(&self, root: &Path) -> AppResult<()> {
        write_atomic(
            &root.join("recovery.json"),
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        )
    }
}

fn profile_hash(path: &Path) -> AppResult<Option<String>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(info) if info.is_file() && info.len() <= PROFILE_LIMIT => digest_file(path).map(Some),
        Ok(_) => Err("invalid_update_profile".into()),
    }
}

fn snapshot(job: &mut Job, root: &Path) -> AppResult<()> {
    recovery::require_idle(&job.data)?;
    let directory = root.join("profile_backup");
    fs::create_dir(&directory).map_err(|e| e.to_string())?;
    let mut original = FileHashes::new();
    for name in PROFILE_FILES {
        let source = job.data.join(name);
        let hash = profile_hash(&source)?;
        if hash.is_some() {
            let backup = directory.join(name);
            fs::copy(source, &backup).map_err(|e| e.to_string())?;
            if profile_hash(&backup)? != hash {
                return Err(format!("update_backup_mismatch: {name}"));
            }
            job.saved_files.push(name.into());
        }
        original.insert(name.into(), hash);
    }
    save_job(job, root)?;
    Recovery {
        original,
        step: RestoreStep::Snapshot,
    }
    .save(root)
}

fn replace(job: &Job, root: &Path) -> AppResult<()> {
    let previous = root.join("previous");
    if previous.exists() {
        return Err("update_backup_already_exists".into());
    }
    fs::rename(&job.target, &previous).map_err(|e| e.to_string())?;
    if let Err(error) = fs::rename(root.join(job.kind.payload()), &job.target) {
        fs::rename(&previous, &job.target)
            .map_err(|restore| format!("{error}; restore={restore}"))?;
        return Err(error.to_string());
    }
    Ok(())
}

fn restore_program(job: &Job, root: &Path) -> AppResult<()> {
    let previous = root.join("previous");
    if previous.try_exists().map_err(|e| e.to_string())? {
        if digest_file(&payload_executable(job.kind, &previous))? != job.old_sha256 {
            return Err("update_previous_changed".into());
        }
        if job.target.try_exists().map_err(|e| e.to_string())? {
            let failed = root.join("failed");
            if failed.try_exists().map_err(|e| e.to_string())?
                || digest_file(&payload_executable(job.kind, &job.target))? != job.payload_sha256
            {
                return Err("update_target_changed".into());
            }
            fs::rename(&job.target, failed).map_err(|e| e.to_string())?;
        }
        fs::rename(previous, &job.target).map_err(|e| e.to_string())?;
    }
    if digest_file(&payload_executable(job.kind, &job.target))? != job.old_sha256 {
        return Err("update_previous_not_restored".into());
    }
    Ok(())
}

fn restore_files(job: &Job, root: &Path) -> AppResult<()> {
    if root
        .join("committed")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("update_already_committed".into());
    }
    let mut recovery: Recovery =
        serde_json::from_slice(&read_bounded(&root.join("recovery.json"), 4096)?)
            .map_err(|_| "invalid_recovery_manifest")?;
    if matches!(recovery.step, RestoreStep::Snapshot)
        && !root
            .join("previous")
            .try_exists()
            .map_err(|e| e.to_string())?
    {
        return Err("update_previous_missing".into());
    }
    let pending = recovery::Pending::protect(job, root, &recovery)?;
    if matches!(recovery.step, RestoreStep::Snapshot) {
        recovery.step = RestoreStep::Program;
        recovery.save(root)?;
    }
    restore_program(job, root)?;
    // Recheck the entire backup before the first profile mutation on every attempt.
    for name in PROFILE_FILES {
        let original = recovery
            .original
            .get(name)
            .ok_or("invalid_recovery_manifest")?;
        let backup = root.join("profile_backup").join(name);
        if original.is_some() != job.saved_files.iter().any(|s| s == name)
            || &profile_hash(&backup).map_err(|e| format!("{name}: {e}"))? != original
        {
            return Err(format!("update_backup_mismatch: {name}"));
        }
    }
    if matches!(recovery.step, RestoreStep::Program) {
        let mut before = FileHashes::new();
        for name in PROFILE_FILES {
            let hash = profile_hash(&job.data.join(name)).map_err(|e| format!("{name}: {e}"))?;
            before.insert(name.into(), hash);
        }
        recovery.step = RestoreStep::Profile {
            before,
            verified: 0,
        };
        recovery.save(root)?;
    }
    for (index, name) in PROFILE_FILES.into_iter().enumerate() {
        let original = &recovery.original[name];
        let destination = job.data.join(name);
        let current = profile_hash(&destination).map_err(|e| format!("{name}: {e}"))?;
        let RestoreStep::Profile { before, verified } = &mut recovery.step else {
            // Never replay a completed recovery over subsequent user edits.
            if &current != original {
                return Err(format!("update_profile_changed: {name}"));
            }
            continue;
        };
        if &current != original {
            // An interrupted step may be at its original or pre-restore value.
            // Anything else was written after recovery began.
            if index < *verified || before.get(name) != Some(&current) {
                return Err(format!("update_profile_changed: {name}"));
            }
            if let Some(expected) = original {
                let backup = root.join("profile_backup").join(name);
                let bytes = read_bounded(&backup, PROFILE_LIMIT)?;
                if format!("{:x}", Sha256::digest(&bytes)) != *expected {
                    return Err(format!("update_backup_mismatch: {name}"));
                }
                write_atomic(&destination, &bytes)?;
            } else {
                fs::remove_file(&destination).map_err(|e| format!("{name}: {e}"))?;
            }
            if &profile_hash(&destination)? != original {
                return Err(format!("update_restore_mismatch: {name}"));
            }
        }
        if index >= *verified {
            *verified = index + 1;
            recovery.save(root)?;
        }
    }
    recovery.step = RestoreStep::Complete;
    recovery.save(root)?;
    if let Some(pending) = pending {
        pending.clear_if_verified(&job.data)?;
    }
    Ok(())
}

fn restore_with_retry(
    job: &Job,
    root: &Path,
    mut retry: impl FnMut(&str) -> bool,
) -> AppResult<()> {
    // Retain the data lock across the recovery prompt and all retries.
    let profile = Store::open(job.data.clone())?;
    crate::diagnostics::record_update(
        &profile,
        log::Level::Info,
        format_args!("event=rollback_started target={}", job.tag),
    );
    while let Err(error) = restore_files(job, root) {
        crate::diagnostics::record_update(
            &profile,
            log::Level::Warn,
            format_args!("event=rollback_failed target={} reason={error}", job.tag),
        );
        if !retry(&error) {
            return Err(error);
        }
    }
    crate::diagnostics::record_update(
        &profile,
        log::Level::Info,
        format_args!("event=rollback_succeeded target={}", job.tag),
    );
    Ok(())
}

fn start_application(job: &Job, root: &Path, updated: bool) -> AppResult<Child> {
    // Preserve the original launch spelling (not Windows' canonical \\?\ path),
    // so existing shortcuts and login registration keep the same executable path.
    let executable = payload_executable(job.kind, &job.launch_target);
    let mut command = Command::new(executable);
    command
        .arg("--data-dir")
        .arg(&job.data)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir(job.target.parent().ok_or("invalid_update_target")?);
    if job.kind == PackageKind::Linux {
        clean_appimage_environment(&mut command);
    }
    if updated {
        command
            .arg("--complete-update")
            .arg(root.join("job.json"))
            .arg(&job.nonce);
    } else {
        command.arg("--update-failed");
    }
    hidden(&mut command);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    if let Err(error) = write_atomic(
        &root.join(if updated { "child_pid" } else { "rollback_pid" }),
        child.id().to_string().as_bytes(),
    ) {
        stop_application(&mut child);
        return Err(error);
    }
    Ok(child)
}

fn stop_application(child: &mut Child) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(child.id())
            && pid > 1
        {
            // SAFETY: start_application created a separate process group for
            // this owned child, including the AppImage's extracted process.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn finish_recovery(
    job: &Job,
    root: &Path,
    failure: &mut FailureAction,
    mut retry: impl FnMut(&str) -> bool,
    restart: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    *failure = FailureAction::Report;
    restore_with_retry(job, root, |error| {
        *failure = FailureAction::Handled;
        retry(error)
    })?;
    *failure = FailureAction::Report;
    write_atomic(&root.join("rolled_back"), job.nonce.as_bytes())?;
    restart()?;
    *failure = FailureAction::Handled;
    Ok(())
}

fn rollback(job: &Job, root: &Path, failure: &mut FailureAction) -> AppResult<()> {
    finish_recovery(
        job,
        root,
        failure,
        |error| {
            rfd::MessageDialog::new()
                .set_title(tr!("Try · 更新未完成"))
                .set_description(tr!(
                    "数据恢复尚未完成。请关闭占用文件的程序后重试。备份目录：{path}\n{error}\n是否重试？",
                    path = root.join("profile_backup").display(),
                    error = error
                ))
                .set_buttons(rfd::MessageButtons::YesNo)
                .set_level(rfd::MessageLevel::Error)
                .show()
                == rfd::MessageDialogResult::Yes
        },
        || start_application(job, root, false).map(|_| ()),
    )
}

fn apply_and_start(job: &mut Job, root: &Path, failure: &mut FailureAction) -> AppResult<()> {
    // Multiple data profiles can share one installation. Keep one stable lock
    // file across replacements so their helpers cannot overwrite each other.
    let installation_lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(
            job.target
                .parent()
                .ok_or("invalid_update_target")?
                .join(".try_update.lock"),
        )
        .map_err(|e| e.to_string())?;
    installation_lock
        .try_lock()
        .map_err(|_| "another_update_running")?;
    if digest_file(&payload_executable(job.kind, &job.target))? != job.old_sha256 {
        return Err("update_source_changed".into());
    }
    {
        let profile = Store::open(job.data.clone())?;
        *failure = FailureAction::RestartUnchanged;
        crate::diagnostics::record_update(
            &profile,
            log::Level::Info,
            format_args!(
                "event=install_started target={} helper_version={}",
                job.tag,
                env!("CARGO_PKG_VERSION")
            ),
        );
        snapshot(job, root).inspect_err(|error| {
            crate::diagnostics::record_update(
                &profile,
                log::Level::Warn,
                format_args!(
                    "event=install_failed target={} stage=backup reason={error}",
                    job.tag
                ),
            );
        })?;
        replace(job, root).inspect_err(|error| {
            crate::diagnostics::record_update(
                &profile,
                log::Level::Warn,
                format_args!(
                    "event=install_failed target={} stage=replace reason={error}",
                    job.tag
                ),
            );
        })?;
        *failure = FailureAction::Report;
    }
    let mut child = match start_application(job, root, true) {
        Ok(child) => child,
        Err(error) => {
            record_install_failure(&job.data, &job.tag, "startup", &error);
            rollback(job, root, failure)?;
            return Err(error);
        }
    };
    let attempt: AppResult<()> = (|| {
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("updated_application_exited".into());
            }
            if fs::read(root.join("ready")).is_ok_and(|v| v == job.nonce.as_bytes()) {
                write_atomic(&root.join("committed"), job.nonce.as_bytes())?;
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("updated_application_startup_timeout".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })();
    if let Err(error) = attempt {
        stop_application(&mut child);
        record_install_failure(&job.data, &job.tag, "startup_confirmation", &error);
        rollback(job, root, failure).map_err(|restore| format!("{error}; rollback={restore}"))?;
        return Err(error);
    }
    Ok(())
}

/// Acknowledge only after normal data loading, windows and tray initialization.
pub fn acknowledge(arguments: &[OsString], data: &Path) -> AppResult<()> {
    let Some(index) = arguments.iter().position(|s| s == "--complete-update") else {
        return Ok(());
    };
    let path = arguments.get(index + 1).ok_or("invalid_update_receipt")?;
    let token = arguments
        .get(index + 2)
        .and_then(|s| s.to_str())
        .ok_or("invalid_update_receipt")?;
    let (job, root) = read_job(Path::new(path))?;
    let current = crate::updater::Installation::current()?.canonical()?;
    if job.nonce != token
        || current.kind != job.kind
        || current.target != job.target
        || fs::canonicalize(data).map_err(|e| e.to_string())? != job.data
        || Release::from_tag(&job.tag)
            .map_err(|e| e.to_string())?
            .version
            != semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap()
        || digest_file(&payload_executable(job.kind, &job.target))? != job.payload_sha256
    {
        return Err("invalid_update_receipt".into());
    }
    write_atomic(&root.join("ready"), job.nonce.as_bytes())?;
    std::thread::Builder::new()
        .name("try_update_cleanup".into())
        .spawn(move || {
            // Remove only this validated sibling staging directory, after the helper
            // has committed and exited. Windows may retain its mapped helper briefly.
            let mut committed = false;
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(200));
                if fs::read(root.join("committed")).is_ok_and(|v| v == job.nonce.as_bytes())
                    && let Ok(lock) = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(root.join("helper.lock"))
                    && lock.try_lock().is_ok()
                {
                    drop(lock);
                    committed = true;
                    break;
                }
            }
            if committed {
                for _ in 0..50 {
                    if fs::remove_dir_all(&root).is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Suppress a blocking startup dialog so the helper can detect failure and recover.
pub fn completing(arguments: &[OsString]) -> bool {
    arguments.iter().any(|s| s == "--complete-update")
}

#[cfg(target_os = "windows")]
struct Parent(windows_sys::Win32::Foundation::HANDLE);
#[cfg(target_os = "windows")]
impl Parent {
    fn open(pid: u32) -> AppResult<Self> {
        // SAFETY: request only synchronization rights for the explicit parent PID.
        let handle = unsafe {
            windows_sys::Win32::System::Threading::OpenProcess(
                windows_sys::Win32::System::Threading::PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            Err("update_parent_missing".into())
        } else {
            Ok(Self(handle))
        }
    }
    fn wait(&self) -> AppResult<()> {
        // SAFETY: this guard owns a synchronization-capable process handle.
        if unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(self.0, 30_000) }
            != windows_sys::Win32::Foundation::WAIT_OBJECT_0
        {
            return Err("update_parent_timeout".into());
        }
        Ok(())
    }
}
#[cfg(target_os = "windows")]
impl Drop for Parent {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(not(target_os = "windows"))]
struct Parent;
#[cfg(not(target_os = "windows"))]
impl Parent {
    fn open(_: u32) -> AppResult<Self> {
        Ok(Self)
    }
    // stdin reaches EOF only after the old UI and data lock have been released.
    fn wait(&self) -> AppResult<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn restore(job: &Job, root: &Path) -> AppResult<()> {
        restore_with_retry(job, root, |_| false)
    }

    fn fixture(directory: &Path) -> (Job, tempfile::TempDir) {
        let root = tempfile::Builder::new()
            .prefix(".try_update_")
            .tempdir_in(directory)
            .unwrap();
        let target = directory.join("try.exe");
        let data = directory.join("data");
        fs::create_dir(&data).unwrap();
        fs::write(&target, b"old program").unwrap();
        fs::write(root.path().join("payload.exe"), b"new program").unwrap();
        let job = Job {
            schema: 1,
            tag: "v1.2.3".into(),
            kind: PackageKind::Windows,
            target: fs::canonicalize(target).unwrap(),
            launch_target: directory.join("try.exe"),
            data: fs::canonicalize(data).unwrap(),
            parent_pid: 1,
            nonce: "a".repeat(64),
            payload_sha256: digest_file(&root.path().join("payload.exe")).unwrap(),
            helper_sha256: "c".repeat(64),
            old_sha256: digest_file(&directory.join("try.exe")).unwrap(),
            saved_files: vec![],
        };
        (job, root)
    }
    #[test]
    fn failed_replacement_restores_the_original_program() {
        let directory = tempfile::tempdir().unwrap();
        let (job, root) = fixture(directory.path());
        fs::remove_file(root.path().join("payload.exe")).unwrap();
        assert!(replace(&job, root.path()).is_err());
        assert_eq!(fs::read(&job.target).unwrap(), b"old program");
    }
    #[test]
    fn interrupted_restore_leaves_a_startup_guard_after_the_helper_exits() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        let state = job.data.join("state.json");
        fs::write(&state, b"original").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        fs::write(&state, b"pending").unwrap();
        let cache = job.data.join("update_check_state.json");
        fs::write(&cache, b"new cache").unwrap();
        fs::write(root.path().join("profile_backup/state.json"), b"damaged").unwrap();
        assert!(restore(&job, root.path()).is_err());
        assert_eq!(fs::read(&job.target).unwrap(), b"old program");
        let marker = job.data.join(".try_recovery_pending.json");
        assert!(marker.is_file());
        let guard = fs::read(&marker).unwrap();
        let store = Store::open(job.data.clone()).unwrap();
        let error = verify_startup(&store).unwrap_err();
        assert!(error.contains("state.json"));
        assert!(error.contains("update_check_state.json"));
        assert!(error.contains(root.path().join("profile_backup").to_str().unwrap()));
        assert_eq!(fs::read(&state).unwrap(), b"pending");
        assert_eq!(fs::read(&cache).unwrap(), b"new cache");
        assert_eq!(fs::read(&marker).unwrap(), guard);
        // A missing state file must not trigger creation of a fresh library.
        fs::remove_file(&state).unwrap();
        assert!(verify_startup(&store).and_then(|()| store.load()).is_err());
        assert!(!state.exists());
        fs::write(&state, b"original").unwrap();
        assert!(verify_startup(&store).is_err());
        fs::remove_file(&cache).unwrap();
        verify_startup(&store).unwrap();
        assert!(!marker.exists());
        fs::write(&state, b"subsequent edits").unwrap();
        verify_startup(&store).unwrap();
        assert_eq!(fs::read(&state).unwrap(), b"subsequent edits");
    }

    #[test]
    fn snapshot_and_restore_never_overwrite_an_existing_recovery() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        let marker = job.data.join(".try_recovery_pending.json");
        fs::write(&marker, b"unknown recovery").unwrap();
        assert!(snapshot(&mut job, root.path()).is_err());
        assert!(!root.path().join("profile_backup").exists());
        fs::remove_file(&marker).unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        fs::write(&marker, b"unknown recovery").unwrap();
        assert!(restore(&job, root.path()).is_err());
        assert_eq!(fs::read(&marker).unwrap(), b"unknown recovery");
        assert_eq!(fs::read(&job.target).unwrap(), b"new program");
    }

    #[test]
    fn a_pending_profile_belongs_to_exactly_one_recovery() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        let state = job.data.join("state.json");
        fs::write(&state, b"original").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        fs::write(&state, b"temporary data").unwrap();
        let mut recovery: Recovery =
            serde_json::from_slice(&fs::read(root.path().join("recovery.json")).unwrap()).unwrap();
        let other = tempfile::tempdir().unwrap();
        recovery::Pending::protect(&job, other.path(), &recovery).unwrap();
        let guard = job.data.join(".try_recovery_pending.json");
        let original = fs::read(&guard).unwrap();
        let independent = Store::open(directory.path().join("independent")).unwrap();
        verify_startup(&independent).unwrap();
        assert!(snapshot(&mut job, other.path()).is_err());
        assert!(!other.path().join("profile_backup").exists());
        assert!(restore(&job, root.path()).is_err());
        assert_eq!(fs::read(&job.target).unwrap(), b"new program");
        assert_eq!(fs::read(&state).unwrap(), b"temporary data");
        recovery
            .original
            .insert("state.json".into(), Some("b".repeat(64)));
        assert!(recovery::Pending::protect(&job, other.path(), &recovery).is_err());
        assert_eq!(fs::read(guard).unwrap(), original);
    }

    #[test]
    fn an_uninstalled_or_committed_snapshot_cannot_place_a_profile_on_hold() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        let marker = job.data.join(".try_recovery_pending.json");
        snapshot(&mut job, root.path()).unwrap();
        assert!(restore(&job, root.path()).is_err());
        assert!(!marker.exists());
        replace(&job, root.path()).unwrap();
        fs::write(root.path().join("committed"), &job.nonce).unwrap();
        assert!(restore(&job, root.path()).is_err());
        assert!(!marker.exists());
        assert_eq!(fs::read(job.target).unwrap(), b"new program");
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn startup_rejects_a_mixed_profile_until_manual_repair_is_complete() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let folder = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(folder.path());
        let original = crate::knowledge::Library::default();
        let state = job.data.join("state.json");
        let memory = job.data.join("learning_state.json");
        let cache = job.data.join("update_check_state.json");
        Store::open(job.data.clone())
            .unwrap()
            .save(&original)
            .unwrap();
        let state_bytes = fs::read(&state).unwrap();
        fs::write(&memory, b"learning before update").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        fs::write(&state, b"changed").unwrap();
        fs::write(&memory, b"new learning").unwrap();
        fs::write(&cache, b"cache from the attempted update").unwrap();

        // Stop after restoring the first file, then leave the helper entirely.
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&memory)
            .unwrap();
        assert!(restore(&job, root.path()).is_err());
        drop(lock);
        let store = Store::open(job.data.clone()).unwrap();
        assert_eq!(fs::read(&state).unwrap(), state_bytes);
        let error = verify_startup(&store).unwrap_err();
        assert!(error.contains("learning_state.json"));
        assert!(error.contains("update_check_state.json"));
        assert_eq!(fs::read(&memory).unwrap(), b"new learning");

        // Simulate the manual steps shown in the startup message.
        fs::rename(&memory, folder.path().join("preserved_memory")).unwrap();
        let backup = root.path().join("profile_backup/learning_state.json");
        fs::copy(&backup, &memory).unwrap();
        assert!(verify_startup(&store).is_err());
        fs::rename(&cache, folder.path().join("preserved_cache")).unwrap();
        verify_startup(&store).unwrap();
        assert_eq!(store.load().unwrap(), original);
        assert!(!job.data.join(".try_recovery_pending.json").exists());
        assert!(backup.is_file());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn startup_can_recheck_a_temporarily_locked_file_without_replaying_the_update() {
        use std::os::windows::fs::OpenOptionsExt;
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        let state = job.data.join("state.json");
        let marker = job.data.join(".try_recovery_pending.json");
        fs::write(&state, b"original").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&state)
            .unwrap();
        assert!(restore(&job, root.path()).is_err());
        let store = Store::open(job.data.clone()).unwrap();
        assert!(verify_startup(&store).unwrap_err().contains("state.json"));
        assert!(marker.exists());
        drop(lock);
        // The file was already correct. Startup needs no access to the helper
        // or its snapshot, even if the update directory has since been moved.
        drop(root);
        verify_startup(&store).unwrap();
        assert!(!marker.exists());
        assert_eq!(fs::read(state).unwrap(), b"original");
    }

    #[test]
    fn rollback_restores_profile_bytes_and_preserves_images() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        fs::write(job.data.join("state.json"), b"original settings and packs").unwrap();
        fs::write(job.data.join("learning_state.json"), b"original memory").unwrap();
        fs::create_dir(job.data.join("media")).unwrap();
        fs::write(job.data.join("media/fixture.png"), b"picture").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        fs::write(job.data.join("state.json"), b"changed by failed startup").unwrap();
        fs::write(job.data.join("update_check_state.json"), b"new cache").unwrap();
        restore(&job, root.path()).unwrap();
        assert_eq!(fs::read(&job.target).unwrap(), b"old program");
        assert_eq!(
            fs::read(job.data.join("state.json")).unwrap(),
            b"original settings and packs"
        );
        assert_eq!(
            fs::read(job.data.join("learning_state.json")).unwrap(),
            b"original memory"
        );
        assert!(!job.data.join("update_check_state.json").exists());
        assert_eq!(
            fs::read(job.data.join("media/fixture.png")).unwrap(),
            b"picture"
        );
    }
    #[test]
    fn handoff_rejects_paths_outside_its_installation() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        save_job(&job, root.path()).unwrap();
        assert!(read_job(&root.path().join("job.json")).is_ok());
        job.target = directory.path().join("another/try.exe");
        save_job(&job, root.path()).unwrap();
        assert!(read_job(&root.path().join("job.json")).is_err());
    }
    #[test]
    fn rollback_does_not_overwrite_a_profile_open_in_another_process() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        fs::write(job.data.join("state.json"), b"saved settings").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        let _other = Store::open(job.data.clone()).unwrap();
        assert!(restore(&job, root.path()).is_err());
        assert_eq!(fs::read(job.target).unwrap(), b"new program");
        assert!(root.path().join("previous").exists());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn interrupted_profile_writes_retry_under_the_same_lock() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        for (index, blocked) in PROFILE_FILES.iter().enumerate() {
            let directory = tempfile::tempdir().unwrap();
            let (mut job, root) = fixture(directory.path());
            for name in PROFILE_FILES {
                fs::write(job.data.join(name), b"before").unwrap();
            }
            snapshot(&mut job, root.path()).unwrap();
            replace(&job, root.path()).unwrap();
            for name in PROFILE_FILES {
                fs::write(job.data.join(name), b"after").unwrap();
            }
            // Permit the preflight reads but deny atomic replacement.
            let mut guard = Some(
                OpenOptions::new()
                    .read(true)
                    .share_mode(FILE_SHARE_READ)
                    .open(job.data.join(blocked))
                    .unwrap(),
            );
            restore_with_retry(&job, root.path(), |error| {
                assert!(guard.is_some(), "second failure: {error}");
                assert_eq!(fs::read(&job.target).unwrap(), b"old program");
                assert!(!root.path().join("rolled_back").exists());
                assert!(job.data.join(".try_recovery_pending.json").exists());
                assert!(Store::open(job.data.clone()).is_err());
                let pending: Recovery = serde_json::from_slice(
                    &fs::read(root.path().join("recovery.json")).unwrap(),
                )
                .unwrap();
                assert!(matches!(pending.step, RestoreStep::Profile { verified, .. } if verified == index));
                drop(guard.take());
                true
            })
            .unwrap();
            assert!(guard.is_none());
            assert!(!job.data.join(".try_recovery_pending.json").exists());
            for name in PROFILE_FILES {
                assert_eq!(fs::read(job.data.join(name)).unwrap(), b"before");
                assert_eq!(
                    fs::read(root.path().join("profile_backup").join(name)).unwrap(),
                    b"before"
                );
            }
        }
    }

    #[test]
    fn declining_recovery_never_restarts_a_partially_restored_profile() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        let state = job.data.join("state.json");
        let memory = job.data.join("learning_state.json");
        fs::write(&state, b"original").unwrap();
        fs::write(&memory, b"original memory").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        fs::write(&state, b"from new version").unwrap();
        fs::write(&memory, b"new memory").unwrap();
        // Simulate an interruption with the program and first file restored,
        // then an intervening write to the next pending file.
        let mut pending: Recovery =
            serde_json::from_slice(&fs::read(root.path().join("recovery.json")).unwrap()).unwrap();
        let before = PROFILE_FILES
            .map(|name| (name.into(), profile_hash(&job.data.join(name)).unwrap()))
            .into();
        pending.step = RestoreStep::Profile {
            before,
            verified: 1,
        };
        pending.save(root.path()).unwrap();
        restore_program(&job, root.path()).unwrap();
        fs::write(&state, b"original").unwrap();
        fs::write(&memory, b"later study").unwrap();
        let mut failure = FailureAction::RestartUnchanged;
        let result = finish_recovery(
            &job,
            root.path(),
            &mut failure,
            |error| {
                assert!(error.contains("learning_state.json"));
                assert!(Store::open(job.data.clone()).is_err());
                false
            },
            || panic!("restarted before completing recovery"),
        );
        assert!(result.is_err());
        assert_eq!(failure, FailureAction::Handled);
        assert!(!root.path().join("rolled_back").exists());
        assert!(!root.path().join("previous").exists());
        assert_eq!(fs::read(memory).unwrap(), b"later study");
        assert_eq!(
            fs::read(root.path().join("profile_backup/learning_state.json")).unwrap(),
            b"original memory"
        );
    }

    #[test]
    fn recovery_checks_the_complete_backup_and_does_not_replay_over_new_data() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        for name in PROFILE_FILES {
            fs::write(job.data.join(name), name).unwrap();
        }
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        let state = job.data.join("state.json");
        fs::write(&state, b"changed by startup").unwrap();
        let backup = root.path().join("profile_backup/update_check_state.json");
        fs::write(&backup, b"damaged").unwrap();
        assert!(
            restore(&job, root.path())
                .unwrap_err()
                .contains("update_check_state.json")
        );
        assert_eq!(fs::read(&state).unwrap(), b"changed by startup");
        fs::write(&backup, b"update_check_state.json").unwrap();
        restore(&job, root.path()).unwrap();
        assert_eq!(fs::read(&state).unwrap(), b"state.json");
        fs::write(&state, b"new user edits").unwrap();
        assert!(restore(&job, root.path()).is_err());
        assert_eq!(fs::read(&state).unwrap(), b"new user edits");
        assert!(!job.data.join(".try_recovery_pending.json").exists());
    }

    #[test]
    fn recovery_resumes_after_a_write_before_the_progress_checkpoint() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        let state = job.data.join("state.json");
        let cache = job.data.join("update_check_state.json");
        fs::write(&state, b"original").unwrap();
        snapshot(&mut job, root.path()).unwrap();
        replace(&job, root.path()).unwrap();
        fs::write(&state, b"temporary").unwrap();
        fs::write(&cache, b"new").unwrap();
        let mut pending: Recovery =
            serde_json::from_slice(&fs::read(root.path().join("recovery.json")).unwrap()).unwrap();
        let before = PROFILE_FILES
            .map(|name| (name.into(), profile_hash(&job.data.join(name)).unwrap()))
            .into();
        pending.step = RestoreStep::Profile {
            before,
            verified: 0,
        };
        pending.save(root.path()).unwrap();
        restore_program(&job, root.path()).unwrap();
        fs::write(&state, b"original").unwrap();
        fs::write(&cache, b"written after checkpoint").unwrap();
        assert!(restore(&job, root.path()).is_err());
        assert_eq!(fs::read(&cache).unwrap(), b"written after checkpoint");
        fs::write(&cache, b"new").unwrap();
        restore(&job, root.path()).unwrap();
        assert_eq!(fs::read(state).unwrap(), b"original");
        assert!(!cache.exists());
    }

    #[test]
    fn concurrent_or_stale_installations_never_replace_a_program() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        job.old_sha256 = digest_file(&job.target).unwrap();
        let other = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.path().join(".try_update.lock"))
            .unwrap();
        other.try_lock().unwrap();
        assert!(apply_and_start(&mut job, root.path(), &mut FailureAction::Report).is_err());
        assert_eq!(fs::read(&job.target).unwrap(), b"old program");
        assert!(!root.path().join("profile_backup").exists());
        drop(other);
        fs::write(&job.target, b"changed by another update").unwrap();
        assert!(apply_and_start(&mut job, root.path(), &mut FailureAction::Report).is_err());
        assert_eq!(fs::read(&job.target).unwrap(), b"changed by another update");
        assert!(!root.path().join("previous").exists());
    }

    #[test]
    fn failed_installation_logs_its_target_and_step_without_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let (mut job, root) = fixture(directory.path());
        job.old_sha256 = digest_file(&job.target).unwrap();
        fs::remove_file(root.path().join("payload.exe")).unwrap();
        assert!(apply_and_start(&mut job, root.path(), &mut FailureAction::Report).is_err());
        assert_eq!(fs::read(&job.target).unwrap(), b"old program");
        let text = fs::read_to_string(job.data.join("logs/try_rCURRENT.log")).unwrap();
        assert!(text.contains("event=install_started target=v1.2.3"));
        assert!(text.contains("event=install_failed target=v1.2.3 stage=replace"));
        assert!(!text.contains(&job.nonce));
        assert!(!text.contains(&job.helper_sha256));
    }

    #[test]
    fn rollback_logs_its_result_without_making_logging_required() {
        for mode in ["success", "restore_error", "unwritable_log"] {
            let directory = tempfile::tempdir().unwrap();
            let (mut job, root) = fixture(directory.path());
            fs::write(job.data.join("state.json"), b"saved settings").unwrap();
            snapshot(&mut job, root.path()).unwrap();
            replace(&job, root.path()).unwrap();
            if mode == "restore_error" {
                fs::remove_file(root.path().join("profile_backup/state.json")).unwrap();
            } else if mode == "unwritable_log" {
                fs::write(job.data.join("logs"), b"preserve this unrelated file").unwrap();
            }
            assert_eq!(restore(&job, root.path()).is_err(), mode == "restore_error");
            assert_eq!(fs::read(&job.target).unwrap(), b"old program");
            if mode == "unwritable_log" {
                assert_eq!(
                    fs::read(job.data.join("logs")).unwrap(),
                    b"preserve this unrelated file"
                );
                assert_eq!(
                    fs::read(job.data.join("state.json")).unwrap(),
                    b"saved settings"
                );
                continue;
            }
            let text = fs::read_to_string(job.data.join("logs/try_rCURRENT.log")).unwrap();
            assert!(text.contains("event=rollback_started target=v1.2.3"));
            assert_eq!(
                text.contains("event=rollback_failed"),
                mode == "restore_error"
            );
            assert_eq!(text.contains("event=rollback_succeeded"), mode == "success");
            assert!(!text.contains(&job.nonce));
        }
    }
}
