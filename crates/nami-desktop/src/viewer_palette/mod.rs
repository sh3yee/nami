//! macOS Spotlight-style Liquid Glass Command Palette (`Ctrl+P`), sharing
//! `viewer_field::Cursor` for full Chinese IME, selection, clipboard, and undo support.

use lume_cpui::{Icon, paint_icon};
use lume_markdown_renderer::{
    Color, FontKind, Frame, InterfaceStyle, LumeChrome, MarkdownStyle, Rect, Renderer,
};
use winit::keyboard::NamedKey;

use super::{
    viewer_anim::{VISIBLE_EPSILON, paint_animated_modal_sheet, paint_modal_backdrop},
    viewer_field::{Cursor, Preedit},
    viewer_menu::Command,
    viewer_storage::tr,
};

/// Execution target for one Spotlight palette or picker item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaletteChoice {
    Command(Command),
    SetLanguage(&'static str),
    SelectThemePlugin(Option<String>),
    RunPluginCommand {
        plugin_name: String,
        title: String,
        exec: Vec<String>,
    },
}

/// One searchable command entry displayed in the Spotlight palette or Language Picker.
#[derive(Clone, Debug)]
pub(super) struct PaletteEntry {
    pub label: String,
    pub hint: String,
    pub keywords: String,
    pub choice: PaletteChoice,
}

/// Action returned by handling keyboard or mouse interaction inside the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaletteAction {
    Run(PaletteChoice),
    Close,
}

/// Interactive Spotlight-style Command Palette & Language Picker state and layout cache.
#[derive(Default)]
pub(super) struct CommandPalette {
    open: bool,
    placeholder: String,
    query: String,
    cursor: Cursor,
    preedit: Preedit,
    entries: Vec<PaletteEntry>,
    filtered: Vec<usize>,
    active_idx: usize,
    scroll: usize,
    area: Rect,
    input_rect: Rect,
    item_hits: Vec<(Rect, PaletteChoice)>,
}

impl CommandPalette {
    const MAX_VISIBLE: usize = 9;
    const ITEM_H: f32 = 38.0;
    const ITEM_GAP: f32 = 2.0;
    const HEADER_H: f32 = 54.0;
    const LIST_PAD: f32 = 8.0;

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, placeholder: impl Into<String>, entries: Vec<PaletteEntry>) {
        self.open = true;
        self.placeholder = placeholder.into();
        self.query.clear();
        self.cursor = Cursor::default();
        self.preedit.clear();
        self.entries = entries;
        self.active_idx = 0;
        self.scroll = 0;
        self.refilter();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.preedit.clear();
        self.cursor.release();
        self.item_hits.clear();
    }

    pub fn ime_focus(&self) -> usize {
        self.cursor.byte
    }

    pub fn is_composing(&self) -> bool {
        self.open && !self.preedit.is_empty()
    }

    pub fn set_preedit(&mut self, text: String, end: Option<usize>) {
        self.preedit.set(text, end);
    }

    pub fn cancel_preedit(&mut self) {
        self.preedit.clear();
    }

    pub fn commit_preedit(&mut self, text: &str) {
        self.preedit.clear();
        if !text.is_empty() {
            self.insert_str(text);
        }
    }

    pub fn insert_str(&mut self, text: &str) {
        let clean: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
        if !clean.is_empty() {
            self.cursor.insert(&mut self.query, &clean);
            self.refilter();
        }
    }

    pub fn select_all(&mut self) {
        self.cursor.select_all(&self.query);
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.cursor.selected(&self.query)
    }

    pub fn delete_selection(&mut self) -> bool {
        let changed = self
            .cursor
            .key(&mut self.query, NamedKey::Backspace, false, false);
        if changed {
            self.refilter();
        }
        changed
    }

    pub fn restore(&mut self, redo: bool) -> bool {
        let changed = self.cursor.restore(&mut self.query, redo);
        if changed {
            self.refilter();
        }
        changed
    }

    pub fn ime_rect(&self) -> Option<Rect> {
        (self.open && self.cursor.rect.w > 0.0 && self.cursor.rect.h > 0.0)
            .then_some(self.cursor.rect)
    }

    pub fn drag(&mut self, x: f32, renderer: &Renderer) -> bool {
        self.open && self.cursor.drag(&self.query, x, renderer)
    }

    pub fn release(&mut self) {
        self.cursor.release();
    }

    pub fn scroll_wheel(&mut self, dy: f32) -> bool {
        if !self.open || self.filtered.len() <= Self::MAX_VISIBLE {
            return false;
        }
        let max_scroll = self.filtered.len().saturating_sub(Self::MAX_VISIBLE);
        let step = if dy > 0.0 { -1isize } else { 1isize };
        let next = (self.scroll as isize + step).clamp(0, max_scroll as isize) as usize;
        if next != self.scroll {
            self.scroll = next;
            true
        } else {
            false
        }
    }

    pub fn handle_key(&mut self, key: NamedKey, ctrl: bool, shift: bool) -> Option<PaletteAction> {
        if !self.open {
            return None;
        }
        match key {
            NamedKey::Escape => {
                self.close();
                return Some(PaletteAction::Close);
            }
            NamedKey::Enter => {
                if let Some(&entry_idx) = self.filtered.get(self.active_idx) {
                    let choice = self.entries[entry_idx].choice.clone();
                    self.close();
                    return Some(PaletteAction::Run(choice));
                }
                return None;
            }
            NamedKey::ArrowDown => {
                self.step_active(1);
                return None;
            }
            NamedKey::ArrowUp => {
                self.step_active(-1);
                return None;
            }
            NamedKey::Tab => {
                self.step_active(if shift { -1 } else { 1 });
                return None;
            }
            _ => {}
        }
        if self.cursor.key(&mut self.query, key, ctrl, shift) {
            self.refilter();
        }
        None
    }

    pub fn handle_pointer(
        &mut self,
        x: f32,
        y: f32,
        renderer: Option<&Renderer>,
        shift: bool,
    ) -> Option<PaletteAction> {
        if !self.open {
            return None;
        }
        if !self.area.contains(x, y) {
            self.close();
            return Some(PaletteAction::Close);
        }
        if self.input_rect.contains(x, y) {
            self.cursor.click(&self.query, x, renderer, shift);
            return None;
        }
        for (rect, choice) in &self.item_hits {
            if rect.contains(x, y) {
                let choice = choice.clone();
                self.close();
                return Some(PaletteAction::Run(choice));
            }
        }
        None
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.open && self.area.contains(x, y)
    }

    fn step_active(&mut self, delta: isize) {
        let len = self.filtered.len();
        if len == 0 {
            self.active_idx = 0;
            self.scroll = 0;
            return;
        }
        self.active_idx = (self.active_idx as isize + delta).rem_euclid(len as isize) as usize;
        if self.active_idx < self.scroll {
            self.scroll = self.active_idx;
        } else if self.active_idx >= self.scroll + Self::MAX_VISIBLE {
            self.scroll = self.active_idx + 1 - Self::MAX_VISIBLE;
        }
    }

    fn refilter(&mut self) {
        let q = self.query.trim().to_lowercase();
        self.filtered.clear();
        if q.is_empty() {
            self.filtered.extend(0..self.entries.len());
        } else {
            let tokens: Vec<&str> = q.split_whitespace().collect();
            for (idx, entry) in self.entries.iter().enumerate() {
                let hay = format!(
                    "{} {} {}",
                    entry.label.to_lowercase(),
                    entry.keywords.to_lowercase(),
                    entry.hint.to_lowercase()
                );
                if tokens.iter().all(|tok| hay.contains(tok)) {
                    self.filtered.push(idx);
                }
            }
        }
        self.active_idx = 0;
        self.scroll = 0;
    }

    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        window: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        anim_t: f32,
    ) {
        if !self.open && anim_t <= VISIBLE_EPSILON {
            return;
        }
        let t = anim_t.clamp(0.0, 1.0);
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        // 1. Full-window Spotlight dimmed frosted backdrop (spring-ramped blur & scrim).
        paint_modal_backdrop(
            frame,
            window,
            style.dark,
            interface_style,
            0.44,
            0.16,
            8.0,
            t,
        );

        // 2. Centered 20px concentric Spotlight sheet with unified scale + lift + opacity spring.
        let panel_w = 540.0_f32.min((window.w - 32.0).max(260.0));
        let visible_rows = self.filtered.len().clamp(1, Self::MAX_VISIBLE);
        let list_h = Self::LIST_PAD * 2.0
            + visible_rows as f32 * Self::ITEM_H
            + (visible_rows.saturating_sub(1)) as f32 * Self::ITEM_GAP;
        let panel_h = (Self::HEADER_H + list_h).min((window.h - 80.0).max(160.0));
        let panel_x = ((window.w - panel_w) * 0.5).max(16.0);
        let panel_y = (window.h * 0.14).clamp(52.0, 120.0);
        self.area = Rect::new(panel_x, panel_y, panel_w, panel_h);
        let area = self.area;
        let glass = chrome.modal_sheet_glass();
        let placeholder = if self.placeholder.is_empty() {
            tr("搜索命令或动作...", "Search commands or actions...")
        } else {
            self.placeholder.as_str()
        };

        let _ = paint_animated_modal_sheet(frame, window, area, 20.0, glass, 14.0, t, |frame| {
            // 3. Search header (`Icon::Search` + borderless 15px input + bottom hairline).
            let icon_rect = Rect::new(panel_x + 18.0, panel_y + 19.0, 16.0, 16.0);
            paint_icon(frame, Icon::Search, icon_rect, 1.7, chrome.text_muted, area);

            self.input_rect = Rect::new(
                panel_x + 42.0,
                panel_y + 10.0,
                (panel_w - 60.0).max(80.0),
                34.0,
            );
            self.cursor.paint_borderless(
                frame,
                self.input_rect,
                area,
                style,
                &self.query,
                &self.preedit,
                placeholder,
                true,
                15.0,
            );
            frame.rect(
                Rect::new(panel_x, panel_y + Self::HEADER_H - 1.0, panel_w, 1.0),
                chrome.hairline,
            );

            // 4. Concentric 12px command rows.
            self.item_hits.clear();
            let list_top = panel_y + Self::HEADER_H + Self::LIST_PAD;
            let list_clip = Rect::new(
                panel_x,
                panel_y + Self::HEADER_H,
                panel_w,
                (panel_h - Self::HEADER_H).max(0.0),
            );
            if self.filtered.is_empty() {
                let msg = tr("没有匹配的命令", "No matching commands");
                let w = frame.measure(FontKind::Ui, 13.0, msg);
                let m = frame.metrics(FontKind::Ui, 13.0);
                frame.text(
                    FontKind::Ui,
                    13.0,
                    panel_x + (panel_w - w) * 0.5,
                    m.optical_baseline(Rect::new(panel_x, list_top, panel_w, Self::ITEM_H)),
                    msg,
                    chrome.text_muted,
                    list_clip,
                );
                return;
            }

            let end = (self.scroll + Self::MAX_VISIBLE).min(self.filtered.len());
            let label_m = frame.metrics(FontKind::Ui, 13.0);
            let hint_m = frame.metrics(FontKind::Ui, 11.5);
            for (slot, vis_idx) in (self.scroll..end).enumerate() {
                let entry = &self.entries[self.filtered[vis_idx]];
                let row_y = list_top + slot as f32 * (Self::ITEM_H + Self::ITEM_GAP);
                let row_rect = Rect::new(
                    panel_x + Self::LIST_PAD,
                    row_y,
                    panel_w - Self::LIST_PAD * 2.0,
                    Self::ITEM_H,
                );
                let is_active = vis_idx == self.active_idx;
                let is_hov = cursor.is_some_and(|(cx, cy)| row_rect.contains(cx, cy));
                if is_active {
                    frame.rect_clipped(row_rect, chrome.accent, 8.0, list_clip);
                } else if is_hov {
                    frame.rect_clipped(row_rect, chrome.hover_bg, 8.0, list_clip);
                }

                let fg = if is_active {
                    Color::hex(0xffffff)
                } else {
                    chrome.text_primary
                };
                let hint_fg = if is_active {
                    Color::rgba(1.0, 1.0, 1.0, 0.78)
                } else {
                    chrome.text_muted
                };
                let label_y = label_m.optical_baseline(row_rect);
                frame.text(
                    FontKind::Ui,
                    13.0,
                    row_rect.x + 12.0,
                    label_y,
                    &entry.label,
                    fg,
                    row_rect.intersect(list_clip),
                );
                if !entry.hint.is_empty() {
                    let hw = frame.measure(FontKind::Ui, 11.5, &entry.hint);
                    let hint_y = hint_m.optical_baseline(row_rect);
                    frame.text(
                        FontKind::Ui,
                        11.5,
                        row_rect.right() - 12.0 - hw,
                        hint_y,
                        &entry.hint,
                        hint_fg,
                        row_rect.intersect(list_clip),
                    );
                }
                self.item_hits.push((row_rect, entry.choice.clone()));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries() -> Vec<PaletteEntry> {
        vec![
            PaletteEntry {
                label: "切换专注模式".into(),
                hint: "F11".into(),
                keywords: "focus zen 专注".into(),
                choice: PaletteChoice::Command(Command::ToggleFocusMode),
            },
            PaletteEntry {
                label: "切换深色 / 浅色主题".into(),
                hint: "Ctrl+Shift+L".into(),
                keywords: "theme dark light 主题".into(),
                choice: PaletteChoice::Command(Command::ToggleTheme),
            },
            PaletteEntry {
                label: "查找与替换".into(),
                hint: "Ctrl+F".into(),
                keywords: "find replace search 查找".into(),
                choice: PaletteChoice::Command(Command::Find),
            },
        ]
    }

    #[test]
    fn palette_filters_chinese_and_english_queries_and_executes_active() {
        let mut p = CommandPalette::default();
        p.open("搜索命令...", sample_entries());
        assert_eq!(p.filtered.len(), 3);

        p.insert_str("focus");
        assert_eq!(p.filtered.len(), 1);
        assert_eq!(
            p.handle_key(NamedKey::Enter, false, false),
            Some(PaletteAction::Run(PaletteChoice::Command(
                Command::ToggleFocusMode
            )))
        );
        assert!(!p.is_open());

        p.open("搜索命令...", sample_entries());
        p.commit_preedit("查找");
        assert_eq!(p.filtered.len(), 1);
        assert_eq!(
            p.handle_key(NamedKey::Enter, false, false),
            Some(PaletteAction::Run(PaletteChoice::Command(Command::Find)))
        );
    }

    #[test]
    fn palette_wraps_navigation_and_closes_on_escape() {
        let mut p = CommandPalette::default();
        p.open("搜索命令...", sample_entries());
        p.handle_key(NamedKey::ArrowUp, false, false);
        assert_eq!(p.active_idx, 2);
        p.handle_key(NamedKey::ArrowDown, false, false);
        assert_eq!(p.active_idx, 0);
        assert_eq!(
            p.handle_key(NamedKey::Escape, false, false),
            Some(PaletteAction::Close)
        );
        assert!(!p.is_open());
    }
}
