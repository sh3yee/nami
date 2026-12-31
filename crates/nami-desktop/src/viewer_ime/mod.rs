//! Keep provisional input attached to the document and field where it started.
use super::{EditMode, Selection, Viewer, viewer_find::FocusField};
use winit::event::Ime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Document(EditMode, Selection, u64),
    Find((FocusField, usize)),
    Object((usize, usize)),
    Palette(usize),
    CodeLang(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
    tab: u64,
    field: Field,
}

#[derive(Default)]
pub(super) enum ImeRoute {
    #[default]
    Idle,
    Composing(Target),
    Interrupted,
}

impl ImeRoute {
    fn interrupt_if_changed(&mut self, target: Option<Target>) -> Option<Target> {
        let ImeRoute::Composing(owner) = *self else {
            return None;
        };
        if Some(owner) == target {
            return None;
        }
        *self = ImeRoute::Interrupted;
        Some(owner)
    }

    fn accepts(&mut self, target: Option<Target>, event: &Ime) -> bool {
        match event {
            Ime::Enabled | Ime::Disabled => *self = ImeRoute::Idle,
            // Windows sends an empty preedit immediately before Commit. Keep
            // the original owner (or cancellation) through that empty update.
            Ime::Preedit(text, _) if !text.is_empty() && matches!(self, ImeRoute::Idle) => {
                *self = target.map_or(ImeRoute::Interrupted, ImeRoute::Composing);
            }
            Ime::Commit(_) => {
                let previous = std::mem::take(self);
                return target.is_some() && !matches!(previous, ImeRoute::Interrupted);
            }
            _ => {}
        }
        target.is_some() && !matches!(self, ImeRoute::Interrupted)
    }
}

impl Viewer {
    fn ime_target(&self) -> Option<Target> {
        let tab = self.tabs.get(self.active_tab).filter(|_| self.focused)?;
        let field = if self.command_palette.is_open() {
            Field::Palette(self.command_palette.ime_focus())
        } else if self.code_lang_picker.is_open() {
            Field::CodeLang(self.code_lang_picker.ime_focus())
        } else if self.object_modal.is_open() {
            Field::Object(self.object_modal.ime_focus())
        } else if self.find_bar.has_focus() {
            Field::Find(self.find_bar.ime_focus())
        } else {
            let doc = &tab.markdown;
            Field::Document(doc.mode(), doc.selection(), doc.revision())
        };
        Some(Target { tab: tab.id, field })
    }

    pub(super) fn reconcile_ime(&mut self) {
        if !matches!(self.ime_route, ImeRoute::Composing(_)) {
            return;
        }
        let Some(old) = self.ime_route.interrupt_if_changed(self.ime_target()) else {
            return;
        };
        match old.field {
            Field::Document(..) => {
                if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == old.tab) {
                    tab.markdown.cancel_composition();
                }
            }
            Field::Find(_) => self.find_bar.cancel_preedit(),
            Field::Object(_) => self.object_modal.cancel_preedit(),
            Field::Palette(_) => self.command_palette.cancel_preedit(),
            Field::CodeLang(_) => self.code_lang_picker.cancel_preedit(),
        }
        // Windows keeps its candidate popup attached to the native window,
        // even when focus moves between two controls on the same canvas.
        #[cfg(windows)]
        if self.focused
            && let Some(window) = &self.window
        {
            window.set_ime_allowed(false);
            window.set_ime_allowed(true);
        }
        self.ime_area = None;
        self.request_redraw();
    }

    pub(super) fn ime(&mut self, event: Ime) {
        self.reconcile_ime();
        if !self.ime_route.accepts(self.ime_target(), &event) {
            return;
        }
        if self.command_palette.is_open() {
            match event {
                Ime::Preedit(text, range) => self
                    .command_palette
                    .set_preedit(text, range.map(|(_, end)| end)),
                Ime::Commit(text) => self.command_palette.commit_preedit(&text),
                Ime::Disabled => self.command_palette.cancel_preedit(),
                Ime::Enabled => {}
            }
            self.request_redraw();
            return;
        }
        if self.code_lang_picker.is_open() {
            match event {
                Ime::Preedit(text, range) => self
                    .code_lang_picker
                    .set_preedit(text, range.map(|(_, end)| end)),
                Ime::Commit(text) => self.code_lang_picker.commit_preedit(&text),
                Ime::Disabled => self.code_lang_picker.cancel_preedit(),
                Ime::Enabled => {}
            }
            self.request_redraw();
            return;
        }
        if self.object_modal.is_open() {
            match event {
                Ime::Preedit(text, range) => self
                    .object_modal
                    .set_preedit(text, range.map(|(_, end)| end)),
                Ime::Commit(text) => self.object_modal.commit_preedit(&text),
                Ime::Disabled => self.object_modal.cancel_preedit(),
                Ime::Enabled => {}
            }
            self.request_redraw();
            return;
        }
        if self.find_bar.has_focus() {
            match event {
                Ime::Preedit(text, range) => {
                    self.find_bar.set_preedit(text, range.map(|(_, end)| end))
                }
                Ime::Commit(text) => {
                    if let Some(action) = self.find_bar.commit_preedit(&text) {
                        self.apply_find_action(action);
                        return;
                    }
                }
                Ime::Disabled => self.find_bar.cancel_preedit(),
                Ime::Enabled => {}
            }
            self.request_redraw();
            return;
        }
        let revision = self.active().markdown.revision();
        let selection = self.active().markdown.selection();
        let dirty = self.active().markdown.is_dirty();
        match event {
            Ime::Preedit(text, range) => {
                self.active_mut()
                    .markdown
                    .set_composition(text, range.map(|(_, end)| end));
                self.follow_caret = true;
            }
            Ime::Commit(text) => self.active_mut().markdown.commit_composition(&text),
            Ime::Disabled => self.active_mut().markdown.cancel_composition(),
            Ime::Enabled => {}
        }
        self.reset_caret_blink();
        self.after_edit(revision, selection, dirty);
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(tab: u64) -> Target {
        Target {
            tab,
            field: Field::Document(EditMode::Rich, Selection::point(0), 1),
        }
    }

    fn preedit() -> Ime {
        Ime::Preedit("zhong".into(), Some((5, 5)))
    }

    #[test]
    fn interrupted_composition_cannot_follow_focus_or_return_to_previous_tab() {
        let mut targets = vec![doc(1), doc(2)];
        for field in [
            Field::Document(EditMode::Source, Selection::point(0), 1),
            Field::Document(EditMode::Rich, Selection::point(1), 1),
            Field::Document(EditMode::Rich, Selection::point(0), 2),
            Field::Find((FocusField::Query, 0)),
            Field::Find((FocusField::Query, 3)),
            Field::Find((FocusField::Replace, 0)),
            Field::Find((FocusField::Replace, 3)),
            Field::Object((0, 0)),
            Field::Object((0, 3)),
            Field::Object((1, 0)),
            Field::Object((1, 3)),
        ] {
            targets.push(Target { tab: 1, field });
        }
        for &owner in &targets {
            for next in targets.iter().copied().map(Some).chain([None]) {
                if next == Some(owner) {
                    continue;
                }
                let mut route = ImeRoute::default();
                assert!(route.accepts(Some(owner), &preedit()));
                assert!(route.accepts(Some(owner), &Ime::Preedit(String::new(), None)));
                assert_eq!(route.interrupt_if_changed(next), Some(owner));
                assert!(!route.accepts(next, &preedit()));
                assert_eq!(route.interrupt_if_changed(Some(owner)), None);
                assert!(!route.accepts(Some(owner), &Ime::Commit("中".into())));
                assert!(route.accepts(Some(owner), &Ime::Enabled));
                assert!(route.accepts(Some(owner), &preedit()));
                assert!(route.accepts(Some(owner), &Ime::Commit("新".into())));
            }
        }
    }

    #[test]
    fn empty_preedit_preserves_commit_and_disabled_ends_interruption() {
        let target = Some(doc(1));
        let mut route = ImeRoute::default();
        assert!(route.accepts(target, &preedit()));
        assert!(route.accepts(target, &Ime::Preedit(String::new(), None)));
        assert_eq!(route.interrupt_if_changed(target), None);
        assert!(route.accepts(target, &Ime::Commit("中文".into())));
        assert!(route.accepts(target, &preedit()));
        assert_eq!(route.interrupt_if_changed(None), target);
        assert!(!route.accepts(None, &Ime::Disabled));
        assert!(!route.accepts(None, &Ime::Commit("旧".into())));
        assert!(route.accepts(target, &Ime::Commit("新".into())));
    }
}
