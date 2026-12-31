//! Frosted Liquid Glass Multi-Format Export modal (`Ctrl+Alt+E`) and
//! inline Emoji shortcode autocomplete popup (`:smile:` -> 😄).

use lume_cpui::{
    HitMap, Icon, Node, TextBasis, box_, divider, hstack, icon_node, render, spacer, text, vstack,
};
use lume_markdown_renderer::{
    Color, FontKind, Frame, InterfaceStyle, LumeChrome, MarkdownStyle, Rect, search_emojis,
};
use winit::keyboard::NamedKey;

use super::viewer_anim::{
    VISIBLE_EPSILON, paint_animated_modal_sheet, paint_animated_popover_sheet, paint_modal_backdrop,
};
use super::viewer_storage::tr;

/// Export target format selectable from [`ExportDialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    HtmlStyled,
    HtmlUnstyled,
    Png,
    Pdf,
}

impl ExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::HtmlStyled | Self::HtmlUnstyled => "html",
            Self::Png => "png",
            Self::Pdf => "pdf",
        }
    }

    pub fn filter_name(self) -> &'static str {
        match self {
            Self::HtmlStyled | Self::HtmlUnstyled => tr("HTML 网页", "HTML Document"),
            Self::Png => tr("PNG 图片", "PNG Image"),
            Self::Pdf => tr("PDF 文档", "PDF Document"),
        }
    }
}

/// Action emitted by [`ExportDialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExportAction {
    Close,
    Export(ExportFormat),
}

/// Centered 20px concentric Liquid Glass export sheet (`Ctrl+Alt+E`).
#[derive(Default)]
pub(crate) struct ExportDialog {
    open: bool,
    area: Rect,
    hits: HitMap<ExportAction>,
}

impl ExportDialog {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hits = HitMap::default();
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.open && self.area.contains(x, y)
    }

    pub fn handle_key(&mut self, key: NamedKey) -> Option<ExportAction> {
        if !self.open {
            return None;
        }
        if key == NamedKey::Escape {
            self.close();
            return Some(ExportAction::Close);
        }
        None
    }

    pub fn handle_pointer(&mut self, x: f32, y: f32) -> Option<ExportAction> {
        if !self.open {
            return None;
        }
        if !self.area.contains(x, y) {
            self.close();
            return Some(ExportAction::Close);
        }
        let action = *self.hits.at(x, y)?;
        self.close();
        Some(action)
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
        let t = anim_t.clamp(0.0, 1.0);
        if !self.open && t <= VISIBLE_EPSILON {
            return;
        }
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        paint_modal_backdrop(
            frame,
            window,
            style.dark,
            interface_style,
            0.44,
            0.14,
            9.0,
            t,
        );

        let panel_w = 500.0_f32.min((window.w - 32.0).max(320.0));
        let panel_h = 344.0_f32.min((window.h - 48.0).max(260.0));
        let panel_x = ((window.w - panel_w) * 0.5).max(16.0);
        let panel_y = ((window.h - panel_h) * 0.5).max(16.0);
        let panel = Rect::new(panel_x, panel_y, panel_w, panel_h);
        self.area = panel;

        let m = frame.metrics(FontKind::Ui, 12.0);
        let basis = TextBasis {
            ui_size: 12.0,
            x_height: m.x_height,
            cap_height: m.cap_height,
        };
        let is_open = self.open;
        if let Some(hits) = paint_animated_modal_sheet(
            frame,
            window,
            panel,
            20.0,
            chrome.modal_sheet_glass(),
            16.0,
            t,
            |f| {
                let tree = build_export_tree(chrome, panel, cursor);
                render(f, basis, panel, tree)
            },
        ) && is_open
        {
            self.hits = hits;
        }
    }
}

fn build_export_tree<'a>(
    chrome: LumeChrome,
    panel: Rect,
    cursor: Option<(f32, f32)>,
) -> Node<'a, ExportAction> {
    let close_rect = Rect::new(panel.right() - 40.0, panel.y + 11.0, 28.0, 28.0);
    let close_hov = cursor.is_some_and(|(x, y)| close_rect.contains(x, y));

    let header = hstack()
        .w_full()
        .h(50.0)
        .pl(20.0)
        .pr(12.0)
        .gap(8.0)
        .items_center()
        .flex_shrink(0.0)
        .child(icon_node(Icon::Export, 15.0, 1.6, chrome.accent))
        .child(
            text(tr("导出文档", "Export Document"))
                .text_size(14.5)
                .color(chrome.text_primary),
        )
        .child(spacer())
        .child(
            box_()
                .size(28.0, 28.0)
                .rounded(8.0)
                .items_center()
                .justify_center()
                .when(close_hov, |n| n.bg(chrome.hover_bg))
                .hit(ExportAction::Close)
                .child(icon_node(Icon::Close, 14.0, 1.6, chrome.text_muted)),
        );

    let items = [
        (
            ExportFormat::HtmlStyled,
            Icon::Code2,
            tr("HTML（带 Nami 样式）", "HTML (Styled)"),
            tr(
                "内嵌当前主题、排版样式与代码高亮，适合浏览器阅读。",
                "Includes active theme, typography, and syntax highlighting.",
            ),
            ".html",
        ),
        (
            ExportFormat::HtmlUnstyled,
            Icon::FileText,
            tr("HTML（纯语义无样式）", "HTML (Unstyled)"),
            tr(
                "纯净 HTML5 语义标签，适合直接粘贴到博客或公众号。",
                "Clean semantic HTML5 markup for blogs and publishing.",
            ),
            ".html",
        ),
        (
            ExportFormat::Png,
            Icon::Image,
            tr("PNG 高清长图（2× Retina）", "PNG Long Image (2× Retina)"),
            tr(
                "纯 Rust 离屏高分辨率渲染整篇文档，保留公式、表格与代码块。",
                "High-DPI pure-Rust offscreen render with math, tables & code.",
            ),
            ".png",
        ),
        (
            ExportFormat::Pdf,
            Icon::Export,
            tr("PDF 文档（A4 自动分页）", "PDF Document (A4 Paginated)"),
            tr(
                "纯 Rust 原生生成标准 PDF 1.4 文档，支持直接打印与归档。",
                "Native pure-Rust PDF 1.4 output ready for printing & archiving.",
            ),
            ".pdf",
        ),
    ];

    let card_bg = if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.04)
    } else {
        Color::rgba(1.0, 1.0, 1.0, 0.85)
    };
    let mut body = vstack().w_full().flex_1().p(16.0).gap(9.0);
    for (idx, (fmt, icon, title, desc, ext)) in items.into_iter().enumerate() {
        let row_rect = Rect::new(
            panel.x + 16.0,
            panel.y + 51.0 + 16.0 + idx as f32 * 63.0,
            panel.w - 32.0,
            54.0,
        );
        let is_hov = cursor.is_some_and(|(x, y)| row_rect.contains(x, y));
        body = body.child(
            hstack()
                .w_full()
                .h(54.0)
                .px(12.0)
                .gap(12.0)
                .items_center()
                .rounded(12.0)
                .bg(if is_hov { chrome.selection_bg } else { card_bg })
                .border(
                    if is_hov { 1.2 } else { 0.75 },
                    if is_hov {
                        chrome.accent
                    } else {
                        chrome.hairline
                    },
                )
                .flex_shrink(0.0)
                .hit(ExportAction::Export(fmt))
                .child(
                    box_()
                        .size(32.0, 32.0)
                        .rounded(8.0)
                        .bg(chrome.selection_bg)
                        .items_center()
                        .justify_center()
                        .flex_shrink(0.0)
                        .child(icon_node(icon, 16.0, 1.6, chrome.selected_ink)),
                )
                .child(
                    vstack()
                        .flex_1()
                        .gap(2.0)
                        .overflow_hidden()
                        .child(text(title).text_size(13.0).color(chrome.text_primary))
                        .child(text(desc).text_size(11.0).color(chrome.text_muted)),
                )
                .child(
                    box_()
                        .px(7.0)
                        .py(2.0)
                        .rounded(5.0)
                        .bg(chrome.hover_bg)
                        .flex_shrink(0.0)
                        .child(text(ext).text_size(11.0).color(chrome.text_secondary)),
                ),
        );
    }

    vstack()
        .w_full()
        .h_full()
        .overflow_hidden()
        .child(header)
        .child(divider(chrome.hairline_subtle))
        .child(body)
}

/// Floating frosted Emoji shortcode completion popup (`:smi` -> `😄 :smile:`).
#[derive(Default)]
pub(crate) struct EmojiPopup {
    colon_char: usize,
    query: String,
    items: Vec<(&'static str, &'static str)>,
    active: usize,
    area: Rect,
    row_hits: Vec<(Rect, &'static str)>,
}

impl EmojiPopup {
    const ROW_H: f32 = 28.0;
    const PAD: f32 = 5.0;

    pub fn is_open(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn close(&mut self) {
        self.items.clear();
        self.query.clear();
        self.active = 0;
        self.row_hits.clear();
        self.area = Rect::new(0.0, 0.0, 0.0, 0.0);
    }

    pub fn sync(&mut self, prefix: Option<(usize, String)>) {
        let Some((colon, query)) = prefix else {
            self.close();
            return;
        };
        if self.colon_char == colon && self.query == query && !self.items.is_empty() {
            return;
        }
        let found = search_emojis(&query, 7);
        if found.is_empty() {
            self.close();
            return;
        }
        self.colon_char = colon;
        self.query = query;
        self.items = found;
        self.active = 0;
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.is_open() && self.area.contains(x, y)
    }

    /// Handles popup navigation keys. Returns `Some(Some((colon_char, shortcode)))` on commit,
    /// `Some(None)` when consumed (ArrowUp/ArrowDown/Escape), or `None` to pass through.
    pub fn handle_key(&mut self, key: NamedKey) -> Option<Option<(usize, &'static str)>> {
        if !self.is_open() {
            return None;
        }
        match key {
            NamedKey::Escape => {
                self.close();
                Some(None)
            }
            NamedKey::ArrowDown => {
                self.active = (self.active + 1) % self.items.len();
                Some(None)
            }
            NamedKey::ArrowUp => {
                self.active = (self.active + self.items.len() - 1) % self.items.len();
                Some(None)
            }
            NamedKey::Enter | NamedKey::Tab => {
                let (name, _) = self.items[self.active];
                let colon = self.colon_char;
                self.close();
                Some(Some((colon, name)))
            }
            _ => None,
        }
    }

    pub fn pick_at(&mut self, x: f32, y: f32) -> Option<(usize, &'static str)> {
        let &(_, name) = self.row_hits.iter().find(|(r, _)| r.contains(x, y))?;
        let colon = self.colon_char;
        self.close();
        Some((colon, name))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        caret: Rect,
        viewport: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        anim_t: f32,
    ) {
        self.row_hits.clear();
        if !self.is_open() {
            return;
        }
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        let w = 224.0_f32.min((viewport.w - 16.0).max(160.0));
        let h = self.items.len() as f32 * Self::ROW_H + Self::PAD * 2.0;
        let x = caret.x.clamp(
            viewport.x + 8.0,
            (viewport.right() - w - 8.0).max(viewport.x + 8.0),
        );
        let below = caret.bottom() + 4.0;
        let fits_below = below + h <= viewport.bottom() - 8.0;
        let y = if fits_below {
            below
        } else {
            (caret.y - h - 4.0).max(viewport.y + 8.0)
        };
        let area = Rect::new(x, y, w, h);
        self.area = area;
        let pivot = if fits_below {
            (area.x, area.y)
        } else {
            (area.x, area.bottom())
        };
        let slide = if fits_below { -5.0 } else { 5.0 };

        let _ = paint_animated_popover_sheet(
            frame,
            viewport,
            area,
            12.0,
            chrome.sheet_glass(),
            pivot,
            slide,
            anim_t,
            |frame| {
                let m = frame.metrics(FontKind::Ui, 12.5);
                for (idx, &(name, glyph)) in self.items.iter().enumerate() {
                    let row = Rect::new(
                        x + Self::PAD,
                        y + Self::PAD + idx as f32 * Self::ROW_H,
                        w - Self::PAD * 2.0,
                        Self::ROW_H,
                    );
                    let is_active = idx == self.active;
                    let is_hov = cursor.is_some_and(|(cx, cy)| row.contains(cx, cy));
                    if is_active {
                        frame.rect_clipped(row, chrome.accent, 8.0, area);
                    } else if is_hov {
                        frame.rect_clipped(row, chrome.hover_bg, 8.0, area);
                    }
                    let label = format!("{glyph}  :{name}:");
                    let fg = if is_active {
                        Color::hex(0xffffff)
                    } else {
                        chrome.text_primary
                    };
                    let by = m.optical_baseline(row);
                    frame.text(
                        FontKind::Ui,
                        12.5,
                        row.x + 8.0,
                        by,
                        &label,
                        fg,
                        row.intersect(area),
                    );
                    self.row_hits.push((row, name));
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_popup_searches_navigates_and_commits_shortcode() {
        let mut popup = EmojiPopup::default();
        popup.sync(Some((4, "smi".into())));
        assert!(popup.is_open());
        let first = popup.items[0].0;
        assert!(first.starts_with("smi"));
        assert_eq!(popup.handle_key(NamedKey::ArrowDown), Some(None));
        let second = popup.items[1].0;
        assert_eq!(popup.handle_key(NamedKey::Enter), Some(Some((4, second))));
        assert!(!popup.is_open());
    }

    #[test]
    fn export_dialog_opens_and_closes_on_escape() {
        let mut dlg = ExportDialog::default();
        dlg.open();
        assert!(dlg.is_open());
        assert_eq!(dlg.handle_key(NamedKey::Escape), Some(ExportAction::Close));
        assert!(!dlg.is_open());
    }
}
