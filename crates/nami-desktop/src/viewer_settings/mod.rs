//! Apple-style grouped Preferences & Plugin Manager dialog (`Ctrl+,`),
//! visually aligned with Lume's `SettingsDialog.vue` (`lume-preferences.png`)
//! and built declaratively on `lume-cpui`.

use std::collections::HashMap;
use std::path::Path;

use lume_cpui::{
    HitMap, Icon, Node, Spring, SpringConfig, TextBasis, box_, custom, divider, hstack, icon_node,
    render, spacer, text, vdivider, vstack,
};
use lume_markdown_renderer::{
    Color, FontKind, Frame, LoadedPlugin, LoadedTheme, LumeChrome, MarkdownStyle, PluginKind, Rect,
    SyntaxPalette,
};
use winit::keyboard::NamedKey;

use super::viewer_anim::{VISIBLE_EPSILON, paint_animated_modal_sheet, paint_modal_backdrop};
use super::viewer_storage::{ImageAssetFolder, Preferences, UiLanguage, WritingWidth, tr};

/// Navigation categories in the left sidebar rail of the Preferences dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsCategory {
    #[default]
    General,
    Appearance,
    Typography,
    Markdown,
    Code,
    Images,
    Plugins,
    Shortcuts,
    About,
}

impl SettingsCategory {
    const ALL: [Self; 9] = [
        Self::General,
        Self::Appearance,
        Self::Typography,
        Self::Markdown,
        Self::Code,
        Self::Images,
        Self::Plugins,
        Self::Shortcuts,
        Self::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => tr("常规", "General"),
            Self::Appearance => tr("外观", "Appearance"),
            Self::Typography => tr("排版", "Typography"),
            Self::Markdown => "Markdown",
            Self::Code => tr("代码编辑", "Code editor"),
            Self::Images => tr("图片", "Images"),
            Self::Plugins => tr("插件", "Plugins"),
            Self::Shortcuts => tr("快捷键", "Shortcuts"),
            Self::About => tr("关于", "About"),
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::General => 0,
            Self::Appearance => 1,
            Self::Typography => 2,
            Self::Markdown => 3,
            Self::Code => 4,
            Self::Images => 5,
            Self::Plugins => 6,
            Self::Shortcuts => 7,
            Self::About => 8,
        }
    }

    const fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Sliders,
            Self::Appearance => Icon::Palette,
            Self::Typography => Icon::Type,
            Self::Markdown => Icon::Braces,
            Self::Code => Icon::Code2,
            Self::Images => Icon::Image,
            Self::Plugins => Icon::Blocks,
            Self::Shortcuts => Icon::Keyboard,
            Self::About => Icon::Info,
        }
    }
}

/// Interactive actions emitted by controls inside the Preferences dialog.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SettingsAction {
    Close,
    SelectCategory(SettingsCategory),
    SetLanguage(UiLanguage),
    SetTabsEnabled(bool),
    SetStatusBarEnabled(bool),
    SetThemeOverride(Option<bool>),
    SetLiquidGlass(bool),
    SetFocusMode(bool),
    SetSidebarOpen(bool),
    SetInspectorOpen(bool),
    SetWritingWidth(WritingWidth),
    SetFontSize(f32),
    SetLineHeight(f32),
    SetCodeLineNumbers(bool),
    SetDarkCodeBlocks(bool),
    SetAutoClosePairs(bool),
    SetCodeIndentWidth(u8),
    SetCodeUseTabs(bool),
    SetCodeSoftWrap(bool),
    SetCodeHighlightActiveLine(bool),
    SetCodeMatchBrackets(bool),
    SetCodeShowWhitespace(bool),
    SetCodeEditorLineNumbers(bool),
    SetCodeFontSize(Option<f32>),
    SelectThemePlugin(Option<String>),
    SetImageFolder(ImageAssetFolder),
    TogglePluginEnabled { id: String, enabled: bool },
    ReloadPlugins,
    OpenPluginsDir,
}

/// Immutable snapshot passed into [`SettingsDialog::paint`] each frame.
pub(crate) struct SettingsSnapshot<'a> {
    pub style: MarkdownStyle,
    pub prefs: &'a Preferences,
    pub plugins: &'a [LoadedPlugin],
    pub active_themes: Vec<&'a LoadedTheme>,
    pub plugins_dir: Option<&'a Path>,
    pub cursor: Option<(f32, f32)>,
}

/// Modal Apple-style Preferences dialog state and hit-test map.
pub(crate) struct SettingsDialog {
    open: bool,
    category: SettingsCategory,
    scroll_y: f32,
    area: Rect,
    hits: HitMap<SettingsAction>,
    nav_pill_spring: Spring,
    content_fade_spring: Spring,
    toggle_springs: HashMap<String, Spring>,
}

impl Default for SettingsDialog {
    fn default() -> Self {
        Self {
            open: false,
            category: SettingsCategory::default(),
            scroll_y: 0.0,
            area: Rect::new(0.0, 0.0, 0.0, 0.0),
            hits: HitMap::default(),
            nav_pill_spring: Spring::new(0.0, SpringConfig::snappy()),
            content_fade_spring: Spring::new(1.0, SpringConfig::popover()),
            toggle_springs: HashMap::new(),
        }
    }
}

impl SettingsDialog {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn any_spring_active(&self) -> bool {
        !self.nav_pill_spring.is_settled()
            || !self.content_fade_spring.is_settled()
            || self.toggle_springs.values().any(|s| !s.is_settled())
    }

    pub fn step_springs(&mut self, dt: f32) -> bool {
        let mut active = false;
        active |= self.nav_pill_spring.step(dt);
        active |= self.content_fade_spring.step(dt);
        for spring in self.toggle_springs.values_mut() {
            active |= spring.step(dt);
        }
        active
    }

    pub fn open(&mut self, category: Option<SettingsCategory>) {
        self.open = true;
        if let Some(cat) = category {
            self.category = cat;
        }
        self.scroll_y = 0.0;
        self.nav_pill_spring.snap(self.category.index() as f32);
        self.content_fade_spring.snap(1.0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hits = HitMap::default();
    }

    fn select_category(&mut self, next: SettingsCategory) {
        if self.category != next {
            self.category = next;
            self.scroll_y = 0.0;
            self.nav_pill_spring.set_target(next.index() as f32);
            self.content_fade_spring.snap(0.0);
            self.content_fade_spring.set_target(1.0);
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.open && self.area.contains(x, y)
    }

    pub fn scroll_wheel(&mut self, dy: f32) -> bool {
        if !self.open {
            return false;
        }
        let next = (self.scroll_y - dy).clamp(0.0, 960.0);
        if (next - self.scroll_y).abs() > 0.1 {
            self.scroll_y = next;
            true
        } else {
            false
        }
    }

    pub fn handle_key(&mut self, key: NamedKey) -> Option<SettingsAction> {
        if !self.open {
            return None;
        }
        match key {
            NamedKey::Escape => {
                self.close();
                Some(SettingsAction::Close)
            }
            NamedKey::ArrowDown => {
                let idx = self.category.index();
                let next = SettingsCategory::ALL[(idx + 1) % SettingsCategory::ALL.len()];
                self.select_category(next);
                Some(SettingsAction::SelectCategory(next))
            }
            NamedKey::ArrowUp => {
                let idx = self.category.index();
                let len = SettingsCategory::ALL.len();
                let prev = SettingsCategory::ALL[(idx + len - 1) % len];
                self.select_category(prev);
                Some(SettingsAction::SelectCategory(prev))
            }
            _ => None,
        }
    }

    pub fn handle_pointer(&mut self, x: f32, y: f32) -> Option<SettingsAction> {
        if !self.open {
            return None;
        }
        if !self.area.contains(x, y) {
            self.close();
            return Some(SettingsAction::Close);
        }
        let action = self.hits.at(x, y).cloned()?;
        match &action {
            SettingsAction::Close => self.close(),
            SettingsAction::SelectCategory(cat) => self.select_category(*cat),
            _ => {}
        }
        Some(action)
    }

    pub fn panel_rect(window: Rect) -> Rect {
        let panel_w = 760.0_f32.min((window.w - 48.0).max(520.0));
        let panel_h = 496.0_f32.min((window.h - 48.0).max(360.0));
        let panel_x = ((window.w - panel_w) * 0.5).max(16.0);
        let panel_y = ((window.h - panel_h) * 0.5).max(16.0);
        Rect::new(panel_x, panel_y, panel_w, panel_h)
    }

    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        window: Rect,
        snap: &SettingsSnapshot<'_>,
        anim_t: f32,
    ) {
        let t = anim_t.clamp(0.0, 1.0);
        if !self.open && t <= VISIBLE_EPSILON {
            return;
        }
        let interface_style = snap.prefs.interface_style();
        let chrome = LumeChrome::for_theme(snap.style.dark, interface_style);

        // 1. Full-window frosted backdrop scrim smoothly ramped by spring progress.
        paint_modal_backdrop(
            frame,
            window,
            snap.style.dark,
            interface_style,
            0.44,
            0.14,
            9.0,
            t,
        );

        // 2. Compact 20px concentric Apple Preferences dialog sheet (`760x496`) with unified
        //    spring zoom (`0.94 -> 1.0`), vertical float, and layer fade-in/fade-out.
        let panel = Self::panel_rect(window);
        self.area = panel;
        let nav_pill_idx = self.nav_pill_spring.value();
        let content_fade = self.content_fade_spring.value().clamp(0.0, 1.0);
        let is_open = self.open;
        let category = self.category;
        let scroll_y = self.scroll_y;

        let m = frame.metrics(FontKind::Ui, 12.0);
        let basis = TextBasis {
            ui_size: 12.0,
            x_height: m.x_height,
            cap_height: m.cap_height,
        };
        let glass = chrome.modal_sheet_glass();
        let toggles = &mut self.toggle_springs;
        if let Some(hits) =
            paint_animated_modal_sheet(frame, window, panel, 20.0, glass, 16.0, t, |f| {
                // Paint sliding active category pill smoothly behind sidebar rail labels.
                let rail_w = 176.0;
                let pill_y = panel.y + 47.0 + 9.0 + nav_pill_idx * 34.0;
                let pill_rect = Rect::new(panel.x + 9.0, pill_y, rail_w - 18.0, 31.0);
                let rail_clip =
                    Rect::new(panel.x, panel.y + 47.0, rail_w, (panel.h - 47.0).max(0.0));
                f.rect_clipped(pill_rect, chrome.selection_bg, 9.0, rail_clip);
                let ring = chrome.selection_ring;
                if ring.a > 0.0 {
                    f.rect_clipped(pill_rect, ring, 9.0, rail_clip);
                    f.rect_clipped(
                        pill_rect.inset(0.75, 0.75),
                        chrome.selection_bg,
                        8.25,
                        rail_clip,
                    );
                }

                let tree = build_dialog_tree(
                    chrome,
                    panel,
                    category,
                    scroll_y,
                    content_fade,
                    toggles,
                    snap,
                );
                render(f, basis, panel, tree)
            })
            && is_open
        {
            self.hits = hits;
        }
    }
}

fn hovered(cursor: Option<(f32, f32)>, rect: Rect) -> bool {
    cursor.is_some_and(|(x, y)| rect.contains(x, y))
}

fn build_dialog_tree<'a>(
    chrome: LumeChrome,
    panel: Rect,
    category: SettingsCategory,
    scroll_y: f32,
    content_fade: f32,
    toggles: &mut HashMap<String, Spring>,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let close_rect = Rect::new(panel.right() - 40.0, panel.y + 9.0, 28.0, 28.0);
    let close_hov = hovered(snap.cursor, close_rect);

    // Header: `偏好设置 / <Category>` + close `×`
    let header = hstack()
        .w_full()
        .h(46.0)
        .pl(18.0)
        .pr(12.0)
        .gap(8.0)
        .items_center()
        .flex_shrink(0.0)
        .child(
            text(tr("偏好设置", "Preferences"))
                .text_size(14.0)
                .color(chrome.text_primary),
        )
        .child(text("/").text_size(13.0).color(chrome.text_muted))
        .child(
            text(category.label())
                .text_size(13.0)
                .color(chrome.text_muted),
        )
        .child(spacer())
        .child(
            box_()
                .size(28.0, 28.0)
                .rounded(8.0)
                .items_center()
                .justify_center()
                .when(close_hov, |n| n.bg(chrome.hover_bg))
                .hit(SettingsAction::Close)
                .child(icon_node(
                    Icon::Close,
                    14.0,
                    1.6,
                    if close_hov {
                        chrome.text_primary
                    } else {
                        chrome.text_muted
                    },
                )),
        );

    // Left 176px Category Sidebar Rail (active pill glides smoothly behind items).
    let rail_w = 176.0;
    let rail_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.025)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.022)
    };
    let mut rail = vstack()
        .w(rail_w)
        .h_full()
        .bg(rail_bg)
        .p(9.0)
        .gap(3.0)
        .flex_shrink(0.0);

    for (idx, &cat) in SettingsCategory::ALL.iter().enumerate() {
        let is_active = cat == category;
        let row_rect = Rect::new(
            panel.x + 9.0,
            panel.y + 47.0 + 9.0 + idx as f32 * 34.0,
            rail_w - 18.0,
            31.0,
        );
        let is_hov = hovered(snap.cursor, row_rect);
        let fg = if is_active {
            chrome.selected_ink
        } else if is_hov {
            chrome.text_primary
        } else {
            chrome.text_secondary
        };
        let mut item = hstack()
            .w_full()
            .h(31.0)
            .px(10.0)
            .gap(9.0)
            .items_center()
            .rounded(9.0)
            .flex_shrink(0.0)
            .hit(SettingsAction::SelectCategory(cat));
        if !is_active && is_hov {
            item = item.bg(chrome.hover_bg);
        }
        item = item
            .child(icon_node(cat.icon(), 14.5, 1.6, fg))
            .child(text(cat.label()).text_size(12.8).color(fg));
        rail = rail.child(item);
    }

    // Right Scrollable Category Panel with subtle lift on category switch.
    let pane_w = (panel.w - rail_w - 1.0).max(260.0);
    let content_w = (pane_w - 36.0).max(220.0);
    let switch_slide = (1.0 - content_fade) * 6.0;
    let mut content = vstack()
        .w(pane_w)
        .h_full()
        .px(18.0)
        .pt(14.0 + switch_slide)
        .pb(14.0)
        .gap(11.0)
        .scroll_y(scroll_y);

    content = match category {
        SettingsCategory::General => build_general_panel(content, chrome, toggles, snap),
        SettingsCategory::Appearance => build_appearance_panel(content, chrome, snap),
        SettingsCategory::Typography => build_typography_panel(content, chrome, snap),
        SettingsCategory::Markdown => build_markdown_panel(content, chrome, toggles, snap),
        SettingsCategory::Code => build_code_panel(content, chrome, content_w, toggles, snap),
        SettingsCategory::Images => build_images_panel(content, chrome, snap),
        SettingsCategory::Plugins => build_plugins_panel(content, chrome, toggles, snap),
        SettingsCategory::Shortcuts => build_shortcuts_panel(content, chrome),
        SettingsCategory::About => build_about_panel(content, chrome, snap),
    };

    if category != SettingsCategory::About {
        content = content.child(
            hstack()
                .w_full()
                .pt(2.0)
                .gap(8.0)
                .items_center()
                .justify_end()
                .flex_shrink(0.0)
                .child(
                    text(tr("快捷键", "Shortcut"))
                        .text_size(11.5)
                        .color(chrome.text_muted),
                )
                .child(
                    box_()
                        .px(7.0)
                        .py(2.0)
                        .rounded(5.0)
                        .bg(chrome.hover_bg)
                        .border(0.75, chrome.hairline)
                        .child(text("Ctrl+,").text_size(11.0).color(chrome.text_secondary)),
                ),
        );
    }

    let body = hstack()
        .w_full()
        .flex_1()
        .overflow_hidden()
        .child(rail)
        .child(vdivider(chrome.hairline_subtle))
        .child(content);

    vstack()
        .w_full()
        .h_full()
        .overflow_hidden()
        .child(header)
        .child(divider(chrome.hairline_subtle))
        .child(body)
}

fn card<'a>(chrome: LumeChrome) -> Node<'a, SettingsAction> {
    let fill = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.04)
    } else {
        Color::rgba(1.0, 1.0, 1.0, 0.84)
    };
    vstack()
        .w_full()
        .p(12.0)
        .gap(9.0)
        .rounded(12.0)
        .bg(fill)
        .border(0.75, chrome.hairline)
        .overflow_hidden()
        .flex_shrink(0.0)
}

fn middle_truncate(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 10 {
        return s.to_owned();
    }
    let head = (max_chars - 1) / 2;
    let tail = max_chars - 1 - head;
    let mut out = String::new();
    out.extend(&chars[..head]);
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

fn tail_truncate(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 4 {
        return s.to_owned();
    }
    let mut out: String = chars[..max_chars - 1].iter().collect();
    out.push('…');
    out
}

fn tail_truncate_cols(s: &str, max_cols: usize) -> String {
    let total_cols: usize = s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    if total_cols <= max_cols || max_cols < 4 {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut used = 0usize;
    let limit = max_cols.saturating_sub(2);
    for ch in s.chars() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if used + w > limit {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

fn toggle_progress(toggles: &mut HashMap<String, Spring>, key: &str, on: bool) -> f32 {
    let target = if on { 1.0 } else { 0.0 };
    let spring = toggles
        .entry(key.to_owned())
        .or_insert_with(|| Spring::new(target, SpringConfig::unit_snappy()));
    spring.set_target(target);
    spring.value().clamp(0.0, 1.0)
}

fn toggle_switch<'a>(
    chrome: LumeChrome,
    progress: f32,
    action: SettingsAction,
) -> Node<'a, SettingsAction> {
    let k = progress.clamp(0.0, 1.0);
    let off_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.16)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.15)
    };
    custom((38.0, 22.0), move |frame, rect, clip| {
        if k < 0.999 {
            frame.rect_clipped(rect, off_bg, 11.0, clip);
        }
        if k > 0.001 {
            frame.rect_clipped(rect, chrome.accent.alpha(chrome.accent.a * k), 11.0, clip);
        }
        let thumb_d = 18.0;
        let travel = (rect.w - thumb_d - 4.0).max(0.0);
        let tx = rect.x + 2.0 + travel * k;
        let thumb = Rect::new(tx, rect.y + 2.0, thumb_d, thumb_d);
        frame.rect_clipped(thumb, Color::hex(0xffffff), 9.0, clip);
    })
    .flex_shrink(0.0)
    .hit(action)
}

fn toggle_row<'a>(
    chrome: LumeChrome,
    toggles: &mut HashMap<String, Spring>,
    title: &'a str,
    subtitle: &'a str,
    on: bool,
    action: SettingsAction,
) -> Node<'a, SettingsAction> {
    let k = toggle_progress(toggles, title, on);
    hstack()
        .w_full()
        .gap(14.0)
        .items_center()
        .child(
            vstack()
                .flex_1()
                .overflow_hidden()
                .gap(2.0)
                .child(text(title).text_size(13.0).color(chrome.text_primary))
                .child(text(subtitle).text_size(11.5).color(chrome.text_muted)),
        )
        .child(toggle_switch(chrome, k, action))
}

fn pill_segment<'a>(
    chrome: LumeChrome,
    items: Vec<(&'a str, bool, SettingsAction)>,
) -> Node<'a, SettingsAction> {
    let track = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.055)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.048)
    };
    let active_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.12)
    } else {
        Color::hex(0xffffff).alpha(0.92)
    };
    let mut row = hstack()
        .p(2.0)
        .gap(2.0)
        .rounded(9.0)
        .bg(track)
        .border(0.75, chrome.hairline_subtle)
        .items_center()
        .flex_shrink(0.0);
    for (label, active, action) in items {
        let mut btn = box_()
            .h(24.0)
            .px(11.0)
            .rounded(7.0)
            .items_center()
            .justify_center()
            .hit(action)
            .child(text(label).text_size(11.5).color(if active {
                chrome.text_primary
            } else {
                chrome.text_muted
            }));
        if active {
            btn = btn.bg(active_bg).border(0.5, chrome.hairline);
        }
        row = row.child(btn);
    }
    row
}

fn build_general_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    toggles: &mut HashMap<String, Spring>,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let p = snap.prefs;
    root = root.child(
        card(chrome).child(
            hstack()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    vstack()
                        .flex_1()
                        .gap(3.0)
                        .child(
                            text(tr("系统语言", "Language"))
                                .text_size(13.0)
                                .color(chrome.text_primary),
                        )
                        .child(
                            text(tr(
                                "选择界面显示语言，立即生效并自动保存。",
                                "Choose interface language; applies immediately and persists.",
                            ))
                            .text_size(11.5)
                            .color(chrome.text_muted),
                        ),
                )
                .child(pill_segment(
                    chrome,
                    vec![
                        (
                            tr("自动", "Auto"),
                            p.language == UiLanguage::Auto,
                            SettingsAction::SetLanguage(UiLanguage::Auto),
                        ),
                        (
                            "简体中文",
                            p.language == UiLanguage::ZhCn,
                            SettingsAction::SetLanguage(UiLanguage::ZhCn),
                        ),
                        (
                            "English",
                            p.language == UiLanguage::EnUs,
                            SettingsAction::SetLanguage(UiLanguage::EnUs),
                        ),
                    ],
                )),
        ),
    );

    root = root.child(
        card(chrome)
            .child(toggle_row(
                chrome,
                toggles,
                tr("显示文档标签栏", "Show document tab bar"),
                tr(
                    "在标题栏切换多个文档；关闭后仅显示当前标题，不会关闭已打开文档。",
                    "Switch multiple documents in TitleBar; disabling shows active title only.",
                ),
                p.tabs_enabled,
                SettingsAction::SetTabsEnabled(!p.tabs_enabled),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("显示状态栏", "Show status bar"),
                tr(
                    "在窗口底部显示菜单、语言模式与光标位置；关闭后 ··· 菜单自动移回标题栏右侧。",
                    "Shows actions, syntax mode & cursor at bottom; disabling moves ··· menu to TitleBar.",
                ),
                p.status_bar_enabled,
                SettingsAction::SetStatusBarEnabled(!p.status_bar_enabled),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("专注模式", "Focus mode"),
                tr(
                    "隐藏顶栏、侧边浮岛与底部状态栏，提供全屏沉浸写作体验（F11）。",
                    "Hide chrome and side islands for distraction-free writing (F11).",
                ),
                p.focus_mode,
                SettingsAction::SetFocusMode(!p.focus_mode),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("显示左侧资源管理器", "Show left Explorer island"),
                tr(
                    "以悬浮毛玻璃浮岛显示打开的标签页、草稿与工作区文件树（Ctrl+Shift+E）。",
                    "Display tabs, drafts, and workspace tree in left frosted island (Ctrl+Shift+E).",
                ),
                p.sidebar_open,
                SettingsAction::SetSidebarOpen(!p.sidebar_open),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("显示右侧大纲与统计面板", "Show right Inspector island"),
                tr(
                    "实时展示文档标题层级引导线、字数统计与阅读时长估算（Ctrl+Shift+O）。",
                    "Show live heading outline guides, word count, and reading time (Ctrl+Shift+O).",
                ),
                p.inspector_open,
                SettingsAction::SetInspectorOpen(!p.inspector_open),
            )),
    );
    root
}

fn build_appearance_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let p = snap.prefs;
    root = root.child(
        card(chrome)
            .child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .gap(3.0)
                            .child(
                                text(tr("颜色主题", "Color theme"))
                                    .text_size(13.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tr(
                                    "支持跟随操作系统深浅色，或手动固定浅色 / 深色外观。",
                                    "Follow operating system theme or pin Light / Dark mode.",
                                ))
                                .text_size(11.5)
                                .color(chrome.text_muted),
                            ),
                    )
                    .child(pill_segment(
                        chrome,
                        vec![
                            (
                                tr("跟随系统", "System"),
                                p.theme_override.is_none(),
                                SettingsAction::SetThemeOverride(None),
                            ),
                            (
                                tr("浅色", "Light"),
                                p.theme_override == Some(false),
                                SettingsAction::SetThemeOverride(Some(false)),
                            ),
                            (
                                tr("深色", "Dark"),
                                p.theme_override == Some(true),
                                SettingsAction::SetThemeOverride(Some(true)),
                            ),
                        ],
                    )),
            )
            .child(divider(chrome.hairline_subtle))
            .child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .overflow_hidden()
                            .gap(3.0)
                            .child(
                                text(tr("界面材质", "Interface style"))
                                    .text_size(13.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tr(
                                    "液态玻璃提供实时背景毛玻璃、10px 悬浮浮岛与镜面高光。",
                                    "Frosted backdrop blur, floating islands & highlights.",
                                ))
                                .text_size(11.5)
                                .color(chrome.text_muted),
                            ),
                    )
                    .child(pill_segment(
                        chrome,
                        vec![
                            (
                                tr("液态玻璃", "Liquid Glass"),
                                p.liquid_glass,
                                SettingsAction::SetLiquidGlass(true),
                            ),
                            (
                                tr("标准", "Standard"),
                                !p.liquid_glass,
                                SettingsAction::SetLiquidGlass(false),
                            ),
                        ],
                    )),
            ),
    );
    root
}

fn build_typography_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let p = snap.prefs;
    let size_label = format!("{:.0} px", p.font_size);
    let step_btn = |label: &'static str, next_size: f32| {
        box_()
            .size(28.0, 26.0)
            .rounded(7.0)
            .bg(chrome.hover_bg)
            .border(0.75, chrome.hairline)
            .items_center()
            .justify_center()
            .hit(SettingsAction::SetFontSize(next_size))
            .child(text(label).text_size(13.0).color(chrome.text_primary))
    };

    root = root.child(
        card(chrome)
            .child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .gap(3.0)
                            .child(
                                text(tr("写作栏宽", "Writing width"))
                                    .text_size(13.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tr(
                                    "控制 Markdown 富文本居中阅读栏的最大逻辑宽度。",
                                    "Controls maximum centered column width for Markdown reading.",
                                ))
                                .text_size(11.5)
                                .color(chrome.text_muted),
                            ),
                    )
                    .child(pill_segment(
                        chrome,
                        vec![
                            (
                                tr("紧凑", "Compact"),
                                p.writing_width == WritingWidth::Compact,
                                SettingsAction::SetWritingWidth(WritingWidth::Compact),
                            ),
                            (
                                tr("舒适", "Comfortable"),
                                p.writing_width == WritingWidth::Comfortable,
                                SettingsAction::SetWritingWidth(WritingWidth::Comfortable),
                            ),
                            (
                                tr("宽屏", "Wide"),
                                p.writing_width == WritingWidth::Wide,
                                SettingsAction::SetWritingWidth(WritingWidth::Wide),
                            ),
                        ],
                    )),
            )
            .child(divider(chrome.hairline_subtle))
            .child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .gap(3.0)
                            .child(
                                text(tr("正文字号", "Body font size"))
                                    .text_size(13.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tr(
                                    "支持快捷键 Ctrl+= / Ctrl+- / Ctrl+0 实时缩放。",
                                    "Zoom live anytime with Ctrl+= / Ctrl+- / Ctrl+0.",
                                ))
                                .text_size(11.5)
                                .color(chrome.text_muted),
                            ),
                    )
                    .child(
                        hstack()
                            .gap(6.0)
                            .items_center()
                            .child(step_btn("−", (p.font_size - 1.0).max(11.0)))
                            .child(
                                box_()
                                    .w(54.0)
                                    .h(26.0)
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        text(size_label).text_size(12.5).color(chrome.text_primary),
                                    ),
                            )
                            .child(step_btn("+", (p.font_size + 1.0).min(28.0)))
                            .child(
                                box_()
                                    .h(26.0)
                                    .px(9.0)
                                    .rounded(7.0)
                                    .bg(chrome.hover_bg)
                                    .items_center()
                                    .justify_center()
                                    .hit(SettingsAction::SetFontSize(MarkdownStyle::BODY_SIZE))
                                    .child(
                                        text(tr("重置", "Reset"))
                                            .text_size(11.5)
                                            .color(chrome.text_muted),
                                    ),
                            ),
                    ),
            )
            .child(divider(chrome.hairline_subtle))
            .child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .gap(3.0)
                            .child(
                                text(tr("行高倍率", "Line height"))
                                    .text_size(13.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tr(
                                    "调整正文段落与列表的行距呼吸感。",
                                    "Adjust vertical rhythm for body paragraphs and lists.",
                                ))
                                .text_size(11.5)
                                .color(chrome.text_muted),
                            ),
                    )
                    .child(pill_segment(
                        chrome,
                        vec![
                            (
                                tr("紧凑 1.5", "Tight 1.5"),
                                (p.line_height - 1.5).abs() < 0.06,
                                SettingsAction::SetLineHeight(1.5),
                            ),
                            (
                                tr("默认 1.65", "Default 1.65"),
                                (p.line_height - 1.65).abs() < 0.06,
                                SettingsAction::SetLineHeight(1.65),
                            ),
                            (
                                tr("舒展 1.85", "Relaxed 1.85"),
                                (p.line_height - 1.85).abs() < 0.06,
                                SettingsAction::SetLineHeight(1.85),
                            ),
                        ],
                    )),
            ),
    );
    root
}

fn build_markdown_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    toggles: &mut HashMap<String, Spring>,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let p = snap.prefs;
    root = root.child(
        card(chrome)
            .child(toggle_row(
                chrome,
                toggles,
                tr("Markdown 代码块显示行号", "Show line numbers in code blocks"),
                tr(
                    "在所见即所得富文本视图中的围栏代码块左侧显示行号（Ctrl+Shift+N）。",
                    "Show gutter line numbers on fenced code blocks (Ctrl+Shift+N).",
                ),
                p.code_line_numbers,
                SettingsAction::SetCodeLineNumbers(!p.code_line_numbers),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(
                vstack()
                    .gap(4.0)
                    .overflow_hidden()
                    .child(
                        text(tr("纯 Rust 实时排版特性", "Pure-Rust Live Typesetting"))
                            .text_size(13.0)
                            .color(chrome.text_primary),
                    )
                    .child(
                        text(tr(
                            "已原生启用：GFM 表格多单元格选区、YAML Frontmatter 属性面板、Callout 提示块、公式/脚注原位源码入口、==高亮==、输入规则与 BOM/CRLF 无损保存。",
                            "GFM multi-cell tables, YAML properties, Callouts, math/footnotes & lossless BOM/CRLF.",
                        ))
                        .text_size(11.5)
                        .color(chrome.text_muted),
                    ),
            ),
    );
    root
}

fn default_syntax_palette(dark: bool) -> SyntaxPalette {
    if dark {
        SyntaxPalette {
            text: Color::hex(0xabb2bf),
            comment: Color::hex(0x8c909b),
            keyword: Color::hex(0xc678dd),
            string: Color::hex(0x98c379),
            number: Color::hex(0xd19a66),
            function: Color::hex(0x61afef),
            type_name: Color::hex(0xe5c07b),
            variable: Color::hex(0xe06c75),
            operator: Color::hex(0x56b6c2),
            block_bg: None,
            header_bg: None,
        }
    } else {
        SyntaxPalette {
            text: Color::hex(0x383a42),
            comment: Color::hex(0x63666f),
            keyword: Color::hex(0xa626a4),
            string: Color::hex(0x50a14f),
            number: Color::hex(0x986801),
            function: Color::hex(0x4078f2),
            type_name: Color::hex(0xc18401),
            variable: Color::hex(0xd84b3e),
            operator: Color::hex(0x0184bc),
            block_bg: None,
            header_bg: None,
        }
    }
}

fn swatch_icon<'a>(preview_dark: bool, p: SyntaxPalette) -> Node<'a, SettingsAction> {
    let tile_bg = if preview_dark {
        Color::hex(0x1b1c20)
    } else {
        Color::hex(0xf4f4f7)
    };
    custom((34.0, 28.0), move |frame, rect, clip| {
        frame.rect_clipped(rect, tile_bg, 6.0, clip);
        let r = 1.5;
        frame.rect_clipped(
            Rect::new(rect.x + 5.0, rect.y + 6.0, 8.0, 3.0),
            p.keyword,
            r,
            clip,
        );
        frame.rect_clipped(
            Rect::new(rect.x + 15.0, rect.y + 6.0, 12.0, 3.0),
            p.function,
            r,
            clip,
        );
        frame.rect_clipped(
            Rect::new(rect.x + 5.0, rect.y + 12.5, 11.0, 3.0),
            p.type_name,
            r,
            clip,
        );
        frame.rect_clipped(
            Rect::new(rect.x + 18.0, rect.y + 12.5, 9.0, 3.0),
            p.string,
            r,
            clip,
        );
        frame.rect_clipped(
            Rect::new(rect.x + 5.0, rect.y + 19.0, 6.0, 3.0),
            p.variable,
            r,
            clip,
        );
        frame.rect_clipped(
            Rect::new(rect.x + 13.0, rect.y + 19.0, 14.0, 3.0),
            p.number,
            r,
            clip,
        );
    })
}

fn radio_dot<'a>(chrome: LumeChrome, selected: bool) -> Node<'a, SettingsAction> {
    custom((18.0, 18.0), move |frame, rect, clip| {
        if selected {
            frame.rect_clipped(rect, chrome.accent, 9.0, clip);
            lume_cpui::paint_icon(
                frame,
                Icon::Check,
                rect.inset(3.5, 3.5),
                1.8,
                Color::hex(0xffffff),
                clip,
            );
        } else {
            frame.stroke(
                &lume_render::rounded_outline(
                    rect.x + 1.0,
                    rect.y + 1.0,
                    rect.w - 2.0,
                    rect.h - 2.0,
                    8.0,
                ),
                1.2,
                chrome.hairline,
                clip,
            );
        }
    })
}

fn build_code_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    content_w: f32,
    toggles: &mut HashMap<String, Spring>,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let p = snap.prefs;
    let preview_dark = snap.style.dark || p.dark_code_blocks;

    // Build theme card entries: Built-in default + all enabled external Theme Plugins!
    let mut theme_cards: Vec<(String, String, SyntaxPalette, bool, Option<String>)> = vec![(
        tr("One Pro（内置默认）", "One Pro (Built-in)").into(),
        tr("经典平衡 · 深浅自动配对", "Balanced Light & Dark pair").into(),
        default_syntax_palette(preview_dark),
        p.active_theme_plugin.is_none(),
        None,
    )];
    for theme in &snap.active_themes {
        let pal = if preview_dark {
            theme.dark
        } else {
            theme.light
        };
        let selected = p.active_theme_plugin.as_deref() == Some(theme.full_id.as_str());
        let tag = if theme.tagline.is_empty() {
            format!("{} {}", tr("插件", "Plugin"), theme.plugin_id)
        } else {
            format!("{} · {}", theme.tagline, tr("插件", "Plugin"))
        };
        theme_cards.push((
            theme.name.clone(),
            tag,
            pal,
            selected,
            Some(theme.full_id.clone()),
        ));
    }

    let mut grid = vstack().w_full().gap(6.0);
    for pair in theme_cards.chunks(2) {
        let mut row = hstack().w_full().gap(8.0);
        for (name, tagline, palette, selected, id) in pair {
            let item_bg = if *selected {
                chrome.selection_bg
            } else if chrome.dark {
                Color::rgba(1.0, 1.0, 1.0, 0.03)
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.02)
            };
            let border_color = if *selected {
                chrome.accent
            } else {
                chrome.hairline
            };
            row = row.child(
                hstack()
                    .flex_1()
                    .h(46.0)
                    .px(9.0)
                    .gap(9.0)
                    .items_center()
                    .rounded(10.0)
                    .bg(item_bg)
                    .border(if *selected { 1.4 } else { 0.85 }, border_color)
                    .hit(SettingsAction::SelectThemePlugin(id.clone()))
                    .child(swatch_icon(preview_dark, *palette))
                    .child(
                        vstack()
                            .flex_1()
                            .gap(1.0)
                            .overflow_hidden()
                            .child(
                                text(name.clone())
                                    .text_size(12.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tagline.clone())
                                    .text_size(10.5)
                                    .color(chrome.text_muted),
                            ),
                    )
                    .child(radio_dot(chrome, *selected)),
            );
        }
        if pair.len() == 1 {
            row = row.child(box_().flex_1().h(46.0));
        }
        grid = grid.child(row);
    }

    root = root.child(
        card(chrome)
            .child(grid)
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr(
                    "浅色模式下保持深色代码块",
                    "Keep dark code blocks in Light mode",
                ),
                tr(
                    "浅色外观下让 Markdown 代码块与导出保持深色卡片，代码编辑区仍跟随应用明暗。",
                    "Keep Markdown code blocks & exports dark when using Light theme.",
                ),
                p.dark_code_blocks,
                SettingsAction::SetDarkCodeBlocks(!p.dark_code_blocks),
            )),
    );

    // Live syntax preview card matching bottom of `lume-preferences.png`!
    let preview_pal = if !snap.style.dark && p.dark_code_blocks {
        snap.style
            .code_block_syntax_palette
            .unwrap_or_else(|| default_syntax_palette(true))
    } else {
        snap.style
            .syntax_palette
            .unwrap_or_else(|| default_syntax_palette(preview_dark))
    };
    let active_theme_name = p
        .active_theme_plugin
        .as_deref()
        .and_then(|id| snap.active_themes.iter().find(|t| t.full_id == id))
        .map(|t| t.name.as_str())
        .unwrap_or("One Pro");
    let polarity_tag = if preview_dark { "Dark" } else { "Light" };
    let header_bg = if preview_dark {
        Color::hex(0x16171b)
    } else {
        Color::hex(0xf0f0f3)
    };
    let header_fg = if preview_dark {
        Color::hex(0xa1a1a6)
    } else {
        chrome.text_muted
    };
    let code_bg = if preview_dark {
        Color::hex(0x1b1c20)
    } else {
        Color::hex(0xf8f8fa)
    };
    let preview_w = (content_w - 2.0).max(200.0);
    let preview_line_nums = p.code_editor_line_numbers;
    let preview_active_line = p.code_highlight_active_line;
    let preview_whitespace = p.code_show_whitespace;
    let preview_use_tabs = p.code_use_tabs;
    let preview_indent_w = p.code_indent_width.clamp(2, 8) as usize;
    let preview_font = p.code_font_size.unwrap_or(12.0).clamp(11.0, 16.0);

    let preview_body = custom((preview_w, 96.0), move |frame, rect, clip| {
        frame.rect_clipped(rect, code_bg, 0.0, clip);
        let size = preview_font;
        let lh = 21.0;
        let num_col = if preview_dark {
            Color::hex(0x6e6e73)
        } else {
            chrome.text_muted.alpha(0.6)
        };
        let active_bg = if preview_dark {
            Color::rgba(1.0, 1.0, 1.0, 0.055)
        } else {
            Color::rgba(0.0, 0.0, 0.0, 0.04)
        };
        let ws_col = num_col.alpha(0.65);
        let indent_str = if preview_use_tabs {
            "→ ".to_owned()
        } else if preview_whitespace {
            "·".repeat(preview_indent_w)
        } else {
            " ".repeat(preview_indent_w)
        };
        let lines: [(&str, Vec<(&str, Color)>); 4] = [
            (
                "1",
                vec![("// Code syntax highlighting preview", preview_pal.comment)],
            ),
            (
                "2",
                vec![
                    ("interface ", preview_pal.keyword),
                    ("Note", preview_pal.type_name),
                    (" { ", preview_pal.text),
                    ("title", preview_pal.variable),
                    (": ", preview_pal.operator),
                    ("string", preview_pal.type_name),
                    ("; ", preview_pal.text),
                    ("words", preview_pal.variable),
                    (": ", preview_pal.operator),
                    ("number", preview_pal.type_name),
                    (" }", preview_pal.text),
                ],
            ),
            (
                "3",
                vec![
                    ("export const ", preview_pal.keyword),
                    ("summary", preview_pal.function),
                    (" = (", preview_pal.text),
                    ("note", preview_pal.variable),
                    (": ", preview_pal.operator),
                    ("Note", preview_pal.type_name),
                    (") => {", preview_pal.text),
                ],
            ),
            (
                "4",
                vec![
                    (indent_str.as_str(), ws_col),
                    ("return ", preview_pal.keyword),
                    ("`${note.title} (", preview_pal.string),
                    ("120", preview_pal.number),
                    (")`", preview_pal.string),
                ],
            ),
        ];
        for (i, (num, runs)) in lines.iter().enumerate() {
            let row_top = rect.y + 6.0 + i as f32 * lh;
            let y = row_top + 14.0;
            if preview_active_line && i == 3 {
                frame.rect_clipped(Rect::new(rect.x, row_top, rect.w, lh), active_bg, 0.0, clip);
            }
            if preview_line_nums {
                frame.text(FontKind::Mono, 11.0, rect.x + 12.0, y, num, num_col, clip);
            }
            let mut x = rect.x + if preview_line_nums { 32.0 } else { 14.0 };
            for &(seg, color) in runs {
                frame.text(FontKind::Mono, size, x, y, seg, color, clip);
                x += frame.measure(FontKind::Mono, size, seg);
            }
        }
    });

    root = root.child(
        vstack()
            .w_full()
            .rounded(12.0)
            .border(0.75, chrome.hairline)
            .overflow_hidden()
            .flex_shrink(0.0)
            .child(
                hstack()
                    .w_full()
                    .h(30.0)
                    .px(12.0)
                    .bg(header_bg)
                    .items_center()
                    .child(text("TypeScript").text_size(11.5).color(header_fg))
                    .child(spacer())
                    .child(
                        text(format!("{active_theme_name} · {polarity_tag}"))
                            .text_size(11.5)
                            .color(header_fg),
                    ),
            )
            .child(preview_body),
    );

    // Group 2: Typography & Gutter (matching `CodeSettingsPanel.vue`).
    root = root.child(
        card(chrome)
            .child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .overflow_hidden()
                            .gap(3.0)
                            .child(
                                text(tr("代码字号", "Code font size"))
                                    .text_size(13.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tr(
                                    "独立调整代码编辑区字号，不影响 Markdown 正文排版。",
                                    "Independent font size for Code & Source views.",
                                ))
                                .text_size(11.5)
                                .color(chrome.text_muted),
                            ),
                    )
                    .child(pill_segment(
                        chrome,
                        vec![
                            (
                                tr("跟随", "Auto"),
                                p.code_font_size.is_none(),
                                SettingsAction::SetCodeFontSize(None),
                            ),
                            (
                                "13",
                                p.code_font_size.is_some_and(|v| (v - 13.0).abs() < 0.2),
                                SettingsAction::SetCodeFontSize(Some(13.0)),
                            ),
                            (
                                "14",
                                p.code_font_size.is_some_and(|v| (v - 14.0).abs() < 0.2),
                                SettingsAction::SetCodeFontSize(Some(14.0)),
                            ),
                            (
                                "15",
                                p.code_font_size.is_some_and(|v| (v - 15.0).abs() < 0.2),
                                SettingsAction::SetCodeFontSize(Some(15.0)),
                            ),
                            (
                                "16",
                                p.code_font_size.is_some_and(|v| (v - 16.0).abs() < 0.2),
                                SettingsAction::SetCodeFontSize(Some(16.0)),
                            ),
                        ],
                    )),
            )
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("显示行号", "Show line numbers"),
                tr(
                    "在代码与源码编辑区左侧显示行号栏。",
                    "Display gutter line numbers in Code & Source views.",
                ),
                p.code_editor_line_numbers,
                SettingsAction::SetCodeEditorLineNumbers(!p.code_editor_line_numbers),
            )),
    );

    // Group 3: Indentation & Input (matching `CodeSettingsPanel.vue`).
    root = root.child(
        card(chrome)
            .child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .overflow_hidden()
                            .gap(3.0)
                            .child(
                                text(tr("缩进宽度", "Indent width"))
                                    .text_size(13.0)
                                    .color(chrome.text_primary),
                            )
                            .child(
                                text(tr(
                                    "控制 Tab 制表位与按 Tab/Enter 自动缩进的空格宽度。",
                                    "Controls tab stops and auto-indent spacing.",
                                ))
                                .text_size(11.5)
                                .color(chrome.text_muted),
                            ),
                    )
                    .child(pill_segment(
                        chrome,
                        vec![
                            (
                                "2",
                                p.code_indent_width == 2,
                                SettingsAction::SetCodeIndentWidth(2),
                            ),
                            (
                                "4",
                                p.code_indent_width == 4,
                                SettingsAction::SetCodeIndentWidth(4),
                            ),
                            (
                                "8",
                                p.code_indent_width == 8,
                                SettingsAction::SetCodeIndentWidth(8),
                            ),
                        ],
                    )),
            )
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("使用 Tab 缩进", "Use Tab indentation"),
                tr(
                    "按下 Tab 或花括号内回车时插入制表符（\\t）而非空格。",
                    "Insert literal tab (\\t) characters instead of spaces when indenting.",
                ),
                p.code_use_tabs,
                SettingsAction::SetCodeUseTabs(!p.code_use_tabs),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("自动闭合括号和引号", "Auto-close brackets & quotes"),
                tr(
                    "在代码与源码视图中输入 () [] {} \"\" '' `` 时自动补全配对符号并支持跳过。",
                    "Automatically pair () [] {} \"\" '' `` and skip over closing delimiters.",
                ),
                p.auto_close_pairs,
                SettingsAction::SetAutoClosePairs(!p.auto_close_pairs),
            )),
    );

    // Group 4: Display & Assistance (matching `CodeSettingsPanel.vue`).
    root = root.child(
        card(chrome)
            .child(toggle_row(
                chrome,
                toggles,
                tr("自动换行", "Word wrap"),
                tr(
                    "超长代码行按编辑区宽度自动折行显示。",
                    "Soft-wrap long lines to fit inside the editor viewport.",
                ),
                p.code_soft_wrap,
                SettingsAction::SetCodeSoftWrap(!p.code_soft_wrap),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("高亮当前行", "Highlight active line"),
                tr(
                    "在光标所在行显示柔和的全宽背景高亮。",
                    "Render a subtle full-width highlight on the active caret line.",
                ),
                p.code_highlight_active_line,
                SettingsAction::SetCodeHighlightActiveLine(!p.code_highlight_active_line),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("高亮匹配括号", "Highlight matching brackets"),
                tr(
                    "光标邻近 () [] {} 时高亮显示其配对括号。",
                    "Highlight paired () [] {} delimiters next to the caret.",
                ),
                p.code_match_brackets,
                SettingsAction::SetCodeMatchBrackets(!p.code_match_brackets),
            ))
            .child(divider(chrome.hairline_subtle))
            .child(toggle_row(
                chrome,
                toggles,
                tr("显示空格和制表符", "Render whitespace"),
                tr(
                    "使用柔和圆点（·）与箭头（→）标示空白缩进字符。",
                    "Show subtle vector dots (·) for spaces and arrows (→) for tabs.",
                ),
                p.code_show_whitespace,
                SettingsAction::SetCodeShowWhitespace(!p.code_show_whitespace),
            )),
    );
    root
}

fn build_images_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let folder = snap.prefs.image_folder;
    root = root.child(
        card(chrome).child(
            hstack()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    vstack()
                        .flex_1()
                        .gap(3.0)
                        .child(
                            text(tr("剪贴板图片保存目录", "Clipboard image folder"))
                                .text_size(13.0)
                                .color(chrome.text_primary),
                        )
                        .child(
                            text(tr(
                                "粘贴截屏图片时自动保存至当前文档的相对资源目录。",
                                "Relative directory for saving pasted clipboard screenshots.",
                            ))
                            .text_size(11.5)
                            .color(chrome.text_muted),
                        ),
                )
                .child(pill_segment(
                    chrome,
                    vec![
                        (
                            "./assets",
                            folder == ImageAssetFolder::Assets,
                            SettingsAction::SetImageFolder(ImageAssetFolder::Assets),
                        ),
                        (
                            "./images",
                            folder == ImageAssetFolder::Images,
                            SettingsAction::SetImageFolder(ImageAssetFolder::Images),
                        ),
                        (
                            tr("同目录", "Same folder"),
                            folder == ImageAssetFolder::SameDir,
                            SettingsAction::SetImageFolder(ImageAssetFolder::SameDir),
                        ),
                    ],
                )),
        ),
    );
    root
}

fn build_plugins_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    toggles: &mut HashMap<String, Spring>,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let dir_str = snap
        .plugins_dir
        .map(|p| middle_truncate(&p.to_string_lossy(), 54))
        .unwrap_or_else(|| tr("未配置插件目录", "No plugins directory configured").into());

    // Toolbar header card: title + Reload/Open buttons on row 1, truncated path on row 2.
    root = root.child(
        card(chrome)
            .child(
                hstack()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(tr(
                            "外部插件目录（主题 / 工具）",
                            "External Plugins Directory (Themes / Tools)",
                        ))
                        .text_size(13.0)
                        .color(chrome.text_primary),
                    )
                    .child(spacer())
                    .child(
                        hstack()
                            .h(26.0)
                            .px(9.0)
                            .gap(5.0)
                            .items_center()
                            .rounded(7.0)
                            .bg(chrome.hover_bg)
                            .border(0.75, chrome.hairline)
                            .flex_shrink(0.0)
                            .hit(SettingsAction::ReloadPlugins)
                            .child(icon_node(Icon::Refresh, 12.0, 1.5, chrome.text_primary))
                            .child(
                                text(tr("重新扫描", "Rescan"))
                                    .text_size(11.5)
                                    .color(chrome.text_primary),
                            ),
                    )
                    .child(
                        hstack()
                            .h(26.0)
                            .px(9.0)
                            .gap(5.0)
                            .items_center()
                            .rounded(7.0)
                            .bg(chrome.selection_bg)
                            .border(0.75, chrome.selection_ring)
                            .flex_shrink(0.0)
                            .hit(SettingsAction::OpenPluginsDir)
                            .child(icon_node(Icon::FolderOpen, 12.0, 1.5, chrome.selected_ink))
                            .child(
                                text(tr("打开目录", "Open Folder"))
                                    .text_size(11.5)
                                    .color(chrome.selected_ink),
                            ),
                    ),
            )
            .child(
                box_()
                    .w_full()
                    .px(9.0)
                    .py(6.0)
                    .rounded(7.0)
                    .bg(chrome.hover_bg)
                    .overflow_hidden()
                    .child(text(dir_str).text_size(11.0).color(chrome.text_muted)),
            ),
    );

    if snap.plugins.is_empty() {
        root = root.child(
            card(chrome).child(
                vstack()
                    .gap(5.0)
                    .child(
                        text(tr("尚未发现已安装的插件", "No plugins installed"))
                            .text_size(13.0)
                            .color(chrome.text_primary),
                    )
                    .child(
                        text(tr(
                            "将包含 plugin.toml 或 plugin.json 的主题包或 Git 等工具插件放入上方插件目录，点击「重新扫描」即可热加载。",
                            "Place theme packs or tool plugins containing plugin.toml / plugin.json in the folder above, then click Rescan.",
                        ))
                        .text_size(11.5)
                        .color(chrome.text_muted),
                    ),
            ),
        );
    } else {
        let mut list = card(chrome);
        for (idx, plugin) in snap.plugins.iter().enumerate() {
            if idx > 0 {
                list = list.child(divider(chrome.hairline_subtle));
            }
            let kind_badge = match plugin.manifest.kind {
                PluginKind::Theme => tr("主题插件", "Theme"),
                PluginKind::Tool => tr("工具插件", "Tool"),
                PluginKind::Hybrid => tr("综合插件", "Hybrid"),
            };
            let meta = if lume_i18n::locale() == lume_i18n::Locale::EnUs {
                format!(
                    "v{} · {} · {} themes / {} commands",
                    plugin.manifest.version,
                    kind_badge,
                    plugin.themes.len(),
                    plugin.manifest.contributes.commands.len()
                )
            } else {
                format!(
                    "v{} · {} · {} 个主题 / {} 个命令",
                    plugin.manifest.version,
                    kind_badge,
                    plugin.themes.len(),
                    plugin.manifest.contributes.commands.len()
                )
            };
            let desc = tail_truncate_cols(
                if plugin.manifest.description.is_empty() {
                    &plugin.manifest.id
                } else {
                    &plugin.manifest.description
                },
                68,
            );
            list = list.child(
                hstack()
                    .w_full()
                    .gap(12.0)
                    .items_center()
                    .child(
                        vstack()
                            .flex_1()
                            .gap(3.0)
                            .overflow_hidden()
                            .child(
                                hstack()
                                    .gap(8.0)
                                    .items_center()
                                    .child(
                                        text(tail_truncate(&plugin.manifest.name, 26))
                                            .text_size(13.0)
                                            .color(chrome.text_primary),
                                    )
                                    .child(
                                        box_()
                                            .px(6.0)
                                            .py(1.5)
                                            .rounded(5.0)
                                            .bg(chrome.selection_bg)
                                            .flex_shrink(0.0)
                                            .child(
                                                text(kind_badge)
                                                    .text_size(10.5)
                                                    .color(chrome.selected_ink),
                                            ),
                                    ),
                            )
                            .child(text(desc).text_size(11.5).color(chrome.text_secondary))
                            .child(text(meta).text_size(10.5).color(chrome.text_muted)),
                    )
                    .child(toggle_switch(
                        chrome,
                        toggle_progress(
                            toggles,
                            &format!("plugin:{}", plugin.manifest.id),
                            plugin.enabled,
                        ),
                        SettingsAction::TogglePluginEnabled {
                            id: plugin.manifest.id.clone(),
                            enabled: !plugin.enabled,
                        },
                    )),
            );
        }
        root = root.child(list);
    }

    root
}

fn build_shortcuts_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
) -> Node<'a, SettingsAction> {
    let rows = [
        (tr("Spotlight 命令面板", "Command Palette"), "Ctrl+P"),
        (
            tr("切换语法高亮语言", "Change Language Mode"),
            "Ctrl+Shift+P",
        ),
        (tr("打开偏好设置", "Open Preferences"), "Ctrl+,"),
        (tr("进入 / 退出专注模式", "Toggle Focus Mode"), "F11"),
        (tr("查找 / 替换", "Find / Replace"), "Ctrl+F / Ctrl+H"),
        (tr("切换富文本 / 源码视图", "Toggle Source View"), "Ctrl+/"),
        (
            tr("切换深色 / 浅色主题", "Toggle Dark Theme"),
            "Ctrl+Shift+L",
        ),
        (
            tr("切换液态玻璃 / 标准样式", "Toggle Liquid Glass"),
            "Ctrl+Shift+G",
        ),
        (
            tr("显示 / 隐藏左侧文件栏", "Toggle Explorer Island"),
            "Ctrl+Shift+E",
        ),
        (
            tr("显示 / 隐藏右侧大纲与统计", "Toggle Inspector Island"),
            "Ctrl+Shift+O",
        ),
        (
            tr("新建 / 关闭标签页", "New / Close Tab"),
            "Ctrl+T / Ctrl+W",
        ),
        (
            tr("保存 / 另存为", "Save / Save As"),
            "Ctrl+S / Ctrl+Shift+S",
        ),
    ];
    let mut list = card(chrome);
    for (idx, (label, keys)) in rows.iter().enumerate() {
        if idx > 0 {
            list = list.child(divider(chrome.hairline_subtle));
        }
        list = list.child(
            hstack()
                .w_full()
                .h(22.0)
                .items_center()
                .child(text(*label).text_size(12.5).color(chrome.text_primary))
                .child(spacer())
                .child(
                    box_()
                        .px(8.0)
                        .py(2.0)
                        .rounded(5.0)
                        .bg(chrome.hover_bg)
                        .border(0.75, chrome.hairline)
                        .child(text(*keys).text_size(11.0).color(chrome.text_secondary)),
                ),
        );
    }
    root = root.child(list);
    root
}

fn build_about_panel<'a>(
    mut root: Node<'a, SettingsAction>,
    chrome: LumeChrome,
    snap: &'a SettingsSnapshot<'a>,
) -> Node<'a, SettingsAction> {
    let enabled_count = snap.plugins.iter().filter(|p| p.enabled).count();
    let plugin_summary = if lume_i18n::locale() == lume_i18n::Locale::EnUs {
        format!("{enabled_count} enabled / {} total", snap.plugins.len())
    } else {
        format!("{enabled_count} 个已启用 / 共 {} 个", snap.plugins.len())
    };
    root = root.child(
        card(chrome)
            .child(
                text(tr("Nami（纯 Rust 桌面版）", "Nami (Pure Rust Desktop)"))
                    .text_size(15.0)
                    .color(chrome.text_primary),
            )
            .child(
                text(tr(
                    "零 WebView / 零 Electron，全栈纯 Rust 渲染与编辑引擎，内置液态玻璃渲染器、弹簧动效与解耦插件底座。",
                    "Zero WebView, zero Electron. Pure-Rust engine with Liquid Glass, springs & plugins.",
                ))
                .text_size(12.0)
                .color(chrome.text_secondary),
            )
            .child(divider(chrome.hairline_subtle))
            .child(
                hstack()
                    .w_full()
                    .items_center()
                    .child(
                        text(tr("核心引擎", "Core Engine"))
                            .text_size(12.0)
                            .color(chrome.text_muted),
                    )
                    .child(spacer())
                    .child(
                        text("lume-markdown · lume-richtext · lume-render · lume-cpui")
                            .text_size(11.5)
                            .color(chrome.text_primary),
                    ),
            )
            .child(
                hstack()
                    .w_full()
                    .items_center()
                    .child(
                        text(tr("已加载插件", "Loaded Plugins"))
                            .text_size(12.0)
                            .color(chrome.text_muted),
                    )
                    .child(spacer())
                    .child(
                        text(plugin_summary)
                            .text_size(12.0)
                            .color(chrome.text_primary),
                    ),
            ),
    );
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_dialog_keyboard_navigation_and_escape_close() {
        let mut dlg = SettingsDialog::default();
        assert!(!dlg.is_open());
        dlg.open(Some(SettingsCategory::Appearance));
        assert!(dlg.is_open());
        assert_eq!(dlg.category, SettingsCategory::Appearance);

        assert_eq!(
            dlg.handle_key(NamedKey::ArrowDown),
            Some(SettingsAction::SelectCategory(SettingsCategory::Typography))
        );
        assert_eq!(
            dlg.handle_key(NamedKey::ArrowUp),
            Some(SettingsAction::SelectCategory(SettingsCategory::Appearance))
        );
        assert_eq!(
            dlg.handle_key(NamedKey::Escape),
            Some(SettingsAction::Close)
        );
        assert!(!dlg.is_open());

        let panel = SettingsDialog::panel_rect(Rect::new(0.0, 0.0, 1280.0, 800.0));
        assert!(
            panel.h <= 500.0,
            "Settings dialog should stay compact without trailing bottom whitespace (got {})",
            panel.h
        );
    }
}
