//! Run portable pack I/O off the event loop. Only the App publishes library changes.
use super::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

#[derive(Clone)]
pub(super) enum TransferRequest {
    Import {
        path: PathBuf,
        animated: bool,
    },
    Export {
        path: PathBuf,
        pack: Arc<KnowledgePack>,
    },
}

// Overwrite consent belongs to one native Save dialog, never to the stored
// request. A retry still owns the original snapshot but cannot replace a file.
#[derive(Clone, Copy)]
enum ExportMode {
    CreateNew,
    ReplaceConfirmed,
}

impl TransferRequest {
    fn run(&self, store: &Store, export: ExportMode) -> AppResult<Option<KnowledgePack>> {
        match self {
            Self::Import { path, .. } => store.import_pack(path).map(Some),
            Self::Export { path, pack } => {
                match export {
                    ExportMode::CreateNew => store.export_new_pack(path, pack)?,
                    ExportMode::ReplaceConfirmed => store.export_portable_pack(path, pack)?,
                }
                Ok(None)
            }
        }
    }

    fn progress(&self) -> &'static str {
        match self {
            Self::Import { .. } => tr!("正在导入知识包…"),
            Self::Export { .. } => tr!("正在导出知识包…"),
        }
    }

    fn failure(&self, error: &str) -> String {
        match self {
            Self::Import { path, .. } => tr!(
                "未能导入「{file}」。{error}",
                file = file_label(path),
                error = error
            ),
            Self::Export { pack, .. } => tr!(
                "未能导出「{pack}」。{error}",
                pack = packs::single_line_label(&pack.name),
                error = error
            ),
        }
    }
}

fn file_label(path: &Path) -> String {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    packs::single_line_label(&name)
}

#[test]
fn file_notices_occupy_one_line_without_losing_spaces_or_showing_the_directory() {
    let path = Path::new("folder/part  1\r\n\nnotes.json");
    assert_eq!(file_label(path), "part  1 notes.json");
}

#[derive(Default)]
pub(super) enum TransferState {
    #[default]
    Idle,
    Running {
        request: TransferRequest,
        receiver: Receiver<AppResult<Option<KnowledgePack>>>,
    },
    Failed {
        request: TransferRequest,
        error: String,
        language: i18n::Language,
    },
}

impl TransferState {
    pub(super) fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub(super) fn retry_pack(&self) -> Option<&KnowledgePack> {
        match self {
            Self::Failed {
                request: TransferRequest::Export { pack, .. },
                ..
            } => Some(pack),
            _ => None,
        }
    }
}

impl App {
    pub(super) fn import_pack(self: &Rc<Self>) {
        let Some(dialog) = self.pack_file_dialog(tr!("导入 Try 知识包")) else {
            return;
        };
        let animated = self
            .main_window
            .borrow()
            .as_ref()
            .is_some_and(MainWindow::get_import_from_pointer);
        if let Some(path) = dialog.pick_file() {
            self.start_pack_transfer(TransferRequest::Import { path, animated });
        }
    }

    pub(super) fn export_pack(self: &Rc<Self>) {
        let Some(dialog) = self.pack_file_dialog(tr!("导出 Try 知识包")) else {
            return;
        };
        let pack = self
            .library
            .borrow()
            .packs
            .get(self.selected_pack.get())
            .cloned();
        let Some(pack) = pack else {
            return;
        };
        let Some(path) = dialog
            .set_file_name(format!("{}.json", pack.id))
            .save_file()
        else {
            return;
        };
        self.export_dialog_selection(path, pack);
    }

    pub(super) fn export_dialog_selection(self: &Rc<Self>, mut path: PathBuf, pack: KnowledgePack) {
        let mode = if path.extension().is_none() {
            // Appending an extension changes the destination the user saw.
            path.set_extension("json");
            ExportMode::CreateNew
        } else if path.is_file() {
            ExportMode::ReplaceConfirmed
        } else {
            ExportMode::CreateNew
        };
        self.dispatch_pack_transfer(
            TransferRequest::Export {
                path,
                pack: Arc::new(pack),
            },
            mode,
        );
    }

    fn pack_file_dialog(&self, title: &str) -> Option<rfd::FileDialog> {
        let main = self.main_window.borrow();
        let window = main
            .as_ref()
            .filter(|window| window.get_tray_settings_available())?;
        let dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(tr!("Try 知识包"), &["json"]);
        Some(
            window
                .window()
                .with_winit_window(|native| dialog.clone().set_parent(native))
                .unwrap_or(dialog),
        )
    }

    pub(super) fn start_pack_transfer(self: &Rc<Self>, request: TransferRequest) {
        self.dispatch_pack_transfer(request, ExportMode::CreateNew);
    }

    fn dispatch_pack_transfer(self: &Rc<Self>, request: TransferRequest, export: ExportMode) {
        if self.pack_transfer.borrow().is_running()
            || !self
                .main_window
                .borrow()
                .as_ref()
                .is_some_and(MainWindow::get_tray_settings_available)
        {
            return;
        }
        let language = self.library.borrow().settings.interface_language;
        let store = self.store.clone();
        let job = request.clone();
        let (sender, receiver) = sync_channel(1);
        self.pack_transfer
            .replace(TransferState::Running { request, receiver });
        self.notify("", false);
        self.refresh_pack_transfer();
        if let Err(error) = std::thread::Builder::new()
            .name("try-pack-transfer".into())
            .spawn(move || {
                i18n::activate(language);
                let _ = sender.send(job.run(&store, export));
            })
        {
            self.finish_pack_transfer(Err(error.to_string()));
            return;
        }
        let weak = Rc::downgrade(self);
        self.pack_transfer_timer
            .start(TimerMode::Repeated, Duration::from_millis(40), move || {
                if let Some(app) = weak.upgrade() {
                    app.poll_pack_transfer();
                }
            });
    }

    pub(super) fn poll_pack_transfer(self: &Rc<Self>) {
        let result = match &*self.pack_transfer.borrow() {
            TransferState::Running { receiver, .. } => receiver.try_recv(),
            _ => return,
        };
        match result {
            Ok(result) => self.finish_pack_transfer(result),
            Err(TryRecvError::Disconnected) => {
                self.finish_pack_transfer(Err(tr!("文件处理未完成，请重试。").into()));
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn finish_pack_transfer(self: &Rc<Self>, result: AppResult<Option<KnowledgePack>>) {
        let TransferState::Running { request, .. } = self.pack_transfer.take() else {
            return;
        };
        self.pack_transfer_timer.stop();
        let result = match (&request, result) {
            (TransferRequest::Import { animated, .. }, Ok(Some(pack))) => {
                self.finish_import(pack, *animated)
            }
            (TransferRequest::Export { path, pack }, Ok(None)) => {
                // A retry can finish while the user is viewing another pack.
                self.notify(
                    &tr!(
                        "已将「{pack}」导出到 {file}",
                        pack = packs::single_line_label(&pack.name),
                        file = file_label(path)
                    ),
                    false,
                );
                Ok(())
            }
            (_, Err(error)) => Err(error),
            _ => Err(tr!("文件处理未完成，请重试。").into()),
        };
        if let Err(error) = result {
            log::warn!(target: "try::app", "event=pack_transfer_failed reason={error}");
            self.pack_transfer.replace(TransferState::Failed {
                request,
                error,
                language: i18n::current_language(),
            });
        }
        self.collect_media();
        self.refresh_pack_transfer();
        self.resume_ready_update();
    }

    fn finish_import(self: &Rc<Self>, pack: KnowledgePack, animated: bool) -> AppResult<()> {
        let duplicate = self
            .library
            .borrow()
            .packs
            .iter()
            .any(|item| item.id == pack.id);
        if duplicate {
            self.pending_import.replace(Some(pack));
            if let Some(window) = self.main_window.borrow().as_ref() {
                window.set_animate_import_confirmation(animated);
            }
            self.refresh();
        } else {
            let id = pack.id.clone();
            let message = tr!(
                "已导入「{pack}」",
                pack = packs::single_line_label(&pack.name)
            );
            self.commit_announced(|library| library.import(pack, false), &message)?;
            self.select_imported_pack(&id);
        }
        Ok(())
    }

    pub(super) fn confirm_import(self: &Rc<Self>) {
        let Some(pack) = self.pending_import.take() else {
            return;
        };
        let replacement = pack.clone();
        let message = tr!(
            "已替换「{pack}」",
            pack = packs::single_line_label(&pack.name)
        );
        let result = self.commit_announced(|library| library.import(pack, true), &message);
        if result.is_ok() {
            self.select_imported_pack(&replacement.id);
        } else {
            self.pending_import.replace(Some(replacement));
            self.refresh();
        }
        self.report_error(result);
    }

    fn select_imported_pack(&self, id: &str) {
        let index = self
            .library
            .borrow()
            .packs
            .iter()
            .position(|pack| pack.id == id);
        if let Some(index) = index {
            self.selected_pack.set(index);
            if let Some(window) = self.main_window.borrow().as_ref() {
                window.set_current_tab(0);
                window.invoke_reset_overview();
            }
        }
        self.refresh();
    }

    pub(super) fn retry_pack_transfer(self: &Rc<Self>) {
        let request = match &*self.pack_transfer.borrow() {
            TransferState::Failed { request, .. } => request.clone(),
            _ => return,
        };
        self.start_pack_transfer(request);
    }

    pub(super) fn dismiss_pack_transfer_error(&self) {
        if matches!(&*self.pack_transfer.borrow(), TransferState::Failed { .. }) {
            self.pack_transfer.take();
            self.collect_media();
            self.refresh_pack_transfer();
        }
    }

    pub(super) fn refresh_pack_transfer(&self) {
        let main = self.main_window.borrow();
        let Some(window) = main.as_ref() else {
            return;
        };
        let state = self.pack_transfer.borrow();
        let message = match &*state {
            TransferState::Idle => slint::SharedString::default(),
            TransferState::Running { request, .. } => request.progress().into(),
            TransferState::Failed {
                request,
                language,
                error,
            } => {
                // The worker's diagnostic is already localized. Keep it for
                // switching back, and never rerun a file operation on a locale change.
                let detail = if *language == i18n::current_language() {
                    error.as_str()
                } else {
                    tr!("请检查文件后重试。")
                };
                request.failure(detail).into()
            }
        };
        window.set_pack_transfer_busy(state.is_running());
        window.set_pack_transfer_failed(matches!(*state, TransferState::Failed { .. }));
        window.set_pack_transfer_message(message);
    }
}
