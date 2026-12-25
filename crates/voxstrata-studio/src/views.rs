//! The 3D panels: an orbit camera each, mouse interaction with inertia, and the renderer's texture
//! shown in the panel's rect.

use egui::{Pos2, Rect, Response, TextureId, Ui, Vec2};
use glam::Vec3;
use voxstrata_render::{Camera, Projection};

/// The part of the view (in normalized device coordinates, from the centre) the box fills when
/// fitted.
pub const FIT: f32 = 0.72;

/// The orbit of a 3D panel.
pub struct ViewState {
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
    /// Whether the camera is where the user (or a link) put it, not where it was fitted: a
    /// link holds it then.
    touched: bool,
    /// The camera of a link, taken once the view is fitted (its home stays the fitted one).
    restored: Option<voxstrata_doc::CameraState>,
    /// The texture egui shows and the target's view it was registered from.
    pub texture: Option<(TextureId, wgpu::TextureView)>,
    /// The view's rect in the last frame.
    pub rect: Rect,
}

impl ViewState {
    /// An orbit about the box `lo..hi`.
    pub fn new(lo: Vec3, hi: Vec3) -> ViewState {
        let target = (lo + hi) * 0.5;
        // the box fills about two thirds of the view
        let distance = (hi - lo).length() * 1.6;
        let (yaw, pitch) = (0.7, 0.45);
        ViewState {
            target,
            distance,
            yaw,
            pitch,
            home: (target, distance, yaw, pitch),
            bounds: (lo, hi),
            fitted: None,
            spin: Vec2::ZERO,
            moving: false,
            touched: false,
            restored: None,
            texture: None,
            rect: Rect::NOTHING,
        }
    }

    /// The camera now.
    pub fn camera(&self) -> Camera {
        Camera::orbit(self.target, self.distance, self.yaw, self.pitch)
    }

    /// Turn as `other` is turned (the 3D panels share one camera): its target, distance,
    /// angles, inertia and home.
    pub fn follow(&mut self, other: &ViewState) {
        self.target = other.target;
        self.distance = other.distance;
        self.yaw = other.yaw;
        self.pitch = other.pitch;
        self.spin = other.spin;
        self.home = other.home;
        self.fitted = other.fitted;
        self.moving = other.moving;
        self.touched = other.touched;
        self.restored = other.restored;
    }

    /// The camera as the document keeps it: the target in um, the angles in degrees (the yaw
    /// within (-180, 180]).
    pub fn state(&self) -> voxstrata_doc::CameraState {
        let mut yaw = f64::from(self.yaw.to_degrees()).rem_euclid(360.0);
        if yaw > 180.0 {
            yaw -= 360.0;
        }
        voxstrata_doc::CameraState {
            target: self.target.to_array().map(f64::from),
            yaw,
            pitch: f64::from(self.pitch.to_degrees()),
            distance: f64::from(self.distance),
        }
    }

    /// Take the camera `state` (a link's): at once where the view is fitted, else once it is.
    pub fn restore(&mut self, state: voxstrata_doc::CameraState) {
        self.restored = Some(state);
        if self.fitted.is_some() {
            self.take_restored();
        }
    }

    fn take_restored(&mut self) {
        if let Some(c) = self.restored.take() {
            self.target = Vec3::from(c.target.map(|v| v as f32));
            self.distance = (c.distance as f32).max(1e-3);
            self.yaw = (c.yaw as f32).to_radians();
            self.pitch = (c.pitch as f32).to_radians().clamp(-1.54, 1.54);
            self.spin = Vec2::ZERO;
            self.touched = true;
        }
    }

    /// Whether the camera is where the user or a link put it (else it is the fitted one, which
    /// a link leaves out).
    pub fn touched(&self) -> bool {
        self.touched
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
        self.restored = None;
        if let Some(aspect) = self.fitted {
            self.fit(aspect);
        }
        self.spin = Vec2::ZERO;
        self.touched = false;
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
        self.take_restored();
    }

    /// Fit the view to `aspect` (width / height) where it is not fitted to it: at first, and
    /// whenever its shape changes. A camera nobody moved is then the fitted one of that shape,
    /// whatever shapes the view had before (a link leaves such a camera out, and a window of
    /// the same size opened on the link shows the same picture); a camera the user or a link
    /// put stays where it is, and its home is the fit of the new shape.
    pub fn fit_to(&mut self, aspect: f32) {
        match self.fitted {
            Some(at) if (at - aspect).abs() <= 1e-5 * aspect.abs() => {}
            Some(_) if self.touched => {
                let put = (self.target, self.distance, self.yaw, self.pitch);
                (self.target, self.distance, self.yaw, self.pitch) = self.home;
                self.fit(aspect);
                (self.target, self.distance, self.yaw, self.pitch) = put;
            }
            _ => self.fit(aspect),
        }
    }

    /// Keep turning about the vertical at `rate` radians a second (as after a release, without
    /// slowing down): the benchmark's interaction.
    pub fn keep_turning(&mut self, rate: f32) {
        self.spin = Vec2::new(rate, 0.0);
    }

    /// Whether it still turns after a release.
    pub fn spinning(&self) -> bool {
        self.spin.length() > 0.02
    }

    /// Turn as a drag by `d` points does on a view `size` points tall; the rate, radians each
    /// point.
    fn turn_by(&mut self, d: Vec2, size: f32) -> Vec2 {
        let rate = Vec2::new(-d.x, d.y) * (3.0 / size);
        self.yaw += rate.x;
        self.pitch = (self.pitch + rate.y).clamp(-1.54, 1.54);
        rate
    }

    /// Pan as a drag by `d` points does on a view `size` points tall: the target follows the
    /// pointer.
    fn pan_by(&mut self, d: Vec2, size: f32) {
        let cam = self.camera();
        let forward = (cam.target - cam.eye).normalize();
        let right = forward.cross(Vec3::Z).normalize_or(Vec3::X);
        let up = right.cross(forward);
        let scale = 1.0 / self.points_per_unit(size);
        self.target += (-right * d.x + up * d.y) * scale;
    }

    /// The mouse, touch and the view's keys ([`crate::input::view_keys`]): a drag (of one
    /// finger) turns, a drag with Shift held or of the secondary button pans, two fingers pan
    /// and pinch, the wheel zooms, a double click (or tap) resets; a release keeps the turn going
    /// and lets it slow down. The arrows turn as a drag of [`crate::input::KEY_POINTS`], with
    /// Shift they pan as far, + and - zoom, Home or 0 resets.
    pub fn interact(&mut self, ui: &Ui, response: &Response) {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let size = response.rect.height().max(1.0);
        let keys = crate::input::view_keys(ui, response);
        let two = crate::input::two_fingers(ui, response);
        let shift = ui.input(|i| i.modifiers.shift);
        let mut moved = false;
        if let Some((_, by)) = two {
            // two fingers: the first one's drag turns nothing
            self.spin = Vec2::ZERO;
            if by != Vec2::ZERO {
                self.pan_by(by, size);
                moved = true;
            }
        } else if response.dragged_by(egui::PointerButton::Primary) && !shift {
            let d = response.drag_delta();
            let rate = self.turn_by(d, size);
            self.spin = rate / dt.max(1e-3);
            moved = d != Vec2::ZERO;
        } else if response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Primary)
        {
            let d = response.drag_delta();
            self.spin = Vec2::ZERO;
            self.pan_by(d, size);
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
        if response.hovered() || two.is_some() {
            // the wheel, and a pinch (or the wheel with Ctrl or Cmd held, which egui reads as one)
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            if scroll != 0.0 || pinch != 1.0 {
                self.distance = (self.distance * (-scroll * 0.002).exp() / pinch).max(1e-3);
                moved = true;
            }
        }
        if keys.arrows != Vec2::ZERO {
            let d = keys.arrows * crate::input::KEY_POINTS;
            self.spin = Vec2::ZERO;
            if keys.shift {
                self.pan_by(d, size);
            } else {
                self.turn_by(d, size);
            }
            moved = true;
        }
        if keys.zoom != 0 {
            self.distance = (self.distance / crate::input::ZOOM_STEP.powi(keys.zoom)).max(1e-3);
            moved = true;
        }
        if response.double_clicked() || keys.fit {
            self.reset();
            moved = true;
        } else if moved {
            self.touched = true;
        }
        self.moving = moved;
    }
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

/// The resolution a moving 3D view draws its volumes at: from the frame times, the scale whose
/// frames meet the target (16.7 ms on a discrete GPU, 33 ms on an integrated one), assuming a
/// frame's time grows with the volume's pixels; at rest the host draws at full resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaleController {
    target_ms: f32,
    scale: f32,
}

impl ScaleController {
    /// The coarsest scale.
    pub const MIN: f32 = 0.25;

    /// A controller aiming at frames of `target_ms`, starting at full resolution.
    pub fn new(target_ms: f32) -> ScaleController {
        ScaleController {
            target_ms,
            scale: 1.0,
        }
    }

    /// The controller of an adapter of `class`: 60 frames a second on a discrete GPU, 30 on
    /// the others.
    pub fn for_class(class: voxstrata_render::AdapterClass) -> ScaleController {
        match class {
            voxstrata_render::AdapterClass::Discrete => ScaleController::new(16.7),
            _ => ScaleController::new(33.3),
        }
    }

    /// The scale of the next frame, after one of `frame_ms` drawn at the current scale (none
    /// measured, 0, keeps it).
    pub fn next(&mut self, frame_ms: f32) -> f32 {
        if frame_ms.is_nan() || frame_ms <= 0.0 {
            return self.scale;
        }
        // pixels in proportion to the time, a tenth under the target; a step halfway there (in
        // the ratio) so that one slow frame does not halve the picture
        let wanted = self.scale * (0.9 * self.target_ms / frame_ms).sqrt();
        let next = (self.scale * (wanted / self.scale).sqrt()).clamp(Self::MIN, 1.0);
        self.scale = if next > 0.98 { 1.0 } else { next };
        self.scale
    }

    /// The current scale.
    pub fn scale(&self) -> f32 {
        self.scale
    }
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
    fn a_view_of_another_shape_is_fitted_again_where_nobody_moved_it() {
        let (lo, hi) = (Vec3::ZERO, Vec3::new(100.0, 100.0, 20.0));
        let fresh = |aspect: f32| {
            let mut v = ViewState::new(lo, hi);
            v.fit_to(aspect);
            v
        };
        // fitted to its first shape, then of another: as a view which starts with that one
        let mut v = fresh(1.6);
        v.fit_to(0.7);
        assert_eq!(v.state(), fresh(0.7).state());
        assert!(!v.touched());
        // moved by the user it stays where it was put, and its home is the fit of its shape
        let mut v = fresh(1.6);
        v.restore(voxstrata_doc::CameraState {
            target: [10.0, 20.0, 5.0],
            yaw: 30.0,
            pitch: 20.0,
            distance: 400.0,
        });
        let put = v.state();
        v.fit_to(0.7);
        assert_eq!(v.state(), put);
        assert!(v.touched());
        v.reset();
        assert_eq!(v.state(), fresh(0.7).state());
        // the same shape again changes nothing
        let mut v = fresh(1.6);
        v.distance *= 2.0;
        v.fit_to(1.6);
        assert!((extent(&v, 1.6) - FIT).abs() > 0.1);
    }

    #[test]
    fn the_orbit_fits_the_box_to_its_shape() {
        let slab = (Vec3::ZERO, Vec3::new(100.0, 100.0, 20.0));
        let cube = (Vec3::ZERO, Vec3::splat(128.0));
        for (lo, hi) in [slab, cube] {
            for aspect in [0.6, 1.0, 1.8] {
                let mut v = ViewState::new(lo, hi);
                v.fit(aspect);
                let e = extent(&v, aspect);
                assert!((e - FIT).abs() < 0.01, "at {aspect}: {e}");
                // reset returns to the fit
                v.distance *= 3.0;
                v.reset();
                assert!((extent(&v, aspect) - FIT).abs() < 0.01);
            }
        }
    }
}

#[cfg(test)]
mod scale_tests {
    use super::ScaleController;

    /// A view whose frame takes `base` ms plus `full` ms for the volume at full resolution,
    /// in proportion to its pixels.
    fn settle(controller: &mut ScaleController, base: f32, full: f32) -> (f32, f32) {
        let mut scale = 1.0;
        let mut frame = base + full;
        for _ in 0..40 {
            scale = controller.next(frame);
            frame = base + full * scale * scale;
        }
        (scale, frame)
    }

    #[test]
    fn the_scale_controller_meets_the_frame_budget() {
        // a discrete GPU's 16.7 ms: a heavy volume is drawn coarser until the frame fits
        let mut dgpu = ScaleController::new(16.7);
        let (scale, frame) = settle(&mut dgpu, 4.0, 40.0);
        assert!(frame <= 16.7, "{frame} ms at scale {scale}");
        assert!(
            frame >= 0.7 * 16.7,
            "the budget is used: {frame} ms at scale {scale}"
        );
        // an integrated GPU's 33 ms holds more of it
        let mut igpu = ScaleController::new(33.3);
        let (finer, frame) = settle(&mut igpu, 4.0, 40.0);
        assert!(
            frame <= 33.3 && finer > scale,
            "{frame} ms at scale {finer}"
        );
        // a light volume is drawn whole
        let mut light = ScaleController::new(16.7);
        assert_eq!(settle(&mut light, 2.0, 6.0).0, 1.0);
        // one too heavy for any scale stops at the coarsest
        let mut heavy = ScaleController::new(16.7);
        assert_eq!(settle(&mut heavy, 20.0, 400.0).0, ScaleController::MIN);
        // a frame of no time (no sample yet) keeps the scale
        let mut idle = ScaleController::new(16.7);
        assert_eq!(idle.next(0.0), 1.0);
    }
}
