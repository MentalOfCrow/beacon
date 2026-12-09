//! Colours of the window chrome and the terminal defaults.

use beacon_ui::{Color, rgb, rgba};

/// What the operating system draws behind a translucent window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    /// The desktop and other windows, unblurred.
    #[default]
    None,
    /// Windows 11 Mica: tinted, heavily blurred wallpaper.
    Mica,
    /// Windows 11 Acrylic: blurred view of what is behind the window.
    Acrylic,
    /// Windows 11 tabbed Mica variant.
    Tabbed,
}

impl Backdrop {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "none" => Backdrop::None,
            "mica" => Backdrop::Mica,
            "acrylic" | "blur" => Backdrop::Acrylic,
            "tabbed" => Backdrop::Tabbed,
            _ => return None,
        })
    }
}

/// Window translucency settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    /// Opacity of the window and terminal background, 0.0 to 1.0. Text
    /// and cells with their own background colour stay solid.
    pub opacity: f32,
    /// Opacity of the active tab's highlight, 0.0 to 1.0. At 0 the tab
    /// blends into the title bar and only its dot and title mark it.
    pub tab_opacity: f32,
    pub backdrop: Backdrop,
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance { opacity: 1.0, tab_opacity: 1.0, backdrop: Backdrop::None }
    }
}

impl Appearance {
    /// Whether the window needs an alpha-capable surface at all.
    pub fn translucent(&self) -> bool {
        self.opacity < 1.0
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    /// Title bar and window background.
    pub chrome: Color,
    pub tab_active: Color,
    pub hover: Color,
    pub hover_strong: Color,
    pub text: Color,
    pub text_dim: Color,
    pub accent: Color,
    pub danger: Color,
    /// Floating panels such as the command palette.
    pub panel: Color,
    pub panel_border: Color,
    pub selected: Color,
    /// Dims the window behind a modal panel.
    pub scrim: Color,
    /// Terminal default colours, 0xRRGGBB.
    pub term_bg: u32,
    pub term_fg: u32,
}

impl Theme {
    pub fn midnight() -> Self {
        Theme {
            chrome: rgb(0x070b17),
            tab_active: rgb(0x1a2238),
            hover: rgba(0xffffff, 0.07),
            hover_strong: rgba(0xffffff, 0.12),
            text: rgb(0xd6deeb),
            text_dim: rgb(0x7a86a8),
            accent: rgb(0x82aaff),
            danger: rgb(0xe5484d),
            panel: rgb(0x111829),
            panel_border: rgba(0xffffff, 0.10),
            selected: rgba(0x82aaff, 0.16),
            scrim: rgba(0x000000, 0.45),
            term_bg: 0x0b1020,
            term_fg: 0xd6deeb,
        }
    }
}
