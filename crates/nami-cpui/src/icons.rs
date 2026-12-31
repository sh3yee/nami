//! Official Lucide vector icons powered by [`lucide_icons`] and rasterized via
//! [`lume_render::Frame::icon_glyph`].
//!
//! Uses the official `lucide.ttf` TrueType outline font bundled by `lucide-icons` (v1.96,
//! 1,600+ vector icons, zero transitive dependencies), matching the exact Lucide icon set
//! used by Lume's `WebView` desktop edition. Glyphs are rasterized at physical `HiDPI` resolution
//! with `swash` and cached per `(codepoint, physical_size, theme_polarity)` inside
//! `lume-render`.

use lume_render::{Color, Frame, Rect};

pub use lucide_icons::Icon as LucideIcon;

use crate::{Node, custom};

/// Built-in semantic Lucide icons used across Lume's native desktop shell, plus
/// [`Icon::Custom`] for addressing any of the 1,600+ icons in the full Lucide catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    /// Window minimize dash (`minus`).
    Minimize,
    /// Window maximize square (`square`).
    Maximize,
    /// Window restore overlapping squares (`copy`).
    Restore,
    /// Window / tab close cross (`x`).
    Close,
    /// Plus symbol (`plus`).
    Plus,
    /// Left sidebar panel toggle (`panel-left`).
    PanelLeft,
    /// Right inspector panel toggle (`panel-right`).
    PanelRight,
    /// Horizontal ellipsis (`ellipsis`, `···`).
    MoreHorizontal,
    /// Document page with lines (`file-text`).
    FileText,
    /// Code file (`file-code`).
    FileCode,
    /// Create new file (`file-plus`).
    FilePlus,
    /// Closed folder (`folder`).
    Folder,
    /// Open folder (`folder-open`).
    FolderOpen,
    /// Left disclosure / scroll chevron (`chevron-left`).
    ChevronLeft,
    /// Collapsed disclosure chevron (`chevron-right`).
    ChevronRight,
    /// Expanded disclosure chevron (`chevron-down`).
    ChevronDown,
    /// Magnifying glass (`search`).
    Search,
    /// Copy to clipboard (`copy`).
    Copy,
    /// Checkmark (`check`).
    Check,
    /// Settings sliders (`sliders-horizontal`).
    Sliders,
    /// Appearance palette (`palette`).
    Palette,
    /// Typography glyph (`type`).
    Type,
    /// Markdown braces (`braces`).
    Braces,
    /// Code brackets (`code-xml`).
    Code2,
    /// Image frame (`image`).
    Image,
    /// Git branch (`git-branch`).
    GitBranch,
    /// Keyboard shortcuts (`keyboard`).
    Keyboard,
    /// Info circle (`info`).
    Info,
    /// Sun (`sun`, Light theme).
    Sun,
    /// Moon (`moon`, Dark theme).
    Moon,
    /// Focus eye (`eye`).
    Eye,
    /// Export share arrow (`share`).
    Export,
    /// Refresh circular arrows (`refresh-cw`).
    Refresh,
    /// Plugin blocks (`blocks`).
    Blocks,
    /// Any official Lucide icon codepoint resolved via [`Icon::from_lucide`] or
    /// [`Icon::from_lucide_name`].
    Custom(char),
}

impl Icon {
    /// Wraps any official [`LucideIcon`] from the full Lucide v1.96 catalog.
    pub fn from_lucide(icon: LucideIcon) -> Self {
        Self::Custom(char::from(icon))
    }

    /// Parses any official Lucide kebab-case icon slug (e.g. `"git-branch"`, `"sparkles"`,
    /// `"terminal"`, `"refresh-cw"`) from the full Lucide catalog.
    pub fn from_lucide_name(name: &str) -> Option<Self> {
        let normalized = name.trim().to_ascii_lowercase();
        LucideIcon::try_from(normalized.as_str())
            .ok()
            .map(Self::from_lucide)
    }

    /// Returns the underlying official [`LucideIcon`] when this icon maps to a known Lucide glyph.
    pub fn to_lucide(self) -> Option<LucideIcon> {
        match self {
            Self::Custom(ch) => LucideIcon::try_from(ch).ok(),
            other => Some(Self::built_in_lucide(other)),
        }
    }

    /// Returns the Unicode codepoint of this icon inside `lucide.ttf`.
    pub fn unicode(self) -> char {
        match self {
            Self::Custom(ch) => ch,
            other => char::from(Self::built_in_lucide(other)),
        }
    }

    fn built_in_lucide(self) -> LucideIcon {
        match self {
            Self::Minimize => LucideIcon::Minus,
            Self::Maximize => LucideIcon::Square,
            Self::Restore => LucideIcon::Copy,
            Self::Close => LucideIcon::X,
            Self::Plus => LucideIcon::Plus,
            Self::PanelLeft => LucideIcon::PanelLeft,
            Self::PanelRight => LucideIcon::PanelRight,
            Self::MoreHorizontal => LucideIcon::Ellipsis,
            Self::FileText => LucideIcon::FileText,
            Self::FileCode => LucideIcon::FileCode,
            Self::FilePlus => LucideIcon::FilePlus,
            Self::Folder => LucideIcon::Folder,
            Self::FolderOpen => LucideIcon::FolderOpen,
            Self::ChevronLeft => LucideIcon::ChevronLeft,
            Self::ChevronRight => LucideIcon::ChevronRight,
            Self::ChevronDown => LucideIcon::ChevronDown,
            Self::Search => LucideIcon::Search,
            Self::Copy => LucideIcon::Copy,
            Self::Check => LucideIcon::Check,
            Self::Sliders => LucideIcon::SlidersHorizontal,
            Self::Palette => LucideIcon::Palette,
            Self::Type => LucideIcon::Type,
            Self::Braces => LucideIcon::Braces,
            Self::Code2 => LucideIcon::CodeXml,
            Self::Image => LucideIcon::Image,
            Self::GitBranch => LucideIcon::GitBranch,
            Self::Keyboard => LucideIcon::Keyboard,
            Self::Info => LucideIcon::Info,
            Self::Sun => LucideIcon::Sun,
            Self::Moon => LucideIcon::Moon,
            Self::Eye => LucideIcon::Eye,
            Self::Export => LucideIcon::Share,
            Self::Refresh => LucideIcon::RefreshCw,
            Self::Blocks | Self::Custom(_) => LucideIcon::Blocks,
        }
    }
}

/// Paints `icon` centered cleanly inside `rect` using the official cached Lucide vector font.
///
/// `_stroke_width` is retained for call-site compatibility; Lucide font glyphs carry Lucide's
/// canonical uniform 2px-on-24px stroke geometry.
pub fn paint_icon(
    frame: &mut Frame<'_>,
    icon: Icon,
    rect: Rect,
    _stroke_width: f32,
    color: Color,
    clip: Rect,
) {
    frame.icon_glyph(
        lucide_icons::LUCIDE_FONT_BYTES,
        icon.unicode(),
        rect,
        color,
        clip,
    );
}

/// Paints any official [`LucideIcon`] directly centered inside `rect`.
pub fn paint_lucide_icon(
    frame: &mut Frame<'_>,
    icon: LucideIcon,
    rect: Rect,
    color: Color,
    clip: Rect,
) {
    frame.icon_glyph(
        lucide_icons::LUCIDE_FONT_BYTES,
        char::from(icon),
        rect,
        color,
        clip,
    );
}

/// Builds a fixed-size declarative [`Node`] that renders `icon`.
pub fn icon_node<'a, A>(icon: Icon, size: f32, stroke_width: f32, color: Color) -> Node<'a, A> {
    custom((size, size), move |frame, rect, clip| {
        paint_icon(frame, icon, rect, stroke_width, color, clip);
    })
}

/// Builds a fixed-size declarative [`Node`] that renders any official [`LucideIcon`].
pub fn lucide_icon_node<'a, A>(icon: LucideIcon, size: f32, color: Color) -> Node<'a, A> {
    custom((size, size), move |frame, rect, clip| {
        paint_lucide_icon(frame, icon, rect, color, clip);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lume_render::Renderer;

    fn ink_bounds(image: &lume_render::Image) -> Option<(u32, u32, u32, u32)> {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..image.height {
            for x in 0..image.width {
                let c = image.pixels[(y * image.width + x) as usize];
                if (c & 0x00ff_ffff) != 0 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        (min_x <= max_x).then_some((min_x, min_y, max_x, max_y))
    }

    #[test]
    fn all_icons_render_centered_visible_pixels_offscreen() {
        let icons = [
            Icon::Minimize,
            Icon::Maximize,
            Icon::Restore,
            Icon::Close,
            Icon::Plus,
            Icon::PanelLeft,
            Icon::PanelRight,
            Icon::MoreHorizontal,
            Icon::FileText,
            Icon::FileCode,
            Icon::FilePlus,
            Icon::Folder,
            Icon::FolderOpen,
            Icon::ChevronLeft,
            Icon::ChevronRight,
            Icon::ChevronDown,
            Icon::Search,
            Icon::Copy,
            Icon::Check,
            Icon::Sliders,
            Icon::Palette,
            Icon::Type,
            Icon::Braces,
            Icon::Code2,
            Icon::Image,
            Icon::GitBranch,
            Icon::Keyboard,
            Icon::Info,
            Icon::Sun,
            Icon::Moon,
            Icon::Eye,
            Icon::Export,
            Icon::Refresh,
            Icon::Blocks,
        ];
        let mut renderer =
            Renderer::offscreen(32.0, 32.0, 2.0, Color::hex(0x000000), None, None).unwrap();
        for icon in icons {
            renderer.draw(|frame| {
                paint_icon(
                    frame,
                    icon,
                    Rect::new(4.0, 4.0, 24.0, 24.0),
                    1.6,
                    Color::hex(0xffffff),
                    frame.bounds(),
                );
            });
            let img = renderer.image().unwrap();
            let bounds =
                ink_bounds(img).unwrap_or_else(|| panic!("icon {icon:?} produced no visible ink"));
            // Target rect is [4..28] logical = [8..56] physical (center at 32, 32).
            let (min_x, min_y, max_x, max_y) = bounds;
            assert!(
                min_x >= 6 && max_x <= 58 && min_y >= 6 && max_y <= 58,
                "icon {icon:?} ink bounds {bounds:?} drifted outside target rect [8..56]"
            );
            let cx = (min_x + max_x) as f32 * 0.5;
            let cy = (min_y + max_y) as f32 * 0.5;
            assert!(
                (cx - 32.0).abs() <= 6.0 && (cy - 32.0).abs() <= 6.0,
                "icon {icon:?} ink center ({cx:.1}, {cy:.1}) is off-center from (32, 32)"
            );
        }
    }

    #[test]
    fn resolves_arbitrary_lucide_catalog_names() {
        let mut renderer =
            Renderer::offscreen(32.0, 32.0, 2.0, Color::hex(0x000000), None, None).unwrap();
        for slug in [
            "git-commit-horizontal",
            "sparkles",
            "terminal",
            "refresh-cw",
            "file-diff",
        ] {
            let icon = Icon::from_lucide_name(slug)
                .unwrap_or_else(|| panic!("expected Lucide slug {slug:?} to resolve"));
            assert!(icon.to_lucide().is_some());
            renderer.draw(|frame| {
                paint_icon(
                    frame,
                    icon,
                    Rect::new(4.0, 4.0, 24.0, 24.0),
                    1.6,
                    Color::hex(0xffffff),
                    frame.bounds(),
                );
            });
            let img = renderer.image().unwrap();
            assert!(
                ink_bounds(img).is_some(),
                "Lucide slug {slug:?} produced no visible pixels"
            );
        }
        assert_eq!(Icon::from_lucide_name("not-a-real-lucide-icon-xyz"), None);
    }
}
