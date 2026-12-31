// Modified by the Nami project from Plinth v0.0.8 (Apache-2.0).
//! Markdown 的扩展行内成对标记（`==高亮==`、`~下标~`、`^上标^`）：
//! 把成对标记之间的文字标上 [`Style::MARK`] / [`Style::SUB`] / [`Style::SUP`]，标记本身不进文字。
//!
//! pulldown-cmark 不认识这些扩展标记，标记原样留在行内文字里；这里在文字排好之后去掉它们，样式段
//! 和原文对照随之修剪，光标、选区和删除仍然作用于原文。可编辑的预览中，光标触及对应片段时
//! 显示两侧标记（见 [`super::reveal`]）。

use std::ops::Range;

use super::{Inline, Run, SourceMap, Style};

/// 一对扩展行内标记：开头和收尾在文字中的范围。
pub(super) type Pair = [Range<usize>; 2];

/// 返回 `text` 中 `==高亮==` 的一对对标记，按先后排列。
pub(super) fn pairs(text: &str, inside: impl Fn(usize) -> bool) -> Vec<Pair> {
    pairs_for(text, b"==", false, inside)
}

/// 返回 `text` 中 `~下标~` 与 `^上标^` 的所有扩展成对标记（按先后排列）。
pub(super) fn script_pairs(text: &str, inside: impl Fn(usize) -> bool) -> Vec<Pair> {
    let mut out = pairs_for(text, b"~", true, &inside);
    out.extend(pairs_for(text, b"^", true, &inside));
    out.sort_unstable_by_key(|p| p[0].start);
    out
}

/// 扫描单个独立成对标记（前后不能紧邻同字符；`no_whitespace` 时内容中不允许任何空白；
/// `^` 前紧邻 `[` 时跳过以避让脚注 `[^id]`）。
fn pairs_for(
    text: &str,
    marker: &[u8],
    no_whitespace: bool,
    inside: impl Fn(usize) -> bool,
) -> Vec<Pair> {
    let bytes = text.as_bytes();
    let mlen = marker.len();
    let ch = marker[0];
    let mut marks = Vec::new();
    let mut i = 0;
    while i + mlen <= bytes.len() {
        if &bytes[i..i + mlen] == marker && !inside(i) {
            let prev_same = i > 0 && bytes[i - 1] == ch;
            let next_same = bytes.get(i + mlen) == Some(&ch);
            let footnote_caret = ch == b'^' && i > 0 && bytes[i - 1] == b'[';
            if !prev_same && !next_same && !footnote_caret {
                marks.push(i);
            }
            i += mlen;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    let mut k = 0;
    while k + 1 < marks.len() {
        let (open, close) = (marks[k], marks[k + 1]);
        let content = &text[open + mlen..close];
        let valid = !content.is_empty()
            && !content.starts_with(char::is_whitespace)
            && !content.ends_with(char::is_whitespace)
            && (!no_whitespace || !content.chars().any(char::is_whitespace));
        if valid {
            out.push([open..open + mlen, close..close + mlen]);
            k += 2;
        } else {
            k += 1;
        }
    }
    out
}

/// 把 `inline` 里的 `==高亮==`、`~下标~`、`^上标^` 标成对应样式，并去掉两侧标记。
pub(super) fn apply(inline: &mut Inline, source: &str) {
    apply_marker(inline, source, b"==", Style::MARK, false);
    apply_marker(inline, source, b"~", Style::SUB, true);
    apply_marker(inline, source, b"^", Style::SUP, true);
}

fn apply_marker(inline: &mut Inline, source: &str, marker: &[u8], flag: u16, no_whitespace: bool) {
    let ch = marker[0] as char;
    if !inline.text.contains(ch) {
        return;
    }
    let styles: Vec<(Range<usize>, Style)> = inline.runs().collect();
    // 行内代码、公式和转义标记是文字。链接文字本身是地址的一部分时同样保留原样。
    let literal = |at: usize| {
        let Some((range, style)) = styles.iter().find(|(range, _)| range.contains(&at)) else {
            return false;
        };
        let address = (style.link as usize)
            .checked_sub(1)
            .and_then(|k| inline.links.get(k));
        style.has(Style::CODE)
            || style.has(Style::MATH)
            || address.is_some_and(|url| url.contains(&inline.text[range.clone()]))
            || !in_source(inline, source, at, marker)
    };
    let found = pairs_for(&inline.text, marker, no_whitespace, literal);
    if found.is_empty() {
        return;
    }

    // 去掉的标记和保留的文字段。
    let removed: Vec<Range<usize>> = found.iter().flatten().cloned().collect();
    let mut keep = Vec::with_capacity(removed.len() + 1);
    let mut at = 0;
    for range in &removed {
        if at < range.start {
            keep.push(at..range.start);
        }
        at = range.end;
    }
    if at < inline.text.len() {
        keep.push(at..inline.text.len());
    }

    // 文字：去掉标记，保留的段按原顺序接起来。
    let old = std::mem::take(&mut inline.text);
    let mut text = String::with_capacity(old.len());
    for range in &keep {
        text.push_str(&old[range.clone()]);
    }

    // 样式段：按保留的段切开，落在标记之间的一段加上对应样式标志。
    let mut runs: Vec<Run> = Vec::with_capacity(styles.len() + found.len());
    let mut end = 0;
    for piece in &keep {
        let mut start = piece.start;
        for (range, style) in &styles {
            let (from, to) = (start.max(range.start), piece.end.min(range.end));
            if from >= to {
                continue;
            }
            let mut style = *style;
            if found
                .iter()
                .any(|pair| pair[0].end <= from && to <= pair[1].start)
            {
                style.flags |= flag;
            }
            end += to - from;
            match runs.last_mut() {
                Some(last) if last.style == style => last.end = end,
                _ => runs.push(Run { end, style }),
            }
            start = to;
            if start >= piece.end {
                break;
            }
        }
    }

    // 原文对照：每个保留的段取它与各段的交集。
    let shift = |at: usize| {
        let cut: usize = removed
            .iter()
            .filter(|range| range.start < at)
            .map(|range| range.end.min(at) - range.start)
            .sum();
        at - cut
    };
    let mut map = SourceMap::default();
    for (from, source, len) in inline.map.iter_spans() {
        let to = from + len;
        if from == to {
            map.push(shift(from), source, 0);
            continue;
        }
        for piece in &keep {
            let (start, end) = (from.max(piece.start), to.min(piece.end));
            if start >= end {
                continue;
            }
            map.push(shift(start), source + (start - from), end - start);
        }
    }

    inline.text = text;
    inline.runs = runs;
    inline.map = map;
}

/// 文字中 `at` 处的标记在原文中是否同样是字面 `marker`，且未被反斜杠转义。
fn in_source(inline: &Inline, source: &str, at: usize, marker: &[u8]) -> bool {
    let Some(start) = inline.map.source(at) else {
        return false;
    };
    source.as_bytes().get(start..start + marker.len()) == Some(marker) && !escaped(source, start)
}

/// 原文 `source` 中字节偏移 `at` 处的字符是否被反斜杠转义：之前紧邻奇数个反斜杠。
///
/// 偶数个反斜杠两两组成转义的反斜杠，其后的字符不受影响。
pub(super) fn escaped(source: &str, at: usize) -> bool {
    let slashes = source.as_bytes()[..at]
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count();
    slashes % 2 == 1
}
