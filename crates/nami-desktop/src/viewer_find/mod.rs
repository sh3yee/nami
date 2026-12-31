//! Native floating Find & Replace bar for the Windows Markdown editor host.

use super::viewer_anim::{VISIBLE_EPSILON, paint_animated_popover_sheet};
use super::viewer_field::{Cursor, Preedit};
use super::viewer_storage::tr;
use lume_cpui::{LucideIcon, paint_lucide_icon};
use lume_markdown_renderer::{
    Color, FontKind, Frame, InterfaceStyle, LumeChrome, MarkdownStyle, Rect, SearchOptions,
};
use winit::keyboard::NamedKey;

/// Which input field in the find bar currently owns keyboard & IME focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FocusField {
    /// Focus belongs to the document canvas (bar may still be visible).
    #[default]
    None,
    /// The search query input box.
    Query,
    /// The replacement text input box.
    Replace,
}

/// Action emitted by clicking a control or pressing a shortcut in the find bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FindAction {
    QueryChanged,
    ToggleReplace,
    ToggleCase,
    ToggleWholeWord,
    Prev,
    Next,
    ReplaceOne,
    ReplaceAll,
    Close,
}

struct Button {
    rect: Rect,
    action: FindAction,
    icon: LucideIcon,
    icon_size: f32,
    radius: f32,
    active: bool,
    disabled: bool,
}

/// State and layout cache for the floating Find & Replace overlay.
#[derive(Default)]
pub(super) struct FindBar {
    open: bool,
    show_replace: bool,
    focus: FocusField,
    query: String,
    query_caret: Cursor,
    replace: String,
    replace_caret: Cursor,
    preedit: Preedit,
    options: SearchOptions,
    area: Rect,
    query_field_rect: Rect,
    query_rect: Rect,
    replace_field_rect: Rect,
    replace_rect: Rect,
    buttons: Vec<Button>,
}

impl FindBar {
    const MAX_WIDTH: f32 = 304.0;
    const EDGE: f32 = 12.0;
    const PAD: f32 = 5.0;
    const ROW_H: f32 = 28.0;
    const ROW_GAP: f32 = 4.0;
    const BTN_SIZE: f32 = 24.0;
    const OPT_W: f32 = 20.0;
    const OPT_H: f32 = 22.0;

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn ime_focus(&self) -> (FocusField, usize) {
        (
            self.focus,
            match self.focus {
                FocusField::Query => self.query_caret.byte,
                FocusField::Replace => self.replace_caret.byte,
                FocusField::None => 0,
            },
        )
    }

    pub fn has_focus(&self) -> bool {
        self.open && self.focus != FocusField::None
    }

    pub fn is_composing(&self) -> bool {
        self.has_focus() && !self.preedit.is_empty()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn replace_text(&self) -> &str {
        &self.replace
    }

    pub fn options(&self) -> SearchOptions {
        self.options
    }

    fn seed_query(&mut self, seed: Option<&str>) {
        let Some(seed) = seed.filter(|text| !text.is_empty() && !text.contains(['\r', '\n']))
        else {
            return;
        };
        if self.query != seed {
            self.query = seed.to_owned();
            self.query_caret = Cursor::at_end(&self.query);
        }
    }

    pub fn open_find(&mut self, seed: Option<&str>) {
        self.open = true;
        self.focus = FocusField::Query;
        self.preedit.clear();
        self.seed_query(seed);
        self.query_caret.move_to_end(&self.query);
    }

    pub fn open_replace(&mut self, seed: Option<&str>) {
        self.open = true;
        self.show_replace = true;
        self.preedit.clear();
        self.seed_query(seed);
        self.focus = if self.query.is_empty() {
            FocusField::Query
        } else {
            FocusField::Replace
        };
        self.replace_caret.move_to_end(&self.replace);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.focus = FocusField::None;
        self.preedit.clear();
        self.area = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.buttons.clear();
    }

    pub fn unfocus(&mut self) {
        self.focus = FocusField::None;
        self.preedit.clear();
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.open && self.area.contains(x, y)
    }

    pub fn set_preedit(&mut self, text: String, end: Option<usize>) {
        if self.has_focus() {
            self.preedit.set(text, end);
        }
    }

    pub fn commit_preedit(&mut self, text: &str) -> Option<FindAction> {
        self.preedit.clear();
        if !text.is_empty() {
            self.insert_str(text)
        } else {
            None
        }
    }

    pub fn cancel_preedit(&mut self) {
        self.preedit.clear();
    }

    pub fn insert_str(&mut self, text: &str) -> Option<FindAction> {
        let clean = text.replace(['\r', '\n'], "");
        if clean.is_empty() {
            return None;
        }
        match self.focus {
            FocusField::Query => {
                self.query_caret.insert(&mut self.query, &clean);
                Some(FindAction::QueryChanged)
            }
            FocusField::Replace => {
                self.replace_caret.insert(&mut self.replace, &clean);
                None
            }
            FocusField::None => None,
        }
    }

    pub fn handle_pointer(
        &mut self,
        x: f32,
        y: f32,
        renderer: Option<&lume_markdown_renderer::Renderer>,
        extend: bool,
    ) -> Option<FindAction> {
        if !self.contains(x, y) {
            return None;
        }
        // Check icon buttons first so option toggles nested inside the search field take priority.
        for button in &self.buttons {
            if button.rect.contains(x, y) {
                if button.disabled {
                    return None;
                }
                let action = button.action;
                match action {
                    FindAction::ToggleReplace => {
                        self.show_replace = !self.show_replace;
                        if self.show_replace && self.focus == FocusField::None {
                            self.focus = FocusField::Replace;
                        } else if !self.show_replace && self.focus == FocusField::Replace {
                            self.focus = FocusField::Query;
                        }
                    }
                    FindAction::ToggleCase => {
                        self.options.case_sensitive = !self.options.case_sensitive;
                    }
                    FindAction::ToggleWholeWord => {
                        self.options.whole_word = !self.options.whole_word;
                    }
                    _ => {}
                }
                return Some(action);
            }
        }
        if self.query_field_rect.contains(x, y) || self.query_rect.contains(x, y) {
            self.focus = FocusField::Query;
            self.query_caret.click(&self.query, x, renderer, extend);
            self.preedit.clear();
            return None;
        }
        if self.show_replace
            && (self.replace_field_rect.contains(x, y) || self.replace_rect.contains(x, y))
        {
            self.focus = FocusField::Replace;
            self.replace_caret.click(&self.replace, x, renderer, extend);
            self.preedit.clear();
            return None;
        }
        None
    }

    pub fn handle_key(
        &mut self,
        key: NamedKey,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> Option<FindAction> {
        if !self.has_focus() {
            return None;
        }
        match key {
            NamedKey::Space if !ctrl => self.insert_str(" "),
            NamedKey::Escape => Some(FindAction::Close),
            NamedKey::Enter => match self.focus {
                FocusField::Query => Some(if shift {
                    FindAction::Prev
                } else {
                    FindAction::Next
                }),
                FocusField::Replace => Some(if ctrl && alt {
                    FindAction::ReplaceAll
                } else {
                    FindAction::ReplaceOne
                }),
                FocusField::None => None,
            },
            NamedKey::Tab => {
                if !self.show_replace {
                    self.show_replace = true;
                    self.focus = FocusField::Replace;
                } else {
                    self.focus = match self.focus {
                        FocusField::Query => FocusField::Replace,
                        FocusField::Replace => FocusField::Query,
                        FocusField::None => FocusField::Query,
                    };
                }
                self.preedit.clear();
                None
            }
            _ => match self.focus {
                FocusField::Query => self
                    .query_caret
                    .key(&mut self.query, key, ctrl, shift)
                    .then_some(FindAction::QueryChanged),
                FocusField::Replace => {
                    self.replace_caret.key(&mut self.replace, key, ctrl, shift);
                    None
                }
                FocusField::None => None,
            },
        }
    }

    pub fn drag(&mut self, x: f32, renderer: &lume_markdown_renderer::Renderer) -> bool {
        match self.focus {
            FocusField::Query => self.query_caret.drag(&self.query, x, renderer),
            FocusField::Replace => self.replace_caret.drag(&self.replace, x, renderer),
            FocusField::None => false,
        }
    }

    pub fn release(&mut self) {
        self.query_caret.release();
        self.replace_caret.release();
    }

    pub fn restore(&mut self, redo: bool) -> Option<FindAction> {
        match self.focus {
            FocusField::Query => self
                .query_caret
                .restore(&mut self.query, redo)
                .then_some(FindAction::QueryChanged),
            FocusField::Replace => {
                self.replace_caret.restore(&mut self.replace, redo);
                None
            }
            FocusField::None => None,
        }
    }

    pub fn select_all(&mut self) {
        match self.focus {
            FocusField::Query => self.query_caret.select_all(&self.query),
            FocusField::Replace => self.replace_caret.select_all(&self.replace),
            FocusField::None => {}
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        match self.focus {
            FocusField::Query => self.query_caret.selected(&self.query),
            FocusField::Replace => self.replace_caret.selected(&self.replace),
            FocusField::None => None,
        }
    }

    pub fn ime_rect(&self) -> Option<Rect> {
        let rect = match self.focus {
            FocusField::Query => self.query_caret.rect,
            FocusField::Replace => self.replace_caret.rect,
            FocusField::None => return None,
        };
        (rect.w > 0.0 && rect.h > 0.0).then_some(rect)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        match_count: usize,
        active_match: Option<usize>,
        anim_t: f32,
    ) {
        let t = anim_t.clamp(0.0, 1.0);
        if !self.open && t <= VISIBLE_EPSILON {
            return;
        }
        let width = Self::MAX_WIDTH.min(viewport.w - Self::EDGE * 2.0);
        if width < 210.0 {
            return;
        }
        let rows = if self.show_replace { 2 } else { 1 };
        let height = Self::PAD * 2.0
            + rows as f32 * Self::ROW_H
            + if rows > 1 { Self::ROW_GAP } else { 0.0 };
        let x = (viewport.right() - width - Self::EDGE).max(Self::EDGE);
        let y = viewport.y + Self::EDGE;
        let area = Rect::new(x, y, width, height);
        self.area = area;
        self.buttons.clear();

        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        let pivot = (area.x + area.w * 0.5, area.y);
        let _ = paint_animated_popover_sheet(
            frame,
            viewport,
            area,
            10.0,
            chrome.floating_control_glass(),
            pivot,
            -8.0,
            t,
            |frame| {
                self.paint_inner(
                    frame,
                    viewport,
                    style,
                    chrome,
                    cursor,
                    match_count,
                    active_match,
                    x,
                    y,
                    width,
                );
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_inner(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        style: MarkdownStyle,
        chrome: LumeChrome,
        cursor: Option<(f32, f32)>,
        match_count: usize,
        active_match: Option<usize>,
        x: f32,
        y: f32,
        width: f32,
    ) {
        let btn_off_y = (Self::ROW_H - Self::BTN_SIZE) * 0.5;
        let opt_off_y = (Self::ROW_H - Self::OPT_H) * 0.5;
        let no_matches = match_count == 0;

        // Row 1: [ Chevron ] [ Find input + count + CaseSensitive + WholeWord ] [ Up ] [ Down ] [ X ]
        let r1_y = y + Self::PAD;
        let toggle_rect = Rect::new(x + Self::PAD, r1_y + btn_off_y, 22.0, Self::BTN_SIZE);
        self.buttons.push(Button {
            rect: toggle_rect,
            action: FindAction::ToggleReplace,
            icon: if self.show_replace {
                LucideIcon::ChevronDown
            } else {
                LucideIcon::ChevronRight
            },
            icon_size: 14.0,
            radius: 6.0,
            active: false,
            disabled: false,
        });

        let right_edge = x + width - Self::PAD;
        let close_rect = Rect::new(
            right_edge - Self::BTN_SIZE,
            r1_y + btn_off_y,
            Self::BTN_SIZE,
            Self::BTN_SIZE,
        );
        let next_rect = Rect::new(
            close_rect.x - 2.0 - Self::BTN_SIZE,
            r1_y + btn_off_y,
            Self::BTN_SIZE,
            Self::BTN_SIZE,
        );
        let prev_rect = Rect::new(
            next_rect.x - 2.0 - Self::BTN_SIZE,
            r1_y + btn_off_y,
            Self::BTN_SIZE,
            Self::BTN_SIZE,
        );

        let field_x = toggle_rect.right() + 3.0;
        let field_w = (prev_rect.x - 4.0 - field_x).max(96.0);
        let query_field = Rect::new(field_x, r1_y, field_w, Self::ROW_H);
        self.query_field_rect = query_field;

        // Nested option icon toggles on the right side of the search input field.
        let word_rect = Rect::new(
            query_field.right() - 3.0 - Self::OPT_W,
            r1_y + opt_off_y,
            Self::OPT_W,
            Self::OPT_H,
        );
        let case_rect = Rect::new(
            word_rect.x - 1.0 - Self::OPT_W,
            r1_y + opt_off_y,
            Self::OPT_W,
            Self::OPT_H,
        );

        let count_text = if self.query.is_empty() {
            String::new()
        } else if match_count == 0 {
            "0/0".to_owned()
        } else {
            format!("{}/{}", active_match.map_or(1, |i| i + 1), match_count)
        };
        let count_size = 11.0;
        let count_w = if count_text.is_empty() {
            0.0
        } else {
            frame.measure(FontKind::Ui, count_size, &count_text) + 6.0
        };

        let text_x = query_field.x + 5.0;
        let text_w = (case_rect.x - 2.0 - count_w - text_x).max(40.0);
        self.query_rect = Rect::new(text_x, r1_y, text_w, Self::ROW_H);

        self.buttons.push(Button {
            rect: case_rect,
            action: FindAction::ToggleCase,
            icon: LucideIcon::CaseSensitive,
            icon_size: 14.5,
            radius: 4.5,
            active: self.options.case_sensitive,
            disabled: false,
        });
        self.buttons.push(Button {
            rect: word_rect,
            action: FindAction::ToggleWholeWord,
            icon: LucideIcon::WholeWord,
            icon_size: 14.5,
            radius: 4.5,
            active: self.options.whole_word,
            disabled: false,
        });
        self.buttons.push(Button {
            rect: prev_rect,
            action: FindAction::Prev,
            icon: LucideIcon::ChevronUp,
            icon_size: 14.0,
            radius: 6.0,
            active: false,
            disabled: no_matches,
        });
        self.buttons.push(Button {
            rect: next_rect,
            action: FindAction::Next,
            icon: LucideIcon::ChevronDown,
            icon_size: 14.0,
            radius: 6.0,
            active: false,
            disabled: no_matches,
        });
        self.buttons.push(Button {
            rect: close_rect,
            action: FindAction::Close,
            icon: LucideIcon::X,
            icon_size: 14.0,
            radius: 6.0,
            active: false,
            disabled: false,
        });

        paint_input_shell(
            frame,
            query_field,
            viewport,
            style,
            chrome,
            self.focus == FocusField::Query,
        );
        self.query_caret.paint_borderless(
            frame,
            self.query_rect,
            viewport,
            style,
            &self.query,
            &self.preedit,
            tr("查找", "Find"),
            self.focus == FocusField::Query,
            12.5,
        );

        if !count_text.is_empty() {
            let count_color = if match_count == 0 {
                Color::hex(if style.dark { 0xff6b6b } else { 0xd6336c })
            } else {
                chrome.text_muted
            };
            let metrics = frame.metrics(FontKind::Ui, count_size);
            let count_x = case_rect.x - count_w + 2.0;
            let baseline = metrics.optical_baseline(query_field);
            frame.text(
                FontKind::Ui,
                count_size,
                count_x,
                baseline,
                &count_text,
                count_color,
                query_field.intersect(viewport),
            );
        }

        // Row 2: aligned replace input + Lucide Replace / ReplaceAll icon buttons.
        if self.show_replace {
            let r2_y = r1_y + Self::ROW_H + Self::ROW_GAP;
            let all_rect = Rect::new(
                right_edge - Self::BTN_SIZE,
                r2_y + btn_off_y,
                Self::BTN_SIZE,
                Self::BTN_SIZE,
            );
            let one_rect = Rect::new(
                all_rect.x - 2.0 - Self::BTN_SIZE,
                r2_y + btn_off_y,
                Self::BTN_SIZE,
                Self::BTN_SIZE,
            );
            let rep_field_w = (one_rect.x - 4.0 - field_x).max(96.0);
            let rep_field = Rect::new(field_x, r2_y, rep_field_w, Self::ROW_H);
            self.replace_field_rect = rep_field;
            self.replace_rect = Rect::new(
                rep_field.x + 5.0,
                r2_y,
                (rep_field.w - 10.0).max(40.0),
                Self::ROW_H,
            );

            self.buttons.push(Button {
                rect: one_rect,
                action: FindAction::ReplaceOne,
                icon: LucideIcon::Replace,
                icon_size: 14.0,
                radius: 6.0,
                active: false,
                disabled: no_matches,
            });
            self.buttons.push(Button {
                rect: all_rect,
                action: FindAction::ReplaceAll,
                icon: LucideIcon::ReplaceAll,
                icon_size: 14.0,
                radius: 6.0,
                active: false,
                disabled: no_matches,
            });

            paint_input_shell(
                frame,
                rep_field,
                viewport,
                style,
                chrome,
                self.focus == FocusField::Replace,
            );
            self.replace_caret.paint_borderless(
                frame,
                self.replace_rect,
                viewport,
                style,
                &self.replace,
                &self.preedit,
                tr("替换", "Replace"),
                self.focus == FocusField::Replace,
                12.5,
            );
        } else {
            self.replace_field_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
            self.replace_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        }

        // Paint crisp Lucide icon buttons.
        for btn in &self.buttons {
            let hovered = !btn.disabled && cursor.is_some_and(|(cx, cy)| btn.rect.contains(cx, cy));
            if btn.active {
                frame.rect_clipped(btn.rect, style.accent.alpha(0.18), btn.radius, viewport);
            } else if hovered {
                frame.rect_clipped(btn.rect, chrome.hover_bg, btn.radius, viewport);
            }
            let color = if btn.disabled {
                chrome.text_muted.alpha(0.42)
            } else if btn.active {
                style.accent
            } else if hovered {
                chrome.text_primary
            } else {
                chrome.text_secondary
            };
            let icon_rect = Rect::new(
                btn.rect.x + (btn.rect.w - btn.icon_size) * 0.5,
                btn.rect.y + (btn.rect.h - btn.icon_size) * 0.5,
                btn.icon_size,
                btn.icon_size,
            );
            paint_lucide_icon(
                frame,
                btn.icon,
                icon_rect,
                color,
                btn.rect.intersect(viewport),
            );
        }
    }
}

fn paint_input_shell(
    frame: &mut Frame<'_>,
    rect: Rect,
    clip: Rect,
    style: MarkdownStyle,
    chrome: LumeChrome,
    focused: bool,
) {
    let bg = if style.dark {
        if focused {
            Color::hex(0x16161a)
        } else {
            Color::rgba(0.07, 0.07, 0.09, 0.68)
        }
    } else if focused {
        Color::hex(0xffffff)
    } else {
        Color::rgba(1.0, 1.0, 1.0, 0.72)
    };
    let border = if focused {
        style.accent.alpha(0.85)
    } else {
        chrome.hairline
    };
    frame.rect_clipped(rect, border, 7.0, clip);
    frame.rect_clipped(rect.inset(1.0, 1.0), bg, 6.0, clip);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_bar_stays_compact_and_uses_lucide_controls() {
        let mut bar = FindBar::default();
        bar.open_replace(Some("Lume"));
        let mut renderer = lume_markdown_renderer::Renderer::offscreen(
            900.0,
            300.0,
            2.0,
            Color::hex(0xffffff),
            None,
            None,
        )
        .unwrap();
        let style = MarkdownStyle::lume_light();
        renderer.draw(|frame| {
            bar.paint(
                frame,
                frame.bounds(),
                style,
                InterfaceStyle::LiquidGlass,
                None,
                3,
                Some(0),
                1.0,
            );
        });
        assert!(
            bar.area.w <= 304.0 && bar.area.w >= 260.0,
            "width={}",
            bar.area.w
        );
        assert_eq!(bar.buttons.len(), 8);
    }
}
