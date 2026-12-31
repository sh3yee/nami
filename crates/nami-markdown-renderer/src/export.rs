//! Pure-Rust multi-format document export (Styled HTML, Unstyled HTML, `HiDPI` PNG RGBA,
//! and spec-compliant multi-page A4 PDF 1.4 with `RunLengthDecode` compression).

use std::fmt::Write as _;

use lume_markdown::{Align, Block, IMAGE_MARK, Inline, Style, parse_with_line_breaks, slug};
use lume_render::{Color, Rect, Renderer};
use lume_syntax::{LineState, Token, TokenKind, highlight_line, resolve_fence};

use crate::{MarkdownImage, MarkdownRenderer, MarkdownStyle, fenced_code_color};

/// Rasterized RGBA8 document image produced by [`rasterize_document`].
#[derive(Clone, Debug)]
pub struct ExportImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Tightly packed row-major `R, G, B, A` bytes (`width * height * 4`).
    pub rgba: Vec<u8>,
}

/// Exports `markdown` to a standalone HTML5 document (`styled = true` includes Lume Apple CSS
/// matching `style.dark` and any active plugin `SyntaxPalette`; `styled = false` emits clean
/// semantic HTML5 without inline stylesheets).
pub fn export_html(markdown: &str, title: &str, style: MarkdownStyle, styled: bool) -> String {
    let body_src = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let parsed = parse_with_line_breaks(body_src, true);

    let mut body = String::with_capacity(body_src.len() * 2);
    for block in &parsed.blocks {
        render_block(&mut body, block, style, styled);
    }

    let mut out = String::with_capacity(body.len() + 2048);
    let _ = writeln!(out, "<!DOCTYPE html>");
    let _ = writeln!(out, "<html lang=\"zh-CN\">");
    let _ = writeln!(out, "<head>");
    let _ = writeln!(out, "  <meta charset=\"utf-8\">");
    let _ = writeln!(
        out,
        "  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">"
    );
    let _ = writeln!(out, "  <title>{}</title>", escape_html(title));
    if styled {
        write_lume_css(&mut out, style);
    }
    let _ = writeln!(out, "</head>");
    let _ = writeln!(out, "<body>");
    if styled {
        let _ = writeln!(out, "<article class=\"lume-doc\">");
        out.push_str(&body);
        let _ = writeln!(out, "</article>");
    } else {
        out.push_str(&body);
    }
    let _ = writeln!(out, "</body>");
    let _ = writeln!(out, "</html>");
    out
}

/// Rasterizes the full rendered Markdown document offscreen using pure-Rust `lume-render`.
///
/// Automatically tiles tall documents (clamped safely to 16,384 physical px) and blends
/// `0xAARRGGBB` frames into tightly packed RGBA8 pixels ready for PNG or PDF encoding.
///
/// # Errors
/// Returns an error string if the offscreen renderer cannot initialize or dimensions are invalid.
pub fn rasterize_document(
    markdown: &str,
    style: MarkdownStyle,
    logical_width: f32,
    scale: f32,
    images: &[(&str, MarkdownImage)],
) -> Result<ExportImage, String> {
    let w = logical_width.clamp(320.0, 1600.0);
    let scale = scale.clamp(1.0, 2.0);
    let mut md = MarkdownRenderer::new(markdown);
    md.set_style(style);
    for (dest, img) in images {
        md.set_image(dest, Some(img.clone()));
    }

    // Measure full document height.
    let mut probe = Renderer::offscreen(w, 800.0, scale, style.background, None, None)
        .map_err(|e| format!("offscreen renderer error: {e}"))?;
    let mut total_h = 200.0_f32;
    probe.draw(|frame| {
        let metrics = md.layout(frame, w, 800.0);
        total_h = metrics.content_height.max(120.0);
    });

    let max_logical_h = (16384.0 / scale).floor();
    let total_logical_h = total_h.ceil().min(max_logical_h);
    let phys_w = (w * scale).round().max(1.0) as u32;
    let phys_h = (total_logical_h * scale).round().max(1.0) as u32;
    let mut rgba = vec![0u8; (phys_w as usize) * (phys_h as usize) * 4];

    const TILE_LOGICAL_H: f32 = 2048.0;
    let mut y_logical = 0.0_f32;
    let mut dst_y = 0u32;

    while dst_y < phys_h {
        let rem_logical = (total_logical_h - y_logical).max(1.0);
        let tile_h = rem_logical.min(TILE_LOGICAL_H);
        let mut tile_renderer = Renderer::offscreen(w, tile_h, scale, style.background, None, None)
            .map_err(|e| format!("offscreen tile renderer error: {e}"))?;
        let viewport = Rect::new(0.0, 0.0, w, tile_h);
        tile_renderer.draw(|frame| {
            md.paint(frame, viewport, y_logical);
        });
        let img = tile_renderer
            .image()
            .ok_or_else(|| "offscreen renderer produced no image".to_owned())?;
        let copy_rows = img.height.min(phys_h - dst_y);
        let copy_cols = img.width.min(phys_w);
        for row in 0..copy_rows {
            let src_row = (row as usize) * (img.width as usize);
            let dst_row = ((dst_y + row) as usize) * (phys_w as usize);
            for col in 0..copy_cols {
                let argb = img.pixels[src_row + col as usize];
                let o = (dst_row + col as usize) * 4;
                rgba[o] = ((argb >> 16) & 0xff) as u8;
                rgba[o + 1] = ((argb >> 8) & 0xff) as u8;
                rgba[o + 2] = (argb & 0xff) as u8;
                rgba[o + 3] = 0xff;
            }
        }
        dst_y += copy_rows;
        y_logical += tile_h;
    }

    Ok(ExportImage {
        width: phys_w,
        height: phys_h,
        rgba,
    })
}

/// Encodes a rasterized [`ExportImage`] into a valid multi-page A4 PDF 1.4 binary using
/// pure-Rust `/Filter /RunLengthDecode` RGB24 image `XObjects` and exact `xref` offsets.
pub fn encode_pdf_from_rgba(image: &ExportImage) -> Vec<u8> {
    const PAGE_W: f32 = 595.28;
    const PAGE_H: f32 = 841.89;
    const MARGIN: f32 = 24.0;

    let draw_w = PAGE_W - MARGIN * 2.0;
    let draw_h = PAGE_H - MARGIN * 2.0;
    let img_w = image.width.max(1);
    let img_h = image.height.max(1);
    let px_per_page = ((img_w as f32) * (draw_h / draw_w)).round().max(1.0) as u32;
    let page_count = img_h.div_ceil(px_per_page).max(1);

    // Object numbering:
    // 1 = Catalog, 2 = Pages
    // For each page i in 0..page_count:
    //   page_obj    = 3 + i * 3
    //   content_obj = 4 + i * 3
    //   image_obj   = 5 + i * 3
    let total_objs = 2 + page_count * 3;
    let mut pdf = Vec::with_capacity(65536);
    let mut offsets: Vec<usize> = vec![0; (total_objs + 1) as usize];

    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    // 1: Catalog
    offsets[1] = pdf.len();
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // 2: Pages
    offsets[2] = pdf.len();
    let mut kids = String::new();
    for i in 0..page_count {
        let _ = write!(kids, "{} 0 R ", 3 + i * 3);
    }
    let pages_obj =
        format!("2 0 obj\n<< /Type /Pages /Count {page_count} /Kids [ {kids}] >>\nendobj\n");
    pdf.extend_from_slice(pages_obj.as_bytes());

    for i in 0..page_count {
        let y0 = i * px_per_page;
        let slice_h = (img_h - y0).min(px_per_page).max(1);
        let scaled_h = draw_w * (slice_h as f32 / img_w as f32);
        let draw_y = PAGE_H - MARGIN - scaled_h;

        let page_id = 3 + i * 3;
        let content_id = 4 + i * 3;
        let image_id = 5 + i * 3;

        // Page object
        offsets[page_id as usize] = pdf.len();
        let page_str = format!(
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.2} {PAGE_H:.2}] \
             /Resources << /XObject << /Im0 {image_id} 0 R >> >> /Contents {content_id} 0 R >>\nendobj\n"
        );
        pdf.extend_from_slice(page_str.as_bytes());

        // Content stream
        let content_stream =
            format!("q\n{draw_w:.2} 0 0 {scaled_h:.2} {MARGIN:.2} {draw_y:.2} cm\n/Im0 Do\nQ\n");
        offsets[content_id as usize] = pdf.len();
        let content_hdr = format!(
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n",
            content_stream.len()
        );
        pdf.extend_from_slice(content_hdr.as_bytes());
        pdf.extend_from_slice(content_stream.as_bytes());
        pdf.extend_from_slice(b"endstream\nendobj\n");

        // Image XObject (RGB24 + RunLengthDecode)
        let mut rgb = Vec::with_capacity((img_w as usize) * (slice_h as usize) * 3);
        let start_row = y0 as usize;
        let end_row = (y0 + slice_h) as usize;
        for row in start_row..end_row {
            let base = row * (img_w as usize) * 4;
            for col in 0..(img_w as usize) {
                let p = base + col * 4;
                if p + 2 < image.rgba.len() {
                    rgb.push(image.rgba[p]);
                    rgb.push(image.rgba[p + 1]);
                    rgb.push(image.rgba[p + 2]);
                } else {
                    rgb.extend_from_slice(&[255, 255, 255]);
                }
            }
        }
        let encoded = rle_encode(&rgb);
        offsets[image_id as usize] = pdf.len();
        let img_hdr = format!(
            "{image_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {img_w} /Height {slice_h} \
             /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /RunLengthDecode /Length {} >>\nstream\n",
            encoded.len()
        );
        pdf.extend_from_slice(img_hdr.as_bytes());
        pdf.extend_from_slice(&encoded);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
    }

    // Cross-reference table
    let xref_offset = pdf.len();
    let _ = writeln!(pdf_writer(&mut pdf), "xref");
    let _ = writeln!(pdf_writer(&mut pdf), "0 {}", total_objs + 1);
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for &off in &offsets[1..] {
        let line = format!("{off:010} 00000 n \n");
        pdf.extend_from_slice(line.as_bytes());
    }
    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        total_objs + 1
    );
    pdf.extend_from_slice(trailer.as_bytes());
    pdf
}

struct VecWriter<'a>(&'a mut Vec<u8>);

fn pdf_writer(buf: &mut Vec<u8>) -> VecWriter<'_> {
    VecWriter(buf)
}

impl std::fmt::Write for VecWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

/// PDF 1.4 `RunLengthDecode` (ISO 32000 §7.4.5) encoder terminated by EOD byte `128`.
fn rle_encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() / 2 + 16);
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        let mut run = 1usize;
        while i + run < input.len() && run < 128 && input[i + run] == b {
            run += 1;
        }
        if run >= 3 {
            out.push((257 - run) as u8);
            out.push(b);
            i += run;
        } else {
            let lit_start = i;
            i += run;
            while i < input.len() && (i - lit_start) < 128 {
                if i + 2 < input.len() && input[i] == input[i + 1] && input[i] == input[i + 2] {
                    break;
                }
                i += 1;
            }
            let lit_len = i - lit_start;
            out.push((lit_len - 1) as u8);
            out.extend_from_slice(&input[lit_start..i]);
        }
    }
    out.push(128);
    out
}

fn color_hex(c: Color) -> String {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn write_lume_css(out: &mut String, style: MarkdownStyle) {
    let bg = color_hex(style.background);
    let fg = color_hex(style.foreground);
    let muted = color_hex(style.muted);
    let accent = color_hex(style.accent);
    let border = if style.dark {
        "rgba(255,255,255,0.10)"
    } else {
        "rgba(0,0,0,0.09)"
    };
    let inline_code_bg = if style.dark { "#272729" } else { "#f3f3f6" };
    let pre_dark = style.fenced_code_dark();
    let pre_bg = if pre_dark { "#1b1c20" } else { "#f7f7f9" };
    let pre_fg = color_hex(fenced_code_color(style, TokenKind::Text));
    let pre_border = if pre_dark {
        "rgba(255,255,255,0.09)"
    } else {
        "rgba(0,0,0,0.08)"
    };
    let head_bg = if style.dark { "#232428" } else { "#f3f3f6" };
    let width = style.typography.content_width.unwrap_or(772);
    let font_size = style.typography.font_size.unwrap_or(15.0);
    let line_height = style.typography.line_height;

    let _ = write!(
        out,
        r#"  <style>
    :root {{ color-scheme: {scheme}; }}
    body {{
      margin: 0; padding: 36px 24px;
      background: {bg}; color: {fg};
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
      font-size: {font_size}px; line-height: {line_height};
    }}
    .lume-doc {{ max-width: {width}px; margin: 0 auto; }}
    h1, h2, h3, h4 {{ letter-spacing: -0.02em; margin-top: 1.5em; margin-bottom: 0.5em; }}
    a {{ color: {accent}; text-decoration: none; }}
    a:hover {{ text-decoration: underline; }}
    blockquote {{
      margin: 16px 0; padding: 10px 16px;
      border-left: 3px solid {border}; background: {head_bg};
      border-radius: 6px; color: {muted};
    }}
    blockquote.callout {{ border-left-color: {accent}; }}
    code {{
      font-family: "Cascadia Mono", Consolas, "JetBrains Mono", monospace;
      font-size: 0.88em; background: {inline_code_bg}; padding: 2px 5px; border-radius: 4px;
    }}
    pre {{
      background: {pre_bg}; color: {pre_fg}; border: 1px solid {pre_border}; border-radius: 10px;
      padding: 14px 16px; overflow-x: auto; line-height: 1.6;
    }}
    pre code {{ background: transparent; padding: 0; }}
    table {{ border-collapse: collapse; width: 100%; margin: 16px 0; border-radius: 10px; overflow: hidden; border: 1px solid {border}; }}
    th, td {{ padding: 8px 14px; border-bottom: 1px solid {border}; }}
    th {{ background: {head_bg}; color: {muted}; font-weight: 600; }}
    mark {{ background: rgba(245, 202, 69, 0.42); color: inherit; padding: 0 3px; border-radius: 3px; }}
    hr {{ border: none; border-top: 1px solid {border}; margin: 22px 0; }}
    img {{ max-width: 100%; border-radius: 6px; }}
  </style>
"#,
        scheme = if style.dark { "dark" } else { "light" },
    );
}

fn render_block(out: &mut String, block: &Block, style: MarkdownStyle, styled: bool) {
    match block {
        Block::Paragraph(inline) => {
            let align_attr = align_style(inline.align);
            let _ = write!(out, "<p{align_attr}>");
            render_inline(out, inline);
            let _ = writeln!(out, "</p>");
        }
        Block::Heading(level, inline) => {
            let lvl = (*level).clamp(1, 6);
            let id = slug(&inline.text);
            let _ = write!(out, "<h{lvl} id=\"{}\">", escape_html(&id));
            render_inline(out, inline);
            let _ = writeln!(out, "</h{lvl}>");
        }
        Block::Code { lang, text, .. } => {
            let class = if lang.is_empty() {
                String::new()
            } else {
                format!(" class=\"language-{}\"", escape_html(lang))
            };
            let _ = write!(out, "<pre><code{class}>");
            if styled && !lang.is_empty() {
                render_highlighted_code(out, lang, text, style);
            } else {
                out.push_str(&escape_html(text));
            }
            let _ = writeln!(out, "</code></pre>");
        }
        Block::Quote(alert, blocks) => {
            if let Some(kind) = alert {
                let _ = writeln!(
                    out,
                    "<blockquote class=\"callout callout-{}\"><p><strong>{}</strong></p>",
                    kind.tag().to_lowercase(),
                    kind.title()
                );
            } else {
                let _ = writeln!(out, "<blockquote>");
            }
            for child in blocks {
                render_block(out, child, style, styled);
            }
            let _ = writeln!(out, "</blockquote>");
        }
        Block::List(start, items) => {
            let tag = if let Some(n) = start {
                if *n != 1 {
                    let _ = writeln!(out, "<ol start=\"{n}\">");
                } else {
                    let _ = writeln!(out, "<ol>");
                }
                "ol"
            } else {
                let _ = writeln!(out, "<ul>");
                "ul"
            };
            for item in items {
                let _ = write!(out, "<li>");
                if let Some(checked) = item.task {
                    let flag = if checked { " checked" } else { "" };
                    let _ = write!(out, "<input type=\"checkbox\" disabled{flag}> ");
                }
                for child in &item.blocks {
                    render_block(out, child, style, styled);
                }
                let _ = writeln!(out, "</li>");
            }
            let _ = writeln!(out, "</{tag}>");
        }
        Block::Table(aligns, rows, has_header) => {
            let _ = writeln!(out, "<table>");
            for (r_idx, row) in rows.iter().enumerate() {
                let is_head = *has_header && r_idx == 0;
                if is_head {
                    let _ = writeln!(out, "<thead><tr>");
                } else if r_idx == usize::from(*has_header) {
                    let _ = writeln!(out, "<tbody><tr>");
                } else {
                    let _ = writeln!(out, "<tr>");
                }
                let cell_tag = if is_head { "th" } else { "td" };
                for (c_idx, cell) in row.iter().enumerate() {
                    let align = aligns.get(c_idx).copied().unwrap_or(Align::None);
                    let _ = write!(out, "<{cell_tag}{}>", align_style(align));
                    render_inline(out, cell);
                    let _ = write!(out, "</{cell_tag}>");
                }
                let _ = writeln!(out, "</tr>");
                if is_head {
                    let _ = writeln!(out, "</thead>");
                }
            }
            if rows.len() > usize::from(*has_header) {
                let _ = writeln!(out, "</tbody>");
            }
            let _ = writeln!(out, "</table>");
        }
        Block::Math(tex, _) => {
            let _ = writeln!(
                out,
                "<div class=\"math-block\">$${}$$</div>",
                escape_html(tex)
            );
        }
        Block::Rule(_) => {
            let _ = writeln!(out, "<hr>");
        }
        Block::Footnote(num, blocks) => {
            let _ = writeln!(
                out,
                "<section class=\"footnote\" id=\"fn-{}\"><p><strong>[{}]</strong></p>",
                escape_html(num),
                escape_html(num)
            );
            for child in blocks {
                render_block(out, child, style, styled);
            }
            let _ = writeln!(out, "</section>");
        }
        Block::Details {
            open,
            summary,
            blocks,
        } => {
            let open_attr = if *open { " open" } else { "" };
            let _ = write!(out, "<details{open_attr}><summary>");
            render_inline(out, summary);
            let _ = writeln!(out, "</summary>");
            for child in blocks {
                render_block(out, child, style, styled);
            }
            let _ = writeln!(out, "</details>");
        }
    }
}

fn render_highlighted_code(out: &mut String, lang: &str, code: &str, style: MarkdownStyle) {
    let language = resolve_fence(lang).unwrap_or_else(|| lume_syntax::languages()[0]);
    let mut state = LineState::Normal;
    let mut tokens: Vec<Token> = Vec::new();
    let lines: Vec<&str> = code.split('\n').collect();
    for (line_idx, line) in lines.iter().enumerate() {
        let chars: Vec<char> = line.trim_end_matches('\r').chars().collect();
        state = highlight_line(language, &chars, state, &mut tokens);
        let mut cursor = 0usize;
        for tok in &tokens {
            let from = tok.start.min(chars.len());
            let to = tok.end.min(chars.len());
            if from > cursor {
                let plain: String = chars[cursor..from].iter().collect();
                out.push_str(&escape_html(&plain));
            }
            if to > from {
                let seg: String = chars[from..to].iter().collect();
                if tok.kind == TokenKind::Text {
                    out.push_str(&escape_html(&seg));
                } else {
                    let color = color_hex(fenced_code_color(style, tok.kind));
                    let _ = write!(
                        out,
                        "<span style=\"color:{color}\">{}</span>",
                        escape_html(&seg)
                    );
                }
            }
            cursor = to.max(cursor);
        }
        if cursor < chars.len() {
            let rest: String = chars[cursor..].iter().collect();
            out.push_str(&escape_html(&rest));
        }
        if line_idx + 1 < lines.len() {
            out.push('\n');
        }
    }
}

fn render_inline(out: &mut String, inline: &Inline) {
    let mut img_idx = 0usize;
    for (range, st) in inline.runs() {
        let slice = &inline.text[range];
        if slice.is_empty() {
            continue;
        }
        let mut open_tags = Vec::new();
        if st.link > 0
            && let Some(url) = inline.links.get((st.link - 1) as usize)
        {
            let _ = write!(out, "<a href=\"{}\">", escape_html(url));
            open_tags.push("a");
        }
        if st.has(Style::STRONG) {
            out.push_str("<strong>");
            open_tags.push("strong");
        }
        if st.has(Style::EMPHASIS) {
            out.push_str("<em>");
            open_tags.push("em");
        }
        if st.has(Style::STRIKE) {
            out.push_str("<del>");
            open_tags.push("del");
        }
        if st.has(Style::MARK) {
            out.push_str("<mark>");
            open_tags.push("mark");
        }
        if st.has(Style::SUP) || st.has(Style::NOTE) {
            out.push_str("<sup>");
            open_tags.push("sup");
        }
        if st.has(Style::SUB) {
            out.push_str("<sub>");
            open_tags.push("sub");
        }
        if st.has(Style::UNDERLINE) {
            out.push_str("<u>");
            open_tags.push("u");
        }
        if st.has(Style::CODE) {
            out.push_str("<code>");
            open_tags.push("code");
        }

        if st.has(Style::MATH) {
            let _ = write!(out, "<span class=\"math\">${}$</span>", escape_html(slice));
        } else {
            for ch in slice.chars() {
                if ch == IMAGE_MARK {
                    if let Some(img) = inline.images.get(img_idx) {
                        let _ = write!(
                            out,
                            "<img src=\"{}\" alt=\"{}\">",
                            escape_html(&img.url),
                            escape_html(&img.alt)
                        );
                    }
                    img_idx += 1;
                } else if ch == '\n' {
                    out.push_str("<br>");
                } else {
                    match ch {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        '"' => out.push_str("&quot;"),
                        _ => out.push(ch),
                    }
                }
            }
        }

        for tag in open_tags.into_iter().rev() {
            let _ = write!(out, "</{tag}>");
        }
    }
}

fn align_style(align: Align) -> &'static str {
    match align {
        Align::Left => " style=\"text-align:left\"",
        Align::Center => " style=\"text-align:center\"",
        Align::Right => " style=\"text-align:right\"",
        Align::None => "",
    }
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_export_renders_sub_sup_mark_toc_emoji_and_syntax() {
        let md = "# Lume 导出\n\n[toc]\n\n## 化学与数学\n\n水分子 H~2~O 与平方 X^2^、==高亮==、:tada:。\n\n```rust\nlet n = 42;\n```\n";
        let styled = export_html(md, "测试文档", MarkdownStyle::lume_light(), true);
        assert!(styled.contains("<style>"));
        assert!(styled.contains("<sub>2</sub>"), "{styled}");
        assert!(styled.contains("<sup>2</sup>"), "{styled}");
        assert!(styled.contains("<mark>高亮</mark>"), "{styled}");
        assert!(styled.contains("🎉"), "{styled}");
        assert!(
            styled.contains("#化学与数学") || styled.contains("href=\"#"),
            "{styled}"
        );
        assert!(styled.contains("<span style=\"color:"), "{styled}");

        let unstyled = export_html(md, "测试文档", MarkdownStyle::lume_light(), false);
        assert!(!unstyled.contains("<style>"));
        assert!(unstyled.contains("<sub>2</sub>"));
        assert!(unstyled.contains("<sup>2</sup>"));

        let dark_cards = export_html(
            md,
            "浅色深代码块",
            MarkdownStyle::lume_light().with_dark_code_blocks(true, None),
            true,
        );
        assert!(
            dark_cards.contains("background: #ffffff; color: #1d1d1f;"),
            "page should stay light: {dark_cards}"
        );
        assert!(
            dark_cards.contains("background: #1b1c20; color: #abb2bf;"),
            "fenced code block should be dark: {dark_cards}"
        );
    }

    #[test]
    fn offscreen_rasterize_and_pdf_writer_produce_valid_multi_page_pdf() {
        let md = "# 导出测试\n\n水 H~2~O 与 X^2^ 和 ==高亮== :rocket:\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n";
        let img = rasterize_document(md, MarkdownStyle::lume_light(), 680.0, 1.0, &[])
            .expect("rasterize should succeed");
        assert!(img.width >= 680 && img.height >= 120);
        assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);

        let pdf = encode_pdf_from_rgba(&img);
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.windows(b"xref".len()).any(|w| w == b"xref"));
        assert!(
            pdf.windows(b"/RunLengthDecode".len())
                .any(|w| w == b"/RunLengthDecode")
        );
        assert!(pdf.ends_with(b"%%EOF\n"));
    }
}
