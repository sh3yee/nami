// Modified by the Nami project from Plinth v0.0.8 (Apache-2.0).
//! 原样显示的块：实时编辑时光标所在的块按源文字排版，可以带预览、分隔线或边框。

use super::*;

/// 要显示原文的叶子块（可编辑的预览中光标所在的块）。
#[derive(Clone)]
pub struct Raw {
    /// 所在顶层块现在的原文（从块的起点起，含解析之后的修改）。
    pub block: Arc<str>,
    /// 叶子块在 `block` 中的范围。
    pub leaf: std::ops::Range<usize>,
    /// 叶子块在解析结果中的终点（相对顶层块）。
    ///
    /// 块里记下的原文位置来自解析结果；输入之后、重新解析之前，`leaf` 的终点已按新增的字节
    /// 后移，其后的块仍是旧的位置。判断块是否属于该叶子块时与这个终点比较，其后的块不会落入
    /// 叶子块而被跳过。
    pub parsed_end: usize,
    /// Source shift for the parsed content following the live leaf.
    pub(crate) source_delta: isize,
    /// 已经显示过：同一个叶子块里排出的其余块（HTML 块里的几段、表格的其余单元格）不再显示。
    pub done: bool,
    /// 光标在 `block` 中的位置：表格只把光标所在的单元格显示为原文。
    pub caret: usize,
    /// 叶子块的种类，决定原文的显示方式。
    pub kind: RawKind,
    /// 输入法正在组合的文字（仅限正文），排入光标所在的行，见 `reveal`。
    pub preedit: Option<Arc<str>>,
    /// The quote container being laid out and the origin of the active blank quote row.
    pub(crate) quote_depth: usize,
    pub(crate) blank_quote_x: Option<f32>,
    /// Whether ordinary single newlines render as visible breaks when revealing prose.
    pub preserve_line_breaks: bool,
}

/// 显示原文的叶子块的种类。
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum RawKind {
    /// 段落、标题：按排版显示，只显示光标接触到的标记，见 `reveal`。
    Prose,
    /// 围栏代码块、公式（`$$`）：放入代码框按语言着色，围栏行只在光标位于其上时显示；
    /// 公式和 mermaid 图的下方另外绘制渲染结果。
    Fenced(Box<str>),
    /// HTML 块：放入代码框按 HTML 着色，下方另外绘制渲染结果。
    Html,
    /// 其余块：使用等宽字体，按 Markdown 着色。
    Plain,
}

impl Raw {
    /// 光标位于 `block` 的 `caret` 处，所在的叶子块为 `leaf`，在解析结果中的终点为
    /// `parsed_end`；`prose` 表示正文。
    pub fn new(
        block: Arc<str>,
        leaf: std::ops::Range<usize>,
        parsed_end: usize,
        caret: usize,
        prose: bool,
        preedit: Option<Arc<str>>,
    ) -> Raw {
        let parsed_end = parsed_end.max(leaf.start);
        let mut raw = Raw {
            block,
            parsed_end,
            source_delta: leaf.end as isize - parsed_end as isize,
            leaf,
            done: false,
            caret,
            kind: RawKind::Plain,
            preedit,
            quote_depth: 0,
            blank_quote_x: None,
            preserve_line_breaks: false,
        };
        raw.kind = if prose { RawKind::Prose } else { raw.guess() };
        raw
    }

    /// Set the actual source shift when the live leaf also covers an adjacent blank row.
    pub fn with_source_delta(mut self, delta: isize) -> Self {
        self.source_delta = delta;
        self
    }

    /// Whether ordinary single newlines render as visible breaks when revealing prose.
    pub fn with_preserve_line_breaks(mut self, preserve: bool) -> Self {
        self.preserve_line_breaks = preserve;
        self
    }

    pub(super) fn active_quote_blank(&self) -> Option<(usize, usize, usize)> {
        let start = self
            .block
            .get(..self.caret)?
            .rfind('\n')
            .map_or(0, |n| n + 1);
        if start <= self.leaf.start {
            return None;
        }
        let line = self.block.get(start..)?.split('\n').next()?;
        let prefix = quote_blank_prefix(line)?;
        let depth = line[..prefix].bytes().filter(|&b| b == b'>').count();
        (self.caret >= start + prefix).then_some((start, prefix, depth))
    }

    /// 按叶子块原文的第一行识别其种类（仅用于非正文的块）。
    pub fn guess(&self) -> RawKind {
        let text = self.block.get(self.leaf.clone()).unwrap_or_default();
        let first = text.split('\n').next().unwrap_or_default();
        let line = first.trim_start_matches(' ');
        if first.len() - line.len() > 3 {
            return RawKind::Plain;
        }
        if let Some(info) = ["```", "~~~"].iter().find_map(|f| line.strip_prefix(f)) {
            let info = info.trim_start_matches(['`', '~']).trim();
            let lang = info.split_whitespace().next().unwrap_or_default();
            return RawKind::Fenced(lang.into());
        }
        if line.starts_with("$$") {
            return RawKind::Fenced("latex".into());
        }
        if line.starts_with('<') {
            return RawKind::Html;
        }
        RawKind::Plain
    }
}

pub(super) fn quote_blank_prefix(line: &str) -> Option<usize> {
    let (quote, _) = lume_markdown::enter::margins(line);
    (quote > 0 && line[quote..].trim().is_empty()).then_some(quote)
}

/// 从当前正编辑的公式叶子块原文直接提取 LaTeX 内容，消除后台解析延迟。
fn live_math_tex(raw: &Raw) -> Option<(String, usize)> {
    let text = raw.block.get(raw.leaf.clone())?;
    let stripped: Vec<String> = text
        .lines()
        .map(|l| {
            let l = l.trim_end_matches('\r');
            let (q, _) = lume_markdown::enter::margins(l);
            l[q..].to_owned()
        })
        .collect();
    let first = stripped.first()?.trim_start_matches(' ');
    if let Some(after_open) = first.strip_prefix("$$") {
        if stripped.len() == 1 {
            let inner = after_open.trim();
            let inner = inner.strip_suffix("$$").unwrap_or(inner).trim();
            return Some((inner.to_owned(), raw.leaf.start));
        }
        let end = if stripped.last().is_some_and(|l| l.trim() == "$$") {
            stripped.len() - 1
        } else {
            stripped.len()
        };
        return Some((stripped[1..end].join("\n"), raw.leaf.start));
    }
    let mark = first.chars().next().filter(|&c| matches!(c, '`' | '~'))?;
    let fence_len = first.chars().take_while(|&c| c == mark).count();
    if fence_len < 3 {
        return None;
    }
    let end = if stripped.len() > 1
        && stripped.last().is_some_and(|l| {
            let t = l.trim();
            t.len() >= fence_len && t.chars().all(|c| c == mark)
        }) {
        stripped.len() - 1
    } else {
        stripped.len()
    };
    Some((stripped[1..end].join("\n"), raw.leaf.start))
}

/// 可编辑的预览中光标所在的单元格：第几行（解析出的行，不含表头下面那一行）、第几列，和这一格
/// 两个 `|` 之间的原文在顶层块中的范围。
pub(super) type LiveCell = (usize, usize, std::ops::Range<usize>);

/// [`Cx::raw_state`] 的结果：块不在光标所在的叶子块里、显示原文、或者原文已经显示过。
pub(super) enum RawState {
    Laid,
    Show,
    Skip,
    /// 光标所在的段落、标题：按排版显示，只显示光标接触到的标记。
    ///
    /// 规则见 `lume_markdown::reveal`。当编辑期间拆出多个块时逐块保持排版；
    /// 引用首行前留下的空引用行在 `leading_blanks` 中占位；光标位于段落之后的空行上时，
    /// 这些空行（原文起点，相对顶层块）在 `blanks` 中排一行，供光标定位。
    Reveal {
        leading_blanks: Vec<usize>,
        blocks: Vec<Block>,
        blanks: Vec<usize>,
    },
    /// 光标所在的分隔线，见 [`Cx::raw_rule`]。
    Rule,
}

/// 返回光标位于叶子块内容之后的空行上时需要排版的空行（原文起点，相对顶层块）。
///
/// 范围从内容之后的第一行到光标所在的行；在块末尾按回车后，光标位于这些行上。
pub(super) fn blanks(raw: &Raw) -> Vec<usize> {
    let text = raw.block.get(raw.leaf.clone()).unwrap_or_default();
    let caret = raw.caret.saturating_sub(raw.leaf.start).min(text.len());
    let content = text.trim_end().len();
    match text[content..].find('\n').map(|n| content + n + 1) {
        Some(first) if caret >= first => std::iter::once(first)
            .chain(
                text[first..caret]
                    .match_indices('\n')
                    .map(|(n, _)| first + n + 1),
            )
            .map(|at| raw.leaf.start + at)
            .collect(),
        _ => Vec::new(),
    }
}

/// 返回最后一个非空白行的行尾（不含 `\r`/`\n`，保留该行末尾的空格与制表符）；
/// 若全是水平空白则保留到第一个换行符之前，使输入行尾空格时仍可正常排版并推动光标。
fn content_end(text: &str) -> usize {
    let trimmed = text.trim_end().len();
    let end = match text[trimmed..].find('\n') {
        Some(rel) => trimmed + rel,
        None => text.len(),
    };
    text[..end].trim_end_matches('\r').len()
}

/// 返回光标所在的段落、标题按当前原文生成的块列表（见 `lume_markdown::reveal`）、
/// 引用首行之前的空引用行起点、段落之后的空行起点，以及组字是否已排入该块。
pub(super) fn reveal(raw: &Raw) -> (Vec<usize>, Vec<Block>, Vec<usize>, bool) {
    let before = &raw.block[..raw.leaf.start];
    let prefix = before
        .rsplit(['\n', '\r'])
        .next()
        .unwrap_or_default()
        .trim_start_matches([' ', '\t']);
    let before_quote = prefix.starts_with('>')
        && prefix.bytes().all(|c| matches!(c, b'>' | b' ' | b'\t'))
        && !raw
            .block
            .get(raw.leaf.clone())
            .unwrap_or_default()
            .trim()
            .is_empty();
    let start = raw.leaf.start - if before_quote { prefix.len() } else { 0 };
    let text = raw.block.get(start..raw.leaf.end).unwrap_or_default();
    let mut leading_blanks = Vec::new();
    let mut body_rel = 0;
    while let Some(nl) = text[body_rel..].find('\n') {
        let line = text[body_rel..body_rel + nl].trim_end_matches('\r');
        let next_rel = body_rel + nl + 1;
        if quote_blank_prefix(line).is_none() || text[next_rel..].trim().is_empty() {
            break;
        }
        leading_blanks.push(start + body_rel);
        body_rel = next_rel;
    }
    let body_start = start + body_rel;
    let body_text = &text[body_rel..];
    let quote_body = body_text.trim_start_matches([' ', '\t', '>']);
    // A callout opener displayed at its own source position must keep its line.
    let alert = quote_body.lines().next().is_some_and(|line| {
        [
            "[!NOTE]",
            "[!TIP]",
            "[!IMPORTANT]",
            "[!WARNING]",
            "[!CAUTION]",
        ]
        .iter()
        .any(|kind| line.trim_end().eq_ignore_ascii_case(kind))
    });
    let leading_quote = body_text.trim_start_matches([' ', '\t']).starts_with('>')
        && !quote_body.trim().is_empty()
        && !alert;
    let (content, blanks) = if let Some((row, _, _)) = raw.active_quote_blank() {
        let mut rows = vec![row];
        let mut first = row;
        for previous in raw.block[body_start..row].rsplit_terminator('\n') {
            if quote_blank_prefix(previous).is_none() {
                break;
            }
            first -= previous.len() + 1;
            rows.push(first);
        }
        rows.reverse();
        (content_end(&raw.block[body_start..first]), rows)
    } else {
        (content_end(body_text), blanks(raw))
    };
    let at = raw.caret.checked_sub(body_start).filter(|&c| c <= content);
    let preedit = raw.preedit.as_deref().filter(|_| at.is_some());
    let mut blocks = lume_markdown::reveal::reveal_blocks_with_line_breaks(
        &body_text[..content],
        at,
        preedit,
        leading_quote,
        raw.preserve_line_breaks,
    );
    for block in &mut blocks {
        if let Block::Paragraph(inline) | Block::Heading(_, inline) = block {
            inline.source = body_start;
        }
    }
    (leading_blanks, blocks, blanks, preedit.is_some())
}

impl Cx<'_, '_> {
    /// `block` 是否在光标所在的叶子块里（按块里第一处有原文对照的位置判断）。
    pub(super) fn raw_state(&mut self, block: &Block) -> RawState {
        let Some(raw) = &mut self.raw else {
            return RawState::Laid;
        };
        let start = match block {
            Block::Paragraph(inline) => (!inline.map.is_empty()).then_some(inline.source),
            Block::Heading(_, inline) => Some(inline.source),
            Block::Code { map, .. } => map.source(0),
            Block::Rule(at) => *at,
            Block::Table(_, rows, _) => rows
                .iter()
                .flatten()
                .find(|cell| !cell.map.is_empty())
                .or_else(|| rows.iter().flatten().next())
                .map(|cell| cell.source),
            _ => None,
        };
        match start {
            Some(start) if raw.leaf.start <= start && start <= raw.parsed_end => {
                if std::mem::replace(&mut raw.done, true) {
                    // HTML 块生成的其余各块排在代码框下方，作为该块的渲染结果。
                    return match raw.kind {
                        RawKind::Html => RawState::Laid,
                        _ => RawState::Skip,
                    };
                }
                // 表格永远保持所见即所得排版，只在光标所在的单元格按需要展开行内标记；
                // 光标落在分隔行或结构微调期间也不退化为源码。
                if let Block::Table(_, rows, _) = block {
                    self.cell = self.live_cell(rows);
                    return RawState::Laid;
                }
                if matches!(block, Block::Paragraph(_) | Block::Heading(..))
                    && let Some(raw) = self.raw.as_ref().filter(|r| r.kind == RawKind::Prose)
                {
                    let (leading_blanks, blocks, blanks, placed) = reveal(raw);
                    self.preedit |= placed;
                    return RawState::Reveal {
                        leading_blanks,
                        blocks,
                        blanks,
                    };
                }
                if matches!(block, Block::Rule(_)) {
                    return RawState::Rule;
                }
                RawState::Show
            }
            _ => RawState::Laid,
        }
    }

    /// 排一个引用块开头留出的空 `> ` 行列表，保持每行的正文高度与基线以便光标落位。
    pub(super) fn leading_quote_blanks(
        &mut self,
        leading: &[usize],
        x: f32,
        y: f32,
        env: Env,
        out: &mut Out,
    ) -> Flow {
        let Some(raw) = self.raw.as_ref() else {
            return Flow::default();
        };
        let size = self.base;
        let line_h = (size * self.line_height).round();
        let m = self.frame.metrics(FontKind::Body, size);
        let color = env.color;
        let mut top = y;
        let mut first_baseline = None;
        for &row_start in leading {
            let line = raw
                .block
                .get(row_start..)
                .and_then(|rest| rest.split('\n').next())
                .map(|s| s.trim_end_matches('\r'))
                .unwrap_or("");
            let prefix = quote_blank_prefix(line).unwrap_or(0);
            let source = u32::try_from(row_start + prefix).unwrap_or(0);
            let baseline = top + (line_h - m.ascent - m.descent) / 2.0 + m.ascent;
            if first_baseline.is_none() {
                first_baseline = Some(baseline);
            }
            out.items.push(Item::Text {
                x,
                baseline,
                text: "".into(),
                font: FontKind::Body,
                faux: Faux::default(),
                size,
                color,
                span: Some(Span {
                    preedit: false,
                    start: self.chars,
                    advances: Arc::new([]),
                    lead_shift: 0.0,
                    rtl: false,
                    source: Some(source),
                    jumps: None,
                }),
            });
            self.text.push('\n');
            self.chars += 1;
            top += line_h;
        }
        Flow {
            height: top - y,
            first_baseline,
            first_marker_baseline: None,
        }
    }

    /// 返回光标所在的表格（`rows` 是解析出的各行）里光标所在的单元格。
    ///
    /// 按现在的原文切分（见 `lume_markdown::cells`）；光标在表头下面那一行或列数尚未
    /// 对齐时返回 `None`，表格仍按所见即所得绘制而不退化为源码。
    pub(crate) fn live_cell(&self, rows: &[Vec<Inline>]) -> Option<LiveCell> {
        use lume_markdown::cells;
        let raw = self.raw.as_ref()?;
        let text = raw.block.get(raw.leaf.clone())?;
        let mut start = raw.leaf.start;
        let mut row = 0;
        let mut found = None;
        for line in text.split('\n') {
            let end = start + line.len();
            let here = (start..=end).contains(&raw.caret);
            if cells::is_delimiter(line) {
                if here {
                    return None;
                }
            } else if !line.trim().is_empty() {
                if here {
                    let expected_cols = rows.get(row).map_or(0, Vec::len);
                    let cells = cells::cells_for_columns(line, expected_cols);
                    if cells.is_empty() {
                        return None;
                    }
                    let col = cells
                        .iter()
                        .position(|c| raw.caret - start <= c.segment.end)
                        .unwrap_or(cells.len().saturating_sub(1));
                    let segment = &cells[col].segment;
                    found = Some((row, col, start + segment.start..start + segment.end));
                    break;
                }
                row += 1;
            }
            start = end + 1;
        }
        let (r, c, range) = found?;
        (r < rows.len() && c < rows[r].len()).then_some((r, c, range))
    }

    /// 排版光标所在叶子块的原文。
    ///
    /// 公式、mermaid 图和 HTML 的下方另外绘制渲染结果，编辑时可以直接查看效果。
    /// `$$` 与 `math` 代码块直接根据当前原文实时排版公式；HTML 等其它块沿用最近一次解析结果。
    pub fn raw_with_preview(
        &mut self,
        block: &Block,
        x: f32,
        y: f32,
        width: f32,
        env: Env,
        out: &mut Out,
    ) -> Flow {
        let can_patch = env.depth == 0
            && x == 0.0
            && y == 0.0
            && out.items.is_empty()
            && self.raw.as_ref().is_some_and(|r| {
                matches!(&r.kind, RawKind::Fenced(lang) if !matches!(&**lang, "mermaid" | "latex" | "math"))
            });
        let flow = if can_patch {
            if let Some(RawKind::Fenced(lang)) = self.raw.as_ref().map(|r| r.kind.clone()) {
                self.raw_box_into(&lang, x, y, width, true, out)
            } else {
                self.raw(x, y, width, &mut out.items)
            }
        } else {
            self.raw(x, y, width, &mut out.items)
        };
        let boxed = self
            .raw
            .as_ref()
            .is_some_and(|r| matches!(r.kind, RawKind::Fenced(_) | RawKind::Html));
        let gap = (self.base * 0.75).round();
        // 代码框自带底色，与下方的渲染结果之间不再绘制分隔线。
        let below = if boxed {
            y + flow.height + gap
        } else {
            y + flow.height + gap * 2.0 + 1.0
        };
        let is_live_math = matches!(block, Block::Math(..))
            || self.raw.as_ref().is_some_and(
                |r| matches!(&r.kind, RawKind::Fenced(lang) if matches!(&**lang, "latex" | "math")),
            );
        let live_tex = if is_live_math {
            self.raw.as_ref().and_then(live_math_tex)
        } else {
            None
        };
        let html = self.raw.as_ref().is_some_and(|r| r.kind == RawKind::Html);
        let first = out.items.len() as u32;
        let preview = if let Some((tex, source)) = live_tex {
            (!tex.trim().is_empty()).then(|| {
                let saved = self.raw.take();
                let flow = self.math_block(&tex, source, x, below, width, env, out);
                self.raw = saved;
                flow
            })
        } else {
            match block {
                Block::Math(..) => self.preview(block, x, below, width, env, out),
                Block::Code {
                    lang, text, fence, ..
                } if lang == "mermaid" => self.diagram(
                    text,
                    fence.and_then(|f| u32::try_from(f).ok()),
                    x,
                    below,
                    width,
                    env,
                    out,
                ),
                _ if html => self.preview(block, x, below, width, env, out),
                _ => None,
            }
        };
        let Some(preview) = preview.filter(|p| p.height > 0.0) else {
            return flow;
        };
        out.preview = Some((first, below));
        if !boxed {
            // 原文与渲染结果之间绘制一条细分隔线。
            out.items.push(Item::Fill {
                rect: Rect::new(x, y + flow.height + gap, width, 1.0),
                color: self.colors.border,
                radius: 0.0,
            });
        }
        Flow {
            height: below + preview.height - y,
            first_baseline: flow.first_baseline,
            first_marker_baseline: flow.first_marker_baseline,
        }
    }

    /// 在 `(x, y)` 处按排版显示 `block`（不显示原文），作为原文下方的渲染结果。
    pub(super) fn preview(
        &mut self,
        block: &Block,
        x: f32,
        y: f32,
        width: f32,
        env: Env,
        out: &mut Out,
    ) -> Option<Flow> {
        let raw = self.raw.take();
        let flow = self.block(block, x, y, width, env, out);
        self.raw = raw;
        Some(flow)
    }

    /// 排版光标所在叶子块的原文（见 [`Raw`]）。
    ///
    /// 代码、公式、HTML 放入代码框（见 `Cx::raw_box`）；其余块使用等宽字体并按 Markdown 着色，
    /// 保留原有换行，过长时在字符之间折行。每段文字的原文位置即其在原文中的位置。
    pub fn raw(&mut self, x: f32, y: f32, width: f32, out: &mut Vec<Item>) -> Flow {
        let Some(raw) = &self.raw else {
            return Flow::default();
        };
        match &raw.kind {
            RawKind::Fenced(lang) => {
                let lang = lang.clone();
                return self.raw_box(&lang, x, y, width, out);
            }
            RawKind::Html => return self.raw_box("html", x, y, width, out),
            RawKind::Prose | RawKind::Plain => {}
        }
        let (block, leaf) = (Arc::clone(&raw.block), raw.leaf.clone());
        let text = block.get(leaf.clone()).unwrap_or_default();
        let size = self.base * self.style.code_scale;
        let line_h = (size * self.style.code_line_height).round();
        let m = self.frame.metrics(FontKind::Mono, size);
        let row = Row {
            room: width.max(size),
            size,
            line_h,
            ascent: m.ascent,
            descent: m.descent,
        };
        let language = lume_syntax::find("markdown");
        let mut state = lume_syntax::LineState::default();
        let (mut top, mut first_baseline) = (y, None);
        let mut start = leaf.start;
        for line in text.split('\n') {
            let source = u32::try_from(start).unwrap_or(0);
            start += line.len() + 1;
            let piece = self.code_piece(line, source, "markdown", language, &mut state, row);
            first_baseline.get_or_insert(top + piece.first_baseline.unwrap_or(0.0));
            self.paste(&piece, x, top, source, out);
            top += piece.height;
        }
        Flow {
            height: top - y,
            first_baseline,
            first_marker_baseline: None,
        }
    }

    /// 排版光标所在的分隔线：原文（`---`）以次要色写在左侧，分隔线从原文之后画到右边缘。
    ///
    /// 高度与排版后的分隔线相同，原文的一行在分隔线上下的外边距中垂直居中：光标移入、移出
    /// 分隔线时其下方的内容不移动，修改原文时仍可看出这是一条分隔线。
    pub(super) fn raw_rule(&mut self, x: f32, y: f32, width: f32, env: Env, out: &mut Out) -> Flow {
        let h = self.style.hr_height;
        let flow = Flow {
            height: h,
            ..Flow::default()
        };
        let Some(raw) = &self.raw else {
            return flow;
        };
        let (block, leaf) = (Arc::clone(&raw.block), raw.leaf.clone());
        let text = block.get(leaf.clone()).unwrap_or_default();
        let mut leading = Vec::new();
        let mut body_rel = 0;
        while let Some(nl) = text[body_rel..].find('\n') {
            let candidate = text[body_rel..body_rel + nl].trim_end_matches('\r');
            let next_rel = body_rel + nl + 1;
            if quote_blank_prefix(candidate).is_none() || text[next_rel..].trim().is_empty() {
                break;
            }
            leading.push(leaf.start + body_rel);
            body_rel = next_rel;
        }
        let lead = if leading.is_empty() {
            Flow::default()
        } else {
            self.leading_quote_blanks(&leading, x, y, env, out)
        };
        let rule_y = y + lead.height;
        let line = text[body_rel..]
            .split('\n')
            .next()
            .unwrap_or_default()
            .trim_end_matches('\r');
        let size = self.base * self.style.code_scale;
        let m = self.frame.metrics(FontKind::Mono, size);
        let row = Row {
            room: width.max(size),
            size,
            line_h: (size * self.style.code_line_height).round(),
            ascent: m.ascent,
            descent: m.descent,
        };
        let language = lume_syntax::find("markdown");
        let mut state = lume_syntax::LineState::default();
        let source = u32::try_from(leaf.start + body_rel).unwrap_or(0);
        let piece = self.code_piece(line, source, "markdown", language, &mut state, row);
        let first = out.items.len();
        self.paste(
            &piece,
            x,
            rule_y + (h - piece.height) / 2.0,
            source,
            &mut out.items,
        );
        let mut right = x;
        for item in &mut out.items[first..] {
            right = right.max(item.span_x().1);
            if let Item::Text { color, .. } = item {
                *color = self.colors.link;
            }
        }
        let gap = (self.base * 0.6).round();
        if right + gap < x + width {
            out.items.push(Item::Fill {
                rect: Rect::new(right + gap, rule_y, x + width - right - gap, h),
                color: self.colors.border,
                radius: 0.0,
            });
        }
        Flow {
            height: lead.height + h,
            first_baseline: lead.first_baseline,
            first_marker_baseline: None,
        }
    }

    /// 将光标所在的代码、公式或 HTML 块的原文放入代码框，内容按 `lang` 着色。
    ///
    /// 代码框的底色、边距、字号与排版后的代码块相同；框后光标所在的空行排在框外。围栏行只在
    /// 光标位于其上时显示，并以较淡的颜色绘制。因此点击进入代码块时外观不变、文字不移动；
    /// 用 ←→ 移出内容首尾时显示围栏，可以修改语言标识。
    pub(super) fn raw_box(
        &mut self,
        lang: &str,
        x: f32,
        y: f32,
        width: f32,
        out: &mut Vec<Item>,
    ) -> Flow {
        let mut tmp = Out {
            items: std::mem::take(out),
            ..Out::default()
        };
        let flow = self.raw_box_into(lang, x, y, width, false, &mut tmp);
        *out = tmp.items;
        flow
    }

    pub(super) fn raw_box_into(
        &mut self,
        lang: &str,
        x: f32,
        y: f32,
        width: f32,
        record_patch: bool,
        out: &mut Out,
    ) -> Flow {
        let Some(raw) = &self.raw else {
            return Flow::default();
        };
        let (block, leaf) = (Arc::clone(&raw.block), raw.leaf.clone());
        let fenced = matches!(raw.kind, RawKind::Fenced(_));
        let code_block = fenced && !matches!(lang, "mermaid" | "latex" | "math");
        let blanks = blanks(raw);
        let text = block.get(leaf.clone()).unwrap_or_default();
        let text = &text[..text.trim_end().len()];
        let pad = self.base;
        let size = self.base * self.style.code_scale;
        let m = self.frame.metrics(FontKind::Mono, size);
        let count = text.split('\n').count();
        let body_count = if fenced {
            text.split('\n')
                .enumerate()
                .filter(|&(i, line)| !(count > 1 && (i == 0 || (i + 1 == count && is_fence(line)))))
                .count()
                .max(1)
        } else {
            count.max(1)
        };
        let gutter = if code_block && self.line_numbers {
            (body_count.to_string().len() + 1) as f32 * m.cell
        } else {
            0.0
        };
        let header = self.code_header_spec(code_block);
        let header_h = header.map_or(0.0, |(_, h)| h);
        let row = Row {
            room: (width - pad * 2.0 - gutter).max(size),
            size,
            line_h: (size * self.style.code_line_height).round(),
            ascent: m.ascent,
            descent: m.descent,
        };
        let language = lume_syntax::resolve_fence(lang);
        let markdown = lume_syntax::find("markdown");
        let mut state = lume_syntax::LineState::default();
        let bg_at = out.items.len();
        // 先占位底色矩形，避免排完数万行后 `Vec::insert(0, ...)` 整体搬移所有项。
        out.items.push(Item::Fill {
            rect: Rect::new(x, y, width, 0.0),
            color: self.colors.code_block,
            radius: self.style.code_radius,
        });
        let (mut top, mut first_baseline) = (y + header_h + pad, None);
        let mut start = leaf.start;
        let record = record_patch
            && self.style.code == lume_theme::CodeStyle::Flat
            && self.colors.elements.code_border.is_none()
            && header.is_none()
            && gutter == 0.0
            && code_block
            && count >= block::HUGE_CODE_LINES
            && blanks.is_empty();
        let mut line_spans = if record {
            Vec::with_capacity(count)
        } else {
            Vec::new()
        };
        let caret = raw.caret;
        let mut body_line_num = 0usize;
        for (i, line) in text.split('\n').enumerate() {
            let source = u32::try_from(start).unwrap_or(0);
            let source_end = u32::try_from(start + line.len()).unwrap_or(0);
            let here = (start..=start + line.len()).contains(&caret);
            start += line.len() + 1;
            // 第一行，以及（行数不少于两行且确为围栏时）最后一行是围栏，按 Markdown 着色。
            let fence = fenced && count > 1 && (i == 0 || (i + 1 == count && is_fence(line)));
            if !fence {
                body_line_num += 1;
            }
            let line_top = top;
            let item_start = out.items.len() as u32;
            let tb_start = self.text.len();
            let ch_start = self.chars;
            if fence && !here {
                if record {
                    line_spans.push(block::CodeLineSpan {
                        items: item_start..item_start,
                        text_bytes: tb_start..tb_start,
                        chars: ch_start..ch_start,
                        source_start: source,
                        source_end,
                        top: line_top,
                        height: 0.0,
                        end_state: state,
                        fence,
                        shown: false,
                    });
                }
                continue;
            }
            let piece = if fence {
                let mut fence_state = lume_syntax::LineState::default();
                self.code_piece(line, source, "markdown", markdown, &mut fence_state, row)
            } else {
                self.code_piece(line, source, lang, language, &mut state, row)
            };
            let baseline = top + piece.first_baseline.unwrap_or(0.0);
            first_baseline.get_or_insert(baseline);
            if gutter > 0.0 && !fence {
                let number = body_line_num.to_string();
                let w = number.len() as f32 * m.cell;
                out.items.push(Item::Text {
                    x: x + pad + gutter - m.cell - w,
                    baseline,
                    text: number.into(),
                    font: FontKind::Mono,
                    faux: Faux::default(),
                    size,
                    color: self
                        .colors
                        .muted
                        .readable(self.colors.code_block, 4.5)
                        .alpha(0.62),
                    span: None,
                });
            }
            let at = out.items.len();
            self.paste(&piece, x + pad + gutter, top, source, &mut out.items);
            if fence {
                // 围栏标记以强调色绘制，与标题及行内源码符号保持一致。
                let syntax = self.colors.link;
                for item in &mut out.items[at..] {
                    if let Item::Text { color, .. } = item {
                        *color = syntax;
                    }
                }
            }
            top += piece.height;
            if record {
                line_spans.push(block::CodeLineSpan {
                    items: item_start..out.items.len() as u32,
                    text_bytes: tb_start..self.text.len(),
                    chars: ch_start..self.chars,
                    source_start: source,
                    source_end,
                    top: line_top,
                    height: piece.height,
                    end_state: state,
                    fence,
                    shown: true,
                });
            }
        }
        let height = top + pad - y;
        let rect = Rect::new(x, y, width, height);
        out.items[bg_at] = Item::Fill {
            rect,
            color: self.colors.code_block,
            radius: self.style.code_radius,
        };
        if let Some((color, header_h)) = header {
            self.push_code_header(
                x,
                y,
                width,
                header_h,
                color,
                pad,
                lang,
                language,
                bg_at,
                &mut out.items,
            );
        }
        if gutter > 0.0 {
            let divider = x + pad + gutter - m.cell * 0.5;
            out.items.push(Item::path(
                vec![Stroke::Line(divider, y + header_h + pad, divider, top)],
                1.0,
                self.colors.border,
            ));
        }
        self.code_border(rect, &mut out.items);
        // 代码块在编辑时同样显示复制按钮，复制围栏之间的代码（直接按字节切片，避免拷贝整块行表）。
        let mut code_item = None;
        if code_block {
            let body = block::fenced_body(text);
            code_item = Some(out.items.len() as u32);
            out.items.push(Item::Code {
                rect,
                text: body.into(),
                lang: lang.into(),
                fence: Some(u32::try_from(leaf.start).unwrap_or(0)),
                diagram: false,
            });
        }
        if record {
            out.patch = Some(Box::new(block::PatchIndex::CodeBox(block::CodeBoxPatch {
                lang: lang.into(),
                width,
                pad,
                row,
                bg_item: bg_at as u32,
                code_item,
                lines: line_spans,
                raw_len: text.len(),
                leaf_start: leaf.start,
            })));
        }
        let mut blank_out = Out::default();
        let extra = self.blank_lines(&blanks, x, y + height, width, &mut blank_out);
        out.items.append(&mut blank_out.items);
        Flow {
            height: height + extra,
            first_baseline,
            first_marker_baseline: None,
        }
    }
}
