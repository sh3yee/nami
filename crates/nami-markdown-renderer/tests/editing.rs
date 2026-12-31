//! Headless integration tests for `MarkdownEditor` table selection, editing semantics and guards.

use lume_markdown_renderer::{
    Alert, Color, EditMode, ImageAlign, ImageWidth, InlineFormat, MarkdownEditor, MarkdownImage,
    Motion, ObjectKind, PropertyControl, PropertyKind, Rect, Renderer, SearchOptions, Selection,
};

const VIEWPORT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 840.0,
    h: 640.0,
};

fn offscreen_renderer() -> Renderer {
    Renderer::offscreen(
        VIEWPORT.w,
        VIEWPORT.h,
        1.0,
        Color::hex(0xffffff),
        None,
        None,
    )
    .expect("offscreen renderer should initialize")
}

fn paint(editor: &mut MarkdownEditor, renderer: &mut Renderer) {
    renderer.draw(|frame| {
        editor.paint(frame, VIEWPORT, 0.0, true);
    });
}

fn char_offset_of(source: &str, needle: &str) -> usize {
    let byte = source
        .find(needle)
        .unwrap_or_else(|| panic!("needle {needle:?} not found in {source:?}"));
    source[..byte].chars().count()
}

fn center_of_token(
    editor: &mut MarkdownEditor,
    renderer: &mut Renderer,
    needle: &str,
) -> (f32, f32) {
    let md = editor.markdown();
    let offset = char_offset_of(md.strip_prefix('\u{feff}').unwrap_or(&md), needle);
    editor.set_selection(Selection::point(offset));
    paint(editor, renderer);
    let rect = editor
        .caret_rect()
        .unwrap_or_else(|| panic!("missing caret rect for {needle:?}"));
    (rect.x + 2.0, rect.y + rect.h * 0.5)
}

#[test]
fn table_enter_exits_and_opens_paragraph_below_lf_and_crlf() {
    for (eol, doc) in [
        ("\n", "| H1 | H2 |\n| --- | --- |\n| A1 | B1 |"),
        ("\r\n", "| H1 | H2 |\r\n| --- | --- |\r\n| A1 | B1 |"),
    ] {
        let mut editor = MarkdownEditor::new(doc);
        editor.set_selection(Selection::point(char_offset_of(doc, "A1") + 1));

        // Shift+Enter inserts an inline <br> inside the active cell.
        editor.enter(true);
        assert!(
            editor.markdown().contains("A<br>1"),
            "Shift+Enter should insert <br>: {:?}",
            editor.markdown()
        );
        assert!(editor.undo());
        assert_eq!(editor.markdown(), doc);

        // Enter exits the table and opens a new paragraph below it.
        editor.set_selection(Selection::point(char_offset_of(doc, "A1") + 2));
        editor.enter(false);
        assert!(!editor.in_table(), "Enter should leave the table");
        editor.insert_text("next");
        assert_eq!(
            editor.markdown(),
            format!("{doc}{eol}{eol}next"),
            "Enter should preserve line endings ({eol:?})"
        );
    }

    // Tab still advances across cells and appends a new row from the last cell.
    let doc = "| H1 | H2 |\n| --- | --- |\n| A1 | B1 |";
    let mut editor = MarkdownEditor::new(doc);
    editor.set_selection(Selection::point(char_offset_of(doc, "B1")));
    assert!(editor.tab(false));
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 |\n| --- | --- |\n| A1 | B1 |\n|  |  |"
    );
}

#[test]
fn table_drag_across_cells_and_delete_clears_cells_preserving_structure() {
    let mut renderer = offscreen_renderer();
    let doc = "| H1 | H2 | H3 |\n| --- | --- | --- |\n| A1 | B1 | C1 |\n| A2 | B2 | C2 |\n";
    let mut editor = MarkdownEditor::new(doc);

    let (x1, y1) = center_of_token(&mut editor, &mut renderer, "A1");
    let (x2, y2) = center_of_token(&mut editor, &mut renderer, "B2");

    // Drag across cells (1, 0) -> (2, 1).
    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x2, y2));
    editor.end_selection();

    assert!(editor.has_table_selection());
    assert_eq!(editor.table_selection_bounds(), Some((1..=2, 0..=1)));
    assert!(editor.selection_contains(x1, y1));
    assert!(editor.selection_contains(x2, y2));
    assert!(!editor.inline_format_available());

    // Paint with active rectangular table selection (verifies overlay path does not panic).
    paint(&mut editor, &mut renderer);

    // Backspace clears the 4 selected cells while keeping table pipes, delimiter and unselected cells.
    editor.delete(true);
    assert!(!editor.has_table_selection());
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 | H3 |\n| --- | --- | --- |\n|  |  | C1 |\n|  |  | C2 |\n"
    );

    // Single undo restores every cleared cell.
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);

    // Reversed drag (2, 1) -> (1, 0) + forward Delete behaves identically.
    paint(&mut editor, &mut renderer);
    assert!(editor.begin_selection(x2, y2, 1, false));
    assert!(editor.extend_selection(x1, y1));
    editor.end_selection();
    assert_eq!(editor.table_selection_bounds(), Some((1..=2, 0..=1)));
    editor.delete(false);
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 | H3 |\n| --- | --- | --- |\n|  |  | C1 |\n|  |  | C2 |\n"
    );
}

#[test]
fn table_shift_click_and_typing_replaces_selected_cells_atomically() {
    let mut renderer = offscreen_renderer();
    let doc = "| H1 | H2 |\n| --- | --- |\n| A1 | B1 |\n| A2 | B2 |\n";
    let mut editor = MarkdownEditor::new(doc);

    let (x1, y1) = center_of_token(&mut editor, &mut renderer, "A1");
    let (x2, y2) = center_of_token(&mut editor, &mut renderer, "B2");

    assert!(editor.begin_selection(x1, y1, 1, false));
    editor.end_selection();
    paint(&mut editor, &mut renderer);

    assert!(editor.begin_selection(x2, y2, 1, true));
    editor.end_selection();
    assert_eq!(editor.table_selection_bounds(), Some((1..=2, 0..=1)));

    // Typing over a multi-cell selection clears the rectangle and writes into the top-left cell.
    editor.insert_text("新|值");
    assert!(!editor.has_table_selection());
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 |\n| --- | --- |\n| 新\\|值 |  |\n|  |  |\n"
    );

    // One undo restores all 4 original cells.
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);
}

#[test]
fn table_cross_cell_text_selection_delete_preserves_pipes_but_full_doc_delete_still_works() {
    let doc = "Intro\n\n| H1 | H2 |\n| --- | --- |\n| A1 | B1 |\n\nOutro";
    let mut editor = MarkdownEditor::new(doc);

    // Programmatic text selection spanning from A1 across `|` into B1.
    let from = char_offset_of(doc, "A1");
    let to = char_offset_of(doc, "B1") + 2;
    editor.set_selection(Selection::new(from, to));
    editor.delete(true);
    assert_eq!(
        editor.markdown(),
        "Intro\n\n| H1 | H2 |\n| --- | --- |\n|  |  |\n\nOutro"
    );

    // Selecting the entire document still deletes everything including the table.
    assert!(editor.undo());
    editor.set_selection(Selection::new(0, doc.chars().count()));
    editor.delete(true);
    assert_eq!(editor.markdown(), "");
}

#[test]
fn table_single_cell_double_click_stays_within_cell_content() {
    let mut renderer = offscreen_renderer();
    let doc = "| Alpha | Beta |\n| --- | --- |\n| hello | world |\n";
    let mut editor = MarkdownEditor::new(doc);

    let (x, y) = center_of_token(&mut editor, &mut renderer, "hello");
    assert!(editor.begin_selection(x, y, 2, false));
    editor.end_selection();

    assert!(!editor.has_table_selection());
    assert_eq!(editor.selected_markdown(), "hello");
    assert!(!editor.selected_markdown().contains('|'));
}

#[test]
fn table_copy_and_paste_tsv_with_multi_cell_selection() {
    let mut renderer = offscreen_renderer();
    let doc = "| H1 | H2 |\n| --- | --- |\n| A1 | B1 |\n| A2 | B2 |\n";
    let mut editor = MarkdownEditor::new(doc);

    let (x1, y1) = center_of_token(&mut editor, &mut renderer, "A1");
    let (x2, y2) = center_of_token(&mut editor, &mut renderer, "B2");

    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x2, y2));
    editor.end_selection();

    // Copying a multi-cell selection produces TSV.
    assert_eq!(
        editor.copy_payload(false),
        Some(("A1\tB1\nA2\tB2".to_owned(), None))
    );

    // Pasting a single scalar fills every selected cell.
    editor.paste("X");
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 |\n| --- | --- |\n| X | X |\n| X | X |\n"
    );
    assert!(editor.has_table_selection());

    // Pasting a 2x3 TSV grid expands columns cleanly.
    editor.paste("p1\tq1\tr1\np2\tq2\tr2");
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 |  |\n| --- | --- |---|\n| p1 | q1 | r1 |\n| p2 | q2 | r2 |\n"
    );
}

#[test]
fn table_batch_alignment_and_row_column_commands() {
    let mut renderer = offscreen_renderer();
    let doc = "| H1 | H2 | H3 |\n| --- | --- | --- |\n| A1 | B1 | C1 |\n| A2 | B2 | C2 |\n";
    let mut editor = MarkdownEditor::new(doc);

    let (x1, y1) = center_of_token(&mut editor, &mut renderer, "H1");
    let (x2, y2) = center_of_token(&mut editor, &mut renderer, "B2");

    // Select rows 0..=2, cols 0..=1.
    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x2, y2));
    editor.end_selection();
    assert_eq!(editor.table_selection_bounds(), Some((0..=2, 0..=1)));

    // Align selected columns right, center, left, then none.
    assert!(editor.table_command("right"));
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 | H3 |\n| ---: | ---: | --- |\n| A1 | B1 | C1 |\n| A2 | B2 | C2 |\n"
    );
    assert!(editor.has_table_selection());

    assert!(editor.table_command("center"));
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 | H3 |\n| :---: | :---: | --- |\n| A1 | B1 | C1 |\n| A2 | B2 | C2 |\n"
    );

    assert!(editor.table_command("left"));
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 | H3 |\n| :--- | :--- | --- |\n| A1 | B1 | C1 |\n| A2 | B2 | C2 |\n"
    );

    assert!(editor.table_command("none"));
    assert_eq!(editor.markdown(), doc);

    // Batch delete-row deletes both selected body rows while keeping header row 0.
    assert!(editor.table_command("delete-row"));
    assert_eq!(editor.markdown(), "| H1 | H2 | H3 |\n| --- | --- | --- |\n");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);

    // Batch delete-column across all 3 columns preserves the last remaining column.
    let (x3, y3) = center_of_token(&mut editor, &mut renderer, "C2");
    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x3, y3));
    editor.end_selection();
    assert_eq!(editor.table_selection_bounds(), Some((0..=2, 0..=2)));
    assert!(editor.table_command("delete-column"));
    assert_eq!(editor.markdown(), "| H1 |\n| --- |\n| A1 |\n| A2 |\n");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);

    // Single-cell row-above and column-left + delete whole table.
    editor.set_selection(Selection::point(char_offset_of(doc, "B1")));
    assert!(editor.table_command("row-above"));
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 | H3 |\n| --- | --- | --- |\n|  |  |  |\n| A1 | B1 | C1 |\n| A2 | B2 | C2 |\n"
    );
    assert!(editor.undo());

    editor.set_selection(Selection::point(char_offset_of(doc, "B1")));
    assert!(editor.table_command("column-left"));
    assert_eq!(
        editor.markdown(),
        "| H1 |  | H2 | H3 |\n| --- |---| --- | --- |\n| A1 |  | B1 | C1 |\n| A2 |  | B2 | C2 |\n"
    );
    assert!(editor.undo());

    editor.set_selection(Selection::point(char_offset_of(doc, "B1")));
    assert!(editor.table_command("delete"));
    assert_eq!(editor.markdown(), "");
}

#[test]
fn table_selection_keyboard_navigation_escape_and_enter_exit() {
    let mut renderer = offscreen_renderer();
    let doc = "| H1 | H2 | H3 |\n| --- | --- | --- |\n| A1 | B1 | C1 |\n| A2 | B2 | C2 |";
    let mut editor = MarkdownEditor::new(doc);

    let (x1, y1) = center_of_token(&mut editor, &mut renderer, "A1");
    let (x2, y2) = center_of_token(&mut editor, &mut renderer, "B1");

    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x2, y2));
    editor.end_selection();
    assert_eq!(editor.table_selection_bounds(), Some((1..=1, 0..=1)));

    // Shift+Right and Shift+Down expand the rectangular selection.
    editor.move_caret(Motion::Right, true);
    editor.move_caret(Motion::Down, true);
    assert_eq!(editor.table_selection_bounds(), Some((1..=2, 0..=2)));

    // Enter while multi-cell selection is active exits the table below.
    editor.enter(false);
    assert!(!editor.has_table_selection());
    assert!(!editor.in_table());
    assert_eq!(editor.markdown(), format!("{doc}\n\n"));

    // Escape dismisses an active table selection without changing the text.
    assert!(editor.undo());
    paint(&mut editor, &mut renderer);
    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x2, y2));
    editor.end_selection();
    assert!(editor.dismiss_table_selection());
    assert!(!editor.has_table_selection());
    assert_eq!(editor.markdown(), doc);
}

#[test]
fn fenced_code_backspace_and_delete_preserve_fences() {
    let doc = "```rust\nlet x = 1;\n```\n";
    let mut editor = MarkdownEditor::new(doc);

    // Backspace at the start of the first code line must not corrupt the opening fence.
    editor.set_selection(Selection::point(char_offset_of(doc, "let x")));
    editor.delete(true);
    assert_eq!(editor.markdown(), doc);

    // Delete at the end of the last code line must not pull up the closing fence.
    editor.set_selection(Selection::point(char_offset_of(doc, "1;") + 2));
    editor.delete(false);
    assert_eq!(editor.markdown(), doc);
}

#[test]
fn prose_selection_delete_cleans_hidden_markers_and_two_stage_select_all() {
    let doc = "hello **bold** world";
    let mut editor = MarkdownEditor::new(doc);
    let from = char_offset_of(doc, "bold");
    editor.set_selection(Selection::new(from, from + 4));
    editor.delete(true);
    assert_eq!(editor.markdown(), "hello  world");

    // Two-stage Ctrl+A inside a table cell selects the cell content first, then full document.
    let table_doc = "Title\n\n| H1 | H2 |\n| --- | --- |\n| cell | next |";
    let mut editor = MarkdownEditor::new(table_doc);
    let at = char_offset_of(table_doc, "cell") + 1;
    editor.set_selection(Selection::point(at));
    editor.select_all();
    assert_eq!(editor.selected_markdown(), "cell");
    editor.select_all();
    assert_eq!(editor.selected_markdown(), table_doc);
}

#[test]
fn table_crlf_and_bom_preserve_bytes_and_drag_back_reverts_to_intra_cell() {
    let mut renderer = offscreen_renderer();
    let doc = "\u{feff}| H1 | H2 |\r\n| --- | --- |\r\n| A1 | B1 |\r\n| A2 | B2 |\r\n";
    let mut editor = MarkdownEditor::new(doc);

    let (x1, y1) = center_of_token(&mut editor, &mut renderer, "A1");
    let (x2, y2) = center_of_token(&mut editor, &mut renderer, "B2");

    // Drag across cells, then drag back into the anchor cell: multi-cell selection clears cleanly.
    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x2, y2));
    assert!(editor.has_table_selection());
    assert!(editor.extend_selection(x1 + 4.0, y1));
    assert!(!editor.has_table_selection());
    assert!(!editor.selected_markdown().contains('|'));
    editor.end_selection();

    // Drag across cells and clear under UTF-8 BOM + CRLF.
    paint(&mut editor, &mut renderer);
    assert!(editor.begin_selection(x1, y1, 1, false));
    assert!(editor.extend_selection(x2, y2));
    editor.end_selection();
    editor.delete(true);
    assert_eq!(
        editor.markdown(),
        "\u{feff}| H1 | H2 |\r\n| --- | --- |\r\n|  |  |\r\n|  |  |\r\n"
    );
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);
}

#[test]
fn smart_paste_url_image_tsv_list_and_plain_escape() {
    // 1. Pasting a URL over selected prose wraps it into a Markdown link.
    let mut editor = MarkdownEditor::new("请点击这里继续");
    let from = char_offset_of("请点击这里继续", "这里");
    editor.set_selection(Selection::new(from, from + 2));
    editor.paste("https://lume.dev/docs");
    assert_eq!(editor.markdown(), "请点击[这里](https://lume.dev/docs)继续");

    // 2. Pasting an image URL with collapsed caret inserts Markdown image syntax.
    let mut editor = MarkdownEditor::new("插图：");
    editor.set_selection(Selection::point(3));
    editor.paste("https://example.com/photo.png");
    assert_eq!(
        editor.markdown(),
        "插图：![](https://example.com/photo.png)"
    );

    // 3. Pasting TSV into prose turns it into a GFM table.
    let mut editor = MarkdownEditor::new("");
    editor.paste("名称\t说明\nRust\t原生引擎");
    assert!(
        editor.markdown().contains("| 名称 | 说明 |"),
        "{:?}",
        editor.markdown()
    );
    assert!(
        editor.markdown().contains("| Rust | 原生引擎 |"),
        "{:?}",
        editor.markdown()
    );

    // 4. Pasting a dedented list onto an empty bullet marker stays at level 1.
    let mut editor = MarkdownEditor::new("- ");
    editor.set_selection(Selection::point(2));
    editor.paste("  - one\n    - nested\n  - two");
    assert_eq!(editor.markdown(), "- one\n  - nested\n- two");

    // 5. Inside a fenced code block, URLs and TSV are NOT rewritten.
    let code_doc = "```rust\n\n```";
    let mut editor = MarkdownEditor::new(code_doc);
    editor.set_selection(Selection::point("```rust\n".chars().count()));
    editor.paste("https://example.com/a.png");
    assert_eq!(editor.markdown(), "```rust\nhttps://example.com/a.png\n```");

    // 6. paste_plain escapes Markdown syntax and bypasses URL/TSV smart rewrites.
    let mut editor = MarkdownEditor::new("");
    editor.paste_plain("# *not* foo_bar https://example.com/a.png");
    assert_eq!(
        editor.markdown(),
        "\\# \\*not\\* foo_bar https://example.com/a.png"
    );
}

#[test]
fn paste_html_converts_fragments_cf_html_and_tables() {
    // 1. Plain HTML fragment converts semantic formatting to Markdown.
    let mut editor = MarkdownEditor::new("");
    assert!(editor.paste_html(
        "<p>Hello <strong>World</strong> and <a href=\"https://lume.dev\">Lume</a></p>",
        Some("Hello World and Lume"),
    ));
    assert_eq!(
        editor.markdown(),
        "Hello **World** and [Lume](https://lume.dev)"
    );

    // 2. Windows CF_HTML header + StartFragment/EndFragment wrapper strips metadata cleanly.
    let cf_html = concat!(
        "Version:0.9\r\n",
        "StartHTML:00000000\r\n",
        "EndHTML:00000000\r\n",
        "<html><body><!--StartFragment--><h2>标题</h2><p><em>斜体</em>内容</p><!--EndFragment--></body></html>",
    );
    let mut editor = MarkdownEditor::new("");
    assert!(editor.paste_html(cf_html, Some("标题\n斜体内容")));
    assert_eq!(editor.markdown(), "## 标题\n\n*斜体*内容");

    // 3. Pasting an HTML table into a Markdown table cell expands the grid cleanly.
    let table_doc = "| H1 | H2 |\n| --- | --- |\n| A1 | B1 |";
    let mut editor = MarkdownEditor::new(table_doc);
    editor.set_selection(Selection::point(char_offset_of(table_doc, "A1")));
    let html_table =
        "<table><tr><td>X1</td><td>Y1</td></tr><tr><td>X2</td><td>Y2</td></tr></table>";
    assert!(editor.paste_html(html_table, None));
    assert_eq!(
        editor.markdown(),
        "| H1 | H2 |\n| --- | --- |\n| X1 | Y1 |\n| X2 | Y2 |"
    );

    // 4. Inside a code block, paste_html falls back directly to plain text.
    let code_doc = "```html\n\n```";
    let mut editor = MarkdownEditor::new(code_doc);
    editor.set_selection(Selection::point("```html\n".chars().count()));
    assert!(editor.paste_html("<strong>raw</strong>", Some("<strong>raw</strong>")));
    assert_eq!(editor.markdown(), "```html\n<strong>raw</strong>\n```");
}

#[test]
fn find_and_replace_options_navigation_decorations_and_atomic_undo() {
    let mut renderer = offscreen_renderer();
    let doc = "\u{feff}Cat catalog CAT 中文 cat\r\n第二行 cat 结束";
    let mut editor = MarkdownEditor::new(doc);

    // Case-insensitive search matches Cat, catalog (substring), CAT, cat, cat = 5 hits.
    assert_eq!(editor.set_search("cat", SearchOptions::default()), 5);
    assert_eq!(editor.search_match_count(), 5);
    assert_eq!(editor.active_search_match(), Some(0));

    // Painting with active search decorations in rich mode succeeds without panicking.
    paint(&mut editor, &mut renderer);

    // Whole-word case-insensitive matches Cat, CAT, cat, cat = 4 hits (excludes catalog).
    assert_eq!(
        editor.set_search(
            "cat",
            SearchOptions {
                case_sensitive: false,
                whole_word: true,
            }
        ),
        4
    );

    // Case-sensitive + whole-word matches only lowercase `cat` = 2 hits.
    assert_eq!(
        editor.set_search(
            "cat",
            SearchOptions {
                case_sensitive: true,
                whole_word: true,
            }
        ),
        2
    );

    // Navigate next / prev with wrap-around.
    let first = editor.find_next().expect("first hit");
    assert_eq!(editor.selected_markdown(), "cat");
    let second = editor.find_next().expect("second hit");
    assert_ne!(first, second);
    let wrapped = editor.find_next().expect("wrapped back to first");
    assert_eq!(wrapped, first);
    let back = editor.find_prev().expect("wrapped backward to second");
    assert_eq!(back, second);

    // Replace current replaces one occurrence and updates match count to 1.
    assert!(editor.replace_current("猫"));
    assert_eq!(editor.search_match_count(), 1);
    assert!(editor.markdown().contains("第二行 猫 结束"));
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);

    // Replace All replaces every occurrence atomically so a single Undo reverts all of them.
    assert_eq!(
        editor.set_search(
            "cat",
            SearchOptions {
                case_sensitive: false,
                whole_word: true,
            }
        ),
        4
    );
    assert_eq!(editor.replace_all("lume"), 4);
    assert_eq!(
        editor.markdown(),
        "\u{feff}lume catalog lume 中文 lume\r\n第二行 lume 结束"
    );
    assert_eq!(editor.search_match_count(), 0);

    // Single undo restores all 4 replacements and original BOM + CRLF bytes.
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);
    assert_eq!(editor.search_match_count(), 4);

    editor.clear_search();
    assert_eq!(editor.search_match_count(), 0);
    assert_eq!(editor.active_search_match(), None);
}

#[test]
fn source_mode_toggle_shares_rope_history_selection_and_edits_cleanly() {
    let mut renderer = offscreen_renderer();
    let doc = "# 标题\r\n\r\n一段 **粗体** 文字\r\n\r\n```rust\r\nlet a = 1;\r\n```";
    let mut editor = MarkdownEditor::new(doc);

    // Edit in Rich mode first.
    let bold_at = char_offset_of(doc, "粗体");
    editor.set_selection(Selection::point(bold_at));
    editor.insert_text("新");
    let after_rich = editor.markdown();
    assert!(after_rich.contains("**新粗体**"));
    assert!(editor.is_dirty());
    let saved_sel = editor.selection();

    // Switch to Source mode: text, selection, dirty state and search are preserved verbatim.
    assert_eq!(editor.toggle_mode(), EditMode::Source);
    assert_eq!(editor.mode(), EditMode::Source);
    assert_eq!(editor.markdown(), after_rich);
    assert_eq!(editor.selection(), saved_sel);
    assert!(editor.is_dirty());
    assert!(!editor.in_table());
    assert!(!editor.inline_format_available());

    // Set search + IME preedit and paint Source mode (verifies syntax highlight + caret + hit-test).
    assert_eq!(editor.set_search("粗体", SearchOptions::default()), 1);
    editor.set_composition("测试".to_owned(), Some(3));
    paint(&mut editor, &mut renderer);
    let caret = editor.caret_rect().expect("source view caret rect");
    assert!(caret.h > 0.0);
    editor.cancel_composition();
    paint(&mut editor, &mut renderer);

    // Hit-test click & double-click in Source mode.
    let rect = editor.caret_rect().expect("caret rect after cancel");
    assert!(editor.begin_selection(rect.x, rect.y + rect.h * 0.5, 1, false));
    editor.end_selection();

    // Vertical & horizontal movement works in Source mode.
    editor.move_caret(Motion::DocumentStart, false);
    assert_eq!(editor.selection(), Selection::point(0));
    editor.move_caret(Motion::Down, false);
    assert!(editor.selection().head > 0);
    editor.move_caret(Motion::LineStart, false);

    // Source mode paste stays raw (does not turn URL into image syntax).
    editor.move_caret(Motion::DocumentEnd, false);
    editor.enter(false);
    editor.paste("https://example.com/raw.png");
    assert!(
        editor
            .markdown()
            .ends_with("\r\nhttps://example.com/raw.png")
    );

    // Source mode Ctrl+B wraps/unwraps selection cleanly.
    let raw_start = char_offset_of(&editor.markdown(), "raw.png");
    editor.set_selection(Selection::new(raw_start, raw_start + 7));
    assert!(editor.format(InlineFormat::Bold));
    assert!(editor.markdown().contains("**raw.png**"));
    assert!(editor.format(InlineFormat::Bold));
    assert!(!editor.markdown().contains("**raw.png**"));

    // Source mode Tab / Shift+Tab indents and outdents lines cleanly.
    editor.move_caret(Motion::LineStart, false);
    assert!(editor.tab(false));
    assert!(
        editor
            .markdown()
            .contains("\r\n    https://example.com/raw.png")
    );
    assert!(editor.tab(true));
    assert!(
        !editor
            .markdown()
            .contains("\r\n    https://example.com/raw.png")
    );

    // Source mode copy always returns plain Markdown without HTML.
    editor.select_all();
    let (copied, html) = editor.copy_payload(false).expect("source copy");
    assert!(html.is_none());
    assert_eq!(copied, editor.markdown());

    // Switch back to Rich mode and undo all the way back across the mode boundary!
    assert_eq!(editor.toggle_mode(), EditMode::Rich);
    paint(&mut editor, &mut renderer);
    while editor.undo() {}
    assert_eq!(editor.markdown(), doc);
    assert!(!editor.is_dirty());
}

#[test]
fn object_image_select_resize_align_edit_and_delete() {
    let mut renderer = offscreen_renderer();
    let doc = "前文\n\n![封面](cover.png)\n\n后文";
    let mut editor = MarkdownEditor::new(doc);
    let rgba = vec![200u8; 200 * 100 * 4];
    editor.set_image(
        "cover.png",
        Some(MarkdownImage::from_rgba(200, 100, rgba).expect("valid rgba")),
    );
    paint(&mut editor, &mut renderer);

    // Find the rendered image via scan across the centered column.
    let mut hit = None;
    for step in 0..40 {
        let y = 40.0 + step as f32 * 10.0;
        if let Some(found) = editor.image_at(VIEWPORT.w * 0.5, y) {
            hit = Some(found);
            break;
        }
    }
    let hit = hit.expect("rendered image should be hit-testable");
    assert_eq!(hit.path, "cover.png");
    assert!((hit.rect.x + hit.rect.w * 0.5 - VIEWPORT.w * 0.5).abs() <= 1.0);
    assert!(
        editor
            .select_image_at(hit.rect.x + 10.0, hit.rect.y + 10.0)
            .is_some()
    );
    paint(&mut editor, &mut renderer);
    assert!(editor.selected_image().is_some());

    // Resize to 50%.
    assert!(editor.resize_image(
        hit.source_byte,
        hit.block_end,
        Some(ImageWidth::Percent(50))
    ));
    assert!(
        editor
            .markdown()
            .contains("<img src=\"cover.png\" alt=\"封面\" width=\"50%\">"),
        "{:?}",
        editor.markdown()
    );

    paint(&mut editor, &mut renderer);
    let resized = editor.selected_image().unwrap().rect;
    assert!(
        (resized.x + resized.w * 0.5 - VIEWPORT.w * 0.5).abs() <= 1.0,
        "{resized:?}"
    );

    // Align center wraps in `<p align="center">...</p>` while preserving width.
    let sel = editor
        .selected_image_info()
        .expect("image remains selected");
    assert_eq!(sel.width, Some(ImageWidth::Percent(50)));
    assert!(editor.align_image(sel.source_byte, sel.block_end, ImageAlign::Center));
    assert!(
        editor
            .markdown()
            .contains("<p align=\"center\"><img src=\"cover.png\" alt=\"封面\" width=\"50%\"></p>"),
        "{:?}",
        editor.markdown()
    );

    // Update alt, src and title preserves width and `<p align="center">` wrapper.
    let sel = editor.selected_image_info().expect("selected after align");
    assert_eq!(sel.align, ImageAlign::Center);
    assert!(editor.update_image(
        sel.source_byte,
        sel.block_end,
        "新说明",
        "next.png",
        "标题提示",
    ));
    let updated = editor.markdown();
    assert!(updated.contains("src=\"next.png\""), "{updated:?}");
    assert!(updated.contains("alt=\"新说明\""), "{updated:?}");
    assert!(updated.contains("title=\"标题提示\""), "{updated:?}");
    assert!(updated.contains("width=\"50%\""), "{updated:?}");
    assert!(updated.contains("<p align=\"center\">"), "{updated:?}");

    // Reset size and alignment simplifies cleanly back to Markdown image syntax.
    let sel = editor.selected_image_info().expect("selected after update");
    assert!(editor.resize_image(sel.source_byte, sel.block_end, None));
    let sel = editor
        .selected_image_info()
        .expect("selected after size reset");
    assert!(editor.align_image(sel.source_byte, sel.block_end, ImageAlign::None));
    assert_eq!(
        editor.markdown(),
        "前文\n\n![新说明](next.png \"标题提示\")\n\n后文"
    );

    // Delete via Backspace when image is selected removes the image cleanly.
    editor.delete(true);
    assert!(!editor.markdown().contains("next.png"));
    assert!(editor.undo());
    assert!(editor.markdown().contains("next.png"));
}

#[test]
fn object_link_inspect_update_title_and_unlink() {
    let doc = "访问 [Lume](https://lume.dev) 获取文档。";
    let mut editor = MarkdownEditor::new(doc);
    let inside = char_offset_of(doc, "Lume") + 1;
    editor.set_selection(Selection::point(inside));

    let info = editor.link_info_at_caret().expect("caret inside link");
    assert_eq!(info.text, "Lume");
    assert_eq!(info.url, "https://lume.dev");
    assert_eq!(info.title, "");

    assert!(editor.update_link(info.range, "Lume 官网", "https://lume.dev/docs", "使用指南",));
    assert_eq!(
        editor.markdown(),
        "访问 [Lume 官网](https://lume.dev/docs \"使用指南\") 获取文档。"
    );

    let updated = char_offset_of(&editor.markdown(), "官网");
    editor.set_selection(Selection::point(updated));
    let info2 = editor.link_info_at_caret().expect("updated link info");
    assert_eq!(info2.title, "使用指南");

    assert!(editor.remove_link(info2.range));
    assert_eq!(editor.markdown(), "访问 Lume 官网 获取文档。");
    assert!(editor.undo());
    assert_eq!(
        editor.markdown(),
        "访问 [Lume 官网](https://lume.dev/docs \"使用指南\") 获取文档。"
    );
}

#[test]
fn object_code_block_language_and_callout_switcher() {
    let mut renderer = offscreen_renderer();
    let doc = "> [!NOTE]\n> 一条提示\n\n```rust\nfn main() {}\n```\n";
    let mut editor = MarkdownEditor::new(doc);
    paint(&mut editor, &mut renderer);

    // Find Callout badge and confirm `link_at` does not leak internal callout URL.
    let mut callout = None;
    for step in 0..30 {
        let y = 20.0 + step as f32 * 6.0;
        if let Some(hit) = editor.callout_badge_at(110.0, y) {
            assert!(editor.link_at(110.0, y).is_none());
            callout = Some(hit);
            break;
        }
    }
    let callout = callout.expect("callout badge should be hit-testable");
    assert_eq!(callout.alert, Alert::Note);
    assert!(editor.set_callout_kind(callout.hint_byte, Some(Alert::Warning)));
    assert!(editor.markdown().starts_with("> [!WARNING]\n"));
    assert!(editor.set_callout_kind(callout.hint_byte, None));
    assert!(editor.markdown().starts_with("> 一条提示\n"));
    assert!(editor.undo());
    assert!(editor.undo());
    assert_eq!(editor.markdown(), doc);

    // Find Code block and switch language via `set_code_language`.
    paint(&mut editor, &mut renderer);
    let mut code = None;
    for step in 0..40 {
        let y = 90.0 + step as f32 * 8.0;
        if let Some(hit) = editor.code_block_at(180.0, y) {
            code = Some(hit);
            break;
        }
    }
    let code = code.expect("code block should be hit-testable");
    assert_eq!(code.lang, "rust");
    assert_eq!(code.text.trim(), "fn main() {}");
    let fence_byte = code.fence_byte.expect("fenced code block has fence_byte");
    assert!(editor.set_code_language(fence_byte, "python"));
    assert!(editor.markdown().contains("```python\nfn main() {}\n```"));
}

#[test]
fn object_math_footnote_and_html_inplace_source_entry() {
    let doc = "行内 $a^2+b^2$ 与引用[^n1]\n\n$$\nE = mc^2\n$$\n\n<div class=\"box\">HTML 文本</div>\n\n[^n1]: 脚注正文\n";
    let mut editor = MarkdownEditor::new(doc);

    // Inline math inspection & preview string.
    editor.set_selection(Selection::point(char_offset_of(doc, "a^2")));
    assert_eq!(editor.inline_math_at_caret().as_deref(), Some("a^2+b^2"));
    let inline_obj = editor.source_object_at_caret().expect("inline math object");
    assert_eq!(inline_obj.kind, ObjectKind::InlineMath);

    // Footnote reference jumps directly to footnote definition.
    editor.set_selection(Selection::point(char_offset_of(doc, "[^n1]")));
    let fn_ref = editor
        .source_object_at_caret()
        .expect("footnote ref object");
    assert_eq!(fn_ref.kind, ObjectKind::FootnoteRef);
    assert!(editor.focus_source_object(&fn_ref));
    assert_eq!(
        editor.selection().head,
        char_offset_of(doc, "脚注正文"),
        "focusing footnote ref should jump to definition body"
    );

    // Block math source entry lands on formula body line.
    editor.set_selection(Selection::point(char_offset_of(doc, "$$")));
    let math_obj = editor.source_object_at_caret().expect("math block object");
    assert_eq!(math_obj.kind, ObjectKind::MathBlock);
    assert!(editor.focus_source_object(&math_obj));
    assert_eq!(editor.selection().head, char_offset_of(doc, "E = mc^2"));

    // HTML block source entry lands inside HTML block.
    editor.set_selection(Selection::point(char_offset_of(doc, "HTML 文本")));
    let html_obj = editor.source_object_at_caret().expect("html block object");
    assert_eq!(html_obj.kind, ObjectKind::HtmlBlock);
    assert!(editor.focus_source_object(&html_obj));
    assert_eq!(editor.selection().head, char_offset_of(doc, "<div"));
}

#[test]
fn m4_input_rules_fence_rule_and_table_header_two_step_undo() {
    // 1. Typing third backtick auto-closes fence with two-step undo (preserving CRLF).
    let mut editor = MarkdownEditor::new("前文\r\n\r\n``");
    editor.move_caret(Motion::DocumentEnd, false);
    editor.insert_text("`");
    assert_eq!(editor.markdown(), "前文\r\n\r\n```\r\n```");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), "前文\r\n\r\n```");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), "前文\r\n\r\n``");

    // 2. Typing `| 列1 | 列2 |` + Enter generates delimiter and body row with two-step undo.
    let mut editor = MarkdownEditor::new("| 名称 | 备注 |");
    editor.move_caret(Motion::DocumentEnd, false);
    editor.enter(false);
    assert_eq!(editor.markdown(), "| 名称 | 备注 |\n| --- | --- |\n|  |  |");
    editor.insert_text("条目");
    assert!(editor.markdown().contains("| 条目 |  |"));
    assert!(editor.undo());
    assert_eq!(editor.markdown(), "| 名称 | 备注 |\n| --- | --- |\n|  |  |");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), "| 名称 | 备注 |\n");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), "| 名称 | 备注 |");

    // 3. Typing `---` + Enter adds blank paragraph separator below rule with two-step undo.
    let mut editor = MarkdownEditor::new("---");
    editor.move_caret(Motion::DocumentEnd, false);
    editor.enter(false);
    assert_eq!(editor.markdown(), "---\n\n");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), "---\n");
    assert!(editor.undo());
    assert_eq!(editor.markdown(), "---");
}

#[test]
fn m4_highlight_format_and_active_inline_formats() {
    let doc = "普通 **粗体** *斜体* ~~删除~~ ==高亮== `代码` [链接](https://lume.dev)";
    let mut editor = MarkdownEditor::new(doc);

    let select_word = |ed: &mut MarkdownEditor, word: &str| {
        let src = ed.markdown();
        let start = char_offset_of(&src, word);
        ed.set_selection(Selection::new(start, start + word.chars().count()));
    };

    select_word(&mut editor, "普通");
    assert!(!editor.active_inline_formats().highlight);
    assert!(editor.format(InlineFormat::Highlight));
    assert!(editor.markdown().starts_with("==普通=="));
    assert!(editor.active_inline_formats().highlight);
    assert!(editor.format(InlineFormat::Highlight));
    assert!(editor.markdown().starts_with("普通 "));

    select_word(&mut editor, "粗体");
    assert!(editor.active_inline_formats().bold);
    select_word(&mut editor, "斜体");
    assert!(editor.active_inline_formats().italic);
    select_word(&mut editor, "删除");
    assert!(editor.active_inline_formats().strike);
    select_word(&mut editor, "高亮");
    assert!(editor.active_inline_formats().highlight);
    select_word(&mut editor, "代码");
    assert!(editor.active_inline_formats().code);
    select_word(&mut editor, "链接");
    assert!(editor.active_inline_formats().link);

    // Highlight toggle also works cleanly in Source mode.
    editor.set_mode(EditMode::Source);
    select_word(&mut editor, "普通");
    assert!(editor.format(InlineFormat::Highlight));
    assert!(editor.markdown().starts_with("==普通=="));
}

#[test]
fn m4_click_below_body_and_down_appends_paragraph() {
    let mut renderer = offscreen_renderer();
    let doc = "```rust\nlet x = 1;\n```";
    let mut editor = MarkdownEditor::new(doc);
    paint(&mut editor, &mut renderer);

    // Click strictly below the rendered code block opens a new editable paragraph below.
    editor.begin_selection(200.0, 520.0, 1, false);
    assert_eq!(editor.markdown(), "```rust\nlet x = 1;\n```\n\n");
    editor.insert_text("新段落");
    assert_eq!(editor.markdown(), "```rust\nlet x = 1;\n```\n\n新段落");

    // Pressing Down at the end of a non-prose block (CRLF) also appends a new paragraph.
    let mut editor_crlf = MarkdownEditor::new("```rust\r\nlet y = 2;\r\n```");
    paint(&mut editor_crlf, &mut renderer);
    editor_crlf.move_caret(Motion::DocumentEnd, false);
    editor_crlf.move_caret(Motion::Down, false);
    assert_eq!(
        editor_crlf.markdown(),
        "```rust\r\nlet y = 2;\r\n```\r\n\r\n"
    );
}

#[test]
fn m4_wide_table_hscroll_and_col_width_resize() {
    let mut renderer = offscreen_renderer();
    let doc = concat!(
        "| 第一列超宽标题 | 第二列超宽标题 | 第三列超宽标题 | 第四列超宽标题 | 第五列超宽标题 | 第六列超宽标题 | 第七列超宽标题 |\n",
        "| --- | --- | --- | --- | --- | --- | --- |\n",
        "| 长文本单元格内容一 | 长文本单元格内容二 | 长文本单元格内容三 | 长文本单元格内容四 | 长文本单元格内容五 | 长文本单元格内容六 | 长文本单元格内容七 |\n",
    );
    let mut editor = MarkdownEditor::new(doc);
    paint(&mut editor, &mut renderer);

    // Wide table exposes a horizontal scrollbar and supports horizontal scroll.
    let mut found_bar = None;
    for step in 0..40 {
        let y = 30.0 + step as f32 * 8.0;
        if let Some(bar) = editor.table_bar_at(200.0, y) {
            found_bar = Some(bar);
            break;
        }
    }
    let bar = found_bar.expect("wide table should expose a horizontal scrollbar");
    assert!(bar.content > bar.track.w);
    assert!(editor.scroll_table_at(bar.track.x + 40.0, bar.track.y + 30.0, -80.0));
    paint(&mut editor, &mut renderer);

    // Table column border hit-test and live column width resize + reset.
    let mut border_pt = None;
    'scan: for row_step in 0..16 {
        let y = bar.track.y + 18.0 + row_step as f32 * 5.0;
        for col_step in 0..160 {
            let x = 20.0 + col_step as f32 * 4.0;
            if let Some((block, col)) = editor.table_col_border_at(x, y) {
                border_pt = Some((x, y, block, col));
                break 'scan;
            }
        }
    }
    let (bx, by, block, col) = border_pt.expect("table column border should be hit-testable");
    let before_widths = editor.table_col_widths(block).expect("table widths");
    let mut drag = editor
        .start_table_col_resize(bx, by)
        .expect("start col resize");
    assert!(drag.update(bx + 60.0));
    editor.set_table_col_widths(block, drag.widths.clone());
    paint(&mut editor, &mut renderer);
    let after_widths = editor.table_col_widths(block).expect("resized widths");
    assert!(
        after_widths[col] > before_widths[col] + 40.0,
        "column {col} should widen from {} to {}",
        before_widths[col],
        after_widths[col]
    );
    assert!(editor.reset_table_col_widths(block));
    paint(&mut editor, &mut renderer);
    let reset_widths = editor.table_col_widths(block).expect("reset widths");
    assert!((reset_widths[col] - before_widths[col]).abs() < 2.0);
}

#[test]
fn m4_yaml_frontmatter_property_panel_and_edits() {
    let mut renderer = offscreen_renderer();
    let doc = "\u{feff}---\r\ntitle: 测试文档\r\ndraft: true\r\ntags: [\"rust\", \"lume\"]\r\n---\r\n\r\n# 正文标题\r\n";
    let mut editor = MarkdownEditor::new(doc);
    assert_eq!(editor.property_fields().len(), 3);
    paint(&mut editor, &mut renderer);

    // Property panel exposes interactive controls (`Toggle`, `Add`, `Row(...)`).
    let mut found_toggle = false;
    let mut found_add = false;
    for y_step in 0..60 {
        let y = 16.0 + y_step as f32 * 6.0;
        for x_step in 0..60 {
            let x = 70.0 + x_step as f32 * 10.0;
            match editor.property_control_at(x, y) {
                Some(PropertyControl::Toggle) => found_toggle = true,
                Some(PropertyControl::Add) => found_add = true,
                _ => {}
            }
        }
    }
    assert!(found_toggle, "property panel toggle should be hit-testable");
    assert!(
        found_add,
        "property panel add button should be hit-testable"
    );

    // Toggle collapse/expand and YAML preview mode cleanly.
    assert!(editor.properties_open());
    assert!(!editor.toggle_properties_open());
    paint(&mut editor, &mut renderer);
    assert!(editor.toggle_properties_open());
    editor.set_properties_source_mode(true);
    paint(&mut editor, &mut renderer);
    editor.set_properties_source_mode(false);

    // Edit boolean, scalar, list, add, rename, and delete with full undo preservation of BOM + CRLF.
    assert!(editor.toggle_property_bool("draft"));
    assert!(editor.markdown().contains("draft: false\r\n"));
    assert!(editor.set_property("title", PropertyKind::Text, "更新标题"));
    assert!(editor.markdown().contains("title: \"更新标题\"\r\n"));
    assert!(editor.set_property("author", PropertyKind::Text, "Lume"));
    assert!(editor.markdown().contains("\"author\": \"Lume\"\r\n"));
    assert!(editor.add_property_list_item("tags", "native"));
    assert!(editor.markdown().contains("\"native\""));
    assert!(editor.remove_property_list_item("tags", 0));
    assert!(!editor.markdown().contains("\"rust\""));
    assert!(editor.rename_property("author", "creator"));
    assert!(editor.markdown().contains("\"creator\": \"Lume\"\r\n"));
    assert!(editor.delete_property("creator"));
    assert!(!editor.markdown().contains("creator"));

    while editor.undo() {}
    assert_eq!(editor.markdown(), doc);
}

#[test]
fn m5_document_stats_and_heading_outline_navigation() {
    let mut renderer = offscreen_renderer();
    let doc = "# 总览\n\n这里有 Hello world 测试。\n\n## 第一节\n\n内容一\n\n### 子标题\n\n## 第一节\n\n重复标题内容\n";
    let mut editor = MarkdownEditor::new(doc);
    paint(&mut editor, &mut renderer);

    let stats = editor.stats();
    assert!(
        stats.words >= 12,
        "word count should include CJK and Latin words: {stats:?}"
    );
    assert_eq!(stats.chars, doc.chars().count());
    assert_eq!(stats.caret_line, 1);
    assert_eq!(stats.caret_col, 1);

    editor.set_selection(Selection::point(char_offset_of(doc, "world")));
    let moved = editor.stats();
    assert_eq!(moved.caret_line, 3);
    assert!(moved.caret_col > 1);

    let headings = editor.headings();
    assert_eq!(headings.len(), 4);
    assert_eq!((headings[0].level, headings[0].text.as_str()), (1, "总览"));
    assert_eq!(
        (headings[1].level, headings[1].text.as_str()),
        (2, "第一节")
    );
    assert_eq!(
        (headings[2].level, headings[2].text.as_str()),
        (3, "子标题")
    );
    assert_eq!(
        (headings[3].level, headings[3].text.as_str()),
        (2, "第一节")
    );
    assert_ne!(
        headings[1].anchor, headings[3].anchor,
        "duplicate headings should produce unique anchors"
    );
    let y0 = editor
        .heading_scroll(&headings[0])
        .expect("live heading scroll should resolve");
    let y1 = editor
        .heading_scroll(&headings[1])
        .expect("first duplicate heading scroll");
    let y2 = editor
        .heading_scroll(&headings[2])
        .expect("sub heading scroll");
    let y3 = editor
        .heading_scroll(&headings[3])
        .expect("second duplicate heading scroll");
    assert!(y0 < y1 && y1 < y2 && y2 < y3, "{y0} < {y1} < {y2} < {y3}");
    assert_eq!(headings[1].char_offset, char_offset_of(doc, "## 第一节"));
}

#[test]
fn m5_backend_atomic_save_stamp_and_dir_listing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file_path = dir.path().join("note.md");
    let sub_dir = dir.path().join("docs");
    lume_backend::fs::create_dir(&sub_dir).expect("create sub dir");

    let doc = "\u{feff}# 原子保存测试\r\n\r\n正文内容\r\n";
    let editor = MarkdownEditor::new(doc);
    let options = lume_backend::fs::SaveOptions {
        in_memory: true,
        ..Default::default()
    };
    let meta1 = lume_backend::fs::save(&file_path, &options, |w| editor.write_markdown(w))
        .expect("atomic save succeeds");
    let persisted = lume_backend::fs::read_to_string(&file_path).expect("read back");
    assert_eq!(persisted, doc);

    // Modifying the file externally changes the file stamp cleanly.
    lume_backend::fs::save(&file_path, &options, |w| {
        w.write_all(b"# changed externally\n")
    })
    .expect("second save succeeds");
    let meta2 = lume_backend::fs::metadata(&file_path).expect("metadata");
    assert_ne!((meta1.len, meta1.modified), (meta2.len, meta2.modified));

    // Directory listing via lume-backend discovers both the file and subdirectory.
    let mut names: Vec<String> = lume_backend::fs::read_dir(dir.path())
        .expect("read_dir")
        .flatten()
        .map(|e| e.name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["docs", "note.md"]);
}

#[test]
fn m5_cpui_shell_layout_and_hit_testing() {
    use lume_cpui::{TextBasis, box_, hstack, render, spacer, text};
    use lume_markdown_renderer::FontKind;

    let mut renderer = offscreen_renderer();
    let mut hits = lume_cpui::HitMap::new();
    renderer.draw(|frame| {
        let m = frame.metrics(FontKind::Ui, 12.0);
        let basis = TextBasis {
            ui_size: 12.0,
            x_height: m.x_height,
            cap_height: m.cap_height,
        };
        let bar = hstack()
            .w_full()
            .h_full()
            .px(8.0)
            .gap(8.0)
            .items_center()
            .child(
                box_()
                    .h(22.0)
                    .px(8.0)
                    .items_center()
                    .justify_center()
                    .hit("sidebar")
                    .child(text("侧栏").text_size(12.0).color(Color::hex(0x222222))),
            )
            .child(spacer())
            .child(
                box_()
                    .h(22.0)
                    .px(8.0)
                    .items_center()
                    .justify_center()
                    .hit("mode")
                    .child(text("源码").text_size(12.0).color(Color::hex(0x222222))),
            );
        hits = render(frame, basis, Rect::new(0.0, 612.0, 840.0, 28.0), bar);
    });
    let sb = hits.rect_of(&"sidebar").expect("sidebar button laid out");
    let md = hits.rect_of(&"mode").expect("mode button laid out");
    assert_eq!(hits.at(sb.x + 4.0, sb.y + 4.0), Some(&"sidebar"));
    assert_eq!(hits.at(md.x + 4.0, md.y + 4.0), Some(&"mode"));
    assert!(md.x > sb.right(), "spacer pushes mode pill to right edge");
}

#[test]
fn recovered_draft_preserves_bom_mixed_line_endings_and_undo() {
    let disk = "\u{feff}# Heading\r\n\r\nFirst\nSecond\r\n";
    let draft = "\u{feff}# Heading\r\n\r\nFirst\nSecond\r\n\u{4e2d}\u{6587}\rThird\n";
    let mut editor = MarkdownEditor::from_draft(disk, draft);

    let assert_written = |editor: &MarkdownEditor, expected: &str| {
        let mut bytes = Vec::new();
        editor.write_markdown(&mut bytes).unwrap();
        assert_eq!(bytes, expected.as_bytes());
    };

    assert_written(&editor, draft);
    assert!(editor.is_dirty());
    assert_eq!(editor.selection(), Selection::point(0));
    assert!(editor.undo());
    assert_written(&editor, disk);
    assert!(!editor.is_dirty());
    assert!(editor.redo());
    assert_written(&editor, draft);
    assert!(editor.is_dirty());

    editor.mark_saved();
    assert!(!editor.is_dirty());
    assert!(editor.undo());
    assert!(editor.is_dirty());
    assert!(editor.redo());
    assert!(!editor.is_dirty());
}

#[test]
fn recovered_draft_tracks_bom_and_inserted_line_endings_in_history() {
    let disk = "First\nSecond\n";
    let draft = "\u{feff}First\r\nSecond\r\n";
    let mut editor = MarkdownEditor::from_draft(disk, draft);
    assert_eq!(
        editor.line_ending(),
        lume_markdown_renderer::LineEnding::CrLf
    );
    assert_eq!(editor.markdown().as_bytes(), draft.as_bytes());

    assert!(editor.undo());
    assert_eq!(editor.line_ending(), lume_markdown_renderer::LineEnding::Lf);
    assert_eq!(editor.markdown().as_bytes(), disk.as_bytes());

    assert!(editor.redo());
    editor.set_mode(EditMode::Source);
    editor.move_caret(Motion::DocumentEnd, false);
    editor.enter(false);
    assert_eq!(
        editor.markdown().as_bytes(),
        format!("{draft}\r\n").as_bytes()
    );
    assert!(editor.undo());
    assert!(editor.undo());
    assert_eq!(editor.markdown().as_bytes(), disk.as_bytes());
}

#[test]
fn bom_only_and_untitled_drafts_are_lossless_and_undoable() {
    let mixed = "# Heading\n\nFirst\r\nSecond\r";
    let with_bom = format!("\u{feff}{mixed}");
    for (disk, draft) in [
        (mixed, with_bom.as_str()),
        (with_bom.as_str(), mixed),
        ("", with_bom.as_str()),
        ("", "\u{feff}"),
    ] {
        let mut editor = MarkdownEditor::from_draft(disk, draft);
        assert_eq!(editor.markdown().as_bytes(), draft.as_bytes());
        assert!(editor.is_dirty());
        assert!(editor.undo());
        assert_eq!(editor.markdown().as_bytes(), disk.as_bytes());
        assert!(!editor.is_dirty());
        assert!(editor.redo());
        assert_eq!(editor.markdown().as_bytes(), draft.as_bytes());
    }

    let mut unchanged = MarkdownEditor::from_draft(&with_bom, &with_bom);
    assert!(!unchanged.is_dirty());
    assert!(!unchanged.undo());
}

#[test]
fn live_lume_layout_matches_reopen_through_zoom_theme_and_undo() {
    use lume_markdown_renderer::MarkdownStyle;
    let mut renderer = offscreen_renderer();
    for eol in ["\n", "\r\n"] {
        let source = "\u{feff}# 写作 Á\n\n> 引用\n\n| 标题 | 值 |\n| --- | --- |\n| 内容 | 42 |\n\n- [x] 完成\n".replace('\n', eol);
        let mut editor = MarkdownEditor::new(&source);
        for style in [
            MarkdownStyle::lume_light(),
            MarkdownStyle::lume_dark().with_writing_size(24.0),
        ] {
            editor.set_style(style);
            for token in ["写作", "引用", "标题", "内容", "完成"] {
                center_of_token(&mut editor, &mut renderer, token);
                editor.insert_text("新");
                paint(&mut editor, &mut renderer);
                let changed = editor.markdown();
                assert_eq!(changed, source.replacen(token, &format!("新{token}"), 1));
                let mut reopened = MarkdownEditor::new(&changed);
                reopened.set_style(style);
                reopened.set_selection(editor.selection());
                paint(&mut reopened, &mut renderer);
                assert_eq!(
                    editor.caret_rect().unwrap(),
                    reopened.caret_rect().unwrap(),
                    "{token}"
                );
                assert!(editor.undo());
                assert_eq!(editor.markdown(), source);
                assert!(editor.redo());
                assert_eq!(editor.markdown(), changed);
                assert!(editor.undo());
            }
        }
    }
}

#[test]
fn chinese_preedit_replaces_selection_only_on_commit_in_both_views() {
    use lume_markdown_renderer::EditMode;
    let mut renderer = offscreen_renderer();
    for mode in [EditMode::Rich, EditMode::Source] {
        for selection in [Selection::new(1, 3), Selection::new(3, 1)] {
            let source = "甲旧文乙\r\n";
            let mut editor = MarkdownEditor::new(source);
            editor.set_mode(mode);
            editor.set_selection(selection);
            let revision = editor.revision();
            for (text, offset) in [("zhong", 5), ("中wen", 1), ("中文", 99)] {
                editor.set_composition(text.into(), Some(offset));
                paint(&mut editor, &mut renderer);
                assert!(editor.caret_rect().is_some());
                assert_eq!(editor.selection(), selection);
                assert_eq!(editor.revision(), revision);
                assert_eq!(editor.markdown(), source);
                assert!(!editor.is_dirty());
            }
            editor.cancel_composition();
            assert!(!editor.is_composing());
            assert!(!editor.undo());
            editor.set_composition("zhongwen".into(), Some(8));
            editor.set_composition(String::new(), None);
            editor.commit_composition("中文");
            assert_eq!(editor.markdown(), "甲中文乙\r\n");
            assert!(editor.undo());
            assert_eq!(editor.markdown(), source);
            assert_eq!(editor.selection(), selection);
            assert!(!editor.undo());
            assert!(editor.redo());
            assert_eq!(editor.markdown(), "甲中文乙\r\n");
        }
    }
}

#[test]
fn rich_search_highlight_uses_visible_matches_and_tracks_active_result() {
    let mut renderer = offscreen_renderer();
    let mut document = "甲 **目标** 乙\n\n".to_owned();
    for i in 0..32 {
        document.push_str(&format!("填充段落 {i}\n\n"));
    }
    document.push_str("丙 *目标* 丁\n");
    let mut editor = MarkdownEditor::new(&document);
    let mut pixels_at = |editor: &mut MarkdownEditor, scroll| {
        renderer.draw(|frame| {
            editor.paint(frame, VIEWPORT, scroll, false);
        });
        renderer.image().unwrap().pixels.clone()
    };

    let top_without = pixels_at(&mut editor, 0.0);
    let end_without = pixels_at(&mut editor, f32::MAX);
    assert_eq!(editor.set_search("目标", SearchOptions::default()), 2);
    assert_eq!(editor.active_search_match(), Some(0));
    let top_active = pixels_at(&mut editor, 0.0);
    let end_inactive = pixels_at(&mut editor, f32::MAX);
    assert!(
        top_active != top_without,
        "the bold match should be painted"
    );
    assert!(
        end_inactive != end_without,
        "the italic match should be painted after scrolling"
    );

    editor.find_prev().unwrap();
    assert_eq!(editor.active_search_match(), Some(1));
    editor.set_selection(Selection::point(0));
    let top_inactive = pixels_at(&mut editor, 0.0);
    let end_active = pixels_at(&mut editor, f32::MAX);
    assert!(top_active != top_inactive);
    assert!(end_active != end_inactive);

    editor.clear_search();
    assert!(pixels_at(&mut editor, 0.0) == top_without);
    assert!(pixels_at(&mut editor, f32::MAX) == end_without);

    assert_eq!(
        editor.set_search("甲 **目标** 乙", SearchOptions::default()),
        1
    );
    let across_formats = pixels_at(&mut editor, 0.0);
    let touched = |pixels: &[u32]| {
        pixels
            .iter()
            .zip(&top_without)
            .filter(|(a, b)| a != b)
            .count()
    };
    assert!(touched(&across_formats) > touched(&top_active));
    assert_eq!(editor.markdown(), document);
}

#[test]
fn native_search_stays_current_while_editing_and_replaces_in_document_order() {
    use lume_markdown_renderer::SearchOptions;
    for mode in [EditMode::Rich, EditMode::Source] {
        for eol in ["\n", "\r\n"] {
            let source = format!("\u{feff}前 cat{eol}{eol}中 CAT{eol}{eol}后 cat{eol}");
            let options = SearchOptions::default();
            let mut editor = MarkdownEditor::new(&source);
            editor.set_mode(mode);
            assert_eq!(editor.set_search("cat", options), 3);
            editor.move_caret(Motion::DocumentEnd, false);
            let tail = editor.selection().head;
            editor.insert_text("猫 cat");
            assert_eq!(editor.search_match_count(), 4);
            assert_eq!(editor.search_matches()[3].chars.start, tail + 2);

            editor.find_prev();
            editor.find_prev();
            assert_eq!(editor.active_search_match(), Some(2));
            assert!(editor.replace_current("中文"));
            assert_eq!(
                editor.active_search_match(),
                Some(2),
                "advance to the last hit"
            );
            assert!(editor.replace_current("中文"));
            assert_eq!(
                editor.active_search_match(),
                Some(0),
                "wrap after the last hit"
            );

            let before = editor.markdown();
            assert_eq!(editor.replace_all("猫"), 2);
            let after = editor.markdown();
            assert_eq!(
                after,
                format!("\u{feff}前 猫{eol}{eol}中 猫{eol}{eol}后 中文{eol}猫 中文")
            );
            assert!(editor.undo());
            assert_eq!(editor.markdown(), before);
            assert_eq!(editor.search_match_count(), 2);
            assert!(editor.redo());
            assert_eq!(editor.markdown(), after);
            assert_eq!(editor.search_match_count(), 0);
        }
    }
}

#[test]
fn object_actions_follow_rendered_markdown_and_skip_code_examples() {
    let doc = r#"# 示例

```text
[^note]: 示例定义
$示例公式$
```

`[^note]` 和 \[^note]。

价格 $5 和 $10。

公式 $x^2$ 与引用[^note]。

[^note]: 实际脚注
"#;
    let original = format!("\u{feff}{}", doc.replace('\n', "\r\n"));
    let body = original.strip_prefix('\u{feff}').unwrap();
    let mut editor = MarkdownEditor::new(&original);
    for needle in [
        "示例定义",
        "示例公式",
        "`[^note]` 和",
        "\\[^note]",
        "$5 和 $10",
    ] {
        let offset = if needle == "`[^note]` 和" { 2 } else { 1 };
        editor.set_selection(Selection::point(char_offset_of(body, needle) + offset));
        assert!(editor.source_object_at_caret().is_none(), "{needle}");
        assert!(editor.inline_math_at_caret().is_none(), "{needle}");
    }
    editor.set_selection(Selection::point(char_offset_of(body, "x^2")));
    assert_eq!(editor.inline_math_at_caret().as_deref(), Some("x^2"));

    editor.set_selection(Selection::point(char_offset_of(body, "引用[^note]") + 3));
    let reference = editor.source_object_at_caret().unwrap();
    assert_eq!(reference.kind, ObjectKind::FootnoteRef);
    editor.focus_source_object(&reference);
    assert_eq!(editor.selection().head, char_offset_of(body, "实际脚注"));
    editor.insert_text("更新后的");
    assert!(!editor.markdown().contains("更新后的示例定义"));
    assert!(editor.markdown().contains("更新后的实际脚注"));
    assert!(editor.undo());
    assert_eq!(editor.markdown(), original);
}

#[test]
fn cross_block_copy_paste_and_save_are_lossless_after_undo() {
    let body = concat!(
        "# 文档\r\n\r\n",
        "1. 首项\r\n> 引用段落\r\n\r\n",
        "| A | B |\r\n|---|---|\r\n| 甲 | 乙 |\r\n\r\n",
        "2. 尾项\r\n\r\n",
        "```rust\r\nlet unchanged = 1;\r\n```\r\n",
    );
    let original = format!("\u{feff}{body}");
    let mut editor = MarkdownEditor::new(&original);
    let from = char_offset_of(body, "> 引用段落");
    let to = char_offset_of(body, "甲") + 1;
    let selection = Selection::new(to, from);
    editor.set_selection(selection);
    let (markdown, _) = editor.copy_payload(true).unwrap();
    assert!(markdown.contains("> 引用段落"));
    editor.paste("> 替换内容\n1. 插入列表项\n\n| C | D |\n|---|---|\n| 丙");
    let edited = editor.markdown();
    assert!(edited.contains("| 丙 | 乙 |"), "{edited}");
    assert!(edited.contains("let unchanged = 1;\r\n"), "{edited}");
    let blocks = lume_markdown::parse(edited.strip_prefix('\u{feff}').unwrap()).blocks;
    assert!(
        blocks
            .iter()
            .any(|block| matches!(block, lume_markdown::Block::Table(..)))
    );

    let mut renderer = offscreen_renderer();
    paint(&mut editor, &mut renderer);
    assert!(editor.caret_rect().is_some());
    assert!(editor.undo());
    assert_eq!(editor.selection(), selection);
    let mut saved = Vec::new();
    editor.write_markdown(&mut saved).unwrap();
    assert_eq!(saved, original.as_bytes());
    assert!(editor.redo());
    let reopened = MarkdownEditor::new(&editor.markdown());
    assert_eq!(reopened.markdown(), edited);
}

#[test]
fn code_editor_mode_auto_pairs_eol_switch_fold_and_plugin_palette() {
    use lume_markdown_renderer::{LineEnding, MarkdownStyle, SyntaxPalette};

    let mut renderer = offscreen_renderer();
    let src = "\u{feff}export function demo() {\n    const x = 42;\n    return x;\n}\n";
    let mut editor = MarkdownEditor::new(src);
    assert_eq!(
        editor.set_source_language_for_file("theme.ts"),
        "typescript"
    );
    assert_eq!(editor.source_language_name(), "TypeScript");
    editor.set_code_file(true);
    assert!(editor.is_code_file());
    assert_eq!(editor.mode(), EditMode::Source);

    // Paint with built-in dark theme vs custom plugin SyntaxPalette to confirm palette override takes effect.
    editor.set_style(MarkdownStyle::lume_dark());
    paint(&mut editor, &mut renderer);
    let default_pixels = renderer.image().expect("default image").pixels.to_vec();

    let custom_palette = SyntaxPalette {
        text: Color::hex(0xf5f5f7),
        comment: Color::hex(0x6c7986),
        keyword: Color::hex(0xff2d55),
        string: Color::hex(0x34c759),
        number: Color::hex(0xffcc00),
        function: Color::hex(0x00c7be),
        type_name: Color::hex(0x5ac8fa),
        variable: Color::hex(0xaf52de),
        operator: Color::hex(0xff9500),
        block_bg: None,
        header_bg: None,
    };
    editor.set_style(MarkdownStyle::lume_dark().with_syntax_palette(Some(custom_palette)));
    paint(&mut editor, &mut renderer);
    let plugin_pixels = renderer.image().expect("plugin image").pixels.to_vec();
    assert_ne!(
        default_pixels, plugin_pixels,
        "external theme plugin palette should change syntax-highlighted pixels"
    );

    // Code folding: click fold chevron next to line 1 (`export function demo() {`) to collapse lines 2..=4.
    let mut before_fold_h = 0.0;
    renderer.draw(|frame| {
        before_fold_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    let mut folded = false;
    for step in 0..80 {
        let x = 20.0 + step as f32 * 2.0;
        if editor.toggle_fold_at(x, 24.0) {
            folded = true;
            break;
        }
    }
    assert!(
        folded,
        "clicking the line-1 fold chevron should fold the block"
    );
    let mut after_fold_h = 0.0;
    renderer.draw(|frame| {
        after_fold_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    assert!(
        after_fold_h < before_fold_h,
        "folded block should reduce content height ({after_fold_h} vs {before_fold_h})"
    );
    // Moving caret onto folded line 2 auto-unfolds cleanly.
    let inner_pos = char_offset_of(src.strip_prefix('\u{feff}').unwrap(), "const x");
    editor.set_selection(Selection::point(inner_pos));
    let mut restored_h = 0.0;
    renderer.draw(|frame| {
        restored_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    assert!((restored_h - before_fold_h).abs() < 1.0);

    // Auto-closing pairs, closing skip-over, smart Backspace, and smart Enter expansion.
    let mut code = MarkdownEditor::new("");
    code.set_code_file(true);
    code.set_source_language(Some("rust"));
    code.insert_text("{");
    assert_eq!(code.markdown(), "{}");
    assert_eq!(code.selection(), Selection::point(1));
    code.enter(false);
    assert_eq!(code.markdown(), "{\n    \n}");
    assert_eq!(code.selection(), Selection::point(6));
    assert!(code.undo());
    assert_eq!(code.markdown(), "{}");
    code.delete(true);
    assert_eq!(code.markdown(), "");

    code.insert_text("(");
    assert_eq!(code.markdown(), "()");
    code.insert_text(")");
    assert_eq!(code.markdown(), "()");
    assert_eq!(code.selection(), Selection::point(2));

    // Atomic EOL conversion preserving UTF-8 BOM and restoring on single Undo.
    assert_eq!(editor.line_ending(), LineEnding::Lf);
    assert!(editor.set_line_ending(LineEnding::CrLf));
    assert_eq!(editor.line_ending(), LineEnding::CrLf);
    assert!(editor.markdown().starts_with('\u{feff}'));
    assert!(editor.markdown().contains("\r\n"));
    assert!(editor.undo());
    assert_eq!(editor.line_ending(), LineEnding::Lf);
    assert_eq!(editor.markdown(), src);
    assert!(editor.redo());
    assert_eq!(editor.line_ending(), LineEnding::CrLf);
}

#[test]
fn extended_markdown_sub_sup_toc_emoji_completion_and_export() {
    use lume_markdown_renderer::encode_pdf_from_rgba;

    let mut renderer = offscreen_renderer();
    let doc = "# 标题\n\n[toc]\n\n## 公式与化学\n\n水 H~2~O、平方 X^2^、~~删除线~~、脚注[^fn1]、代码 `~raw~`。\n\n[^fn1]: 脚注正文\n";
    let mut editor = MarkdownEditor::new(doc);
    paint(&mut editor, &mut renderer);

    // Styled & unstyled HTML export preserve sub/sup/del/toc cleanly without colliding with strike or footnotes.
    let styled_html = editor.export_html("测试", true);
    assert!(styled_html.contains("<sub>2</sub>"), "{styled_html}");
    assert!(styled_html.contains("<sup>2</sup>"), "{styled_html}");
    assert!(styled_html.contains("<del>删除线</del>"), "{styled_html}");
    assert!(styled_html.contains("<code>~raw~</code>"), "{styled_html}");
    let unstyled_html = editor.export_html("测试", false);
    assert!(!unstyled_html.contains("<style>"));
    assert!(unstyled_html.contains("<sub>2</sub>"));

    // Offscreen rasterization + pure-Rust PDF 1.4 writer succeed cleanly.
    let export_img = editor
        .rasterize_for_export(720.0, 1.0)
        .expect("export rasterize");
    assert!(export_img.width >= 720 && export_img.height >= 120);
    let pdf = encode_pdf_from_rgba(&export_img);
    assert!(pdf.starts_with(b"%PDF-1.4\n"));
    assert!(pdf.ends_with(b"%%EOF\n"));

    // Emoji shortcode prefix detection & atomic completion.
    let mut emoji_doc = MarkdownEditor::new("庆祝 :tad");
    let end = "庆祝 :tad".chars().count();
    emoji_doc.set_selection(Selection::point(end));
    let (colon, query) = emoji_doc
        .emoji_shortcode_prefix()
        .expect("should detect :tad");
    assert_eq!(query, "tad");
    let matches = lume_markdown_renderer::search_emojis(&query, 5);
    assert!(
        matches
            .iter()
            .any(|&(name, glyph)| name == "tada" && glyph == "🎉")
    );
    assert!(emoji_doc.complete_emoji_shortcode(colon, "tada"));
    assert_eq!(emoji_doc.markdown(), "庆祝 :tada:");
    assert!(emoji_doc.undo());
    assert_eq!(emoji_doc.markdown(), "庆祝 :tad");
}

#[test]
fn code_editor_options_control_indent_tabs_soft_wrap_and_whitespace() {
    use lume_markdown_renderer::CodeEditorOptions;

    let mut renderer = offscreen_renderer();
    let long_line = "const payload = 'alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau';\n";
    let mut editor = MarkdownEditor::new(long_line);
    editor.set_code_file(true);
    editor.set_source_language(Some("typescript"));

    // 1. Soft wrap ON vs OFF changes laid-out visual height for a long line.
    let viewport = Rect::new(0.0, 0.0, 420.0, 400.0);
    editor.set_code_editor_options(CodeEditorOptions {
        soft_wrap: true,
        show_whitespace: true,
        ..CodeEditorOptions::default()
    });
    let mut wrapped_h = 0.0;
    renderer.draw(|frame| {
        wrapped_h = editor
            .paint(frame, viewport, 0.0, true)
            .metrics
            .content_height;
    });

    editor.set_code_editor_options(CodeEditorOptions {
        soft_wrap: false,
        show_whitespace: true,
        show_line_numbers: false,
        highlight_active_line: false,
        match_brackets: false,
        font_size: Some(15.0),
        ..CodeEditorOptions::default()
    });
    let mut unwrapped_h = 0.0;
    renderer.draw(|frame| {
        unwrapped_h = editor
            .paint(frame, viewport, 0.0, true)
            .metrics
            .content_height;
    });
    assert!(
        wrapped_h > unwrapped_h,
        "wrapped height ({wrapped_h}) should exceed unwrapped height ({unwrapped_h})"
    );

    // 2. Indent width = 2 (spaces) obeys Tab, Shift+Tab, and smart Enter inside `{}`.
    let mut code = MarkdownEditor::new("fn main() {}");
    code.set_code_file(true);
    code.set_code_editor_options(CodeEditorOptions {
        indent_width: 2,
        use_tabs: false,
        auto_close_pairs: true,
        ..CodeEditorOptions::default()
    });
    code.set_selection(Selection::point("fn main() {".chars().count()));
    code.enter(false);
    assert_eq!(code.markdown(), "fn main() {\n  \n}");
    code.tab(false);
    assert_eq!(code.markdown(), "fn main() {\n    \n}");
    code.tab(true);
    assert_eq!(code.markdown(), "fn main() {\n  \n}");

    // 3. `use_tabs = true` inserts literal `\t` on Tab and smart Enter.
    let mut tab_code = MarkdownEditor::new("if ok {}");
    tab_code.set_code_file(true);
    tab_code.set_code_editor_options(CodeEditorOptions {
        indent_width: 4,
        use_tabs: true,
        auto_close_pairs: true,
        ..CodeEditorOptions::default()
    });
    tab_code.set_selection(Selection::point("if ok {".chars().count()));
    tab_code.enter(false);
    assert_eq!(tab_code.markdown(), "if ok {\n\t\n}");
    tab_code.tab(false);
    assert_eq!(tab_code.markdown(), "if ok {\n\t\t\n}");
    tab_code.tab(true);
    assert_eq!(tab_code.markdown(), "if ok {\n\t\n}");
}

#[test]
fn clicking_near_revealed_markdown_symbols_and_double_clicking_code_block_never_flashes() {
    let mut renderer = offscreen_renderer();
    let doc = "前缀 `lume-plugin` 后缀\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n";
    let mut editor = MarkdownEditor::new(doc);
    editor.set_style(lume_markdown_renderer::MarkdownStyle::lume_light());

    // 1. Place caret inside `lume-plugin` and paint so backticks are revealed.
    let inside_code = char_offset_of(doc, "lume-plugin") + 3;
    editor.set_selection(Selection::point(inside_code));
    renderer.draw(|frame| {
        editor.paint_with_caret(frame, VIEWPORT, 0.0, true, false);
    });
    let caret_before = editor.caret_rect().expect("caret before click");
    let pixels_revealed = renderer.image().expect("revealed").pixels.to_vec();

    // 2. Press MouseDown on `lume-plugin` (between MouseDown and MouseUp):
    // revealed backticks must stay frozen instead of collapsing & flashing back on MouseUp!
    assert!(editor.begin_selection(
        caret_before.x,
        caret_before.y + caret_before.h * 0.5,
        1,
        false,
    ));
    renderer.draw(|frame| {
        editor.paint_with_caret(frame, VIEWPORT, 0.0, true, false);
    });
    let pixels_during_down = renderer.image().expect("during down").pixels.to_vec();
    assert_eq!(
        pixels_revealed, pixels_during_down,
        "MouseDown near revealed inline code must produce zero pixel flash/collapse"
    );
    editor.end_selection();
    renderer.draw(|frame| {
        editor.paint_with_caret(frame, VIEWPORT, 0.0, true, false);
    });
    let pixels_after_up = renderer.image().expect("after up").pixels.to_vec();
    assert_eq!(
        pixels_revealed, pixels_after_up,
        "MouseUp near revealed inline code must stay pixel-identical with zero flash"
    );

    // 3. Double-clicking inside `lume-plugin` right after click-1 revealed it still selects the word,
    // not the freshly-revealed backtick symbol.
    let prefix_pos = char_offset_of(doc, "前缀");
    editor.set_selection(Selection::point(prefix_pos));
    paint(&mut editor, &mut renderer);
    let (cx, cy) = center_of_token(&mut editor, &mut renderer, "lume-plugin");
    assert!(editor.begin_selection(cx, cy, 1, false));
    editor.end_selection();
    paint(&mut editor, &mut renderer);
    assert!(editor.begin_selection(cx, cy, 2, false));
    editor.end_selection();
    assert!(
        !editor.selected_markdown().contains('`') && !editor.selected_markdown().is_empty(),
        "double-click should select code word instead of freshly-revealed backtick, got {:?}",
        editor.selected_markdown()
    );

    // 4. Clicking a fenced code block once, then twice (and during MouseDown) never jumps its height!
    editor.set_selection(Selection::point(prefix_pos));
    paint(&mut editor, &mut renderer);
    let mut resting_h = 0.0;
    renderer.draw(|frame| {
        resting_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    let (kx, ky) = center_of_token(&mut editor, &mut renderer, "main");
    assert!(editor.begin_selection(kx, ky, 1, false));
    let mut click1_down_h = 0.0;
    renderer.draw(|frame| {
        click1_down_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    editor.end_selection();
    let mut click1_up_h = 0.0;
    renderer.draw(|frame| {
        click1_up_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    assert!(editor.begin_selection(kx, ky, 2, false));
    let mut click2_down_h = 0.0;
    renderer.draw(|frame| {
        click2_down_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    editor.end_selection();
    let mut click2_up_h = 0.0;
    renderer.draw(|frame| {
        click2_up_h = editor
            .paint(frame, VIEWPORT, 0.0, true)
            .metrics
            .content_height;
    });
    assert!(
        (resting_h - click1_down_h).abs() < 0.01
            && (resting_h - click1_up_h).abs() < 0.01
            && (resting_h - click2_down_h).abs() < 0.01
            && (resting_h - click2_up_h).abs() < 0.01,
        "code block height must stay completely invariant across clicks ({resting_h}, {click1_down_h}, {click1_up_h}, {click2_down_h}, {click2_up_h})"
    );
}
