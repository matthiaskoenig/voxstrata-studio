//! voxstrata-ui: the Graphite design system on egui.
//!
//! Tokens ([`tokens`]), the egui style built from them ([`style`]), the brand fonts and Phosphor
//! icons ([`fonts`], [`icons`]) and the components of voxstrata-studio ([`widgets`]). Call
//! [`install`] once with the theme; components read it back with [`theme`]. Nothing here knows
//! voxstrata's data types.

pub mod fonts;
pub mod gallery;
pub mod keys;
pub mod style;
pub mod tokens;
pub mod widgets;

pub use tokens::{Theme, ThemeKind};

/// The Phosphor icons (regular weight), as text to put into labels.
pub mod icons {
    pub use egui_phosphor::regular::*;
}

/// Font weights of the variable brand fonts.
pub mod weight {
    /// Body text.
    pub const REGULAR: f32 = 400.0;
    /// Labels that need a little more presence.
    pub const MEDIUM: f32 = 500.0;
    /// Titles, values, the primary action.
    pub const SEMIBOLD: f32 = 600.0;
}

fn theme_id() -> egui::Id {
    egui::Id::unique("voxstrata-ui-theme")
}

/// Install the fonts (once per context) and the style of `kind`.
pub fn install(ctx: &egui::Context, kind: ThemeKind) {
    let fonts_id = egui::Id::unique("voxstrata-ui-fonts");
    if !ctx.data(|d| d.get_temp::<bool>(fonts_id).unwrap_or(false)) {
        ctx.set_fonts(fonts::definitions());
        ctx.data_mut(|d| d.insert_temp(fonts_id, true));
    }
    set_theme(ctx, kind);
}

/// Switch to the theme `kind`.
pub fn set_theme(ctx: &egui::Context, kind: ThemeKind) {
    let theme = Theme::new(kind);
    let egui_theme = if theme.is_dark() {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    // both of egui's slots get the theme: which one egui thinks is active (system preference,
    // test harness) never decides the look; `kind` does
    let style = std::sync::Arc::new(style::style(&theme));
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
    ctx.set_theme(egui_theme);
    ctx.data_mut(|d| d.insert_temp(theme_id(), theme));
}

/// The installed theme (Graphite dark before [`install`]).
pub fn theme(ctx: &egui::Context) -> Theme {
    ctx.data(|d| d.get_temp::<Theme>(theme_id()))
        .unwrap_or_else(|| Theme::new(ThemeKind::default()))
}

/// The class of the content of an overlay ([`widgets::overlay`]).
pub(crate) const ON_OVERLAY: &str = "voxstrata-overlay";

/// The theme what `ui` draws takes: the installed one, or on an overlay its dark
/// ([`Theme::on_overlay`]). Widgets take their colours from it.
pub fn theme_in(ui: &egui::Ui) -> Theme {
    let t = theme(ui.ctx());
    if ui.stack().has_class(ON_OVERLAY) {
        t.on_overlay()
    } else {
        t
    }
}

/// The weight at which text of `family` and `weight` is drawn in `ui`: over a view in the light
/// theme a heavier one, else itself.
pub(crate) fn weight_in(ui: &egui::Ui, family: &egui::FontFamily, weight: f32) -> f32 {
    if lifted(ui) {
        fonts::over_views_weight(family, weight, ui.pixels_per_point())
    } else {
        weight
    }
}

/// `font` as `ui` draws text that states no weight: what measures or paints a text itself takes
/// its font from here, or it is laid out in another weight than the widgets beside it.
pub fn font_in(ui: &egui::Ui, font: egui::FontId) -> egui::FontId {
    if lifted(ui) {
        egui::FontId::new(
            font.size,
            fonts::over_views(font.family, ui.pixels_per_point()),
        )
    } else {
        font
    }
}

/// [`font_in`] for what is painted on a view itself, with no `Ui` of an overlay: views are dark in
/// every theme, and text that is light on them is heavier in the light theme.
pub fn font_over_view(ctx: &egui::Context, font: egui::FontId) -> egui::FontId {
    if theme(ctx).kind == ThemeKind::GraphiteLight {
        egui::FontId::new(
            font.size,
            fonts::over_views(font.family, ctx.pixels_per_point()),
        )
    } else {
        font
    }
}

/// Whether text in `ui` takes a heavier weight: it is light on a dark view, in the theme that
/// draws its glyphs as they are (egui makes those of a dark theme heavier, for all text of a
/// theme alike).
fn lifted(ui: &egui::Ui) -> bool {
    let t = theme_in(ui);
    t.on_overlay && t.kind == ThemeKind::GraphiteLight
}

/// [`text`] for what may stand over a view: in the light theme it is heavier there, as all text
/// is.
pub fn text_in(ui: &egui::Ui, text: impl Into<String>, weight: f32) -> egui::RichText {
    self::text(text, weight_in(ui, &egui::FontFamily::Proportional, weight))
}

/// `text` in the brand font at `weight` (see [`weight`]); over a view it is [`text_in`].
pub fn text(text: impl Into<String>, weight: f32) -> egui::RichText {
    egui::RichText::new(text).variation(b"wght", weight)
}
