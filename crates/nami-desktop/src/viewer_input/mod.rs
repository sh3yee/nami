//! Windows document shortcuts, clipboard and native format commands.

use lume_markdown_renderer::{
    EditMode, ImageAlign, InlineFormat, Motion, ParagraphKind, PropertyKind, WritingCommand,
};
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use super::{
    Viewer,
    viewer_find::FindAction,
    viewer_menu::Command,
    viewer_objects::{CodeAction, ImageAction, LangPickerAction, ModalCommit},
    viewer_palette::PaletteAction,
    viewer_settings::SettingsCategory,
};

impl Viewer {
    pub(super) fn dispatch(&mut self, command: Command) {
        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        self.context_at = None;
        self.popup_focus = None;
        self.popup_keyboard = false;
        self.popup_submenu_open = false;
        self.popup_submenu_focus = None;
        self.dismiss_toolbar = false;
        match command {
            Command::Undo => {
                self.active_mut().markdown.undo();
            }
            Command::Redo => {
                self.active_mut().markdown.redo();
            }
            Command::Cut => {
                if self.copy(false) {
                    self.active_mut().markdown.delete(true);
                }
            }
            Command::Copy => {
                self.copy(false);
            }
            Command::CopyMarkdown => {
                self.copy(true);
            }
            Command::Paste => {
                self.paste_smart();
            }
            Command::PastePlain => match self.clipboard().and_then(arboard::Clipboard::get_text) {
                Ok(text) => {
                    self.active_mut().markdown.paste_plain(&text);
                    self.sync_images_if_changed();
                }
                Err(arboard::Error::ContentNotAvailable) => {}
                Err(error) => self.show_error("无法读取剪贴板", &error),
            },
            Command::SelectAll => self.active_mut().markdown.select_all(),
            Command::Format(format) => {
                self.active_mut().markdown.format(format);
            }
            Command::Paragraph(kind) => {
                self.active_mut()
                    .markdown
                    .write(WritingCommand::Paragraph(kind));
            }
            Command::Link | Command::EditLink => {
                if self.active().markdown.mode() == EditMode::Source {
                    let clipboard = self.clipboard().and_then(arboard::Clipboard::get_text).ok();
                    self.active_mut().markdown.write(WritingCommand::Link {
                        clipboard_url: clipboard.as_deref(),
                        image: false,
                    });
                } else {
                    self.open_link_modal();
                }
            }
            Command::RemoveLink => {
                if let Some(info) = self
                    .context_link
                    .take()
                    .or_else(|| self.active().markdown.link_info_at_caret())
                {
                    self.active_mut().markdown.remove_link(info.range);
                }
            }
            Command::EditImage => {
                if let Some(info) = self.active().markdown.selected_image_info() {
                    self.object_modal.open_image(info);
                }
            }
            Command::AlignImageCenter => {
                if let Some(hit) = self.active().markdown.selected_image() {
                    self.active_mut().markdown.align_image(
                        hit.source_byte,
                        hit.block_end,
                        ImageAlign::Center,
                    );
                }
            }
            Command::ResetImageSize => {
                if let Some(hit) = self.active().markdown.selected_image() {
                    self.active_mut()
                        .markdown
                        .resize_image(hit.source_byte, hit.block_end, None);
                }
            }
            Command::DeleteImage => {
                if let Some(hit) = self.active().markdown.selected_image() {
                    self.active_mut()
                        .markdown
                        .delete_image(hit.source_byte, hit.block_end);
                }
            }
            Command::EditSourceObject => {
                if let Some(obj) = self
                    .context_object
                    .take()
                    .or_else(|| self.active().markdown.source_object_at_caret())
                {
                    self.active_mut().markdown.focus_source_object(&obj);
                    self.follow_caret = true;
                }
            }
            Command::Image => self.choose_image(),
            Command::CodeBlock => self
                .active_mut()
                .markdown
                .insert_fenced_below("\x60\x60\x60"),
            Command::Table => {
                self.active_mut().markdown.write(WritingCommand::Table);
            }
            Command::TableEdit(op) => {
                self.active_mut().markdown.table_command(op);
            }
            Command::Open => self.choose_document(),
            Command::OpenFolder => self.choose_folder(),
            Command::CloseFolder => {
                self.close_workspace();
                return;
            }
            Command::NewTab => {
                self.new_tab();
                self.reset_caret_blink();
                self.request_redraw();
                return;
            }
            Command::NextTab => {
                if self.tabs.len() > 1 {
                    let next = (self.active_tab + 1) % self.tabs.len();
                    self.switch_to_tab(next);
                }
                return;
            }
            Command::PrevTab => {
                if self.tabs.len() > 1 {
                    let prev = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
                    self.switch_to_tab(prev);
                }
                return;
            }
            Command::SelectTab(idx) => {
                if idx < self.tabs.len() {
                    self.switch_to_tab(idx);
                }
                return;
            }
            Command::ToggleSidebar => {
                self.toggle_sidebar();
                return;
            }
            Command::ToggleInspector => {
                self.toggle_inspector();
                return;
            }
            Command::OpenCommandPalette => {
                self.open_command_palette();
                return;
            }
            Command::OpenLanguagePicker => {
                self.open_language_picker();
                return;
            }
            Command::OpenSettings => {
                if self.settings_dialog.is_open() {
                    self.settings_dialog.close();
                    self.request_redraw();
                } else {
                    self.open_settings(None);
                }
                return;
            }
            Command::OpenPluginsSettings => {
                self.open_settings(Some(SettingsCategory::Plugins));
                return;
            }
            Command::OpenExportDialog => {
                self.open_export_dialog();
                return;
            }
            Command::ToggleLineEnding => {
                self.toggle_line_ending();
                return;
            }
            Command::ReloadPlugins => {
                self.reload_plugins();
                return;
            }
            Command::ToggleFocusMode => {
                self.toggle_focus_mode();
                return;
            }
            Command::CloseActiveTab => {
                let idx = self.active_tab;
                if let Some(tab) = self.tabs.get(idx)
                    && (self.tabs.len() > 1 || tab.path.is_some() || tab.markdown.is_dirty())
                {
                    self.pending_close_tab_ids.clear();
                    self.request_close_tab(idx, None);
                }
                return;
            }
            Command::Save => {
                self.save_document(false);
            }
            Command::SaveAs => {
                self.save_document(true);
            }
            Command::Find => {
                let seed = (!self.active().markdown.selection().is_empty())
                    .then(|| self.active().markdown.selected_markdown());
                self.find_bar.open_find(seed.as_deref());
                self.sync_find_query();
            }
            Command::Replace => {
                let seed = (!self.active().markdown.selection().is_empty())
                    .then(|| self.active().markdown.selected_markdown());
                self.find_bar.open_replace(seed.as_deref());
                self.sync_find_query();
            }
            Command::ToggleMode => {
                if self.active().markdown.is_code_file() {
                    self.set_status_notice(super::tr(
                        "代码文件固定使用源码高亮模式",
                        "Code files always use syntax-highlighted source mode",
                    ));
                    self.request_redraw();
                    return;
                }
                self.object_modal.close();
                self.callout_picker.close();
                self.code_lang_picker.close();
                self.active_mut().markdown.toggle_mode();
                self.follow_caret = true;
                self.schedule_session_save();
                self.refresh_title();
            }
            Command::ToggleTheme => {
                let next_dark = !self.active().markdown.style().dark;
                self.theme_override = Some(next_dark);
                self.prefs.theme_override = Some(next_dark);
                self.apply_visual_style();
                self.persist_preferences();
            }
            Command::ToggleInterfaceStyle => {
                self.prefs.liquid_glass = !self.prefs.liquid_glass;
                let notice = if self.prefs.liquid_glass {
                    super::tr("已切换为液态玻璃样式", "Switched to Liquid Glass style")
                } else {
                    super::tr("已切换为标准样式", "Switched to Standard style")
                };
                self.set_status_notice(notice);
                self.persist_preferences();
            }
            Command::ZoomIn => {
                self.font_size = (self.font_size + 1.5).min(28.0);
                self.prefs.font_size = self.font_size;
                self.apply_visual_style();
                self.persist_preferences();
            }
            Command::ZoomOut => {
                self.font_size = (self.font_size - 1.5).max(11.0);
                self.prefs.font_size = self.font_size;
                self.apply_visual_style();
                self.persist_preferences();
            }
            Command::ZoomReset => {
                self.font_size = super::MarkdownStyle::BODY_SIZE;
                self.prefs.font_size = self.font_size;
                self.apply_visual_style();
                self.persist_preferences();
            }
            Command::ToggleCodeNumbers => {
                let next = !self.active().markdown.code_line_numbers();
                self.prefs.code_line_numbers = next;
                for tab in &mut self.tabs {
                    tab.markdown.set_code_line_numbers(next);
                }
                self.persist_preferences();
            }
        }
        self.reset_caret_blink();
        self.context_link = None;
        self.context_object = None;
        self.after_edit(before, selection, dirty);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    pub(super) fn keyboard(&mut self, event: KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        self.reset_caret_blink();
        let alt = self.modifiers.alt_key();
        let shift = self.modifiers.shift_key();
        let ctrl = self.modifiers.control_key();

        if self.active().markdown.is_composing()
            || self.find_bar.is_composing()
            || self.object_modal.is_composing()
            || self.code_lang_picker.is_composing()
            || self.command_palette.is_composing()
        {
            return;
        }
        // An empty field history must never fall through to document undo.
        if ctrl
            && !alt
            && (self.command_palette.is_open()
                || self.code_lang_picker.is_open()
                || self.object_modal.is_open()
                || self.find_bar.has_focus())
            && let Key::Character(key) = event.key_without_modifiers().as_ref()
            && matches!(key, "z" | "y")
        {
            let redo = shift || key == "y";
            if self.command_palette.is_open() {
                self.command_palette.restore(redo);
            } else if self.code_lang_picker.is_open() {
                self.code_lang_picker.restore(redo);
            } else if self.object_modal.is_open() {
                self.object_modal.restore(redo);
            } else if let Some(action) = self.find_bar.restore(redo) {
                self.apply_find_action(action);
            }
            self.request_redraw();
            return;
        }
        if self.plugin_preview.is_open() {
            if let Key::Named(key) = event.logical_key {
                if let Some(action) = self.plugin_preview.handle_key(key) {
                    self.apply_preview_action(action);
                } else {
                    self.request_redraw();
                }
            }
            return;
        }
        if self.confirm_dialog.is_open() {
            if let Key::Named(key) = event.logical_key
                && let Some(action) = self.confirm_dialog.handle_key(key)
            {
                self.apply_confirm_action(action, event_loop);
            }
            return;
        }
        if self.export_dialog.is_open() {
            if let Key::Named(key) = event.logical_key
                && let Some(action) = self.export_dialog.handle_key(key)
            {
                self.apply_export_action(action);
            }
            return;
        }
        if self.settings_dialog.is_open() {
            let bare_key = event.key_without_modifiers();
            if ctrl
                && !shift
                && !alt
                && let Key::Character(key) = bare_key.as_ref()
                && key == ","
            {
                self.settings_dialog.close();
                self.request_redraw();
                return;
            }
            if let Key::Named(key) = event.logical_key
                && let Some(action) = self.settings_dialog.handle_key(key)
            {
                self.apply_settings_action(action);
            }
            return;
        }
        if self.command_palette.is_open() {
            let bare_key = event.key_without_modifiers();
            if ctrl && let Key::Character(key) = bare_key.as_ref() {
                match (key, shift, alt) {
                    ("v", false, false) => {
                        if let Ok(text) = self.clipboard().and_then(arboard::Clipboard::get_text) {
                            self.command_palette.insert_str(&text);
                        }
                        self.request_redraw();
                        return;
                    }
                    ("c" | "x", false, false) => {
                        if let Some(text) = self.command_palette.selected_text().map(str::to_owned)
                            && self.clipboard().and_then(|cb| cb.set_text(text)).is_ok()
                            && key == "x"
                        {
                            self.command_palette.delete_selection();
                            self.request_redraw();
                        }
                        return;
                    }
                    ("a", false, false) => {
                        self.command_palette.select_all();
                        self.request_redraw();
                        return;
                    }
                    ("p", false, false) => {
                        self.command_palette.close();
                        self.request_redraw();
                        return;
                    }
                    _ => {}
                }
            }
            if let Key::Named(key) = event.logical_key {
                if let Some(action) = self.command_palette.handle_key(key, ctrl, shift) {
                    match action {
                        PaletteAction::Run(choice) => self.run_palette_choice(choice),
                        PaletteAction::Close => self.request_redraw(),
                    }
                } else {
                    self.request_redraw();
                }
                return;
            }
            if (!ctrl || alt)
                && let Some(text) = event.text.as_deref()
                && !text.is_empty()
                && text.chars().all(|ch| !ch.is_control())
            {
                self.command_palette.insert_str(text);
                self.request_redraw();
            }
            return;
        }
        if self.code_lang_picker.is_open() {
            let bare_key = event.key_without_modifiers();
            if ctrl && let Key::Character(key) = bare_key.as_ref() {
                match (key, shift, alt) {
                    ("v", false, false) => {
                        if let Ok(text) = self.clipboard().and_then(arboard::Clipboard::get_text) {
                            self.code_lang_picker.insert_str(&text);
                        }
                        self.request_redraw();
                        return;
                    }
                    ("c" | "x", false, false) => {
                        if let Some(text) = self.code_lang_picker.selected_text().map(str::to_owned)
                            && self.clipboard().and_then(|cb| cb.set_text(text)).is_ok()
                            && key == "x"
                        {
                            self.code_lang_picker.delete_selection();
                        }
                        self.request_redraw();
                        return;
                    }
                    ("a", false, false) => {
                        self.code_lang_picker.select_all();
                        self.request_redraw();
                        return;
                    }
                    _ => {}
                }
            }
            if let Key::Named(key) = event.logical_key {
                if let Some(action) = self.code_lang_picker.handle_key(key, ctrl, shift) {
                    self.apply_lang_picker_action(action);
                } else {
                    self.request_redraw();
                }
                return;
            }
            if (!ctrl || alt)
                && let Some(text) = event.text.as_deref()
                && !text.is_empty()
                && text.chars().all(|ch| !ch.is_control())
            {
                self.code_lang_picker.insert_str(text);
                self.request_redraw();
            }
            return;
        }
        if self.object_modal.is_open() {
            let bare_key = event.key_without_modifiers();
            if ctrl && let Key::Character(key) = bare_key.as_ref() {
                match (key, shift, alt) {
                    ("v", false, false) => {
                        if let Ok(text) = self.clipboard().and_then(arboard::Clipboard::get_text) {
                            self.object_modal.insert_str(&text);
                        }
                        self.request_redraw();
                        return;
                    }
                    ("c" | "x", false, false) => {
                        if let Some(text) = self.object_modal.selected_text().map(str::to_owned)
                            && self.clipboard().and_then(|cb| cb.set_text(text)).is_ok()
                            && key == "x"
                        {
                            self.object_modal.handle_key(NamedKey::Delete, false, false);
                            self.request_redraw();
                        }
                        return;
                    }
                    ("a", false, false) => {
                        self.object_modal.select_all();
                        self.request_redraw();
                        return;
                    }
                    _ => {}
                }
            }
            if let Key::Named(key) = event.logical_key {
                if let Some(commit) = self.object_modal.handle_key(key, ctrl, shift) {
                    self.apply_modal_commit(commit);
                } else {
                    self.request_redraw();
                }
                return;
            }
            if (!ctrl || alt)
                && let Some(text) = event.text.as_deref()
                && !text.is_empty()
                && text.chars().all(|ch| !ch.is_control())
            {
                self.object_modal.insert_str(text);
                self.request_redraw();
            }
            return;
        }
        if matches!(event.logical_key, Key::Named(NamedKey::F11)) {
            self.toggle_focus_mode();
            return;
        }
        if self.shell_menu.is_some() && matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
            self.shell_menu = None;
            self.request_redraw();
            return;
        }
        if self.app_menu_open && matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
            self.app_menu_open = false;
            self.request_redraw();
            return;
        }
        if self.callout_picker.is_open()
            && matches!(event.logical_key, Key::Named(NamedKey::Escape))
        {
            self.callout_picker.close();
            self.request_redraw();
            return;
        }
        if let Key::Named(NamedKey::F3) = event.logical_key
            && self.find_bar.is_open()
        {
            self.apply_find_action(if shift {
                FindAction::Prev
            } else {
                FindAction::Next
            });
            return;
        }
        if self.plugin_host.has_input_focus() {
            let bare_key = event.key_without_modifiers();
            if ctrl
                && !shift
                && !alt
                && let Key::Character(key) = bare_key.as_ref()
                && key == "v"
            {
                if let Ok(text) = self.clipboard().and_then(arboard::Clipboard::get_text)
                    && self.plugin_host.insert_text(&text)
                {
                    self.request_redraw();
                }
                return;
            }
            if let Key::Named(key) = event.logical_key {
                match key {
                    NamedKey::Escape => {
                        self.plugin_host.clear_focus();
                        self.request_redraw();
                    }
                    NamedKey::Backspace => {
                        if self.plugin_host.backspace() {
                            self.request_redraw();
                        }
                    }
                    NamedKey::Enter => {
                        self.submit_focused_plugin_input();
                    }
                    NamedKey::Space if self.plugin_host.insert_text(" ") => {
                        self.request_redraw();
                    }
                    _ => {}
                }
                return;
            }
            if (!ctrl || alt)
                && let Some(text) = event.text.as_deref()
                && !text.is_empty()
                && self.plugin_host.insert_text(text)
            {
                self.request_redraw();
            }
            return;
        }
        if self.find_bar.has_focus() {
            let bare_key = event.key_without_modifiers();
            if ctrl && let Key::Character(key) = bare_key.as_ref() {
                match (key, shift, alt) {
                    ("f", false, false) => {
                        self.dispatch(Command::Find);
                        return;
                    }
                    ("h", false, false) => {
                        self.dispatch(Command::Replace);
                        return;
                    }
                    ("/", false, false) | ("m", true, false) => {
                        self.dispatch(Command::ToggleMode);
                        return;
                    }
                    ("v", false, false) => {
                        if let Ok(text) = self.clipboard().and_then(arboard::Clipboard::get_text)
                            && let Some(action) = self.find_bar.insert_str(&text)
                        {
                            self.apply_find_action(action);
                        }
                        self.request_redraw();
                        return;
                    }
                    ("c" | "x", false, false) => {
                        if let Some(text) = self.find_bar.selected_text().map(str::to_owned)
                            && self.clipboard().and_then(|cb| cb.set_text(text)).is_ok()
                            && key == "x"
                        {
                            if let Some(action) =
                                self.find_bar
                                    .handle_key(NamedKey::Delete, false, false, false)
                            {
                                self.apply_find_action(action);
                            }
                            self.request_redraw();
                        }
                        return;
                    }
                    ("a", false, false) => {
                        self.find_bar.select_all();
                        self.request_redraw();
                        return;
                    }
                    _ => {}
                }
            }
            if let Key::Named(key) = event.logical_key {
                if let Some(action) = self.find_bar.handle_key(key, ctrl, shift, alt) {
                    self.apply_find_action(action);
                } else {
                    self.request_redraw();
                }
                return;
            }
            if (!ctrl || alt)
                && let Some(text) = event.text.as_deref()
                && !text.is_empty()
                && text.chars().all(|ch| !ch.is_control())
            {
                if let Some(action) = self.find_bar.insert_str(text) {
                    self.apply_find_action(action);
                } else {
                    self.request_redraw();
                }
            }
            return;
        }
        if self.emoji_popup.is_open()
            && !ctrl
            && !alt
            && let Key::Named(key) = event.logical_key
            && let Some(outcome) = self.emoji_popup.handle_key(key)
        {
            if let Some((colon, shortcode)) = outcome {
                let before = self.active().markdown.revision();
                let selection = self.active().markdown.selection();
                let dirty = self.active().markdown.is_dirty();
                self.active_mut()
                    .markdown
                    .complete_emoji_shortcode(colon, shortcode);
                self.after_edit(before, selection, dirty);
            }
            self.request_redraw();
            return;
        }
        if let Key::Named(key) = event.logical_key {
            if alt && key == NamedKey::F10 {
                if self.popup.is_some() {
                    self.popup_focus = Some(0);
                    self.popup_keyboard = true;
                    self.request_redraw();
                }
                return;
            }
            if self.handle_popup_key(key, shift) {
                return;
            }
            if ctrl && key == NamedKey::Tab {
                self.dispatch(if shift {
                    Command::PrevTab
                } else {
                    Command::NextTab
                });
                return;
            }
        }
        let bare_key = event.key_without_modifiers();
        if ctrl && let Key::Character(key) = bare_key.as_ref() {
            if !alt && !shift && key == "w" {
                self.pending_close_tab_ids.clear();
                self.request_close_tab(self.active_tab, Some(event_loop));
                return;
            }
            if let Some(command) = shortcut(key, shift, alt) {
                self.dispatch(command);
                return;
            }
        }

        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        self.context_at = None;
        self.dismiss_toolbar = false;
        match event.logical_key {
            Key::Named(NamedKey::ArrowLeft) => self
                .active_mut()
                .markdown
                .move_caret(if ctrl { Motion::WordLeft } else { Motion::Left }, shift),
            Key::Named(NamedKey::ArrowRight) => self.active_mut().markdown.move_caret(
                if ctrl {
                    Motion::WordRight
                } else {
                    Motion::Right
                },
                shift,
            ),
            Key::Named(NamedKey::ArrowUp) => {
                self.active_mut().markdown.move_caret(Motion::Up, shift)
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.active_mut().markdown.move_caret(Motion::Down, shift)
            }
            Key::Named(NamedKey::Home) => self.active_mut().markdown.move_caret(
                if ctrl {
                    Motion::DocumentStart
                } else {
                    Motion::LineStart
                },
                shift,
            ),
            Key::Named(NamedKey::End) => self.active_mut().markdown.move_caret(
                if ctrl {
                    Motion::DocumentEnd
                } else {
                    Motion::LineEnd
                },
                shift,
            ),
            Key::Named(NamedKey::PageUp) => {
                self.active_mut().markdown.move_caret(Motion::PageUp, shift)
            }
            Key::Named(NamedKey::PageDown) => self
                .active_mut()
                .markdown
                .move_caret(Motion::PageDown, shift),
            Key::Named(NamedKey::Backspace) if ctrl => self.active_mut().markdown.delete_word(true),
            Key::Named(NamedKey::Delete) if ctrl => self.active_mut().markdown.delete_word(false),
            Key::Named(NamedKey::Backspace) => self.active_mut().markdown.delete(true),
            Key::Named(NamedKey::Delete) => self.active_mut().markdown.delete(false),
            Key::Named(NamedKey::Enter) if ctrl => {
                self.active_mut().markdown.exit_block();
            }
            Key::Named(NamedKey::Enter) => self.active_mut().markdown.enter(shift),
            Key::Named(NamedKey::Tab) => {
                self.active_mut().markdown.tab(shift);
            }
            Key::Named(NamedKey::Escape) => {
                if self.find_bar.is_open() {
                    self.apply_find_action(FindAction::Close);
                    return;
                }
                if self.active_mut().markdown.clear_image_selection() {
                    self.request_redraw();
                    return;
                }
                if !self.active_mut().markdown.dismiss_table_selection() {
                    self.dismiss_toolbar = true;
                }
            }
            _ if !ctrl || alt => {
                if let Some(text) = event.text.as_deref()
                    && !text.is_empty()
                    && text.chars().all(|ch| !ch.is_control())
                {
                    self.active_mut().markdown.insert_text(text);
                }
            }
            _ => {}
        }
        self.after_edit(before, selection, dirty);
        self.request_redraw();
    }

    fn handle_popup_key(&mut self, key: NamedKey, shift: bool) -> bool {
        if key == NamedKey::Escape && self.popup.is_some() {
            if self.popup_submenu_open {
                self.popup_submenu_open = false;
                self.popup_submenu_focus = None;
                self.request_redraw();
                return true;
            }
            self.popup_focus = None;
            self.popup_keyboard = false;
            self.context_at = None;
            self.dismiss_toolbar = true;
            self.request_redraw();
            return true;
        }
        if self.popup_submenu_open
            && let (Some(popup), Some(sub_index)) = (&self.popup, self.popup_submenu_focus)
        {
            if key == NamedKey::ArrowLeft {
                self.popup_submenu_open = false;
                self.popup_submenu_focus = None;
                self.popup_keyboard = true;
                self.request_redraw();
                return true;
            }
            let direction = match key {
                NamedKey::ArrowUp => Some(false),
                NamedKey::ArrowDown => Some(true),
                NamedKey::Tab => Some(!shift),
                _ => None,
            };
            if let Some(direction) = direction {
                self.popup_keyboard = true;
                self.popup_submenu_focus = popup.step_submenu(sub_index, direction);
                self.request_redraw();
                return true;
            } else if matches!(key, NamedKey::Enter | NamedKey::Space) {
                if let Some(command) = popup.submenu_command_at(sub_index) {
                    self.dispatch(command);
                }
                return true;
            }
            self.popup_submenu_open = false;
            self.popup_submenu_focus = None;
            self.popup_focus = None;
            self.popup_keyboard = false;
            return false;
        }
        let (Some(popup), Some(index)) = (&self.popup, self.popup_focus) else {
            return false;
        };
        if key == NamedKey::ArrowRight && popup.is_submenu_trigger(index) {
            self.popup_keyboard = true;
            self.popup_submenu_open = true;
            self.popup_submenu_focus = Some(0);
            self.request_redraw();
            return true;
        }
        let direction = match key {
            NamedKey::ArrowLeft | NamedKey::ArrowUp => Some(false),
            NamedKey::ArrowRight | NamedKey::ArrowDown => Some(true),
            NamedKey::Tab => Some(!shift),
            _ => None,
        };
        if let Some(direction) = direction {
            self.popup_keyboard = true;
            self.popup_submenu_open = false;
            self.popup_submenu_focus = None;
            self.popup_focus = Some(popup.step(index, direction));
            self.request_redraw();
            true
        } else if matches!(key, NamedKey::Enter | NamedKey::Space) {
            if popup.is_submenu_trigger(index) {
                self.popup_keyboard = true;
                self.popup_submenu_open = true;
                self.popup_submenu_focus = Some(0);
                self.request_redraw();
            } else if let Some(command) = popup.command_at(index) {
                self.dispatch(command);
            }
            true
        } else {
            self.popup_focus = None;
            self.popup_keyboard = false;
            self.popup_submenu_open = false;
            self.popup_submenu_focus = None;
            false
        }
    }

    pub(super) fn clipboard(&mut self) -> Result<&mut arboard::Clipboard, arboard::Error> {
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new()?);
        }
        Ok(self
            .clipboard
            .as_mut()
            .expect("clipboard initialized above"))
    }

    pub(super) fn open_link_modal(&mut self) {
        let existing = self
            .context_link
            .clone()
            .or_else(|| self.active().markdown.link_info_at_caret());
        let selected = self.active().markdown.selected_markdown();
        let clip_url = self
            .clipboard()
            .and_then(arboard::Clipboard::get_text)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .unwrap_or_default();
        self.object_modal.open_link(existing, selected, clip_url);
        self.request_redraw();
    }

    pub(super) fn apply_image_action(&mut self, action: ImageAction) {
        let Some(hit) = self.active().markdown.selected_image() else {
            return;
        };
        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        match action {
            ImageAction::Resize(width) => {
                self.active_mut()
                    .markdown
                    .resize_image(hit.source_byte, hit.block_end, width);
            }
            ImageAction::Align(align) => {
                self.active_mut()
                    .markdown
                    .align_image(hit.source_byte, hit.block_end, align);
            }
            ImageAction::Edit => {
                if let Some(info) = self
                    .active()
                    .markdown
                    .inspect_image(hit.source_byte, hit.block_end)
                {
                    self.object_modal.open_image(info);
                }
            }
            ImageAction::Delete => {
                self.active_mut()
                    .markdown
                    .delete_image(hit.source_byte, hit.block_end);
            }
        }
        self.after_edit(before, selection, dirty);
        self.request_redraw();
    }

    pub(super) fn apply_code_action(&mut self, action: CodeAction) {
        match action {
            CodeAction::Copy(text) => match self.clipboard().and_then(|cb| cb.set_text(text)) {
                Ok(()) => self.code_bar.mark_copied(),
                Err(error) => self.show_error("无法复制代码", &error),
            },
            CodeAction::ToggleLangPicker {
                anchor,
                fence_byte,
                lang,
            } => {
                if self.code_lang_picker.fence_byte() == Some(fence_byte) {
                    self.code_lang_picker.close();
                } else {
                    self.context_at = None;
                    self.callout_picker.close();
                    self.code_lang_picker.open(anchor, fence_byte, lang);
                }
            }
        }
        self.request_redraw();
    }

    pub(super) fn apply_lang_picker_action(&mut self, action: LangPickerAction) {
        match action {
            LangPickerAction::Pick { fence_byte, lang } => {
                let before = self.active().markdown.revision();
                let selection = self.active().markdown.selection();
                let dirty = self.active().markdown.is_dirty();
                self.active_mut()
                    .markdown
                    .set_code_language(fence_byte, &lang);
                self.reset_caret_blink();
                self.after_edit(before, selection, dirty);
            }
            LangPickerAction::Close => {}
        }
        self.request_redraw();
    }

    pub(super) fn apply_modal_commit(&mut self, commit: ModalCommit) {
        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        self.object_modal.close();
        match commit {
            ModalCommit::UpdateImage {
                source_byte,
                block_end,
                alt,
                src,
                title,
            } => {
                if !src.trim().is_empty() {
                    self.active_mut().markdown.update_image(
                        source_byte,
                        block_end,
                        &alt,
                        &src,
                        &title,
                    );
                    self.reload_images();
                }
            }
            ModalCommit::UpdateLink {
                range,
                text,
                url,
                title,
            } => {
                let label = if text.is_empty() { url.clone() } else { text };
                if !url.trim().is_empty() {
                    if let Some(range) = range {
                        self.active_mut()
                            .markdown
                            .update_link(range, &label, &url, &title);
                    } else {
                        self.active_mut().markdown.insert_link(&label, &url, &title);
                    }
                }
            }
            ModalCommit::OpenUrl(url) => {
                if (url.starts_with("https://") || url.starts_with("http://"))
                    && !url.chars().any(char::is_control)
                    && let Err(error) = open::that_detached(&url)
                {
                    self.show_error("无法打开链接", &error);
                }
            }
            ModalCommit::RemoveLink(range) => {
                self.active_mut().markdown.remove_link(range);
            }
            ModalCommit::SetProperty { name, kind, value } => {
                if !self.active_mut().markdown.set_property(&name, kind, &value) {
                    self.active_mut()
                        .markdown
                        .set_property(&name, PropertyKind::Text, &value);
                }
            }
            ModalCommit::AddProperty { name, value } => {
                let name = name.trim();
                if !name.is_empty() {
                    let kind = infer_property_kind(&value);
                    if !self.active_mut().markdown.set_property(name, kind, &value) {
                        self.active_mut()
                            .markdown
                            .set_property(name, PropertyKind::Text, &value);
                    }
                }
            }
            ModalCommit::RenameProperty { old_name, new_name } => {
                self.active_mut()
                    .markdown
                    .rename_property(&old_name, &new_name);
            }
            ModalCommit::AddPropertyItem { name, item } => {
                self.active_mut()
                    .markdown
                    .add_property_list_item(&name, &item);
            }
            ModalCommit::CreateFile { parent, name } => {
                self.create_workspace_file(&parent, &name);
            }
            ModalCommit::CreateFolder { parent, name } => {
                self.create_workspace_folder(&parent, &name);
            }
            ModalCommit::RenamePath { from, new_name } => {
                self.rename_workspace_path(&from, &new_name);
            }
            ModalCommit::Cancel => {}
        }
        self.reset_caret_blink();
        self.after_edit(before, selection, dirty);
        self.request_redraw();
    }

    pub(super) fn sync_find_query(&mut self) {
        self.tabs[self.active_tab]
            .markdown
            .set_search(self.find_bar.query(), self.find_bar.options());
        self.request_redraw();
    }

    pub(super) fn apply_find_action(&mut self, action: FindAction) {
        let before = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        match action {
            FindAction::QueryChanged | FindAction::ToggleCase | FindAction::ToggleWholeWord => {
                self.sync_find_query();
                if let Some(active) = self.active().markdown.active_search_match()
                    && let Some(m) = self.active().markdown.search_matches().get(active)
                {
                    let range = m.chars.clone();
                    self.active_mut().markdown.set_selection(
                        lume_markdown_renderer::Selection::new(range.start, range.end),
                    );
                    self.follow_caret = true;
                }
            }
            FindAction::ToggleReplace => {}
            FindAction::Next => {
                if self.active_mut().markdown.find_next().is_some() {
                    self.follow_caret = true;
                }
            }
            FindAction::Prev => {
                if self.active_mut().markdown.find_prev().is_some() {
                    self.follow_caret = true;
                }
            }
            FindAction::ReplaceOne => {
                let replacement = self.find_bar.replace_text().to_owned();
                if self.active_mut().markdown.replace_current(&replacement) {
                    self.follow_caret = true;
                }
            }
            FindAction::ReplaceAll => {
                let replacement = self.find_bar.replace_text().to_owned();
                if self.active_mut().markdown.replace_all(&replacement) > 0 {
                    self.follow_caret = true;
                }
            }
            FindAction::Close => {
                self.find_bar.close();
                self.active_mut().markdown.clear_search();
            }
        }
        self.after_edit(before, selection, dirty);
        self.request_redraw();
    }

    fn paste_smart(&mut self) {
        let (html, plain, image) = match self.clipboard() {
            Ok(clipboard) => {
                let html = clipboard.get().html().ok().filter(|h| !h.trim().is_empty());
                let plain = clipboard.get_text().ok();
                let image = if html.is_none() && plain.is_none() {
                    match clipboard.get_image() {
                        Ok(img) => Some(img),
                        Err(arboard::Error::ContentNotAvailable) => None,
                        Err(error) => {
                            self.show_error("无法读取剪贴板图片", &error);
                            None
                        }
                    }
                } else {
                    None
                };
                (html, plain, image)
            }
            Err(error) => {
                self.show_error("无法读取剪贴板", &error);
                return;
            }
        };
        if let Some(html) = html {
            self.active_mut()
                .markdown
                .paste_html(&html, plain.as_deref());
            self.sync_images_if_changed();
        } else if let Some(plain) = plain {
            self.active_mut().markdown.paste(&plain);
            self.sync_images_if_changed();
        } else if let Some(image) = image {
            self.paste_clipboard_image(image);
        }
    }

    fn copy(&mut self, markdown: bool) -> bool {
        let Some((plain, html)) = self.active().markdown.copy_payload(markdown) else {
            return false;
        };
        let result = self.clipboard().and_then(|clipboard| match html {
            Some(html) => clipboard.set_html(html, Some(plain)),
            None => clipboard.set_text(plain),
        });
        if let Err(error) = result {
            self.show_error("无法写入剪贴板", &error);
            false
        } else {
            true
        }
    }
}

fn infer_property_kind(raw: &str) -> PropertyKind {
    let trimmed = raw.trim();
    if matches!(trimmed, "true" | "false") {
        PropertyKind::Checkbox
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        PropertyKind::Url
    } else if trimmed.starts_with('[') || trimmed.contains(',') || trimmed.contains('，') {
        PropertyKind::List
    } else if trimmed.len() == 10
        && trimmed.as_bytes()[4] == b'-'
        && trimmed.as_bytes()[7] == b'-'
        && trimmed
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        PropertyKind::Date
    } else if !trimmed.is_empty() && trimmed.parse::<f64>().is_ok_and(f64::is_finite) {
        PropertyKind::Number
    } else {
        PropertyKind::Text
    }
}

fn shortcut(key: &str, shift: bool, alt: bool) -> Option<Command> {
    use Command::*;
    use InlineFormat::{Bold, Code, Highlight, Italic, Strike};
    let command = match (key, shift, alt) {
        ("c", false, false) => Copy,
        ("x", false, false) => Cut,
        ("v", false, false) => Paste,
        ("v", true, false) => PastePlain,
        ("a", false, false) => SelectAll,
        ("z", false, false) => Undo,
        ("y", false, false) | ("z", true, false) => Redo,
        ("b", false, false) => Format(Bold),
        ("i", false, false) => Format(Italic),
        ("e", false, false) => Format(Code),
        ("e", false, true) => OpenExportDialog,
        ("x", false, true) => Format(Strike),
        ("h", true, false) => Format(Highlight),
        ("k", false, false) => Link,
        ("i", true, false) => Image,
        ("b", true, false) => Paragraph(ParagraphKind::Quote),
        ("c", false, true) => CodeBlock,
        ("7", false, true) => Paragraph(ParagraphKind::Ordered),
        ("8", false, true) => Paragraph(ParagraphKind::Bullet),
        ("o", false, false) => Open,
        ("o", true, false) => ToggleInspector,
        ("s", false, false) => Save,
        ("s", true, false) => SaveAs,
        ("t", false, false) => NewTab,
        ("\\", false, false) | ("e", true, false) => ToggleSidebar,
        ("f", false, false) => Find,
        ("f", true, false) => ToggleFocusMode,
        ("p", false, false) => OpenCommandPalette,
        ("p", true, false) => OpenLanguagePicker,
        (",", false, false) => OpenSettings,
        ("h", false, false) => Replace,
        ("/", false, false) | ("m", true, false) => ToggleMode,
        ("l", true, false) => ToggleTheme,
        ("g", true, false) => ToggleInterfaceStyle,
        ("n", true, false) => ToggleCodeNumbers,
        ("=", false, false) | ("+", false, false) | ("+", true, false) => ZoomIn,
        ("-", false, false) => ZoomOut,
        ("0", false, false) => ZoomReset,
        (digit, false, false) if matches!(digit.as_bytes(), [b'1'..=b'9']) => {
            SelectTab((digit.as_bytes()[0] - b'1') as usize)
        }
        (digit, false, true) if matches!(digit.as_bytes(), [b'0'..=b'6']) => {
            Paragraph(ParagraphKind::Heading(digit.as_bytes()[0] - b'0'))
        }
        _ => return None,
    };
    Some(command)
}
