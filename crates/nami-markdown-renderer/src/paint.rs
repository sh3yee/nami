//! Clipped painting of native Markdown layout items.

use std::ops::Range;

use lume_markdown::properties::control::PropertyControl;
use lume_render::{Color, Frame, Rect, Stroke, rounded_outline};
use lume_richtext::{Laid, TableBar, TableHit, TableSelection, table};
use lume_typeset::Item;

use crate::objects::{CodeHit, ImageHit};
use crate::search::{SearchState, search_colors};
use crate::{Images, MarkdownStyle};

#[derive(Default)]
pub(crate) struct PaintHits {
    pub tables: Vec<TableHit>,
    pub table_bars: Vec<TableBar>,
    pub images: Vec<ImageHit>,
    pub codes: Vec<CodeHit>,
    pub callouts: Vec<(Rect, usize)>,
    pub property_controls: Vec<(Rect, PropertyControl)>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint(
    frame: &mut Frame<'_>,
    laid: &Laid,
    viewport: Rect,
    clip: Rect,
    scroll_y: f32,
    style: MarkdownStyle,
    selection: Option<Range<usize>>,
    table_selection: Option<&TableSelection<()>>,
    search: Option<&SearchState>,
    selected_image: Option<usize>,
    images: &Images,
) -> PaintHits {
    frame.rect_clipped(clip, style.background, 0.0, clip);
    let left = laid.column_bounds().0;
    let origin_y = laid.origin_y(viewport.y, scroll_y);
    let visible = laid.blocks_in(clip.y - origin_y, clip.bottom() - origin_y);
    let selection_color = Color {
        a: 0.24,
        ..style.accent
    };
    if let Some(range) = selection.as_ref() {
        for rect in laid.blank_selection_rects(range.start, range.end) {
            frame.rect_clipped(
                Rect::new(left + rect.x, origin_y + rect.y, rect.w, rect.h),
                selection_color,
                0.0,
                clip,
            );
        }
    }
    let mut items = Vec::new();
    let mut strokes = Vec::new();
    let mut points = Vec::new();
    let mut hits = PaintHits::default();
    let search = search.filter(|state| !state.matches().is_empty());
    let (match_color, active_color) = search_colors(style.dark);

    for block_index in visible {
        let Some(block) = laid.block_at(block_index) else {
            continue;
        };
        let top = origin_y + laid.top(block_index);
        let block_range = laid.block_range(block_index);
        let block_selection = block_range
            .zip(selection.as_ref())
            .filter(|(block, range)| range.start < block.end && range.end > block.start)
            .map(|(block, range)| {
                range.start.saturating_sub(block.start)..range.end.saturating_sub(block.start)
            });
        items.clear();
        block.visible(clip.y - top, clip.bottom() - top, &mut items);

        for &item_index in &items {
            let (shift_x, scroller_clip) = laid.shift(block_index, item_index as usize);
            let item_left = left - shift_x;
            let item_clip = scroller_clip.map_or(clip, |sc| {
                Rect::new(left + sc.x, top + sc.y, sc.w, sc.h).intersect(clip)
            });
            if item_clip.w <= 0.0 || item_clip.h <= 0.0 {
                continue;
            }
            let at = |rect: &Rect| Rect::new(item_left + rect.x, top + rect.y, rect.w, rect.h);
            match &block.items()[item_index as usize] {
                Item::Text {
                    x,
                    baseline,
                    text,
                    font,
                    faux,
                    size,
                    color,
                    span,
                } => {
                    let (x, baseline) = (item_left + x, top + baseline);
                    let (line_y, line_h) = lume_richtext::line_box(baseline, *size);
                    if let Some(span) = span.as_ref()
                        && !span.preedit
                        && let Some(span_start) = span.source
                    {
                        if let Some((search, block)) = search.zip(block_range) {
                            // Map the visible text span back to source bytes, including
                            // discontinuities from hidden Markdown syntax.
                            let start = span_start as usize;
                            let end = if span.jumps.is_some() {
                                span.source_of(text, span.advances.len()).unwrap_or(start)
                            } else {
                                start + text.len()
                            };
                            let visible_bytes =
                                block.start + start..(block.start + end).min(block.end);
                            for (hit, active) in search.overlapping_bytes(visible_bytes) {
                                let (start, end) = span.visual_range(
                                    span.chars_before(
                                        text,
                                        hit.bytes.start.saturating_sub(block.start),
                                    ),
                                    span.chars_before(
                                        text,
                                        hit.bytes.end.saturating_sub(block.start),
                                    ),
                                );
                                if end > start {
                                    frame.rect_clipped(
                                        Rect::new(x + start, line_y, end - start, line_h),
                                        if active { active_color } else { match_color },
                                        2.0,
                                        item_clip,
                                    );
                                }
                            }
                        }
                        if let Some(range) = block_selection.as_ref() {
                            let (start, end) = span.visual_range(
                                span.chars_before(text, range.start),
                                span.chars_before(text, range.end),
                            );
                            if end > start {
                                frame.rect_clipped(
                                    Rect::new(x + start, line_y, end - start, line_h),
                                    selection_color,
                                    0.0,
                                    item_clip,
                                );
                            }
                        }
                    }
                    match span {
                        Some(span) if span.rtl => {
                            frame.directional_text(
                                *font,
                                *faux,
                                *size,
                                (x, baseline),
                                text,
                                &span.advances,
                                true,
                                *color,
                                item_clip,
                            );
                        }
                        Some(span) => {
                            frame.text_faux_advances(
                                *font,
                                *faux,
                                *size,
                                x,
                                baseline,
                                text,
                                &span.advances,
                                span.lead_shift,
                                *color,
                                item_clip,
                            );
                        }
                        None => {
                            frame.text_faux(
                                *font, *faux, *size, x, baseline, text, *color, item_clip,
                            );
                        }
                    }
                }
                Item::Fill {
                    rect,
                    color,
                    radius,
                } => {
                    frame.rect_clipped(at(rect), *color, *radius, item_clip);
                }
                Item::Corners { rect, color, radii } => {
                    frame.rect_corners(at(rect), *color, *radii, item_clip);
                }
                Item::Check { rect, checked, .. } => {
                    draw_check(frame, at(rect), *checked, item_clip, style);
                }
                Item::Path {
                    strokes: path,
                    width,
                    color,
                    ..
                } => {
                    strokes.clear();
                    strokes.extend(path.iter().map(|&s| lume_typeset::shift(s, item_left, top)));
                    frame.stroke(&strokes, *width, *color, item_clip);
                }
                Item::Polygon {
                    points: polygon,
                    color,
                    ..
                } => {
                    points.clear();
                    points.extend(polygon.iter().map(|&(x, y)| (x + item_left, y + top)));
                    frame.polygon(&points, *color, item_clip);
                }
                Item::Table {
                    rect,
                    aligns,
                    cols,
                    rows,
                    ..
                } => {
                    let r = at(rect);
                    let visible = r.intersect(item_clip);
                    if visible.w > 0.0 && visible.h > 0.0 {
                        let range = laid.block_range(block_index).cloned().unwrap_or(0..0);
                        hits.tables.push(TableHit {
                            block: block_index,
                            range,
                            rect: r,
                            visible,
                            cols: cols.clone(),
                            rows: rows.clone(),
                            aligns: aligns.clone(),
                        });
                    }
                }
                Item::Code {
                    rect,
                    text,
                    lang,
                    fence,
                    diagram,
                } => {
                    let r = at(rect);
                    let visible = r.intersect(item_clip);
                    if visible.w > 0.0 && visible.h > 0.0 {
                        let base = block_range.map_or(0, |br| br.start);
                        hits.codes.push(CodeHit {
                            rect: r,
                            text: text.to_string(),
                            lang: lang.to_string(),
                            fence_byte: fence.map(|f| base + f as usize),
                            diagram: *diagram,
                        });
                    }
                }
                Item::Link { rect, url, .. } => {
                    if let Some(rel) = url.strip_prefix(lume_richtext::CALLOUT)
                        && let Ok(rel_byte) = rel.parse::<usize>()
                    {
                        let r = at(rect);
                        let visible = r.intersect(item_clip);
                        if visible.w > 0.0 && visible.h > 0.0 {
                            let base = block_range.map_or(0, |br| br.start);
                            hits.callouts.push((r, base + rel_byte));
                        }
                    }
                }
                Item::Control { rect, handle } => {
                    let r = at(rect);
                    let visible = r.intersect(item_clip);
                    if visible.w > 0.0 && visible.h > 0.0 {
                        hits.property_controls.push((r, handle.clone()));
                    }
                }
                // Its visible text and background are separate layout items.
                Item::Spot { .. } => {}
                Item::Image {
                    rect,
                    path,
                    at: img_at,
                } => {
                    let r = at(rect);
                    if let Some(image) = images.get(path) {
                        frame.pixels_scaled_rounded(
                            r,
                            (image.width, image.height),
                            &image.rgba,
                            6.0,
                            item_clip,
                        );
                    }
                    let visible = r.intersect(item_clip);
                    if visible.w > 0.0
                        && visible.h > 0.0
                        && let Some((_, rel_source)) = img_at
                        && let Some(br) = block_range
                    {
                        let source_byte = br.start + *rel_source as usize;
                        hits.images.push(ImageHit {
                            rect: r,
                            path: path.to_string_lossy().into_owned(),
                            source_byte,
                            block_end: br.end,
                        });
                        if selected_image == Some(source_byte) {
                            draw_image_selection(frame, r, style, item_clip);
                        }
                    }
                }
            }
        }

        // Paint horizontal scrollbars for wide tables inside this block.
        for (s, scroller) in block.scrollers().iter().enumerate() {
            let max = laid.scroller_max(scroller);
            if max <= 0.5 {
                continue;
            }
            let track_c = laid.scroller_track(scroller);
            let track = Rect::new(left + track_c.x, top + track_c.y, track_c.w, track_c.h);
            let visible = track.intersect(clip);
            if visible.w <= 0.0 || visible.h <= 0.0 {
                continue;
            }
            hits.table_bars.push(TableBar {
                key: (block_index, s),
                track,
                content: scroller.content,
            });
            draw_table_hscrollbar(
                frame,
                track,
                scroller.content,
                laid.hscroll_of(block_index, s),
                max,
                style,
                clip,
            );
        }
    }

    if let Some(sel) = table_selection
        && let Some(hit) = hits.tables.iter().find(|t| t.block == sel.block)
    {
        draw_table_selection(frame, hit, sel, style, clip);
    }

    hits
}

fn draw_table_hscrollbar(
    frame: &mut Frame<'_>,
    track: Rect,
    content: f32,
    offset: f32,
    max: f32,
    style: MarkdownStyle,
    clip: Rect,
) {
    let bar_h = 4.0;
    let bar_y = track.bottom() - bar_h - 2.0;
    let rail = Rect::new(track.x, bar_y, track.w, bar_h);
    let ink = Color::hex(if style.dark { 0xffffff } else { 0x000000 });
    frame.rect_clipped(
        rail,
        ink.alpha(if style.dark { 0.08 } else { 0.06 }),
        2.0,
        clip,
    );
    let ratio = (track.w / content.max(1.0)).clamp(0.12, 1.0);
    let thumb_w = (track.w * ratio).max(24.0).min(track.w);
    let travel = (track.w - thumb_w).max(0.0);
    let thumb_x = track.x + (offset / max.max(1.0)).clamp(0.0, 1.0) * travel;
    frame.rect_clipped(
        Rect::new(thumb_x, bar_y, thumb_w, bar_h),
        ink.alpha(if style.dark { 0.30 } else { 0.24 }),
        2.0,
        clip,
    );
}

fn draw_image_selection(frame: &mut Frame<'_>, rect: Rect, style: MarkdownStyle, clip: Rect) {
    frame.stroke(
        &rounded_outline(rect.x, rect.y, rect.w, rect.h, 6.0),
        2.0,
        style.accent.alpha(0.9),
        clip,
    );
    let handle = Rect::new(rect.right() - 10.0, rect.bottom() - 10.0, 10.0, 10.0);
    frame.rect_clipped(handle, style.accent, 3.0, clip);
    frame.rect_clipped(handle.inset(2.5, 2.5), style.background, 1.5, clip);
}

fn draw_table_selection(
    frame: &mut Frame<'_>,
    hit: &TableHit,
    sel: &TableSelection<()>,
    style: MarkdownStyle,
    clip: Rect,
) {
    let xs = table::col_boundaries(hit);
    let ys = table::row_boundaries(hit);
    let rows = sel.rows();
    let cols = sel.cols();
    if let (Some(&x0), Some(&x1), Some(&y0), Some(&y1)) = (
        xs.get(*cols.start()),
        xs.get(*cols.end() + 1),
        ys.get(*rows.start()),
        ys.get(*rows.end() + 1),
    ) {
        let hl = Rect::new(x0, y0, x1 - x0, y1 - y0).intersect(hit.visible);
        if hl.w > 0.0 && hl.h > 0.0 {
            frame.rect_clipped(hl, style.accent.alpha(0.14), 3.0, clip);
            frame.stroke(
                &rounded_outline(hl.x, hl.y, hl.w, hl.h, 3.0),
                1.5,
                style.accent.alpha(0.8),
                clip,
            );
        }
    }
}

fn draw_check(frame: &mut Frame<'_>, rect: Rect, checked: bool, clip: Rect, style: MarkdownStyle) {
    let radius = 4.0;
    if !checked {
        let border = Color::hex(if style.dark { 0xffffff } else { 0x000000 })
            .mix(style.background, if style.dark { 0.22 } else { 0.18 });
        let fill = style.foreground.mix(style.background, 0.035);
        frame.rect_clipped(rect, border, radius, clip);
        frame.rect_clipped(rect.inset(1.4, 1.4), fill, radius - 1.4, clip);
        return;
    }

    let fill = Color::hex(if style.dark { 0x0a84ff } else { 0x007aff });
    frame.rect_clipped(rect, fill, radius, clip);
    let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
    let mark = [
        Stroke::Line(x + w * 0.26, y + h * 0.52, x + w * 0.43, y + h * 0.69),
        Stroke::Line(x + w * 0.43, y + h * 0.69, x + w * 0.75, y + h * 0.33),
    ];
    frame.stroke(&mark, 1.5, Color::hex(0xffffff).readable(fill, 3.0), clip);
}
