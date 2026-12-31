//! Anchored format controls and Apple-style frosted context menus for the Lume desktop editor.

use lume_cpui::{LucideIcon, paint_lucide_icon};
use lume_markdown_renderer::{
    ActiveFormats, Color, FontKind, Frame, InlineFormat, InterfaceStyle, LumeChrome, MarkdownStyle,
    ParagraphKind, Rect,
};

use super::viewer_anim::paint_animated_popover_sheet;
use super::viewer_storage::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Undo,
    Redo,
    Cut,
    Copy,
    CopyMarkdown,
    Paste,
    PastePlain,
    SelectAll,
    Format(InlineFormat),
    Paragraph(ParagraphKind),
    Link,
    Image,
    CodeBlock,
    Table,
    TableEdit(&'static str),
    Open,
    OpenFolder,
    CloseFolder,
    NewTab,
    NextTab,
    PrevTab,
    SelectTab(usize),
    CloseActiveTab,
    ToggleSidebar,
    ToggleInspector,
    OpenCommandPalette,
    OpenLanguagePicker,
    OpenSettings,
    OpenPluginsSettings,
    OpenExportDialog,
    ToggleLineEnding,
    ReloadPlugins,
    ToggleFocusMode,
    Save,
    SaveAs,
    Find,
    Replace,
    ToggleMode,
    ToggleTheme,
    ToggleInterfaceStyle,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleCodeNumbers,
    EditImage,
    AlignImageCenter,
    ResetImageSize,
    DeleteImage,
    EditLink,
    RemoveLink,
    EditSourceObject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuHit {
    Item(usize),
    SubmenuItem(usize),
}

fn toolbar_actions() -> [(Command, &'static str, &'static str, LucideIcon); 7] {
    [
        (
            Command::Format(InlineFormat::Bold),
            tr("加粗", "Bold"),
            "Ctrl+B",
            LucideIcon::Bold,
        ),
        (
            Command::Format(InlineFormat::Italic),
            tr("斜体", "Italic"),
            "Ctrl+I",
            LucideIcon::Italic,
        ),
        (
            Command::Format(InlineFormat::Strike),
            tr("删除线", "Strikethrough"),
            "Ctrl+Alt+X",
            LucideIcon::Strikethrough,
        ),
        (
            Command::Format(InlineFormat::Highlight),
            tr("高亮", "Highlight"),
            "Ctrl+Shift+H",
            LucideIcon::Highlighter,
        ),
        (
            Command::Format(InlineFormat::Code),
            tr("行内代码", "Inline Code"),
            "Ctrl+E",
            LucideIcon::Code,
        ),
        (
            Command::Link,
            tr("链接", "Link"),
            "Ctrl+K",
            LucideIcon::Link,
        ),
        (
            Command::Copy,
            tr("复制", "Copy"),
            "Ctrl+C",
            LucideIcon::Copy,
        ),
    ]
}

fn command_is_active(command: Command, active: ActiveFormats) -> bool {
    match command {
        Command::Format(InlineFormat::Bold) => active.bold,
        Command::Format(InlineFormat::Italic) => active.italic,
        Command::Format(InlineFormat::Strike) => active.strike,
        Command::Format(InlineFormat::Highlight) => active.highlight,
        Command::Format(InlineFormat::Code) => active.code,
        Command::Link => active.link,
        _ => false,
    }
}

struct MenuItem {
    command: Option<Command>,
    label: String,
    hint: &'static str,
    icon: Option<LucideIcon>,
    rect: Rect,
    size: f32,
    active: bool,
    danger: bool,
    has_submenu: bool,
}

struct Submenu {
    area: Rect,
    items: Vec<MenuItem>,
    separators: Vec<f32>,
}

pub(super) struct Popup {
    area: Rect,
    items: Vec<MenuItem>,
    separators: Vec<f32>,
    submenu: Option<Submenu>,
    is_toolbar: bool,
}

enum Entry {
    Item {
        command: Command,
        label: String,
        hint: &'static str,
        icon: LucideIcon,
        active: bool,
        danger: bool,
    },
    Submenu {
        label: String,
        icon: LucideIcon,
        children: Vec<Entry>,
    },
    Sep,
}

fn push_sep(entries: &mut Vec<Entry>) {
    if !entries.is_empty() && !matches!(entries.last(), Some(Entry::Sep)) {
        entries.push(Entry::Sep);
    }
}

fn measure_entries_height(entries: &[Entry]) -> f32 {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Sep => Popup::SEP_ROW,
            Entry::Item { .. } | Entry::Submenu { .. } => Popup::MENU_ROW,
        })
        .sum::<f32>()
        + Popup::GAP * 2.0
}

fn layout_entries(
    area: Rect,
    entries: Vec<Entry>,
) -> (Vec<MenuItem>, Vec<f32>, Option<Vec<Entry>>) {
    let inner = area.inset(Popup::GAP, Popup::GAP);
    let mut items = Vec::with_capacity(entries.len());
    let mut separators = Vec::new();
    let mut submenu_children = None;
    let mut cur_y = inner.y;

    for entry in entries {
        match entry {
            Entry::Sep => {
                separators.push(cur_y + (Popup::SEP_ROW - 1.0) * 0.5);
                cur_y += Popup::SEP_ROW;
            }
            Entry::Item {
                command,
                label,
                hint,
                icon,
                active,
                danger,
            } => {
                items.push(MenuItem {
                    command: Some(command),
                    label,
                    hint,
                    icon: Some(icon),
                    rect: Rect::new(inner.x, cur_y, inner.w, Popup::MENU_ROW),
                    size: 12.5,
                    active,
                    danger,
                    has_submenu: false,
                });
                cur_y += Popup::MENU_ROW;
            }
            Entry::Submenu {
                label,
                icon,
                children,
            } => {
                items.push(MenuItem {
                    command: None,
                    label,
                    hint: "",
                    icon: Some(icon),
                    rect: Rect::new(inner.x, cur_y, inner.w, Popup::MENU_ROW),
                    size: 12.5,
                    active: false,
                    danger: false,
                    has_submenu: true,
                });
                submenu_children = Some(children);
                cur_y += Popup::MENU_ROW;
            }
        }
    }
    (items, separators, submenu_children)
}

impl Popup {
    const EDGE: f32 = 6.0;
    const GAP: f32 = 5.0;
    const TOOLBAR_PAD: f32 = 3.0;
    const TOOLBAR_BTN: f32 = 28.0;
    const TOOLBAR_GAP: f32 = 2.0;
    const TOOLBAR_SEP_W: f32 = 7.0;
    const MENU_ROW: f32 = 26.0;
    const SEP_ROW: f32 = 7.0;
    const MENU_WIDTH: f32 = 236.0;
    const SUBMENU_WIDTH: f32 = 196.0;

    pub fn toolbar(anchor: Rect, viewport: Rect, active: ActiveFormats) -> Option<Self> {
        let actions = toolbar_actions();
        // 6 format buttons + vertical hairline separator + Copy button (matches WebView Lume SelectionToolbar).
        let sep_after = 6usize;
        let width = Self::TOOLBAR_PAD * 2.0
            + actions.len() as f32 * Self::TOOLBAR_BTN
            + (actions.len().saturating_sub(2)) as f32 * Self::TOOLBAR_GAP
            + Self::TOOLBAR_SEP_W;
        let height = Self::TOOLBAR_BTN + Self::TOOLBAR_PAD * 2.0;
        if viewport.w < width + 2.0 * Self::EDGE || viewport.h < height * 2.0 {
            return None;
        }
        let x = anchor.x.clamp(
            viewport.x + Self::EDGE,
            viewport.right() - width - Self::EDGE,
        );
        let above = anchor.y - height - 8.0;
        let y = if above >= viewport.y + Self::EDGE {
            above
        } else {
            anchor.bottom() + 8.0
        };
        let y = y.clamp(
            viewport.y + Self::EDGE,
            viewport.bottom() - height - Self::EDGE,
        );
        let area = Rect::new(x, y, width, height);
        let mut cur_x = area.x + Self::TOOLBAR_PAD;
        let btn_y = area.y + Self::TOOLBAR_PAD;
        let mut items = Vec::with_capacity(actions.len());
        let mut separators = Vec::new();
        for (i, &(command, label, hint, icon)) in actions.iter().enumerate() {
            if i == sep_after {
                separators.push(cur_x + Self::TOOLBAR_SEP_W * 0.5);
                cur_x += Self::TOOLBAR_SEP_W;
            }
            items.push(MenuItem {
                command: Some(command),
                label: label.to_owned(),
                hint,
                icon: Some(icon),
                rect: Rect::new(cur_x, btn_y, Self::TOOLBAR_BTN, Self::TOOLBAR_BTN),
                size: 15.0,
                active: command_is_active(command, active),
                danger: false,
                has_submenu: false,
            });
            cur_x += Self::TOOLBAR_BTN;
            if i + 1 < actions.len() && i + 1 != sep_after {
                cur_x += Self::TOOLBAR_GAP;
            }
        }
        Some(Self {
            area,
            items,
            separators,
            submenu: None,
            is_toolbar: true,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn context(
        x: f32,
        y: f32,
        viewport: Rect,
        formatting: bool,
        active_formats: ActiveFormats,
        table: bool,
        table_selected: bool,
        selected: bool,
        source_mode: bool,
        image_selected: bool,
        has_link: bool,
        source_object_label: Option<&str>,
        code_line_numbers: bool,
        submenu_open: bool,
    ) -> Option<Self> {
        let mut entries = Vec::new();
        if !source_mode {
            if image_selected {
                entries.push(Entry::Item {
                    command: Command::EditImage,
                    label: tr("编辑图片属性…", "Edit Image…").into(),
                    hint: "",
                    icon: LucideIcon::Image,
                    active: false,
                    danger: false,
                });
                entries.push(Entry::Item {
                    command: Command::AlignImageCenter,
                    label: tr("居中图片", "Center Image").into(),
                    hint: "",
                    icon: LucideIcon::AlignCenter,
                    active: false,
                    danger: false,
                });
                entries.push(Entry::Item {
                    command: Command::ResetImageSize,
                    label: tr("重置图片大小", "Reset Image Size").into(),
                    hint: "",
                    icon: LucideIcon::RotateCcw,
                    active: false,
                    danger: false,
                });
                entries.push(Entry::Item {
                    command: Command::DeleteImage,
                    label: tr("删除图片", "Delete Image").into(),
                    hint: "",
                    icon: LucideIcon::Trash2,
                    active: false,
                    danger: true,
                });
                push_sep(&mut entries);
            }
            if has_link {
                entries.push(Entry::Item {
                    command: Command::EditLink,
                    label: tr("编辑链接…", "Edit Link…").into(),
                    hint: "Ctrl+K",
                    icon: LucideIcon::Link,
                    active: false,
                    danger: false,
                });
                entries.push(Entry::Item {
                    command: Command::RemoveLink,
                    label: tr("移除链接", "Remove Link").into(),
                    hint: "",
                    icon: LucideIcon::Unlink,
                    active: false,
                    danger: false,
                });
                push_sep(&mut entries);
            }
            if let Some(label) = source_object_label {
                entries.push(Entry::Item {
                    command: Command::EditSourceObject,
                    label: label.to_owned(),
                    hint: "",
                    icon: LucideIcon::Pencil,
                    active: false,
                    danger: false,
                });
                push_sep(&mut entries);
            }
        }

        entries.push(Entry::Item {
            command: Command::Undo,
            label: tr("撤销", "Undo").into(),
            hint: "Ctrl+Z",
            icon: LucideIcon::Undo2,
            active: false,
            danger: false,
        });
        entries.push(Entry::Item {
            command: Command::Redo,
            label: tr("重做", "Redo").into(),
            hint: "Ctrl+Y",
            icon: LucideIcon::Redo2,
            active: false,
            danger: false,
        });
        if selected {
            entries.push(Entry::Item {
                command: Command::Cut,
                label: tr("剪切", "Cut").into(),
                hint: "Ctrl+X",
                icon: LucideIcon::Scissors,
                active: false,
                danger: false,
            });
            entries.push(Entry::Item {
                command: Command::Copy,
                label: tr("复制", "Copy").into(),
                hint: "Ctrl+C",
                icon: LucideIcon::Copy,
                active: false,
                danger: false,
            });
            if !table_selected && !source_mode {
                entries.push(Entry::Item {
                    command: Command::CopyMarkdown,
                    label: tr("复制 Markdown", "Copy Markdown").into(),
                    hint: "",
                    icon: LucideIcon::FileCode,
                    active: false,
                    danger: false,
                });
            }
        }
        entries.push(Entry::Item {
            command: Command::Paste,
            label: tr("粘贴", "Paste").into(),
            hint: "Ctrl+V",
            icon: LucideIcon::ClipboardPaste,
            active: false,
            danger: false,
        });

        if !source_mode && !image_selected {
            if formatting {
                push_sep(&mut entries);
                for (command, label, hint, icon) in [
                    (
                        Command::Format(InlineFormat::Bold),
                        tr("加粗", "Bold"),
                        "Ctrl+B",
                        LucideIcon::Bold,
                    ),
                    (
                        Command::Format(InlineFormat::Italic),
                        tr("斜体", "Italic"),
                        "Ctrl+I",
                        LucideIcon::Italic,
                    ),
                    (
                        Command::Format(InlineFormat::Strike),
                        tr("删除线", "Strikethrough"),
                        "Ctrl+Alt+X",
                        LucideIcon::Strikethrough,
                    ),
                    (
                        Command::Format(InlineFormat::Highlight),
                        tr("高亮", "Highlight"),
                        "Ctrl+Shift+H",
                        LucideIcon::Highlighter,
                    ),
                    (
                        Command::Format(InlineFormat::Code),
                        tr("行内代码", "Inline Code"),
                        "Ctrl+E",
                        LucideIcon::Code,
                    ),
                    (
                        Command::Link,
                        tr("链接", "Link"),
                        "Ctrl+K",
                        LucideIcon::Link,
                    ),
                ] {
                    entries.push(Entry::Item {
                        command,
                        label: label.into(),
                        hint,
                        icon,
                        active: command_is_active(command, active_formats),
                        danger: false,
                    });
                }
            }

            push_sep(&mut entries);
            if table {
                if table_selected {
                    entries.push(Entry::Item {
                        command: Command::TableEdit("clear"),
                        label: tr("清空选中单元格", "Clear Selected Cells").into(),
                        hint: "",
                        icon: LucideIcon::Eraser,
                        active: false,
                        danger: false,
                    });
                }
                let table_children = vec![
                    Entry::Item {
                        command: Command::TableEdit("row-above"),
                        label: tr("在上方插入行", "Insert Row Above").into(),
                        hint: "",
                        icon: LucideIcon::BetweenHorizontalEnd,
                        active: false,
                        danger: false,
                    },
                    Entry::Item {
                        command: Command::TableEdit("row"),
                        label: tr("在下方插入行", "Insert Row Below").into(),
                        hint: "",
                        icon: LucideIcon::BetweenHorizontalStart,
                        active: false,
                        danger: false,
                    },
                    Entry::Item {
                        command: Command::TableEdit("delete-row"),
                        label: if table_selected {
                            tr("删除选中行", "Delete Selected Rows")
                        } else {
                            tr("删除当前行", "Delete Row")
                        }
                        .into(),
                        hint: "",
                        icon: LucideIcon::Trash2,
                        active: false,
                        danger: false,
                    },
                    Entry::Sep,
                    Entry::Item {
                        command: Command::TableEdit("column-left"),
                        label: tr("在左侧插入列", "Insert Column Left").into(),
                        hint: "",
                        icon: LucideIcon::BetweenVerticalEnd,
                        active: false,
                        danger: false,
                    },
                    Entry::Item {
                        command: Command::TableEdit("column"),
                        label: tr("在右侧插入列", "Insert Column Right").into(),
                        hint: "",
                        icon: LucideIcon::BetweenVerticalStart,
                        active: false,
                        danger: false,
                    },
                    Entry::Item {
                        command: Command::TableEdit("delete-column"),
                        label: if table_selected {
                            tr("删除选中列", "Delete Selected Columns")
                        } else {
                            tr("删除当前列", "Delete Column")
                        }
                        .into(),
                        hint: "",
                        icon: LucideIcon::Trash2,
                        active: false,
                        danger: false,
                    },
                    Entry::Sep,
                    Entry::Item {
                        command: Command::TableEdit("left"),
                        label: tr("列左对齐", "Align Left").into(),
                        hint: "",
                        icon: LucideIcon::AlignLeft,
                        active: false,
                        danger: false,
                    },
                    Entry::Item {
                        command: Command::TableEdit("center"),
                        label: tr("列居中", "Align Center").into(),
                        hint: "",
                        icon: LucideIcon::AlignCenter,
                        active: false,
                        danger: false,
                    },
                    Entry::Item {
                        command: Command::TableEdit("right"),
                        label: tr("列右对齐", "Align Right").into(),
                        hint: "",
                        icon: LucideIcon::AlignRight,
                        active: false,
                        danger: false,
                    },
                    Entry::Item {
                        command: Command::TableEdit("none"),
                        label: tr("恢复默认对齐", "Default Align").into(),
                        hint: "",
                        icon: LucideIcon::RotateCcw,
                        active: false,
                        danger: false,
                    },
                    Entry::Sep,
                    Entry::Item {
                        command: Command::TableEdit("delete"),
                        label: tr("删除整个表格", "Delete Table").into(),
                        hint: "",
                        icon: LucideIcon::Trash2,
                        active: false,
                        danger: true,
                    },
                ];
                entries.push(Entry::Submenu {
                    label: tr("表格操作", "Table Actions").into(),
                    icon: LucideIcon::Table,
                    children: table_children,
                });
            } else {
                entries.push(Entry::Item {
                    command: Command::CodeBlock,
                    label: tr("插入代码块", "Insert Code Block").into(),
                    hint: "Ctrl+Alt+C",
                    icon: LucideIcon::SquareCode,
                    active: false,
                    danger: false,
                });
                entries.push(Entry::Item {
                    command: Command::Table,
                    label: tr("插入表格", "Insert Table").into(),
                    hint: "",
                    icon: LucideIcon::Table,
                    active: false,
                    danger: false,
                });
            }
        }

        push_sep(&mut entries);
        entries.push(Entry::Item {
            command: Command::Find,
            label: tr("查找与替换", "Find & Replace").into(),
            hint: "Ctrl+F",
            icon: LucideIcon::Search,
            active: false,
            danger: false,
        });
        entries.push(Entry::Item {
            command: Command::ToggleMode,
            label: if source_mode {
                tr("返回富文本视图", "Rich Text View")
            } else {
                tr("切换源码视图", "Source View")
            }
            .into(),
            hint: "Ctrl+/",
            icon: if source_mode {
                LucideIcon::FileText
            } else {
                LucideIcon::CodeXml
            },
            active: false,
            danger: false,
        });
        if !source_mode {
            entries.push(Entry::Item {
                command: Command::ToggleCodeNumbers,
                label: tr("代码块行号", "Line Numbers").into(),
                hint: "Ctrl+Shift+N",
                icon: LucideIcon::Hash,
                active: code_line_numbers,
                danger: false,
            });
        }

        let width = Self::MENU_WIDTH.min(viewport.w - 2.0 * Self::EDGE);
        let height = measure_entries_height(&entries);
        if width < 120.0 || viewport.h < 120.0 {
            return None;
        }
        let max_x = (viewport.right() - width - Self::EDGE).max(viewport.x + Self::EDGE);
        let max_y = (viewport.bottom() - height - Self::EDGE).max(viewport.y + Self::EDGE);
        let x = x.clamp(viewport.x + Self::EDGE, max_x);
        let y = y.clamp(viewport.y + Self::EDGE, max_y);
        let area = Rect::new(x, y, width, height);

        let (items, separators, submenu_children) = layout_entries(area, entries);
        let submenu = if submenu_open
            && let Some(children) = submenu_children
            && let Some(trigger) = items.iter().find(|item| item.has_submenu)
        {
            let sub_w = Self::SUBMENU_WIDTH.min(viewport.w - 2.0 * Self::EDGE);
            let sub_h = measure_entries_height(&children);
            let right_x = area.right() + 4.0;
            let sub_x = if right_x + sub_w <= viewport.right() - Self::EDGE {
                right_x
            } else {
                (area.x - sub_w - 4.0).max(viewport.x + Self::EDGE)
            };
            let max_sub_y = (viewport.bottom() - sub_h - Self::EDGE).max(viewport.y + Self::EDGE);
            let sub_y = (trigger.rect.y - Self::GAP).clamp(viewport.y + Self::EDGE, max_sub_y);
            let sub_area = Rect::new(sub_x, sub_y, sub_w, sub_h);
            let (sub_items, sub_seps, _) = layout_entries(sub_area, children);
            Some(Submenu {
                area: sub_area,
                items: sub_items,
                separators: sub_seps,
            })
        } else {
            None
        };

        Some(Self {
            area,
            items,
            separators,
            submenu,
            is_toolbar: false,
        })
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.area.contains(x, y) || self.submenu_contains(x, y)
    }

    pub fn submenu_contains(&self, x: f32, y: f32) -> bool {
        self.submenu
            .as_ref()
            .is_some_and(|sub| sub.area.contains(x, y))
    }

    pub fn hit_at(&self, x: f32, y: f32) -> Option<MenuHit> {
        if let Some(sub) = &self.submenu
            && let Some(idx) = sub.items.iter().position(|item| item.rect.contains(x, y))
        {
            return Some(MenuHit::SubmenuItem(idx));
        }
        self.items
            .iter()
            .position(|item| item.rect.contains(x, y))
            .map(MenuHit::Item)
    }

    pub fn has_submenu_at(&self, x: f32, y: f32) -> bool {
        self.items
            .iter()
            .any(|item| item.has_submenu && item.rect.contains(x, y))
    }

    pub fn is_submenu_trigger(&self, index: usize) -> bool {
        self.items.get(index).is_some_and(|item| item.has_submenu)
    }

    pub fn command_at(&self, index: usize) -> Option<Command> {
        self.items.get(index).and_then(|item| item.command)
    }

    pub fn submenu_command_at(&self, index: usize) -> Option<Command> {
        self.submenu
            .as_ref()
            .and_then(|sub| sub.items.get(index))
            .and_then(|item| item.command)
    }

    pub fn step(&self, index: usize, forward: bool) -> usize {
        let count = self.items.len();
        (index + if forward { 1 } else { count - 1 }) % count
    }

    pub fn step_submenu(&self, index: usize, forward: bool) -> Option<usize> {
        let count = self.submenu.as_ref()?.items.len();
        if count == 0 {
            return None;
        }
        Some((index + if forward { 1 } else { count - 1 }) % count)
    }

    pub fn anim_key(&self) -> (bool, i32, i32) {
        (
            self.is_toolbar,
            (self.area.x * 0.5).round() as i32,
            (self.area.y * 0.5).round() as i32,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        frame: &mut Frame<'_>,
        clip: Rect,
        style: MarkdownStyle,
        interface_style: InterfaceStyle,
        cursor: Option<(f32, f32)>,
        focus: Option<usize>,
        keyboard_focus: bool,
        submenu_focus: Option<usize>,
        anim_t: f32,
    ) {
        let chrome = LumeChrome::for_theme(style.dark, interface_style);
        if self.is_toolbar {
            self.paint_toolbar(frame, clip, chrome, cursor, focus, anim_t);
            return;
        }

        let hovered_main =
            cursor.and_then(|(x, y)| self.items.iter().position(|item| item.rect.contains(x, y)));
        let hovered_sub = self.submenu.as_ref().and_then(|sub| {
            cursor.and_then(|(x, y)| sub.items.iter().position(|item| item.rect.contains(x, y)))
        });
        let active_main = hovered_main.or_else(|| {
            if hovered_sub.is_some() || (self.submenu.is_some() && submenu_focus.is_some()) {
                None
            } else if keyboard_focus {
                focus
            } else {
                None
            }
        });
        let open_parent_idx = self
            .submenu
            .as_ref()
            .and_then(|_| self.items.iter().position(|item| item.has_submenu));

        paint_menu_sheet(
            frame,
            clip,
            chrome,
            self.area,
            &self.items,
            &self.separators,
            active_main,
            open_parent_idx,
            anim_t,
        );

        if let Some(sub) = &self.submenu {
            let active_sub =
                hovered_sub.or_else(|| keyboard_focus.then_some(submenu_focus).flatten());
            paint_menu_sheet(
                frame,
                clip,
                chrome,
                sub.area,
                &sub.items,
                &sub.separators,
                active_sub,
                None,
                1.0,
            );
        }
    }

    fn paint_toolbar(
        &self,
        frame: &mut Frame<'_>,
        clip: Rect,
        chrome: LumeChrome,
        cursor: Option<(f32, f32)>,
        focus: Option<usize>,
        anim_t: f32,
    ) {
        let outer_radius = 9.0;
        let item_radius = 7.0;
        let pivot = (self.area.x + self.area.w * 0.5, self.area.bottom());
        let mut tooltip_item: Option<&MenuItem> = None;

        let _ = paint_animated_popover_sheet(
            frame,
            clip,
            self.area,
            outer_radius,
            chrome.floating_control_glass(),
            pivot,
            6.0,
            anim_t,
            |frame| {
                // Subtle 1px × 16px vertical divider separating format group from Copy.
                for &sep_x in &self.separators {
                    let sep_h = 16.0;
                    let sep_y = self.area.y + (self.area.h - sep_h) * 0.5;
                    frame.rect_clipped(
                        Rect::new(sep_x.round(), sep_y, 1.0, sep_h),
                        chrome.hairline,
                        0.0,
                        clip,
                    );
                }

                for (index, item) in self.items.iter().enumerate() {
                    let rect = item.rect;
                    let hovered = cursor.is_some_and(|(x, y)| rect.contains(x, y));
                    let focused = focus == Some(index);
                    if hovered || focused {
                        tooltip_item = Some(item);
                    }
                    if focused {
                        frame.rect_clipped(rect, chrome.accent, item_radius, clip);
                    } else if item.active {
                        frame.rect_clipped(
                            rect,
                            chrome.accent.alpha(if hovered { 0.22 } else { 0.14 }),
                            item_radius,
                            clip,
                        );
                    } else if hovered {
                        frame.rect_clipped(rect, chrome.hover_strong_bg, item_radius, clip);
                    }

                    let icon_color = if focused {
                        Color::hex(0xffffff)
                    } else if item.active {
                        chrome.selected_ink
                    } else if hovered {
                        chrome.text_primary
                    } else {
                        chrome.text_secondary
                    };

                    if let Some(icon) = item.icon {
                        let icon_size = item.size;
                        let icon_rect = Rect::new(
                            rect.x + (rect.w - icon_size) * 0.5,
                            rect.y + (rect.h - icon_size) * 0.5,
                            icon_size,
                            icon_size,
                        );
                        paint_lucide_icon(frame, icon, icon_rect, icon_color, rect.intersect(clip));
                    }
                }
            },
        );

        // Compact Apple hover/focus tooltip pill above (or below near top edge) the active icon.
        if anim_t >= 0.85
            && let Some(item) = tooltip_item
        {
            let label_size = 11.0;
            let hint_size = 10.5;
            let label_w = frame.measure(FontKind::Ui, label_size, &item.label);
            let hint_w = if item.hint.is_empty() {
                0.0
            } else {
                frame.measure(FontKind::Ui, hint_size, item.hint) + 6.0
            };
            let tip_w = (label_w + hint_w + 14.0).ceil();
            let tip_h = 22.0;
            let btn_cx = item.rect.x + item.rect.w * 0.5;
            let tip_x = (btn_cx - tip_w * 0.5).clamp(
                clip.x + Self::EDGE,
                (clip.right() - tip_w - Self::EDGE).max(clip.x),
            );
            let above_y = self.area.y - tip_h - 6.0;
            let tip_y = if above_y >= clip.y + 4.0 {
                above_y
            } else {
                self.area.bottom() + 6.0
            };
            let tip_rect = Rect::new(tip_x, tip_y, tip_w, tip_h);
            let mut tip_glass = chrome.floating_control_glass();
            tip_glass.blur = 0.0;
            tip_glass.tint = if chrome.dark {
                Color::hex(0x232328)
            } else {
                Color::hex(0xffffff)
            };
            tip_glass.shadow_blur = 10.0;
            tip_glass.shadow_offset = 3.0;
            frame.glass_surface(tip_rect, 6.0, tip_glass, clip);

            let lm = frame.metrics(FontKind::Ui, label_size);
            let tx = tip_rect.x + 7.0;
            frame.text(
                FontKind::Ui,
                label_size,
                tx,
                lm.optical_baseline(tip_rect),
                &item.label,
                chrome.text_primary,
                tip_rect.intersect(clip),
            );
            if !item.hint.is_empty() {
                let hm = frame.metrics(FontKind::Ui, hint_size);
                frame.text(
                    FontKind::Ui,
                    hint_size,
                    tx + label_w + 6.0,
                    hm.optical_baseline(tip_rect),
                    item.hint,
                    chrome.text_muted,
                    tip_rect.intersect(clip),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_menu_sheet(
    frame: &mut Frame<'_>,
    clip: Rect,
    chrome: LumeChrome,
    area: Rect,
    items: &[MenuItem],
    separators: &[f32],
    highlighted: Option<usize>,
    soft_parent: Option<usize>,
    anim_t: f32,
) {
    let outer_radius = 10.0;
    let item_radius = 7.0;
    let _ = paint_animated_popover_sheet(
        frame,
        clip,
        area,
        outer_radius,
        chrome.sheet_glass(),
        (area.x, area.y),
        -5.0,
        anim_t,
        |frame| {
            paint_menu_sheet_items(
                frame,
                clip,
                chrome,
                area,
                items,
                separators,
                highlighted,
                soft_parent,
                item_radius,
            );
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_menu_sheet_items(
    frame: &mut Frame<'_>,
    clip: Rect,
    chrome: LumeChrome,
    area: Rect,
    items: &[MenuItem],
    separators: &[f32],
    highlighted: Option<usize>,
    soft_parent: Option<usize>,
    item_radius: f32,
) {
    for &sep_y in separators {
        let sep_rect = Rect::new(area.x + 13.0, sep_y, (area.w - 26.0).max(0.0), 1.0);
        frame.rect_clipped(sep_rect, chrome.hairline, 0.0, clip);
    }

    for (index, item) in items.iter().enumerate() {
        let rect = item.rect;
        let is_highlighted = highlighted == Some(index);
        let is_soft_parent = !is_highlighted && soft_parent == Some(index);
        if is_highlighted {
            let fill = if item.danger {
                chrome.danger
            } else {
                chrome.accent
            };
            frame.rect_clipped(rect, fill, item_radius, clip);
        } else if is_soft_parent {
            frame.rect_clipped(rect, chrome.hover_strong_bg, item_radius, clip);
        }

        let item_clip = rect.intersect(clip);
        let icon_color = if is_highlighted {
            Color::hex(0xffffff)
        } else if item.danger {
            chrome.danger
        } else if item.active {
            chrome.accent
        } else {
            chrome.text_secondary
        };
        let label_color = if is_highlighted {
            Color::hex(0xffffff)
        } else if item.danger {
            chrome.danger
        } else {
            chrome.text_primary
        };
        let hint_color = if is_highlighted {
            Color::rgba(1.0, 1.0, 1.0, 0.80)
        } else {
            chrome.text_muted
        };
        let check_color = if is_highlighted {
            Color::hex(0xffffff)
        } else {
            chrome.accent
        };

        if let Some(icon) = item.icon {
            let icon_size = 14.0;
            let icon_rect = Rect::new(
                rect.x + 9.0,
                rect.y + (rect.h - icon_size) * 0.5,
                icon_size,
                icon_size,
            );
            paint_lucide_icon(frame, icon, icon_rect, icon_color, item_clip);
        }

        let label_x = rect.x + 30.0;
        let metrics = frame.metrics(FontKind::Ui, item.size);
        let baseline = metrics.optical_baseline(rect);
        frame.text(
            FontKind::Ui,
            item.size,
            label_x,
            baseline,
            &item.label,
            label_color,
            item_clip,
        );

        let mut right_edge = rect.right() - 9.0;
        if item.has_submenu {
            let chev = 13.0;
            let chev_rect = Rect::new(
                right_edge - chev,
                rect.y + (rect.h - chev) * 0.5,
                chev,
                chev,
            );
            paint_lucide_icon(
                frame,
                LucideIcon::ChevronRight,
                chev_rect,
                hint_color,
                item_clip,
            );
        } else {
            if !item.hint.is_empty() {
                let hint_size = 11.0;
                let hint_w = frame.measure(FontKind::Ui, hint_size, item.hint);
                let hint_metrics = frame.metrics(FontKind::Ui, hint_size);
                frame.text(
                    FontKind::Ui,
                    hint_size,
                    right_edge - hint_w,
                    hint_metrics.optical_baseline(rect),
                    item.hint,
                    hint_color,
                    item_clip,
                );
                right_edge -= hint_w + 6.0;
            }
            if item.active {
                let chk = 13.0;
                let chk_rect = Rect::new(right_edge - chk, rect.y + (rect.h - chk) * 0.5, chk, chk);
                paint_lucide_icon(frame, LucideIcon::Check, chk_rect, check_color, item_clip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_menu_renders_formatting_as_vertical_full_width_rows_with_separators() {
        let viewport = Rect::new(0.0, 40.0, 1280.0, 732.0);
        let popup = Popup::context(
            320.0,
            180.0,
            viewport,
            true,
            ActiveFormats {
                bold: true,
                ..ActiveFormats::default()
            },
            false,
            false,
            true,
            false,
            false,
            false,
            None,
            true,
            false,
        )
        .expect("context menu builds");

        let format_cmds = [
            Command::Format(InlineFormat::Bold),
            Command::Format(InlineFormat::Italic),
            Command::Format(InlineFormat::Strike),
            Command::Format(InlineFormat::Highlight),
            Command::Format(InlineFormat::Code),
            Command::Link,
        ];
        let mut prev_y = None;
        for cmd in format_cmds {
            let item = popup
                .items
                .iter()
                .find(|item| item.command == Some(cmd))
                .unwrap_or_else(|| panic!("missing formatting command {cmd:?}"));
            assert!(
                !popup.is_toolbar,
                "context menu formatting item {cmd:?} must be left-aligned vertical row"
            );
            assert!(
                (item.rect.w - (popup.area.w - Popup::GAP * 2.0)).abs() < 0.01,
                "context menu formatting item {cmd:?} must span full menu row width"
            );
            assert!(
                item.icon.is_some(),
                "formatting item {cmd:?} must carry a Lucide icon"
            );
            assert!(
                !item.hint.is_empty(),
                "formatting item {cmd:?} must carry a shortcut hint"
            );
            if let Some(py) = prev_y {
                assert!(
                    item.rect.y >= py + Popup::MENU_ROW - 0.01,
                    "formatting items must stack vertically, not share a cramped row"
                );
            }
            prev_y = Some(item.rect.y);
        }
        assert!(
            popup.separators.len() >= 3,
            "context menu must separate clipboard, formatting, insert, and view groups"
        );
    }

    #[test]
    fn table_context_menu_expands_submenu_and_fits_standard_viewport() {
        let viewport = Rect::new(0.0, 40.0, 920.0, 652.0);
        let popup = Popup::context(
            320.0,
            240.0,
            viewport,
            true,
            ActiveFormats::default(),
            true,
            true,
            true,
            false,
            false,
            false,
            None,
            false,
            true,
        )
        .expect("table context menu fits 920x720 window");

        assert!(popup.area.h < viewport.h - 20.0);
        let trigger_idx = popup
            .items
            .iter()
            .position(|item| item.has_submenu)
            .expect("table submenu trigger present");
        assert!(popup.is_submenu_trigger(trigger_idx));

        let sub = popup.submenu.as_ref().expect("table submenu expanded");
        assert!(sub.area.x >= popup.area.right());
        for op in [
            "row-above",
            "row",
            "column-left",
            "column",
            "left",
            "center",
            "right",
            "none",
            "delete",
        ] {
            assert!(
                sub.items
                    .iter()
                    .any(|item| item.command == Some(Command::TableEdit(op))),
                "missing table submenu command {op}"
            );
        }
    }

    #[test]
    fn image_context_menu_keeps_center_image_as_second_item_for_keyboard_flow() {
        let viewport = Rect::new(0.0, 40.0, 920.0, 652.0);
        let popup = Popup::context(
            200.0,
            160.0,
            viewport,
            false,
            ActiveFormats::default(),
            false,
            false,
            false,
            false,
            true,
            false,
            None,
            false,
            false,
        )
        .expect("image context menu builds");

        assert_eq!(popup.command_at(0), Some(Command::EditImage));
        assert_eq!(popup.command_at(1), Some(Command::AlignImageCenter));
    }

    #[test]
    fn selection_toolbar_is_compact_lucide_icon_bar_with_copy_separator() {
        let viewport = Rect::new(0.0, 40.0, 920.0, 652.0);
        let anchor = Rect::new(220.0, 180.0, 120.0, 22.0);
        let toolbar = Popup::toolbar(
            anchor,
            viewport,
            ActiveFormats {
                bold: true,
                ..ActiveFormats::default()
            },
        )
        .expect("selection toolbar builds");

        assert!(toolbar.area.w <= 225.0 && toolbar.area.h <= 36.0);
        assert_eq!(toolbar.items.len(), 7);
        assert_eq!(toolbar.separators.len(), 1);
        assert!(toolbar.items.iter().all(|item| item.icon.is_some()));
        assert!(toolbar.items[0].active);
        assert_eq!(toolbar.command_at(6), Some(Command::Copy));
    }
}
