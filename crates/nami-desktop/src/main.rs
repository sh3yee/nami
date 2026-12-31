#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Pure-Rust native Nami Markdown & Code desktop application built on
//! `lume-markdown-renderer`, `lume-cpui`, `lume-plugin`, and `lume-backend`.

mod viewer_anim;
mod viewer_assets;
mod viewer_dialogs;
mod viewer_export;
mod viewer_field;
mod viewer_files;
mod viewer_find;
mod viewer_ime;
mod viewer_input;
mod viewer_menu;
mod viewer_objects;
mod viewer_palette;
mod viewer_plugins;
mod viewer_settings;
mod viewer_shell;
mod viewer_storage;
mod viewer_watcher;
mod viewer_window;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lume_backend::fs;
use lume_cpui::{Spring, Spring2D, SpringConfig};
use lume_markdown_renderer::{
    Color, EditMode, FontKind, FontSet, FontSpec, ImageWidth, InterfaceStyle, LineEnding, LinkInfo,
    MarkdownEditor, MarkdownStyle, ObjectKind, PaintedView, PluginRegistry, PropertyControl,
    PropertyKind, Rect, Renderer, RowAction, Selection, SourceObject, TableColResize,
    TableScrollBar, discover_bundled_plugins_dir, extract_item_tail, syntax_languages,
};
use percent_encoding::percent_decode_str;
use viewer_anim::{
    ModalBackdropCache, ModalBackdropKey, VISIBLE_EPSILON, release_anim_scratch,
    with_cached_backdrop,
};
use viewer_assets::{Loaded, Loader};
use viewer_dialogs::{
    ConfirmAction, ConfirmDialog, DropKind, DropNoticeBanner, PluginPreviewDialog, PreviewAction,
    paint_file_drop_overlay,
};
use viewer_export::{EmojiPopup, ExportAction, ExportDialog};
use viewer_find::FindBar;
use viewer_menu::{Command, MenuHit, Popup};
use viewer_objects::{
    CalloutPicker, CodeAction, CodeBar, CodeLangPicker, ImageBar, ObjectModal, paint_hint_pill,
};
use viewer_palette::{CommandPalette, PaletteAction, PaletteChoice, PaletteEntry};
use viewer_plugins::{PluginActionOutcome, PluginHost, run_plugin_exec, summarize_exec_output};
use viewer_settings::{SettingsAction, SettingsCategory, SettingsDialog, SettingsSnapshot};
use viewer_shell::{
    MAX_PANEL_W, MIN_PANEL_W, ShellAction, ShellContextMenu, ShellHits, ShellMenuKind, ShellState,
    TabSummary, compute_title_bar_tab_layout, editor_viewport, paint_shell,
};
use viewer_storage::{
    AppPaths, DiskVersion, FileStamp, Fingerprint, InspectorTab, Preferences, SessionRecord,
    SessionTabRecord, SidebarTab, WorkspaceTree, canonical_clean, draft_key_for_path,
    draft_key_for_untitled, list_drafts, load_draft_by_key, load_preferences, load_session,
    read_document, remove_draft, save_preferences, save_session, tr,
};
use viewer_watcher::WorkspaceWatcher;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{CursorIcon, Theme, Window, WindowId};

/// Asynchronous background notifications routed into the main `winit` event loop.
pub(crate) enum AppEvent {
    ImagesLoaded(Loaded),
    WorkspaceChanged,
}

const TITLE: &str = "Nami";
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon-64.png");

fn load_app_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}
const SAMPLE: &str = r#"# 原生 Markdown 编辑

点击这里就可以输入。拖选下面的文字试试格式工具栏，或用 Ctrl+B 加粗、Ctrl+Shift+H 高亮。
Ctrl+S 保存，Ctrl+O 打开文件，Ctrl+Shift+O 打开目录，Ctrl+T 新建标签，Ctrl+\ 切换侧边栏，Ctrl+F 查找替换，Ctrl+/ 切换源码视图。

这是一段可以编辑的 **粗体**、*斜体*、~~删除线~~、==高亮== 和 [链接](https://example.com)。

- [ ] 点击任务框切换勾选
- [x] 中文输入与 Markdown 使用同一份原文

> [!NOTE]
> 按 Ctrl+单击 打开网页链接。按 Ctrl+Z 撤销，按 Ctrl+Y 重做。

## 表格

| 项目 | 说明 |
| --- | --- |
| 文字 | 点击单元格输入，按 Tab 跳到下一格，按 Enter 退出表格 |
| 多选 | 跨格拖选或 Shift+单击多选单元格，按 Delete 清空内容 |
| 公式 | $x^2+y^2$ |

~~~rust
fn main() {
    println!("你好，Markdown");
}
~~~
"#;

fn style_for(theme: Option<Theme>, font_size: f32) -> MarkdownStyle {
    let style = match theme {
        Some(Theme::Dark) => MarkdownStyle::lume_dark(),
        _ => MarkdownStyle::lume_light(),
    };
    style.with_writing_size(font_size)
}

#[cfg(target_os = "windows")]
fn writing_fonts() -> (Vec<FontSpec>, Vec<FontSpec>, Vec<FontSpec>) {
    let Some(system_root) = std::env::var_os("WINDIR") else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let fonts = Path::new(&system_root).join("Fonts");
    (
        vec![FontSpec::Path(fonts.join("times.ttf"))],
        vec![FontSpec::Path(fonts.join("consola.ttf"))],
        vec![FontSpec::Path(fonts.join("simsun.ttc"))],
    )
}

#[cfg(not(target_os = "windows"))]
fn writing_fonts() -> (Vec<FontSpec>, Vec<FontSpec>, Vec<FontSpec>) {
    (
        vec![FontSpec::Name("Times New Roman".into())],
        vec![FontSpec::Name("Consolas".into())],
        Vec::new(),
    )
}

fn tab_strip_layout_key(width: f32, status_bar_enabled: bool, tabs: &[(String, bool)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (width.round() as u32).hash(&mut h);
    status_bar_enabled.hash(&mut h);
    tabs.len().hash(&mut h);
    for (title, dirty) in tabs {
        title.hash(&mut h);
        dirty.hash(&mut h);
    }
    h.finish()
}

pub(crate) struct DocumentTab {
    id: u64,
    pub markdown: MarkdownEditor,
    pub path: Option<PathBuf>,
    pub name: String,
    pub scroll_y: f32,
    pub scroll_spring: Spring,
    pub max_scroll: f32,
    pub loaded_images: Vec<String>,
    pub asset_revision: u64,
    pub disk_stamp: Option<FileStamp>,
    pub disk_fingerprint: Option<Fingerprint>,
    pub externally_modified: bool,
    pub draft_saved_rev: u64,
    pub draft_key: String,
    pub last_edit_at: Option<Instant>,
}

impl DocumentTab {
    fn new(
        id: u64,
        mut markdown: MarkdownEditor,
        path: Option<PathBuf>,
        name: String,
        style: MarkdownStyle,
    ) -> Self {
        markdown.set_style(style);
        let draft_key = path
            .as_deref()
            .map(draft_key_for_path)
            .unwrap_or_else(|| draft_key_for_untitled(id));
        let rev = markdown.revision();
        Self {
            id,
            markdown,
            path,
            name,
            scroll_y: 0.0,
            scroll_spring: Spring::new(0.0, SpringConfig::scroll()),
            max_scroll: 0.0,
            loaded_images: Vec::new(),
            asset_revision: 0,
            disk_stamp: None,
            disk_fingerprint: None,
            externally_modified: false,
            draft_saved_rev: rev,
            draft_key,
            last_edit_at: None,
        }
    }

    pub fn display_title(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.name.clone())
    }
}

struct Viewer {
    tabs: Vec<DocumentTab>,
    active_tab: usize,
    next_tab_id: u64,
    app_paths: AppPaths,
    prefs: Preferences,
    plugins: PluginRegistry,
    plugin_host: PluginHost,
    workspace: WorkspaceTree,
    watcher: WorkspaceWatcher,
    pending_close_tab_ids: VecDeque<u64>,
    pending_bounds_save: Option<Instant>,
    pending_session_save: Option<Instant>,
    hovered_files: Vec<PathBuf>,
    drop_spring: Spring,
    drop_banner: DropNoticeBanner,
    drop_banner_at: Option<Instant>,
    sidebar_open: bool,
    sidebar_spring: Spring,
    sidebar_tab: SidebarTab,
    sidebar_scroll_y: f32,
    inspector_open: bool,
    inspector_spring: Spring,
    inspector_tab: InspectorTab,
    inspector_scroll_y: f32,
    inspector_pill_spring: Spring,
    tab_pill_spring: Spring2D,
    tab_pill_layout_key: u64,
    tab_scroll_x: f32,
    settings_spring: Spring,
    palette_spring: Spring,
    export_spring: Spring,
    confirm_spring: Spring,
    preview_spring: Spring,
    object_modal_spring: Spring,
    find_spring: Spring,
    popup_spring: Spring,
    popup_anim_key: Option<(bool, i32, i32)>,
    code_lang_spring: Spring,
    callout_spring: Spring,
    app_menu_spring: Spring,
    shell_menu_spring: Spring,
    shell_menu_anim_key: Option<(i32, i32)>,
    emoji_spring: Spring,
    modal_backdrop: ModalBackdropCache,
    springs_running: bool,
    last_anim_tick: Instant,
    app_menu_open: bool,
    shell_menu: Option<ShellContextMenu>,
    panel_resize_drag: Option<PanelResizeDrag>,
    last_titlebar_click: Option<Instant>,
    shell_hits: ShellHits,
    editor_rect: Rect,
    status_notice: Option<(String, Instant)>,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    clipboard: Option<arboard::Clipboard>,
    assets: Loader,
    scrollbar: Option<Scrollbar>,
    scroll_drag: Option<f32>,
    cursor: Option<(f32, f32)>,
    cursor_shape: CursorIcon,
    drag_selecting: bool,
    last_click: Option<Click>,
    follow_caret: bool,
    focused: bool,
    ime_route: viewer_ime::ImeRoute,
    ime_area: Option<Rect>,
    modifiers: ModifiersState,
    context_at: Option<(f32, f32)>,
    context_link: Option<LinkInfo>,
    context_object: Option<SourceObject>,
    popup: Option<Popup>,
    popup_focus: Option<usize>,
    popup_keyboard: bool,
    popup_submenu_open: bool,
    popup_submenu_focus: Option<usize>,
    dismiss_toolbar: bool,
    find_bar: FindBar,
    image_bar: ImageBar,
    image_resize_drag: Option<ImageResizeDrag>,
    code_bar: CodeBar,
    code_lang_picker: CodeLangPicker,
    callout_picker: CalloutPicker,
    object_modal: ObjectModal,
    command_palette: CommandPalette,
    settings_dialog: SettingsDialog,
    export_dialog: ExportDialog,
    confirm_dialog: ConfirmDialog,
    plugin_preview: PluginPreviewDialog,
    emoji_popup: EmojiPopup,
    theme_override: Option<bool>,
    font_size: f32,
    caret_blink_anchor: Instant,
    caret_visible: bool,
    table_col_drag: Option<TableColResize<()>>,
    table_bar_drag: Option<TableScrollBar>,
}

#[derive(Clone, Copy)]
enum PanelResizeDrag {
    Left { start_x: f32, start_w: f32 },
    Right { start_x: f32, start_w: f32 },
}

#[derive(Clone, Copy)]
struct ImageResizeDrag {
    source_byte: usize,
    block_end: usize,
    rect: Rect,
    preview_w: f32,
}

#[derive(Clone, Copy)]
struct Click {
    at: (f32, f32),
    time: Instant,
    count: u8,
}

#[derive(Clone, Copy)]
struct Scrollbar {
    thumb: Rect,
    top: f32,
    travel: f32,
    max_scroll: f32,
}

impl Scrollbar {
    fn new(view: PaintedView, viewport: Rect) -> Option<Self> {
        let track = viewport.h - 8.0;
        let max_scroll = view.metrics.max_scroll(viewport.h);
        if track <= 20.0 || max_scroll <= 0.0 {
            return None;
        }
        let height = (track * viewport.h / view.metrics.content_height).clamp(20.0, track);
        let travel = track - height;
        if travel <= 0.0 {
            return None;
        }
        let top = viewport.y + 4.0;
        let y = top + view.scroll_y / max_scroll * travel;
        Some(Self {
            thumb: Rect::new(viewport.right() - 6.0, y, 4.0, height),
            top,
            travel,
            max_scroll,
        })
    }

    fn hit(self, x: f32, y: f32) -> bool {
        Rect::new(self.thumb.x - 4.0, self.thumb.y, 10.0, self.thumb.h).contains(x, y)
    }

    fn paint(
        self,
        frame: &mut lume_markdown_renderer::Frame<'_>,
        viewport: Rect,
        dark: bool,
        active: bool,
    ) {
        let ink = Color::hex(if dark { 0xffffff } else { 0x000000 });
        let alpha = match (dark, active) {
            (true, true) => 0.22,
            (false, true) => 0.18,
            _ => 0.10,
        };
        frame.rect_clipped(self.thumb, ink.alpha(alpha), 2.0, viewport);
    }
}

impl Viewer {
    fn alloc_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    fn active(&self) -> &DocumentTab {
        &self.tabs[self.active_tab]
    }

    fn active_mut(&mut self) -> &mut DocumentTab {
        &mut self.tabs[self.active_tab]
    }

    fn style_for_theme(&self, window_theme: Option<Theme>) -> MarkdownStyle {
        let dark = self
            .theme_override
            .unwrap_or_else(|| window_theme.is_some_and(|t| t == Theme::Dark));
        let theme = if dark { Theme::Dark } else { Theme::Light };
        let active_theme = self
            .prefs
            .active_theme_plugin
            .as_deref()
            .and_then(|id| self.plugins.find_active_theme(id));
        let palette = active_theme.map(|loaded| if dark { loaded.dark } else { loaded.light });
        let dark_code_palette = active_theme.map(|loaded| loaded.dark);
        style_for(Some(theme), self.font_size)
            .with_writing_layout(
                self.font_size,
                self.prefs.line_height,
                self.prefs.writing_width.pixels(),
            )
            .with_syntax_palette(palette)
            .with_dark_code_blocks(self.prefs.dark_code_blocks, dark_code_palette)
    }

    fn plugin_cwd(&self) -> Option<PathBuf> {
        self.workspace.root().map(Path::to_path_buf).or_else(|| {
            self.active()
                .path
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
        })
    }

    fn refresh_plugin_host(&mut self) {
        self.plugin_host.prune_disabled(&self.plugins);
        let cwd = self.plugin_cwd();
        self.plugin_host
            .refresh_status_items(&self.plugins, cwd.as_deref());
        self.plugin_host
            .refresh_file_decorations(&self.plugins, self.workspace.root());
        self.plugin_host
            .refresh_active_panel(&self.plugins, cwd.as_deref());
    }

    fn handle_plugin_outcome(&mut self, outcome: PluginActionOutcome) {
        match outcome {
            PluginActionOutcome::Notice(msg) => {
                self.set_status_notice(msg);
            }
            PluginActionOutcome::Preview(payload) => {
                self.app_menu_open = false;
                self.shell_menu = None;
                self.context_at = None;
                self.popup_focus = None;
                self.plugin_preview.open(payload);
                self.sync_overlay_springs();
            }
        }
    }

    fn apply_preview_action(&mut self, action: PreviewAction) {
        match action {
            PreviewAction::Close => {}
            PreviewAction::CopyAll => {
                if let Some(raw) = self.plugin_preview.raw_text()
                    && self.clipboard().and_then(|cb| cb.set_text(raw)).is_ok()
                {
                    self.set_status_notice(tr("已复制预览内容", "Copied preview output"));
                }
            }
            PreviewAction::OpenFile(path) => {
                self.open_or_focus_file(&path);
            }
        }
        self.request_redraw();
    }

    fn any_spring_active(&self) -> bool {
        !self.inspector_pill_spring.is_settled()
            || !self.sidebar_spring.is_settled()
            || !self.inspector_spring.is_settled()
            || !self.tab_pill_spring.is_settled()
            || !self.settings_spring.is_settled()
            || !self.palette_spring.is_settled()
            || !self.export_spring.is_settled()
            || !self.confirm_spring.is_settled()
            || !self.preview_spring.is_settled()
            || !self.object_modal_spring.is_settled()
            || !self.find_spring.is_settled()
            || !self.popup_spring.is_settled()
            || !self.code_lang_spring.is_settled()
            || !self.callout_spring.is_settled()
            || !self.app_menu_spring.is_settled()
            || !self.shell_menu_spring.is_settled()
            || !self.emoji_spring.is_settled()
            || !self.drop_spring.is_settled()
            || self.settings_dialog.any_spring_active()
            || self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| !t.scroll_spring.is_settled())
    }

    fn sync_overlay_springs(&mut self) {
        let any_modal_open = self.settings_dialog.is_open()
            || self.command_palette.is_open()
            || self.export_dialog.is_open()
            || self.confirm_dialog.is_open()
            || self.object_modal.is_open()
            || self.plugin_preview.is_open();
        if any_modal_open {
            // Dismiss transient menus immediately when a modal opens so no fading menu ghost
            // lingers or gets captured behind the frosted modal backdrop.
            if self.app_menu_open || self.app_menu_spring.value() > 0.0 {
                self.app_menu_open = false;
                self.app_menu_spring.snap(0.0);
            }
            if self.shell_menu.is_some() || self.shell_menu_spring.value() > 0.0 {
                self.shell_menu = None;
                self.shell_menu_anim_key = None;
                self.shell_menu_spring.snap(0.0);
            }
            if self.context_at.is_some() || self.popup_spring.value() > 0.0 {
                self.context_at = None;
                self.popup_anim_key = None;
                self.popup_spring.snap(0.0);
            }
        }

        sync_reversible_spring(&mut self.settings_spring, self.settings_dialog.is_open());
        sync_reversible_spring(&mut self.palette_spring, self.command_palette.is_open());
        sync_reversible_spring(&mut self.export_spring, self.export_dialog.is_open());
        sync_reversible_spring(&mut self.find_spring, self.find_bar.is_open());
        sync_reversible_spring(&mut self.app_menu_spring, self.app_menu_open);

        sync_open_only_spring(&mut self.confirm_spring, self.confirm_dialog.is_open());
        sync_open_only_spring(&mut self.preview_spring, self.plugin_preview.is_open());
        sync_open_only_spring(&mut self.object_modal_spring, self.object_modal.is_open());
        sync_open_only_spring(&mut self.code_lang_spring, self.code_lang_picker.is_open());
        sync_open_only_spring(&mut self.callout_spring, self.callout_picker.is_open());
        sync_open_only_spring(&mut self.emoji_spring, self.emoji_popup.is_open());

        let shell_key = self
            .shell_menu
            .as_ref()
            .map(|m| ((m.x * 0.5).round() as i32, (m.y * 0.5).round() as i32));
        sync_keyed_popover_spring(
            &mut self.shell_menu_spring,
            &mut self.shell_menu_anim_key,
            shell_key,
        );
    }

    fn wake_springs(&mut self) {
        if !self.springs_running {
            self.last_anim_tick = Instant::now();
        }
    }

    fn set_sidebar_open(&mut self, open: bool) {
        self.wake_springs();
        self.sidebar_open = open;
        self.prefs.sidebar_open = open;
        self.sidebar_spring.set_target(if open { 1.0 } else { 0.0 });
    }

    fn set_inspector_open(&mut self, open: bool) {
        self.wake_springs();
        self.inspector_open = open;
        self.prefs.inspector_open = open;
        self.inspector_spring
            .set_target(if open { 1.0 } else { 0.0 });
    }

    fn sync_tab_pill(&mut self, snap: bool) {
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let width = renderer.logical_size().0;
        if width <= 0.0 || self.tabs.is_empty() {
            return;
        }
        let tab_owned: Vec<(String, bool)> = self
            .tabs
            .iter()
            .map(|t| (t.display_title(), t.markdown.is_dirty() || t.path.is_some()))
            .collect();
        let key = tab_strip_layout_key(width, self.prefs.status_bar_enabled, &tab_owned);
        let tab_refs: Vec<(&str, bool)> = tab_owned.iter().map(|(s, d)| (s.as_str(), *d)).collect();
        let layout =
            compute_title_bar_tab_layout(width, &tab_refs, self.prefs.status_bar_enabled, |s| {
                renderer.measure(FontKind::Ui, 12.0, s)
            });
        let x = layout.local_xs.get(self.active_tab).copied().unwrap_or(0.0);
        let w = layout.widths.get(self.active_tab).copied().unwrap_or(96.0);
        // Keep active tab revealed inside the scrollable TitleBar tab viewport.
        let mut next_scroll = self.tab_scroll_x.clamp(0.0, layout.max_scroll_x);
        if x < next_scroll {
            next_scroll = x;
        } else if x + w > next_scroll + layout.viewport_w {
            next_scroll = (x + w - layout.viewport_w).max(0.0);
        }
        self.tab_scroll_x = next_scroll.clamp(0.0, layout.max_scroll_x);

        if snap || self.tab_pill_layout_key != key {
            self.tab_pill_spring.snap(x, w);
            self.tab_pill_layout_key = key;
        } else {
            self.wake_springs();
            self.tab_pill_spring.set_target(x, w);
        }
    }

    fn scroll_tabs_by(&mut self, delta: f32) {
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let width = renderer.logical_size().0;
        if width <= 0.0 || self.tabs.is_empty() {
            return;
        }
        let tab_owned: Vec<(String, bool)> = self
            .tabs
            .iter()
            .map(|t| (t.display_title(), t.markdown.is_dirty() || t.path.is_some()))
            .collect();
        let tab_refs: Vec<(&str, bool)> = tab_owned.iter().map(|(s, d)| (s.as_str(), *d)).collect();
        let layout =
            compute_title_bar_tab_layout(width, &tab_refs, self.prefs.status_bar_enabled, |s| {
                renderer.measure(FontKind::Ui, 12.0, s)
            });
        if layout.max_scroll_x <= 0.5 {
            self.tab_scroll_x = 0.0;
            return;
        }
        let next = (self.tab_scroll_x + delta).clamp(0.0, layout.max_scroll_x);
        if (next - self.tab_scroll_x).abs() > 0.1 {
            self.tab_scroll_x = next;
            self.request_redraw();
        }
    }

    fn apply_code_editor_options(&mut self) {
        let opts = self.prefs.code_editor_options();
        for tab in &mut self.tabs {
            tab.markdown.set_code_editor_options(opts);
        }
    }

    fn sync_inspector_for_active_doc(&mut self) {
        let desired = if self.active().markdown.is_code_file() {
            InspectorTab::Statistics
        } else {
            self.prefs.inspector_tab
        };
        if self.inspector_tab != desired {
            self.wake_springs();
            self.inspector_tab = desired;
            self.inspector_scroll_y = 0.0;
            self.inspector_pill_spring.set_target(match desired {
                InspectorTab::Outline => 0.0,
                InspectorTab::Statistics => 1.0,
            });
        }
    }

    fn submit_focused_plugin_input(&mut self) {
        let Some((panel_id, section_id)) = self.plugin_host.focused_submit_target() else {
            return;
        };
        let cwd = self.plugin_cwd();
        if let Some(msg) = self.plugin_host.submit_panel_input(
            &self.plugins,
            &panel_id,
            &section_id,
            cwd.as_deref(),
        ) {
            self.set_status_notice(msg);
        }
        self.request_redraw();
    }

    fn current_style(&self) -> MarkdownStyle {
        let win_theme = self.window.as_ref().and_then(|w| w.theme());
        self.style_for_theme(win_theme)
    }

    fn set_status_notice(&mut self, msg: impl Into<String>) {
        self.status_notice = Some((msg.into(), Instant::now()));
    }

    fn persist_preferences(&self) {
        let _ = save_preferences(&self.app_paths, &self.prefs);
    }

    fn set_workspace_root(&mut self, dir: PathBuf) {
        let clean = canonical_clean(&dir);
        self.workspace.set_root(clean.clone());
        self.watcher.watch(Some(clean.clone()));
        self.prefs.workspace_dir = Some(clean);
        self.prefs.workspace_section_open = true;
        self.schedule_session_save();
    }

    fn close_workspace(&mut self) {
        if self.workspace.root().is_none() && self.prefs.workspace_dir.is_none() {
            return;
        }
        self.workspace.clear();
        self.watcher.watch(None);
        self.prefs.workspace_dir = None;
        self.sidebar_scroll_y = 0.0;
        self.shell_menu = None;
        self.app_menu_open = false;
        self.persist_preferences();
        self.persist_session();
        self.refresh_plugin_host();
        self.request_redraw();
    }

    fn schedule_session_save(&mut self) {
        self.pending_session_save = Some(Instant::now());
    }

    fn persist_session(&mut self) {
        self.pending_session_save = None;
        let mut session_tabs = Vec::with_capacity(self.tabs.len());
        let mut active_mapped = 0usize;
        for idx in 0..self.tabs.len() {
            // Flush every tab so dirty tabs persist their latest buffer snapshot and
            // tabs undone back to clean delete any stale backup file.
            self.flush_tab_draft(idx);
            let is_dirty = self.tabs[idx].markdown.is_dirty();
            let tab = &self.tabs[idx];
            if tab.path.is_none() && !is_dirty {
                continue;
            }
            if idx == self.active_tab {
                active_mapped = session_tabs.len();
            }
            session_tabs.push(SessionTabRecord {
                path: tab.path.clone(),
                name: tab.display_title(),
                draft_key: is_dirty.then(|| tab.draft_key.clone()),
                scroll_y: tab.scroll_y,
                source_mode: !tab.markdown.is_code_file()
                    && tab.markdown.mode() == EditMode::Source,
            });
        }
        let record = SessionRecord {
            tabs: session_tabs,
            active_index: active_mapped,
            workspace_dir: self.workspace.root().map(Path::to_path_buf),
        };
        let _ = save_session(&self.app_paths, &record);
    }

    fn prepare_tab_switch(&mut self) {
        self.flush_active_draft();
        self.active_mut().markdown.clear_search();
    }

    fn new_tab(&mut self) {
        self.prepare_tab_switch();
        let id = self.alloc_tab_id();
        let style = self.current_style();
        let mut tab = DocumentTab::new(
            id,
            MarkdownEditor::new(""),
            None,
            format!("{} {id}", tr("未命名", "Untitled")),
            style,
        );
        tab.markdown
            .set_code_line_numbers(self.prefs.code_line_numbers);
        tab.markdown
            .set_code_editor_options(self.prefs.code_editor_options());
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.reset_transient_ui();
        self.sync_tab_pill(true);
        self.sync_inspector_for_active_doc();
        self.schedule_session_save();
        self.refresh_title();
        self.request_redraw();
    }

    fn switch_to_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() || idx == self.active_tab {
            return;
        }
        self.prepare_tab_switch();
        self.active_tab = idx;
        let cur_scroll = self.tabs[idx].scroll_y;
        self.tabs[idx].scroll_spring.snap(cur_scroll);
        self.reset_transient_ui();
        self.sync_tab_pill(false);
        self.sync_inspector_for_active_doc();
        self.check_external_changes();
        self.sync_images_if_changed();
        self.schedule_session_save();
        self.refresh_title();
        self.request_redraw();
    }

    fn capture_window_bounds(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        let maximized = window.is_maximized();
        self.prefs.window_maximized = maximized;
        if !maximized && !window.is_minimized().unwrap_or(false) {
            let scale = window.scale_factor();
            let logical = window.inner_size().to_logical::<f64>(scale);
            let w = logical.width.round() as u32;
            let h = logical.height.round() as u32;
            if (640..=4096).contains(&w) && (420..=2560).contains(&h) {
                self.prefs.window_width = Some(w);
                self.prefs.window_height = Some(h);
            }
            if let Ok(pos) = window.outer_position()
                && (-16000..=16000).contains(&pos.x)
                && (-16000..=16000).contains(&pos.y)
            {
                self.prefs.window_x = Some(pos.x);
                self.prefs.window_y = Some(pos.y);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_conflict_dialog(
        &mut self,
        tab_idx: usize,
        path: PathBuf,
        title: String,
        detail: String,
        deleted: bool,
        expected: Option<DiskVersion>,
        local_text: String,
        disk_text: Option<String>,
    ) {
        self.app_menu_open = false;
        self.shell_menu = None;
        self.context_at = None;
        self.popup_focus = None;
        self.confirm_dialog.open_conflict(
            tab_idx, path, title, detail, deleted, expected, local_text, disk_text,
        );
        self.sync_overlay_springs();
        self.request_redraw();
    }

    fn finalize_close_tab(&mut self, idx: usize) -> bool {
        if idx >= self.tabs.len() {
            return false;
        }
        let removed = self.tabs.remove(idx);
        let was_meaningful = removed.path.is_some() || removed.markdown.is_dirty();
        remove_draft(&self.app_paths, &removed.draft_key);
        if self.tabs.is_empty() {
            if !was_meaningful {
                return true;
            }
            // Closing the last real file or edited tab leaves a clean blank canvas instead of
            // abruptly exiting the application.
            let id = self.alloc_tab_id();
            let style = self.current_style();
            let mut blank = DocumentTab::new(
                id,
                MarkdownEditor::new(""),
                None,
                format!("{} {id}", tr("未命名", "Untitled")),
                style,
            );
            blank
                .markdown
                .set_code_line_numbers(self.prefs.code_line_numbers);
            blank
                .markdown
                .set_code_editor_options(self.prefs.code_editor_options());
            self.tabs.push(blank);
            self.active_tab = 0;
        } else if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        }
        self.reset_transient_ui();
        self.sync_tab_pill(true);
        self.sync_inspector_for_active_doc();
        self.check_external_changes();
        self.sync_images_if_changed();
        self.persist_session();
        self.refresh_title();
        self.request_redraw();
        false
    }

    fn process_next_pending_close_tab(&mut self, event_loop: Option<&ActiveEventLoop>) {
        while let Some(tab_id) = self.pending_close_tab_ids.pop_front() {
            if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
                self.request_close_tab(idx, event_loop);
                return;
            }
        }
    }

    fn request_close_tab(&mut self, idx: usize, event_loop: Option<&ActiveEventLoop>) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if !tab.markdown.is_dirty() {
            if self.finalize_close_tab(idx) {
                self.capture_window_bounds();
                self.persist_preferences();
                self.persist_session();
                if let Some(el) = event_loop {
                    el.exit();
                }
                return;
            }
            self.process_next_pending_close_tab(event_loop);
            return;
        }
        if idx != self.active_tab {
            self.switch_to_tab(idx);
        }
        self.app_menu_open = false;
        self.shell_menu = None;
        self.context_at = None;
        self.popup_focus = None;
        let name = self.tabs[idx].display_title();
        self.confirm_dialog.open_unsaved(idx, name);
        self.sync_overlay_springs();
        self.request_redraw();
    }

    /// Hot exit: closing the application window never prompts; it silently snapshots all open
    /// tabs and unsaved edits so the exact workspace restores seamlessly on next launch.
    fn request_close_window(&mut self, event_loop: &ActiveEventLoop) {
        self.pending_close_tab_ids.clear();
        self.capture_window_bounds();
        self.persist_preferences();
        self.persist_session();
        event_loop.exit();
    }

    fn apply_confirm_action(&mut self, action: ConfirmAction, event_loop: &ActiveEventLoop) {
        match action {
            ConfirmAction::Cancel => {
                self.pending_close_tab_ids.clear();
            }
            ConfirmAction::ConflictToggleCompare => {}
            ConfirmAction::UnsavedSave { tab_idx } => {
                if tab_idx < self.tabs.len() && self.save_tab(tab_idx, false) {
                    if self.finalize_close_tab(tab_idx) {
                        self.capture_window_bounds();
                        self.persist_preferences();
                        self.persist_session();
                        event_loop.exit();
                        return;
                    }
                    self.process_next_pending_close_tab(Some(event_loop));
                } else {
                    self.pending_close_tab_ids.clear();
                }
            }
            ConfirmAction::UnsavedDiscard { tab_idx } => {
                if tab_idx < self.tabs.len() {
                    if self.finalize_close_tab(tab_idx) {
                        self.capture_window_bounds();
                        self.persist_preferences();
                        self.persist_session();
                        event_loop.exit();
                        return;
                    }
                    self.process_next_pending_close_tab(Some(event_loop));
                }
            }
            ConfirmAction::ConflictSaveAs { tab_idx } => {
                if tab_idx < self.tabs.len() {
                    self.save_as(tab_idx, true);
                }
            }
            ConfirmAction::ConflictOverwrite {
                tab_idx,
                path,
                expected,
            } => {
                if tab_idx < self.tabs.len() {
                    self.save_to_path(tab_idx, &path, expected, false);
                }
            }
            ConfirmAction::ConflictReload { tab_idx } => {
                if tab_idx < self.tabs.len() {
                    self.reload_tab_from_disk(tab_idx);
                }
            }
        }
        self.request_redraw();
    }

    fn toggle_focus_mode(&mut self) {
        self.prefs.focus_mode = !self.prefs.focus_mode;
        self.app_menu_open = false;
        self.context_at = None;
        self.popup_focus = None;
        let msg = if self.prefs.focus_mode {
            tr(
                "已进入专注模式（按 F11 退出）",
                "Focus mode enabled (F11 to exit)",
            )
        } else {
            tr("已退出专注模式", "Focus mode disabled")
        };
        self.set_status_notice(msg);
        self.persist_preferences();
        self.request_redraw();
    }

    fn toggle_line_ending(&mut self) {
        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        let next = match self.active().markdown.line_ending() {
            LineEnding::CrLf => LineEnding::Lf,
            LineEnding::Lf | LineEnding::Cr => LineEnding::CrLf,
        };
        if self.active_mut().markdown.set_line_ending(next) {
            let label = match next {
                LineEnding::Lf => tr("已切换换行符为 LF", "Line ending set to LF"),
                LineEnding::CrLf => tr("已切换换行符为 CRLF", "Line ending set to CRLF"),
                LineEnding::Cr => tr("已切换换行符为 CR", "Line ending set to CR"),
            };
            self.set_status_notice(label);
            self.after_edit(before, selection, dirty);
        }
        self.request_redraw();
    }

    fn open_export_dialog(&mut self) {
        self.app_menu_open = false;
        self.shell_menu = None;
        self.context_at = None;
        self.popup_focus = None;
        self.callout_picker.close();
        self.code_lang_picker.close();
        self.object_modal.close();
        self.command_palette.close();
        self.settings_dialog.close();
        self.emoji_popup.close();
        self.export_dialog.open();
        self.request_redraw();
    }

    fn apply_export_action(&mut self, action: ExportAction) {
        match action {
            ExportAction::Close => {}
            ExportAction::Export(fmt) => {
                self.export_active_document(fmt);
            }
        }
        self.request_redraw();
    }

    fn open_settings(&mut self, category: Option<SettingsCategory>) {
        self.app_menu_open = false;
        self.shell_menu = None;
        self.context_at = None;
        self.popup_focus = None;
        self.callout_picker.close();
        self.code_lang_picker.close();
        self.object_modal.close();
        self.command_palette.close();
        self.export_dialog.close();
        self.emoji_popup.close();
        self.settings_dialog.open(category);
        if category == Some(SettingsCategory::Plugins) {
            self.plugins.reload();
        }
        self.sync_overlay_springs();
        self.request_redraw();
    }

    fn apply_settings_action(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::Close => {}
            SettingsAction::SelectCategory(cat) => {
                if cat == SettingsCategory::Plugins {
                    self.plugins.reload();
                }
            }
            SettingsAction::SetLanguage(lang) => {
                self.prefs.language = lang;
                lang.apply();
                self.persist_preferences();
                self.set_status_notice(tr("界面语言已切换", "Interface language updated"));
            }
            SettingsAction::SetTabsEnabled(enabled) => {
                self.prefs.tabs_enabled = enabled;
                self.persist_preferences();
            }
            SettingsAction::SetStatusBarEnabled(enabled) => {
                self.prefs.status_bar_enabled = enabled;
                self.app_menu_open = false;
                self.persist_preferences();
            }
            SettingsAction::SetThemeOverride(override_dark) => {
                self.theme_override = override_dark;
                self.prefs.theme_override = override_dark;
                self.apply_visual_style();
                self.persist_preferences();
            }
            SettingsAction::SetLiquidGlass(glass) => {
                self.prefs.liquid_glass = glass;
                self.set_status_notice(if glass {
                    tr("已切换为液态玻璃样式", "Switched to Liquid Glass style")
                } else {
                    tr("已切换为标准样式", "Switched to Standard style")
                });
                self.persist_preferences();
            }
            SettingsAction::SetFocusMode(focus) => {
                self.prefs.focus_mode = focus;
                self.persist_preferences();
            }
            SettingsAction::SetSidebarOpen(open) => {
                self.set_sidebar_open(open);
                self.persist_preferences();
            }
            SettingsAction::SetInspectorOpen(open) => {
                self.set_inspector_open(open);
                self.persist_preferences();
            }
            SettingsAction::SetWritingWidth(width) => {
                self.prefs.writing_width = width;
                self.apply_visual_style();
                self.persist_preferences();
            }
            SettingsAction::SetFontSize(size) => {
                self.font_size = size.clamp(11.0, 28.0);
                self.prefs.font_size = self.font_size;
                self.apply_visual_style();
                self.persist_preferences();
            }
            SettingsAction::SetLineHeight(lh) => {
                self.prefs.line_height = lh.clamp(1.3, 2.2);
                self.apply_visual_style();
                self.persist_preferences();
            }
            SettingsAction::SetCodeLineNumbers(show) => {
                self.prefs.code_line_numbers = show;
                for tab in &mut self.tabs {
                    tab.markdown.set_code_line_numbers(show);
                }
                self.persist_preferences();
            }
            SettingsAction::SetDarkCodeBlocks(dark_cards) => {
                self.prefs.dark_code_blocks = dark_cards;
                self.apply_visual_style();
                self.persist_preferences();
            }
            SettingsAction::SetAutoClosePairs(enabled) => {
                self.prefs.auto_close_pairs = enabled;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeIndentWidth(width) => {
                self.prefs.code_indent_width = width.clamp(2, 8);
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeUseTabs(use_tabs) => {
                self.prefs.code_use_tabs = use_tabs;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeSoftWrap(wrap) => {
                self.prefs.code_soft_wrap = wrap;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeHighlightActiveLine(active_line) => {
                self.prefs.code_highlight_active_line = active_line;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeMatchBrackets(brackets) => {
                self.prefs.code_match_brackets = brackets;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeShowWhitespace(show) => {
                self.prefs.code_show_whitespace = show;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeEditorLineNumbers(show) => {
                self.prefs.code_editor_line_numbers = show;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SetCodeFontSize(size) => {
                self.prefs.code_font_size = size;
                self.apply_code_editor_options();
                self.persist_preferences();
            }
            SettingsAction::SelectThemePlugin(theme_id) => {
                self.prefs.active_theme_plugin = theme_id;
                self.apply_visual_style();
                self.persist_preferences();
            }
            SettingsAction::SetImageFolder(folder) => {
                self.prefs.image_folder = folder;
                self.persist_preferences();
            }
            SettingsAction::TogglePluginEnabled { id, enabled } => {
                self.plugins.set_enabled(&id, enabled);
                self.prefs.disabled_plugins = self.plugins.disabled_ids();
                if !enabled
                    && let Some(active) = self.prefs.active_theme_plugin.as_deref()
                    && self.plugins.find_active_theme(active).is_none()
                {
                    self.prefs.active_theme_plugin = None;
                }
                self.refresh_plugin_host();
                self.apply_visual_style();
                self.persist_preferences();
            }
            SettingsAction::ReloadPlugins => {
                self.reload_plugins();
            }
            SettingsAction::OpenPluginsDir => {
                let dir = self
                    .plugins
                    .plugins_dir()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| self.app_paths.plugins_dir());
                let _ = fs::create_dir_all(&dir);
                let _ = open::that_detached(&dir);
            }
        }
        self.request_redraw();
    }

    fn reload_plugins(&mut self) {
        self.plugins.reload();
        self.refresh_plugin_host();
        self.apply_visual_style();
        let count = self.plugins.plugins().len();
        self.set_status_notice(if lume_i18n::locale() == lume_i18n::Locale::EnUs {
            format!("Plugins rescanned: {count} found")
        } else {
            format!("已扫描插件目录：发现 {count} 个插件")
        });
        self.request_redraw();
    }

    fn open_language_picker(&mut self) {
        self.app_menu_open = false;
        self.context_at = None;
        self.popup_focus = None;
        self.callout_picker.close();
        self.code_lang_picker.close();
        self.object_modal.close();
        let active_id = self.active().markdown.source_language_id();
        let entries: Vec<PaletteEntry> = syntax_languages()
            .iter()
            .map(|lang| {
                let mut exts = lang.extensions.join(" ");
                if lang.id == active_id {
                    exts = format!("当前 {exts}");
                }
                PaletteEntry {
                    label: lang.name.to_owned(),
                    hint: if lang.id == active_id {
                        format!("✓ {}", lang.id)
                    } else {
                        lang.id.to_owned()
                    },
                    keywords: format!("{} {} {}", lang.id, lang.name, exts),
                    choice: PaletteChoice::SetLanguage(lang.id),
                }
            })
            .collect();
        self.command_palette.open(
            tr(
                "搜索并切换语法高亮语言 (如 TypeScript, Rust, JSON)...",
                "Search and switch syntax language (e.g. TypeScript, Rust, JSON)...",
            ),
            entries,
        );
        self.sync_overlay_springs();
        self.request_redraw();
    }

    fn run_palette_choice(&mut self, choice: PaletteChoice) {
        match choice {
            PaletteChoice::Command(cmd) => self.dispatch(cmd),
            PaletteChoice::SetLanguage(lang_id) => {
                let is_md = lang_id == "markdown";
                {
                    let md = &mut self.active_mut().markdown;
                    md.set_source_language(Some(lang_id));
                    if !is_md {
                        md.set_code_file(true);
                    } else {
                        md.set_code_file(false);
                    }
                }
                let name = self.active().markdown.source_language_name();
                self.sync_inspector_for_active_doc();
                self.set_status_notice(if lume_i18n::locale() == lume_i18n::Locale::EnUs {
                    format!("Language mode set to {name}")
                } else {
                    format!("语言模式已切换为 {name}")
                });
                self.refresh_title();
                self.request_redraw();
            }
            PaletteChoice::SelectThemePlugin(theme_id) => {
                let notice = match &theme_id {
                    Some(id) => self
                        .plugins
                        .find_active_theme(id)
                        .map(|t| {
                            if lume_i18n::locale() == lume_i18n::Locale::EnUs {
                                format!("Applied theme plugin: {}", t.name)
                            } else {
                                format!("已应用主题插件：{}", t.name)
                            }
                        })
                        .unwrap_or_else(|| tr("主题插件未启用", "Theme plugin disabled").into()),
                    None => tr("已恢复内置默认代码高亮", "Restored built-in One Pro theme").into(),
                };
                self.prefs.active_theme_plugin = theme_id;
                self.apply_visual_style();
                self.set_status_notice(notice);
                self.persist_preferences();
            }
            PaletteChoice::RunPluginCommand {
                plugin_name,
                title,
                exec,
            } => {
                if !exec.is_empty() {
                    let cwd = self.plugin_cwd();
                    match run_plugin_exec(&exec, cwd.as_deref()) {
                        Ok(lines) => {
                            let summary = summarize_exec_output(&lines);
                            self.set_status_notice(format!("{plugin_name} · {title}: {summary}"));
                        }
                        Err(err) => {
                            self.set_status_notice(format!("{plugin_name} · {title} 失败: {err}"));
                        }
                    }
                    self.refresh_plugin_host();
                } else {
                    self.set_status_notice(format!("{plugin_name}: {title}"));
                }
                self.request_redraw();
            }
        }
    }

    fn open_command_palette(&mut self) {
        self.app_menu_open = false;
        self.context_at = None;
        self.popup_focus = None;
        self.callout_picker.close();
        self.code_lang_picker.close();
        self.object_modal.close();
        let dark = self.active().markdown.style().dark;
        let glass = self.prefs.liquid_glass;
        let focus = self.prefs.focus_mode;
        let source = self.active().markdown.mode() == EditMode::Source;
        let cmd_entry =
            |label: String, hint: &str, keywords: &str, command: Command| PaletteEntry {
                label,
                hint: hint.to_owned(),
                keywords: keywords.to_owned(),
                choice: PaletteChoice::Command(command),
            };
        let mut entries = vec![
            cmd_entry(
                tr("新建文档", "New Document").into(),
                "Ctrl+T",
                "new file tab document 新建 标签 文档",
                Command::NewTab,
            ),
            cmd_entry(
                tr("打开文件…", "Open File…").into(),
                "Ctrl+O",
                "open file 打开 文件",
                Command::Open,
            ),
            cmd_entry(
                if self.workspace.root().is_some() {
                    tr("更换文件夹（工作区）…", "Switch Folder (Workspace)…").into()
                } else {
                    tr("打开文件夹（工作区）…", "Open Folder (Workspace)…").into()
                },
                "",
                "open switch change folder workspace repo directory 打开 更换 切换 文件夹 工作区 仓库",
                Command::OpenFolder,
            ),
            cmd_entry(
                tr("保存当前文档", "Save Document").into(),
                "Ctrl+S",
                "save write 保存",
                Command::Save,
            ),
            cmd_entry(
                tr("另存为…", "Save As…").into(),
                "Ctrl+Shift+S",
                "save as 另存为",
                Command::SaveAs,
            ),
            cmd_entry(
                tr("关闭当前标签", "Close Active Tab").into(),
                "Ctrl+W",
                "close tab 关闭 标签",
                Command::CloseActiveTab,
            ),
            cmd_entry(
                tr("打开偏好设置…", "Open Preferences…").into(),
                "Ctrl+,",
                "preferences settings options 偏好 设置 配置",
                Command::OpenSettings,
            ),
            cmd_entry(
                tr(
                    "导出文档（HTML / PNG / PDF）…",
                    "Export Document (HTML / PNG / PDF)…",
                )
                .into(),
                "Ctrl+Alt+E",
                "export html png pdf print 导出 网页 图片",
                Command::OpenExportDialog,
            ),
            cmd_entry(
                tr(
                    "插件管理（主题与工具插件）…",
                    "Manage Plugins (Themes & Tools)…",
                )
                .into(),
                "",
                "plugins extensions theme git 插件 扩展 管理",
                Command::OpenPluginsSettings,
            ),
            cmd_entry(
                tr("切换语言模式…", "Change Language Mode…").into(),
                "Ctrl+Shift+P",
                "language syntax mode code 语言 语法 高亮 代码",
                Command::OpenLanguagePicker,
            ),
            cmd_entry(
                tr("切换换行符（LF / CRLF）", "Toggle Line Ending (LF / CRLF)").into(),
                "",
                "eol line ending lf crlf 换行符",
                Command::ToggleLineEnding,
            ),
            cmd_entry(
                if focus {
                    tr("退出专注模式", "Exit Focus Mode").into()
                } else {
                    tr("进入专注模式", "Enter Focus Mode").into()
                },
                "F11",
                "focus zen mode distraction free 专注 模式 沉浸",
                Command::ToggleFocusMode,
            ),
            cmd_entry(
                if self.sidebar_open {
                    tr("隐藏左侧文件栏", "Hide Explorer Island").into()
                } else {
                    tr("显示左侧文件栏", "Show Explorer Island").into()
                },
                "Ctrl+Shift+E",
                "sidebar explorer files 侧边栏 文件栏 资源管理器",
                Command::ToggleSidebar,
            ),
            cmd_entry(
                if self.inspector_open {
                    tr("隐藏右侧大纲与统计", "Hide Outline & Statistics").into()
                } else {
                    tr("显示右侧大纲与统计", "Show Outline & Statistics").into()
                },
                "Ctrl+Shift+O",
                "outline inspector statistics toc 大纲 统计 目录",
                Command::ToggleInspector,
            ),
            cmd_entry(
                if source {
                    tr("切换到富文本所见即所得视图", "Switch to Rich Text View").into()
                } else {
                    tr("切换到 Markdown 源码视图", "Switch to Markdown Source View").into()
                },
                "Ctrl+/",
                "source wysiwyg mode 源码 富文本",
                Command::ToggleMode,
            ),
            cmd_entry(
                if dark {
                    tr("切换到浅色主题", "Switch to Light Theme").into()
                } else {
                    tr("切换到深色主题", "Switch to Dark Theme").into()
                },
                "Ctrl+Shift+L",
                "theme light dark appearance 主题 浅色 深色 外观",
                Command::ToggleTheme,
            ),
            cmd_entry(
                if glass {
                    tr("切换到标准界面样式", "Switch to Standard Style").into()
                } else {
                    tr("切换到液态玻璃界面样式", "Switch to Liquid Glass Style").into()
                },
                "Ctrl+Shift+G",
                "liquid glass standard style 液态玻璃 标准 样式",
                Command::ToggleInterfaceStyle,
            ),
            cmd_entry(
                tr("查找与替换", "Find & Replace").into(),
                "Ctrl+F",
                "find replace search 查找 替换 搜索",
                Command::Find,
            ),
            cmd_entry(
                tr("插入链接", "Insert Link").into(),
                "Ctrl+K",
                "insert link url 链接",
                Command::Link,
            ),
            cmd_entry(
                tr("插入图片…", "Insert Image…").into(),
                "Ctrl+Shift+I",
                "insert image picture 图片",
                Command::Image,
            ),
            cmd_entry(
                tr("插入代码块", "Insert Code Block").into(),
                "Ctrl+Alt+C",
                "code block fence 代码块",
                Command::CodeBlock,
            ),
            cmd_entry(
                tr("插入表格", "Insert Table").into(),
                "",
                "table grid 表格",
                Command::Table,
            ),
            cmd_entry(
                tr("切换代码块行号", "Toggle Code Block Line Numbers").into(),
                "Ctrl+Shift+N",
                "line numbers code 代码块 行号",
                Command::ToggleCodeNumbers,
            ),
            cmd_entry(
                tr("放大字号", "Zoom In").into(),
                "Ctrl+=",
                "zoom in font size larger 放大 字号",
                Command::ZoomIn,
            ),
            cmd_entry(
                tr("缩小字号", "Zoom Out").into(),
                "Ctrl+-",
                "zoom out font size smaller 缩小 字号",
                Command::ZoomOut,
            ),
            cmd_entry(
                tr("重置默认字号", "Reset Font Size").into(),
                "Ctrl+0",
                "zoom reset font default 重置 字号",
                Command::ZoomReset,
            ),
            cmd_entry(
                tr("重新扫描插件目录", "Rescan Plugins Directory").into(),
                "",
                "plugin reload scan 插件 扫描 刷新",
                Command::ReloadPlugins,
            ),
        ];
        if self.workspace.root().is_some() {
            entries.insert(
                3,
                cmd_entry(
                    tr("关闭文件夹（工作区）", "Close Folder (Workspace)").into(),
                    "",
                    "close folder workspace repo directory 关闭 文件夹 工作区 仓库",
                    Command::CloseFolder,
                ),
            );
        }

        // Dynamic theme packs contributed by installed external plugins.
        if self.prefs.active_theme_plugin.is_some() {
            entries.push(PaletteEntry {
                label: tr(
                    "恢复内置默认代码高亮主题",
                    "Restore Built-in Default Code Theme",
                )
                .into(),
                hint: tr("内置", "Built-in").into(),
                keywords: "theme default builtin reset 主题 默认 恢复".into(),
                choice: PaletteChoice::SelectThemePlugin(None),
            });
        }
        for theme in self.plugins.active_themes() {
            let is_active =
                self.prefs.active_theme_plugin.as_deref() == Some(theme.full_id.as_str());
            entries.push(PaletteEntry {
                label: if lume_i18n::locale() == lume_i18n::Locale::EnUs {
                    format!("Apply Theme Plugin: {}", theme.name)
                } else {
                    format!("应用主题插件：{}", theme.name)
                },
                hint: if is_active {
                    tr("✓ 使用中", "✓ Active").into()
                } else {
                    theme.tagline.clone()
                },
                keywords: format!(
                    "plugin theme {} {} {} 主题 插件",
                    theme.name, theme.full_id, theme.tagline
                ),
                choice: PaletteChoice::SelectThemePlugin(Some(theme.full_id.clone())),
            });
        }
        // Dynamic workspace commands contributed by installed tool plugins (e.g. Git).
        for (plugin, cmd) in self.plugins.active_commands() {
            entries.push(PaletteEntry {
                label: format!("{} · {}", plugin.manifest.name, cmd.title),
                hint: if cmd.shortcut.is_empty() {
                    tr("插件", "Plugin").into()
                } else {
                    cmd.shortcut.clone()
                },
                keywords: format!(
                    "plugin {} {} {} {} 插件",
                    plugin.manifest.id, plugin.manifest.name, cmd.title, cmd.keywords
                ),
                choice: PaletteChoice::RunPluginCommand {
                    plugin_name: plugin.manifest.name.clone(),
                    title: cmd.title.clone(),
                    exec: cmd.exec.clone(),
                },
            });
        }

        self.command_palette.open(
            tr(
                "搜索命令、语言或插件动作...",
                "Search commands, languages, or plugin actions...",
            ),
            entries,
        );
        self.sync_overlay_springs();
        self.request_redraw();
    }

    fn toggle_inspector(&mut self) {
        self.set_inspector_open(!self.inspector_open);
        self.persist_preferences();
        self.request_redraw();
    }

    fn toggle_sidebar(&mut self) {
        let next = !self.sidebar_open;
        self.set_sidebar_open(next);
        if self.sidebar_open
            && self.workspace.root().is_none()
            && let Some(parent) = self.active().path.as_deref().and_then(Path::parent)
        {
            self.set_workspace_root(parent.to_owned());
        }
        self.persist_preferences();
        self.request_redraw();
    }

    fn reset_transient_ui(&mut self) {
        self.find_bar.release();
        self.scrollbar = None;
        self.scroll_drag = None;
        self.drag_selecting = false;
        self.last_click = None;
        self.popup = None;
        self.popup_focus = None;
        self.popup_keyboard = false;
        self.popup_submenu_open = false;
        self.popup_submenu_focus = None;
        self.context_at = None;
        self.context_link = None;
        self.context_object = None;
        self.image_resize_drag = None;
        self.table_col_drag = None;
        self.table_bar_drag = None;
        self.callout_picker.close();
        self.code_lang_picker.close();
        self.object_modal.close();
        self.emoji_popup.close();
        self.shell_menu = None;
        self.dismiss_toolbar = false;
        self.ime_area = None;
        if self.find_bar.is_open() {
            self.sync_find_query();
        }
    }

    fn reload_images(&mut self) {
        let idx = self.active_tab;
        let path = self.tabs[idx]
            .path
            .clone()
            .unwrap_or_else(|| PathBuf::from("未命名.md"));
        let destinations: Vec<String> = self.tabs[idx]
            .markdown
            .image_destinations()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let root = self.tabs[idx].markdown.image_root().map(str::to_owned);
        self.tabs[idx].loaded_images = destinations.clone();
        let dest_refs: Vec<&str> = destinations.iter().map(String::as_str).collect();
        self.tabs[idx].asset_revision = self.assets.load(&path, root.as_deref(), dest_refs);
    }

    fn sync_images_if_changed(&mut self) {
        let same = {
            let tab = self.active();
            let current = tab.markdown.image_destinations();
            current.len() == tab.loaded_images.len()
                && current
                    .iter()
                    .zip(&tab.loaded_images)
                    .all(|(a, b)| *a == b.as_str())
        };
        if !same {
            self.reload_images();
        }
    }

    fn request_redraw(&self) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn reset_caret_blink(&mut self) {
        self.caret_blink_anchor = Instant::now();
        self.caret_visible = true;
    }

    fn apply_visual_style(&mut self) {
        let style = self.current_style();
        for tab in &mut self.tabs {
            tab.markdown.set_style(style);
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.set_background(style.background);
        }
        if let Some(window) = &self.window {
            viewer_window::apply_window_chrome(window, style.dark);
        }
        self.request_redraw();
    }

    fn caret_blink_active(&self) -> bool {
        let tab = self.active();
        self.focused
            && !self.drag_selecting
            && self.image_resize_drag.is_none()
            && self.table_col_drag.is_none()
            && self.table_bar_drag.is_none()
            && !self.object_modal.is_open()
            && !self.command_palette.is_open()
            && !self.settings_dialog.is_open()
            && !self.export_dialog.is_open()
            && !self.confirm_dialog.is_open()
            && !self.plugin_preview.is_open()
            && !self.callout_picker.is_open()
            && !self.code_lang_picker.is_open()
            && !self.find_bar.has_focus()
            && !tab.markdown.is_composing()
            && !tab.markdown.has_table_selection()
            && tab.markdown.selected_image().is_none()
            && tab.markdown.selection().is_empty()
    }

    fn handle_property_control(&mut self, control: PropertyControl) {
        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        match control {
            PropertyControl::Toggle => {
                self.active_mut().markdown.toggle_properties_open();
            }
            PropertyControl::Source => {
                self.active_mut().markdown.set_properties_source_mode(true);
            }
            PropertyControl::Fields | PropertyControl::Cancel => {
                self.active_mut().markdown.set_properties_source_mode(false);
            }
            PropertyControl::Raw => {
                let target = self.active().markdown.markdown().len().min(4);
                self.active_mut().markdown.set_mode(EditMode::Source);
                self.active_mut()
                    .markdown
                    .set_selection(Selection::point(target));
                self.follow_caret = true;
                self.refresh_title();
            }
            PropertyControl::Add => {
                self.object_modal.open_property_add();
            }
            PropertyControl::Row(idx, action) => {
                let field = self.active().markdown.property_fields().get(idx).cloned();
                if let Some(field) = field {
                    match action {
                        RowAction::Value => {
                            if field.kind == PropertyKind::Checkbox {
                                self.active_mut().markdown.toggle_property_bool(&field.name);
                            } else {
                                self.object_modal.open_property_value(&field);
                            }
                        }
                        RowAction::Name => {
                            self.object_modal.open_property_rename(&field);
                        }
                        RowAction::Delete => {
                            self.active_mut().markdown.delete_property(&field.name);
                        }
                        RowAction::AddItem => {
                            self.object_modal.open_property_add_item(field.name);
                        }
                        RowAction::RemoveItem(item_idx) => {
                            self.active_mut()
                                .markdown
                                .remove_property_list_item(&field.name, item_idx);
                        }
                        RowAction::Type | RowAction::Highlight => {}
                    }
                }
            }
            PropertyControl::Nested(_, _) => {}
        }
        self.reset_caret_blink();
        self.after_edit(before, selection, dirty);
        self.request_redraw();
    }

    fn handle_shell_action(&mut self, action: ShellAction, event_loop: &ActiveEventLoop) {
        self.context_at = None;
        self.popup_focus = None;
        self.shell_menu = None;
        if !matches!(action, ShellAction::ToggleAppMenu) {
            self.app_menu_open = false;
        }
        match action {
            ShellAction::DragWindow => {
                let now = Instant::now();
                let is_double = self
                    .last_titlebar_click
                    .is_some_and(|prev| now.duration_since(prev) <= Duration::from_millis(380));
                if is_double {
                    self.last_titlebar_click = None;
                    if let Some(window) = &self.window {
                        window.set_maximized(!window.is_maximized());
                    }
                } else {
                    self.last_titlebar_click = Some(now);
                    if let Some(window) = &self.window {
                        let _ = window.drag_window();
                    }
                }
            }
            ShellAction::WindowMinimize => {
                if let Some(window) = &self.window {
                    window.set_minimized(true);
                }
            }
            ShellAction::WindowToggleMaximize => {
                if let Some(window) = &self.window {
                    window.set_maximized(!window.is_maximized());
                }
            }
            ShellAction::WindowClose => {
                self.request_close_window(event_loop);
            }
            ShellAction::SelectTab(idx) => self.switch_to_tab(idx),
            ShellAction::CloseTab(idx) => {
                self.pending_close_tab_ids.clear();
                self.request_close_tab(idx, Some(event_loop));
            }
            ShellAction::CloseOtherTabs(keep) => {
                let Some(keep_id) = self.tabs.get(keep).map(|t| t.id) else {
                    return;
                };
                self.pending_close_tab_ids.clear();
                for idx in (0..self.tabs.len()).rev() {
                    if self.tabs[idx].id != keep_id && !self.tabs[idx].markdown.is_dirty() {
                        let _ = self.finalize_close_tab(idx);
                    }
                }
                for tab in &self.tabs {
                    if tab.id != keep_id && tab.markdown.is_dirty() {
                        self.pending_close_tab_ids.push_back(tab.id);
                    }
                }
                self.process_next_pending_close_tab(Some(event_loop));
            }
            ShellAction::CloseTabsRight(from) => {
                if from + 1 >= self.tabs.len() {
                    return;
                }
                self.pending_close_tab_ids.clear();
                let dirty_ids: Vec<u64> = self
                    .tabs
                    .iter()
                    .skip(from + 1)
                    .filter(|t| t.markdown.is_dirty())
                    .map(|t| t.id)
                    .collect();
                for idx in ((from + 1)..self.tabs.len()).rev() {
                    if !self.tabs[idx].markdown.is_dirty() {
                        let _ = self.finalize_close_tab(idx);
                    }
                }
                self.pending_close_tab_ids.extend(dirty_ids);
                self.process_next_pending_close_tab(Some(event_loop));
            }
            ShellAction::CreateFileIn(parent) => {
                self.object_modal.open_create_file(parent);
                self.request_redraw();
            }
            ShellAction::CreateFolderIn(parent) => {
                self.object_modal.open_create_folder(parent);
                self.request_redraw();
            }
            ShellAction::RenamePath(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.object_modal.open_rename_path(path, name);
                self.request_redraw();
            }
            ShellAction::DeletePath(path) => {
                self.delete_workspace_path(&path);
            }
            ShellAction::RevealInExplorer(path) => {
                self.reveal_in_explorer(&path);
            }
            ShellAction::OpenExportDialog => self.dispatch(Command::OpenExportDialog),
            ShellAction::NewTab => self.new_tab(),
            ShellAction::ToggleSidebar => self.toggle_sidebar(),
            ShellAction::ToggleInspector => self.toggle_inspector(),
            ShellAction::ToggleAppMenu => {
                self.app_menu_open = !self.app_menu_open;
                self.request_redraw();
            }
            ShellAction::ToggleTabsSection => {
                self.prefs.tabs_section_open = !self.prefs.tabs_section_open;
                self.persist_preferences();
                self.request_redraw();
            }
            ShellAction::ToggleWorkspaceSection => {
                self.prefs.workspace_section_open = !self.prefs.workspace_section_open;
                self.persist_preferences();
                self.request_redraw();
            }
            ShellAction::OpenFileDialog => self.dispatch(Command::Open),
            ShellAction::OpenFolder => self.dispatch(Command::OpenFolder),
            ShellAction::CloseWorkspace => self.close_workspace(),
            ShellAction::RefreshWorkspace => {
                self.workspace.refresh();
                self.request_redraw();
            }
            ShellAction::ToggleDir(dir) => {
                self.workspace.toggle_dir(&dir);
                self.request_redraw();
            }
            ShellAction::OpenFile(path) => self.open_or_focus_file(&path),
            ShellAction::SelectInspectorTab(tab) => {
                if self.inspector_tab != tab {
                    self.wake_springs();
                    self.inspector_tab = tab;
                    self.inspector_scroll_y = 0.0;
                    self.prefs.inspector_tab = tab;
                    self.inspector_pill_spring.set_target(match tab {
                        InspectorTab::Outline => 0.0,
                        InspectorTab::Statistics => 1.0,
                    });
                    self.persist_preferences();
                    self.request_redraw();
                }
            }
            ShellAction::JumpHeading(idx) => {
                let headings = self.active().markdown.headings();
                if let Some(item) = headings.get(idx) {
                    if self.active().markdown.mode() == EditMode::Rich
                        && let Some(target_y) = self.active().markdown.heading_scroll(item)
                    {
                        self.wake_springs();
                        let tab = self.active_mut();
                        let max_s = tab.max_scroll.max(target_y);
                        tab.scroll_spring.set_target(target_y.clamp(0.0, max_s));
                        tab.markdown
                            .set_selection(Selection::point(item.char_offset));
                        self.follow_caret = false;
                    } else {
                        self.active_mut()
                            .markdown
                            .set_selection(Selection::point(item.char_offset));
                        self.follow_caret = true;
                    }
                    self.reset_caret_blink();
                    self.request_redraw();
                }
            }
            ShellAction::ReloadExternal => self.reload_active_from_disk(),
            ShellAction::DismissExternal => {
                self.active_mut().externally_modified = false;
                self.request_redraw();
            }
            ShellAction::SaveFile => self.dispatch(Command::Save),
            ShellAction::OpenFind => self.dispatch(Command::Find),
            ShellAction::OpenCommandPalette => self.dispatch(Command::OpenCommandPalette),
            ShellAction::OpenLanguagePicker => self.dispatch(Command::OpenLanguagePicker),
            ShellAction::OpenSettings => self.dispatch(Command::OpenSettings),
            ShellAction::ToggleLineEnding => self.dispatch(Command::ToggleLineEnding),
            ShellAction::ToggleFocusMode => self.dispatch(Command::ToggleFocusMode),
            ShellAction::ToggleTheme => self.dispatch(Command::ToggleTheme),
            ShellAction::ToggleInterfaceStyle => self.dispatch(Command::ToggleInterfaceStyle),
            ShellAction::ToggleMode => self.dispatch(Command::ToggleMode),
            ShellAction::SelectLeftPanel(panel_id) => {
                let cwd = self.plugin_cwd();
                self.sidebar_scroll_y = 0.0;
                self.plugin_host
                    .select_left_panel(panel_id, &self.plugins, cwd.as_deref());
                self.request_redraw();
            }
            ShellAction::RefreshPluginPanel => {
                self.refresh_plugin_host();
                self.set_status_notice("插件面板已刷新");
                self.request_redraw();
            }
            ShellAction::FocusPluginInput {
                panel_id,
                section_id,
            } => {
                if self.find_bar.has_focus() {
                    self.find_bar.unfocus();
                }
                self.plugin_host.focus_input(panel_id, section_id);
                self.request_redraw();
            }
            ShellAction::SubmitPluginInput {
                panel_id,
                section_id,
            } => {
                let cwd = self.plugin_cwd();
                if let Some(msg) = self.plugin_host.submit_panel_input(
                    &self.plugins,
                    &panel_id,
                    &section_id,
                    cwd.as_deref(),
                ) {
                    self.set_status_notice(msg);
                }
                self.request_redraw();
            }
            ShellAction::RunPluginPanelAction {
                panel_id,
                section_id,
                action_id,
            } => {
                let cwd = self.plugin_cwd();
                if let Some(msg) = self.plugin_host.run_panel_action(
                    &self.plugins,
                    &panel_id,
                    &section_id,
                    &action_id,
                    cwd.as_deref(),
                ) {
                    self.set_status_notice(msg);
                }
                self.request_redraw();
            }
            ShellAction::RunPluginItemAction {
                panel_id,
                section_id,
                action_id,
                row,
            } => {
                let cwd = self.plugin_cwd();
                if let Some(outcome) = self.plugin_host.run_panel_item_action(
                    &self.plugins,
                    &panel_id,
                    &section_id,
                    &action_id,
                    &row,
                    cwd.as_deref(),
                ) {
                    self.handle_plugin_outcome(outcome);
                }
                self.request_redraw();
            }
            ShellAction::PreviewPluginRow {
                panel_id,
                section_id,
                row,
            } => {
                let cwd = self.plugin_cwd();
                if let Some(outcome) = self.plugin_host.run_panel_row_preview(
                    &self.plugins,
                    &panel_id,
                    &section_id,
                    &row,
                    cwd.as_deref(),
                ) {
                    self.handle_plugin_outcome(outcome);
                }
                self.request_redraw();
            }
            ShellAction::OpenPluginRowFile(row) => {
                let rel = extract_item_tail(&row);
                if !rel.is_empty()
                    && let Some(cwd) = self.plugin_cwd()
                {
                    let candidate = cwd.join(rel);
                    if fs::is_file(&candidate) {
                        self.open_or_focus_file(&candidate);
                    } else {
                        self.set_status_notice(format!("未找到文件：{rel}"));
                        self.request_redraw();
                    }
                }
            }
            ShellAction::ClickPluginStatus(item_id) => {
                let bound = self
                    .plugins
                    .active_status_items()
                    .find(|(_, item)| item.id == item_id)
                    .map(|(plugin, item)| {
                        (
                            plugin.manifest.name.clone(),
                            item.panel.clone(),
                            item.command.clone(),
                        )
                    });
                if let Some((plugin_name, panel_id, command_id)) = bound {
                    if let Some(pid) = panel_id
                        && self.plugins.find_active_panel(&pid).is_some()
                    {
                        let cwd = self.plugin_cwd();
                        if self.sidebar_open && self.plugin_host.active_left_panel() == Some(&pid) {
                            self.plugin_host
                                .select_left_panel(None, &self.plugins, cwd.as_deref());
                        } else {
                            self.set_sidebar_open(true);
                            self.sidebar_scroll_y = 0.0;
                            self.plugin_host.select_left_panel(
                                Some(pid),
                                &self.plugins,
                                cwd.as_deref(),
                            );
                            self.persist_preferences();
                        }
                        self.request_redraw();
                    } else if let Some(cmd_id) = command_id
                        && let Some((_, cmd)) = self.plugins.find_active_command(&cmd_id)
                    {
                        self.run_palette_choice(PaletteChoice::RunPluginCommand {
                            plugin_name,
                            title: cmd.title.clone(),
                            exec: cmd.exec.clone(),
                        });
                    }
                }
            }
        }
    }

    fn after_edit(&mut self, revision: u64, selection: Selection, dirty: bool) {
        let now_rev = self.active().markdown.revision();
        let now_sel = self.active().markdown.selection();
        let now_dirty = self.active().markdown.is_dirty();
        if now_rev != revision {
            self.active_mut().last_edit_at = Some(Instant::now());
            self.sync_images_if_changed();
        }
        if now_rev != revision || now_sel != selection {
            self.follow_caret = true;
            let prefix = self.active().markdown.emoji_shortcode_prefix();
            self.emoji_popup.sync(prefix);
        }
        if dirty != now_dirty {
            self.refresh_title();
        }
    }

    fn activate_link(&mut self, x: f32, y: f32) -> bool {
        if !self.modifiers.control_key() {
            return false;
        }
        let Some(destination) = self.active().markdown.link_at(x, y).map(str::to_owned) else {
            return false;
        };
        if let Some(anchor) = destination.strip_prefix('#') {
            if anchor.is_empty() {
                self.active_mut().scroll_y = 0.0;
                return true;
            }
            let target = percent_decode_str(anchor)
                .decode_utf8()
                .ok()
                .and_then(|anchor| self.active().markdown.anchor_scroll(&anchor.to_lowercase()));
            if let Some(target) = target {
                self.active_mut().scroll_y = target;
                return true;
            }
            return false;
        }
        if (destination.starts_with("https://") || destination.starts_with("http://"))
            && !destination.chars().any(char::is_control)
        {
            if let Err(error) = open::that_detached(&destination) {
                self.show_error("无法打开链接", &error);
            }
            return true;
        }
        let Some(path) = self
            .active()
            .path
            .as_deref()
            .and_then(Path::parent)
            .and_then(|folder| viewer_assets::resolve_path(folder, &destination))
            .filter(|path| viewer_storage::is_markdown_or_text(path))
        else {
            return false;
        };
        self.open_or_focus_file(&path);
        true
    }

    fn redraw(&mut self) {
        self.sync_overlay_springs();
        let show_caret = self.focused && (!self.caret_blink_active() || self.caret_visible);
        let sidebar_open = self.sidebar_open;
        let inspector_open = self.inspector_open;
        let interface_style = self.prefs.interface_style();
        let maximized = self.window.as_ref().is_some_and(|w| w.is_maximized());
        let active_idx = self.active_tab;
        let style = self.tabs[active_idx].markdown.style();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let (width, height) = renderer.logical_size();
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let tab_owned: Vec<(String, bool)> = self
            .tabs
            .iter()
            .map(|t| (t.display_title(), t.markdown.is_dirty() || t.path.is_some()))
            .collect();
        let tab_key = tab_strip_layout_key(width, self.prefs.status_bar_enabled, &tab_owned);
        if self.tab_pill_layout_key != tab_key {
            let tab_refs: Vec<(&str, bool)> =
                tab_owned.iter().map(|(s, d)| (s.as_str(), *d)).collect();
            let layout = compute_title_bar_tab_layout(
                width,
                &tab_refs,
                self.prefs.status_bar_enabled,
                |s| renderer.measure(FontKind::Ui, 12.0, s),
            );
            let tx = layout.local_xs.get(active_idx).copied().unwrap_or(0.0);
            let tw = layout.widths.get(active_idx).copied().unwrap_or(96.0);
            let mut next_scroll = self.tab_scroll_x.clamp(0.0, layout.max_scroll_x);
            if tx < next_scroll {
                next_scroll = tx;
            } else if tx + tw > next_scroll + layout.viewport_w {
                next_scroll = (tx + tw - layout.viewport_w).max(0.0);
            }
            self.tab_scroll_x = next_scroll.clamp(0.0, layout.max_scroll_x);
            self.tab_pill_spring.snap(tx, tw);
            self.tab_pill_layout_key = tab_key;
        }
        let sidebar_open_t = self.sidebar_spring.value();
        let inspector_open_t = self.inspector_spring.value();
        let window_rect = Rect::new(0.0, 0.0, width, height);
        let editor_vp = editor_viewport(
            (width, height),
            self.prefs.focus_mode,
            self.prefs.status_bar_enabled,
            sidebar_open_t,
            self.prefs.sidebar_width,
            inspector_open_t,
            self.prefs.inspector_width,
            interface_style,
        );
        self.editor_rect = editor_vp;

        let modal_backdrop_t = [
            if self.object_modal.is_open() {
                self.object_modal_spring.value()
            } else {
                0.0
            },
            if self.command_palette.is_open() || self.palette_spring.value() > VISIBLE_EPSILON {
                self.palette_spring.value()
            } else {
                0.0
            },
            if self.settings_dialog.is_open() || self.settings_spring.value() > VISIBLE_EPSILON {
                self.settings_spring.value()
            } else {
                0.0
            },
            if self.export_dialog.is_open() || self.export_spring.value() > VISIBLE_EPSILON {
                self.export_spring.value()
            } else {
                0.0
            },
            if self.confirm_dialog.is_open() {
                self.confirm_spring.value()
            } else {
                0.0
            },
            if self.plugin_preview.is_open() {
                self.preview_spring.value()
            } else {
                0.0
            },
        ]
        .into_iter()
        .fold(0.0_f32, f32::max);
        let modal_visible = modal_backdrop_t > VISIBLE_EPSILON;
        let window_scale = self
            .window
            .as_ref()
            .map_or(1.0_f32, |w| w.scale_factor() as f32);
        let backdrop_key = {
            use std::hash::{Hash, Hasher};
            let mut th = std::collections::hash_map::DefaultHasher::new();
            self.prefs.active_theme_plugin.hash(&mut th);
            self.prefs.disabled_plugins.len().hash(&mut th);
            ModalBackdropKey {
                width_px: (width * window_scale).round() as u32,
                height_px: (height * window_scale).round() as u32,
                scale_bits: window_scale.to_bits(),
                active_tab_id: self.tabs[active_idx].id,
                doc_rev: self.tabs[active_idx].markdown.revision(),
                scroll_q: (self.tabs[active_idx].scroll_y * 2.0).round() as i32,
                dark: style.dark,
                liquid_glass: interface_style == InterfaceStyle::LiquidGlass,
                focus_mode: self.prefs.focus_mode,
                tabs_enabled: self.prefs.tabs_enabled,
                status_bar_enabled: self.prefs.status_bar_enabled,
                sidebar_q: (sidebar_open_t * 200.0).round() as i32,
                inspector_q: (inspector_open_t * 200.0).round() as i32,
                sidebar_tab: match self.sidebar_tab {
                    SidebarTab::Files => 0,
                    SidebarTab::Outline => 1,
                },
                inspector_tab: match self.inspector_tab {
                    InspectorTab::Outline => 0,
                    InspectorTab::Statistics => 1,
                },
                find_open: self.find_bar.is_open(),
                lang: self.prefs.language as u8,
                font_q: (self.prefs.font_size * 10.0).round() as u16,
                line_h_q: (self.prefs.line_height * 100.0).round() as u16,
                width_preset: self.prefs.writing_width as u8,
                dark_code_blocks: self.prefs.dark_code_blocks,
                code_line_numbers: self.prefs.code_line_numbers,
                theme_hash: th.finish(),
            }
        };
        let reuse_cached_backdrop = modal_visible
            && self.hovered_files.is_empty()
            && !self.drop_banner.is_open()
            && self
                .modal_backdrop
                .matches(backdrop_key, window_rect, window_scale);

        let mut ime = None;
        let presented = if reuse_cached_backdrop {
            renderer.draw(|frame| {
                // Fast-path: replay cached frosted backdrop in one AVX2 pass (~1 ms),
                // skipping full document + shell re-rendering while a modal animates or stays open.
                self.modal_backdrop.paint(
                    frame,
                    style.dark,
                    interface_style,
                    0.45,
                    0.15,
                    modal_backdrop_t,
                );
                with_cached_backdrop(|| {
                    if self.object_modal.is_open() {
                        self.object_modal.paint(
                            frame,
                            window_rect,
                            style,
                            interface_style,
                            self.cursor,
                            self.object_modal_spring.value(),
                        );
                    }
                    if self.command_palette.is_open()
                        || self.palette_spring.value() > VISIBLE_EPSILON
                    {
                        self.command_palette.paint(
                            frame,
                            window_rect,
                            style,
                            interface_style,
                            self.cursor,
                            self.palette_spring.value(),
                        );
                    }
                    if self.settings_dialog.is_open()
                        || self.settings_spring.value() > VISIBLE_EPSILON
                    {
                        let snap = SettingsSnapshot {
                            style,
                            prefs: &self.prefs,
                            plugins: self.plugins.plugins(),
                            active_themes: self.plugins.active_themes().collect(),
                            plugins_dir: self.plugins.plugins_dir(),
                            cursor: self.cursor,
                        };
                        self.settings_dialog.paint(
                            frame,
                            window_rect,
                            &snap,
                            self.settings_spring.value(),
                        );
                    }
                    if self.export_dialog.is_open() || self.export_spring.value() > VISIBLE_EPSILON
                    {
                        self.export_dialog.paint(
                            frame,
                            window_rect,
                            style,
                            interface_style,
                            self.cursor,
                            self.export_spring.value(),
                        );
                    }
                    if self.confirm_dialog.is_open() {
                        self.confirm_dialog.paint(
                            frame,
                            window_rect,
                            style,
                            interface_style,
                            self.cursor,
                            self.confirm_spring.value(),
                        );
                    }
                    if self.plugin_preview.is_open() {
                        self.plugin_preview.paint(
                            frame,
                            window_rect,
                            style,
                            interface_style,
                            self.cursor,
                            self.preview_spring.value(),
                        );
                    }
                });
                if self.focused {
                    let target = if self.command_palette.is_open() {
                        self.command_palette.ime_rect()
                    } else if self.object_modal.is_open() {
                        self.object_modal.ime_rect()
                    } else {
                        None
                    };
                    if let Some(caret) = target {
                        ime = Some(Rect::new(
                            caret.x.round().clamp(0.0, (width - 1.0).max(0.0)),
                            caret.y.round().clamp(0.0, (height - caret.h).max(0.0)),
                            caret.w.max(1.0),
                            caret.h.ceil().max(1.0),
                        ));
                    }
                }
            })
        } else {
            let multi_tabs = self.tabs.len() > 1;
            let tab_titles: Vec<(String, bool, bool, bool, bool)> = self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let dirty = t.markdown.is_dirty();
                    (
                        t.display_title(),
                        dirty,
                        i == active_idx,
                        t.markdown.is_code_file(),
                        multi_tabs || t.path.is_some() || dirty,
                    )
                })
                .collect();
            let workspace_label = self.workspace.root_label();
            let headings = if self.tabs[active_idx].markdown.is_code_file() {
                Vec::new()
            } else {
                self.tabs[active_idx].markdown.headings()
            };
            let caret_char = self.tabs[active_idx].markdown.selection().head;
            let active_heading_idx = headings
                .iter()
                .rposition(|h| h.char_offset <= caret_char)
                .or_else(|| (!headings.is_empty()).then_some(0));
            let stats = self.tabs[active_idx].markdown.stats();
            let ending = self.tabs[active_idx].markdown.line_ending();
            let has_bom = self.tabs[active_idx].markdown.has_bom();
            let mode = self.tabs[active_idx].markdown.mode();
            let is_code_file = self.tabs[active_idx].markdown.is_code_file();
            let language_name = self.tabs[active_idx].markdown.source_language_name();
            let externally_modified = self.tabs[active_idx].externally_modified;
            let active_path = self.tabs[active_idx].path.clone();
            let notice_text = self.status_notice.as_ref().map(|(s, _)| s.as_str());

            renderer.draw(|frame| {
                // 1. Paint active Markdown document into `editor_vp`.
                let scroll_y = self.tabs[active_idx].scroll_y;
                let mut view = self.tabs[active_idx].markdown.paint_with_caret(
                    frame,
                    editor_vp,
                    scroll_y,
                    self.focused,
                    show_caret,
                );
                if self.follow_caret
                    && let Some(caret) = self.tabs[active_idx].markdown.caret_rect()
                {
                    let top_margin = if self.find_bar.is_open() {
                        92.0_f32.min(editor_vp.h * 0.35)
                    } else {
                        caret.h.min(editor_vp.h * 0.25)
                    };
                    let bottom_margin = caret.h.min(editor_vp.h * 0.25);
                    let delta = if caret.y < editor_vp.y + top_margin {
                        caret.y - (editor_vp.y + top_margin)
                    } else {
                        (caret.bottom() + bottom_margin - editor_vp.bottom()).max(0.0)
                    };
                    let target =
                        (view.scroll_y + delta).clamp(0.0, view.metrics.max_scroll(editor_vp.h));
                    if (target - view.scroll_y).abs() >= 0.5 {
                        view = self.tabs[active_idx].markdown.paint_with_caret(
                            frame,
                            editor_vp,
                            target,
                            self.focused,
                            show_caret,
                        );
                    }
                }
                self.tabs[active_idx].max_scroll = view.metrics.max_scroll(editor_vp.h);
                self.tabs[active_idx].scroll_y = view.scroll_y;
                if self.follow_caret
                    || self.scroll_drag.is_some()
                    || (self.tabs[active_idx].scroll_spring.is_settled()
                        && (self.tabs[active_idx].scroll_spring.value() - view.scroll_y).abs()
                            > 0.5)
                {
                    self.tabs[active_idx].scroll_spring.snap(view.scroll_y);
                }
                self.scrollbar = Scrollbar::new(view, editor_vp);
                if let Some(bar) = self.scrollbar {
                    let active = self.scroll_drag.is_some()
                        || self.cursor.is_some_and(|(x, y)| bar.hit(x, y));
                    bar.paint(frame, editor_vp, style.dark, active);
                }

                let interface_style = self.prefs.interface_style();
                // 2. Editor overlays (all anchored inside `editor_vp`).
                if let Some(drag) = self.image_resize_drag {
                    let preview = Rect::new(
                        drag.rect.x,
                        drag.rect.y,
                        drag.preview_w,
                        (drag.rect.h * (drag.preview_w / drag.rect.w.max(1.0))).max(24.0),
                    );
                    frame.rect_clipped(preview, style.accent.alpha(0.14), 6.0, editor_vp);
                    let tag = format!("{} px", drag.preview_w.round() as u32);
                    let tw = frame.measure(FontKind::Ui, 11.5, &tag) + 12.0;
                    let badge = Rect::new(preview.right() - tw, preview.bottom() + 4.0, tw, 20.0);
                    frame.rect_clipped(badge, style.accent, 6.0, editor_vp);
                    let bm = frame.metrics(FontKind::Ui, 11.5);
                    frame.text(
                        FontKind::Ui,
                        11.5,
                        badge.x + 6.0,
                        bm.optical_baseline(badge),
                        &tag,
                        Color::hex(0xffffff),
                        editor_vp,
                    );
                    self.image_bar.clear();
                } else if let Some(hit) = self.tabs[active_idx].markdown.selected_image() {
                    let info = self.tabs[active_idx]
                        .markdown
                        .inspect_image(hit.source_byte, hit.block_end);
                    self.image_bar.paint(
                        frame,
                        editor_vp,
                        style,
                        interface_style,
                        &hit,
                        info.as_ref(),
                        self.cursor,
                    );
                } else {
                    self.image_bar.clear();
                }

                let active_code_hit = if self.focused && !self.object_modal.is_open() {
                    if let Some(fence_byte) = self.code_lang_picker.fence_byte() {
                        self.tabs[active_idx]
                            .markdown
                            .code_block_by_fence(fence_byte)
                    } else if let Some((cx, cy)) = self.cursor
                        && editor_vp.contains(cx, cy)
                    {
                        self.tabs[active_idx].markdown.code_block_at(cx, cy)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(hit) = active_code_hit {
                    self.code_bar.paint(
                        frame,
                        editor_vp,
                        style,
                        interface_style,
                        &hit,
                        self.cursor,
                        self.code_lang_picker.fence_byte(),
                    );
                    let pad = style
                        .typography
                        .font_size
                        .unwrap_or(MarkdownStyle::BODY_SIZE);
                    if let Some(CodeAction::ToggleLangPicker { anchor, .. }) =
                        self.code_bar.action_at(hit.rect.x + pad, hit.rect.y + 14.0)
                    {
                        self.code_lang_picker.anchor_updated(anchor);
                    }
                } else {
                    self.code_bar.clear();
                    self.code_lang_picker.close();
                    sync_open_only_spring(&mut self.code_lang_spring, false);
                }

                if self.find_bar.is_open() || self.find_spring.value() > VISIBLE_EPSILON {
                    self.find_bar.paint(
                        frame,
                        editor_vp,
                        style,
                        interface_style,
                        self.cursor,
                        self.tabs[active_idx].markdown.search_match_count(),
                        self.tabs[active_idx].markdown.active_search_match(),
                        self.find_spring.value(),
                    );
                }

                if !self.object_modal.is_open() {
                    if let Some((cx, cy)) = self.cursor
                        && editor_vp.contains(cx, cy)
                        && let Some(url) = self.tabs[active_idx].markdown.link_at(cx, cy)
                    {
                        paint_hint_pill(
                            frame,
                            editor_vp,
                            style,
                            interface_style,
                            &format!("{url} · {}", tr("Ctrl+单击打开", "Ctrl+Click to open")),
                        );
                    } else if let Some(tex) = self.tabs[active_idx].markdown.inline_math_at_caret()
                    {
                        paint_hint_pill(
                            frame,
                            editor_vp,
                            style,
                            interface_style,
                            &format!("{} · ${tex}$", tr("行内公式", "Inline Math")),
                        );
                    }
                }

                // 3. Pure-Rust `lume-cpui` Desktop Shell (TitleBar, Floating Glass Islands, StatusBar).
                let tab_summaries: Vec<TabSummary<'_>> = tab_titles
                    .iter()
                    .map(|(title, dirty, active, is_code, closable)| TabSummary {
                        title: title.as_str(),
                        dirty: *dirty,
                        active: *active,
                        is_code: *is_code,
                        closable: *closable,
                    })
                    .collect();
                let plugin_status_badges = self.plugin_host.status_badges(&self.plugins);
                let left_panel_tabs = self.plugin_host.left_panel_tabs(&self.plugins);
                let active_plugin_panel = self.plugin_host.active_panel_view(&self.plugins);
                let shell_state = ShellState {
                    style,
                    interface_style,
                    focus_mode: self.prefs.focus_mode,
                    tabs_enabled: self.prefs.tabs_enabled,
                    status_bar_enabled: self.prefs.status_bar_enabled,
                    maximized,
                    cursor: self.cursor,
                    sidebar_open,
                    sidebar_open_t,
                    sidebar_width: self.prefs.sidebar_width,
                    sidebar_scroll_y: self.sidebar_scroll_y,
                    tabs_section_open: self.prefs.tabs_section_open,
                    workspace_section_open: self.prefs.workspace_section_open,
                    inspector_open,
                    inspector_open_t,
                    inspector_tab: self.inspector_tab,
                    inspector_width: self.prefs.inspector_width,
                    inspector_scroll_y: self.inspector_scroll_y,
                    inspector_pill_t: self.inspector_pill_spring.value(),
                    tab_pill_rect: Some(self.tab_pill_spring.values()),
                    tab_scroll_x: self.tab_scroll_x,
                    active_heading_idx,
                    app_menu_open: self.app_menu_open,
                    app_menu_t: self.app_menu_spring.value(),
                    shell_menu: self.shell_menu.as_ref(),
                    shell_menu_t: self.shell_menu_spring.value(),
                    tabs: &tab_summaries,
                    workspace_label: workspace_label.as_deref(),
                    tree_rows: self.workspace.rows(),
                    active_path: active_path.as_deref(),
                    headings: &headings,
                    stats,
                    ending,
                    has_bom,
                    mode,
                    is_code_file,
                    language_name,
                    externally_modified,
                    status_notice: notice_text,
                    plugin_status_badges: &plugin_status_badges,
                    left_panel_tabs: &left_panel_tabs,
                    active_plugin_panel: active_plugin_panel.as_ref(),
                    file_badges: self.plugin_host.file_badges(),
                    dir_badges: self.plugin_host.dir_badges(),
                };
                self.shell_hits = paint_shell(frame, window_rect, &shell_state);

                // 4. Topmost Floating Menus & Modals (above shell chrome).
                let active_formats = self.tabs[active_idx].markdown.active_inline_formats();
                self.popup = if !self.focused
                    || self.drag_selecting
                    || self.image_resize_drag.is_some()
                    || self.table_col_drag.is_some()
                    || self.table_bar_drag.is_some()
                    || self.object_modal.is_open()
                    || self.command_palette.is_open()
                    || self.settings_dialog.is_open()
                    || self.export_dialog.is_open()
                    || self.confirm_dialog.is_open()
                    || self.plugin_preview.is_open()
                    || self.app_menu_open
                    || self.shell_menu.is_some()
                    || self.callout_picker.is_open()
                    || self.code_lang_picker.is_open()
                    || self.tabs[active_idx].markdown.is_composing()
                {
                    None
                } else if let Some((x, y)) = self.context_at {
                    Popup::context(
                        x,
                        y,
                        editor_vp,
                        self.tabs[active_idx].markdown.inline_format_available(),
                        active_formats,
                        self.tabs[active_idx].markdown.in_table(),
                        self.tabs[active_idx].markdown.has_table_selection(),
                        !self.tabs[active_idx].markdown.selection().is_empty()
                            || self.tabs[active_idx].markdown.has_table_selection(),
                        self.tabs[active_idx].markdown.mode() == EditMode::Source,
                        self.tabs[active_idx].markdown.selected_image().is_some(),
                        self.context_link.is_some(),
                        self.context_object.as_ref().map(|o| o.label.as_str()),
                        self.prefs.code_line_numbers,
                        self.popup_submenu_open,
                    )
                } else if !self.dismiss_toolbar
                    && !self.find_bar.has_focus()
                    && self.tabs[active_idx].markdown.selected_image().is_none()
                    && self.tabs[active_idx].markdown.inline_format_available()
                {
                    self.tabs[active_idx]
                        .markdown
                        .selection_start_rect()
                        .and_then(|anchor| Popup::toolbar(anchor, editor_vp, active_formats))
                } else {
                    None
                };
                let next_popup_key = self.popup.as_ref().map(Popup::anim_key);
                sync_keyed_popover_spring(
                    &mut self.popup_spring,
                    &mut self.popup_anim_key,
                    next_popup_key,
                );
                if let Some(popup) = &self.popup {
                    popup.paint(
                        frame,
                        window_rect,
                        style,
                        interface_style,
                        self.cursor,
                        self.popup_focus,
                        self.popup_keyboard,
                        self.popup_submenu_focus,
                        self.popup_spring.value(),
                    );
                } else {
                    self.popup_focus = None;
                    self.popup_keyboard = false;
                    self.popup_submenu_open = false;
                    self.popup_submenu_focus = None;
                }

                if self.emoji_popup.is_open()
                    && self.focused
                    && let Some(caret) = self.tabs[active_idx].markdown.caret_rect()
                {
                    self.emoji_popup.paint(
                        frame,
                        caret,
                        editor_vp,
                        style,
                        interface_style,
                        self.cursor,
                        self.emoji_spring.value(),
                    );
                }
                if self.callout_picker.is_open() {
                    self.callout_picker.paint(
                        frame,
                        window_rect,
                        style,
                        interface_style,
                        self.cursor,
                        self.callout_spring.value(),
                    );
                }
                if self.code_lang_picker.is_open() {
                    self.code_lang_picker.paint(
                        frame,
                        editor_vp,
                        style,
                        interface_style,
                        self.cursor,
                        self.code_lang_spring.value(),
                    );
                }
                if modal_visible {
                    // Capture clean + blurred backdrop ONCE on frame 0 (or after a live preference
                    // change behind Settings), then paint all active modals over the cached backdrop.
                    self.modal_backdrop.capture(
                        frame,
                        window_rect,
                        interface_style,
                        9.0,
                        backdrop_key,
                    );
                    self.modal_backdrop.paint(
                        frame,
                        style.dark,
                        interface_style,
                        0.45,
                        0.15,
                        modal_backdrop_t,
                    );
                    with_cached_backdrop(|| {
                        if self.object_modal.is_open() {
                            self.object_modal.paint(
                                frame,
                                window_rect,
                                style,
                                interface_style,
                                self.cursor,
                                self.object_modal_spring.value(),
                            );
                        }
                        if self.command_palette.is_open()
                            || self.palette_spring.value() > VISIBLE_EPSILON
                        {
                            self.command_palette.paint(
                                frame,
                                window_rect,
                                style,
                                interface_style,
                                self.cursor,
                                self.palette_spring.value(),
                            );
                        }
                        if self.settings_dialog.is_open()
                            || self.settings_spring.value() > VISIBLE_EPSILON
                        {
                            let snap = SettingsSnapshot {
                                style,
                                prefs: &self.prefs,
                                plugins: self.plugins.plugins(),
                                active_themes: self.plugins.active_themes().collect(),
                                plugins_dir: self.plugins.plugins_dir(),
                                cursor: self.cursor,
                            };
                            self.settings_dialog.paint(
                                frame,
                                window_rect,
                                &snap,
                                self.settings_spring.value(),
                            );
                        }
                        if self.export_dialog.is_open()
                            || self.export_spring.value() > VISIBLE_EPSILON
                        {
                            self.export_dialog.paint(
                                frame,
                                window_rect,
                                style,
                                interface_style,
                                self.cursor,
                                self.export_spring.value(),
                            );
                        }
                        if self.confirm_dialog.is_open() {
                            self.confirm_dialog.paint(
                                frame,
                                window_rect,
                                style,
                                interface_style,
                                self.cursor,
                                self.confirm_spring.value(),
                            );
                        }
                        if self.plugin_preview.is_open() {
                            self.plugin_preview.paint(
                                frame,
                                window_rect,
                                style,
                                interface_style,
                                self.cursor,
                                self.preview_spring.value(),
                            );
                        }
                    });
                } else {
                    self.modal_backdrop.release();
                }
                if self.drop_banner.is_open() {
                    self.drop_banner.paint(
                        frame,
                        window_rect,
                        self.prefs.status_bar_enabled && !self.prefs.focus_mode,
                        style,
                        interface_style,
                        self.cursor,
                    );
                }
                if !self.hovered_files.is_empty() {
                    paint_file_drop_overlay(
                        frame,
                        window_rect,
                        style,
                        interface_style,
                        &self.hovered_files,
                        self.drop_spring.value(),
                    );
                }

                if self.focused {
                    let target = if self.command_palette.is_open() {
                        self.command_palette.ime_rect()
                    } else if self.code_lang_picker.is_open() {
                        self.code_lang_picker.ime_rect()
                    } else if self.object_modal.is_open() {
                        self.object_modal.ime_rect()
                    } else if self.find_bar.has_focus() {
                        self.find_bar.ime_rect()
                    } else {
                        self.tabs[active_idx].markdown.caret_rect()
                    };
                    if let Some(caret) = target {
                        ime = Some(Rect::new(
                            caret.x.round().clamp(0.0, (width - 1.0).max(0.0)),
                            caret.y.round().clamp(0.0, (height - caret.h).max(0.0)),
                            caret.w.max(1.0),
                            caret.h.ceil().max(1.0),
                        ));
                    }
                }
            })
        };
        if !modal_visible && !self.any_spring_active() {
            release_anim_scratch();
        }
        if presented {
            self.follow_caret = false;
        } else {
            self.request_redraw();
        }
        if self.ime_area != ime {
            if let (Some(window), Some(caret)) = (&self.window, ime) {
                window.set_ime_cursor_area(
                    LogicalPosition::new(caret.x, caret.y),
                    LogicalSize::new(caret.w, caret.h),
                );
            }
            self.ime_area = ime;
        }
    }

    fn pointer_moved(&mut self, x: f32, y: f32) {
        let current = (x, y);
        let old = self.cursor.replace(current);
        if let Some(renderer) = &self.renderer
            && (if self.command_palette.is_open() {
                self.command_palette.drag(x, renderer)
            } else if self.code_lang_picker.is_open() {
                self.code_lang_picker.drag(x, renderer)
            } else if self.object_modal.is_open() {
                self.object_modal.drag(x, renderer)
            } else {
                self.find_bar.drag(x, renderer)
            })
        {
            self.request_redraw();
            return;
        }
        if let Some(drag) = self.panel_resize_drag {
            match drag {
                PanelResizeDrag::Left { start_x, start_w } => {
                    self.prefs.sidebar_width =
                        (start_w + (x - start_x)).clamp(MIN_PANEL_W, MAX_PANEL_W);
                }
                PanelResizeDrag::Right { start_x, start_w } => {
                    self.prefs.inspector_width =
                        (start_w - (x - start_x)).clamp(MIN_PANEL_W, MAX_PANEL_W);
                }
            }
            self.request_redraw();
            return;
        }
        if let Some(drag) = self.image_resize_drag.as_mut() {
            drag.preview_w = (x - drag.rect.x).clamp(48.0, 760.0);
            self.request_redraw();
            return;
        }
        if let Some(drag) = self.table_col_drag.as_mut() {
            if drag.update(x) {
                let (block, widths) = (drag.block, drag.widths.clone());
                self.active_mut()
                    .markdown
                    .set_table_col_widths(block, widths);
                self.request_redraw();
            }
            return;
        }
        if let Some(bar) = self.table_bar_drag {
            let max = (bar.content - bar.track.w).max(0.0);
            if max > 0.0 && bar.track.w > 0.0 {
                let ratio = ((x - bar.track.x) / bar.track.w).clamp(0.0, 1.0);
                self.active_mut()
                    .markdown
                    .set_table_hscroll(bar.key, ratio * max);
                self.request_redraw();
            }
            return;
        }
        if let (Some(offset), Some(bar)) = (self.scroll_drag, self.scrollbar) {
            self.active_mut().scroll_y =
                ((y - offset - bar.top) / bar.travel).clamp(0.0, 1.0) * bar.max_scroll;
            self.request_redraw();
        } else if self.drag_selecting {
            if self.active_mut().markdown.extend_selection(x, y) {
                self.last_click = None;
                self.follow_caret = true;
                self.request_redraw();
            }
        } else {
            let on_shell_resize = |(x, y)| {
                self.shell_hits.is_sidebar_resize(x, y) || self.shell_hits.is_inspector_resize(x, y)
            };
            let on_shell_action = |(x, y)| self.shell_hits.action_at(x, y).is_some();
            let in_shell = |(x, y)| self.shell_hits.contains(x, y);
            let in_bar = |(x, y)| self.scrollbar.is_some_and(|bar| bar.hit(x, y));
            let in_popup = |(x, y)| {
                self.popup
                    .as_ref()
                    .is_some_and(|popup| popup.contains(x, y))
            };
            let in_find = |(x, y)| self.find_bar.contains(x, y);
            let in_img_bar = |(x, y)| self.image_bar.contains(x, y);
            let in_code_bar = |(x, y)| self.code_bar.contains(x, y);
            let in_callout =
                |(x, y)| self.callout_picker.contains(x, y) || self.code_lang_picker.contains(x, y);
            let in_modal = |(x, y)| {
                self.object_modal.contains(x, y)
                    || self.command_palette.contains(x, y)
                    || self.settings_dialog.contains(x, y)
                    || self.export_dialog.contains(x, y)
                    || self.confirm_dialog.contains(x, y)
                    || self.emoji_popup.contains(x, y)
            };
            let in_code = |(x, y)| {
                self.editor_rect.contains(x, y)
                    && self.active().markdown.code_block_at(x, y).is_some()
            };
            let on_link = |(x, y)| {
                self.editor_rect.contains(x, y) && self.active().markdown.link_at(x, y).is_some()
            };
            let on_callout_badge = |(x, y)| {
                self.editor_rect.contains(x, y)
                    && self.active().markdown.callout_badge_at(x, y).is_some()
            };
            let on_prop_control = |(x, y)| {
                self.editor_rect.contains(x, y)
                    && self.active().markdown.property_control_at(x, y).is_some()
            };
            let on_col_border = |(x, y)| {
                self.editor_rect.contains(x, y)
                    && self.active().markdown.table_col_border_at(x, y).is_some()
            };
            let on_table_bar = |(x, y)| {
                self.editor_rect.contains(x, y)
                    && self.active().markdown.table_bar_at(x, y).is_some()
            };
            let on_img_handle = |(x, y)| {
                self.active()
                    .markdown
                    .selected_image()
                    .is_some_and(|hit| ImageBar::handle_rect(hit.rect).contains(x, y))
            };
            let button = |(x, y)| self.popup.as_ref().and_then(|popup| popup.hit_at(x, y));
            let cur_hit = button(current);
            let old_hit = old.and_then(button);
            let next_submenu_open = if self.context_at.is_some()
                && let Some(popup) = &self.popup
            {
                if popup.has_submenu_at(x, y) {
                    true
                } else if matches!(cur_hit, Some(MenuHit::Item(_))) {
                    false
                } else {
                    self.popup_submenu_open
                }
            } else {
                self.popup_submenu_open
            };
            let submenu_changed = next_submenu_open != self.popup_submenu_open;
            let needs_redraw = in_bar(current) != old.is_some_and(in_bar)
                || in_shell(current)
                || old.is_some_and(in_shell)
                || in_find(current)
                || old.is_some_and(in_find)
                || in_img_bar(current)
                || old.is_some_and(in_img_bar)
                || in_code_bar(current)
                || old.is_some_and(in_code_bar)
                || in_callout(current)
                || old.is_some_and(in_callout)
                || in_modal(current)
                || old.is_some_and(in_modal)
                || in_code(current) != old.is_some_and(in_code)
                || on_link(current) != old.is_some_and(on_link)
                || cur_hit != old_hit
                || submenu_changed;
            let shape = if self.confirm_dialog.is_open() {
                if self.confirm_dialog.is_button_at(x, y) {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Default
                }
            } else if let Some(dir) = self.renderer.as_ref().and_then(|r| {
                let maximized = self.window.as_ref().is_some_and(|w| w.is_maximized());
                viewer_window::resize_direction(r.logical_size(), current, maximized)
            }) {
                viewer_window::resize_cursor(dir)
            } else if on_img_handle(current) {
                CursorIcon::NwseResize
            } else if on_col_border(current) || on_shell_resize(current) {
                CursorIcon::ColResize
            } else if on_shell_action(current)
                || in_popup(current)
                || in_find(current)
                || in_img_bar(current)
                || in_code_bar(current)
                || in_callout(current)
                || in_modal(current)
                || on_callout_badge(current)
                || on_prop_control(current)
                || on_table_bar(current)
                || (self.editor_rect.contains(x, y)
                    && self.active().markdown.image_at(x, y).is_some())
                || (self.modifiers.control_key() && on_link(current))
            {
                CursorIcon::Pointer
            } else if in_shell(current) || in_bar(current) {
                CursorIcon::Default
            } else {
                CursorIcon::Text
            };
            if cur_hit.is_some() {
                self.popup_keyboard = false;
            }
            if submenu_changed {
                self.popup_submenu_open = next_submenu_open;
                self.popup_submenu_focus = None;
            }
            if needs_redraw {
                self.request_redraw();
            }
            if shape != self.cursor_shape
                && let Some(window) = &self.window
            {
                window.set_cursor(shape);
                self.cursor_shape = shape;
            }
        }
    }

    fn pointer_pressed(&mut self, button: MouseButton, event_loop: &ActiveEventLoop) {
        let Some((x, y)) = self.cursor else {
            return;
        };
        self.reset_caret_blink();
        if button == MouseButton::Right {
            self.app_menu_open = false;
            self.shell_menu = None;
            if let Some(tab_idx) = self.shell_hits.tab_at(x, y) {
                if let Some(tab) = self.tabs.get(tab_idx) {
                    self.context_at = None;
                    self.shell_menu = Some(ShellContextMenu {
                        x,
                        y,
                        kind: ShellMenuKind::Tab {
                            index: tab_idx,
                            path: tab.path.clone(),
                            tab_count: self.tabs.len(),
                        },
                    });
                    self.request_redraw();
                }
                return;
            }
            if let Some((path, is_dir)) = self.shell_hits.tree_item_at(x, y) {
                self.context_at = None;
                self.shell_menu = Some(ShellContextMenu {
                    x,
                    y,
                    kind: ShellMenuKind::TreeRow { path, is_dir },
                });
                self.request_redraw();
                return;
            }
            if self.shell_hits.is_sidebar(x, y)
                && let Some(root) = self.workspace.root()
            {
                self.context_at = None;
                self.shell_menu = Some(ShellContextMenu {
                    x,
                    y,
                    kind: ShellMenuKind::WorkspaceRoot {
                        root: root.to_owned(),
                    },
                });
                self.request_redraw();
                return;
            }
            if !self.editor_rect.contains(x, y) {
                return;
            }
            self.object_modal.close();
            self.callout_picker.close();
            self.code_lang_picker.close();
            if self.active_mut().markdown.select_image_at(x, y).is_some() {
                self.context_link = None;
                self.context_object = None;
            } else {
                if !self.active().markdown.selection_contains(x, y) {
                    self.active_mut().markdown.place_caret(x, y, false);
                }
                self.context_link = self
                    .active()
                    .markdown
                    .link_info_at_point(x, y)
                    .or_else(|| self.active().markdown.link_info_at_caret());
                self.context_object = self
                    .active()
                    .markdown
                    .source_object_at(x, y)
                    .or_else(|| self.active().markdown.source_object_at_caret());
            }
            self.context_at = Some((x, y));
            self.popup_focus = Some(0);
            self.popup_keyboard = false;
            self.popup_submenu_open = false;
            self.popup_submenu_focus = None;
            self.request_redraw();
            return;
        }
        if button == MouseButton::Middle {
            if let Some(idx) = self.shell_hits.tab_at(x, y)
                && let Some(tab) = self.tabs.get(idx)
                && (self.tabs.len() > 1 || tab.path.is_some() || tab.markdown.is_dirty())
            {
                self.pending_close_tab_ids.clear();
                self.request_close_tab(idx, None);
            }
            return;
        }
        if button != MouseButton::Left {
            return;
        }
        if let Some(renderer) = &self.renderer
            && let Some(window) = &self.window
            && let Some(dir) = viewer_window::resize_direction(
                renderer.logical_size(),
                (x, y),
                window.is_maximized(),
            )
        {
            let _ = window.drag_resize_window(dir);
            return;
        }
        if self.shell_menu.is_some()
            && !self
                .shell_hits
                .shell_menu_rect
                .is_some_and(|r| r.contains(x, y))
        {
            self.shell_menu = None;
            self.request_redraw();
        }
        if self.app_menu_open
            && !self
                .shell_hits
                .app_menu_rect
                .is_some_and(|r| r.contains(x, y))
        {
            let on_toggle = matches!(
                self.shell_hits.action_at(x, y),
                Some(ShellAction::ToggleAppMenu)
            );
            if !on_toggle {
                self.app_menu_open = false;
                self.request_redraw();
            }
        }
        if self.shell_hits.is_sidebar_resize(x, y) {
            self.panel_resize_drag = Some(PanelResizeDrag::Left {
                start_x: x,
                start_w: self.prefs.sidebar_width,
            });
            return;
        }
        if self.shell_hits.is_inspector_resize(x, y) {
            self.panel_resize_drag = Some(PanelResizeDrag::Right {
                start_x: x,
                start_w: self.prefs.inspector_width,
            });
            return;
        }
        if self.drop_banner.contains(x, y) {
            if self.drop_banner.handle_pointer(x, y) {
                self.drop_banner_at = None;
                self.request_redraw();
            }
            return;
        }
        if self.plugin_preview.is_open() {
            if let Some(action) = self.plugin_preview.handle_pointer(x, y) {
                self.apply_preview_action(action);
            } else {
                self.request_redraw();
            }
            return;
        }
        if self.confirm_dialog.is_open() {
            if let Some(action) = self.confirm_dialog.handle_pointer(x, y) {
                self.apply_confirm_action(action, event_loop);
            } else {
                self.request_redraw();
            }
            return;
        }
        if self.export_dialog.is_open() {
            if let Some(action) = self.export_dialog.handle_pointer(x, y) {
                self.apply_export_action(action);
            } else {
                self.request_redraw();
            }
            return;
        }
        if self.settings_dialog.is_open() {
            if let Some(action) = self.settings_dialog.handle_pointer(x, y) {
                self.apply_settings_action(action);
            } else {
                self.request_redraw();
            }
            return;
        }
        if self.command_palette.is_open() {
            if let Some(action) = self.command_palette.handle_pointer(
                x,
                y,
                self.renderer.as_ref(),
                self.modifiers.shift_key(),
            ) {
                match action {
                    PaletteAction::Run(choice) => self.run_palette_choice(choice),
                    PaletteAction::Close => self.request_redraw(),
                }
            } else {
                self.request_redraw();
            }
            return;
        }
        if self.object_modal.is_open() {
            if let Some(commit) = self.object_modal.handle_pointer(
                x,
                y,
                self.renderer.as_ref(),
                self.modifiers.shift_key(),
            ) {
                self.apply_modal_commit(commit);
            } else {
                self.request_redraw();
            }
            return;
        }
        if self.emoji_popup.is_open() {
            if let Some((colon, shortcode)) = self.emoji_popup.pick_at(x, y) {
                let before = self.active().markdown.revision();
                let selection = self.active().markdown.selection();
                let dirty = self.active().markdown.is_dirty();
                self.active_mut()
                    .markdown
                    .complete_emoji_shortcode(colon, shortcode);
                self.after_edit(before, selection, dirty);
                self.request_redraw();
                return;
            }
            self.emoji_popup.close();
        }
        if self.code_lang_picker.is_open() {
            if self.code_bar.contains(x, y)
                && let Some(action) = self.code_bar.action_at(x, y)
            {
                self.apply_code_action(action);
                return;
            }
            let inside = self.code_lang_picker.contains(x, y);
            if let Some(action) = self.code_lang_picker.handle_pointer(
                x,
                y,
                self.renderer.as_ref(),
                self.modifiers.shift_key(),
            ) {
                self.apply_lang_picker_action(action);
            } else {
                self.request_redraw();
            }
            if inside {
                return;
            }
        }
        if self.callout_picker.is_open() {
            let picked = self.callout_picker.pick_at(x, y);
            let inside = self.callout_picker.contains(x, y);
            self.callout_picker.close();
            self.code_lang_picker.close();
            if let Some((hint_byte, alert)) = picked {
                let before = self.active().markdown.revision();
                let selection = self.active().markdown.selection();
                let dirty = self.active().markdown.is_dirty();
                self.active_mut()
                    .markdown
                    .set_callout_kind(hint_byte, alert);
                self.after_edit(before, selection, dirty);
            }
            self.request_redraw();
            if inside {
                return;
            }
        }
        if let Some(popup) = self.popup.as_ref().filter(|popup| popup.contains(x, y)) {
            match popup.hit_at(x, y) {
                Some(MenuHit::SubmenuItem(index)) => {
                    if let Some(command) = popup.submenu_command_at(index) {
                        self.dispatch(command);
                    }
                }
                Some(MenuHit::Item(index)) => {
                    if popup.is_submenu_trigger(index) {
                        self.popup_submenu_open = !self.popup_submenu_open;
                        self.popup_submenu_focus = None;
                        self.request_redraw();
                    } else if let Some(command) = popup.command_at(index) {
                        self.dispatch(command);
                    }
                }
                None => {}
            }
            return;
        }
        // Desktop Shell Chrome (Tab Bar, Sidebar, Status Bar) hits.
        if self.shell_hits.contains(x, y) {
            if let Some(action) = self.shell_hits.action_at(x, y).cloned() {
                if !matches!(action, ShellAction::FocusPluginInput { .. }) {
                    self.plugin_host.clear_focus();
                }
                self.handle_shell_action(action, event_loop);
            } else {
                self.plugin_host.clear_focus();
                self.request_redraw();
            }
            return;
        }
        if self.plugin_host.has_input_focus() {
            self.plugin_host.clear_focus();
        }
        if self.find_bar.contains(x, y) {
            self.context_at = None;
            self.popup_focus = None;
            if let Some(action) = self.find_bar.handle_pointer(
                x,
                y,
                self.renderer.as_ref(),
                self.modifiers.shift_key(),
            ) {
                self.apply_find_action(action);
            } else {
                self.request_redraw();
            }
            return;
        }
        if self.image_bar.contains(x, y) {
            if let Some(action) = self.image_bar.action_at(x, y) {
                self.apply_image_action(action);
            }
            return;
        }
        if let Some(hit) = self.active().markdown.selected_image()
            && ImageBar::handle_rect(hit.rect).contains(x, y)
        {
            self.image_resize_drag = Some(ImageResizeDrag {
                source_byte: hit.source_byte,
                block_end: hit.block_end,
                rect: hit.rect,
                preview_w: hit.rect.w,
            });
            self.request_redraw();
            return;
        }
        if self.code_bar.contains(x, y) {
            if let Some(action) = self.code_bar.action_at(x, y) {
                self.apply_code_action(action);
            }
            return;
        }
        if self.editor_rect.contains(x, y)
            && let Some(hit) = self.active().markdown.code_block_at(x, y)
            && let Some(action) =
                CodeBar::lang_action_at(&hit, self.current_style(), self.renderer.as_ref(), x, y)
        {
            self.apply_code_action(action);
            return;
        }
        if self.find_bar.has_focus() {
            self.find_bar.unfocus();
        }

        self.context_at = None;
        self.context_link = None;
        self.context_object = None;
        self.dismiss_toolbar = false;
        self.popup_focus = None;
        if let Some(bar) = self.scrollbar.filter(|bar| bar.hit(x, y)) {
            self.scroll_drag = Some(y - bar.thumb.y);
            self.request_redraw();
            return;
        }
        if let Some(bar) = self.active().markdown.table_bar_at(x, y) {
            let max = (bar.content - bar.track.w).max(0.0);
            if max > 0.0 && bar.track.w > 0.0 {
                let ratio = ((x - bar.track.x) / bar.track.w).clamp(0.0, 1.0);
                self.active_mut()
                    .markdown
                    .set_table_hscroll(bar.key, ratio * max);
            }
            self.table_bar_drag = Some(bar);
            self.request_redraw();
            return;
        }
        if let Some((block, _)) = self.active().markdown.table_col_border_at(x, y) {
            let now = Instant::now();
            let double = self.last_click.is_some_and(|click| {
                now.duration_since(click.time) <= Duration::from_millis(450)
                    && (x - click.at.0).abs().max((y - click.at.1).abs()) <= 6.0
            });
            self.last_click = Some(Click {
                at: (x, y),
                time: now,
                count: if double { 2 } else { 1 },
            });
            if double {
                self.active_mut().markdown.reset_table_col_widths(block);
            } else {
                self.table_col_drag = self.active().markdown.start_table_col_resize(x, y);
            }
            self.request_redraw();
            return;
        }
        if let Some(control) = self.active().markdown.property_control_at(x, y) {
            self.handle_property_control(control);
            return;
        }
        if let Some(hit) = self.active().markdown.callout_badge_at(x, y) {
            self.callout_picker.open(hit);
            self.request_redraw();
            return;
        }
        if self.activate_link(x, y) || self.active_mut().markdown.toggle_details_at(x, y) {
            self.request_redraw();
            return;
        }
        if let Some(hit) = self.active_mut().markdown.select_image_at(x, y) {
            let now = Instant::now();
            let double = self.last_click.is_some_and(|click| {
                now.duration_since(click.time) <= Duration::from_millis(500)
                    && (x - click.at.0).abs().max((y - click.at.1).abs()) <= 6.0
            });
            self.last_click = Some(Click {
                at: (x, y),
                time: now,
                count: if double { 2 } else { 1 },
            });
            if double
                && let Some(info) = self
                    .active()
                    .markdown
                    .inspect_image(hit.source_byte, hit.block_end)
            {
                self.object_modal.open_image(info);
            }
            self.request_redraw();
            return;
        }
        if let Some(obj) = self.active().markdown.source_object_at(x, y)
            && obj.kind == ObjectKind::FootnoteRef
        {
            self.active_mut().markdown.focus_source_object(&obj);
            self.follow_caret = true;
            self.request_redraw();
            return;
        }

        if self.active_mut().markdown.toggle_fold_at(x, y) {
            self.request_redraw();
            return;
        }
        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        if self.active_mut().markdown.toggle_task_at(x, y) {
            self.after_edit(before, selection, dirty);
        } else {
            let now = Instant::now();
            let count = self
                .last_click
                .filter(|click| {
                    now.duration_since(click.time) <= Duration::from_millis(500)
                        && (x - click.at.0).abs().max((y - click.at.1).abs()) <= 5.0
                        && click.count < 3
                })
                .map_or(1, |click| click.count + 1);
            self.last_click = Some(Click {
                at: (x, y),
                time: now,
                count,
            });
            let extend = self.modifiers.shift_key();
            self.drag_selecting = self
                .active_mut()
                .markdown
                .begin_selection(x, y, count, extend);
            self.after_edit(before, selection, dirty);
        }
        self.request_redraw();
    }

    fn release_pointer(&mut self) {
        self.find_bar.release();
        self.object_modal.release();
        self.command_palette.release();
        self.code_lang_picker.release();
        if let Some(drag) = self.image_resize_drag.take() {
            let before = self.active().markdown.revision();
            let selection = self.active().markdown.selection();
            let dirty = self.active().markdown.is_dirty();
            let px = drag.preview_w.round().clamp(48.0, 760.0) as u32;
            self.active_mut().markdown.resize_image(
                drag.source_byte,
                drag.block_end,
                Some(ImageWidth::Px(px)),
            );
            self.after_edit(before, selection, dirty);
            self.request_redraw();
            return;
        }
        if self.table_col_drag.take().is_some() || self.table_bar_drag.take().is_some() {
            self.request_redraw();
            return;
        }
        if self.panel_resize_drag.take().is_some() {
            self.persist_preferences();
            self.request_redraw();
            return;
        }
        if self.scroll_drag.take().is_some() || self.drag_selecting {
            self.drag_selecting = false;
            self.active_mut().markdown.end_selection();
            self.request_redraw();
        }
    }
}

impl ApplicationHandler<AppEvent> for Viewer {
    fn user_event(&mut self, _: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::ImagesLoaded(loaded) => {
                let mut updated = false;
                for tab in &mut self.tabs {
                    if loaded.revision == tab.asset_revision {
                        for (dest, image) in loaded.images {
                            tab.markdown.set_image(&dest, Some(image));
                        }
                        updated = true;
                        break;
                    }
                }
                if updated {
                    self.request_redraw();
                }
            }
            AppEvent::WorkspaceChanged => {
                self.workspace.refresh();
                self.check_external_changes();
                self.refresh_plugin_host();
                self.request_redraw();
            }
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let init_w = f64::from(self.prefs.window_width.unwrap_or(1280).clamp(640, 3840));
        let init_h = f64::from(self.prefs.window_height.unwrap_or(800).clamp(420, 2160));
        let mut attrs = Window::default_attributes()
            .with_title(TITLE)
            .with_decorations(false)
            .with_inner_size(LogicalSize::new(init_w, init_h))
            .with_min_inner_size(LogicalSize::new(640.0, 420.0));
        if let (Some(wx), Some(wy)) = (self.prefs.window_x, self.prefs.window_y)
            && (-16000..=16000).contains(&wx)
            && (-16000..=16000).contains(&wy)
        {
            attrs = attrs.with_position(PhysicalPosition::new(wx, wy));
        }
        if self.prefs.window_maximized {
            attrs = attrs.with_maximized(true);
        }
        if let Some(icon) = load_app_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }
        let window = match event_loop.create_window(attrs) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                eprintln!("{TITLE}: {error}");
                event_loop.exit();
                return;
            }
        };
        let style = self.style_for_theme(window.theme());
        for tab in &mut self.tabs {
            tab.markdown.set_style(style);
        }
        let (body, mono, cjk) = writing_fonts();
        match Renderer::new(
            Arc::clone(&window),
            style.background,
            FontSet {
                body: &body,
                mono: &mono,
                body_cjk: &cjk,
                ..FontSet::default()
            },
            400,
        ) {
            Ok(renderer) => self.renderer = Some(renderer),
            Err(error) => {
                eprintln!("{TITLE}: {error}");
                event_loop.exit();
                return;
            }
        }
        window.set_ime_allowed(true);
        window.set_cursor(CursorIcon::Text);
        viewer_window::apply_window_chrome(&window, style.dark);
        window.request_redraw();
        self.window = Some(window);
        self.refresh_title();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(window) = self.window.as_ref().filter(|window| window.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                self.request_close_window(event_loop);
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Moved(_) => {
                self.capture_window_bounds();
                self.pending_bounds_save = Some(Instant::now());
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize();
                }
                if matches!(event, WindowEvent::ScaleFactorChanged { .. }) {
                    for tab in &mut self.tabs {
                        tab.markdown.invalidate_fonts();
                    }
                }
                self.capture_window_bounds();
                self.pending_bounds_save = Some(Instant::now());
                viewer_window::apply_window_chrome(
                    self.window.as_ref().unwrap(),
                    self.active().markdown.style().dark,
                );
                self.ime_area = None;
                self.request_redraw();
            }
            WindowEvent::ThemeChanged(_) => {
                if self.theme_override.is_none() {
                    self.apply_visual_style();
                }
            }
            WindowEvent::Focused(focused) => {
                self.focused = focused;
                self.reset_caret_blink();
                if focused {
                    self.check_external_changes();
                } else {
                    self.flush_active_draft();
                    self.persist_session();
                    self.release_pointer();
                    self.ime_area = None;
                    self.context_at = None;
                    self.popup_focus = None;
                    self.modifiers = ModifiersState::empty();
                }
                self.request_redraw();
            }
            WindowEvent::Ime(event) => self.ime(event),
            WindowEvent::CursorMoved { position, .. } => {
                let position = position.to_logical::<f32>(window.scale_factor());
                self.pointer_moved(position.x, position.y);
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => self.pointer_pressed(button, event_loop),
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => self.release_pointer(),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::MouseWheel { delta, .. } => {
                let (mut dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * 40.0, y * 40.0),
                    MouseScrollDelta::PixelDelta(point) => {
                        let p = point.to_logical::<f32>(window.scale_factor());
                        (p.x, p.y)
                    }
                };
                if self.plugin_preview.scroll_wheel(dy) {
                    window.request_redraw();
                    return;
                }
                if self.confirm_dialog.scroll_wheel(dy) {
                    window.request_redraw();
                    return;
                }
                if self.settings_dialog.scroll_wheel(dy) {
                    window.request_redraw();
                    return;
                }
                if self.command_palette.scroll_wheel(dy) {
                    window.request_redraw();
                    return;
                }
                if self.code_lang_picker.scroll_wheel(dy) {
                    window.request_redraw();
                    return;
                }
                if let Some((cx, cy)) = self.cursor
                    && self.prefs.tabs_enabled
                    && !self.prefs.focus_mode
                    && self.shell_hits.title_bar_rect.contains(cx, cy)
                {
                    let delta = if dx.abs() > 0.01 { -dx } else { -dy };
                    self.scroll_tabs_by(delta);
                    return;
                }
                if let Some((cx, cy)) = self.cursor
                    && self.shell_hits.is_sidebar(cx, cy)
                {
                    self.sidebar_scroll_y = (self.sidebar_scroll_y - dy).max(0.0);
                    window.request_redraw();
                    return;
                }
                if let Some((cx, cy)) = self.cursor
                    && self.shell_hits.is_inspector(cx, cy)
                {
                    self.inspector_scroll_y = (self.inspector_scroll_y - dy).max(0.0);
                    window.request_redraw();
                    return;
                }
                if self.modifiers.control_key() && dy.abs() > 0.0 {
                    self.dispatch(if dy > 0.0 {
                        Command::ZoomIn
                    } else {
                        Command::ZoomOut
                    });
                    return;
                }
                if self.modifiers.shift_key() && dx.abs() < 0.01 {
                    dx = dy;
                }
                if dx.abs() > 0.01
                    && let Some((cx, cy)) = self.cursor
                    && self.active_mut().markdown.scroll_table_at(cx, cy, dx)
                {
                    self.follow_caret = false;
                    self.context_at = None;
                    self.popup_focus = None;
                    self.request_redraw();
                    return;
                }
                self.follow_caret = false;
                self.context_at = None;
                self.popup_focus = None;
                self.wake_springs();
                let tab = self.active_mut();
                let max_s = tab.max_scroll.max(0.0);
                let next_target = (tab.scroll_spring.target() - dy).clamp(0.0, max_s);
                tab.scroll_spring.set_target(next_target);
                self.schedule_session_save();
                self.request_redraw();
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.keyboard(event, event_loop),
            WindowEvent::HoveredFile(path) => {
                let first = self.hovered_files.is_empty();
                if !self.hovered_files.contains(&path) {
                    self.hovered_files.push(path);
                }
                if first {
                    self.wake_springs();
                    self.drop_spring.snap(0.0);
                    self.drop_spring.set_target(1.0);
                }
                self.request_redraw();
            }
            WindowEvent::HoveredFileCancelled => {
                self.hovered_files.clear();
                self.drop_spring.snap(0.0);
                self.request_redraw();
            }
            WindowEvent::DroppedFile(path) => {
                self.hovered_files.clear();
                self.drop_spring.snap(0.0);
                match DropKind::classify(&path) {
                    DropKind::Image => {
                        let revision = self.active().markdown.revision();
                        let selection = self.active().markdown.selection();
                        let dirty = self.active().markdown.is_dirty();
                        self.insert_image_path(&path);
                        self.after_edit(revision, selection, dirty);
                        self.request_redraw();
                    }
                    DropKind::Folder => {
                        self.set_workspace_root(path);
                        self.set_sidebar_open(true);
                        self.sidebar_tab = SidebarTab::Files;
                        self.persist_preferences();
                        self.persist_session();
                        self.refresh_plugin_host();
                        self.request_redraw();
                    }
                    DropKind::Document => {
                        self.open_or_focus_file(&path);
                    }
                    DropKind::Unsupported => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.to_string_lossy().into_owned());
                        let msg = if lume_i18n::locale() == lume_i18n::Locale::EnUs {
                            format!("Unsupported file type: {name}")
                        } else {
                            format!("暂不支持拖入该文件类型：{name}")
                        };
                        self.drop_banner.show(msg);
                        self.drop_banner_at = Some(Instant::now());
                        self.request_redraw();
                    }
                }
            }
            _ => {}
        }
        self.reconcile_ime();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        const BLINK_MS: u64 = 530;
        let now = Instant::now();
        self.maybe_autosave_draft();

        let mut next_wake: Option<Instant> = None;
        let mut schedule = |t: Instant| {
            next_wake = Some(match next_wake {
                Some(prev) => prev.min(t),
                None => t,
            });
        };

        self.sync_overlay_springs();
        if self.any_spring_active() {
            let dt = if self.springs_running {
                now.duration_since(self.last_anim_tick)
                    .as_secs_f32()
                    .min(0.05)
            } else {
                self.springs_running = true;
                0.008
            };
            self.last_anim_tick = now;
            let mut still_running = false;
            still_running |= self.inspector_pill_spring.step(dt);
            still_running |= self.sidebar_spring.step(dt);
            still_running |= self.inspector_spring.step(dt);
            still_running |= self.tab_pill_spring.step(dt);
            still_running |= self.settings_spring.step(dt);
            still_running |= self.palette_spring.step(dt);
            still_running |= self.export_spring.step(dt);
            still_running |= self.confirm_spring.step(dt);
            still_running |= self.preview_spring.step(dt);
            still_running |= self.object_modal_spring.step(dt);
            still_running |= self.find_spring.step(dt);
            still_running |= self.popup_spring.step(dt);
            still_running |= self.code_lang_spring.step(dt);
            still_running |= self.callout_spring.step(dt);
            still_running |= self.app_menu_spring.step(dt);
            still_running |= self.shell_menu_spring.step(dt);
            still_running |= self.emoji_spring.step(dt);
            still_running |= self.drop_spring.step(dt);
            still_running |= self.settings_dialog.step_springs(dt);
            if let Some(tab) = self.tabs.get_mut(self.active_tab)
                && !tab.scroll_spring.is_settled()
            {
                let scroll_active = tab.scroll_spring.step(dt);
                tab.scroll_y = tab
                    .scroll_spring
                    .value()
                    .clamp(0.0, tab.max_scroll.max(0.0));
                still_running |= scroll_active;
            }
            self.request_redraw();
            if still_running {
                schedule(now + Duration::from_millis(8));
            } else {
                self.springs_running = false;
            }
        } else {
            self.springs_running = false;
            self.last_anim_tick = now;
        }

        if let Some(moved_at) = self.pending_bounds_save {
            let flush_at = moved_at + Duration::from_millis(450);
            if now >= flush_at {
                self.pending_bounds_save = None;
                self.persist_preferences();
            } else {
                schedule(flush_at);
            }
        }

        if let Some(changed_at) = self.pending_session_save {
            let flush_at = changed_at + Duration::from_millis(450);
            if now >= flush_at {
                self.persist_session();
            } else {
                schedule(flush_at);
            }
        }

        if let Some(shown_at) = self.drop_banner_at {
            let expire = shown_at + Duration::from_millis(4500);
            if now >= expire {
                self.drop_banner_at = None;
                self.drop_banner.clear();
                self.request_redraw();
            } else {
                schedule(expire);
            }
        }

        if let Some((_, shown_at)) = &self.status_notice {
            let expire = *shown_at + Duration::from_secs(4);
            if now >= expire {
                self.status_notice = None;
                self.request_redraw();
            } else {
                schedule(expire);
            }
        }

        if let Some(tab) = self.tabs.get(self.active_tab)
            && tab.draft_saved_rev != tab.markdown.revision()
            && let Some(edit_at) = tab.last_edit_at
        {
            schedule(edit_at + Duration::from_millis(1250));
        }

        if self.caret_blink_active() {
            let elapsed_ms = self.caret_blink_anchor.elapsed().as_millis() as u64;
            let phase = (elapsed_ms / BLINK_MS).is_multiple_of(2);
            if phase != self.caret_visible {
                self.caret_visible = phase;
                self.request_redraw();
            }
            let next_step = (elapsed_ms / BLINK_MS + 1) * BLINK_MS;
            schedule(self.caret_blink_anchor + Duration::from_millis(next_step));
        } else if !self.caret_visible {
            self.caret_visible = true;
        }

        match next_wake {
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
    let app_paths = AppPaths::resolve();
    let prefs = load_preferences(&app_paths);
    prefs.language.apply();
    let plugin_dirs = if let Some(override_dir) =
        std::env::var_os("LUME_PLUGINS_DIR").filter(|v| !v.is_empty())
    {
        vec![PathBuf::from(override_dir)]
    } else {
        let mut dirs = vec![app_paths.plugins_dir()];
        if let Some(bundled) = discover_bundled_plugins_dir(std::env::current_exe().ok().as_deref())
            && !dirs.iter().any(|d| d == &bundled)
        {
            dirs.push(bundled);
        }
        dirs
    };
    let mut plugins =
        PluginRegistry::with_dirs(plugin_dirs, prefs.disabled_plugins.iter().cloned());
    plugins.reload();
    let dark = prefs.theme_override.unwrap_or(false);
    let init_theme = prefs
        .active_theme_plugin
        .as_deref()
        .and_then(|id| plugins.find_active_theme(id));
    let init_palette = init_theme.map(|loaded| if dark { loaded.dark } else { loaded.light });
    let init_dark_code_palette = init_theme.map(|loaded| loaded.dark);
    let init_style = match prefs.theme_override {
        Some(true) => style_for(Some(Theme::Dark), prefs.font_size),
        Some(false) => style_for(Some(Theme::Light), prefs.font_size),
        None => style_for(None, prefs.font_size),
    }
    .with_writing_layout(
        prefs.font_size,
        prefs.line_height,
        prefs.writing_width.pixels(),
    )
    .with_syntax_palette(init_palette)
    .with_dark_code_blocks(prefs.dark_code_blocks, init_dark_code_palette);
    let mut initial_tab = DocumentTab::new(
        1,
        MarkdownEditor::new(SAMPLE),
        None,
        "可编辑示例".into(),
        init_style,
    );
    initial_tab
        .markdown
        .set_code_line_numbers(prefs.code_line_numbers);
    initial_tab
        .markdown
        .set_code_editor_options(prefs.code_editor_options());

    let mut workspace = WorkspaceTree::default();
    if let Some(dir) = prefs.workspace_dir.clone()
        && fs::is_dir(&dir)
    {
        workspace.set_root(dir);
    }
    let watch_proxy = event_loop.create_proxy();
    let watcher = WorkspaceWatcher::new(move || {
        let _ = watch_proxy.send_event(AppEvent::WorkspaceChanged);
    });
    if let Some(root) = workspace.root() {
        watcher.watch(Some(root.to_path_buf()));
    }

    let init_pill = match prefs.inspector_tab {
        InspectorTab::Outline => 0.0,
        InspectorTab::Statistics => 1.0,
    };
    let mut viewer = Viewer {
        tabs: vec![initial_tab],
        active_tab: 0,
        next_tab_id: 2,
        app_paths,
        plugins,
        plugin_host: PluginHost::default(),
        sidebar_open: prefs.sidebar_open,
        sidebar_spring: Spring::new(
            if prefs.sidebar_open { 1.0 } else { 0.0 },
            SpringConfig::unit_gentle(),
        ),
        sidebar_tab: prefs.sidebar_tab,
        inspector_open: prefs.inspector_open,
        inspector_spring: Spring::new(
            if prefs.inspector_open { 1.0 } else { 0.0 },
            SpringConfig::unit_gentle(),
        ),
        inspector_tab: prefs.inspector_tab,
        inspector_scroll_y: 0.0,
        inspector_pill_spring: Spring::new(init_pill, SpringConfig::unit_snappy()),
        tab_pill_spring: Spring2D::new(0.0, 96.0, SpringConfig::snappy()),
        tab_pill_layout_key: 0,
        tab_scroll_x: 0.0,
        settings_spring: Spring::new(0.0, SpringConfig::modal()),
        palette_spring: Spring::new(0.0, SpringConfig::modal()),
        export_spring: Spring::new(0.0, SpringConfig::modal()),
        confirm_spring: Spring::new(0.0, SpringConfig::modal()),
        preview_spring: Spring::new(0.0, SpringConfig::modal()),
        object_modal_spring: Spring::new(0.0, SpringConfig::modal()),
        find_spring: Spring::new(0.0, SpringConfig::popover()),
        popup_spring: Spring::new(0.0, SpringConfig::popover()),
        popup_anim_key: None,
        code_lang_spring: Spring::new(0.0, SpringConfig::popover()),
        callout_spring: Spring::new(0.0, SpringConfig::popover()),
        app_menu_spring: Spring::new(0.0, SpringConfig::popover()),
        shell_menu_spring: Spring::new(0.0, SpringConfig::popover()),
        shell_menu_anim_key: None,
        emoji_spring: Spring::new(0.0, SpringConfig::popover()),
        modal_backdrop: ModalBackdropCache::default(),
        drop_spring: Spring::new(0.0, SpringConfig::unit_snappy()),
        springs_running: false,
        last_anim_tick: Instant::now(),
        app_menu_open: false,
        shell_menu: None,
        panel_resize_drag: None,
        last_titlebar_click: None,
        theme_override: prefs.theme_override,
        font_size: prefs.font_size,
        prefs,
        workspace,
        watcher,
        pending_close_tab_ids: VecDeque::new(),
        pending_bounds_save: None,
        pending_session_save: None,
        hovered_files: Vec::new(),
        drop_banner: DropNoticeBanner::default(),
        drop_banner_at: None,
        sidebar_scroll_y: 0.0,
        shell_hits: ShellHits::default(),
        editor_rect: Rect::new(0.0, 0.0, 1280.0, 800.0),
        status_notice: None,
        window: None,
        renderer: None,
        clipboard: None,
        assets: Loader::new(event_loop.create_proxy()),
        scrollbar: None,
        scroll_drag: None,
        cursor: None,
        cursor_shape: CursorIcon::Text,
        drag_selecting: false,
        last_click: None,
        follow_caret: false,
        focused: false,
        ime_route: Default::default(),
        ime_area: None,
        modifiers: ModifiersState::empty(),
        context_at: None,
        context_link: None,
        context_object: None,
        popup: None,
        popup_focus: None,
        popup_keyboard: false,
        popup_submenu_open: false,
        popup_submenu_focus: None,
        dismiss_toolbar: false,
        find_bar: FindBar::default(),
        image_bar: ImageBar::default(),
        image_resize_drag: None,
        code_bar: CodeBar::default(),
        code_lang_picker: CodeLangPicker::default(),
        callout_picker: CalloutPicker::default(),
        object_modal: ObjectModal::default(),
        command_palette: CommandPalette::default(),
        settings_dialog: SettingsDialog::default(),
        export_dialog: ExportDialog::default(),
        confirm_dialog: ConfirmDialog::default(),
        plugin_preview: PluginPreviewDialog::default(),
        emoji_popup: EmojiPopup::default(),
        caret_blink_anchor: Instant::now(),
        caret_visible: true,
        table_col_drag: None,
        table_bar_drag: None,
    };

    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if !args.is_empty() {
        for arg in args {
            if fs::is_dir(&arg) {
                viewer.set_workspace_root(arg);
                viewer.sidebar_open = true;
                viewer.sidebar_spring.snap(1.0);
                viewer.sidebar_tab = SidebarTab::Files;
                viewer.prefs.sidebar_open = true;
                viewer.prefs.sidebar_tab = SidebarTab::Files;
                viewer.persist_preferences();
                let first_md = viewer
                    .workspace
                    .rows()
                    .iter()
                    .find(|row| !row.is_dir)
                    .map(|row| row.path.clone());
                if let Some(first) = first_md {
                    viewer.open_or_focus_file(&first);
                }
            } else {
                viewer.open_or_focus_file(&arg);
            }
        }
    } else {
        let mut restored_any = false;
        let mut restored_active = 0usize;
        if let Some(session) = load_session(&viewer.app_paths) {
            if let Some(dir) = session.workspace_dir
                && fs::is_dir(&dir)
            {
                viewer.set_workspace_root(dir);
            }
            for (orig_idx, entry) in session.tabs.into_iter().enumerate() {
                let before_len = viewer.tabs.len();
                let mut opened_idx = None;
                if let Some(path) = entry.path.as_deref()
                    && fs::is_file(path)
                {
                    viewer.open_or_focus_file_with_workspace(path, false);
                    opened_idx = Some(viewer.active_tab);
                } else if let Some(key) = entry.draft_key.as_deref()
                    && let Some(draft) = load_draft_by_key(&viewer.app_paths, key)
                    && (entry.path.is_some() || !draft.content.is_empty())
                {
                    let id = viewer.alloc_tab_id();
                    if let Some(n) = draft
                        .name
                        .rsplit_once(' ')
                        .and_then(|(_, tail)| tail.parse::<u64>().ok())
                    {
                        viewer.next_tab_id = viewer.next_tab_id.max(n.saturating_add(1));
                    }
                    let style = viewer.current_style();
                    let mut markdown = MarkdownEditor::from_draft("", &draft.content);
                    markdown.set_code_line_numbers(viewer.prefs.code_line_numbers);
                    markdown.set_code_editor_options(viewer.prefs.code_editor_options());
                    let mut tab = DocumentTab::new(id, markdown, None, draft.name, style);
                    tab.draft_key = draft.key;
                    let reuse = viewer.tabs.len() == 1
                        && viewer.tabs[0].path.is_none()
                        && !viewer.tabs[0].markdown.is_dirty()
                        && !restored_any;
                    if reuse {
                        viewer.tabs[0] = tab;
                        viewer.active_tab = 0;
                    } else {
                        viewer.tabs.push(tab);
                        viewer.active_tab = viewer.tabs.len() - 1;
                    }
                    opened_idx = Some(viewer.active_tab);
                }
                if let Some(idx) = opened_idx {
                    if entry.source_mode && !viewer.tabs[idx].markdown.is_code_file() {
                        viewer.tabs[idx].markdown.set_mode(EditMode::Source);
                    }
                    let y = entry.scroll_y.max(0.0);
                    viewer.tabs[idx].scroll_y = y;
                    viewer.tabs[idx].scroll_spring.snap(y);
                    if orig_idx == session.active_index {
                        restored_active = idx;
                    }
                    restored_any = true;
                } else if viewer.tabs.len() != before_len {
                    restored_any = true;
                }
            }
            if restored_any && restored_active < viewer.tabs.len() {
                viewer.active_tab = restored_active;
                viewer.sync_tab_pill(true);
            }
        }

        // Silently restore any remaining hot-exit / crash-recovery buffer snapshots.
        let backups = list_drafts(&viewer.app_paths);
        let mut recovered_any = false;
        for backup in backups {
            if backup.key.starts_with("archived-") {
                continue;
            }
            if let Some(path) = backup.path.as_deref()
                && fs::is_file(path)
            {
                let clean = canonical_clean(path);
                if viewer
                    .tabs
                    .iter()
                    .any(|tab| tab.path.as_deref() == Some(clean.as_path()))
                {
                    continue;
                }
                if let Ok((disk_source, _, _)) = read_document(&clean)
                    && disk_source == backup.content
                {
                    remove_draft(&viewer.app_paths, &backup.key);
                    continue;
                }
                viewer.open_or_focus_file(path);
                recovered_any = true;
            } else if !backup.content.is_empty()
                && !viewer.tabs.iter().any(|tab| tab.draft_key == backup.key)
            {
                let id = viewer.alloc_tab_id();
                if let Some(n) = backup
                    .name
                    .rsplit_once(' ')
                    .and_then(|(_, tail)| tail.parse::<u64>().ok())
                {
                    viewer.next_tab_id = viewer.next_tab_id.max(n.saturating_add(1));
                }
                let style = viewer.current_style();
                let mut markdown = MarkdownEditor::from_draft("", &backup.content);
                markdown.set_code_line_numbers(viewer.prefs.code_line_numbers);
                markdown.set_code_editor_options(viewer.prefs.code_editor_options());
                let mut tab = DocumentTab::new(id, markdown, None, backup.name, style);
                tab.draft_key = backup.key;
                if viewer.tabs.len() == 1
                    && viewer.tabs[0].path.is_none()
                    && !viewer.tabs[0].markdown.is_dirty()
                    && !restored_any
                    && !recovered_any
                {
                    viewer.tabs[0] = tab;
                    viewer.active_tab = 0;
                } else {
                    viewer.tabs.push(tab);
                    viewer.active_tab = viewer.tabs.len() - 1;
                }
                recovered_any = true;
            }
        }
        let _ = recovered_any;
    }

    viewer.sync_inspector_for_active_doc();
    viewer.refresh_plugin_host();
    event_loop.run_app(&mut viewer)?;
    Ok(())
}

/// Drives a reversible overlay spring (smooth open AND smooth close) from a boolean open flag.
/// Starts at `0.08` on cold open so frame 0 renders immediately with crisp solidity and zero
/// ghostly silhouette, while preserving in-flight momentum if re-opened mid-close.
fn sync_reversible_spring(spring: &mut Spring, open: bool) {
    if open {
        if spring.target() < 0.5 {
            if spring.value() < 0.18 {
                spring.snap(0.18);
            }
            spring.set_target(1.0);
        }
    } else if spring.target() > 0.5 {
        spring.set_target(0.0);
    }
}

/// Drives an open-animated overlay spring whose backing state is cleared immediately on close.
fn sync_open_only_spring(spring: &mut Spring, open: bool) {
    if open {
        if spring.target() < 0.5 {
            spring.snap(0.18);
            spring.set_target(1.0);
        }
    } else if spring.target() > 0.5 || spring.value() > 0.0 {
        spring.snap(0.0);
    }
}

/// Drives a popover spring that also replays smoothly whenever its anchor key moves.
fn sync_keyed_popover_spring<K: PartialEq>(
    spring: &mut Spring,
    last_key: &mut Option<K>,
    next_key: Option<K>,
) {
    match next_key {
        Some(key) => {
            if last_key.as_ref() != Some(&key) {
                spring.snap(0.18);
                spring.set_target(1.0);
                *last_key = Some(key);
            }
        }
        None => {
            if last_key.is_some() || spring.value() > 0.0 {
                spring.snap(0.0);
                *last_key = None;
            }
        }
    }
}
