//! The legends of the panels and what sits beside them: where a panel's legend goes (over the
//! panel where it holds it, else in the side panel), what a legend shows (for tests), the (i)
//! beside a variable's name which opens its image's description, and a panel's tag filters.

use egui::{Rect, Response, RichText, Ui};
use voxstrata_data::ImageInfo;
use voxstrata_doc::PanelSettings;
use voxstrata_ui::widgets::{icon_button, off_because, section};
use voxstrata_ui::{icons, text, theme_in, weight};

/// Where a panel's legend is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LegendPlace {
    /// Over the panel, at this place.
    Panel(Rect),
    /// In the side panel (the inspector), at this place: the panel is too small to hold it.
    SidePanel(Rect),
}

/// A panel's legend as it was drawn last: its colour bar's range, scale and note, the values
/// labelled and marked on it, and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct LegendShown {
    /// The values at the bar's ends.
    pub range: [f32; 2],
    /// Whether the scale is a log one.
    pub log: bool,
    /// The note under the bar (the quantity and unit, `log` where the scale is).
    pub note: String,
    /// The values labelled under it.
    pub ticks: Vec<f32>,
    /// The values marked across it (the iso levels).
    pub marks: Vec<f32>,
    /// Where it is.
    pub place: LegendPlace,
}

/// The least panel (width, height in points) whose legend is drawn over it; a smaller one's
/// legend goes to the side panel where it is shown.
pub const HOLDS: [f32; 2] = [360.0, 220.0];

/// The least width of a panel whose legend is drawn over it where no side panel is shown to
/// take it (a phone's), points.
pub const HOLDS_ALONE: f32 = 200.0;

/// Whether a panel at `rect` holds its legend, the side panel shown or not (`side`): where it is
/// not, a narrower panel holds it, and a lower one as wide as [`HOLDS`].
pub fn holds(rect: Rect, side: bool) -> bool {
    let wide = rect.width() > HOLDS[0];
    let high = rect.height() >= HOLDS[1];
    if side {
        wide && high
    } else {
        wide || (rect.width() > HOLDS_ALONE && high)
    }
}

/// The size of a tag's swatch beside its box, points.
const SWATCH: f32 = 10.0;

/// The (i) beside the name of the image `info`: a click opens its description (its name, units
/// and kind, and what it shows), as a popover under the button.
pub fn info_button(ui: &mut Ui, info: &ImageInfo) -> Response {
    let button = icon_button(ui, icons::INFO, &format!("About {}", info.name), None);
    egui::Popup::from_toggle_button_response(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(280.0)
        .show(|ui| {
            let t = theme_in(ui);
            let p = t.palette;
            ui.add(egui::Label::new(text(info.long_name.as_str(), weight::SEMIBOLD)).wrap());
            if info.long_name != info.name {
                ui.label(
                    RichText::new(&info.name)
                        .monospace()
                        .color(p.muted)
                        .size(t.text.small),
                );
            }
            ui.add(
                egui::Label::new(
                    RichText::new(image_line(info))
                        .color(p.muted)
                        .size(t.text.small),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            let said = if info.description.is_empty() {
                "The store says nothing more about it."
            } else {
                info.description.as_str()
            };
            ui.add(egui::Label::new(RichText::new(said)).wrap());
        });
    button
}

/// What an image is, in a line: its kind, its units and, for an image the same at every time,
/// so (`property · Pa · the same at every time`).
pub fn image_line(info: &voxstrata_data::ImageInfo) -> String {
    use voxstrata_data::ImageKind;
    let kind = match info.kind {
        ImageKind::Field => "field",
        ImageKind::CellState => "cell state",
        ImageKind::Observation => "observation",
        ImageKind::Property => "property",
        ImageKind::Tags => "tags",
        ImageKind::Domain => "domain",
    };
    let units = match info.units.as_str() {
        "" | "1" => "no units".to_owned(),
        u => voxstrata_doc::format::display_units(u),
    };
    let steady = matches!(
        info.kind,
        ImageKind::Property | ImageKind::Tags | ImageKind::Domain
    );
    if steady {
        format!("{kind} \u{b7} {units} \u{b7} the same at every time")
    } else {
        format!("{kind} \u{b7} {units}")
    }
}

/// The tags panel `n` (its number among several, for the boxes' names) outlines, a box each of
/// the store's `tags` (by name, with their colour's index); off where the panel outlines none
/// (`off`, why); whether one changed.
pub fn tags_ui(
    ui: &mut Ui,
    settings: &mut PanelSettings,
    tags: &[(String, usize)],
    off: Option<&str>,
    n: usize,
) -> bool {
    if tags.is_empty() {
        return false;
    }
    section(ui, "Outlines");
    let colours = crate::mesh::tag_colours();
    let mut changed = false;
    let t = theme_in(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 4.0);
        for (name, colour) in tags {
            let mut on = settings.tags.as_ref().is_none_or(|t| t.contains(name));
            let font = egui::FontId::proportional(t.text.body);
            let text_width = ui
                .fonts_mut(|f| f.layout_no_wrap(name.clone(), font.clone(), t.palette.text))
                .size()
                .x;
            let spacing = ui.spacing().icon_spacing;
            let width = ui.spacing().icon_width + 2.0 * spacing + SWATCH + text_width + 2.0;
            let label = format!("Outline {name} in panel {n}");
            // the box, the tag's colour and its name, wrapped as one
            let check = ui
                .allocate_ui(egui::vec2(width, ui.spacing().interact_size.y), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        let check = ui
                            .add_enabled_ui(off.is_none(), |ui| ui.checkbox(&mut on, ""))
                            .inner;
                        let (rect, _) = ui
                            .allocate_exact_size(egui::vec2(SWATCH, SWATCH), egui::Sense::hover());
                        let [r, g, b, _] = colours[colour % colours.len()];
                        ui.painter().rect_filled(
                            rect,
                            2.0,
                            egui::Color32::from(egui::Rgba::from_rgb(r, g, b)),
                        );
                        // edged, so a pale tag colour reads on a light panel
                        ui.painter().rect_stroke(
                            rect,
                            2.0,
                            egui::Stroke::new(1.0, t.palette.line),
                            egui::StrokeKind::Inside,
                        );
                        ui.label(RichText::new(name.as_str()).font(font.clone()));
                        check
                    })
                    .inner
                })
                .inner;
            check.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, off.is_none(), on, &label)
            });
            let check = match off {
                Some(why) => off_because(check, why),
                None => check,
            };
            if check.changed() {
                // in the store's order; every tag outlined is none named
                let shown: Vec<String> = tags
                    .iter()
                    .map(|(t, _)| t.clone())
                    .filter(|t| {
                        if t == name {
                            on
                        } else {
                            settings.tags.as_ref().is_none_or(|s| s.contains(t))
                        }
                    })
                    .collect();
                settings.tags = (shown.len() < tags.len()).then_some(shown);
                changed = true;
            }
        }
    });
    changed
}
