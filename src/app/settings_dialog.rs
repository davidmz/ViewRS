//! 设置中心框架、文件关联管理、自动更新检查与更新日志弹窗。

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, CursorStyle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, PathBuilder, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, canvas, div, fill, img, point, px, rgb, rgba, size,
    svg,
};

use super::ViewRsApp;
use super::theme::{SettingsTab, ThemeMode, ThemePalette};
use super::widgets::build_tooltip;
use crate::associations;
use crate::i18n::Locale;
use crate::metadata::open_map_url;
use crate::settings::{self, AppSettings, SortField};
use crate::updater;

const SETTINGS_DIALOG_MARGIN: f32 = 12.0;
const SETTINGS_DIALOG_MIN_W: f32 = 480.0;
const SETTINGS_DIALOG_MIN_H: f32 = 340.0;
const SCROLLBAR_INSET_Y: f32 = 4.0;
const SCROLLBAR_RIGHT: f32 = 2.0;
const SCROLLBAR_TRACK_W: f32 = 12.0;
const SCROLLBAR_THUMB_W: f32 = 6.0;
const SCROLLBAR_MIN_THUMB_H: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsScrollbarTarget {
    Body,
    AssocList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ResizeEdges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum SettingsDialogDrag {
    Move {
        start_mouse: (f32, f32),
        start_pos: (f32, f32),
    },
    Resize {
        edges: ResizeEdges,
        start_mouse: (f32, f32),
        start_pos: (f32, f32),
        start_size: (f32, f32),
    },
    Scrollbar {
        target: SettingsScrollbarTarget,
        start_mouse_y: f32,
        start_offset_y: f32,
        track_height: f32,
        thumb_height: f32,
        max_scroll: f32,
    },
}

fn compute_settings_dialog_rect(
    viewport: (f32, f32),
    desired_size: (f32, f32),
    desired_pos: Option<(f32, f32)>,
) -> (f32, f32, f32, f32) {
    let vp_w = viewport.0.max(0.0);
    let vp_h = viewport.1.max(0.0);
    let margin_x = if vp_w >= 2.0 * SETTINGS_DIALOG_MARGIN {
        SETTINGS_DIALOG_MARGIN
    } else {
        0.0
    };
    let margin_y = if vp_h >= 2.0 * SETTINGS_DIALOG_MARGIN {
        SETTINGS_DIALOG_MARGIN
    } else {
        0.0
    };
    let max_w = (vp_w - 2.0 * margin_x).max(0.0);
    let max_h = (vp_h - 2.0 * margin_y).max(0.0);
    let min_w = SETTINGS_DIALOG_MIN_W.min(max_w);
    let min_h = SETTINGS_DIALOG_MIN_H.min(max_h);
    let w = desired_size.0.clamp(min_w, max_w);
    let h = desired_size.1.clamp(min_h, max_h);
    let max_x = (vp_w - w - margin_x).max(margin_x);
    let max_y = (vp_h - h - margin_y).max(margin_y);
    let (x, y) = match desired_pos {
        Some((dx, dy)) => (dx.clamp(margin_x, max_x), dy.clamp(margin_y, max_y)),
        None => (
            ((vp_w - w) * 0.5).clamp(margin_x, max_x),
            ((vp_h - h) * 0.5).clamp(margin_y, max_y),
        ),
    };
    (x, y, w, h)
}

fn apply_settings_dialog_resize(
    edges: ResizeEdges,
    start_pos: (f32, f32),
    start_size: (f32, f32),
    delta: (f32, f32),
    viewport: (f32, f32),
) -> ((f32, f32), (f32, f32)) {
    let vp_w = viewport.0.max(0.0);
    let vp_h = viewport.1.max(0.0);
    let margin_x = if vp_w >= 2.0 * SETTINGS_DIALOG_MARGIN {
        SETTINGS_DIALOG_MARGIN
    } else {
        0.0
    };
    let margin_y = if vp_h >= 2.0 * SETTINGS_DIALOG_MARGIN {
        SETTINGS_DIALOG_MARGIN
    } else {
        0.0
    };
    let max_w = (vp_w - 2.0 * margin_x).max(0.0);
    let max_h = (vp_h - 2.0 * margin_y).max(0.0);
    let min_w = SETTINGS_DIALOG_MIN_W.min(max_w);
    let min_h = SETTINGS_DIALOG_MIN_H.min(max_h);

    let mut left = start_pos.0;
    let mut top = start_pos.1;
    let mut right = start_pos.0 + start_size.0;
    let mut bottom = start_pos.1 + start_size.1;

    if edges.left {
        let max_left = right - min_w;
        let min_left = margin_x.max(right - max_w);
        left = (start_pos.0 + delta.0).clamp(min_left.min(max_left), max_left);
    } else if edges.right {
        let min_right = left + min_w;
        let max_right = (vp_w - margin_x).min(left + max_w);
        right = (right + delta.0).clamp(min_right, max_right.max(min_right));
    }

    if edges.top {
        let max_top = bottom - min_h;
        let min_top = margin_y.max(bottom - max_h);
        top = (start_pos.1 + delta.1).clamp(min_top.min(max_top), max_top);
    } else if edges.bottom {
        let min_bottom = top + min_h;
        let max_bottom = (vp_h - margin_y).min(top + max_h);
        bottom = (bottom + delta.1).clamp(min_bottom, max_bottom.max(min_bottom));
    }

    let w = (right - left).clamp(min_w, max_w);
    let h = (bottom - top).clamp(min_h, max_h);
    let max_x = (vp_w - w - margin_x).max(margin_x);
    let max_y = (vp_h - h - margin_y).max(margin_y);
    let x = left.clamp(margin_x, max_x);
    let y = top.clamp(margin_y, max_y);
    ((x, y), (w, h))
}

fn compute_scrollbar_thumb(
    track_height: f32,
    viewport_height: f32,
    max_scroll: f32,
    scroll_y: f32,
) -> Option<(f32, f32)> {
    if max_scroll <= 0.5 || track_height <= 1.0 || viewport_height <= 1.0 {
        return None;
    }
    let content_height = viewport_height + max_scroll;
    let raw_thumb_h = track_height * (viewport_height / content_height);
    let min_thumb_h = SCROLLBAR_MIN_THUMB_H.min(track_height);
    let thumb_h = raw_thumb_h.clamp(min_thumb_h, track_height);
    let max_thumb_top = (track_height - thumb_h).max(0.0);
    let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_top = ratio * max_thumb_top;
    Some((thumb_top, thumb_h))
}

fn start_resize(
    edges: ResizeEdges,
    cx: &Context<ViewRsApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        this.show_sort_dropdown = false;
        let win_sz = window.viewport_size();
        let window_viewport = (f32::from(win_sz.width), f32::from(win_sz.height));
        let (cur_x, cur_y, cur_w, cur_h) = compute_settings_dialog_rect(
            window_viewport,
            this.settings_dialog_size,
            this.settings_dialog_pos,
        );
        this.settings_dialog_drag = Some(SettingsDialogDrag::Resize {
            edges,
            start_mouse: (f32::from(ev.position.x), f32::from(ev.position.y)),
            start_pos: (cur_x, cur_y),
            start_size: (cur_w, cur_h),
        });
        cx.notify();
    })
}

impl ViewRsApp {
    /// 若开启了「自动检查更新」，在应用启动 1 分钟后且距上次检查已满 24 小时时静默检查一次。
    pub(super) fn schedule_auto_update_check(&self, cx: &mut Context<Self>) {
        if !self.settings.auto_check_updates || !updater::should_auto_check_now() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
            let should_check = this
                .update(cx, |app, _cx| {
                    let should = app.settings.auto_check_updates
                        && app.available_update.is_none()
                        && !app.update_checking
                        && updater::should_auto_check_now();
                    if should {
                        app.update_checking = true;
                    }
                    should
                })
                .unwrap_or(false);
            if !should_check {
                return;
            }
            updater::record_auto_check_now();
            let result = cx
                .background_executor()
                .spawn(async move { updater::check_for_updates() })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.update_checking = false;
                if let Ok(Some(info)) = result
                    && app.settings.auto_check_updates
                    && app.available_update.is_none()
                {
                    app.available_update = Some(info);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_about_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_tab = SettingsTab::About;
        self.update_error = None;
        self.open_assoc_dialog(cx);
    }

    pub(super) fn check_updates_manual(&mut self, cx: &mut Context<Self>) {
        self.mark_active();
        if self.update_checking {
            return;
        }
        if self.available_update.is_some() {
            self.open_about_settings(cx);
            return;
        }
        self.update_checking = true;
        self.update_error = None;
        updater::record_auto_check_now();
        let task = cx
            .background_executor()
            .spawn(async move { updater::check_for_updates() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                app.update_checking = false;
                match result {
                    Ok(Some(info)) => {
                        app.available_update = Some(info);
                        app.settings_tab = SettingsTab::About;
                        app.show_assoc_dialog = true;
                        app.clear_toast(cx);
                    }
                    Ok(None) => {
                        let msg = match app.locale() {
                            Locale::ZhCn => {
                                format!("当前已是最新版本（v{}）", updater::CURRENT_VERSION)
                            }
                            Locale::ZhTw => {
                                format!("目前已是最新版本（v{}）", updater::CURRENT_VERSION)
                            }
                            Locale::EnUs => format!("Up to date (v{})", updater::CURRENT_VERSION),
                            Locale::JaJp => {
                                format!("最新バージョンです（v{}）", updater::CURRENT_VERSION)
                            }
                            Locale::RuRu => {
                                format!("Актуальная версия (v{})", updater::CURRENT_VERSION)
                            }
                        };
                        app.show_toast(msg, false, cx);
                    }
                    Err(err) => {
                        app.show_toast(err, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_update_release_page(&mut self, cx: &mut Context<Self>) {
        let url = self
            .available_update
            .as_ref()
            .map_or(updater::RELEASES_PAGE, |u| u.release_url.as_str());
        let locale = self.locale();
        match open_map_url(url) {
            Ok(()) => self.show_toast(
                locale.pick(
                    "已在浏览器打开下载页",
                    "已在瀏覽器開啟下載頁",
                    "Opened release page in browser",
                    "ブラウザでダウンロードページを開きました",
                    "Страница загрузки открыта в браузере",
                ),
                false,
                cx,
            ),
            Err(err) => self.show_toast(err, true, cx),
        }
    }

    pub(super) fn start_update_download(&mut self, cx: &mut Context<Self>) {
        if self.update_downloading {
            return;
        }
        let Some(info) = self.available_update.clone() else {
            return;
        };
        if !info.can_auto_upgrade() {
            self.open_update_release_page(cx);
            return;
        }

        self.update_downloading = true;
        self.update_error = None;
        let progress = Arc::new(updater::DownloadProgress::default());
        self.update_progress = Some(Arc::clone(&progress));
        cx.notify();

        let progress_for_worker = Arc::clone(&progress);
        let task = cx
            .background_executor()
            .spawn(async move { updater::download_and_verify_update(&info, &progress_for_worker) });

        // 定时刷新下载进度条，下载结束后自动退出循环。
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let keep_polling = this.update(cx, |app, cx| {
                    if !app.update_downloading {
                        return false;
                    }
                    cx.notify();
                    true
                });
                if !matches!(keep_polling, Ok(true)) {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| match result {
                Ok(installer_path) => {
                    match updater::launch_windows_silent_installer(&installer_path) {
                        Ok(()) => {
                            cx.quit();
                        }
                        Err(err) => {
                            app.update_downloading = false;
                            app.update_progress = None;
                            app.update_error = Some(err);
                            cx.notify();
                        }
                    }
                }
                Err(err) => {
                    app.update_downloading = false;
                    app.update_progress = None;
                    app.update_error = Some(err);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn persist_settings(&mut self) {
        self.settings.dark_theme = self.theme == ThemeMode::Dark;
        self.settings.show_checkerboard = self.show_checkerboard;
        self.settings.show_filmstrip = self.show_filmstrip;
        settings::save_settings(&self.settings);
    }

    /// 记录当前窗口位置、尺寸与最大化状态到 `settings.ini`（无边框贴图与全屏下不覆盖常规窗口记忆）。
    pub(super) fn save_window_state(&mut self, window: &gpui::Window) {
        if self.frameless_fit_mode || window.is_fullscreen() {
            return;
        }
        let wb = window.window_bounds();
        let (bounds, maximized) = match wb {
            gpui::WindowBounds::Windowed(b) => (b, false),
            gpui::WindowBounds::Maximized(b) => (b, true),
            gpui::WindowBounds::Fullscreen(_) => return,
        };
        let w = f32::from(bounds.size.width).round().max(560.0) as u32;
        let h = f32::from(bounds.size.height).round().max(420.0) as u32;
        self.settings.saved_window_bounds = Some(settings::SavedWindowBounds {
            x: f32::from(bounds.origin.x).round() as i32,
            y: f32::from(bounds.origin.y).round() as i32,
            w,
            h,
            maximized,
        });
        self.persist_settings();
    }

    pub(super) fn reset_settings_to_default(&mut self, cx: &mut Context<Self>) {
        self.settings = AppSettings::default();
        self.theme = ThemeMode::Dark;
        self.show_checkerboard = self.settings.show_checkerboard;
        self.show_filmstrip = self.settings.show_filmstrip;
        if !self.show_filmstrip {
            self.thumb_poll_generation = self.thumb_poll_generation.wrapping_add(1);
        }
        settings::save_settings(&self.settings);
        let locale = self.locale();
        self.show_toast(
            locale.pick(
                "已恢复默认设置",
                "已恢復預設設定",
                "Settings reset to defaults",
                "デフォルト設定に戻しました",
                "Настройки сброшены по умолчанию",
            ),
            false,
            cx,
        );
        cx.notify();
    }

    fn ensure_assoc_cache_loaded(&mut self, cx: &mut Context<Self>) {
        if !self.assoc_items.is_empty()
            && self
                .assoc_last_refreshed
                .is_some_and(|t| t.elapsed() < associations::ASSOC_CACHE_TTL)
        {
            return;
        }
        if let Some(cached) = associations::load_cached_associations(associations::ASSOC_CACHE_TTL)
        {
            self.assoc_selected = cached
                .iter()
                .filter(|item| item.registered || item.is_default)
                .map(|item| item.ext.to_owned())
                .collect();
            self.assoc_items = cached;
            self.assoc_last_refreshed = Some(Instant::now());
            return;
        }
        self.refresh_associations(cx);
    }

    pub(super) fn open_assoc_dialog(&mut self, cx: &mut Context<Self>) {
        self.mark_active();
        self.show_print_dialog = false;
        self.show_export_dialog = false;
        self.show_editor_dialog = false;
        self.show_assoc_dialog = true;
        self.assoc_notice = None;
        if self.settings_tab == SettingsTab::Associations {
            self.ensure_assoc_cache_loaded(cx);
        }
        cx.notify();
    }

    pub(super) fn close_assoc_dialog(&mut self, cx: &mut Context<Self>) {
        self.show_assoc_dialog = false;
        self.show_sort_dropdown = false;
        self.settings_dialog_drag = None;
        cx.notify();
    }

    pub(super) fn render_vertical_scrollbar(
        &self,
        id: &'static str,
        target: SettingsScrollbarTarget,
        handle: &ScrollHandle,
        _palette: ThemePalette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let is_dark = self.theme == ThemeMode::Dark;
        let is_dragging = matches!(
            self.settings_dialog_drag,
            Some(SettingsDialogDrag::Scrollbar { target: active, .. }) if active == target
        );
        let thumb_color = match (is_dark, is_dragging) {
            (true, true) => rgba(0xffffff99),
            (true, false) => rgba(0xffffff4d),
            (false, true) => rgba(0x00000073),
            (false, false) => rgba(0x00000038),
        };
        let top_inset = SCROLLBAR_INSET_Y;
        let (bottom_inset, right_inset) = match target {
            SettingsScrollbarTarget::Body => (14.0, 6.0),
            SettingsScrollbarTarget::AssocList => (SCROLLBAR_INSET_Y, SCROLLBAR_RIGHT),
        };
        let handle_for_paint = handle.clone();
        let handle_for_down = handle.clone();

        div()
            .id(id)
            .absolute()
            .top(px(top_inset))
            .bottom(px(bottom_inset))
            .right(px(right_inset))
            .w(px(SCROLLBAR_TRACK_W))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let bounds = handle_for_down.bounds();
                    let max_scroll = f32::from(handle_for_down.max_offset().y);
                    if max_scroll <= 0.5 {
                        return;
                    }
                    let viewport_height = f32::from(bounds.size.height);
                    let track_top = f32::from(bounds.origin.y) + top_inset;
                    let track_height = (viewport_height - top_inset - bottom_inset).max(1.0);
                    let offset = handle_for_down.offset();
                    let scroll_y = (-f32::from(offset.y)).clamp(0.0, max_scroll);
                    let Some((thumb_top, thumb_height)) = compute_scrollbar_thumb(
                        track_height,
                        viewport_height,
                        max_scroll,
                        scroll_y,
                    ) else {
                        return;
                    };

                    cx.stop_propagation();
                    this.show_sort_dropdown = false;
                    let mouse_y = f32::from(ev.position.y);
                    let local_y = mouse_y - track_top;
                    let on_thumb = local_y >= thumb_top && local_y <= thumb_top + thumb_height;
                    let start_offset_y = if on_thumb {
                        f32::from(offset.y)
                    } else {
                        let max_thumb_top = (track_height - thumb_height).max(0.0);
                        let new_thumb_top =
                            (local_y - thumb_height * 0.5).clamp(0.0, max_thumb_top);
                        let ratio = if max_thumb_top > 0.0 {
                            new_thumb_top / max_thumb_top
                        } else {
                            0.0
                        };
                        let new_scroll_y = (ratio * max_scroll).clamp(0.0, max_scroll);
                        handle_for_down.set_offset(point(offset.x, px(-new_scroll_y)));
                        -new_scroll_y
                    };

                    this.settings_dialog_drag = Some(SettingsDialogDrag::Scrollbar {
                        target,
                        start_mouse_y: mouse_y,
                        start_offset_y,
                        track_height,
                        thumb_height,
                        max_scroll,
                    });
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |track_bounds, _, window, _cx| {
                        let bounds = handle_for_paint.bounds();
                        let max_scroll = f32::from(handle_for_paint.max_offset().y);
                        let viewport_height = f32::from(bounds.size.height);
                        let track_height = f32::from(track_bounds.size.height);
                        let scroll_y = (-f32::from(handle_for_paint.offset().y))
                            .clamp(0.0, max_scroll.max(0.0));
                        let Some((thumb_top, thumb_height)) = compute_scrollbar_thumb(
                            track_height,
                            viewport_height,
                            max_scroll,
                            scroll_y,
                        ) else {
                            return;
                        };
                        let thumb_x = f32::from(track_bounds.origin.x)
                            + (f32::from(track_bounds.size.width) - SCROLLBAR_THUMB_W) * 0.5;
                        let thumb_y = f32::from(track_bounds.origin.y) + thumb_top;
                        let thumb_bounds = Bounds {
                            origin: point(px(thumb_x), px(thumb_y)),
                            size: size(px(SCROLLBAR_THUMB_W), px(thumb_height)),
                        };
                        window.paint_quad(
                            fill(thumb_bounds, thumb_color)
                                .corner_radii(px(SCROLLBAR_THUMB_W * 0.5)),
                        );
                    },
                )
                .size_full(),
            )
    }

    /// 切换目录排序字段或升降序，并立即对当前已加载图片列表原地重排。
    pub(super) fn apply_sort_setting(
        &mut self,
        field: SortField,
        ascending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.sort_field == field && self.settings.sort_ascending == ascending {
            return;
        }
        self.settings.sort_field = field;
        self.settings.sort_ascending = ascending;
        self.sort_generation = self.sort_generation.wrapping_add(1);
        let generation = self.sort_generation;
        if self.files.len() >= 2 {
            let metadata_sort = matches!(
                field,
                SortField::Modified | SortField::Created | SortField::Size
            );
            if metadata_sort && self.files.len() > 64 {
                let mut sorted = self.files.clone();
                let scan_gen = self.scan_generation;
                let task = cx.background_executor().spawn(async move {
                    crate::scanner::sort_paths(&mut sorted, field, ascending);
                    sorted
                });
                cx.spawn_in(window, async move |this, cx| {
                    let sorted = task.await;
                    let _ = this.update_in(cx, |app, window, cx| {
                        if app.sort_generation != generation || app.scan_generation != scan_gen {
                            return;
                        }
                        let active_path = app.files.get(app.current_index).cloned();
                        let export_paths = app.capture_selected_paths(&app.export_selected);
                        let print_paths = app.capture_selected_paths(&app.print_selected);
                        app.files = sorted;
                        app.export_selected = app.remap_selected_paths(&export_paths);
                        app.print_selected = app.remap_selected_paths(&print_paths);
                        app.sync_index_after_sort(active_path.as_deref());
                        app.trigger_directional_preload();
                        if app.show_filmstrip {
                            app.thumb_loader.schedule(&app.files, app.current_index);
                            app.start_thumb_watcher(window, cx);
                        }
                        cx.notify();
                    });
                })
                .detach();
                self.persist_settings();
                cx.notify();
                return;
            }
            let current_path = self.files.get(self.current_index).cloned();
            crate::scanner::sort_paths(&mut self.files, field, ascending);
            self.sync_index_after_sort(current_path.as_deref());
            self.trigger_directional_preload();
            if self.show_filmstrip {
                self.thumb_loader.schedule(&self.files, self.current_index);
                self.start_thumb_watcher(window, cx);
            }
        }
        self.persist_settings();
        cx.notify();
    }

    fn sync_index_after_sort(&mut self, target: Option<&Path>) {
        if let Some(target) = target
            && let Some(new_idx) = self.files.iter().position(|path| path.as_path() == target)
        {
            self.current_index = new_idx;
            self.filmstrip_anim_pos = new_idx as f32;
            self.filmstrip_anim_vel = 0.0;
            self.filmstrip_anim_last_tick = None;
        }
    }

    fn render_sort_dropdown_popover(
        &self,
        compact: bool,
        panel_h: f32,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = self.locale();
        let current_field = self.settings.sort_field;
        let is_dark = self.theme == ThemeMode::Dark;
        let menu_bg = if is_dark { 0x1e2024 } else { 0xffffff };
        let selected_bg = if is_dark { 0x2c3444 } else { 0xeef3fb };

        let popover_right = if compact { 99.0 } else { 107.0 };
        let scroll_offset_y = f32::from(self.settings_scroll_handle.offset().y);
        let popover_top = (226.0 + scroll_offset_y).clamp(56.0, (panel_h - 176.0).max(56.0));

        let mut list = div()
            .id("sort-dropdown-popover")
            .absolute()
            .top(px(popover_top))
            .right(px(popover_right))
            .w(px(120.0))
            .p_1()
            .rounded_lg()
            .bg(rgb(menu_bg))
            .border_1()
            .border_color(rgb(palette.border_color))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        const FIELDS: [SortField; 5] = [
            SortField::Name,
            SortField::Modified,
            SortField::Created,
            SortField::Size,
            SortField::Extension,
        ];
        for (idx, field) in FIELDS.into_iter().enumerate() {
            let selected = current_field == field;
            let mut item = div()
                .id(("sort-popover-item", idx))
                .w_full()
                .h(px(30.0))
                .px_2p5()
                .rounded_md()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .bg(rgb(if selected { selected_bg } else { menu_bg }))
                .hover(move |s| {
                    s.bg(rgb(if selected {
                        selected_bg
                    } else {
                        palette.hover_bg
                    }))
                })
                .text_xs()
                .font_weight(if selected {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if selected {
                    palette.accent
                } else {
                    palette.text_primary
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.apply_sort_setting(field, this.settings.sort_ascending, window, cx);
                    this.show_sort_dropdown = false;
                    cx.notify();
                }))
                .child(field.label(locale));
            if selected {
                item = item.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.accent))
                        .child("✓"),
                );
            }
            list = list.child(item);
        }

        div()
            .id("sort-dropdown-overlay")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_sort_dropdown = false;
                    cx.notify();
                }),
            )
            .child(list)
    }

    pub(super) fn refresh_associations(&mut self, cx: &mut Context<Self>) {
        if self.assoc_loading {
            return;
        }
        self.assoc_loading = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { associations::inspect_associations() })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.assoc_loading = false;
                match result {
                    Ok(items) => {
                        associations::save_cached_associations(&items);
                        app.assoc_selected = items
                            .iter()
                            .filter(|item| item.registered || item.is_default)
                            .map(|item| item.ext.to_owned())
                            .collect();
                        app.assoc_items = items;
                        app.assoc_last_refreshed = Some(Instant::now());
                    }
                    Err(err) => {
                        app.show_toast(err, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_associations(&mut self, cx: &mut Context<Self>) {
        if self.assoc_applying || self.assoc_loading {
            return;
        }
        self.assoc_applying = true;
        self.assoc_notice = None;
        let selected = self.assoc_selected.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let report = associations::apply_associations(&selected)?;
                    let refreshed = associations::inspect_associations().ok();
                    Ok::<_, String>((report, refreshed))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.assoc_applying = false;
                match outcome {
                    Ok((report, refreshed)) => {
                        if let Some(items) = refreshed {
                            associations::save_cached_associations(&items);
                            app.assoc_selected = items
                                .iter()
                                .filter(|item| item.registered || item.is_default)
                                .map(|item| item.ext.to_owned())
                                .collect();
                            app.assoc_items = items;
                            app.assoc_last_refreshed = Some(Instant::now());
                        }
                        let locale = app.locale();
                        let msg = if report.registered_count == 0 {
                            match locale {
                                Locale::ZhCn => {
                                    format!("已取消 {} 项格式关联", report.unregistered_count)
                                }
                                Locale::ZhTw => {
                                    format!("已取消 {} 項格式關聯", report.unregistered_count)
                                }
                                Locale::EnUs => {
                                    format!(
                                        "Removed {} file associations",
                                        report.unregistered_count
                                    )
                                }
                                Locale::JaJp => {
                                    format!(
                                        "{} 件の関連付けを解除しました",
                                        report.unregistered_count
                                    )
                                }
                                Locale::RuRu => format!(
                                    "Снято ассоциаций форматов: {}",
                                    report.unregistered_count
                                ),
                            }
                        } else if report.needs_os_confirm_count > 0 {
                            #[cfg(target_os = "windows")]
                            let auto_opened = associations::open_system_default_apps().is_ok();
                            #[cfg(not(target_os = "windows"))]
                            let auto_opened = false;
                            if auto_opened {
                                match locale {
                                    Locale::ZhCn => format!(
                                        "已打开系统设置，请确认 {} 项后点「刷新」",
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::ZhTw => format!(
                                        "已開啟系統設定，請確認 {} 項後點「重新整理」",
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::EnUs => format!(
                                        "Opened System Settings; confirm {} items then click Refresh",
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::JaJp => format!(
                                        "システム設定を開きました。{} 件を確認後「更新」を押してください",
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::RuRu => format!(
                                        "Открыты системные настройки: подтвердите {} и нажмите «Обновить»",
                                        report.needs_os_confirm_count
                                    ),
                                }
                            } else {
                                match locale {
                                    Locale::ZhCn => format!(
                                        "已生效 {} 项，另有 {} 项需在系统设置中确认",
                                        report.immediate_default_count,
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::ZhTw => format!(
                                        "已生效 {} 項，另有 {} 項需在系統設定中確認",
                                        report.immediate_default_count,
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::EnUs => format!(
                                        "Applied {}, {} more need confirmation in System Settings",
                                        report.immediate_default_count,
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::JaJp => format!(
                                        "{} 件を適用しました。残り {} 件はシステム設定で確認してください",
                                        report.immediate_default_count,
                                        report.needs_os_confirm_count
                                    ),
                                    Locale::RuRu => format!(
                                        "Применено {}, ещё {} нужно подтвердить в системных настройках",
                                        report.immediate_default_count,
                                        report.needs_os_confirm_count
                                    ),
                                }
                            }
                        } else {
                            match locale {
                                Locale::ZhCn => {
                                    format!("已将 {} 项设为默认打开", report.immediate_default_count)
                                }
                                Locale::ZhTw => {
                                    format!("已將 {} 項設為預設開啟", report.immediate_default_count)
                                }
                                Locale::EnUs => {
                                    format!(
                                        "Set as default for {} formats",
                                        report.immediate_default_count
                                    )
                                }
                                Locale::JaJp => {
                                    format!(
                                        "{} 件を既定のアプリに設定しました",
                                        report.immediate_default_count
                                    )
                                }
                                Locale::RuRu => {
                                    format!(
                                        "Назначено по умолчанию: {}",
                                        report.immediate_default_count
                                    )
                                }
                            }
                        };
                        app.assoc_notice = Some(msg.clone());
                        app.show_toast(msg, false, cx);
                    }
                    Err(err) => {
                        app.assoc_notice = Some(err.clone());
                        app.show_toast(err, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_system_default_apps(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = associations::open_system_default_apps() {
            self.show_toast(err, true, cx);
        }
    }

    pub(super) fn render_assoc_dialog(
        &self,
        palette: ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = self.locale();
        let primary_fg = match self.theme {
            ThemeMode::Dark => 0x131314,
            ThemeMode::Light => 0xffffff,
        };
        let overlay_bg = match self.theme {
            ThemeMode::Dark => gpui::rgba(0x000000b0),
            ThemeMode::Light => gpui::rgba(0x00000055),
        };
        let theme_icon = match self.theme {
            ThemeMode::Dark => "icons/moon.svg",
            ThemeMode::Light => "icons/sun.svg",
        };
        let is_dark = self.theme == ThemeMode::Dark;
        let theme = self.theme;
        let active_tab = self.settings_tab;
        let has_update = self.available_update.is_some();
        let win_sz = window.viewport_size();
        let window_viewport = (f32::from(win_sz.width), f32::from(win_sz.height));
        let (panel_x, panel_y, panel_w, panel_h) = compute_settings_dialog_rect(
            window_viewport,
            self.settings_dialog_size,
            self.settings_dialog_pos,
        );
        let compact = panel_w < 620.0;
        let is_moving = matches!(
            self.settings_dialog_drag,
            Some(SettingsDialogDrag::Move { .. })
        );
        let header_cursor = if is_moving {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        };

        let tab_label = |tab: SettingsTab| match tab {
            SettingsTab::Appearance => locale.pick(
                "外观与显示",
                "外觀與顯示",
                "Appearance",
                "外観と表示",
                "Внешний вид",
            ),
            SettingsTab::Browsing => locale.pick(
                "浏览与播放",
                "瀏覽與播放",
                "Browsing",
                "閲覧と再生",
                "Просмотр",
            ),
            SettingsTab::Associations => locale.pick(
                "默认应用",
                "預設應用程式",
                "Default Apps",
                "既定のアプリ",
                "Приложения по умолчанию",
            ),
            SettingsTab::Shortcuts => locale.pick(
                "快捷键",
                "快速鍵",
                "Shortcuts",
                "ショートカット",
                "Горячие клавиши",
            ),
            SettingsTab::About => locale.pick(
                "关于与更新",
                "關於與更新",
                "About",
                "バージョン情報",
                "О программе",
            ),
        };

        let nav_item =
            |id: &'static str,
             tab: SettingsTab,
             icon: &'static str,
             label: &'static str,
             show_dot: bool| {
                let selected = active_tab == tab;
                let mut row = div()
                    .id(id)
                    .h(px(36.0))
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(rgb(if selected {
                        palette.active_bg
                    } else {
                        palette.surface_bg
                    }))
                    .hover(move |s| s.bg(rgb(palette.hover_bg)))
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_tab = tab;
                        this.show_sort_dropdown = false;
                        this.settings_scroll_handle
                            .set_offset(point(px(0.0), px(0.0)));
                        if tab == SettingsTab::Associations {
                            this.ensure_assoc_cache_loaded(cx);
                        }
                        cx.notify();
                    }));

                if compact {
                    row = row
                        .relative()
                        .justify_center()
                        .tooltip(build_tooltip(label, theme))
                        .child(svg().path(icon).size(px(16.0)).text_color(rgb(if selected {
                            palette.accent
                        } else {
                            palette.text_muted
                        })));
                    if show_dot {
                        row = row.child(
                            div()
                                .absolute()
                                .top(px(7.0))
                                .right(px(8.0))
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(palette.accent)),
                        );
                    }
                } else {
                    row =
                        row.px_3().justify_between().child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .min_w_0()
                                .flex_1()
                                .child(svg().path(icon).size(px(15.0)).flex_shrink_0().text_color(
                                    rgb(if selected {
                                        palette.accent
                                    } else {
                                        palette.text_muted
                                    }),
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(if selected {
                                            palette.accent
                                        } else {
                                            palette.text_primary
                                        }))
                                        .child(label),
                                ),
                        );
                    if show_dot {
                        row = row.child(
                            div()
                                .flex_shrink_0()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(palette.accent)),
                        );
                    }
                }
                row
            };

        let mut sidebar_header = div()
            .id("settings-sidebar-header")
            .h(px(52.0))
            .flex()
            .items_center()
            .cursor(header_cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.show_sort_dropdown = false;
                    let win_sz = window.viewport_size();
                    let window_viewport = (f32::from(win_sz.width), f32::from(win_sz.height));
                    let (cur_x, cur_y, _, _) = compute_settings_dialog_rect(
                        window_viewport,
                        this.settings_dialog_size,
                        this.settings_dialog_pos,
                    );
                    this.settings_dialog_drag = Some(SettingsDialogDrag::Move {
                        start_mouse: (f32::from(ev.position.x), f32::from(ev.position.y)),
                        start_pos: (cur_x, cur_y),
                    });
                    cx.notify();
                }),
            );
        sidebar_header = if compact {
            sidebar_header
                .justify_center()
                .child(img("app-icon.png").w(px(20.0)).h(px(20.0)).flex_shrink_0())
        } else {
            sidebar_header
                .px_4()
                .gap_2p5()
                .child(img("app-icon.png").w(px(18.0)).h(px(18.0)).flex_shrink_0())
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(locale.pick("设置", "設定", "Settings", "設定", "Настройки")),
                )
        };

        let mut sidebar = div()
            .w(px(if compact { 56.0 } else { 208.0 }))
            .flex_shrink_0()
            .h_full()
            .rounded_tl(px(11.0))
            .rounded_bl(px(11.0))
            .bg(rgb(palette.surface_bg))
            .border_r_1()
            .border_color(rgb(palette.border_color))
            .flex()
            .flex_col()
            .child(sidebar_header)
            .child(
                div()
                    .px(px(if compact { 8.0 } else { 10.0 }))
                    .py_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(nav_item(
                        "settings-tab-appearance",
                        SettingsTab::Appearance,
                        theme_icon,
                        tab_label(SettingsTab::Appearance),
                        false,
                    ))
                    .child(nav_item(
                        "settings-tab-browsing",
                        SettingsTab::Browsing,
                        "icons/play.svg",
                        tab_label(SettingsTab::Browsing),
                        false,
                    ))
                    .child(nav_item(
                        "settings-tab-assoc",
                        SettingsTab::Associations,
                        "icons/file-image.svg",
                        tab_label(SettingsTab::Associations),
                        false,
                    ))
                    .child(nav_item(
                        "settings-tab-shortcuts",
                        SettingsTab::Shortcuts,
                        "icons/keyboard.svg",
                        tab_label(SettingsTab::Shortcuts),
                        false,
                    ))
                    .child(nav_item(
                        "settings-tab-about",
                        SettingsTab::About,
                        "icons/info.svg",
                        tab_label(SettingsTab::About),
                        has_update,
                    )),
            );

        if !compact {
            sidebar = sidebar.child(
                div()
                    .mt_auto()
                    .px_4()
                    .py_3()
                    .text_xs()
                    .text_color(rgb(palette.text_muted))
                    .child(format!("ViewRS v{}", updater::CURRENT_VERSION)),
            );
        }

        let page_title = tab_label(active_tab);

        let content = div()
            .id("settings-scroll-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.settings_scroll_handle)
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.show_sort_dropdown {
                    this.show_sort_dropdown = false;
                    cx.notify();
                }
            }))
            .px(px(if compact { 16.0 } else { 24.0 }))
            .py_5()
            .flex()
            .flex_col()
            .gap_4();

        let content = match active_tab {
            SettingsTab::Appearance => self.render_settings_appearance_tab(
                content, palette, primary_fg, is_dark, theme_icon, cx,
            ),
            SettingsTab::Browsing => {
                self.render_settings_browsing_tab(content, palette, primary_fg, cx)
            }
            SettingsTab::Associations => {
                self.render_settings_assoc_tab(content, palette, primary_fg, cx)
            }
            SettingsTab::Shortcuts => self.render_settings_shortcuts_tab(content, palette),
            SettingsTab::About => {
                self.render_settings_about_tab(content, palette, primary_fg, has_update, cx)
            }
        };

        let content_area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(content)
            .child(self.render_vertical_scrollbar(
                "settings-body-scrollbar",
                SettingsScrollbarTarget::Body,
                &self.settings_scroll_handle,
                palette,
                cx,
            ));

        let mut right_pane = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded_tr(px(11.0))
            .rounded_br(px(11.0))
            .bg(rgb(palette.canvas_bg))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("settings-title-header")
                    .h(px(52.0))
                    .px_6()
                    .border_b_1()
                    .border_color(rgb(palette.border_color))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor(header_cursor)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.show_sort_dropdown = false;
                            let win_sz = window.viewport_size();
                            let window_viewport =
                                (f32::from(win_sz.width), f32::from(win_sz.height));
                            let (cur_x, cur_y, _, _) = compute_settings_dialog_rect(
                                window_viewport,
                                this.settings_dialog_size,
                                this.settings_dialog_pos,
                            );
                            this.settings_dialog_drag = Some(SettingsDialogDrag::Move {
                                start_mouse: (f32::from(ev.position.x), f32::from(ev.position.y)),
                                start_pos: (cur_x, cur_y),
                            });
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.text_primary))
                            .child(page_title),
                    )
                    .child(
                        div()
                            .id("assoc-close-btn")
                            .w(px(28.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |style| style.bg(rgb(palette.hover_bg)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_assoc_dialog(cx);
                            }))
                            .child(
                                svg()
                                    .path("icons/x.svg")
                                    .size(px(14.0))
                                    .text_color(rgb(palette.text_muted)),
                            ),
                    ),
            )
            .child(content_area);

        if self.show_sort_dropdown && active_tab == SettingsTab::Browsing {
            right_pane =
                right_pane.child(self.render_sort_dropdown_popover(compact, panel_h, palette, cx));
        }

        let grip_color = if is_dark {
            rgba(0xffffff44)
        } else {
            rgba(0x00000038)
        };
        let resize_grip = canvas(
            |_, _, _| {},
            move |bounds, _, window, _cx| {
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);
                let mut builder = PathBuilder::stroke(px(1.2));
                builder.move_to(point(px(ox + 3.5), px(oy + 10.0)));
                builder.line_to(point(px(ox + 10.0), px(oy + 3.5)));
                builder.move_to(point(px(ox + 7.0), px(oy + 10.0)));
                builder.line_to(point(px(ox + 10.0), px(oy + 7.0)));
                if let Ok(path) = builder.build() {
                    window.paint_path(path, grip_color);
                }
            },
        )
        .size_full();

        let panel = div()
            .id("assoc-dialog-panel")
            .absolute()
            .left(px(panel_x))
            .top(px(panel_y))
            .w(px(panel_w))
            .h(px(panel_h))
            .rounded_xl()
            .bg(rgb(palette.canvas_bg))
            .border_1()
            .border_color(rgb(palette.border_color))
            .overflow_hidden()
            .flex()
            .flex_row()
            .child(sidebar)
            .child(right_pane)
            .child(
                div()
                    .id("settings-resize-left")
                    .absolute()
                    .left(px(0.0))
                    .top(px(12.0))
                    .bottom(px(12.0))
                    .w(px(6.0))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: true,
                                right: false,
                                top: false,
                                bottom: false,
                            },
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-resize-right")
                    .absolute()
                    .right(px(0.0))
                    .top(px(12.0))
                    .bottom(px(12.0))
                    .w(px(6.0))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: false,
                                right: true,
                                top: false,
                                bottom: false,
                            },
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-resize-top")
                    .absolute()
                    .top(px(0.0))
                    .left(px(12.0))
                    .right(px(12.0))
                    .h(px(6.0))
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: false,
                                right: false,
                                top: true,
                                bottom: false,
                            },
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-resize-bottom")
                    .absolute()
                    .bottom(px(0.0))
                    .left(px(12.0))
                    .right(px(12.0))
                    .h(px(6.0))
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: false,
                                right: false,
                                top: false,
                                bottom: true,
                            },
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-resize-top-left")
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w(px(12.0))
                    .h(px(12.0))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: true,
                                right: false,
                                top: true,
                                bottom: false,
                            },
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-resize-top-right")
                    .absolute()
                    .right(px(0.0))
                    .top(px(0.0))
                    .w(px(12.0))
                    .h(px(12.0))
                    .cursor(CursorStyle::ResizeUpRightDownLeft)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: false,
                                right: true,
                                top: true,
                                bottom: false,
                            },
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-resize-bottom-left")
                    .absolute()
                    .left(px(0.0))
                    .bottom(px(0.0))
                    .w(px(12.0))
                    .h(px(12.0))
                    .cursor(CursorStyle::ResizeUpRightDownLeft)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: true,
                                right: false,
                                top: false,
                                bottom: true,
                            },
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .id("settings-resize-bottom-right")
                    .absolute()
                    .right(px(0.0))
                    .bottom(px(0.0))
                    .w(px(12.0))
                    .h(px(12.0))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        start_resize(
                            ResizeEdges {
                                left: false,
                                right: true,
                                top: false,
                                bottom: true,
                            },
                            cx,
                        ),
                    )
                    .child(resize_grip),
            );

        div()
            .id("assoc-dialog-backdrop")
            .absolute()
            .inset_0()
            .bg(overlay_bg)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let Some(drag) = this.settings_dialog_drag else {
                    return;
                };
                let win_sz = window.viewport_size();
                let window_viewport = (f32::from(win_sz.width), f32::from(win_sz.height));
                let mouse = (f32::from(ev.position.x), f32::from(ev.position.y));
                match drag {
                    SettingsDialogDrag::Move {
                        start_mouse,
                        start_pos,
                    } => {
                        let desired = (
                            start_pos.0 + (mouse.0 - start_mouse.0),
                            start_pos.1 + (mouse.1 - start_mouse.1),
                        );
                        let (x, y, _, _) = compute_settings_dialog_rect(
                            window_viewport,
                            this.settings_dialog_size,
                            Some(desired),
                        );
                        this.settings_dialog_pos = Some((x, y));
                        cx.notify();
                    }
                    SettingsDialogDrag::Resize {
                        edges,
                        start_mouse,
                        start_pos,
                        start_size,
                    } => {
                        let delta = (mouse.0 - start_mouse.0, mouse.1 - start_mouse.1);
                        let (new_pos, new_size) = apply_settings_dialog_resize(
                            edges,
                            start_pos,
                            start_size,
                            delta,
                            window_viewport,
                        );
                        this.settings_dialog_pos = Some(new_pos);
                        this.settings_dialog_size = new_size;
                        cx.notify();
                    }
                    SettingsDialogDrag::Scrollbar {
                        target,
                        start_mouse_y,
                        start_offset_y,
                        track_height,
                        thumb_height,
                        max_scroll,
                    } => {
                        let max_thumb_top = (track_height - thumb_height).max(0.0);
                        if max_thumb_top > 0.0 && max_scroll > 0.0 {
                            let dy = mouse.1 - start_mouse_y;
                            let scroll_delta = dy * (max_scroll / max_thumb_top);
                            let new_offset_y =
                                (start_offset_y - scroll_delta).clamp(-max_scroll, 0.0);
                            let handle = match target {
                                SettingsScrollbarTarget::Body => &this.settings_scroll_handle,
                                SettingsScrollbarTarget::AssocList => {
                                    &this.settings_assoc_scroll_handle
                                }
                            };
                            let cur_x = handle.offset().x;
                            handle.set_offset(point(cur_x, px(new_offset_y)));
                            cx.notify();
                        }
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.settings_dialog_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.settings_dialog_drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(panel)
    }

    pub(super) fn render_whats_new_dialog(
        &self,
        palette: ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = self.locale();
        let vp = window.viewport_size();
        let vw = f32::from(vp.width);
        let vh = f32::from(vp.height);
        let dialog_w = (vw - 48.0).min(660.0).max(360.0_f32.min(vw));
        let notes_max_h = (vh - 220.0).clamp(180.0, 480.0);
        let primary_fg = match self.theme {
            ThemeMode::Dark => 0x131314,
            ThemeMode::Light => 0xffffff,
        };
        let overlay_bg = match self.theme {
            ThemeMode::Dark => gpui::rgba(0x000000b0),
            ThemeMode::Light => gpui::rgba(0x00000055),
        };
        let notes = updater::current_version_changelog();
        let note_lines = updater::format_notes_for_ui(&notes);
        let mut notes_box = div()
            .id("whats-new-notes-scroll")
            .max_h(px(notes_max_h))
            .overflow_y_scroll()
            .p_4()
            .rounded_lg()
            .bg(rgb(palette.canvas_bg))
            .border_1()
            .border_color(rgb(palette.border_color))
            .flex()
            .flex_col()
            .gap_2();
        for (idx, (is_heading, text)) in note_lines.into_iter().enumerate() {
            if is_heading {
                let mut h = div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(text);
                if idx > 0 {
                    h = h.pt_1();
                }
                notes_box = notes_box.child(h);
            } else {
                notes_box = notes_box.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.text_muted))
                        .child(text),
                );
            }
        }

        let card = div()
            .id("whats-new-card")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(dialog_w))
            .rounded_xl()
            .bg(rgb(palette.surface_bg))
            .border_1()
            .border_color(rgb(palette.border_color))
            .px_6()
            .py_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.text_primary))
                            .child(match locale {
                                Locale::ZhCn | Locale::ZhTw => {
                                    format!("已更新至 v{}", updater::CURRENT_VERSION)
                                }
                                Locale::EnUs => {
                                    format!("Updated to v{}", updater::CURRENT_VERSION)
                                }
                                Locale::JaJp => {
                                    format!("v{} に更新されました", updater::CURRENT_VERSION)
                                }
                                Locale::RuRu => {
                                    format!("Обновлено до v{}", updater::CURRENT_VERSION)
                                }
                            }),
                    )
                    .child(
                        div()
                            .id("whats-new-close-btn")
                            .w(px(28.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |style| style.bg(rgb(palette.hover_bg)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_whats_new = false;
                                cx.notify();
                            }))
                            .child(
                                svg()
                                    .path("icons/x.svg")
                                    .size(px(14.0))
                                    .text_color(rgb(palette.text_muted)),
                            ),
                    ),
            )
            .child(notes_box)
            .child(
                div().flex().items_center().justify_end().pt_1().child(
                    div()
                        .id("whats-new-ok-btn")
                        .h(px(34.0))
                        .px_5()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_lg()
                        .bg(rgb(palette.accent))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(primary_fg))
                        .cursor_pointer()
                        .hover(move |style| style.opacity(0.9))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_whats_new = false;
                            cx.notify();
                        }))
                        .child(locale.pick("知道了", "知道了", "Got it", "閉じる", "Понятно")),
                ),
            );

        div()
            .id("whats-new-backdrop")
            .absolute()
            .inset_0()
            .bg(overlay_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_whats_new = false;
                    cx.notify();
                }),
            )
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ResizeEdges, SETTINGS_DIALOG_MARGIN, SETTINGS_DIALOG_MIN_H, SETTINGS_DIALOG_MIN_W,
        apply_settings_dialog_resize, compute_scrollbar_thumb, compute_settings_dialog_rect,
    };

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn dialog_rect_centers_by_default_and_clamps_bounds() {
        let (x, y, w, h) = compute_settings_dialog_rect((1280.0, 800.0), (760.0, 540.0), None);
        assert_close(w, 760.0);
        assert_close(h, 540.0);
        assert_close(x, 260.0);
        assert_close(y, 130.0);

        let (x, y, w, h) =
            compute_settings_dialog_rect((1280.0, 800.0), (100.0, 120.0), Some((-50.0, -20.0)));
        assert_close(w, SETTINGS_DIALOG_MIN_W);
        assert_close(h, SETTINGS_DIALOG_MIN_H);
        assert_close(x, SETTINGS_DIALOG_MARGIN);
        assert_close(y, SETTINGS_DIALOG_MARGIN);

        let (x, y, w, h) =
            compute_settings_dialog_rect((1280.0, 800.0), (2000.0, 2000.0), Some((999.0, 999.0)));
        assert_close(w, 1280.0 - 2.0 * SETTINGS_DIALOG_MARGIN);
        assert_close(h, 800.0 - 2.0 * SETTINGS_DIALOG_MARGIN);
        assert_close(x, SETTINGS_DIALOG_MARGIN);
        assert_close(y, SETTINGS_DIALOG_MARGIN);

        let (x, y, w, h) =
            compute_settings_dialog_rect((1280.0, 800.0), (760.0, 540.0), Some((900.0, 600.0)));
        assert_close(x, 1280.0 - 760.0 - SETTINGS_DIALOG_MARGIN);
        assert_close(y, 800.0 - 540.0 - SETTINGS_DIALOG_MARGIN);
        assert_close(w, 760.0);
        assert_close(h, 540.0);
    }

    #[test]
    fn dialog_rect_handles_small_viewports() {
        let (x, y, w, h) = compute_settings_dialog_rect((400.0, 300.0), (760.0, 540.0), None);
        assert_close(w, 400.0 - 2.0 * SETTINGS_DIALOG_MARGIN);
        assert_close(h, 300.0 - 2.0 * SETTINGS_DIALOG_MARGIN);
        assert_close(x, SETTINGS_DIALOG_MARGIN);
        assert_close(y, SETTINGS_DIALOG_MARGIN);

        let (x, y, w, h) = compute_settings_dialog_rect((20.0, 16.0), (760.0, 540.0), None);
        assert_close(x, 0.0);
        assert_close(y, 0.0);
        assert_close(w, 20.0);
        assert_close(h, 16.0);
    }

    #[test]
    fn resize_keeps_opposite_edge_pinned_across_all_edges_and_corners() {
        let vp = (1280.0, 800.0);
        let start_pos = (260.0, 130.0);
        let start_size = (760.0, 540.0);
        let start_right = start_pos.0 + start_size.0;
        let start_bottom = start_pos.1 + start_size.1;

        // Left edge shrinks below minimum -> right edge stays pinned
        let ((x, y), (w, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: true,
                right: false,
                top: false,
                bottom: false,
            },
            start_pos,
            start_size,
            (500.0, 0.0),
            vp,
        );
        assert_close(w, SETTINGS_DIALOG_MIN_W);
        assert_close(h, start_size.1);
        assert_close(x + w, start_right);
        assert_close(y, start_pos.1);

        // Left edge expands past left margin -> clamped to margin, right pinned
        let ((x, _), (w, _)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: true,
                right: false,
                top: false,
                bottom: false,
            },
            start_pos,
            start_size,
            (-500.0, 0.0),
            vp,
        );
        assert_close(x, SETTINGS_DIALOG_MARGIN);
        assert_close(x + w, start_right);

        // Right edge clamps to both min and viewport margin, left pinned
        let ((x, _), (w, _)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: true,
                top: false,
                bottom: false,
            },
            start_pos,
            start_size,
            (-500.0, 0.0),
            vp,
        );
        assert_close(x, start_pos.0);
        assert_close(w, SETTINGS_DIALOG_MIN_W);

        let ((x, _), (w, _)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: true,
                top: false,
                bottom: false,
            },
            start_pos,
            start_size,
            (500.0, 0.0),
            vp,
        );
        assert_close(x, start_pos.0);
        assert_close(x + w, vp.0 - SETTINGS_DIALOG_MARGIN);

        // Top edge clamps to min and margin, bottom pinned
        let ((_, y), (_, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: false,
                top: true,
                bottom: false,
            },
            start_pos,
            start_size,
            (0.0, 400.0),
            vp,
        );
        assert_close(h, SETTINGS_DIALOG_MIN_H);
        assert_close(y + h, start_bottom);

        let ((_, y), (_, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: false,
                top: true,
                bottom: false,
            },
            start_pos,
            start_size,
            (0.0, -400.0),
            vp,
        );
        assert_close(y, SETTINGS_DIALOG_MARGIN);
        assert_close(y + h, start_bottom);

        // Bottom edge clamps to min and margin, top pinned
        let ((_, y), (_, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: false,
                top: false,
                bottom: true,
            },
            start_pos,
            start_size,
            (0.0, -400.0),
            vp,
        );
        assert_close(y, start_pos.1);
        assert_close(h, SETTINGS_DIALOG_MIN_H);

        let ((_, y), (_, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: false,
                top: false,
                bottom: true,
            },
            start_pos,
            start_size,
            (0.0, 400.0),
            vp,
        );
        assert_close(y, start_pos.1);
        assert_close(y + h, vp.1 - SETTINGS_DIALOG_MARGIN);

        // All 4 corners adjust both axes simultaneously while pinning opposite corner
        let ((x, y), (w, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: true,
                right: false,
                top: true,
                bottom: false,
            },
            start_pos,
            start_size,
            (-40.0, -20.0),
            vp,
        );
        assert_close(x, 220.0);
        assert_close(y, 110.0);
        assert_close(x + w, start_right);
        assert_close(y + h, start_bottom);

        let ((x, y), (w, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: true,
                top: true,
                bottom: false,
            },
            start_pos,
            start_size,
            (30.0, 25.0),
            vp,
        );
        assert_close(x, start_pos.0);
        assert_close(w, start_size.0 + 30.0);
        assert_close(y, start_pos.1 + 25.0);
        assert_close(y + h, start_bottom);

        let ((x, y), (w, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: true,
                right: false,
                top: false,
                bottom: true,
            },
            start_pos,
            start_size,
            (20.0, 35.0),
            vp,
        );
        assert_close(x, start_pos.0 + 20.0);
        assert_close(x + w, start_right);
        assert_close(y, start_pos.1);
        assert_close(h, start_size.1 + 35.0);

        let ((x, y), (w, h)) = apply_settings_dialog_resize(
            ResizeEdges {
                left: false,
                right: true,
                top: false,
                bottom: true,
            },
            start_pos,
            start_size,
            (50.0, 60.0),
            vp,
        );
        assert_close(x, start_pos.0);
        assert_close(y, start_pos.1);
        assert_close(w, start_size.0 + 50.0);
        assert_close(h, start_size.1 + 60.0);
    }

    #[test]
    fn scrollbar_thumb_handles_edge_cases() {
        assert_eq!(compute_scrollbar_thumb(200.0, 200.0, 0.0, 0.0), None);
        assert_eq!(compute_scrollbar_thumb(200.0, 200.0, 0.5, 0.0), None);
        assert_eq!(compute_scrollbar_thumb(1.0, 200.0, 100.0, 0.0), None);
        assert_eq!(compute_scrollbar_thumb(200.0, 1.0, 100.0, 0.0), None);

        let (top, h) = compute_scrollbar_thumb(400.0, 400.0, 400.0, 0.0).unwrap_or((-1.0, -1.0));
        assert_close(h, 200.0);
        assert_close(top, 0.0);

        let (top, h) = compute_scrollbar_thumb(400.0, 400.0, 400.0, 200.0).unwrap_or((-1.0, -1.0));
        assert_close(h, 200.0);
        assert_close(top, 100.0);

        let (top, h) = compute_scrollbar_thumb(400.0, 400.0, 400.0, 999.0).unwrap_or((-1.0, -1.0));
        assert_close(h, 200.0);
        assert_close(top, 200.0);

        // Very large content enforces minimum thumb height
        let (top, h) =
            compute_scrollbar_thumb(200.0, 200.0, 10_000.0, -50.0).unwrap_or((-1.0, -1.0));
        assert_close(h, 28.0);
        assert_close(top, 0.0);

        // Track shorter than minimum thumb height clamps thumb to track height
        let (top, h) = compute_scrollbar_thumb(20.0, 20.0, 1000.0, 500.0).unwrap_or((-1.0, -1.0));
        assert_close(h, 20.0);
        assert_close(top, 0.0);
    }
}
