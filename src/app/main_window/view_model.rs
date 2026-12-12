//! Project application state into the tray and main-window display models.
use super::super::settings::{
    FEEDBACK_SECOND_PRESETS, INTERVAL_MINUTE_PRESETS, KNOWLEDGE_SECOND_PRESETS,
    PAUSE_MINUTE_PRESETS, preset_options,
};
use super::super::*;

fn card_total(count: usize) -> String {
    if count == 1 {
        tr!("1 道题").to_owned()
    } else {
        tr!("{p0} 道题", p0 = count)
    }
}

impl App {
    pub(in crate::app) fn refresh(&self) {
        self.refresh_update_status();
        self.refresh_tray_navigation();
        let library = self.library.borrow();
        if let Some(session) = self.practice.borrow().as_ref() {
            let dark = self.resolved_dark_theme(library.settings.appearance);
            if session.window.get_dark_theme() != dark {
                session.window.set_dark_theme(dark);
                self.floating.apply_theme(session.window.window(), dark);
            }
        }
        let count = library.enabled_card_count();
        let now = chrono::Local::now();
        let pause_minutes = library.settings.pause.minutes(now.timestamp());
        let pause_end = match &library.settings.pause {
            PracticePause::Timed { until, .. } if pause_minutes > 0 => {
                let end = chrono::DateTime::from_timestamp(*until, 0)
                    .expect("validated pause")
                    .with_timezone(&chrono::Local);
                let pattern = if end.date_naive() == now.date_naive() {
                    "%H:%M"
                } else {
                    "%m-%d %H:%M"
                };
                Some(end.format(pattern).to_string())
            }
            _ => None,
        };
        self.tray.set_reminders_enabled(pause_minutes == 0);
        self.tray.set_can_practice(count > 0);
        self.tray.set_knowledge_only(self.knowledge_only());
        self.tray.set_pause_minutes(pause_minutes);
        self.tray.set_pause_title(match &pause_end {
            Some(end) => tr!("暂离至 {p0}", p0 = end).into(),
            _ => tr!("暂离").into(),
        });
        let window = self.main_window.borrow();
        let Some(window) = window.as_ref() else {
            return;
        };
        self.refresh_library_view(window, &library);
        self.refresh_settings_view(window, &library, pause_minutes, &pause_end);
        self.refresh_pending_actions(window, &library);
    }

    pub(super) fn refresh_library_view(&self, window: &MainWindow, library: &Library) {
        let mut active_packs = 0;
        let mut active_cards = 0;
        let mut has_cards = false;
        let rows = library
            .packs
            .iter()
            .map(|pack| {
                let participating = library.pack_enabled_card_count(pack);
                let total = pack.cards.len();
                let enabled = library.is_enabled(&pack.id);
                has_cards |= total != 0;
                if participating > 0 {
                    active_packs += 1;
                    active_cards += participating;
                }
                PackRow {
                    id: pack.id.clone().into(),
                    name: packs::single_line_label(&pack.name).into(),
                    tag: pack.tag.trim().into(),
                    participating: enabled,
                    has_cards: !pack.cards.is_empty(),
                    detail: if enabled && participating < total {
                        tr!("{p0} / {p1} 题", p0 = participating, p1 = total)
                    } else {
                        card_total(total)
                    }
                    .into(),
                }
            })
            .collect::<Vec<_>>();
        let packs = window.get_packs();
        if let Some(model) = packs.as_any().downcast_ref::<VecModel<PackRow>>()
            && model.row_count() == rows.len()
        {
            for (index, row) in rows.into_iter().enumerate() {
                if model.row_data(index).as_ref() != Some(&row) {
                    model.set_row_data(index, row);
                }
            }
        } else {
            window.set_packs(ModelRc::new(VecModel::from(rows)));
        }
        let summary = match (active_packs, active_cards) {
            (0, _) if !has_cards => String::new(),
            (0, _) => tr!("尚未选择练习题").to_owned(),
            (1, 1) => tr!("已选 1 个包 · 1 道题").to_owned(),
            (1, n) => tr!("已选 1 个包 · {n} 道题", n = n),
            (p, n) => tr!("已选 {p} 个包 · {n} 道题", p = p, n = n),
        };
        window.set_participation_summary(summary.into());
        window.set_can_practice(active_cards > 0);
        window.set_uses_menu_bar(cfg!(target_os = "macos"));
        let index = self
            .selected_pack
            .get()
            .min(library.packs.len().saturating_sub(1));
        self.selected_pack.set(index);
        window.set_selected_index(index as i32);
        window.set_has_selection(!library.packs.is_empty());
        window.set_knowledge_only(library.settings.knowledge_only);
        if let Some(pack) = library.packs.get(index) {
            window.set_selected_name(pack.name.clone().into());
            window.set_selected_description(pack.description.clone().into());
            window.set_selected_description_summary(
                pack.description
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or_default()
                    .into(),
            );
            window.set_selected_tag(pack.tag.trim().into());
            let enabled = library.pack_enabled_card_count(pack);
            window.set_selected_enabled(!pack.cards.is_empty() && enabled == pack.cards.len());
            window.set_selection_partial(enabled > 0 && enabled < pack.cards.len());
            let total = pack.cards.len();
            let card_count = if total == 1 {
                tr!("1 道题 · {enabled} 道参与", enabled = enabled)
            } else {
                tr!(
                    "{total} 道题 · {enabled} 道参与",
                    total = total,
                    enabled = enabled
                )
            };
            window.set_selected_card_count(card_count.into());
            let existing = window.get_cards();
            // A participation change only touches checkboxes. Preserve the
            // prepared text, formula thumbnails, active row and focus.
            if self.rendered_pack.get() == Some(index) && existing.row_count() == pack.cards.len() {
                for (i, card) in pack.cards.iter().enumerate() {
                    let enabled =
                        library.is_card_enabled(&pack.id, card.id.as_deref().unwrap_or_default());
                    if let Some(mut row) = existing.row_data(i)
                        && row.enabled != enabled
                    {
                        row.enabled = enabled;
                        existing.set_row_data(i, row);
                    }
                }
                return;
            }
            let card_rows = pack
                .cards
                .iter()
                .enumerate()
                .map(|(index, card)| {
                    let mode =
                        library.card_answer_mode(&pack.id, card.id.as_deref().unwrap_or_default());
                    let display = if library.settings.knowledge_only {
                        PreparedQuestion::knowledge(card)
                    } else {
                        let display_mode = if mode == AnswerMode::TrueFalse {
                            mode
                        } else {
                            AnswerMode::Input
                        };
                        PreparedQuestion::new(card, display_mode, &mut rand::rng())
                            .expect("the selected mode has validated content")
                    };
                    let prompt = if display.has_prompt() {
                        display.prompt.text
                    } else {
                        tr!("图片题 {p0}", p0 = index + 1)
                    };
                    let source = display.prompt.latex.unwrap_or_default();
                    // A knowledge projection can include the answer in the
                    // prompt. Never pair it with a hidden judgment's controls.
                    let answer = display.answer.text;
                    let answer_source = display.answer.latex.unwrap_or_default();
                    let cached = existing.row_data(index).filter(|row| {
                        row.prompt.as_str() == prompt
                            && row.formula_source.as_str() == source
                            && row.answer.as_str() == answer
                            && row.answer_formula_source.as_str() == answer_source
                    });
                    CardRow {
                        id: card.id.clone().unwrap_or_default().into(),
                        pack_id: pack.id.clone().into(),
                        prompt: prompt.into(),
                        quick_answer: if display.knowledge_only {
                            answer.clone().into()
                        } else {
                            card.answer.clone().into()
                        },
                        truth: card
                            .true_false
                            .as_ref()
                            .is_some_and(|statement| statement.is_true),
                        answer: answer.into(),
                        answer_formula_source: answer_source.into(),
                        answer_preview: cached
                            .as_ref()
                            .map(|row| row.answer_preview.clone())
                            .unwrap_or_default(),
                        choice_available: card.supports(AnswerMode::MultipleChoice),
                        judgment_available: card.supports(AnswerMode::TrueFalse),
                        enabled: library
                            .is_card_enabled(&pack.id, card.id.as_deref().unwrap_or_default()),
                        answer_mode: mode.index(),
                        formula_source: source.into(),
                        rendered: cached.as_ref().is_some_and(|row| row.rendered),
                        formula_scale: cached.as_ref().map_or(0.0, |row| row.formula_scale),
                        preview: cached.map(|row| row.preview).unwrap_or_default(),
                    }
                })
                .collect::<Vec<_>>();
            // In View mode an equation may already contain its answer. If
            // every row is complete, the prompt can use the full table width.
            window.set_has_separate_answers(card_rows.iter().any(|row| !row.answer.is_empty()));
            let model = window.get_cards();
            if let Some(model) = model.as_any().downcast_ref::<VecModel<CardRow>>()
                && model.row_count() == card_rows.len()
            {
                // Keep the same row components and keyboard focus when a box changes.
                for (index, row) in card_rows.into_iter().enumerate() {
                    if model.row_data(index).as_ref() != Some(&row) {
                        model.set_row_data(index, row);
                    }
                }
            } else {
                window.set_cards(ModelRc::new(VecModel::from(card_rows)));
            }
            window.set_uniform_answer_mode(
                library
                    .uniform_answer_mode(&pack.id)
                    .map_or(-1, AnswerMode::index),
            );
            window.set_all_choice_available(pack.supports(AnswerMode::MultipleChoice));
            window.set_all_judgment_available(pack.supports(AnswerMode::TrueFalse));
            self.rendered_pack.set(Some(index));
        } else {
            self.rendered_pack.set(None);
            window.set_selected_name("".into());
            window.set_selected_description("".into());
            window.set_selected_description_summary("".into());
            window.set_selected_tag("".into());
            window.set_selected_card_count("".into());
            window.set_has_separate_answers(false);
            window.set_selected_enabled(false);
            window.set_selection_partial(false);
            window.set_cards(ModelRc::default());
            window.set_quick_options(ModelRc::default());
            window.set_uniform_answer_mode(-1);
            window.set_all_choice_available(false);
            window.set_all_judgment_available(false);
        }
    }

    fn refresh_settings_view(
        &self,
        window: &MainWindow,
        library: &Library,
        pause_minutes: i32,
        pause_end: &Option<String>,
    ) {
        let dark = self.resolved_dark_theme(library.settings.appearance);
        if window.get_dark_theme() != dark {
            window.set_dark_theme(dark);
            self.floating.apply_theme(window.window(), dark);
        }
        window.set_appearance(library.settings.appearance.index());
        window.set_interface_language(library.settings.interface_language.index());
        Self::refresh_practice_times(window, &library.settings);
        let (options, index) = preset_options(pause_minutes, PAUSE_MINUTE_PRESETS, |n| match n {
            0 => tr!("不暂停").into(),
            -1 => tr!("直到恢复").into(),
            60 | 120 | 180 => tr!("{p0} 小时", p0 = n / 60),
            _ => tr!("{n} 分钟", n = n),
        });
        window.set_pause_options(options);
        window.set_pause_selection(index);
        window.set_pause_minutes(pause_minutes);
        window.set_reminder_status(match pause_end {
            Some(end) => tr!("暂离至 {p0}", p0 = end).into(),
            None if pause_minutes == -1 => tr!("提醒已暂停").into(),
            None if cfg!(target_os = "macos") => tr!("收起窗口后开始计时").into(),
            None => tr!("回到托盘后开始计时").into(),
        });
        window.set_pause_detail(match pause_end {
            Some(end) => tr!("至 {p0}", p0 = end).into(),
            None if pause_minutes == -1 => tr!("等待恢复").into(),
            _ => "".into(),
        });
        window.set_autostart_available(self.autostart.borrow().is_ok());
        window.set_autostart_enabled(self.autostart_enabled.get());
        window.set_autostart_error(self.autostart_error.borrow().clone().into());
        let quiet = &library.settings.quiet_hours;
        window.set_quiet_hours_enabled(quiet.enabled);
        if !window.get_quiet_time_dirty() {
            window.set_quiet_start(format_time(quiet.start_minute).into());
            window.set_quiet_end(format_time(quiet.end_minute).into());
            window.set_quiet_time_error("".into());
        } else if !window.get_quiet_time_error().is_empty()
            && let Err(error) = QuietHours::from_text(
                quiet.enabled,
                &window.get_quiet_start(),
                &window.get_quiet_end(),
            )
        {
            // Translate only an existing validation error. Valid pending
            // hours can still carry a write error that needs a retry.
            window.set_quiet_time_error(error.into());
        }
        window.set_quiet_summary(
            format!(
                "{}–{}{}",
                format_time(quiet.start_minute),
                if quiet.start_minute > quiet.end_minute {
                    tr!("次日 ")
                } else {
                    ""
                },
                format_time(quiet.end_minute)
            )
            .into(),
        );
        window.set_popup_corner(library.settings.popup_corner.index());
        window.set_card_resize_available(cfg!(target_os = "windows"));
        window.set_card_locked(library.settings.practice_card_locked);
        window.set_has_custom_card_size(library.settings.practice_card_size.is_some());
        window.set_show_pack_tags(library.settings.show_pack_tags);
        window.set_show_practice_hints(library.settings.show_practice_hints);
        window.set_interface_animations(library.settings.interface_animations);
        window.set_focus_on_reminder(library.settings.focus_on_reminder);
        window.set_auto_check_updates(library.settings.auto_check_updates);
        window.set_has_custom_position(library.settings.custom_popup_position().is_some());
    }

    pub(in crate::app) fn refresh_practice_times(window: &MainWindow, settings: &Settings) {
        let interval = settings.interval_minutes as i32;
        window.set_interval_minutes(interval);
        let (options, index) = preset_options(interval, INTERVAL_MINUTE_PRESETS, |n| {
            tr!("{n} 分钟", n = n)
        });
        window.set_interval_options(options);
        window.set_interval_selection(index);

        let feedback = settings.feedback_seconds as i32;
        window.set_feedback_seconds(feedback);
        let (options, index) =
            preset_options(feedback, FEEDBACK_SECOND_PRESETS, |n| tr!("{n} 秒", n = n));
        window.set_feedback_options(options);
        window.set_feedback_selection(index);

        let knowledge = settings.knowledge_seconds as i32;
        window.set_knowledge_seconds(knowledge);
        let (options, index) = preset_options(knowledge, KNOWLEDGE_SECOND_PRESETS, |n| {
            tr!("{n} 秒", n = n)
        });
        window.set_knowledge_options(options);
        window.set_knowledge_selection(index);
    }

    fn refresh_pending_actions(&self, window: &MainWindow, library: &Library) {
        let pending = self.pending_import.borrow();
        window.set_import_pending(pending.is_some());
        if let Some(pack) = pending.as_ref() {
            let original = library.packs.iter().find(|item| item.id == pack.id);
            let current = original.map_or_else(
                || pack.id.clone(),
                |item| {
                    format!(
                        "{} · {}",
                        packs::single_line_label(&item.name),
                        card_total(item.cards.len())
                    )
                },
            );
            window.set_import_description(
                tr!(
                    "当前　{current}\n导入　{incoming} · {total}\n\n替换会覆盖本地修改。移除的题目会失去练习进度，内容变化的题目可能需要重新练习。",
                    current = current,
                    incoming = packs::single_line_label(&pack.name),
                    total = card_total(pack.cards.len())
                )
                .into(),
            );
        }
        let pending_delete = self.pending_delete.borrow();
        window.set_delete_pending(pending_delete.is_some());
        window.set_delete_description(
            pending_delete
                .as_ref()
                .and_then(|id| library.packs.iter().find(|pack| &pack.id == id))
                .map(|pack| {
                    tr!(
                        "删除「{name}」及其练习进度？\n\n包内共 {total}。此操作无法撤销。",
                        name = packs::single_line_label(&pack.name),
                        total = card_total(pack.cards.len())
                    )
                })
                .unwrap_or_default()
                .into(),
        );
    }
}
