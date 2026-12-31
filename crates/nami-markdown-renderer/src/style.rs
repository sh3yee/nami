//! Lume writing-surface presets for the native layout and rasterizer.

use lume_plugin::SyntaxPalette;
use lume_render::{Color, GlassSpec};
use lume_syntax::TokenKind;
use lume_theme::{CodeStyle, DocColors, LinkUnderline, QuoteStyle, TypesetStyle};
use lume_typeset::Colors;

/// Visual shell surface style, orthogonal to Light/Dark theme polarity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InterfaceStyle {
    /// Clean opaque neutral Apple surfaces with subtle elevation and hairline borders.
    Standard,
    /// macOS Tahoe / Lume Liquid Glass with translucent frosted overlays, floating islands, and specular rims.
    #[default]
    LiquidGlass,
}

/// Complete desktop shell design tokens matching Lume's `tokens.css` and `liquid-glass.css`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LumeChrome {
    /// Whether dark polarity is active.
    pub dark: bool,
    /// Active interface style (`Standard` or `LiquidGlass`).
    pub interface_style: InterfaceStyle,
    /// Neutral window shell background (`#f2f2f5` light / `#141416` dark).
    pub shell_bg: Color,
    /// Full-bleed writing paper surface (`#ffffff` light / `#1c1c1e` dark).
    pub paper_bg: Color,
    /// Side panel / island background (`#f5f5f7` light / `#232326` dark).
    pub side_bg: Color,
    /// Primary text ink (`#1d1d1f` light / `#ededf0` dark).
    pub text_primary: Color,
    /// Secondary text ink (`#515155` light / `#b5b5bc` dark).
    pub text_secondary: Color,
    /// Tertiary / glass muted ink (`#636366` light / `#a1a1a6` dark).
    pub text_muted: Color,
    /// Apple system blue accent (`#007aff` light / `#0a84ff` dark).
    pub accent: Color,
    /// Hover variant of the system accent (`#006ae0` light / `#2191ff` dark).
    pub accent_hover: Color,
    /// Selected item text ink (`#0066d6` light / `#84c2ff` dark).
    pub selected_ink: Color,
    /// Selected item translucent tint (`rgb(0 122 255 / 12%)` light / `rgb(10 132 255 / 22%)` dark).
    pub selection_bg: Color,
    /// Selected item subtle inner ring.
    pub selection_ring: Color,
    /// Subtle hover fill (`rgb(0 0 0 / 4.8%)` light / `rgb(255 255 255 / 8%)` dark).
    pub hover_bg: Color,
    /// Stronger hover fill.
    pub hover_strong_bg: Color,
    /// Hairline divider color (`rgb(0 0 0 / 7.5%)` light / `rgb(255 255 255 / 10%)` dark).
    pub hairline: Color,
    /// Subtler divider color.
    pub hairline_subtle: Color,
    /// Destructive / window-close hover red (`#e5484d`).
    pub danger: Color,
}

impl LumeChrome {
    /// Returns the exact Lume design token set for `(dark, interface_style)`.
    pub const fn for_theme(dark: bool, interface_style: InterfaceStyle) -> Self {
        if dark {
            Self {
                dark: true,
                interface_style,
                shell_bg: Color::hex(0x141416),
                paper_bg: Color::hex(0x1c1c1e),
                side_bg: Color::hex(0x232326),
                text_primary: Color::hex(0xededf0),
                text_secondary: Color::hex(0xb5b5bc),
                text_muted: Color::hex(0xa1a1a6),
                accent: Color::hex(0x0a84ff),
                accent_hover: Color::hex(0x2191ff),
                selected_ink: Color::hex(0x84c2ff),
                selection_bg: Color::rgba(10.0 / 255.0, 132.0 / 255.0, 1.0, 0.22),
                selection_ring: Color::rgba(122.0 / 255.0, 190.0 / 255.0, 1.0, 0.16),
                hover_bg: Color::rgba(1.0, 1.0, 1.0, 0.08),
                hover_strong_bg: Color::rgba(1.0, 1.0, 1.0, 0.12),
                hairline: Color::rgba(1.0, 1.0, 1.0, 0.10),
                hairline_subtle: Color::rgba(1.0, 1.0, 1.0, 0.07),
                danger: Color::hex(0xe5484d),
            }
        } else {
            Self {
                dark: false,
                interface_style,
                shell_bg: Color::hex(0xf2f2f5),
                paper_bg: Color::hex(0xffffff),
                side_bg: Color::hex(0xf5f5f7),
                text_primary: Color::hex(0x1d1d1f),
                text_secondary: Color::hex(0x515155),
                text_muted: Color::hex(0x636366),
                accent: Color::hex(0x007aff),
                accent_hover: Color::hex(0x006ae0),
                selected_ink: Color::hex(0x0066d6),
                selection_bg: Color::rgba(0.0, 122.0 / 255.0, 1.0, 0.12),
                selection_ring: Color::rgba(0.0, 122.0 / 255.0, 1.0, 0.14),
                hover_bg: Color::rgba(0.0, 0.0, 0.0, 0.048),
                hover_strong_bg: Color::rgba(0.0, 0.0, 0.0, 0.08),
                hairline: Color::rgba(0.0, 0.0, 0.0, 0.075),
                hairline_subtle: Color::rgba(0.0, 0.0, 0.0, 0.05),
                danger: Color::hex(0xe5484d),
            }
        }
    }

    /// Surface material for floating 10px side islands (`SideBar` / `DocumentInspector`).
    pub const fn island_glass(self) -> GlassSpec {
        match self.interface_style {
            InterfaceStyle::LiquidGlass => GlassSpec::island(self.dark),
            InterfaceStyle::Standard => GlassSpec::standard(self.dark, self.side_bg, self.hairline),
        }
    }

    /// Surface material for frosted overlay sheets (menus, Spotlight palette, dialogs).
    pub const fn sheet_glass(self) -> GlassSpec {
        match self.interface_style {
            InterfaceStyle::LiquidGlass => GlassSpec::sheet(self.dark),
            InterfaceStyle::Standard => GlassSpec::standard(
                self.dark,
                if self.dark {
                    Color::hex(0x252529)
                } else {
                    Color::hex(0xffffff)
                },
                self.hairline,
            ),
        }
    }

    /// Surface material for modal sheets sitting over an already-blurred full-window frosted scrim.
    ///
    /// Keeps Liquid Glass elevation shadow, hairline border, and top specular rim while using a
    /// solid elevated frosted fill so zero unblurred background text bleeds through or ghosts
    /// during spring zoom/slide animations.
    pub const fn modal_sheet_glass(self) -> GlassSpec {
        let mut spec = self.sheet_glass();
        if matches!(self.interface_style, InterfaceStyle::LiquidGlass) {
            spec.blur = 0.0;
            spec.tint = if self.dark {
                Color::hex(0x202024)
            } else {
                Color::hex(0xf6f6f9)
            };
        }
        spec
    }

    /// Surface material for elevated capsule controls (active tab pill, segmented thumb).
    pub const fn control_glass(self) -> GlassSpec {
        match self.interface_style {
            InterfaceStyle::LiquidGlass => GlassSpec::control(self.dark),
            InterfaceStyle::Standard => GlassSpec::standard(
                self.dark,
                if self.dark {
                    Color::hex(0x2e2e33)
                } else {
                    Color::hex(0xffffff)
                },
                self.hairline,
            ),
        }
    }

    /// Surface material for compact pills floating over live document content (toolbar, find bar).
    pub const fn floating_control_glass(self) -> GlassSpec {
        match self.interface_style {
            InterfaceStyle::LiquidGlass => GlassSpec::floating_control(self.dark),
            InterfaceStyle::Standard => GlassSpec::standard(
                self.dark,
                if self.dark {
                    Color::hex(0x252529)
                } else {
                    Color::hex(0xffffff)
                },
                self.hairline,
            ),
        }
    }
}

/// Colors and typography supplied by the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkdownStyle {
    /// Text and element geometry.
    pub typography: TypesetStyle,
    /// Body text color.
    pub foreground: Color,
    /// Writing canvas color.
    pub background: Color,
    /// Secondary text color.
    pub muted: Color,
    /// Accent for links, bullets and checked tasks.
    pub accent: Color,
    /// Selects dark-theme variations for block colors.
    pub dark: bool,
    /// Keeps Markdown fenced code blocks and exports dark even when `dark` is `false`.
    pub dark_code_blocks: bool,
    /// Padding on the sides and ends of the document, in logical pixels.
    pub padding: f32,
    /// Optional external syntax color palette supplied by an active theme plugin (follows app polarity).
    pub syntax_palette: Option<SyntaxPalette>,
    /// Optional dark-polarity syntax palette used for Markdown fenced code blocks when `dark_code_blocks` is active in light mode.
    pub code_block_syntax_palette: Option<SyntaxPalette>,
}

impl Default for MarkdownStyle {
    fn default() -> Self {
        Self::lume_light()
    }
}

impl MarkdownStyle {
    /// Default writing size shared by the editor, zoom controls and preferences.
    pub const BODY_SIZE: f32 = 15.0;

    /// Apply Lume's writing size while keeping fixed UI spacing in logical pixels.
    #[must_use]
    pub fn with_writing_size(mut self, size: f32) -> Self {
        self.typography = lume_typography(size.clamp(8.0, 72.0));
        self
    }

    /// Applies Lume's writing size, line height, and content column width cleanly.
    #[must_use]
    pub fn with_writing_layout(mut self, size: f32, line_height: f32, content_width: u16) -> Self {
        let mut t = lume_typography(size.clamp(8.0, 72.0));
        t.line_height = line_height.clamp(1.2, 2.4);
        t.content_width = Some(content_width.clamp(540, 1200));
        self.typography = t;
        self
    }

    /// Applies an optional external syntax palette provided by a theme plugin.
    #[must_use]
    pub fn with_syntax_palette(mut self, palette: Option<SyntaxPalette>) -> Self {
        self.syntax_palette = palette;
        self
    }

    /// Configures whether Markdown fenced code blocks & exports remain dark in light mode,
    /// along with an optional dark-polarity plugin palette for those code cards.
    #[must_use]
    pub fn with_dark_code_blocks(
        mut self,
        dark_code_blocks: bool,
        dark_palette: Option<SyntaxPalette>,
    ) -> Self {
        self.dark_code_blocks = dark_code_blocks;
        self.code_block_syntax_palette = dark_palette;
        self
    }

    /// Returns `true` when Markdown fenced code cards & exports should use dark surface styling.
    pub const fn fenced_code_dark(self) -> bool {
        self.dark || self.dark_code_blocks
    }

    /// Returns the background color of the fenced code block header bar.
    pub fn fenced_code_header_bg(self) -> Color {
        let fenced_dark = self.fenced_code_dark();
        let code_palette = if !self.dark && self.dark_code_blocks {
            self.code_block_syntax_palette.or(self.syntax_palette)
        } else {
            self.syntax_palette
        };
        let fallback = if fenced_dark { 0x15161a } else { 0xf0f0f3 };
        code_palette
            .and_then(|p| p.header_bg)
            .unwrap_or_else(|| Color::hex(fallback))
    }

    /// The standard light Lume writing surface.
    pub fn lume_light() -> Self {
        Self {
            typography: lume_typography(Self::BODY_SIZE),
            foreground: Color::hex(0x1d1d1f),
            background: Color::hex(0xffffff),
            muted: Color::hex(0x515155),
            accent: Color::hex(0x007aff),
            dark: false,
            dark_code_blocks: false,
            padding: 24.0,
            syntax_palette: None,
            code_block_syntax_palette: None,
        }
    }

    /// The standard dark Lume writing surface.
    pub fn lume_dark() -> Self {
        Self {
            typography: lume_typography(Self::BODY_SIZE),
            foreground: Color::hex(0xededf0),
            background: Color::hex(0x1c1c1e),
            muted: Color::hex(0xb5b5bc),
            accent: Color::hex(0x75b4ff),
            dark: true,
            dark_code_blocks: false,
            padding: 24.0,
            syntax_palette: None,
            code_block_syntax_palette: None,
        }
    }

    pub(crate) fn colors(self) -> Colors {
        let (border, strong_border, grid, inline_code_border, inline_code, table_head) =
            if self.dark {
                (0.10, 0.22, 0.056, 0.09, 0x272729, 0x232428)
            } else {
                (0.10, 0.18, 0.052, 0.08, 0xf3f3f6, 0xf3f3f5)
            };
        let fenced_dark = self.fenced_code_dark();
        let code_palette = if !self.dark && self.dark_code_blocks {
            self.code_block_syntax_palette.or(self.syntax_palette)
        } else {
            self.syntax_palette
        };
        let (code_border_alpha, code_bg_hex, code_head_hex) = if fenced_dark {
            (0.09, 0x1b1c20, 0x15161a)
        } else {
            (0.08, 0xf7f7f9, 0xf0f0f3)
        };
        let edge = Color::hex(if self.dark { 0xffffff } else { 0x000000 });
        let code_edge = Color::hex(if fenced_dark { 0xffffff } else { 0x000000 });
        let elements = DocColors {
            headings: [Some(self.foreground); 6],
            mark_bg: Some(Color::hex(0xf5ca45).alpha(0.4)),
            alerts: [0x2b7fd4, 0x2e8b57, 0xab7df8, 0xbf8700, 0xd44343]
                .map(|rgb| Some(Color::hex(rgb).readable(self.background, 4.5))),
            quote_bg: Some(self.muted.alpha(0.04)),
            quote_bar: Some(edge.alpha(strong_border)),
            quote_text: Some(self.muted),
            inline_code_bg: Some(Color::hex(inline_code)),
            inline_code_border: Some(edge.alpha(inline_code_border)),
            code_bg: Some(
                code_palette
                    .and_then(|p| p.block_bg)
                    .unwrap_or_else(|| Color::hex(code_bg_hex)),
            ),
            code_header: Some(
                code_palette
                    .and_then(|p| p.header_bg)
                    .unwrap_or_else(|| Color::hex(code_head_hex)),
            ),
            code_border: Some(code_edge.alpha(code_border_alpha)),
            code_text: Some(fenced_code_color(self, TokenKind::Text)),
            table_head: Some(Color::hex(table_head)),
            table_head_text: Some(self.muted),
            table_stripe: Some(Color::hex(0).alpha(0.0)),
            table_border: Some(edge.alpha(border)),
            table_line: Some(edge.alpha(grid)),
            list_marker: Some(self.accent),
            hr: Some(edge.alpha(if self.dark { 0.07 } else { 0.065 })),
            link: Some(self.accent.readable(self.background, 4.5)),
            ..DocColors::default()
        };
        Colors::new(self.foreground, self.muted, self.accent, self.dark).with_elements(elements)
    }
}

fn lume_typography(size: f32) -> TypesetStyle {
    let mut style = TypesetStyle {
        font_size: Some(size),
        line_height: 1.65,
        paragraph_gap: 12.0 / size,
        content_width: Some(772),
        quote: QuoteStyle::Tinted,
        quote_italic: true,
        center_standalone_images: true,
        block_margins: Some((8.0 / size, 16.0 / size, 20.0 / size)),
        quote_bar_width: Some(3.0),
        quote_indent: Some(size + 3.0),
        quote_radius: 4.0,
        quote_padding: Some((size, size * 0.625)),
        inline_code_scale: 0.875,
        inline_code_radius: 4.0,
        code: CodeStyle::Outline,
        code_scale: 0.875,
        code_line_height: 1.6,
        code_radius: 12.0,
        table_scale: 0.875,
        table_radius: 12.0,
        table_padding: Some((20.0, 10.0)),
        table_ui_header: true,
        list_indent: Some((20.0 / size).max(1.33)),
        list_gap: Some(2.0 / size),
        hr_height: 1.0,
        hr_margin: Some(20.0 / size),
        link_underline: LinkUnderline::None,
        strong_weight: Some(700),
        ..TypesetStyle::default()
    };
    let headings = [
        (2.0, 700, 1.20, 24.0, 16.0),
        (1.5, 600, 1.30, 24.0, 8.0),
        (1.3, 600, 1.35, 20.0, 8.0),
        (1.0, 600, 1.65, 16.0, 4.0),
        (1.0, 600, 1.65, 16.0, 4.0),
        (1.0, 600, 1.65, 16.0, 4.0),
    ];
    for (heading, (scale, weight, line_height, top, bottom)) in
        style.headings.iter_mut().zip(headings)
    {
        heading.scale = scale;
        heading.weight = Some(weight);
        heading.line_height = line_height;
        heading.margin_top = Some(top / size);
        heading.margin_bottom = Some(bottom / size);
    }
    for (heading, tracking) in style.headings.iter_mut().zip([-0.035, -0.025, -0.02]) {
        heading.tracking = tracking;
    }
    style
}

fn palette_color(palette: Option<SyntaxPalette>, dark: bool, token: TokenKind) -> Color {
    if let Some(p) = palette {
        return match token {
            TokenKind::Keyword | TokenKind::Strong => p.keyword,
            TokenKind::String | TokenKind::Inserted => p.string,
            TokenKind::Number | TokenKind::Builtin => p.number,
            TokenKind::Type | TokenKind::Attribute | TokenKind::Warning => p.type_name,
            TokenKind::Function | TokenKind::Heading | TokenKind::Link => p.function,
            TokenKind::Comment => p.comment,
            TokenKind::Tag | TokenKind::Property | TokenKind::Variable | TokenKind::Deleted => {
                p.variable
            }
            TokenKind::Escape | TokenKind::Decorator | TokenKind::Emphasis => p.operator,
            TokenKind::Text => p.text,
        };
    }
    let (light, night) = match token {
        TokenKind::Keyword | TokenKind::Strong => (0xa626a4, 0xc678dd),
        TokenKind::String | TokenKind::Inserted => (0x50a14f, 0x98c379),
        TokenKind::Number | TokenKind::Builtin => (0x986801, 0xd19a66),
        TokenKind::Type | TokenKind::Attribute | TokenKind::Warning => (0xc18401, 0xe5c07b),
        TokenKind::Function | TokenKind::Heading | TokenKind::Link => (0x4078f2, 0x61afef),
        TokenKind::Comment => (0x63666f, 0x8c909b),
        TokenKind::Tag | TokenKind::Property | TokenKind::Variable | TokenKind::Deleted => {
            (0xd84b3e, 0xe06c75)
        }
        TokenKind::Escape | TokenKind::Decorator | TokenKind::Emphasis => (0x0184bc, 0x56b6c2),
        TokenKind::Text => (0x383a42, 0xabb2bf),
    };
    Color::hex(if dark { night } else { light })
}

pub(crate) fn code_color(style: MarkdownStyle, token: TokenKind) -> Color {
    palette_color(style.syntax_palette, style.dark, token)
}

pub(crate) fn fenced_code_color(style: MarkdownStyle, token: TokenKind) -> Color {
    let dark = style.fenced_code_dark();
    let palette = if !style.dark && style.dark_code_blocks {
        style.code_block_syntax_palette
    } else {
        style.syntax_palette
    };
    palette_color(palette, dark, token)
}
