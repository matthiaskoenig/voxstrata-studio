//! The legends of the panels, and where a panel's overlays, its scale bar and the hints over it
//! have room.

use egui::{Color32, RichText, Ui, vec2};
use voxstrata_doc::present::Clearance;
use voxstrata_doc::{Iso, Mode3d, ViewKind as PanelView};
use voxstrata_render::Scale;
use voxstrata_ui::widgets::{Colorbar, Corner, OVERLAY_INSET, icon_button, overlay_rect, section};
use voxstrata_ui::{icons, theme_in};

use super::{Studio, level_text, points};
use crate::legend::{LegendPlace, LegendShown};

/// What a panel's legend shows: its colour bar's colours, label, range, scale and marks; the
/// categories of an image of states; the mesh's line; the flow's legend; the geometry's keys.
pub(super) struct LegendParts {
    sample: Box<dyn Fn(f32) -> Color32>,
    label: String,
    range: [f32; 2],
    log: bool,
    /// What set a log scale's low end, or why it is drawn linear.
    rule: Option<String>,
    /// The iso levels (a panel in the iso mode's).
    marks: Vec<f32>,
    iso: bool,
    values: bool,
    categories: Option<Vec<String>>,
    mesh_legend: Option<String>,
    flow: Option<voxstrata_doc::present::FlowLegend>,
    keys: Vec<voxstrata_doc::present::SetKey>,
    /// The keys of a geometry which is hidden: not drawn, their room kept (a fitted slice is
    /// where it is with the geometry shown, whether it was ever shown in this window or not).
    pub(super) hidden_keys: Vec<voxstrata_doc::present::SetKey>,
    fill: Option<f32>,
}

impl LegendParts {
    /// Whether its box in the corner has something to show: a colour bar or the states'
    /// categories (with the iso levels, the flow's legend), the mesh's line.
    pub(super) fn body(&self) -> bool {
        self.iso || self.values || self.mesh_legend.is_some()
    }

    /// Whether it has more than its colour bar's box: the geometry's keys, in a box of theirs.
    pub(super) fn extras(&self) -> bool {
        !self.keys.is_empty()
    }

    /// The colour bar of it `width` wide.
    fn bar(&self, width: f32) -> Colorbar<'_> {
        Colorbar {
            sample: &self.sample,
            range: self.range,
            label: &self.label,
            width,
            log: self.log,
            marks: &self.marks,
        }
    }

    /// It as drawn, its bar laid out as `bar`, at `place`.
    pub(super) fn shown(
        &self,
        bar: voxstrata_ui::widgets::ColorbarLayout,
        place: LegendPlace,
    ) -> LegendShown {
        LegendShown {
            range: self.range,
            log: self.log,
            note: bar.note,
            ticks: bar.ticks.iter().map(|t| t.value).collect(),
            marks: self.marks.clone(),
            place,
        }
    }
}

/// The geometry's keys of a legend, their rows at most `room` wide (and as wide as the bar of
/// `bar_width` where that is wider).
pub(super) fn legend_extras(ui: &mut Ui, parts: &LegendParts, bar_width: f32, room: f32) {
    let width = room
        .min(crate::geometry::KEY_WIDTH)
        .max(bar_width.min(room));
    for key in parts.keys.iter().chain(&parts.hidden_keys) {
        crate::geometry::key_ui(ui, key, parts.fill, width);
    }
}

/// Why the 3D view's modes show none chosen: the 3D panels' differ.
pub(super) const MODES_DIFFER: &str =
    "The panels differ: each draws its own mode. Choose one for all.";

/// The width of a panel's colour bar, points.
pub(super) const LEGEND_BAR: f32 = 150.0;

/// The width of a row of iso levels: its name, its three fields and, where a level was entered,
/// the button which restores the defaults.
fn iso_row_width(ui: &Ui, reset: bool) -> f32 {
    let t = theme_in(ui);
    let name = egui::WidgetText::from(RichText::new("Iso"))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x;
    let field = ISO_FIELD + 2.0 * ui.spacing().button_padding.x;
    let gaps = if reset { 4.0 } else { 3.0 } * 4.0;
    name + 3.0 * field + gaps + if reset { t.sizes.control } else { 0.0 }
}

/// The width of the text of an iso level's field, points.
const ISO_FIELD: f32 = 52.0;

/// The gap between a panel's overlays, its scale bar and its slice, points.
pub(super) const CHROME_GAP: f32 = 4.0;

/// The height of a panel's scale bar, its label above its line, points.
const SCALE_BAR_HEIGHT: f32 = 20.0;

/// The narrowest room for a scale bar between a panel's overlays at its bottom: else it sits
/// above them.
const SCALE_BAR_ROOM: f32 = 64.0;

/// Where a panel's overlays and scale bar are, in the window's points (for tests): the panel,
/// its slice (a 2D panel's, as fitted or framed), its overlays by corner (`tl`, `tr`, `bl`,
/// `br`) and its scale bar.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelChrome {
    /// The panel.
    pub panel: egui::Rect,
    /// The slice of a 2D panel.
    pub slice: Option<egui::Rect>,
    /// The overlays drawn, by corner.
    pub overlays: Vec<(&'static str, egui::Rect)>,
    /// The scale bar, its label included.
    pub scale_bar: Option<egui::Rect>,
    /// The 2D / 3D toggle (none where the panel has none).
    pub view_toggle: Option<egui::Rect>,
    /// The overlays over the picture, which come and go: the notes and the probe's readout.
    pub floating: Vec<(&'static str, egui::Rect)>,
    /// The markers of the pinned points drawn.
    pub markers: Vec<points::Marker>,
    /// Where a hint over the panel covers none of its overlays, its scale bar nor its probe's
    /// readout (where it is drawn, else where it was last): the band across its middle, then
    /// the one beside what is at its left, those of them with room.
    pub hint_rooms: Vec<egui::Rect>,
    /// Where a hint may cover the panel's overlays: within it, under its tools and clear of
    /// its probe's readout (under it where it is at the panel's top, else above it; none where
    /// they leave no room).
    pub hint_over: Option<egui::Rect>,
}

/// Where a hint over the panel at `rect` covers none of its `overlays` (by corner), its
/// `toggle`, its `notes` (under the top left one), its scale `bar` and its probe's `readout`
/// (above the bottom left one): the band across its middle, between what is at its top and
/// what is at its bottom, then the one beside what is at its left (the notes, the readout and
/// the time), between what is at its top and its bottom there; those with room. (Which one a
/// hint fits is the hint's to tell.)
pub(super) fn hint_rooms(
    rect: egui::Rect,
    overlays: &[(&'static str, egui::Rect)],
    toggle: Option<egui::Rect>,
    notes: Option<egui::Rect>,
    bar: Option<egui::Rect>,
    readout: Option<egui::Rect>,
) -> Vec<egui::Rect> {
    let corner = |key: &'static str| overlays.iter().find(|(k, _)| *k == key).map(|(_, r)| *r);
    let head = [corner("tl"), corner("tr"), toggle, notes];
    let foot = [corner("bl"), corner("br"), corner("keys"), bar, readout];
    // the room between `left` and `right` below what is at the top there and above what is at
    // the bottom
    let room = |left: f32, right: f32| {
        let there = |r: &egui::Rect| r.right() > left && r.left() < right;
        let top = head
            .iter()
            .flatten()
            .filter(|r| there(r))
            .map(|r| r.bottom())
            .fold(rect.top() + OVERLAY_INSET, f32::max);
        let bottom = foot
            .iter()
            .flatten()
            .filter(|r| there(r))
            .map(|r| r.top())
            .fold(rect.bottom() - OVERLAY_INSET, f32::min);
        egui::Rect::from_min_max(
            egui::pos2(left, top + CHROME_GAP),
            egui::pos2(right, bottom - CHROME_GAP),
        )
    };
    let (left, right) = (rect.left() + OVERLAY_INSET, rect.right() - OVERLAY_INSET);
    let beside = [notes, readout, corner("bl")]
        .into_iter()
        .flatten()
        .map(|r| r.right() + CHROME_GAP)
        .fold(left, f32::max);
    [room(left, right), room(beside, right)]
        .into_iter()
        .filter(|r| r.width() > 0.0 && r.height() > 0.0)
        .collect()
}

/// The bands of a panel its overlays and scale bar take, from the overlays as they were drawn
/// last: what a fitted slice leaves clear of them (the bands at the top and the bottom, the
/// legend's corner where the scale bar sits beside it), and the row the scale bar is centred in
/// (between the overlays at the bottom where there is room, else above them).
pub(super) struct Bands {
    pub(super) clear: Clearance,
    pub(super) bar_row: Option<egui::Rect>,
}

/// The bands of the panel at `rect` whose overlays are `oid`'s, with what is shown: the time
/// (bottom left), the legend (bottom right) and the scale bar; `keys` the size of the geometry's
/// keys above the legend (in its corner where there is none), where their room is kept.
pub(super) fn bands(
    ctx: &egui::Context,
    rect: egui::Rect,
    oid: egui::Id,
    [time, legend, bar]: [bool; 3],
    keys: Option<egui::Vec2>,
) -> Bands {
    let size = |corner, key: &str, default: egui::Vec2| {
        overlay_rect(ctx, rect, corner, oid.with(key)).map_or(default, |r| r.size())
    };
    let tl = size(Corner::TopLeft, "tl", vec2(0.0, 28.0));
    let tr = size(Corner::TopRight, "tr", vec2(0.0, 28.0));
    let top = OVERLAY_INSET + tl.y.max(tr.y) + CHROME_GAP;
    let bl = time.then(|| size(Corner::BottomLeft, "bl", vec2(48.0, 28.0)));
    // the legend's corner: its box, and the geometry's keys' above it
    let br = match (
        legend.then(|| size(Corner::BottomRight, "br", vec2(170.0, 36.0))),
        keys,
    ) {
        (Some(s), Some(k)) => Some(vec2(s.x.max(k.x), s.y + CHROME_GAP + k.y)),
        (s, k) => s.or(k),
    };
    let row = bl.map_or(0.0, |s| s.y).max(br.map_or(0.0, |s| s.y));
    let left = rect.left() + OVERLAY_INSET + bl.map_or(0.0, |s| s.x + CHROME_GAP);
    let right = rect.right() - OVERLAY_INSET - br.map_or(0.0, |s| s.x + CHROME_GAP);
    let bottom = rect.bottom() - OVERLAY_INSET;
    let bands = |bottom: f32, corner: [f32; 2]| Clearance {
        top,
        bottom,
        corner,
    };
    if !bar {
        return Bands {
            clear: bands(OVERLAY_INSET + row + CHROME_GAP, [0.0, 0.0]),
            bar_row: None,
        };
    }
    if right - left >= SCALE_BAR_ROOM {
        // between the overlays at the bottom: the time and the bar a band, the legend a corner
        let low = bl.map_or(0.0, |s| s.y).max(SCALE_BAR_HEIGHT);
        let corner = br.map_or([0.0, 0.0], |s| {
            [
                OVERLAY_INSET + s.x + CHROME_GAP,
                OVERLAY_INSET + s.y + CHROME_GAP,
            ]
        });
        Bands {
            clear: bands(OVERLAY_INSET + low + CHROME_GAP, corner),
            bar_row: Some(egui::Rect::from_min_max(
                egui::pos2(left, bottom - SCALE_BAR_HEIGHT),
                egui::pos2(right, bottom),
            )),
        }
    } else {
        // above them
        let y = bottom - row - if row > 0.0 { CHROME_GAP } else { 0.0 };
        Bands {
            clear: bands(
                OVERLAY_INSET + (bottom - y) + SCALE_BAR_HEIGHT + CHROME_GAP,
                [0.0, 0.0],
            ),
            bar_row: Some(egui::Rect::from_min_max(
                egui::pos2(rect.left() + OVERLAY_INSET, y - SCALE_BAR_HEIGHT),
                egui::pos2(rect.right() - OVERLAY_INSET, y),
            )),
        }
    }
}

/// The lines of the notes of a panel which fit whole in an overlay in the top left of `room`:
/// as many notes as fit, in order, and where some do not, a line saying how many are left out
/// (marked true; none where not even that fits).
pub(super) fn fitting_notes(ui: &Ui, notes: &[String], room: egui::Rect) -> Vec<(String, bool)> {
    let t = theme_in(ui);
    // the overlay's frame: its margin and its line
    let (margin, line) = (egui::vec2(8.0, 4.0), 1.0);
    let width = room.width() - 2.0 * (OVERLAY_INSET + margin.x + line);
    let mut left = room.height() - 2.0 * (OVERLAY_INSET + margin.y + line);
    let gap = ui.spacing().item_spacing.y;
    let height = |text: &str| {
        egui::WidgetText::from(RichText::new(text).size(t.text.small))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Wrap),
                width.max(1.0),
                egui::FontSelection::Default,
            )
            .size()
            .y
    };
    let more = |n: usize| {
        if n == 1 {
            "1 more note: a taller panel shows it.".to_owned()
        } else {
            format!("{n} more notes: a taller panel shows them.")
        }
    };
    let mut out: Vec<(String, bool)> = Vec::new();
    for (i, note) in notes.iter().enumerate() {
        let after = notes.len() - i - 1;
        // this note, and the line for those after it where they would not fit
        let need = height(note);
        let fits = need <= left;
        let rest_fits = after == 0 || {
            let rest: f32 = notes[i + 1..].iter().map(|n| gap + height(n)).sum();
            need + rest <= left || need + gap + height(&more(after)) <= left
        };
        if !(fits && rest_fits) {
            let said = more(notes.len() - i);
            if height(&said) <= left {
                out.push((said, true));
            }
            break;
        }
        out.push((note.clone(), false));
        left -= need + gap;
    }
    out
}

/// A length in micrometres in its natural unit.
pub(super) fn format_length(um: f32) -> String {
    if um >= 1000.0 {
        format!("{} mm", um / 1000.0)
    } else {
        format!("{um} \u{00b5}m")
    }
}

impl Studio {
    /// What panel `index`'s legend shows.
    pub(super) fn legend_parts(&self, index: usize) -> LegendParts {
        let variable = self
            .doc
            .panels
            .get(index)
            .map_or_else(String::new, |p| p.variable.clone());
        let settings = self
            .doc
            .panels
            .get(index)
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        let voxstrata_pipeline::range::Resolved { scale, note } = self
            .presenter
            .resolved(&self.doc, index)
            .unwrap_or_else(|| voxstrata_pipeline::range::Resolved {
                scale: Scale::default(),
                note: None,
            });
        let three_d = settings.view == PanelView::ThreeD && self.store_3d();
        let iso = three_d && settings.mode == Mode3d::Iso;
        let marks = if iso {
            let raw = match settings.range {
                voxstrata_doc::RangeMode::Fixed { lo, hi } => [lo, hi],
                _ => self.presenter.caps(&self.doc, index).range,
            };
            voxstrata_doc::present::iso_values(&settings.iso, scale, raw)
                .into_iter()
                .map(|(_, v)| v)
                .collect()
        } else {
            Vec::new()
        };
        LegendParts {
            sample: Box::new(self.sample(index)),
            label: self.label(index),
            range: scale.ends(),
            log: matches!(scale, Scale::Log { .. }),
            // (the bar itself notes a plain log scale)
            rule: note.filter(|n| n != "log"),
            marks,
            iso,
            values: !variable.is_empty(),
            categories: self.presenter.categories(&variable).map(<[String]>::to_vec),
            mesh_legend: self.presenter.mesh_legend(index).map(str::to_owned),
            flow: self.presenter.flow_legend(index),
            keys: if self.doc.shared.geometry_shown {
                self.presenter.geometry_keys(&self.doc, index)
            } else {
                Vec::new()
            },
            hidden_keys: if self.doc.shared.geometry_shown {
                Vec::new()
            } else {
                self.presenter.geometry_keys(&self.doc, index)
            },
            fill: self.areas_fill(index),
        }
    }

    /// The box of panel `index`'s legend: its iso levels (entered on it), the mesh's line, the
    /// flow's legend and its colour bar (`width` wide, the flow's as wide as the wider) or its
    /// categories; the colour bar as laid out, where one is drawn.
    pub(super) fn legend_body(
        &mut self,
        ui: &mut Ui,
        index: usize,
        parts: &LegendParts,
        (width, room): (f32, f32),
        iso_id: egui::Id,
    ) -> Option<voxstrata_ui::widgets::ColorbarLayout> {
        let t = theme_in(ui);
        let mut width = width;
        if parts.iso {
            // the levels' fields whole: the box (and its bar) as wide as their row, within room
            let reset = self
                .doc
                .panels
                .get(index)
                .is_some_and(|p| p.settings.iso != [Iso::Auto; 3]);
            width = width.max(iso_row_width(ui, reset)).min(room.max(width));
            ui.set_min_width(width);
            self.iso_fields(ui, iso_id, index);
        }
        if let Some(legend) = &parts.mesh_legend {
            ui.label(RichText::new(legend).weak().size(t.text.small));
        }
        if !parts.values {
            return None;
        }
        let mut bar = parts.bar(width);
        if let Some(flow) = &parts.flow {
            let before = ui.min_rect().width();
            crate::flow_ui::legend(ui, flow, bar.drawn_width(ui));
            bar.width = bar.width.max(ui.min_rect().width()).max(before);
        }
        match &parts.categories {
            Some(names) => {
                crate::categories::key_ui(ui, &parts.label, names);
                None
            }
            None => {
                let layout = bar.layout(ui);
                bar.show(ui);
                if let Some(rule) = &parts.rule {
                    // within the bar's width: the legend grows no wider for it
                    ui.scope(|ui| {
                        ui.set_max_width(layout.width);
                        let rule = RichText::new(rule.as_str()).weak().size(t.text.small);
                        ui.add(egui::Label::new(rule).wrap());
                    });
                }
                Some(layout)
            }
        }
    }

    /// The legends of the panels too small to hold them, in the side panel: each named by its
    /// panel, as over a panel; where each is drawn.
    pub(super) fn side_legends(&mut self, ui: &mut Ui) {
        // the panels whose legends are here, which have something to show
        let aside: Vec<(usize, LegendParts)> = (0..self.doc.panels.len())
            .filter(|&i| self.legend_aside.get(i).copied().unwrap_or(false))
            .map(|i| (i, self.legend_parts(i)))
            .filter(|(_, parts)| parts.body() || parts.extras())
            .collect();
        if aside.is_empty() {
            return;
        }
        let t = theme_in(ui);
        section(ui, "Legends");
        for (i, parts) in aside {
            let width = ui.available_width();
            let block = ui.vertical(|ui| {
                let name = match &self.geometry {
                    Some(g) if parts.label.is_empty() => g.shown.name.clone(),
                    _ => self.doc.panels[i].variable.clone(),
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Panel {} \u{00b7} {name}", i + 1))
                            .color(t.palette.muted)
                            .size(t.text.small),
                    )
                    .wrap(),
                );
                let id = ui.scope_id().with(("aside-iso", i));
                let bar = self.legend_body(ui, i, &parts, (width, width), id);
                if parts.extras() {
                    legend_extras(ui, &parts, width, width);
                }
                bar
            });
            if let Some(bar) = block.inner {
                let place = LegendPlace::SidePanel(block.response.rect);
                if let Some(slot) = self.legends.get_mut(i) {
                    *slot = Some(parts.shown(bar, place));
                }
            }
            ui.add_space(8.0);
        }
    }

    /// The three iso levels of panel `index` in its variable's units: a value entered stays, a
    /// field emptied turns its level off, the button brings the default levels back.
    fn iso_fields(&mut self, ui: &mut Ui, id: egui::Id, index: usize) {
        let Some(settings) = self.doc.panels.get(index).map(|p| p.settings.clone()) else {
            return;
        };
        let raw = match settings.range {
            voxstrata_doc::RangeMode::Fixed { lo, hi } => [lo, hi],
            _ => self.presenter.caps(&self.doc, index).range,
        };
        let values = voxstrata_doc::present::iso_values(&settings.iso, self.scale(index), raw);
        let mut iso = settings.iso;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let name = ui.label(RichText::new("Iso").weak());
            for (slot, level) in iso.iter_mut().enumerate() {
                let shown = values
                    .iter()
                    .find(|(s, _)| *s == slot)
                    .map(|&(_, v)| level_text(v))
                    .unwrap_or_default();
                let key = id.with(slot);
                // the text being edited stays as typed until the field is left
                let mut text: String = ui.data_mut(|d| d.get_temp::<String>(key)).unwrap_or(shown);
                let response = ui
                    .add(
                        egui::TextEdit::singleline(&mut text)
                            .id(key.with("edit"))
                            .desired_width(ISO_FIELD)
                            .font(egui::TextStyle::Monospace),
                    )
                    .labelled_by(name.id)
                    .on_hover_text(format!("Iso level {} (empty: off)", slot + 1));
                if response.has_focus() {
                    ui.data_mut(|d| d.insert_temp(key, text.clone()));
                }
                if response.lost_focus() {
                    ui.data_mut(|d| d.remove::<String>(key));
                    let entered = text.trim();
                    let entered = if entered.is_empty() {
                        Some(Iso::Off)
                    } else {
                        entered
                            .parse::<f32>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .map(Iso::At)
                    };
                    if let Some(entered) = entered {
                        *level = entered;
                    }
                }
            }
            if settings.iso != [Iso::Auto; 3]
                && icon_button(
                    ui,
                    icons::ARROW_COUNTER_CLOCKWISE,
                    "Default iso levels",
                    None,
                )
                .clicked()
            {
                iso = [Iso::Auto; 3];
            }
        });
        self.doc.panels[index].settings.iso = iso;
        ui.add_space(4.0);
    }
}
