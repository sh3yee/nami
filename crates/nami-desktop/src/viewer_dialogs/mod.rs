//! Pure-Rust Liquid Glass confirmation & external file conflict dialogs,
//! replacing blocking OS `MessageDialog` calls with non-blocking frosted sheets
//! aligned with Lume's `UnsavedChangesDialog.vue` and `ExternalConflictDialog.vue`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use lume_backend::fs;
use lume_cpui::{
    HitMap, Icon, Node, TextBasis, box_, custom, divider, hstack, icon_node, render, spacer, text,
    vstack,
};
use lume_markdown_renderer::{
    Color, FontKind, Frame, InterfaceStyle, LumeChrome, MarkdownStyle, PreviewFormat, Rect,
};
use lume_render::Faux;
use winit::keyboard::NamedKey;

const ALERT_ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");

/// Lazily decodes and downsamples Nami's high-resolution app icon once to 160×160 straight RGBA
/// for crisp `HiDPI` rendering in native-style confirmation alerts.
fn alert_app_icon() -> Option<&'static (u32, u32, Vec<u8>)> {
    static ICON: OnceLock<Option<(u32, u32, Vec<u8>)>> = OnceLock::new();
    ICON.get_or_init(|| {
        let img = image::load_from_memory(ALERT_ICON_PNG).ok()?;
        let resized = img.resize_exact(160, 160, image::imageops::FilterType::Lanczos3);
        let rgba = resized.to_rgba8();
        let (w, h) = rgba.dimensions();
        Some((w, h, rgba.into_raw()))
    })
    .as_ref()
}

use super::viewer_anim::{paint_animated_modal_sheet, paint_modal_backdrop};
use super::viewer_files::is_image_path;
use super::viewer_plugins::PluginPreviewPayload;
use super::viewer_storage::{DiskVersion, is_supported_file, tr};

/// Interactive action emitted when the user confirms or dismisses a modal dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmAction {
    Cancel,
    UnsavedSave {
        tab_idx: usize,
    },
    UnsavedDiscard {
        tab_idx: usize,
    },
    ConflictToggleCompare,
    ConflictSaveAs {
        tab_idx: usize,
    },
    ConflictOverwrite {
        tab_idx: usize,
        path: PathBuf,
        expected: Option<DiskVersion>,
    },
    ConflictReload {
        tab_idx: usize,
    },
}

enum DialogState {
    Unsaved {
        tab_idx: usize,
        file_name: String,
    },
    Conflict {
        tab_idx: usize,
        path: PathBuf,
        title: String,
        detail: String,
        deleted: bool,
        expected: Option<DiskVersion>,
        local_text: String,
        disk_text: Option<String>,
        comparing: bool,
        scroll_y: f32,
    },
}

/// Active non-blocking Liquid Glass confirmation/conflict modal dialog.
#[derive(Default)]
pub(crate) struct ConfirmDialog {
    state: Option<DialogState>,
    area: Rect,
    hits: HitMap<ConfirmAction>,
}

impl ConfirmDialog {
    pub fn is_open(&self) -> bool {
        self.state.is_some()
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.is_open() && self.area.contains(x, y)
    }

    pub fn is_button_at(&self, x: f32, y: f32) -> bool {
        self.is_open() && self.hits.at(x, y).is_some()
    }

    pub fn open_unsaved(&mut self, tab_idx: usize, file_name: String) {
        self.state = Some(DialogState::Unsaved { tab_idx, file_name });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_conflict(
        &mut self,
        tab_idx: usize,
        path: PathBuf,
        title: String,
        detail: String,
        deleted: bool,
        expected: Option<DiskVersion>,
        local_text: String,
        disk_text: Option<String>,
    ) {
        self.state = Some(DialogState::Conflict {
            tab_idx,
            path,
            title,
            detail,
            deleted,
            expected,
            local_text,
            disk_text,
            comparing: false,
            scroll_y: 0.0,
        });
    }

    pub fn close(&mut self) {
        self.state = None;
        self.hits = HitMap::default();
    }

    pub fn scroll_wheel(&mut self, dy: f32) -> bool {
        let Some(DialogState::Conflict {
            comparing: true,
            scroll_y,
            ..
        }) = self.state.as_mut()
        else {
            return false;
        };
        let next = (*scroll_y - dy).clamp(0.0, 2400.0);
        if (next - *scroll_y).abs() > 0.1 {
            *scroll_y = next;
            true
        } else {
            false
        }
    }

    pub fn handle_key(&mut self, key: NamedKey) -> Option<ConfirmAction> {
        let state = self.state.as_ref()?;
        match key {
            NamedKey::Escape => {
                self.close();
                Some(ConfirmAction::Cancel)
            }
            NamedKey::Enter => {
                let action = match state {
                    DialogState::Unsaved { tab_idx, .. } => {
                        ConfirmAction::UnsavedSave { tab_idx: *tab_idx }
                    }
                    DialogState::Conflict {
                        tab_idx,
                        path,
                        deleted,
                        expected,
                        ..
                    } => {
                        if *deleted {
                            ConfirmAction::ConflictOverwrite {
                                tab_idx: *tab_idx,
                                path: path.clone(),
                                expected: *expected,
                            }
                        } else {
                            ConfirmAction::ConflictReload { tab_idx: *tab_idx }
                        }
                    }
                };
                self.close();
                Some(action)
            }
            _ => None,
        }
    }

    pub fn handle_pointer(&mut self, x: f32, y: f32) -> Option<ConfirmAction> {
        self.state.as_ref()?;
        if !self.area.contains(x, y) {
            self.close();
            return Some(ConfirmAction::Cancel);
        }
        let action = self.hits.at(x, y).cloned()?;
        if action == ConfirmAction::ConflictToggleCompare {
            if let Some(DialogState::Conflict {
                comparing,
                scroll_y,
                ..
            }) = self.state.as_mut()
            {
                *comparing = !*comparing;
                *scroll_y = 0.0;
            }
            return Some(ConfirmAction::ConflictToggleCompare);
        }
        self.close();
        Some(action)
    }

    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        window: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        anim_t: f32,
    ) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let t = anim_t.clamp(0.0, 1.0);
        let chrome = LumeChrome::for_theme(style.dark, interface_style);

        // 1. Frosted full-window backdrop scrim with smooth spring ramp.
        paint_modal_backdrop(
            frame,
            window,
            style.dark,
            interface_style,
            0.48,
            0.18,
            9.0,
            t,
        );

        let (panel_w, panel_h, corner_radius, shadow_blur) = match state {
            DialogState::Unsaved { .. } => (
                292.0_f32.min((window.w - 32.0).max(256.0)),
                282.0,
                22.0,
                18.0,
            ),
            DialogState::Conflict { comparing, .. } => {
                if *comparing {
                    (
                        860.0_f32.min((window.w - 40.0).max(460.0)),
                        480.0_f32.min((window.h - 48.0).max(320.0)),
                        20.0,
                        16.0,
                    )
                } else {
                    (
                        600.0_f32.min((window.w - 32.0).max(360.0)),
                        200.0,
                        20.0,
                        16.0,
                    )
                }
            }
        };
        let panel_x = ((window.w - panel_w) * 0.5).max(16.0);
        let panel_y = ((window.h - panel_h) * 0.5).max(16.0);
        let panel = Rect::new(panel_x, panel_y, panel_w, panel_h);
        self.area = panel;

        let m = frame.metrics(FontKind::Ui, 12.0);
        let basis = TextBasis {
            ui_size: 12.0,
            x_height: m.x_height,
            cap_height: m.cap_height,
        };
        if let Some(hits) = paint_animated_modal_sheet(
            frame,
            window,
            panel,
            corner_radius,
            chrome.modal_sheet_glass(),
            shadow_blur,
            t,
            |f| {
                let tree = match state {
                    DialogState::Unsaved { tab_idx, file_name } => {
                        build_unsaved_tree(chrome, panel, *tab_idx, file_name, cursor)
                    }
                    DialogState::Conflict {
                        tab_idx,
                        path,
                        title,
                        detail,
                        deleted,
                        expected,
                        local_text,
                        disk_text,
                        comparing,
                        scroll_y,
                    } => build_conflict_tree(
                        chrome,
                        panel,
                        *tab_idx,
                        path,
                        title,
                        detail,
                        *deleted,
                        *expected,
                        local_text,
                        disk_text.as_deref(),
                        *comparing,
                        *scroll_y,
                        cursor,
                    ),
                };
                render(f, basis, panel, tree)
            },
        ) {
            self.hits = hits;
        }
    }
}

#[derive(Clone, Copy)]
enum AlertButtonTone {
    Primary,
    Destructive,
    Neutral,
}

fn hovered(cursor: Option<(f32, f32)>, rect: Rect) -> bool {
    cursor.is_some_and(|(x, y)| rect.contains(x, y))
}

fn fit_alert_title(
    frame: &mut Frame<'_>,
    faux: Faux,
    size: f32,
    file_name: &str,
    max_w: f32,
) -> String {
    let format_title = |name: &str| {
        if lume_i18n::locale() == lume_i18n::Locale::EnUs {
            format!("Save changes to “{name}”?")
        } else {
            format!("要保存对“{name}”的更改吗？")
        }
    };
    let full = format_title(file_name);
    if frame.measure_faux(FontKind::Ui, faux, size, &full) <= max_w {
        return full;
    }
    let chars: Vec<char> = file_name.chars().collect();
    let mut keep = chars.len();
    while keep > 3 {
        keep -= 1;
        let head: String = chars[..keep].iter().collect();
        let candidate = format_title(&format!("{head}…"));
        if frame.measure_faux(FontKind::Ui, faux, size, &candidate) <= max_w {
            return candidate;
        }
    }
    tr("要保存更改吗？", "Save changes?").to_owned()
}

fn stacked_alert_button<'a>(
    chrome: LumeChrome,
    label: &'static str,
    tone: AlertButtonTone,
    is_hov: bool,
    width: f32,
    action: ConfirmAction,
) -> Node<'a, ConfirmAction> {
    let (bg, border, fg, weight) = match tone {
        AlertButtonTone::Primary => (
            if is_hov {
                chrome.accent_hover
            } else {
                chrome.accent
            },
            Color::rgba(1.0, 1.0, 1.0, if chrome.dark { 0.16 } else { 0.24 }),
            Color::hex(0xffffff),
            Some(600),
        ),
        AlertButtonTone::Destructive => (
            if is_hov {
                chrome.danger.alpha(if chrome.dark { 0.24 } else { 0.13 })
            } else if chrome.dark {
                Color::rgba(1.0, 1.0, 1.0, 0.085)
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.055)
            },
            if is_hov {
                chrome.danger.alpha(if chrome.dark { 0.34 } else { 0.22 })
            } else if chrome.dark {
                Color::rgba(1.0, 1.0, 1.0, 0.06)
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.04)
            },
            chrome.danger,
            Some(500),
        ),
        AlertButtonTone::Neutral => (
            if is_hov {
                if chrome.dark {
                    Color::rgba(1.0, 1.0, 1.0, 0.145)
                } else {
                    Color::rgba(0.0, 0.0, 0.0, 0.095)
                }
            } else if chrome.dark {
                Color::rgba(1.0, 1.0, 1.0, 0.085)
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.055)
            },
            if chrome.dark {
                Color::rgba(1.0, 1.0, 1.0, 0.06)
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.04)
            },
            chrome.text_primary,
            None,
        ),
    };
    let faux = Faux {
        bold: weight.is_some_and(|w| w >= 600),
        italic: false,
        weight,
    };
    box_()
        .w(width)
        .h(32.0)
        .rounded(9.0)
        .bg(bg)
        .border(0.75, border)
        .flex_shrink(0.0)
        .hit(action)
        .child(custom((width, 32.0), move |frame, rect, clip| {
            let size = 13.0;
            let tw = frame.measure_faux(FontKind::Ui, faux, size, label);
            let metrics = frame.metrics(FontKind::Ui, size);
            let tx = rect.x + ((rect.w - tw) * 0.5).max(0.0);
            let ty = metrics.optical_baseline(rect);
            frame.text_faux(FontKind::Ui, faux, size, tx, ty, label, fg, clip);
        }))
}

fn action_button<'a>(
    chrome: LumeChrome,
    label: &'a str,
    primary: bool,
    danger: bool,
    action: ConfirmAction,
) -> Node<'a, ConfirmAction> {
    let bg = if primary {
        chrome.accent
    } else if danger {
        if chrome.dark {
            Color::rgba(1.0, 1.0, 1.0, 0.085)
        } else {
            Color::rgba(0.0, 0.0, 0.0, 0.055)
        }
    } else if chrome.dark {
        Color::rgba(1.0, 1.0, 1.0, 0.085)
    } else {
        Color::rgba(0.0, 0.0, 0.0, 0.055)
    };
    let fg = if primary {
        Color::hex(0xffffff)
    } else if danger {
        chrome.danger
    } else {
        chrome.text_primary
    };
    box_()
        .h(32.0)
        .px(13.0)
        .rounded(9.0)
        .bg(bg)
        .border(
            0.75,
            if primary {
                Color::rgba(1.0, 1.0, 1.0, if chrome.dark { 0.16 } else { 0.24 })
            } else if chrome.dark {
                Color::rgba(1.0, 1.0, 1.0, 0.06)
            } else {
                Color::rgba(0.0, 0.0, 0.0, 0.04)
            },
        )
        .items_center()
        .justify_center()
        .flex_shrink(0.0)
        .hit(action)
        .child(text(label).text_size(12.5).color(fg))
}

/// Native macOS Tahoe/Sequoia-inspired centered Liquid Glass save confirmation alert:
/// floating Nami app icon, Semibold centered title, muted subtitle, and three full-width
/// stacked action buttons (`保存` / `不保存` / `取消`).
fn build_unsaved_tree<'a>(
    chrome: LumeChrome,
    panel: Rect,
    tab_idx: usize,
    file_name: &'a str,
    cursor: Option<(f32, f32)>,
) -> Node<'a, ConfirmAction> {
    let inner_w = (panel.w - 40.0).max(160.0);
    let btn_x = panel.x + 20.0;
    let save_rect = Rect::new(btn_x, panel.y + 152.0, inner_w, 32.0);
    let discard_rect = Rect::new(btn_x, panel.y + 192.0, inner_w, 32.0);
    let cancel_rect = Rect::new(btn_x, panel.y + 232.0, inner_w, 32.0);

    let file_name_owned = file_name.to_owned();
    let title_color = chrome.text_primary;
    let desc_color = chrome.text_secondary;
    let desc_text = tr(
        "如果不保存，你的更改将会丢失。",
        "Your changes will be lost if you don't save.",
    );
    let icon_shadow = Color::rgba(0.06, 0.20, 0.50, if chrome.dark { 0.42 } else { 0.20 });

    vstack()
        .w_full()
        .h_full()
        .pt(22.0)
        .pb(18.0)
        .px(20.0)
        .items_center()
        .child(custom((58.0, 58.0), move |frame, rect, clip| {
            let shadow_rect = rect.inset(4.5, 4.5);
            frame.shadow(shadow_rect, 12.0, 9.0, 3.0, icon_shadow, None);
            if let Some((w, h, rgba)) = alert_app_icon() {
                frame.pixels_scaled(rect, *w, *h, rgba, clip);
            } else {
                frame.rect_clipped(rect.inset(4.0, 4.0), chrome.accent, 13.0, clip);
            }
        }))
        .child(box_().h(10.0).flex_shrink(0.0))
        .child(custom((inner_w, 22.0), move |frame, rect, clip| {
            let faux = Faux {
                bold: true,
                italic: false,
                weight: Some(600),
            };
            let size = 14.5;
            let title = fit_alert_title(frame, faux, size, &file_name_owned, rect.w);
            let tw = frame.measure_faux(FontKind::Ui, faux, size, &title);
            let metrics = frame.metrics(FontKind::Ui, size);
            let tx = rect.x + ((rect.w - tw) * 0.5).max(0.0);
            let ty = metrics.optical_baseline(rect);
            frame.text_faux(FontKind::Ui, faux, size, tx, ty, &title, title_color, clip);
        }))
        .child(box_().h(4.0).flex_shrink(0.0))
        .child(custom((inner_w, 18.0), move |frame, rect, clip| {
            let size = 12.0;
            let tw = frame.measure(FontKind::Ui, size, desc_text);
            let metrics = frame.metrics(FontKind::Ui, size);
            let tx = rect.x + ((rect.w - tw) * 0.5).max(0.0);
            let ty = metrics.optical_baseline(rect);
            frame.text(FontKind::Ui, size, tx, ty, desc_text, desc_color, clip);
        }))
        .child(box_().h(18.0).flex_shrink(0.0))
        .child(
            vstack()
                .w(inner_w)
                .gap(8.0)
                .child(stacked_alert_button(
                    chrome,
                    tr("保存", "Save"),
                    AlertButtonTone::Primary,
                    hovered(cursor, save_rect),
                    inner_w,
                    ConfirmAction::UnsavedSave { tab_idx },
                ))
                .child(stacked_alert_button(
                    chrome,
                    tr("不保存", "Don't Save"),
                    AlertButtonTone::Destructive,
                    hovered(cursor, discard_rect),
                    inner_w,
                    ConfirmAction::UnsavedDiscard { tab_idx },
                ))
                .child(stacked_alert_button(
                    chrome,
                    tr("取消", "Cancel"),
                    AlertButtonTone::Neutral,
                    hovered(cursor, cancel_rect),
                    inner_w,
                    ConfirmAction::Cancel,
                )),
        )
}

#[allow(clippy::too_many_arguments)]
fn build_conflict_tree<'a>(
    chrome: LumeChrome,
    area: Rect,
    tab_idx: usize,
    path: &'a Path,
    title: &'a str,
    detail: &'a str,
    deleted: bool,
    expected: Option<DiskVersion>,
    local_text: &'a str,
    disk_text: Option<&'a str>,
    comparing: bool,
    scroll_y: f32,
    _cursor: Option<(f32, f32)>,
) -> Node<'a, ConfirmAction> {
    let mut root = vstack()
        .w_full()
        .h_full()
        .p(20.0)
        .gap(12.0)
        .child(
            hstack()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(icon_node(Icon::Info, 16.0, 1.7, chrome.accent))
                .child(
                    text(title)
                        .text_size(15.0)
                        .color(chrome.text_primary)
                        .flex_1(),
                )
                .child(
                    box_()
                        .size(26.0, 26.0)
                        .rounded(8.0)
                        .items_center()
                        .justify_center()
                        .hit(ConfirmAction::Cancel)
                        .child(icon_node(Icon::Close, 13.0, 1.6, chrome.text_muted)),
                ),
        )
        .child(text(detail).text_size(12.5).color(chrome.text_secondary));

    if comparing && !deleted {
        let local_lines: Vec<String> = local_text.lines().take(120).map(str::to_owned).collect();
        let disk_lines: Vec<String> = disk_text
            .unwrap_or("")
            .lines()
            .take(120)
            .map(str::to_owned)
            .collect();
        let pane_bg = if chrome.dark {
            Color::hex(0x18191d)
        } else {
            Color::hex(0xf6f6f9)
        };
        let col_w = ((area.w - 40.0 - 12.0) * 0.5).max(160.0);
        let col_h = (area.h - 196.0).max(120.0);

        let build_pane = |heading: &'a str, lines: Vec<String>| {
            let fg = chrome.text_primary;
            let muted = chrome.text_muted;
            vstack()
                .flex_1()
                .h(col_h)
                .rounded(10.0)
                .bg(pane_bg)
                .border(0.75, chrome.hairline)
                .overflow_hidden()
                .child(
                    hstack()
                        .w_full()
                        .h(26.0)
                        .px(10.0)
                        .items_center()
                        .bg(chrome.hover_bg)
                        .child(text(heading).text_size(11.5).color(chrome.text_secondary))
                        .child(spacer())
                        .child(
                            text(format!("{} {}", lines.len(), tr("行", "lines")))
                                .text_size(10.5)
                                .color(chrome.text_muted),
                        ),
                )
                .child(custom(
                    (col_w, (col_h - 26.0).max(40.0)),
                    move |frame, rect, clip| {
                        let lh = 17.0;
                        let size = 11.5;
                        for (idx, line) in lines.iter().enumerate() {
                            let y = rect.y + 15.0 + idx as f32 * lh - scroll_y;
                            if y < rect.y - lh || y > rect.bottom() + lh {
                                continue;
                            }
                            let num = format!("{:>3}", idx + 1);
                            frame.text(
                                FontKind::Mono,
                                10.5,
                                rect.x + 8.0,
                                y,
                                &num,
                                muted.alpha(0.6),
                                clip,
                            );
                            let shown: String = line.chars().take(64).collect();
                            frame.text(FontKind::Mono, size, rect.x + 36.0, y, &shown, fg, clip);
                        }
                    },
                ))
        };

        root = root.child(
            hstack()
                .w_full()
                .gap(12.0)
                .child(build_pane(tr("本地修改", "Local Changes"), local_lines))
                .child(build_pane(tr("磁盘版本", "Disk Version"), disk_lines)),
        );
    }

    let mut actions = hstack().w_full().gap(8.0).items_center();
    if !deleted {
        actions = actions.child(action_button(
            chrome,
            if comparing {
                tr("收起对比", "Hide Diff")
            } else {
                tr("对比内容", "Compare")
            },
            false,
            false,
            ConfirmAction::ConflictToggleCompare,
        ));
    }
    actions = actions
        .child(spacer())
        .child(action_button(
            chrome,
            tr("另存为", "Save As"),
            false,
            false,
            ConfirmAction::ConflictSaveAs { tab_idx },
        ))
        .child(action_button(
            chrome,
            if deleted {
                tr("重新创建", "Recreate")
            } else {
                tr("覆盖磁盘", "Overwrite")
            },
            deleted,
            !deleted,
            ConfirmAction::ConflictOverwrite {
                tab_idx,
                path: path.to_path_buf(),
                expected,
            },
        ));
    if !deleted {
        actions = actions.child(action_button(
            chrome,
            tr("从磁盘重载", "Reload Disk"),
            true,
            false,
            ConfirmAction::ConflictReload { tab_idx },
        ));
    }

    root.child(spacer())
        .child(divider(chrome.hairline_subtle))
        .child(actions)
}

/// Classification of paths being dragged over the native desktop window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropKind {
    Image,
    Folder,
    Document,
    Unsupported,
}

impl DropKind {
    /// Classifies a hovered or dropped filesystem path for tailored overlay feedback.
    pub fn classify(path: &Path) -> Self {
        if is_image_path(path) {
            Self::Image
        } else if fs::is_dir(path) {
            Self::Folder
        } else if is_supported_file(path) {
            Self::Document
        } else {
            Self::Unsupported
        }
    }
}

/// Paints a centered Liquid Glass overlay while the user drags file(s) over the window.
pub(crate) fn paint_file_drop_overlay(
    frame: &mut Frame<'_>,
    window: Rect,
    style: MarkdownStyle,
    interface_style: InterfaceStyle,
    hovered_paths: &[PathBuf],
    anim_t: f32,
) {
    let Some(first) = hovered_paths.first() else {
        return;
    };
    let t = anim_t.clamp(0.0, 1.0);
    let chrome = LumeChrome::for_theme(style.dark, interface_style);
    let kind = DropKind::classify(first);

    if interface_style == InterfaceStyle::LiquidGlass {
        frame.backdrop_blur(
            window,
            0.0,
            (9.0 * t).max(0.5),
            1.0 + 0.16 * t,
            Color::hex(0x000000).alpha((if style.dark { 0.42 } else { 0.14 }) * t),
            window,
        );
    } else {
        frame.rect(
            window,
            Color::hex(0x000000).alpha((if style.dark { 0.42 } else { 0.18 }) * t),
        );
    }

    let card_w = 404.0_f32.min((window.w - 32.0).max(260.0));
    let card_h = 164.0;
    let card_x = ((window.w - card_w) * 0.5).max(16.0);
    let card_y = ((window.h - card_h) * 0.5).max(16.0) + (1.0 - t) * 12.0;
    let card_rect = Rect::new(card_x, card_y, card_w, card_h);
    frame.glass_surface(card_rect, 20.0, chrome.sheet_glass(), window);

    let (icon, accent, heading, sub) = match kind {
        DropKind::Image => (
            Icon::Image,
            chrome.accent,
            tr("松开以插入图片", "Drop to insert image"),
            tr(
                "图片将插入当前光标位置，支持 PNG / JPG / WebP / SVG",
                "Inserts at the cursor (PNG / JPG / WebP / SVG)",
            ),
        ),
        DropKind::Folder => (
            Icon::FolderOpen,
            chrome.accent,
            tr("松开以打开工作区文件夹", "Drop to open workspace folder"),
            tr(
                "在左侧资源管理器中加载文件夹并实时监听变更",
                "Opens folder in Explorer with live file watching",
            ),
        ),
        DropKind::Document => (
            Icon::FileText,
            chrome.accent,
            tr("松开以打开文档", "Drop to open document"),
            tr(
                "支持 Markdown 及 20+ 种代码与配置文件",
                "Supports Markdown and 20+ code & config formats",
            ),
        ),
        DropKind::Unsupported => (
            Icon::Info,
            chrome.danger,
            tr("暂不支持的文件类型", "Unsupported file type"),
            tr(
                "仅支持 Markdown、文本代码、文件夹与常见图片格式",
                "Only Markdown, text/code, folders, and images are supported",
            ),
        ),
    };

    let name = first
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| first.to_string_lossy().into_owned());
    let badge_text = if hovered_paths.len() > 1 {
        if lume_i18n::locale() == lume_i18n::Locale::EnUs {
            format!("{name} (+{} more)", hovered_paths.len() - 1)
        } else {
            format!("{name} 等 {} 个项目", hovered_paths.len())
        }
    } else {
        name
    };
    let badge_short: String = if badge_text.chars().count() > 40 {
        format!("{}…", badge_text.chars().take(39).collect::<String>())
    } else {
        badge_text
    };

    let m = frame.metrics(FontKind::Ui, 12.0);
    let basis = TextBasis {
        ui_size: 12.0,
        x_height: m.x_height,
        cap_height: m.cap_height,
    };
    let tree: Node<'_, ()> = vstack()
        .w_full()
        .h_full()
        .p(16.0)
        .items_center()
        .justify_center()
        .child(
            vstack()
                .w_full()
                .h_full()
                .rounded(14.0)
                .border(1.4, accent.alpha(0.55))
                .bg(accent.alpha(if chrome.dark { 0.08 } else { 0.05 }))
                .px(16.0)
                .gap(7.0)
                .items_center()
                .justify_center()
                .child(
                    box_()
                        .size(34.0, 34.0)
                        .rounded(10.0)
                        .bg(accent.alpha(if chrome.dark { 0.22 } else { 0.14 }))
                        .items_center()
                        .justify_center()
                        .child(icon_node(icon, 18.0, 1.7, accent)),
                )
                .child(text(heading).text_size(14.5).color(chrome.text_primary))
                .child(text(sub).text_size(11.5).color(chrome.text_secondary))
                .child(
                    box_()
                        .px(9.0)
                        .py(2.5)
                        .rounded(6.0)
                        .bg(chrome.hover_bg)
                        .child(text(badge_short).text_size(11.0).color(chrome.text_muted)),
                ),
        );
    let _ = render(frame, basis, card_rect, tree);
}

/// Bottom-right dismissible Liquid Glass toast for drop warnings (matching `FileDropMessage.vue`).
#[derive(Default)]
pub(crate) struct DropNoticeBanner {
    message: Option<String>,
    area: Rect,
    close_rect: Rect,
}

impl DropNoticeBanner {
    pub fn is_open(&self) -> bool {
        self.message.is_some()
    }

    pub fn show(&mut self, msg: impl Into<String>) {
        self.message = Some(msg.into());
    }

    pub fn clear(&mut self) {
        self.message = None;
        self.area = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.close_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.message.is_some() && self.area.contains(x, y)
    }

    pub fn handle_pointer(&mut self, x: f32, y: f32) -> bool {
        if self.message.is_some() && self.close_rect.contains(x, y) {
            self.clear();
            return true;
        }
        false
    }

    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        window: Rect,
        status_bar_enabled: bool,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
    ) {
        let Some(msg) = self.message.as_deref() else {
            return;
        };
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        let warn = Color::hex(if chrome.dark { 0xf0b72f } else { 0xb56900 });
        let text_w = frame.measure(FontKind::Ui, 12.5, msg);
        let w = (text_w + 82.0).clamp(220.0, (window.w - 36.0).min(480.0));
        let h = 42.0;
        let bottom_offset = if status_bar_enabled { 42.0 } else { 16.0 };
        let x = (window.right() - w - 18.0).max(16.0);
        let y = (window.bottom() - h - bottom_offset).max(48.0);
        self.area = Rect::new(x, y, w, h);
        self.close_rect = Rect::new(self.area.right() - 34.0, y + 8.0, 26.0, 26.0);
        frame.glass_surface(self.area, 9.0, chrome.sheet_glass(), window);

        let close_hov = cursor.is_some_and(|(cx, cy)| self.close_rect.contains(cx, cy));
        let m = frame.metrics(FontKind::Ui, 12.0);
        let basis = TextBasis {
            ui_size: 12.0,
            x_height: m.x_height,
            cap_height: m.cap_height,
        };
        let shown: String = if msg.chars().count() > 54 {
            format!("{}…", msg.chars().take(53).collect::<String>())
        } else {
            msg.to_owned()
        };
        let tree: Node<'_, ()> = hstack()
            .w_full()
            .h_full()
            .pl(12.0)
            .pr(8.0)
            .gap(10.0)
            .items_center()
            .rounded(9.0)
            .border(1.0, warn.alpha(0.45))
            .child(icon_node(Icon::Info, 15.0, 1.7, warn))
            .child(
                text(shown)
                    .text_size(12.0)
                    .color(chrome.text_primary)
                    .flex_1(),
            )
            .child(
                box_()
                    .size(26.0, 26.0)
                    .rounded(7.0)
                    .items_center()
                    .justify_center()
                    .when(close_hov, |n| n.bg(chrome.hover_bg))
                    .child(icon_node(Icon::Close, 13.0, 1.6, chrome.text_muted)),
            );
        let _ = render(frame, basis, self.area, tree);
    }
}

/// Interactive action emitted by [`PluginPreviewDialog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PreviewAction {
    Close,
    CopyAll,
    OpenFile(PathBuf),
}

/// Centered scrollable Liquid Glass modal sheet for plugin output and unified diffs.
#[derive(Default)]
pub(crate) struct PluginPreviewDialog {
    payload: Option<PluginPreviewPayload>,
    scroll_y: f32,
    area: Rect,
    hits: HitMap<PreviewAction>,
}

impl PluginPreviewDialog {
    pub fn is_open(&self) -> bool {
        self.payload.is_some()
    }

    pub fn open(&mut self, payload: PluginPreviewPayload) {
        self.payload = Some(payload);
        self.scroll_y = 0.0;
    }

    pub fn close(&mut self) {
        self.payload = None;
        self.scroll_y = 0.0;
        self.hits = HitMap::default();
    }

    pub fn raw_text(&self) -> Option<String> {
        Some(self.payload.as_ref()?.lines.join("\n"))
    }

    fn max_scroll(&self) -> f32 {
        let Some(p) = &self.payload else {
            return 0.0;
        };
        let content_h = p.lines.len() as f32 * 19.0 + 24.0;
        let view_h = (self.area.h - 104.0).max(120.0);
        (content_h - view_h).max(0.0)
    }

    pub fn scroll_wheel(&mut self, dy: f32) -> bool {
        if !self.is_open() {
            return false;
        }
        let max_s = self.max_scroll();
        let next = (self.scroll_y - dy).clamp(0.0, max_s);
        if (next - self.scroll_y).abs() > 0.1 {
            self.scroll_y = next;
            true
        } else {
            false
        }
    }

    pub fn handle_key(&mut self, key: NamedKey) -> Option<PreviewAction> {
        if !self.is_open() {
            return None;
        }
        match key {
            NamedKey::Escape => {
                self.close();
                Some(PreviewAction::Close)
            }
            NamedKey::ArrowDown => {
                self.scroll_wheel(-38.0);
                None
            }
            NamedKey::ArrowUp => {
                self.scroll_wheel(38.0);
                None
            }
            NamedKey::PageDown => {
                self.scroll_wheel(-240.0);
                None
            }
            NamedKey::PageUp => {
                self.scroll_wheel(240.0);
                None
            }
            NamedKey::Home => {
                self.scroll_y = 0.0;
                None
            }
            NamedKey::End => {
                self.scroll_y = self.max_scroll();
                None
            }
            _ => None,
        }
    }

    pub fn handle_pointer(&mut self, x: f32, y: f32) -> Option<PreviewAction> {
        self.payload.as_ref()?;
        if !self.area.contains(x, y) {
            self.close();
            return Some(PreviewAction::Close);
        }
        let action = self.hits.at(x, y).cloned()?;
        match &action {
            PreviewAction::Close | PreviewAction::OpenFile(_) => self.close(),
            PreviewAction::CopyAll => {}
        }
        Some(action)
    }

    pub fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        window: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        _cursor: Option<(f32, f32)>,
        anim_t: f32,
    ) {
        let Some(payload) = self.payload.as_ref() else {
            return;
        };
        let t = anim_t.clamp(0.0, 1.0);
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        paint_modal_backdrop(
            frame,
            window,
            style.dark,
            interface_style,
            0.48,
            0.18,
            9.0,
            t,
        );

        let panel_w = 860.0_f32.min((window.w - 40.0).max(440.0));
        let panel_h = 540.0_f32.min((window.h - 52.0).max(300.0));
        let panel_x = ((window.w - panel_w) * 0.5).max(16.0);
        let panel_y = ((window.h - panel_h) * 0.5).max(16.0);
        let panel = Rect::new(panel_x, panel_y, panel_w, panel_h);
        self.area = panel;

        let (added, removed) = if payload.format == PreviewFormat::Diff {
            count_diff_changes(&payload.lines)
        } else {
            (0, 0)
        };
        let add_fg = Color::hex(if chrome.dark { 0x3fb950 } else { 0x1a7f37 });
        let del_fg = Color::hex(if chrome.dark { 0xf85149 } else { 0xcf222e });
        let add_bg = add_fg.alpha(if chrome.dark { 0.18 } else { 0.12 });
        let del_bg = del_fg.alpha(if chrome.dark { 0.18 } else { 0.12 });
        let hunk_bg = chrome.accent.alpha(if chrome.dark { 0.16 } else { 0.10 });
        let code_bg = if chrome.dark {
            Color::hex(0x16171b)
        } else {
            Color::hex(0xf7f7fa)
        };

        let mut header = hstack()
            .w_full()
            .h(48.0)
            .pl(18.0)
            .pr(12.0)
            .gap(8.0)
            .items_center()
            .flex_shrink(0.0)
            .child(icon_node(
                if payload.format == PreviewFormat::Diff {
                    Icon::Code2
                } else {
                    Icon::FileText
                },
                15.0,
                1.6,
                chrome.accent,
            ))
            .child(
                text(payload.title.as_str())
                    .text_size(14.0)
                    .color(chrome.text_primary)
                    .flex_1(),
            );

        if payload.format == PreviewFormat::Diff && (added > 0 || removed > 0) {
            header = header
                .child(
                    box_()
                        .px(7.0)
                        .py(2.0)
                        .rounded(6.0)
                        .bg(add_bg)
                        .flex_shrink(0.0)
                        .child(text(format!("+{added}")).text_size(11.0).color(add_fg)),
                )
                .child(
                    box_()
                        .px(7.0)
                        .py(2.0)
                        .rounded(6.0)
                        .bg(del_bg)
                        .flex_shrink(0.0)
                        .child(text(format!("-{removed}")).text_size(11.0).color(del_fg)),
                );
        }

        if let Some(open_path) = &payload.open_path {
            header = header.child(
                box_()
                    .h(26.0)
                    .px(10.0)
                    .rounded(7.0)
                    .bg(chrome.selection_bg)
                    .border(0.75, chrome.selection_ring)
                    .items_center()
                    .justify_center()
                    .flex_shrink(0.0)
                    .hit(PreviewAction::OpenFile(open_path.clone()))
                    .child(
                        text(tr("打开文件", "Open File"))
                            .text_size(11.5)
                            .color(chrome.selected_ink),
                    ),
            );
        }

        header = header
            .child(
                box_()
                    .h(26.0)
                    .px(10.0)
                    .rounded(7.0)
                    .bg(chrome.hover_bg)
                    .border(0.75, chrome.hairline)
                    .items_center()
                    .justify_center()
                    .flex_shrink(0.0)
                    .hit(PreviewAction::CopyAll)
                    .child(
                        text(tr("复制", "Copy"))
                            .text_size(11.5)
                            .color(chrome.text_primary),
                    ),
            )
            .child(
                box_()
                    .size(28.0, 28.0)
                    .rounded(8.0)
                    .items_center()
                    .justify_center()
                    .flex_shrink(0.0)
                    .hit(PreviewAction::Close)
                    .child(icon_node(Icon::Close, 13.5, 1.6, chrome.text_muted)),
            );

        let body_w = (panel_w - 28.0).max(200.0);
        let body_h = (panel_h - 78.0).max(120.0);
        let lines = payload.lines.clone();
        let format = payload.format;
        let scroll_y = self.scroll_y;
        let empty_msg = tr(
            "没有可显示的文本差异或输出内容",
            "No text diff or output available",
        );

        let viewport = box_().w_full().flex_1().px(14.0).pb(14.0).pt(10.0).child(
            box_()
                .w_full()
                .h_full()
                .rounded(12.0)
                .bg(code_bg)
                .border(0.75, chrome.hairline)
                .overflow_hidden()
                .child(custom((body_w, body_h), move |frame, rect, clip| {
                    if lines.is_empty() {
                        let w = frame.measure(FontKind::Ui, 13.0, empty_msg);
                        let m = frame.metrics(FontKind::Ui, 13.0);
                        frame.text(
                            FontKind::Ui,
                            13.0,
                            rect.x + (rect.w - w) * 0.5,
                            m.optical_baseline(rect),
                            empty_msg,
                            chrome.text_muted,
                            clip,
                        );
                        return;
                    }
                    let lh = 19.0;
                    let size = 12.0;
                    let max_chars = ((rect.w - 64.0) / 7.2).floor().max(24.0) as usize;
                    let mut in_hunk = false;
                    for (idx, line) in lines.iter().enumerate() {
                        let is_hunk_hdr = line.starts_with("@@");
                        let is_diff_meta = line.starts_with("diff --git")
                            || line.starts_with("--- ")
                            || line.starts_with("+++ ")
                            || line.starts_with("index ");
                        if is_hunk_hdr {
                            in_hunk = true;
                        } else if is_diff_meta {
                            in_hunk = false;
                        }
                        let row_top = rect.y + 8.0 + idx as f32 * lh - scroll_y;
                        if row_top + lh < rect.y || row_top > rect.bottom() {
                            continue;
                        }
                        let row_rect = Rect::new(rect.x, row_top, rect.w, lh);
                        let (row_bg, fg) = if format == PreviewFormat::Diff {
                            if is_hunk_hdr {
                                (Some(hunk_bg), chrome.accent)
                            } else if is_diff_meta {
                                (Some(chrome.hover_bg), chrome.text_secondary)
                            } else if in_hunk && line.starts_with('+') {
                                (Some(add_bg), add_fg)
                            } else if in_hunk && line.starts_with('-') {
                                (Some(del_bg), del_fg)
                            } else if !in_hunk && line.trim() == "---" {
                                (None, chrome.text_muted)
                            } else {
                                (None, chrome.text_primary)
                            }
                        } else {
                            (None, chrome.text_primary)
                        };
                        if let Some(bg) = row_bg {
                            frame.rect_clipped(row_rect, bg, 0.0, clip);
                        }
                        let baseline = row_top + 13.5;
                        let num = format!("{:>4}", idx + 1);
                        frame.text(
                            FontKind::Mono,
                            10.5,
                            rect.x + 8.0,
                            baseline,
                            &num,
                            chrome.text_muted.alpha(0.55),
                            clip,
                        );
                        let shown: String = line.chars().take(max_chars).collect();
                        frame.text(
                            FontKind::Mono,
                            size,
                            rect.x + 48.0,
                            baseline,
                            &shown,
                            fg,
                            clip,
                        );
                    }
                    let total_h = lines.len() as f32 * lh + 16.0;
                    if total_h > rect.h {
                        let thumb_h = (rect.h * (rect.h / total_h)).clamp(24.0, rect.h - 12.0);
                        let ratio = (scroll_y / (total_h - rect.h).max(1.0)).clamp(0.0, 1.0);
                        let thumb_y = rect.y + 6.0 + ratio * (rect.h - 12.0 - thumb_h);
                        frame.rect_clipped(
                            Rect::new(rect.right() - 6.0, thumb_y, 3.5, thumb_h),
                            chrome.text_muted.alpha(0.35),
                            2.0,
                            clip,
                        );
                    }
                })),
        );

        let m = frame.metrics(FontKind::Ui, 12.0);
        let basis = TextBasis {
            ui_size: 12.0,
            x_height: m.x_height,
            cap_height: m.cap_height,
        };
        let tree = vstack()
            .w_full()
            .h_full()
            .overflow_hidden()
            .child(header)
            .child(divider(chrome.hairline_subtle))
            .child(viewport);
        if let Some(hits) = paint_animated_modal_sheet(
            frame,
            window,
            panel,
            20.0,
            chrome.modal_sheet_glass(),
            14.0,
            t,
            |f| render(f, basis, panel, tree),
        ) {
            self.hits = hits;
        }
    }
}

fn count_diff_changes(lines: &[String]) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut in_hunk = false;
    for line in lines {
        if line.starts_with("@@") {
            in_hunk = true;
            continue;
        }
        if line.starts_with("diff --git")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("index ")
        {
            in_hunk = false;
            continue;
        }
        if in_hunk {
            if line.starts_with('+') {
                added += 1;
            } else if line.starts_with('-') {
                removed += 1;
            }
        }
    }
    (added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_kind_classifies_images_folders_documents_and_binaries() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(DropKind::classify(dir.path()), DropKind::Folder);
        assert_eq!(DropKind::classify(Path::new("photo.png")), DropKind::Image);
        assert_eq!(
            DropKind::classify(Path::new("notes.md")),
            DropKind::Document
        );
        assert_eq!(DropKind::classify(Path::new("main.rs")), DropKind::Document);
        assert_eq!(
            DropKind::classify(Path::new("archive.exe")),
            DropKind::Unsupported
        );
    }

    #[test]
    fn preview_dialog_counts_diff_stats_and_closes_on_escape() {
        let lines = vec![
            "--- a/notes.md".into(),
            "+++ b/notes.md".into(),
            "@@ -1,2 +1,3 @@".into(),
            "-old line".into(),
            "+new line 1".into(),
            "+new line 2".into(),
        ];
        assert_eq!(count_diff_changes(&lines), (2, 1));
        let mut dlg = PluginPreviewDialog::default();
        dlg.open(PluginPreviewPayload {
            title: "Diff · notes.md".into(),
            format: PreviewFormat::Diff,
            lines,
            open_path: None,
        });
        assert!(dlg.is_open());
        assert_eq!(dlg.handle_key(NamedKey::Escape), Some(PreviewAction::Close));
        assert!(!dlg.is_open());
    }

    #[test]
    fn unsaved_dialog_confirms_save_on_enter_and_cancels_on_escape() {
        let icon = alert_app_icon().expect("embedded Nami app icon should decode");
        assert_eq!((icon.0, icon.1), (160, 160));
        assert_eq!(icon.2.len(), 160 * 160 * 4);

        let mut dlg = ConfirmDialog::default();
        dlg.open_unsaved(2, "notes.md".into());
        assert!(dlg.is_open());
        assert_eq!(
            dlg.handle_key(NamedKey::Enter),
            Some(ConfirmAction::UnsavedSave { tab_idx: 2 })
        );
        assert!(!dlg.is_open());

        dlg.open_unsaved(1, "README.md".into());
        assert_eq!(
            dlg.handle_key(NamedKey::Escape),
            Some(ConfirmAction::Cancel)
        );
        assert!(!dlg.is_open());
    }
}
