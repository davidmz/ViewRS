//! 轻量图片编辑（裁剪、旋转、翻转、调色、快速保存）弹窗与交互。

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use arboard::{Clipboard, ImageData};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, RenderImage, StatefulInteractiveElement, Styled, Window, div,
    img, px, rgb, svg,
};

use super::ViewRsApp;
use super::theme::{CropDragMode, ThemeMode, ThemePalette};
use super::widgets::{editor_stepper_row, option_chip};
use crate::decoder::{self, Rotation};
use crate::editor::{
    self, CropAspect, CropRect, EditAdjustments, ExportFormat, ExportSettings, ResizePreset,
};
use crate::i18n::Locale;

impl ViewRsApp {
    fn scaled_editor_preview_base(base: &Arc<image::RgbaImage>) -> Arc<image::RgbaImage> {
        const MAX_EDGE: u32 = 900;
        if base.width().max(base.height()) > MAX_EDGE {
            let (tw, th) =
                ResizePreset::MaxEdge(MAX_EDGE).target_dimensions(base.width(), base.height());
            Arc::new(image::imageops::resize(
                base.as_ref(),
                tw,
                th,
                image::imageops::FilterType::Triangle,
            ))
        } else {
            Arc::clone(base)
        }
    }

    fn install_editor_source(
        &mut self,
        source_path: Option<PathBuf>,
        base_rgba: Arc<image::RgbaImage>,
        preview_base: Arc<image::RgbaImage>,
        preview: Arc<RenderImage>,
        cx: &mut Context<Self>,
    ) {
        self.editor_edits = EditAdjustments::default();
        if let Some(old) = self.editor_preview.replace(preview) {
            cx.drop_image(old, None);
        }
        self.editor_base_rgba = Some(base_rgba);
        self.editor_preview_base = Some(preview_base);
        self.editor_source_path = source_path;
        self.editor_crop_drag = None;
        self.editor_saving = false;
        self.editor_session_gen = self.editor_session_gen.wrapping_add(1);
        self.show_editor_dialog = true;
        cx.notify();
    }

    pub(super) fn open_editor_dialog(&mut self, cx: &mut Context<Self>) {
        self.mark_active();
        let source_path = self.files.get(self.current_index).cloned();
        let Some(path) = source_path.clone() else {
            let locale = self.locale();
            self.show_toast(
                locale.pick(
                    "暂无可编辑的图片",
                    "暫無可編輯的圖片",
                    "No image to edit",
                    "編集できる画像がありません",
                    "Нет изображения для редактирования",
                ),
                true,
                cx,
            );
            return;
        };
        let turns = self.rotation_turns % 4;
        let displayed_full = if self.displayed_path.as_deref() == Some(path.as_path()) {
            self.current_image.clone().filter(|image| !image.is_proxy)
        } else {
            None
        };
        let small_displayed_full = displayed_full
            .as_ref()
            .is_some_and(|image| u64::from(image.width) * u64::from(image.height) <= 4_000_000);
        if small_displayed_full && let Some(image) = displayed_full.as_ref() {
            let base_rgba = Arc::new(image.to_rgba_image());
            let preview_base = Self::scaled_editor_preview_base(&base_rgba);
            let preview =
                editor::build_editor_preview(&preview_base, &EditAdjustments::default(), 900);
            self.install_editor_source(source_path, base_rgba, preview_base, preview, cx);
            return;
        }

        let request_load_gen = self.load_generation;
        self.editor_session_gen = self.editor_session_gen.wrapping_add(1);
        let session_gen = self.editor_session_gen;
        self.editor_base_rgba = None;
        self.editor_preview_base = None;
        self.editor_source_path = None;
        self.editor_crop_drag = None;
        self.editor_saving = false;
        self.show_editor_dialog = true;
        let locale = self.locale();
        self.show_toast(
            locale.pick(
                "正在加载原图…",
                "正在載入原圖…",
                "Loading full-resolution image…",
                "元の画像を読み込んでいます…",
                "Загрузка исходного изображения…",
            ),
            false,
            cx,
        );
        cx.notify();

        let path_for_worker = path.clone();
        let task = cx.background_executor().spawn(async move {
            let base_rgba = if let Some(image) = displayed_full {
                Arc::new(image.to_rgba_image())
            } else {
                let mut full = decoder::decode_file_full(&path_for_worker).ok()?;
                for _ in 0..turns {
                    full = full.rotated(Rotation::Cw90);
                }
                Arc::new(full.to_rgba_image())
            };
            let preview_base = Self::scaled_editor_preview_base(&base_rgba);
            let preview =
                editor::build_editor_preview(&preview_base, &EditAdjustments::default(), 900);
            Some((base_rgba, preview_base, preview))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let other_modal_open = app.show_print_dialog
                    || app.show_export_dialog
                    || app.show_assoc_dialog
                    || app.show_rename_dialog
                    || app.show_trash_confirm
                    || app.show_whats_new
                    || app.show_sort_dropdown
                    || app.context_menu_pos.is_some();
                let stale = app.editor_session_gen != session_gen
                    || !app.show_editor_dialog
                    || app.files.get(app.current_index) != Some(&path)
                    || app.load_generation != request_load_gen
                    || other_modal_open;
                if stale {
                    if let Some((_, _, preview)) = result {
                        cx.drop_image(preview, None);
                    }
                    if app.editor_session_gen == session_gen
                        && app.show_editor_dialog
                        && app.editor_base_rgba.is_none()
                    {
                        app.show_editor_dialog = false;
                        cx.notify();
                    }
                    return;
                }
                match result {
                    Some((base_rgba, preview_base, preview)) => {
                        app.install_editor_source(Some(path), base_rgba, preview_base, preview, cx);
                        app.clear_toast(cx);
                    }
                    None => {
                        app.show_editor_dialog = false;
                        let locale = app.locale();
                        app.show_toast(
                            locale.pick(
                                "暂无可编辑的图片",
                                "暫無可編輯的圖片",
                                "No image to edit",
                                "編集できる画像がありません",
                                "Нет изображения для редактирования",
                            ),
                            true,
                            cx,
                        );
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn close_editor_dialog(&mut self, cx: &mut Context<Self>) {
        if self.editor_saving {
            return;
        }
        self.show_editor_dialog = false;
        self.editor_session_gen = self.editor_session_gen.wrapping_add(1);
        self.editor_crop_drag = None;
        if let Some(old) = self.editor_preview.take() {
            cx.drop_image(old, None);
        }
        self.editor_base_rgba = None;
        self.editor_preview_base = None;
        self.editor_source_path = None;
        cx.notify();
    }

    fn refresh_editor_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(base) = &self.editor_preview_base {
            let next = editor::build_editor_preview(base, &self.editor_edits, 900);
            if let Some(old) = self.editor_preview.replace(next) {
                cx.drop_image(old, None);
            }
            cx.notify();
        }
    }

    fn editor_rotate_90(&mut self, dir: Rotation, cx: &mut Context<Self>) {
        let Some(base) = self.editor_base_rgba.as_ref() else {
            return;
        };
        let rotated = match dir {
            Rotation::Cw90 => image::imageops::rotate90(base.as_ref()),
            Rotation::Ccw90 => image::imageops::rotate270(base.as_ref()),
        };
        let rotated = Arc::new(rotated);
        let preview_base = Self::scaled_editor_preview_base(&rotated);
        self.editor_edits.crop = CropRect::full();
        self.editor_edits.crop_aspect = CropAspect::Free;
        self.editor_base_rgba = Some(rotated);
        self.editor_preview_base = Some(preview_base);
        self.refresh_editor_preview(cx);
    }

    fn copy_edited_to_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.editor_base_rgba.clone() else {
            return;
        };
        let edits = self.editor_edits;
        let locale = self.locale();
        let session_gen = self.editor_session_gen;
        let task = cx.background_executor().spawn(async move {
            let edited = editor::apply_edits(&base, &edits, true);
            let img_data = ImageData {
                width: edited.width() as usize,
                height: edited.height() as usize,
                bytes: Cow::Borrowed(edited.as_raw()),
            };
            Clipboard::new()
                .and_then(|mut cb| cb.set_image(img_data))
                .map_err(|err| err.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| match result {
                Ok(()) => {
                    if !app.show_editor_dialog || app.editor_session_gen != session_gen {
                        return;
                    }
                    app.editor_session_gen = app.editor_session_gen.wrapping_add(1);
                    app.show_editor_dialog = false;
                    app.editor_crop_drag = None;
                    if let Some(old) = app.editor_preview.take() {
                        cx.drop_image(old, None);
                    }
                    app.editor_base_rgba = None;
                    app.editor_preview_base = None;
                    app.editor_source_path = None;
                    app.show_toast(
                        locale.pick(
                            "已复制图片",
                            "已複製圖片",
                            "Image copied",
                            "画像をコピーしました",
                            "Изображение скопировано",
                        ),
                        false,
                        cx,
                    );
                    cx.notify();
                }
                Err(err) => {
                    let msg = match locale {
                        Locale::ZhCn => format!("剪贴板暂不可用：{err}"),
                        Locale::ZhTw => format!("剪貼簿暫不可用：{err}"),
                        Locale::EnUs => format!("Clipboard unavailable: {err}"),
                        Locale::JaJp => format!("クリップボードを利用できません：{err}"),
                        Locale::RuRu => format!("Буфер обмена недоступен: {err}"),
                    };
                    app.show_toast(msg, true, cx);
                }
            });
        })
        .detach();
    }

    fn quick_save_edited_png(&mut self, cx: &mut Context<Self>) {
        if self.editor_saving {
            return;
        }
        let Some(path) = self.editor_source_path.clone() else {
            return;
        };
        let Some(base) = self.editor_base_rgba.clone() else {
            return;
        };
        let edits = self.editor_edits;
        let overwrite_pref = self.settings.editor_overwrite_original;
        self.editor_saving = true;
        cx.notify();
        let src_path = path.clone();
        let task = cx.background_executor().spawn(async move {
            let edited = editor::apply_edits(&base, &edits, true);
            let native_fmt = ExportFormat::from_source_path(&src_path);
            let settings = ExportSettings {
                format: native_fmt.unwrap_or(ExportFormat::Png),
                ..ExportSettings::default()
            };
            let did_overwrite = overwrite_pref && native_fmt.is_some();
            let dest = if did_overwrite {
                src_path.clone()
            } else {
                editor::unique_export_path(&src_path, &settings, true)
            };
            editor::encode_image_to_path(&edited, &dest, &settings).map(|()| (dest, did_overwrite))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                app.editor_saving = false;
                match result {
                    Ok((dest, did_overwrite)) => {
                        let locale = app.locale();
                        let name = dest
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or_else(|| {
                                locale.pick("图片", "圖片", "image", "画像", "изображение")
                            })
                            .to_owned();
                        app.show_editor_dialog = false;
                        app.editor_crop_drag = None;
                        if let Some(old) = app.editor_preview.take() {
                            cx.drop_image(old, None);
                        }
                        app.editor_base_rgba = None;
                        app.editor_preview_base = None;
                        app.editor_source_path = None;
                        if did_overwrite {
                            app.cache.invalidate_path(&path);
                            app.thumbs.invalidate_path(&path);
                            app.rotation_turns = 0;
                            app.load_current_image(true, None, cx);
                            if app.show_filmstrip && app.files.len() >= 2 {
                                app.thumb_loader.schedule(&app.files, app.current_index);
                            }
                            let msg = match locale {
                                Locale::ZhCn => format!("已覆盖保存：{name}"),
                                Locale::ZhTw => format!("已覆蓋儲存：{name}"),
                                Locale::EnUs => format!("Saved (overwritten): {name}"),
                                Locale::JaJp => format!("上書き保存しました：{name}"),
                                Locale::RuRu => format!("Сохранено с перезаписью: {name}"),
                            };
                            app.show_toast(msg, false, cx);
                        } else {
                            let msg = match locale {
                                Locale::ZhCn => format!("已保存：{name}"),
                                Locale::ZhTw => format!("已儲存：{name}"),
                                Locale::EnUs => format!("Saved: {name}"),
                                Locale::JaJp => format!("保存しました：{name}"),
                                Locale::RuRu => format!("Сохранено: {name}"),
                            };
                            app.show_toast(msg, false, cx);
                        }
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

    #[allow(clippy::too_many_lines)]
    pub(super) fn render_editor_dialog(
        &self,
        palette: ThemePalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(ref base) = self.editor_base_rgba else {
            return div().id("editor-empty");
        };
        let Some(ref preview) = self.editor_preview else {
            return div().id("editor-empty-preview");
        };
        let locale = self.locale();
        let img_w = base.width();
        let img_h = base.height();
        let edits = self.editor_edits;
        let primary_fg = match self.theme {
            ThemeMode::Dark => 0x131314,
            ThemeMode::Light => 0xffffff,
        };
        let overlay_bg = match self.theme {
            ThemeMode::Dark => gpui::rgba(0x000000b0),
            ThemeMode::Light => gpui::rgba(0x00000055),
        };
        let stage_bg = match self.theme {
            ThemeMode::Dark => 0x18191b,
            ThemeMode::Light => 0xf0f2f5,
        };
        let mask_bg = gpui::rgba(0x0000008c);

        let vp = window.viewport_size();
        let vw = f32::from(vp.width);
        let vh = f32::from(vp.height);
        let dialog_w = 880.0_f32;
        let dialog_h = 540.0_f32;
        let left_w = 288.0_f32;
        let right_w = dialog_w - left_w - 1.0;
        let right_h = 428.0_f32;
        let max_box_w = 480.0_f32;
        let max_box_h = 340.0_f32;
        let scale = (max_box_w / img_w.max(1) as f32).min(max_box_h / img_h.max(1) as f32);
        let draw_w = (img_w.max(1) as f32 * scale).max(16.0);
        let draw_h = (img_h.max(1) as f32 * scale).max(16.0);
        let stage_left = (vw - dialog_w) * 0.5 + left_w + 1.0 + (right_w - draw_w) * 0.5;
        let stage_top = (vh - dialog_h) * 0.5 + 52.0 + (right_h - 36.0 - draw_h) * 0.5;

        let crop = edits.crop.clamped();
        let cx_px = crop.x * draw_w;
        let cy_px = crop.y * draw_h;
        let cw_px = crop.w * draw_w;
        let ch_px = crop.h * draw_h;
        let (_, _, out_cw, out_ch) = crop.to_pixel_rect(img_w, img_h);

        let mut aspect_row_1 = div().flex().gap_2();
        for (i, &aspect) in CropAspect::ALL[..3].iter().enumerate() {
            let active = edits.crop_aspect == aspect;
            aspect_row_1 = aspect_row_1.child(option_chip(
                ("ed-asp-a", i),
                aspect.label(locale),
                active,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.editor_edits.crop_aspect = aspect;
                    if let Some(ref b) = this.editor_base_rgba {
                        this.editor_edits.crop =
                            CropRect::centered_for_aspect(aspect, b.width(), b.height());
                    }
                    cx.notify();
                }),
            ));
        }
        let mut aspect_row_2 = div().flex().gap_2();
        for (i, &aspect) in CropAspect::ALL[3..].iter().enumerate() {
            let active = edits.crop_aspect == aspect;
            aspect_row_2 = aspect_row_2.child(option_chip(
                ("ed-asp-b", i),
                aspect.label(locale),
                active,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.editor_edits.crop_aspect = aspect;
                    if let Some(ref b) = this.editor_base_rgba {
                        this.editor_edits.crop =
                            CropRect::centered_for_aspect(aspect, b.width(), b.height());
                    }
                    cx.notify();
                }),
            ));
        }

        let left =
            div()
                .id("editor-left-panel")
                .w(px(left_w))
                .flex_shrink_0()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(rgb(palette.border_color))
                .px_5()
                .py_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_color(rgb(palette.text_muted)).child(
                                    locale.pick("裁剪", "裁剪", "Crop", "切り抜き", "Обрезка"),
                                ))
                                .child(
                                    div()
                                        .id("ed-reset-crop")
                                        .text_color(rgb(palette.accent))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.editor_edits.crop_aspect = CropAspect::Free;
                                            this.editor_edits.crop = CropRect::full();
                                            cx.notify();
                                        }))
                                        .child(locale.pick(
                                            "重置裁剪",
                                            "重設裁剪",
                                            "Reset Crop",
                                            "切り抜きリセット",
                                            "Сбросить обрезку",
                                        )),
                                ),
                        )
                        .child(aspect_row_1)
                        .child(aspect_row_2),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_color(rgb(palette.text_muted)).child(locale.pick(
                            "旋转与翻转",
                            "旋轉與翻轉",
                            "Rotate & Flip",
                            "回転と反転",
                            "Поворот и отражение",
                        )))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(option_chip(
                                    "ed-flip-h",
                                    locale.pick(
                                        "水平翻转",
                                        "水平翻轉",
                                        "Flip H",
                                        "左右反転",
                                        "По горизонтали",
                                    ),
                                    edits.flip_h,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.editor_edits.flip_h = !this.editor_edits.flip_h;
                                        this.refresh_editor_preview(cx);
                                    }),
                                ))
                                .child(option_chip(
                                    "ed-flip-v",
                                    locale.pick(
                                        "垂直翻转",
                                        "垂直翻轉",
                                        "Flip V",
                                        "上下反転",
                                        "По вертикали",
                                    ),
                                    edits.flip_v,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.editor_edits.flip_v = !this.editor_edits.flip_v;
                                        this.refresh_editor_preview(cx);
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(option_chip(
                                    "ed-rot-ccw",
                                    locale.pick(
                                        "左转 90°",
                                        "左轉 90°",
                                        "Left 90°",
                                        "左 90°",
                                        "Влево 90°",
                                    ),
                                    false,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.editor_rotate_90(Rotation::Ccw90, cx);
                                    }),
                                ))
                                .child(option_chip(
                                    "ed-rot-cw",
                                    locale.pick(
                                        "右转 90°",
                                        "右轉 90°",
                                        "Right 90°",
                                        "右 90°",
                                        "Вправо 90°",
                                    ),
                                    false,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.editor_rotate_90(Rotation::Cw90, cx);
                                    }),
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().text_color(rgb(palette.text_muted)).child(locale.pick(
                            "调整",
                            "調整",
                            "Adjust",
                            "調整",
                            "Коррекция",
                        )))
                        .child(editor_stepper_row(
                            "ed-bri",
                            locale.pick("亮度", "亮度", "Brightness", "明るさ", "Яркость"),
                            edits.brightness,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.editor_edits.brightness =
                                    (this.editor_edits.brightness - 10).max(-100);
                                this.refresh_editor_preview(cx);
                            }),
                            cx.listener(|this, _, _, cx| {
                                this.editor_edits.brightness =
                                    (this.editor_edits.brightness + 10).min(100);
                                this.refresh_editor_preview(cx);
                            }),
                        ))
                        .child(editor_stepper_row(
                            "ed-con",
                            locale.pick(
                                "对比度",
                                "對比度",
                                "Contrast",
                                "コントラスト",
                                "Контрастность",
                            ),
                            edits.contrast,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.editor_edits.contrast =
                                    (this.editor_edits.contrast - 10).max(-100);
                                this.refresh_editor_preview(cx);
                            }),
                            cx.listener(|this, _, _, cx| {
                                this.editor_edits.contrast =
                                    (this.editor_edits.contrast + 10).min(100);
                                this.refresh_editor_preview(cx);
                            }),
                        ))
                        .child(editor_stepper_row(
                            "ed-sat",
                            locale.pick("饱和度", "飽和度", "Saturation", "彩度", "Насыщенность"),
                            edits.saturation,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.editor_edits.saturation =
                                    (this.editor_edits.saturation - 10).max(-100);
                                this.refresh_editor_preview(cx);
                            }),
                            cx.listener(|this, _, _, cx| {
                                this.editor_edits.saturation =
                                    (this.editor_edits.saturation + 10).min(100);
                                this.refresh_editor_preview(cx);
                            }),
                        ))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(option_chip(
                                    "ed-gray",
                                    locale.pick(
                                        "灰度",
                                        "灰階",
                                        "Grayscale",
                                        "グレースケール",
                                        "Оттенки серого",
                                    ),
                                    edits.grayscale,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.editor_edits.grayscale = !this.editor_edits.grayscale;
                                        this.refresh_editor_preview(cx);
                                    }),
                                ))
                                .child(option_chip(
                                    "ed-inv",
                                    locale.pick("反色", "反色", "Invert", "色反転", "Инверсия"),
                                    edits.invert,
                                    palette,
                                    cx.listener(|this, _, _, cx| {
                                        this.editor_edits.invert = !this.editor_edits.invert;
                                        this.refresh_editor_preview(cx);
                                    }),
                                )),
                        ),
                )
                .child(
                    div()
                        .id("ed-reset-all")
                        .mt_1()
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette.border_color))
                        .text_color(rgb(palette.text_muted))
                        .cursor_pointer()
                        .hover(move |style| style.bg(rgb(palette.hover_bg)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.editor_edits.reset_all();
                            this.refresh_editor_preview(cx);
                        }))
                        .child(locale.pick(
                            "全部重置",
                            "全部重設",
                            "Reset All",
                            "すべてリセット",
                            "Сбросить всё",
                        )),
                );

        let crop_stage = div()
            .id("editor-crop-stage")
            .relative()
            .w(px(draw_w))
            .h(px(draw_h))
            .bg(rgb(stage_bg))
            .cursor_crosshair()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let nx = ((f32::from(ev.position.x) - stage_left) / draw_w).clamp(0.0, 1.0);
                    let ny = ((f32::from(ev.position.y) - stage_top) / draw_h).clamp(0.0, 1.0);
                    let cur = this.editor_edits.crop.clamped();
                    let inside = !cur.is_full()
                        && nx >= cur.x
                        && nx <= cur.x + cur.w
                        && ny >= cur.y
                        && ny <= cur.y + cur.h;
                    this.editor_crop_drag = Some(if inside {
                        CropDragMode::Move {
                            start_x: nx,
                            start_y: ny,
                            orig: cur,
                        }
                    } else {
                        CropDragMode::Draw {
                            start_x: nx,
                            start_y: ny,
                        }
                    });
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let Some(mode) = this.editor_crop_drag else {
                    return;
                };
                let nx = ((f32::from(ev.position.x) - stage_left) / draw_w).clamp(0.0, 1.0);
                let ny = ((f32::from(ev.position.y) - stage_top) / draw_h).clamp(0.0, 1.0);
                match mode {
                    CropDragMode::Move {
                        start_x,
                        start_y,
                        orig,
                    } => {
                        this.editor_edits.crop = CropRect {
                            x: orig.x + (nx - start_x),
                            y: orig.y + (ny - start_y),
                            w: orig.w,
                            h: orig.h,
                        }
                        .clamped();
                    }
                    CropDragMode::Draw { start_x, start_y } => {
                        let mut dx = (nx - start_x).abs().max(0.04);
                        let mut dy = (ny - start_y).abs().max(0.04);
                        if let Some(target_ratio) = this.editor_edits.crop_aspect.ratio() {
                            let norm_ratio = target_ratio * (draw_h / draw_w);
                            dy = dx / norm_ratio;
                            if start_y + dy > 1.0 && ny >= start_y {
                                dy = (1.0 - start_y).max(0.04);
                                dx = dy * norm_ratio;
                            } else if start_y - dy < 0.0 && ny < start_y {
                                dy = start_y.max(0.04);
                                dx = dy * norm_ratio;
                            }
                        }
                        let x = if nx >= start_x { start_x } else { start_x - dx };
                        let y = if ny >= start_y { start_y } else { start_y - dy };
                        this.editor_edits.crop = CropRect { x, y, w: dx, h: dy }.clamped();
                    }
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.editor_crop_drag = None;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.editor_crop_drag = None;
                }),
            )
            .child(img(Arc::clone(preview)).size_full())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(cy_px))
                    .bg(mask_bg),
            )
            .child(
                div()
                    .absolute()
                    .top(px(cy_px + ch_px))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .bg(mask_bg),
            )
            .child(
                div()
                    .absolute()
                    .top(px(cy_px))
                    .left_0()
                    .w(px(cx_px))
                    .h(px(ch_px))
                    .bg(mask_bg),
            )
            .child(
                div()
                    .absolute()
                    .top(px(cy_px))
                    .left(px(cx_px + cw_px))
                    .right_0()
                    .h(px(ch_px))
                    .bg(mask_bg),
            )
            .child(
                div()
                    .absolute()
                    .left(px(cx_px))
                    .top(px(cy_px))
                    .w(px(cw_px))
                    .h(px(ch_px))
                    .border_2()
                    .border_color(rgb(palette.accent)),
            );

        let right = div()
            .w(px(right_w))
            .h(px(right_h))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(crop_stage)
            .child(div().text_color(rgb(palette.text_muted)).child(format!(
                "{out_cw} × {out_ch} px · {}",
                edits.crop_aspect.label(locale)
            )));

        let card = div()
            .id("editor-dialog-card")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .w(px(dialog_w))
            .h(px(dialog_h))
            .rounded_xl()
            .bg(rgb(palette.surface_bg))
            .border_1()
            .border_color(rgb(palette.border_color))
            .flex()
            .flex_col()
            .text_xs()
            .text_color(rgb(palette.text_primary))
            .child(
                div()
                    .h(px(52.0))
                    .px_5()
                    .border_b_1()
                    .border_color(rgb(palette.border_color))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(locale.pick("编辑", "編輯", "Edit", "編集", "Редактирование")),
                    )
                    .child(
                        div()
                            .id("editor-close-btn")
                            .w(px(28.0))
                            .h(px(28.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |style| style.bg(rgb(palette.hover_bg)))
                            .on_click(cx.listener(|this, _, _, cx| this.close_editor_dialog(cx)))
                            .child(
                                svg()
                                    .path("icons/x.svg")
                                    .size(px(14.0))
                                    .text_color(rgb(palette.text_muted)),
                            ),
                    ),
            )
            .child(div().flex().h(px(right_h)).child(left).child(right))
            .child(
                div()
                    .h(px(60.0))
                    .px_5()
                    .border_t_1()
                    .border_color(rgb(palette.border_color))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("editor-cancel-btn")
                                    .h(px(34.0))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(rgb(palette.border_color))
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(rgb(palette.hover_bg)))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.close_editor_dialog(cx)),
                                    )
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
                                    .id("editor-to-export-btn")
                                    .h(px(34.0))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(rgb(palette.border_color))
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(rgb(palette.hover_bg)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_export_dialog(true, cx);
                                    }))
                                    .child(locale.pick(
                                        "转换格式…",
                                        "轉換格式…",
                                        "Convert…",
                                        "形式変換…",
                                        "Конвертировать…",
                                    )),
                            )
                            .child(
                                div()
                                    .id("editor-save-png-btn")
                                    .h(px(34.0))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(rgb(palette.border_color))
                                    .cursor_pointer()
                                    .hover(move |style| style.bg(rgb(palette.hover_bg)))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.quick_save_edited_png(cx)
                                        }),
                                    )
                                    .child(if self.editor_saving {
                                        locale.pick(
                                            "保存中…",
                                            "儲存中…",
                                            "Saving…",
                                            "保存中…",
                                            "Сохранение…",
                                        )
                                    } else {
                                        locale.pick("保存", "儲存", "Save", "保存", "Сохранить")
                                    }),
                            )
                            .child(
                                div()
                                    .id("editor-copy-btn")
                                    .h(px(34.0))
                                    .px_5()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_lg()
                                    .bg(rgb(palette.accent))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(primary_fg))
                                    .cursor_pointer()
                                    .hover(move |style| style.opacity(0.9))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_edited_to_clipboard(cx)
                                    }))
                                    .child(locale.pick(
                                        "复制",
                                        "複製",
                                        "Copy",
                                        "コピー",
                                        "Копировать",
                                    )),
                            ),
                    ),
            );

        div()
            .id("editor-dialog-backdrop")
            .absolute()
            .inset_0()
            .bg(overlay_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_editor_dialog(cx)),
            )
            .child(card)
    }
}
