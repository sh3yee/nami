//! Generic declarative runtime host for external Lume tool plugins.
//!
//! Renders zero tool-specific UI logic inside core Lume: any plugin declaring
//! `contributes.status_items` or `contributes.panels` (with `action-bar`,
//! `input-form`, or `list` sections) is automatically hosted in the `StatusBar`
//! and left frosted island using direct non-shell `argv` execution.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use lume_cpui::Icon;
use lume_markdown_renderer::{
    DecorationTone, PanelPosition, PanelSectionKind, PluginRegistry, PreviewFormat,
    expand_exec_template, expand_text_template, extract_item_tail, parse_porcelain_file_badges,
};

use super::viewer_storage::canonical_clean;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Maps a plugin manifest icon slug onto the official Lucide vector icon catalog
/// (1,600+ icons via [`Icon::from_lucide_name`]), with friendly shorthands for common names.
pub(crate) fn icon_for_name(name: &str) -> Icon {
    let normalized = name.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "git-branch" | "git" | "branch" => Icon::GitBranch,
        "folder" | "files" => Icon::Folder,
        "code" | "code2" => Icon::Code2,
        "search" => Icon::Search,
        "info" => Icon::Info,
        "refresh" => Icon::Refresh,
        "palette" | "theme" => Icon::Palette,
        "file" | "file-text" => Icon::FileText,
        slug => Icon::from_lucide_name(slug).unwrap_or(Icon::Blocks),
    }
}

/// Executes a direct argv command silently (no console flash on Windows) in `cwd`,
/// preserving blank lines for unified diff / document preview output.
pub(crate) fn run_plugin_exec_raw(
    argv: &[String],
    cwd: Option<&Path>,
) -> Result<Vec<String>, String> {
    let Some((program, args)) = argv.split_first() else {
        return Err("插件命令缺少可执行程序".into());
    };
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().map_err(|err| err.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        let lines: Vec<String> = stdout
            .lines()
            .map(|l| l.trim_end_matches('\r').to_owned())
            .collect();
        Ok(lines)
    } else {
        let msg = stderr
            .lines()
            .chain(stdout.lines())
            .find(|l| !l.trim().is_empty())
            .map(|s| s.trim().chars().take(72).collect::<String>())
            .unwrap_or_else(|| format!("退出码 {:?}", output.status.code()));
        Err(msg)
    }
}

/// Executes a direct argv command silently (no console flash on Windows) in `cwd`.
///
/// Returns non-empty trimmed stdout lines on success, or a concise error summary.
pub(crate) fn run_plugin_exec(argv: &[String], cwd: Option<&Path>) -> Result<Vec<String>, String> {
    let lines = run_plugin_exec_raw(argv, cwd)?;
    Ok(lines.into_iter().filter(|l| !l.trim().is_empty()).collect())
}

/// Payload opened inside the Liquid Glass scrollable preview/diff modal sheet.
#[derive(Clone, Debug)]
pub(crate) struct PluginPreviewPayload {
    pub title: String,
    pub format: PreviewFormat,
    pub lines: Vec<String>,
    pub open_path: Option<PathBuf>,
}

/// Result of executing a plugin panel row or item action.
#[derive(Clone, Debug)]
pub(crate) enum PluginActionOutcome {
    Notice(String),
    Preview(PluginPreviewPayload),
}

fn tone_priority(tone: DecorationTone) -> u8 {
    match tone {
        DecorationTone::Deleted => 4,
        DecorationTone::Modified => 3,
        DecorationTone::Added => 2,
        DecorationTone::Renamed => 1,
        DecorationTone::Info => 0,
    }
}

/// Synthesizes an added-file unified preview when a diff command produces empty output
/// for a brand-new untracked local UTF-8 text file.
fn fallback_new_file_diff(rel: &str, cwd: Option<&Path>) -> Option<Vec<String>> {
    let path = cwd?.join(rel);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let content_lines: Vec<&str> = text.lines().take(500).collect();
    let mut out = Vec::with_capacity(content_lines.len() + 3);
    out.push("--- /dev/null".to_owned());
    out.push(format!("+++ b/{rel}"));
    out.push(format!("@@ -0,0 +1,{} @@", content_lines.len()));
    for line in content_lines {
        out.push(format!("+{line}"));
    }
    Some(out)
}

/// Concise one-line summary for `StatusBar` notifications after executing a plugin command.
pub(crate) fn summarize_exec_output(lines: &[String]) -> String {
    lines
        .iter()
        .find(|l| !l.trim().is_empty())
        .map(|s| s.trim().chars().take(64).collect::<String>())
        .unwrap_or_else(|| "完成".into())
}

/// Immutable status bar pill rendered for an active plugin's `StatusItemContribution`.
#[derive(Clone, Debug)]
pub(crate) struct PluginStatusBadge {
    pub item_id: String,
    pub icon: Icon,
    pub label: String,
    pub active: bool,
}

/// Compact switcher tab rendered at the top of the left floating island when tool plugins contribute left panels.
#[derive(Clone, Debug)]
pub(crate) struct PluginPanelTab {
    pub panel_id: String,
    pub title: String,
    pub icon: Icon,
    pub active: bool,
}

/// Snapshot of a compact action button inside an `ActionBar` section.
#[derive(Clone, Debug)]
pub(crate) struct PluginActionSnapshot {
    pub section_id: String,
    pub action_id: String,
    pub label: String,
    pub primary: bool,
}

/// Snapshot of an inline single-line `InputForm` section.
#[derive(Clone, Debug)]
pub(crate) struct PluginInputSnapshot {
    pub section_id: String,
    pub title: String,
    pub placeholder: String,
    pub submit_label: String,
    pub text: String,
    pub focused: bool,
}

/// Snapshot of one per-row quick action button inside a `List` section.
#[derive(Clone, Debug)]
pub(crate) struct PluginListItemActionSnapshot {
    pub action_id: String,
    pub label: String,
}

/// Snapshot of one refreshable `List` section.
#[derive(Clone, Debug)]
pub(crate) struct PluginListSnapshot {
    pub section_id: String,
    pub title: String,
    pub rows: Vec<String>,
    pub empty_text: String,
    pub open_file_on_click: bool,
    pub has_click_preview: bool,
    pub highlight_prefix: String,
    pub item_actions: Vec<PluginListItemActionSnapshot>,
}

/// Rendered section union for a declarative plugin panel.
#[derive(Clone, Debug)]
pub(crate) enum PluginSectionView {
    ActionBar {
        title: String,
        actions: Vec<PluginActionSnapshot>,
    },
    InputForm(PluginInputSnapshot),
    List(PluginListSnapshot),
}

/// Complete immutable snapshot of the currently visible left plugin panel.
#[derive(Clone, Debug)]
pub(crate) struct PluginPanelView {
    pub panel_id: String,
    pub title: String,
    pub icon: Icon,
    pub sections: Vec<PluginSectionView>,
}

/// Runtime state for all active plugin panels & live status bar items.
#[derive(Default)]
pub(crate) struct PluginHost {
    /// Currently selected left-island plugin panel ID (`None` shows built-in Explorer).
    active_left_panel: Option<String>,
    /// Live display labels for status items keyed by `StatusItemContribution::id`.
    status_labels: HashMap<String, String>,
    /// Cached output lines for `List` sections keyed by `(panel_id, section_id)`.
    section_rows: HashMap<(String, String), Vec<String>>,
    /// User-entered text for `InputForm` sections keyed by `(panel_id, section_id)`.
    section_inputs: HashMap<(String, String), String>,
    /// Currently focused plugin panel input `(panel_id, section_id)`.
    focused_input: Option<(String, String)>,
    /// File-level Explorer badges keyed by canonical file path.
    file_badges: HashMap<PathBuf, (String, DecorationTone)>,
    /// Ancestor directory indicator dots propagated from `file_badges`.
    dir_badges: HashMap<PathBuf, DecorationTone>,
}

impl PluginHost {
    pub fn active_left_panel(&self) -> Option<&str> {
        self.active_left_panel.as_deref()
    }

    pub fn file_badges(&self) -> &HashMap<PathBuf, (String, DecorationTone)> {
        &self.file_badges
    }

    pub fn dir_badges(&self) -> &HashMap<PathBuf, DecorationTone> {
        &self.dir_badges
    }

    pub fn has_input_focus(&self) -> bool {
        self.focused_input.is_some()
    }

    pub fn clear_focus(&mut self) {
        self.focused_input = None;
    }

    pub fn focus_input(&mut self, panel_id: String, section_id: String) {
        self.section_inputs
            .entry((panel_id.clone(), section_id.clone()))
            .or_default();
        self.focused_input = Some((panel_id, section_id));
    }

    pub fn insert_text(&mut self, s: &str) -> bool {
        let Some(key) = self.focused_input.clone() else {
            return false;
        };
        let entry = self.section_inputs.entry(key).or_default();
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return false;
        }
        entry.push_str(&clean);
        true
    }

    pub fn backspace(&mut self) -> bool {
        let Some(key) = self.focused_input.clone() else {
            return false;
        };
        self.section_inputs
            .get_mut(&key)
            .is_some_and(|val| val.pop().is_some())
    }

    pub fn focused_submit_target(&self) -> Option<(String, String)> {
        self.focused_input.clone()
    }

    pub fn input_value(&self, panel_id: &str, section_id: &str) -> &str {
        self.section_inputs
            .get(&(panel_id.to_owned(), section_id.to_owned()))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn clear_input(&mut self, panel_id: &str, section_id: &str) {
        if let Some(val) = self
            .section_inputs
            .get_mut(&(panel_id.to_owned(), section_id.to_owned()))
        {
            val.clear();
        }
    }

    /// Ensures the active left panel still belongs to an enabled plugin.
    pub fn prune_disabled(&mut self, registry: &PluginRegistry) {
        if let Some(id) = self.active_left_panel.as_deref()
            && registry.find_active_panel(id).is_none()
        {
            self.active_left_panel = None;
            self.focused_input = None;
        }
    }

    /// Selects a left-island panel (`None` = built-in Explorer) and refreshes its sections.
    pub fn select_left_panel(
        &mut self,
        panel_id: Option<String>,
        registry: &PluginRegistry,
        cwd: Option<&Path>,
    ) {
        self.focused_input = None;
        self.active_left_panel = panel_id;
        if self.active_left_panel.is_some() {
            self.refresh_active_panel(registry, cwd);
        }
    }

    /// Refreshes live badges for all enabled plugin `status_items`.
    pub fn refresh_status_items(&mut self, registry: &PluginRegistry, cwd: Option<&Path>) {
        self.status_labels.clear();
        for (_, item) in registry.active_status_items() {
            let live = if !item.exec.is_empty() && cwd.is_some() {
                run_plugin_exec(&item.exec, cwd)
                    .ok()
                    .and_then(|lines| lines.into_iter().next())
                    .map(|s| s.trim().chars().take(28).collect::<String>())
                    .filter(|s| !s.is_empty())
            } else {
                None
            };
            self.status_labels
                .insert(item.id.clone(), live.unwrap_or_else(|| item.label.clone()));
        }
    }

    /// Refreshes Explorer file-tree badges contributed by enabled `file_decorations` providers.
    pub fn refresh_file_decorations(&mut self, registry: &PluginRegistry, root: Option<&Path>) {
        self.file_badges.clear();
        self.dir_badges.clear();
        let Some(root) = root else {
            return;
        };
        let clean_root = canonical_clean(root);
        for (_, provider) in registry.active_file_decorations() {
            if provider.exec.is_empty() {
                continue;
            }
            let Ok(lines) = run_plugin_exec(&provider.exec, Some(&clean_root)) else {
                continue;
            };
            for (rel, label, tone) in parse_porcelain_file_badges(&lines) {
                let joined = clean_root.join(&rel);
                let clean_path = canonical_clean(&joined);
                self.file_badges.insert(clean_path.clone(), (label, tone));
                let mut cur = clean_path.parent();
                while let Some(dir) = cur {
                    if !dir.starts_with(&clean_root) || dir == clean_root {
                        break;
                    }
                    self.dir_badges
                        .entry(dir.to_path_buf())
                        .and_modify(|existing| {
                            if tone_priority(tone) > tone_priority(*existing) {
                                *existing = tone;
                            }
                        })
                        .or_insert(tone);
                    cur = dir.parent();
                }
            }
        }
    }

    /// Refreshes all `List` sections of the currently selected left plugin panel.
    pub fn refresh_active_panel(&mut self, registry: &PluginRegistry, cwd: Option<&Path>) {
        let Some(panel_id) = self.active_left_panel.clone() else {
            return;
        };
        let Some((_, panel)) = registry.find_active_panel(&panel_id) else {
            return;
        };
        for sec in &panel.sections {
            match sec.kind {
                PanelSectionKind::List if !sec.exec.is_empty() => {
                    let rows = if cwd.is_some() {
                        match run_plugin_exec(&sec.exec, cwd) {
                            Ok(mut lines) => {
                                lines.truncate(sec.max_items.max(1));
                                lines
                            }
                            Err(_) => Vec::new(),
                        }
                    } else {
                        Vec::new()
                    };
                    self.section_rows
                        .insert((panel_id.clone(), sec.id.clone()), rows);
                }
                PanelSectionKind::InputForm => {
                    self.section_inputs
                        .entry((panel_id.clone(), sec.id.clone()))
                        .or_default();
                }
                _ => {}
            }
        }
    }

    /// Executes an `ActionBar` button inside a panel and returns a status message.
    pub fn run_panel_action(
        &mut self,
        registry: &PluginRegistry,
        panel_id: &str,
        section_id: &str,
        action_id: &str,
        cwd: Option<&Path>,
    ) -> Option<String> {
        let (plugin, panel) = registry.find_active_panel(panel_id)?;
        let sec = panel.sections.iter().find(|s| s.id == section_id)?;
        let act = sec.actions.iter().find(|a| a.id == action_id)?;
        let msg = match run_plugin_exec(&act.exec, cwd) {
            Ok(lines) => format!(
                "{} · {}: {}",
                plugin.manifest.name,
                act.label,
                summarize_exec_output(&lines)
            ),
            Err(err) => format!("{} · {} 失败: {err}", plugin.manifest.name, act.label),
        };
        self.refresh_status_items(registry, cwd);
        self.refresh_file_decorations(registry, cwd);
        self.refresh_active_panel(registry, cwd);
        Some(msg)
    }

    /// Submits an `InputForm` section using the user's entered text and returns a status message.
    pub fn submit_panel_input(
        &mut self,
        registry: &PluginRegistry,
        panel_id: &str,
        section_id: &str,
        cwd: Option<&Path>,
    ) -> Option<String> {
        let (plugin, panel) = registry.find_active_panel(panel_id)?;
        let sec = panel.sections.iter().find(|s| s.id == section_id)?;
        let input_text = self.input_value(panel_id, section_id).to_owned();
        let Some(argv) = expand_exec_template(&sec.exec, Some(&input_text), None) else {
            return Some(format!("{}：请先输入内容", sec.title));
        };
        let label = if sec.submit_label.is_empty() {
            sec.title.as_str()
        } else {
            sec.submit_label.as_str()
        };
        let msg = match run_plugin_exec(&argv, cwd) {
            Ok(lines) => {
                self.clear_input(panel_id, section_id);
                format!(
                    "{} · {label}: {}",
                    plugin.manifest.name,
                    summarize_exec_output(&lines)
                )
            }
            Err(err) => format!("{} · {label} 失败: {err}", plugin.manifest.name),
        };
        self.refresh_status_items(registry, cwd);
        self.refresh_file_decorations(registry, cwd);
        self.refresh_active_panel(registry, cwd);
        Some(msg)
    }

    /// Executes a per-row quick action button (`差异`, `+`, `-`, `切`, etc.) on one `List` item.
    pub fn run_panel_item_action(
        &mut self,
        registry: &PluginRegistry,
        panel_id: &str,
        section_id: &str,
        action_id: &str,
        row_text: &str,
        cwd: Option<&Path>,
    ) -> Option<PluginActionOutcome> {
        let (plugin, panel) = registry.find_active_panel(panel_id)?;
        let sec = panel.sections.iter().find(|s| s.id == section_id)?;
        let act = sec.item_actions.iter().find(|a| a.id == action_id)?;
        let argv = expand_exec_template(&act.exec, None, Some(row_text))?;
        if act.preview {
            let title = if act.preview_title.is_empty() {
                format!("{} · {}", act.label, extract_item_tail(row_text))
            } else {
                expand_text_template(&act.preview_title, row_text)
            };
            let tail = extract_item_tail(row_text);
            let open_path = cwd.map(|dir| dir.join(tail)).filter(|p| p.is_file());
            return match run_plugin_exec_raw(&argv, cwd) {
                Ok(mut lines) => {
                    if lines.is_empty()
                        && act.preview_format == PreviewFormat::Diff
                        && let Some(synth) = fallback_new_file_diff(tail, cwd)
                    {
                        lines = synth;
                    }
                    Some(PluginActionOutcome::Preview(PluginPreviewPayload {
                        title,
                        format: act.preview_format,
                        lines,
                        open_path,
                    }))
                }
                Err(err) => Some(PluginActionOutcome::Notice(format!(
                    "{} · {} 失败: {err}",
                    plugin.manifest.name, act.label
                ))),
            };
        }

        let msg = match run_plugin_exec(&argv, cwd) {
            Ok(lines) => format!(
                "{} · {}: {}",
                plugin.manifest.name,
                act.label,
                summarize_exec_output(&lines)
            ),
            Err(err) => format!("{} · {} 失败: {err}", plugin.manifest.name, act.label),
        };
        self.refresh_status_items(registry, cwd);
        self.refresh_file_decorations(registry, cwd);
        self.refresh_active_panel(registry, cwd);
        Some(PluginActionOutcome::Notice(msg))
    }

    /// Executes a `List` section's `click_preview_exec` command when clicking a list row.
    pub fn run_panel_row_preview(
        &self,
        registry: &PluginRegistry,
        panel_id: &str,
        section_id: &str,
        row_text: &str,
        cwd: Option<&Path>,
    ) -> Option<PluginActionOutcome> {
        let (plugin, panel) = registry.find_active_panel(panel_id)?;
        let sec = panel.sections.iter().find(|s| s.id == section_id)?;
        let argv = expand_exec_template(&sec.click_preview_exec, None, Some(row_text))?;
        let title = if sec.click_preview_title.is_empty() {
            format!("{} · {}", sec.title, row_text.trim())
        } else {
            expand_text_template(&sec.click_preview_title, row_text)
        };
        match run_plugin_exec_raw(&argv, cwd) {
            Ok(lines) => Some(PluginActionOutcome::Preview(PluginPreviewPayload {
                title,
                format: sec.click_preview_format,
                lines,
                open_path: None,
            })),
            Err(err) => Some(PluginActionOutcome::Notice(format!(
                "{} · {} 失败: {err}",
                plugin.manifest.name, sec.title
            ))),
        }
    }

    /// Builds live status bar badges for all enabled plugins.
    pub fn status_badges(&self, registry: &PluginRegistry) -> Vec<PluginStatusBadge> {
        registry
            .active_status_items()
            .map(|(_, item)| {
                let label = self
                    .status_labels
                    .get(&item.id)
                    .cloned()
                    .unwrap_or_else(|| item.label.clone());
                let active = item
                    .panel
                    .as_deref()
                    .is_some_and(|p| self.active_left_panel.as_deref() == Some(p));
                PluginStatusBadge {
                    item_id: item.id.clone(),
                    icon: icon_for_name(&item.icon),
                    label,
                    active,
                }
            })
            .collect()
    }

    /// Builds top tab switcher metadata for enabled `PanelPosition::Left` panels.
    pub fn left_panel_tabs(&self, registry: &PluginRegistry) -> Vec<PluginPanelTab> {
        registry
            .active_panels()
            .filter(|(_, panel)| panel.position == PanelPosition::Left)
            .map(|(_, panel)| PluginPanelTab {
                panel_id: panel.id.clone(),
                title: panel.title.clone(),
                icon: icon_for_name(&panel.icon),
                active: self.active_left_panel.as_deref() == Some(panel.id.as_str()),
            })
            .collect()
    }

    /// Builds the full declarative snapshot for the currently open left plugin panel.
    pub fn active_panel_view(&self, registry: &PluginRegistry) -> Option<PluginPanelView> {
        let panel_id = self.active_left_panel.as_deref()?;
        let (_, panel) = registry.find_active_panel(panel_id)?;
        let sections = panel
            .sections
            .iter()
            .map(|sec| match sec.kind {
                PanelSectionKind::ActionBar => PluginSectionView::ActionBar {
                    title: sec.title.clone(),
                    actions: sec
                        .actions
                        .iter()
                        .map(|a| PluginActionSnapshot {
                            section_id: sec.id.clone(),
                            action_id: a.id.clone(),
                            label: a.label.clone(),
                            primary: a.primary,
                        })
                        .collect(),
                },
                PanelSectionKind::InputForm => PluginSectionView::InputForm(PluginInputSnapshot {
                    section_id: sec.id.clone(),
                    title: sec.title.clone(),
                    placeholder: sec.placeholder.clone(),
                    submit_label: if sec.submit_label.is_empty() {
                        "执行".into()
                    } else {
                        sec.submit_label.clone()
                    },
                    text: self.input_value(panel_id, &sec.id).to_owned(),
                    focused: self
                        .focused_input
                        .as_ref()
                        .is_some_and(|(p, s)| p == panel_id && s == &sec.id),
                }),
                PanelSectionKind::List => PluginSectionView::List(PluginListSnapshot {
                    section_id: sec.id.clone(),
                    title: sec.title.clone(),
                    rows: self
                        .section_rows
                        .get(&(panel_id.to_owned(), sec.id.clone()))
                        .cloned()
                        .unwrap_or_default(),
                    empty_text: if sec.empty_text.is_empty() {
                        "暂无内容".into()
                    } else {
                        sec.empty_text.clone()
                    },
                    open_file_on_click: sec.open_file_on_click,
                    has_click_preview: !sec.click_preview_exec.is_empty(),
                    highlight_prefix: sec.highlight_prefix.clone(),
                    item_actions: sec
                        .item_actions
                        .iter()
                        .map(|a| PluginListItemActionSnapshot {
                            action_id: a.id.clone(),
                            label: a.label.clone(),
                        })
                        .collect(),
                }),
            })
            .collect();

        Some(PluginPanelView {
            panel_id: panel.id.clone(),
            title: panel.title.clone(),
            icon: icon_for_name(&panel.icon),
            sections,
        })
    }
}
