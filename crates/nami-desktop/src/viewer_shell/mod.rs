//! Pure-Rust Lume desktop chrome (40px frameless Liquid Glass `TitleBar` with Safari pill tabs,
//! floating 10px frosted glass Explorer & Outline/Statistics side islands, and 28px Lume `StatusBar`
//! with upward frosted `AppActionMenu`), powered declaratively by `lume-cpui`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lume_cpui::{
    HitMap, Icon, Node, TextBasis, box_, custom, divider, hstack, icon_node, paint_icon, render,
    spacer, text, vdivider, vstack,
};
use lume_markdown_renderer::{
    Color, DecorationTone, DocumentStats, EditMode, FontKind, Frame, HeadingItem, InterfaceStyle,
    LineEnding, LumeChrome, MarkdownStyle, Rect,
};

use super::viewer_anim::{VISIBLE_EPSILON, paint_animated_popover_sheet};
use super::viewer_plugins::{
    PluginPanelTab, PluginPanelView, PluginSectionView, PluginStatusBadge,
};
use super::viewer_storage::{InspectorTab, TreeRow, tr};

pub(crate) const TITLE_BAR_H: f32 = 40.0;
pub(crate) const STATUS_BAR_H: f32 = 28.0;
pub(crate) const ISLAND_MARGIN: f32 = 6.0;
pub(crate) const ISLAND_RADIUS: f32 = 10.0;
pub(crate) const MIN_PANEL_W: f32 = 180.0;
pub(crate) const MAX_PANEL_W: f32 = 380.0;

/// User actions emitted by clicking interactive `lume-cpui` desktop shell elements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShellAction {
    DragWindow,
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
    SelectTab(usize),
    CloseTab(usize),
    CloseOtherTabs(usize),
    CloseTabsRight(usize),
    NewTab,
    ToggleSidebar,
    ToggleInspector,
    ToggleAppMenu,
    ToggleTabsSection,
    ToggleWorkspaceSection,
    OpenFileDialog,
    OpenFolder,
    CloseWorkspace,
    RefreshWorkspace,
    ToggleDir(PathBuf),
    OpenFile(PathBuf),
    CreateFileIn(PathBuf),
    CreateFolderIn(PathBuf),
    RenamePath(PathBuf),
    DeletePath(PathBuf),
    RevealInExplorer(PathBuf),
    SelectInspectorTab(InspectorTab),
    JumpHeading(usize),
    ReloadExternal,
    DismissExternal,
    SaveFile,
    OpenExportDialog,
    OpenFind,
    OpenCommandPalette,
    OpenLanguagePicker,
    OpenSettings,
    ToggleLineEnding,
    ToggleFocusMode,
    ToggleTheme,
    ToggleInterfaceStyle,
    ToggleMode,
    SelectLeftPanel(Option<String>),
    RefreshPluginPanel,
    FocusPluginInput {
        panel_id: String,
        section_id: String,
    },
    SubmitPluginInput {
        panel_id: String,
        section_id: String,
    },
    RunPluginPanelAction {
        panel_id: String,
        section_id: String,
        action_id: String,
    },
    RunPluginItemAction {
        panel_id: String,
        section_id: String,
        action_id: String,
        row: String,
    },
    PreviewPluginRow {
        panel_id: String,
        section_id: String,
        row: String,
    },
    OpenPluginRowFile(String),
    ClickPluginStatus(String),
}

/// Active right-click context menu anchored over a tab pill or Explorer file/folder row.
#[derive(Clone, Debug)]
pub(crate) enum ShellMenuKind {
    Tab {
        index: usize,
        path: Option<PathBuf>,
        tab_count: usize,
    },
    TreeRow {
        path: PathBuf,
        is_dir: bool,
    },
    WorkspaceRoot {
        root: PathBuf,
    },
}

/// Open right-click shell context menu descriptor.
#[derive(Clone, Debug)]
pub(crate) struct ShellContextMenu {
    pub x: f32,
    pub y: f32,
    pub kind: ShellMenuKind,
}

/// Summary descriptor for one open document tab rendered in the `TitleBar` and Explorer.
pub(crate) struct TabSummary<'a> {
    pub title: &'a str,
    pub dirty: bool,
    pub active: bool,
    pub is_code: bool,
    pub closable: bool,
}

/// Complete immutable snapshot passed into [`paint_shell`] each frame.
pub(crate) struct ShellState<'a> {
    pub style: MarkdownStyle,
    pub interface_style: InterfaceStyle,
    pub focus_mode: bool,
    pub tabs_enabled: bool,
    pub status_bar_enabled: bool,
    pub maximized: bool,
    pub cursor: Option<(f32, f32)>,
    pub sidebar_open: bool,
    pub sidebar_open_t: f32,
    pub sidebar_width: f32,
    pub sidebar_scroll_y: f32,
    pub tabs_section_open: bool,
    pub workspace_section_open: bool,
    pub inspector_open: bool,
    pub inspector_open_t: f32,
    pub inspector_tab: InspectorTab,
    pub inspector_width: f32,
    pub inspector_scroll_y: f32,
    pub inspector_pill_t: f32,
    pub tab_pill_rect: Option<(f32, f32)>,
    pub tab_scroll_x: f32,
    pub active_heading_idx: Option<usize>,
    pub app_menu_open: bool,
    pub app_menu_t: f32,
    pub shell_menu: Option<&'a ShellContextMenu>,
    pub shell_menu_t: f32,
    pub tabs: &'a [TabSummary<'a>],
    pub workspace_label: Option<&'a str>,
    pub tree_rows: &'a [TreeRow],
    pub active_path: Option<&'a Path>,
    pub headings: &'a [HeadingItem],
    pub stats: DocumentStats,
    pub ending: LineEnding,
    pub has_bom: bool,
    pub mode: EditMode,
    pub is_code_file: bool,
    pub language_name: &'a str,
    pub externally_modified: bool,
    pub status_notice: Option<&'a str>,
    pub plugin_status_badges: &'a [PluginStatusBadge],
    pub left_panel_tabs: &'a [PluginPanelTab],
    pub active_plugin_panel: Option<&'a PluginPanelView>,
    pub file_badges: &'a HashMap<PathBuf, (String, DecorationTone)>,
    pub dir_badges: &'a HashMap<PathBuf, DecorationTone>,
}

/// Hit-test geometry collected from `lume-cpui` shell rendering for the last frame.
#[derive(Default)]
pub(crate) struct ShellHits {
    pub title_bar_rect: Rect,
    pub focus_pill_rect: Option<Rect>,
    pub sidebar_rect: Option<Rect>,
    pub sidebar_resize_rect: Option<Rect>,
    pub inspector_rect: Option<Rect>,
    pub inspector_resize_rect: Option<Rect>,
    pub status_bar_rect: Rect,
    pub app_menu_rect: Option<Rect>,
    pub shell_menu_rect: Option<Rect>,
    title_hits: HitMap<ShellAction>,
    sidebar_hits: HitMap<ShellAction>,
    inspector_hits: HitMap<ShellAction>,
    status_hits: HitMap<ShellAction>,
    app_menu_hits: HitMap<ShellAction>,
    shell_menu_hits: HitMap<ShellAction>,
}

impl ShellHits {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.shell_menu_rect.is_some_and(|r| r.contains(x, y))
            || self.app_menu_rect.is_some_and(|r| r.contains(x, y))
            || self.focus_pill_rect.is_some_and(|r| r.contains(x, y))
            || (self.title_bar_rect.w > 0.0 && self.title_bar_rect.contains(x, y))
            || self.sidebar_rect.is_some_and(|r| r.contains(x, y))
            || self.sidebar_resize_rect.is_some_and(|r| r.contains(x, y))
            || self.inspector_rect.is_some_and(|r| r.contains(x, y))
            || self.inspector_resize_rect.is_some_and(|r| r.contains(x, y))
            || (self.status_bar_rect.w > 0.0 && self.status_bar_rect.contains(x, y))
    }

    pub fn action_at(&self, x: f32, y: f32) -> Option<&ShellAction> {
        if self.shell_menu_rect.is_some_and(|r| r.contains(x, y)) {
            return self.shell_menu_hits.at(x, y);
        }
        if self.app_menu_rect.is_some_and(|r| r.contains(x, y)) {
            return self.app_menu_hits.at(x, y);
        }
        if self.focus_pill_rect.is_some_and(|r| r.contains(x, y)) {
            return self.title_hits.at(x, y);
        }
        if self.title_bar_rect.w > 0.0 && self.title_bar_rect.contains(x, y) {
            return self.title_hits.at(x, y);
        }
        if self.sidebar_rect.is_some_and(|r| r.contains(x, y)) {
            return self.sidebar_hits.at(x, y);
        }
        if self.inspector_rect.is_some_and(|r| r.contains(x, y)) {
            return self.inspector_hits.at(x, y);
        }
        if self.status_bar_rect.w > 0.0 && self.status_bar_rect.contains(x, y) {
            return self.status_hits.at(x, y);
        }
        None
    }

    /// Returns the tab index hit by a right-click on the `TitleBar` or Explorer Tabs section.
    pub fn tab_at(&self, x: f32, y: f32) -> Option<usize> {
        match self
            .title_hits
            .at(x, y)
            .or_else(|| self.sidebar_hits.at(x, y))
        {
            Some(ShellAction::SelectTab(idx) | ShellAction::CloseTab(idx)) => Some(*idx),
            _ => None,
        }
    }

    /// Returns `(path, is_dir)` hit by a right-click on an Explorer file/folder row.
    pub fn tree_item_at(&self, x: f32, y: f32) -> Option<(PathBuf, bool)> {
        match self.sidebar_hits.at(x, y) {
            Some(ShellAction::ToggleDir(p)) => Some((p.clone(), true)),
            Some(ShellAction::OpenFile(p)) => Some((p.clone(), false)),
            _ => None,
        }
    }

    pub fn is_sidebar(&self, x: f32, y: f32) -> bool {
        self.sidebar_rect.is_some_and(|r| r.contains(x, y))
    }

    pub fn is_inspector(&self, x: f32, y: f32) -> bool {
        self.inspector_rect.is_some_and(|r| r.contains(x, y))
    }

    pub fn is_sidebar_resize(&self, x: f32, y: f32) -> bool {
        self.sidebar_resize_rect.is_some_and(|r| r.contains(x, y))
    }

    pub fn is_inspector_resize(&self, x: f32, y: f32) -> bool {
        self.inspector_resize_rect.is_some_and(|r| r.contains(x, y))
    }
}

/// Computes the effective left & right island widths for a window of width `w`.
pub(crate) fn resolved_panel_widths(
    window_w: f32,
    sidebar_open: bool,
    sidebar_width: f32,
    inspector_open: bool,
    inspector_width: f32,
    glass: bool,
) -> (f32, f32) {
    let margin = if glass { ISLAND_MARGIN } else { 0.0 };
    let max_each = (window_w * 0.36).clamp(MIN_PANEL_W, MAX_PANEL_W);
    let mut left = if sidebar_open && window_w >= 560.0 {
        sidebar_width.clamp(MIN_PANEL_W, max_each)
    } else {
        0.0
    };
    let mut right = if inspector_open && window_w >= 760.0 {
        inspector_width.clamp(MIN_PANEL_W, max_each)
    } else {
        0.0
    };
    // Keep at least 320px for the central writing paper canvas.
    let needed_min_center = 320.0;
    let total_side = left
        + right
        + if left > 0.0 { margin } else { 0.0 }
        + if right > 0.0 { margin } else { 0.0 };
    if window_w - total_side < needed_min_center {
        if right > 0.0 {
            right = 0.0;
        }
        if window_w - left - margin < needed_min_center {
            left = 0.0;
        }
    }
    (left, right)
}

/// Computed horizontal geometry for content-sized, overflow-safe document tabs inside the 40px `TitleBar`.
#[derive(Debug, Clone)]
pub(crate) struct TitleTabLayout {
    /// Logical width of each tab inside the segmented tab strip.
    pub widths: Vec<f32>,
    /// Unscrolled logical left X coordinate of each tab relative to track inner left (`0.0`).
    pub local_xs: Vec<f32>,
    /// Display title truncated to fit cleanly inside `widths[i]`.
    pub labels: Vec<String>,
    /// Visible inner viewport width of the tab strip (`<= max_track_w - 4.0`).
    pub viewport_w: f32,
    /// Total width of the enclosing segmented tab track (`viewport_w + 4.0`), strictly bounded so
    /// `+` and right window controls (`Minimize`/`Maximize`/`Close`) can never be pushed off-screen.
    pub track_w: f32,
    /// Maximum horizontal scroll offset (`(content_w - viewport_w).max(0.0)`).
    pub max_scroll_x: f32,
    /// Whether tabs overflow the available `TitleBar` budget and expose `<` / `>` scroll controls.
    pub overflows: bool,
}

const TITLE_TAB_TRACK_X: f32 = 8.0;
const TITLE_TAB_TRACK_PAD: f32 = 2.0;
const TITLE_TAB_GAP: f32 = 2.0;
const TITLE_TAB_MAX_W: f32 = 240.0;

fn truncate_to_width(s: &str, max_w: f32, measure: &mut impl FnMut(&str) -> f32) -> String {
    if measure(s) <= max_w {
        return s.to_owned();
    }
    let ellipsis = "…";
    let ell_w = measure(ellipsis);
    if max_w <= ell_w {
        return ellipsis.to_owned();
    }
    let mut best = String::new();
    for ch in s.chars() {
        best.push(ch);
        if measure(&best) + ell_w > max_w {
            best.pop();
            break;
        }
    }
    best.push('…');
    best
}

/// Computes content-sized widths, unscrolled positions, viewport clamp, and labels for all `TitleBar` tabs.
///
/// Guarantees two invariants regardless of tab count (even 100+ tabs):
/// 1. Every tab always keeps its full natural title width (`<= 240px`) without squishing normal
///    titles into `…` — once tabs exceed the bar width, horizontal mouse-wheel scrolling takes over.
/// 2. The outer track width never exceeds the space remaining after reserving `+`, drag space,
///    optional `···` menu, and the 3 window control buttons.
pub(crate) fn compute_title_bar_tab_layout<F>(
    window_w: f32,
    tabs: &[(&str, bool)],
    status_bar_enabled: bool,
    mut measure: F,
) -> TitleTabLayout
where
    F: FnMut(&str) -> f32,
{
    if tabs.is_empty() {
        return TitleTabLayout {
            widths: Vec::new(),
            local_xs: Vec::new(),
            labels: Vec::new(),
            viewport_w: 0.0,
            track_w: 0.0,
            max_scroll_x: 0.0,
            overflows: false,
        };
    }

    // Reserve fixed space on the right so window controls (`-`, `□`, `×`), optional `···`,
    // drag handle buffer, and `+` button can NEVER be pushed off-screen.
    let menu_reserve = if status_bar_enabled { 0.0 } else { 34.0 };
    let window_controls_w = 34.0 * 3.0 + 2.0 * 2.0 + 6.0; // 112px
    let drag_reserve = 12.0;
    let plus_reserve = 6.0 + 28.0; // gap(6) + plus(28) = 34px
    let non_track_w =
        TITLE_TAB_TRACK_X + plus_reserve + drag_reserve + menu_reserve + window_controls_w;
    let max_track_w_plain = (window_w - non_track_w).max(68.0);
    let max_inner_w_plain = (max_track_w_plain - TITLE_TAB_TRACK_PAD * 2.0).max(64.0);

    let multi = tabs.len() > 1;
    let gaps_total = TITLE_TAB_GAP * (tabs.len().saturating_sub(1) as f32);
    let mut chrome_ws = Vec::with_capacity(tabs.len());
    let mut widths = Vec::with_capacity(tabs.len());
    for &(title, dirty) in tabs {
        let has_trailing = multi || dirty;
        // pl(9) + icon(13) + gap(5) + [gap(5) + trailing(16) + pr(5) | pr(9)]
        let chrome_w = if has_trailing {
            9.0 + 13.0 + 5.0 + 5.0 + 16.0 + 5.0
        } else {
            9.0 + 13.0 + 5.0 + 9.0
        };
        let min_w = if has_trailing { 76.0 } else { 64.0 };
        let title_w = measure(title).ceil();
        let nat = (chrome_w + title_w + 2.0).clamp(min_w, TITLE_TAB_MAX_W);
        chrome_ws.push(chrome_w);
        widths.push(nat);
    }

    let mut local_xs = Vec::with_capacity(tabs.len());
    let mut labels = Vec::with_capacity(tabs.len());
    let mut cursor_x = 0.0;
    for (idx, &(title, _)) in tabs.iter().enumerate() {
        let w = widths[idx];
        local_xs.push(cursor_x);
        let text_budget = (w - chrome_ws[idx]).max(16.0);
        labels.push(truncate_to_width(title, text_budget, &mut measure));
        cursor_x += w + TITLE_TAB_GAP;
    }

    let content_w = widths.iter().sum::<f32>() + gaps_total;
    let clamped_viewport = content_w.min(max_inner_w_plain).max(0.0);
    let track_w = clamped_viewport + TITLE_TAB_TRACK_PAD * 2.0;
    let max_scroll_x = (content_w - clamped_viewport).max(0.0);
    TitleTabLayout {
        widths,
        local_xs,
        labels,
        viewport_w: clamped_viewport,
        track_w,
        max_scroll_x,
        overflows: max_scroll_x > 0.5,
    }
}

/// Computes the central writing canvas viewport rectangle after reserving chrome & side islands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn editor_viewport(
    window_size: (f32, f32),
    focus_mode: bool,
    status_bar_enabled: bool,
    sidebar_open_t: f32,
    sidebar_width: f32,
    inspector_open_t: f32,
    inspector_width: f32,
    interface_style: InterfaceStyle,
) -> Rect {
    let (w, h) = window_size;
    if focus_mode {
        return Rect::new(0.0, 0.0, w.max(1.0), h.max(1.0));
    }
    let glass = interface_style == InterfaceStyle::LiquidGlass;
    let margin = if glass { ISLAND_MARGIN } else { 0.0 };
    let status_h = if status_bar_enabled {
        STATUS_BAR_H
    } else {
        0.0
    };
    let left_t = sidebar_open_t.clamp(0.0, 1.0);
    let right_t = inspector_open_t.clamp(0.0, 1.0);
    let (left_w, right_w) = resolved_panel_widths(
        w,
        left_t > 0.01,
        sidebar_width,
        right_t > 0.01,
        inspector_width,
        glass,
    );
    let left_pad = if left_w > 0.0 {
        (left_w + margin) * left_t
    } else {
        0.0
    };
    let right_pad = if right_w > 0.0 {
        (right_w + margin) * right_t
    } else {
        0.0
    };
    Rect::new(
        left_pad,
        TITLE_BAR_H,
        (w - left_pad - right_pad).max(1.0),
        (h - TITLE_BAR_H - status_h).max(1.0),
    )
}

fn basis_for(frame: &mut Frame<'_>) -> TextBasis {
    let m = frame.metrics(FontKind::Ui, 12.0);
    TextBasis {
        ui_size: 12.0,
        x_height: m.x_height,
        cap_height: m.cap_height,
    }
}

/// Paints all desktop shell chrome panels using `lume-cpui` and returns their hit map.
pub(crate) fn paint_shell(
    frame: &mut Frame<'_>,
    window: Rect,
    state: &ShellState<'_>,
) -> ShellHits {
    let chrome = LumeChrome::for_theme(state.style.dark, state.interface_style);
    let glass = state.interface_style == InterfaceStyle::LiquidGlass;
    let basis = basis_for(frame);
    let mut hits = ShellHits::default();

    // Focus Mode: full-bleed paper canvas with a quiet top-right floating exit capsule.
    if state.focus_mode {
        let pill_w = 112.0;
        let pill_h = 28.0;
        let pill_rect = Rect::new(
            (window.right() - pill_w - 14.0).max(8.0),
            12.0,
            pill_w,
            pill_h,
        );
        let is_hov = hovered(state.cursor, pill_rect);
        let fg = if is_hov {
            chrome.text_primary
        } else {
            chrome.text_muted
        };
        let pill_node = hstack()
            .w_full()
            .h_full()
            .px(10.0)
            .gap(6.0)
            .items_center()
            .justify_center()
            .rounded(8.0)
            .glass(chrome.floating_control_glass())
            .hit(ShellAction::ToggleFocusMode)
            .child(icon_node(Icon::Eye, 13.0, 1.6, fg))
            .child(text(tr("退出专注", "Exit Focus")).text_size(11.5).color(fg));
        hits.focus_pill_rect = Some(pill_rect);
        hits.title_hits = render(frame, basis, pill_rect, pill_node);
        return hits;
    }

    // 1. Top 40px TitleBar with crisp rounded-rectangle segmented tab strip (content-sized tabs).
    let title_rect = Rect::new(window.x, window.y, window.w, TITLE_BAR_H);
    hits.title_bar_rect = title_rect;
    frame.rect(title_rect, chrome.shell_bg);
    let tab_inputs: Vec<(&str, bool)> = state
        .tabs
        .iter()
        .map(|t| (t.title, t.dirty || t.closable))
        .collect();
    let tab_layout =
        compute_title_bar_tab_layout(window.w, &tab_inputs, state.status_bar_enabled, |s| {
            frame.measure(FontKind::Ui, 12.0, s)
        });
    if state.tabs_enabled && !state.tabs.is_empty() && tab_layout.track_w > 4.0 {
        let track_bg = if chrome.dark {
            Color::rgba(1.0, 1.0, 1.0, 0.055)
        } else {
            Color::rgba(0.0, 0.0, 0.0, 0.048)
        };
        let active_bg = if chrome.dark {
            Color::rgba(1.0, 1.0, 1.0, 0.12)
        } else {
            Color::hex(0xffffff).alpha(0.92)
        };
        let track_rect = Rect::new(
            title_rect.x + TITLE_TAB_TRACK_X,
            title_rect.y + 6.0,
            tab_layout.track_w,
            28.0,
        );
        frame.rect_clipped(track_rect, track_bg, 9.0, title_rect);
        let track_border = track_rect.inset(0.375, 0.375);
        frame.stroke(
            &lume_render::rounded_outline(
                track_border.x,
                track_border.y,
                track_border.w,
                track_border.h,
                9.0,
            ),
            0.75,
            chrome.hairline_subtle,
            title_rect,
        );
        let scroll_x = state.tab_scroll_x.clamp(0.0, tab_layout.max_scroll_x);
        let inner_track_rect = Rect::new(
            track_rect.x + TITLE_TAB_TRACK_PAD,
            track_rect.y + TITLE_TAB_TRACK_PAD,
            tab_layout.viewport_w,
            24.0,
        );
        if let Some((pill_local_x, pill_w)) = state.tab_pill_rect
            && pill_w > 4.0
        {
            let active_rect = Rect::new(
                inner_track_rect.x + pill_local_x - scroll_x,
                inner_track_rect.y,
                pill_w,
                24.0,
            );
            frame.within(inner_track_rect, |frame| {
                frame.rect_clipped(active_rect, active_bg, 7.0, inner_track_rect);
                let active_border = active_rect.inset(0.25, 0.25);
                frame.stroke(
                    &lume_render::rounded_outline(
                        active_border.x,
                        active_border.y,
                        active_border.w,
                        active_border.h,
                        7.0,
                    ),
                    0.5,
                    chrome.hairline,
                    inner_track_rect,
                );
            });
        }
    }
    let title_tree = build_title_bar(chrome, window.w, state, &tab_layout);
    hits.title_hits = render(frame, basis, title_rect, title_tree);
    if state.tabs_enabled && tab_layout.overflows {
        let scroll_x = state.tab_scroll_x.clamp(0.0, tab_layout.max_scroll_x);
        let inner_track = Rect::new(
            title_rect.x + TITLE_TAB_TRACK_X + TITLE_TAB_TRACK_PAD,
            title_rect.y + 8.0,
            tab_layout.viewport_w,
            24.0,
        );
        let fade_base = if chrome.dark {
            chrome.shell_bg.mix(Color::hex(0xffffff), 0.945)
        } else {
            chrome.shell_bg.mix(Color::hex(0x000000), 0.952)
        };
        let steps = 8usize;
        let step_w = 2.0_f32;
        if scroll_x > 1.0 {
            for i in 0..steps {
                let t = 1.0 - i as f32 / steps as f32;
                let a = (t * t * 0.92).clamp(0.0, 0.92);
                frame.rect_clipped(
                    Rect::new(
                        inner_track.x + i as f32 * step_w,
                        inner_track.y,
                        step_w,
                        inner_track.h,
                    ),
                    fade_base.alpha(a),
                    0.0,
                    inner_track,
                );
            }
        }
        if scroll_x < tab_layout.max_scroll_x - 1.0 {
            for i in 0..steps {
                let t = 1.0 - i as f32 / steps as f32;
                let a = (t * t * 0.92).clamp(0.0, 0.92);
                frame.rect_clipped(
                    Rect::new(
                        inner_track.right() - (i + 1) as f32 * step_w,
                        inner_track.y,
                        step_w,
                        inner_track.h,
                    ),
                    fade_base.alpha(a),
                    0.0,
                    inner_track,
                );
            }
        }
    }

    let status_h = if state.status_bar_enabled {
        STATUS_BAR_H
    } else {
        0.0
    };
    let body_y = window.y + TITLE_BAR_H;
    let body_h = (window.h - TITLE_BAR_H - status_h).max(0.0);
    let left_t = state.sidebar_open_t.clamp(0.0, 1.0);
    let right_t = state.inspector_open_t.clamp(0.0, 1.0);
    let (left_w, right_w) = resolved_panel_widths(
        window.w,
        left_t > 0.02,
        state.sidebar_width,
        right_t > 0.02,
        state.inspector_width,
        glass,
    );

    // 2. Left Floating 10px Frosted Glass Island — Explorer / Plugin Panel (Smooth edge slide).
    if left_w > 0.0 && left_t > 0.02 && body_h >= 60.0 {
        let margin = if glass { ISLAND_MARGIN } else { 0.0 };
        let slide = (1.0 - left_t) * (left_w + margin);
        let rect = Rect::new(
            window.x + margin - slide,
            body_y + margin,
            left_w,
            (body_h - margin * 2.0).max(40.0),
        );
        // Paint paper backdrop cleanly behind visible island strip so it floats over paper.
        if glass {
            let strip_w = ((left_w + margin) * left_t).max(0.0);
            frame.rect(
                Rect::new(window.x, body_y, strip_w, body_h),
                chrome.paper_bg,
            );
        }
        let visible_rect = rect.intersect(window);
        if visible_rect.w > 2.0 {
            hits.sidebar_rect = Some(visible_rect);
            if left_t > 0.95 {
                hits.sidebar_resize_rect = Some(Rect::new(
                    rect.right() - 4.0,
                    rect.y + 8.0,
                    8.0,
                    (rect.h - 16.0).max(0.0),
                ));
            }
            let tree = build_explorer_island(chrome, rect, state);
            hits.sidebar_hits = render(frame, basis, rect, tree);
        }
    }

    // 3. Right Floating 10px Frosted Glass Island — Document Inspector (Smooth edge slide).
    if right_w > 0.0 && right_t > 0.02 && body_h >= 60.0 {
        let margin = if glass { ISLAND_MARGIN } else { 0.0 };
        let slide = (1.0 - right_t) * (right_w + margin);
        let rect = Rect::new(
            window.right() - right_w - margin + slide,
            body_y + margin,
            right_w,
            (body_h - margin * 2.0).max(40.0),
        );
        if glass {
            let strip_w = ((right_w + margin) * right_t).max(0.0);
            frame.rect(
                Rect::new(window.right() - strip_w, body_y, strip_w, body_h),
                chrome.paper_bg,
            );
        }
        let visible_rect = rect.intersect(window);
        if visible_rect.w > 2.0 {
            hits.inspector_rect = Some(visible_rect);
            if right_t > 0.95 {
                hits.inspector_resize_rect = Some(Rect::new(
                    rect.x - 4.0,
                    rect.y + 8.0,
                    8.0,
                    (rect.h - 16.0).max(0.0),
                ));
            }
            let tree = build_inspector_island(chrome, rect, state);
            hits.inspector_hits = render(frame, basis, rect, tree);
        }
    }

    // 4. Bottom 28px Lume StatusBar (optional; when hidden, `···` menu falls back to TitleBar right).
    let status_rect = if state.status_bar_enabled {
        let rect = Rect::new(
            window.x,
            (window.bottom() - STATUS_BAR_H).max(body_y),
            window.w,
            STATUS_BAR_H,
        );
        hits.status_bar_rect = rect;
        let status_tree = build_status_bar(chrome, rect, state);
        hits.status_hits = render(frame, basis, rect, status_tree);
        rect
    } else {
        Rect::new(window.x, window.bottom(), 0.0, 0.0)
    };

    // 5. Floating Frosted AppActionMenu (upward from StatusBar `···`, or downward from TitleBar `···` when StatusBar is hidden).
    if state.app_menu_open || state.app_menu_t > VISIBLE_EPSILON {
        let menu_w = 264.0_f32.min((window.w - 16.0).max(160.0));
        let base_h: f32 = if state.workspace_label.is_some() {
            424.0
        } else {
            398.0
        };
        let menu_h = base_h.min((window.h - status_h - 16.0).max(120.0));
        let menu_rect = if state.status_bar_enabled {
            Rect::new(
                window.x + 8.0,
                (status_rect.y - menu_h - 6.0).max(TITLE_BAR_H + 6.0),
                menu_w,
                menu_h,
            )
        } else {
            Rect::new(
                (window.right() - menu_w - 118.0).max(8.0),
                TITLE_BAR_H + 6.0,
                menu_w,
                menu_h,
            )
        };
        let pivot = if state.status_bar_enabled {
            (menu_rect.x + 24.0, menu_rect.bottom())
        } else {
            (menu_rect.right() - 24.0, menu_rect.y)
        };
        let slide = if state.status_bar_enabled { 8.0 } else { -8.0 };
        let menu_tree = build_app_action_menu(chrome, menu_rect, state);
        if let Some(menu_hits) = paint_animated_popover_sheet(
            frame,
            window,
            menu_rect,
            10.0,
            chrome.sheet_glass(),
            pivot,
            slide,
            state.app_menu_t,
            |f| render(f, basis, menu_rect, menu_tree),
        ) && state.app_menu_open
        {
            hits.app_menu_rect = Some(menu_rect);
            hits.app_menu_hits = menu_hits;
        }
    }

    // 6. Floating Frosted Shell Context Menu (Tab or Explorer right-click).
    if let Some(menu) = state.shell_menu {
        let (menu_rect, menu_tree) = build_shell_context_menu(chrome, window, menu, state.cursor);
        hits.shell_menu_rect = Some(menu_rect);
        if let Some(menu_hits) = paint_animated_popover_sheet(
            frame,
            window,
            menu_rect,
            10.0,
            chrome.sheet_glass(),
            (menu_rect.x, menu_rect.y),
            -5.0,
            state.shell_menu_t,
            |f| render(f, basis, menu_rect, menu_tree),
        ) {
            hits.shell_menu_hits = menu_hits;
        }
    }

    hits
}

fn hovered(cursor: Option<(f32, f32)>, rect: Rect) -> bool {
    cursor.is_some_and(|(x, y)| rect.contains(x, y))
}

fn build_title_bar<'a>(
    chrome: LumeChrome,
    window_w: f32,
    state: &'a ShellState<'a>,
    tab_layout: &TitleTabLayout,
) -> Node<'a, ShellAction> {
    let active_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.12)
    } else {
        Color::hex(0xffffff).alpha(0.92)
    };

    let mut row = hstack()
        .w_full()
        .flex_1()
        .pl(TITLE_TAB_TRACK_X)
        .pr(6.0)
        .gap(6.0)
        .items_center()
        .overflow_hidden();

    if state.tabs_enabled {
        let scroll_x = state.tab_scroll_x.clamp(0.0, tab_layout.max_scroll_x);
        let inner_track_x = TITLE_TAB_TRACK_X + TITLE_TAB_TRACK_PAD;
        let inner_track_rect = Rect::new(inner_track_x, 8.0, tab_layout.viewport_w, 24.0);

        let mut strip = hstack()
            .w(tab_layout.viewport_w)
            .h(24.0)
            .gap(TITLE_TAB_GAP)
            .items_center()
            .scroll_x(scroll_x)
            .flex_shrink(0.0);

        let multi = state.tabs.len() > 1;
        for (idx, tab) in state.tabs.iter().enumerate() {
            let tab_w = tab_layout.widths.get(idx).copied().unwrap_or(96.0);
            let local_x = tab_layout.local_xs.get(idx).copied().unwrap_or(0.0);
            let screen_x = inner_track_x + local_x - scroll_x;
            let raw_tab_rect = Rect::new(screen_x, 8.0, tab_w, 24.0);
            let visible_tab_rect = raw_tab_rect.intersect(inner_track_rect);
            let is_hov = visible_tab_rect.w > 0.0 && hovered(state.cursor, visible_tab_rect);
            let title_str = tab_layout
                .labels
                .get(idx)
                .cloned()
                .unwrap_or_else(|| tab.title.to_owned());
            let file_icon = if tab.is_code {
                Icon::FileCode
            } else {
                Icon::FileText
            };
            let icon_color = if tab.active {
                chrome.selected_ink
            } else if is_hov {
                chrome.text_primary
            } else {
                chrome.text_muted
            };
            let label_color = if tab.active || is_hov {
                chrome.text_primary
            } else {
                chrome.text_muted
            };
            let can_close = multi || tab.closable;
            let has_trailing = can_close || tab.dirty;

            let mut item = hstack()
                .w(tab_w)
                .h(24.0)
                .pl(9.0)
                .pr(if has_trailing { 5.0 } else { 9.0 })
                .gap(5.0)
                .items_center()
                .rounded(7.0)
                .overflow_hidden()
                .flex_shrink(0.0)
                .hit(ShellAction::SelectTab(idx));

            if tab.active && state.tab_pill_rect.is_none() {
                item = item.bg(active_bg).border(0.5, chrome.hairline);
            } else if !tab.active && is_hov {
                item = item.bg(chrome.hover_bg);
            }

            item = item
                .child(icon_node(file_icon, 13.0, 1.5, icon_color))
                .child(text(title_str).text_size(12.0).color(label_color).flex_1());

            if tab.dirty && (!can_close || !is_hov) {
                let mut dot = box_()
                    .size(16.0, 16.0)
                    .rounded(5.0)
                    .items_center()
                    .justify_center()
                    .flex_shrink(0.0);
                if can_close {
                    dot = dot.hit(ShellAction::CloseTab(idx));
                }
                item = item.child(
                    dot.child(
                        box_()
                            .size(6.0, 6.0)
                            .rounded(3.0)
                            .bg(chrome.accent)
                            .flex_shrink(0.0),
                    ),
                );
            } else if can_close && (tab.active || is_hov) {
                let close_rect = Rect::new(
                    raw_tab_rect.right() - 21.0,
                    raw_tab_rect.y + 4.0,
                    16.0,
                    16.0,
                )
                .intersect(inner_track_rect);
                let close_hov = close_rect.w > 0.0 && hovered(state.cursor, close_rect);
                item = item.child(
                    box_()
                        .size(16.0, 16.0)
                        .rounded(5.0)
                        .items_center()
                        .justify_center()
                        .flex_shrink(0.0)
                        .when(close_hov, |n| n.bg(chrome.hover_strong_bg))
                        .hit(ShellAction::CloseTab(idx))
                        .child(icon_node(
                            Icon::Close,
                            9.5,
                            1.6,
                            if close_hov {
                                chrome.text_primary
                            } else {
                                chrome.text_muted
                            },
                        )),
                );
            } else if can_close {
                // Keep trailing close-slot width reserved on inactive tabs so switching never shifts neighbors.
                item = item.child(box_().size(16.0, 16.0).flex_shrink(0.0));
            }

            strip = strip.child(item);
        }

        // Fixed-width outer track wrapper enclosing the horizontally wheel-scrollable tab strip.
        row = row.child(
            box_()
                .w(tab_layout.track_w)
                .h(28.0)
                .p(TITLE_TAB_TRACK_PAD)
                .items_center()
                .flex_shrink(0.0)
                .child(strip),
        );

        // New Tab `+` rounded-rectangle button matching window controls & segmented strip.
        let plus_x = TITLE_TAB_TRACK_X + tab_layout.track_w + 6.0;
        let plus_rect = Rect::new(plus_x, 6.0, 28.0, 28.0);
        let plus_hov = hovered(state.cursor, plus_rect);
        row = row.child(
            box_()
                .size(28.0, 28.0)
                .rounded(7.0)
                .items_center()
                .justify_center()
                .flex_shrink(0.0)
                .when(plus_hov, |n| n.bg(chrome.hover_bg))
                .hit(ShellAction::NewTab)
                .child(icon_node(
                    Icon::Plus,
                    13.5,
                    1.6,
                    if plus_hov {
                        chrome.text_primary
                    } else {
                        chrome.text_muted
                    },
                )),
        );
    } else if let Some(active) = state.tabs.iter().find(|t| t.active).or(state.tabs.first()) {
        let file_icon = if active.is_code {
            Icon::FileCode
        } else {
            Icon::FileText
        };
        let mut title_pill = hstack()
            .h(28.0)
            .px(10.0)
            .gap(6.0)
            .items_center()
            .flex_shrink(0.0)
            .hit(ShellAction::DragWindow)
            .child(icon_node(file_icon, 13.5, 1.5, chrome.selected_ink))
            .child(
                text(truncate_chars(active.title, 42))
                    .text_size(12.5)
                    .color(chrome.text_primary),
            );
        if active.dirty {
            title_pill = title_pill.child(
                box_()
                    .size(6.0, 6.0)
                    .rounded(3.0)
                    .bg(chrome.accent)
                    .flex_shrink(0.0),
            );
        }
        row = row.child(title_pill);
    }

    // Flexible native drag region across remaining middle space.
    row = row.child(box_().flex_1().h_full().hit(ShellAction::DragWindow));

    // When StatusBar is hidden, fall back to placing `···` AppActionMenu trigger on TitleBar right (matching `AppActionMenu.vue`).
    if !state.status_bar_enabled {
        let menu_x = window_w - 6.0 - 34.0 * 3.0 - 4.0 - 32.0;
        let menu_hov = hovered(state.cursor, Rect::new(menu_x, 6.0, 28.0, 28.0));
        row = row.child(
            box_()
                .size(28.0, 28.0)
                .rounded(7.0)
                .items_center()
                .justify_center()
                .flex_shrink(0.0)
                .when(state.app_menu_open, |n| {
                    n.bg(chrome.selection_bg).border(0.5, chrome.selection_ring)
                })
                .when(!state.app_menu_open && menu_hov, |n| n.bg(chrome.hover_bg))
                .hit(ShellAction::ToggleAppMenu)
                .child(icon_node(
                    Icon::MoreHorizontal,
                    15.0,
                    1.6,
                    if state.app_menu_open {
                        chrome.selected_ink
                    } else if menu_hov {
                        chrome.text_primary
                    } else {
                        chrome.text_muted
                    },
                )),
        );
    }

    // Right window controls (`Minimize`, `Maximize/Restore`, `Close`).
    let ctrl_y = 6.0;
    let close_x = window_w - 6.0 - 34.0;
    let max_x = close_x - 2.0 - 34.0;
    let min_x = max_x - 2.0 - 34.0;

    let min_hov = hovered(state.cursor, Rect::new(min_x, ctrl_y, 34.0, 28.0));
    let max_hov = hovered(state.cursor, Rect::new(max_x, ctrl_y, 34.0, 28.0));
    let close_hov = hovered(state.cursor, Rect::new(close_x, ctrl_y, 34.0, 28.0));

    let win_btn = |icon: Icon, size: f32, is_hov: bool, danger: bool, action: ShellAction| {
        let bg = if is_hov {
            if danger {
                Some(chrome.danger)
            } else {
                Some(chrome.hover_bg)
            }
        } else {
            None
        };
        let fg = if is_hov && danger {
            Color::hex(0xffffff)
        } else if is_hov {
            chrome.text_primary
        } else {
            chrome.text_muted
        };
        box_()
            .size(34.0, 28.0)
            .rounded(7.0)
            .items_center()
            .justify_center()
            .flex_shrink(0.0)
            .when_some(bg, |n, c| n.bg(c))
            .hit(action)
            .child(icon_node(icon, size, 1.5, fg))
    };

    row = row.child(
        hstack()
            .gap(2.0)
            .items_center()
            .flex_shrink(0.0)
            .child(win_btn(
                Icon::Minimize,
                12.5,
                min_hov,
                false,
                ShellAction::WindowMinimize,
            ))
            .child(win_btn(
                if state.maximized {
                    Icon::Restore
                } else {
                    Icon::Maximize
                },
                11.5,
                max_hov,
                false,
                ShellAction::WindowToggleMaximize,
            ))
            .child(win_btn(
                Icon::Close,
                12.5,
                close_hov,
                true,
                ShellAction::WindowClose,
            )),
    );

    vstack()
        .w_full()
        .h_full()
        .child(row)
        .child(divider(chrome.hairline_subtle))
}

fn build_left_panel_switcher<'a>(
    chrome: LumeChrome,
    state: &'a ShellState<'a>,
) -> Node<'a, ShellAction> {
    let explorer_active = state.active_plugin_panel.is_none();
    let track_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.055)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.048)
    };
    let active_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.12)
    } else {
        Color::hex(0xffffff).alpha(0.92)
    };
    let mut track = hstack()
        .w_full()
        .h(28.0)
        .p(2.0)
        .gap(2.0)
        .rounded(9.0)
        .bg(track_bg)
        .border(0.75, chrome.hairline_subtle)
        .items_center()
        .overflow_hidden();

    track = track.child(
        hstack()
            .flex_1()
            .h_full()
            .px(6.0)
            .gap(4.0)
            .rounded(7.0)
            .items_center()
            .justify_center()
            .overflow_hidden()
            .when(explorer_active, |n| {
                n.bg(active_bg).border(0.5, chrome.hairline)
            })
            .hit(ShellAction::SelectLeftPanel(None))
            .child(icon_node(
                Icon::Folder,
                12.0,
                1.6,
                if explorer_active {
                    chrome.text_primary
                } else {
                    chrome.text_muted
                },
            ))
            .child(
                text(tr("文件", "Files"))
                    .text_size(11.0)
                    .color(if explorer_active {
                        chrome.text_primary
                    } else {
                        chrome.text_muted
                    }),
            ),
    );

    for tab in state.left_panel_tabs {
        let short_title = truncate_chars(&tab.title, 7);
        track = track.child(
            hstack()
                .flex_1()
                .h_full()
                .px(6.0)
                .gap(4.0)
                .rounded(7.0)
                .items_center()
                .justify_center()
                .overflow_hidden()
                .when(tab.active, |n| n.bg(active_bg).border(0.5, chrome.hairline))
                .hit(ShellAction::SelectLeftPanel(Some(tab.panel_id.clone())))
                .child(icon_node(
                    tab.icon,
                    12.0,
                    1.6,
                    if tab.active {
                        chrome.selected_ink
                    } else {
                        chrome.text_muted
                    },
                ))
                .child(text(short_title).text_size(11.0).color(if tab.active {
                    chrome.text_primary
                } else {
                    chrome.text_muted
                })),
        );
    }

    box_()
        .w_full()
        .px(8.0)
        .pt(8.0)
        .pb(2.0)
        .flex_shrink(0.0)
        .child(track)
}

fn build_plugin_panel_inner<'a>(
    chrome: LumeChrome,
    island_rect: Rect,
    state: &'a ShellState<'a>,
    panel: &'a PluginPanelView,
) -> Node<'a, ShellAction> {
    let header = hstack()
        .w_full()
        .h(36.0)
        .pl(12.0)
        .pr(10.0)
        .gap(6.0)
        .items_center()
        .flex_shrink(0.0)
        .child(icon_node(panel.icon, 13.5, 1.6, chrome.selected_ink))
        .child(
            text(panel.title.as_str())
                .text_size(12.5)
                .color(chrome.text_primary)
                .flex_1(),
        )
        .child(
            box_()
                .size(26.0, 26.0)
                .rounded(7.0)
                .items_center()
                .justify_center()
                .hit(ShellAction::RefreshPluginPanel)
                .child(icon_node(Icon::Refresh, 13.0, 1.6, chrome.text_muted)),
        );

    let max_row_chars = ((island_rect.w - 76.0) / 6.8).floor().max(8.0) as usize;
    let card_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.035)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.025)
    };
    let input_bg = if chrome.dark {
        Color::rgba(0.0, 0.0, 0.0, 0.24)
    } else {
        Color::hex(0xffffff).alpha(0.86)
    };

    let mut content = vstack()
        .w_full()
        .flex_1()
        .px(8.0)
        .pb(12.0)
        .gap(8.0)
        .scroll_y(state.sidebar_scroll_y);

    for sec in &panel.sections {
        match sec {
            PluginSectionView::ActionBar { title, actions } => {
                let mut bar = hstack().w_full().gap(5.0).items_center();
                for act in actions {
                    let bg = if act.primary {
                        chrome.accent
                    } else {
                        chrome.hover_bg
                    };
                    let fg = if act.primary {
                        Color::hex(0xffffff)
                    } else {
                        chrome.text_primary
                    };
                    bar = bar.child(
                        box_()
                            .flex_1()
                            .h(26.0)
                            .px(6.0)
                            .rounded(7.0)
                            .bg(bg)
                            .when(!act.primary, |n| n.border(0.75, chrome.hairline))
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .hit(ShellAction::RunPluginPanelAction {
                                panel_id: panel.panel_id.clone(),
                                section_id: act.section_id.clone(),
                                action_id: act.action_id.clone(),
                            })
                            .child(text(act.label.as_str()).text_size(11.0).color(fg)),
                    );
                }
                content = content.child(
                    vstack()
                        .w_full()
                        .gap(5.0)
                        .flex_shrink(0.0)
                        .child(
                            box_().px(4.0).child(
                                text(title.as_str())
                                    .text_size(11.0)
                                    .color(chrome.text_muted),
                            ),
                        )
                        .child(bar),
                );
            }
            PluginSectionView::InputForm(form) => {
                let display = if form.text.is_empty() {
                    if form.focused {
                        "|".to_owned()
                    } else {
                        truncate_chars(&form.placeholder, max_row_chars)
                    }
                } else if form.focused {
                    format!("{}|", truncate_chars(&form.text, max_row_chars))
                } else {
                    truncate_chars(&form.text, max_row_chars)
                };
                let text_col = if form.text.is_empty() && !form.focused {
                    chrome.text_muted
                } else {
                    chrome.text_primary
                };
                let border_col = if form.focused {
                    chrome.accent
                } else {
                    chrome.hairline
                };
                content = content.child(
                    vstack()
                        .w_full()
                        .gap(5.0)
                        .flex_shrink(0.0)
                        .child(
                            box_().px(4.0).child(
                                text(form.title.as_str())
                                    .text_size(11.0)
                                    .color(chrome.text_muted),
                            ),
                        )
                        .child(
                            hstack()
                                .w_full()
                                .gap(5.0)
                                .items_center()
                                .child(
                                    hstack()
                                        .flex_1()
                                        .h(28.0)
                                        .px(8.0)
                                        .rounded(7.0)
                                        .bg(input_bg)
                                        .border(if form.focused { 1.25 } else { 0.75 }, border_col)
                                        .items_center()
                                        .overflow_hidden()
                                        .hit(ShellAction::FocusPluginInput {
                                            panel_id: panel.panel_id.clone(),
                                            section_id: form.section_id.clone(),
                                        })
                                        .child(text(display).text_size(11.5).color(text_col)),
                                )
                                .child(
                                    box_()
                                        .h(28.0)
                                        .px(10.0)
                                        .rounded(7.0)
                                        .bg(chrome.accent)
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink(0.0)
                                        .hit(ShellAction::SubmitPluginInput {
                                            panel_id: panel.panel_id.clone(),
                                            section_id: form.section_id.clone(),
                                        })
                                        .child(
                                            text(form.submit_label.as_str())
                                                .text_size(11.5)
                                                .color(Color::hex(0xffffff)),
                                        ),
                                ),
                        ),
                );
            }
            PluginSectionView::List(list) => {
                let count_label = format!("{} ({})", list.title, list.rows.len());
                let mut box_list = vstack()
                    .w_full()
                    .p(4.0)
                    .gap(2.0)
                    .rounded(9.0)
                    .bg(card_bg)
                    .border(0.65, chrome.hairline_subtle)
                    .flex_shrink(0.0)
                    .overflow_hidden();

                if list.rows.is_empty() {
                    box_list = box_list.child(
                        box_().px(6.0).py(6.0).child(
                            text(list.empty_text.as_str())
                                .text_size(11.0)
                                .color(chrome.text_muted),
                        ),
                    );
                } else {
                    for row_text in &list.rows {
                        let action_chars: usize = list
                            .item_actions
                            .iter()
                            .map(|a| a.label.chars().count() + 2)
                            .sum();
                        let budget = max_row_chars.saturating_sub(action_chars).max(8);
                        let is_highlighted = !list.highlight_prefix.is_empty()
                            && row_text.starts_with(list.highlight_prefix.as_str());
                        let display_raw = if is_highlighted {
                            row_text
                                .strip_prefix(list.highlight_prefix.as_str())
                                .unwrap_or(row_text)
                                .trim()
                        } else {
                            row_text.trim()
                        };
                        let label = if list.open_file_on_click {
                            format_compact_file_row(row_text, budget)
                        } else {
                            truncate_chars(display_raw, budget)
                        };
                        let mut row_node = hstack()
                            .w_full()
                            .h(25.0)
                            .px(6.0)
                            .gap(4.0)
                            .rounded(6.0)
                            .items_center()
                            .overflow_hidden()
                            .when(is_highlighted, |n| {
                                n.bg(chrome.selection_bg)
                                    .border(0.65, chrome.selection_ring)
                            });
                        if list.open_file_on_click {
                            row_node =
                                row_node.hit(ShellAction::OpenPluginRowFile(row_text.clone()));
                        } else if list.has_click_preview {
                            row_node = row_node.hit(ShellAction::PreviewPluginRow {
                                panel_id: panel.panel_id.clone(),
                                section_id: list.section_id.clone(),
                                row: row_text.clone(),
                            });
                        }
                        if is_highlighted {
                            row_node = row_node.child(
                                box_()
                                    .size(5.5, 5.5)
                                    .rounded(3.0)
                                    .bg(chrome.accent)
                                    .flex_shrink(0.0),
                            );
                        }
                        row_node = row_node.child(
                            text(label)
                                .text_size(11.2)
                                .color(if is_highlighted {
                                    chrome.selected_ink
                                } else {
                                    chrome.text_primary
                                })
                                .flex_1(),
                        );
                        for act in &list.item_actions {
                            row_node = row_node.child(
                                box_()
                                    .h(20.0)
                                    .px(5.0)
                                    .rounded(5.0)
                                    .bg(chrome.hover_bg)
                                    .border(0.5, chrome.hairline)
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink(0.0)
                                    .hit(ShellAction::RunPluginItemAction {
                                        panel_id: panel.panel_id.clone(),
                                        section_id: list.section_id.clone(),
                                        action_id: act.action_id.clone(),
                                        row: row_text.clone(),
                                    })
                                    .child(
                                        text(act.label.as_str())
                                            .text_size(10.0)
                                            .color(chrome.selected_ink),
                                    ),
                            );
                        }
                        box_list = box_list.child(row_node);
                    }
                }

                content = content.child(
                    vstack()
                        .w_full()
                        .gap(4.0)
                        .flex_shrink(0.0)
                        .child(
                            box_()
                                .px(4.0)
                                .child(text(count_label).text_size(11.0).color(chrome.text_muted)),
                        )
                        .child(box_list),
                );
            }
        }
    }

    let mut inner = vstack().w_full().h_full().overflow_hidden();
    if !state.left_panel_tabs.is_empty() {
        inner = inner.child(build_left_panel_switcher(chrome, state));
    }
    inner.child(header).child(content)
}

fn build_explorer_island<'a>(
    chrome: LumeChrome,
    island_rect: Rect,
    state: &'a ShellState<'a>,
) -> Node<'a, ShellAction> {
    let glass = state.interface_style == InterfaceStyle::LiquidGlass;
    if let Some(panel_view) = state.active_plugin_panel {
        let inner = build_plugin_panel_inner(chrome, island_rect, state, panel_view);
        return if glass {
            box_()
                .w_full()
                .h_full()
                .rounded(ISLAND_RADIUS)
                .glass(chrome.island_glass())
                .child(inner)
        } else {
            hstack()
                .w_full()
                .h_full()
                .bg(chrome.side_bg)
                .child(inner.flex_1())
                .child(vdivider(chrome.hairline))
        };
    }

    let has_switcher = !state.left_panel_tabs.is_empty();
    let header_y_offset = if has_switcher { 38.0 } else { 0.0 };
    let max_label_chars = ((island_rect.w - 64.0) / 7.2).floor().max(8.0) as usize;

    // Header row: "资源管理器" + [New File] [Open Folder]
    let btn_new_rect = Rect::new(
        island_rect.right() - 10.0 - 58.0,
        island_rect.y + header_y_offset + 6.0,
        28.0,
        28.0,
    );
    let btn_dir_rect = Rect::new(
        island_rect.right() - 10.0 - 28.0,
        island_rect.y + header_y_offset + 6.0,
        28.0,
        28.0,
    );
    let new_hov = hovered(state.cursor, btn_new_rect);
    let dir_hov = hovered(state.cursor, btn_dir_rect);

    let header = hstack()
        .w_full()
        .h(40.0)
        .pl(14.0)
        .pr(10.0)
        .items_center()
        .flex_shrink(0.0)
        .child(
            text(tr("资源管理器", "Explorer"))
                .text_size(12.5)
                .color(chrome.text_secondary),
        )
        .child(spacer())
        .child(
            hstack()
                .gap(2.0)
                .items_center()
                .child(
                    box_()
                        .size(28.0, 28.0)
                        .rounded(8.0)
                        .items_center()
                        .justify_center()
                        .when(new_hov, |n| n.bg(chrome.hover_bg))
                        .hit(ShellAction::NewTab)
                        .child(icon_node(
                            Icon::FilePlus,
                            14.5,
                            1.5,
                            if new_hov {
                                chrome.text_primary
                            } else {
                                chrome.text_muted
                            },
                        )),
                )
                .child(
                    box_()
                        .size(28.0, 28.0)
                        .rounded(8.0)
                        .items_center()
                        .justify_center()
                        .when(dir_hov, |n| n.bg(chrome.hover_bg))
                        .hit(ShellAction::OpenFolder)
                        .child(icon_node(
                            Icon::FolderOpen,
                            14.5,
                            1.5,
                            if dir_hov {
                                chrome.text_primary
                            } else {
                                chrome.text_muted
                            },
                        )),
                ),
        );

    let mut content = vstack()
        .w_full()
        .flex_1()
        .px(8.0)
        .pb(12.0)
        .gap(2.0)
        .scroll_y(state.sidebar_scroll_y);

    // Collapsible "标签页" section (matching `lume-light.png` Explorer -> Tabs).
    let mut y_cursor = island_rect.y + header_y_offset + 40.0 - state.sidebar_scroll_y;
    let tabs_hdr_rect = Rect::new(island_rect.x + 8.0, y_cursor, island_rect.w - 16.0, 26.0);
    let tabs_hdr_hov = hovered(state.cursor, tabs_hdr_rect);
    content = content.child(
        hstack()
            .w_full()
            .h(26.0)
            .px(6.0)
            .gap(5.0)
            .items_center()
            .rounded(7.0)
            .flex_shrink(0.0)
            .when(tabs_hdr_hov, |n| n.bg(chrome.hover_bg))
            .hit(ShellAction::ToggleTabsSection)
            .child(icon_node(
                if state.tabs_section_open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                12.0,
                1.6,
                chrome.text_muted,
            ))
            .child(
                text(tr("标签页", "Tabs"))
                    .text_size(11.5)
                    .color(chrome.text_muted),
            ),
    );
    y_cursor += 28.0;

    if state.tabs_section_open {
        for (idx, tab) in state.tabs.iter().enumerate() {
            let row_rect = Rect::new(island_rect.x + 8.0, y_cursor, island_rect.w - 16.0, 28.0);
            let is_hov = hovered(state.cursor, row_rect);
            let icon = if tab.is_code {
                Icon::FileCode
            } else {
                Icon::FileText
            };
            let title = if tab.dirty {
                format!(
                    "● {}",
                    truncate_chars(tab.title, max_label_chars.saturating_sub(2))
                )
            } else {
                truncate_chars(tab.title, max_label_chars)
            };
            let mut row = hstack()
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(7.0)
                .items_center()
                .rounded(7.0)
                .flex_shrink(0.0)
                .overflow_hidden()
                .hit(ShellAction::SelectTab(idx));

            if tab.active {
                row = row
                    .bg(chrome.selection_bg)
                    .border(0.75, chrome.selection_ring);
            } else if is_hov {
                row = row.bg(chrome.hover_bg);
            }

            row = row
                .child(icon_node(
                    icon,
                    14.0,
                    1.5,
                    if tab.active {
                        chrome.selected_ink
                    } else {
                        chrome.text_muted
                    },
                ))
                .child(
                    text(title)
                        .text_size(12.5)
                        .color(if tab.active {
                            chrome.selected_ink
                        } else {
                            chrome.text_primary
                        })
                        .flex_1(),
                );

            if (state.tabs.len() > 1 || tab.closable) && (tab.active || is_hov) {
                row = row.child(
                    box_()
                        .size(18.0, 18.0)
                        .rounded(5.0)
                        .items_center()
                        .justify_center()
                        .flex_shrink(0.0)
                        .hit(ShellAction::CloseTab(idx))
                        .child(icon_node(
                            Icon::Close,
                            10.0,
                            1.6,
                            if tab.active {
                                chrome.selected_ink
                            } else {
                                chrome.text_muted
                            },
                        )),
                );
            }
            content = content.child(row);
            y_cursor += 30.0;
        }
    }

    // Divider spacing before Workspace section.
    content = content.child(box_().h(6.0).flex_shrink(0.0));
    y_cursor += 8.0;

    if let Some(root_name) = state.workspace_label {
        let ws_hdr_rect = Rect::new(island_rect.x + 8.0, y_cursor, island_rect.w - 16.0, 26.0);
        let ws_close_rect = Rect::new(ws_hdr_rect.right() - 6.0 - 20.0, y_cursor + 3.0, 20.0, 20.0);
        let ws_refresh_rect = Rect::new(ws_close_rect.x - 1.0 - 20.0, y_cursor + 3.0, 20.0, 20.0);
        let ws_switch_rect = Rect::new(ws_refresh_rect.x - 1.0 - 20.0, y_cursor + 3.0, 20.0, 20.0);
        let ws_hdr_hov = hovered(state.cursor, ws_hdr_rect);
        let ws_switch_hov = hovered(state.cursor, ws_switch_rect);
        let ws_refresh_hov = hovered(state.cursor, ws_refresh_rect);
        let ws_close_hov = hovered(state.cursor, ws_close_rect);
        let ws_label_chars = ((ws_hdr_rect.w - 94.0) / 7.0).floor().max(6.0) as usize;
        let ws_hdr = hstack()
            .w_full()
            .h(26.0)
            .px(6.0)
            .gap(4.0)
            .items_center()
            .rounded(7.0)
            .flex_shrink(0.0)
            .when(
                ws_hdr_hov && !ws_switch_hov && !ws_refresh_hov && !ws_close_hov,
                |n| n.bg(chrome.hover_bg),
            )
            .hit(ShellAction::ToggleWorkspaceSection)
            .child(icon_node(
                if state.workspace_section_open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                12.0,
                1.6,
                chrome.text_muted,
            ))
            .child(
                text(truncate_chars(root_name, ws_label_chars))
                    .text_size(11.5)
                    .color(chrome.text_muted)
                    .flex_1(),
            )
            .child(
                hstack()
                    .gap(1.0)
                    .items_center()
                    .flex_shrink(0.0)
                    .child(
                        box_()
                            .size(20.0, 20.0)
                            .rounded(5.0)
                            .items_center()
                            .justify_center()
                            .when(ws_switch_hov, |n| n.bg(chrome.hover_strong_bg))
                            .hit(ShellAction::OpenFolder)
                            .child(icon_node(
                                Icon::FolderOpen,
                                11.5,
                                1.5,
                                if ws_switch_hov {
                                    chrome.text_primary
                                } else {
                                    chrome.text_muted
                                },
                            )),
                    )
                    .child(
                        box_()
                            .size(20.0, 20.0)
                            .rounded(5.0)
                            .items_center()
                            .justify_center()
                            .when(ws_refresh_hov, |n| n.bg(chrome.hover_strong_bg))
                            .hit(ShellAction::RefreshWorkspace)
                            .child(icon_node(
                                Icon::Refresh,
                                11.5,
                                1.5,
                                if ws_refresh_hov {
                                    chrome.text_primary
                                } else {
                                    chrome.text_muted
                                },
                            )),
                    )
                    .child(
                        box_()
                            .size(20.0, 20.0)
                            .rounded(5.0)
                            .items_center()
                            .justify_center()
                            .when(ws_close_hov, |n| n.bg(chrome.hover_strong_bg))
                            .hit(ShellAction::CloseWorkspace)
                            .child(icon_node(
                                Icon::Close,
                                11.0,
                                1.6,
                                if ws_close_hov {
                                    chrome.text_primary
                                } else {
                                    chrome.text_muted
                                },
                            )),
                    ),
            );
        content = content.child(ws_hdr);
        y_cursor += 28.0;

        if state.workspace_section_open {
            if state.tree_rows.is_empty() {
                content = content.child(
                    box_().px(10.0).py(6.0).child(
                        text(tr("目录中暂无支持的文件", "No supported files in folder"))
                            .text_size(11.5)
                            .color(chrome.text_muted),
                    ),
                );
            } else {
                for row_data in state.tree_rows {
                    let indent = 8.0 + (row_data.depth as f32) * 14.0;
                    let is_active =
                        !row_data.is_dir && state.active_path == Some(row_data.path.as_path());
                    let row_rect =
                        Rect::new(island_rect.x + 8.0, y_cursor, island_rect.w - 16.0, 27.0);
                    let is_hov = hovered(state.cursor, row_rect);
                    let action = if row_data.is_dir {
                        ShellAction::ToggleDir(row_data.path.clone())
                    } else {
                        ShellAction::OpenFile(row_data.path.clone())
                    };
                    let icon = if row_data.is_dir {
                        if row_data.expanded {
                            Icon::FolderOpen
                        } else {
                            Icon::Folder
                        }
                    } else if row_data.is_code {
                        Icon::FileCode
                    } else {
                        Icon::FileText
                    };

                    let mut item = hstack()
                        .w_full()
                        .h(27.0)
                        .pl(indent)
                        .pr(8.0)
                        .gap(6.0)
                        .items_center()
                        .rounded(7.0)
                        .flex_shrink(0.0)
                        .overflow_hidden()
                        .hit(action);

                    if is_active {
                        item = item
                            .bg(chrome.selection_bg)
                            .border(0.75, chrome.selection_ring);
                    } else if is_hov {
                        item = item.bg(chrome.hover_bg);
                    }

                    if row_data.is_dir {
                        item = item.child(icon_node(
                            if row_data.expanded {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            },
                            11.0,
                            1.5,
                            chrome.text_muted,
                        ));
                    }

                    let file_badge = (!row_data.is_dir)
                        .then(|| state.file_badges.get(&row_data.path))
                        .flatten();
                    let dir_tone = row_data
                        .is_dir
                        .then(|| state.dir_badges.get(&row_data.path).copied())
                        .flatten();
                    let name_budget = if file_badge.is_some() {
                        max_label_chars.saturating_sub(3).max(6)
                    } else {
                        max_label_chars
                    };
                    let label_col = if is_active {
                        chrome.selected_ink
                    } else if let Some((_, tone)) = file_badge {
                        decoration_color(chrome, *tone)
                    } else {
                        chrome.text_primary
                    };
                    item = item
                        .child(icon_node(
                            icon,
                            13.5,
                            1.5,
                            if is_active {
                                chrome.selected_ink
                            } else {
                                chrome.text_muted
                            },
                        ))
                        .child(
                            text(truncate_chars(&row_data.name, name_budget))
                                .text_size(12.0)
                                .color(label_col)
                                .flex_1(),
                        );
                    if let Some((badge, tone)) = file_badge {
                        let col = decoration_color(chrome, *tone);
                        item = item.child(
                            box_()
                                .px(4.0)
                                .py(1.0)
                                .rounded(4.0)
                                .bg(col.alpha(if chrome.dark { 0.16 } else { 0.12 }))
                                .flex_shrink(0.0)
                                .child(text(badge.as_str()).text_size(10.0).color(col)),
                        );
                    } else if let Some(tone) = dir_tone {
                        item = item.child(
                            box_()
                                .size(5.5, 5.5)
                                .rounded(3.0)
                                .bg(decoration_color(chrome, tone))
                                .flex_shrink(0.0),
                        );
                    }
                    content = content.child(item);
                    y_cursor += 29.0;
                }
            }
        }
    } else {
        // Dashed-style "打开文件夹" rounded card button (exact match to `lume-light.png`).
        let open_btn_rect = Rect::new(island_rect.x + 8.0, y_cursor, island_rect.w - 16.0, 36.0);
        let open_hov = hovered(state.cursor, open_btn_rect);
        let btn_fg = if open_hov {
            chrome.text_primary
        } else {
            chrome.text_muted
        };
        content = content.child(
            hstack()
                .w_full()
                .h(36.0)
                .gap(7.0)
                .items_center()
                .justify_center()
                .rounded(10.0)
                .flex_shrink(0.0)
                .border(1.0, chrome.hairline)
                .when(open_hov, |n| n.bg(chrome.hover_bg))
                .hit(ShellAction::OpenFolder)
                .child(icon_node(Icon::FolderOpen, 14.0, 1.5, btn_fg))
                .child(
                    text(tr("打开文件夹", "Open folder"))
                        .text_size(12.0)
                        .color(btn_fg),
                ),
        );
    }

    let mut inner = vstack().w_full().h_full().overflow_hidden();
    if has_switcher {
        inner = inner.child(build_left_panel_switcher(chrome, state));
    }
    let inner = inner.child(header).child(content);

    if glass {
        box_()
            .w_full()
            .h_full()
            .rounded(ISLAND_RADIUS)
            .glass(chrome.island_glass())
            .child(inner)
    } else {
        hstack()
            .w_full()
            .h_full()
            .bg(chrome.side_bg)
            .child(inner.flex_1())
            .child(vdivider(chrome.hairline))
    }
}

struct OutlineRow<'a> {
    idx: usize,
    item: &'a HeadingItem,
    depth: usize,
    guides: Vec<(bool, bool)>,
}

fn build_outline_rows(headings: &[HeadingItem]) -> Vec<OutlineRow<'_>> {
    struct TempNode {
        idx: usize,
        children: Vec<usize>,
    }
    let mut nodes: Vec<TempNode> = Vec::with_capacity(headings.len());
    let mut roots: Vec<usize> = Vec::new();
    let mut parents: Vec<(u8, usize)> = Vec::new();

    for (idx, h) in headings.iter().enumerate() {
        while parents.last().is_some_and(|&(lvl, _)| lvl >= h.level) {
            parents.pop();
        }
        let node_id = nodes.len();
        nodes.push(TempNode {
            idx,
            children: Vec::new(),
        });
        if let Some(&(_, p_id)) = parents.last() {
            nodes[p_id].children.push(node_id);
        } else {
            roots.push(node_id);
        }
        parents.push((h.level, node_id));
    }

    let mut out = Vec::with_capacity(headings.len());
    fn visit<'a>(
        list: &[usize],
        nodes: &[TempNode],
        headings: &'a [HeadingItem],
        ancestors: &[bool],
        depth: usize,
        out: &mut Vec<OutlineRow<'a>>,
    ) {
        for (pos, &node_id) in list.iter().enumerate() {
            let continues = pos + 1 < list.len();
            let mut guides: Vec<(bool, bool)> = ancestors.iter().map(|&c| (false, c)).collect();
            if depth > 0 {
                guides.push((true, continues));
            }
            let idx = nodes[node_id].idx;
            out.push(OutlineRow {
                idx,
                item: &headings[idx],
                depth,
                guides,
            });
            let mut next_anc = if depth > 0 {
                ancestors.to_vec()
            } else {
                Vec::new()
            };
            if depth > 0 {
                next_anc.push(continues);
            }
            visit(
                &nodes[node_id].children,
                nodes,
                headings,
                &next_anc,
                depth + 1,
                out,
            );
        }
    }
    visit(&roots, &nodes, headings, &[], 0, &mut out);
    out
}

fn build_inspector_island<'a>(
    chrome: LumeChrome,
    island_rect: Rect,
    state: &'a ShellState<'a>,
) -> Node<'a, ShellAction> {
    let glass = state.interface_style == InterfaceStyle::LiquidGlass;
    let pill_t = state.inspector_pill_t.clamp(0.0, 1.0);
    let track_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.055)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.048)
    };
    let active_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.12)
    } else {
        Color::hex(0xffffff).alpha(0.92)
    };
    let outline_active = state.inspector_tab == InspectorTab::Outline;

    // Top spring-animated rounded-rectangle segmented control `[ 大纲 | 统计 ]` matching the left switcher.
    let seg_w = (island_rect.w - 16.0).max(120.0);
    let seg_h = 28.0;
    let seg_visual = custom((seg_w, seg_h), move |frame, rect, clip| {
        frame.rect_clipped(rect, track_bg, 9.0, clip);
        let track_border = rect.inset(0.375, 0.375);
        frame.stroke(
            &lume_render::rounded_outline(
                track_border.x,
                track_border.y,
                track_border.w,
                track_border.h,
                9.0,
            ),
            0.75,
            chrome.hairline_subtle,
            clip,
        );
        let pad = 2.0;
        let thumb_w = (rect.w - pad * 2.0) * 0.5;
        let thumb_x = rect.x + pad + thumb_w * pill_t;
        let thumb_rect = Rect::new(thumb_x, rect.y + pad, thumb_w, rect.h - pad * 2.0);
        frame.rect_clipped(thumb_rect, active_bg, 7.0, clip);
        let thumb_border = thumb_rect.inset(0.25, 0.25);
        frame.stroke(
            &lume_render::rounded_outline(
                thumb_border.x,
                thumb_border.y,
                thumb_border.w,
                thumb_border.h,
                7.0,
            ),
            0.5,
            chrome.hairline,
            clip,
        );

        let size = 11.5;
        let m = frame.metrics(FontKind::Ui, size);
        let base_y = m.optical_baseline(thumb_rect);
        let left_label = tr("大纲", "Outline");
        let right_label = tr("统计", "Statistics");
        let left_w = frame.measure(FontKind::Ui, size, left_label);
        let right_w = frame.measure(FontKind::Ui, size, right_label);
        let left_x = rect.x + pad + (thumb_w - left_w) * 0.5;
        let right_x = rect.x + pad + thumb_w + (thumb_w - right_w) * 0.5;
        frame.text(
            FontKind::Ui,
            size,
            left_x,
            base_y,
            left_label,
            if outline_active {
                chrome.text_primary
            } else {
                chrome.text_muted
            },
            clip,
        );
        frame.text(
            FontKind::Ui,
            size,
            right_x,
            base_y,
            right_label,
            if !outline_active {
                chrome.text_primary
            } else {
                chrome.text_muted
            },
            clip,
        );
    });

    // Invisible click targets aligned with the two halves of the segmented control.
    let seg_box = vstack()
        .w_full()
        .px(8.0)
        .pt(8.0)
        .pb(6.0)
        .flex_shrink(0.0)
        .child(
            box_().w(seg_w).h(seg_h).child(seg_visual).child(
                hstack()
                    .w(seg_w)
                    .h(seg_h)
                    .mt(-seg_h)
                    .child(
                        box_()
                            .flex_1()
                            .h_full()
                            .hit(ShellAction::SelectInspectorTab(InspectorTab::Outline)),
                    )
                    .child(
                        box_()
                            .flex_1()
                            .h_full()
                            .hit(ShellAction::SelectInspectorTab(InspectorTab::Statistics)),
                    ),
            ),
        );

    let body = match state.inspector_tab {
        InspectorTab::Outline => {
            let mut list = vstack()
                .w_full()
                .flex_1()
                .px(8.0)
                .pb(12.0)
                .gap(2.0)
                .scroll_y(state.inspector_scroll_y);
            if state.headings.is_empty() {
                list = list.child(
                    box_().px(10.0).py(10.0).child(
                        text("暂无标题大纲")
                            .text_size(12.0)
                            .color(chrome.text_muted),
                    ),
                );
            } else {
                let rows = build_outline_rows(state.headings);
                let active_idx = state.active_heading_idx.unwrap_or(0);
                let mut y_cursor = island_rect.y + 50.0 - state.inspector_scroll_y;
                for r in rows {
                    let is_active = r.idx == active_idx;
                    let row_rect =
                        Rect::new(island_rect.x + 8.0, y_cursor, island_rect.w - 16.0, 28.0);
                    let is_hov = hovered(state.cursor, row_rect);
                    let guide_w = r.depth as f32 * 14.0;
                    let max_chars =
                        ((island_rect.w - 40.0 - guide_w) / 7.2).floor().max(6.0) as usize;
                    let label = truncate_chars(&r.item.text, max_chars);
                    let guides = r.guides;
                    let guide_color = chrome.hairline;

                    let mut item = hstack()
                        .w_full()
                        .h(28.0)
                        .px(8.0)
                        .items_center()
                        .rounded(7.0)
                        .flex_shrink(0.0)
                        .overflow_hidden()
                        .hit(ShellAction::JumpHeading(r.idx));

                    if is_active {
                        item = item
                            .bg(chrome.selection_bg)
                            .border(0.75, chrome.selection_ring);
                    } else if is_hov {
                        item = item.bg(chrome.hover_bg);
                    }

                    if !guides.is_empty() {
                        item = item.child(custom((guide_w, 28.0), move |frame, rect, clip| {
                            for (col, &(is_branch, continues)) in guides.iter().enumerate() {
                                let gx = rect.x + col as f32 * 14.0 + 5.0;
                                if is_branch {
                                    let y_end = if continues {
                                        rect.bottom()
                                    } else {
                                        rect.y + rect.h * 0.5
                                    };
                                    frame.line((gx, rect.y), (gx, y_end), 1.0, guide_color, clip);
                                } else if continues {
                                    frame.line(
                                        (gx, rect.y),
                                        (gx, rect.bottom()),
                                        1.0,
                                        guide_color,
                                        clip,
                                    );
                                }
                            }
                        }));
                    }

                    item = item.child(
                        text(label)
                            .text_size(if r.depth == 0 { 12.5 } else { 12.0 })
                            .color(if is_active {
                                chrome.selected_ink
                            } else if r.depth == 0 {
                                chrome.text_primary
                            } else {
                                chrome.text_secondary
                            })
                            .flex_1(),
                    );
                    list = list.child(item);
                    y_cursor += 30.0;
                }
            }
            list
        }
        InspectorTab::Statistics => {
            let minutes = state.stats.words.div_ceil(250).max(1);
            let read_time = if lume_i18n::locale() == lume_i18n::Locale::EnUs {
                format!("About {minutes} min")
            } else {
                format!("约 {minutes} 分钟")
            };
            let rows = [
                (tr("字数", "Words"), format_thousands(state.stats.words)),
                (
                    tr("字符", "Characters"),
                    format_thousands(state.stats.chars),
                ),
                (tr("行数", "Lines"), format_thousands(state.stats.lines)),
                (tr("阅读时长", "Reading time"), read_time),
            ];
            let mut list = vstack().w_full().flex_1().px(14.0).pt(6.0).gap(6.0);
            for (label, value) in rows {
                list = list.child(
                    hstack()
                        .w_full()
                        .h(28.0)
                        .items_center()
                        .child(text(label).text_size(12.5).color(chrome.text_muted))
                        .child(spacer())
                        .child(text(value).text_size(12.5).color(chrome.text_primary)),
                );
            }
            list
        }
    };

    let inner = vstack()
        .w_full()
        .h_full()
        .overflow_hidden()
        .child(seg_box)
        .child(body);

    if glass {
        box_()
            .w_full()
            .h_full()
            .rounded(ISLAND_RADIUS)
            .glass(chrome.island_glass())
            .child(inner)
    } else {
        hstack()
            .w_full()
            .h_full()
            .bg(chrome.side_bg)
            .child(vdivider(chrome.hairline))
            .child(inner.flex_1())
    }
}

fn build_status_bar<'a>(
    chrome: LumeChrome,
    bar_rect: Rect,
    state: &'a ShellState<'a>,
) -> Node<'a, ShellAction> {
    let eol = match state.ending {
        LineEnding::Lf => "LF",
        LineEnding::CrLf => "CRLF",
        LineEnding::Cr => "CR",
    };
    let encoding = if state.has_bom { "UTF-8 BOM" } else { "UTF-8" };
    let lang_label = if state.is_code_file {
        state.language_name.to_owned()
    } else if state.mode == EditMode::Source {
        format!("{} · {}", state.language_name, tr("源码", "Source"))
    } else {
        state.language_name.to_owned()
    };
    let pos_text = if lume_i18n::locale() == lume_i18n::Locale::EnUs {
        format!(
            "Line {}, column {}",
            state.stats.caret_line, state.stats.caret_col
        )
    } else {
        format!(
            "行 {}, 列 {}",
            state.stats.caret_line, state.stats.caret_col
        )
    };

    let left_btn_rect = Rect::new(bar_rect.x + 8.0, bar_rect.y + 3.0, 22.0, 22.0);
    let menu_btn_rect = Rect::new(bar_rect.x + 32.0, bar_rect.y + 3.0, 22.0, 22.0);
    let right_btn_rect = Rect::new(bar_rect.right() - 30.0, bar_rect.y + 3.0, 22.0, 22.0);

    let icon_btn = |icon: Icon, active: bool, rect: Rect, action: ShellAction| {
        let is_hov = hovered(state.cursor, rect);
        box_()
            .size(22.0, 22.0)
            .rounded(6.0)
            .items_center()
            .justify_center()
            .flex_shrink(0.0)
            .when(active, |n| {
                n.bg(chrome.selection_bg).border(0.5, chrome.selection_ring)
            })
            .when(!active && is_hov, |n| n.bg(chrome.hover_bg))
            .hit(action)
            .child(icon_node(
                icon,
                14.0,
                1.6,
                if active {
                    chrome.selected_ink
                } else if is_hov {
                    chrome.text_primary
                } else {
                    chrome.text_muted
                },
            ))
    };

    let mut row = hstack()
        .w_full()
        .flex_1()
        .pl(8.0)
        .pr(8.0)
        .gap(8.0)
        .items_center()
        .overflow_hidden()
        .child(
            hstack()
                .gap(2.0)
                .items_center()
                .child(icon_btn(
                    Icon::PanelLeft,
                    state.sidebar_open,
                    left_btn_rect,
                    ShellAction::ToggleSidebar,
                ))
                .child(icon_btn(
                    Icon::MoreHorizontal,
                    state.app_menu_open,
                    menu_btn_rect,
                    ShellAction::ToggleAppMenu,
                )),
        )
        .child(box_().w(1.0).h(12.0).bg(chrome.hairline).flex_shrink(0.0))
        .child(
            box_()
                .h(20.0)
                .px(5.0)
                .rounded(5.0)
                .items_center()
                .justify_center()
                .hit(ShellAction::OpenLanguagePicker)
                .child(text(lang_label).text_size(11.5).color(chrome.text_muted)),
        )
        .child(
            box_()
                .h(20.0)
                .px(5.0)
                .rounded(5.0)
                .items_center()
                .justify_center()
                .hit(ShellAction::ToggleLineEnding)
                .child(text(eol).text_size(11.5).color(chrome.text_muted)),
        )
        .child(text(encoding).text_size(11.5).color(chrome.text_muted));

    if !state.plugin_status_badges.is_empty() {
        row = row.child(box_().w(1.0).h(12.0).bg(chrome.hairline).flex_shrink(0.0));
        for badge in state.plugin_status_badges {
            let fg = if badge.active {
                chrome.selected_ink
            } else {
                chrome.text_muted
            };
            row = row.child(
                hstack()
                    .h(20.0)
                    .px(6.0)
                    .gap(4.0)
                    .rounded(5.0)
                    .items_center()
                    .flex_shrink(0.0)
                    .when(badge.active, |n| {
                        n.bg(chrome.selection_bg).border(0.5, chrome.selection_ring)
                    })
                    .hit(ShellAction::ClickPluginStatus(badge.item_id.clone()))
                    .child(icon_node(badge.icon, 11.5, 1.6, fg))
                    .child(
                        text(truncate_chars(&badge.label, 20))
                            .text_size(11.2)
                            .color(fg),
                    ),
            );
        }
    }

    if state.externally_modified {
        let warn_bg = if chrome.dark {
            Color::hex(0x9a6700).alpha(0.28)
        } else {
            Color::hex(0xd29922).alpha(0.18)
        };
        let warn_fg = if chrome.dark {
            Color::hex(0xf0b72f)
        } else {
            Color::hex(0x8a5300)
        };
        row = row
            .child(
                box_()
                    .h(20.0)
                    .px(7.0)
                    .rounded(5.0)
                    .items_center()
                    .justify_center()
                    .bg(warn_bg)
                    .hit(ShellAction::ReloadExternal)
                    .child(
                        text(tr("外部已修改 · 重载", "Modified on disk · Reload"))
                            .text_size(11.0)
                            .color(warn_fg),
                    ),
            )
            .child(
                box_()
                    .h(20.0)
                    .px(5.0)
                    .rounded(5.0)
                    .items_center()
                    .justify_center()
                    .bg(chrome.hover_bg)
                    .hit(ShellAction::DismissExternal)
                    .child(
                        text(tr("忽略", "Dismiss"))
                            .text_size(10.5)
                            .color(chrome.text_muted),
                    ),
            );
    } else if let Some(notice) = state.status_notice {
        row = row.child(text(notice).text_size(11.0).color(chrome.selected_ink));
    }

    row = row
        .child(spacer())
        .child(text(pos_text).text_size(11.5).color(chrome.text_muted))
        .child(icon_btn(
            Icon::PanelRight,
            state.inspector_open,
            right_btn_rect,
            ShellAction::ToggleInspector,
        ));

    vstack()
        .w_full()
        .h_full()
        .bg(chrome.shell_bg)
        .child(divider(chrome.hairline_subtle))
        .child(row)
}

fn build_app_action_menu<'a>(
    chrome: LumeChrome,
    menu_rect: Rect,
    state: &'a ShellState<'a>,
) -> Node<'a, ShellAction> {
    enum Entry {
        Item {
            label: &'static str,
            hint: &'static str,
            checked: Option<bool>,
            action: ShellAction,
        },
        Sep,
    }
    let mut entries = vec![
        Entry::Item {
            label: tr("保存", "Save"),
            hint: "Ctrl+S",
            checked: None,
            action: ShellAction::SaveFile,
        },
        Entry::Item {
            label: tr("打开文件…", "Open File…"),
            hint: "Ctrl+O",
            checked: None,
            action: ShellAction::OpenFileDialog,
        },
        Entry::Item {
            label: if state.workspace_label.is_some() {
                tr("更换文件夹…", "Switch Folder…")
            } else {
                tr("打开文件夹…", "Open Folder…")
            },
            hint: "",
            checked: None,
            action: ShellAction::OpenFolder,
        },
    ];
    if state.workspace_label.is_some() {
        entries.push(Entry::Item {
            label: tr("关闭文件夹", "Close Folder"),
            hint: "",
            checked: None,
            action: ShellAction::CloseWorkspace,
        });
    }
    entries.extend([
        Entry::Item {
            label: tr("导出文档…", "Export…"),
            hint: "Ctrl+Alt+E",
            checked: None,
            action: ShellAction::OpenExportDialog,
        },
        Entry::Sep,
        Entry::Item {
            label: tr("文件栏", "Explorer"),
            hint: "Ctrl+Shift+E",
            checked: Some(state.sidebar_open),
            action: ShellAction::ToggleSidebar,
        },
        Entry::Item {
            label: tr("大纲与统计", "Outline & Stats"),
            hint: "Ctrl+Shift+O",
            checked: Some(state.inspector_open),
            action: ShellAction::ToggleInspector,
        },
        Entry::Item {
            label: tr("源码视图", "Source View"),
            hint: "Ctrl+/",
            checked: Some(state.mode == EditMode::Source),
            action: ShellAction::ToggleMode,
        },
        Entry::Item {
            label: tr("专注模式", "Focus Mode"),
            hint: "F11",
            checked: Some(state.focus_mode),
            action: ShellAction::ToggleFocusMode,
        },
        Entry::Sep,
        Entry::Item {
            label: tr("深色主题", "Dark Theme"),
            hint: "Ctrl+Shift+L",
            checked: Some(state.style.dark),
            action: ShellAction::ToggleTheme,
        },
        Entry::Item {
            label: tr("液态玻璃", "Liquid Glass"),
            hint: "Ctrl+Shift+G",
            checked: Some(state.interface_style == InterfaceStyle::LiquidGlass),
            action: ShellAction::ToggleInterfaceStyle,
        },
        Entry::Item {
            label: tr("命令面板", "Command Palette"),
            hint: "Ctrl+P",
            checked: None,
            action: ShellAction::OpenCommandPalette,
        },
        Entry::Item {
            label: tr("切换语言模式…", "Language Mode…"),
            hint: "Ctrl+Shift+P",
            checked: None,
            action: ShellAction::OpenLanguagePicker,
        },
        Entry::Item {
            label: tr("查找与替换", "Find & Replace"),
            hint: "Ctrl+F",
            checked: None,
            action: ShellAction::OpenFind,
        },
        Entry::Sep,
        Entry::Item {
            label: tr("偏好设置…", "Preferences…"),
            hint: "Ctrl+,",
            checked: None,
            action: ShellAction::OpenSettings,
        },
    ]);

    let mut list = vstack().w_full().h_full().p(5.0).rounded(10.0);

    let mut cur_y = menu_rect.y + 5.0;
    for entry in entries {
        match entry {
            Entry::Sep => {
                list = list.child(
                    box_()
                        .w_full()
                        .px(8.0)
                        .py(3.0)
                        .flex_shrink(0.0)
                        .child(divider(chrome.hairline)),
                );
                cur_y += 7.0;
            }
            Entry::Item {
                label,
                hint,
                checked,
                action,
            } => {
                let row_rect = Rect::new(menu_rect.x + 5.0, cur_y, menu_rect.w - 10.0, 26.0);
                let is_hov = hovered(state.cursor, row_rect);
                let fg = if is_hov {
                    Color::hex(0xffffff)
                } else {
                    chrome.text_primary
                };
                let hint_fg = if is_hov {
                    Color::rgba(1.0, 1.0, 1.0, 0.78)
                } else {
                    chrome.text_muted
                };
                let check_fg = if is_hov {
                    Color::hex(0xffffff)
                } else {
                    chrome.accent
                };

                let check_slot = if checked == Some(true) {
                    custom((16.0, 16.0), move |frame, rect, clip| {
                        paint_icon(frame, Icon::Check, rect, 1.8, check_fg, clip);
                    })
                } else {
                    box_().size(16.0, 16.0).flex_shrink(0.0)
                };

                list = list.child(
                    hstack()
                        .w_full()
                        .h(26.0)
                        .px(8.0)
                        .gap(6.0)
                        .items_center()
                        .rounded(7.0)
                        .flex_shrink(0.0)
                        .when(is_hov, |n| n.bg(chrome.accent))
                        .hit(action)
                        .child(check_slot)
                        .child(text(label).text_size(12.5).color(fg))
                        .child(spacer())
                        .when(!hint.is_empty(), |n| {
                            n.child(text(hint).text_size(11.0).color(hint_fg))
                        }),
                );
                cur_y += 26.0;
            }
        }
    }

    list
}

fn format_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn build_shell_context_menu<'a>(
    chrome: LumeChrome,
    window: Rect,
    menu: &ShellContextMenu,
    cursor: Option<(f32, f32)>,
) -> (Rect, Node<'a, ShellAction>) {
    enum Entry {
        Item(&'static str, bool, ShellAction),
        Sep,
    }
    let mut entries: Vec<Entry> = Vec::new();
    match &menu.kind {
        ShellMenuKind::Tab {
            index,
            path,
            tab_count,
        } => {
            entries.push(Entry::Item(
                tr("关闭标签", "Close Tab"),
                false,
                ShellAction::CloseTab(*index),
            ));
            if *tab_count > 1 {
                entries.push(Entry::Item(
                    tr("关闭其他标签", "Close Other Tabs"),
                    false,
                    ShellAction::CloseOtherTabs(*index),
                ));
            }
            if *index + 1 < *tab_count {
                entries.push(Entry::Item(
                    tr("关闭右侧标签", "Close Tabs to Right"),
                    false,
                    ShellAction::CloseTabsRight(*index),
                ));
            }
            if let Some(p) = path {
                entries.push(Entry::Sep);
                entries.push(Entry::Item(
                    tr("在资源管理器中显示", "Reveal in Explorer"),
                    false,
                    ShellAction::RevealInExplorer(p.clone()),
                ));
            }
        }
        ShellMenuKind::TreeRow { path, is_dir } => {
            let parent = if *is_dir {
                path.clone()
            } else {
                path.parent().unwrap_or(path).to_path_buf()
            };
            if !*is_dir {
                entries.push(Entry::Item(
                    tr("打开文件", "Open File"),
                    false,
                    ShellAction::OpenFile(path.clone()),
                ));
                entries.push(Entry::Sep);
            }
            entries.push(Entry::Item(
                tr("新建文件…", "New File…"),
                false,
                ShellAction::CreateFileIn(parent.clone()),
            ));
            entries.push(Entry::Item(
                tr("新建文件夹…", "New Folder…"),
                false,
                ShellAction::CreateFolderIn(parent),
            ));
            entries.push(Entry::Sep);
            entries.push(Entry::Item(
                tr("重命名…", "Rename…"),
                false,
                ShellAction::RenamePath(path.clone()),
            ));
            entries.push(Entry::Item(
                tr("在资源管理器中显示", "Reveal in Explorer"),
                false,
                ShellAction::RevealInExplorer(path.clone()),
            ));
            entries.push(Entry::Item(
                tr("刷新目录", "Refresh"),
                false,
                ShellAction::RefreshWorkspace,
            ));
            entries.push(Entry::Sep);
            entries.push(Entry::Item(
                tr("删除…", "Delete…"),
                true,
                ShellAction::DeletePath(path.clone()),
            ));
        }
        ShellMenuKind::WorkspaceRoot { root } => {
            entries.push(Entry::Item(
                tr("新建文件…", "New File…"),
                false,
                ShellAction::CreateFileIn(root.clone()),
            ));
            entries.push(Entry::Item(
                tr("新建文件夹…", "New Folder…"),
                false,
                ShellAction::CreateFolderIn(root.clone()),
            ));
            entries.push(Entry::Sep);
            entries.push(Entry::Item(
                tr("在资源管理器中显示", "Reveal in Explorer"),
                false,
                ShellAction::RevealInExplorer(root.clone()),
            ));
            entries.push(Entry::Item(
                tr("刷新目录", "Refresh"),
                false,
                ShellAction::RefreshWorkspace,
            ));
            entries.push(Entry::Sep);
            entries.push(Entry::Item(
                tr("更换文件夹…", "Switch Folder…"),
                false,
                ShellAction::OpenFolder,
            ));
            entries.push(Entry::Item(
                tr("关闭文件夹", "Close Folder"),
                false,
                ShellAction::CloseWorkspace,
            ));
        }
    }

    let menu_w = 214.0;
    let menu_h = 10.0
        + entries
            .iter()
            .map(|e| match e {
                Entry::Item(..) => 26.0,
                Entry::Sep => 7.0,
            })
            .sum::<f32>();
    let x = menu
        .x
        .clamp(window.x + 6.0, (window.right() - menu_w - 6.0).max(6.0));
    let y = menu
        .y
        .clamp(window.y + 6.0, (window.bottom() - menu_h - 6.0).max(6.0));
    let rect = Rect::new(x, y, menu_w, menu_h);

    let mut list = vstack().w_full().h_full().p(5.0).rounded(10.0);
    let mut cur_y = rect.y + 5.0;
    for entry in entries {
        match entry {
            Entry::Sep => {
                list = list.child(
                    box_()
                        .w_full()
                        .px(8.0)
                        .py(3.0)
                        .flex_shrink(0.0)
                        .child(divider(chrome.hairline)),
                );
                cur_y += 7.0;
            }
            Entry::Item(label, danger, action) => {
                let row_rect = Rect::new(rect.x + 5.0, cur_y, rect.w - 10.0, 26.0);
                let is_hov = hovered(cursor, row_rect);
                let bg = if is_hov {
                    Some(if danger { chrome.danger } else { chrome.accent })
                } else {
                    None
                };
                let fg = if is_hov {
                    Color::hex(0xffffff)
                } else if danger {
                    chrome.danger
                } else {
                    chrome.text_primary
                };
                list = list.child(
                    hstack()
                        .w_full()
                        .h(26.0)
                        .px(10.0)
                        .items_center()
                        .rounded(7.0)
                        .flex_shrink(0.0)
                        .when_some(bg, |n, c| n.bg(c))
                        .hit(action)
                        .child(text(label).text_size(12.5).color(fg)),
                );
                cur_y += 26.0;
            }
        }
    }
    (rect, list)
}

fn decoration_color(chrome: LumeChrome, tone: DecorationTone) -> Color {
    match tone {
        DecorationTone::Added => Color::hex(if chrome.dark { 0x3fb950 } else { 0x1a7f37 }),
        DecorationTone::Modified => Color::hex(if chrome.dark { 0xe3b341 } else { 0x9a6700 }),
        DecorationTone::Deleted => Color::hex(if chrome.dark { 0xf85149 } else { 0xcf222e }),
        DecorationTone::Renamed => Color::hex(if chrome.dark { 0x58a6ff } else { 0x0969da }),
        DecorationTone::Info => chrome.accent,
    }
}

fn format_compact_file_row(row: &str, max_chars: usize) -> String {
    let trimmed = row.trim_end();
    // Parse porcelain status prefix (e.g. `M `, `?? `) and display untracked `??` as `U`.
    let (prefix, path_part) = if trimmed.len() > 3
        && trimmed.as_bytes()[2] == b' '
        && trimmed.as_bytes()[0..2].iter().all(|b| {
            matches!(
                b,
                b' ' | b'M' | b'A' | b'D' | b'R' | b'C' | b'U' | b'?' | b'!'
            )
        }) {
        let raw_prefix = trimmed[..2].trim();
        let norm_prefix = if raw_prefix == "??" { "U" } else { raw_prefix };
        (norm_prefix, trimmed[3..].trim())
    } else {
        ("", trimmed.trim())
    };
    let full = if prefix.is_empty() {
        path_part.to_owned()
    } else {
        format!("{prefix} {path_part}")
    };
    if full.chars().count() <= max_chars {
        return full;
    }
    let tail = path_part
        .rsplit_once(" -> ")
        .map_or(path_part, |(_, n)| n.trim());
    let is_dir_trail = tail.ends_with('/') || tail.ends_with('\\');
    let clean_tail = tail.trim_end_matches(['/', '\\']);
    let file_name = clean_tail.rsplit(['/', '\\']).next().unwrap_or(clean_tail);
    let display_name = if is_dir_trail {
        format!("{file_name}/")
    } else {
        file_name.to_owned()
    };
    let compact = if prefix.is_empty() {
        display_name
    } else {
        format!("{prefix} {display_name}")
    };
    truncate_chars(&compact, max_chars)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_measure(s: &str) -> f32 {
        s.chars()
            .map(|c| if c.is_ascii() { 7.0 } else { 12.0 })
            .sum()
    }

    #[test]
    fn title_bar_tabs_size_tightly_to_content_and_never_push_window_controls() {
        let single =
            compute_title_bar_tab_layout(1280.0, &[("可编辑示例", false)], true, fake_measure);
        assert_eq!(single.widths.len(), 1);
        assert!(!single.overflows);
        assert!(
            single.widths[0] < 110.0 && single.widths[0] >= 80.0,
            "single tab should hug title width, got {}",
            single.widths[0]
        );
        assert_eq!(single.labels[0], "可编辑示例");

        let multi = compute_title_bar_tab_layout(
            1280.0,
            &[
                ("a.md", false),
                ("architecture-roadmap-v2.md", false),
                (
                    "very-long-document-filename-that-should-clamp-cleanly-at-max-width.md",
                    false,
                ),
            ],
            true,
            fake_measure,
        );
        assert!(!multi.overflows);
        assert!(multi.widths[0] < multi.widths[1]);
        assert!(multi.widths[1] <= TITLE_TAB_MAX_W);
        assert_eq!(multi.widths[2], TITLE_TAB_MAX_W);
        assert!(multi.labels[2].ends_with('…'));

        // Even with 15, 25, or 100 tabs (or a narrow 480px window), normal titles stay UNTRUNCATED
        // and right window controls (`-`, `□`, `×`) plus `+` ALWAYS fit inside `window_w`.
        for (window_w, count, status_bar) in [
            (1280.0, 15usize, true),
            (1280.0, 100usize, false),
            (480.0, 20usize, true),
        ] {
            let owned: Vec<String> = (1..=count).map(|i| format!("未命名 {i}")).collect();
            let tabs: Vec<(&str, bool)> = owned.iter().map(|s| (s.as_str(), false)).collect();
            let layout = compute_title_bar_tab_layout(window_w, &tabs, status_bar, fake_measure);
            assert!(
                layout.overflows,
                "expected overflow for {count} tabs at {window_w}px"
            );
            assert!(layout.max_scroll_x > 0.0);
            for (i, label) in layout.labels.iter().enumerate() {
                assert_eq!(
                    label, &owned[i],
                    "normal tab title should never be truncated when scrollable"
                );
            }
            let menu_w = if status_bar { 0.0 } else { 34.0 };
            let total_used = TITLE_TAB_TRACK_X
                + layout.track_w
                + 34.0 // `+`
                + 112.0 // `-`, `□`, `×` + right pad
                + menu_w;
            assert!(
                total_used <= window_w + 0.5,
                "tabs overflowed window controls: used={total_used:.1} > window_w={window_w:.1}"
            );
        }
    }
}
