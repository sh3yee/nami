//! Native object-level interactive controls for images, links, code blocks, callouts,
//! and in-place source-object overlays in the Windows Markdown editor host.

use super::viewer_anim::{
    paint_animated_modal_sheet, paint_animated_popover_sheet, paint_modal_backdrop,
};
use super::viewer_field::{Cursor, Preedit};
use super::viewer_storage::tr;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Instant;

use lume_cpui::{LucideIcon, paint_lucide_icon};
use lume_markdown_renderer::{
    Alert, CalloutHit, CodeHit, Color, FontKind, Frame, ImageAlign, ImageHit, ImageInfo,
    ImageWidth, InterfaceStyle, LinkInfo, LumeChrome, MarkdownStyle, PropertyField, PropertyKind,
    Rect, resolve_code_language, syntax_languages,
};
use winit::keyboard::NamedKey;

/// Action emitted by clicking an image toolbar button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageAction {
    Resize(Option<ImageWidth>),
    Align(ImageAlign),
    Edit,
    Delete,
}

/// Action emitted by clicking a hovered code block's header controls.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum CodeAction {
    Copy(String),
    ToggleLangPicker {
        anchor: Rect,
        fence_byte: usize,
        lang: String,
    },
}

/// Action emitted by the inline code-block language dropdown picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum LangPickerAction {
    Pick { fence_byte: usize, lang: String },
    Close,
}

/// Action committed by the unified object inspector popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ModalCommit {
    UpdateImage {
        source_byte: usize,
        block_end: usize,
        alt: String,
        src: String,
        title: String,
    },
    UpdateLink {
        range: Option<Range<usize>>,
        text: String,
        url: String,
        title: String,
    },
    OpenUrl(String),
    RemoveLink(Range<usize>),
    SetProperty {
        name: String,
        kind: PropertyKind,
        value: String,
    },
    AddProperty {
        name: String,
        value: String,
    },
    RenameProperty {
        old_name: String,
        new_name: String,
    },
    AddPropertyItem {
        name: String,
        item: String,
    },
    CreateFile {
        parent: PathBuf,
        name: String,
    },
    CreateFolder {
        parent: PathBuf,
        name: String,
    },
    RenamePath {
        from: PathBuf,
        new_name: String,
    },
    Cancel,
}

struct HitBtn<T> {
    rect: Rect,
    action: T,
    label: &'static str,
    active: bool,
    primary: bool,
    danger: bool,
}

/// Floating action bar anchored above/below a selected image.
#[derive(Default)]
pub(super) struct ImageBar {
    area: Rect,
    buttons: Vec<HitBtn<ImageAction>>,
}

impl ImageBar {
    const GAP: f32 = 4.0;
    const BTN_H: f32 = 24.0;

    pub fn handle_rect(img: Rect) -> Rect {
        Rect::new(img.right() - 14.0, img.bottom() - 14.0, 16.0, 16.0)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.area.w > 0.0 && self.area.contains(x, y)
    }

    pub fn action_at(&self, x: f32, y: f32) -> Option<ImageAction> {
        self.buttons
            .iter()
            .find(|b| b.rect.contains(x, y))
            .map(|b| b.action)
    }

    pub fn clear(&mut self) {
        self.area = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.buttons.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        hit: &ImageHit,
        info: Option<&ImageInfo>,
        cursor: Option<(f32, f32)>,
    ) {
        self.buttons.clear();
        let width_opt = info.and_then(|i| i.width);
        let align_opt = info.map_or(ImageAlign::None, |i| i.align);
        let specs: &[(ImageAction, &str, bool, bool)] = &[
            (
                ImageAction::Resize(Some(ImageWidth::Percent(50))),
                "50%",
                width_opt == Some(ImageWidth::Percent(50)),
                false,
            ),
            (
                ImageAction::Resize(Some(ImageWidth::Percent(75))),
                "75%",
                width_opt == Some(ImageWidth::Percent(75)),
                false,
            ),
            (
                ImageAction::Resize(Some(ImageWidth::Percent(100))),
                "100%",
                width_opt == Some(ImageWidth::Percent(100)),
                false,
            ),
            (
                ImageAction::Resize(None),
                tr("原图", "Auto"),
                width_opt.is_none(),
                false,
            ),
            (
                ImageAction::Align(ImageAlign::Left),
                tr("左", "L"),
                align_opt == ImageAlign::Left,
                false,
            ),
            (
                ImageAction::Align(ImageAlign::Center),
                tr("中", "C"),
                align_opt == ImageAlign::Center,
                false,
            ),
            (
                ImageAction::Align(ImageAlign::Right),
                tr("右", "R"),
                align_opt == ImageAlign::Right,
                false,
            ),
            (ImageAction::Edit, tr("编辑", "Edit"), false, false),
            (ImageAction::Delete, tr("删除", "Delete"), false, true),
        ];

        let size = 11.5;
        let mut widths = Vec::with_capacity(specs.len());
        let mut total_w = Self::GAP * 2.0;
        for &(_, label, _, _) in specs {
            let w = (frame.measure(FontKind::Ui, size, label) + 12.0).max(26.0);
            widths.push(w);
            total_w += w + 2.0;
        }
        total_w -= 2.0;
        let height = Self::BTN_H + Self::GAP * 2.0;
        if total_w > viewport.w - 16.0 {
            self.clear();
            return;
        }
        let x = (hit.rect.x + (hit.rect.w - total_w) * 0.5)
            .clamp(8.0, (viewport.right() - total_w - 8.0).max(8.0));
        let above = hit.rect.y - height - 8.0;
        let y = if above >= 8.0 {
            above
        } else {
            (hit.rect.bottom() + 8.0).min((viewport.bottom() - height - 8.0).max(8.0))
        };
        self.area = Rect::new(x, y, total_w, height);
        paint_card(
            frame,
            self.area,
            viewport,
            style,
            interface_style,
            11.0,
            false,
        );

        let mut bx = x + Self::GAP;
        let by = y + Self::GAP;
        for (&(action, label, active, danger), w) in specs.iter().zip(widths) {
            let rect = Rect::new(bx, by, w, Self::BTN_H);
            self.buttons.push(HitBtn {
                rect,
                action,
                label,
                active,
                primary: false,
                danger,
            });
            bx += w + 2.0;
        }
        for btn in &self.buttons {
            paint_button(frame, btn, viewport, style, cursor, size);
        }
    }
}

struct CodeBtn {
    rect: Rect,
    action: CodeAction,
}

/// Header controls on a hovered or active fenced code block:
/// top-left language dropdown trigger (`Rust ⌄`) and top-right copy button (`复制`).
#[derive(Default)]
pub(super) struct CodeBar {
    buttons: Vec<CodeBtn>,
    copied_until: Option<Instant>,
}

impl CodeBar {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.buttons.iter().any(|b| b.rect.contains(x, y))
    }

    pub fn action_at(&self, x: f32, y: f32) -> Option<CodeAction> {
        self.buttons
            .iter()
            .find(|b| b.rect.contains(x, y))
            .map(|b| b.action.clone())
    }

    /// Computes the top-left language dropdown trigger hit even before a hover frame paints `CodeBar`.
    pub fn lang_action_at(
        hit: &CodeHit,
        style: MarkdownStyle,
        renderer: Option<&lume_markdown_renderer::Renderer>,
        x: f32,
        y: f32,
    ) -> Option<CodeAction> {
        let fence_byte = hit.fence_byte?;
        let header_h = 28.0;
        if hit.rect.w < 96.0 || hit.rect.h < header_h || y < hit.rect.y || y > hit.rect.y + header_h
        {
            return None;
        }
        let lang_label = resolve_code_language(&hit.lang)
            .map(|lang| lang.name.to_owned())
            .unwrap_or_else(|| {
                if hit.lang.is_empty() {
                    "Plain Text".to_owned()
                } else {
                    hit.lang.clone()
                }
            });
        let pad = style
            .typography
            .font_size
            .unwrap_or(MarkdownStyle::BODY_SIZE);
        let text_x = hit.rect.x + pad;
        let text_w = renderer.map_or(lang_label.len() as f32 * 7.0, |r| {
            r.measure(FontKind::Ui, 12.0, &lang_label)
        });
        let pill_x = (text_x - 7.0).max(hit.rect.x + 4.0);
        let pill_w = (text_x - pill_x) + text_w + 4.0 + 12.0 + 6.0;
        let lang_rect = Rect::new(pill_x, hit.rect.y + 3.0, pill_w, 22.0);
        lang_rect
            .contains(x, y)
            .then(|| CodeAction::ToggleLangPicker {
                anchor: lang_rect,
                fence_byte,
                lang: hit.lang.clone(),
            })
    }

    pub fn mark_copied(&mut self) {
        self.copied_until = Some(Instant::now() + std::time::Duration::from_millis(1400));
    }

    pub fn clear(&mut self) {
        self.buttons.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        hit: &CodeHit,
        cursor: Option<(f32, f32)>,
        picker_open_for_fence: Option<usize>,
    ) {
        self.buttons.clear();
        let header_h = 28.0;
        if hit.rect.w < 96.0 || hit.rect.h < header_h {
            return;
        }
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        let dark_card = style.fenced_code_dark();
        let header_bg = style.fenced_code_header_bg();
        let btn_h = 22.0;
        let btn_y = hit.rect.y + (header_h - btn_h) * 0.5;
        let header_rect = Rect::new(hit.rect.x, hit.rect.y, hit.rect.w, header_h);
        let header_clip = header_rect.intersect(viewport);
        if header_clip.w <= 0.0 || header_clip.h <= 0.0 {
            return;
        }

        // Top-right Copy button (subtle dark-surface compatible translucent pill).
        let copied = self
            .copied_until
            .is_some_and(|until| Instant::now() < until);
        let copy_label = if copied {
            tr("已复制", "Copied")
        } else {
            tr("复制", "Copy")
        };
        let copy_size = 11.5;
        let copy_icon_sz = 12.0;
        let copy_text_w = frame.measure(FontKind::Ui, copy_size, copy_label);
        let copy_w = 8.0 + copy_icon_sz + 5.0 + copy_text_w + 8.0;
        let copy_rect = Rect::new(hit.rect.right() - 8.0 - copy_w, btn_y, copy_w, btn_h);
        let copy_hov = cursor.is_some_and(|(cx, cy)| copy_rect.contains(cx, cy));

        // Top-left Language dropdown button positioned directly over the header language label.
        if let Some(fence_byte) = hit.fence_byte {
            let lang_label = resolve_code_language(&hit.lang)
                .map(|lang| lang.name.to_owned())
                .unwrap_or_else(|| {
                    if hit.lang.is_empty() {
                        "Plain Text".to_owned()
                    } else {
                        hit.lang.clone()
                    }
                });
            let pad = style
                .typography
                .font_size
                .unwrap_or(MarkdownStyle::BODY_SIZE);
            let lang_size = 12.0;
            let chevron_sz = 12.0;
            let text_x = hit.rect.x + pad;
            let max_lang_w = (copy_rect.x - text_x - 32.0).max(40.0);
            let mut display_lang: String = lang_label.chars().take(36).collect();
            while !display_lang.is_empty()
                && frame.measure(FontKind::Ui, lang_size, &display_lang) > max_lang_w
            {
                display_lang.pop();
            }
            let text_w = frame.measure(FontKind::Ui, lang_size, &display_lang);
            let pill_x = (text_x - 7.0).max(hit.rect.x + 4.0);
            let pill_w = (text_x - pill_x) + text_w + 4.0 + chevron_sz + 6.0;
            let lang_rect = Rect::new(pill_x, btn_y, pill_w, btn_h);
            let is_open = picker_open_for_fence == Some(fence_byte);
            let lang_hov = cursor.is_some_and(|(cx, cy)| lang_rect.contains(cx, cy));

            // Mask resting header label + chevron underneath so hover/open redraws cleanly with zero shift.
            let mask_rect = Rect::new(
                (lang_rect.x - 1.0).max(hit.rect.x + 1.0),
                hit.rect.y + 1.0,
                (lang_rect.w + 10.0)
                    .min(copy_rect.x - lang_rect.x - 4.0)
                    .max(0.0),
                header_h - 2.0,
            );
            frame.rect_clipped(mask_rect, header_bg, 4.0, header_clip);

            let pill_fill = if dark_card {
                Color::hex(0xffffff).alpha(if is_open {
                    0.15
                } else if lang_hov {
                    0.11
                } else {
                    0.05
                })
            } else {
                Color::hex(0x000000).alpha(if is_open {
                    0.09
                } else if lang_hov {
                    0.06
                } else {
                    0.03
                })
            };
            if is_open || lang_hov {
                let ring = if dark_card {
                    Color::hex(0xffffff).alpha(if is_open { 0.22 } else { 0.14 })
                } else {
                    Color::hex(0x000000).alpha(if is_open { 0.14 } else { 0.09 })
                };
                frame.rect_clipped(lang_rect, ring, 6.0, header_clip);
                let inner = lang_rect.inset(1.0, 1.0);
                frame.rect_clipped(inner, header_bg, 5.0, header_clip);
                frame.rect_clipped(inner, pill_fill, 5.0, header_clip);
            } else {
                frame.rect_clipped(lang_rect, pill_fill, 6.0, header_clip);
            }

            let ink = if dark_card {
                Color::hex(0xffffff).alpha(if is_open || lang_hov { 0.94 } else { 0.78 })
            } else if is_open || lang_hov {
                chrome.text_primary
            } else {
                chrome.text_secondary
            };
            let metrics = frame.metrics(FontKind::Ui, lang_size);
            frame.text(
                FontKind::Ui,
                lang_size,
                text_x,
                metrics.optical_baseline(header_rect),
                &display_lang,
                ink,
                lang_rect.intersect(header_clip),
            );
            let chev_rect = Rect::new(
                text_x + text_w + 4.0,
                lang_rect.y + (lang_rect.h - chevron_sz) * 0.5 + 0.5,
                chevron_sz,
                chevron_sz,
            );
            paint_lucide_icon(
                frame,
                if is_open {
                    LucideIcon::ChevronUp
                } else {
                    LucideIcon::ChevronDown
                },
                chev_rect,
                ink.alpha(if is_open || lang_hov { 0.90 } else { 0.72 }),
                lang_rect.intersect(header_clip),
            );

            self.buttons.push(CodeBtn {
                rect: lang_rect,
                action: CodeAction::ToggleLangPicker {
                    anchor: lang_rect,
                    fence_byte,
                    lang: hit.lang.clone(),
                },
            });
        }

        // Paint top-right Copy button.
        let (copy_fill, copy_border, copy_ink) = if copied {
            let accent = if dark_card {
                Color::hex(0x66b2ff)
            } else {
                style.accent
            };
            (
                accent.alpha(if dark_card { 0.22 } else { 0.14 }),
                accent.alpha(0.42),
                accent,
            )
        } else if dark_card {
            (
                Color::hex(0xffffff).alpha(if copy_hov { 0.15 } else { 0.08 }),
                Color::hex(0xffffff).alpha(if copy_hov { 0.22 } else { 0.13 }),
                Color::hex(0xffffff).alpha(if copy_hov { 0.96 } else { 0.80 }),
            )
        } else {
            (
                Color::hex(0x000000).alpha(if copy_hov { 0.09 } else { 0.045 }),
                Color::hex(0x000000).alpha(if copy_hov { 0.14 } else { 0.085 }),
                if copy_hov {
                    chrome.text_primary
                } else {
                    chrome.text_secondary
                },
            )
        };
        frame.rect_clipped(copy_rect, copy_border, 6.0, header_clip);
        let copy_inner = copy_rect.inset(1.0, 1.0);
        frame.rect_clipped(copy_inner, header_bg, 5.0, header_clip);
        frame.rect_clipped(copy_inner, copy_fill, 5.0, header_clip);
        let copy_icon_rect = Rect::new(
            copy_rect.x + 8.0,
            copy_rect.y + (copy_rect.h - copy_icon_sz) * 0.5,
            copy_icon_sz,
            copy_icon_sz,
        );
        paint_lucide_icon(
            frame,
            if copied {
                LucideIcon::Check
            } else {
                LucideIcon::Copy
            },
            copy_icon_rect,
            copy_ink,
            copy_rect.intersect(header_clip),
        );
        let copy_metrics = frame.metrics(FontKind::Ui, copy_size);
        frame.text(
            FontKind::Ui,
            copy_size,
            copy_icon_rect.right() + 5.0,
            copy_metrics.optical_baseline(copy_rect),
            copy_label,
            copy_ink,
            copy_rect.intersect(header_clip),
        );

        self.buttons.push(CodeBtn {
            rect: copy_rect,
            action: CodeAction::Copy(hit.text.clone()),
        });
    }
}

#[derive(Clone, Debug)]
struct LangChoice {
    id: String,
    name: String,
    is_current: bool,
    is_custom: bool,
}

/// Apple Liquid Glass searchable dropdown anchored directly beneath a code block's
/// top-left language button (`Rust ⌄`).
#[derive(Default)]
pub(super) struct CodeLangPicker {
    open: bool,
    anchor: Rect,
    fence_byte: usize,
    current_lang: String,
    query: String,
    caret: Cursor,
    preedit: Preedit,
    filtered: Vec<LangChoice>,
    selected: usize,
    scroll: usize,
    area: Rect,
    input_rect: Rect,
    clear_rect: Rect,
    row_rects: Vec<(Rect, String)>,
}

impl CodeLangPicker {
    const WIDTH: f32 = 224.0;
    const SEARCH_H: f32 = 34.0;
    const ROW_H: f32 = 26.0;
    const PAD: f32 = 5.0;
    const MAX_VISIBLE: usize = 8;

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_composing(&self) -> bool {
        self.open && !self.preedit.is_empty()
    }

    pub fn ime_focus(&self) -> usize {
        self.caret.byte
    }

    pub fn ime_rect(&self) -> Option<Rect> {
        let rect = self.caret.rect;
        (self.open && rect.w > 0.0 && rect.h > 0.0).then_some(rect)
    }

    pub fn set_preedit(&mut self, text: String, end: Option<usize>) {
        if self.open {
            self.preedit.set(text, end);
        }
    }

    pub fn commit_preedit(&mut self, text: &str) {
        self.preedit.clear();
        if !text.is_empty() {
            self.insert_str(text);
        }
    }

    pub fn cancel_preedit(&mut self) {
        self.preedit.clear();
    }

    pub fn restore(&mut self, redo: bool) -> bool {
        if self.open && self.caret.restore(&mut self.query, redo) {
            self.selected = 0;
            self.scroll = 0;
            self.rebuild_filter();
            true
        } else {
            false
        }
    }

    pub fn fence_byte(&self) -> Option<usize> {
        self.open.then_some(self.fence_byte)
    }

    pub fn anchor_updated(&mut self, anchor: Rect) {
        if self.open {
            self.anchor = anchor;
        }
    }

    pub fn open(&mut self, anchor: Rect, fence_byte: usize, current_lang: String) {
        self.open = true;
        self.anchor = anchor;
        self.fence_byte = fence_byte;
        self.current_lang = current_lang;
        self.query.clear();
        self.caret = Cursor::default();
        self.preedit.clear();
        self.selected = 0;
        self.scroll = 0;
        self.rebuild_filter();
        if let Some(cur_idx) = self.filtered.iter().position(|c| c.is_current) {
            self.selected = cur_idx;
            self.ensure_selected_visible();
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.preedit.clear();
        self.filtered.clear();
        self.row_rects.clear();
        self.area = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.input_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.clear_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.open && self.area.contains(x, y)
    }

    pub fn insert_str(&mut self, text: &str) {
        if !self.open {
            return;
        }
        let clean = text.replace(['\r', '\n'], "");
        if clean.is_empty() {
            return;
        }
        self.caret.insert(&mut self.query, &clean);
        self.selected = 0;
        self.scroll = 0;
        self.rebuild_filter();
    }

    pub fn select_all(&mut self) {
        if self.open {
            self.caret.select_all(&self.query);
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.open
            .then(|| self.caret.selected(&self.query))
            .flatten()
    }

    pub fn delete_selection(&mut self) {
        if self.open && self.caret.selected(&self.query).is_some() {
            self.caret
                .key(&mut self.query, NamedKey::Backspace, false, false);
            self.selected = 0;
            self.scroll = 0;
            self.rebuild_filter();
        }
    }

    pub fn drag(&mut self, x: f32, renderer: &lume_markdown_renderer::Renderer) -> bool {
        self.open && self.caret.drag(&self.query, x, renderer)
    }

    pub fn release(&mut self) {
        self.caret.release();
    }

    pub fn scroll_wheel(&mut self, dy: f32) -> bool {
        if !self.open {
            return false;
        }
        let max_scroll = self.filtered.len().saturating_sub(Self::MAX_VISIBLE);
        if max_scroll == 0 {
            return true;
        }
        let step = ((dy.abs() / 32.0).round() as usize).max(1);
        if dy > 0.0 {
            self.scroll = self.scroll.saturating_sub(step);
        } else if dy < 0.0 {
            self.scroll = (self.scroll + step).min(max_scroll);
        }
        true
    }

    pub fn handle_key(
        &mut self,
        key: NamedKey,
        ctrl: bool,
        shift: bool,
    ) -> Option<LangPickerAction> {
        if !self.open {
            return None;
        }
        match key {
            NamedKey::Escape => {
                self.close();
                Some(LangPickerAction::Close)
            }
            NamedKey::ArrowDown => {
                if !self.filtered.is_empty() {
                    self.selected = (self.selected + 1) % self.filtered.len();
                    self.ensure_selected_visible();
                }
                None
            }
            NamedKey::ArrowUp => {
                if !self.filtered.is_empty() {
                    self.selected = (self.selected + self.filtered.len() - 1) % self.filtered.len();
                    self.ensure_selected_visible();
                }
                None
            }
            NamedKey::PageDown => {
                if !self.filtered.is_empty() {
                    self.selected = (self.selected + Self::MAX_VISIBLE)
                        .min(self.filtered.len().saturating_sub(1));
                    self.ensure_selected_visible();
                }
                None
            }
            NamedKey::PageUp => {
                self.selected = self.selected.saturating_sub(Self::MAX_VISIBLE);
                self.ensure_selected_visible();
                None
            }
            NamedKey::Enter => {
                let lang = self
                    .filtered
                    .get(self.selected)
                    .map(|c| c.id.clone())
                    .unwrap_or_else(|| self.query.trim().to_owned());
                let fence_byte = self.fence_byte;
                self.close();
                Some(LangPickerAction::Pick { fence_byte, lang })
            }
            NamedKey::Space if !ctrl => {
                self.insert_str(" ");
                None
            }
            _ => {
                let before = self.query.clone();
                self.caret.key(&mut self.query, key, ctrl, shift);
                if self.query != before {
                    self.selected = 0;
                    self.scroll = 0;
                    self.rebuild_filter();
                }
                None
            }
        }
    }

    pub fn handle_pointer(
        &mut self,
        x: f32,
        y: f32,
        renderer: Option<&lume_markdown_renderer::Renderer>,
        extend: bool,
    ) -> Option<LangPickerAction> {
        if !self.open {
            return None;
        }
        if !self.area.contains(x, y) {
            self.close();
            return Some(LangPickerAction::Close);
        }
        if !self.query.is_empty() && self.clear_rect.contains(x, y) {
            self.query.clear();
            self.caret = Cursor::default();
            self.selected = 0;
            self.scroll = 0;
            self.rebuild_filter();
            return None;
        }
        if self.input_rect.contains(x, y) {
            self.caret.click(&self.query, x, renderer, extend);
            return None;
        }
        if let Some((_, lang)) = self.row_rects.iter().find(|(rect, _)| rect.contains(x, y)) {
            let lang = lang.clone();
            let fence_byte = self.fence_byte;
            self.close();
            return Some(LangPickerAction::Pick { fence_byte, lang });
        }
        None
    }

    fn ensure_selected_visible(&mut self) {
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + Self::MAX_VISIBLE {
            self.scroll = self.selected + 1 - Self::MAX_VISIBLE;
        }
    }

    fn rebuild_filter(&mut self) {
        let resolved_current = resolve_code_language(&self.current_lang).map(|l| l.id);
        let cur_trimmed = self.current_lang.trim();
        let is_current_id = |id: &str| {
            if id.is_empty() {
                cur_trimmed.is_empty()
            } else if let Some(resolved) = resolved_current {
                resolved.eq_ignore_ascii_case(id)
            } else {
                cur_trimmed.eq_ignore_ascii_case(id)
            }
        };

        let q = self.query.trim().to_ascii_lowercase();
        let mut ranked: Vec<(u8, LangChoice)> = Vec::new();
        let mut exact_id_seen = false;

        let mut consider = |id: &str, name: &str, extra_keywords: &str| {
            let id_low = id.to_ascii_lowercase();
            let name_low = name.to_ascii_lowercase();
            let extra_low = extra_keywords.to_ascii_lowercase();
            if !q.is_empty() && id_low == q {
                exact_id_seen = true;
            }
            let rank = if q.is_empty() {
                Some(2)
            } else if id_low == q || name_low == q {
                Some(0)
            } else if id_low.starts_with(&q) || name_low.starts_with(&q) {
                Some(1)
            } else if id_low.contains(&q) || name_low.contains(&q) || extra_low.contains(&q) {
                Some(2)
            } else {
                None
            };
            if let Some(r) = rank {
                ranked.push((
                    r,
                    LangChoice {
                        id: id.to_owned(),
                        name: name.to_owned(),
                        is_current: is_current_id(id),
                        is_custom: false,
                    },
                ));
            }
        };

        consider(
            "",
            tr("纯文本", "Plain Text"),
            "plain text txt none 无 纯文本",
        );
        for lang in syntax_languages() {
            let exts = lang.extensions.join(" ");
            consider(lang.id, lang.name, &exts);
        }
        for (extra_id, extra_name, extra_kw) in [
            ("mermaid", "Mermaid", "diagram flowchart 流程图 图表"),
            ("latex", "LaTeX", "math tex 公式"),
        ] {
            if !syntax_languages()
                .iter()
                .any(|l| l.id.eq_ignore_ascii_case(extra_id))
            {
                consider(extra_id, extra_name, extra_kw);
            }
        }

        if !q.is_empty() {
            ranked.sort_by_key(|(r, _)| *r);
        }
        let mut out: Vec<LangChoice> = ranked.into_iter().map(|(_, c)| c).collect();

        let custom_id = self.query.split_whitespace().next().unwrap_or("").trim();
        if !custom_id.is_empty() && !exact_id_seen {
            out.push(LangChoice {
                id: custom_id.to_owned(),
                name: format!("{} \"{custom_id}\"", tr("使用", "Use")),
                is_current: false,
                is_custom: true,
            });
        }

        self.filtered = out;
        if self.selected >= self.filtered.len() {
            self.selected = 0;
        }
        let max_scroll = self.filtered.len().saturating_sub(Self::MAX_VISIBLE);
        self.scroll = self.scroll.min(max_scroll);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        anim_t: f32,
    ) {
        if !self.open {
            return;
        }
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        let width = Self::WIDTH.min(viewport.w - 16.0);
        if width < 140.0 {
            return;
        }
        let visible_rows = self.filtered.len().clamp(1, Self::MAX_VISIBLE);
        let list_h = visible_rows as f32 * Self::ROW_H + Self::PAD * 2.0;
        let height = Self::SEARCH_H + 1.0 + list_h;

        let x = self.anchor.x.clamp(
            viewport.x + 8.0,
            (viewport.right() - width - 8.0).max(viewport.x + 8.0),
        );
        let below = self.anchor.bottom() + 4.0;
        let opens_below = below + height <= viewport.bottom() - 8.0;
        let y = if opens_below {
            below
        } else {
            (self.anchor.y - 4.0 - height).clamp(
                viewport.y + 8.0,
                (viewport.bottom() - height - 8.0).max(viewport.y + 8.0),
            )
        };
        let area = Rect::new(x, y, width, height);
        self.area = area;
        let pivot = if opens_below {
            (area.x, area.y)
        } else {
            (area.x, area.bottom())
        };
        let slide = if opens_below { -6.0 } else { 6.0 };
        let _ = paint_animated_popover_sheet(
            frame,
            viewport,
            area,
            10.0,
            chrome.sheet_glass(),
            pivot,
            slide,
            anim_t,
            |frame| {
                self.paint_inner(frame, viewport, style, chrome, cursor, x, y, width);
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
        x: f32,
        y: f32,
        width: f32,
    ) {
        // Search bar row at top.
        let search_clip = Rect::new(x, y, width, Self::SEARCH_H).intersect(viewport);
        let icon_sz = 13.0;
        let search_icon_rect = Rect::new(
            x + 10.0,
            y + (Self::SEARCH_H - icon_sz) * 0.5,
            icon_sz,
            icon_sz,
        );
        paint_lucide_icon(
            frame,
            LucideIcon::Search,
            search_icon_rect,
            chrome.text_muted,
            search_clip,
        );

        let clear_w = if self.query.is_empty() { 0.0 } else { 22.0 };
        self.clear_rect = Rect::new(x + width - 26.0, y + 6.0, 20.0, Self::SEARCH_H - 12.0);
        self.input_rect = Rect::new(
            search_icon_rect.right() + 4.0,
            y + 3.0,
            (width - (search_icon_rect.right() - x) - 10.0 - clear_w).max(40.0),
            Self::SEARCH_H - 6.0,
        );
        self.caret.paint_borderless(
            frame,
            self.input_rect,
            search_clip,
            style,
            &self.query,
            &self.preedit,
            tr("搜索语言…", "Search language…"),
            true,
            12.5,
        );
        if !self.query.is_empty() {
            let clr_hov = cursor.is_some_and(|(cx, cy)| self.clear_rect.contains(cx, cy));
            if clr_hov {
                frame.rect_clipped(self.clear_rect, chrome.hover_bg, 5.0, search_clip);
            }
            let x_sz = 11.0;
            paint_lucide_icon(
                frame,
                LucideIcon::X,
                Rect::new(
                    self.clear_rect.x + (self.clear_rect.w - x_sz) * 0.5,
                    self.clear_rect.y + (self.clear_rect.h - x_sz) * 0.5,
                    x_sz,
                    x_sz,
                ),
                if clr_hov {
                    chrome.text_primary
                } else {
                    chrome.text_muted
                },
                search_clip,
            );
        }

        // Hairline divider under search box.
        let sep_y = y + Self::SEARCH_H;
        frame.rect_clipped(
            Rect::new(x + 1.0, sep_y, width - 2.0, 1.0),
            chrome.hairline,
            0.0,
            viewport,
        );

        // Scrollable language list.
        let list_top = sep_y + 1.0 + Self::PAD;
        let has_scroll = self.filtered.len() > Self::MAX_VISIBLE;
        let row_w = width - Self::PAD * 2.0 - if has_scroll { 6.0 } else { 0.0 };
        self.row_rects.clear();

        let end = (self.scroll + Self::MAX_VISIBLE).min(self.filtered.len());
        let mut hovered_visible = None;
        for (slot, choice) in self.filtered[self.scroll..end].iter().enumerate() {
            let rect = Rect::new(
                x + Self::PAD,
                list_top + slot as f32 * Self::ROW_H,
                row_w,
                Self::ROW_H,
            );
            if cursor.is_some_and(|(cx, cy)| rect.contains(cx, cy)) {
                hovered_visible = Some(self.scroll + slot);
            }
            self.row_rects.push((rect, choice.id.clone()));
        }

        let active_idx = hovered_visible.or(Some(self.selected));
        for (slot, choice) in self.filtered[self.scroll..end].iter().enumerate() {
            let global_idx = self.scroll + slot;
            let rect = self.row_rects[slot].0;
            let is_hl = active_idx == Some(global_idx);
            let row_clip = rect.intersect(viewport);
            if is_hl {
                frame.rect_clipped(rect, chrome.accent, 7.0, viewport);
            }

            let label_color = if is_hl {
                Color::hex(0xffffff)
            } else {
                chrome.text_primary
            };
            let id_color = if is_hl {
                Color::rgba(1.0, 1.0, 1.0, 0.78)
            } else {
                chrome.text_muted
            };
            let check_color = if is_hl {
                Color::hex(0xffffff)
            } else {
                chrome.accent
            };

            let size = 12.5;
            let metrics = frame.metrics(FontKind::Ui, size);
            frame.text(
                FontKind::Ui,
                size,
                rect.x + 10.0,
                metrics.optical_baseline(rect),
                &choice.name,
                label_color,
                row_clip,
            );

            let mut right_edge = rect.right() - 8.0;
            if choice.is_current {
                let chk = 13.0;
                paint_lucide_icon(
                    frame,
                    LucideIcon::Check,
                    Rect::new(right_edge - chk, rect.y + (rect.h - chk) * 0.5, chk, chk),
                    check_color,
                    row_clip,
                );
                right_edge -= chk + 5.0;
            }
            if !choice.id.is_empty()
                && !choice.is_custom
                && !choice.id.eq_ignore_ascii_case(&choice.name)
            {
                let hint_sz = 10.5;
                let hint_w = frame.measure(FontKind::Ui, hint_sz, &choice.id);
                let label_w = frame.measure(FontKind::Ui, size, &choice.name);
                if rect.x + 10.0 + label_w + 10.0 < right_edge - hint_w {
                    let hint_m = frame.metrics(FontKind::Ui, hint_sz);
                    frame.text(
                        FontKind::Ui,
                        hint_sz,
                        right_edge - hint_w,
                        hint_m.optical_baseline(rect),
                        &choice.id,
                        id_color,
                        row_clip,
                    );
                }
            }
        }

        if has_scroll {
            let track_h = Self::MAX_VISIBLE as f32 * Self::ROW_H;
            let total = self.filtered.len() as f32;
            let thumb_h = ((Self::MAX_VISIBLE as f32 / total) * track_h).max(20.0);
            let max_scroll = (self.filtered.len() - Self::MAX_VISIBLE) as f32;
            let ratio = self.scroll as f32 / max_scroll.max(1.0);
            let thumb_y = list_top + ratio * (track_h - thumb_h);
            let thumb_rect = Rect::new(x + width - 6.0, thumb_y, 3.0, thumb_h);
            frame.rect_clipped(thumb_rect, chrome.text_muted.alpha(0.32), 1.5, viewport);
        }
    }
}

/// Compact Callout alert switcher popup anchored below a clicked Callout badge.
#[derive(Default)]
pub(super) struct CalloutPicker {
    open: bool,
    anchor: Rect,
    hint_byte: usize,
    current: Option<Alert>,
    area: Rect,
    buttons: Vec<HitBtn<Option<Alert>>>,
}

impl CalloutPicker {
    const ROW_H: f32 = 25.0;
    const PAD: f32 = 4.0;

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, hit: CalloutHit) {
        self.open = true;
        self.anchor = hit.rect;
        self.hint_byte = hit.hint_byte;
        self.current = Some(hit.alert);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.area = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.buttons.clear();
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.open && self.area.contains(x, y)
    }

    pub fn pick_at(&self, x: f32, y: f32) -> Option<(usize, Option<Alert>)> {
        if !self.open {
            return None;
        }
        self.buttons
            .iter()
            .find(|b| b.rect.contains(x, y))
            .map(|b| (self.hint_byte, b.action))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        anim_t: f32,
    ) {
        if !self.open {
            return;
        }
        let choices: [(Option<Alert>, &'static str); 6] = [
            (Some(Alert::Note), tr("Note · 提示", "Note")),
            (Some(Alert::Tip), tr("Tip · 技巧", "Tip")),
            (Some(Alert::Important), tr("Important · 重要", "Important")),
            (Some(Alert::Warning), tr("Warning · 警告", "Warning")),
            (Some(Alert::Caution), tr("Caution · 注意", "Caution")),
            (None, tr("转为普通引用", "Convert to Quote")),
        ];
        let width = 166.0_f32.min(viewport.w - 16.0);
        let height = choices.len() as f32 * Self::ROW_H + Self::PAD * 2.0;
        let x = self
            .anchor
            .x
            .clamp(8.0, (viewport.right() - width - 8.0).max(8.0));
        let y = (self.anchor.bottom() + 4.0).min((viewport.bottom() - height - 8.0).max(8.0));
        let area = Rect::new(x, y, width, height);
        self.area = area;
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        let _ = paint_animated_popover_sheet(
            frame,
            viewport,
            area,
            10.0,
            chrome.sheet_glass(),
            (area.x, area.y),
            -6.0,
            anim_t,
            |frame| {
                self.buttons.clear();
                for (i, &(choice, label)) in choices.iter().enumerate() {
                    let rect = Rect::new(
                        x + Self::PAD,
                        y + Self::PAD + i as f32 * Self::ROW_H,
                        width - Self::PAD * 2.0,
                        Self::ROW_H,
                    );
                    let active = choice.is_some() && choice == self.current;
                    self.buttons.push(HitBtn {
                        rect,
                        action: choice,
                        label,
                        active,
                        primary: false,
                        danger: false,
                    });
                }
                for btn in &self.buttons {
                    let hovered = cursor.is_some_and(|(cx, cy)| btn.rect.contains(cx, cy));
                    if hovered {
                        frame.rect_clipped(btn.rect, chrome.accent, 7.0, viewport);
                    } else if btn.active {
                        frame.rect_clipped(btn.rect, chrome.accent.alpha(0.16), 7.0, viewport);
                    }
                    let size = 12.5;
                    let metrics = frame.metrics(FontKind::Ui, size);
                    let ty = metrics.optical_baseline(btn.rect);
                    let color = if hovered {
                        Color::hex(0xffffff)
                    } else if btn.active {
                        chrome.accent
                    } else {
                        chrome.text_primary
                    };
                    frame.text(
                        FontKind::Ui,
                        size,
                        btn.rect.x + 10.0,
                        ty,
                        btn.label,
                        color,
                        btn.rect.intersect(viewport),
                    );
                }
            },
        );
    }
}

struct FieldState {
    label: &'static str,
    placeholder: &'static str,
    value: String,
    caret: Cursor,
    rect: Rect,
}

impl FieldState {
    fn new(label: &'static str, placeholder: &'static str, value: String) -> Self {
        let caret = Cursor::at_end(&value);
        Self {
            label,
            placeholder,
            value,
            caret,
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
        }
    }
}

enum ModalKind {
    Image {
        source_byte: usize,
        block_end: usize,
    },
    Link {
        range: Option<Range<usize>>,
    },
    PropertyValue {
        name: String,
        kind: PropertyKind,
    },
    PropertyAdd,
    PropertyRename {
        old_name: String,
    },
    PropertyAddItem {
        name: String,
    },
    CreateFile {
        parent: PathBuf,
    },
    CreateFolder {
        parent: PathBuf,
    },
    RenamePath {
        from: PathBuf,
    },
}

#[derive(Clone, Copy)]
enum ModalBtn {
    Confirm,
    Cancel,
    OpenUrl,
    RemoveLink,
}

/// Unified floating inspector modal for editing image attributes, link target/title, or properties.
#[derive(Default)]
pub(super) struct ObjectModal {
    kind: Option<ModalKind>,
    title: &'static str,
    fields: Vec<FieldState>,
    focus: usize,
    preedit: Preedit,
    area: Rect,
    buttons: Vec<HitBtn<ModalBtn>>,
}

impl ObjectModal {
    pub fn ime_focus(&self) -> (usize, usize) {
        (
            self.focus,
            self.fields
                .get(self.focus)
                .map_or(0, |field| field.caret.byte),
        )
    }

    pub fn is_open(&self) -> bool {
        self.kind.is_some()
    }

    pub fn is_composing(&self) -> bool {
        self.is_open() && !self.preedit.is_empty()
    }

    pub fn open_image(&mut self, info: ImageInfo) {
        self.kind = Some(ModalKind::Image {
            source_byte: info.source_byte,
            block_end: info.block_end,
        });
        self.title = tr("编辑图片属性", "Edit Image");
        self.fields = vec![
            FieldState::new(
                tr("图片说明 (Alt)", "Alt Text"),
                tr("输入替代文字...", "Enter alt text..."),
                info.alt,
            ),
            FieldState::new(
                tr("图片路径 / URL", "Image Path / URL"),
                tr("assets/... 或 https://...", "assets/... or https://..."),
                info.src,
            ),
            FieldState::new(
                tr("标题 (可选)", "Title (optional)"),
                tr("鼠标悬停标题...", "Optional tooltip title..."),
                info.title,
            ),
        ];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn open_link(
        &mut self,
        existing: Option<LinkInfo>,
        default_text: String,
        default_url: String,
    ) {
        let (range, text, url, title) = match existing {
            Some(info) => (Some(info.range), info.text, info.url, info.title),
            None => (None, default_text, default_url, String::new()),
        };
        let initial_focus = if !text.is_empty() && url.is_empty() {
            1
        } else {
            0
        };
        self.kind = Some(ModalKind::Link { range });
        self.title = if matches!(self.kind, Some(ModalKind::Link { range: Some(_) })) {
            tr("编辑链接", "Edit Link")
        } else {
            tr("插入链接", "Insert Link")
        };
        self.fields = vec![
            FieldState::new(
                tr("显示文字", "Display Text"),
                tr("链接文字...", "Link text..."),
                text,
            ),
            FieldState::new(tr("链接地址 (URL)", "URL"), "https://...", url),
            FieldState::new(
                tr("标题 (可选)", "Title (optional)"),
                tr("可选提示标题...", "Optional title..."),
                title,
            ),
        ];
        self.focus = initial_focus;
        self.preedit.clear();
    }

    pub fn open_property_value(&mut self, field: &PropertyField) {
        self.kind = Some(ModalKind::PropertyValue {
            name: field.name.clone(),
            kind: field.kind,
        });
        self.title = tr("编辑属性值", "Edit Property");
        let placeholder = match field.kind {
            PropertyKind::Number => tr("输入数字，如 42", "Enter a number, e.g. 42"),
            PropertyKind::Date => tr("输入日期，如 2026-01-01", "Enter a date, e.g. 2026-01-01"),
            PropertyKind::Url => tr("输入网址，如 https://...", "Enter URL, e.g. https://..."),
            PropertyKind::List | PropertyKind::MultiSelect => {
                tr("输入列表项，逗号分隔...", "Comma-separated items...")
            }
            PropertyKind::Checkbox => tr("true 或 false", "true or false"),
            _ => tr("输入属性值...", "Enter value..."),
        };
        self.fields = vec![FieldState::new(
            tr("属性值", "Value"),
            placeholder,
            field.input.clone(),
        )];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn open_property_add(&mut self) {
        self.kind = Some(ModalKind::PropertyAdd);
        self.title = tr("添加文档属性", "Add Document Property");
        self.fields = vec![
            FieldState::new(
                tr("属性名", "Property Name"),
                tr(
                    "如 author / tags / status...",
                    "e.g. author, tags, status...",
                ),
                String::new(),
            ),
            FieldState::new(
                tr("属性值", "Value"),
                tr(
                    "文本、数字、true/false 或逗号分隔列表...",
                    "Text, number, true/false, or comma-separated list...",
                ),
                String::new(),
            ),
        ];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn open_property_rename(&mut self, field: &PropertyField) {
        self.kind = Some(ModalKind::PropertyRename {
            old_name: field.name.clone(),
        });
        self.title = tr("重命名属性", "Rename Property");
        self.fields = vec![FieldState::new(
            tr("新属性名", "New Name"),
            tr("输入属性名...", "Enter property name..."),
            field.name.clone(),
        )];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn open_property_add_item(&mut self, name: String) {
        self.kind = Some(ModalKind::PropertyAddItem { name });
        self.title = tr("添加列表项", "Add List Item");
        self.fields = vec![FieldState::new(
            tr("新标签 / 列表项", "New Tag / Item"),
            tr("输入内容...", "Enter item..."),
            String::new(),
        )];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn open_create_file(&mut self, parent: PathBuf) {
        self.kind = Some(ModalKind::CreateFile { parent });
        self.title = tr("新建文件", "New File");
        self.fields = vec![FieldState::new(
            tr(
                "文件名（无扩展名默认 .md）",
                "File Name (.md added if omitted)",
            ),
            tr("例如 notes.md 或 main.rs...", "e.g. notes.md or main.rs..."),
            String::new(),
        )];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn open_create_folder(&mut self, parent: PathBuf) {
        self.kind = Some(ModalKind::CreateFolder { parent });
        self.title = tr("新建文件夹", "New Folder");
        self.fields = vec![FieldState::new(
            tr("文件夹名称", "Folder Name"),
            tr("输入文件夹名...", "Enter folder name..."),
            String::new(),
        )];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn open_rename_path(&mut self, from: PathBuf, current_name: String) {
        self.kind = Some(ModalKind::RenamePath { from });
        self.title = tr("重命名", "Rename");
        self.fields = vec![FieldState::new(
            tr("新名称", "New Name"),
            tr("输入新文件名...", "Enter new name..."),
            current_name,
        )];
        self.focus = 0;
        self.preedit.clear();
    }

    pub fn close(&mut self) {
        self.kind = None;
        self.fields.clear();
        self.preedit.clear();
        self.area = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.buttons.clear();
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.is_open() && self.area.contains(x, y)
    }

    pub fn ime_rect(&self) -> Option<Rect> {
        let rect = self.fields.get(self.focus)?.caret.rect;
        (rect.w > 0.0 && rect.h > 0.0).then_some(rect)
    }

    pub fn set_preedit(&mut self, text: String, end: Option<usize>) {
        if self.is_open() {
            self.preedit.set(text, end);
        }
    }

    pub fn commit_preedit(&mut self, text: &str) {
        self.preedit.clear();
        if !text.is_empty() {
            self.insert_str(text);
        }
    }

    pub fn cancel_preedit(&mut self) {
        self.preedit.clear();
    }

    pub fn insert_str(&mut self, text: &str) {
        let clean = text.replace(['\r', '\n'], "");
        if clean.is_empty() {
            return;
        }
        if let Some(field) = self.fields.get_mut(self.focus) {
            field.caret.insert(&mut field.value, &clean);
        }
    }

    pub fn drag(&mut self, x: f32, renderer: &lume_markdown_renderer::Renderer) -> bool {
        self.fields
            .get_mut(self.focus)
            .is_some_and(|field| field.caret.drag(&field.value, x, renderer))
    }

    pub fn release(&mut self) {
        for field in &mut self.fields {
            field.caret.release();
        }
    }

    pub fn restore(&mut self, redo: bool) -> bool {
        self.fields
            .get_mut(self.focus)
            .is_some_and(|field| field.caret.restore(&mut field.value, redo))
    }

    pub fn select_all(&mut self) {
        if let Some(field) = self.fields.get_mut(self.focus) {
            field.caret.select_all(&field.value);
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        let field = self.fields.get(self.focus)?;
        field.caret.selected(&field.value)
    }

    pub fn handle_key(&mut self, key: NamedKey, ctrl: bool, shift: bool) -> Option<ModalCommit> {
        if !self.is_open() {
            return None;
        }
        match key {
            NamedKey::Space if !ctrl => {
                self.insert_str(" ");
                None
            }
            NamedKey::Escape => Some(ModalCommit::Cancel),
            NamedKey::Enter => Some(self.build_confirm()),
            NamedKey::Tab => {
                if !self.fields.is_empty() {
                    self.focus = if shift {
                        (self.focus + self.fields.len() - 1) % self.fields.len()
                    } else {
                        (self.focus + 1) % self.fields.len()
                    };
                    self.preedit.clear();
                }
                None
            }
            _ => {
                if let Some(field) = self.fields.get_mut(self.focus) {
                    field.caret.key(&mut field.value, key, ctrl, shift);
                }
                None
            }
        }
    }

    pub fn handle_pointer(
        &mut self,
        x: f32,
        y: f32,
        renderer: Option<&lume_markdown_renderer::Renderer>,
        extend: bool,
    ) -> Option<ModalCommit> {
        if !self.contains(x, y) {
            return Some(ModalCommit::Cancel);
        }
        for (idx, field) in self.fields.iter_mut().enumerate() {
            if field.rect.contains(x, y) {
                self.focus = idx;
                field.caret.click(&field.value, x, renderer, extend);
                self.preedit.clear();
                return None;
            }
        }
        let clicked = self
            .buttons
            .iter()
            .find(|b| b.rect.contains(x, y))
            .map(|b| b.action)?;
        match clicked {
            ModalBtn::Confirm => Some(self.build_confirm()),
            ModalBtn::Cancel => Some(ModalCommit::Cancel),
            ModalBtn::OpenUrl => {
                let url = self
                    .fields
                    .get(1)
                    .map(|f| f.value.trim().to_owned())
                    .unwrap_or_default();
                if url.is_empty() {
                    None
                } else {
                    Some(ModalCommit::OpenUrl(url))
                }
            }
            ModalBtn::RemoveLink => {
                if let Some(ModalKind::Link { range: Some(range) }) = &self.kind {
                    Some(ModalCommit::RemoveLink(range.clone()))
                } else {
                    Some(ModalCommit::Cancel)
                }
            }
        }
    }

    fn build_confirm(&self) -> ModalCommit {
        match &self.kind {
            Some(ModalKind::Image {
                source_byte,
                block_end,
            }) => ModalCommit::UpdateImage {
                source_byte: *source_byte,
                block_end: *block_end,
                alt: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
                src: self
                    .fields
                    .get(1)
                    .map_or_else(String::new, |f| f.value.clone()),
                title: self
                    .fields
                    .get(2)
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::Link { range }) => ModalCommit::UpdateLink {
                range: range.clone(),
                text: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
                url: self
                    .fields
                    .get(1)
                    .map_or_else(String::new, |f| f.value.clone()),
                title: self
                    .fields
                    .get(2)
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::PropertyValue { name, kind }) => ModalCommit::SetProperty {
                name: name.clone(),
                kind: *kind,
                value: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::PropertyAdd) => ModalCommit::AddProperty {
                name: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
                value: self
                    .fields
                    .get(1)
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::PropertyRename { old_name }) => ModalCommit::RenameProperty {
                old_name: old_name.clone(),
                new_name: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::PropertyAddItem { name }) => ModalCommit::AddPropertyItem {
                name: name.clone(),
                item: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::CreateFile { parent }) => ModalCommit::CreateFile {
                parent: parent.clone(),
                name: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::CreateFolder { parent }) => ModalCommit::CreateFolder {
                parent: parent.clone(),
                name: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            Some(ModalKind::RenamePath { from }) => ModalCommit::RenamePath {
                from: from.clone(),
                new_name: self
                    .fields
                    .first()
                    .map_or_else(String::new, |f| f.value.clone()),
            },
            None => ModalCommit::Cancel,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        anim_t: f32,
    ) {
        let Some(kind) = &self.kind else {
            return;
        };
        let is_existing_link = matches!(kind, ModalKind::Link { range: Some(_) });
        let width = 388.0_f32.min(viewport.w - 28.0);
        if width < 220.0 {
            return;
        }
        let pad = 14.0;
        let title_h = 26.0;
        let field_block_h = 48.0;
        let footer_h = 34.0;
        let height = pad * 2.0 + title_h + self.fields.len() as f32 * field_block_h + footer_h;

        let x = viewport.x + (viewport.w - width) * 0.5;
        let y = (viewport.y + (viewport.h - height) * 0.28)
            .clamp(16.0, (viewport.bottom() - height - 16.0).max(16.0));
        let area = Rect::new(x, y, width, height);
        self.area = area;

        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        paint_modal_backdrop(
            frame,
            viewport,
            style.dark,
            interface_style,
            0.44,
            0.16,
            8.0,
            anim_t,
        );
        let _ = paint_animated_modal_sheet(
            frame,
            viewport,
            area,
            18.0,
            chrome.modal_sheet_glass(),
            14.0,
            anim_t,
            |frame| {
                self.paint_inner(
                    frame,
                    viewport,
                    style,
                    cursor,
                    is_existing_link,
                    x,
                    y,
                    width,
                    pad,
                    title_h,
                    field_block_h,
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
        cursor: Option<(f32, f32)>,
        is_existing_link: bool,
        x: f32,
        y: f32,
        width: f32,
        pad: f32,
        title_h: f32,
        field_block_h: f32,
    ) {
        let mut cy = y + pad;
        let title_metrics = frame.metrics(FontKind::Ui, 14.0);
        frame.text(
            FontKind::Ui,
            14.0,
            x + pad,
            title_metrics.optical_baseline(Rect::new(x + pad, cy, width - pad * 2.0, title_h)),
            self.title,
            style.foreground,
            viewport,
        );
        cy += title_h + 2.0;

        let inner_w = width - pad * 2.0;
        for (idx, field) in self.fields.iter_mut().enumerate() {
            let lbl_metrics = frame.metrics(FontKind::Ui, 11.5);
            frame.text(
                FontKind::Ui,
                11.5,
                x + pad,
                cy + lbl_metrics.ascent + 1.0,
                field.label,
                style.muted,
                viewport,
            );
            field.rect = Rect::new(x + pad, cy + 16.0, inner_w, 28.0);
            field.caret.paint(
                frame,
                field.rect,
                viewport,
                style,
                &field.value,
                &self.preedit,
                field.placeholder,
                self.focus == idx,
                8.0,
            );
            cy += field_block_h;
        }

        self.buttons.clear();
        let btn_y = cy + 6.0;
        let btn_h = 28.0;
        let ok_rect = Rect::new(x + width - pad - 68.0, btn_y, 68.0, btn_h);
        let cancel_rect = Rect::new(ok_rect.x - 68.0 - 6.0, btn_y, 68.0, btn_h);
        self.buttons.push(HitBtn {
            rect: ok_rect,
            action: ModalBtn::Confirm,
            label: tr("确定", "OK"),
            active: false,
            primary: true,
            danger: false,
        });
        self.buttons.push(HitBtn {
            rect: cancel_rect,
            action: ModalBtn::Cancel,
            label: tr("取消", "Cancel"),
            active: false,
            primary: false,
            danger: false,
        });
        if is_existing_link {
            let open_rect = Rect::new(x + pad, btn_y, 58.0, btn_h);
            let rm_rect = Rect::new(open_rect.right() + 6.0, btn_y, 88.0, btn_h);
            self.buttons.push(HitBtn {
                rect: open_rect,
                action: ModalBtn::OpenUrl,
                label: tr("打开", "Open"),
                active: false,
                primary: false,
                danger: false,
            });
            self.buttons.push(HitBtn {
                rect: rm_rect,
                action: ModalBtn::RemoveLink,
                label: tr("移除链接", "Unlink"),
                active: false,
                primary: false,
                danger: true,
            });
        }

        for btn in &self.buttons {
            paint_button(frame, btn, viewport, style, cursor, 12.0);
        }
    }
}

/// Paints a compact bottom-left status hint pill (link hover URL or inline math preview).
pub(super) fn paint_hint_pill(
    frame: &mut Frame<'_>,
    viewport: Rect,
    style: MarkdownStyle,
    interface_style: InterfaceStyle,
    text: &str,
) {
    if text.is_empty() || viewport.w < 200.0 {
        return;
    }
    let size = 11.5;
    let max_w = (viewport.w - 120.0).max(80.0);
    let mut display: String = text.chars().take(96).collect();
    while !display.is_empty() && frame.measure(FontKind::Ui, size, &display) + 20.0 > max_w {
        display.pop();
    }
    if display.is_empty() {
        return;
    }
    let w = frame.measure(FontKind::Ui, size, &display) + 18.0;
    let h = 24.0;
    let rect = Rect::new(14.0, (viewport.bottom() - h - 10.0).max(8.0), w, h);
    let chrome = LumeChrome::for_theme(style.dark, interface_style);
    frame.glass_surface(rect, 7.0, chrome.floating_control_glass(), viewport);
    let metrics = frame.metrics(FontKind::Ui, size);
    let ty = metrics.optical_baseline(rect);
    frame.text(
        FontKind::Ui,
        size,
        rect.x + 9.0,
        ty,
        &display,
        chrome.text_secondary,
        rect.intersect(viewport),
    );
}

fn paint_card(
    frame: &mut Frame<'_>,
    area: Rect,
    clip: Rect,
    style: MarkdownStyle,
    interface_style: InterfaceStyle,
    radius: f32,
    sheet: bool,
) {
    let chrome = LumeChrome::for_theme(style.dark, interface_style);
    let spec = if sheet {
        chrome.sheet_glass()
    } else {
        chrome.floating_control_glass()
    };
    frame.glass_surface(area, radius, spec, clip);
}

fn paint_button<T>(
    frame: &mut Frame<'_>,
    btn: &HitBtn<T>,
    clip: Rect,
    style: MarkdownStyle,
    cursor: Option<(f32, f32)>,
    size: f32,
) {
    let hovered = cursor.is_some_and(|(cx, cy)| btn.rect.contains(cx, cy));
    let danger_color = Color::hex(if style.dark { 0xff6b6b } else { 0xd6336c });
    if btn.primary {
        frame.rect_clipped(
            btn.rect,
            style.accent.alpha(if hovered { 0.95 } else { 0.85 }),
            6.0,
            clip,
        );
    } else if btn.active {
        frame.rect_clipped(btn.rect, style.accent.alpha(0.22), 6.0, clip);
    } else if btn.danger && hovered {
        frame.rect_clipped(btn.rect, danger_color.alpha(0.18), 6.0, clip);
    } else if hovered {
        frame.rect_clipped(btn.rect, style.foreground.alpha(0.10), 6.0, clip);
    } else {
        frame.rect_clipped(btn.rect, style.foreground.alpha(0.04), 6.0, clip);
    }
    let text_w = frame.measure(FontKind::Ui, size, btn.label);
    let metrics = frame.metrics(FontKind::Ui, size);
    let tx = btn.rect.x + (btn.rect.w - text_w) * 0.5;
    let ty = metrics.optical_baseline(btn.rect);
    let color = if btn.primary {
        Color::hex(0xffffff)
    } else if btn.danger {
        danger_color
    } else if btn.active {
        style.accent
    } else {
        style.foreground
    };
    frame.text(
        FontKind::Ui,
        size,
        tx,
        ty,
        btn.label,
        color,
        btn.rect.intersect(clip),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_lang_picker_filters_highlights_current_and_supports_custom_identifier() {
        let mut picker = CodeLangPicker::default();
        picker.open(Rect::new(100.0, 120.0, 72.0, 22.0), 42, "rust".into());
        assert!(picker.is_open());
        assert_eq!(picker.fence_byte(), Some(42));
        assert!(
            picker
                .filtered
                .get(picker.selected)
                .is_some_and(|c| c.id == "rust" && c.is_current)
        );

        picker.insert_str("py");
        assert!(
            picker.filtered.first().is_some_and(|c| c.id == "python"),
            "typing 'py' should rank Python first"
        );
        assert_eq!(
            picker.handle_key(NamedKey::Enter, false, false),
            Some(LangPickerAction::Pick {
                fence_byte: 42,
                lang: "python".into(),
            })
        );
        assert!(!picker.is_open());

        picker.open(Rect::new(100.0, 120.0, 72.0, 22.0), 42, "rust".into());
        picker.insert_str("ziglang");
        assert_eq!(
            picker.handle_key(NamedKey::Enter, false, false),
            Some(LangPickerAction::Pick {
                fence_byte: 42,
                lang: "ziglang".into(),
            })
        );
    }
}
