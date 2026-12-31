//! Pure-Rust persistence, atomic saving, hot-exit session restore, external change detection,
//! and workspace file tree built on `lume-backend`.

mod document;

pub(crate) use document::{
    DiskVersion, DocumentSave, Fingerprint, disk_version, read_document, save_document_version,
};

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lume_backend::fs::{self, Kind, Metadata, SaveError, SaveOptions, Stamp};
use lume_i18n::Locale;
use serde::{Deserialize, Serialize};

/// Persisted UI language preference (`Auto` follows OS locale).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum UiLanguage {
    #[default]
    Auto,
    ZhCn,
    EnUs,
}

impl UiLanguage {
    pub fn resolve_locale(self) -> Locale {
        match self {
            Self::Auto => Locale::system(),
            Self::ZhCn => Locale::ZhCn,
            Self::EnUs => Locale::EnUs,
        }
    }

    pub fn apply(self) {
        lume_i18n::set_locale(self.resolve_locale());
    }
}

/// Returns `en` when active `lume-i18n` locale is English, otherwise `zh`.
#[inline]
pub(crate) fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if lume_i18n::locale() == Locale::EnUs {
        en
    } else {
        zh
    }
}

/// Active tab shown in the collapsible left sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SidebarTab {
    /// Workspace directory tree.
    #[default]
    Files,
    /// Document headings outline (TOC).
    Outline,
}

/// Active tab shown in the right-hand Document Inspector floating island.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum InspectorTab {
    /// Live heading hierarchy outline.
    #[default]
    Outline,
    /// Document word/character/line/reading-time statistics.
    Statistics,
}

/// Writing column width preset matching Lume Preferences (`Compact` / `Comfortable` / `Wide`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum WritingWidth {
    Compact,
    #[default]
    Comfortable,
    Wide,
}

impl WritingWidth {
    pub const fn pixels(self) -> u16 {
        match self {
            Self::Compact => 700,
            Self::Comfortable => 772,
            Self::Wide => 960,
        }
    }
}

/// Relative asset directory rule for pasted clipboard images.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ImageAssetFolder {
    #[default]
    Assets,
    Images,
    SameDir,
}

impl ImageAssetFolder {
    pub const fn subdir(self) -> Option<&'static str> {
        match self {
            Self::Assets => Some("assets"),
            Self::Images => Some("images"),
            Self::SameDir => None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_panel_width() -> f32 {
    228.0
}

fn default_line_height() -> f32 {
    1.65
}

fn default_indent_width() -> u8 {
    4
}

/// Persisted user preferences saved atomically to JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Preferences {
    /// UI language override (`Auto` follows OS locale).
    #[serde(default)]
    pub language: UiLanguage,
    /// Manual theme override (`None` follows system theme).
    pub theme_override: Option<bool>,
    /// Whether the Liquid Glass interface style is active (`false` = Standard opaque style).
    #[serde(default = "default_true")]
    pub liquid_glass: bool,
    /// Whether the top document tab strip is shown (`false` displays active document title only).
    #[serde(default = "default_true")]
    pub tabs_enabled: bool,
    /// Whether the bottom 28px status bar is shown (`false` moves `···` menu to `TitleBar` right).
    #[serde(default = "default_true")]
    pub status_bar_enabled: bool,
    /// Editor base font size in logical pixels (`11.0..=28.0`).
    pub font_size: f32,
    /// Body typography line height (`1.4..=2.0`).
    #[serde(default = "default_line_height")]
    pub line_height: f32,
    /// Writing column width preset (`Compact` / `Comfortable` / `Wide`).
    #[serde(default)]
    pub writing_width: WritingWidth,
    /// Relative folder rule for pasted clipboard images.
    #[serde(default)]
    pub image_folder: ImageAssetFolder,
    /// Whether the collapsible left Explorer island is open.
    #[serde(default = "default_true")]
    pub sidebar_open: bool,
    /// Legacy sidebar tab field preserved for backward-compatible JSON loading.
    #[serde(default)]
    pub sidebar_tab: SidebarTab,
    /// Logical width of the left Explorer island (`180..=380`).
    #[serde(default = "default_panel_width")]
    pub sidebar_width: f32,
    /// Whether the right Document Inspector island (Outline / Statistics) is open.
    #[serde(default = "default_true")]
    pub inspector_open: bool,
    /// Active tab in the right Document Inspector (`Outline` or `Statistics`).
    #[serde(default)]
    pub inspector_tab: InspectorTab,
    /// Logical width of the right Document Inspector island (`180..=380`).
    #[serde(default = "default_panel_width")]
    pub inspector_width: f32,
    /// Whether the "Tabs" section in the left Explorer is expanded.
    #[serde(default = "default_true")]
    pub tabs_section_open: bool,
    /// Whether the workspace folder section in the left Explorer is expanded.
    #[serde(default = "default_true")]
    pub workspace_section_open: bool,
    /// Persisted window logical width (`640..=4096`).
    #[serde(default)]
    pub window_width: Option<u32>,
    /// Persisted window logical height (`420..=2560`).
    #[serde(default)]
    pub window_height: Option<u32>,
    /// Persisted window outer physical X coordinate.
    #[serde(default)]
    pub window_x: Option<i32>,
    /// Persisted window outer physical Y coordinate.
    #[serde(default)]
    pub window_y: Option<i32>,
    /// Whether the window was last maximized.
    #[serde(default)]
    pub window_maximized: bool,
    /// Whether Focus Mode (distraction-free full-bleed canvas) is active.
    #[serde(default)]
    pub focus_mode: bool,
    /// Whether fenced code blocks render line numbers.
    pub code_line_numbers: bool,
    /// Whether Markdown fenced code blocks & exports remain dark when Light theme is active.
    #[serde(default)]
    pub dark_code_blocks: bool,
    /// Whether Source / Code Editor auto-closes brackets and quotes.
    #[serde(default = "default_true")]
    pub auto_close_pairs: bool,
    /// Code Editor indentation width in columns (`2`, `4`, or `8`).
    #[serde(default = "default_indent_width")]
    pub code_indent_width: u8,
    /// Whether Code Editor inserts literal `\t` characters on `Tab`.
    #[serde(default)]
    pub code_use_tabs: bool,
    /// Whether Code / Source Editor wraps long lines to the viewport.
    #[serde(default = "default_true")]
    pub code_soft_wrap: bool,
    /// Whether Code / Source Editor highlights the active caret line.
    #[serde(default = "default_true")]
    pub code_highlight_active_line: bool,
    /// Whether Code / Source Editor highlights matching brackets around the caret.
    #[serde(default = "default_true")]
    pub code_match_brackets: bool,
    /// Whether Code / Source Editor displays subtle dot/arrow indicators for whitespace.
    #[serde(default)]
    pub code_show_whitespace: bool,
    /// Whether Code / Source Editor shows line numbers in the left gutter.
    #[serde(default = "default_true")]
    pub code_editor_line_numbers: bool,
    /// Optional explicit Code / Source Editor font size (`None` follows body writing size).
    #[serde(default)]
    pub code_font_size: Option<f32>,
    /// Fully-qualified active external theme plugin ID (`<plugin_id>:<theme_id>`), or `None` for built-in default.
    #[serde(default)]
    pub active_theme_plugin: Option<String>,
    /// Plugin IDs explicitly disabled by the user.
    #[serde(default)]
    pub disabled_plugins: Vec<String>,
    /// Last explicitly opened workspace directory, if any.
    pub workspace_dir: Option<PathBuf>,
    /// Recently opened Markdown files (most recent first).
    pub recent_files: Vec<PathBuf>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: UiLanguage::Auto,
            theme_override: None,
            liquid_glass: true,
            tabs_enabled: true,
            status_bar_enabled: true,
            font_size: super::MarkdownStyle::BODY_SIZE,
            line_height: default_line_height(),
            writing_width: WritingWidth::Comfortable,
            image_folder: ImageAssetFolder::Assets,
            sidebar_open: true,
            sidebar_tab: SidebarTab::Files,
            sidebar_width: default_panel_width(),
            inspector_open: true,
            inspector_tab: InspectorTab::Outline,
            inspector_width: default_panel_width(),
            tabs_section_open: true,
            workspace_section_open: true,
            window_width: None,
            window_height: None,
            window_x: None,
            window_y: None,
            window_maximized: false,
            focus_mode: false,
            code_line_numbers: false,
            dark_code_blocks: false,
            auto_close_pairs: true,
            code_indent_width: default_indent_width(),
            code_use_tabs: false,
            code_soft_wrap: true,
            code_highlight_active_line: true,
            code_match_brackets: true,
            code_show_whitespace: false,
            code_editor_line_numbers: true,
            code_font_size: None,
            active_theme_plugin: None,
            disabled_plugins: Vec::new(),
            workspace_dir: None,
            recent_files: Vec::new(),
        }
    }
}

impl Preferences {
    pub fn interface_style(&self) -> super::InterfaceStyle {
        if self.liquid_glass {
            super::InterfaceStyle::LiquidGlass
        } else {
            super::InterfaceStyle::Standard
        }
    }

    pub fn code_editor_options(&self) -> lume_markdown_renderer::CodeEditorOptions {
        lume_markdown_renderer::CodeEditorOptions {
            indent_width: self.code_indent_width.clamp(2, 8),
            use_tabs: self.code_use_tabs,
            auto_close_pairs: self.auto_close_pairs,
            soft_wrap: self.code_soft_wrap,
            highlight_active_line: self.code_highlight_active_line,
            match_brackets: self.code_match_brackets,
            show_whitespace: self.code_show_whitespace,
            show_line_numbers: self.code_editor_line_numbers,
            font_size: self.code_font_size,
        }
    }

    pub fn record_recent(&mut self, path: &Path) {
        self.recent_files.retain(|existing| existing != path);
        self.recent_files.insert(0, path.to_owned());
        self.recent_files.truncate(12);
    }
}

/// One persisted tab entry inside [`SessionRecord`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionTabRecord {
    /// Canonical path for file-backed tabs (`None` for unsaved untitled tabs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Display title fallback for untitled or draft tabs.
    #[serde(default)]
    pub name: String,
    /// Optional draft key linking an unsaved tab to its persisted `drafts/<key>.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_key: Option<String>,
    /// Last vertical scroll offset in logical pixels.
    #[serde(default)]
    pub scroll_y: f32,
    /// Whether this tab was open in Markdown Source view.
    #[serde(default)]
    pub source_mode: bool,
}

/// Persisted multi-tab workspace session (`session.json`) restored on clean launch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionRecord {
    /// Ordered open tabs at the time of last save.
    #[serde(default)]
    pub tabs: Vec<SessionTabRecord>,
    /// Zero-based index of the active tab.
    #[serde(default)]
    pub active_index: usize,
    /// Last open workspace directory associated with this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_dir: Option<PathBuf>,
}

/// Auto-saved draft record for crash recovery of unsaved edits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DraftRecord {
    pub key: String,
    pub path: Option<PathBuf>,
    pub name: String,
    pub content: String,
    pub saved_at_ms: u64,
    /// Content fingerprint of the version this draft was edited from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_fingerprint: Option<Fingerprint>,
}

/// Resolved local application data locations (`preferences.json` and `drafts/`).
#[derive(Clone, Debug)]
pub(crate) struct AppPaths {
    pub root: PathBuf,
}

impl AppPaths {
    /// Uses `LUME_DATA_DIR` when provided (for isolated test sessions), otherwise `%LOCALAPPDATA%\Lume`.
    pub fn resolve() -> Self {
        if let Some(override_dir) = std::env::var_os("LUME_DATA_DIR")
            && !override_dir.is_empty()
        {
            return Self {
                root: PathBuf::from(override_dir),
            };
        }
        #[cfg(windows)]
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        #[cfg(not(windows))]
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(std::env::temp_dir);
        Self {
            root: base.join("Lume"),
        }
    }

    pub fn preferences_path(&self) -> PathBuf {
        self.root.join("preferences.json")
    }

    pub fn session_path(&self) -> PathBuf {
        self.root.join("session.json")
    }

    pub fn drafts_dir(&self) -> PathBuf {
        self.root.join("drafts")
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.root.join("plugins")
    }

    pub fn draft_path(&self, key: &str) -> PathBuf {
        self.drafts_dir().join(format!("{key}.json"))
    }
}

pub(crate) fn load_preferences(paths: &AppPaths) -> Preferences {
    let Ok(raw) = fs::read_to_string(paths.preferences_path()) else {
        return Preferences::default();
    };
    let mut prefs: Preferences = serde_json::from_str(&raw).unwrap_or_default();
    prefs.font_size = prefs.font_size.clamp(11.0, 28.0);
    prefs.line_height = prefs.line_height.clamp(1.3, 2.2);
    prefs
}

pub(crate) fn save_preferences(paths: &AppPaths, prefs: &Preferences) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(prefs).map_err(io::Error::other)?;
    save_atomic_backend(&paths.preferences_path(), |w| w.write_all(&bytes))
        .map(|_| ())
        .map_err(save_error_to_io)
}

pub(crate) fn load_session(paths: &AppPaths) -> Option<SessionRecord> {
    let raw = fs::read_to_string(paths.session_path()).ok()?;
    serde_json::from_str::<SessionRecord>(&raw).ok()
}

pub(crate) fn save_session(paths: &AppPaths, session: &SessionRecord) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(session).map_err(io::Error::other)?;
    save_atomic_backend(&paths.session_path(), |w| w.write_all(&bytes))
        .map(|_| ())
        .map_err(save_error_to_io)
}

/// Stable filename-safe draft key for a canonicalized document path.
pub(crate) fn draft_key_for_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().to_lowercase();
    let hash = normalized.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("doc-{hash:016x}")
}

/// Draft key for an untitled tab.
pub(crate) fn draft_key_for_untitled(tab_id: u64) -> String {
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("untitled-{}-{created}-{tab_id}", std::process::id())
}

pub(crate) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub(crate) fn save_draft(paths: &AppPaths, draft: &DraftRecord) -> io::Result<()> {
    let bytes = serde_json::to_vec(draft).map_err(io::Error::other)?;
    save_atomic_backend(&paths.draft_path(&draft.key), |w| w.write_all(&bytes))
        .map(|_| ())
        .map_err(save_error_to_io)
}

pub(crate) fn remove_draft(paths: &AppPaths, key: &str) {
    let target = paths.draft_path(key);
    let _ = fs::remove_file(target);
}

pub(crate) fn load_draft_for_path(paths: &AppPaths, path: &Path) -> Option<DraftRecord> {
    let key = draft_key_for_path(path);
    let raw = fs::read_to_string(paths.draft_path(&key)).ok()?;
    let record: DraftRecord = serde_json::from_str(&raw).ok()?;
    if record.path.as_deref() == Some(path) {
        Some(record)
    } else {
        None
    }
}

pub(crate) fn load_draft_by_key(paths: &AppPaths, key: &str) -> Option<DraftRecord> {
    let raw = fs::read_to_string(paths.draft_path(key)).ok()?;
    serde_json::from_str::<DraftRecord>(&raw).ok()
}

pub(crate) fn list_drafts(paths: &AppPaths) -> Vec<DraftRecord> {
    let Ok(entries) = fs::read_dir(paths.drafts_dir()) else {
        return Vec::new();
    };
    let mut drafts = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(record) = serde_json::from_str::<DraftRecord>(&raw)
        {
            drafts.push(record);
        }
    }
    drafts.sort_by_key(|a| std::cmp::Reverse(a.saved_at_ms));
    drafts
}

/// Atomically writes UTF-8 document bytes via `lume-backend::fs::save`.
pub(crate) fn save_atomic_backend(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<Metadata, SaveError> {
    let options = SaveOptions {
        in_memory: true,
        ..SaveOptions::default()
    };
    fs::save(path, &options, write)
}

pub(crate) fn save_error_to_io(error: SaveError) -> io::Error {
    match error {
        SaveError::ReadOnly => io::Error::new(io::ErrorKind::PermissionDenied, "目标文件只读"),
        SaveError::IdentityWouldChange => io::Error::other("替换文件可能改变其身份属性"),
        SaveError::TemporaryFile => io::Error::other("无法创建同目录临时文件"),
        SaveError::Io(io_err) => io_err,
    }
}

/// Comparable filesystem stamp (`byte length` + `modified timestamp`) for external change checks.
pub(crate) type FileStamp = (u64, Option<Stamp>);

/// Builds a [`FileStamp`] from `lume-backend` metadata.
pub(crate) fn stamp_of(meta: &Metadata) -> FileStamp {
    (meta.len, meta.modified)
}

/// Reads the current filesystem stamp (`size` + `modified` timestamp) for external change checks.
pub(crate) fn file_stamp(path: &Path) -> Option<FileStamp> {
    fs::metadata(path).ok().map(|m| stamp_of(&m))
}

/// Normalizes paths cleanly on Windows by stripping the `\\?\` verbatim prefix for local drives.
pub(crate) fn canonical_clean(path: &Path) -> PathBuf {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    #[cfg(windows)]
    let resolved = resolved
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .filter(|s| !s.starts_with(r"UNC\"))
        .map(PathBuf::from)
        .unwrap_or(resolved);
    resolved
}

pub(crate) fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["md", "markdown", "mdown", "mkd"]
                .iter()
                .any(|valid| ext.eq_ignore_ascii_case(valid))
        })
}

pub(crate) fn is_markdown_or_text(path: &Path) -> bool {
    is_markdown_file(path)
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
}

pub(crate) fn is_supported_file(path: &Path) -> bool {
    if is_markdown_or_text(path) {
        return true;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lang = lume_markdown_renderer::detect_language(name);
    if lang.id != "text" && lang.id != "plain" {
        return true;
    }
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            [
                "conf",
                "cfg",
                "env",
                "gitignore",
                "editorconfig",
                "csv",
                "log",
            ]
            .iter()
            .any(|valid| ext.eq_ignore_ascii_case(valid))
        })
}

/// One flattened row in the collapsible workspace file tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TreeRow {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub is_code: bool,
    pub expanded: bool,
}

/// Workspace file tree backed by `lume-backend::fs::read_dir`.
#[derive(Default)]
pub(crate) struct WorkspaceTree {
    root: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    rows: Vec<TreeRow>,
}

impl WorkspaceTree {
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn root_label(&self) -> Option<String> {
        let root = self.root.as_deref()?;
        Some(
            root.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.to_string_lossy().into_owned()),
        )
    }

    pub fn rows(&self) -> &[TreeRow] {
        &self.rows
    }

    pub fn set_root(&mut self, dir: PathBuf) {
        let clean = canonical_clean(&dir);
        if self.root.as_deref() != Some(clean.as_path()) {
            self.root = Some(clean);
            self.expanded.clear();
        }
        self.refresh();
    }

    /// Closes the current workspace folder and clears all loaded tree rows.
    pub fn clear(&mut self) {
        self.root = None;
        self.expanded.clear();
        self.rows.clear();
    }

    pub fn toggle_dir(&mut self, dir: &Path) {
        if !self.expanded.remove(dir) {
            self.expanded.insert(dir.to_owned());
        }
        self.refresh();
    }

    pub fn refresh(&mut self) {
        self.rows.clear();
        let Some(root) = self.root.clone() else {
            return;
        };
        let mut budget = 400usize;
        self.walk(&root, 0, &mut budget);
    }

    fn walk(&mut self, dir: &Path, depth: usize, budget: &mut usize) {
        if *budget == 0 || depth > 8 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let name = entry.name.to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            match entry.kind {
                Kind::Dir => {
                    if matches!(name.as_str(), "target" | "node_modules" | "dist" | "build") {
                        continue;
                    }
                    dirs.push((name, path));
                }
                Kind::File if is_supported_file(&path) => {
                    files.push((name, path));
                }
                _ => {}
            }
        }
        dirs.sort_by_key(|entry| entry.0.to_lowercase());
        files.sort_by_key(|entry| entry.0.to_lowercase());

        for (name, path) in dirs {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let expanded = self.expanded.contains(&path);
            self.rows.push(TreeRow {
                path: path.clone(),
                name,
                depth,
                is_dir: true,
                is_code: false,
                expanded,
            });
            if expanded {
                self.walk(&path, depth + 1, budget);
            }
        }
        for (name, path) in files {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let is_code = !is_markdown_file(&path);
            self.rows.push(TreeRow {
                path,
                name,
                depth,
                is_dir: false,
                is_code,
                expanded: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_and_draft_records_persist_window_bounds_language_and_chrome_toggles() {
        let tmp = std::env::temp_dir().join(format!(
            "lume-storage-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let paths = AppPaths { root: tmp.clone() };
        let prefs = Preferences {
            language: UiLanguage::EnUs,
            tabs_enabled: false,
            status_bar_enabled: false,
            window_width: Some(1440),
            window_height: Some(900),
            window_x: Some(120),
            window_y: Some(80),
            window_maximized: true,
            ..Preferences::default()
        };
        save_preferences(&paths, &prefs).expect("save preferences");
        let loaded = load_preferences(&paths);
        assert_eq!(loaded.language, UiLanguage::EnUs);
        assert!(!loaded.tabs_enabled);
        assert!(!loaded.status_bar_enabled);
        assert_eq!(loaded.window_width, Some(1440));
        assert_eq!(loaded.window_height, Some(900));
        assert_eq!(loaded.window_x, Some(120));
        assert_eq!(loaded.window_y, Some(80));
        assert!(loaded.window_maximized);

        let draft = DraftRecord {
            key: "archived-1".into(),
            path: None,
            name: "临时草稿".into(),
            content: "# 草稿正文\n".into(),
            saved_at_ms: 1000,
            base_fingerprint: None,
        };
        save_draft(&paths, &draft).expect("save draft");
        assert_eq!(list_drafts(&paths).len(), 1);
        assert_eq!(
            load_draft_by_key(&paths, "archived-1")
                .expect("load draft")
                .name,
            "临时草稿"
        );
        remove_draft(&paths, "archived-1");
        assert!(list_drafts(&paths).is_empty());

        let session = SessionRecord {
            tabs: vec![
                SessionTabRecord {
                    path: Some(tmp.join("notes.md")),
                    name: "notes.md".into(),
                    draft_key: None,
                    scroll_y: 148.5,
                    source_mode: false,
                },
                SessionTabRecord {
                    path: None,
                    name: "未命名 2".into(),
                    draft_key: Some("untitled-1".into()),
                    scroll_y: 32.0,
                    source_mode: true,
                },
            ],
            active_index: 1,
            workspace_dir: Some(tmp.clone()),
        };
        save_session(&paths, &session).expect("save session");
        let restored = load_session(&paths).expect("load session");
        assert_eq!(restored, session);

        let mut tree = WorkspaceTree::default();
        tree.set_root(tmp.clone());
        assert!(tree.root().is_some());
        tree.clear();
        assert!(tree.root().is_none());
        assert!(tree.root_label().is_none());
        assert!(tree.rows().is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
