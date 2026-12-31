// Modified by the Nami project from Plinth v0.0.8 (Apache-2.0).
//! 内置主题目录：浅色与深色各保留三套精选 Lume 配色。

use super::*;

/// 一个可以选的主题：配置文件中的 id 与对应的配色。
///
/// `id` 是配置文件中的稳定标识，改名时保持不变；配色由本项目定义，并按需要的对比度调整过。
pub struct ThemeEntry {
    /// 配置文件中的主题 id（如 `lume-night`）。
    pub id: &'static str,
    /// 带官方命名空间的配置标识。
    pub canonical_id: &'static str,
    /// 主题的展示名称。
    pub name: &'static str,
    /// 主题的配色。
    pub palette: &'static Palette,
}

const fn entry(
    id: &'static str,
    canonical_id: &'static str,
    name: &'static str,
    palette: &'static Palette,
) -> ThemeEntry {
    ThemeEntry {
        id,
        canonical_id,
        name,
        palette,
    }
}

/// 可选的浅色主题，第一个是默认的：晴昼、宣纸、晨雾。
pub static LIGHT_THEMES: [ThemeEntry; 3] = [
    entry("lume-day", "lume.day", "Lume Day", &LUME_DAY),
    entry("lume-paper", "lume.paper", "Lume Paper", &LUME_PAPER),
    entry("lume-mist", "lume.mist", "Lume Mist", &LUME_MIST),
];

/// 可选的深色主题，第一个是默认的：夜航、远山、墨砚。
pub static DARK_THEMES: [ThemeEntry; 3] = [
    entry("lume-night", "lume.night", "Lume Night", &LUME_NIGHT),
    entry("lume-slate", "lume.slate", "Lume Slate", &LUME_SLATE),
    entry("lume-ink", "lume.ink", "Lume Ink", &LUME_INK),
];

/// 深色（`dark`）或浅色主题的列表。
pub fn themes(dark: bool) -> &'static [ThemeEntry] {
    if dark { &DARK_THEMES } else { &LIGHT_THEMES }
}

/// 名为 `id` 的深色（`dark`）或浅色主题在列表里的位置；没写或不认识时是默认的（0）。
pub fn theme_index(dark: bool, id: Option<&str>) -> usize {
    let Some(id) = id else {
        return 0;
    };
    if let Some(index) = themes(dark)
        .iter()
        .position(|t| t.id == id || t.canonical_id == id)
    {
        return index;
    }
    match (dark, id) {
        (false, "lume.lume-paper" | "paper") => 1,
        (false, "mist" | "vermilion" | "lume.vermilion") => 2,
        (true, "dusk" | "lume.dusk") => 1,
        (true, "ink" | "ember" | "lume.ember") => 2,
        _ => 0,
    }
}
