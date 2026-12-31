//! Embeddable native Markdown editing and rendering for Lume.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

use lume_markdown::Markdown;
use lume_markdown::properties::{self, PanelLabels};
use lume_richtext::{
    Key, Laid, LayoutInput, LayoutLiveKey, LiveLeaf, Memo, TableBar, TableHit, TableSelection,
};
use ropey::Rope;

pub use lume_markdown::properties::control::{NestedAction, PropertyControl, RowAction};
pub use lume_markdown::properties::{Field as PropertyField, Kind as PropertyKind};
pub use lume_markdown::search_emojis;
pub use lume_plugin::{
    CommandContribution, DecorationTone, FileDecorationContribution, LoadedPlugin, LoadedTheme,
    PanelActionButton, PanelContribution, PanelItemAction, PanelPosition, PanelSectionContribution,
    PanelSectionKind, PluginKind, PluginRegistry, PreviewFormat, StatusItemContribution,
    SyntaxPalette, discover_bundled_plugins_dir, expand_exec_template, expand_text_template,
    extract_item_head, extract_item_tail, parse_porcelain_file_badges,
};
pub use lume_render::{
    Color, FontKind, FontSet, FontSpec, Frame, GlassSpec, Rect, Renderer, Snapshot,
};
pub use lume_richtext::{Alert, TableBar as TableScrollBar, TableColResize};
pub use lume_syntax::{
    Language, detect as detect_language, detect_with_first_line as detect_language_with_first_line,
    find as find_language, languages as syntax_languages, resolve_fence as resolve_code_language,
};
pub use lume_theme::TypesetStyle;

mod document_edit;
mod editor;
mod export;
mod images;
mod objects;
mod paint;
mod search;
mod source_view;
mod style;
mod table_edit;

pub use editor::{
    ActiveFormats, DocumentStats, EditMode, HeadingItem, InlineFormat, LineEnding, MarkdownEditor,
    Motion, ParagraphKind, Selection, WritingCommand,
};
pub use export::{ExportImage, encode_pdf_from_rgba, export_html, rasterize_document};
use images::Images;
pub use images::MarkdownImage;
pub use objects::{
    CalloutHit, CodeHit, ImageAlign, ImageHit, ImageInfo, ImageWidth, LinkInfo, ObjectKind,
    SourceObject,
};
pub use search::{SearchMatch, SearchOptions};
pub use source_view::CodeEditorOptions;
pub use style::{InterfaceStyle, LumeChrome, MarkdownStyle};
use style::{code_color, fenced_code_color};

struct EditLayout<'a> {
    rope: &'a Rope,
    live: Option<&'a LiveLeaf>,
    preedit: &'a str,
    selection: Range<usize>,
    table_selection: Option<&'a TableSelection<()>>,
    search: &'a search::SearchState,
    selected_image: Option<usize>,
    upstream: Option<usize>,
    caret_byte: Option<usize>,
}

/// Geometry of a laid-out document.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutMetrics {
    /// Width of the centered writing column, excluding outer margins.
    pub content_width: f32,
    /// Height of the complete document, including top and bottom padding.
    pub content_height: f32,
}

impl LayoutMetrics {
    /// Largest vertical scroll offset for a viewport of the given height.
    pub fn max_scroll(self, viewport_height: f32) -> f32 {
        (self.content_height - viewport_height.max(0.0)).max(0.0)
    }
}

/// Result of painting a viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintedView {
    /// Geometry of the entire document.
    pub metrics: LayoutMetrics,
    /// Vertical scroll offset actually painted, clamped to the document bounds.
    pub scroll_y: f32,
}

#[derive(Clone, Copy)]
struct View {
    viewport: Rect,
    clip: Rect,
    scroll_y: f32,
}

/// Markdown render state for one document.
pub struct MarkdownRenderer {
    parsed: Markdown,
    source_len: usize,
    bom_bytes: usize,
    style: MarkdownStyle,
    layout: Option<Laid>,
    layout_dirty: bool,
    memo: Memo,
    last_view: Option<View>,
    table_hits: Vec<TableHit>,
    table_bars: Vec<TableBar>,
    image_hits: Vec<ImageHit>,
    code_hits: Vec<CodeHit>,
    callout_hits: Vec<(Rect, usize)>,
    property_controls: Vec<(Rect, PropertyControl)>,
    table_widths: HashMap<usize, Vec<f32>>,
    table_widths_rev: u64,
    last_table_widths_rev: u64,
    code_line_numbers: bool,
    properties_open: bool,
    properties_source_mode: bool,
    last_properties_state: Option<(bool, bool)>,
    editable: bool,
    live_key: Option<LayoutLiveKey>,
    images: Images,
    toggled_details: HashSet<u64>,
}

impl Default for MarkdownRenderer {
    fn default() -> Self {
        Self::new("")
    }
}

impl MarkdownRenderer {
    /// Parses the given Markdown document.
    pub fn new(markdown: &str) -> Self {
        let (parsed, bom_bytes) = parse_source(markdown);
        Self {
            parsed,
            source_len: markdown.len(),
            bom_bytes,
            style: MarkdownStyle::default(),
            layout: None,
            layout_dirty: true,
            memo: Memo::default(),
            last_view: None,
            table_hits: Vec::new(),
            table_bars: Vec::new(),
            image_hits: Vec::new(),
            code_hits: Vec::new(),
            callout_hits: Vec::new(),
            property_controls: Vec::new(),
            table_widths: HashMap::new(),
            table_widths_rev: 0,
            last_table_widths_rev: 0,
            code_line_numbers: false,
            properties_open: true,
            properties_source_mode: false,
            last_properties_state: None,
            editable: false,
            live_key: None,
            images: Images::default(),
            toggled_details: HashSet::new(),
        }
    }

    /// Replaces the source document. Call when the host's source changes.
    ///
    /// Compatible blocks from the old layout are available for reuse on the
    /// next layout pass. Previous hit-test results are invalidated immediately.
    pub fn set_markdown(&mut self, markdown: &str) {
        (self.parsed, self.bom_bytes) = parse_source(markdown);
        self.source_len = markdown.len();
        self.toggled_details.clear();
        self.table_widths.clear();
        self.table_widths_rev = self.table_widths_rev.wrapping_add(1);
        self.properties_source_mode = false;
        self.layout_dirty = true;
        self.last_view = None;
        self.clear_hits();
    }

    fn update(&mut self, rope: &Rope, edit: Option<(Range<usize>, Range<usize>)>) {
        let local = edit.is_some_and(|(old, new)| {
            lume_markdown::reparse_local_in_place(
                &mut self.parsed,
                old,
                new,
                rope.len_bytes(),
                |byte| rope.byte_to_line(byte),
                |range| rope.byte_slice(range).to_string(),
            )
        });
        if !local {
            self.parsed = lume_markdown::parse_with_line_breaks(&rope.to_string(), true);
        }
        self.source_len = rope.len_bytes() + self.bom_bytes;
        self.layout_dirty = true;
        self.last_view = None;
        self.clear_hits();
    }

    /// Returns each image destination once, in the document's display order.
    pub fn image_destinations(&self) -> Vec<&str> {
        images::destinations(&self.parsed.blocks)
    }

    /// Returns the Markdown image root override, if declared in YAML front matter.
    pub fn image_root(&self) -> Option<&str> {
        self.parsed
            .properties
            .as_ref()?
            .1
            .iter()
            .find(|field| field.name == "typora-root-url")
            .map(|field| field.input.as_str())
            .filter(|root| !root.is_empty())
    }

    /// Registers host-decoded image pixels for a Markdown destination.
    pub fn set_image(&mut self, destination: &str, image: Option<MarkdownImage>) {
        if self.images.set(destination, image) {
            self.last_view = None;
            self.clear_hits();
        }
    }

    /// Discards all host-supplied image resources for this document.
    pub fn clear_images(&mut self) {
        if self.images.clear() {
            self.last_view = None;
            self.clear_hits();
        }
    }

    /// Returns the active style.
    pub fn style(&self) -> MarkdownStyle {
        self.style
    }

    /// Changes typography or colors.
    pub fn set_style(&mut self, style: MarkdownStyle) {
        if self.style != style {
            self.style = style;
            self.invalidate_fonts();
        }
    }

    /// Clears geometry and font measurements after the host changes fonts.
    pub fn invalidate_fonts(&mut self) {
        self.layout = None;
        self.layout_dirty = true;
        self.memo = Memo::default();
        self.last_view = None;
        self.clear_hits();
    }

    /// Lays out the document for a viewport size in logical pixels.
    ///
    /// Repeated calls for the same size reuse the layout. The frame provides
    /// the actual font metrics, so it must use the fonts used for painting.
    pub fn layout(&mut self, frame: &mut Frame<'_>, width: f32, height: f32) -> LayoutMetrics {
        self.layout_view(frame, width, height, None)
    }

    fn layout_view(
        &mut self,
        frame: &mut Frame<'_>,
        width: f32,
        height: f32,
        edit: Option<&EditLayout<'_>>,
    ) -> LayoutMetrics {
        if !valid_extent(width) || !valid_extent(height) {
            return LayoutMetrics::default();
        }

        let style = self.style;
        let padding = style.padding.max(0.0).min(width / 3.0);
        let content_width = (width - padding * 2.0)
            .min(f32::from(style.typography.content_width.unwrap_or(720)))
            .max(1.0);
        let typography = style.typography;
        let key = Key {
            width: content_width,
            base: typography.font_size.unwrap_or(16.0).clamp(8.0, 72.0),
            line_height: typography.line_height,
            paragraph_gap: typography.paragraph_gap,
            letter_spacing: typography.letter_spacing,
            fonts: 0,
            theme_rev: 0,
            text: style.foreground,
            background: style.background,
            images: self.images.revision,
            numbers: self.code_line_numbers,
            tall: height,
            horizontal_scroll: true,
        };

        let live_key = edit.and_then(|state| state.live.map(|leaf| leaf.key(state.preedit)));
        let props_state = self
            .parsed
            .properties
            .as_ref()
            .map(|_| (self.properties_open, self.properties_source_mode));
        if self.layout_dirty
            || self.editable != edit.is_some()
            || self.live_key != live_key
            || self.last_table_widths_rev != self.table_widths_rev
            || self.last_properties_state != props_state
            || self.layout.as_ref().is_none_or(|laid| laid.key != key)
        {
            let old_layout = self.layout.take();
            let reusable_blocks = old_layout
                .as_ref()
                .filter(|laid| laid.key == key)
                .map(Laid::clone_blocks)
                .unwrap_or_default();
            let properties_block = self.parsed.properties.as_ref().map(|(_, fields)| {
                let raw_yaml = self.properties_source_mode.then(|| {
                    edit.and_then(|state| {
                        let full = state.rope.to_string();
                        properties::source_range(&full)
                            .map(|r| full[r].trim_end_matches('\n').to_owned())
                    })
                    .unwrap_or_default()
                });
                let labels = PanelLabels {
                    title: "属性",
                    source_done: "完成",
                    source_cancel: "取消",
                    view_source: "YAML",
                    empty_value: "空",
                    add: "添加属性",
                    add_item: "添加项",
                    tab_fields: "字段",
                    tab_yaml: "YAML",
                    unsupported_value: "复杂 YAML（已保留）",
                    format_date: None,
                };
                properties::panel_with_labels(fields, raw_yaml, self.properties_open, &labels)
            });
            let inputs = LayoutInput {
                style: &typography,
                rope: edit.map(|state| state.rope),
                preedit: edit.map_or("", |state| state.preedit),
                surface: style.background,
                accent: style.accent,
                colors: style.colors(),
                dark: style.dark,
                token: &|token| fenced_code_color(style, token),
                images: &self.images,
                image_path: &|url| self.images.contains(url).then(|| PathBuf::from(url)),
                memo: &mut self.memo,
                toggled: &self.toggled_details,
                editable: edit.is_some(),
                checked: true,
                properties: properties_block,
                decorations: None,
                table_widths: (!self.table_widths.is_empty()).then_some(&self.table_widths),
                table_widths_rev: self.table_widths_rev,
            };
            let (mut laid, _) = Laid::build(
                inputs,
                frame,
                &self.parsed,
                key,
                self.parsed.len,
                edit.and_then(|state| state.live),
                reusable_blocks,
                None,
                None,
            );
            laid.restore_hscroll_from(old_layout.as_ref());
            self.layout = Some(laid);
            self.layout_dirty = false;
            self.editable = edit.is_some();
            self.live_key = live_key;
            self.last_table_widths_rev = self.table_widths_rev;
            self.last_properties_state = props_state;
            self.last_view = None;
            self.clear_hits();
        }

        let laid = self.layout.as_ref().expect("layout built above");
        LayoutMetrics {
            content_width,
            content_height: laid.height + padding * 2.0,
        }
    }

    /// Paints a clipped viewport and returns the effective vertical scroll.
    ///
    /// The renderer computes the layout if needed. Pass the returned scroll
    /// offset back into the host's scroll state after a resize or source change.
    pub fn paint(&mut self, frame: &mut Frame<'_>, viewport: Rect, scroll_y: f32) -> PaintedView {
        self.paint_view(frame, viewport, scroll_y, None)
    }

    fn paint_view(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        scroll_y: f32,
        edit: Option<EditLayout<'_>>,
    ) -> PaintedView {
        let metrics = self.layout_view(frame, viewport.w, viewport.h, edit.as_ref());
        let scroll_y = if scroll_y.is_finite() {
            scroll_y.clamp(0.0, metrics.max_scroll(viewport.h))
        } else {
            0.0
        };
        self.last_view = None;
        self.clear_hits();
        if metrics.content_width == 0.0 || !viewport.x.is_finite() || !viewport.y.is_finite() {
            return PaintedView { metrics, scroll_y };
        }

        let clip = viewport.intersect(frame.bounds());
        if valid_extent(clip.w) && valid_extent(clip.h) {
            let left = column_left(viewport, metrics.content_width);
            let padding = self.style.padding.max(0.0).min(viewport.w / 3.0);
            let laid = self.layout.as_mut().expect("viewport has a layout");
            let upstream = edit.as_ref().and_then(|state| state.upstream);
            laid.place(left, padding, upstream);
            laid.set_viewport(viewport.x - left + 12.0, viewport.right() - left - 12.0);
            if let Some(caret_byte) = edit.as_ref().and_then(|state| state.caret_byte) {
                laid.follow_caret(caret_byte);
            }
            let table_selection = edit.as_ref().and_then(|state| state.table_selection);
            let selected_image = edit.as_ref().and_then(|state| state.selected_image);
            let search = edit.as_ref().map(|state| state.search);
            let selection = edit
                .filter(|state| state.table_selection.is_none())
                .map(|state| state.selection)
                .filter(|range| !range.is_empty());
            let hits = paint::paint(
                frame,
                laid,
                viewport,
                clip,
                scroll_y,
                self.style,
                selection,
                table_selection,
                search,
                selected_image,
                &self.images,
            );
            self.table_hits = hits.tables;
            self.table_bars = hits.table_bars;
            self.image_hits = hits.images;
            self.code_hits = hits.codes;
            self.callout_hits = hits.callouts;
            self.property_controls = hits.property_controls;
            self.last_view = Some(View {
                viewport,
                clip,
                scroll_y,
            });
        }
        PaintedView { metrics, scroll_y }
    }

    /// Returns a visible link destination at a logical point in the last painted viewport.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&str> {
        self.destination_at(x, y).filter(|url| {
            !url.starts_with(lume_richtext::DETAILS) && !url.starts_with(lume_richtext::CALLOUT)
        })
    }

    /// Maps a normalized heading or footnote fragment to a document scroll offset.
    pub fn anchor_scroll(&self, fragment: &str) -> Option<f32> {
        self.last_view?;
        self.layout
            .as_ref()?
            .anchor_top(fragment.trim_start_matches('#'))
    }

    /// Expands or collapses the native HTML details block at a logical viewport point.
    pub fn toggle_details_at(&mut self, x: f32, y: f32) -> bool {
        let id = self
            .destination_at(x, y)
            .and_then(|url| url.strip_prefix(lume_richtext::DETAILS))
            .and_then(|id| u64::from_str_radix(id, 16).ok());
        let Some(id) = id else {
            return false;
        };
        if !self.toggled_details.remove(&id) {
            self.toggled_details.insert(id);
        }
        self.layout = None;
        self.last_view = None;
        self.clear_hits();
        true
    }

    fn clear_hits(&mut self) {
        self.table_hits.clear();
        self.table_bars.clear();
        self.image_hits.clear();
        self.code_hits.clear();
        self.callout_hits.clear();
        self.property_controls.clear();
    }

    fn destination_at(&self, x: f32, y: f32) -> Option<&str> {
        let view = self.last_view?;
        if !view.clip.contains(x, y) {
            return None;
        }
        let laid = self.layout.as_ref()?;
        let (index, y) = laid.place_at(y - laid.origin_y(view.viewport.y, view.scroll_y))?;
        let x = x - laid.column_bounds().0;
        laid.block_at(index)?
            .items()
            .iter()
            .enumerate()
            .rev()
            .find_map(|(k, item)| match item {
                lume_typeset::Item::Link { rect, url, .. } => {
                    let (shift_x, _) = laid.shift(index, k);
                    rect.contains(x + shift_x, y).then_some(url.as_ref())
                }
                _ => None,
            })
    }

    /// Maps a logical-pixel point in the last painted view to the source.
    ///
    /// The returned value includes a leading UTF-8 BOM when one was passed to
    /// the renderer. Points outside the clip or without source text return
    /// no position.
    pub fn source_at(&self, x: f32, y: f32) -> Option<usize> {
        let view = self.last_view?;
        if !view.clip.contains(x, y) {
            return None;
        }
        let laid = self.layout.as_ref()?;
        if !laid.in_content_at(view.viewport.y, view.scroll_y, x, y) {
            return None;
        }
        laid.source_at(view.viewport.y, view.scroll_y, x, y)
            .map(|at| at + self.bom_bytes)
            .filter(|&at| at <= self.source_len)
    }
}

fn parse_source(markdown: &str) -> (Markdown, usize) {
    let body = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    (
        lume_markdown::parse_with_line_breaks(body, true),
        markdown.len() - body.len(),
    )
}

fn valid_extent(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

fn column_left(viewport: Rect, content_width: f32) -> f32 {
    viewport.x + (viewport.w - content_width) * 0.5
}
