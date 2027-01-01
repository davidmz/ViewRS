//! 设置中心「默认应用」及「关于与更新」标签页。

use gpui::{
    Context, Div, FontWeight, InteractiveElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, div, img, px, rgb, svg,
};

use super::ViewRsApp;
use super::settings_dialog::SettingsScrollbarTarget;
use super::theme::ThemePalette;
use super::widgets::{assoc_icon_style, settings_cell_divider, settings_switch_pill};
use crate::associations;
use crate::i18n::TextKey;
use crate::metadata::open_map_url;
use crate::updater;

/// 切换全部相机 RAW 扩展名的勾选状态：已全选时全部取消，否则全部选中。
fn toggle_all_raw_associations(this: &mut ViewRsApp) {
    let all_checked = crate::raw_preview::RAW_EXTENSIONS
        .iter()
        .all(|ext| this.assoc_selected.contains(*ext));
    if all_checked {
        for ext in crate::raw_preview::RAW_EXTENSIONS {
            this.assoc_selected.remove(*ext);
        }
    } else {
        for ext in crate::raw_preview::RAW_EXTENSIONS {
            this.assoc_selected.insert((*ext).to_owned());
        }
    }
}

impl ViewRsApp {
    pub(super) fn render_settings_assoc_tab(
        &self,
        mut content: Stateful<Div>,
        palette: ThemePalette,
        primary_fg: u32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let locale = self.locale();
        let cell_divider = || settings_cell_divider(palette);

        let total = self.assoc_items.len();
        let selected_count = self.assoc_selected.len();

        let quick_btn =
            |id: &'static str,
             label: &'static str,
             on_click: fn(&mut ViewRsApp, &mut Context<ViewRsApp>)| {
                div()
                    .id(id)
                    .min_h(px(24.0))
                    .py_0p5()
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(palette.surface_bg))
                    .border_1()
                    .border_color(rgb(palette.border_color))
                    .hover(move |s| s.bg(rgb(palette.hover_bg)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.text_primary))
                    .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
                    .child(label)
            };

        let mut assoc_rows = div()
            .id("assoc-grid-scroll")
            .max_h(px(268.0))
            .overflow_y_scroll()
            .track_scroll(&self.settings_assoc_scroll_handle)
            .flex()
            .flex_col();

        if self.assoc_loading && self.assoc_items.is_empty() {
            assoc_rows = assoc_rows.child(
                div()
                    .w_full()
                    .py_8()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.text_muted))
                    .child(locale.t(TextKey::AssocCheckingAssociations)),
            );
        } else {
            let (raw_items, regular_items): (Vec<_>, Vec<_>) = self
                .assoc_items
                .iter()
                .partition(|item| crate::raw_preview::is_raw_extension(item.ext));
            for (idx, item) in regular_items.iter().enumerate() {
                if idx > 0 {
                    assoc_rows = assoc_rows.child(cell_divider());
                }
                let checked = self.assoc_selected.contains(item.ext);
                let ext_left = item.ext.to_owned();
                let ext_switch = item.ext.to_owned();
                let needs_apply_first = checked && !item.registered && !item.is_default;
                let needs_os_switch = checked && !item.is_default;
                let handler_name =
                    associations::localize_handler_name(&item.current_handler, locale);
                let handler_label = if needs_os_switch {
                    format!("{} · {}", handler_name, locale.t(TextKey::AssocSwitch))
                } else {
                    handler_name.to_owned()
                };
                let handler_color = if item.is_default || needs_os_switch {
                    palette.accent
                } else {
                    palette.text_muted
                };
                let handler_bg = if needs_os_switch {
                    palette.canvas_bg
                } else {
                    palette.surface_bg
                };
                let handler_border = if needs_os_switch {
                    palette.accent
                } else {
                    palette.border_color
                };
                let (icon_path, badge_bg, icon_fg) =
                    assoc_icon_style(item.ext, self.theme, palette);
                let toggle_knob = div()
                    .id(("assoc-switch", idx))
                    .w(px(36.0))
                    .h(px(20.0))
                    .px(px(2.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .bg(rgb(if checked {
                        palette.accent
                    } else {
                        palette.track_bg
                    }))
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.assoc_selected.contains(&ext_switch) {
                            this.assoc_selected.remove(&ext_switch);
                        } else {
                            this.assoc_selected.insert(ext_switch.clone());
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(16.0))
                            .h(px(16.0))
                            .rounded_full()
                            .bg(rgb(if checked {
                                primary_fg
                            } else {
                                palette.text_muted
                            })),
                    );
                let toggle_knob = if checked {
                    toggle_knob.justify_end()
                } else {
                    toggle_knob.justify_start()
                };

                assoc_rows = assoc_rows.child(
                    div()
                        .id(("assoc-item", idx))
                        .min_h(px(46.0))
                        .px_4()
                        .py_1()
                        .hover(move |s| s.bg(rgb(palette.hover_bg)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .id(("assoc-left", idx))
                                .flex_1()
                                .h_full()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_3()
                                .min_w_0()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.assoc_selected.contains(&ext_left) {
                                        this.assoc_selected.remove(&ext_left);
                                    } else {
                                        this.assoc_selected.insert(ext_left.clone());
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .rounded_lg()
                                        .flex_shrink_0()
                                        .bg(rgb(badge_bg))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            svg()
                                                .path(icon_path)
                                                .size(px(14.0))
                                                .text_color(rgb(icon_fg)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child(format!(".{}", item.ext)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .id(("assoc-handler", idx))
                                        .min_h(px(24.0))
                                        .py_0p5()
                                        .px_2()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .bg(rgb(handler_bg))
                                        .border_1()
                                        .border_color(rgb(handler_border))
                                        .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(rgb(handler_color))
                                        .truncate()
                                        .max_w(px(140.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if needs_apply_first {
                                                this.apply_associations(cx);
                                            } else {
                                                this.open_system_default_apps(cx);
                                            }
                                        }))
                                        .child(handler_label),
                                )
                                .child(toggle_knob),
                        ),
                );
            }

            if !raw_items.is_empty() {
                if !regular_items.is_empty() {
                    assoc_rows = assoc_rows.child(cell_divider());
                }
                let raw_total = raw_items.len();
                let raw_selected_count = raw_items
                    .iter()
                    .filter(|item| self.assoc_selected.contains(item.ext))
                    .count();
                let raw_defaults = raw_items.iter().filter(|item| item.is_default).count();
                let raw_all_checked = raw_selected_count == raw_total;
                let raw_status = if raw_defaults == raw_total {
                    "ViewRS".to_owned()
                } else if raw_selected_count > 0 && raw_selected_count < raw_total {
                    format!("{raw_selected_count} / {raw_total}")
                } else if raw_defaults > 0 {
                    format!("{raw_defaults} / {raw_total}")
                } else {
                    locale
                        .t(TextKey::AssocExtCount)
                        .replace("{n}", &raw_total.to_string())
                };
                let raw_status_color = if raw_defaults == raw_total {
                    palette.accent
                } else {
                    palette.text_muted
                };
                let (raw_icon_path, _, _) = assoc_icon_style("raw", self.theme, palette);
                let raw_toggle_label = if self.assoc_expand_raw {
                    locale.t(TextKey::AssocHideRaw)
                } else {
                    locale.t(TextKey::AssocRawDetails)
                };
                let raw_switch = settings_switch_pill(
                    "assoc-raw-switch",
                    raw_all_checked,
                    palette,
                    primary_fg,
                    |this, _, cx| {
                        toggle_all_raw_associations(this);
                        cx.notify();
                    },
                    cx,
                );
                let raw_group_row = div()
                    .id("assoc-raw-group")
                    .min_h(px(46.0))
                    .px_4()
                    .py_1()
                    .hover(move |s| s.bg(rgb(palette.hover_bg)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .id("assoc-raw-group-left")
                            .flex_1()
                            .h_full()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_3()
                            .min_w_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                toggle_all_raw_associations(this);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded_lg()
                                    .flex_shrink_0()
                                    .bg(rgb(palette.active_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        svg()
                                            .path(raw_icon_path)
                                            .size(px(14.0))
                                            .text_color(rgb(palette.accent)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.text_primary))
                                            .child("RAW"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(raw_status_color))
                                            .child(raw_status),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("assoc-raw-expand")
                                    .min_h(px(24.0))
                                    .py_0p5()
                                    .px_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(rgb(palette.canvas_bg))
                                    .border_1()
                                    .border_color(rgb(palette.border_color))
                                    .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(palette.text_primary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.assoc_expand_raw = !this.assoc_expand_raw;
                                        cx.notify();
                                    }))
                                    .child(raw_toggle_label),
                            )
                            .child(raw_switch),
                    );
                assoc_rows = assoc_rows.child(raw_group_row);

                if self.assoc_expand_raw {
                    let mut raw_details = div()
                        .flex()
                        .flex_col()
                        .bg(rgb(palette.canvas_bg))
                        .border_t_1()
                        .border_color(rgb(palette.border_color));
                    for (r_idx, item) in raw_items.iter().enumerate() {
                        if r_idx > 0 {
                            raw_details = raw_details.child(cell_divider());
                        }
                        let checked = self.assoc_selected.contains(item.ext);
                        let ext_left = item.ext.to_owned();
                        let ext_switch = item.ext.to_owned();
                        let toggle_knob = div()
                            .id(("assoc-raw-switch", r_idx))
                            .w(px(36.0))
                            .h(px(20.0))
                            .px(px(2.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .bg(rgb(if checked {
                                palette.accent
                            } else {
                                palette.track_bg
                            }))
                            .flex()
                            .items_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.assoc_selected.contains(&ext_switch) {
                                    this.assoc_selected.remove(&ext_switch);
                                } else {
                                    this.assoc_selected.insert(ext_switch.clone());
                                }
                                cx.notify();
                            }))
                            .child(div().w(px(16.0)).h(px(16.0)).rounded_full().bg(rgb(
                                if checked {
                                    primary_fg
                                } else {
                                    palette.text_muted
                                },
                            )));
                        let toggle_knob = if checked {
                            toggle_knob.justify_end()
                        } else {
                            toggle_knob.justify_start()
                        };
                        raw_details = raw_details.child(
                            div()
                                .id(("assoc-raw-item", r_idx))
                                .min_h(px(40.0))
                                .pl(px(48.0))
                                .pr_4()
                                .py_1()
                                .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .id(("assoc-raw-item-left", r_idx))
                                        .flex_1()
                                        .h_full()
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w_0()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.assoc_selected.contains(&ext_left) {
                                                this.assoc_selected.remove(&ext_left);
                                            } else {
                                                this.assoc_selected.insert(ext_left.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.text_primary))
                                                .child(format!(".{}", item.ext)),
                                        ),
                                )
                                .child(toggle_knob),
                        );
                    }
                    assoc_rows = assoc_rows.child(raw_details);
                }
            }
        }

        let assoc_rows_wrap = div().relative().flex().flex_col().child(assoc_rows).child(
            self.render_vertical_scrollbar(
                "assoc-grid-scrollbar",
                SettingsScrollbarTarget::AssocList,
                &self.settings_assoc_scroll_handle,
                palette,
                cx,
            ),
        );

        let mut assoc_card = div()
            .rounded_xl()
            .bg(rgb(palette.surface_bg))
            .border_1()
            .border_color(rgb(palette.border_color))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(assoc_rows_wrap);

        if let Some(ref notice) = self.assoc_notice {
            assoc_card = assoc_card
                .child(div().h(px(1.0)).bg(rgb(palette.border_color)))
                .child(
                    div()
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(rgb(palette.accent))
                        .child(notice.clone()),
                );
        }

        assoc_card = assoc_card
            .child(div().h(px(1.0)).bg(rgb(palette.border_color)))
            .child(
                div()
                    .min_h(px(48.0))
                    .px_4()
                    .py_2()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id("assoc-os-settings-btn")
                            .min_h(px(30.0))
                            .px_3()
                            .py_1()
                            .flex_shrink_0()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(palette.border_color))
                            .bg(rgb(palette.canvas_bg))
                            .hover(move |style| style.bg(rgb(palette.hover_bg)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(palette.text_primary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_system_default_apps(cx);
                            }))
                            .child(locale.t(TextKey::AssocOpenSystemSettings)),
                    )
                    .child(
                        div()
                            .id("assoc-apply-btn")
                            .min_h(px(30.0))
                            .px_4()
                            .py_1()
                            .flex_shrink_0()
                            .rounded_lg()
                            .bg(rgb(palette.accent))
                            .hover(move |style| style.opacity(0.9))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(primary_fg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply_associations(cx);
                            }))
                            .child(if self.assoc_applying {
                                locale.t(TextKey::AssocApplying)
                            } else {
                                locale.t(TextKey::AssocApply)
                            }),
                    ),
            );

        content = content.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .px_1()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.text_muted))
                                .child(locale.fmt_selected_formats(selected_count, total)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(quick_btn(
                                    "assoc-common-btn",
                                    locale.t(TextKey::AssocCategoryCommon),
                                    |this, cx| {
                                        this.assoc_selected = associations::common_extensions();
                                        cx.notify();
                                    },
                                ))
                                .child(quick_btn(
                                    "assoc-all-btn",
                                    locale.t(TextKey::CommonSelectAll),
                                    |this, cx| {
                                        this.assoc_selected =
                                            associations::all_supported_extensions();
                                        cx.notify();
                                    },
                                ))
                                .child(quick_btn(
                                    "assoc-none-btn",
                                    locale.t(TextKey::AssocCategoryClear),
                                    |this, cx| {
                                        this.assoc_selected.clear();
                                        cx.notify();
                                    },
                                ))
                                .child(quick_btn(
                                    "assoc-refresh-btn",
                                    if self.assoc_loading {
                                        locale.t(TextKey::AssocRefreshing)
                                    } else {
                                        locale.t(TextKey::AssocRefresh)
                                    },
                                    |this, cx| {
                                        this.refresh_associations(cx);
                                    },
                                )),
                        ),
                )
                .child(assoc_card)
                .child(
                    div()
                        .px_1()
                        .text_xs()
                        .text_color(rgb(palette.text_muted))
                        .child(locale.t(TextKey::AssocHint)),
                ),
        );

        #[cfg(target_os = "windows")]
        {
            let has_thumb_dll = associations::thumbnail_provider_dll_path().is_some();
            let thumb_enabled = has_thumb_dll && associations::is_thumbnail_provider_registered();
            let thumb_title = locale.t(TextKey::AssocWindowsThumbnails);
            let thumb_desc = if has_thumb_dll {
                locale.t(TextKey::AssocRawFormatsSummary)
            } else {
                locale.t(TextKey::SettingsThumbDllNotFound)
            };
            let thumb_switch = settings_switch_pill(
                "assoc-win-thumb-switch",
                thumb_enabled,
                palette,
                primary_fg,
                |this, _, cx| {
                    let loc = this.locale();
                    if associations::thumbnail_provider_dll_path().is_none() {
                        this.show_toast(loc.t(TextKey::SettingsThumbDllNotFound), true, cx);
                        return;
                    }
                    let target = !associations::is_thumbnail_provider_registered();
                    match associations::set_thumbnail_provider_enabled(target) {
                        Ok(()) => {
                            let msg = if target {
                                loc.t(TextKey::SettingsThumbnailsEnabled)
                            } else {
                                loc.t(TextKey::SettingsThumbnailsDisabled)
                            };
                            this.show_toast(msg, false, cx);
                        }
                        Err(err) => {
                            this.show_toast(err, true, cx);
                        }
                    }
                    cx.notify();
                },
                cx,
            );
            let thumb_row = div()
                .id("assoc-win-thumb-toggle")
                .w_full()
                .px_4()
                .py_3()
                .rounded_xl()
                .bg(rgb(palette.surface_bg))
                .border_1()
                .border_color(rgb(palette.border_color))
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.text_primary))
                                .child(thumb_title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.text_muted))
                                .child(thumb_desc),
                        ),
                )
                .child(thumb_switch);

            content = content.child(thumb_row);
        }

        content
    }

    pub(super) fn render_settings_about_tab(
        &self,
        mut content: Stateful<Div>,
        palette: ThemePalette,
        primary_fg: u32,
        has_update: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let locale = self.locale();
        let switch_pill =
            |id: &'static str,
             on: bool,
             on_toggle: fn(&mut ViewRsApp, &mut Window, &mut Context<ViewRsApp>)| {
                settings_switch_pill(id, on, palette, primary_fg, on_toggle, cx)
            };
        let cell_divider = || settings_cell_divider(palette);

        let update_btn_label = if self.update_checking {
            locale.t(TextKey::UpdateChecking).to_owned()
        } else if let Some(ref u) = self.available_update {
            format!("{} v{}", locale.t(TextKey::CommonUpdate), u.version)
        } else {
            locale.t(TextKey::UpdateCheck).to_owned()
        };

        content = content
            .child(
                div()
                    .rounded_xl()
                    .bg(rgb(palette.surface_bg))
                    .border_1()
                    .border_color(rgb(palette.border_color))
                    .p_4()
                    .flex()
                    .items_center()
                    .gap_3p5()
                    .child(img("app-icon.png").w(px(44.0)).h(px(44.0)).flex_shrink_0())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.text_primary))
                                            .child("ViewRS"),
                                    )
                                    .child(
                                        div().text_xs().text_color(rgb(palette.text_muted)).child(
                                            format!(
                                                "v{}  ·  MIT License",
                                                updater::CURRENT_VERSION
                                            ),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.text_primary))
                                    .child("基于 Rust 与 GPUI 构建的极简高速跨平台看图器"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette.text_muted))
                                    .child("A minimalist image viewer built with Rust & GPUI."),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .px_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_muted))
                            .child(locale.t(TextKey::SettingsUpdatesReset)),
                    )
                    .child(
                        div()
                            .rounded_xl()
                            .bg(rgb(palette.surface_bg))
                            .border_1()
                            .border_color(rgb(palette.border_color))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .h(px(48.0))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                svg()
                                                    .path("icons/refresh-cw.svg")
                                                    .size(px(15.0))
                                                    .text_color(rgb(palette.text_muted)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.text_primary))
                                                    .child(locale.t(TextKey::UpdateAutoCheck)),
                                            ),
                                    )
                                    .child(switch_pill(
                                        "settings-auto-update-toggle",
                                        self.settings.auto_check_updates,
                                        |this, _, cx| {
                                            this.settings.auto_check_updates =
                                                !this.settings.auto_check_updates;
                                            this.persist_settings();
                                            cx.notify();
                                        },
                                    )),
                            )
                            .child(cell_divider())
                            .child(
                                div()
                                    .h(px(48.0))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                svg()
                                                    .path("icons/download.svg")
                                                    .size(px(15.0))
                                                    .text_color(rgb(palette.text_muted)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.text_primary))
                                                    .child(locale.t(TextKey::UpdateSoftwareUpdate)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("settings-check-update-btn")
                                            .min_h(px(28.0))
                                            .py_0p5()
                                            .px_3()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .bg(rgb(if has_update {
                                                palette.accent
                                            } else {
                                                palette.canvas_bg
                                            }))
                                            .border_1()
                                            .border_color(rgb(if has_update {
                                                palette.accent
                                            } else {
                                                palette.border_color
                                            }))
                                            .hover(move |s| s.opacity(0.9))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .font_weight(if has_update {
                                                FontWeight::MEDIUM
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(rgb(if has_update {
                                                primary_fg
                                            } else {
                                                palette.text_primary
                                            }))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.available_update.is_some() {
                                                    this.start_update_download(cx);
                                                } else {
                                                    this.check_updates_manual(cx);
                                                }
                                            }))
                                            .child(if self.update_downloading {
                                                locale.t(TextKey::CommonUpdating).to_owned()
                                            } else if self.available_update.is_some() {
                                                locale.t(TextKey::UpdateNow).to_owned()
                                            } else {
                                                update_btn_label
                                            }),
                                    ),
                            )
                            .child(cell_divider())
                            .child(
                                div()
                                    .h(px(48.0))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                svg()
                                                    .path("icons/rotate-ccw.svg")
                                                    .size(px(15.0))
                                                    .text_color(rgb(palette.text_muted)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.text_primary))
                                                    .child(locale.t(TextKey::SettingsReset)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("settings-reset-btn")
                                            .min_h(px(28.0))
                                            .py_0p5()
                                            .px_3()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .bg(rgb(palette.canvas_bg))
                                            .border_1()
                                            .border_color(rgb(palette.border_color))
                                            .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(rgb(palette.text_primary))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.reset_settings_to_default(cx);
                                            }))
                                            .child(locale.t(TextKey::CommonReset)),
                                    ),
                            )
                            .child(cell_divider())
                            .child(
                                div()
                                    .h(px(48.0))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                svg()
                                                    .path("icons/info.svg")
                                                    .size(px(15.0))
                                                    .text_color(rgb(palette.text_muted)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(palette.text_primary))
                                                    .child(locale.t(TextKey::SettingsFeedback)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("settings-feedback-btn")
                                            .min_h(px(28.0))
                                            .py_0p5()
                                            .px_3()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .bg(rgb(palette.canvas_bg))
                                            .border_1()
                                            .border_color(rgb(palette.border_color))
                                            .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(rgb(palette.text_primary))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Err(err) = open_map_url(updater::ISSUES_PAGE)
                                                {
                                                    this.show_toast(err, true, cx);
                                                }
                                            }))
                                            .child("GitHub Issues ↗"),
                                    ),
                            ),
                    ),
            );

        if let Some(ref info) = self.available_update {
            let can_auto = info.can_auto_upgrade();
            let note_lines = updater::format_notes_for_ui(&info.notes);
            let mut update_card = div()
                .rounded_xl()
                .bg(rgb(palette.surface_bg))
                .border_1()
                .border_color(rgb(palette.border_color))
                .p_4()
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child(locale.fmt_new_version(&info.version)),
                                )
                                .child(div().text_xs().text_color(rgb(palette.text_muted)).child(
                                    format!("v{} → v{}", updater::CURRENT_VERSION, info.version),
                                )),
                        )
                        .child(
                            div()
                                .id("settings-update-web-btn")
                                .min_h(px(24.0))
                                .py_0p5()
                                .px_2()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(palette.border_color))
                                .bg(rgb(palette.canvas_bg))
                                .hover(move |s| s.bg(rgb(palette.hover_bg)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(palette.text_muted))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_update_release_page(cx);
                                }))
                                .child(locale.t(TextKey::SettingsReleaseLink)),
                        ),
                );

            if !note_lines.is_empty() {
                // 不再设置内层 `max_h` 与独立滚动，避免与外层 `settings-scroll-body` 发生双重滚动打架。
                let mut notes_box = div()
                    .id("settings-update-notes")
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(palette.canvas_bg))
                    .border_1()
                    .border_color(rgb(palette.border_color))
                    .flex()
                    .flex_col()
                    .gap_1p5();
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
                update_card = update_card.child(notes_box);
            }

            if self.update_downloading {
                let (stage, downloaded, total) = self
                    .update_progress
                    .as_ref()
                    .map_or((0, 0, 0), |p| p.snapshot());
                let (status_left, status_right, bar_ratio) = match stage {
                    0 => (
                        locale.t(TextKey::UpdatePreparingDownload).to_owned(),
                        String::new(),
                        0.06_f32,
                    ),
                    1 => {
                        let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                        let dl_prefix = locale.t(TextKey::UpdateDownloading);
                        if total > 0 {
                            let tot_mb = total as f64 / (1024.0 * 1024.0);
                            let ratio = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
                            (
                                format!("{dl_prefix} · {dl_mb:.1} / {tot_mb:.1} MB"),
                                format!("{:.0}%", ratio * 100.0),
                                ratio,
                            )
                        } else {
                            (
                                format!("{dl_prefix} · {dl_mb:.1} MB"),
                                String::new(),
                                0.35_f32,
                            )
                        }
                    }
                    2 => (
                        locale.t(TextKey::UpdateVerifying).to_owned(),
                        "100%".to_owned(),
                        1.0_f32,
                    ),
                    _ => (
                        locale.t(TextKey::UpdateLaunching).to_owned(),
                        "100%".to_owned(),
                        1.0_f32,
                    ),
                };
                update_card = update_card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .child(div().text_color(rgb(palette.text_muted)).child(status_left))
                                .child(div().text_color(rgb(palette.accent)).child(status_right)),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(palette.track_bg))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(bar_ratio))
                                        .rounded_full()
                                        .bg(rgb(palette.accent)),
                                ),
                        ),
                );
            } else if let Some(ref err) = self.update_error {
                update_card =
                    update_card.child(div().text_xs().text_color(rgb(0xe57373)).child(err.clone()));
            }

            let mut footer = div().flex().items_center().gap_3();
            if cfg!(target_os = "windows") && !can_auto {
                footer = footer.justify_between().child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.text_muted))
                        .child(locale.t(TextKey::UpdatePortableHint)),
                );
            } else {
                footer = footer.justify_end();
            }
            update_card = update_card.child(
                footer.child(
                    div()
                        .id("settings-update-now-btn")
                        .min_h(px(30.0))
                        .py_0p5()
                        .px_4()
                        .flex_shrink_0()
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
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_update_download(cx);
                        }))
                        .child(if self.update_downloading {
                            locale.t(TextKey::CommonUpdating)
                        } else if can_auto {
                            locale.t(TextKey::UpdateNow)
                        } else {
                            locale.t(TextKey::CommonDownload)
                        }),
                ),
            );

            content = content.child(update_card);
        }
        content
    }

    pub(super) fn render_settings_shortcuts_tab(
        &self,
        mut content: Stateful<Div>,
        palette: ThemePalette,
    ) -> Stateful<Div> {
        use super::shortcuts::{KEYCAP_MONO_FONT, SHORTCUT_GROUPS};

        let locale = self.locale();

        let key_cap = |text: String| {
            div()
                .min_w(px(24.0))
                .min_h(px(22.0))
                .py_0p5()
                .px_1p5()
                .rounded_md()
                .bg(rgb(palette.canvas_bg))
                .border_1()
                .border_color(rgb(palette.border_color))
                .flex()
                .items_center()
                .justify_center()
                .font_family(KEYCAP_MONO_FONT)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.text_primary))
                .child(text)
        };

        for group in SHORTCUT_GROUPS {
            let mut card = div()
                .rounded_xl()
                .bg(rgb(palette.surface_bg))
                .border_1()
                .border_color(rgb(palette.border_color))
                .overflow_hidden()
                .flex()
                .flex_col();

            for (idx, entry) in group.entries.iter().enumerate() {
                if idx > 0 {
                    card = card.child(settings_cell_divider(palette));
                }
                let mut caps = div().flex().items_center().gap_1();
                for token in entry.tokens {
                    if let Some(text) = token.resolve(locale) {
                        caps = caps.child(key_cap(text));
                    } else {
                        caps = caps.child(
                            div()
                                .px_0p5()
                                .text_xs()
                                .text_color(rgb(palette.text_muted))
                                .child("/"),
                        );
                    }
                }
                card = card.child(
                    div()
                        .h(px(40.0))
                        .px_4()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.text_primary))
                                .child(entry.label(locale)),
                        )
                        .child(caps),
                );
            }

            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .px_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_muted))
                            .child(group.title(locale)),
                    )
                    .child(card),
            );
        }

        content
    }
}
