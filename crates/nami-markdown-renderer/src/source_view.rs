//! Native Markdown source-view layout, syntax highlighting and painting.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use lume_core::Selection;
use lume_core::text::{MAX_LINE_BYTES, MAX_LINE_CHARS};
use lume_render::{Color, Faux, FontKind, Frame, Rect, Stroke};
use lume_syntax::{Language, LineState, Token, TokenKind, highlight_line};
use ropey::Rope;

use crate::search::{SearchMatch, search_colors};
use crate::{LayoutMetrics, MarkdownStyle, PaintedView, code_color};

const FOLD_GUTTER_W: f32 = 16.0;
const GUTTER_GAP: f32 = 18.0;
const SOURCE_PAD_X: f32 = 10.0;
const SOURCE_PAD_Y: f32 = 14.0;

/// Configuration controlling Source View & standalone Code Editor formatting and display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodeEditorOptions {
    /// Tab / indentation display & insertion width in columns (`2`, `4`, or `8`).
    pub indent_width: u8,
    /// When `true`, pressing `Tab` and smart `Enter` insert literal `\t` characters instead of spaces.
    pub use_tabs: bool,
    /// Automatically closes matching brackets and quotes (`()`, `[]`, `{}`, `""`, `''`, backticks).
    pub auto_close_pairs: bool,
    /// Wraps long lines to fit the editor column width when `true`.
    pub soft_wrap: bool,
    /// Highlights the active caret line across the editor row when `true`.
    pub highlight_active_line: bool,
    /// Highlights matching `() [] {}` bracket pairs around the caret when `true`.
    pub match_brackets: bool,
    /// Renders subtle centered dot (`·`) and tab arrow (`→`) indicators for whitespace characters.
    pub show_whitespace: bool,
    /// Displays line numbers in the Code / Source Editor gutter.
    pub show_line_numbers: bool,
    /// Explicit monospace code font size in logical pixels (`None` follows body size × `0.92`).
    pub font_size: Option<f32>,
}

impl Default for CodeEditorOptions {
    fn default() -> Self {
        Self {
            indent_width: 4,
            use_tabs: false,
            auto_close_pairs: true,
            soft_wrap: true,
            highlight_active_line: true,
            match_brackets: true,
            show_whitespace: false,
            show_line_numbers: true,
            font_size: None,
        }
    }
}

impl CodeEditorOptions {
    /// Returns the sanitized indentation width in columns (`2..=8`).
    pub const fn normalized_indent_width(self) -> usize {
        let w = self.indent_width;
        if w < 2 {
            2
        } else if w > 8 {
            8
        } else {
            w as usize
        }
    }

    /// Returns one indentation unit (`"\t"` when `use_tabs`, or `indent_width` spaces).
    pub fn indent_unit(self) -> String {
        if self.use_tabs {
            "\t".to_owned()
        } else {
            " ".repeat(self.normalized_indent_width())
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct CacheKey {
    revision: u64,
    text_width_bits: u32,
    font_size_bits: u32,
    line_height_bits: u32,
    language_id: &'static str,
    indent_width: u8,
    soft_wrap: bool,
    show_line_numbers: bool,
}

impl CacheKey {
    fn same_geometry(self, other: Self) -> bool {
        Self {
            revision: other.revision,
            ..self
        } == other
    }
}

#[derive(Clone, Copy)]
struct DirtyRows {
    revision: u64,
    // The part between these unchanged edges must be rebuilt.
    prefix_chars: usize,
    suffix_chars: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct VisualRow {
    line: usize,
    first_in_line: bool,
    char_start: usize,
    char_end: usize,
    text: String,
    advances: Vec<f32>,
    colors: Vec<TokenKind>,
    line_char_end: usize,
}

#[derive(Clone, Copy)]
struct PaintedGeometry {
    viewport: Rect,
    clip: Rect,
    scroll_y: f32,
    text_x: f32,
    padding: f32,
    row_height: f32,
    preedit_caret_x: f32,
}

/// Cached layout and syntax highlighter for the raw Markdown / code editor view.
pub(crate) struct SourceView {
    language: &'static Language,
    options: CodeEditorOptions,
    cache_key: Option<CacheKey>,
    dirty: Option<DirtyRows>,
    rows: Vec<VisualRow>,
    visible_rows: Vec<usize>,
    line_states: Vec<LineState>,
    fold_ranges: HashMap<usize, usize>,
    folded: HashSet<usize>,
    fold_hits: Vec<(Rect, usize)>,
    cached_chars: usize,
    line_count: usize,
    content_width: f32,
    gutter_width: f32,
    row_height: f32,
    baseline_offset: f32,
    font_size: f32,
    cell_width: f32,
    last: Option<PaintedGeometry>,
}

impl Default for SourceView {
    fn default() -> Self {
        let lang = lume_syntax::find("markdown").unwrap_or_else(|| lume_syntax::languages()[0]);
        Self {
            language: lang,
            options: CodeEditorOptions::default(),
            cache_key: None,
            dirty: None,
            rows: Vec::new(),
            visible_rows: Vec::new(),
            line_states: Vec::new(),
            fold_ranges: HashMap::new(),
            folded: HashSet::new(),
            fold_hits: Vec::new(),
            cached_chars: 0,
            line_count: 1,
            content_width: 0.0,
            gutter_width: 0.0,
            row_height: 22.0,
            baseline_offset: 16.0,
            font_size: 14.0,
            cell_width: 8.0,
            last: None,
        }
    }
}

impl SourceView {
    pub(crate) fn language(&self) -> &'static Language {
        self.language
    }

    pub(crate) fn set_language(&mut self, language: &'static Language) {
        if self.language.id != language.id {
            self.language = language;
            self.invalidate();
        }
    }

    pub(crate) fn options(&self) -> CodeEditorOptions {
        self.options
    }

    pub(crate) fn set_options(&mut self, options: CodeEditorOptions) {
        if self.options != options {
            let needs_relayout = self.options.indent_width != options.indent_width
                || self.options.soft_wrap != options.soft_wrap
                || self.options.show_line_numbers != options.show_line_numbers
                || self.options.font_size != options.font_size;
            self.options = options;
            if needs_relayout {
                self.invalidate();
            }
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.cache_key = None;
        self.last = None;
        self.dirty = None;
        self.rows.clear();
        self.visible_rows.clear();
        self.line_states.clear();
        self.fold_ranges.clear();
        self.fold_hits.clear();
    }

    pub(crate) fn clear_folds(&mut self) {
        self.folded.clear();
        self.rebuild_visible_rows();
    }

    pub(crate) fn toggle_fold_at(&mut self, x: f32, y: f32) -> bool {
        let Some(&(_, line)) = self.fold_hits.iter().find(|(rect, _)| rect.contains(x, y)) else {
            return false;
        };
        if !self.folded.remove(&line) {
            self.folded.insert(line);
        }
        self.rebuild_visible_rows();
        true
    }

    pub(crate) fn reveal_line(&mut self, line: usize) {
        if self.folded.is_empty() {
            return;
        }
        let to_open: Vec<usize> = self
            .folded
            .iter()
            .copied()
            .filter(|&start| {
                self.fold_ranges
                    .get(&start)
                    .is_some_and(|&end| line > start && line <= end)
            })
            .collect();
        if !to_open.is_empty() {
            for start in to_open {
                self.folded.remove(&start);
            }
            self.rebuild_visible_rows();
        }
    }

    fn rebuild_visible_rows(&mut self) {
        self.visible_rows.clear();
        if self.folded.is_empty() {
            self.visible_rows.extend(0..self.rows.len());
            return;
        }
        let mut hidden_until: Option<usize> = None;
        for (idx, row) in self.rows.iter().enumerate() {
            if let Some(until) = hidden_until {
                if row.line <= until {
                    continue;
                }
                hidden_until = None;
            }
            self.visible_rows.push(idx);
            if row.first_in_line
                && self.folded.contains(&row.line)
                && let Some(&end) = self.fold_ranges.get(&row.line)
            {
                hidden_until = Some(end);
            }
        }
    }

    /// Keep enough information to reuse rows even when several edits occur
    /// between two paints. Prefix and suffix lengths are always in characters.
    pub(crate) fn record_edit(
        &mut self,
        revision: u64,
        replaced: Option<Range<usize>>,
        previous_len: usize,
    ) {
        let Some(key) = self.cache_key else {
            return;
        };
        self.last = None;
        let expected_previous = self.dirty.map_or(key.revision, |dirty| dirty.revision);
        let Some(range) = replaced.filter(|_| expected_previous.wrapping_add(1) == revision) else {
            self.invalidate();
            return;
        };
        let suffix = previous_len - range.end;
        self.dirty = Some(self.dirty.map_or(
            DirtyRows {
                revision,
                prefix_chars: range.start,
                suffix_chars: suffix,
            },
            |prior| DirtyRows {
                revision,
                prefix_chars: prior.prefix_chars.min(range.start),
                suffix_chars: prior.suffix_chars.min(suffix),
            },
        ));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        text: &Rope,
        revision: u64,
        viewport: Rect,
        scroll_y: f32,
        style: MarkdownStyle,
        selection: Selection,
        search_matches: &[SearchMatch],
        active_match: Option<usize>,
        preedit: &str,
        preedit_cursor: Option<usize>,
        focused: bool,
        show_caret: bool,
    ) -> PaintedView {
        if !viewport.w.is_finite()
            || !viewport.h.is_finite()
            || viewport.w <= 0.0
            || viewport.h <= 0.0
        {
            self.last = None;
            return PaintedView {
                metrics: LayoutMetrics::default(),
                scroll_y: 0.0,
            };
        }

        let metrics = self.ensure_layout(frame, text, revision, viewport.w, style);
        let scroll_y = if scroll_y.is_finite() {
            scroll_y.clamp(0.0, metrics.max_scroll(viewport.h))
        } else {
            0.0
        };

        let clip = viewport.intersect(frame.bounds());
        if clip.w <= 0.0 || clip.h <= 0.0 {
            self.last = None;
            return PaintedView { metrics, scroll_y };
        }

        let pad_x = SOURCE_PAD_X.min(viewport.w / 4.0);
        let pad_y = SOURCE_PAD_Y.min(viewport.h / 4.0);
        let column_x = viewport.x + pad_x;
        let gutter_right = column_x + self.gutter_width;
        let gutter_gap = if self.options.show_line_numbers {
            GUTTER_GAP
        } else {
            FOLD_GUTTER_W
        };
        let text_x = gutter_right + gutter_gap;

        frame.rect_clipped(clip, style.background, 0.0, clip);

        let origin_y = viewport.y + pad_y - scroll_y;
        let vis_count = self.visible_rows.len();
        let first_row = ((clip.y - origin_y) / self.row_height).floor().max(0.0) as usize;
        let last_row = (((clip.bottom() - origin_y) / self.row_height)
            .ceil()
            .max(0.0) as usize)
            .min(vis_count);

        let head_char = selection.head.min(text.len_chars());
        let head_line = text.char_to_line(head_char);
        let bracket_pair = (self.options.match_brackets && selection.is_empty())
            .then(|| find_matching_brackets(text, head_char))
            .flatten();
        let active_line_bg = style
            .foreground
            .alpha(if style.dark { 0.065 } else { 0.042 });
        let bracket_bg = style.accent.alpha(if style.dark { 0.24 } else { 0.18 });
        let whitespace_color = style.muted.alpha(if style.dark { 0.34 } else { 0.32 });
        let gutter_color = style.muted.alpha(0.50);
        let gutter_active = style.foreground.alpha(0.92);
        let selection_color = Color {
            a: 0.24,
            ..style.accent
        };
        let (search_bg, search_active_bg) = search_colors(style.dark);
        let sel_range = (!selection.is_empty()).then(|| selection.range());
        self.fold_hits.clear();

        for vis_idx in first_row..last_row {
            let row = &self.rows[self.visible_rows[vis_idx]];
            let y = origin_y + vis_idx as f32 * self.row_height;
            let baseline = y + self.baseline_offset;

            // Active line highlight spanning gutter + code across the editor viewport.
            if self.options.highlight_active_line && focused && row.line == head_line {
                let hl_x = (column_x - 4.0).max(viewport.x + 4.0);
                let hl_w = (viewport.right() - 6.0 - hl_x).max(0.0);
                frame.rect_clipped(
                    Rect::new(hl_x, y, hl_w, self.row_height),
                    active_line_bg,
                    4.0,
                    clip,
                );
            }

            // Line number & optional fold chevron in gutter for the first wrapped segment of a logical line.
            if row.first_in_line {
                if self.options.show_line_numbers {
                    let label = (row.line + 1).to_string();
                    let w = frame.measure(FontKind::Mono, self.font_size * 0.88, &label);
                    let num_color = if focused && row.line == head_line {
                        gutter_active
                    } else {
                        gutter_color
                    };
                    frame.text(
                        FontKind::Mono,
                        self.font_size * 0.88,
                        gutter_right - w,
                        baseline,
                        &label,
                        num_color,
                        clip,
                    );
                }
                if self.fold_ranges.contains_key(&row.line) {
                    let is_folded = self.folded.contains(&row.line);
                    let chevron_box = Rect::new(
                        gutter_right + 2.0,
                        y + (self.row_height - 14.0) * 0.5,
                        FOLD_GUTTER_W - 2.0,
                        14.0,
                    );
                    let cx = chevron_box.x + chevron_box.w * 0.5;
                    let cy = chevron_box.y + chevron_box.h * 0.5;
                    let chev_color = if is_folded {
                        style.accent.alpha(0.9)
                    } else {
                        style.muted.alpha(0.55)
                    };
                    let strokes = if is_folded {
                        [
                            Stroke::Line(cx - 2.0, cy - 3.2, cx + 2.2, cy),
                            Stroke::Line(cx + 2.2, cy, cx - 2.0, cy + 3.2),
                        ]
                    } else {
                        [
                            Stroke::Line(cx - 3.2, cy - 1.8, cx, cy + 2.0),
                            Stroke::Line(cx, cy + 2.0, cx + 3.2, cy - 1.8),
                        ]
                    };
                    frame.stroke(&strokes, 1.3, chev_color, clip);
                    self.fold_hits.push((
                        Rect::new(gutter_right, y, gutter_gap, self.row_height),
                        row.line,
                    ));
                }
            }

            // Matching bracket pair highlights.
            if let Some((b0, b1)) = bracket_pair {
                for b_idx in [b0, b1] {
                    if b_idx >= row.char_start
                        && b_idx < row.char_end
                        && let Some((x0, x1)) = row_x_span(row, b_idx..b_idx + 1, self.cell_width)
                    {
                        frame.rect_clipped(
                            Rect::new(
                                text_x + x0 - 0.5,
                                y + 1.5,
                                (x1 - x0 + 1.0).max(2.0),
                                self.row_height - 3.0,
                            ),
                            bracket_bg,
                            3.0,
                            clip,
                        );
                    }
                }
            }

            // Search match highlights overlapping this visual row.
            if !search_matches.is_empty() {
                let start_idx = search_matches.partition_point(|m| m.chars.end <= row.char_start);
                for (offset, m) in search_matches[start_idx..].iter().enumerate() {
                    if m.chars.start >= row.char_end && m.chars.start > row.char_start {
                        break;
                    }
                    let idx = start_idx + offset;
                    if let Some((x0, x1)) = row_x_span(row, m.chars.clone(), self.cell_width) {
                        let color = if active_match == Some(idx) {
                            search_active_bg
                        } else {
                            search_bg
                        };
                        frame.rect_clipped(
                            Rect::new(
                                text_x + x0,
                                y + 1.0,
                                (x1 - x0).max(2.0),
                                self.row_height - 2.0,
                            ),
                            color,
                            2.0,
                            clip,
                        );
                    }
                }
            }

            // Text selection highlight overlapping this visual row.
            if let Some(range) = sel_range.as_ref()
                && let Some((x0, x1)) = row_x_span(row, range.clone(), self.cell_width)
            {
                frame.rect_clipped(
                    Rect::new(text_x + x0, y, x1 - x0, self.row_height),
                    selection_color,
                    0.0,
                    clip,
                );
            }

            // Syntax-highlighted monospace text runs (plus optional whitespace indicators).
            let mut x = text_x;
            let mut char_pos = 0usize;
            let chars: Vec<char> = row.text.chars().collect();
            let mid_y = (y + self.row_height * 0.5).round();
            while char_pos < chars.len() {
                let ch = chars[char_pos];
                if ch == '\t' {
                    let adv = row.advances[char_pos];
                    if self.options.show_whitespace && adv >= 6.0 {
                        let x0 = x + 3.0;
                        let x1 = (x + adv - 3.0).max(x0 + 3.0);
                        let strokes = [
                            Stroke::Line(x0, mid_y, x1, mid_y),
                            Stroke::Line(x1 - 3.0, mid_y - 2.6, x1, mid_y),
                            Stroke::Line(x1 - 3.0, mid_y + 2.6, x1, mid_y),
                        ];
                        frame.stroke(&strokes, 1.0, whitespace_color, clip);
                    }
                    x += adv;
                    char_pos += 1;
                    continue;
                }
                let kind = row.colors.get(char_pos).copied().unwrap_or(TokenKind::Text);
                let run_start = char_pos;
                let mut run_text = String::new();
                while char_pos < chars.len()
                    && chars[char_pos] != '\t'
                    && row.colors.get(char_pos).copied().unwrap_or(TokenKind::Text) == kind
                {
                    run_text.push(chars[char_pos]);
                    char_pos += 1;
                }
                let run_advances = &row.advances[run_start..char_pos];
                let color = source_token_color(style, kind);
                frame.text_faux_advances(
                    FontKind::Mono,
                    Faux::default(),
                    self.font_size,
                    x,
                    baseline,
                    &run_text,
                    run_advances,
                    0.0,
                    color,
                    clip,
                );
                if self.options.show_whitespace {
                    let mut dot_x = x;
                    for (local_i, &c) in chars[run_start..char_pos].iter().enumerate() {
                        let adv = run_advances[local_i];
                        if c == ' ' {
                            frame.rect_clipped(
                                Rect::new((dot_x + adv * 0.5 - 1.0).round(), mid_y - 1.0, 2.0, 2.0),
                                whitespace_color,
                                1.0,
                                clip,
                            );
                        }
                        dot_x += adv;
                    }
                }
                x += run_advances.iter().sum::<f32>();
            }

            // Folded inline ellipsis badge (`···`) at end of collapsed header line.
            if row.first_in_line && self.folded.contains(&row.line) {
                let pill_w = 24.0;
                let pill_h = (self.row_height - 6.0).max(12.0);
                let pill_rect = Rect::new(
                    x + 6.0,
                    y + (self.row_height - pill_h) * 0.5,
                    pill_w,
                    pill_h,
                );
                frame.rect_clipped(
                    pill_rect,
                    style.accent.alpha(if style.dark { 0.22 } else { 0.14 }),
                    4.0,
                    clip,
                );
                frame.text(
                    FontKind::Mono,
                    self.font_size * 0.85,
                    pill_rect.x + 4.0,
                    baseline,
                    "...",
                    style.accent,
                    clip,
                );
                self.fold_hits.push((pill_rect, row.line));
            }
        }

        let cursor_bytes = preedit_cursor.unwrap_or(preedit.len()).min(preedit.len());
        let preedit_caret_x = preedit
            .get(..cursor_bytes)
            .filter(|prefix| !prefix.is_empty())
            .map_or(0.0, |prefix| {
                frame.measure(FontKind::Mono, self.font_size, prefix)
            });
        self.last = Some(PaintedGeometry {
            viewport,
            clip,
            scroll_y,
            text_x,
            padding: pad_y,
            row_height: self.row_height,
            preedit_caret_x,
        });

        // Paint IME preedit & caret in source view.
        if focused
            && (selection.is_empty() || !preedit.is_empty())
            && let Some(caret) = self.caret_rect(revision, selection, preedit)
        {
            if !preedit.is_empty() {
                let anchor_caret = self
                    .caret_rect(revision, Selection::point(selection.from()), "")
                    .unwrap_or(caret);
                let preedit_w = frame.measure(FontKind::Mono, self.font_size, preedit);
                let preedit_rect = Rect::new(
                    anchor_caret.x,
                    anchor_caret.y,
                    preedit_w.max(2.0),
                    anchor_caret.h,
                );
                frame.rect_clipped(preedit_rect, style.background, 0.0, clip);
                frame.text(
                    FontKind::Mono,
                    self.font_size,
                    anchor_caret.x,
                    anchor_caret.y + self.baseline_offset,
                    preedit,
                    style.foreground,
                    clip,
                );
                frame.rect_clipped(
                    Rect::new(
                        preedit_rect.x,
                        preedit_rect.bottom() - 1.5,
                        preedit_rect.w,
                        1.5,
                    ),
                    style.accent,
                    0.0,
                    clip,
                );
            }
            if (show_caret || !preedit.is_empty())
                && (preedit.is_empty() || preedit_cursor.is_some())
            {
                frame.rect_clipped(caret, style.foreground, 0.0, clip);
            }
        }

        PaintedView { metrics, scroll_y }
    }

    pub(crate) fn caret_rect(
        &self,
        revision: u64,
        selection: Selection,
        preedit: &str,
    ) -> Option<Rect> {
        if !self.is_fresh(revision) {
            return None;
        }
        let geom = self.last?;
        let at = if !preedit.is_empty() {
            selection.from()
        } else {
            selection.head
        };
        let (row_idx, x_offset) = self.row_and_x_for_char(at)?;
        let preedit_shift = if preedit.is_empty() {
            0.0
        } else {
            geom.preedit_caret_x
        };
        let origin_y = geom.viewport.y + geom.padding - geom.scroll_y;
        let y = origin_y + row_idx as f32 * geom.row_height;
        Some(Rect::new(
            geom.text_x + x_offset + preedit_shift,
            y,
            1.5,
            geom.row_height,
        ))
    }

    pub(crate) fn selection_start_rect(&self, revision: u64, selection: Selection) -> Option<Rect> {
        if !self.is_fresh(revision) || selection.is_empty() {
            return None;
        }
        let geom = self.last?;
        let (row_idx, x_offset) = self.row_and_x_for_char(selection.from())?;
        let origin_y = geom.viewport.y + geom.padding - geom.scroll_y;
        let x = geom.text_x + x_offset;
        let y = origin_y + row_idx as f32 * geom.row_height;
        geom.clip
            .contains(x, y + geom.row_height * 0.5)
            .then_some(Rect::new(x, y, 1.0, geom.row_height))
    }

    pub(crate) fn char_at_point(
        &self,
        revision: u64,
        x: f32,
        y: f32,
        clamp: bool,
    ) -> Option<usize> {
        if !self.is_fresh(revision) {
            return None;
        }
        let geom = self.last?;
        if !x.is_finite() || !y.is_finite() || (!clamp && !geom.clip.contains(x, y)) {
            return None;
        }
        if self.visible_rows.is_empty() {
            return Some(0);
        }
        let origin_y = geom.viewport.y + geom.padding - geom.scroll_y;
        let raw_row = ((y - origin_y) / geom.row_height).floor() as isize;
        let vis_idx = raw_row.clamp(0, (self.visible_rows.len() - 1) as isize) as usize;
        Some(char_in_row(
            &self.rows[self.visible_rows[vis_idx]],
            x - geom.text_x,
        ))
    }

    pub(crate) fn line_edge_char(&self, revision: u64, at: usize, end: bool) -> Option<usize> {
        if !self.is_fresh(revision) {
            return None;
        }
        let (vis_idx, _) = self.row_and_x_for_char(at)?;
        let row = &self.rows[self.visible_rows[vis_idx]];
        Some(if end { row.char_end } else { row.char_start })
    }

    pub(crate) fn vertical_move(
        &self,
        revision: u64,
        at: usize,
        goal_x: Option<f32>,
        down: bool,
        page: bool,
    ) -> Option<(usize, f32)> {
        if !self.is_fresh(revision) {
            return None;
        }
        let geom = self.last?;
        let (vis_idx, cur_x) = self.row_and_x_for_char(at)?;
        let target_x = goal_x.unwrap_or(cur_x);
        let step = if page {
            ((geom.viewport.h / geom.row_height).floor() as usize)
                .saturating_sub(1)
                .max(1)
        } else {
            1
        };
        let next_vis = if down {
            (vis_idx + step).min(self.visible_rows.len().saturating_sub(1))
        } else {
            vis_idx.saturating_sub(step)
        };
        Some((
            char_in_row(&self.rows[self.visible_rows[next_vis]], target_x),
            target_x,
        ))
    }

    fn is_fresh(&self, revision: u64) -> bool {
        self.cache_key.is_some_and(|key| key.revision == revision)
    }

    fn ensure_layout(
        &mut self,
        frame: &mut Frame<'_>,
        text: &Rope,
        revision: u64,
        viewport_width: f32,
        style: MarkdownStyle,
    ) -> LayoutMetrics {
        let pad_x = SOURCE_PAD_X.min(viewport_width / 4.0);
        let pad_y = SOURCE_PAD_Y;
        let base = style.typography.font_size.unwrap_or(15.0).clamp(8.0, 72.0);
        let font_size = self
            .options
            .font_size
            .map(|px| px.clamp(10.0, 36.0))
            .unwrap_or_else(|| (base * 0.92).clamp(11.0, 48.0));
        let metrics = frame.metrics(FontKind::Mono, font_size);
        let row_height = (font_size * 1.62)
            .max(metrics.ascent + metrics.descent + 4.0)
            .round();
        let baseline_offset = ((row_height + metrics.ascent - metrics.descent) * 0.5).round();
        let line_count = text.len_lines().max(1);
        let digits = line_count.to_string().len().max(2);
        let cell_width = metrics.cell.max(6.0);
        let gutter_width = if self.options.show_line_numbers {
            (digits as f32 * cell_width * 0.92).ceil().max(24.0)
        } else {
            0.0
        };
        let gutter_gap = if self.options.show_line_numbers {
            GUTTER_GAP
        } else {
            FOLD_GUTTER_W
        };
        let content_width = (viewport_width - pad_x * 2.0).max(120.0);
        let text_width = (content_width - gutter_width - gutter_gap).max(80.0);
        let indent_width = self.options.normalized_indent_width() as u8;
        let soft_wrap = self.options.soft_wrap;

        let key = CacheKey {
            revision,
            text_width_bits: text_width.to_bits(),
            font_size_bits: font_size.to_bits(),
            line_height_bits: row_height.to_bits(),
            language_id: self.language.id,
            indent_width,
            soft_wrap,
            show_line_numbers: self.options.show_line_numbers,
        };

        if self.cache_key != Some(key) {
            let mut builder = RowBuilder::new(
                frame,
                self.language,
                font_size,
                cell_width,
                text_width,
                indent_width as usize,
                soft_wrap,
            );
            if let Some(dirty) = self.dirty.take().filter(|dirty| {
                dirty.revision == revision
                    && self
                        .cache_key
                        .is_some_and(|previous| previous.same_geometry(key))
            }) {
                self.patch_rows(text, dirty, &mut builder);
            } else {
                self.rows.clear();
                self.line_states.clear();
                let mut state = LineState::Normal;
                for (line, slice) in text.lines().enumerate() {
                    self.line_states.push(state);
                    state =
                        builder.push(&mut self.rows, line, text.line_to_char(line), slice, state);
                }
            }
            self.cached_chars = text.len_chars();
            self.cache_key = Some(key);
            self.line_count = line_count;
            self.fold_ranges = compute_fold_ranges(text);
            self.folded
                .retain(|line| self.fold_ranges.contains_key(line));
            self.rebuild_visible_rows();
        }
        self.content_width = content_width;
        self.gutter_width = gutter_width;
        self.row_height = row_height;
        self.baseline_offset = baseline_offset;
        self.font_size = font_size;
        self.cell_width = cell_width;

        let content_height =
            (self.visible_rows.len().max(1) as f32 * self.row_height) + pad_y * 2.0;
        LayoutMetrics {
            content_width: self.content_width,
            content_height,
        }
    }

    fn patch_rows(&mut self, text: &Rope, dirty: DirtyRows, builder: &mut RowBuilder<'_, '_>) {
        // Use complete lines on both sides of the edits. Leaving an additional
        // character on each side also covers CRLF pairs joining or splitting.
        let len = text.len_chars();
        let line_count = text.len_lines();
        let first = text.char_to_line(dirty.prefix_chars.saturating_sub(1));
        let suffix = text.char_to_line((len - dirty.suffix_chars + 1).min(len)) + 1;
        let old_suffix = self.line_count - (line_count - suffix);
        let first_row = self.rows.partition_point(|row| row.line < first);

        let mut state = self.line_states[first];
        let mut changed_rows = Vec::new();
        let mut changed_states = Vec::new();
        let mut old_tail = self.line_count;
        let mut new_tail = line_count;
        for (line, slice) in text
            .lines_at(first)
            .enumerate()
            .map(|(i, slice)| (first + i, slice))
        {
            if line >= suffix {
                let old_line = old_suffix + (line - suffix);
                // The text of this line is unchanged. If its incoming lexer
                // state matches too, so do its colors and those of the suffix.
                if self.line_states[old_line] == state {
                    old_tail = old_line;
                    new_tail = line;
                    break;
                }
            }
            changed_states.push(state);
            state = builder.push(
                &mut changed_rows,
                line,
                text.line_to_char(line),
                slice,
                state,
            );
        }

        let tail_row = self.rows.partition_point(|row| row.line < old_tail);
        if new_tail != old_tail || len != self.cached_chars {
            let new_tail_char = text.line_to_char(new_tail);
            let old_tail_char = self.cached_chars - (len - new_tail_char);
            let shift = |offset| new_tail_char + (offset - old_tail_char);
            for row in &mut self.rows[tail_row..] {
                row.line = new_tail + (row.line - old_tail);
                row.char_start = shift(row.char_start);
                row.char_end = shift(row.char_end);
                row.line_char_end = shift(row.line_char_end);
            }
        }
        self.rows.splice(first_row..tail_row, changed_rows);
        self.line_states.splice(first..old_tail, changed_states);
    }

    fn row_and_x_for_char(&self, at: usize) -> Option<(usize, f32)> {
        if self.visible_rows.is_empty() {
            return None;
        }
        let mut vis = self
            .visible_rows
            .partition_point(|&r| self.rows[r].char_start <= at)
            .saturating_sub(1);
        // Prefer the visual row containing `at` on the same logical line.
        while vis + 1 < self.visible_rows.len()
            && self.rows[self.visible_rows[vis]].char_end < at
            && self.rows[self.visible_rows[vis + 1]].char_start <= at
        {
            vis += 1;
        }
        let row = &self.rows[self.visible_rows[vis]];
        let local = at.saturating_sub(row.char_start).min(row.advances.len());
        let x: f32 = row.advances[..local].iter().sum();
        Some((vis, x))
    }
}

/// Lays out a logical line and carries its lexer state to the next line.
struct RowBuilder<'a, 'f> {
    frame: &'a mut Frame<'f>,
    language: &'static Language,
    font_size: f32,
    cell_width: f32,
    text_width: f32,
    tab_stop: usize,
    soft_wrap: bool,
    chars: Vec<char>,
    tokens: Vec<Token>,
    kinds: Vec<TokenKind>,
}

impl<'a, 'f> RowBuilder<'a, 'f> {
    fn new(
        frame: &'a mut Frame<'f>,
        language: &'static Language,
        font_size: f32,
        cell_width: f32,
        text_width: f32,
        tab_stop: usize,
        soft_wrap: bool,
    ) -> Self {
        Self {
            frame,
            language,
            font_size,
            cell_width,
            text_width,
            tab_stop: tab_stop.clamp(2, 8),
            soft_wrap,
            chars: Vec::new(),
            tokens: Vec::new(),
            kinds: Vec::new(),
        }
    }

    fn push(
        &mut self,
        rows: &mut Vec<VisualRow>,
        line: usize,
        start: usize,
        slice: ropey::RopeSlice<'_>,
        state: LineState,
    ) -> LineState {
        self.chars.clear();
        self.chars.extend(slice.chars());
        let mut line_bytes = slice.len_bytes();
        while matches!(self.chars.last(), Some('\r' | '\n')) {
            self.chars.pop();
            line_bytes -= 1;
        }
        let end = start + self.chars.len();
        let next = highlight_line(self.language, &self.chars, state, &mut self.tokens);
        self.kinds.clear();
        self.kinds.resize(self.chars.len(), TokenKind::Text);
        for token in &self.tokens {
            let from = token.start.min(self.chars.len());
            let to = token.end.min(self.chars.len());
            self.kinds[from..to].fill(token.kind);
        }

        let mut row = VisualRow {
            line,
            first_in_line: true,
            char_start: start,
            char_end: end,
            text: String::new(),
            advances: Vec::new(),
            colors: Vec::new(),
            line_char_end: end,
        };
        let mut col_cells = 0;
        let mut width = 0.0;
        for (idx, &ch) in self.chars.iter().enumerate() {
            let advance = if ch == '\t' {
                let spaces = self.tab_stop - (col_cells % self.tab_stop);
                col_cells += spaces;
                spaces as f32 * self.cell_width
            } else {
                col_cells += 1;
                self.frame
                    .advance_faux(FontKind::Mono, Faux::default(), self.font_size, ch)
                    .max(1.0)
            };

            if self.soft_wrap && !row.text.is_empty() && width + advance > self.text_width {
                row.char_end = start + idx;
                rows.push(row);
                row = VisualRow {
                    line,
                    first_in_line: false,
                    char_start: start + idx,
                    char_end: end,
                    text: String::new(),
                    advances: Vec::new(),
                    colors: Vec::new(),
                    line_char_end: end,
                };
                width = 0.0;
            }
            row.text.push(ch);
            row.advances.push(advance);
            row.colors.push(self.kinds[idx]);
            width += advance;
        }
        rows.push(row);
        if self.chars.len() > MAX_LINE_CHARS || line_bytes > MAX_LINE_BYTES {
            state
        } else {
            next
        }
    }
}

fn char_in_row(row: &VisualRow, rel_x: f32) -> usize {
    if rel_x <= 0.0 || row.advances.is_empty() {
        return row.char_start;
    }
    let mut pen = 0.0f32;
    for (idx, &adv) in row.advances.iter().enumerate() {
        if rel_x < pen + adv * 0.5 {
            return row.char_start + idx;
        }
        pen += adv;
    }
    row.char_end
}

fn row_x_span(row: &VisualRow, range: Range<usize>, cell_width: f32) -> Option<(f32, f32)> {
    if range.start >= range.end {
        return None;
    }
    // Check if selection covers the newline after the last wrapped row of a line.
    let covers_newline = row.char_end == row.line_char_end
        && range.start <= row.char_end
        && range.end > row.char_end;
    if range.end <= row.char_start || (range.start >= row.char_end && !covers_newline) {
        return None;
    }
    let a = range
        .start
        .saturating_sub(row.char_start)
        .min(row.advances.len());
    let b = range
        .end
        .saturating_sub(row.char_start)
        .min(row.advances.len());
    let x0: f32 = row.advances[..a].iter().sum();
    let mut x1: f32 = row.advances[..b].iter().sum();
    if covers_newline {
        x1 += cell_width * 0.65;
    }
    (x1 > x0).then_some((x0, x1))
}

fn source_token_color(style: MarkdownStyle, kind: TokenKind) -> Color {
    match kind {
        TokenKind::Text if style.syntax_palette.is_none() => style.foreground,
        _ => code_color(style, kind),
    }
}

/// Computes lightweight code fold regions (`start_line -> end_line`) for block comments and `{}` / `[]` blocks.
fn compute_fold_ranges(text: &Rope) -> HashMap<usize, usize> {
    let mut folds = HashMap::new();
    let total = text.len_lines().min(8000);
    let mut brace_stack: Vec<(char, usize)> = Vec::new();
    let mut comment_start: Option<usize> = None;

    for line_idx in 0..total {
        let raw = text.line(line_idx).to_string();
        let trimmed = raw.trim();
        if let Some(c_start) = comment_start {
            if trimmed.contains("*/") {
                if line_idx > c_start {
                    folds.entry(c_start).or_insert(line_idx);
                }
                comment_start = None;
            }
            continue;
        }
        if trimmed.starts_with("/*") && !trimmed.contains("*/") {
            comment_start = Some(line_idx);
            continue;
        }
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let bytes = trimmed.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            let b = bytes[i];
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if b == b'\\' && (in_single || in_double) {
                escaped = true;
                i += 1;
                continue;
            }
            if !in_single && !in_double && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                break;
            }
            if b == b'"' && !in_single {
                in_double = !in_double;
            } else if b == b'\'' && !in_double {
                in_single = !in_single;
            } else if !in_single && !in_double {
                match b {
                    b'{' | b'[' => brace_stack.push((b as char, line_idx)),
                    b'}' | b']' => {
                        let expected = if b == b'}' { '{' } else { '[' };
                        if let Some(pos) = brace_stack.iter().rposition(|&(ch, _)| ch == expected) {
                            let (_, start_line) = brace_stack.remove(pos);
                            if line_idx > start_line {
                                folds.entry(start_line).or_insert(line_idx);
                            }
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
    }
    folds
}

/// Finds a matching `()[]{}` bracket pair adjacent to `caret` within a bounded local window.
fn find_matching_brackets(text: &Rope, caret: usize) -> Option<(usize, usize)> {
    const WINDOW: usize = 4096;
    let len = text.len_chars();
    let candidate = [caret, caret.saturating_sub(1)]
        .into_iter()
        .find(|&pos| pos < len && matches!(text.char(pos), '(' | ')' | '[' | ']' | '{' | '}'))?;
    let ch = text.char(candidate);
    let (open, close, forward) = match ch {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        '{' => ('{', '}', true),
        ')' => ('(', ')', false),
        ']' => ('[', ']', false),
        '}' => ('{', '}', false),
        _ => return None,
    };
    let mut depth = 0i32;
    if forward {
        let end = (candidate + WINDOW).min(len);
        for pos in candidate..end {
            let c = text.char(pos);
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return Some((candidate, pos));
                }
            }
        }
    } else {
        let start = candidate.saturating_sub(WINDOW);
        for pos in (start..=candidate).rev() {
            let c = text.char(pos);
            if c == close {
                depth += 1;
            } else if c == open {
                depth -= 1;
                if depth == 0 {
                    return Some((pos, candidate));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use lume_render::Renderer;

    fn layout(
        view: &mut SourceView,
        renderer: &mut Renderer,
        rope: &Rope,
        revision: u64,
        width: f32,
    ) {
        renderer.draw(|frame| {
            view.ensure_layout(frame, rope, revision, width, MarkdownStyle::default());
        });
    }

    fn patch(
        view: &mut SourceView,
        text: &mut Rope,
        range: Range<usize>,
        insert: &str,
        revision: u64,
    ) {
        view.record_edit(revision, Some(range.clone()), text.len_chars());
        text.remove(range.clone());
        text.insert(range.start, insert);
    }

    #[test]
    fn source_rows_reuse_the_unchanged_tail_after_multiple_edits_and_fence_changes() {
        let mut renderer = Renderer::offscreen(640.0, 360.0, 1.0, Color::hex(0xffffff), None, None)
            .expect("offscreen renderer");
        let source = "首行\r\n```rust\r\nlet x = \"甲\";\r\n```\r\n\r\n尾行常驻\r\n";
        let mut rope = Rope::from_str(source);
        let mut view = SourceView::default();
        layout(&mut view, &mut renderer, &rope, 0, 360.0);
        let tail_ptr = view
            .rows
            .iter()
            .find(|row| row.text == "尾行常驻")
            .unwrap()
            .text
            .as_ptr();
        let first_ptr = view.rows[0].text.as_ptr();
        let content = source[..source.find("let x").unwrap()].chars().count();
        patch(&mut view, &mut rope, content..content, "中文\r\n", 1);
        patch(&mut view, &mut rope, content + 4..content + 4, "\t", 2);
        layout(&mut view, &mut renderer, &rope, 2, 360.0);
        assert_eq!(view.rows[0].text.as_ptr(), first_ptr);
        assert_eq!(
            view.rows
                .iter()
                .find(|row| row.text == "尾行常驻")
                .unwrap()
                .text
                .as_ptr(),
            tail_ptr
        );

        let mut fresh = SourceView::default();
        layout(&mut fresh, &mut renderer, &rope, 2, 360.0);
        assert_eq!(view.rows, fresh.rows);
        assert_eq!(view.line_states, fresh.line_states);

        let open = "首行\r\n".chars().count();
        patch(&mut view, &mut rope, open..open + 3, "", 3);
        layout(&mut view, &mut renderer, &rope, 3, 360.0);
        layout(&mut fresh, &mut renderer, &rope, 3, 360.0);
        assert_eq!(view.rows, fresh.rows);
        assert_eq!(view.line_states, fresh.line_states);

        // The geometry key changes on resize, even if the edit was only on one line.
        patch(&mut view, &mut rope, open..open, &"长".repeat(35), 4);
        layout(&mut view, &mut renderer, &rope, 4, 240.0);
        layout(&mut fresh, &mut renderer, &rope, 4, 240.0);
        assert_eq!(view.rows, fresh.rows);
    }

    #[test]
    fn source_ime_caret_uses_the_measured_width_of_composed_text() {
        let mut renderer = Renderer::offscreen(480.0, 200.0, 1.0, Color::hex(0xffffff), None, None)
            .expect("offscreen renderer");
        let mut view = SourceView::default();
        let rope = Rope::from_str("A 后文");
        let viewport = Rect::new(0.0, 0.0, 480.0, 200.0);
        let style = MarkdownStyle::default();
        let selection = Selection::point(1);
        let mut expected_shift = 0.0;
        renderer.draw(|frame| {
            view.paint(
                frame,
                &rope,
                0,
                viewport,
                0.0,
                style,
                selection,
                &[],
                None,
                "中文a",
                Some("中文".len()),
                true,
                true,
            );
            expected_shift = frame.measure(FontKind::Mono, view.font_size, "中文");
        });
        let base = view.caret_rect(0, selection, "").unwrap();
        let composing = view.caret_rect(0, selection, "中文a").unwrap();
        assert!((composing.x - base.x - expected_shift).abs() < 0.1);
    }

    #[test]
    fn source_row_offsets_match_rebuild_after_joining_or_splitting_crlf() {
        let mut renderer = Renderer::offscreen(640.0, 360.0, 1.0, Color::hex(0xffffff), None, None)
            .expect("offscreen renderer");
        let original = Rope::from_str("甲\r\n乙\n丙\r丁\r\n戊\n");
        let mut reference = SourceView::default();
        for at in 0..=original.len_chars() {
            for insert in ["", "\r", "\n", "己\r\n"] {
                let mut rope = original.clone();
                let mut edited = SourceView::default();
                layout(&mut edited, &mut renderer, &rope, 0, 340.0);
                let end = (at + 1).min(rope.len_chars());
                patch(&mut edited, &mut rope, at..end, insert, 1);
                layout(&mut edited, &mut renderer, &rope, 1, 340.0);
                reference.invalidate();
                layout(&mut reference, &mut renderer, &rope, 1, 340.0);
                assert_eq!(
                    edited.rows, reference.rows,
                    "edit {at}..{end} -> {insert:?}"
                );
                assert_eq!(edited.line_states, reference.line_states);
            }
        }
    }

    #[test]
    fn source_gutter_stays_left_aligned_and_full_width_across_viewport_sizes() {
        let mut renderer =
            Renderer::offscreen(1440.0, 400.0, 1.0, Color::hex(0xffffff), None, None)
                .expect("offscreen renderer");
        let mut view = SourceView::default();
        let rope = Rope::from_str("# 原生 Markdown 编辑\n第二行\n");
        let style = MarkdownStyle::default();
        let selection = Selection::point(0);

        let mut paint_and_measure = |viewport: Rect| -> (f32, f32) {
            let mut content_w = 0.0;
            renderer.draw(|frame| {
                content_w = view
                    .paint(
                        frame,
                        &rope,
                        0,
                        viewport,
                        0.0,
                        style,
                        selection,
                        &[],
                        None,
                        "",
                        None,
                        true,
                        true,
                    )
                    .metrics
                    .content_width;
            });
            let caret = view.caret_rect(0, selection, "").expect("caret rect");
            (caret.x - viewport.x, content_w)
        };

        // Sidebar open (`x = 240`, `w = 960`) vs sidebar closed (`x = 0`, `w = 1440`).
        let (offset_with_sidebar, width_with_sidebar) =
            paint_and_measure(Rect::new(240.0, 40.0, 960.0, 320.0));
        let (offset_without_sidebar, width_without_sidebar) =
            paint_and_measure(Rect::new(0.0, 40.0, 1440.0, 320.0));

        assert!(
            (offset_with_sidebar - offset_without_sidebar).abs() < 0.01,
            "gutter + text offset from viewport left must stay constant regardless of sidebar/width ({offset_with_sidebar} vs {offset_without_sidebar})"
        );
        assert!(
            offset_without_sidebar < 64.0,
            "gutter + text should stay snugly anchored near viewport left, got {offset_without_sidebar}"
        );
        assert!(
            (width_with_sidebar - (960.0 - SOURCE_PAD_X * 2.0)).abs() < 0.01
                && (width_without_sidebar - (1440.0 - SOURCE_PAD_X * 2.0)).abs() < 0.01,
            "source view should fill viewport width instead of centering a narrow column"
        );
    }
}
