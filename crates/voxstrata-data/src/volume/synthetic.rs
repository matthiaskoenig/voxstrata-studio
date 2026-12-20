//! A synthetic field of any size: moving blobs and tubes in empty space.

use glam::Vec3;
use voxstrata_render::volume::{BrickKey, VolumeGrid};

use super::{BrickSource, assemble_brick};
use crate::DataError;

/// A cube of `edge`^3 voxels whose values are Gaussian blobs orbiting their centres and tubes
/// turning about theirs, on an empty background: an analytic stand-in for very large results
/// (1170^3 is 1.6e9 voxels), evaluated where a brick is asked for.
#[derive(Debug, Clone)]
pub struct Synthetic {
    edge: u32,
    levels: u32,
    times: u32,
    blobs: Vec<Blob>,
    tubes: Vec<Tube>,
}

#[derive(Debug, Clone, Copy)]
struct Blob {
    centre: Vec3,
    orbit: f32,
    phase: f32,
    sigma: f32,
    peak: f32,
}

#[derive(Debug, Clone, Copy)]
struct Tube {
    centre: Vec3,
    direction: Vec3,
    radius: f32,
}

impl Synthetic {
    /// A cube of `edge` voxels per axis, `levels` levels and `times` output times.
    pub fn new(edge: u32, levels: u32, times: u32) -> Synthetic {
        let mut seed = 0x2545_f491_u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let point =
            |random: &mut dyn FnMut() -> f32| Vec3::new(random(), random(), random()) * 0.7 + 0.15;
        let blobs = (0..24)
            .map(|_| Blob {
                centre: point(&mut random),
                orbit: 0.03 + 0.08 * random(),
                phase: std::f32::consts::TAU * random(),
                sigma: 0.015 + 0.035 * random(),
                peak: 0.4 + 0.6 * random(),
            })
            .collect();
        let tubes = (0..6)
            .map(|_| Tube {
                centre: point(&mut random),
                direction: (Vec3::new(random(), random(), random()) - 0.5).normalize_or(Vec3::Z),
                radius: 0.006 + 0.01 * random(),
            })
            .collect();
        Synthetic {
            edge,
            levels,
            times,
            blobs,
            tubes,
        }
    }

    /// The value at `p` (the unit cube) at time `t` (0..1).
    fn value(&self, p: Vec3, t: f32) -> f32 {
        let angle = std::f32::consts::TAU * t;
        let mut v = 0.0f32;
        for b in &self.blobs {
            let a = angle + b.phase;
            let c = b.centre + Vec3::new(a.cos(), a.sin(), (2.0 * a).sin() * 0.5) * b.orbit;
            let d2 = (p - c).length_squared() / (b.sigma * b.sigma);
            if d2 < 16.0 {
                v += b.peak * (-0.5 * d2).exp();
            }
        }
        let (sin, cos) = (angle * 0.25).sin_cos();
        for tube in &self.tubes {
            // the tube turns about z through its centre
            let d = tube.direction;
            let d = Vec3::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos, d.z);
            let r = p - tube.centre;
            let off = r - d * r.dot(d);
            let d2 = off.length_squared() / (tube.radius * tube.radius);
            if d2 < 16.0 && r.dot(d).abs() < 0.35 {
                v += 0.7 * (-0.5 * d2).exp();
            }
        }
        v.min(1.0)
    }
}

impl BrickSource for Synthetic {
    fn grid(&self) -> VolumeGrid {
        VolumeGrid {
            dims: [self.edge; 3],
            levels: self.levels,
            voxel_size: 1.0,
            origin: Vec3::ZERO,
        }
    }

    fn times(&self) -> u32 {
        self.times
    }

    fn value_range(&self) -> [f32; 2] {
        [0.0, 1.0]
    }

    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        let t = key.time as f32 / self.times.max(1) as f32;
        let scale = (1u32 << key.level) as f32 / self.edge as f32;
        assemble_brick(&self.grid(), key, |lo, hi| {
            let mut out = Vec::new();
            for z in lo[2]..hi[2] {
                for y in lo[1]..hi[1] {
                    for x in lo[0]..hi[0] {
                        let p = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * scale;
                        out.push(self.value(p, t));
                    }
                }
            }
            Ok(out)
        })
    }
}
