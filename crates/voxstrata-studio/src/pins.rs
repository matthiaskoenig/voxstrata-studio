//! The pinned points: at most [`MAX_PINS`], each with a number of its own, which it keeps while
//! it is pinned (also when another store opens; a new point takes the lowest free one, a reload
//! numbers them in their order) and which gives it its colour; marked with the number in every
//! panel, hollow on a slice it is off.

use egui::{Color32, Key, Painter, Pos2, Stroke, Ui};
use voxstrata_ui::tokens::{PIN_COLOURS, PIN_INKS};
use voxstrata_ui::{icons, theme_in};

/// The most points pinned at once.
pub const MAX_PINS: usize = 8;

/// The radius of a point's marker, points.
pub const MARKER_RADIUS: f32 = 8.0;

/// Why a click pinned no point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinRefused {
    /// Eight points are pinned.
    Ninth,
    /// The click is not on the mesh.
    OffTheMesh,
    /// The point is beyond the grid's box.
    OffTheGrid,
    /// The iso mode's click found no surface.
    NoSurface,
}

impl PinRefused {
    /// What the window says: what happened, and what to do.
    pub fn text(self) -> &'static str {
        match self {
            PinRefused::Ninth => "At most 8 points: remove one first.",
            PinRefused::OffTheMesh => {
                "That click is not on the mesh, so no point was pinned: click the mesh's surface."
            }
            PinRefused::OffTheGrid => {
                "That click is not on the grid, so no point was pinned: click inside the grid."
            }
            PinRefused::NoSurface => "Click a surface to pin a point.",
        }
    }
}

/// A pinned point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    /// Its number, 1 to [`MAX_PINS`].
    pub number: u8,
    /// Where it is, um.
    pub at: [f64; 3],
    /// How far off the surface it was picked on it may lie, um: the pick's own error
    /// ([`voxstrata_render::Hit::error`]), or a link's rounding; 0 for a point given, and for
    /// one clicked on a mesh (it is pinned where the mesh holds it).
    pub error: f64,
}

/// The pinned points, in the order they were pinned.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pins {
    pins: Vec<Pin>,
    /// The grid's box points must lie in (its faces included), um; none of a mesh, whose
    /// points are placed by its locator.
    grid: Option<([f64; 3], [f64; 3])>,
}

impl Pins {
    /// The box of the grid of the store shown (none: no store, or a mesh, which has no grid);
    /// the points stay.
    pub fn set_grid(&mut self, grid: Option<([f64; 3], [f64; 3])>) {
        self.grid = grid;
    }

    /// Pin `at`, a point given: its number, or why not.
    pub fn add(&mut self, at: [f64; 3]) -> Result<u8, PinRefused> {
        self.add_picked(at, 0.0)
    }

    /// Pin `at`, picked on a surface with the pick's `error` (um): a point that far off the
    /// grid's box at most is put on it (where it is read), one farther refused. Its number, or
    /// why not.
    pub fn add_picked(&mut self, mut at: [f64; 3], error: f64) -> Result<u8, PinRefused> {
        if let Some((lo, hi)) = self.grid {
            if !(0..3).all(|a| at[a] >= lo[a] - error && at[a] <= hi[a] + error) {
                return Err(PinRefused::OffTheGrid);
            }
            for a in 0..3 {
                at[a] = at[a].clamp(lo[a], hi[a]);
            }
        }
        if self.pins.len() >= MAX_PINS {
            return Err(PinRefused::Ninth);
        }
        let number = (1..=MAX_PINS as u8)
            .find(|n| !self.pins.iter().any(|p| p.number == *n))
            .expect("a free number below the most");
        self.pins.push(Pin { number, at, error });
        Ok(number)
    }

    /// Unpin point `number`.
    pub fn remove(&mut self, number: u8) {
        self.pins.retain(|p| p.number != number);
    }

    /// Unpin them all.
    pub fn clear(&mut self) {
        self.pins.clear();
    }

    /// Number them 1, 2, ... in their order (as a reload or a link does).
    pub fn renumber(&mut self) {
        for (i, p) in self.pins.iter_mut().enumerate() {
            p.number = i as u8 + 1;
        }
    }

    /// The points, in their order.
    pub fn iter(&self) -> impl Iterator<Item = &Pin> {
        self.pins.iter()
    }

    /// How many are pinned.
    pub fn len(&self) -> usize {
        self.pins.len()
    }

    /// Whether none is pinned.
    pub fn is_empty(&self) -> bool {
        self.pins.is_empty()
    }

    /// The colour of point `number` on a dark or a light background.
    pub fn colour(number: u8, dark: bool) -> Color32 {
        let (light, on_dark) = PIN_COLOURS[usize::from(number.clamp(1, 8)) - 1];
        if dark { on_dark } else { light }
    }

    /// The ink of the number written on point `number`'s colour.
    pub fn ink(number: u8, dark: bool) -> Color32 {
        let (light, on_dark) = PIN_INKS[usize::from(number.clamp(1, 8)) - 1];
        if dark { on_dark } else { light }
    }
}

/// Draw the marker of point `number` in `colour` at `centre`: a disc with its number, or, where
/// it is off the slice shown (`hollow`), a ring of its colour around it.
pub fn marker(painter: &Painter, centre: Pos2, number: u8, colour: Color32, hollow: bool) {
    let dark = colour == Pins::colour(number, true);
    let font = egui::FontId::proportional(10.0);
    if hollow {
        painter.circle(
            centre,
            MARKER_RADIUS - 1.0,
            voxstrata_ui::tokens::MARK_SCRIM,
            Stroke::new(2.0, colour),
        );
        // (light on the view, where the disc's number is dark on its colour)
        let font = voxstrata_ui::font_over_view(painter.ctx(), font);
        painter.text(
            centre,
            egui::Align2::CENTER_CENTER,
            number.to_string(),
            font,
            colour,
        );
    } else {
        painter.circle(
            centre,
            MARKER_RADIUS,
            colour,
            Stroke::new(1.0, voxstrata_ui::tokens::MARK_HALO),
        );
        painter.text(
            centre,
            egui::Align2::CENTER_CENTER,
            number.to_string(),
            font,
            Pins::ink(number, dark),
        );
    }
}

/// The legend of the points: each with its number and where it is, and a button which removes
/// it (focused by Tab; Delete or Enter removes the point and the focus goes to the next); the
/// point whose entry is hovered or whose button is focused, if any.
pub fn legend(ui: &mut Ui, pins: &mut Pins) -> Option<u8> {
    let t = theme_in(ui);
    let dark = t.is_dark();
    let focus_key = ui.scope_id().with("focus-pin");
    let focus_next: Option<u8> = ui.ctx().data_mut(|d| d.remove_temp(focus_key));
    let mut removed = None;
    let mut highlighted = None;
    let entries: Vec<Pin> = pins.iter().copied().collect();
    for (i, pin) in entries.iter().enumerate() {
        let (response, row_hovered) = ui
            .push_id(("pin", pin.number), |ui| {
                let row = ui.horizontal_top(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                    marker(
                        ui.painter(),
                        rect.center(),
                        pin.number,
                        Pins::colour(pin.number, dark),
                        false,
                    );
                    // where it is, whole: wrapped between its coordinates where the legend is
                    // narrow, the button beside it
                    let spacing = ui.spacing().item_spacing.x;
                    let width = (ui.available_width() - 18.0 - spacing).max(0.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, 18.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(width);
                            ui.add_space(2.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(voxstrata_doc::format::format_point(
                                        pin.at,
                                    ))
                                    .monospace()
                                    .size(t.text.small),
                                )
                                .wrap(),
                            );
                        },
                    );
                    let button = ui
                        .add(
                            egui::Button::new(icons::X)
                                .frame(false)
                                .min_size(egui::vec2(18.0, 18.0)),
                        )
                        .on_hover_text("Remove");
                    let label = format!("Remove point {}", pin.number);
                    button.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                    });
                    button
                });
                let hovered = row.response.contains_pointer();
                (row.inner, hovered)
            })
            .inner;
        if focus_next == Some(pin.number) {
            response.request_focus();
        }
        let delete = response.has_focus()
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Delete));
        if response.clicked() || delete {
            removed = Some((i, pin.number, response.has_focus()));
        }
        if row_hovered || response.hovered() || response.has_focus() {
            highlighted = Some(pin.number);
        }
    }
    if let Some((i, number, focused)) = removed {
        pins.remove(number);
        if focused {
            // the focus goes to the next entry (the one before, where it was the last)
            let next = entries
                .get(i + 1)
                .or_else(|| i.checked_sub(1).and_then(|j| entries.get(j)));
            if let Some(next) = next {
                ui.ctx().data_mut(|d| d.insert_temp(focus_key, next.number));
            }
        }
        ui.ctx().request_repaint();
    }
    highlighted
}
