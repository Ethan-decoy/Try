//! Question image import, owned-media collection and image preview lifecycle.
use super::*;

impl App {
    pub(super) fn collect_media(&self) {
        let transfer = self.pack_transfer.borrow();
        // Import may be publishing media and export may be reading a previous pack snapshot.
        if transfer.is_running() {
            return;
        }
        let mut keep: std::collections::BTreeSet<String> = self
            .library
            .borrow()
            .packs
            .iter()
            .flat_map(|pack| {
                pack.cards
                    .iter()
                    .filter_map(|card| card.prompt_image.clone())
            })
            .collect();
        keep.extend(self.editor_image());
        if let Some(pack) = self.pending_import.borrow().as_ref() {
            keep.extend(
                pack.cards
                    .iter()
                    .filter_map(|card| card.prompt_image.clone()),
            );
        }
        if let Some(pack) = transfer.retry_pack() {
            keep.extend(
                pack.cards
                    .iter()
                    .filter_map(|card| card.prompt_image.clone()),
            );
        }
        self.store.media().collect(&keep);
    }

    // A missing file can still have a stored reference. Keep the bitmap and
    // its dimensions together, independent of the Remove action.
    pub(super) fn show_editor_picture(
        window: &MainWindow,
        picture: Option<r#try::media::LoadedImage>,
    ) {
        let (image, width, height) = picture
            .map(|loaded| (loaded.image, loaded.width as f32, loaded.height as f32))
            .unwrap_or_default();
        window.set_editor_picture(image);
        window.set_editor_picture_width(width);
        window.set_editor_picture_height(height);
    }

    pub(super) fn set_editor_image(&self, id: Option<String>) -> AppResult<()> {
        let main = self.main_window.borrow();
        let window = main.as_ref().ok_or(tr!("窗口已关闭。"))?;
        let picture = id
            .as_deref()
            .map(|id| self.store.media().load(id))
            .transpose()?;
        // Update the draft and the visible image only after decoding succeeded.
        self.change_editor_image(id)?;
        window.set_editor_has_image(picture.is_some());
        Self::show_editor_picture(window, picture);
        window.set_editor_image_error("".into());
        Ok(())
    }

    pub(super) fn choose_question_image(self: &Rc<Self>) {
        if self.editor.borrow().is_none() || self.image_task.borrow().is_some() {
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("选择题面图片"))
            .add_filter(tr!("图片"), &["png", "jpg", "jpeg"])
            .pick_file()
        else {
            return;
        };
        self.import_question_image(path);
    }

    pub(super) fn import_question_image(self: &Rc<Self>, path: std::path::PathBuf) {
        if self.editor.borrow().is_none()
            || self.image_task.borrow().is_some()
            || self.pending_leave.get().is_some()
            || self.pending_card_delete.borrow().is_some()
            || self.pending_judgment.borrow().is_some()
        {
            return;
        }
        let revision = self.image_revision.get();
        let language = self.library.borrow().settings.interface_language;
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        self.image_task.replace(Some((revision, receiver)));
        if let Some(window) = self.main_window.borrow().as_ref() {
            window.set_editor_image_loading(true);
            window.set_editor_image_error("".into());
        }
        std::thread::spawn(move || {
            i18n::activate(language);
            let _ = sender.send(r#try::media::normalize_file(&path));
        });
        let weak = Rc::downgrade(self);
        self.image_task_timer
            .start(TimerMode::Repeated, Duration::from_millis(40), move || {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let received = {
                    let task = app.image_task.borrow();
                    task.as_ref()
                        .and_then(|(revision, receiver)| match receiver.try_recv() {
                            Ok(result) => Some((*revision, result)),
                            Err(std::sync::mpsc::TryRecvError::Empty) => None,
                            Err(_) => {
                                Some((*revision, Err(tr!("图片处理未完成，请重新选择。").into())))
                            }
                        })
                };
                let Some((revision, result)) = received else {
                    return;
                };
                app.image_task_timer.stop();
                app.image_task.borrow_mut().take();
                if let Some(window) = app.main_window.borrow().as_ref() {
                    window.set_editor_image_loading(false);
                }
                if app.image_revision.get() != revision || app.editor.borrow().is_none() {
                    return;
                }
                let result = result.and_then(|image| {
                    app.store.media().install(&image.id, &image.png)?;
                    app.set_editor_image(Some(image.id))
                });
                if let Err(error) = result
                    && let Some(window) = app.main_window.borrow().as_ref()
                {
                    window.set_editor_image_error(error.into());
                }
                app.collect_media();
            });
    }

    pub(super) fn close_image_preview(&self) {
        // Invalidate callbacks before hiding. Several previews can share a window adapter.
        self.preview_revision
            .set(self.preview_revision.get().wrapping_add(1));
        if let Some(window) = self.image_preview.borrow_mut().take() {
            let _ = window.hide();
        }
    }

    fn dismiss_image_preview(self: &Rc<Self>, revision: u64) {
        if revision == self.preview_revision.get() {
            self.close_image_preview();
            self.sync_preview_hold();
        }
    }

    pub(super) fn preview_image(self: &Rc<Self>, image: slint::Image) {
        if image.size().width == 0 {
            return;
        }
        self.close_image_preview();
        let result = (|| -> AppResult<()> {
            let window = crate::ImagePreviewWindow::new().map_err(|e| e.to_string())?;
            #[cfg(target_os = "windows")]
            crate::floating_window::desktop_frame::configure(
                &window,
                crate::ImagePreviewWindow::get_window_controls,
            );
            window.set_picture(image);
            window.set_app_icon(self.icon.clone());
            window.set_dark_theme(
                self.resolved_dark_theme(self.library.borrow().settings.appearance),
            );
            let weak = Rc::downgrade(self);
            let revision = self.preview_revision.get();
            window.on_dismiss(move || {
                if let Some(app) = weak.upgrade() {
                    app.dismiss_image_preview(revision);
                }
            });
            let weak = Rc::downgrade(self);
            window.window().on_close_requested(move || {
                let weak = weak.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(app) = weak.upgrade() {
                        app.dismiss_image_preview(revision);
                    }
                });
                slint::CloseRequestResponse::HideWindow
            });
            window.show().map_err(|e| e.to_string())?;
            self.floating
                .apply_theme(window.window(), window.get_dark_theme());
            self.image_preview.replace(Some(window));
            Ok(())
        })();
        self.sync_preview_hold();
        self.report_error(result);
    }
}
