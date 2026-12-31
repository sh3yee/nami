// Modified by the Nami project from Plinth v0.0.8 (Apache-2.0).
//! 代码块的排版：按行切分、着色和折行。

use super::*;

impl Cx<'_, '_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn code(
        &mut self,
        lang: &str,
        text: &str,
        map: &SourceMap,
        fence: Option<u32>,
        x: f32,
        y: f32,
        width: f32,
        out: &mut Vec<Item>,
    ) -> Flow {
        let pad = self.base;
        let size = self.base * self.style.code_scale;
        let line_h = (size * self.style.code_line_height).round();
        let m = self.frame.metrics(FontKind::Mono, size);
        // 行号栏：容得下最大行号的位数，与代码之间隔一个字宽。
        let count = text.split('\n').count();
        let gutter = match self.line_numbers {
            true => (count.to_string().len() + 1) as f32 * m.cell,
            false => 0.0,
        };
        let room = (width - pad * 2.0 - gutter).max(size);
        let language = lume_syntax::resolve_fence(lang);
        let mut state = lume_syntax::LineState::default();
        let bg_at = out.len();
        let header = self.code_header_spec(fence.is_some());
        let header_h = header.map_or(0.0, |(_, h)| h);
        let mut top = y + header_h + pad;
        let mut first_baseline = None;
        let row = Row {
            room,
            size,
            line_h,
            ascent: m.ascent,
            descent: m.descent,
        };
        let mut line_start = 0;
        for (n, line) in text.split('\n').enumerate() {
            let source = map.source(line_start).and_then(|s| u32::try_from(s).ok());
            line_start += line.len() + 1;
            let source = source.unwrap_or(0);
            let piece = self.code_piece(line, source, lang, language, &mut state, row);
            let baseline = top + piece.first_baseline.unwrap_or(0.0);
            first_baseline.get_or_insert(baseline);
            if self.line_numbers {
                // 行号右对齐，不属于块文字：不能选中，也不随复制带出。
                let number = (n + 1).to_string();
                let w = number.len() as f32 * m.cell;
                out.push(Item::Text {
                    x: x + pad + gutter - m.cell - w,
                    baseline,
                    text: number.into(),
                    font: FontKind::Mono,
                    faux: Faux::default(),
                    size,
                    // 行号只作定位参考：基于代码块底色保底可读性后取 60% 不透明度，确保浅色主题
                    // 搭配深色代码块时同样清晰。
                    color: self
                        .colors
                        .muted
                        .readable(self.colors.code_block, 4.5)
                        .alpha(0.62),
                    span: None,
                });
            }
            self.paste(&piece, x + pad + gutter, top, source, out);
            top += piece.height;
        }
        let height = top + pad - y;
        let rect = Rect::new(x, y, width, height);
        out.insert(
            bg_at,
            Item::Fill {
                rect,
                color: self.colors.code_block,
                radius: self.style.code_radius,
            },
        );
        if let Some((color, header_h)) = header {
            self.push_code_header(
                x, y, width, header_h, color, pad, lang, language, bg_at, out,
            );
        }
        if self.line_numbers {
            let divider = x + pad + gutter - m.cell * 0.5;
            out.push(Item::path(
                vec![Stroke::Line(divider, y + header_h + pad, divider, top)],
                1.0,
                self.colors.border,
            ));
        }
        self.code_border(rect, out);
        // 放在代码后面：按钮盖在文字上。
        out.push(Item::Code {
            rect,
            text: text.into(),
            lang: lang.into(),
            fence,
            diagram: false,
        });
        Flow {
            height,
            first_baseline,
            first_marker_baseline: None,
        }
    }

    pub(super) fn code_header_spec(&self, fenced: bool) -> Option<(Color, f32)> {
        self.colors
            .elements
            .code_header
            .filter(|_| fenced)
            .map(|color| (color, 28.0))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_code_header(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        header_h: f32,
        color: Color,
        pad: f32,
        lang: &str,
        language: Option<&'static lume_syntax::Language>,
        bg_at: usize,
        out: &mut Vec<Item>,
    ) {
        let radius = self.style.code_radius.min(width * 0.5);
        out.insert(
            bg_at + 1,
            Item::Corners {
                rect: Rect::new(x, y, width, header_h),
                color,
                radii: [radius, radius, 0.0, 0.0],
            },
        );
        out.push(Item::Fill {
            rect: Rect::new(x + 1.0, y + header_h - 1.0, (width - 2.0).max(0.0), 1.0),
            color: self
                .colors
                .elements
                .code_border
                .unwrap_or(self.colors.border),
            radius: 0.0,
        });
        let label = if lang.is_empty() {
            "Plain Text"
        } else {
            language.map_or(lang, |language| language.name)
        };
        let size = 12.0;
        let metrics = self.frame.metrics(FontKind::Ui, size);
        let mut text: String = label.chars().take(36).collect();
        let chevron_space = 14.0;
        let available = (width - 2.0 * pad - chevron_space).max(0.0);
        while !text.is_empty() && self.frame.measure(FontKind::Ui, size, &text) > available {
            text.pop();
        }
        if !text.is_empty() {
            let text_w = self.frame.measure(FontKind::Ui, size, &text);
            let ink = self.colors.muted.readable(color, 4.5);
            out.push(Item::Text {
                x: x + pad,
                baseline: metrics.optical_baseline(Rect::new(x, y, width, header_h)),
                text: text.into(),
                font: FontKind::Ui,
                faux: Faux::default(),
                size,
                color: ink,
                span: None,
            });
            let cx = x + pad + text_w + 5.5;
            let cy = y + header_h * 0.5 + 0.5;
            out.push(Item::path(
                vec![
                    Stroke::Line(cx, cy - 1.6, cx + 3.0, cy + 1.6),
                    Stroke::Line(cx + 3.0, cy + 1.6, cx + 6.0, cy - 1.6),
                ],
                1.2,
                ink.alpha(0.72),
            ));
        }
    }

    pub(super) fn code_border(&self, rect: Rect, out: &mut Vec<Item>) {
        if self.style.code == lume_theme::CodeStyle::Outline
            || self.colors.elements.code_border.is_some()
        {
            out.push(Item::path(
                rounded_frame(rect, self.style.code_radius),
                1.0,
                self.colors
                    .elements
                    .code_border
                    .unwrap_or(self.colors.border),
            ));
        }
    }

    /// 排代码的一行（见 [`Cx::code_line`]），按内容、行首的词法状态和排法缓存。
    ///
    /// 长代码块改一行、在显示原文的大块里打字时，只重排改了的那一行。`source` 是这一行在原文
    /// 中的位置，取出后粘贴时按它挪；`state` 换成行末的词法状态。
    pub(super) fn code_piece(
        &mut self,
        line: &str,
        source: u32,
        lang: &str,
        language: Option<&'static lume_syntax::Language>,
        state: &mut lume_syntax::LineState,
        row: Row,
    ) -> Arc<memo::Piece> {
        let key = memo::key(|h| {
            line.hash(h);
            state.hash(h);
            lang.hash(h);
            row.room.to_bits().hash(h);
            row.size.to_bits().hash(h);
            row.line_h.to_bits().hash(h);
        });
        if let Some((piece, next)) = self.memo.get_line(key) {
            *state = next;
            return piece;
        }
        let mut piece =
            self.isolated(|cx, out| cx.code_line(line, Some(source), language, state, row, out));
        piece.source = source;
        let piece = Arc::new(piece);
        self.memo.insert_line(key, Arc::clone(&piece), *state);
        piece
    }

    /// 排代码块的一行（坐标从 0 起），太长时在字之间折到下一行；`source` 是这一行在原文中的
    /// 位置（相对顶层块），`state` 是行首的词法状态，排完换成行末的。
    pub(super) fn code_line(
        &mut self,
        line: &str,
        source: Option<u32>,
        language: Option<&'static lume_syntax::Language>,
        state: &mut lume_syntax::LineState,
        row: Row,
        out: &mut Vec<Item>,
    ) -> Flow {
        let chars: Vec<char> = line
            .chars()
            .map(|c| if c == '\t' { ' ' } else { c })
            .collect();
        let text_color = self.colors.elements.code_text.unwrap_or(self.colors.text);
        // 每个字的颜色：按语法高亮。
        let mut colors = vec![text_color; chars.len()];
        if let Some(language) = language {
            let mut tokens = Vec::new();
            *state = lume_syntax::highlight_line(language, &chars, *state, &mut tokens);
            for token in &tokens {
                let color = (self.token)(token.kind);
                for c in &mut colors[token.start.min(chars.len())..token.end.min(chars.len())] {
                    *c = color;
                }
            }
        }
        // 同一行同一颜色的字合成一段，`run` 是攒着的一段：文字、每个字的宽度、在块文字里的
        // 起点、横坐标、颜色、在原文中的位置。代码行与原文逐字节相同（制表符换成的空格也是
        // 一个字节），没有不连续之处。
        let size = row.size;
        let baseline = |top: f32| top + (row.line_h - row.ascent - row.descent) / 2.0 + row.ascent;
        let flush = |out: &mut Vec<Item>,
                     run: &mut (String, Vec<f32>, usize, f32, Option<Color>, Option<u32>),
                     top: f32| {
            if !run.0.is_empty() {
                out.push(Item::Text {
                    x: run.3,
                    baseline: baseline(top),
                    text: std::mem::take(&mut run.0).into(),
                    font: FontKind::Mono,
                    faux: Faux::default(),
                    size,
                    color: run.4.unwrap_or(text_color),
                    span: Some(Span {
                        preedit: false,
                        start: run.2,
                        advances: std::mem::take(&mut run.1).into(),
                        lead_shift: 0.0,
                        rtl: false,
                        source: run.5,
                        jumps: None,
                    }),
                });
            }
            run.4 = None;
        };
        let (mut top, mut pen) = (0.0, 0.0);
        let mut run = (String::new(), Vec::new(), 0, 0.0, None, None);
        let mut byte = 0;
        // emoji 序列的宽度记在第一个字符上，其余字符为 0，不会在序列中间折行。
        let widths = self
            .frame
            .advances_faux(FontKind::Mono, Faux::default(), size, &chars);
        for (i, &c) in chars.iter().enumerate() {
            let w = widths[i];
            if pen + w > row.room && pen > 0.0 {
                flush(out, &mut run, top);
                top += row.line_h;
                pen = 0.0;
            }
            if run.4.is_some_and(|rc| rc != colors[i]) {
                flush(out, &mut run, top);
            }
            if run.0.is_empty() {
                run.2 = self.chars;
                run.3 = pen;
                run.5 = source.map(|s| s + byte);
            }
            byte += c.len_utf8() as u32;
            run.4 = Some(colors[i]);
            run.0.push(c);
            run.1.push(w);
            self.text.push(c);
            self.chars += 1;
            pen += w;
        }
        flush(out, &mut run, top);
        // 空行留一段没有字的文字：光标在空行上时也有位置可画，块文字里也占一个换行。
        if chars.is_empty() {
            out.push(Item::Text {
                x: 0.0,
                baseline: baseline(0.0),
                text: "".into(),
                font: FontKind::Mono,
                faux: Faux::default(),
                size,
                color: text_color,
                span: Some(Span {
                    preedit: false,
                    start: self.chars,
                    advances: Arc::new([]),
                    lead_shift: 0.0,
                    rtl: false,
                    source,
                    jumps: None,
                }),
            });
        }
        // 块文字里空行也占一个换行。
        self.text.push('\n');
        self.chars += 1;
        Flow {
            height: top + row.line_h,
            first_baseline: Some(baseline(0.0)),
            first_marker_baseline: None,
        }
    }
}
