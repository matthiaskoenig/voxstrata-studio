//! Cameras and projections.

use glam::camera::rh::proj::directx;
use glam::{Mat4, Vec3};

/// How a camera projects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Projection {
    /// Perspective with a vertical field of view in radians.
    Perspective {
        /// Vertical field of view (radians).
        fov_y: f32,
        /// Near plane distance.
        near: f32,
        /// Far plane distance.
        far: f32,
    },
    /// Orthographic with the height of the view in world units.
    Orthographic {
        /// Height of the view (world units).
        height: f32,
        /// Near plane distance.
        near: f32,
        /// Far plane distance.
        far: f32,
    },
}

/// A camera in the world frame (micrometres for voxstrata data).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Where the camera is.
    pub eye: Vec3,
    /// What it looks at.
    pub target: Vec3,
    /// Its up direction.
    pub up: Vec3,
    /// How it projects.
    pub projection: Projection,
}

impl Camera {
    /// A perspective camera on a sphere of `distance` around `target`, turned by `yaw` about the
    /// vertical (+z) and raised by `pitch` (radians).
    pub fn orbit(target: Vec3, distance: f32, yaw: f32, pitch: f32) -> Camera {
        let dir = Vec3::new(
            pitch.cos() * yaw.cos(),
            pitch.cos() * yaw.sin(),
            pitch.sin(),
        );
        Camera {
            eye: target + dir * distance,
            target,
            up: Vec3::Z,
            projection: Projection::Perspective {
                fov_y: 0.8,
                near: distance * 0.01,
                far: distance * 100.0,
            },
        }
    }

    /// The projection times the view matrix for a view of `aspect` = width / height, with depth in
    /// wgpu's 0..1.
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let view = glam::camera::rh::view::look_at_mat4(self.eye, self.target, self.up);
        let proj = match self.projection {
            Projection::Perspective { fov_y, near, far } => {
                directx::perspective(fov_y, aspect, near, far)
            }
            Projection::Orthographic { height, near, far } => {
                let w = height * aspect;
                directx::orthographic(-w / 2.0, w / 2.0, -height / 2.0, height / 2.0, near, far)
            }
        };
        proj * view
    }
}
