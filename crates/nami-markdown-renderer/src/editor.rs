//! Source state, commands and input for one editable Markdown surface.

use std::io::{self, Write};
use std::ops::{Range, RangeInclusive};

use lume_core::edit::SourceFormat;
use lume_core::{Change, EditKind, History, Lines, Transaction, edit, movement};
use lume_markdown::{Block, cells, from_html, properties, words};
use lume_render::FontKind;
use lume_richtext::clipboard;
use lume_richtext::commands::{self, BackspaceAction, DeleteAction, EditPlan};
use lume_richtext::table;
use lume_richtext::{
    Alert, InputRulePlan, LiveDrag, LiveLeaf, SelectionUnit, SourceBridge, TableBar,
    TableColResize, TableHit, TableSelection, TableStep, horizontal_move_target, input_rules,
    line_edge_target, resolve_vertical_position, row_affinity, selection_from_click,
    selection_target, vertical_move_target, virtual_tail_caret_point, visible_position,
};
use lume_typeset::Item;
use ropey::Rope;

use crate::document_edit::DocumentEdit;
use crate::objects::{
    self, CalloutHit, CodeHit, ImageAlign, ImageHit, ImageInfo, ImageWidth, LinkInfo, SourceObject,
};
use crate::search::{SearchMatch, SearchOptions, SearchState};
use crate::source_view::{CodeEditorOptions, SourceView};
use crate::{EditLayout, Frame, MarkdownRenderer, MarkdownStyle, PaintedView, Rect, table_edit};

pub use lume_core::{LineEnding, Selection};
pub use lume_richtext::{ParagraphKind, WritingCommand};

/// Active editing surface representation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditMode {
    /// Rendered WYSIWYG rich-text Markdown surface.
    #[default]
    Rich,
    /// Raw Markdown source surface with syntax highlighting and line numbers.
    Source,
}

/// Inline Markdown formatting applied to a single selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineFormat {
    /// Strong emphasis (`**...**`).
    Bold,
    /// Emphasis (`*...*`).
    Italic,
    /// Strikethrough (`~~...~~`).
    Strike,
    /// Highlight (`==...==`).
    Highlight,
    /// Inline code (`` `...` ``).
    Code,
}

/// Active inline formatting state at the current selection or caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActiveFormats {
    /// Whether `**bold**` covers the active selection.
    pub bold: bool,
    /// Whether `*italic*` covers the active selection.
    pub italic: bool,
    /// Whether `~~strikethrough~~` covers the active selection.
    pub strike: bool,
    /// Whether `==highlight==` covers the active selection.
    pub highlight: bool,
    /// Whether `` `code` `` covers the active selection.
    pub code: bool,
    /// Whether the active selection is inside a Markdown link `[text](url)`.
    pub link: bool,
}

/// Summary statistics and 1-based cursor coordinates for the active document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocumentStats {
    /// Word count (each CJK character counts as 1; Latin words grouped cleanly).
    pub words: usize,
    /// Total Unicode scalar characters in the document body.
    pub chars: usize,
    /// Total line count in the document body.
    pub lines: usize,
    /// 1-based line number of the active caret.
    pub caret_line: usize,
    /// 1-based column (character offset within the caret line).
    pub caret_col: usize,
}

/// One top-level Markdown heading entry for building an interactive outline / TOC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingItem {
    /// Heading level (`1..=6`).
    pub level: u8,
    /// Plain heading text without Markdown delimiters.
    pub text: String,
    /// Normalized anchor slug suitable for [`MarkdownEditor::anchor_scroll`].
    pub anchor: String,
    /// Top-level block index for exact scroll targeting via [`MarkdownEditor::heading_scroll`].
    pub block_index: usize,
    /// Character offset of the heading in the document body.
    pub char_offset: usize,
}

/// Cursor movement in the rendered document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// Previous visible grapheme.
    Left,
    /// Next visible grapheme.
    Right,
    /// Beginning of the previous word.
    WordLeft,
    /// End of the next word.
    WordRight,
    /// Previous viewport of visual rows.
    PageUp,
    /// Next viewport of visual rows.
    PageDown,
    /// Previous visual row.
    Up,
    /// Next visual row.
    Down,
    /// Beginning of the visual row.
    LineStart,
    /// End of the visual row.
    LineEnd,
    /// Beginning of the document.
    DocumentStart,
    /// End of the document.
    DocumentEnd,
}

#[derive(Default)]
struct Composition {
    text: String,
    cursor: Option<usize>,
}

/// An embeddable native Markdown editor.
///
/// Editing positions count Unicode scalar values in the source body (excluding
/// an optional UTF-8 BOM). Hosts own the input loop, clipboard, files and scroll
/// position. After handling input, call [`Self::paint`] before the next hit test.
pub struct MarkdownEditor {
    text: Rope,
    renderer: MarkdownRenderer,
    source_view: SourceView,
    mode: EditMode,
    code_file: bool,
    auto_close_pairs: bool,
    history: History,
    selection: Selection,
    ending: LineEnding,
    revision: u64,
    composition: Composition,
    goal_x: Option<f32>,
    upstream: bool,
    drag: Option<LiveDrag<()>>,
    /// Frozen live-leaf snapshot captured when a mouse press starts so clicks near revealed
    /// Markdown syntax markers or code blocks never flash/collapse between `MouseDown` and `MouseUp`.
    drag_live: Option<(u64, Option<LiveLeaf>)>,
    /// Most recently painted live leaf for the current revision.
    last_live: Option<(u64, LiveLeaf)>,
    /// Click-1 source byte snapshot for stabilizing click-2 double-clicks after click-1 reveals markers.
    last_click: Option<(u64, std::time::Instant, f32, f32, usize)>,
    table_selection: Option<TableSelection<()>>,
    selected_image: Option<(usize, usize)>,
    search: SearchState,
}

impl MarkdownEditor {
    /// Loads the UTF-8 source without rewriting line endings or Markdown.
    pub fn new(markdown: &str) -> Self {
        let body = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
        let text = Rope::from_str(body);
        let ending = LineEnding::detect(&text);
        Self {
            text,
            renderer: MarkdownRenderer::new(markdown),
            source_view: SourceView::default(),
            mode: EditMode::Rich,
            code_file: false,
            auto_close_pairs: true,
            history: History::default(),
            selection: Selection::point(0),
            ending,
            revision: 0,
            composition: Composition::default(),
            goal_x: None,
            upstream: false,
            drag: None,
            drag_live: None,
            last_live: None,
            last_click: None,
            table_selection: None,
            selected_image: None,
            search: SearchState::default(),
        }
    }

    /// Opens an unsaved draft over the last saved UTF-8 source.
    ///
    /// Both snapshots preserve their BOM and every original line ending. Undo
    /// returns to the saved snapshot; an empty saved source represents a new tab.
    pub fn from_draft(saved: &str, draft: &str) -> Self {
        let mut editor = Self::new(saved);
        if saved == draft {
            return editor;
        }

        let saved_body = saved.strip_prefix('\u{feff}').unwrap_or(saved);
        let draft_body = draft.strip_prefix('\u{feff}').unwrap_or(draft);
        let plan = commands::diff_replace_plan(&editor.text, 0, saved_body, draft_body, 0, false);
        let selection = Selection::point(0);
        let mut transaction = edit::replace_selection(
            &editor.text,
            Selection::new(plan.replace.start, plan.replace.end),
            &plan.insert,
            EditKind::Other,
        );
        transaction.before = selection;
        transaction.after = selection;
        transaction.apply(&mut editor.text);

        let before = SourceFormat {
            utf8_bom: saved_body.len() != saved.len(),
            line_ending: editor.ending,
        };
        let after = SourceFormat {
            utf8_bom: draft_body.len() != draft.len(),
            line_ending: LineEnding::detect(&editor.text),
        };
        editor.set_source_format(after);
        editor
            .history
            .push(transaction.with_source_format(before, after));
        editor.finish_edit(selection, None);
        editor
    }

    /// Replaces the whole document and resets undo and selection.
    pub fn load(&mut self, markdown: &str) {
        self.text = Rope::from_str(markdown.strip_prefix('\u{feff}').unwrap_or(markdown));
        self.renderer.clear_images();
        self.renderer.set_markdown(markdown);
        self.source_view.invalidate();
        self.source_view.clear_folds();
        self.history.clear();
        self.drag = None;
        self.drag_live = None;
        self.last_live = None;
        self.last_click = None;
        self.table_selection = None;
        self.selected_image = None;
        self.ending = LineEnding::detect(&self.text);
        self.revision = self.revision.wrapping_add(1);
        self.set_selection(Selection::point(0));
        self.sync_search(Some(0));
    }

    /// Returns the original source with only the applied edits, including its BOM.
    pub fn markdown(&self) -> String {
        let mut source = String::with_capacity(self.text.len_bytes() + self.renderer.bom_bytes);
        if self.renderer.bom_bytes != 0 {
            source.push('\u{feff}');
        }
        for chunk in self.text.chunks() {
            source.push_str(chunk);
        }
        source
    }

    /// Writes UTF-8 source directly, preserving its BOM and original line endings.
    ///
    /// # Errors
    /// Propagates a failure from the supplied writer.
    pub fn write_markdown(&self, mut out: impl Write) -> io::Result<()> {
        if self.renderer.bom_bytes != 0 {
            out.write_all(&[0xef, 0xbb, 0xbf])?;
        }
        for chunk in self.text.chunks() {
            out.write_all(chunk.as_bytes())?;
        }
        Ok(())
    }

    /// Returns the current document revision for detecting source changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the original Markdown covered by the selection.
    pub fn selected_markdown(&self) -> String {
        self.text.slice(self.selection.range()).to_string()
    }

    /// Returns the line ending used when generating new lines.
    pub fn line_ending(&self) -> LineEnding {
        self.ending
    }

    /// Returns whether the active document preserves a leading UTF-8 BOM.
    pub fn has_bom(&self) -> bool {
        self.renderer.bom_bytes != 0
    }

    /// Converts all line endings in the document to `ending` in a single atomic undoable edit.
    ///
    /// Returns `true` if the active line ending or document bytes changed.
    pub fn set_line_ending(&mut self, ending: LineEnding) -> bool {
        let target = ending.as_str();
        let current = self.text.to_string();
        let normalized = current.replace("\r\n", "\n").replace('\r', "\n");
        let converted = if target == "\n" {
            normalized
        } else {
            normalized.replace('\n', target)
        };
        if self.ending == ending && converted == current {
            return false;
        }
        let before_fmt = SourceFormat {
            utf8_bom: self.has_bom(),
            line_ending: self.ending,
        };
        let after_fmt = SourceFormat {
            utf8_bom: self.has_bom(),
            line_ending: ending,
        };
        let len_chars = self.text.len_chars();
        let mut tx = edit::replace_selection(
            &self.text,
            Selection::new(0, len_chars),
            &converted,
            EditKind::Other,
        );
        tx.before = self.selection;
        let clamped_head = self.selection.head.min(converted.chars().count());
        let clamped_anchor = self.selection.anchor.min(converted.chars().count());
        tx.after = Selection::new(clamped_anchor, clamped_head);
        let tx = tx.with_source_format(before_fmt, after_fmt);
        self.set_source_format(after_fmt);
        if tx
            .changes
            .iter()
            .all(|change| change.inserted == change.removed)
        {
            self.history.push(tx);
            self.revision = self.revision.wrapping_add(1);
            return true;
        }
        self.apply(tx);
        true
    }

    /// Marks whether this editor hosts a standalone code/config file (full-bleed Code Editor Mode).
    pub fn set_code_file(&mut self, is_code: bool) {
        self.code_file = is_code;
        if is_code {
            self.set_mode(EditMode::Source);
        }
    }

    /// Returns whether this editor is in standalone Code Editor Mode.
    pub fn is_code_file(&self) -> bool {
        self.code_file
    }

    /// Enables or disables automatic bracket/quote closing pairs in Source / Code Editor Mode.
    pub fn set_auto_close_pairs(&mut self, enabled: bool) {
        self.auto_close_pairs = enabled;
        let mut opts = self.source_view.options();
        opts.auto_close_pairs = enabled;
        self.source_view.set_options(opts);
    }

    /// Returns whether automatic bracket/quote closing pairs are enabled.
    pub fn auto_close_pairs(&self) -> bool {
        self.auto_close_pairs
    }

    /// Applies complete Source / Code Editor formatting and visual options.
    pub fn set_code_editor_options(&mut self, options: CodeEditorOptions) {
        self.auto_close_pairs = options.auto_close_pairs;
        self.source_view.set_options(options);
    }

    /// Returns the active Source / Code Editor options.
    pub fn code_editor_options(&self) -> CodeEditorOptions {
        self.source_view.options()
    }

    /// Sets the syntax-highlighting language for Source / Code Editor Mode by language ID.
    ///
    /// Pass `None` to reset to plain text. Returns `true` when the language ID was recognized.
    pub fn set_source_language(&mut self, lang_id: Option<&str>) -> bool {
        let Some(lang) = lang_id.and_then(lume_syntax::find).or_else(|| {
            lang_id
                .is_none()
                .then(|| lume_syntax::find("plain"))
                .flatten()
        }) else {
            return false;
        };
        self.source_view.set_language(lang);
        true
    }

    /// Auto-detects and assigns the syntax language from `file_name` and the document's first line.
    pub fn set_source_language_for_file(&mut self, file_name: &str) -> &'static str {
        let first_line = if self.text.len_lines() > 0 {
            self.text.line(0).to_string()
        } else {
            String::new()
        };
        let lang = lume_syntax::detect_with_first_line(file_name, &first_line);
        self.source_view.set_language(lang);
        lang.id
    }

    /// Returns the active Source / Code Editor syntax language ID (e.g. `"markdown"`, `"typescript"`, `"rust"`).
    pub fn source_language_id(&self) -> &'static str {
        self.source_view.language().id
    }

    /// Returns the active Source / Code Editor syntax language display name (e.g. `"TypeScript"`, `"Rust"`).
    pub fn source_language_name(&self) -> &'static str {
        self.source_view.language().name
    }

    /// Toggles a code fold chevron at `(x, y)` in Source / Code Editor Mode.
    pub fn toggle_fold_at(&mut self, x: f32, y: f32) -> bool {
        if self.mode != EditMode::Source {
            return false;
        }
        self.source_view.toggle_fold_at(x, y)
    }

    /// Exports the current document as standalone HTML5 (styled or unstyled).
    pub fn export_html(&self, title: &str, styled: bool) -> String {
        let md = self.markdown();
        crate::export::export_html(&md, title, self.style(), styled)
    }

    /// Rasterizes the full document offscreen (including all loaded images) for PNG or PDF export.
    ///
    /// # Errors
    /// Returns an error string if the offscreen renderer fails to initialize.
    pub fn rasterize_for_export(
        &self,
        logical_width: f32,
        scale: f32,
    ) -> Result<crate::ExportImage, String> {
        let md = self.markdown();
        let imgs: Vec<(&str, crate::MarkdownImage)> = self
            .renderer
            .images
            .iter()
            .map(|(k, v)| (k, v.clone()))
            .collect();
        crate::export::rasterize_document(&md, self.style(), logical_width, scale, &imgs)
    }

    /// Detects an active `:shortcode` prefix right before the collapsed caret in Rich mode.
    ///
    /// Returns `(colon_char_offset, query)` when at least 2 ASCII shortcode characters follow `:`.
    pub fn emoji_shortcode_prefix(&self) -> Option<(usize, String)> {
        if self.mode != EditMode::Rich || !self.selection.is_empty() || self.is_composing() {
            return None;
        }
        if self.leaf().is_some_and(|leaf| !leaf.prose && !leaf.table) {
            return None;
        }
        let head = self.selection.head.min(self.text.len_chars());
        let line_start = self.text.line_to_char(self.text.char_to_line(head));
        let scan_from = head.saturating_sub(32).max(line_start);
        let slice = self.text.slice(scan_from..head).to_string();
        let colon_rel = slice.rfind(':')?;
        let query = &slice[colon_rel + 1..];
        if query.len() < 2
            || !query
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-'))
        {
            return None;
        }
        let before_colon = slice[..colon_rel].chars().next_back();
        if before_colon.is_some_and(|c| c.is_ascii_alphanumeric() || c == ':' || c == '\\') {
            return None;
        }
        let colon_char = scan_from + slice[..colon_rel].chars().count();
        Some((colon_char, query.to_owned()))
    }

    /// Replaces `colon_char_offset..caret` with `:{shortcode}:` as a single undoable edit.
    pub fn complete_emoji_shortcode(&mut self, colon_char_offset: usize, shortcode: &str) -> bool {
        let head = self.selection.head.min(self.text.len_chars());
        if colon_char_offset >= head || shortcode.is_empty() {
            return false;
        }
        let insert = format!(":{shortcode}:");
        let after = Selection::point(colon_char_offset + insert.chars().count());
        self.replace(
            colon_char_offset..head,
            &insert,
            EditKind::Other,
            Some(after),
        );
        true
    }

    /// Computes live word/character/line counts and 1-based caret line/column coordinates.
    pub fn stats(&self) -> DocumentStats {
        let head = self.selection.head.min(self.text.len_chars());
        let line_idx = self.text.char_to_line(head);
        let col = head.saturating_sub(self.text.line_to_char(line_idx));
        DocumentStats {
            words: words::count(self.text.chunks()),
            chars: self.text.len_chars(),
            lines: self.text.len_lines().max(1),
            caret_line: line_idx + 1,
            caret_col: col + 1,
        }
    }

    /// Returns all non-empty top-level headings in document order for outline navigation.
    pub fn headings(&self) -> Vec<HeadingItem> {
        let keys = self.renderer.parsed.heading_keys();
        self.renderer
            .parsed
            .blocks
            .iter()
            .zip(keys)
            .zip(&self.renderer.parsed.ranges)
            .enumerate()
            .filter_map(|(block_index, ((block, key), range))| match block {
                Block::Heading(level, inline) if !inline.text.trim().is_empty() => {
                    Some(HeadingItem {
                        level: *level,
                        text: inline.text.trim().to_owned(),
                        anchor: key?,
                        block_index,
                        char_offset: self.char_at(range.start),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// Returns the document scroll offset (`scroll_y`) for a [`HeadingItem`] in Rich mode.
    ///
    /// Uses the heading's exact top-level block geometry so live-edited and duplicate headings
    /// always scroll to their distinct vertical positions.
    pub fn heading_scroll(&self, heading: &HeadingItem) -> Option<f32> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer.last_view?;
        let laid = self.renderer.layout.as_ref()?;
        (heading.block_index < laid.block_count())
            .then(|| laid.top(heading.block_index))
            .or_else(|| self.anchor_scroll(&heading.anchor))
    }

    /// Returns whether the current revision differs from the saved revision.
    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    /// Records the current revision as saved after the host writes it successfully.
    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
    }

    /// Returns the active selection in source character offsets.
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Sets the selection, clamped to valid grapheme boundaries.
    pub fn set_selection(&mut self, selection: Selection) {
        let snap =
            |at: usize| movement::snap_rope_to_grapheme(&self.text, at.min(self.text.len_chars()));
        self.selection = Selection::new(snap(selection.anchor), snap(selection.head));
        if self.mode == EditMode::Source {
            let line = self
                .text
                .char_to_line(self.selection.head.min(self.text.len_chars()));
            self.source_view.reveal_line(line);
        }
        self.table_selection = None;
        self.selected_image = None;
        self.history.seal();
        self.goal_x = None;
        self.upstream = false;
        self.cancel_composition();
    }

    /// Whether a rectangular multi-cell table selection is active.
    pub fn has_table_selection(&self) -> bool {
        self.active_table_selection().is_some()
    }

    /// Returns the active rectangular table selection as `(rows, cols)` visual indices.
    pub fn table_selection_bounds(&self) -> Option<(RangeInclusive<usize>, RangeInclusive<usize>)> {
        let sel = self.active_table_selection()?;
        Some((sel.rows(), sel.cols()))
    }

    /// Dismisses an active multi-cell table selection without modifying document text.
    pub fn dismiss_table_selection(&mut self) -> bool {
        let Some(sel) = self.active_table_selection().cloned() else {
            return false;
        };
        let (row, col) = (*sel.rows().start(), *sel.cols().start());
        self.collapse_table_selection_to(&sel.range, row, col);
        true
    }

    /// Selects the active block or cell first, then expands to the document body on a repeat call.
    pub fn select_all(&mut self) {
        if self.mode == EditMode::Source {
            self.set_selection(Selection::new(0, self.text.len_chars()));
            return;
        }
        let body_start = self.body_start_char();
        if self.active_table_selection().is_some() {
            let start = if body_start < self.text.len_chars() {
                body_start
            } else {
                0
            };
            self.set_selection(Selection::new(start, self.text.len_chars()));
            return;
        }
        let target =
            commands::plan_select_all(&self.text, self.leaf().as_ref(), self.selection, body_start);
        self.set_selection(target);
    }

    /// Returns the active editing mode (`Rich` or `Source`).
    pub fn mode(&self) -> EditMode {
        self.mode
    }

    /// Switches between rich WYSIWYG mode and raw Markdown source mode without mutating text or history.
    pub fn set_mode(&mut self, mode: EditMode) {
        if self.mode == mode {
            return;
        }
        if mode == EditMode::Source {
            self.dismiss_table_selection();
            self.selected_image = None;
        }
        self.mode = mode;
        self.drag = None;
        self.drag_live = None;
        self.last_live = None;
        self.last_click = None;
        self.goal_x = None;
        self.upstream = false;
        self.cancel_composition();
        self.history.seal();
    }

    /// Toggles between rich WYSIWYG mode and raw Markdown source mode, returning the new mode.
    pub fn toggle_mode(&mut self) -> EditMode {
        let next = match self.mode {
            EditMode::Rich => EditMode::Source,
            EditMode::Source => EditMode::Rich,
        };
        self.set_mode(next);
        next
    }

    /// Sets the active in-document search query and options, returning the total match count.
    pub fn set_search(&mut self, query: &str, options: SearchOptions) -> usize {
        self.search.set_query(
            &self.text,
            self.revision,
            query,
            options,
            self.selection.from(),
        )
    }

    /// Clears the active search query and removes all search highlight decorations.
    pub fn clear_search(&mut self) {
        self.search.clear();
    }

    /// Returns the current search query (empty when search is inactive).
    pub fn search_query(&self) -> &str {
        self.search.query()
    }

    /// Returns the current search matching options.
    pub fn search_options(&self) -> SearchOptions {
        self.search.options()
    }

    /// Returns all current search matches in document order.
    pub fn search_matches(&self) -> &[SearchMatch] {
        self.search.matches()
    }

    /// Returns the number of matches for the active search query.
    pub fn search_match_count(&self) -> usize {
        self.search.matches().len()
    }

    /// Returns the 0-based index of the currently focused search match, if any.
    pub fn active_search_match(&self) -> Option<usize> {
        self.search.active()
    }

    /// Advances to the next search match (wrapping around) and selects it.
    pub fn find_next(&mut self) -> Option<Selection> {
        self.search.sync(&self.text, self.revision, None);
        let selection = self.search.step_next(self.selection)?;
        self.set_selection(selection);
        Some(selection)
    }

    /// Moves to the previous search match (wrapping around) and selects it.
    pub fn find_prev(&mut self) -> Option<Selection> {
        self.search.sync(&self.text, self.revision, None);
        let selection = self.search.step_prev(self.selection)?;
        self.set_selection(selection);
        Some(selection)
    }

    /// Replaces the currently active search match and advances to the next match.
    pub fn replace_current(&mut self, replacement: &str) -> bool {
        self.search.sync(&self.text, self.revision, None);
        let matches = self.search.matches();
        let selection = self.selection.range();
        let index = matches.partition_point(|hit| hit.chars.start < selection.start);
        let Some(target) = matches
            .get(index)
            .filter(|hit| hit.chars == selection)
            .or_else(|| self.search.active_match())
        else {
            return false;
        };
        let target_range = target.chars.clone();
        let insert = self.normalize_line_endings(replacement);
        let next_anchor = target_range.start + insert.chars().count();
        self.replace(target_range, &insert, EditKind::Other, None);
        self.search.set_active_from(next_anchor, true);
        if let Some(next) = self.search.active_match().map(|m| m.chars.clone()) {
            self.set_selection(Selection::new(next.start, next.end));
        }
        true
    }

    /// Replaces all matches for the active search query in a single atomic undo transaction.
    pub fn replace_all(&mut self, replacement: &str) -> usize {
        self.search.sync(&self.text, self.revision, None);
        let insert = self.normalize_line_endings(replacement);
        let Some((tx, count)) = self
            .search
            .plan_replace_all(&self.text, self.selection, &insert)
        else {
            return 0;
        };
        self.apply(tx);
        count
    }

    /// Returns the rendered image hit at a logical viewport point, if any.
    pub fn image_at(&self, x: f32, y: f32) -> Option<ImageHit> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer
            .image_hits
            .iter()
            .rev()
            .find(|hit| hit.rect.contains(x, y))
            .cloned()
    }

    /// Returns the currently selected image hit geometry, if visible in the last painted frame.
    pub fn selected_image(&self) -> Option<ImageHit> {
        if self.mode == EditMode::Source {
            return None;
        }
        let (source_byte, _) = self.selected_image?;
        self.renderer
            .image_hits
            .iter()
            .find(|hit| hit.source_byte == source_byte)
            .cloned()
    }

    /// Inspects the currently selected image's attributes in Markdown / HTML source.
    pub fn selected_image_info(&self) -> Option<ImageInfo> {
        let (source_byte, block_end) = self.selected_image?;
        objects::inspect_image(&self.text, source_byte, block_end)
    }

    /// Selects the image at `(x, y)` for interactive resize/align/edit controls.
    pub fn select_image_at(&mut self, x: f32, y: f32) -> Option<ImageHit> {
        let hit = self.image_at(x, y)?;
        let caret = self.char_at(hit.source_byte);
        self.set_selection(Selection::point(caret));
        self.selected_image = Some((hit.source_byte, hit.block_end));
        Some(hit)
    }

    /// Dismisses the active image selection, if any.
    pub fn clear_image_selection(&mut self) -> bool {
        self.selected_image.take().is_some()
    }

    /// Inspects an image's attributes at the given source byte offset and block end.
    pub fn inspect_image(&self, source_byte: usize, block_end: usize) -> Option<ImageInfo> {
        objects::inspect_image(&self.text, source_byte, block_end)
    }

    /// Resizes an image to `width` (`None` resets explicit sizing back to natural/Markdown form).
    pub fn resize_image(
        &mut self,
        source_byte: usize,
        block_end: usize,
        width: Option<ImageWidth>,
    ) -> bool {
        let was_selected = self.selected_image.is_some_and(|(s, _)| s == source_byte);
        let Some(plan) = objects::plan_resize_image(&self.text, source_byte, block_end, width)
        else {
            return false;
        };
        let old_len = self.text.len_bytes();
        self.apply_plan(plan);
        if was_selected {
            let new_len = self.text.len_bytes();
            let delta = new_len as isize - old_len as isize;
            let new_block_end = (block_end as isize + delta).clamp(0, new_len as isize) as usize;
            self.selected_image = Some((source_byte.min(new_len), new_block_end));
        }
        true
    }

    /// Updates the horizontal alignment of a standalone image (`<p align="...">`).
    pub fn align_image(&mut self, source_byte: usize, block_end: usize, align: ImageAlign) -> bool {
        let was_selected = self.selected_image.is_some_and(|(s, _)| s == source_byte);
        let Some(info) = objects::inspect_image(&self.text, source_byte, block_end) else {
            return false;
        };
        let Some(plan) = objects::plan_align_image(&self.text, source_byte, block_end, align)
        else {
            return false;
        };
        let old_len = self.text.len_bytes();
        let wrapper_prefix_len = match align {
            ImageAlign::None => 0,
            ImageAlign::Left => "<p align=\"left\">".len(),
            ImageAlign::Center => "<p align=\"center\">".len(),
            ImageAlign::Right => "<p align=\"right\">".len(),
        };
        let base_start = info.range.start;
        self.apply_plan(plan);
        if was_selected {
            let new_len = self.text.len_bytes();
            let delta = new_len as isize - old_len as isize;
            let new_block_end = (block_end as isize + delta).clamp(0, new_len as isize) as usize;
            let new_source = (base_start + wrapper_prefix_len).min(new_len);
            self.selected_image = Some((new_source, new_block_end));
        }
        true
    }

    /// Updates an image's alt text, destination path/URL, and optional title.
    pub fn update_image(
        &mut self,
        source_byte: usize,
        block_end: usize,
        alt: &str,
        src: &str,
        title: &str,
    ) -> bool {
        let was_selected = self.selected_image.is_some_and(|(s, _)| s == source_byte);
        let Some(plan) =
            objects::plan_update_image(&self.text, source_byte, block_end, alt, src, title)
        else {
            return false;
        };
        let old_len = self.text.len_bytes();
        self.apply_plan(plan);
        if was_selected {
            let new_len = self.text.len_bytes();
            let delta = new_len as isize - old_len as isize;
            let new_block_end = (block_end as isize + delta).clamp(0, new_len as isize) as usize;
            self.selected_image = Some((source_byte.min(new_len), new_block_end));
        }
        true
    }

    /// Deletes an image (including standalone `<p align=...>` wrappers and extra blank lines).
    pub fn delete_image(&mut self, source_byte: usize, block_end: usize) -> bool {
        let Some(plan) = objects::plan_delete_image(&self.text, source_byte, block_end) else {
            return false;
        };
        self.apply_plan(plan);
        true
    }

    /// Inspects the Markdown link enclosing the current caret, if any.
    pub fn link_info_at_caret(&self) -> Option<LinkInfo> {
        objects::inspect_link_at(&self.text, self.head_byte())
    }

    /// Inspects the Markdown link at a logical viewport point, if any.
    pub fn link_info_at_point(&self, x: f32, y: f32) -> Option<LinkInfo> {
        if self.mode == EditMode::Source {
            return None;
        }
        let byte = self.source_at(x, y, false)?;
        objects::inspect_link_at(&self.text, byte)
    }

    /// Updates an existing Markdown link's visible label, URL, and optional title.
    pub fn update_link(&mut self, range: Range<usize>, text: &str, url: &str, title: &str) -> bool {
        let Some(plan) = objects::plan_update_link(&self.text, range, text, url, title) else {
            return false;
        };
        self.apply_plan(plan);
        true
    }

    /// Inserts a Markdown link `[text](url "title")` replacing the active selection.
    pub fn insert_link(&mut self, text: &str, url: &str, title: &str) -> bool {
        let range = self.selection.range();
        let byte_range = self.text.char_to_byte(range.start)..self.text.char_to_byte(range.end);
        let Some(plan) = objects::plan_update_link(&self.text, byte_range, text, url, title) else {
            return false;
        };
        self.apply_plan(plan);
        true
    }

    /// Removes the Markdown link syntax in `range`, keeping its visible label text.
    pub fn remove_link(&mut self, range: Range<usize>) -> bool {
        let Some(plan) = objects::plan_unlink(&self.text, range) else {
            return false;
        };
        self.apply_plan(plan);
        true
    }

    /// Returns the rendered code block or diagram hit at `(x, y)`, if any.
    pub fn code_block_at(&self, x: f32, y: f32) -> Option<CodeHit> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer
            .code_hits
            .iter()
            .rev()
            .find(|hit| hit.rect.contains(x, y))
            .cloned()
    }

    /// Returns the rendered fenced code block matching `fence_byte`, if visible in the last frame.
    pub fn code_block_by_fence(&self, fence_byte: usize) -> Option<CodeHit> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer
            .code_hits
            .iter()
            .find(|hit| hit.fence_byte == Some(fence_byte))
            .cloned()
    }

    /// Updates the opening fence language of the code block at `fence_byte`.
    pub fn set_code_language(&mut self, fence_byte: usize, lang: &str) -> bool {
        let Some(target) = lume_richtext::locate_code_language_badge(&self.text, fence_byte) else {
            return false;
        };
        let Some(plan) = lume_richtext::plan_accept_code_language(
            &self.text,
            target.start_char,
            lang.trim(),
            true,
            self.crlf(),
        ) else {
            return false;
        };
        self.apply_plan(plan);
        true
    }

    /// Returns the rendered Callout header badge at `(x, y)`, if any.
    pub fn callout_badge_at(&self, x: f32, y: f32) -> Option<CalloutHit> {
        if self.mode == EditMode::Source {
            return None;
        }
        let &(rect, hint_byte) = self
            .renderer
            .callout_hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(x, y))?;
        let target = lume_richtext::locate_callout_badge(&self.text, hint_byte)?;
        Some(CalloutHit {
            rect,
            hint_byte,
            alert: target.alert,
        })
    }

    /// Changes a Callout block's alert kind (`None` converts it back to a plain blockquote).
    pub fn set_callout_kind(&mut self, hint_byte: usize, alert: Option<Alert>) -> bool {
        let Some(target) = lume_richtext::locate_callout_badge(&self.text, hint_byte) else {
            return false;
        };
        let Some(plan) = lume_richtext::plan_accept_callout(
            &self.text,
            target.start_char,
            self.selection.head,
            alert,
            true,
            self.crlf(),
        ) else {
            return false;
        };
        self.apply_plan(plan);
        true
    }

    /// Detects a Math, Footnote, or HTML object at `(x, y)` for in-place source editing.
    pub fn source_object_at(&self, x: f32, y: f32) -> Option<SourceObject> {
        if self.mode == EditMode::Source {
            return None;
        }
        let byte = self.source_at(x, y, false)?;
        objects::inspect_source_object(&self.text, &self.renderer.parsed, byte)
    }

    /// Detects a Math, Footnote, or HTML object at the current caret.
    pub fn source_object_at_caret(&self) -> Option<SourceObject> {
        if self.mode == EditMode::Source {
            return None;
        }
        objects::inspect_source_object(&self.text, &self.renderer.parsed, self.head_byte())
    }

    /// Places the caret inside `obj`'s live source editor (or jumps to a footnote definition).
    pub fn focus_source_object(&mut self, obj: &SourceObject) -> bool {
        let sel = objects::focus_selection_for(&self.text, &self.renderer.parsed, obj);
        self.set_selection(sel);
        true
    }

    /// Returns the raw LaTeX expression when the caret is actively inside an inline `$...$` span.
    pub fn inline_math_at_caret(&self) -> Option<String> {
        if self.mode == EditMode::Source {
            return None;
        }
        objects::inline_math_at(&self.text, &self.renderer.parsed, self.head_byte())
    }

    /// Returns the renderer's style.
    pub fn style(&self) -> MarkdownStyle {
        self.renderer.style()
    }

    /// Applies a style supplied by the embedding host.
    pub fn set_style(&mut self, style: MarkdownStyle) {
        if self.renderer.style() != style {
            self.renderer.set_style(style);
            self.source_view.invalidate();
        }
    }

    /// Clears the font and layout caches after the host changes fonts or scale.
    pub fn invalidate_fonts(&mut self) {
        self.renderer.invalidate_fonts();
        self.source_view.invalidate();
    }

    /// Registers decoded image data for the given Markdown destination.
    pub fn set_image(&mut self, destination: &str, image: Option<crate::MarkdownImage>) {
        self.renderer.set_image(destination, image);
    }

    /// Returns image destinations from the current document.
    pub fn image_destinations(&self) -> Vec<&str> {
        self.renderer.image_destinations()
    }

    /// Returns the document's YAML image root override, if present.
    pub fn image_root(&self) -> Option<&str> {
        self.renderer.image_root()
    }

    /// Removes images registered by a previous host or document location.
    pub fn clear_images(&mut self) {
        self.renderer.clear_images();
    }

    /// Maps a heading or footnote fragment to a document scroll offset.
    pub fn anchor_scroll(&self, fragment: &str) -> Option<f32> {
        self.renderer.anchor_scroll(fragment)
    }

    /// Expands or collapses a rendered details block without changing its source.
    pub fn toggle_details_at(&mut self, x: f32, y: f32) -> bool {
        if self.mode == EditMode::Source {
            return false;
        }
        self.renderer.toggle_details_at(x, y)
    }

    /// Inserts committed keyboard text, replacing the selection.
    pub fn insert_text(&mut self, text: &str) {
        let kind = if self.selection.is_empty() && text.chars().count() == 1 {
            EditKind::Typing
        } else {
            EditKind::Other
        };
        if self.mode == EditMode::Source {
            if self.auto_close_pairs && self.try_source_auto_pair(text) {
                return;
            }
            self.replace(self.selection.range(), text, kind, None);
            return;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            let (rows, cols) = (sel.rows(), sel.cols());
            if let Some(plan) =
                table_edit::plan_replace_cells(&self.text, sel.range, rows, cols, text)
            {
                self.apply_plan(plan);
            }
            return;
        }
        if matches!(text, "\x60" | "~")
            && let Some(plan) = input_rules::plan_fence_char_rule(
                &self.text,
                self.selection,
                self.leaf().as_ref(),
                text,
                self.ending,
            )
        {
            self.apply_input_rule(plan);
            return;
        }
        if text == " "
            && let Some(plan) = input_rules::plan_space_input_rule(
                &self.text,
                self.selection,
                self.leaf().as_ref(),
                self.ending,
            )
        {
            self.apply_input_rule(plan);
            return;
        }
        self.insert_committed(text, kind);
    }

    fn insert_committed(&mut self, text: &str, kind: EditKind) {
        if self.mode == EditMode::Source {
            if self.auto_close_pairs && self.try_source_auto_pair(text) {
                return;
            }
            self.replace(self.selection.range(), text, kind, None);
            return;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            let (rows, cols) = (sel.rows(), sel.cols());
            if let Some(plan) =
                table_edit::plan_replace_cells(&self.text, sel.range, rows, cols, text)
            {
                self.apply_plan(plan);
            }
            return;
        }
        if let Some((range, rows, cols)) = self.cross_cell_selection() {
            if let Some(plan) = table_edit::plan_replace_cells(&self.text, range, rows, cols, text)
            {
                self.apply_plan(plan);
            }
            return;
        }
        let leaf = self.leaf();
        if (text.contains('|') || text.contains(['\r', '\n']))
            && let Some(encoded) =
                commands::plan_table_paste(&self.text, leaf.as_ref(), self.selection, text)
        {
            self.replace(self.selection.range(), &encoded, kind, None);
        } else if !self.selection.is_empty() {
            self.replace_selection_smart(text, kind);
        } else {
            self.replace(self.selection.range(), text, kind, None);
        }
    }

    /// Pastes text with context-aware smart Markdown conversions in rich mode, or raw text in source mode.
    ///
    /// In rich prose paragraphs, pasting a URL over selected text creates a Markdown link, pasting an
    /// image URL inserts an image, pasting TSV converts it into a GFM table, and pasting an indented
    /// Markdown list normalizes it cleanly onto blank or empty list lines.
    pub fn paste(&mut self, text: &str) {
        if self.mode == EditMode::Source {
            self.paste_raw(text);
            return;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            let (rows, cols) = (sel.rows(), sel.cols());
            self.paste_into_table_cells(Some(sel.block), sel.range, rows, cols, text);
            return;
        }
        if let Some((range, rows, cols)) = self.cross_cell_selection() {
            self.paste_into_table_cells(None, range, rows, cols, text);
            return;
        }
        let leaf = self.leaf();
        if let Some(leaf) = leaf.as_ref().filter(|leaf| leaf.table) {
            if text.contains('\t') && self.paste_tsv_from_active_cell(leaf, text) {
                return;
            }
            if let Some(insert) =
                commands::plan_table_paste(&self.text, Some(leaf), self.selection, text)
            {
                self.replace(self.selection.range(), &insert, EditKind::Other, None);
                return;
            }
        }
        let normalized_lf = text.replace("\r\n", "\n").replace('\r', "\n");
        if let Some(spot) = clipboard::prose_spot(
            &self.text,
            self.selection,
            Some(&self.renderer.parsed),
            true,
        ) {
            if let Some(smart) =
                clipboard::plan_paste_text(&self.text, self.selection, &spot, &normalized_lf, true)
            {
                let insert = self.normalize_line_endings(&smart);
                self.replace(self.selection.range(), &insert, EditKind::Other, None);
                return;
            }
            if let Some(plan) = clipboard::plan_paste_list(self.selection, &spot, &normalized_lf) {
                self.apply_paste_plan(plan);
                return;
            }
        }
        self.paste_raw(&normalized_lf);
    }

    /// Pastes rich clipboard HTML by converting semantic structure to Markdown, falling back to plain text.
    ///
    /// Accepts raw HTML fragments, full HTML documents with `<!--StartFragment-->` markers, or Windows
    /// `CF_HTML` payloads. Inside code blocks or source mode, falls back directly to `plain`.
    pub fn paste_html(&mut self, html: &str, plain: Option<&str>) -> bool {
        if self.mode == EditMode::Source {
            if let Some(plain) = plain {
                self.paste_raw(plain);
                return true;
            }
            return false;
        }
        let fragment = extract_html_fragment(html);
        if let Some(sel) = self.active_table_selection().cloned() {
            let (rows, cols) = (sel.rows(), sel.cols());
            let payload = from_html::html_table_tsv(fragment)
                .or_else(|| plain.map(str::to_owned))
                .unwrap_or_else(|| from_html::from_html(fragment).text.trim_end().to_owned());
            if payload.is_empty() {
                return false;
            }
            self.paste_into_table_cells(Some(sel.block), sel.range, rows, cols, &payload);
            return true;
        }
        if let Some((range, rows, cols)) = self.cross_cell_selection() {
            let payload = from_html::html_table_tsv(fragment)
                .or_else(|| plain.map(str::to_owned))
                .unwrap_or_else(|| from_html::from_html(fragment).text.trim_end().to_owned());
            if payload.is_empty() {
                return false;
            }
            self.paste_into_table_cells(None, range, rows, cols, &payload);
            return true;
        }
        let leaf = self.leaf();
        if let Some(leaf) = leaf.as_ref().filter(|leaf| leaf.table) {
            if let Some(tsv) = from_html::html_table_tsv(fragment)
                && self.paste_tsv_from_active_cell(leaf, &tsv)
            {
                return true;
            }
            if let Some(plain) = plain.filter(|p| p.contains('\t'))
                && self.paste_tsv_from_active_cell(leaf, plain)
            {
                return true;
            }
            let converted = from_html::from_html(fragment);
            let trimmed = converted.text.trim();
            if (converted.rich || plain.is_none())
                && !trimmed.is_empty()
                && let Some(encoded) =
                    commands::plan_table_paste(&self.text, Some(leaf), self.selection, trimmed)
            {
                self.replace(self.selection.range(), &encoded, EditKind::Other, None);
                return true;
            }
            if let Some(plain) = plain {
                self.paste(plain);
                return true;
            }
            return false;
        }
        if let Some(spot) = clipboard::prose_spot(
            &self.text,
            self.selection,
            Some(&self.renderer.parsed),
            true,
        ) && let Some(plan) =
            clipboard::plan_paste_html_action(&spot, fragment, plain.is_some(), true)
        {
            self.apply_paste_plan(plan);
            return true;
        }
        if let Some(plain) = plain {
            self.paste(plain);
            return true;
        }
        false
    }

    /// Pastes literal text, escaping Markdown markers in rich text paragraphs without smart rewrites.
    pub fn paste_plain(&mut self, text: &str) {
        if self.mode == EditMode::Source {
            self.paste_raw(text);
            return;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            let (rows, cols) = (sel.rows(), sel.cols());
            self.paste_into_table_cells(Some(sel.block), sel.range, rows, cols, text);
            return;
        }
        if let Some((range, rows, cols)) = self.cross_cell_selection() {
            self.paste_into_table_cells(None, range, rows, cols, text);
            return;
        }
        let leaf = self.leaf();
        if leaf.as_ref().is_some_and(|leaf| !leaf.prose && !leaf.table) {
            self.paste_raw(text);
            return;
        }
        let literal = clipboard::escape_markdown_plain(text);
        if let Some(leaf) = leaf.as_ref().filter(|leaf| leaf.table)
            && let Some(encoded) =
                commands::plan_table_paste(&self.text, Some(leaf), self.selection, &literal)
        {
            self.replace(self.selection.range(), &encoded, EditKind::Other, None);
            return;
        }
        self.paste_raw(&literal);
    }

    /// Supplies temporary IME text and a caret byte offset within that text.
    ///
    /// Composition stays outside source and undo history until committed.
    pub fn set_composition(&mut self, text: String, caret: Option<usize>) {
        let cursor = caret.map(|byte| {
            (0..=byte.min(text.len()))
                .rev()
                .find(|&at| text.is_char_boundary(at))
                .unwrap_or(0)
        });
        self.composition = Composition { text, cursor };
    }

    /// Inserts an IME commit as a separate undo transaction.
    pub fn commit_composition(&mut self, text: &str) {
        self.cancel_composition();
        if !text.is_empty() {
            self.insert_committed(text, EditKind::Other);
        }
    }

    /// Whether provisional IME text is currently on the canvas.
    pub fn is_composing(&self) -> bool {
        !self.composition.text.is_empty()
    }

    /// Clears provisional IME text.
    pub fn cancel_composition(&mut self) {
        self.composition.text.clear();
        self.composition.cursor = None;
    }

    /// Inserts the context-appropriate line break, continuing lists and quotes.
    ///
    /// Pressing Enter inside a Markdown table exits the table and opens a new paragraph below it;
    /// pass `soft = true` (Shift+Enter) to insert an inline `<br>` inside the active cell.
    pub fn enter(&mut self, soft: bool) {
        if self.mode == EditMode::Source {
            self.enter_source();
            return;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            if !soft {
                if let Some(plan) =
                    table_edit::plan_leave_table_range(&self.text, sel.range, self.crlf())
                {
                    self.apply_plan(plan);
                }
                return;
            }
            self.collapse_table_selection_to(&sel.range, sel.focus.0, sel.focus.1);
            if let Some(plan) =
                commands::plan_table_line_break(&self.text, self.leaf().as_ref(), self.selection)
            {
                self.apply_plan(plan);
            }
            return;
        }
        let leaf = self.leaf();
        if !soft
            && let Some(lume_richtext::FenceEnterRule::AutoClose(plan)) =
                input_rules::plan_fence_enter_rule(
                    &self.text,
                    leaf.as_ref(),
                    self.selection,
                    self.ending,
                )
        {
            self.apply_input_rule(*plan);
            return;
        }
        if !soft
            && let Some(plan) = input_rules::plan_table_header_enter_rule(
                &self.text,
                leaf.as_ref(),
                self.selection,
                self.ending,
            )
        {
            self.apply_input_rule(plan);
            return;
        }
        if !soft
            && let Some(plan) = input_rules::plan_rule_enter_rule(
                &self.text,
                leaf.as_ref(),
                self.selection,
                self.ending,
            )
        {
            self.apply_input_rule(plan);
            return;
        }
        if leaf.as_ref().is_some_and(|leaf| leaf.table) {
            if soft {
                if let Some((range, rows, cols)) = self.cross_cell_selection() {
                    if let Some(plan) =
                        table_edit::plan_replace_cells(&self.text, range, rows, cols, "<br>")
                    {
                        self.apply_plan(plan);
                    }
                    return;
                }
                if let Some(plan) =
                    commands::plan_table_line_break(&self.text, leaf.as_ref(), self.selection)
                {
                    self.apply_plan(plan);
                }
            } else {
                self.exit_block();
            }
            return;
        }
        if let Some(fenced) = self.bridge().fenced_at(self.head_byte())
            && let Some(plan) =
                commands::plan_fenced_enter(&self.text, &fenced, self.selection, self.crlf())
        {
            self.apply_plan(plan);
            return;
        }
        let op_range = (!self.selection.is_empty()).then(|| self.prose_operation_range());
        if let Some(plan) = commands::plan_enter(
            &self.text,
            leaf.as_ref(),
            self.selection,
            op_range,
            soft,
            self.ending,
        ) {
            self.apply(plan.into_transaction(&self.text, self.selection, self.ending));
            return;
        }
        self.replace(
            self.selection.range(),
            self.ending.as_str(),
            EditKind::Other,
            None,
        );
    }

    /// Exits a fenced block or a table and opens a normal paragraph below it.
    pub fn exit_block(&mut self) -> bool {
        if self.mode == EditMode::Source {
            return false;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            if let Some(plan) =
                table_edit::plan_leave_table_range(&self.text, sel.range, self.crlf())
            {
                self.apply_plan(plan);
                return true;
            }
            return false;
        }
        let plan = self
            .bridge()
            .fenced_at(self.head_byte())
            .and_then(|fenced| commands::plan_leave_fenced(&self.text, &fenced, self.crlf()))
            .or_else(|| {
                self.leaf()
                    .as_ref()
                    .and_then(|leaf| commands::plan_leave_table(&self.text, leaf, self.crlf()))
            });
        if let Some(plan) = plan {
            self.apply_plan(plan);
            true
        } else {
            false
        }
    }

    /// Indents a code block or list item, or advances to an adjacent table cell.
    pub fn tab(&mut self, backward: bool) -> bool {
        if self.mode == EditMode::Source {
            return self.indent_source(backward);
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            let (row, col) = if backward {
                (*sel.rows().start(), *sel.cols().start())
            } else {
                sel.focus
            };
            self.collapse_table_selection_to(&sel.range, row, col);
            return self.step_table(backward);
        }
        if self.step_table(backward) {
            return true;
        }
        if let Some(fenced) = self.bridge().fenced_at(self.head_byte())
            && let Some(plan) = commands::plan_fenced_indent(
                &self.text,
                &fenced,
                self.selection,
                backward,
                "    ",
                4,
                self.crlf(),
            )
        {
            if let Some(plan) = plan {
                self.apply_plan(plan);
            }
            return true;
        }
        self.indent_list(backward)
    }

    /// Inserts a fenced block after the active source block.
    pub fn insert_fenced_below(&mut self, fence: &str) {
        if self.text.len_bytes() == 0 {
            self.write(WritingCommand::Fenced(fence));
            return;
        }
        let source = self.head_byte();
        let blocks = &self.renderer.parsed.ranges;
        let last = blocks
            .partition_point(|range| range.start <= source)
            .checked_sub(1)
            .and_then(|i| blocks.get(i))
            .filter(|range| source <= range.end);
        let byte = last.map_or(source, |range| {
            let mut end = range.end;
            while end > range.start && matches!(self.text.byte(end - 1), b'\r' | b'\n') {
                end -= 1;
            }
            end
        });
        let line = self.text.byte_to_line(byte);
        self.apply_plan(commands::plan_insert_below(
            &self.text,
            line,
            &format!("{fence}\n\n{fence}"),
            fence.len() + 1,
            self.crlf(),
        ));
    }

    /// Plans clipboard text for the active selection. An HTML companion may carry its formatting.
    pub fn copy_payload(&self, markdown: bool) -> Option<(String, Option<String>)> {
        if self.mode == EditMode::Source {
            return (!self.selection.is_empty()).then(|| (self.selected_markdown(), None));
        }
        if let Some(sel) = self.active_table_selection() {
            let range = sel.range.start..sel.range.end.min(self.text.len_bytes());
            let table_text = self.text.byte_slice(range).to_string();
            let tsv = cells::copy_cells(&table_text, sel.rows(), sel.cols())?;
            return Some((tsv, None));
        }
        if let Some((range, rows, cols)) = self.cross_cell_selection() {
            let table_text = self.text.byte_slice(range).to_string();
            let tsv = cells::copy_cells(&table_text, rows, cols)?;
            return Some((tsv, None));
        }
        if self.selection.is_empty() {
            return None;
        }
        let operation = Some(self.prose_operation_range());
        let payload = clipboard::plan_copy(
            &self.text,
            self.selection,
            Some(&self.renderer.parsed),
            true,
            operation,
            markdown,
            8 << 20,
        )?;
        Some(match payload {
            lume_richtext::CopyPayload::Plain(text) => (text, None),
            lume_richtext::CopyPayload::Formatted { html, plain } => (plain, Some(html)),
        })
    }

    /// Whether the caret or rectangular cell selection is inside a Markdown table.
    pub fn in_table(&self) -> bool {
        if self.mode == EditMode::Source {
            return false;
        }
        self.active_table_selection().is_some() || self.leaf().is_some_and(|leaf| leaf.table)
    }

    /// Executes a table command at the active cell or across the selected table cells.
    pub fn table_command(&mut self, command: &str) -> bool {
        if self.mode == EditMode::Source {
            return false;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            let Some((plan, keep_range)) =
                table_edit::plan_batch_table_command(&self.text, &sel, command)
            else {
                return false;
            };
            self.apply_plan(plan);
            if let Some(range) = keep_range {
                self.table_selection = Some(TableSelection {
                    revision: self.revision,
                    range,
                    ..sel
                });
            }
            return true;
        }
        if let Some((range, rows, cols)) = self.cross_cell_selection() {
            let temp = TableSelection {
                doc: (),
                revision: self.revision,
                block: 0,
                range,
                anchor: (*rows.start(), *cols.start()),
                focus: (*rows.end(), *cols.end()),
            };
            if let Some((plan, _)) =
                table_edit::plan_batch_table_command(&self.text, &temp, command)
            {
                self.apply_plan(plan);
                return true;
            }
            return false;
        }
        if command == "clear"
            && let Some(leaf) = self.leaf().filter(|leaf| leaf.table)
        {
            let range = leaf.leaf.start..leaf.leaf.end.min(self.text.len_bytes());
            let table_text = self.text.byte_slice(range.clone()).to_string();
            if let Some((row, col)) =
                cells::cell_at(&table_text, self.head_byte().saturating_sub(range.start))
                && let Some(plan) =
                    commands::plan_clear_cells(&self.text, range, row..=row, col..=col)
            {
                self.apply_plan(plan);
                return true;
            }
            return false;
        }
        let plan = self.leaf().as_ref().and_then(|leaf| {
            commands::plan_table_tool(&self.text, leaf, self.head_byte(), command)
        });
        if let Some(plan) = plan {
            self.apply_plan(plan);
            true
        } else {
            false
        }
    }

    /// Returns whether the current range accepts a text formatting command.
    pub fn inline_format_available(&self) -> bool {
        if self.mode == EditMode::Source {
            return false;
        }
        if self.active_table_selection().is_some() || self.cross_cell_selection().is_some() {
            return false;
        }
        commands::inline_format_available_in(
            &self.text,
            self.selection,
            Some(&self.renderer.parsed),
            self.leaf().as_ref(),
        )
    }

    /// Returns which inline Markdown marks are active across the current selection.
    pub fn active_inline_formats(&self) -> ActiveFormats {
        if self.mode == EditMode::Source {
            return ActiveFormats::default();
        }
        if self.active_table_selection().is_some() || self.cross_cell_selection().is_some() {
            return ActiveFormats::default();
        }
        let Some(segments) = commands::inline_format_segments(
            &self.text,
            self.selection,
            Some(&self.renderer.parsed),
            self.leaf().as_ref(),
        ) else {
            return ActiveFormats::default();
        };
        ActiveFormats {
            bold: commands::inline_mark_active(&segments, "**"),
            italic: commands::inline_mark_active(&segments, "*"),
            strike: commands::inline_mark_active(&segments, "~~"),
            highlight: commands::inline_mark_active(&segments, "=="),
            code: commands::inline_mark_active(&segments, "\x60"),
            link: commands::inline_link_active(&segments),
        }
    }

    /// Deletes the selection or a grapheme, observing Markdown structural boundaries.
    pub fn delete(&mut self, backward: bool) {
        if self.mode == EditMode::Source {
            if !self.selection.is_empty() {
                self.replace(self.selection.range(), "", EditKind::Other, None);
                return;
            }
            let head = self.selection.head;
            if backward
                && self.auto_close_pairs
                && head > 0
                && head < self.text.len_chars()
                && is_matching_pair(self.text.char(head - 1), self.text.char(head))
            {
                self.replace(
                    head - 1..head + 1,
                    "",
                    EditKind::Other,
                    Some(Selection::point(head - 1)),
                );
                return;
            }
            let range = if backward {
                movement::prev_grapheme(&self.text, head)..head
            } else {
                head..movement::next_grapheme(&self.text, head)
            };
            self.replace(range, "", EditKind::Other, None);
            return;
        }
        if let Some((source_byte, block_end)) = self.selected_image {
            self.delete_image(source_byte, block_end);
            return;
        }
        if let Some(sel) = self.active_table_selection().cloned() {
            let (rows, cols) = (sel.rows(), sel.cols());
            if let Some(plan) = commands::plan_clear_cells(&self.text, sel.range, rows, cols) {
                self.apply_plan(plan);
            }
            return;
        }
        if !self.selection.is_empty() {
            if let Some((range, rows, cols)) = self.cross_cell_selection() {
                if let Some(plan) = commands::plan_clear_cells(&self.text, range, rows, cols) {
                    self.apply_plan(plan);
                }
                return;
            }
            self.replace_selection_smart("", EditKind::Other);
            return;
        }
        let head = self.selection.head;
        if let Some(fenced) = self.bridge().fenced_at(self.head_byte()) {
            if backward {
                match commands::plan_fenced_backspace(&self.text, &fenced, head) {
                    Some(BackspaceAction::Consume) => return,
                    Some(BackspaceAction::MoveCaret(at)) => {
                        self.set_selection(Selection::point(at));
                        return;
                    }
                    Some(BackspaceAction::Replace {
                        range,
                        insert,
                        caret,
                    }) => {
                        self.replace(range, &insert, EditKind::Other, caret.map(Selection::point));
                        return;
                    }
                    None => {}
                }
            } else if commands::fenced_delete_blocked(&self.text, &fenced, head) {
                return;
            }
        }
        let leaf = self.leaf();
        let parsed = Some(&self.renderer.parsed);
        let checked = Some(self.revision);
        if backward {
            match commands::plan_backspace(
                &self.text,
                parsed,
                leaf.as_ref(),
                head,
                self.revision,
                checked,
            ) {
                Some(BackspaceAction::Consume) => return,
                Some(BackspaceAction::MoveCaret(at)) => {
                    self.set_selection(Selection::point(at));
                    return;
                }
                Some(BackspaceAction::Replace {
                    range,
                    insert,
                    caret,
                }) => {
                    self.replace(range, &insert, EditKind::Other, caret.map(Selection::point));
                    return;
                }
                None => {}
            }
        } else {
            match commands::plan_delete(
                &self.text,
                parsed,
                leaf.as_ref(),
                head,
                self.revision,
                checked,
            ) {
                Some(DeleteAction::Consume) => return,
                Some(DeleteAction::MoveCaret(at)) => {
                    self.set_selection(Selection::point(at));
                    return;
                }
                Some(DeleteAction::Delete(range)) => {
                    self.replace(range, "", EditKind::Other, None);
                    return;
                }
                None => {}
            }
        }
        let range = if backward {
            movement::prev_grapheme(&self.text, head)..head
        } else {
            head..movement::next_grapheme(&self.text, head)
        };
        self.replace(range, "", EditKind::Other, None);
    }

    /// Removes a neighboring word or the active selection.
    pub fn delete_word(&mut self, backward: bool) {
        if !self.selection.is_empty() || self.in_table() {
            self.delete(backward);
            return;
        }
        let head = self.selection.head;
        let range = if backward {
            movement::prev_word(&self.text, head)..head
        } else {
            head..movement::next_word(&self.text, head)
        };
        self.replace(range, "", EditKind::Other, None);
    }

    /// Moves to the adjacent table cell, creating a row at the end when tabbing forward.
    pub fn step_table(&mut self, backward: bool) -> bool {
        let step = if backward {
            TableStep::Previous
        } else {
            TableStep::Next
        };
        let Some(plan) = self
            .leaf()
            .as_ref()
            .and_then(|leaf| commands::plan_table_step(&self.text, leaf, self.head_byte(), step))
        else {
            return false;
        };
        let (tx, selection) = plan.into_transaction(&self.text, self.selection, self.ending);
        if let Some(tx) = tx {
            self.apply(tx);
        } else {
            self.set_selection(selection);
        }
        true
    }

    /// Indents or outdents the list items containing the selection.
    pub fn indent_list(&mut self, outdent: bool) -> bool {
        match commands::plan_list_shift(&self.text, self.selection, self.leaf().as_ref(), outdent) {
            Some(Some(plan)) => {
                self.apply_plan(plan);
                true
            }
            Some(None) => true,
            None => false,
        }
    }

    /// Toggles the requested inline format in the active selection.
    pub fn format(&mut self, format: InlineFormat) -> bool {
        let mark = match format {
            InlineFormat::Bold => "**",
            InlineFormat::Italic => "*",
            InlineFormat::Strike => "~~",
            InlineFormat::Highlight => "==",
            InlineFormat::Code => "\x60",
        };
        if self.mode == EditMode::Source {
            return self.format_source_mark(mark);
        }
        let plan = commands::plan_inline_format_in(
            &self.text,
            self.selection,
            Some(&self.renderer.parsed),
            self.leaf().as_ref(),
            mark,
            self.crlf(),
        );
        if let Some(plan) = plan {
            self.apply_plan(plan);
            true
        } else {
            false
        }
    }

    /// Runs a block or insertion command supplied by the host.
    pub fn write(&mut self, command: WritingCommand<'_>) -> bool {
        if let Some(plan) = commands::plan_writing(&self.text, self.selection, command, self.crlf())
        {
            self.apply_plan(plan);
            true
        } else {
            false
        }
    }

    /// Reverts the last edit and restores its original selection.
    pub fn undo(&mut self) -> bool {
        self.cancel_composition();
        let edit = self.history.single_undo_change().map(|change| {
            DocumentEdit::new(&self.text, change.start, &change.inserted, &change.removed)
        });
        if let Some(restored) = self.history.undo(&mut self.text) {
            if let Some(format) = restored.source_format {
                self.set_source_format(format);
            }
            self.finish_edit(restored.selection, edit);
            true
        } else {
            false
        }
    }

    /// Reapplies the next edit and restores its resulting selection.
    pub fn redo(&mut self) -> bool {
        self.cancel_composition();
        let edit = self.history.single_redo_change().map(|change| {
            DocumentEdit::new(&self.text, change.start, &change.removed, &change.inserted)
        });
        if let Some(restored) = self.history.redo(&mut self.text) {
            if let Some(format) = restored.source_format {
                self.set_source_format(format);
            }
            self.finish_edit(restored.selection, edit);
            true
        } else {
            false
        }
    }

    /// Moves the caret, extending the selection when requested.
    pub fn move_caret(&mut self, motion: Motion, extend: bool) {
        if self.mode == EditMode::Source {
            self.move_caret_source(motion, extend);
            return;
        }
        if let Some(mut sel) = self.active_table_selection().cloned() {
            if extend {
                if let Some((rows, cols)) =
                    table_edit::table_dimensions(&self.text, sel.range.clone())
                {
                    let (mut r, mut c) = sel.focus;
                    match motion {
                        Motion::Left | Motion::WordLeft => c = c.saturating_sub(1),
                        Motion::Right | Motion::WordRight => c = (c + 1).min(cols - 1),
                        Motion::Up | Motion::PageUp => r = r.saturating_sub(1),
                        Motion::Down | Motion::PageDown => r = (r + 1).min(rows - 1),
                        Motion::LineStart => c = 0,
                        Motion::LineEnd => c = cols - 1,
                        Motion::DocumentStart => {
                            r = 0;
                            c = 0;
                        }
                        Motion::DocumentEnd => {
                            r = rows - 1;
                            c = cols - 1;
                        }
                    }
                    sel.focus = (r, c);
                    self.table_selection = Some(sel);
                    return;
                }
            } else {
                match motion {
                    Motion::DocumentStart => {
                        self.set_selection(Selection::point(0));
                        return;
                    }
                    Motion::DocumentEnd => {
                        self.set_selection(Selection::point(self.text.len_chars()));
                        return;
                    }
                    Motion::Left
                    | Motion::WordLeft
                    | Motion::Up
                    | Motion::PageUp
                    | Motion::LineStart => {
                        let (row, col) = (*sel.rows().start(), *sel.cols().start());
                        self.collapse_table_selection_to(&sel.range, row, col);
                        return;
                    }
                    Motion::Right
                    | Motion::WordRight
                    | Motion::Down
                    | Motion::PageDown
                    | Motion::LineEnd => {
                        self.collapse_table_selection_to(&sel.range, sel.focus.0, sel.focus.1);
                        return;
                    }
                }
            }
        }
        let at = self.selection.head;
        let layout = self
            .renderer
            .layout
            .as_ref()
            .filter(|_| self.renderer.last_view.is_some());
        let mut goal_x = None;
        let mut upstream = false;
        let mut endpoint = |end: bool| {
            let line = self.text.char_to_line(at);
            let fallback = if end {
                lume_richtext::line_end(&self.text, line)
            } else {
                self.text.line_to_char(line)
            };
            let target = layout
                .zip(self.renderer.last_view)
                .and_then(|(laid, view)| {
                    line_edge_target(
                        &self.text,
                        laid,
                        view.viewport.y,
                        view.viewport.w,
                        view.scroll_y,
                        self.head_byte(),
                        self.upstream,
                        end,
                    )
                });
            upstream = target.is_some_and(|(_, affinity)| affinity);
            target.map_or(fallback, |(position, _)| position)
        };
        let target = match motion {
            Motion::DocumentStart => 0,
            Motion::DocumentEnd => self.text.len_chars(),
            Motion::LineStart => endpoint(false),
            Motion::LineEnd => endpoint(true),
            Motion::WordLeft | Motion::WordRight => {
                let right = motion == Motion::WordRight;
                let next = if right {
                    movement::next_word(&self.text, at)
                } else {
                    movement::prev_word(&self.text, at)
                };
                visible_position(
                    &self.text,
                    Some(&self.renderer.parsed),
                    layout,
                    true,
                    next,
                    right,
                    0,
                )
            }
            Motion::Left | Motion::Right => {
                let right = motion == Motion::Right;
                if !extend && !self.selection.is_empty() {
                    if right {
                        self.selection.to()
                    } else {
                        self.selection.from()
                    }
                } else {
                    horizontal_move_target(
                        &self.text,
                        Some(&self.renderer.parsed),
                        layout,
                        true,
                        self.selection,
                        right,
                        extend,
                        0,
                    )
                    .unwrap_or_else(|| {
                        if right {
                            movement::next_grapheme(&self.text, at)
                        } else {
                            movement::prev_grapheme(&self.text, at)
                        }
                    })
                }
            }
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown => {
                let Some((laid, view, caret)) = layout
                    .zip(self.renderer.last_view)
                    .zip(self.caret_rect())
                    .map(|((laid, view), caret)| (laid, view, caret))
                else {
                    return;
                };
                let down = matches!(motion, Motion::Down | Motion::PageDown);
                let page = matches!(motion, Motion::PageUp | Motion::PageDown)
                    .then_some((view.viewport.h - caret.h).max(caret.h));
                let x = self.goal_x.unwrap_or(caret.x - laid.column_bounds().0);
                let y = caret.y - view.viewport.y + view.scroll_y;
                goal_x = Some(x);
                let moved = vertical_move_target(
                    laid,
                    view.viewport.y,
                    view.scroll_y,
                    y,
                    caret.h,
                    x,
                    down,
                    page,
                );
                let (position, affinity) = resolve_vertical_position(
                    &self.text,
                    Some(&self.renderer.parsed),
                    Some(laid),
                    true,
                    moved,
                    down,
                    0,
                );
                upstream = affinity;
                position
            }
        };
        if motion == Motion::Down
            && !extend
            && self.selection.is_empty()
            && target == at
            && at == self.text.len_chars()
        {
            let end_prose = self.leaf().map(|leaf| leaf.prose);
            let open_fence = self
                .bridge()
                .fenced_at(self.head_byte())
                .is_some_and(|fenced| !fenced.closed);
            if let Some(plan) =
                commands::plan_append_paragraph(&self.text, end_prose, open_fence, self.crlf())
            {
                self.apply_plan(plan);
                return;
            }
        }
        self.set_selection(self.selection.moved_to(target, extend));
        self.upstream = upstream;
        self.goal_x = goal_x;
    }

    /// Sets or extends the selection at a logical point in the viewport.
    pub fn place_caret(&mut self, x: f32, y: f32, extend: bool) -> bool {
        if self.mode == EditMode::Source {
            let Some(at) = self.source_view.char_at_point(self.revision, x, y, extend) else {
                return false;
            };
            self.set_selection(self.selection.moved_to(at, extend));
            return true;
        }
        let raw = self.source_at(x, y, extend);
        let point = if let Some(hit) = self.table_hit_at(x, y).cloned()
            && let Some((row, col)) = table::cell_coords(&hit, x, y)
        {
            table::snap_click_byte_to_cell(&self.text, &hit.range, row, col, raw).or(raw)
        } else {
            raw
        };
        let Some(point) = point else {
            return false;
        };
        self.set_selection(self.selection.moved_to(self.char_at(point), extend));
        true
    }

    /// Starts a click or drag selection using the last painted document geometry.
    pub fn begin_selection(&mut self, x: f32, y: f32, count: u8, extend: bool) -> bool {
        if self.mode == EditMode::Source {
            return self.begin_selection_source(x, y, count, extend);
        }
        let table_hit = self
            .table_hit_at(x, y)
            .and_then(|hit| table::cell_coords(hit, x, y).map(|cell| (hit.clone(), cell)));

        if let Some((hit, clicked_cell)) = table_hit {
            if extend {
                let caret = self
                    .active_table_selection()
                    .is_none()
                    .then(|| self.head_byte());
                if let Some(table_sel) = table::shift_click_table_selection(
                    (),
                    self.revision,
                    &self.text,
                    &hit,
                    clicked_cell,
                    self.active_table_selection(),
                    caret,
                ) {
                    let anchor = table_sel.anchor;
                    self.collapse_table_selection_to(&hit.range, anchor.0, anchor.1);
                    self.table_selection = Some(table_sel);
                    self.start_drag(LiveDrag {
                        origin: self.selection,
                        unit: SelectionUnit::Character,
                        document: (),
                        revision: self.revision,
                        tail_click: None,
                        table_anchor: Some((hit.block, hit.range, anchor.0, anchor.1)),
                    });
                    return true;
                }
            }

            let raw = self.source_at(x, y, false);
            let Some(source) = table::snap_click_byte_to_cell(
                &self.text,
                &hit.range,
                clicked_cell.0,
                clicked_cell.1,
                raw,
            )
            .or(raw) else {
                return false;
            };
            let source = self.stabilize_click_source(source, x, y, count, extend);
            let Some((unit, mut target)) =
                selection_from_click(&self.text, &self.text, source, count, |source| {
                    self.bridge().paragraph_selection(
                        source,
                        |_| 0,
                        |line| self.text.line_span(line),
                    )
                })
            else {
                return false;
            };
            if let Some((clamped_sel, clamped_pos)) = table::clamp_selection_to_cell(
                &self.text,
                &hit.range,
                clicked_cell.0,
                clicked_cell.1,
                target.selection,
                target.position,
            ) {
                target.selection = clamped_sel;
                target.position = clamped_pos;
            }
            let mut selection = if extend {
                self.selection.moved_to(target.position, true)
            } else {
                target.selection
            };
            if extend
                && let Some((clamped_sel, _)) = table::clamp_selection_to_cell(
                    &self.text,
                    &hit.range,
                    clicked_cell.0,
                    clicked_cell.1,
                    selection,
                    target.position,
                )
            {
                selection = clamped_sel;
            }
            self.set_selection(selection);
            self.upstream = self
                .renderer
                .last_view
                .zip(self.renderer.layout.as_ref())
                .is_some_and(|(view, laid)| {
                    row_affinity(laid, source, y - view.viewport.y + view.scroll_y)
                });
            self.start_drag(LiveDrag {
                origin: selection,
                unit: if extend {
                    SelectionUnit::Character
                } else {
                    unit
                },
                document: (),
                revision: self.revision,
                tail_click: None,
                table_anchor: Some((hit.block, hit.range, clicked_cell.0, clicked_cell.1)),
            });
            return true;
        }

        if !extend
            && count == 1
            && let (Some(view), Some(laid)) =
                (self.renderer.last_view, self.renderer.layout.as_ref())
            && view.clip.contains(x, y)
            && y > laid.origin_y(view.viewport.y, view.scroll_y) + laid.height + 6.0
        {
            let end = self.text.len_chars();
            self.set_selection(Selection::point(end));
            if let Some((at, ending)) =
                commands::plan_open_paragraph_below_body(&self.text, self.selection)
            {
                let insert = self.normalize_line_endings(&ending);
                self.replace(at..at, &insert, EditKind::Other, None);
            }
            return false;
        }

        let Some(source) = self.source_at(x, y, false) else {
            return false;
        };
        let source = self.stabilize_click_source(source, x, y, count, extend);
        let Some((unit, target)) =
            selection_from_click(&self.text, &self.text, source, count, |source| {
                self.bridge()
                    .paragraph_selection(source, |_| 0, |line| self.text.line_span(line))
            })
        else {
            return false;
        };

        let selection = if extend {
            self.selection.moved_to(target.position, true)
        } else {
            target.selection
        };
        self.set_selection(selection);
        self.upstream = self
            .renderer
            .last_view
            .zip(self.renderer.layout.as_ref())
            .is_some_and(|(view, laid)| {
                row_affinity(laid, source, y - view.viewport.y + view.scroll_y)
            });
        self.start_drag(LiveDrag {
            origin: selection,
            unit: if extend {
                SelectionUnit::Character
            } else {
                unit
            },
            document: (),
            revision: self.revision,
            tail_click: Some((x, y)),
            table_anchor: None,
        });
        true
    }

    /// Extends the current drag, including when the pointer leaves the viewport.
    pub fn extend_selection(&mut self, x: f32, y: f32) -> bool {
        if self.mode == EditMode::Source {
            return self.extend_selection_source(x, y);
        }
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        if !drag.matches_doc((), self.revision) || drag.consume_tail_deadzone(x, y) {
            return false;
        }
        let unit = drag.unit;
        let table_anchor = drag.table_anchor.clone();

        if let Some((block, table_range, anchor_row, anchor_col)) = table_anchor
            && let Some(hit) = self.table_hit_for_block(block).cloned()
            && let Some(cell) = table::cell_in_visible(&hit, x, y)
        {
            if cell != (anchor_row, anchor_col) {
                self.collapse_table_selection_to(&table_range, anchor_row, anchor_col);
                self.table_selection = Some(TableSelection {
                    doc: (),
                    revision: self.revision,
                    block,
                    range: table_range,
                    anchor: (anchor_row, anchor_col),
                    focus: cell,
                });
                return true;
            }
            let raw = self.source_at(x, y, true);
            let Some(clamped) = table::clamp_drag_byte_to_cell(
                &self.text,
                &table_range,
                anchor_row,
                anchor_col,
                raw,
            ) else {
                return false;
            };
            let Some(mut target) =
                selection_target(&self.text, &self.text, clamped, unit, |source| {
                    self.bridge().paragraph_selection(
                        source,
                        |_| 0,
                        |line| self.text.line_span(line),
                    )
                })
            else {
                return false;
            };
            if let Some((clamped_sel, clamped_pos)) = table::clamp_selection_to_cell(
                &self.text,
                &table_range,
                anchor_row,
                anchor_col,
                target.selection,
                target.position,
            ) {
                target.selection = clamped_sel;
                target.position = clamped_pos;
            }
            if let Some(drag) = &self.drag {
                let extended = drag.extend_to(target);
                self.set_selection(extended);
                return true;
            }
            return false;
        }

        let Some(source) = self.source_at(x, y, true) else {
            return false;
        };
        let Some(target) = selection_target(&self.text, &self.text, source, unit, |source| {
            self.bridge()
                .paragraph_selection(source, |_| 0, |line| self.text.line_span(line))
        }) else {
            return false;
        };
        if let Some(drag) = &self.drag {
            self.set_selection(drag.extend_to(target));
            true
        } else {
            false
        }
    }

    /// Completes a pointer gesture and releases the frozen reveal state.
    pub fn end_selection(&mut self) {
        self.drag = None;
        self.drag_live = None;
    }

    fn start_drag(&mut self, drag: LiveDrag<()>) {
        self.drag_live = Some((
            self.revision,
            self.last_live
                .as_ref()
                .filter(|(rev, _)| *rev == self.revision)
                .map(|(_, leaf)| leaf.clone()),
        ));
        self.drag = Some(drag);
    }

    fn stabilize_click_source(
        &mut self,
        source: usize,
        x: f32,
        y: f32,
        count: u8,
        extend: bool,
    ) -> usize {
        let now = std::time::Instant::now();
        if !extend && count == 1 {
            self.last_click = Some((self.revision, now, x, y, source));
            return source;
        }
        if !extend
            && count == 2
            && let Some((rev, at, px, py, prev_src)) = self.last_click
            && rev == self.revision
            && now.saturating_duration_since(at) <= std::time::Duration::from_millis(500)
            && (x - px).hypot(y - py) <= 5.0
            && prev_src <= self.text.len_bytes()
        {
            return prev_src;
        }
        self.last_click = None;
        source
    }

    /// Whether a point maps into the current selected text or selected table cells.
    pub fn selection_contains(&self, x: f32, y: f32) -> bool {
        if self.mode == EditMode::Source {
            return !self.selection.is_empty()
                && self
                    .source_view
                    .char_at_point(self.revision, x, y, false)
                    .is_some_and(|at| self.selection.range().contains(&at));
        }
        if let Some(sel) = self.active_table_selection() {
            return self
                .table_hit_for_block(sel.block)
                .is_some_and(|hit| table_edit::point_in_table_selection(hit, sel, x, y));
        }
        !self.selection.is_empty()
            && self
                .source_at(x, y, false)
                .is_some_and(|at| self.selection.range().contains(&self.char_at(at)))
    }

    /// Returns the Markdown link destination at a logical point, when present.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&str> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer.link_at(x, y)
    }

    /// Toggles a task checkbox at a logical point, when present.
    pub fn toggle_task_at(&mut self, x: f32, y: f32) -> bool {
        if self.mode == EditMode::Source {
            return false;
        }
        let at = self.item_at(x, y, |item, px, py, base| match item {
            Item::Check { rect, source, .. } if rect.contains(px, py) => {
                Some(base + *source as usize)
            }
            _ => None,
        });
        let Some(at) = at.filter(|&at| at.saturating_add(3) <= self.text.len_bytes()) else {
            return false;
        };
        let start = self.text.byte_to_char(at);
        let end = self.text.byte_to_char(at + 3);
        let marker = self.text.slice(start..end);
        let next = if marker == "[ ]" {
            "x"
        } else if marker == "[x]" || marker == "[X]" {
            " "
        } else {
            return false;
        };
        self.replace(
            start + 1..end - 1,
            next,
            EditKind::Other,
            Some(self.selection),
        );
        true
    }

    /// Scrolls the wide Markdown table under `(x, y)` horizontally by `dx` logical pixels.
    pub fn scroll_table_at(&mut self, x: f32, y: f32, dx: f32) -> bool {
        if self.mode == EditMode::Source || !dx.is_finite() || dx.abs() < 0.01 {
            return false;
        }
        let Some(view) = self.renderer.last_view else {
            return false;
        };
        let Some(laid) = self.renderer.layout.as_mut() else {
            return false;
        };
        laid.scroll_table(view.viewport.y, view.scroll_y, x, y, dx)
            .is_some()
    }

    /// Returns the horizontal scrollbar hit geometry for a wide table at `(x, y)`, if any.
    pub fn table_bar_at(&self, x: f32, y: f32) -> Option<TableBar> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer
            .table_bars
            .iter()
            .find(|bar| {
                let hit = Rect::new(bar.track.x, bar.track.bottom() - 12.0, bar.track.w, 14.0);
                hit.contains(x, y)
            })
            .copied()
    }

    /// Sets the horizontal scroll offset of a wide table identified by `key`.
    pub fn set_table_hscroll(&mut self, key: (usize, usize), value: f32) {
        if let Some(laid) = self.renderer.layout.as_mut() {
            laid.set_hscroll(key, value.max(0.0));
        }
    }

    /// Returns `(block_index, col_index)` when `(x, y)` lies on a resizable table column border.
    pub fn table_col_border_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer
            .table_hits
            .iter()
            .find_map(|hit| table::col_resize_at(hit, x, y).map(|col| (hit.block, col)))
    }

    /// Begins a column-width drag resize at `(x, y)` if the pointer is over a table column border.
    pub fn start_table_col_resize(&self, x: f32, y: f32) -> Option<TableColResize<()>> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer.table_hits.iter().find_map(|hit| {
            let col = table::col_resize_at(hit, x, y)?;
            TableColResize::start((), hit, col, x)
        })
    }

    /// Returns the current rendered column widths for the table at `block`, if visible.
    pub fn table_col_widths(&self, block: usize) -> Option<Vec<f32>> {
        self.renderer
            .table_hits
            .iter()
            .find(|hit| hit.block == block)
            .map(|hit| hit.cols.to_vec())
    }

    /// Applies custom column widths for the table at `block`.
    pub fn set_table_col_widths(&mut self, block: usize, widths: Vec<f32>) {
        if widths.is_empty() {
            return;
        }
        self.renderer.table_widths.insert(block, widths);
        self.renderer.table_widths_rev = self.renderer.table_widths_rev.wrapping_add(1);
    }

    /// Resets custom column widths for the table at `block` back to automatic sizing.
    pub fn reset_table_col_widths(&mut self, block: usize) -> bool {
        if self.renderer.table_widths.remove(&block).is_some() {
            self.renderer.table_widths_rev = self.renderer.table_widths_rev.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Returns whether fenced code blocks display line numbers.
    pub fn code_line_numbers(&self) -> bool {
        self.renderer.code_line_numbers
    }

    /// Enables or disables line numbers inside rendered fenced code blocks.
    pub fn set_code_line_numbers(&mut self, enabled: bool) {
        if self.renderer.code_line_numbers != enabled {
            self.renderer.code_line_numbers = enabled;
            self.renderer.layout_dirty = true;
        }
    }

    /// Returns parsed YAML front matter fields for the active document.
    pub fn property_fields(&self) -> &[properties::Field] {
        self.renderer
            .parsed
            .properties
            .as_ref()
            .map_or(&[], |(_, fields)| fields.as_slice())
    }

    /// Returns the interactive YAML front matter control at `(x, y)`, if any.
    pub fn property_control_at(
        &self,
        x: f32,
        y: f32,
    ) -> Option<properties::control::PropertyControl> {
        if self.mode == EditMode::Source {
            return None;
        }
        self.renderer
            .property_controls
            .iter()
            .rev()
            .find(|(rect, handle)| {
                rect.contains(x, y)
                    && !matches!(
                        handle,
                        properties::control::PropertyControl::Row(
                            _,
                            properties::control::RowAction::Highlight
                        )
                    )
            })
            .map(|(_, handle)| handle.clone())
    }

    /// Returns whether the YAML front matter property panel is expanded.
    pub fn properties_open(&self) -> bool {
        self.renderer.properties_open
    }

    /// Expands or collapses the YAML front matter property panel.
    pub fn set_properties_open(&mut self, open: bool) {
        if self.renderer.properties_open != open {
            self.renderer.properties_open = open;
            self.renderer.layout_dirty = true;
        }
    }

    /// Toggles the YAML front matter property panel open/collapsed state.
    pub fn toggle_properties_open(&mut self) -> bool {
        let next = !self.renderer.properties_open;
        self.set_properties_open(next);
        next
    }

    /// Returns whether the YAML front matter panel is displaying raw YAML source.
    pub fn properties_source_mode(&self) -> bool {
        self.renderer.properties_source_mode
    }

    /// Switches the YAML front matter panel between structured fields and raw YAML preview.
    pub fn set_properties_source_mode(&mut self, source: bool) {
        if self.renderer.properties_source_mode != source {
            self.renderer.properties_source_mode = source;
            self.renderer.layout_dirty = true;
        }
    }

    /// Toggles a boolean YAML front matter field (`true` <-> `false`) as an undoable edit.
    pub fn toggle_property_bool(&mut self, name: &str) -> bool {
        let current = self
            .property_fields()
            .iter()
            .find(|field| field.name == name)
            .and_then(|field| field.input.trim().parse::<bool>().ok());
        let Some(current) = current else {
            return false;
        };
        self.set_property(
            name,
            properties::Kind::Checkbox,
            if current { "false" } else { "true" },
        )
    }

    /// Updates or inserts a YAML front matter field with validation and undo support.
    pub fn set_property(&mut self, name: &str, kind: properties::Kind, value: &str) -> bool {
        let source = self.text.to_string();
        let Some((range, replacement)) = properties::upsert_patch(&source, name, kind, value)
        else {
            return false;
        };
        self.apply_property_patch(range, &replacement);
        true
    }

    /// Renames an existing YAML front matter key without rewriting unrelated fields.
    pub fn rename_property(&mut self, old_name: &str, new_name: &str) -> bool {
        let source = self.text.to_string();
        let Some((range, replacement)) = properties::key_patch(&source, old_name, Some(new_name))
        else {
            return false;
        };
        self.apply_property_patch(range, &replacement);
        true
    }

    /// Deletes a YAML front matter key without rewriting unrelated fields.
    pub fn delete_property(&mut self, name: &str) -> bool {
        let source = self.text.to_string();
        let Some((range, replacement)) = properties::key_patch(&source, name, None) else {
            return false;
        };
        self.apply_property_patch(range, &replacement);
        true
    }

    /// Appends one string item to a YAML front matter list property.
    pub fn add_property_list_item(&mut self, name: &str, item: &str) -> bool {
        let item = item.trim();
        if item.is_empty() {
            return false;
        }
        let existing = self
            .property_fields()
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.input.clone());
        let Some(existing) = existing else {
            return false;
        };
        let mut items = properties::list_items(&existing).unwrap_or_default();
        items.push(item.to_owned());
        let literal = properties::list_input(&items);
        self.set_property(name, properties::Kind::List, &literal)
    }

    /// Removes the item at `index` from a YAML front matter list property.
    pub fn remove_property_list_item(&mut self, name: &str, index: usize) -> bool {
        let existing = self
            .property_fields()
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.input.clone());
        let Some(existing) = existing else {
            return false;
        };
        let Some(mut items) = properties::list_items(&existing) else {
            return false;
        };
        if index >= items.len() {
            return false;
        }
        items.remove(index);
        let literal = properties::list_input(&items);
        self.set_property(name, properties::Kind::List, &literal)
    }

    fn apply_property_patch(&mut self, range: Range<usize>, replacement: &str) {
        if range.is_empty() && replacement.is_empty() {
            return;
        }
        let start = self.char_at(range.start);
        let end = self.char_at(range.end);
        let insert = self.normalize_line_endings(replacement);
        let old_len = end.saturating_sub(start) as isize;
        let new_len = insert.chars().count() as isize;
        let delta = new_len - old_len;
        let shift = |at: usize| -> usize {
            if at >= end {
                (at as isize + delta).max(0) as usize
            } else if at > start {
                start + insert.chars().count()
            } else {
                at
            }
        };
        let after = Selection::new(shift(self.selection.anchor), shift(self.selection.head));
        self.replace(start..end, &insert, EditKind::Other, Some(after));
    }

    /// Paints rich text or syntax-highlighted Markdown source, selection and caret into a clipped viewport.
    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        scroll_y: f32,
        focused: bool,
    ) -> PaintedView {
        self.paint_with_caret(frame, viewport, scroll_y, focused, focused)
    }

    /// Paints the editor viewport while allowing the host to drive caret blink visibility independently of focus.
    pub fn paint_with_caret(
        &mut self,
        frame: &mut Frame<'_>,
        viewport: Rect,
        scroll_y: f32,
        focused: bool,
        show_caret: bool,
    ) -> PaintedView {
        if self.mode == EditMode::Source {
            return self.source_view.paint(
                frame,
                &self.text,
                self.revision,
                viewport,
                scroll_y,
                self.style(),
                self.selection,
                self.search.matches(),
                self.search.active(),
                &self.composition.text,
                self.composition.cursor,
                focused,
                show_caret,
            );
        }
        let composing = self.is_composing();
        let table_selection = self.active_table_selection().cloned();
        let live = if table_selection.is_some() || self.selected_image.is_some() {
            None
        } else if composing {
            self.bridge().leaf_at(self.edit_caret_byte())
        } else if self.drag.is_some() {
            self.drag_live
                .as_ref()
                .filter(|(rev, _)| *rev == self.revision)
                .and_then(|(_, leaf)| leaf.clone())
        } else if focused && self.selection.is_empty() {
            self.leaf()
        } else {
            None
        };
        self.last_live = live.as_ref().map(|leaf| (self.revision, leaf.clone()));
        let selection = self.text.char_to_byte(self.selection.from())
            ..self.text.char_to_byte(self.selection.to());
        let selected_image = self.selected_image.map(|(source_byte, _)| source_byte);
        let caret_byte = (focused && table_selection.is_none() && self.selected_image.is_none())
            .then(|| self.edit_caret_byte());
        let view = self.renderer.paint_view(
            frame,
            viewport,
            scroll_y,
            Some(EditLayout {
                rope: &self.text,
                live: live.as_ref(),
                preedit: &self.composition.text,
                selection,
                table_selection: table_selection.as_ref(),
                search: &self.search,
                selected_image,
                upstream: self.upstream.then_some(self.head_byte()),
                caret_byte,
            }),
        );
        if focused
            && table_selection.is_none()
            && self.selected_image.is_none()
            && (self.selection.is_empty() || !self.composition.text.is_empty())
            && let (Some(caret), Some(painted)) = (self.caret_rect(), self.renderer.last_view)
        {
            self.paint_composition_fallback(frame, caret, painted.clip);
            if (show_caret || !self.composition.text.is_empty())
                && (self.composition.text.is_empty() || self.composition.cursor.is_some())
            {
                let style = self.style();
                let caret_color = if !style.dark
                    && style.dark_code_blocks
                    && self
                        .code_block_at(caret.x + caret.w * 0.5, caret.y + caret.h * 0.5)
                        .is_some()
                {
                    crate::fenced_code_color(style, lume_syntax::TokenKind::Text)
                } else {
                    style.foreground
                };
                frame.rect_clipped(caret, caret_color, 0.0, painted.clip);
            }
        }
        view
    }

    /// Returns the caret rectangle for placement of native IME candidate windows.
    pub fn caret_rect(&self) -> Option<Rect> {
        if self.mode == EditMode::Source {
            return self.source_view.caret_rect(
                self.revision,
                self.selection,
                &self.composition.text,
            );
        }
        let view = self.renderer.last_view?;
        let laid = self.renderer.layout.as_ref()?;
        let source = self.edit_caret_byte();
        let preedit = self
            .composition
            .cursor
            .map(|byte| self.composition.text[..byte].chars().count());
        let (x, y, h) = preedit
            .and_then(|at| laid.preedit_point(source, at))
            .or_else(|| laid.caret_point(source))
            .or_else(|| laid.blank_point(source))
            .unwrap_or_else(|| virtual_tail_caret_point(laid));
        Some(Rect::new(
            laid.column_bounds().0 + x,
            view.viewport.y - view.scroll_y + y,
            1.25,
            h,
        ))
    }

    /// Returns the visible beginning of a text selection for anchoring a toolbar.
    pub fn selection_start_rect(&self) -> Option<Rect> {
        if self.mode == EditMode::Source {
            if self.selection.is_empty() || self.drag.is_some() || self.is_composing() {
                return None;
            }
            return self
                .source_view
                .selection_start_rect(self.revision, self.selection);
        }
        if self.active_table_selection().is_some()
            || self.selection.is_empty()
            || self.drag.is_some()
            || self.is_composing()
        {
            return None;
        }
        let view = self.renderer.last_view?;
        let laid = self.renderer.layout.as_ref()?;
        let byte = self.text.char_to_byte(self.selection.from());
        let (x, y, h) = laid.caret_point(byte).or_else(|| laid.blank_point(byte))?;
        let x = laid.column_bounds().0 + x;
        let y = view.viewport.y - view.scroll_y + y;
        view.clip
            .contains(x, y + h * 0.5)
            .then_some(Rect::new(x, y, 1.0, h))
    }

    fn paint_composition_fallback(&self, frame: &mut Frame<'_>, caret: Rect, clip: Rect) {
        if self.composition.text.is_empty()
            || self
                .renderer
                .layout
                .as_ref()
                .is_some_and(|laid| laid.preedit_point(self.edit_caret_byte(), 0).is_some())
        {
            return;
        }
        let style = self.style();
        let size = style.typography.font_size.unwrap_or(16.0);
        let width = frame.measure(FontKind::Body, size, &self.composition.text);
        let line = Rect::new(caret.x, caret.y, width, caret.h);
        frame.rect_clipped(line, style.background, 0.0, clip);
        frame.text(
            FontKind::Body,
            size,
            caret.x,
            caret.y + size,
            &self.composition.text,
            style.foreground,
            clip,
        );
        frame.rect_clipped(
            Rect::new(line.x, line.bottom() - 1.0, line.w, 1.0),
            style.accent,
            0.0,
            clip,
        );
    }

    fn bridge(&self) -> SourceBridge<'_> {
        SourceBridge::new(
            &self.text,
            &self.renderer.parsed,
            self.revision,
            Some(self.revision),
        )
    }

    fn leaf(&self) -> Option<LiveLeaf> {
        self.bridge().leaf_at(self.head_byte())
    }

    fn edit_caret_byte(&self) -> usize {
        if self.is_composing() {
            self.text.char_to_byte(self.selection.from())
        } else {
            self.head_byte()
        }
    }

    fn head_byte(&self) -> usize {
        self.text.char_to_byte(self.selection.head)
    }

    fn char_at(&self, byte: usize) -> usize {
        self.text.byte_to_char(byte.min(self.text.len_bytes()))
    }

    fn crlf(&self) -> bool {
        self.ending.as_str() == "\r\n"
    }

    fn replace(
        &mut self,
        range: Range<usize>,
        insert: &str,
        kind: EditKind,
        after: Option<Selection>,
    ) {
        let selection = Selection::new(range.start, range.end);
        let mut transaction = edit::replace_selection(&self.text, selection, insert, kind);
        transaction.before = self.selection;
        if let Some(after) = after {
            transaction.after = after;
        }
        self.apply(transaction);
    }

    fn apply_plan(&mut self, plan: EditPlan) {
        let insert = if self.ending.as_str() == "\n" {
            plan.insert
        } else {
            plan.insert
                .replace("\r\n", "\n")
                .replace('\n', self.ending.as_str())
        };
        self.replace(plan.replace, &insert, EditKind::Other, Some(plan.selection));
    }

    fn apply_input_rule(&mut self, plan: InputRulePlan) {
        self.apply(plan.raw);
        self.apply(plan.transform);
    }

    fn apply(&mut self, tx: Transaction) {
        self.cancel_composition();
        if tx
            .changes
            .iter()
            .all(|change| change.inserted == change.removed)
        {
            self.set_selection(tx.after);
            return;
        }
        let edit = match tx.changes.as_slice() {
            [change] => Some(DocumentEdit::new(
                &self.text,
                change.start,
                &change.removed,
                &change.inserted,
            )),
            _ => None,
        };
        let selection = tx.after;
        tx.apply(&mut self.text);
        self.history.push(tx);
        self.finish_edit(selection, edit);
    }

    fn set_source_format(&mut self, format: SourceFormat) {
        self.renderer.bom_bytes = if format.utf8_bom {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        self.ending = format.line_ending;
    }

    fn finish_edit(&mut self, selection: Selection, edit: Option<DocumentEdit>) {
        self.selection = selection.clamped(self.text.len_chars());
        self.drag = None;
        self.drag_live = None;
        self.last_live = None;
        self.last_click = None;
        self.table_selection = None;
        self.selected_image = None;
        self.goal_x = None;
        self.upstream = false;
        self.revision = self.revision.wrapping_add(1);
        let current_len = self.text.len_chars();
        self.source_view.record_edit(
            self.revision,
            edit.as_ref().map(DocumentEdit::old_chars),
            edit.as_ref()
                .map_or(current_len, |edit| edit.old_length(current_len)),
        );
        self.renderer.update(
            &self.text,
            edit.as_ref()
                .map(|edit| (edit.before_bytes.clone(), edit.after_bytes.clone())),
        );
        if !self.search.is_empty() {
            self.search
                .update_after_edit(&self.text, self.revision, edit.as_ref());
        }
    }

    fn sync_search(&mut self, anchor: Option<usize>) {
        if self.search.is_empty() {
            return;
        }
        self.search.sync(&self.text, self.revision, anchor);
    }

    fn normalize_line_endings(&self, text: &str) -> String {
        let lf = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.ending.as_str() == "\n" {
            lf
        } else {
            lf.replace('\n', self.ending.as_str())
        }
    }

    fn paste_raw(&mut self, text: &str) {
        let insert = self.normalize_line_endings(text);
        if self.mode == EditMode::Rich && !self.selection.is_empty() {
            self.replace_selection_smart(&insert, EditKind::Other);
        } else {
            self.replace(self.selection.range(), &insert, EditKind::Other, None);
        }
    }

    fn apply_paste_plan(&mut self, plan: clipboard::PastePlan) {
        let insert = self.normalize_line_endings(&plan.text);
        if plan.replace_before == 0 && !self.selection.is_empty() {
            self.replace_selection_smart(&insert, EditKind::Other);
            return;
        }
        let from_byte = self.text.char_to_byte(self.selection.from());
        let start_byte = from_byte.saturating_sub(plan.replace_before);
        let start_char = self.text.byte_to_char(start_byte);
        self.replace(
            start_char..self.selection.to(),
            &insert,
            EditKind::Other,
            None,
        );
    }

    fn paste_tsv_from_active_cell(&mut self, leaf: &LiveLeaf, tsv: &str) -> bool {
        let range = leaf.leaf.start..leaf.leaf.end.min(self.text.len_bytes());
        if range.is_empty() {
            return false;
        }
        let table_text = self.text.byte_slice(range.clone()).to_string();
        let Some((row, col)) =
            cells::cell_at(&table_text, self.head_byte().saturating_sub(range.start))
        else {
            return false;
        };
        self.paste_into_table_cells(None, range, row..=row, col..=col, tsv);
        true
    }

    fn move_caret_source(&mut self, motion: Motion, extend: bool) {
        let at = self.selection.head;
        let mut goal_x = None;
        let target = match motion {
            Motion::DocumentStart => 0,
            Motion::DocumentEnd => self.text.len_chars(),
            Motion::LineStart => self
                .source_view
                .line_edge_char(self.revision, at, false)
                .unwrap_or_else(|| {
                    let line = self.text.char_to_line(at);
                    self.text.line_to_char(line)
                }),
            Motion::LineEnd => self
                .source_view
                .line_edge_char(self.revision, at, true)
                .unwrap_or_else(|| {
                    let line = self.text.char_to_line(at);
                    lume_richtext::line_end(&self.text, line)
                }),
            Motion::WordLeft => movement::prev_word(&self.text, at),
            Motion::WordRight => movement::next_word(&self.text, at),
            Motion::Left => {
                if !extend && !self.selection.is_empty() {
                    self.selection.from()
                } else {
                    movement::prev_grapheme(&self.text, at)
                }
            }
            Motion::Right => {
                if !extend && !self.selection.is_empty() {
                    self.selection.to()
                } else {
                    movement::next_grapheme(&self.text, at)
                }
            }
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown => {
                let down = matches!(motion, Motion::Down | Motion::PageDown);
                let page = matches!(motion, Motion::PageUp | Motion::PageDown);
                if let Some((pos, gx)) =
                    self.source_view
                        .vertical_move(self.revision, at, self.goal_x, down, page)
                {
                    goal_x = Some(gx);
                    pos
                } else {
                    return;
                }
            }
        };
        self.set_selection(self.selection.moved_to(target, extend));
        self.goal_x = goal_x;
    }

    fn begin_selection_source(&mut self, x: f32, y: f32, count: u8, extend: bool) -> bool {
        let Some(ch) = self.source_view.char_at_point(self.revision, x, y, false) else {
            return false;
        };
        let byte = self.text.char_to_byte(ch);
        let Some((unit, target)) = selection_from_click(&self.text, &self.text, byte, count, |b| {
            let line = self.text.byte_to_line(b.min(self.text.len_bytes()));
            let span = self.text.line_span(line);
            Some(Selection::new(span.start, span.end))
        }) else {
            return false;
        };
        let selection = if extend {
            self.selection.moved_to(target.position, true)
        } else {
            target.selection
        };
        self.set_selection(selection);
        self.drag = Some(LiveDrag {
            origin: selection,
            unit: if extend {
                SelectionUnit::Character
            } else {
                unit
            },
            document: (),
            revision: self.revision,
            tail_click: None,
            table_anchor: None,
        });
        true
    }

    fn extend_selection_source(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.drag.as_ref() else {
            return false;
        };
        if !drag.matches_doc((), self.revision) {
            return false;
        }
        let unit = drag.unit;
        let Some(ch) = self.source_view.char_at_point(self.revision, x, y, true) else {
            return false;
        };
        let byte = self.text.char_to_byte(ch);
        let Some(target) = selection_target(&self.text, &self.text, byte, unit, |b| {
            let line = self.text.byte_to_line(b.min(self.text.len_bytes()));
            let span = self.text.line_span(line);
            Some(Selection::new(span.start, span.end))
        }) else {
            return false;
        };
        if let Some(drag) = &self.drag {
            self.set_selection(drag.extend_to(target));
            true
        } else {
            false
        }
    }

    fn indent_source(&mut self, backward: bool) -> bool {
        let opts = self.source_view.options();
        let indent = opts.indent_unit();
        let indent_chars = indent.chars().count();
        let outdent_spaces = opts.normalized_indent_width();
        let range = self.selection.range();
        let first_line = self.text.char_to_line(range.start);
        let end_anchor = if range.end > range.start
            && range.end == self.text.line_to_char(self.text.char_to_line(range.end))
        {
            range.end - 1
        } else {
            range.end
        };
        let last_line = self.text.char_to_line(end_anchor);

        if !backward && self.selection.is_empty() {
            self.replace(range, &indent, EditKind::Other, None);
            return true;
        }

        let mut changes = Vec::new();
        let mut delta_before_start: isize = 0;
        let mut total_delta: isize = 0;
        for line in (first_line..=last_line).rev() {
            let start = self.text.line_to_char(line);
            if backward {
                let raw = self.text.line(line).to_string();
                let remove_len = if raw.starts_with('\t') {
                    1
                } else {
                    raw.chars()
                        .take(outdent_spaces)
                        .take_while(|&c| c == ' ')
                        .count()
                };
                if remove_len == 0 {
                    continue;
                }
                let removed = self.text.slice(start..start + remove_len).to_string();
                changes.push(Change {
                    start,
                    removed,
                    inserted: String::new(),
                });
                if line == first_line {
                    delta_before_start = -(remove_len.min(range.start - start) as isize);
                }
                total_delta -= remove_len as isize;
            } else {
                changes.push(Change {
                    start,
                    removed: String::new(),
                    inserted: indent.clone(),
                });
                if line == first_line {
                    delta_before_start = indent_chars as isize;
                }
                total_delta += indent_chars as isize;
            }
        }
        if changes.is_empty() {
            return true;
        }
        let new_start = (range.start as isize + delta_before_start).max(0) as usize;
        let new_end = (range.end as isize + total_delta).max(new_start as isize) as usize;
        let after = if self.selection.anchor <= self.selection.head {
            Selection::new(new_start, new_end)
        } else {
            Selection::new(new_end, new_start)
        };
        self.apply(Transaction::new(
            changes,
            self.selection,
            after,
            EditKind::Other,
        ));
        true
    }

    fn try_source_auto_pair(&mut self, text: &str) -> bool {
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            return false;
        };
        let closing = match ch {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '"' => Some('"'),
            '\'' => Some('\''),
            '`' => Some('`'),
            _ => None,
        };
        // Skip over an existing matching closing delimiter when caret is right before it.
        if self.selection.is_empty()
            && matches!(ch, ')' | ']' | '}' | '"' | '\'' | '`')
            && self.selection.head < self.text.len_chars()
            && self.text.char(self.selection.head) == ch
        {
            self.set_selection(Selection::point(self.selection.head + 1));
            return true;
        }
        let Some(close) = closing else {
            return false;
        };
        // Surround active non-empty selection cleanly.
        if !self.selection.is_empty() {
            let range = self.selection.range();
            let inner = self.text.slice(range.clone()).to_string();
            let inner_chars = inner.chars().count();
            let wrapped = format!("{ch}{inner}{close}");
            self.replace(
                range.clone(),
                &wrapped,
                EditKind::Other,
                Some(Selection::new(
                    range.start + 1,
                    range.start + 1 + inner_chars,
                )),
            );
            return true;
        }
        let head = self.selection.head;
        // Avoid auto-closing quotes immediately after word/identifier characters (e.g. `don't`, Rust `'a`).
        if matches!(ch, '\'' | '"' | '`')
            && head > 0
            && (self.text.char(head - 1).is_alphanumeric() || self.text.char(head - 1) == '_')
        {
            return false;
        }
        // Auto-close only before EOF, whitespace, or closing punctuation.
        let can_close = head >= self.text.len_chars()
            || matches!(
                self.text.char(head),
                ' ' | '\t' | '\r' | '\n' | ')' | ']' | '}' | ',' | ';' | ':'
            );
        if !can_close {
            return false;
        }
        let pair = format!("{ch}{close}");
        self.replace(
            head..head,
            &pair,
            EditKind::Other,
            Some(Selection::point(head + 1)),
        );
        true
    }

    fn enter_source(&mut self) {
        let range = self.selection.range();
        let line_idx = self.text.char_to_line(range.start);
        let line_str = self.text.line(line_idx).to_string();
        let indent: String = line_str
            .chars()
            .take_while(|&c| c == ' ' || c == '\t')
            .collect();
        let eol = self.ending.as_str();
        if self.auto_close_pairs
            && range.is_empty()
            && range.start > 0
            && range.start < self.text.len_chars()
            && matches!(
                (self.text.char(range.start - 1), self.text.char(range.start)),
                ('{', '}') | ('[', ']') | ('(', ')')
            )
        {
            let unit = self.source_view.options().indent_unit();
            let insert = format!("{eol}{indent}{unit}{eol}{indent}");
            let caret =
                range.start + eol.chars().count() + indent.chars().count() + unit.chars().count();
            self.replace(
                range,
                &insert,
                EditKind::Other,
                Some(Selection::point(caret)),
            );
            return;
        }
        let insert = format!("{eol}{indent}");
        self.replace(range, &insert, EditKind::Other, None);
    }

    fn format_source_mark(&mut self, mark: &str) -> bool {
        let mlen = mark.chars().count();
        let range = self.selection.range();
        let selected = self.text.slice(range.clone()).to_string();
        if selected.starts_with(mark)
            && selected.ends_with(mark)
            && selected.len() >= mark.len() * 2
        {
            let inner = &selected[mark.len()..selected.len() - mark.len()];
            let after = Selection::new(range.start, range.start + inner.chars().count());
            self.replace(range, inner, EditKind::Other, Some(after));
            return true;
        }
        if range.start >= mlen && range.end + mlen <= self.text.len_chars() {
            let before = self.text.slice(range.start - mlen..range.start).to_string();
            let after_str = self.text.slice(range.end..range.end + mlen).to_string();
            if before == mark && after_str == mark {
                let new_start = range.start - mlen;
                let new_end = new_start + selected.chars().count();
                self.replace(
                    range.start - mlen..range.end + mlen,
                    &selected,
                    EditKind::Other,
                    Some(Selection::new(new_start, new_end)),
                );
                return true;
            }
        }
        let wrapped = format!("{mark}{selected}{mark}");
        let after = if selected.is_empty() {
            Selection::point(range.start + mlen)
        } else {
            Selection::new(
                range.start + mlen,
                range.start + mlen + selected.chars().count(),
            )
        };
        self.replace(range, &wrapped, EditKind::Other, Some(after));
        true
    }

    fn active_table_selection(&self) -> Option<&TableSelection<()>> {
        self.table_selection
            .as_ref()
            .filter(|sel| sel.matches((), self.revision))
    }

    fn table_hit_at(&self, x: f32, y: f32) -> Option<&TableHit> {
        self.renderer
            .table_hits
            .iter()
            .find(|hit| hit.visible.contains(x, y))
    }

    fn table_hit_for_block(&self, block: usize) -> Option<&TableHit> {
        self.renderer
            .table_hits
            .iter()
            .find(|hit| hit.block == block)
    }

    fn collapse_table_selection_to(&mut self, table_range: &Range<usize>, row: usize, col: usize) {
        let end = table_range.end.min(self.text.len_bytes());
        let start = table_range.start.min(end);
        let caret_byte = if start < end {
            let table_text = self.text.byte_slice(start..end).to_string();
            cells::cell_caret(&table_text, row, col)
                .map_or(start, |rel| (start + rel).min(self.text.len_bytes()))
        } else {
            start
        };
        self.set_selection(Selection::point(self.char_at(caret_byte)));
    }

    fn cross_cell_selection(
        &self,
    ) -> Option<(Range<usize>, RangeInclusive<usize>, RangeInclusive<usize>)> {
        if self.selection.is_empty() || self.active_table_selection().is_some() {
            return None;
        }
        let from_byte = self.text.char_to_byte(self.selection.from());
        let leaf = self.bridge().leaf_at(from_byte)?;
        if !leaf.table {
            return None;
        }
        let range = leaf.leaf.start..leaf.leaf.end.min(self.text.len_bytes());
        let (rows, cols) =
            table_edit::cross_cell_selection_bounds(&self.text, range.clone(), self.selection)?;
        Some((range, rows, cols))
    }

    fn paste_into_table_cells(
        &mut self,
        block: Option<usize>,
        table_range: Range<usize>,
        rows: RangeInclusive<usize>,
        cols: RangeInclusive<usize>,
        text: &str,
    ) {
        let Some((plan, new_rows, new_cols)) =
            commands::plan_paste_table_tsv(&self.text, table_range.clone(), rows, cols, text)
        else {
            return;
        };
        let old_range_len = table_range.end.min(self.text.len_bytes()) - table_range.start;
        let removed_bytes = self
            .text
            .char_to_byte(plan.replace.end.min(self.text.len_chars()))
            .saturating_sub(
                self.text
                    .char_to_byte(plan.replace.start.min(self.text.len_chars())),
            );
        let inserted_bytes = if self.ending.as_str() == "\n" {
            plan.insert.len()
        } else {
            plan.insert
                .replace("\r\n", "\n")
                .replace('\n', self.ending.as_str())
                .len()
        };
        self.apply_plan(plan);
        if let Some(block) = block
            && (*new_rows.start() != *new_rows.end() || *new_cols.start() != *new_cols.end())
        {
            let new_len = old_range_len
                .saturating_sub(removed_bytes)
                .saturating_add(inserted_bytes);
            let new_end = (table_range.start + new_len).min(self.text.len_bytes());
            self.table_selection = Some(TableSelection {
                doc: (),
                revision: self.revision,
                block,
                range: table_range.start..new_end,
                anchor: (*new_rows.start(), *new_cols.start()),
                focus: (*new_rows.end(), *new_cols.end()),
            });
        }
    }

    fn body_start_char(&self) -> usize {
        self.renderer
            .parsed
            .properties
            .as_ref()
            .map_or(0, |(end, _)| self.char_at(*end))
    }

    fn prose_operation_range(&self) -> Range<usize> {
        clipboard::operation_range(
            &self.text,
            self.selection,
            Some(&self.renderer.parsed),
            true,
            None,
        )
    }

    fn replace_selection_smart(&mut self, insert: &str, kind: EditKind) {
        let mut range = self.prose_operation_range();
        if !insert.is_empty() {
            range = clipboard::preserve_single_line_list_prefix(
                &self.text,
                self.selection,
                range,
                insert,
            );
        }
        let bridge = self.bridge();
        if let Some(tx) = clipboard::plan_selection_replace(
            &self.text,
            self.selection,
            range.clone(),
            insert,
            |at| bridge.prose_at(at),
        ) {
            self.apply(tx);
        } else {
            self.replace(range, insert, kind, None);
        }
    }

    fn source_at(&self, x: f32, y: f32, clamp: bool) -> Option<usize> {
        let view = self.renderer.last_view?;
        let laid = self.renderer.layout.as_ref()?;
        let clip = view.clip;
        if !x.is_finite() || !y.is_finite() || (!clamp && !clip.contains(x, y)) {
            return None;
        }
        let (left, right) = laid.column_bounds();
        let x = if self.table_hit_at(x, y).is_some()
            || laid.in_content_at(view.viewport.y, view.scroll_y, x, y)
        {
            x.clamp(clip.x, clip.right())
        } else {
            x.clamp(left, right)
        };
        let y = y.clamp(clip.y, clip.bottom());
        laid.source_at(view.viewport.y, view.scroll_y, x, y)
            .or_else(|| {
                let origin = laid.origin_y(view.viewport.y, view.scroll_y);
                Some(if y < origin { 0 } else { self.text.len_bytes() })
            })
    }

    fn item_at<'a, T>(
        &'a self,
        x: f32,
        y: f32,
        find: impl Fn(&'a Item, f32, f32, usize) -> Option<T>,
    ) -> Option<T> {
        let view = self.renderer.last_view?;
        if !view.clip.contains(x, y) {
            return None;
        }
        let laid = self.renderer.layout.as_ref()?;
        let (index, y) = laid.place_at(y - laid.origin_y(view.viewport.y, view.scroll_y))?;
        let x = x - laid.column_bounds().0;
        let range = laid.block_range(index)?;
        laid.block_at(index)?
            .items()
            .iter()
            .enumerate()
            .rev()
            .find_map(|(k, item)| {
                let (shift_x, _) = laid.shift(index, k);
                find(item, x + shift_x, y, range.start)
            })
    }
}

/// Extracts the inner HTML fragment from raw clipboard payloads (plain HTML,
/// `<!--StartFragment-->...<!--EndFragment-->` wrappers, or Windows `CF_HTML` headers).
fn extract_html_fragment(raw: &str) -> &str {
    const START_MARK: &str = "<!--StartFragment-->";
    const END_MARK: &str = "<!--EndFragment-->";

    let body = if raw.starts_with("Version:") {
        let parse_offset = |prefix: &str| -> Option<usize> {
            raw.lines().take(12).find_map(|line| {
                line.trim_end_matches('\r')
                    .strip_prefix(prefix)
                    .and_then(|val| val.trim().parse::<usize>().ok())
            })
        };
        let bounds = parse_offset("StartFragment:")
            .zip(parse_offset("EndFragment:"))
            .or_else(|| parse_offset("StartHTML:").zip(parse_offset("EndHTML:")));
        if let Some((start, end)) = bounds
            && start < end
            && end <= raw.len()
            && raw.is_char_boundary(start)
            && raw.is_char_boundary(end)
        {
            &raw[start..end]
        } else if let Some(lt) = raw.find('<') {
            &raw[lt..]
        } else {
            raw
        }
    } else {
        raw
    };

    if let Some(s) = body.find(START_MARK) {
        let after = &body[s + START_MARK.len()..];
        if let Some(e) = after.find(END_MARK) {
            return &after[..e];
        }
    }
    body
}

fn is_matching_pair(open: char, close: char) -> bool {
    matches!(
        (open, close),
        ('(', ')') | ('[', ']') | ('{', '}') | ('"', '"') | ('\'', '\'') | ('`', '`')
    )
}
