//! Single-line editing shared by search, replacement and object properties.
use lume_core::movement::grapheme_indices;
use lume_markdown_renderer::{Color, FontKind, Frame, MarkdownStyle, Rect, Renderer};
use std::collections::VecDeque;
use winit::keyboard::NamedKey;

const SIZE: f32 = 12.5;

#[derive(Default)]
pub(super) struct Preedit {
    text: String,
    cursor: Option<usize>,
}

impl Preedit {
    pub fn set(&mut self, text: String, end: Option<usize>) {
        self.cursor = end.map(|at| {
            (0..=at.min(text.len()))
                .rev()
                .find(|&i| text.is_char_boundary(i))
                .unwrap_or(0)
        });
        self.text = text;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = None;
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

// A field keeps only the replaced slices, never a copy of the whole document.
const HISTORY_BYTES: usize = 256 * 1024;
const HISTORY_STEPS: usize = 100;

struct Change {
    start: usize,
    removed: String,
    inserted: String,
    anchor: usize,
    head: usize,
}

impl Change {
    fn bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

#[derive(Default)]
struct History {
    changes: VecDeque<Change>,
    applied: usize,
    bytes: usize,
}

impl History {
    fn record(&mut self, change: Change) {
        while self.changes.len() > self.applied {
            self.bytes -= self.changes.pop_back().unwrap().bytes();
        }
        self.bytes += change.bytes();
        self.changes.push_back(change);
        while self.changes.len() > HISTORY_STEPS || self.bytes > HISTORY_BYTES {
            self.bytes -= self.changes.pop_front().unwrap().bytes();
        }
        self.applied = self.changes.len();
    }
}

#[derive(Default)]
pub(super) struct Cursor {
    history: History,
    dragging: bool,
    scroll: f32,
    // UTF-8 offset at an extended grapheme boundary.
    pub byte: usize,
    anchor: usize,
    pub rect: Rect,
    origin: f32,
    composition: Option<(f32, f32)>,
}

fn after(text: &str, byte: usize) -> usize {
    grapheme_indices(&text[byte..])
        .next()
        .map_or(byte, |(_, g)| byte + g.len())
}

fn before(text: &str, byte: usize) -> usize {
    grapheme_indices(&text[..byte])
        .last()
        .map_or(0, |(at, _)| at)
}

// Inserting a joiner or deleting a separator can merge the surrounding clusters.
fn snap_forward(text: &str, byte: usize) -> usize {
    if byte == 0 || byte == text.len() {
        return byte;
    }
    grapheme_indices(text)
        .map(|(at, _)| at)
        .find(|&at| at >= byte)
        .unwrap_or(text.len())
}

fn hit(text: &str, mut x: f32, mut measure: impl FnMut(&str) -> f32) -> usize {
    for (at, cluster) in grapheme_indices(text) {
        let w = measure(cluster);
        if x < w * 0.5 {
            return at;
        }
        x -= w;
    }
    text.len()
}

impl Cursor {
    pub fn at_end(text: &str) -> Self {
        Self {
            byte: text.len(),
            anchor: text.len(),
            ..Self::default()
        }
    }

    pub fn move_to_end(&mut self, text: &str) {
        self.byte = text.len();
        self.anchor = self.byte;
        self.release();
    }

    pub fn click(&mut self, text: &str, x: f32, renderer: Option<&Renderer>, extend: bool) {
        let Some(renderer) = renderer else { return };
        let mut offset = x - self.origin;
        if let Some((start, width)) = self.composition {
            offset -= (offset - start).clamp(0.0, width);
        }
        self.byte = hit(text, offset, |g| renderer.measure(FontKind::Ui, SIZE, g));
        if !extend {
            self.anchor = self.byte;
        }
        self.dragging = true;
    }

    pub fn drag(&mut self, text: &str, x: f32, renderer: &Renderer) -> bool {
        if !self.dragging {
            return false;
        }
        self.byte = hit(text, x - self.origin, |g| {
            renderer.measure(FontKind::Ui, SIZE, g)
        });
        true
    }

    pub fn release(&mut self) {
        self.dragging = false;
    }

    pub fn restore(&mut self, text: &mut String, redo: bool) -> bool {
        let history = &mut self.history;
        if redo {
            let Some(change) = history.changes.get(history.applied) else {
                return false;
            };
            text.replace_range(
                change.start..change.start + change.removed.len(),
                &change.inserted,
            );
            self.byte = snap_forward(text, change.start + change.inserted.len());
            self.anchor = self.byte;
            history.applied += 1;
        } else {
            if history.applied == 0 {
                return false;
            }
            history.applied -= 1;
            let change = &history.changes[history.applied];
            text.replace_range(
                change.start..change.start + change.inserted.len(),
                &change.removed,
            );
            self.byte = change.head;
            self.anchor = change.anchor;
        }
        self.release();
        true
    }

    fn range(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.byte)..self.anchor.max(self.byte)
    }

    pub fn selected<'a>(&self, text: &'a str) -> Option<&'a str> {
        let range = self.range();
        (!range.is_empty()).then(|| &text[range])
    }

    pub fn select_all(&mut self, text: &str) {
        self.anchor = 0;
        self.byte = text.len();
    }

    pub fn insert(&mut self, text: &mut String, extra: &str) {
        self.replace(text, self.range(), extra);
    }

    fn replace(&mut self, text: &mut String, range: std::ops::Range<usize>, extra: &str) {
        self.release();
        if &text[range.clone()] != extra {
            if range.len() + extra.len() > HISTORY_BYTES {
                // Do not retain or replay changes across an oversized paste.
                self.history = History::default();
            } else {
                self.history.record(Change {
                    start: range.start,
                    removed: text[range.clone()].to_owned(),
                    inserted: extra.to_owned(),
                    anchor: self.anchor,
                    head: self.byte,
                });
            }
        }
        let end = range.start + extra.len();
        text.replace_range(range, extra);
        self.byte = snap_forward(text, end);
        self.anchor = self.byte;
    }

    /// Returns true only when the value changed, so navigation never reruns search.
    pub fn key(&mut self, text: &mut String, key: NamedKey, ctrl: bool, shift: bool) -> bool {
        let at = self.byte;
        let range = self.range();
        match key {
            NamedKey::Backspace | NamedKey::Delete => {
                let deletion = if !range.is_empty() {
                    range
                } else {
                    match key {
                        NamedKey::Backspace if ctrl => 0..at,
                        NamedKey::Backspace => before(text, at)..at,
                        _ => at..after(text, at),
                    }
                };
                if deletion.is_empty() {
                    return false;
                }
                self.replace(text, deletion, "");
                return true;
            }
            NamedKey::ArrowLeft if !shift && !range.is_empty() => self.byte = range.start,
            NamedKey::ArrowRight if !shift && !range.is_empty() => self.byte = range.end,
            NamedKey::ArrowLeft => self.byte = before(text, at),
            NamedKey::ArrowRight => self.byte = after(text, at),
            NamedKey::Home => self.byte = 0,
            NamedKey::End => self.byte = text.len(),
            _ => return false,
        }
        if !shift {
            self.anchor = self.byte;
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        rect: Rect,
        clip: Rect,
        style: MarkdownStyle,
        value: &str,
        composition: &Preedit,
        placeholder: &str,
        focused: bool,
        padding: f32,
    ) {
        let bg = if style.dark {
            Color::hex(0x141416)
        } else {
            Color::hex(0xf6f6f8)
        };
        let border = if focused {
            style.accent.alpha(0.85)
        } else {
            style.foreground.alpha(if style.dark { 0.16 } else { 0.14 })
        };
        frame.rect_clipped(rect, border, 6.0, clip);
        frame.rect_clipped(rect.inset(1.0, 1.0), bg, 5.0, clip);
        self.paint_inner(
            frame,
            rect,
            clip,
            style,
            value,
            composition,
            placeholder,
            focused,
            padding,
            SIZE,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint_borderless(
        &mut self,
        frame: &mut Frame<'_>,
        rect: Rect,
        clip: Rect,
        style: MarkdownStyle,
        value: &str,
        composition: &Preedit,
        placeholder: &str,
        focused: bool,
        size: f32,
    ) {
        self.paint_inner(
            frame,
            rect,
            clip,
            style,
            value,
            composition,
            placeholder,
            focused,
            2.0,
            size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_inner(
        &mut self,
        frame: &mut Frame<'_>,
        rect: Rect,
        clip: Rect,
        style: MarkdownStyle,
        value: &str,
        composition: &Preedit,
        placeholder: &str,
        focused: bool,
        padding: f32,
        size: f32,
    ) {
        let inner = rect.inset(padding, 2.0).intersect(clip);
        let metrics = frame.metrics(FontKind::Ui, size);
        let baseline = metrics.optical_baseline(rect);

        let preedit = if focused {
            composition.text.as_str()
        } else {
            ""
        };
        let range = self.range();
        let (left, right) = if preedit.is_empty() {
            value.split_at(self.byte)
        } else {
            (&value[..range.start], &value[range.end..])
        };
        let before = frame.measure(FontKind::Ui, size, left);
        let width = frame.measure(FontKind::Ui, size, preedit);
        self.composition = (!preedit.is_empty()).then_some((before, width));
        let advance = before
            + match composition.cursor {
                Some(at) if at < preedit.len() => frame.measure(FontKind::Ui, size, &preedit[..at]),
                _ => width,
            };
        // Keep the visible origin stable when dragging back through a long field.
        let visible = (inner.w - 4.0).max(0.0);
        self.scroll = self.scroll.clamp((advance - visible).max(0.0), advance);
        if self.scroll > 0.0 {
            let total = before + width + frame.measure(FontKind::Ui, size, right);
            self.scroll = self.scroll.min((total - visible).max(0.0));
        }
        self.origin = inner.x - self.scroll;
        self.rect = Rect::new(self.origin + advance, rect.y + 5.0, 1.25, rect.h - 10.0);
        if focused && preedit.is_empty() && !range.is_empty() {
            let anchor_x = self.origin + frame.measure(FontKind::Ui, size, &value[..self.anchor]);
            frame.rect_clipped(
                Rect::new(
                    self.rect.x.min(anchor_x),
                    self.rect.y,
                    (anchor_x - self.rect.x).abs(),
                    self.rect.h,
                ),
                style.accent.alpha(0.24),
                1.5,
                inner,
            );
        }
        let composed;
        let (display, color) = if !preedit.is_empty() {
            composed = format!("{left}{preedit}{right}");
            (composed.as_str(), style.foreground)
        } else if value.is_empty() {
            (placeholder, style.muted.alpha(0.65))
        } else {
            (value, style.foreground)
        };
        frame.text(
            FontKind::Ui,
            size,
            self.origin,
            baseline,
            display,
            color,
            inner,
        );
        if !preedit.is_empty() {
            frame.rect_clipped(
                Rect::new(self.origin + before, rect.bottom() - 4.0, width, 1.25),
                style.accent,
                0.0,
                inner,
            );
        }
        if focused && (preedit.is_empty() || composition.cursor.is_some()) {
            frame.rect_clipped(self.rect, style.foreground, 0.0, inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        viewer_find::{FindAction, FindBar},
        viewer_objects::ObjectModal,
    };

    #[test]
    fn selection_and_delete_keep_clusters_whole() {
        for cluster in [
            "中",
            "e\u{301}",
            "\u{1f44d}\u{1f3fd}",
            "\u{1f469}\u{200d}\u{1f4bb}",
            "\u{1f1e8}\u{1f1f3}",
        ] {
            let mut text = format!("甲{cluster}乙");
            let mut cursor = Cursor::at_end(&text);
            cursor.key(&mut text, NamedKey::ArrowLeft, false, false);
            cursor.key(&mut text, NamedKey::ArrowLeft, false, true);
            assert_eq!(cursor.selected(&text), Some(cluster));
            cursor.key(&mut text, NamedKey::ArrowLeft, false, false);
            assert_eq!(cursor.byte, "甲".len());
            cursor.key(&mut text, NamedKey::Delete, false, false);
            assert_eq!(text, "甲乙");
            cursor.insert(&mut text, cluster);
            cursor.key(&mut text, NamedKey::Backspace, false, false);
            assert_eq!(text, "甲乙");
        }
    }

    #[test]
    fn hit_and_joined_insertion_stay_on_boundaries() {
        let mut text = String::from("\u{1f469}\u{1f4bb}");
        assert_eq!(hit(&text, 4.0, |_| 10.0), 0);
        assert_eq!(hit(&text, 12.0, |_| 10.0), 4);
        assert_eq!(hit(&text, 21.0, |_| 10.0), text.len());
        let mut cursor = Cursor::default();
        cursor.key(&mut text, NamedKey::ArrowRight, false, false);
        cursor.insert(&mut text, "\u{200d}");
        assert_eq!(cursor.byte, text.len());
        cursor.key(&mut text, NamedKey::Backspace, false, false);
        assert!(text.is_empty());
    }

    #[test]
    fn find_and_replace_change_only_on_commit() {
        let mut bar = FindBar::default();
        bar.open_find(Some("原文"));
        bar.select_all();
        bar.set_preedit("ni".into(), Some(1));
        bar.cancel_preedit();
        assert_eq!(bar.selected_text(), Some("原文"));
        assert_eq!(bar.query(), "原文");
        assert!(matches!(
            bar.commit_preedit("你"),
            Some(FindAction::QueryChanged)
        ));
        assert_eq!(bar.query(), "你");
        bar.open_replace(None);
        bar.insert_str("旧词");
        bar.select_all();
        assert_eq!(bar.selected_text(), Some("旧词"));
        assert!(bar.commit_preedit("新词").is_none());
        assert_eq!(bar.replace_text(), "新词");
        assert_eq!(bar.query(), "你");
    }

    #[test]
    fn modal_supports_reverse_selection_and_spaces() {
        let mut modal = ObjectModal::default();
        modal.open_rename_path(std::path::PathBuf::from("a.md"), "甲乙".into());
        modal.handle_key(NamedKey::ArrowLeft, false, true);
        assert_eq!(modal.selected_text(), Some("乙"));
        modal.handle_key(NamedKey::Space, false, false);
        modal.commit_preedit("中");
        modal.select_all();
        assert_eq!(modal.selected_text(), Some("甲 中"));
        modal.handle_key(NamedKey::Delete, false, false);
        modal.select_all();
        assert_eq!(modal.selected_text(), None);
    }

    #[test]
    fn reverse_drag_restore_and_release_keep_graphemes_and_direction() {
        let renderer =
            Renderer::offscreen(400.0, 100.0, 1.0, Color::hex(0xffffff), None, None).unwrap();
        let mut text = "甲e\u{301}乙".to_owned();
        let mut c = Cursor::default();
        let x = |s: &str| renderer.measure(FontKind::Ui, SIZE, s);
        c.click(&text, x("甲") + x("e\u{301}"), Some(&renderer), false);
        assert!(c.drag(&text, x("甲"), &renderer));
        c.release();
        assert!(!c.drag(&text, 0.0, &renderer));
        assert_eq!(c.selected(&text), Some("e\u{301}"));
        c.insert(&mut text, "中文");
        assert_eq!(text, "甲中文乙");
        assert!(c.restore(&mut text, false));
        assert_eq!(c.selected(&text), Some("e\u{301}"));
        assert!(c.anchor > c.byte);
        assert!(c.restore(&mut text, true));
        assert_eq!(text, "甲中文乙");
        assert_eq!(c.byte, "甲中文".len());
        assert!(c.restore(&mut text, false));
        c.insert(&mut text, "新");
        assert!(!c.restore(&mut text, true));
        assert_eq!(text, "甲新乙");
        c.click(&text, 0.0, Some(&renderer), true);
        assert_eq!(c.selected(&text), Some("甲新"));
    }

    #[test]
    fn query_replacement_and_modal_have_independent_history() {
        let mut bar = FindBar::default();
        bar.open_find(Some("查找"));
        bar.select_all();
        bar.set_preedit("xin".into(), Some(3));
        bar.cancel_preedit();
        assert!(bar.restore(false).is_none());
        bar.commit_preedit("新");
        bar.open_replace(None);
        bar.insert_str("替换");
        assert!(bar.restore(false).is_none());
        assert_eq!(bar.replace_text(), "");
        assert_eq!(bar.query(), "新");
        bar.handle_key(NamedKey::Tab, false, false, false);
        assert!(matches!(bar.restore(false), Some(FindAction::QueryChanged)));
        assert_eq!(bar.selected_text(), Some("查找"));
        bar.open_replace(None);
        bar.restore(true);
        assert_eq!(bar.replace_text(), "替换");
        bar.open_find(Some("新文档"));
        assert!(bar.restore(true).is_none());
        assert_eq!(bar.query(), "新文档");

        let mut modal = ObjectModal::default();
        modal.open_property_add();
        modal.insert_str("属性");
        modal.handle_key(NamedKey::Tab, false, false);
        modal.insert_str("内容");
        assert!(modal.restore(false));
        assert!(!modal.restore(false));
        modal.handle_key(NamedKey::Tab, false, true);
        modal.select_all();
        assert_eq!(modal.selected_text(), Some("属性"));
        modal.close();
        modal.open_property_add();
        assert!(!modal.restore(false));
    }

    #[test]
    fn bounded_history_and_deleted_cluster_restore() {
        let mut text = String::new();
        let mut c = Cursor::default();
        for _ in 0..=HISTORY_STEPS {
            c.insert(&mut text, "字");
        }
        for _ in 0..HISTORY_STEPS {
            assert!(c.restore(&mut text, false));
        }
        assert!(!c.restore(&mut text, false));
        assert_eq!(text, "字");
        c.insert(&mut text, "e\u{301}");
        c.key(&mut text, NamedKey::Backspace, false, false);
        assert_eq!(text, "字");
        assert!(c.restore(&mut text, false));
        assert_eq!(text, "字e\u{301}");
        assert_eq!(c.byte, text.len());
        assert_eq!(c.anchor, c.byte);
        c.insert(&mut text, &"a".repeat(HISTORY_BYTES + 1));
        assert!(!c.restore(&mut text, false));
        assert!(!c.restore(&mut text, true));
    }
}
