//! The egui style of a theme: what plain egui widgets look like inside the app.

use egui::style::{Selection, WidgetVisuals, Widgets};
use egui::{
    Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, Style, TextStyle, Vec2,
    Visuals,
};

use crate::tokens::{Theme, with_alpha};

/// Text styles beyond egui's own.
pub mod text {
    use egui::TextStyle;

    /// Section labels, ticks, tags.
    pub fn caption() -> TextStyle {
        TextStyle::Name("caption".into())
    }
    /// Panel titles.
    pub fn title() -> TextStyle {
        TextStyle::Name("title".into())
    }
    /// Numbers in overlays and the status bar.
    pub fn mono_small() -> TextStyle {
        TextStyle::Name("mono-small".into())
    }
}

fn widget(bg: Color32, stroke: Color32, fg: Color32, radius: u8, expansion: f32) -> WidgetVisuals {
    WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: bg,
        bg_stroke: Stroke::new(1.0, stroke),
        corner_radius: CornerRadius::same(radius),
        fg_stroke: Stroke::new(1.0, fg),
        expansion,
    }
}

/// The gamma of the glyphs' coverage in the light theme (1 is egui's for dark on light, about
/// 0.5 its for light on dark).
const LIGHT_TEXT_GAMMA: f32 = 0.6;

/// The egui style of `theme`.
pub fn style(theme: &Theme) -> Style {
    let p = &theme.palette;
    let t = &theme.text;
    let r = theme.radii.control;
    let mut style = Style {
        text_styles: [
            (
                TextStyle::Small,
                FontId::new(t.small, FontFamily::Proportional),
            ),
            (
                TextStyle::Body,
                FontId::new(t.body, FontFamily::Proportional),
            ),
            (
                TextStyle::Button,
                FontId::new(t.body, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(t.body, FontFamily::Monospace),
            ),
            (
                TextStyle::Heading,
                FontId::new(t.heading, FontFamily::Proportional),
            ),
            (
                text::caption(),
                FontId::new(t.caption, FontFamily::Proportional),
            ),
            (
                text::title(),
                FontId::new(t.title, FontFamily::Proportional),
            ),
            (
                text::mono_small(),
                FontId::new(t.small, FontFamily::Monospace),
            ),
        ]
        .into(),
        animation_time: theme.motion.fast,
        ..Style::default()
    };

    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(6.0, 4.0);
    s.button_padding = Vec2::new(8.0, 3.0);
    s.interact_size = Vec2::new(24.0, theme.sizes.control - 4.0);
    s.window_margin = Margin::same(8);
    s.menu_margin = Margin::same(4);
    s.indent = 16.0;
    s.icon_width = 14.0;
    s.icon_width_inner = 8.0;
    s.icon_spacing = 6.0;
    s.slider_rail_height = 4.0;
    s.combo_height = 240.0;
    s.tooltip_width = 320.0;
    s.scroll.bar_width = 6.0;
    s.scroll.floating = true;

    let shadow = |y: i8, blur: u8| Shadow {
        offset: [0, y],
        blur,
        spread: 0,
        color: p.shadow,
    };
    let dark = theme.is_dark();
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    if !dark {
        // the light theme's text is dark on light, but its overlays' text is light on the dark
        // views (in every theme): the glyphs' coverage is taken to alpha between the two
        // themes' ways, so that neither reads thin
        v.text_options.color_transfer_function =
            egui::epaint::FontColorTransferFunction::Gamma(LIGHT_TEXT_GAMMA);
    }
    v.override_text_color = None;
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.accent;
    v.faint_bg_color = p.raised;
    v.extreme_bg_color = p.control;
    v.text_edit_bg_color = Some(p.control);
    v.code.bg_color = p.raised;
    v.code.stroke = Stroke::NONE;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.error;
    v.window_corner_radius = CornerRadius::same(theme.radii.popover);
    v.window_shadow = shadow(6, 20);
    v.popup_shadow = shadow(4, 14);
    v.window_fill = p.panel;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.menu_corner_radius = CornerRadius::same(theme.radii.popover);
    v.panel_fill = p.panel;
    v.selection = Selection {
        bg_fill: p.accent_soft,
        stroke: Stroke::new(1.0, p.accent),
    };
    v.text_cursor.stroke = Stroke::new(1.5, p.accent);
    v.slider_trailing_fill = true;
    v.indent_has_left_vline = false;
    v.collapsing_header_frame = false;
    v.widgets = Widgets {
        noninteractive: widget(p.panel, p.line, p.text, r, 0.0),
        inactive: widget(p.control, p.line, p.text, r, 0.0),
        hovered: widget(p.control_hover, with_alpha(p.muted, 0.6), p.text, r, 0.0),
        active: widget(p.control_hover, p.accent, p.text, r, 0.0),
        open: widget(p.raised, p.line, p.text, r, 0.0),
    };
    style.visuals = v;
    style
}
