//! Pure-Rust plugin host, manifest loader, and contribution registry for Lume.
//!
//! Keeps core Lume lightweight and decoupled from optional extensions such as
//! external syntax/UI theme packs and workspace tool plugins (e.g., Git workflows).
//! This crate is strictly free of windowing (`winit`) dependencies.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use lume_theme::Rgba;
use serde::{Deserialize, Serialize};

/// Semantic 13-slot syntax color palette provided by a theme plugin (or built-in default).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyntaxPalette {
    /// Default code foreground.
    pub text: Rgba,
    /// Comments and doc comments.
    pub comment: Rgba,
    /// Language keywords and control flow.
    pub keyword: Rgba,
    /// String literals and inserted diff lines.
    pub string: Rgba,
    /// Numeric literals and built-in constants.
    pub number: Rgba,
    /// Function and method identifiers, headings, links.
    pub function: Rgba,
    /// Type names, traits, attributes, warnings.
    pub type_name: Rgba,
    /// Variables, properties, tags, deleted diff lines.
    pub variable: Rgba,
    /// Operators, escapes, decorators, emphasis.
    pub operator: Rgba,
    /// Optional code block surface background override.
    pub block_bg: Option<Rgba>,
    /// Optional code block header background override.
    pub header_bg: Option<Rgba>,
}

/// High-level category of a Lume plugin package.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    /// Supplies external color/syntax themes.
    Theme,
    /// Supplies workspace commands, panels, or status bar integrations (e.g., Git).
    #[default]
    Tool,
    /// Supplies both themes and interactive workspace tools.
    Hybrid,
}

/// External theme pack entry declared inside a plugin manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeContribution {
    /// Unique theme identifier within the plugin (e.g., `tokyo-night`).
    pub id: String,
    /// Display name shown in Preferences / Command Palette.
    pub name: String,
    /// Short one-line style description.
    #[serde(default)]
    pub tagline: String,
    /// Relative path inside the plugin directory pointing to the theme TOML/JSON file.
    pub path: String,
}

/// Command entry contributed by a tool plugin to the Spotlight Command Palette.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandContribution {
    /// Stable command identifier (e.g., `git.status`).
    pub id: String,
    /// Display label shown in the Command Palette.
    pub title: String,
    /// Optional shortcut hint label (display only).
    #[serde(default)]
    pub shortcut: String,
    /// Extra search keywords for Spotlight fuzzy filtering.
    #[serde(default)]
    pub keywords: String,
    /// Optional executable or subcommand action descriptor for external CLI tool plugins.
    #[serde(default)]
    pub exec: Vec<String>,
}

/// Docked or floating panel position requested by a tool plugin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelPosition {
    /// Left Explorer island tab/section.
    #[default]
    Left,
    /// Right Inspector island tab/section.
    Right,
}

/// Interactive widget kind rendered inside a declarative plugin panel section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelSectionKind {
    /// Horizontal strip of compact action buttons.
    ActionBar,
    /// Single-line text input paired with a submit button (`{input}` placeholder).
    InputForm,
    /// Refreshable output line list with optional per-row actions and file opening.
    #[default]
    List,
}

/// Compact button rendered inside an [`PanelSectionKind::ActionBar`] section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelActionButton {
    /// Unique action identifier.
    pub id: String,
    /// Compact label displayed on the button.
    pub label: String,
    /// Direct argv executable command invoked in the active workspace root.
    #[serde(default)]
    pub exec: Vec<String>,
    /// Highlights this action with the system accent when `true`.
    #[serde(default)]
    pub primary: bool,
}

/// Semantic color tone for a plugin-contributed Explorer file status badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecorationTone {
    /// Neutral accent badge.
    #[default]
    Info,
    /// Added or untracked file (green).
    Added,
    /// Modified file (amber).
    Modified,
    /// Deleted or conflicted file (red).
    Deleted,
    /// Renamed or copied file (blue).
    Renamed,
}

/// Visual rendering mode for a declarative plugin output preview sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreviewFormat {
    /// Monospaced plain text output with line numbers.
    #[default]
    Plain,
    /// Unified patch / diff highlighting (`+` added, `-` removed, `@@` hunk header).
    Diff,
}

/// Declarative file-tree status badge provider contributed by a workspace tool plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDecorationContribution {
    /// Unique provider identifier (e.g., `git.file-status`).
    pub id: String,
    /// Direct argv command executed in workspace root emitting `XY <path>` lines.
    #[serde(default)]
    pub exec: Vec<String>,
}

/// Per-row quick action rendered on the right side of a [`PanelSectionKind::List`] row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelItemAction {
    /// Unique row action identifier.
    pub id: String,
    /// Short badge text shown on the row button (e.g., `+`, `-`, `Diff`).
    pub label: String,
    /// Direct argv executable command supporting `{item}`, `{item_head}`, and `{item_tail}`.
    #[serde(default)]
    pub exec: Vec<String>,
    /// When `true`, stdout is presented in a scrollable Liquid Glass preview sheet.
    #[serde(default)]
    pub preview: bool,
    /// Rendering mode used when `preview` is `true`.
    #[serde(default)]
    pub preview_format: PreviewFormat,
    /// Optional preview modal title template supporting `{item_head}` and `{item_tail}`.
    #[serde(default)]
    pub preview_title: String,
}

fn default_max_items() -> usize {
    30
}

/// One declarative UI section inside a [`PanelContribution`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelSectionContribution {
    /// Unique section identifier within the panel.
    pub id: String,
    /// Section heading text.
    pub title: String,
    /// Section widget kind (`action-bar`, `input-form`, `list`).
    #[serde(default)]
    pub kind: PanelSectionKind,
    /// Command executed to populate a `List` or submit an `InputForm`.
    #[serde(default)]
    pub exec: Vec<String>,
    /// Placeholder text shown in an `InputForm` field.
    #[serde(default)]
    pub placeholder: String,
    /// Submit button label for an `InputForm`.
    #[serde(default)]
    pub submit_label: String,
    /// Quiet fallback label shown when a `List` produces no rows.
    #[serde(default)]
    pub empty_text: String,
    /// Maximum lines retained for a `List` section.
    #[serde(default = "default_max_items")]
    pub max_items: usize,
    /// Whether clicking a `List` row attempts to open `{item_tail}` as a workspace file.
    #[serde(default)]
    pub open_file_on_click: bool,
    /// Optional argv command executed when clicking a `List` row to display output in a preview sheet.
    #[serde(default)]
    pub click_preview_exec: Vec<String>,
    /// Rendering mode for `click_preview_exec` output.
    #[serde(default)]
    pub click_preview_format: PreviewFormat,
    /// Optional modal title template for `click_preview_exec` (supports `{item_head}` / `{item_tail}`).
    #[serde(default)]
    pub click_preview_title: String,
    /// Optional prefix (e.g., `"* "`) used to visually highlight active rows in a `List`.
    #[serde(default)]
    pub highlight_prefix: String,
    /// Action buttons for an `ActionBar` section.
    #[serde(default)]
    pub actions: Vec<PanelActionButton>,
    /// Per-row quick actions for a `List` section.
    #[serde(default)]
    pub item_actions: Vec<PanelItemAction>,
}

/// Sidebar/inspector panel contributed by a workspace tool plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelContribution {
    /// Unique panel identifier (e.g., `git.changes`).
    pub id: String,
    /// Display tab/section title.
    pub title: String,
    /// Logical icon name (`git-branch`, `folder`, `code`, `info`, etc.).
    #[serde(default)]
    pub icon: String,
    /// Preferred side island slot.
    #[serde(default)]
    pub position: PanelPosition,
    /// Declarative sections rendered inside this panel by the desktop host.
    #[serde(default)]
    pub sections: Vec<PanelSectionContribution>,
}

/// Status bar badge contributed by a plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusItemContribution {
    /// Unique item identifier.
    pub id: String,
    /// Fallback or static display text (e.g., `Git`).
    pub label: String,
    /// Optional logical icon name (`git-branch`, `blocks`, `code`, etc.).
    #[serde(default)]
    pub icon: String,
    /// Optional CLI command executed in workspace root whose first non-empty output line updates the badge.
    #[serde(default)]
    pub exec: Vec<String>,
    /// Optional panel ID toggled when this status item is clicked.
    #[serde(default)]
    pub panel: Option<String>,
    /// Optional command ID invoked when clicked (used when `panel` is `None`).
    #[serde(default)]
    pub command: Option<String>,
}

/// Extension points declared by a plugin manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginContributions {
    /// Contributed syntax/UI theme packs.
    #[serde(default)]
    pub themes: Vec<ThemeContribution>,
    /// Contributed Spotlight commands.
    #[serde(default)]
    pub commands: Vec<CommandContribution>,
    /// Contributed side-island panels.
    #[serde(default)]
    pub panels: Vec<PanelContribution>,
    /// Contributed status bar items.
    #[serde(default)]
    pub status_items: Vec<StatusItemContribution>,
    /// Contributed Explorer file-tree badge providers.
    #[serde(default)]
    pub file_decorations: Vec<FileDecorationContribution>,
}

/// Decoded plugin manifest (`plugin.toml` or `plugin.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Manifest format version (currently `1`).
    #[serde(default = "default_manifest_version")]
    pub manifest_version: u32,
    /// Unique reverse-DNS or kebab-case plugin identifier (e.g., `lume.theme.tokyo-night`).
    pub id: String,
    /// Human-readable plugin display name.
    pub name: String,
    /// Semantic version string.
    #[serde(default = "default_version")]
    pub version: String,
    /// Optional author or organization.
    #[serde(default)]
    pub author: String,
    /// Short description shown in the Plugins settings panel.
    #[serde(default)]
    pub description: String,
    /// Plugin category.
    #[serde(default)]
    pub kind: PluginKind,
    /// Declared extension contributions.
    #[serde(default)]
    pub contributes: PluginContributions,
}

fn default_manifest_version() -> u32 {
    1
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

/// Resolved dual-polarity theme pack loaded from an installed theme plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedTheme {
    /// Owning plugin ID.
    pub plugin_id: String,
    /// Fully-qualified theme ID (`<plugin_id>:<theme_id>`).
    pub full_id: String,
    /// Display name.
    pub name: String,
    /// Short tagline.
    pub tagline: String,
    /// Light-polarity syntax palette.
    pub light: SyntaxPalette,
    /// Dark-polarity syntax palette.
    pub dark: SyntaxPalette,
}

/// One discovered plugin package in the host registry.
#[derive(Clone, Debug)]
pub struct LoadedPlugin {
    /// Parsed manifest metadata.
    pub manifest: PluginManifest,
    /// Root directory containing this plugin's files.
    pub root: PathBuf,
    /// Whether this plugin is currently enabled by the user.
    pub enabled: bool,
    /// Resolved theme packs declared by this plugin.
    pub themes: Vec<LoadedTheme>,
    /// Non-fatal warnings encountered while loading optional sub-assets.
    pub warnings: Vec<String>,
}

/// Error returned when decoding or validating a plugin manifest or theme file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginError(pub String);

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PluginError {}

#[derive(Deserialize)]
struct RawSyntaxVariant {
    text: String,
    comment: String,
    keyword: String,
    string: String,
    number: String,
    function: String,
    #[serde(rename = "type")]
    type_name: String,
    variable: String,
    operator: String,
    #[serde(default)]
    block_bg: Option<String>,
    #[serde(default)]
    header_bg: Option<String>,
}

#[derive(Deserialize)]
struct RawThemeFile {
    light: RawSyntaxVariant,
    dark: RawSyntaxVariant,
}

/// Parses a `#RRGGBB` hex color string into [`Rgba`].
///
/// # Errors
/// Returns [`PluginError`] when `hex` is not a valid 6-digit `#RRGGBB` string.
pub fn parse_hex_color(hex: &str) -> Result<Rgba, PluginError> {
    let trimmed = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if trimmed.len() != 6 {
        return Err(PluginError(format!("invalid hex color '{hex}'")));
    }
    let rgb = u32::from_str_radix(trimmed, 16)
        .map_err(|_| PluginError(format!("invalid hex color '{hex}'")))?;
    Ok(Rgba::hex(rgb))
}

fn decode_variant(raw: &RawSyntaxVariant) -> Result<SyntaxPalette, PluginError> {
    Ok(SyntaxPalette {
        text: parse_hex_color(&raw.text)?,
        comment: parse_hex_color(&raw.comment)?,
        keyword: parse_hex_color(&raw.keyword)?,
        string: parse_hex_color(&raw.string)?,
        number: parse_hex_color(&raw.number)?,
        function: parse_hex_color(&raw.function)?,
        type_name: parse_hex_color(&raw.type_name)?,
        variable: parse_hex_color(&raw.variable)?,
        operator: parse_hex_color(&raw.operator)?,
        block_bg: raw.block_bg.as_deref().map(parse_hex_color).transpose()?,
        header_bg: raw.header_bg.as_deref().map(parse_hex_color).transpose()?,
    })
}

/// Safely resolves `rel` inside `root`, rejecting absolute paths and `..` traversal.
fn resolve_inside(root: &Path, rel: &str) -> Result<PathBuf, PluginError> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(PluginError(format!(
            "plugin asset path must be relative: '{rel}'"
        )));
    }
    for comp in rel_path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(PluginError(format!(
                "plugin asset path escapes plugin root: '{rel}'"
            )));
        }
    }
    Ok(root.join(rel_path))
}

/// Parses a plugin manifest from TOML or JSON text.
///
/// # Errors
/// Returns [`PluginError`] if parsing fails or required fields (`id`, `name`) are empty.
pub fn parse_manifest(text: &str, json: bool) -> Result<PluginManifest, PluginError> {
    let manifest: PluginManifest = if json {
        serde_json::from_str(text).map_err(|e| PluginError(format!("json manifest error: {e}")))?
    } else {
        toml::from_str(text).map_err(|e| PluginError(format!("toml manifest error: {e}")))?
    };
    if manifest.id.trim().is_empty() || manifest.name.trim().is_empty() {
        return Err(PluginError(
            "plugin manifest requires non-empty `id` and `name`".into(),
        ));
    }
    Ok(manifest)
}

/// Loads one dual-polarity theme pack file (`TOML` or `JSON`).
///
/// # Errors
/// Returns [`PluginError`] if the file cannot be read or decoded.
pub fn load_theme_file(
    plugin_id: &str,
    contrib: &ThemeContribution,
    plugin_root: &Path,
) -> Result<LoadedTheme, PluginError> {
    let path = resolve_inside(plugin_root, &contrib.path)?;
    let raw_text = fs::read_to_string(&path)
        .map_err(|e| PluginError(format!("failed to read theme '{}': {e}", path.display())))?;
    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let decoded: RawThemeFile = if is_json {
        serde_json::from_str(&raw_text)
            .map_err(|e| PluginError(format!("invalid theme json '{}': {e}", contrib.path)))?
    } else {
        toml::from_str(&raw_text)
            .map_err(|e| PluginError(format!("invalid theme toml '{}': {e}", contrib.path)))?
    };
    Ok(LoadedTheme {
        plugin_id: plugin_id.to_owned(),
        full_id: format!("{plugin_id}:{}", contrib.id),
        name: contrib.name.clone(),
        tagline: contrib.tagline.clone(),
        light: decode_variant(&decoded.light)?,
        dark: decode_variant(&decoded.dark)?,
    })
}

/// Extracts the leading identifier token from a CLI output row
/// (e.g., `"9130eba feat: add session"` → `"9130eba"`, `"* main"` → `"main"`).
pub fn extract_item_head(row: &str) -> &str {
    let trimmed = row.trim();
    let stripped = trimmed.strip_prefix("* ").map_or(trimmed, str::trim_start);
    stripped.split_whitespace().next().unwrap_or("")
}

/// Extracts the trailing path or payload token from a formatted CLI output row
/// (e.g., ` M src/main.rs` → `src/main.rs`, `R  old.md -> new.md` → `new.md`, `* main` → `main`).
pub fn extract_item_tail(row: &str) -> &str {
    let trimmed = row.trim_end();
    // Handle `XY <path>` porcelain lines (two status columns + space, e.g., `git status --short`).
    let candidate = if trimmed.len() > 3
        && trimmed.as_bytes()[2] == b' '
        && trimmed.as_bytes()[0..2].iter().all(|b| {
            matches!(
                b,
                b' ' | b'M' | b'A' | b'D' | b'R' | b'C' | b'U' | b'?' | b'!'
            )
        }) {
        let rest = trimmed[3..].trim();
        rest.rsplit_once(" -> ").map_or(rest, |(_, new)| new.trim())
    } else {
        let t = trimmed.trim();
        t.strip_prefix("* ").map_or(t, str::trim)
    };
    candidate
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(candidate)
}

/// Parses standard two-column `XY <path>` porcelain status lines into normalized
/// `(relative_path, badge_label, DecorationTone)` triples for Explorer file badges.
pub fn parse_porcelain_file_badges(lines: &[String]) -> Vec<(String, String, DecorationTone)> {
    let mut out = Vec::new();
    for raw in lines {
        let trimmed = raw.trim_end_matches(['\r', '\n']);
        if trimmed.len() < 4 || trimmed.as_bytes()[2] != b' ' {
            continue;
        }
        let x = trimmed.as_bytes()[0] as char;
        let y = trimmed.as_bytes()[1] as char;
        let (badge, tone) = if x == '?' && y == '?' {
            ("U", DecorationTone::Added)
        } else if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
            ("!", DecorationTone::Deleted)
        } else if x == 'D' || y == 'D' {
            ("D", DecorationTone::Deleted)
        } else if x == 'R' || y == 'R' || x == 'C' || y == 'C' {
            ("R", DecorationTone::Renamed)
        } else if x == 'A' || y == 'A' {
            ("A", DecorationTone::Added)
        } else if x == 'M' || y == 'M' {
            ("M", DecorationTone::Modified)
        } else {
            continue;
        };
        let rel = extract_item_tail(trimmed).replace('\\', "/");
        if !rel.is_empty() {
            out.push((rel, badge.to_owned(), tone));
        }
    }
    out
}

/// Expands `{item}`, `{item_head}`, and `{item_tail}` inside a display title template.
pub fn expand_text_template(template: &str, item: &str) -> String {
    let head = extract_item_head(item);
    let tail = extract_item_tail(item);
    template
        .replace("{item_head}", head)
        .replace("{item_tail}", tail)
        .replace("{item}", item.trim())
}

/// Safely expands declarative `{input}`, `{item}`, `{item_head}`, and `{item_tail}` placeholders
/// inside a direct argv template without invoking any OS shell.
///
/// Returns `None` if `template` is empty, or if a required placeholder has no non-empty value.
pub fn expand_exec_template(
    template: &[String],
    input: Option<&str>,
    item: Option<&str>,
) -> Option<Vec<String>> {
    if template.is_empty() {
        return None;
    }
    let clean_input = input.map(str::trim).filter(|s| !s.is_empty());
    let clean_item = item.map(str::trim_end).filter(|s| !s.trim().is_empty());
    let clean_head = clean_item.map(extract_item_head).filter(|s| !s.is_empty());
    let clean_tail = clean_item.map(extract_item_tail).filter(|s| !s.is_empty());

    let mut expanded = Vec::with_capacity(template.len());
    for arg in template {
        let mut out = arg.clone();
        if out.contains("{input}") {
            let val = clean_input?;
            out = out.replace("{input}", val);
        }
        if out.contains("{item_head}") {
            let val = clean_head?;
            out = out.replace("{item_head}", val);
        }
        if out.contains("{item_tail}") {
            let val = clean_tail?;
            out = out.replace("{item_tail}", val);
        }
        if out.contains("{item}") {
            let val = clean_item?;
            out = out.replace("{item}", val);
        }
        expanded.push(out);
    }
    Some(expanded)
}

/// Discovers a bundled `plugins/` directory adjacent to `exe_path` or in its parent
/// workspace directories (supporting both packaged apps and `target/release/lume`).
pub fn discover_bundled_plugins_dir(exe_path: Option<&Path>) -> Option<PathBuf> {
    let start = exe_path.and_then(Path::parent)?;
    let mut cur = Some(start);
    for _ in 0..4 {
        let dir = cur?;
        let candidate = dir.join("plugins");
        if candidate.is_dir() {
            return Some(candidate);
        }
        cur = dir.parent();
    }
    None
}

/// Host registry managing discovered external plugins and their active contributions.
#[derive(Clone, Debug, Default)]
pub struct PluginRegistry {
    plugins_dirs: Vec<PathBuf>,
    plugins: Vec<LoadedPlugin>,
    disabled: HashSet<String>,
}

impl PluginRegistry {
    /// Creates an empty registry bound to an optional single plugins directory.
    pub fn new(
        plugins_dir: Option<PathBuf>,
        disabled_ids: impl IntoIterator<Item = String>,
    ) -> Self {
        Self::with_dirs(plugins_dir.into_iter().collect(), disabled_ids)
    }

    /// Creates an empty registry scanning multiple directories in priority order
    /// (earlier directories win when two packages declare the same plugin `id`).
    pub fn with_dirs(
        plugins_dirs: Vec<PathBuf>,
        disabled_ids: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            plugins_dirs,
            plugins: Vec::new(),
            disabled: disabled_ids.into_iter().collect(),
        }
    }

    /// Scans all configured plugin directories for `<plugin>/plugin.toml` or `plugin.json` packages.
    pub fn reload(&mut self) {
        self.plugins.clear();
        let mut seen_ids = HashSet::new();
        for dir in &self.plugins_dirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();

            for root in dirs {
                let (manifest_path, is_json) = if root.join("plugin.toml").is_file() {
                    (root.join("plugin.toml"), false)
                } else if root.join("plugin.json").is_file() {
                    (root.join("plugin.json"), true)
                } else {
                    continue;
                };
                let Ok(content) = fs::read_to_string(&manifest_path) else {
                    continue;
                };
                let Ok(manifest) = parse_manifest(&content, is_json) else {
                    continue;
                };
                if !seen_ids.insert(manifest.id.clone()) {
                    continue;
                }
                let enabled = !self.disabled.contains(&manifest.id);
                let mut themes = Vec::new();
                let mut warnings = Vec::new();
                for theme_contrib in &manifest.contributes.themes {
                    match load_theme_file(&manifest.id, theme_contrib, &root) {
                        Ok(loaded) => themes.push(loaded),
                        Err(err) => warnings.push(err.0),
                    }
                }
                self.plugins.push(LoadedPlugin {
                    manifest,
                    root,
                    enabled,
                    themes,
                    warnings,
                });
            }
        }
    }

    /// Returns the primary root directory scanned for plugins, if configured.
    pub fn plugins_dir(&self) -> Option<&Path> {
        self.plugins_dirs.first().map(PathBuf::as_path)
    }

    /// Returns all configured plugin search directories in priority order.
    pub fn plugins_dirs(&self) -> &[PathBuf] {
        &self.plugins_dirs
    }

    /// Returns all discovered plugins (enabled and disabled).
    pub fn plugins(&self) -> &[LoadedPlugin] {
        &self.plugins
    }

    /// Toggles whether plugin `id` is enabled and returns the updated state if found.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        if enabled {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_owned());
        }
        if let Some(plugin) = self.plugins.iter_mut().find(|p| p.manifest.id == id) {
            plugin.enabled = enabled;
            true
        } else {
            false
        }
    }

    /// Returns the sorted list of disabled plugin IDs for persistence.
    pub fn disabled_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.disabled.iter().cloned().collect();
        ids.sort();
        ids
    }

    /// Iterates over all themes supplied by currently enabled plugins.
    pub fn active_themes(&self) -> impl Iterator<Item = &LoadedTheme> {
        self.plugins
            .iter()
            .filter(|p| p.enabled)
            .flat_map(|p| p.themes.iter())
    }

    /// Finds an enabled plugin theme by its fully-qualified `full_id` (`<plugin_id>:<theme_id>`).
    pub fn find_active_theme(&self, full_id: &str) -> Option<&LoadedTheme> {
        self.active_themes().find(|t| t.full_id == full_id)
    }

    /// Iterates over `(plugin, command)` pairs contributed by currently enabled plugins.
    pub fn active_commands(&self) -> impl Iterator<Item = (&LoadedPlugin, &CommandContribution)> {
        self.plugins
            .iter()
            .filter(|p| p.enabled)
            .flat_map(|p| p.manifest.contributes.commands.iter().map(move |c| (p, c)))
    }

    /// Finds an enabled plugin command by its `id`.
    pub fn find_active_command(
        &self,
        command_id: &str,
    ) -> Option<(&LoadedPlugin, &CommandContribution)> {
        self.active_commands().find(|(_, c)| c.id == command_id)
    }

    /// Iterates over `(plugin, panel)` pairs contributed by currently enabled plugins.
    pub fn active_panels(&self) -> impl Iterator<Item = (&LoadedPlugin, &PanelContribution)> {
        self.plugins.iter().filter(|p| p.enabled).flat_map(|p| {
            p.manifest
                .contributes
                .panels
                .iter()
                .map(move |pan| (p, pan))
        })
    }

    /// Finds an enabled plugin panel by its `id`.
    pub fn find_active_panel(&self, panel_id: &str) -> Option<(&LoadedPlugin, &PanelContribution)> {
        self.active_panels().find(|(_, pan)| pan.id == panel_id)
    }

    /// Iterates over `(plugin, status_item)` pairs contributed by currently enabled plugins.
    pub fn active_status_items(
        &self,
    ) -> impl Iterator<Item = (&LoadedPlugin, &StatusItemContribution)> {
        self.plugins.iter().filter(|p| p.enabled).flat_map(|p| {
            p.manifest
                .contributes
                .status_items
                .iter()
                .map(move |item| (p, item))
        })
    }

    /// Iterates over `(plugin, file_decoration)` providers contributed by enabled plugins.
    pub fn active_file_decorations(
        &self,
    ) -> impl Iterator<Item = (&LoadedPlugin, &FileDecorationContribution)> {
        self.plugins.iter().filter(|p| p.enabled).flat_map(|p| {
            p.manifest
                .contributes
                .file_decorations
                .iter()
                .map(move |dec| (p, dec))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_THEME_TOML: &str = r##"
[light]
text = "#1d1d1f"
comment = "#5d6c79"
keyword = "#9b2393"
string = "#c41a16"
number = "#1c00cf"
function = "#326d74"
type = "#0b4f79"
variable = "#272ad8"
operator = "#515155"

[dark]
text = "#f5f5f7"
comment = "#6c7986"
keyword = "#fc5fa3"
string = "#fc6a5d"
number = "#d0bf69"
function = "#67b7a4"
type = "#5dd8ff"
variable = "#a167e6"
operator = "#c5c5cc"
"##;

    #[test]
    fn discovers_theme_and_tool_plugins_and_respects_enable_toggle() {
        let tmp = tempfile::tempdir().unwrap();
        let theme_dir = tmp.path().join("xcode-theme");
        fs::create_dir_all(&theme_dir).unwrap();
        fs::write(
            theme_dir.join("plugin.toml"),
            r#"
id = "lume.theme.xcode"
name = "Apple Xcode Theme"
version = "1.0.0"
kind = "theme"
description = "Apple Xcode paired syntax palette."

[[contributes.themes]]
id = "xcode"
name = "Apple Xcode"
tagline = "苹果原生"
path = "xcode.toml"
"#,
        )
        .unwrap();
        fs::write(theme_dir.join("xcode.toml"), SAMPLE_THEME_TOML).unwrap();

        let git_dir = tmp.path().join("git-tool");
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(
            git_dir.join("plugin.json"),
            r#"{
  "id": "lume.tool.git",
  "name": "Git Integration",
  "version": "0.1.0",
  "kind": "tool",
  "description": "External Git workflow commands & panel.",
  "contributes": {
    "commands": [
      { "id": "git.status", "title": "Git: 查看仓库状态", "keywords": "git status diff", "exec": ["git", "status", "-sb"] }
    ],
    "panels": [
      { "id": "git.panel", "title": "源代码管理", "icon": "git-branch", "position": "left" }
    ]
  }
}"#,
        )
        .unwrap();

        let mut reg = PluginRegistry::new(Some(tmp.path().to_path_buf()), []);
        reg.reload();
        assert_eq!(reg.plugins().len(), 2);
        assert!(reg.find_active_theme("lume.theme.xcode:xcode").is_some());
        assert_eq!(reg.active_commands().count(), 1);
        assert_eq!(reg.active_panels().count(), 1);

        assert!(reg.set_enabled("lume.theme.xcode", false));
        assert!(reg.find_active_theme("lume.theme.xcode:xcode").is_none());
        assert_eq!(reg.disabled_ids(), vec!["lume.theme.xcode".to_owned()]);
    }

    #[test]
    fn rejects_theme_path_traversal_outside_plugin_root() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("evil");
        fs::create_dir_all(&dir).unwrap();
        let contrib = ThemeContribution {
            id: "escape".into(),
            name: "Escape".into(),
            tagline: String::new(),
            path: "../outside.toml".into(),
        };
        let err = load_theme_file("evil", &contrib, &dir).unwrap_err();
        assert!(err.0.contains("escapes plugin root"), "{err}");
    }

    #[test]
    fn loads_bundled_repository_sample_theme_and_git_plugins_cleanly() {
        let repo_plugins = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("plugins");
        let mut reg = PluginRegistry::new(Some(repo_plugins), []);
        reg.reload();
        assert!(
            reg.plugins().len() >= 2,
            "expected sample theme pack and git workflow plugins"
        );
        for plugin in reg.plugins() {
            assert!(
                plugin.warnings.is_empty(),
                "unexpected warnings for {}: {:?}",
                plugin.manifest.id,
                plugin.warnings
            );
        }
        assert!(reg.find_active_theme("lume.theme.pack:xcode").is_some());
        assert!(
            reg.find_active_theme("lume.theme.pack:tokyo-night")
                .is_some()
        );
        assert!(
            reg.find_active_theme("lume.theme.pack:catppuccin")
                .is_some()
        );
        for theme_id in [
            "vitesse",
            "github",
            "rose-pine",
            "nord",
            "dracula",
            "gruvbox",
        ] {
            let full = format!("lume.theme.pack:{theme_id}");
            assert!(
                reg.find_active_theme(&full).is_some(),
                "missing theme {full}"
            );
        }
        assert_eq!(reg.active_themes().count(), 9);
        assert!(reg.active_commands().count() >= 5);
        let (_, git_panel) = reg
            .find_active_panel("git.changes")
            .expect("expected git.changes panel");
        assert!(git_panel.sections.len() >= 4);
        assert!(reg.active_status_items().count() >= 1);
    }

    #[test]
    fn expands_declarative_exec_templates_and_extracts_item_tails() {
        assert_eq!(
            extract_item_tail(" M crates/nami-desktop/src/main.rs"),
            "crates/nami-desktop/src/main.rs"
        );
        assert_eq!(
            extract_item_tail("?? \"notes with space.md\""),
            "notes with space.md"
        );
        assert_eq!(extract_item_tail("R  old.md -> docs/new.md"), "docs/new.md");
        assert_eq!(extract_item_tail("main"), "main");
        assert_eq!(extract_item_tail("* feature/ui"), "feature/ui");
        assert_eq!(extract_item_head("9130eba feat: add session"), "9130eba");
        assert_eq!(extract_item_head("* main"), "main");
        assert_eq!(
            expand_text_template("Commit · {item_head}", "9130eba feat: session"),
            "Commit · 9130eba"
        );

        let show_tpl = vec!["git".into(), "show".into(), "{item_head}".into()];
        assert_eq!(
            expand_exec_template(&show_tpl, None, Some("9130eba feat: test")),
            Some(vec!["git".into(), "show".into(), "9130eba".into()])
        );

        let badges = parse_porcelain_file_badges(&[
            " M docs/guide.md".into(),
            "A  notes/new.md".into(),
            "?? scratch.md".into(),
            "D  old.md".into(),
            "R  a.md -> b.md".into(),
            "UU conflict.md".into(),
        ]);
        assert_eq!(
            badges,
            vec![
                ("docs/guide.md".into(), "M".into(), DecorationTone::Modified),
                ("notes/new.md".into(), "A".into(), DecorationTone::Added),
                ("scratch.md".into(), "U".into(), DecorationTone::Added),
                ("old.md".into(), "D".into(), DecorationTone::Deleted),
                ("b.md".into(), "R".into(), DecorationTone::Renamed),
                ("conflict.md".into(), "!".into(), DecorationTone::Deleted),
            ]
        );

        let commit_tpl = vec!["git".into(), "commit".into(), "-m".into(), "{input}".into()];
        assert_eq!(expand_exec_template(&commit_tpl, Some("   "), None), None);
        assert_eq!(
            expand_exec_template(&commit_tpl, Some("feat: add note"), None),
            Some(vec![
                "git".into(),
                "commit".into(),
                "-m".into(),
                "feat: add note".into()
            ])
        );

        let stage_tpl = vec![
            "git".into(),
            "add".into(),
            "--".into(),
            "{item_tail}".into(),
        ];
        assert_eq!(
            expand_exec_template(&stage_tpl, None, Some(" M README.md")),
            Some(vec![
                "git".into(),
                "add".into(),
                "--".into(),
                "README.md".into()
            ])
        );
    }
}
