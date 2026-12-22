//! Which pinned points a 3D panel shows: a point behind the faces drawn, or inside what they
//! close, is hidden, as the volume hides it. A pick under each point's marker tells, one at a
//! time per panel, again as its picture changes; until one tells otherwise a point keeps what the
//! last told.

use std::collections::{BTreeSet, VecDeque};

use egui::Rect;
use glam::Vec3;
use voxstrata_doc::present::Presenter;
use voxstrata_render::{Camera, Layer, LayerId, LayerKind, Projection, RenderScene};

use super::Studio;
use super::points::project;
use crate::stage::PendingPick;

/// What a panel knows of the points behind its faces.
#[derive(Default)]
pub(super) struct Hidden {
    /// The numbers of the points hidden.
    hidden: BTreeSet<u8>,
    /// The points as last looked at, and the layers which can hide them.
    pins: Vec<(u8, [f64; 3])>,
    layers: Vec<LayerId>,
    /// Those to look at again, the longest waiting first.
    queue: VecDeque<u8>,
    /// The one looked at: its place and the camera it is seen by.
    pick: Option<(u8, [f64; 3], Camera, PendingPick)>,
}

impl Hidden {
    /// Whether a point is being looked at, or waits for it.
    pub(super) fn busy(&self) -> bool {
        self.pick.is_some() || !self.queue.is_empty()
    }

    /// Whether the point `number` is behind the faces.
    pub(super) fn holds(&self, number: u8) -> bool {
        self.hidden.contains(&number)
    }
}

/// Whether `layer` hides what is behind it: opaque faces. What is seen through (a cloud, the
/// boundary of the iso-surfaces, faded surfaces and vessels) does not, nor do lines and points.
fn hides(layer: &Layer) -> bool {
    layer.visible
        && match &layer.kind {
            LayerKind::Cutaway(c) => c.opacity >= 1.0,
            LayerKind::Fem(f) => f.opacity >= 1.0,
            LayerKind::Tubes(t) => t.opacity >= 1.0,
            LayerKind::Mesh(m) => m.colour[3] >= 1.0,
            _ => false,
        }
}

/// How far `p` is from the eye along the view.
fn depth(camera: &Camera, p: Vec3) -> f32 {
    (p - camera.eye).dot((camera.target - camera.eye).normalize_or_zero())
}

/// The world units a pixel covers at `p`, in a view `height` px high.
fn um_per_px(camera: &Camera, p: Vec3, height: f32) -> f32 {
    let tall = match camera.projection {
        Projection::Perspective { fov_y, .. } => {
            2.0 * depth(camera, p).max(0.0) * (0.5 * fov_y).tan()
        }
        Projection::Orthographic { height, .. } => height.abs(),
    };
    tall / height.max(1.0)
}

impl Studio {
    /// Look which points the picture of panel `index` (`rect` on the screen, `scale` px per
    /// point) hides: where it was drawn again, or the points or its layers are others.
    pub(super) fn follow_hidden(
        &mut self,
        index: usize,
        rect: Rect,
        scale: f32,
        scene: &RenderScene,
        redrawn: bool,
    ) {
        while self.points.hidden.len() <= index {
            self.points.hidden.push(Hidden::default());
        }
        let id = Presenter::view_id(index);
        let Some(view) = scene.views.iter().find(|v| v.id == id) else {
            return;
        };
        let layers: Vec<LayerId> = scene
            .layers
            .iter()
            .filter(|l| view.layers.contains(&l.id) && hides(l))
            .map(|l| l.id)
            .collect();
        let pins: Vec<(u8, [f64; 3])> = self.points.pins.iter().map(|p| (p.number, p.at)).collect();
        let voxel = self.grid.voxel_size;
        let state = &mut self.points.hidden[index];
        if layers.is_empty() || pins.is_empty() {
            *state = Hidden::default();
            return;
        }
        if redrawn || state.pins != pins || state.layers != layers {
            for (number, _) in &pins {
                if !state.queue.contains(number) {
                    state.queue.push_back(*number);
                }
            }
            state
                .hidden
                .retain(|n| pins.iter().any(|(number, _)| number == n));
            state.pins = pins;
            state.layers = layers;
        }
        if let Some((number, at, camera, pick)) = &mut state.pick
            && let Some(hit) = pick.try_get()
        {
            let at = Vec3::from(at.map(|x| x as f32));
            let number = *number;
            // on the face within a voxel, and what the pixel's slant and the depth read give
            let behind = hit.is_some_and(|hit| {
                let room =
                    1.5 * voxel + 2.0 * um_per_px(camera, at, rect.height() * scale) + hit.error;
                depth(camera, hit.position) + room < depth(camera, at)
            });
            state.pick = None;
            if behind {
                state.hidden.insert(number);
            } else {
                state.hidden.remove(&number);
            }
        }
        while state.pick.is_none()
            && let Some(number) = state.queue.pop_front()
        {
            let Some((_, at)) = state.pins.iter().find(|(n, _)| *n == number) else {
                continue;
            };
            let on_screen = project(&view.camera, rect, *at).filter(|p| rect.contains(*p));
            let Some(on_screen) = on_screen else {
                continue;
            };
            let px = (on_screen - rect.min) * scale;
            let pick = self
                .stage
                .pick(id, [px.x as u32, px.y as u32], Some(&state.layers));
            state.pick = Some((number, *at, view.camera, pick));
        }
    }
}
