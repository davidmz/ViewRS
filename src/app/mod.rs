//! ViewRS 主界面视图与交互控制器模块入口。
//!
//! 采用干净克制的极简双主题设计语言，按功能域拆分为主题常量、通用小组件、
//! 工具栏/浮层、视口与键鼠输入、文件弹窗、设置中心、图片编辑、批量导出与打印等子模块。

mod context_menu;
mod editor_dialog;
mod export_dialog;
mod file_dialogs;
mod motion;
mod ocr_panel;
mod print_dialog;
mod render;
mod settings_dialog;
mod settings_tabs_display;
mod settings_tabs_system;
mod shortcuts;
mod theme;
mod toolbar;
mod viewport_input;
mod widgets;

use std::borrow::Cow;
use std::collections::{BTreeSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant, SystemTime};

use arboard::{Clipboard, ImageData};
use gpui::{
    App, Context, FocusHandle, Focusable, KeyDownEvent, Keystroke, Modifiers, Pixels,
    PlatformInput, Point, RenderImage, ScrollHandle, Window,
};

use motion::{FadeState, ToastAnimState, ZoomAnimState};
pub use theme::ThemeMode;
use theme::{CropDragMode, SettingsTab, TOAST_ERROR_DURATION, TOAST_INFO_DURATION, TransitionPrev};
use widgets::{current_viewport_size, sanitize_toast_message};

use crate::associations::ExtensionStatus;
use crate::cache::{ImageCache, Preloader, THUMBNAIL_MAX_EDGE, ThumbnailCache, ThumbnailLoader};
use crate::decoder::{self, DecodedImage, Rotation};
use crate::editor::{EditAdjustments, ExportSettings};
use crate::i18n::{Locale, TextKey};
use crate::metadata::ImageMetadata;
use crate::ocr::{OcrLanguage, OcrLineBox};
use crate::print;
use crate::scanner;
use crate::settings::{AppSettings, ImageOpenZoom, ToolbarWakeMode, TransitionMode};
use crate::updater::{self, UpdateInfo};
use crate::viewer::{FitMode, Viewport};

/// 打印/导出「自选」列表每页渲染上限（防止数千张图的目录一次性构建过多节点）。
pub(super) const PICKER_PAGE_SIZE: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SharpViewportKey {
    pub(super) image_ptr: usize,
    pub(super) rotation_turns: u8,
    pub(super) flip_h: bool,
    pub(super) frame_w_phys: i32,
    pub(super) frame_h_phys: i32,
    pub(super) rel_l_phys: i32,
    pub(super) rel_t_phys: i32,
    pub(super) dst_w: u32,
    pub(super) dst_h: u32,
}

pub struct ViewRsApp {
    focus_handle: FocusHandle,
    files: Vec<PathBuf>,
    current_index: usize,
    rotation_turns: u8,
    pub(super) flip_h: bool,
    current_image: Option<Arc<DecodedImage>>,
    displayed_path: Option<PathBuf>,
    /// 放大升级为高分辨率纹理时保留原 `2048px` 显示代理，避免被预加载挤出缓存导致缩回适应窗口时无法 0ms 回切释放。
    upgraded_from_proxy: Option<Arc<DecodedImage>>,
    /// 当前超长图活动切片源（`Arc::as_ptr`）与视口内已物化的切片 GPU 纹理表（离屏即时 `drop_image` 回收）。
    active_strip_source: Option<usize>,
    active_strip_tiles: std::collections::HashMap<usize, Arc<RenderImage>>,
    /// 放大 > 105% 静止时由后台 SIMD `CatmullRom` 生成的视口级锐化纹理（1 屏 ~8–14 MB，平移/切图即时回收）。
    sharp_viewport_tile: Option<(SharpViewportKey, Arc<RenderImage>)>,
    sharp_viewport_pending: Option<SharpViewportKey>,
    sharp_viewport_gen: u64,
    loading_preview: Option<(Arc<RenderImage>, f32, f32)>,
    load_error: Option<String>,
    metadata: Option<ImageMetadata>,
    cache: ImageCache,
    preloader: Preloader,
    thumbs: ThumbnailCache,
    thumb_loader: ThumbnailLoader,
    last_thumb_revision: u64,
    thumb_poll_generation: u64,
    viewport: Viewport,
    theme: ThemeMode,
    show_info: bool,
    info_show_more: bool,
    show_ocr_panel: bool,
    ocr_loading: bool,
    ocr_generation: u64,
    ocr_lines: Vec<OcrLineBox>,
    ocr_sel_anchor: Option<(usize, usize)>,
    ocr_sel_focus: Option<(usize, usize)>,
    ocr_selecting: bool,
    ocr_single_line_copy: bool,
    ocr_languages: Vec<OcrLanguage>,
    ocr_selected_lang: Option<String>,
    ocr_source_path: Option<PathBuf>,
    ocr_source_turns: u8,
    show_checkerboard: bool,
    show_filmstrip: bool,
    slideshow_active: bool,
    slideshow_paused: bool,
    slideshow_entered_fullscreen: bool,
    slideshow_generation: u64,
    slideshow_last_step: Instant,
    slideshow_hud_visible: bool,
    slideshow_hud_hovered: bool,
    slideshow_hud_timer_active: bool,
    slideshow_hud_fade: FadeState,
    chrome_visible: bool,
    chrome_hide_timer_active: bool,
    chrome_hovered: bool,
    chrome_fade: FadeState,
    peeking_top_bar: bool,
    frameless_fit_mode: bool,
    pre_frameless_size: Option<(f32, f32)>,
    frameless_budget_size: Option<(f32, f32)>,
    frameless_bounds_gen: u64,
    frameless_aspect_snap_seq: u64,
    pending_frameless_resize: bool,
    nav_buttons_visible: bool,
    nav_hide_timer_active: bool,
    nav_hovered: bool,
    nav_fade: FadeState,
    info_fade: FadeState,
    chrome_wake_anchor: Option<Point<Pixels>>,
    zoom_anim: Option<ZoomAnimState>,
    transition_pending: bool,
    transition_start: Option<Instant>,
    transition_dir: i8,
    transition_prev: Option<TransitionPrev>,
    filmstrip_anim_pos: f32,
    filmstrip_anim_vel: f32,
    filmstrip_anim_last_tick: Option<Instant>,
    last_activity: Instant,
    is_dragging: bool,
    last_mouse_pos: Option<Point<Pixels>>,
    window_size: (f32, f32),
    viewport_size: (f32, f32),
    toast: Option<String>,
    toast_anim: Option<ToastAnimState>,
    toast_seq: u64,
    show_print_dialog: bool,
    print_settings: print::PrintSettings,
    available_printers: Vec<String>,
    printers_loading: bool,
    print_submitting: bool,
    print_selected: BTreeSet<usize>,
    print_preview_cursor: usize,
    print_preview_image: Option<Arc<DecodedImage>>,
    print_preview_gen: u64,
    print_show_picker: bool,
    print_picker_page: usize,
    anim_playing: bool,
    anim_frame_idx: usize,
    anim_generation: u64,
    available_update: Option<UpdateInfo>,
    update_checking: bool,
    update_downloading: bool,
    update_progress: Option<Arc<updater::DownloadProgress>>,
    update_error: Option<String>,
    show_whats_new: bool,
    show_export_dialog: bool,
    export_settings: ExportSettings,
    export_selected: BTreeSet<usize>,
    export_preview_cursor: usize,
    export_preview_image: Option<Arc<DecodedImage>>,
    export_preview_gen: u64,
    export_show_picker: bool,
    export_picker_page: usize,
    export_submitting: bool,
    export_from_editor: bool,
    show_editor_dialog: bool,
    editor_base_rgba: Option<Arc<image::RgbaImage>>,
    editor_preview_base: Option<Arc<image::RgbaImage>>,
    editor_source_path: Option<PathBuf>,
    editor_edits: EditAdjustments,
    editor_preview: Option<Arc<RenderImage>>,
    editor_crop_drag: Option<CropDragMode>,
    editor_zoom: f32,
    editor_pan_x: f32,
    editor_pan_y: f32,
    editor_saving: bool,
    editor_loading: bool,
    editor_session_gen: u64,
    clipboard_copying: bool,
    show_assoc_dialog: bool,
    show_sort_dropdown: bool,
    assoc_loading: bool,
    assoc_applying: bool,
    assoc_expand_raw: bool,
    assoc_items: Vec<ExtensionStatus>,
    assoc_selected: BTreeSet<String>,
    assoc_notice: Option<String>,
    assoc_last_refreshed: Option<Instant>,
    show_trash_confirm: bool,
    delete_target_path: Option<PathBuf>,
    show_rename_dialog: bool,
    rename_target_path: Option<PathBuf>,
    rename_focus: FocusHandle,
    rename_stem: String,
    rename_ext: String,
    rename_cursor: usize,
    rename_anchor: usize,
    rename_marked_range: Option<Range<usize>>,
    rename_error: Option<String>,
    rename_selecting: bool,
    rename_text_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    rename_shaped_line: std::rc::Rc<std::cell::RefCell<Option<gpui::ShapedLine>>>,
    settings: AppSettings,
    settings_tab: SettingsTab,
    settings_scroll_handle: ScrollHandle,
    settings_assoc_scroll_handle: ScrollHandle,
    settings_dialog_size: (f32, f32),
    settings_dialog_pos: Option<(f32, f32)>,
    settings_dialog_drag: Option<settings_dialog::SettingsDialogDrag>,
    load_generation: u64,
    scan_generation: u64,
    scan_in_flight: bool,
    full_res_loading_gen: Option<u64>,
    last_nav_dir: i8,
    last_nav_step_at: Option<Instant>,
    sort_generation: u64,
    display_scale_factor: f32,
    always_on_top: bool,
    always_on_top_gen: Arc<AtomicU64>,
    wheel_flip_accum: f32,
    context_menu_pos: Option<Point<Pixels>>,
    context_menu_wallpaper_open: bool,
    context_menu_wallpaper_gen: u64,
    current_file_sig: Option<(PathBuf, u64, Option<SystemTime>)>,
    last_window_active: bool,
    pending_open_paths: VecDeque<PathBuf>,
}

impl Focusable for ViewRsApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

enum SlideshowTimerStep {
    Wait(Duration),
    HideNow,
}

impl ViewRsApp {
    /// 返回当前生效的界面语言。
    #[must_use]
    pub(super) fn locale(&self) -> Locale {
        Locale::resolve(self.settings.language)
    }

    /// 创建主视图（零磁盘阻塞，立即完成轻量状态构造以让系统消息循环毫秒级就绪）。
    pub fn new(settings: AppSettings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cache = ImageCache::default();
        let preloader = Preloader::new(cache.clone());
        let thumbs = ThumbnailCache::default();
        let thumb_loader = ThumbnailLoader::new(thumbs.clone(), cache.clone());
        let last_thumb_revision = thumbs.revision();
        let focus_handle = cx.focus_handle();
        let rename_focus = cx.focus_handle();
        let viewport_size = current_viewport_size(window);
        let display_scale_factor = window.scale_factor().max(1.0);
        let theme = if settings.dark_theme {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };

        let mut app = Self {
            focus_handle,
            files: Vec::new(),
            current_index: 0,
            rotation_turns: 0,
            flip_h: false,
            current_image: None,
            displayed_path: None,
            upgraded_from_proxy: None,
            active_strip_source: None,
            active_strip_tiles: std::collections::HashMap::new(),
            sharp_viewport_tile: None,
            sharp_viewport_pending: None,
            sharp_viewport_gen: 0,
            loading_preview: None,
            load_error: None,
            metadata: None,
            cache,
            preloader,
            thumbs,
            thumb_loader,
            last_thumb_revision,
            thumb_poll_generation: 0,
            viewport: Viewport::new(),
            theme,
            show_info: false,
            info_show_more: false,
            show_ocr_panel: false,
            ocr_loading: false,
            ocr_generation: 0,
            ocr_lines: Vec::new(),
            ocr_sel_anchor: None,
            ocr_sel_focus: None,
            ocr_selecting: false,
            ocr_single_line_copy: false,
            ocr_languages: Vec::new(),
            ocr_selected_lang: None,
            ocr_source_path: None,
            ocr_source_turns: 0,
            show_checkerboard: settings.show_checkerboard,
            show_filmstrip: settings.show_filmstrip,
            slideshow_active: false,
            slideshow_paused: false,
            slideshow_entered_fullscreen: false,
            slideshow_generation: 0,
            slideshow_last_step: Instant::now(),
            slideshow_hud_visible: false,
            slideshow_hud_hovered: false,
            slideshow_hud_timer_active: false,
            slideshow_hud_fade: FadeState::new(0.0),
            chrome_visible: !settings.toolbar_disabled(),
            chrome_hide_timer_active: false,
            chrome_hovered: false,
            chrome_fade: FadeState::new(if settings.toolbar_disabled() {
                0.0
            } else {
                1.0
            }),
            peeking_top_bar: false,
            frameless_fit_mode: false,
            pre_frameless_size: None,
            frameless_budget_size: None,
            frameless_bounds_gen: 0,
            frameless_aspect_snap_seq: 0,
            pending_frameless_resize: false,
            nav_buttons_visible: settings.nav_buttons_hide_secs == 0,
            nav_hide_timer_active: false,
            nav_hovered: false,
            nav_fade: FadeState::new(if settings.nav_buttons_hide_secs == 0 {
                1.0
            } else {
                0.0
            }),
            info_fade: FadeState::new(0.0),
            chrome_wake_anchor: None,
            zoom_anim: None,
            transition_pending: false,
            transition_start: None,
            transition_dir: 0,
            transition_prev: None,
            filmstrip_anim_pos: 0.0,
            filmstrip_anim_vel: 0.0,
            filmstrip_anim_last_tick: None,
            last_activity: Instant::now(),
            is_dragging: false,
            last_mouse_pos: None,
            window_size: viewport_size,
            viewport_size,
            toast: None,
            toast_anim: None,
            toast_seq: 0,
            show_print_dialog: false,
            print_settings: print::PrintSettings::default(),
            available_printers: Vec::new(),
            printers_loading: false,
            print_submitting: false,
            print_selected: BTreeSet::new(),
            print_preview_cursor: 0,
            print_preview_image: None,
            print_preview_gen: 0,
            print_show_picker: false,
            print_picker_page: 0,
            anim_playing: settings.anim_auto_play,
            anim_frame_idx: 0,
            anim_generation: 0,
            available_update: None,
            update_checking: false,
            update_downloading: false,
            update_progress: None,
            update_error: None,
            show_whats_new: false,
            show_export_dialog: false,
            export_settings: ExportSettings::default(),
            export_selected: BTreeSet::new(),
            export_preview_cursor: 0,
            export_preview_image: None,
            export_preview_gen: 0,
            export_show_picker: false,
            export_picker_page: 0,
            export_submitting: false,
            export_from_editor: false,
            show_editor_dialog: false,
            editor_base_rgba: None,
            editor_preview_base: None,
            editor_source_path: None,
            editor_edits: EditAdjustments::default(),
            editor_preview: None,
            editor_crop_drag: None,
            editor_zoom: 1.0,
            editor_pan_x: 0.0,
            editor_pan_y: 0.0,
            editor_saving: false,
            editor_loading: false,
            editor_session_gen: 0,
            clipboard_copying: false,
            show_assoc_dialog: false,
            show_sort_dropdown: false,
            assoc_loading: false,
            assoc_applying: false,
            assoc_expand_raw: false,
            assoc_items: Vec::new(),
            assoc_selected: BTreeSet::new(),
            assoc_notice: None,
            assoc_last_refreshed: None,
            show_trash_confirm: false,
            delete_target_path: None,
            show_rename_dialog: false,
            rename_target_path: None,
            rename_focus,
            rename_stem: String::new(),
            rename_ext: String::new(),
            rename_cursor: 0,
            rename_anchor: 0,
            rename_marked_range: None,
            rename_error: None,
            rename_selecting: false,
            rename_text_bounds: std::rc::Rc::new(std::cell::Cell::new(None)),
            rename_shaped_line: std::rc::Rc::new(std::cell::RefCell::new(None)),
            settings,
            settings_tab: SettingsTab::Appearance,
            settings_scroll_handle: ScrollHandle::new(),
            settings_assoc_scroll_handle: ScrollHandle::new(),
            settings_dialog_size: (760.0, 540.0),
            settings_dialog_pos: None,
            settings_dialog_drag: None,
            load_generation: 0,
            scan_generation: 0,
            scan_in_flight: false,
            full_res_loading_gen: None,
            last_nav_dir: 1,
            last_nav_step_at: None,
            sort_generation: 0,
            display_scale_factor,
            always_on_top: false,
            always_on_top_gen: Arc::new(AtomicU64::new(0)),
            wheel_flip_accum: 0.0,
            context_menu_pos: None,
            context_menu_wallpaper_open: false,
            context_menu_wallpaper_gen: 0,
            current_file_sig: None,
            last_window_active: true,
            pending_open_paths: VecDeque::new(),
        };

        if updater::consume_just_upgraded_version().is_some() {
            app.show_whats_new = true;
        }
        app.schedule_auto_update_check(cx);

        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |app, _cx| {
                    app.save_window_state(window);
                });
            }
            true
        });

        window.focus(&app.focus_handle, cx);
        app
    }

    /// 注入冷启动阶段后台并行预解码完成的图片，避免首次 `open_path` 阻塞主线程。
    pub fn seed_predecoded(&self, path: PathBuf, decoded: Arc<DecodedImage>) {
        self.cache.insert_decoded(path, decoded);
    }

    /// 当前窗口是否已打开任何图片文件。
    #[must_use]
    pub fn has_open_files(&self) -> bool {
        !self.files.is_empty()
    }

    /// 当前目录扫描世代号（用于防止冷启动预解码完成后覆盖用户在启动期间触发的打开操作）。
    #[must_use]
    pub fn scan_generation(&self) -> u64 {
        self.scan_generation
    }

    /// 若当前有模态弹窗打开则暂存外部转发路径，待弹窗关闭后再打开以免破坏弹窗所依赖的文件列表。
    pub fn open_or_queue_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_modal_dialog() {
            self.pending_open_paths.push_back(path);
        } else {
            self.open_path(&path, window, cx);
        }
    }

    pub(super) fn drain_pending_open_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_modal_dialog() || self.pending_open_paths.is_empty() {
            return;
        }
        let mut last = None;
        while let Some(path) = self.pending_open_paths.pop_front() {
            last = Some(path);
        }
        if let Some(path) = last {
            self.open_path(&path, window, cx);
        }
    }

    /// 打开指定图片或文件夹路径（错峰异步扫描，确保数万文件超大目录也能毫秒级首图秒开）。
    ///
    /// - 传入单张图片时：主线程零等待立即解码并显示该图片，同时在后台线程异步扫描同目录全部图片并无缝补全列表与预读。
    /// - 传入文件夹时：后台异步扫描目录（不阻塞窗口渲染），完成后自动加载第 1 张。
    pub fn open_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.viewport_size = current_viewport_size(window);
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.thumb_poll_generation = self.thumb_poll_generation.wrapping_add(1);
        self.export_preview_gen = self.export_preview_gen.wrapping_add(1);
        self.print_preview_gen = self.print_preview_gen.wrapping_add(1);
        let scan_gen = self.scan_generation;
        self.scan_in_flight = true;
        let target_path = path.to_path_buf();

        if target_path.is_file() {
            // 1) 零等待首帧秒开：直接加载当前打开的图片，不受目录文件数量影响。
            self.files = vec![target_path.clone()];
            self.current_index = 0;
            self.filmstrip_anim_pos = 0.0;
            self.filmstrip_anim_vel = 0.0;
            self.filmstrip_anim_last_tick = None;
            self.rotation_turns = 0;
            self.flip_h = false;
            self.clear_toast(cx);
            self.mark_active();
            self.load_current_image(true, None, cx);

            // 2) 错峰后台扫描：异步枚举并按用户设置排序同目录全部图片，完成后无缝补全列表。
            let sort_field = self.settings.sort_field;
            let sort_ascending = self.settings.sort_ascending;
            let scan_task = cx.background_executor().spawn(async move {
                scanner::scan_directory_sorted(&target_path, sort_field, sort_ascending)
            });
            cx.spawn_in(window, async move |this, cx| {
                let result = scan_task.await;
                let _ = this.update_in(cx, |app, window, cx| {
                    if app.scan_generation != scan_gen {
                        return;
                    }
                    app.scan_in_flight = false;
                    match result {
                        Ok((files, index)) if !files.is_empty() => {
                            let export_paths = app.capture_selected_paths(&app.export_selected);
                            let print_paths = app.capture_selected_paths(&app.print_selected);
                            app.files = files;
                            app.export_selected = app.remap_selected_paths(&export_paths);
                            app.print_selected = app.remap_selected_paths(&print_paths);
                            app.current_index = index;
                            app.filmstrip_anim_pos = index as f32;
                            app.filmstrip_anim_vel = 0.0;
                            app.filmstrip_anim_last_tick = None;
                            app.trigger_directional_preload();
                            if app.show_filmstrip && app.files.len() >= 2 {
                                app.thumb_loader.schedule(&app.files, app.current_index);
                                app.start_thumb_watcher(window, cx);
                            }
                            cx.notify();
                        }
                        Ok(_) => {}
                        Err(err) => {
                            log::warn!("后台扫描目录失败：{err}");
                        }
                    }
                });
            })
            .detach();
            return;
        }

        // 打开文件夹：后台异步扫描，防止超大目录卡住窗口主线程。
        self.clear_toast(cx);
        self.mark_active();
        let sort_field = self.settings.sort_field;
        let sort_ascending = self.settings.sort_ascending;
        let scan_task = cx.background_executor().spawn(async move {
            scanner::scan_directory_sorted(&target_path, sort_field, sort_ascending)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = scan_task.await;
            let _ = this.update_in(cx, |app, window, cx| {
                if app.scan_generation != scan_gen {
                    return;
                }
                app.scan_in_flight = false;
                match result {
                    Ok((files, index)) => {
                        let export_paths = app.capture_selected_paths(&app.export_selected);
                        let print_paths = app.capture_selected_paths(&app.print_selected);
                        app.files = files;
                        app.export_selected = app.remap_selected_paths(&export_paths);
                        app.print_selected = app.remap_selected_paths(&print_paths);
                        app.current_index = index;
                        app.filmstrip_anim_pos = index as f32;
                        app.filmstrip_anim_vel = 0.0;
                        app.filmstrip_anim_last_tick = None;
                        app.rotation_turns = 0;
                        app.flip_h = false;
                        app.load_current_image(true, None, cx);
                        if app.show_filmstrip && app.files.len() >= 2 {
                            app.thumb_loader.schedule(&app.files, app.current_index);
                            app.start_thumb_watcher(window, cx);
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        let msg = app.locale().fmt_scan_folder_failed(&err);
                        app.show_toast(msg, true, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// 重命名/删除使在途目录扫描失效后，按指定路径在后台重新扫描并刷新列表。
    fn rescan_directory_async(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        target_path: PathBuf,
    ) {
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.thumb_poll_generation = self.thumb_poll_generation.wrapping_add(1);
        self.scan_in_flight = true;
        let scan_gen = self.scan_generation;
        let sort_field = self.settings.sort_field;
        let sort_ascending = self.settings.sort_ascending;
        let scan_task = cx.background_executor().spawn(async move {
            scanner::scan_directory_sorted(&target_path, sort_field, sort_ascending)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = scan_task.await;
            let _ = this.update_in(cx, |app, window, cx| {
                if app.scan_generation != scan_gen {
                    return;
                }
                app.scan_in_flight = false;
                match result {
                    Ok((files, index)) => {
                        let export_paths = app.capture_selected_paths(&app.export_selected);
                        let print_paths = app.capture_selected_paths(&app.print_selected);
                        app.files = files;
                        app.export_selected = app.remap_selected_paths(&export_paths);
                        app.print_selected = app.remap_selected_paths(&print_paths);
                        app.current_index = index;
                        app.filmstrip_anim_pos = index as f32;
                        app.filmstrip_anim_vel = 0.0;
                        app.filmstrip_anim_last_tick = None;
                        app.rotation_turns = 0;
                        app.flip_h = false;
                        app.load_current_image(true, None, cx);
                        if app.show_filmstrip && app.files.len() >= 2 {
                            app.thumb_loader.schedule(&app.files, app.current_index);
                            app.start_thumb_watcher(window, cx);
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        log::warn!("后台重新扫描目录失败：{err}");
                    }
                }
            });
        })
        .detach();
    }

    fn mark_active(&mut self) {
        if self.settings.toolbar_wake_mode == ToolbarWakeMode::MouseOnly
            && self.settings.toolbar_hide_timeout().is_some()
        {
            return;
        }
        self.last_activity = Instant::now();
        if !self.settings.toolbar_disabled() {
            self.chrome_visible = true;
        }
    }

    fn clear_toast(&mut self, cx: &mut Context<Self>) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        self.toast_anim = None;
        if self.toast.take().is_some() {
            cx.notify();
        }
    }

    fn show_toast(&mut self, message: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        let duration = if is_error {
            TOAST_ERROR_DURATION
        } else {
            TOAST_INFO_DURATION
        };
        self.show_toast_with_duration(message, duration, cx);
    }

    fn show_toast_with_duration(
        &mut self,
        message: impl Into<String>,
        hold_duration: Duration,
        cx: &mut Context<Self>,
    ) {
        let raw = message.into();
        let cleaned = sanitize_toast_message(&raw);
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let seq = self.toast_seq;
        self.toast = Some(cleaned);
        self.toast_anim = Some(ToastAnimState::new(hold_duration));
        cx.notify();

        let enter_ms = if cx.reduce_motion() {
            0
        } else {
            motion::TOAST_ENTER_MS as u64
        };
        let wake_after = hold_duration + Duration::from_millis(enter_ms);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wake_after).await;
            let _ = this.update(cx, |app, cx| {
                if app.toast_seq == seq {
                    if let Some(anim) = app.toast_anim.as_mut() {
                        anim.begin_exit();
                    } else {
                        app.toast = None;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn capture_selected_paths(&self, selected: &BTreeSet<usize>) -> Vec<PathBuf> {
        selected
            .iter()
            .filter_map(|&idx| self.files.get(idx).cloned())
            .collect()
    }

    fn remap_selected_paths(&self, paths: &[PathBuf]) -> BTreeSet<usize> {
        paths
            .iter()
            .filter_map(|path| self.files.iter().position(|p| p == path))
            .collect()
    }

    fn start_thumb_watcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.len() <= 1 || self.thumb_loader.is_idle() {
            return;
        }
        self.thumb_poll_generation = self.thumb_poll_generation.wrapping_add(1);
        let generation = self.thumb_poll_generation;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let keep_going = this.update(cx, |app, cx| {
                    if app.thumb_poll_generation != generation || !app.show_filmstrip {
                        return false;
                    }
                    // 先读取空闲状态再读取修订号：工作线程先写入缩略图/修订号、后标记批次完成，
                    // 因此看到空闲后读取到的修订号一定包含最后一批缩略图，确保最终重绘不会丢失。
                    let idle = app.thumb_loader.is_idle();
                    let rev = app.thumbs.revision();
                    if rev != app.last_thumb_revision {
                        app.last_thumb_revision = rev;
                        cx.notify();
                    }
                    !idle
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// 返回图片在当前显示器 DPI 缩放下的 1:1 物理像素逻辑尺寸（`orig / scale_factor`）。
    ///
    /// 使 `zoom = 1.0 (100%)` 在 Windows 125%/150%/200% 缩放屏与 macOS Retina 200% 屏上均严格对应
    /// 「1 图像素 = 1 物理屏幕像素」，消除非整数倍高分屏双线性插值模糊。
    #[inline]
    pub(super) fn image_logical_size(&self, image: &DecodedImage) -> (f32, f32) {
        let scale = self.display_scale_factor.max(1.0);
        (
            image.orig_width as f32 / scale,
            image.orig_height as f32 / scale,
        )
    }

    pub(super) fn clear_active_strip_tiles(&mut self, cx: &mut Context<Self>) {
        self.active_strip_source = None;
        for (_, tile) in self.active_strip_tiles.drain() {
            cx.drop_image(tile, None);
        }
    }

    pub(super) fn clear_sharp_viewport_tile(&mut self, cx: &mut Context<Self>) {
        self.sharp_viewport_pending = None;
        self.sharp_viewport_gen = self.sharp_viewport_gen.wrapping_add(1);
        if let Some((_, old_tile)) = self.sharp_viewport_tile.take() {
            cx.drop_image(old_tile, None);
        }
    }

    fn drop_decoded_textures(image: &DecodedImage, cx: &mut Context<Self>) {
        if let Some(ref anim) = image.animation {
            for frame in &anim.frames {
                cx.drop_image(Arc::clone(&frame.render_image), None);
            }
        } else {
            cx.drop_image(Arc::clone(&image.render_image), None);
        }
    }

    fn flush_evicted_textures(&self, cx: &mut Context<Self>) {
        for evicted in self.cache.drain_evicted() {
            let kept_by_current = self
                .current_image
                .as_ref()
                .is_some_and(|cur| Arc::ptr_eq(&evicted, cur));
            let kept_by_prev = self
                .transition_prev
                .as_ref()
                .is_some_and(|prev| Arc::ptr_eq(&evicted, &prev.image));
            if !kept_by_current && !kept_by_prev {
                Self::drop_decoded_textures(&evicted, cx);
            }
        }
    }

    fn drop_current_texture_if_replaced(
        &self,
        old: Option<Arc<DecodedImage>>,
        keep: Option<&Arc<DecodedImage>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = old {
            let still_shown = keep.is_some_and(|cur| Arc::ptr_eq(&prev, cur));
            let kept_by_transition = self
                .transition_prev
                .as_ref()
                .is_some_and(|t| Arc::ptr_eq(&prev, &t.image));
            if !still_shown && !kept_by_transition {
                Self::drop_decoded_textures(&prev, cx);
            }
        }
    }

    fn clear_transition_prev(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.transition_prev.take() {
            self.drop_current_texture_if_replaced(
                Some(prev.image),
                self.current_image.as_ref(),
                cx,
            );
        }
    }

    fn capture_transition_prev(&mut self, cx: &mut Context<Self>) {
        self.clear_transition_prev(cx);
        if self.settings.transition_mode == TransitionMode::None {
            return;
        }
        if let Some(image) = self.current_image.as_ref() {
            let (img_w, img_h) = self.image_logical_size(image);
            let draw_w = img_w * self.viewport.zoom();
            let draw_h = img_h * self.viewport.zoom();
            self.transition_prev = Some(TransitionPrev {
                image: Arc::clone(image),
                draw_w,
                draw_h,
                pan_x: self.viewport.pan_x(),
                pan_y: self.viewport.pan_y(),
                frame_id_seed: self.current_index.wrapping_mul(16)
                    + usize::from(self.rotation_turns % 4)
                    + usize::from(self.flip_h) * 8,
            });
        }
    }

    fn drop_preview_texture_if_unique(
        &self,
        old: Option<Arc<DecodedImage>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = old {
            let is_current = self
                .current_image
                .as_ref()
                .is_some_and(|cur| Arc::ptr_eq(&prev, cur));
            if !is_current {
                Self::drop_decoded_textures(&prev, cx);
            }
        }
    }

    fn apply_loaded_image(
        &mut self,
        path: PathBuf,
        decoded: Arc<DecodedImage>,
        reset_viewport: bool,
        transition_dir: Option<i8>,
        cx: &mut Context<Self>,
    ) {
        if transition_dir.is_some() {
            self.capture_transition_prev(cx);
        }
        let mut meta = ImageMetadata::basic_from_path(
            &path,
            decoded.orig_width,
            decoded.orig_height,
            &decoded.format_label,
        );
        if self.show_info {
            meta.load_details(&path);
        }
        if reset_viewport {
            self.zoom_anim = None;
            let remembered = self.settings.remembered_zoom_milli;
            let open_zoom = self.settings.image_open_zoom;
            if self.slideshow_active
                || self.frameless_fit_mode
                || open_zoom == ImageOpenZoom::FitWindow
                || (open_zoom == ImageOpenZoom::Remember && remembered == 0)
            {
                let (img_w, img_h) = self.image_logical_size(&decoded);
                self.viewport
                    .reset_fit(img_w, img_h, self.viewport_size.0, self.viewport_size.1);
            } else {
                let zoom = if open_zoom == ImageOpenZoom::Remember {
                    remembered as f32 / 1000.0
                } else {
                    1.0
                };
                let mode = if (zoom - 1.0).abs() < f32::EPSILON {
                    FitMode::ActualSize
                } else {
                    FitMode::Manual
                };
                self.viewport.set_zoom_pan_mode(zoom, 0.0, 0.0, mode);
            }
        }
        self.displayed_path = Some(path.clone());
        self.current_file_sig = Self::read_file_sig(&path);
        if self.show_filmstrip && !self.thumbs.contains(&path) {
            let thumb = decoder::thumbnail_from_render_image(
                &decoded.render_image,
                decoded.width,
                decoded.height,
                THUMBNAIL_MAX_EDGE,
            );
            self.thumbs.insert(path, thumb);
        }
        let old = self.current_image.replace(decoded);
        self.upgraded_from_proxy = None;
        self.loading_preview = None;
        self.load_error = None;
        self.drop_current_texture_if_replaced(old, self.current_image.as_ref(), cx);
        self.flush_evicted_textures(cx);
        self.metadata = Some(meta);
        self.anim_frame_idx = 0;
        self.anim_playing = self.settings.anim_auto_play;
        if self.anim_playing {
            self.start_animation_loop(cx);
        } else {
            self.anim_generation = self.anim_generation.wrapping_add(1);
        }
        if let Some(dir) = transition_dir {
            self.start_image_transition(dir, cx);
        }
        if self.frameless_fit_mode {
            self.pending_frameless_resize = true;
        }
        self.trigger_directional_preload();
        self.on_image_changed_for_ocr(cx);
        let flush_gen = self.load_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.load_generation == flush_gen && app.cache.has_evicted() {
                    app.flush_evicted_textures(cx);
                }
            });
        })
        .detach();
    }

    /// 关闭当前打开的图片/文件夹会话并回到启动拖放页，保留主窗口（`Cmd/Ctrl+W`）。
    /// 取消全部后台加载任务并释放当前渲染纹理，避免重新打开下一组图片时产生状态残留。
    pub(super) fn close_current_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mark_active();
        self.remember_image_zoom();
        if self.frameless_fit_mode {
            self.exit_frameless_fit(window, false, cx);
        }
        self.stop_slideshow(window, cx, false);
        self.load_generation = self.load_generation.wrapping_add(1);
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.scan_in_flight = false;
        self.thumb_poll_generation = self.thumb_poll_generation.wrapping_add(1);
        self.anim_generation = self.anim_generation.wrapping_add(1);
        self.ocr_generation = self.ocr_generation.wrapping_add(1);
        self.full_res_loading_gen = None;
        self.anim_frame_idx = 0;

        self.clear_active_strip_tiles(cx);
        self.clear_sharp_viewport_tile(cx);
        self.transition_pending = false;
        self.transition_start = None;
        self.clear_transition_prev(cx);
        self.files.clear();
        self.current_index = 0;
        self.rotation_turns = 0;
        self.flip_h = false;
        self.displayed_path = None;
        self.current_file_sig = None;
        self.load_error = None;
        self.metadata = None;
        self.show_info = false;
        self.show_ocr_panel = false;
        self.ocr_loading = false;
        self.ocr_lines.clear();
        self.ocr_sel_anchor = None;
        self.ocr_sel_focus = None;
        self.ocr_selecting = false;
        self.ocr_source_path = None;
        self.context_menu_pos = None;
        self.context_menu_wallpaper_open = false;
        self.context_menu_wallpaper_gen = self.context_menu_wallpaper_gen.wrapping_add(1);
        self.print_selected.clear();
        self.export_selected.clear();
        self.print_preview_cursor = 0;
        self.export_preview_cursor = 0;
        self.loading_preview = None;
        self.upgraded_from_proxy = None;
        self.zoom_anim = None;
        self.is_dragging = false;
        self.chrome_visible = true;

        let old = self.current_image.take();
        self.drop_current_texture_if_replaced(old, None, cx);
        self.flush_evicted_textures(cx);
        cx.notify();
    }

    pub(super) fn read_file_sig(path: &Path) -> Option<(PathBuf, u64, Option<SystemTime>)> {
        let meta = std::fs::metadata(path).ok()?;
        Some((path.to_path_buf(), meta.len(), meta.modified().ok()))
    }

    /// 窗口重新获得焦点时轻量检查当前图是否被外部修改（单次 `stat`，不触碰目录排序热路径）。
    fn check_current_file_modified(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prev) = self.current_file_sig.as_ref() else {
            return;
        };
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };
        if prev.0 != path {
            return;
        }
        let Some(curr) = Self::read_file_sig(&path) else {
            return;
        };
        if curr.1 != prev.1 || curr.2 != prev.2 {
            self.reload_current_image(window, cx, false);
        }
    }

    /// 刷新当前图片（`F5` / `Ctrl+R` / 右键「刷新」）：
    /// - `manual == true`：同时在后台重扫当前目录，完成后显示简短提示。
    /// - `manual == false`：切回窗口检测到的静默重载，遇到外部工具短暂半写入时自动重试一次。
    pub(super) fn reload_current_image(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        manual: bool,
    ) {
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };
        let reset_viewport = self.current_image.is_none() || self.load_error.is_some();
        let prev_file_sig = self.current_file_sig.clone();
        self.cache.invalidate_path(&path);
        self.thumbs.invalidate_path(&path);
        self.flush_evicted_textures(cx);
        self.current_file_sig = None;
        self.load_generation = self.load_generation.wrapping_add(1);
        self.full_res_loading_gen = None;
        let load_gen = self.load_generation;

        if manual {
            self.scan_generation = self.scan_generation.wrapping_add(1);
            let scan_gen = self.scan_generation;
            self.scan_in_flight = true;
            let sort_field = self.settings.sort_field;
            let sort_ascending = self.settings.sort_ascending;
            let scan_target = path.clone();
            let scan_task = cx.background_executor().spawn(async move {
                scanner::scan_directory_sorted(&scan_target, sort_field, sort_ascending)
            });
            cx.spawn_in(window, async move |this, cx| {
                let result = scan_task.await;
                let _ = this.update_in(cx, |app, window, cx| {
                    if app.scan_generation != scan_gen {
                        return;
                    }
                    app.scan_in_flight = false;
                    if let Ok((files, fallback_index)) = result
                        && !files.is_empty()
                    {
                        let active_path = app
                            .displayed_path
                            .clone()
                            .or_else(|| app.files.get(app.current_index).cloned());
                        let export_paths = app.capture_selected_paths(&app.export_selected);
                        let print_paths = app.capture_selected_paths(&app.print_selected);
                        app.files = files;
                        app.export_selected = app.remap_selected_paths(&export_paths);
                        app.print_selected = app.remap_selected_paths(&print_paths);
                        let resolved_index = active_path
                            .as_deref()
                            .and_then(|target| app.files.iter().position(|p| p == target))
                            .unwrap_or(fallback_index.min(app.files.len().saturating_sub(1)));
                        app.current_index = resolved_index;
                        app.filmstrip_anim_pos = resolved_index as f32;
                        app.filmstrip_anim_vel = 0.0;
                        app.filmstrip_anim_last_tick = None;
                        app.trigger_directional_preload();
                        if app.show_filmstrip && app.files.len() >= 2 {
                            app.thumb_loader.schedule(&app.files, app.current_index);
                            app.start_thumb_watcher(window, cx);
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }

        let cache = self.cache.clone();
        let decode_path = path.clone();
        let decode_task = cx.background_executor().spawn(async move {
            let first = cache.get_or_decode(&decode_path);
            if first.is_ok() || manual {
                return first;
            }
            // 外部工具保存时可能先截断再写入，静默重载失败后等待 200ms 重试一次。
            std::thread::sleep(Duration::from_millis(200));
            cache.get_or_decode(&decode_path)
        });

        let locale = self.locale();
        cx.spawn(async move |this, cx| {
            let result = decode_task.await;
            let _ = this.update(cx, |app, cx| {
                if app.load_generation != load_gen {
                    return;
                }
                if !manual && app.has_modal_dialog() {
                    app.current_file_sig = prev_file_sig;
                    return;
                }
                match result {
                    Ok(decoded) => {
                        let dims_changed = app.current_image.as_ref().is_none_or(|prev| {
                            let (pw, ph) = app.image_logical_size(prev);
                            let (nw, nh) = app.image_logical_size(&decoded);
                            (pw - nw).abs() > 0.5 || (ph - nh).abs() > 0.5
                        });
                        app.rotation_turns = 0;
                        app.flip_h = false;
                        app.apply_loaded_image(path, decoded, reset_viewport, None, cx);
                        if !reset_viewport
                            && let Some((img_w, img_h)) = app
                                .current_image
                                .as_ref()
                                .map(|img| app.image_logical_size(img))
                        {
                            if dims_changed {
                                app.zoom_anim = None;
                            }
                            if app.viewport.mode() == FitMode::FitWindow {
                                app.viewport.reset_fit(
                                    img_w,
                                    img_h,
                                    app.viewport_size.0,
                                    app.viewport_size.1,
                                );
                            } else {
                                app.viewport.clamp_pan(
                                    img_w,
                                    img_h,
                                    app.viewport_size.0,
                                    app.viewport_size.1,
                                );
                            }
                        }
                        if manual {
                            app.show_toast(locale.t(TextKey::ViewerRefreshed), false, cx);
                        }
                    }
                    Err(err) => {
                        if manual {
                            app.apply_load_error(&err, cx);
                        } else {
                            // 静默重载两次都失败时保留原签名，后续切回窗口仍可继续检测文件变更。
                            app.current_file_sig = prev_file_sig;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_load_error(&mut self, err: &decoder::DecodeError, cx: &mut Context<Self>) {
        let old = self.current_image.take();
        self.displayed_path = None;
        self.current_file_sig = None;
        self.upgraded_from_proxy = None;
        self.loading_preview = None;
        self.zoom_anim = None;
        self.drop_current_texture_if_replaced(old, None, cx);
        self.flush_evicted_textures(cx);
        self.metadata = None;
        self.load_error = Some(err.to_string());
        self.anim_generation = self.anim_generation.wrapping_add(1);
        self.anim_frame_idx = 0;
        self.on_image_changed_for_ocr(cx);
        self.show_toast(err.to_string(), true, cx);
    }

    fn load_current_image(
        &mut self,
        reset_viewport: bool,
        transition_dir: Option<i8>,
        cx: &mut Context<Self>,
    ) {
        self.remember_image_zoom();
        self.flip_h = false;
        self.load_generation = self.load_generation.wrapping_add(1);
        self.full_res_loading_gen = None;
        self.load_error = None;
        let generation = self.load_generation;

        let now = Instant::now();
        let is_rapid_nav = transition_dir.is_some()
            && self
                .last_nav_step_at
                .is_some_and(|prev| now.duration_since(prev) <= Duration::from_millis(120));
        if transition_dir.is_some() {
            self.last_nav_step_at = Some(now);
        }

        let Some(path) = self.files.get(self.current_index).cloned() else {
            let old = self.current_image.take();
            self.displayed_path = None;
            self.upgraded_from_proxy = None;
            self.loading_preview = None;
            self.drop_current_texture_if_replaced(old, None, cx);
            self.metadata = None;
            self.on_image_changed_for_ocr(cx);
            self.flush_evicted_textures(cx);
            return;
        };

        // 1) 命中内存缓存：主线程零延迟即时切换（< 0.1ms）。
        if let Some(cached) = self.cache.get_rotated(&path, 0) {
            self.apply_loaded_image(path, cached, reset_viewport, transition_dir, cx);
            return;
        }

        // 2) 首次开图（画布尚无图）：常规光栅图同步快速解码，避免首帧空白闪烁。
        //    AVIF 走系统 WinRT/ImageIO，禁止在 Windows STA 主线程同步 `.join()` 以防死锁无响应，
        //    冷启动直接走下方后台异步解码路径。
        if self.current_image.is_none() && !is_avif_path(&path) {
            self.loading_preview = None;
            match self.cache.get_or_decode(&path) {
                Ok(decoded) => {
                    self.apply_loaded_image(path, decoded, reset_viewport, transition_dir, cx);
                }
                Err(err) => self.apply_load_error(&err, cx),
            }
            return;
        }

        // 3) 浏览翻图未命中缓存：若缩略图已在内存中，主画布 0ms 立即用缩略图同步占位，
        //    与底部缩略图栏保持同帧切换；等后台 2048px 清晰版解完后原地无缝替换。
        let preview_shown = if let Some(thumb) = self.thumbs.get(&path) {
            let sz = thumb.size(0);
            let pw = sz.width.0.max(1) as f32;
            let ph = sz.height.0.max(1) as f32;
            if let Some(dir) = transition_dir {
                if self.loading_preview.is_none() {
                    self.capture_transition_prev(cx);
                } else {
                    self.clear_transition_prev(cx);
                }
                self.start_image_transition(dir, cx);
            }
            self.loading_preview = Some((thumb, pw, ph));
            true
        } else {
            self.loading_preview = None;
            false
        };

        if self.frameless_fit_mode {
            self.pending_frameless_resize = true;
        }

        // 单次切换 0ms 立即启动后台解码；高频连按快翻时防抖 45ms，避免过期超大图塞满线程池拖慢最终停留图。
        // 周边预读延后到目标图加载完成后再触发，优先把全部 CPU 留给当前大图。
        let debounce_ms: u64 = if is_rapid_nav { 45 } else { 0 };
        let cache = self.cache.clone();
        let path_for_worker = path.clone();
        let final_transition_dir = if preview_shown { None } else { transition_dir };

        cx.spawn(async move |this, cx| {
            if debounce_ms > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(debounce_ms))
                    .await;
                let still_current = this
                    .read_with(cx, |app, _| app.load_generation == generation)
                    .unwrap_or(false);
                if !still_current {
                    return;
                }
            }

            let result = cx
                .background_executor()
                .spawn(async move { cache.get_or_decode(&path_for_worker) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.load_generation != generation {
                    app.flush_evicted_textures(cx);
                    return;
                }
                match result {
                    Ok(decoded) => {
                        app.apply_loaded_image(
                            path,
                            decoded,
                            reset_viewport,
                            final_transition_dir,
                            cx,
                        );
                    }
                    Err(err) => app.apply_load_error(&err, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_animation(&mut self, cx: &mut Context<Self>) {
        self.mark_active();
        let Some(image) = self.current_image.as_ref() else {
            return;
        };
        if !image.is_animated() {
            return;
        }
        self.anim_playing = !self.anim_playing;
        let locale = self.locale();
        if self.anim_playing {
            self.start_animation_loop(cx);
            self.show_toast(locale.t(TextKey::ViewerResumed), false, cx);
        } else {
            self.anim_generation = self.anim_generation.wrapping_add(1);
            self.show_toast(locale.t(TextKey::ViewerPaused), false, cx);
        }
        cx.notify();
    }

    fn start_animation_loop(&mut self, cx: &mut Context<Self>) {
        self.anim_generation = self.anim_generation.wrapping_add(1);
        let generation = self.anim_generation;

        let Some(anim) = self
            .current_image
            .as_ref()
            .and_then(|img| img.animation.clone())
        else {
            return;
        };
        if anim.len() < 2 || !self.anim_playing {
            return;
        }

        cx.spawn(async move |this, cx| {
            loop {
                let delay = this
                    .update(cx, |app, _cx| {
                        if !app.anim_playing || app.anim_generation != generation {
                            return None;
                        }
                        if app.show_print_dialog {
                            return Some(Duration::from_millis(120));
                        }
                        let cur_anim = app
                            .current_image
                            .as_ref()
                            .and_then(|img| img.animation.as_ref())?;
                        cur_anim.frame_at(app.anim_frame_idx).map(|f| f.delay)
                    })
                    .ok()
                    .flatten();

                let Some(wait) = delay else {
                    break;
                };
                cx.background_executor().timer(wait).await;

                let keep_going = this.update(cx, |app, cx| {
                    if !app.anim_playing || app.anim_generation != generation {
                        return false;
                    }
                    if app.show_print_dialog {
                        return true;
                    }
                    let Some(cur_anim) = app
                        .current_image
                        .as_ref()
                        .and_then(|img| img.animation.as_ref())
                    else {
                        return false;
                    };
                    if cur_anim.len() < 2 {
                        return false;
                    }
                    app.anim_frame_idx = (app.anim_frame_idx + 1) % cur_anim.len();
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn start_image_transition(&mut self, dir: i8, cx: &mut Context<Self>) {
        if self.settings.transition_mode == TransitionMode::None {
            self.transition_pending = false;
            self.transition_start = None;
            self.clear_transition_prev(cx);
            return;
        }
        self.transition_pending = true;
        self.transition_start = None;
        self.transition_dir = dir;
    }

    fn step_image(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.mark_active();
        if self.files.is_empty() {
            return;
        }
        let len = self.files.len() as isize;
        let next = if self.settings.loop_navigation {
            (self.current_index as isize + delta).rem_euclid(len) as usize
        } else {
            let candidate = self.current_index as isize + delta;
            if candidate < 0 {
                let locale = self.locale();
                self.show_toast(locale.t(TextKey::ViewerFirstImage), false, cx);
                return;
            }
            if candidate >= len {
                let locale = self.locale();
                self.show_toast(locale.t(TextKey::ViewerLastImage), false, cx);
                return;
            }
            candidate as usize
        };
        if next != self.current_index {
            let dir = if delta >= 0 { 1 } else { -1 };
            self.last_nav_dir = dir;
            self.current_index = next;
            self.rotation_turns = 0;
            self.flip_h = false;
            self.context_menu_pos = None;
            if self.slideshow_active {
                self.slideshow_last_step = Instant::now();
            }
            self.clear_toast(cx);
            self.load_current_image(true, Some(dir), cx);
            cx.notify();
        }
    }

    fn jump_to_index(&mut self, target: usize, cx: &mut Context<Self>) {
        self.mark_active();
        if self.files.is_empty() {
            return;
        }
        let clamped = target.min(self.files.len() - 1);
        if clamped != self.current_index {
            let dir = if clamped > self.current_index { 1 } else { -1 };
            self.last_nav_dir = dir;
            self.current_index = clamped;
            self.rotation_turns = 0;
            self.flip_h = false;
            self.context_menu_pos = None;
            if self.slideshow_active {
                self.slideshow_last_step = Instant::now();
            }
            self.clear_toast(cx);
            self.load_current_image(true, Some(dir), cx);
            cx.notify();
        }
    }

    /// 打开单张图片对话框（选择后自动加载同文件夹内的全部受支持图片）。
    fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mark_active();
        let locale = self.locale();
        let title = locale.t(TextKey::CommonOpenImage);
        let filter = locale.t(TextKey::ViewerSupportedImages);
        let exts = scanner::supported_extensions();
        let task = cx.background_executor().spawn(async move {
            rfd::FileDialog::new()
                .set_title(title)
                .add_filter(filter, &exts)
                .pick_file()
        });

        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = task.await else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| {
                app.open_path(&path, window, cx);
                if app.show_filmstrip {
                    app.start_thumb_watcher(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 打开文件夹对话框并加载该文件夹内全部受支持图片。
    fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mark_active();
        let title = self.locale().t(TextKey::CommonOpenFolder);
        let task = cx
            .background_executor()
            .spawn(async move { rfd::FileDialog::new().set_title(title).pick_folder() });

        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = task.await else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| {
                app.open_path(&path, window, cx);
                if app.show_filmstrip {
                    app.start_thumb_watcher(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_slideshow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.slideshow_active {
            self.stop_slideshow(window, cx, true);
        } else {
            self.start_slideshow(window, cx);
        }
    }

    fn start_slideshow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_image_zoom();
        self.last_activity = Instant::now();
        let locale = self.locale();
        if self.files.len() <= 1 {
            self.show_toast(locale.t(TextKey::ViewerSlideshowNeedTwo), false, cx);
            return;
        }

        if self.frameless_fit_mode {
            self.exit_frameless_fit(window, false, cx);
        }
        self.show_info = false;
        self.close_ocr_panel(cx);
        self.close_context_menu(cx);

        self.slideshow_active = true;
        self.slideshow_paused = false;
        self.slideshow_last_step = Instant::now();
        self.chrome_visible = false;
        self.nav_buttons_visible = false;

        if self.settings.slideshow_fullscreen && !window.is_fullscreen() {
            self.slideshow_entered_fullscreen = true;
            window.toggle_fullscreen();
        } else {
            self.slideshow_entered_fullscreen = false;
        }

        if let Some(image) = self.current_image.as_ref() {
            let (img_w, img_h) = self.image_logical_size(image);
            let stage = self.stage_size(window);
            self.viewport_size = stage;
            self.zoom_anim = None;
            self.viewport.reset_fit(img_w, img_h, stage.0, stage.1);
        }

        self.wake_slideshow_hud(window, cx);
        let secs = self.settings.slideshow_interval_secs;
        let start_msg = locale.fmt_slideshow_started(secs);
        self.show_toast_with_duration(start_msg, Duration::from_millis(900), cx);
        self.spawn_slideshow_timer(window, cx);
        cx.notify();
    }

    pub(super) fn stop_slideshow(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        show_toast: bool,
    ) {
        if !self.slideshow_active {
            return;
        }
        self.slideshow_active = false;
        self.slideshow_paused = false;
        self.slideshow_generation = self.slideshow_generation.wrapping_add(1);
        self.slideshow_hud_visible = false;
        self.slideshow_hud_hovered = false;
        self.slideshow_hud_timer_active = false;
        self.slideshow_hud_fade.snap(0.0);

        if self.slideshow_entered_fullscreen {
            self.slideshow_entered_fullscreen = false;
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
        }
        if !self.settings.toolbar_disabled() && !self.frameless_fit_mode {
            self.wake_chrome(cx);
        }
        if show_toast {
            let locale = self.locale();
            self.show_toast_with_duration(
                locale.t(TextKey::ViewerSlideshowStopped),
                Duration::from_millis(650),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn toggle_slideshow_pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.slideshow_active {
            return;
        }
        self.slideshow_paused = !self.slideshow_paused;
        let locale = self.locale();
        if self.slideshow_paused {
            self.slideshow_generation = self.slideshow_generation.wrapping_add(1);
            self.show_toast_with_duration(
                locale.t(TextKey::ViewerSlideshowPaused),
                Duration::from_millis(650),
                cx,
            );
        } else {
            self.slideshow_last_step = Instant::now();
            self.spawn_slideshow_timer(window, cx);
            self.show_toast_with_duration(
                locale.t(TextKey::ViewerSlideshowResumed),
                Duration::from_millis(650),
                cx,
            );
        }
        cx.notify();
    }

    fn spawn_slideshow_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.slideshow_generation = self.slideshow_generation.wrapping_add(1);
        let generation = self.slideshow_generation;

        cx.spawn_in(window, async move |this, cx| {
            loop {
                let wait = this
                    .update(cx, |app, _| {
                        if !app.slideshow_active
                            || app.slideshow_paused
                            || app.slideshow_generation != generation
                        {
                            return None;
                        }
                        let interval = app.settings.slideshow_interval();
                        let elapsed = app.slideshow_last_step.elapsed();
                        Some(interval.saturating_sub(elapsed))
                    })
                    .ok()
                    .flatten();
                let Some(wait) = wait else {
                    break;
                };
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                    continue;
                }
                let keep_going = this.update_in(cx, |app, window, cx| {
                    if !app.slideshow_active
                        || app.slideshow_paused
                        || app.slideshow_generation != generation
                    {
                        return false;
                    }
                    if app.has_modal_dialog() {
                        // 弹窗打开期间推迟自动翻图，避免在用户操作弹窗时切换图片。
                        app.slideshow_last_step = Instant::now();
                        return true;
                    }
                    if app.files.len() <= 1 {
                        app.stop_slideshow(window, cx, false);
                        return false;
                    }
                    if !app.settings.loop_navigation && app.current_index + 1 >= app.files.len() {
                        app.stop_slideshow(window, cx, false);
                        let loc = app.locale();
                        app.show_toast(loc.t(TextKey::ViewerSlideshowFinished), false, cx);
                        return false;
                    }
                    app.slideshow_last_step = Instant::now();
                    app.step_image(1, cx);
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// 幻灯片空闲时隐藏系统鼠标光标（GPUI 0.3 未暴露公开 API，派发空按键触发内置自动隐藏，零 unsafe）。
    fn hide_cursor_for_slideshow(window: &mut Window, cx: &mut App) {
        if !cx.is_cursor_visible() || !window.is_window_active() || !window.is_window_hovered() {
            return;
        }
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::none(),
                    key: String::new(),
                    key_char: Some(String::new()),
                },
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
    }

    pub(super) fn wake_slideshow_hud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.slideshow_active {
            return;
        }
        self.last_activity = Instant::now();
        let was_hidden = !self.slideshow_hud_visible;
        self.slideshow_hud_visible = true;
        if was_hidden {
            cx.notify();
        }
        if self.slideshow_hud_timer_active {
            return;
        }
        self.slideshow_hud_timer_active = true;
        cx.spawn_in(window, async move |this, cx| {
            const HUD_IDLE_TIMEOUT: Duration = Duration::from_millis(2400);
            loop {
                let step = this
                    .update(cx, |app, cx| {
                        if !app.slideshow_active {
                            app.slideshow_hud_visible = false;
                            app.slideshow_hud_timer_active = false;
                            return None;
                        }
                        if app.slideshow_hud_hovered || app.has_modal_dialog() {
                            app.last_activity = Instant::now();
                            return Some(SlideshowTimerStep::Wait(Duration::from_millis(350)));
                        }
                        let elapsed = app.last_activity.elapsed();
                        if elapsed >= HUD_IDLE_TIMEOUT {
                            app.slideshow_hud_visible = false;
                            app.slideshow_hud_timer_active = false;
                            app.chrome_wake_anchor = app.last_mouse_pos;
                            cx.notify();
                            Some(SlideshowTimerStep::HideNow)
                        } else {
                            Some(SlideshowTimerStep::Wait(HUD_IDLE_TIMEOUT - elapsed))
                        }
                    })
                    .ok()
                    .flatten();
                match step {
                    None => break,
                    Some(SlideshowTimerStep::Wait(wait)) => {
                        cx.background_executor().timer(wait).await;
                    }
                    Some(SlideshowTimerStep::HideNow) => {
                        let _ = cx.update(|window, cx| {
                            Self::hide_cursor_for_slideshow(window, cx);
                        });
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub(super) fn set_slideshow_hud_hovered(
        &mut self,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.slideshow_hud_hovered = hovered;
        if hovered {
            self.last_activity = Instant::now();
            self.wake_slideshow_hud(window, cx);
        }
    }

    /// 非破坏性水平或垂直镜像翻转当前查看画面（右键菜单与 `Shift+H` / `Shift+V`）。
    pub(super) fn flip_current(&mut self, horizontal: bool, cx: &mut Context<Self>) {
        self.mark_active();
        let Some(image) = self.current_image.as_ref().cloned() else {
            return;
        };
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };
        self.flip_h = !self.flip_h;
        self.rotation_turns = if horizontal {
            (4 - (self.rotation_turns % 4)) % 4
        } else {
            (6 - (self.rotation_turns % 4)) % 4
        };
        let flipped = Arc::new(image.flipped(horizontal));
        if let Some(proxy) = &self.upgraded_from_proxy {
            self.upgraded_from_proxy = Some(Arc::new(proxy.flipped(horizontal)));
        }
        self.clear_active_strip_tiles(cx);
        self.clear_sharp_viewport_tile(cx);
        self.full_res_loading_gen = None;
        self.cache
            .insert_transformed(path, self.rotation_turns, self.flip_h, Arc::clone(&flipped));
        let restart_anim = flipped.is_animated() && self.anim_playing;
        let old = self.current_image.replace(flipped);
        self.drop_current_texture_if_replaced(old, self.current_image.as_ref(), cx);
        self.flush_evicted_textures(cx);
        self.on_image_changed_for_ocr(cx);
        if restart_anim {
            self.start_animation_loop(cx);
        }
        let locale = self.locale();
        self.show_toast(
            if horizontal {
                locale.t(TextKey::ViewerFlippedHorizontal)
            } else {
                locale.t(TextKey::ViewerFlippedVertical)
            },
            false,
            cx,
        );
        cx.notify();
    }

    fn rotate_current(&mut self, direction: Rotation, window: &mut Window, cx: &mut Context<Self>) {
        self.mark_active();
        let Some(image) = self.current_image.as_ref().cloned() else {
            return;
        };
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };

        let next_turns = match direction {
            Rotation::Cw90 => (self.rotation_turns + 1) % 4,
            Rotation::Ccw90 => (self.rotation_turns + 3) % 4,
        };
        let flip_h = self.flip_h;
        let base_for_rotate = self.upgraded_from_proxy.take().unwrap_or(image);
        let rotated = if let Some(cached) = self.cache.get_transformed(&path, next_turns, flip_h) {
            cached
        } else {
            let rotated = Arc::new(base_for_rotate.rotated(direction));
            self.cache
                .insert_transformed(path.clone(), next_turns, flip_h, Arc::clone(&rotated));
            rotated
        };
        self.rotation_turns = next_turns;
        self.clear_active_strip_tiles(cx);
        self.clear_sharp_viewport_tile(cx);

        self.zoom_anim = None;
        let (orig_w, orig_h) = self.image_logical_size(&rotated);
        let stage_size = self.stage_size(window);
        if self.frameless_fit_mode {
            let (budget_w, budget_h) = self
                .frameless_budget_size
                .or(self.pre_frameless_size)
                .unwrap_or(stage_size);
            let (target_w, target_h) =
                Viewport::frameless_window_size(orig_w, orig_h, budget_w, budget_h);
            self.apply_window_bounds(target_w, target_h, false, false, window, cx);
            self.viewport_size = (target_w, target_h);
            self.viewport.reset_fit(orig_w, orig_h, target_w, target_h);
        } else {
            self.viewport_size = stage_size;
            self.viewport
                .reset_fit(orig_w, orig_h, stage_size.0, stage_size.1);
        }
        self.full_res_loading_gen = None;
        if let Some(meta) = self.metadata.as_mut() {
            meta.width = rotated.orig_width;
            meta.height = rotated.orig_height;
        }
        let restart_anim = rotated.is_animated() && self.anim_playing;
        let old = self.current_image.replace(rotated);
        self.displayed_path = Some(path);
        self.drop_current_texture_if_replaced(old, self.current_image.as_ref(), cx);
        self.flush_evicted_textures(cx);
        self.on_image_changed_for_ocr(cx);
        if restart_anim {
            self.start_animation_loop(cx);
        }
        let locale = self.locale();
        self.show_toast(
            match direction {
                Rotation::Cw90 => locale.t(TextKey::ViewerRotatedClockwise),
                Rotation::Ccw90 => locale.t(TextKey::ViewerRotatedCounterClockwise),
            },
            false,
            cx,
        );
        window.refresh();
        cx.notify();
    }

    /// 在后台线程解析完整 RGBA 图像（若传入图像是代理或分条大图，则重新完整解码并应用旋转）。
    pub(super) fn resolve_full_image_rgba(
        image: Option<Arc<DecodedImage>>,
        path: Option<PathBuf>,
        rotation_turns: u8,
    ) -> Option<image::RgbaImage> {
        Self::resolve_full_image_rgba_transformed(image, path, rotation_turns, false)
    }

    /// 在后台线程解析完整 RGBA 图像（若传入图像是代理或分条大图，则重新完整解码并按规范 D4 顺序先水平翻转再顺时针旋转）。
    pub(super) fn resolve_full_image_rgba_transformed(
        image: Option<Arc<DecodedImage>>,
        path: Option<PathBuf>,
        rotation_turns: u8,
        flip_h: bool,
    ) -> Option<image::RgbaImage> {
        if let Some(image) = image.filter(|img| {
            !img.is_proxy
                && img.strips.is_none()
                && img.tile_grid.is_none()
                && img.disk_tiff.is_none()
                && img.width == img.orig_width
                && img.height == img.orig_height
        }) {
            return Some(image.to_rgba_image());
        }
        let path = path?;
        let mut full = decoder::decode_file_full(&path).ok()?;
        if flip_h {
            full = full.flipped(true);
        }
        let turns = rotation_turns % 4;
        for _ in 0..turns {
            full = full.rotated(Rotation::Cw90);
        }
        Some(full.to_rgba_image())
    }

    fn copy_current_to_clipboard(&mut self, cx: &mut Context<Self>) {
        self.mark_active();
        if self.clipboard_copying {
            return;
        }
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };
        let turns = self.rotation_turns % 4;
        let flip_h = self.flip_h;
        let displayed_full = if self.displayed_path.as_deref() == Some(path.as_path()) {
            self.current_image.clone()
        } else {
            None
        };
        self.clipboard_copying = true;

        let task = cx.background_executor().spawn(async move {
            let Some(rgba) = Self::resolve_full_image_rgba_transformed(
                displayed_full,
                Some(path),
                turns,
                flip_h,
            ) else {
                return Ok(false);
            };
            let img_data = ImageData {
                width: rgba.width() as usize,
                height: rgba.height() as usize,
                bytes: Cow::Borrowed(rgba.as_raw()),
            };
            Clipboard::new()
                .and_then(|mut cb| cb.set_image(img_data))
                .map(|()| true)
                .map_err(|err| err.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                app.clipboard_copying = false;
                let locale = app.locale();
                match result {
                    Ok(true) => app.show_toast(locale.t(TextKey::CommonImageCopied), false, cx),
                    Ok(false) => app.show_toast(
                        locale.t(TextKey::ViewerLoadFullForClipboardFailed),
                        true,
                        cx,
                    ),
                    Err(err) => {
                        log::warn!("复制图片到剪贴板失败: {err}");
                        let msg = locale.fmt_clipboard_unavailable(&err);
                        app.show_toast(msg, true, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn copy_current_path_to_clipboard(&mut self, cx: &mut Context<Self>) {
        self.mark_active();
        let Some(path) = self.files.get(self.current_index).cloned() else {
            return;
        };
        let path_str = path.to_string_lossy().into_owned();
        let locale = self.locale();
        match Clipboard::new().and_then(|mut cb| cb.set_text(path_str)) {
            Ok(()) => self.show_toast(locale.t(TextKey::ViewerFilePathCopied), false, cx),
            Err(err) => {
                log::warn!("复制文件路径到剪贴板失败: {err}");
                let msg = locale.fmt_clipboard_unavailable(&err);
                self.show_toast(msg, true, cx);
            }
        }
    }

    fn trigger_directional_preload(&self) {
        if self.files.len() <= 1 {
            return;
        }
        self.preloader
            .schedule_around_dir(&self.files, self.current_index, self.last_nav_dir);
    }

    fn ensure_metadata_details_loaded(&mut self) {
        if let (Some(path), Some(meta)) =
            (self.files.get(self.current_index), self.metadata.as_mut())
        {
            meta.load_details(path);
        }
    }
}

fn is_avif_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("avif"))
}

/// 计算分页器的 `(clamped_page, total_pages, start_idx, end_idx)`。
#[must_use]
pub(super) fn picker_page_range(
    total_items: usize,
    requested_page: usize,
    page_size: usize,
) -> (usize, usize, usize, usize) {
    let per_page = page_size.max(1);
    if total_items == 0 {
        return (0, 1, 0, 0);
    }
    let total_pages = total_items.div_ceil(per_page);
    let page = requested_page.min(total_pages - 1);
    let start = page * per_page;
    let end = (start + per_page).min(total_items);
    (page, total_pages, start, end)
}

/// 删除 `removed_idx` 后同步平移有序选中下标集合（移除被删项并令其后下标减 1）。
#[must_use]
pub(super) fn shift_selection_after_remove(
    selected: &BTreeSet<usize>,
    removed_idx: usize,
) -> BTreeSet<usize> {
    selected
        .iter()
        .copied()
        .filter_map(|idx| match idx.cmp(&removed_idx) {
            std::cmp::Ordering::Less => Some(idx),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(idx - 1),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_avif_path_matches_case_insensitively() {
        assert!(is_avif_path(Path::new("photo.avif")));
        assert!(is_avif_path(Path::new("photo.AVIF")));
        assert!(is_avif_path(Path::new("/tmp/dir/a.AvIf")));
        assert!(!is_avif_path(Path::new("photo.png")));
        assert!(!is_avif_path(Path::new("avif")));
        assert!(!is_avif_path(Path::new("photo.avif.jpg")));
    }

    #[test]
    fn shift_selection_after_remove_drops_deleted_and_shifts_trailing() {
        let selected: BTreeSet<usize> = [0, 2, 3, 5].into_iter().collect();
        assert_eq!(
            shift_selection_after_remove(&selected, 2),
            [0, 2, 4].into_iter().collect()
        );
        assert_eq!(
            shift_selection_after_remove(&selected, 0),
            [1, 2, 4].into_iter().collect()
        );
        assert_eq!(shift_selection_after_remove(&selected, 10), selected);
    }

    #[test]
    fn picker_page_range_clamps_bounds_and_slices_large_lists() {
        assert_eq!(picker_page_range(0, 3, 200), (0, 1, 0, 0));
        assert_eq!(picker_page_range(120, 0, 200), (0, 1, 0, 120));
        assert_eq!(picker_page_range(550, 0, 200), (0, 3, 0, 200));
        assert_eq!(picker_page_range(550, 1, 200), (1, 3, 200, 400));
        assert_eq!(picker_page_range(550, 99, 200), (2, 3, 400, 550));
        assert_eq!(picker_page_range(5, 0, 0), (0, 5, 0, 1));
    }
}
