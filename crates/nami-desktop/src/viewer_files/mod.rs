//! Native file dialogs, `lume-backend` atomic saves, external change checks,
//! and multi-tab document lifecycle operations.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lume_backend::fs;
use lume_i18n::t;
use lume_markdown_renderer::{EditMode, MarkdownEditor, MarkdownImage};
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use winit::window::Window;

use super::viewer_storage::{
    DiskVersion, DocumentSave, DraftRecord, canonical_clean, disk_version, draft_key_for_path,
    file_stamp, list_drafts, load_draft_by_key, load_draft_for_path, now_millis, read_document,
    remove_draft, save_document_version, save_draft, tr,
};
use super::{DocumentTab, TITLE, Viewer};

pub(super) fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"]
                .iter()
                .any(|valid| ext.eq_ignore_ascii_case(valid))
        })
}

fn file_dialog(window: &Window) -> FileDialog {
    FileDialog::new()
        .set_parent(window)
        .add_filter(
            "Markdown 与代码文件",
            &[
                "md", "markdown", "mdown", "mkd", "txt", "rs", "ts", "tsx", "js", "jsx", "py",
                "go", "c", "cpp", "h", "hpp", "java", "css", "scss", "html", "xml", "json", "yaml",
                "yml", "toml", "sql", "sh", "ps1", "vue",
            ],
        )
        .add_filter("Markdown", &["md", "markdown", "mdown", "mkd"])
        .add_filter("所有文件", &["*"])
}

impl Viewer {
    pub(super) fn refresh_title(&self) {
        if let Some(window) = &self.window {
            let tab = self.active();
            let filename = tab
                .path
                .as_deref()
                .map(|path| path.file_name().unwrap_or(path.as_os_str()))
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| tab.name.clone());
            let modified = if tab.markdown.is_dirty() { " •" } else { "" };
            let mode_tag = if tab.markdown.is_code_file() {
                ""
            } else if tab.markdown.mode() == EditMode::Source {
                " [源码]"
            } else {
                ""
            };
            window.set_title(&format!("{filename}{modified}{mode_tag} · {TITLE}"));
        }
    }

    pub(super) fn show_error(&self, operation: &str, error: &dyn std::fmt::Display) {
        eprintln!("{operation}：{error}");
        if let Some(window) = self.window.as_deref() {
            MessageDialog::new()
                .set_parent(window)
                .set_level(MessageLevel::Error)
                .set_title(operation)
                .set_description(error.to_string())
                .show();
        }
    }

    fn pick_save_path(&self, idx: usize) -> Option<PathBuf> {
        let window = self.window.as_deref()?;
        let tab = &self.tabs[idx];
        let name = tab
            .path
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_else(|| OsStr::new("未命名.md"))
            .to_string_lossy();
        let mut dialog = file_dialog(window).set_file_name(name.as_ref());
        if let Some(folder) = tab
            .path
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| self.workspace.root())
        {
            dialog = dialog.set_directory(folder);
        }
        let mut path = dialog.save_file()?;
        if path.extension().is_none() {
            path.set_extension("md");
            // The native picker confirmed only the name it returned.
            if fs::symlink_metadata(&path).is_ok()
                && tab.path.as_deref() != Some(canonical_clean(&path).as_path())
                && MessageDialog::new()
                    .set_parent(window)
                    .set_title(t!("viewer-save-conflict"))
                    .set_description(t!(
                        "viewer-save-confirm-extension",
                        name = path.file_name()?.to_string_lossy().into_owned()
                    ))
                    .set_level(MessageLevel::Warning)
                    .set_buttons(MessageButtons::OkCancel)
                    .show()
                    != MessageDialogResult::Ok
            {
                return None;
            }
        }
        Some(path)
    }

    pub(super) fn save_document(&mut self, save_as: bool) -> bool {
        let idx = self.active_tab;
        self.save_tab(idx, save_as)
    }

    pub(super) fn save_tab(&mut self, idx: usize, save_as: bool) -> bool {
        let Some(tab) = self.tabs.get(idx) else {
            return false;
        };
        if save_as || tab.path.is_none() {
            return self.save_as(idx, false);
        }
        let path = tab.path.clone().expect("a named tab");
        let expected = tab.disk_fingerprint.map(DiskVersion::File);
        self.save_to_path(idx, &path, expected, true)
    }

    pub(super) fn save_as(&mut self, idx: usize, resolving_conflict: bool) -> bool {
        let Some(selected) = self.pick_save_path(idx) else {
            return false;
        };
        let path = canonical_clean(&selected);
        let tab = &self.tabs[idx];
        if tab.path.as_ref() == Some(&path) {
            if resolving_conflict {
                self.show_error(t!("viewer-save-conflict"), &t!("viewer-save-pick-other"));
                return false;
            }
            return self.save_tab(idx, false);
        }
        if self
            .tabs
            .iter()
            .any(|other| other.path.as_ref() == Some(&path))
            || load_draft_for_path(&self.app_paths, &path).is_some()
        {
            self.show_error(
                t!("viewer-save-conflict"),
                &t!("viewer-save-destination-in-use"),
            );
            return false;
        }
        match disk_version(&path) {
            Ok(expected) => self.save_to_path(idx, &path, Some(expected), false),
            Err(error) => {
                self.show_error("保存失败", &error);
                false
            }
        }
    }

    pub(super) fn save_to_path(
        &mut self,
        idx: usize,
        path: &Path,
        expected: Option<DiskVersion>,
        offer_resolution: bool,
    ) -> bool {
        let result = save_document_version(path, expected, |file| {
            self.tabs[idx].markdown.write_markdown(file)
        });
        let (stamp, fingerprint) = match result {
            Ok(DocumentSave::Saved(stamp, fingerprint)) => (stamp, fingerprint),
            Ok(DocumentSave::Conflict(current)) if offer_resolution => {
                self.tabs[idx].externally_modified = true;
                self.flush_tab_draft(idx);
                self.request_redraw();
                return self.resolve_save_conflict(idx, path, current);
            }
            Ok(DocumentSave::Conflict(_)) => {
                self.show_error(t!("viewer-save-conflict"), &t!("viewer-save-changed-again"));
                return false;
            }
            Err(error) => {
                self.show_error("保存失败", &error);
                return false;
            }
        };
        let clean = canonical_clean(path);
        let moved = self.tabs[idx].path.as_ref() != Some(&clean);
        let old_key = &self.tabs[idx].draft_key;
        let new_key = draft_key_for_path(&clean);
        remove_draft(&self.app_paths, old_key);
        {
            let tab = &mut self.tabs[idx];
            tab.path = Some(clean.clone());
            tab.name = clean
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "未命名.md".into());
            tab.disk_stamp = Some(stamp);
            tab.disk_fingerprint = Some(fingerprint);
            tab.externally_modified = false;
            tab.draft_key = new_key;
            tab.markdown.mark_saved();
            tab.draft_saved_rev = tab.markdown.revision();
            tab.last_edit_at = None;
        }
        self.prefs.record_recent(&clean);
        self.persist_preferences();
        if self.workspace.root().is_none()
            && let Some(parent) = clean.parent()
        {
            self.set_workspace_root(parent.to_owned());
        } else {
            self.workspace.refresh();
        }
        self.refresh_drafts_cache();
        self.refresh_plugin_host();
        if moved && idx == self.active_tab {
            self.active_mut().markdown.clear_images();
            self.reload_images();
        }
        self.schedule_session_save();
        self.refresh_title();
        self.request_redraw();
        true
    }

    fn resolve_save_conflict(&mut self, idx: usize, path: &Path, current: DiskVersion) -> bool {
        let name = self.tabs[idx].display_title();
        let deleted = current == DiskVersion::Missing;
        let detail = if deleted {
            t!("viewer-save-file-missing", name = name)
        } else {
            t!("viewer-save-file-changed", name = name)
        };
        let local_text = self.tabs[idx].markdown.markdown();
        let disk_text = (!deleted)
            .then(|| read_document(path).ok().map(|(src, _, _)| src))
            .flatten();
        self.open_conflict_dialog(
            idx,
            path.to_path_buf(),
            t!("viewer-save-conflict").to_owned(),
            detail,
            deleted,
            Some(current),
            local_text,
            disk_text,
        );
        false
    }

    pub(super) fn archive_tab_as_draft(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let key = format!("archived-{}-{}", now_millis(), tab.id);
        let record = DraftRecord {
            key,
            path: None,
            name: tab.display_title(),
            content: tab.markdown.markdown(),
            saved_at_ms: now_millis(),
            base_fingerprint: None,
        };
        let _ = save_draft(&self.app_paths, &record);
        remove_draft(&self.app_paths, &tab.draft_key);
        self.refresh_drafts_cache();
        self.set_status_notice(tr("已保留为本地草稿", "Saved as local draft"));
    }

    pub(super) fn reopen_draft_by_key(&mut self, key: &str) {
        let Some(record) = load_draft_by_key(&self.app_paths, key) else {
            self.refresh_drafts_cache();
            return;
        };
        if let Some(path) = record.path.as_deref()
            && fs::is_file(path)
        {
            self.open_or_focus_file(path);
            return;
        }
        let id = self.alloc_tab_id();
        let style = self.current_style();
        let mut markdown = MarkdownEditor::from_draft("", &record.content);
        markdown.set_code_line_numbers(self.prefs.code_line_numbers);
        markdown.set_code_editor_options(self.prefs.code_editor_options());
        let mut tab = DocumentTab::new(id, markdown, None, record.name, style);
        tab.draft_key = record.key;
        self.prepare_tab_switch();
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.reset_transient_ui();
        self.sync_tab_pill(true);
        self.sync_inspector_for_active_doc();
        self.schedule_session_save();
        self.refresh_title();
        self.request_redraw();
    }

    pub(super) fn delete_draft_by_key(&mut self, key: &str) {
        remove_draft(&self.app_paths, key);
        self.refresh_drafts_cache();
        self.set_status_notice(tr("已删除草稿", "Draft deleted"));
        self.request_redraw();
    }

    pub(super) fn refresh_drafts_cache(&mut self) {
        self.cached_drafts = list_drafts(&self.app_paths);
    }

    pub(super) fn choose_document(&mut self) {
        if let Some(path) = self
            .window
            .as_deref()
            .and_then(|window| file_dialog(window).pick_file())
        {
            self.open_or_focus_file(&path);
        }
    }

    pub(super) fn choose_folder(&mut self) {
        let Some(window) = self.window.as_deref() else {
            return;
        };
        let mut dialog = FileDialog::new().set_parent(window);
        if let Some(dir) = self.workspace.root() {
            dialog = dialog.set_directory(dir);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.set_workspace_root(dir);
            self.set_sidebar_open(true);
            self.sidebar_tab = super::viewer_storage::SidebarTab::Files;
            self.sidebar_scroll_y = 0.0;
            self.prefs.sidebar_tab = self.sidebar_tab;
            self.persist_preferences();
            self.persist_session();
            self.refresh_plugin_host();
            self.request_redraw();
        }
    }

    pub(super) fn open_or_focus_file(&mut self, path: &Path) {
        let clean = canonical_clean(path);
        if let Some(existing) = self
            .tabs
            .iter()
            .position(|tab| tab.path.as_deref() == Some(clean.as_path()))
        {
            self.switch_to_tab(existing);
            return;
        }
        let reuse_single_clean = self.tabs.len() == 1
            && self.tabs[0].path.is_none()
            && !self.tabs[0].markdown.is_dirty();
        match self.load_tab_from_disk(&clean) {
            Ok((tab, recovered)) => {
                if reuse_single_clean {
                    let old_key = self.tabs[0].draft_key.clone();
                    remove_draft(&self.app_paths, &old_key);
                    self.tabs[0] = tab;
                    self.active_tab = 0;
                } else {
                    self.prepare_tab_switch();
                    self.tabs.push(tab);
                    self.active_tab = self.tabs.len() - 1;
                }
                self.prefs.record_recent(&clean);
                if self.workspace.root().is_none()
                    && let Some(parent) = clean.parent()
                {
                    self.set_workspace_root(parent.to_owned());
                }
                self.persist_preferences();
                self.reset_transient_ui();
                self.sync_tab_pill(true);
                self.sync_inspector_for_active_doc();
                self.refresh_plugin_host();
                self.reload_images();
                self.schedule_session_save();
                if recovered {
                    self.set_status_notice(tr("已恢复未保存草稿", "Recovered unsaved draft"));
                }
                self.refresh_title();
                self.request_redraw();
            }
            Err(error) => self.show_error("打开文档失败", &error),
        }
    }

    pub(super) fn load_tab_from_disk(
        &mut self,
        clean: &Path,
    ) -> std::io::Result<(DocumentTab, bool)> {
        let (disk_source, stamp, fingerprint) = read_document(clean)?;
        let id = self.alloc_tab_id();
        let name = clean
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名.md".into());
        let style = self.current_style();
        let draft = load_draft_for_path(&self.app_paths, clean)
            .filter(|draft| draft.content != disk_source);
        let recovered = draft.is_some();
        let base_fingerprint = draft
            .as_ref()
            .map_or(Some(fingerprint), |draft| draft.base_fingerprint);
        let mut markdown = match draft {
            Some(draft) => MarkdownEditor::from_draft(&disk_source, &draft.content),
            None => MarkdownEditor::new(&disk_source),
        };
        markdown.set_source_language_for_file(&name);
        markdown.set_code_editor_options(self.prefs.code_editor_options());
        if !super::viewer_storage::is_markdown_file(clean) {
            markdown.set_code_file(true);
        }
        let mut tab = DocumentTab::new(id, markdown, Some(clean.to_owned()), name, style);
        tab.disk_stamp = Some(stamp);
        tab.disk_fingerprint = base_fingerprint;
        tab.externally_modified = base_fingerprint != Some(fingerprint);
        tab.markdown
            .set_code_line_numbers(self.prefs.code_line_numbers);
        Ok((tab, recovered))
    }

    pub(super) fn check_external_changes(&mut self) {
        let idx = self.active_tab;
        let Some(path) = self.tabs.get(idx).and_then(|t| t.path.clone()) else {
            return;
        };
        let current_stamp = file_stamp(&path);
        if self.tabs[idx].disk_stamp == current_stamp {
            return;
        }
        if !self.tabs[idx].markdown.is_dirty()
            && let Ok((fresh, stamp, fingerprint)) = read_document(&path)
        {
            self.apply_disk_version(idx, &fresh, stamp, fingerprint);
            self.set_status_notice(tr("已自动同步外部修改", "Synced external disk changes"));
            return;
        }
        // The watcher remembers what it observed. Saving still compares against the loaded bytes.
        self.tabs[idx].disk_stamp = current_stamp;
        self.tabs[idx].externally_modified = true;
        self.request_redraw();
    }

    pub(super) fn reload_active_from_disk(&mut self) {
        let idx = self.active_tab;
        if self.tabs[idx].markdown.is_dirty()
            && let Some(path) = self.tabs[idx].path.clone()
        {
            let local_text = self.tabs[idx].markdown.markdown();
            let disk_text = read_document(&path).ok().map(|(src, _, _)| src);
            let deleted = disk_text.is_none();
            let expected = disk_version(&path).ok();
            self.open_conflict_dialog(
                idx,
                path,
                t!("viewer-save-conflict").to_owned(),
                t!("viewer-save-confirm-reload").to_owned(),
                deleted,
                expected,
                local_text,
                disk_text,
            );
            return;
        }
        self.reload_tab_from_disk(idx);
    }

    pub(super) fn reload_tab_from_disk(&mut self, idx: usize) -> bool {
        let Some(path) = self.tabs[idx].path.as_deref() else {
            return false;
        };
        match read_document(path) {
            Ok((fresh, stamp, fingerprint)) => {
                remove_draft(&self.app_paths, &self.tabs[idx].draft_key);
                self.refresh_drafts_cache();
                self.apply_disk_version(idx, &fresh, stamp, fingerprint);
                self.set_status_notice(tr("已重新加载磁盘文件", "Reloaded from disk"));
                true
            }
            Err(error) => {
                self.show_error("重载文档失败", &error);
                false
            }
        }
    }

    fn apply_disk_version(
        &mut self,
        idx: usize,
        fresh: &str,
        stamp: super::FileStamp,
        fingerprint: super::Fingerprint,
    ) {
        let tab = &mut self.tabs[idx];
        tab.markdown.load(fresh);
        tab.disk_stamp = Some(stamp);
        tab.disk_fingerprint = Some(fingerprint);
        tab.externally_modified = false;
        tab.draft_saved_rev = tab.markdown.revision();
        tab.last_edit_at = None;
        if idx == self.active_tab {
            self.reset_transient_ui();
            self.reload_images();
            self.refresh_title();
        } else {
            tab.markdown.clear_images();
        }
        self.request_redraw();
    }

    pub(super) fn flush_active_draft(&mut self) {
        let idx = self.active_tab;
        self.flush_tab_draft(idx);
    }

    pub(super) fn flush_tab_draft(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get_mut(idx) else {
            return;
        };
        let rev = tab.markdown.revision();
        if !tab.markdown.is_dirty() {
            if tab.draft_saved_rev != rev {
                remove_draft(&self.app_paths, &tab.draft_key);
                tab.draft_saved_rev = rev;
                self.refresh_drafts_cache();
            }
            return;
        }
        if tab.draft_saved_rev == rev {
            return;
        }
        let record = DraftRecord {
            key: tab.draft_key.clone(),
            path: tab.path.clone(),
            name: tab.display_title(),
            content: tab.markdown.markdown(),
            saved_at_ms: now_millis(),
            base_fingerprint: tab.disk_fingerprint,
        };
        if save_draft(&self.app_paths, &record).is_ok() {
            tab.draft_saved_rev = rev;
            tab.last_edit_at = None;
            self.refresh_drafts_cache();
        }
    }

    pub(super) fn maybe_autosave_draft(&mut self) {
        let now = Instant::now();
        let should_flush = self.tabs.get(self.active_tab).is_some_and(|tab| {
            tab.markdown.is_dirty()
                && tab.draft_saved_rev != tab.markdown.revision()
                && tab
                    .last_edit_at
                    .is_some_and(|at| now.duration_since(at).as_millis() >= 1200)
        });
        if should_flush {
            self.flush_active_draft();
        }
    }

    pub(super) fn choose_image(&mut self) {
        let Some(window) = self.window.as_deref() else {
            return;
        };
        let Some(path) = FileDialog::new()
            .set_parent(window)
            .add_filter(
                "图片",
                &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"],
            )
            .pick_file()
        else {
            return;
        };
        self.insert_image_path(&path);
    }

    pub(super) fn insert_image_path(&mut self, path: &Path) {
        let location = self.markdown_image_location(path);
        let label = path
            .file_stem()
            .unwrap_or_else(|| OsStr::new("图片"))
            .to_string_lossy();
        let label = label
            .replace('\\', "\\\\")
            .replace('[', "\\[")
            .replace(']', "\\]");
        self.active_mut()
            .markdown
            .paste(&format!("![{label}](<{location}>)"));
        self.reload_images();
    }

    pub(super) fn paste_clipboard_image(&mut self, data: arboard::ImageData<'static>) {
        let width = u32::try_from(data.width).unwrap_or(0);
        let height = u32::try_from(data.height).unwrap_or(0);
        let rgba = data.bytes.into_owned();
        if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
            return;
        }
        let dir = self
            .active()
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(|parent| match self.prefs.image_folder.subdir() {
                Some(sub) => parent.join(sub),
                None => parent.to_owned(),
            })
            .unwrap_or_else(|| std::env::temp_dir().join("lume-images"));
        if let Err(error) = fs::create_dir_all(&dir) {
            self.show_error("无法创建图片目录", &error);
            return;
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let file_path = dir.join(format!("image-{stamp}.png"));
        let Some(buffer) = image::RgbaImage::from_raw(width, height, rgba.clone()) else {
            return;
        };
        if let Err(error) = buffer.save(&file_path) {
            self.show_error("无法保存剪贴板图片", &error);
            return;
        }
        let location = self.markdown_image_location(&file_path);
        if let Some(decoded) = MarkdownImage::from_rgba(width, height, rgba) {
            self.active_mut()
                .markdown
                .set_image(&location, Some(decoded));
        }
        self.active_mut()
            .markdown
            .paste(&format!("![图片](<{location}>)"));
        self.reload_images();
    }

    fn markdown_image_location(&self, path: &Path) -> String {
        let relative = self
            .active()
            .path
            .as_deref()
            .and_then(Path::parent)
            .and_then(|folder| path.strip_prefix(folder).ok())
            .unwrap_or(path);
        relative
            .to_string_lossy()
            .replace('\\', "/")
            .replace('%', "%25")
            .replace(' ', "%20")
            .replace('#', "%23")
            .replace('?', "%3F")
            .replace('<', "%3C")
            .replace('>', "%3E")
    }

    pub(super) fn create_workspace_file(&mut self, parent: &Path, raw_name: &str) {
        let trimmed = raw_name.trim();
        if trimmed.is_empty() || trimmed.contains(['/', '\\']) || trimmed == "." || trimmed == ".."
        {
            self.set_status_notice("文件名无效");
            return;
        }
        let mut target = parent.join(trimmed);
        if target.extension().is_none() {
            target.set_extension("md");
        }
        match fs::create_new(&target, b"") {
            Ok(_) => {
                self.workspace.refresh();
                self.open_or_focus_file(&target);
                self.set_status_notice(format!(
                    "已新建文件：{}",
                    target.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            Err(error) => self.show_error("新建文件失败", &error),
        }
    }

    pub(super) fn create_workspace_folder(&mut self, parent: &Path, raw_name: &str) {
        let trimmed = raw_name.trim();
        if trimmed.is_empty() || trimmed.contains(['/', '\\']) || trimmed == "." || trimmed == ".."
        {
            self.set_status_notice("文件夹名称无效");
            return;
        }
        let target = parent.join(trimmed);
        match fs::create_dir(&target) {
            Ok(()) => {
                self.workspace.refresh();
                self.set_status_notice(format!("已新建文件夹：{trimmed}"));
                self.request_redraw();
            }
            Err(error) => self.show_error("新建文件夹失败", &error),
        }
    }

    pub(super) fn rename_workspace_path(&mut self, from: &Path, raw_new_name: &str) {
        let trimmed = raw_new_name.trim();
        if trimmed.is_empty() || trimmed.contains(['/', '\\']) || trimmed == "." || trimmed == ".."
        {
            self.set_status_notice("名称无效");
            return;
        }
        let Some(parent) = from.parent() else {
            return;
        };
        let to = parent.join(trimmed);
        if to == from {
            return;
        }
        match fs::rename(from, &to) {
            Ok(()) => {
                let clean_from = canonical_clean(from);
                let clean_to = canonical_clean(&to);
                for tab in &mut self.tabs {
                    if let Some(p) = &tab.path {
                        if *p == clean_from {
                            tab.path = Some(clean_to.clone());
                            tab.name = trimmed.to_owned();
                            tab.disk_stamp = file_stamp(&clean_to);
                        } else if let Ok(rel) = p.strip_prefix(&clean_from) {
                            let updated = clean_to.join(rel);
                            tab.path = Some(updated.clone());
                            tab.disk_stamp = file_stamp(&updated);
                        }
                    }
                }
                self.workspace.refresh();
                self.refresh_title();
                self.set_status_notice(format!("已重命名为 {trimmed}"));
                self.request_redraw();
            }
            Err(error) => self.show_error("重命名失败", &error),
        }
    }

    pub(super) fn delete_workspace_path(&mut self, path: &Path) {
        let Some(window) = self.window.as_deref() else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let is_dir = fs::is_dir(path);
        let confirm = MessageDialog::new()
            .set_parent(window)
            .set_title("删除确认")
            .set_level(MessageLevel::Warning)
            .set_description(if is_dir {
                format!("确定要删除文件夹“{name}”及其全部内容吗？此操作无法撤销。")
            } else {
                format!("确定要删除文件“{name}”吗？此操作无法撤销。")
            })
            .set_buttons(MessageButtons::YesNo)
            .show();
        if confirm != MessageDialogResult::Yes {
            return;
        }
        let result = if is_dir {
            fs::remove_all(path)
        } else {
            fs::remove_file(path)
        };
        match result {
            Ok(()) => {
                let clean = canonical_clean(path);
                for tab in &mut self.tabs {
                    if tab
                        .path
                        .as_deref()
                        .is_some_and(|p| p == clean || p.starts_with(&clean))
                    {
                        tab.path = None;
                        tab.disk_stamp = None;
                        tab.disk_fingerprint = None;
                    }
                }
                self.workspace.refresh();
                self.refresh_plugin_host();
                self.refresh_title();
                self.set_status_notice(format!("已删除 {name}"));
                self.request_redraw();
            }
            Err(error) => self.show_error("删除失败", &error),
        }
    }

    pub(super) fn reveal_in_explorer(&self, path: &Path) {
        #[cfg(windows)]
        {
            if fs::is_file(path) {
                let _ = std::process::Command::new("explorer")
                    .arg(format!("/select,{}", path.display()))
                    .spawn();
            } else {
                let _ = open::that_detached(path);
            }
        }
        #[cfg(not(windows))]
        {
            let target = if fs::is_file(path) {
                path.parent().unwrap_or(path)
            } else {
                path
            };
            let _ = open::that_detached(target);
        }
    }

    pub(super) fn export_active_document(&mut self, format: super::viewer_export::ExportFormat) {
        let Some(window) = self.window.as_deref() else {
            return;
        };
        let stem = self
            .active()
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.active().name.clone());
        let suggested = format!("{stem}.{}", format.extension());
        let mut dialog = FileDialog::new()
            .set_parent(window)
            .set_file_name(&suggested)
            .add_filter(format.filter_name(), &[format.extension()]);
        if let Some(dir) = self
            .active()
            .path
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| self.workspace.root())
        {
            dialog = dialog.set_directory(dir);
        }
        let Some(mut target) = dialog.save_file() else {
            return;
        };
        if target.extension().is_none() {
            target.set_extension(format.extension());
        }
        if let Err(err) = self.write_export_to_path(format, &stem, &target) {
            self.show_error("导出失败", &err);
        } else {
            self.set_status_notice(format!(
                "已导出：{}",
                target.file_name().unwrap_or_default().to_string_lossy()
            ));
            self.request_redraw();
        }
    }

    pub(super) fn write_export_to_path(
        &self,
        format: super::viewer_export::ExportFormat,
        title: &str,
        target: &Path,
    ) -> Result<(), String> {
        use super::viewer_export::ExportFormat;

        match format {
            ExportFormat::HtmlStyled | ExportFormat::HtmlUnstyled => {
                let html = self
                    .active()
                    .markdown
                    .export_html(title, format == ExportFormat::HtmlStyled);
                super::viewer_storage::save_atomic_backend(target, |w| w.write_all(html.as_bytes()))
                    .map(|_| ())
                    .map_err(|e| super::viewer_storage::save_error_to_io(e).to_string())
            }
            ExportFormat::Png => {
                let width = f32::from(self.prefs.writing_width.pixels()) + 88.0;
                let img = self.active().markdown.rasterize_for_export(width, 2.0)?;
                let buffer = image::RgbaImage::from_raw(img.width, img.height, img.rgba)
                    .ok_or_else(|| "PNG 像素尺寸无效".to_owned())?;
                buffer.save(target).map_err(|e| e.to_string())
            }
            ExportFormat::Pdf => {
                let width = f32::from(self.prefs.writing_width.pixels()) + 88.0;
                let img = self.active().markdown.rasterize_for_export(width, 2.0)?;
                let pdf = lume_markdown_renderer::encode_pdf_from_rgba(&img);
                super::viewer_storage::save_atomic_backend(target, |w| w.write_all(&pdf))
                    .map(|_| ())
                    .map_err(|e| super::viewer_storage::save_error_to_io(e).to_string())
            }
        }
    }
}
