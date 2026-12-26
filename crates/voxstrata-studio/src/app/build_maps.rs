//! The maps of the scene in its view before a run: which are shown, their list over the view, and
//! the pictures they are drawn from, whose tiles are read as those of a slide are. Which are shown
//! is the view's: no edit of the scene, and nothing to undo.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use egui::{Color32, Rect, RichText, Sense, Ui};
use glam::Vec3;
use voxstrata_render::{Gpu, Layer, Renderer, SlideId, TileKey};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::form::one_line;
use voxstrata_ui::widgets::{
    Colorbar, Corner, OVERLAY_INSET, format_value, overlay_opaque, switch,
};

use super::legends::{CHROME_GAP, LEGEND_BAR};
use crate::builder::Builder;
use crate::builder::maps::{COLOURS, ReadMap, SceneMap, State};
use crate::builder::scene_view::{SceneView, map_layer};
use crate::open_form::sentence;
use crate::tiles::{TileLoader, malformed};

/// The width of the list where nothing is drawn, points: that of a few words a line.
const ALONE: f32 = 320.0;

/// The least height of the list, points: with less room it covers what stands under it.
const LEAST: f32 = 56.0;

/// What a list's frame takes of its height, points.
const FRAME: f32 = 10.0;

/// The maps of the scene as its view shows them.
#[derive(Default)]
pub(super) struct MapsUi {
    /// Those that are shown, by their ids.
    on: HashSet<String>,
    /// Reads the tiles, once a map is shown.
    tiles: Option<TileLoader>,
    /// The pictures the renderer has.
    pictures: HashMap<SlideId, Arc<ReadMap>>,
    /// Whether tiles are on their way to the view that is drawn.
    waits: bool,
    /// Where their list stands; none where there is none.
    pub(super) place: Option<Rect>,
    /// How high all of it is, points.
    high: f32,
}

/// The box around the maps that can be drawn, um; none without one.
pub(super) fn bounds(builder: &Builder) -> Option<(Vec3, Vec3)> {
    let drawn = builder.scene_maps().iter().filter_map(|m| m.drawn.as_ref());
    let bounds = drawn.map(|map| map.image.bounds_um());
    let all = bounds.reduce(|a, b| {
        let low = [0, 1].map(|k| a[0][k].min(b[0][k]));
        [low, [0, 1].map(|k| a[1][k].max(b[1][k]))]
    });
    let [lo, hi] = all?.map(|[x, y]| Vec3::new(x as f32, y as f32, 0.0));
    Some((lo, hi))
}

impl MapsUi {
    pub(super) fn settled(&self) -> bool {
        !self.waits
    }

    pub(super) fn begin_pass(&mut self) {
        self.waits = false;
    }

    /// Begins anew, for another study.
    pub(super) fn forget(&mut self, renderer: Option<&mut Renderer>) {
        if let Some(renderer) = renderer {
            for id in self.pictures.keys() {
                renderer.remove_slide(*id);
            }
        }
        *self = MapsUi::default();
    }

    /// The maps shown, as layers from the lowest.
    pub(super) fn layers(&self, builder: &Builder) -> Vec<Layer> {
        let maps = builder.scene_maps().iter().enumerate();
        let shown = maps.filter(|(_, map)| self.on.contains(&map.spec.id));
        let stale = builder.scene_stale();
        shown
            .filter_map(|(i, map)| Some(map_layer(i, map.drawn.as_ref()?.id, stale)))
            .collect()
    }

    /// Gives `renderer` the pictures of the maps shown with the tiles that came, and asks for those
    /// it `wants`.
    pub(super) fn follow(
        &mut self,
        ctx: &egui::Context,
        gpu: &Gpu,
        renderer: &mut Renderer,
        builder: &Builder,
        wants: impl FnOnce(&Renderer) -> Vec<(SlideId, TileKey)>,
    ) {
        let drawn = builder.scene_maps().iter();
        let drawn = drawn.filter_map(|map| Some((&map.spec.id, map.drawn.as_ref()?)));
        let drawn: HashMap<SlideId, (&String, &Arc<ReadMap>)> =
            drawn.map(|(name, map)| (map.id, (name, map))).collect();
        if self.tiles.is_none() && !drawn.values().any(|(name, _)| self.on.contains(*name)) {
            return;
        }
        let tiles = self.tiles.get_or_insert_with(TileLoader::new);
        self.pictures.retain(|id, _| {
            let is_kept = drawn.contains_key(id);
            if !is_kept {
                renderer.remove_slide(*id);
                tiles.remove_slide(*id);
            }
            is_kept
        });
        for (id, (name, map)) in drawn {
            let is_on = self.on.contains(name);
            // (one that is switched off has its tiles still, and nothing of its file)
            map.image.keep(is_on);
            if is_on && !self.pictures.contains_key(&id) {
                renderer.add_slide(id, map.image.pyramid());
                tiles.add_slide(id, Some(map.clone()), None);
                self.pictures.insert(id, map.clone());
            }
        }
        for (id, key, tile) in tiles.poll() {
            // (one that failed is said in the list)
            if let Ok(tile) = tile
                && self.pictures.contains_key(&id)
                && !renderer.upload_slide_tile(gpu, id, key, &tile)
            {
                tiles.refuse(id, key, malformed());
            }
        }
        tiles.request(&wants(renderer));
        self.waits = tiles.pending() > 0;
        if self.waits {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    /// Lists the maps at the right of the view `rect`, over which `others` stand, each with its
    /// switch and what there is to say of it.
    pub(super) fn list(
        &mut self,
        ui: &mut Ui,
        builder: &Builder,
        rect: Rect,
        id: egui::Id,
        others: [Option<Rect>; 4],
    ) {
        let maps = builder.scene_maps();
        if maps.is_empty() {
            self.place = None;
            return;
        }
        let width = LEGEND_BAR.min(rect.width() - 2.0 * OVERLAY_INSET - 18.0);
        // (its frame is wider by its margins)
        let left = rect.right() - OVERLAY_INSET - width - 18.0;
        let beside = others.into_iter().flatten().filter(|o| o.right() > left);
        let (above, under): (Vec<Rect>, Vec<Rect>) =
            beside.partition(|other| other.center().y < rect.center().y);
        let top = above.iter().map(|o| o.bottom() + CHROME_GAP);
        let top = top.fold(rect.top() + OVERLAY_INSET, f32::max);
        let bottom = under.iter().map(|o| o.top() - CHROME_GAP);
        let bottom = bottom.fold(rect.bottom() - OVERLAY_INSET, f32::min);
        let most = (bottom - top - FRAME).max(LEAST);
        let room = rect.with_min_y(top - OVERLAY_INSET);
        if let Some(place) = self.place {
            // (the view under it takes no wheel and no click there)
            ui.interact(place, id.with("ground"), Sense::click_and_drag());
        }
        overlay_opaque(ui, room, Corner::TopRight, id, |ui| {
            // (as high as the maps need, and it scrolls where there is less room)
            let high = self.high.clamp(1.0, most);
            let scroll = egui::ScrollArea::vertical().id_salt("maps");
            let scroll = scroll.max_height(high).min_scrolled_height(high);
            let shown = scroll.show(ui, |ui| {
                self.rows(ui, builder, width);
            });
            if (shown.content_size.y - self.high).abs() > 0.5 {
                self.high = shown.content_size.y;
                ui.ctx().request_repaint();
            }
        });
        self.place = voxstrata_ui::widgets::overlay_rect(ui.ctx(), room, Corner::TopRight, id);
    }

    /// Lists the maps where nothing is drawn of the scene: why none of them is.
    pub(super) fn list_alone(&mut self, ui: &mut Ui, builder: &Builder) {
        self.place = None;
        if builder.scene_maps().is_empty() {
            return;
        }
        let room = ui.available_width();
        let width = ALONE.min(room);
        let spacing = ui.spacing().item_spacing;
        ui.horizontal_top(|ui| {
            // (nothing between the margin and the list, which is in the middle)
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(0.5 * (room - width));
            let scroll = egui::ScrollArea::vertical().id_salt("maps alone");
            scroll.show(ui, |ui| {
                ui.spacing_mut().item_spacing = spacing;
                self.rows(ui, builder, width);
            });
        });
    }

    /// Draws the heading of the maps and a row for each.
    fn rows(&mut self, ui: &mut Ui, builder: &Builder, width: f32) {
        ui.vertical(|ui| {
            ui.set_width(width);
            // (as that of the boundaries: `geometry::key_ui`)
            let heading = RichText::new("Maps").weak().size(theme_in(ui).text.small);
            ui.label(heading);
            for (i, map) in builder.scene_maps().iter().enumerate() {
                ui.push_id(i, |ui| self.row(ui, builder, map, width));
            }
        });
    }

    /// The pixels of the maps that are kept in memory.
    pub(super) fn pixels_kept(&self, builder: &Builder) -> usize {
        let drawn = builder.scene_maps().iter().filter_map(|m| m.drawn.as_ref());
        drawn.map(|map| map.image.pixels_kept()).sum()
    }

    /// Draws the switch of `map`, its scale where it is shown, and what there is to say of it.
    fn row(&mut self, ui: &mut Ui, builder: &Builder, map: &SceneMap, width: f32) {
        let name = one_line(&map.spec.id).into_owned();
        let mut on = map.drawn.is_some() && self.on.contains(&map.spec.id);
        ui.horizontal(|ui| {
            let label = format!("Show the map {name}");
            let can_be_shown = map.drawn.is_some();
            let switch = ui.add_enabled_ui(can_be_shown, |ui| switch(ui, &mut on, &label));
            if switch.inner.changed() {
                if on {
                    self.on.insert(map.spec.id.clone());
                } else {
                    self.on.remove(&map.spec.id);
                }
                ui.ctx().request_repaint();
            }
            let word = RichText::new(&name);
            let word = if can_be_shown { word } else { word.weak() };
            ui.add(egui::Label::new(word).truncate());
        });
        let say = |ui: &mut Ui, text: &str| {
            let text = RichText::new(text).small().weak();
            ui.add(egui::Label::new(text).wrap());
        };
        match (&map.state, &map.drawn) {
            (State::Not(why, _), _) => say(ui, why),
            (_, None) => say(ui, "It is being read."),
            (_, Some(read)) if on => {
                let label = format!("{name} [{}]", one_line(&map.spec.units));
                let [least, most] = read.range.map(|v| v as f32);
                let bar = Colorbar {
                    sample: &|t| {
                        let i = (t.clamp(0.0, 1.0) * 255.0).round() as usize;
                        let [r, g, b] = COLOURS.table()[i];
                        Color32::from_rgb(r, g, b)
                    },
                    range: [least, most],
                    label: &label,
                    width,
                    log: false,
                    marks: &[],
                };
                let ends = [least, most].map(format_value);
                let said = format!("{label}: {} to {}", ends[0], ends[1]);
                bar.show(ui).widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, true, said.as_str())
                });
                if read.image.every() > 1 {
                    let every = ordinal(read.image.every());
                    let said = format!("Every {every} pixel is drawn. The range is of all.");
                    say(ui, &said);
                }
                if is_beside(builder.scene_view(), read) {
                    say(ui, "It lies beside the scene.");
                }
                let failed = self.tiles.as_ref().map(TileLoader::failed);
                let mut failed = failed.into_iter().flatten();
                if let Some((.., why)) = failed.find(|(id, ..)| *id == read.id) {
                    let why = sentence(&why.to_string());
                    say(ui, &format!("Some of it cannot be read. {why}"));
                }
            }
            (_, Some(_)) => {}
        }
    }
}

/// Whether nothing of `map` is where the drawing of the scene is.
fn is_beside(view: Option<&SceneView>, map: &ReadMap) -> bool {
    let Some((lo, hi)) = view.and_then(SceneView::bounds) else {
        return false;
    };
    let [from, to] = map.image.bounds_um();
    (0..2).any(|k| from[k] > f64::from(hi[k]) || to[k] < f64::from(lo[k]))
}

/// `n` as it counts: 2nd, 3rd, 4th.
fn ordinal(n: u64) -> String {
    let ending = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{ending}")
}

#[cfg(test)]
mod tests {
    use super::ordinal;

    #[test]
    fn numbers_count() {
        let said = [2, 3, 4, 11, 12, 13, 21, 22, 112].map(ordinal);
        let all = [
            "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "112th",
        ];
        assert_eq!(said, all);
    }
}
