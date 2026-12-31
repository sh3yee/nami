//! Object-level hit geometry, inspection, and atomic Markdown rewrites for images,
//! links, code blocks, callouts, math formulas, footnotes, and HTML blocks.

use std::borrow::Cow;
use std::ops::Range;

use lume_core::Selection;
use lume_markdown::InlineSourceObject;
use lume_markdown::{Alert, Block, Markdown, convert, resize};
use lume_render::Rect;
use lume_richtext::commands::EditPlan;
use ropey::Rope;

/// Explicit image width written into Markdown / HTML image attributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageWidth {
    /// Logical pixel width (`width="320"`).
    Px(u32),
    /// Percentage of the content column (`width="50%"`).
    Percent(u32),
}

impl From<ImageWidth> for resize::Width {
    fn from(value: ImageWidth) -> Self {
        match value {
            ImageWidth::Px(px) => Self::Px(px),
            ImageWidth::Percent(pct) => Self::Percent(pct),
        }
    }
}

/// Horizontal alignment for a standalone Markdown image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageAlign {
    /// Default Markdown alignment (no HTML `<p align=...>` wrapper).
    #[default]
    None,
    /// Left-aligned `<p align="left">`.
    Left,
    /// Centered `<p align="center">`.
    Center,
    /// Right-aligned `<p align="right">`.
    Right,
}

impl ImageAlign {
    fn as_attr(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Left => Some("left"),
            Self::Center => Some("center"),
            Self::Right => Some("right"),
        }
    }

    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "left" => Self::Left,
            "center" => Self::Center,
            "right" => Self::Right,
            _ => Self::None,
        }
    }
}

/// Screen geometry and source anchor of a visible rendered image.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageHit {
    /// Bounding rectangle of the image in logical viewport coordinates.
    pub rect: Rect,
    /// Decoded Markdown image destination string.
    pub path: String,
    /// UTF-8 byte offset where the image syntax starts in the document body.
    pub source_byte: usize,
    /// UTF-8 byte end of the enclosing top-level block.
    pub block_end: usize,
}

/// Parsed attributes of an image in Markdown or HTML `<img>` syntax.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    /// UTF-8 byte range of the image (including any `<p align="...">` wrapper if present).
    pub range: Range<usize>,
    /// UTF-8 byte start of the inner `![...]` or `<img ...>` token.
    pub source_byte: usize,
    /// UTF-8 byte end of the enclosing top-level block.
    pub block_end: usize,
    /// Image alt text / caption.
    pub alt: String,
    /// Image source destination / URL.
    pub src: String,
    /// Optional image title attribute.
    pub title: String,
    /// Explicit width if configured on the image.
    pub width: Option<ImageWidth>,
    /// Current horizontal alignment.
    pub align: ImageAlign,
}

/// Parsed properties of an inline Markdown link `[text](url "title")`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkInfo {
    /// UTF-8 byte range of the full `[text](url "title")` construct in the document body.
    pub range: Range<usize>,
    /// Visible link label text.
    pub text: String,
    /// Link URL / destination.
    pub url: String,
    /// Optional link title.
    pub title: String,
}

/// Screen geometry and metadata of a visible rendered code block or diagram.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeHit {
    /// Bounding rectangle of the code block in logical viewport coordinates.
    pub rect: Rect,
    /// Raw source code inside the block.
    pub text: String,
    /// Declared fence language identifier (empty if none).
    pub lang: String,
    /// UTF-8 byte offset of the opening fence line in the document body, when fenced.
    pub fence_byte: Option<usize>,
    /// Whether this block is a Mermaid diagram.
    pub diagram: bool,
}

/// Screen geometry and source anchor of a visible Callout (`> [!NOTE]`) header badge.
#[derive(Clone, Debug, PartialEq)]
pub struct CalloutHit {
    /// Bounding rectangle of the Callout badge in logical viewport coordinates.
    pub rect: Rect,
    /// UTF-8 byte hint inside the Callout block for [`lume_richtext::locate_callout_badge`].
    pub hint_byte: usize,
    /// Current Callout alert type.
    pub alert: Alert,
}

/// Category of an in-place editable non-prose source object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    /// Block-level `$$...$$` LaTeX formula.
    MathBlock,
    /// Inline `$...$` LaTeX formula.
    InlineMath,
    /// Static HTML block (`<div>...</div>`, etc.).
    HtmlBlock,
    /// Footnote definition (`[^label]: ...`).
    FootnoteDef,
    /// Footnote reference (`[^label]`).
    FootnoteRef,
}

/// Descriptor for an inspectable / in-place-editable Math, Footnote, or HTML object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceObject {
    /// Object category.
    pub kind: ObjectKind,
    /// UTF-8 byte range of the object in the document body.
    pub range: Range<usize>,
    /// Human-readable label for menus / status hints.
    pub label: String,
    /// Optional footnote label (for `FootnoteRef` / `FootnoteDef`).
    pub footnote_label: Option<String>,
}

/// Result of inspecting a single image at `source_byte..block_end`.
pub(crate) fn inspect_image(
    rope: &Rope,
    source_byte: usize,
    block_end: usize,
) -> Option<ImageInfo> {
    let full = rope.to_string();
    let end = block_end.min(full.len());
    if source_byte >= end || !full.is_char_boundary(source_byte) || !full.is_char_boundary(end) {
        return None;
    }
    let tail = &full[source_byte..end];
    let rel_span = resize::image_span(tail)?;
    let img_start = source_byte + rel_span.start;
    let img_end = source_byte + rel_span.end;
    let raw_img = &full[img_start..img_end];

    let (alt, src, title, width) = if raw_img.starts_with("![") {
        parse_markdown_image(raw_img)?
    } else {
        parse_html_image(raw_img)?
    };
    let wrapper = find_align_wrapper(&full, img_start, img_end, end);
    let (range, align) = match wrapper {
        Some((w_range, w_align)) => (w_range, w_align),
        None => (img_start..img_end, ImageAlign::None),
    };
    Some(ImageInfo {
        range,
        source_byte: img_start,
        block_end: end,
        alt,
        src,
        title,
        width,
        align,
    })
}

/// Plans resizing an image at `source_byte` to `width` (`None` resets explicit size).
pub(crate) fn plan_resize_image(
    rope: &Rope,
    source_byte: usize,
    block_end: usize,
    width: Option<ImageWidth>,
) -> Option<EditPlan> {
    let full = rope.to_string();
    let end = block_end.min(full.len());
    if source_byte >= end || !full.is_char_boundary(source_byte) || !full.is_char_boundary(end) {
        return None;
    }
    let tail = &full[source_byte..end];
    let img_span = resize::image_span(tail)?;
    let wrapped = find_align_wrapper(&full, source_byte, source_byte + img_span.end, end).is_some();
    let standalone = !wrapped && is_standalone_line(&full, source_byte, source_byte + img_span.end);
    let (rel_range, replacement) = resize::resize(tail, width.map(Into::into), standalone)?;
    let abs_start = source_byte + rel_range.start;
    let abs_end = source_byte + rel_range.end;
    let c_start = rope.byte_to_char(abs_start);
    let c_end = rope.byte_to_char(abs_end);
    Some(EditPlan {
        replace: c_start..c_end,
        selection: Selection::point(c_start + replacement.chars().count()),
        insert: replacement,
        paste: true,
        slide: false,
    })
}

/// Plans updating the horizontal alignment of a standalone image.
pub(crate) fn plan_align_image(
    rope: &Rope,
    source_byte: usize,
    block_end: usize,
    align: ImageAlign,
) -> Option<EditPlan> {
    let info = inspect_image(rope, source_byte, block_end)?;
    if info.align == align {
        return None;
    }
    let full = rope.to_string();
    let tail = &full[info.source_byte..info.block_end];
    let img_span = resize::image_span(tail)?;
    let raw_img = &tail[img_span.clone()];

    let replacement = match align.as_attr() {
        Some(attr) => {
            let img_html = if raw_img.starts_with("![") {
                build_html_img(&info.alt, &info.src, &info.title, info.width)
            } else {
                raw_img.to_owned()
            };
            format!("<p align=\"{attr}\">{img_html}</p>")
        }
        None => {
            // Unwrap `<p align="...">...</p>` and simplify plain `<img>` back to Markdown if possible.
            if raw_img.starts_with("<img")
                && let Some((_, md)) = resize::resize(raw_img, None, true)
                && info.width.is_none()
            {
                md
            } else {
                raw_img.to_owned()
            }
        }
    };

    let c_start = rope.byte_to_char(info.range.start);
    let c_end = rope.byte_to_char(info.range.end);
    Some(EditPlan {
        replace: c_start..c_end,
        selection: Selection::point(c_start + replacement.chars().count()),
        insert: replacement,
        paste: true,
        slide: false,
    })
}

/// Plans updating an image's alt text, destination `src`, and optional `title`.
pub(crate) fn plan_update_image(
    rope: &Rope,
    source_byte: usize,
    block_end: usize,
    alt: &str,
    src: &str,
    title: &str,
) -> Option<EditPlan> {
    let info = inspect_image(rope, source_byte, block_end)?;
    let full = rope.to_string();
    let tail = &full[info.source_byte..info.block_end];
    let img_span = resize::image_span(tail)?;
    let img_start = info.source_byte + img_span.start;
    let img_end = info.source_byte + img_span.end;
    let raw_img = &full[img_start..img_end];

    let replacement = if raw_img.starts_with("![") {
        build_markdown_image(alt, src, title)
    } else {
        update_html_img_attrs(raw_img, alt, src, title)
    };
    if replacement == raw_img {
        return None;
    }
    let c_start = rope.byte_to_char(img_start);
    let c_end = rope.byte_to_char(img_end);
    Some(EditPlan {
        replace: c_start..c_end,
        selection: Selection::point(c_start + replacement.chars().count()),
        insert: replacement,
        paste: true,
        slide: false,
    })
}

/// Plans deleting an image (and any standalone wrapper/blank line) cleanly.
pub(crate) fn plan_delete_image(
    rope: &Rope,
    source_byte: usize,
    block_end: usize,
) -> Option<EditPlan> {
    let full = rope.to_string();
    let del = resize::delete_range(&full, source_byte, block_end)?;
    let c_start = rope.byte_to_char(del.start);
    let c_end = rope.byte_to_char(del.end);
    Some(EditPlan {
        replace: c_start..c_end,
        insert: String::new(),
        selection: Selection::point(c_start),
        paste: true,
        slide: false,
    })
}

/// Inspects an inline Markdown link `[text](url "title")` enclosing `byte`, if any.
pub(crate) fn inspect_link_at(rope: &Rope, byte: usize) -> Option<LinkInfo> {
    let clamped = byte.min(rope.len_bytes());
    let line = rope.byte_to_line(clamped);
    let line_start = rope.line_to_byte(line);
    let raw = rope.line(line).to_string();
    let stripped = raw.trim_end_matches(['\r', '\n']);
    let rel = clamped.saturating_sub(line_start).min(stripped.len());

    let mut i = 0usize;
    let bytes = stripped.as_bytes();
    while i < bytes.len() {
        // Skip inline code spans.
        if bytes[i] == b'`' {
            let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            i += ticks;
            while i < bytes.len() {
                if bytes[i] == b'`' {
                    let close = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                    i += close;
                    if close == ticks {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        // Skip images `![...]`
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            i += 2;
            continue;
        }
        if bytes[i] == b'['
            && let Some((end, text, url, title)) = parse_inline_link_at(stripped, i)
        {
            if rel >= i && rel <= end {
                return Some(LinkInfo {
                    range: (line_start + i)..(line_start + end),
                    text,
                    url,
                    title,
                });
            }
            i = end;
            continue;
        }
        i += 1;
    }
    None
}

/// Plans updating `[text](url "title")` in `range`.
pub(crate) fn plan_update_link(
    rope: &Rope,
    range: Range<usize>,
    text: &str,
    url: &str,
    title: &str,
) -> Option<EditPlan> {
    let end = range.end.min(rope.len_bytes());
    let start = range.start.min(end);
    let replacement = build_markdown_link(text, url, title);
    let current = rope.byte_slice(start..end).to_string();
    if replacement == current {
        return None;
    }
    let c_start = rope.byte_to_char(start);
    let c_end = rope.byte_to_char(end);
    Some(EditPlan {
        replace: c_start..c_end,
        selection: Selection::point(c_start + replacement.chars().count()),
        insert: replacement,
        paste: true,
        slide: false,
    })
}

/// Plans removing a link while keeping its visible label text.
pub(crate) fn plan_unlink(rope: &Rope, range: Range<usize>) -> Option<EditPlan> {
    let info = inspect_link_at(rope, range.start)?;
    let c_start = rope.byte_to_char(info.range.start);
    let c_end = rope.byte_to_char(info.range.end);
    let len = info.text.chars().count();
    Some(EditPlan {
        replace: c_start..c_end,
        insert: info.text,
        selection: Selection::new(c_start, c_start + len),
        paste: true,
        slide: false,
    })
}

/// Detects an in-place editable Math, Footnote, or HTML source object at `byte`.
pub(crate) fn inspect_source_object(
    rope: &Rope,
    parsed: &Markdown,
    byte: usize,
) -> Option<SourceObject> {
    let clamped = byte.min(rope.len_bytes());

    if let Some((range, object)) = inspect_inline_object(rope, parsed, clamped, false) {
        let (kind, label, footnote_label) = match object {
            InlineSourceObject::Math(_) => {
                (ObjectKind::InlineMath, "编辑行内公式源码".to_owned(), None)
            }
            InlineSourceObject::Footnote(label) => (
                ObjectKind::FootnoteRef,
                format!("跳转并编辑脚注 [^{label}]"),
                Some(label),
            ),
        };
        return Some(SourceObject {
            kind,
            range,
            label,
            footnote_label,
        });
    }

    // 2. Check enclosing top-level block in parsed Markdown.
    let block_idx = parsed
        .ranges
        .iter()
        .rposition(|r| r.start <= clamped && clamped <= r.end)?;
    let block = parsed.blocks.get(block_idx)?;
    let range = parsed.ranges[block_idx].clone();
    let end = range.end.min(rope.len_bytes());
    let start = range.start.min(end);
    let block_range = start..end;

    match block {
        Block::Math(..) => Some(SourceObject {
            kind: ObjectKind::MathBlock,
            range: block_range,
            label: "编辑公式块源码".to_owned(),
            footnote_label: None,
        }),
        Block::Footnote(num, _) => Some(SourceObject {
            kind: ObjectKind::FootnoteDef,
            range: block_range,
            label: format!("编辑脚注 [^{num}] 源码"),
            footnote_label: Some(num.clone()),
        }),
        _ => {
            let trimmed = rope.byte_slice(block_range.clone()).to_string();
            let first = trimmed.trim_start();
            // Standalone HTML block (excluding bare `<img` or `<p align=...><img` handled by image tools).
            if first.starts_with('<')
                && !first.to_ascii_lowercase().starts_with("<img")
                && resize::image_span(first).is_none()
            {
                return Some(SourceObject {
                    kind: ObjectKind::HtmlBlock,
                    range: block_range,
                    label: "编辑 HTML 源码".to_owned(),
                    footnote_label: None,
                });
            }
            None
        }
    }
}

// Use the parser that produced the preview. Prose-looking text inside code,
// escaped markers and currency expressions must remain ordinary text.
fn inspect_inline_object(
    rope: &Rope,
    parsed: &Markdown,
    byte: usize,
    math_only: bool,
) -> Option<(Range<usize>, InlineSourceObject)> {
    let leaf = lume_richtext::mapping::leaf_at_or_before(parsed, byte)
        .filter(|leaf| (leaf.prose || leaf.table) && byte <= leaf.range.end)?;
    let source = rope.byte_slice(leaf.range.clone());
    let has_marker = |chunk: &str| chunk.contains('$') || (!math_only && chunk.contains('^'));
    if !source.chunks().any(has_marker) {
        return None;
    }
    let source = Cow::<str>::from(source);
    let (range, object) = lume_markdown::inline_source_object_at(&source, byte - leaf.range.start)?;
    Some((
        leaf.range.start + range.start..leaf.range.start + range.end,
        object,
    ))
}

pub(crate) fn inline_math_at(rope: &Rope, parsed: &Markdown, byte: usize) -> Option<String> {
    match inspect_inline_object(rope, parsed, byte.min(rope.len_bytes()), true)?.1 {
        InlineSourceObject::Math(tex) => Some(tex),
        InlineSourceObject::Footnote(_) => None,
    }
}

// Prefer an actual definition in the parsed document. A line with the same
// spelling inside a code fence is an example, and has no navigable target.
fn footnote_def_caret(rope: &Rope, parsed: &Markdown, label: &str) -> Option<usize> {
    parsed
        .blocks
        .iter()
        .zip(&parsed.ranges)
        .find_map(|(block, range)| {
            if !matches!(block, Block::Footnote(..)) {
                return None;
            }
            // The parsed block stores the displayed number, so compare the
            // actual label from its validated definition range.
            let (line, start) = footnote_line(rope, range.start);
            let (found, body) = footnote_marker(&line)?;
            found.eq_ignore_ascii_case(label).then_some(start + body)
        })
}

fn footnote_line(rope: &Rope, start: usize) -> (Cow<'_, str>, usize) {
    let line = rope.byte_to_line(start.min(rope.len_bytes()));
    let base = rope.line_to_byte(line);
    (Cow::from(rope.line(line)), base)
}

fn footnote_marker(line: &str) -> Option<(&str, usize)> {
    let marker = line.trim_start_matches([' ', '\t']);
    let label = marker.strip_prefix("[^")?;
    let close = label.find("]:")?;
    let end = line.len() - label.len() + close + 2;
    let space = usize::from(line.as_bytes().get(end) == Some(&b' '));
    Some((&label[..close], end + space))
}

fn footnote_body(rope: &Rope, start: usize) -> usize {
    let (line, base) = footnote_line(rope, start);
    footnote_marker(&line).map_or(start, |(_, body)| base + body)
}

/// Computes the caret selection to enter in-place source editing for a [`SourceObject`].
pub(crate) fn focus_selection_for(rope: &Rope, parsed: &Markdown, obj: &SourceObject) -> Selection {
    let target_byte = match obj.kind {
        ObjectKind::MathBlock => {
            let start = obj.range.start.min(rope.len_bytes());
            let end = obj.range.end.min(rope.len_bytes());
            let snippet = rope.byte_slice(start..end).to_string();
            if let Some(nl) = snippet.find('\n') {
                (start + nl + 1).min(end)
            } else {
                (start + 2).min(end)
            }
        }
        ObjectKind::InlineMath => (obj.range.start + 1).min(obj.range.end),
        ObjectKind::HtmlBlock => obj.range.start.min(rope.len_bytes()),
        ObjectKind::FootnoteDef => footnote_body(rope, obj.range.start),
        ObjectKind::FootnoteRef => {
            if let Some(label) = obj.footnote_label.as_deref()
                && let Some(def_byte) = footnote_def_caret(rope, parsed, label)
            {
                def_byte
            } else {
                (obj.range.start + 2).min(obj.range.end)
            }
        }
    };
    Selection::point(rope.byte_to_char(target_byte.min(rope.len_bytes())))
}

fn parse_inline_link_at(line: &str, start: usize) -> Option<(usize, String, String, String)> {
    let bytes = line.as_bytes();
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut depth = 0usize;
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if i >= bytes.len() || bytes[i] != b']' || bytes.get(i + 1) != Some(&b'(') {
        return None;
    }
    let text = unescape_bracket(&line[start + 1..i]);
    let (end, url, title) = parse_paren_dest_title(line, i + 1)?;
    Some((end, text, url, title))
}

fn parse_paren_dest_title(line: &str, open_paren: usize) -> Option<(usize, String, String)> {
    let bytes = line.as_bytes();
    if bytes.get(open_paren) != Some(&b'(') {
        return None;
    }
    let mut i = open_paren + 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let url = if bytes.get(i) == Some(&b'<') {
        let end_angle = line[i + 1..].find('>')? + i + 1;
        let u = line[i + 1..end_angle].to_owned();
        i = end_angle + 1;
        u
    } else {
        let u_start = i;
        let mut parens = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'(' => {
                    parens += 1;
                    i += 1;
                }
                b')' => {
                    if parens == 0 {
                        break;
                    }
                    parens -= 1;
                    i += 1;
                }
                b if b.is_ascii_whitespace() => break,
                _ => i += 1,
            }
        }
        line[u_start..i].to_owned()
    };

    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut title = String::new();
    if matches!(bytes.get(i), Some(b'"' | b'\'')) {
        let quote = bytes[i];
        i += 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                title.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }
            if bytes[i] == quote {
                i += 1;
                break;
            }
            let ch = line[i..].chars().next()?;
            title.push(ch);
            i += ch.len_utf8();
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    if bytes.get(i) != Some(&b')') {
        return None;
    }
    Some((i + 1, url, title))
}

fn parse_markdown_image(raw: &str) -> Option<(String, String, String, Option<ImageWidth>)> {
    if !raw.starts_with("![") {
        return None;
    }
    let (end, alt_raw, src, title) = parse_inline_link_at(raw, 1)?;
    if end != raw.len() {
        return None;
    }
    let (alt, width) = match alt_raw.rsplit_once('|') {
        Some((head, sz)) => {
            let w_part = sz.split_once('x').map_or(sz, |(w, _)| w).trim();
            match w_part.parse::<u32>().ok().filter(|&w| w > 0) {
                Some(px) => (head.trim_end().to_owned(), Some(ImageWidth::Px(px))),
                None => (alt_raw, None),
            }
        }
        None => (alt_raw, None),
    };
    Some((alt, src, title, width))
}

fn parse_html_image(raw: &str) -> Option<(String, String, String, Option<ImageWidth>)> {
    let lower = raw.to_ascii_lowercase();
    if !lower.starts_with("<img") || !raw.ends_with('>') {
        return None;
    }
    let inner_end = raw.len() - 1 - usize::from(raw[..raw.len() - 1].trim_end().ends_with('/'));
    let inner = &raw[4..inner_end];
    let mut src = String::new();
    let mut alt = String::new();
    let mut title = String::new();
    let mut width = None;
    for (name, val) in parse_html_attrs(inner) {
        let Some(v) = val else { continue };
        let decoded = unescape_html_basic(&v);
        match name.to_ascii_lowercase().as_str() {
            "src" => src = decoded,
            "alt" => alt = decoded,
            "title" => title = decoded,
            "width" => width = parse_width_value(&decoded),
            _ => {}
        }
    }
    Some((alt, src, title, width))
}

fn parse_width_value(raw: &str) -> Option<ImageWidth> {
    let trimmed = raw.trim();
    if let Some(pct) = trimmed.strip_suffix('%') {
        pct.trim()
            .parse::<u32>()
            .ok()
            .filter(|&v| v > 0)
            .map(ImageWidth::Percent)
    } else {
        trimmed
            .strip_suffix("px")
            .unwrap_or(trimmed)
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|&v| v > 0)
            .map(ImageWidth::Px)
    }
}

fn find_align_wrapper(
    full: &str,
    img_start: usize,
    img_end: usize,
    block_end: usize,
) -> Option<(Range<usize>, ImageAlign)> {
    let before = &full[..img_start];
    let lower_before = before.to_ascii_lowercase();
    let (open_start, close_tag, align) = if let Some(p_pos) = lower_before.rfind("<p")
        && !lower_before[p_pos..].contains("</p")
        && !before[p_pos..].contains("\n\n")
    {
        let open_end = p_pos + full[p_pos..].find('>')? + 1;
        if open_end > img_start || !full[open_end..img_start].trim().is_empty() {
            return None;
        }
        let open_inner = &full[p_pos + 2..open_end - 1];
        let mut align = ImageAlign::None;
        for (name, val) in parse_html_attrs(open_inner) {
            if name.eq_ignore_ascii_case("align")
                && let Some(v) = val
            {
                align = ImageAlign::parse(&v);
            }
        }
        if align == ImageAlign::None {
            return None;
        }
        (p_pos, "</p>", align)
    } else if let Some(c_pos) = lower_before.rfind("<center>")
        && !lower_before[c_pos..].contains("</center>")
        && full[c_pos + 8..img_start].trim().is_empty()
    {
        (c_pos, "</center>", ImageAlign::Center)
    } else {
        return None;
    };

    let after = &full[img_end..block_end.min(full.len())];
    let lower_after = after.to_ascii_lowercase();
    let close_rel = lower_after.find(close_tag)?;
    if !after[..close_rel].trim().is_empty() {
        return None;
    }
    let close_end = img_end + close_rel + close_tag.len();
    Some((open_start..close_end, align))
}

fn is_standalone_line(full: &str, start: usize, end: usize) -> bool {
    let line_start = full[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = full[end..].find('\n').map_or(full.len(), |i| end + i);
    full[line_start..start].trim().is_empty() && full[end..line_end].trim().is_empty()
}

fn build_markdown_link(text: &str, url: &str, title: &str) -> String {
    let mut out = String::from("[");
    for ch in text.chars() {
        if matches!(ch, '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push_str("](");
    out.push_str(&convert::destination(url.trim()));
    if !title.is_empty() {
        let escaped = title.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(" \"{escaped}\""));
    }
    out.push(')');
    out
}

fn build_markdown_image(alt: &str, src: &str, title: &str) -> String {
    format!("!{}", build_markdown_link(alt, src, title))
}

fn build_html_img(alt: &str, src: &str, title: &str, width: Option<ImageWidth>) -> String {
    let mut out = format!(
        "<img src=\"{}\" alt=\"{}\"",
        convert::html_attr(src.trim()),
        convert::html_attr(alt)
    );
    if !title.is_empty() {
        out.push_str(&format!(" title=\"{}\"", convert::html_attr(title)));
    }
    if let Some(w) = width {
        match w {
            ImageWidth::Px(px) => out.push_str(&format!(" width=\"{px}\"")),
            ImageWidth::Percent(pct) => out.push_str(&format!(" width=\"{pct}%\"")),
        }
    }
    out.push('>');
    out
}

fn update_html_img_attrs(raw: &str, alt: &str, src: &str, title: &str) -> String {
    let inner_end = raw.len() - 1 - usize::from(raw[..raw.len() - 1].trim_end().ends_with('/'));
    let inner = &raw[4..inner_end];
    let close = raw[inner_end..].trim_start();
    let mut out = String::from("<img");
    let (mut saw_src, mut saw_alt, mut saw_title) = (false, false, false);
    for (name, val) in parse_html_attrs(inner) {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "src" => {
                out.push_str(&format!(" src=\"{}\"", convert::html_attr(src.trim())));
                saw_src = true;
            }
            "alt" => {
                out.push_str(&format!(" alt=\"{}\"", convert::html_attr(alt)));
                saw_alt = true;
            }
            "title" => {
                if !title.is_empty() {
                    out.push_str(&format!(" title=\"{}\"", convert::html_attr(title)));
                }
                saw_title = true;
            }
            _ => {
                out.push(' ');
                out.push_str(name);
                if let Some(v) = val {
                    out.push_str(&format!("=\"{v}\""));
                }
            }
        }
    }
    if !saw_src {
        out.push_str(&format!(" src=\"{}\"", convert::html_attr(src.trim())));
    }
    if !saw_alt {
        out.push_str(&format!(" alt=\"{}\"", convert::html_attr(alt)));
    }
    if !saw_title && !title.is_empty() {
        out.push_str(&format!(" title=\"{}\"", convert::html_attr(title)));
    }
    out.push_str(close);
    out
}

fn parse_html_attrs(inner: &str) -> Vec<(&str, Option<String>)> {
    let bytes = inner.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !b"=/>".contains(&bytes[i]) {
            i += 1;
        }
        let name = &inner[name_start..i];
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let mut val = None;
        if bytes.get(j) == Some(&b'=') {
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let (v, end) = match bytes.get(j) {
                Some(&q @ (b'"' | b'\'')) => {
                    let end = inner[j + 1..]
                        .find(q as char)
                        .map_or(inner.len(), |k| j + 1 + k);
                    (&inner[j + 1..end], (end + 1).min(inner.len()))
                }
                _ => {
                    let end = inner[j..]
                        .find(|c: char| c.is_whitespace())
                        .map_or(inner.len(), |k| j + k);
                    (&inner[j..end], end)
                }
            };
            val = Some(v.to_owned());
            i = end;
        }
        if name.is_empty() {
            i = (i + 1).min(bytes.len());
            continue;
        }
        out.push((name, val));
    }
    out
}

fn unescape_bracket(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(next) = chars.next()
        {
            out.push(next);
            continue;
        }
        out.push(c);
    }
    out
}

fn unescape_html_basic(raw: &str) -> String {
    raw.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}
