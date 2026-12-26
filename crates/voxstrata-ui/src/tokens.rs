//! Design tokens: the colours, sizes, type and motion every component takes its look from.
//!
//! UI colours are kept apart from data colours: colormaps never use these, and the chrome never
//! uses colormap colours.

use egui::Color32;

/// Which variant of the design system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeKind {
    /// Graphite: dense, neutral dark chrome (the default).
    #[default]
    GraphiteDark,
    /// The light variant of the same system, for documents and figures.
    GraphiteLight,
    /// A high-contrast dark variant.
    HighContrast,
}

impl ThemeKind {
    /// Every variant, for pickers and the gallery.
    pub const ALL: [ThemeKind; 3] = [
        ThemeKind::GraphiteDark,
        ThemeKind::GraphiteLight,
        ThemeKind::HighContrast,
    ];

    /// The name shown to users.
    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::GraphiteDark => "Graphite dark",
            ThemeKind::GraphiteLight => "Graphite light",
            ThemeKind::HighContrast => "High contrast",
        }
    }
}

/// The colours of a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Window background, behind the panels.
    pub bg: Color32,
    /// Panels.
    pub panel: Color32,
    /// Raised surfaces inside panels: selected rows, active tabs, tracks.
    pub raised: Color32,
    /// 1 px lines between and around panels.
    pub line: Color32,
    /// Text.
    pub text: Color32,
    /// Secondary text: labels, units, captions.
    pub muted: Color32,
    /// Behind rendered views (dark in every theme: data reads best on dark).
    pub view: Color32,
    /// Inputs and buttons.
    pub control: Color32,
    /// Hovered inputs and buttons.
    pub control_hover: Color32,
    /// Focus, selection and the primary action; nothing else.
    pub accent: Color32,
    /// The accent as a wash behind selected items.
    pub accent_soft: Color32,
    /// Text on the accent.
    pub on_accent: Color32,
    /// Translucent surfaces floating over views.
    pub overlay: Color32,
    /// The hairline around overlays.
    pub overlay_line: Color32,
    /// Text on overlays (they sit on dark views in every theme).
    pub overlay_text: Color32,
    /// Secondary text on overlays.
    pub overlay_muted: Color32,
    /// Fields and buttons on overlays (dark, as the views beneath them, in every theme).
    pub overlay_control: Color32,
    /// Success, live.
    pub success: Color32,
    /// Warning, refining.
    pub warning: Color32,
    /// Error.
    pub error: Color32,
    /// Drop shadow colour.
    pub shadow: Color32,
}

/// Corner radii.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Radii {
    /// Controls and panels.
    pub control: u8,
    /// Popovers and modals.
    pub popover: u8,
}

/// The type scale (five steps) in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeScale {
    /// Section labels, ticks, tags.
    pub caption: f32,
    /// Overlays, status bar, secondary rows.
    pub small: f32,
    /// Body text and controls.
    pub body: f32,
    /// Panel titles.
    pub title: f32,
    /// Headings in documents and empty states.
    pub heading: f32,
}

/// Sizes on the 4 px grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    /// The grid unit.
    pub grid: f32,
    /// Padding inside panels.
    pub panel_padding: f32,
    /// Height of dense controls (rows, inputs, buttons).
    pub control: f32,
    /// Height of the larger controls (toolbar buttons, primary actions).
    pub control_large: f32,
    /// Icon size in controls.
    pub icon: f32,
    /// Width of field labels in inspector rows.
    pub label_width: f32,
}

/// Motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    /// Hover and press transitions, in seconds.
    pub fast: f32,
    /// Panels, popovers, toasts, in seconds.
    pub normal: f32,
}

/// Everything a component needs to draw itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// Which variant.
    pub kind: ThemeKind,
    /// Colours.
    pub palette: Palette,
    /// Corner radii.
    pub radii: Radii,
    /// Type scale.
    pub text: TypeScale,
    /// Sizes.
    pub sizes: Sizes,
    /// Motion.
    pub motion: Motion,
    /// Whether it is the theme of an overlay's content ([`Theme::on_overlay`]).
    pub on_overlay: bool,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// A colour with straight (not premultiplied) alpha in 0..1.
pub fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0).round() as u8)
}

const ACCENT: Color32 = rgb(0xd2462a);

impl Theme {
    /// The theme of a variant.
    pub fn new(kind: ThemeKind) -> Theme {
        let palette = match kind {
            ThemeKind::GraphiteDark => Palette {
                bg: rgb(0x141518),
                panel: rgb(0x1b1d21),
                raised: rgb(0x22252a),
                line: rgb(0x2c3036),
                text: rgb(0xe6e8eb),
                muted: rgb(0x8b929b),
                view: rgb(0x0b0c0e),
                control: rgb(0x2a2e34),
                control_hover: rgb(0x33383f),
                accent: ACCENT,
                accent_soft: with_alpha(ACCENT, 0.16),
                on_accent: Color32::WHITE,
                overlay: Color32::from_rgba_unmultiplied(20, 21, 24, 200),
                overlay_line: with_alpha(Color32::WHITE, 0.08),
                overlay_text: rgb(0xe9ecf0),
                overlay_muted: rgb(0x9aa3ad),
                overlay_control: rgb(0x2a2e34),
                success: rgb(0x5ec962),
                warning: rgb(0xe8b931),
                error: rgb(0xe5484d),
                shadow: Color32::from_black_alpha(115),
            },
            ThemeKind::GraphiteLight => Palette {
                bg: rgb(0xeef0f3),
                panel: rgb(0xfbfbfc),
                raised: rgb(0xeceef1),
                line: rgb(0xdcdfe4),
                text: rgb(0x1d2024),
                muted: rgb(0x646b74),
                view: rgb(0x101114),
                control: rgb(0xffffff),
                control_hover: rgb(0xf2f3f5),
                accent: ACCENT,
                accent_soft: with_alpha(ACCENT, 0.12),
                on_accent: Color32::WHITE,
                overlay: Color32::from_rgba_unmultiplied(20, 21, 24, 200),
                overlay_line: with_alpha(Color32::WHITE, 0.10),
                overlay_text: rgb(0xe9ecf0),
                overlay_muted: rgb(0x9aa3ad),
                overlay_control: rgb(0x2a2e34),
                success: rgb(0x2f9e44),
                warning: rgb(0x835310),
                error: rgb(0xd12f35),
                shadow: Color32::from_black_alpha(40),
            },
            ThemeKind::HighContrast => Palette {
                bg: rgb(0x000000),
                panel: rgb(0x0a0a0b),
                raised: rgb(0x1c1d20),
                line: rgb(0x6b717a),
                text: rgb(0xffffff),
                muted: rgb(0xc9ced5),
                view: rgb(0x000000),
                control: rgb(0x16171a),
                control_hover: rgb(0x26282c),
                accent: rgb(0xff6a3d),
                accent_soft: with_alpha(rgb(0xff6a3d), 0.28),
                on_accent: Color32::BLACK,
                overlay: Color32::from_rgba_unmultiplied(0, 0, 0, 230),
                overlay_line: with_alpha(Color32::WHITE, 0.45),
                overlay_text: rgb(0xffffff),
                overlay_muted: rgb(0xc9ced5),
                overlay_control: rgb(0x16171a),
                success: rgb(0x7ee787),
                warning: rgb(0xffd33d),
                error: rgb(0xff7b72),
                shadow: Color32::from_black_alpha(160),
            },
        };
        Theme {
            kind,
            palette,
            radii: Radii {
                control: 4,
                popover: 8,
            },
            text: TypeScale {
                caption: 10.0,
                small: 11.0,
                body: 12.0,
                title: 14.0,
                heading: 18.0,
            },
            sizes: Sizes {
                grid: 4.0,
                panel_padding: 6.0,
                control: 24.0,
                control_large: 28.0,
                icon: 16.0,
                label_width: 64.0,
            },
            motion: Motion {
                fast: 0.12,
                normal: 0.18,
            },
            on_overlay: false,
        }
    }

    /// Whether the chrome is dark (an overlay's in every theme).
    pub fn is_dark(&self) -> bool {
        self.on_overlay || self.kind != ThemeKind::GraphiteLight
    }

    /// The theme of what sits on an overlay, dark as the views beneath it in every theme: the
    /// dark chrome's surfaces (the light theme's are Graphite dark's) with the overlay's text,
    /// lines and controls.
    pub fn on_overlay(&self) -> Theme {
        if self.on_overlay {
            return *self;
        }
        let p = self.palette;
        let dark = if self.kind == ThemeKind::GraphiteLight {
            Theme::new(ThemeKind::GraphiteDark).palette
        } else {
            p
        };
        Theme {
            palette: Palette {
                text: p.overlay_text,
                muted: p.overlay_muted,
                line: p.overlay_line,
                control: p.overlay_control,
                accent: p.accent,
                accent_soft: p.accent_soft,
                on_accent: p.on_accent,
                overlay: p.overlay,
                overlay_line: p.overlay_line,
                overlay_text: p.overlay_text,
                overlay_muted: p.overlay_muted,
                overlay_control: p.overlay_control,
                ..dark
            },
            on_overlay: true,
            ..*self
        }
    }
}

/// The pinned points' colours by number (voxstrata-viewer's categorical set of eight hues: at
/// least 3:1 on the background, told apart also with protanopia and deuteranopia), each as
/// (on the light background, on the dark one).
pub const PIN_COLOURS: [(Color32, Color32); 8] = [
    (
        Color32::from_rgb(37, 125, 224),
        Color32::from_rgb(51, 140, 237),
    ),
    (
        Color32::from_rgb(208, 88, 20),
        Color32::from_rgb(231, 102, 36),
    ),
    (
        Color32::from_rgb(0, 140, 112),
        Color32::from_rgb(0, 168, 136),
    ),
    (
        Color32::from_rgb(176, 120, 0),
        Color32::from_rgb(210, 142, 5),
    ),
    (
        Color32::from_rgb(204, 64, 132),
        Color32::from_rgb(226, 77, 139),
    ),
    (
        Color32::from_rgb(0, 138, 23),
        Color32::from_rgb(10, 172, 35),
    ),
    (
        Color32::from_rgb(106, 76, 226),
        Color32::from_rgb(152, 135, 239),
    ),
    (
        Color32::from_rgb(236, 70, 71),
        Color32::from_rgb(235, 98, 99),
    ),
];

/// The ink of the number written on each pinned point's colour, (light, dark).
pub const PIN_INKS: [(Color32, Color32); 8] = {
    const DARK: Color32 = Color32::from_rgb(11, 11, 11);
    const WHITE: Color32 = Color32::WHITE;
    [
        (DARK, DARK),
        (DARK, DARK),
        (DARK, DARK),
        (DARK, DARK),
        (WHITE, DARK),
        (WHITE, DARK),
        (WHITE, DARK),
        (DARK, DARK),
    ]
};

/// The ink of a letter written on each of [`TOTAL_COLOURS`], (light, dark).
pub const TOTAL_INKS: (Color32, Color32) = (Color32::WHITE, Color32::from_rgb(11, 11, 11));

/// The outline of the data's bounds in a 3D view, on the views' dark background (in either
/// theme).
pub const VIEW_BOUNDS: Color32 = rgb(0x5a616a);

/// The body of a mesh that has no values yet, on the views' dark background (in either theme): the
/// walls in their colours and the edges of its triangles read on it.
pub const MESH_BODY: Color32 = rgb(0x6f7882);

/// The dark line around a mark drawn over a view (a pinned point's marker, the ring where the
/// probe reads), which keeps it apart from bright data under it.
pub const MARK_HALO: Color32 = Color32::from_black_alpha(160);

/// What fills a hollow marker (a pinned point behind the data), so that its number reads on
/// the data.
pub const MARK_SCRIM: Color32 = Color32::from_black_alpha(140);

/// The colours of a mesh's tags (their outlines on a slice and their walls in 3D), by tag in
/// the store's order: bright, on the views' dark background (in either theme).
pub const TAG_COLOURS: [Color32; 8] = [
    Color32::from_rgb(242, 242, 242),
    Color32::from_rgb(255, 120, 200),
    Color32::from_rgb(80, 220, 255),
    Color32::from_rgb(255, 200, 60),
    Color32::from_rgb(180, 140, 255),
    Color32::from_rgb(120, 255, 120),
    Color32::from_rgb(255, 110, 80),
    Color32::from_rgb(190, 190, 190),
];

/// The colours of a scene's mesh by area (in 3D by volume), of which the faces take a half and
/// [`MESH_BODY`] the other: told apart as they are then, from each other, from that and from the
/// accent colour, on the views' background (dark in either theme).
pub const AREA_COLOURS: [Color32; 8] = [
    rgb(0x0000ff),
    rgb(0xffcc00),
    rgb(0x00cc00),
    rgb(0x00ffff),
    rgb(0xff00ff),
    rgb(0x9999ff),
    rgb(0xffccff),
    rgb(0x99ff00),
];

/// The totals' colours by letter (a categorical set apart from the points'), (light, dark).
pub const TOTAL_COLOURS: [(Color32, Color32); 8] = [
    (
        Color32::from_rgb(136, 34, 85),
        Color32::from_rgb(240, 160, 170),
    ),
    (
        Color32::from_rgb(70, 110, 170),
        Color32::from_rgb(136, 204, 238),
    ),
    (
        Color32::from_rgb(170, 90, 70),
        Color32::from_rgb(221, 204, 119),
    ),
    (
        Color32::from_rgb(51, 34, 136),
        Color32::from_rgb(185, 185, 250),
    ),
    (
        Color32::from_rgb(25, 85, 45),
        Color32::from_rgb(100, 175, 95),
    ),
    (
        Color32::from_rgb(150, 60, 140),
        Color32::from_rgb(215, 125, 200),
    ),
    (
        Color32::from_rgb(115, 115, 30),
        Color32::from_rgb(185, 180, 60),
    ),
    (
        Color32::from_rgb(20, 95, 105),
        Color32::from_rgb(110, 205, 190),
    ),
];
