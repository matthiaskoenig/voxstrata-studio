//! The views: a camera per view, mouse interaction with inertia, and the renderer's texture shown
//! in the view's rect.

use egui::{Pos2, Rect, Response, Sense, TextureId, Ui, Vec2};
use glam::Vec3;
use voxstrata_render::{Camera, Projection, ViewId};

/// The part of the view (in normalized device coordinates, from the centre) the box fills when
/// fitted.
pub const FIT: f32 = 0.72;

/// How a view looks at the volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    /// Free orbit in perspective.
    Orbit,
    /// From above.
    Top,
    /// From the front.
    Front,
}

impl ViewKind {
    /// Its name in the view's title overlay.
    pub fn label(self) -> &'static str {
        match self {
            ViewKind::Orbit => "3D",
            ViewKind::Top => "top",
            ViewKind::Front => "front",
        }
    }
}

/// One view of the volume.
pub struct ViewState {
    /// Its id in the render scene.
    pub id: ViewId,
    /// How it looks at the volume.
    pub kind: ViewKind,
    target: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
    home: (Vec3, f32, f32, f32),
    /// The box the view shows.
    bounds: (Vec3, Vec3),
    /// The aspect the home distance was fitted to.
    fitted: Option<f32>,
    /// Radians per second the camera keeps turning after a release (inertia).
    spin: Vec2,
    /// Whether the camera moved this frame (the volume is drawn at half resolution meanwhile).
    pub moving: bool,
    /// The texture egui shows and the size it was registered at.
    pub texture: Option<(TextureId, (u32, u32))>,
    /// The view's rect in the last frame.
    pub rect: Rect,
}

impl ViewState {
    /// A view of the box `lo..hi`.
    pub fn new(id: ViewId, kind: ViewKind, lo: Vec3, hi: Vec3) -> ViewState {
        let target = (lo + hi) * 0.5;
        let extent = hi - lo;
        // the box fills about two thirds of the view
        let distance = match kind {
            ViewKind::Orbit => extent.length() * 1.6,
            ViewKind::Top => extent.x.max(extent.y) * 1.25 / 0.75,
            ViewKind::Front => extent.x.max(extent.z) * 1.25 / 0.75,
        };
        let (yaw, pitch) = match kind {
            ViewKind::Orbit => (0.7, 0.45),
            ViewKind::Top => (-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2),
            ViewKind::Front => (-std::f32::consts::FRAC_PI_2, 0.0),
        };
        ViewState {
            id,
            kind,
            target,
            distance,
            yaw,
            pitch,
            home: (target, distance, yaw, pitch),
            bounds: (lo, hi),
            fitted: None,
            spin: Vec2::ZERO,
            moving: false,
            texture: None,
            rect: Rect::NOTHING,
        }
    }

    /// Whether it projects orthographically (the axis views).
    pub fn orthographic(&self) -> bool {
        self.kind != ViewKind::Orbit
    }

    /// The height of the view in world units at the target (the orthographic height).
    fn height(&self) -> f32 {
        self.distance * 0.75
    }

    /// The camera now.
    pub fn camera(&self) -> Camera {
        let mut camera = Camera::orbit(self.target, self.distance, self.yaw, self.pitch);
        if self.kind == ViewKind::Top {
            // straight down, y up on screen
            camera.eye = self.target + Vec3::Z * self.distance;
            camera.up = Vec3::Y;
        }
        if self.orthographic() {
            camera.projection = Projection::Orthographic {
                height: self.height(),
                near: self.distance * 0.01,
                far: self.distance * 100.0,
            };
        }
        camera
    }

    /// Screen points per world unit at the target, for a view `height` points tall.
    pub fn points_per_unit(&self, height: f32) -> f32 {
        match self.camera().projection {
            Projection::Perspective { fov_y, .. } => {
                height / (2.0 * self.distance * (fov_y / 2.0).tan())
            }
            Projection::Orthographic { height: h, .. } => height / h,
        }
    }

    /// Back to where it started.
    pub fn reset(&mut self) {
        (self.target, self.distance, self.yaw, self.pitch) = self.home;
        if let Some(aspect) = self.fitted {
            self.fit(aspect);
        }
        self.spin = Vec2::ZERO;
    }

    /// Move to the distance at which the box fills [`FIT`] of a view of `aspect` (width / height)
    /// in its larger direction, and make that home.
    pub fn fit(&mut self, aspect: f32) {
        let (lo, hi) = self.bounds;
        let corners: Vec<Vec3> = (0..8)
            .map(|i| {
                Vec3::new(
                    if i & 1 == 0 { lo.x } else { hi.x },
                    if i & 2 == 0 { lo.y } else { hi.y },
                    if i & 4 == 0 { lo.z } else { hi.z },
                )
            })
            .collect();
        let size = (hi - lo).length().max(1e-6);
        let (mut near, mut far) = (size * 0.01, size * 100.0);
        // the box's extent on screen falls as the distance grows: bisect for FIT
        for _ in 0..60 {
            self.distance = (near * far).sqrt();
            let vp = self.camera().view_proj(aspect);
            let extent = corners
                .iter()
                .map(|c| {
                    let p = vp * c.extend(1.0);
                    if p.w <= 1e-6 {
                        f32::INFINITY
                    } else {
                        (p.x / p.w).abs().max((p.y / p.w).abs())
                    }
                })
                .fold(0.0, f32::max);
            if extent > FIT {
                near = self.distance;
            } else {
                far = self.distance;
            }
        }
        self.distance = far;
        self.home.1 = far;
        self.fitted = Some(aspect);
    }

    /// Whether the view still needs fitting to its first size.
    pub fn needs_fit(&self) -> bool {
        self.fitted.is_none()
    }

    /// Whether it still turns after a release.
    pub fn spinning(&self) -> bool {
        self.spin.length() > 0.02
    }

    /// Mouse and touch: drag turns (orbit views) or pans (others), the secondary button pans,
    /// the wheel zooms; a release keeps the turn going and lets it slow down.
    pub fn interact(&mut self, ui: &Ui, response: &Response) {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let size = response.rect.height().max(1.0);
        let mut moved = false;
        let turn = self.kind == ViewKind::Orbit;
        if response.dragged_by(egui::PointerButton::Primary) && turn {
            let d = response.drag_delta();
            let rate = Vec2::new(-d.x, d.y) * (3.0 / size);
            self.yaw += rate.x;
            self.pitch = (self.pitch + rate.y).clamp(-1.54, 1.54);
            self.spin = rate / dt.max(1e-3);
            moved = d != Vec2::ZERO;
        } else if response.dragged_by(egui::PointerButton::Secondary)
            || (response.dragged_by(egui::PointerButton::Primary) && !turn)
        {
            let d = response.drag_delta();
            let cam = self.camera();
            let forward = (cam.target - cam.eye).normalize();
            let right = forward.cross(Vec3::Z).normalize_or(Vec3::X);
            let up = right.cross(forward);
            let scale = 1.0 / self.points_per_unit(size);
            self.target += (-right * d.x + up * d.y) * scale;
            moved = d != Vec2::ZERO;
        } else if !response.dragged() && self.spinning() {
            self.yaw += self.spin.x * dt;
            self.pitch = (self.pitch + self.spin.y * dt).clamp(-1.54, 1.54);
            // slows to a stop in about half a second
            self.spin *= (-6.0 * dt).exp();
            moved = true;
        }
        if response.drag_started() {
            self.spin = Vec2::ZERO;
        }
        if response.drag_stopped() && ui.input(|i| i.pointer.velocity().length()) < 20.0 {
            self.spin = Vec2::ZERO;
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.distance = (self.distance * (-scroll * 0.002).exp()).max(1e-3);
                moved = true;
            }
        }
        if response.double_clicked() {
            self.reset();
            moved = true;
        }
        self.moving = moved;
    }
}

/// Allocate the view's rect, sensing drags and clicks.
pub fn allocate(ui: &mut Ui) -> (Rect, Response) {
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    (rect, response)
}

/// The size in physical pixels of `rect`.
pub fn pixels(ui: &Ui, rect: Rect) -> (u32, u32) {
    let ppp = ui.pixels_per_point();
    (
        ((rect.width() * ppp).round() as u32).max(1),
        ((rect.height() * ppp).round() as u32).max(1),
    )
}

/// The uv rect of a full texture.
pub fn full_uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The largest |x| or |y| of the box's corners in normalized device coordinates.
    fn extent(view: &ViewState, aspect: f32) -> f32 {
        let vp = view.camera().view_proj(aspect);
        let (lo, hi) = view.bounds;
        (0..8)
            .map(|i| {
                let c = Vec3::new(
                    if i & 1 == 0 { lo.x } else { hi.x },
                    if i & 2 == 0 { lo.y } else { hi.y },
                    if i & 4 == 0 { lo.z } else { hi.z },
                );
                let p = vp * c.extend(1.0);
                (p.x / p.w).abs().max((p.y / p.w).abs())
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn every_view_fits_the_box_to_its_shape() {
        let slab = (Vec3::ZERO, Vec3::new(100.0, 100.0, 20.0));
        let cube = (Vec3::ZERO, Vec3::splat(128.0));
        for (lo, hi) in [slab, cube] {
            for kind in [ViewKind::Orbit, ViewKind::Top, ViewKind::Front] {
                for aspect in [0.6, 1.0, 1.8] {
                    let mut v = ViewState::new(1, kind, lo, hi);
                    v.fit(aspect);
                    let e = extent(&v, aspect);
                    assert!((e - FIT).abs() < 0.01, "{kind:?} at {aspect}: {e}");
                    // reset returns to the fit
                    v.distance *= 3.0;
                    v.reset();
                    assert!((extent(&v, aspect) - FIT).abs() < 0.01);
                }
            }
        }
    }
}
