//! The panels of a voxel store: its slice in 2D; the cutaway, the volume or the iso-surfaces in
//! 3D; with the flow, the vessel trees and the bounds.

use glam::Vec3;
use voxstrata_data::schedule::{Priority, Request};
use voxstrata_pipeline::iso::iso_lod;
use voxstrata_render::{
    BoxLayer, Camera, Clip, CutawayLayer, EDGE_MIN_PX, Layer, LayerId, LayerKind, MeshLayer,
    SliceLayer, VolumeLayer, plane_bricks,
};

use super::{
    HELD_IN_PART, IsoDrawn, LUMEN_GREY, NOT_WRITTEN, PanelNote, Presenter, TUBES, TubesShown,
    ViewPort, drawn_from, flat_axis, grid_refused, iso_values, legend_colour, level_for,
    no_iso_note, not_held, orbit, pixels_per_unit, position, raw_range, render_axis, sentence,
    slice_axis, time_text, tubes_layer, tubes_not_drawn, uniform_note,
};
use crate::flow::Plane;
use crate::format::format_count;
use crate::{Document, Iso, Mode3d, Side, ViewKind};

impl Presenter {
    /// Panel `view` of a voxel store: its layers from `first_layer` on, the bricks they need
    /// and what it says; its camera (none: its variable is not open).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn voxel_panel(
        &mut self,
        doc: &Document,
        view: &ViewPort,
        share: u32,
        first_layer: LayerId,
        layers: &mut Vec<Layer>,
        requests: &mut Vec<Request>,
        notes: &mut Vec<PanelNote>,
    ) -> Option<Camera> {
        let panel = &doc.panels[view.panel];
        let (Some(source), Some(&volume)) = (
            self.sources.get(&panel.variable),
            self.ids.get(&panel.variable),
        ) else {
            return None;
        };
        let grid = source.grid();
        let time = Presenter::time_index(doc, source.as_ref());
        // the finest level the store holds at this time: none finer is drawn or read
        let finest = source.finest_level(time);
        let say = |text: String| PanelNote {
            panel: view.panel,
            text,
        };
        if time >= source.written() {
            notes.push(say(NOT_WRITTEN.into()));
        }
        let shown = super::shown_settings(
            &panel.settings,
            self.categories.contains_key(&panel.variable),
        );
        let settings = shown.as_ref();
        let scale = self
            .image_resolved(&panel.variable, settings, source.as_ref(), time)
            .scale;
        let flat = flat_axis(&grid);
        let three_d = settings.view == ViewKind::ThreeD && grid.dims[2] > 1;
        // a grid the device cannot draw draws nothing but its bounds, and says why
        let refused = self.refusal(&panel.variable, &grid);
        if let Some(why) = &refused {
            notes.push(say(grid_refused(&grid, why, None)));
        }
        let camera;
        if three_d {
            camera = orbit(doc, &grid);
            if refused.is_some() {
                if let Some(colour) = self.look.bounds {
                    let (min, max) = grid.bounds();
                    layers.push(Layer {
                        id: first_layer + 1,
                        visible: true,
                        kind: LayerKind::Box(BoxLayer {
                            min,
                            max,
                            color: colour,
                            fill: Default::default(),
                        }),
                    });
                }
                return Some(camera);
            }
            // the level about a voxel a pixel where the view is framed
            let near = level_for(
                f64::from(grid.voxel_size) * f64::from(pixels_per_unit(&camera, view.size)),
                grid.levels,
            );
            if finest > near {
                notes.push(say(not_held(finest)));
            }
            // (drawn coarser where its bricks do not fit in the panel's share)
            let coarser = self.coarser.iter().find(|(id, _)| *id == volume);
            if let Some(&(_, by)) = coarser
                && (flat.is_none() || settings.mode == Mode3d::Cutaway)
            {
                let top = grid.levels.saturating_sub(1) as u8;
                notes.push(say(HELD_IN_PART.into()));
                notes.push(say(drawn_from(
                    near.max(finest).saturating_add(by).min(top),
                )));
            }
            let axis = slice_axis(doc, &grid);
            let clip = doc.shared.clip.then(|| {
                Clip::across(
                    render_axis(axis),
                    position(doc, &grid, axis) as f32,
                    match doc.shared.side {
                        Side::Low => voxstrata_render::Side::Below,
                        Side::High => voxstrata_render::Side::Above,
                    },
                )
            });
            // what fills the grid's box, opaque: its edges are the box's there, and the box's
            // outline is drawn where they are not
            let kept = clip.map_or(
                voxstrata_render::BoxFill::Whole,
                voxstrata_render::BoxFill::Kept,
            );
            let mut fill = voxstrata_render::BoxFill::Nothing;
            // (a time not written draws nothing)
            let written = time < source.written();
            match (settings.mode, flat) {
                (Mode3d::Cutaway, _) => {
                    if written {
                        fill = kept;
                    }
                    layers.push(Layer {
                        id: first_layer,
                        visible: true,
                        kind: LayerKind::Cutaway(CutawayLayer {
                            min_level: finest,
                            volume,
                            time,
                            clip,
                            scale,
                            colormap: settings.colormap.into(),
                            edges: settings.edges_on(false),
                            lumen_grey: LUMEN_GREY,
                            opacity: 1.0,
                            cut_face: true,
                        }),
                    });
                    // the faces are drawn at about a voxel a pixel: their edges show only
                    // where the finest voxels are 4 px or more
                    let px =
                        f64::from(grid.voxel_size) * f64::from(pixels_per_unit(&camera, view.size));
                    let level = level_for(px, grid.levels).max(finest);
                    let px = px * f64::from(1u32 << level);
                    if settings.edges_on(false) && px < f64::from(EDGE_MIN_PX) * 0.999 {
                        notes.push(say(sentence(&format!(
                            "voxel edges hidden: voxels under {} px at level {level}",
                            EDGE_MIN_PX
                        ))));
                    }
                }
                (mode, Some(along)) => notes.push(say(sentence(&format!(
                    "{} more than one layer, and this store is one voxel thick along {}: \
                     the slice view shows it",
                    if mode == Mode3d::Iso {
                        "iso-surfaces need"
                    } else {
                        "the volume view needs"
                    },
                    along.label()
                )))),
                (Mode3d::Volume, None) => {
                    let look = self.look.volume.with(&doc.shared.volume);
                    layers.push(Layer {
                        id: first_layer,
                        visible: true,
                        kind: LayerKind::Volume(VolumeLayer {
                            min_level: finest,
                            volume,
                            time,
                            scale,
                            colormap: settings.colormap.into(),
                            density: look.density,
                            opacity: look.opacity,
                            mode: look.mode,
                            step: look.step,
                            clip,
                        }),
                    });
                }
                (Mode3d::Iso, None) => {
                    if written && doc.shared.tissue_opacity >= 1.0 {
                        fill = kept;
                    }
                    // the boundary, see-through, over the surfaces of the levels
                    layers.push(Layer {
                        id: first_layer,
                        visible: true,
                        kind: LayerKind::Cutaway(CutawayLayer {
                            min_level: finest,
                            volume,
                            time,
                            clip,
                            scale,
                            colormap: settings.colormap.into(),
                            edges: false,
                            lumen_grey: LUMEN_GREY,
                            opacity: doc.shared.tissue_opacity.clamp(0.0, 1.0),
                            cut_face: false,
                        }),
                    });
                    let colormap: voxstrata_render::Colormap = settings.colormap.into();
                    let raw = raw_range(&settings.range, source.as_ref());
                    let auto = settings.iso.contains(&Iso::Auto);
                    let name = panel.variable.as_str();
                    let units = source.units();
                    if auto
                        && let Some(note) = uniform_note(
                            name,
                            &units,
                            raw,
                            &settings.range,
                            &time_text(source.as_ref(), time),
                            [source.written(), source.times()],
                        )
                    {
                        notes.push(say(note));
                    }
                    let lod = iso_lod(&grid).max(finest);
                    let levels = iso_values(&settings.iso, scale, raw);
                    let drawn: Vec<Option<IsoDrawn>> = levels
                        .iter()
                        .map(|&(_, value)| {
                            self.iso
                                .get(&(panel.variable.clone(), time, lod, value.to_bits()))
                                .copied()
                        })
                        .collect();
                    // (until a surface is built, a coarser one stands in for it)
                    let stand_in = |value: f32| {
                        (u32::from(lod) + 1..grid.levels).find_map(|lod| {
                            self.iso
                                .get(&(panel.variable.clone(), time, lod as u8, value.to_bits()))
                                .copied()
                        })
                    };
                    for (&(slot, value), d) in levels.iter().zip(&drawn) {
                        let shown = d.or_else(|| stand_in(value));
                        let Some(d) = shown.filter(|d| d.triangles > 0) else {
                            continue;
                        };
                        layers.push(Layer {
                            id: first_layer + 4 + slot as LayerId,
                            visible: true,
                            kind: LayerKind::Mesh(MeshLayer {
                                mesh: d.mesh,
                                colour: legend_colour(colormap, scale.map(value).unwrap_or(0.0)),
                                clip,
                                lit: true,
                            }),
                        });
                    }
                    if drawn.iter().flatten().any(|d| !d.complete) {
                        notes.push(say(format!(
                            "The iso-surface is incomplete: it has more triangles than the \
                             graphics device holds ({}); those past them are not drawn.",
                            format_count(u64::from(self.triangle_limit))
                        )));
                    }
                    let all: Option<Vec<IsoDrawn>> = drawn.iter().copied().collect();
                    if let Some(all) = all.filter(|a| !a.is_empty())
                        && all.iter().all(|d| d.triangles == 0)
                        && let Some([lo, hi]) = all[0].span
                    {
                        notes.push(say(no_iso_note(
                            name,
                            &units,
                            [f64::from(lo), f64::from(hi)],
                            &time_text(source.as_ref(), time),
                        )));
                    }
                }
            }
            // the flow: its pressure lines and arrows on the cutaway's faces, its lines from the
            // slice's plane
            if flat.is_none() {
                let px =
                    f64::from(grid.voxel_size) * f64::from(pixels_per_unit(&camera, view.size));
                let plane = Plane {
                    axis: render_axis(axis),
                    position: position(doc, &grid, axis) as f32,
                    ideal: level_for(px, grid.levels),
                    px_per_um: pixels_per_unit(&camera, view.size) / view.scale.max(1e-3),
                    three_d: true,
                    cutaway: settings.mode == Mode3d::Cutaway,
                    clip,
                    keep: clip.is_some().then_some(doc.shared.side),
                    time,
                };
                let (flow, said) = self.flow.panel(view.panel, settings, &plane, &self.look);
                notes.extend(said.into_iter().map(say));
                layers.extend(flow.into_iter().map(|(offset, kind)| Layer {
                    id: first_layer + offset,
                    visible: true,
                    kind,
                }));
            }
            if let Some(trees) = &self.vessels {
                let bounds = grid.bounds();
                let shown = TubesShown {
                    id: volume,
                    scale,
                    clip,
                    bounds,
                };
                if let Some(kind) = tubes_layer(doc, settings, trees, &shown) {
                    layers.push(Layer {
                        id: first_layer + TUBES,
                        visible: true,
                        kind,
                    });
                    notes.extend(tubes_not_drawn(trees).map(say));
                }
            }
            if let Some(colour) = self.look.bounds {
                let (min, max) = grid.bounds();
                layers.push(Layer {
                    id: first_layer + 1,
                    visible: true,
                    kind: LayerKind::Box(BoxLayer {
                        min,
                        max,
                        color: colour,
                        fill,
                    }),
                });
            }
        } else {
            let axis = slice_axis(doc, &grid);
            let at = position(doc, &grid, axis) as f32;
            let framing = self.view2d(doc, view).expect("a grid");
            let um_per_px = framing.um_per_point / f64::from(view.scale.max(1e-3));
            let [u, v] = render_axis(axis).in_plane();
            let mut centre = Vec3::ZERO;
            centre[render_axis(axis).index()] = at;
            centre[u] = framing.centre_um[0] as f32;
            centre[v] = framing.centre_um[1] as f32;
            let height = (f64::from(view.size[1].max(1)) * um_per_px) as f32;
            camera = Camera::slice(render_axis(axis), centre, height);
            if refused.is_some() {
                return Some(camera);
            }
            match flat.filter(|f| *f != render_axis(axis)) {
                Some(along) => notes.push(say(sentence(&format!(
                    "this store is one voxel thick along {}: the slice across {} shows it, \
                     not one across {}",
                    along.label(),
                    along.label(),
                    render_axis(axis).label()
                )))),
                None => {
                    let mut slice = SliceLayer {
                        volume,
                        time,
                        axis: render_axis(axis),
                        position: at,
                        level: 0,
                        scale,
                        colormap: settings.colormap.into(),
                        edges: settings.edges_on(false),
                        opacity: doc.shared.tissue_opacity,
                    };
                    let size = (view.size[0].max(1), view.size[1].max(1));
                    let top = grid.levels.saturating_sub(1) as u8;
                    // the level whose voxel is about a pixel (0.5 to 1 px), coarser while
                    // its bricks and the coarsest's do not fit in the panel's share
                    let near = level_for(f64::from(grid.voxel_size) / um_per_px, grid.levels);
                    if finest > near {
                        notes.push(say(not_held(finest)));
                    }
                    let ideal = near.max(finest);
                    let mut level = ideal;
                    let wanted = |level: u8| {
                        let at = SliceLayer { level, ..slice };
                        let mut keys = plane_bricks(&grid, &camera, size, &at);
                        if level != top {
                            let mut coarse = plane_bricks(
                                &grid,
                                &camera,
                                size,
                                &SliceLayer {
                                    level: top,
                                    ..slice
                                },
                            );
                            coarse.append(&mut keys);
                            keys = coarse;
                        }
                        keys
                    };
                    let mut keys = wanted(level);
                    while keys.len() as u64 > u64::from(share) && level < top {
                        level += 1;
                        keys = wanted(level);
                    }
                    if level > ideal {
                        notes.push(say(HELD_IN_PART.into()));
                        notes.push(say(drawn_from(level)));
                    }
                    slice.level = level;
                    let px = f64::from(grid.voxel_size_at(level.into())) / um_per_px;
                    if settings.edges_on(false) && px < f64::from(EDGE_MIN_PX) * 0.999 {
                        notes.push(say(sentence(&format!(
                            "voxel edges hidden: voxels under {} px at level {level}",
                            EDGE_MIN_PX
                        ))));
                    }
                    for key in keys {
                        let request = Request {
                            key,
                            source: volume,
                            priority: Priority::Visible,
                        };
                        if !requests.contains(&request) {
                            requests.push(request);
                        }
                    }
                    layers.push(Layer {
                        id: first_layer,
                        visible: true,
                        kind: LayerKind::Slice(slice),
                    });
                    let plane = Plane {
                        axis: render_axis(axis),
                        position: at,
                        ideal,
                        px_per_um: (1.0 / framing.um_per_point.max(1e-12)) as f32,
                        three_d: false,
                        cutaway: false,
                        clip: None,
                        keep: None,
                        time,
                    };
                    let (flow, said) = self.flow.panel(view.panel, settings, &plane, &self.look);
                    notes.extend(said.into_iter().map(say));
                    layers.extend(flow.into_iter().map(|(offset, kind)| Layer {
                        id: first_layer + offset,
                        visible: true,
                        kind,
                    }));
                }
            }
        }
        Some(camera)
    }
}
