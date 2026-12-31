//! Multi-cell table selection, batch operations and cross-cell deletion helpers.

use std::ops::{Range, RangeInclusive};

use lume_core::Selection;
use lume_markdown::{Align, cells};
use lume_richtext::commands::{self, EditPlan};
use lume_richtext::{TableHit, TableSelection, line_end};
use ropey::Rope;

/// Computes the visual cell rectangle covered by a cross-cell text selection within one table.
///
/// Returns `None` when the selection stays inside a single cell (so ordinary intra-cell editing
/// applies) or extends outside the table block (such as selecting the whole document).
pub(crate) fn cross_cell_selection_bounds(
    rope: &Rope,
    table_range: Range<usize>,
    selection: Selection,
) -> Option<(RangeInclusive<usize>, RangeInclusive<usize>)> {
    if selection.is_empty() {
        return None;
    }
    let len = rope.len_bytes();
    let table_end = table_range.end.min(len);
    let table_start = table_range.start.min(table_end);
    if table_start >= table_end {
        return None;
    }
    let from_byte = rope.char_to_byte(selection.from().min(rope.len_chars()));
    let to_byte = rope.char_to_byte(selection.to().min(rope.len_chars()));
    if from_byte < table_start || to_byte > table_end {
        return None;
    }
    let table_text = rope.byte_slice(table_start..table_end).to_string();
    let rel_from = from_byte - table_start;
    let rel_to = to_byte - table_start;

    let lines: Vec<&str> = table_text.split('\n').collect();
    let end_idx = lines
        .iter()
        .position(|line| line.trim().is_empty())
        .unwrap_or(lines.len());
    let delim = lines[..end_idx]
        .iter()
        .position(|line| cells::is_delimiter(line))?;

    // Check if the selection stays strictly inside a single non-delimiter cell.
    let mut offset = 0usize;
    let mut visual_row = 0usize;
    let mut min_row = usize::MAX;
    let mut max_row = 0usize;
    let mut min_col = usize::MAX;
    let mut max_col = 0usize;
    let mut touched_any = false;
    let mut single_cell = false;

    for (line_idx, line) in lines[..end_idx].iter().enumerate() {
        let line_start = offset;
        let line_end_byte = offset + line.len();
        offset = line_end_byte + 1;
        if line_idx == delim {
            continue;
        }
        let row = visual_row;
        visual_row += 1;
        if rel_to <= line_start || rel_from > line_end_byte {
            continue;
        }
        let row_cells = cells::cells(line);
        if rel_from >= line_start
            && rel_to <= line_end_byte
            && row_cells.iter().any(|cell| {
                line_start + cell.segment.start <= rel_from
                    && rel_to <= line_start + cell.segment.end
            })
        {
            single_cell = true;
            break;
        }
        for (col, cell) in row_cells.iter().enumerate() {
            let cell_start = line_start + cell.segment.start;
            let cell_end = line_start + cell.segment.end;
            if rel_from < cell_end && rel_to > cell_start {
                min_row = min_row.min(row);
                max_row = max_row.max(row);
                min_col = min_col.min(col);
                max_col = max_col.max(col);
                touched_any = true;
            }
        }
    }

    if single_cell || !touched_any {
        None
    } else {
        Some((min_row..=max_row, min_col..=max_col))
    }
}

/// Clears selected cells and inserts encoded text at the top-left selected cell in one edit.
pub(crate) fn plan_replace_cells(
    rope: &Rope,
    table_range: Range<usize>,
    rows: RangeInclusive<usize>,
    cols: RangeInclusive<usize>,
    insert: &str,
) -> Option<EditPlan> {
    let range = table_range.start..table_range.end.min(rope.len_bytes());
    if range.start >= range.end {
        return None;
    }
    let original = rope.byte_slice(range.clone()).to_string();
    let (mut cleared, caret) = cells::clear_cells(&original, rows, cols)?;
    if insert.is_empty() {
        return Some(commands::diff_replace_plan(
            rope,
            range.start,
            &original,
            &cleared,
            caret,
            true,
        ));
    }
    let encoded = encode_cell_inline(insert);
    cleared.insert_str(caret, &encoded);
    Some(commands::diff_replace_plan(
        rope,
        range.start,
        &original,
        &cleared,
        caret + encoded.len(),
        true,
    ))
}

/// Executes a table structural or alignment command over a rectangular multi-cell selection.
///
/// Returns `(plan, keep_selection_new_table_end)` when the command succeeds.
pub(crate) fn plan_batch_table_command(
    rope: &Rope,
    sel: &TableSelection<()>,
    command: &str,
) -> Option<(EditPlan, Option<Range<usize>>)> {
    let range = sel.range.start..sel.range.end.min(rope.len_bytes());
    if range.start >= range.end {
        return None;
    }
    let rows = sel.rows();
    let cols = sel.cols();
    let (r0, r1) = (*rows.start(), *rows.end());
    let (c0, c1) = (*cols.start(), *cols.end());

    if command == "clear" {
        let plan = commands::plan_clear_cells(rope, range, rows, cols)?;
        return Some((plan, None));
    }
    if command == "delete" {
        let plan = commands::plan_table_op(rope, range, r0, c0, "delete")?;
        return Some((plan, None));
    }
    if let Some(align) = parse_align(command) {
        let original = rope.byte_slice(range.clone()).to_string();
        let mut working = original.clone();
        let mut caret = 0;
        let mut changed = false;
        for col in c0..=c1 {
            if let Some((next, at)) =
                cells::change_at(&working, r0, col, cells::Change::Align(align))
                && next != working
            {
                working = next;
                caret = at;
                changed = true;
            }
        }
        if !changed {
            return None;
        }
        let new_range = range.start..range.start + working.len();
        let plan = commands::diff_replace_plan(rope, range.start, &original, &working, caret, true);
        return Some((plan, Some(new_range)));
    }
    if command == "delete-row" {
        if r1 == 0 {
            return None;
        }
        let original = rope.byte_slice(range.clone()).to_string();
        let mut working = original.clone();
        let mut caret = 0;
        let mut changed = false;
        for row in (r0.max(1)..=r1).rev() {
            if let Some((next, at)) = cells::change_at(&working, row, c0, cells::Change::DeleteRow)
            {
                working = next;
                caret = at;
                changed = true;
            }
        }
        if !changed {
            return None;
        }
        return Some((
            commands::diff_replace_plan(rope, range.start, &original, &working, caret, true),
            None,
        ));
    }
    if command == "delete-column" {
        let original = rope.byte_slice(range.clone()).to_string();
        let mut working = original.clone();
        let mut caret = 0;
        let mut changed = false;
        for col in (c0..=c1).rev() {
            if let Some((next, at)) =
                cells::change_at(&working, r0, col, cells::Change::DeleteColumn)
            {
                working = next;
                caret = at;
                changed = true;
            }
        }
        if !changed {
            return None;
        }
        return Some((
            commands::diff_replace_plan(rope, range.start, &original, &working, caret, true),
            None,
        ));
    }

    let (target_row, target_col) = match command {
        "row-above" => (r0, c0),
        "row" => (r1, c0),
        "column-left" => (r0, c0),
        "column" => (r0, c1),
        _ => (r0, c0),
    };
    let plan = commands::plan_table_op(rope, range, target_row, target_col, command)?;
    Some((plan, None))
}

/// Plans opening a new normal paragraph below the given table byte range.
pub(crate) fn plan_leave_table_range(
    rope: &Rope,
    table_range: Range<usize>,
    crlf: bool,
) -> Option<EditPlan> {
    let end_byte = table_range.end.min(rope.len_bytes());
    let start_byte = table_range.start.min(end_byte);
    if start_byte >= end_byte {
        return None;
    }
    let slice = rope.byte_slice(start_byte..end_byte).to_string();
    let trimmed_end = start_byte + slice.trim_end_matches(['\r', '\n']).len();
    let last_line = rope.byte_to_line(trimmed_end);
    let end = line_end(rope, last_line);
    let added = if crlf { 4 } else { 2 };
    Some(EditPlan {
        replace: end..end,
        insert: "\n\n".to_owned(),
        selection: Selection::point(end + added),
        paste: false,
        slide: false,
    })
}

/// Returns the visual row and column counts of a table slice.
pub(crate) fn table_dimensions(rope: &Rope, table_range: Range<usize>) -> Option<(usize, usize)> {
    let end = table_range.end.min(rope.len_bytes());
    let start = table_range.start.min(end);
    if start >= end {
        return None;
    }
    let text = rope.byte_slice(start..end).to_string();
    let lines: Vec<&str> = text.split('\n').collect();
    let end_idx = lines
        .iter()
        .position(|line| line.trim().is_empty())
        .unwrap_or(lines.len());
    let delim = lines[..end_idx]
        .iter()
        .position(|line| cells::is_delimiter(line))?;
    let rows = end_idx.saturating_sub(1);
    let cols = cells::cells(lines[delim]).len();
    (rows > 0 && cols > 0).then_some((rows, cols))
}

/// Checks whether a logical point falls inside the active rectangular table selection.
pub(crate) fn point_in_table_selection(
    hit: &TableHit,
    sel: &TableSelection<()>,
    x: f32,
    y: f32,
) -> bool {
    if !hit.visible.contains(x, y) {
        return false;
    }
    lume_richtext::table::cell_coords(hit, x, y)
        .is_some_and(|(row, col)| sel.rows().contains(&row) && sel.cols().contains(&col))
}

fn parse_align(command: &str) -> Option<Align> {
    match command {
        "left" => Some(Align::Left),
        "center" => Some(Align::Center),
        "right" => Some(Align::Right),
        "none" => Some(Align::None),
        _ => None,
    }
}

fn encode_cell_inline(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut escaped = false;
    for ch in normalized.chars() {
        match ch {
            '\n' => out.push_str("<br>"),
            '|' if !escaped => out.push_str("\\|"),
            _ => out.push(ch),
        }
        escaped = ch == '\\' && !escaped;
    }
    out
}
