//! 文件删除确认、原位重命名弹窗与中文 IME 文本输入支持。

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use arboard::Clipboard;
use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, UTF16Selection, Window, canvas as gpui_canvas, div, px,
    rgb, svg,
};

use super::ViewRsApp;
use super::theme::{ThemeMode, ThemePalette};
use crate::i18n::Locale;

impl ViewRsApp {
    pub(super) fn trash_current(&mut self, cx: &mut Context<Self>) {
        self.mark_active();
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };
        self.delete_target_path = Some(path);
        self.show_trash_confirm = true;
        cx.notify();
    }

    pub(super) fn close_trash_confirm(&mut self, cx: &mut Context<Self>) {
        self.show_trash_confirm = false;
        self.delete_target_path = None;
        cx.notify();
    }

    pub(super) fn confirm_trash_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_trash_confirm = false;
        self.mark_active();
        let Some(path) = self.delete_target_path.take() else {
            cx.notify();
            return;
        };
        let locale = self.locale();
        if !path.exists() {
            self.show_toast(
                locale.pick(
                    "文件已不存在，无法移入回收站",
                    "檔案已不存在，無法移至資源回收筒",
                    "The file no longer exists",
                    "ファイルが見つかりません",
                    "Файл не найден, удалить в корзину нельзя",
                ),
                true,
                cx,
            );
            cx.notify();
            return;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_else(|| locale.pick("图片", "圖片", "image", "画像", "изображение"))
            .to_owned();

        match trash::delete(&path) {
            Ok(()) => {
                let scan_was_in_flight = self.scan_in_flight;
                self.scan_generation = self.scan_generation.wrapping_add(1);
                self.scan_in_flight = false;
                self.load_generation = self.load_generation.wrapping_add(1);
                self.full_res_loading_gen = None;
                self.cache.invalidate_path(&path);
                self.thumbs.invalidate_path(&path);
                let was_current = self.files.get(self.current_index) == Some(&path)
                    || self.displayed_path.as_deref() == Some(path.as_path());
                if let Some(idx) = self.files.iter().position(|p| p == &path) {
                    self.files.remove(idx);
                    shift_selection_after_removal(&mut self.export_selected, idx);
                    shift_selection_after_removal(&mut self.print_selected, idx);
                    if idx < self.current_index {
                        self.current_index -= 1;
                    } else if idx == self.current_index && self.current_index >= self.files.len() {
                        self.current_index = self.files.len().saturating_sub(1);
                    }
                }
                if self.files.is_empty() {
                    if self.slideshow_active {
                        self.stop_slideshow(window, cx, false);
                    }
                    self.current_index = 0;
                    self.rotation_turns = 0;
                    self.load_generation = self.load_generation.wrapping_add(1);
                    self.full_res_loading_gen = None;
                    self.displayed_path = None;
                    self.upgraded_from_proxy = None;
                    self.loading_preview = None;
                    let old = self.current_image.take();
                    self.drop_current_texture_if_replaced(old, None, cx);
                    self.metadata = None;
                    self.zoom_anim = None;
                    self.anim_generation = self.anim_generation.wrapping_add(1);
                    self.anim_frame_idx = 0;
                    self.transition_pending = false;
                    self.transition_start = None;
                    self.clear_transition_prev(cx);
                    self.flush_evicted_textures(cx);
                    self.on_image_changed_for_ocr(cx);
                } else {
                    if self.files.len() <= 1 && self.slideshow_active {
                        self.stop_slideshow(window, cx, false);
                    }
                    if self.current_index >= self.files.len() {
                        self.current_index = self.files.len() - 1;
                    }
                    if was_current {
                        self.rotation_turns = 0;
                        self.load_current_image(true, None, cx);
                    }
                }
                if scan_was_in_flight && self.files.is_empty() {
                    let parent = path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .to_path_buf();
                    self.rescan_directory_async(window, cx, parent);
                }
                let msg = match locale {
                    Locale::ZhCn => format!("已移入回收站：{name}"),
                    Locale::ZhTw => format!("已移至資源回收筒：{name}"),
                    Locale::EnUs => format!("Moved to Trash: {name}"),
                    Locale::JaJp => format!("ゴミ箱へ移動しました：{name}"),
                    Locale::RuRu => format!("Перемещено в корзину: {name}"),
                };
                self.show_toast(msg, false, cx);
            }
            Err(err) => {
                let msg = match locale {
                    Locale::ZhCn => format!("移入回收站失败：{err}"),
                    Locale::ZhTw => format!("移至資源回收筒失敗：{err}"),
                    Locale::EnUs => format!("Failed to move to Trash: {err}"),
                    Locale::JaJp => format!("ゴミ箱への移動に失敗：{err}"),
                    Locale::RuRu => format!("Не удалось переместить в корзину: {err}"),
                };
                self.show_toast(msg, true, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn open_rename_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        self.rename_target_path = Some(path);
        self.mark_active();
        self.show_trash_confirm = false;
        self.show_assoc_dialog = false;
        self.show_print_dialog = false;
        self.show_export_dialog = false;
        self.show_editor_dialog = false;
        self.show_whats_new = false;
        self.rename_cursor = stem.len();
        self.rename_stem = stem;
        self.rename_ext = ext;
        self.rename_select_all = true;
        self.rename_marked_range = None;
        self.rename_error = None;
        self.show_rename_dialog = true;
        window.focus(&self.rename_focus, cx);
        cx.notify();
    }

    pub(super) fn close_rename_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_rename_dialog = false;
        self.rename_target_path = None;
        self.rename_marked_range = None;
        self.rename_error = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn confirm_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old_path) = self.rename_target_path.clone() else {
            self.close_rename_dialog(window, cx);
            return;
        };
        let locale = self.locale();
        if !old_path.exists() {
            self.close_rename_dialog(window, cx);
            self.show_toast(
                locale.pick(
                    "原文件已不存在，无法重命名",
                    "原始檔案已不存在，無法重新命名",
                    "The source file no longer exists",
                    "元のファイルが見つかりません",
                    "Исходный файл не найден, переименование невозможно",
                ),
                true,
                cx,
            );
            return;
        }
        let trimmed = self.rename_stem.trim();
        if trimmed.is_empty() {
            self.rename_error = Some(
                locale
                    .pick(
                        "文件名不能为空",
                        "檔案名稱不能為空",
                        "File name cannot be empty",
                        "ファイル名を入力してください",
                        "Имя файла не может быть пустым",
                    )
                    .to_owned(),
            );
            cx.notify();
            return;
        }
        if trimmed.chars().any(|c| {
            matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        }) || trimmed.ends_with('.')
        {
            self.rename_error = Some(
                locale
                    .pick(
                        "文件名包含非法字符，或不能以 \".\" 结尾",
                        "檔案名稱包含無效字元，或不能以 \".\" 結尾",
                        "File name contains invalid characters or ends with \".\"",
                        "無効な文字が含まれているか、\".\" で終わっています",
                        "Имя содержит недопустимые символы или оканчивается на \".\"",
                    )
                    .to_owned(),
            );
            cx.notify();
            return;
        }
        let parent = old_path.parent().unwrap_or_else(|| Path::new("."));
        let new_file_name = format!("{trimmed}{}", self.rename_ext);
        let new_path = parent.join(&new_file_name);
        if new_path == old_path {
            self.close_rename_dialog(window, cx);
            return;
        }
        if new_path.exists() {
            let same_entry = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    match (std::fs::metadata(&old_path), std::fs::metadata(&new_path)) {
                        (Ok(old_meta), Ok(new_meta)) => {
                            old_meta.dev() == new_meta.dev() && old_meta.ino() == new_meta.ino()
                        }
                        _ => false,
                    }
                }
                #[cfg(not(unix))]
                {
                    old_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|old_n| old_n.eq_ignore_ascii_case(&new_file_name))
                }
            };
            if !same_entry {
                self.rename_error = Some(
                    locale
                        .pick(
                            "当前目录已存在同名文件",
                            "目前資料夾已存在同名檔案",
                            "A file with this name already exists",
                            "同じ名前のファイルが既に存在します",
                            "Файл с таким именем уже существует",
                        )
                        .to_owned(),
                );
                cx.notify();
                return;
            }
        }
        if let Err(err) = std::fs::rename(&old_path, &new_path) {
            self.rename_error = Some(match locale {
                Locale::ZhCn => format!("重命名失败：{err}"),
                Locale::ZhTw => format!("重新命名失敗：{err}"),
                Locale::EnUs => format!("Rename failed: {err}"),
                Locale::JaJp => format!("名前変更に失敗：{err}"),
                Locale::RuRu => format!("Не удалось переименовать: {err}"),
            });
            cx.notify();
            return;
        }

        let scan_was_in_flight = self.scan_in_flight;
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.scan_in_flight = false;
        self.load_generation = self.load_generation.wrapping_add(1);
        self.full_res_loading_gen = None;
        let was_displayed = self.displayed_path.as_deref() == Some(old_path.as_path());
        if let Some(idx) = self.files.iter().position(|p| p == &old_path) {
            self.files[idx] = new_path.clone();
        }
        if was_displayed {
            if let Some(cur_img) = self.current_image.as_ref().cloned() {
                self.cache
                    .insert_rotated(new_path.clone(), self.rotation_turns % 4, cur_img);
            }
            if let Some(thumb) = self.thumbs.get(&old_path) {
                self.thumbs.insert(new_path.clone(), thumb);
            }
            self.displayed_path = Some(new_path.clone());
            if let Some(meta) = self.metadata.as_mut() {
                meta.file_name = new_file_name.clone();
            }
        }
        self.cache.invalidate_path(&old_path);
        self.thumbs.invalidate_path(&old_path);
        self.close_rename_dialog(window, cx);
        if scan_was_in_flight {
            self.rescan_directory_async(window, cx, new_path.clone());
        }
        if self.displayed_path.as_deref() != Some(new_path.as_path())
            && self.files.get(self.current_index) == Some(&new_path)
        {
            self.load_current_image(true, None, cx);
        }
        let msg = match locale {
            Locale::ZhCn => format!("已重命名为：{new_file_name}"),
            Locale::ZhTw => format!("已重新命名為：{new_file_name}"),
            Locale::EnUs => format!("Renamed to: {new_file_name}"),
            Locale::JaJp => format!("名前を変更しました：{new_file_name}"),
            Locale::RuRu => format!("Переименовано в: {new_file_name}"),
        };
        self.show_toast(msg, false, cx);
    }

    fn on_rename_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.show_rename_dialog {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let cmd_or_ctrl = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        if key == "escape" {
            cx.stop_propagation();
            self.close_rename_dialog(window, cx);
            return;
        }
        if key == "enter" {
            cx.stop_propagation();
            if self.rename_marked_range.is_none() {
                self.confirm_rename(window, cx);
            }
            return;
        }
        if cmd_or_ctrl && key.eq_ignore_ascii_case("a") {
            cx.stop_propagation();
            self.rename_select_all = true;
            self.rename_cursor = self.rename_stem.len();
            cx.notify();
            return;
        }
        if cmd_or_ctrl && key.eq_ignore_ascii_case("c") {
            cx.stop_propagation();
            if let Ok(mut cb) = Clipboard::new() {
                let _ = cb.set_text(self.rename_stem.clone());
            }
            return;
        }
        if cmd_or_ctrl && key.eq_ignore_ascii_case("x") {
            cx.stop_propagation();
            if let Ok(mut cb) = Clipboard::new() {
                let _ = cb.set_text(self.rename_stem.clone());
            }
            self.rename_stem.clear();
            self.rename_cursor = 0;
            self.rename_select_all = false;
            self.rename_error = None;
            cx.notify();
            return;
        }
        if cmd_or_ctrl && key.eq_ignore_ascii_case("v") {
            cx.stop_propagation();
            if let Ok(mut cb) = Clipboard::new()
                && let Ok(text) = cb.get_text()
            {
                let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                if !clean.is_empty() {
                    self.rename_insert_text(&clean);
                    cx.notify();
                }
            }
            return;
        }
        if self.rename_marked_range.is_some() {
            return;
        }
        // macOS 常见编辑快捷键：Cmd+Left / Cmd+Right 跳转行首尾，Cmd+Backspace 删至行首。
        if cfg!(target_os = "macos") && mods.platform {
            match key {
                "left" => {
                    cx.stop_propagation();
                    self.rename_select_all = false;
                    self.rename_cursor = 0;
                    cx.notify();
                    return;
                }
                "right" => {
                    cx.stop_propagation();
                    self.rename_select_all = false;
                    self.rename_cursor = self.rename_stem.len();
                    cx.notify();
                    return;
                }
                "backspace" => {
                    cx.stop_propagation();
                    if self.rename_select_all {
                        self.rename_stem.clear();
                        self.rename_cursor = 0;
                        self.rename_select_all = false;
                    } else if self.rename_cursor > 0 {
                        self.rename_stem.drain(0..self.rename_cursor);
                        self.rename_cursor = 0;
                    }
                    self.rename_error = None;
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        match key {
            "backspace" => {
                cx.stop_propagation();
                if self.rename_select_all {
                    self.rename_stem.clear();
                    self.rename_cursor = 0;
                    self.rename_select_all = false;
                } else if self.rename_cursor > 0 {
                    let prev = prev_char_boundary(&self.rename_stem, self.rename_cursor);
                    self.rename_stem.drain(prev..self.rename_cursor);
                    self.rename_cursor = prev;
                }
                self.rename_error = None;
                cx.notify();
            }
            "delete" => {
                cx.stop_propagation();
                if self.rename_select_all {
                    self.rename_stem.clear();
                    self.rename_cursor = 0;
                    self.rename_select_all = false;
                } else if self.rename_cursor < self.rename_stem.len() {
                    let next = next_char_boundary(&self.rename_stem, self.rename_cursor);
                    self.rename_stem.drain(self.rename_cursor..next);
                }
                self.rename_error = None;
                cx.notify();
            }
            "left" => {
                cx.stop_propagation();
                if self.rename_select_all {
                    self.rename_select_all = false;
                    self.rename_cursor = 0;
                } else {
                    self.rename_cursor = prev_char_boundary(&self.rename_stem, self.rename_cursor);
                }
                cx.notify();
            }
            "right" => {
                cx.stop_propagation();
                if self.rename_select_all {
                    self.rename_select_all = false;
                    self.rename_cursor = self.rename_stem.len();
                } else {
                    self.rename_cursor = next_char_boundary(&self.rename_stem, self.rename_cursor);
                }
                cx.notify();
            }
            "home" => {
                cx.stop_propagation();
                self.rename_select_all = false;
                self.rename_cursor = 0;
                cx.notify();
            }
            "end" => {
                cx.stop_propagation();
                self.rename_select_all = false;
                self.rename_cursor = self.rename_stem.len();
                cx.notify();
            }
            _ => {}
        }
    }

    fn rename_insert_text(&mut self, text: &str) {
        if self.rename_select_all {
            self.rename_stem.clear();
            self.rename_cursor = 0;
            self.rename_select_all = false;
        }
        let pos = self.rename_cursor.min(self.rename_stem.len());
        self.rename_stem.insert_str(pos, text);
        self.rename_cursor = pos + text.len();
        self.rename_error = None;
    }

    pub(super) fn render_trash_confirm_dialog(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let locale = self.locale();
        let overlay_bg = match self.theme {
            ThemeMode::Dark => gpui::rgba(0x000000b0),
            ThemeMode::Light => gpui::rgba(0x00000055),
        };
        let file_name = self
            .delete_target_path
            .as_ref()
            .or_else(|| self.files.get(self.current_index))
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or_else(|| {
                locale.pick(
                    "当前图片",
                    "目前圖片",
                    "this image",
                    "この画像",
                    "это изображение",
                )
            })
            .to_owned();
        let confirm_prompt = match locale {
            Locale::ZhCn => format!("将「{file_name}」移入回收站？"),
            Locale::ZhTw => format!("將「{file_name}」移至資源回收筒？"),
            Locale::EnUs => format!("Move \"{file_name}\" to Trash?"),
            Locale::JaJp => format!("「{file_name}」をゴミ箱へ移動しますか？"),
            Locale::RuRu => format!("Переместить «{file_name}» в корзину?"),
        };

        div()
            .id("trash-confirm-backdrop")
            .absolute()
            .inset_0()
            .bg(overlay_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("trash-confirm-panel")
                    .w(px(400.0))
                    .rounded_xl()
                    .bg(rgb(palette.surface_bg))
                    .border_1()
                    .border_color(rgb(palette.border_color))
                    .px_6()
                    .py_5()
                    .flex()
                    .flex_col()
                    .gap_4()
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
                                    .child(locale.pick(
                                        "移入回收站",
                                        "移至資源回收筒",
                                        "Move to Trash",
                                        "ゴミ箱へ移動",
                                        "Удалить в корзину",
                                    )),
                            )
                            .child(
                                div()
                                    .id("trash-confirm-close")
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_trash_confirm(cx);
                                    }))
                                    .child(
                                        svg()
                                            .path("icons/x.svg")
                                            .size(px(14.0))
                                            .text_color(rgb(palette.text_muted)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.text_primary))
                            .child(confirm_prompt),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("trash-confirm-cancel")
                                    .h(px(34.0))
                                    .px_4()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(rgb(palette.border_color))
                                    .bg(rgb(palette.canvas_bg))
                                    .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(palette.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_trash_confirm(cx);
                                    }))
                                    .child(locale.pick(
                                        "取消",
                                        "取消",
                                        "Cancel",
                                        "キャンセル",
                                        "Отмена",
                                    )),
                            )
                            .child(
                                div()
                                    .id("trash-confirm-ok")
                                    .h(px(34.0))
                                    .px_4()
                                    .rounded_lg()
                                    .bg(rgb(0xd93025))
                                    .hover(move |s| s.opacity(0.9))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0xffffff))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.confirm_trash_current(w, cx);
                                    }))
                                    .child(locale.pick(
                                        "移入回收站",
                                        "移至資源回收筒",
                                        "Move to Trash",
                                        "ゴミ箱へ移動",
                                        "Удалить в корзину",
                                    )),
                            ),
                    ),
            )
    }

    pub(super) fn render_rename_dialog(
        &self,
        palette: ThemePalette,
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
        let focus = self.rename_focus.clone();
        let entity = cx.entity();
        let cursor = self.rename_cursor.min(self.rename_stem.len());
        let before = self.rename_stem[..cursor].to_owned();
        let after = self.rename_stem[cursor..].to_owned();
        let select_all = self.rename_select_all && !self.rename_stem.is_empty();

        let text_display = if select_all {
            div().flex().items_center().min_w_0().child(
                div()
                    .px(px(2.0))
                    .rounded(px(3.0))
                    .bg(rgb(palette.active_bg))
                    .text_xs()
                    .text_color(rgb(palette.accent))
                    .child(self.rename_stem.clone()),
            )
        } else {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.text_primary))
                        .child(before),
                )
                .child(div().w(px(1.5)).h(px(15.0)).bg(rgb(palette.accent)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.text_primary))
                        .child(after),
                )
        };

        let input_box = div()
            .id("rename-input-box")
            .track_focus(&self.rename_focus)
            .on_key_down(cx.listener(Self::on_rename_key_down))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(36.0))
            .px_3()
            .rounded_lg()
            .bg(rgb(palette.canvas_bg))
            .border_1()
            .border_color(rgb(palette.accent))
            .flex()
            .items_center()
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    this.rename_select_all = false;
                    this.rename_cursor = this.rename_stem.len();
                    w.focus(&this.rename_focus, cx);
                    cx.notify();
                }),
            )
            .child(text_display)
            .child(
                gpui_canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .inset_0(),
            );

        let mut panel = div()
            .id("rename-dialog-panel")
            .w(px(460.0))
            .rounded_xl()
            .bg(rgb(palette.surface_bg))
            .border_1()
            .border_color(rgb(palette.border_color))
            .px_6()
            .py_5()
            .flex()
            .flex_col()
            .gap_3p5()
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
                            .child(locale.pick(
                                "重命名",
                                "重新命名",
                                "Rename",
                                "名前を変更",
                                "Переименовать",
                            )),
                    )
                    .child(
                        div()
                            .id("rename-close-btn")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.hover_bg)))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.close_rename_dialog(w, cx);
                            }))
                            .child(
                                svg()
                                    .path("icons/x.svg")
                                    .size(px(14.0))
                                    .text_color(rgb(palette.text_muted)),
                            ),
                    ),
            )
            .child(
                div().flex().items_center().gap_2().child(input_box).child(
                    div()
                        .h(px(36.0))
                        .px_3()
                        .rounded_lg()
                        .bg(rgb(palette.canvas_bg))
                        .border_1()
                        .border_color(rgb(palette.border_color))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_muted))
                        .child(self.rename_ext.clone()),
                ),
            );

        if let Some(ref err) = self.rename_error {
            panel = panel.child(div().text_xs().text_color(rgb(0xf28b82)).child(err.clone()));
        }

        panel = panel.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    div()
                        .id("rename-cancel-btn")
                        .h(px(34.0))
                        .px_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette.border_color))
                        .bg(rgb(palette.canvas_bg))
                        .hover(move |s| s.bg(rgb(palette.hover_bg)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(rgb(palette.text_primary))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.close_rename_dialog(w, cx);
                        }))
                        .child(locale.pick("取消", "取消", "Cancel", "キャンセル", "Отмена")),
                )
                .child(
                    div()
                        .id("rename-confirm-btn")
                        .h(px(34.0))
                        .px_5()
                        .rounded_lg()
                        .bg(rgb(palette.accent))
                        .hover(move |s| s.opacity(0.9))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(primary_fg))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.confirm_rename(w, cx);
                        }))
                        .child(locale.pick("确定", "確定", "OK", "確定", "ОК")),
                ),
        );

        div()
            .id("rename-dialog-backdrop")
            .absolute()
            .inset_0()
            .bg(overlay_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(panel)
    }
}

/// 列表移除某个下标后，同步重映射打印/导出选择集合：丢弃该下标，其后的下标全部前移一位。
fn shift_selection_after_removal(selected: &mut BTreeSet<usize>, removed_idx: usize) {
    *selected = selected
        .iter()
        .copied()
        .filter(|&idx| idx != removed_idx)
        .map(|idx| if idx > removed_idx { idx - 1 } else { idx })
        .collect();
}

fn prev_char_boundary(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    s[..clamped]
        .char_indices()
        .next_back()
        .map_or(0, |(idx, _)| idx)
}

fn next_char_boundary(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    s[clamped..]
        .chars()
        .next()
        .map_or(s.len(), |ch| clamped + ch.len_utf8())
}

fn utf8_to_utf16_offset(s: &str, utf8_idx: usize) -> usize {
    s[..utf8_idx.min(s.len())].encode_utf16().count()
}

fn utf16_to_utf8_offset(s: &str, utf16_idx: usize) -> usize {
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if u16_pos >= utf16_idx {
            return byte_idx;
        }
        u16_pos += ch.len_utf16();
    }
    s.len()
}

impl EntityInputHandler for ViewRsApp {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let start = utf16_to_utf8_offset(&self.rename_stem, range.start);
        let end = utf16_to_utf8_offset(&self.rename_stem, range.end);
        let clamped_start = start.min(end);
        let clamped_end = end.max(start);
        *adjusted_range = Some(
            utf8_to_utf16_offset(&self.rename_stem, clamped_start)
                ..utf8_to_utf16_offset(&self.rename_stem, clamped_end),
        );
        Some(self.rename_stem[clamped_start..clamped_end].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if self.rename_select_all {
            Some(UTF16Selection {
                range: 0..self.rename_stem.encode_utf16().count(),
                reversed: false,
            })
        } else {
            let pos = utf8_to_utf16_offset(&self.rename_stem, self.rename_cursor);
            Some(UTF16Selection {
                range: pos..pos,
                reversed: false,
            })
        }
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.rename_marked_range.as_ref().map(|r| {
            utf8_to_utf16_offset(&self.rename_stem, r.start)
                ..utf8_to_utf16_offset(&self.rename_stem, r.end)
        })
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.rename_marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.show_rename_dialog {
            return;
        }
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        let replace_range = if let Some(r) = range_utf16 {
            let s = utf16_to_utf8_offset(&self.rename_stem, r.start);
            let e = utf16_to_utf8_offset(&self.rename_stem, r.end);
            s.min(e)..s.max(e)
        } else if let Some(marked) = self.rename_marked_range.take() {
            marked
        } else if self.rename_select_all {
            self.rename_select_all = false;
            0..self.rename_stem.len()
        } else {
            let pos = self.rename_cursor.min(self.rename_stem.len());
            pos..pos
        };
        let start = replace_range.start.min(self.rename_stem.len());
        let end = replace_range.end.min(self.rename_stem.len()).max(start);
        self.rename_stem.replace_range(start..end, &clean);
        self.rename_cursor = start + clean.len();
        self.rename_marked_range = None;
        self.rename_select_all = false;
        self.rename_error = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.show_rename_dialog {
            return;
        }
        let clean: String = new_text.chars().filter(|c| !c.is_control()).collect();
        let replace_range = if let Some(r) = range_utf16 {
            let s = utf16_to_utf8_offset(&self.rename_stem, r.start);
            let e = utf16_to_utf8_offset(&self.rename_stem, r.end);
            s.min(e)..s.max(e)
        } else if let Some(marked) = self.rename_marked_range.take() {
            marked
        } else if self.rename_select_all {
            self.rename_select_all = false;
            0..self.rename_stem.len()
        } else {
            let pos = self.rename_cursor.min(self.rename_stem.len());
            pos..pos
        };
        let start = replace_range.start.min(self.rename_stem.len());
        let end = replace_range.end.min(self.rename_stem.len()).max(start);
        self.rename_stem.replace_range(start..end, &clean);
        if clean.is_empty() {
            self.rename_marked_range = None;
            self.rename_cursor = start;
        } else {
            self.rename_marked_range = Some(start..(start + clean.len()));
            self.rename_cursor = match new_selected_range_utf16 {
                Some(sel) => start + utf16_to_utf8_offset(&clean, sel.end),
                None => start + clean.len(),
            };
        }
        self.rename_select_all = false;
        self.rename_error = None;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.rename_stem.encode_utf16().count())
    }
}
