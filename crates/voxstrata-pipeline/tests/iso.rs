//! Iso-surfaces: the default levels of a colour range, and the surfaces built brick by brick by
//! marching cubes on the GPU, cached, bounded by the triangles the device holds.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_kernels::Kernels;
use voxstrata_pipeline::iso::{ISO_BRICKS, IsoBuilder, default_levels, iso_lod, triangle_limit};
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};
use voxstrata_render::{Gpu, Scale};

fn gpu() -> Gpu {
    pollster::block_on(Gpu::headless()).expect("a GPU (llvmpipe in CI)")
}

/// A ball: the distance from the middle of a grid of `n`^3 voxels of 1 um, one level.
struct Ball(VolumeGrid);

impl Ball {
    fn of_edge(n: u32) -> Arc<dyn BrickSource> {
        Arc::new(Ball(VolumeGrid::new([n; 3], 1, 1.0, Vec3::ZERO)))
    }
}

impl BrickSource for Ball {
    fn grid(&self) -> VolumeGrid {
        self.0
    }
    fn times(&self) -> u32 {
        1
    }
    fn value_range(&self) -> [f32; 2] {
        [0.0, 40.0]
    }
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        let dims = self.0.level_dims(key.level.into());
        let middle = Vec3::from(dims.map(|d| d as f32 / 2.0));
        let mut out = Vec::with_capacity((BRICK * BRICK * BRICK) as usize);
        for k in 0..BRICK {
            for j in 0..BRICK {
                for i in 0..BRICK {
                    let v = [i, j, k].map(|t| t as i64 - 1);
                    let v = [0, 1, 2].map(|a| {
                        (key.brick[a] as i64 * CORE as i64 + v[a]).clamp(0, dims[a] as i64 - 1)
                            as f32
                    });
                    out.push((Vec3::from(v) + 0.5 - middle).length());
                }
            }
        }
        Ok(out)
    }
}

#[test]
fn iso_levels_default_to_25_50_75_percent() {
    assert_eq!(
        default_levels(Scale::Linear { lo: 0.0, hi: 2.0 }),
        Some([0.5, 1.0, 1.5])
    );
    // in a log scale, of the decades: where the colour bar has those colours
    assert_eq!(
        default_levels(Scale::Log {
            lo: 1.0,
            hi: 1000.0
        }),
        Some([5.62, 31.6, 178.0])
    );
    // rounded to 3 digits, or as many more as tell them apart
    let narrow = default_levels(Scale::Linear { lo: 4.99, hi: 5.0 }).expect("levels");
    assert!(narrow[0] < narrow[1] && narrow[1] < narrow[2], "{narrow:?}");
    for (got, want) in narrow.iter().zip([4.9925, 4.995, 4.9975]) {
        assert!((got - want).abs() <= 6e-4, "{narrow:?}");
    }
    // a range of no width gives none
    assert_eq!(default_levels(Scale::Linear { lo: 0.5, hi: 0.5 }), None);
}

#[test]
fn iso_surfaces_are_built_from_the_finest_level_of_at_most_160_bricks() {
    assert_eq!(ISO_BRICKS, 160);
    // 4^3 = 64 bricks at level 0
    assert_eq!(iso_lod(&VolumeGrid::new([248; 3], 3, 1.0, Vec3::ZERO)), 0);
    // 9^3 = 729 at level 0, 5^3 = 125 at level 1
    assert_eq!(iso_lod(&VolumeGrid::new([540; 3], 3, 1.0, Vec3::ZERO)), 1);
}

#[test]
fn a_surface_is_built_brick_by_brick_and_cached() {
    let gpu = gpu();
    let builder = IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(&gpu)));
    let ball = Ball::of_edge(80);
    let result = pollster::block_on(builder.surface(&ball, 0, 0, 20.0, 1_000_000)).unwrap();
    assert!(result.complete);
    assert!(
        result.mesh.indices.len() > 3000,
        "{}",
        result.mesh.indices.len()
    );
    // every vertex lies on the sphere of radius 20 about the middle
    for p in &result.mesh.positions {
        let r = (Vec3::from(*p) - Vec3::splat(40.0)).length();
        assert!((r - 20.0).abs() < 0.2, "{p:?} at {r}");
    }
    // the values the bricks read hold the field's span at the time
    let span = result.span.expect("a span");
    assert!(span[0] < 1.0 && span[1] > 60.0, "{span:?}");
    // asked again: the same surface, not built anew
    let again = pollster::block_on(builder.surface(&ball, 0, 0, 20.0, 1_000_000)).unwrap();
    assert!(Arc::ptr_eq(&result.mesh, &again.mesh));
}

#[test]
fn a_level_outside_the_field_gives_no_triangles() {
    let gpu = gpu();
    let builder = IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(&gpu)));
    let result =
        pollster::block_on(builder.surface(&Ball::of_edge(40), 0, 0, 500.0, 1_000_000)).unwrap();
    assert!(result.complete);
    assert!(result.mesh.indices.is_empty());
    assert!(result.span.is_some());
}

#[test]
fn an_iso_surface_over_the_device_limit_is_told_incomplete() {
    let gpu = gpu();
    let builder = IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(&gpu)));
    let result = pollster::block_on(builder.surface(&Ball::of_edge(80), 0, 0, 20.0, 1000)).unwrap();
    assert!(!result.complete);
    // drawn as far as it fits
    assert_eq!(result.mesh.indices.len(), 3000);
    // the device's limit: its largest buffer over 36 bytes a triangle
    assert_eq!(
        u64::from(triangle_limit(&gpu.caps)),
        (gpu.caps.limits.max_buffer_size / 36).min(u64::from(u32::MAX))
    );
}

/// x, also past the grid's last voxel (a source whose bricks hold values there).
struct Unclamped(VolumeGrid);

impl BrickSource for Unclamped {
    fn grid(&self) -> VolumeGrid {
        self.0
    }
    fn times(&self) -> u32 {
        1
    }
    fn value_range(&self) -> [f32; 2] {
        [0.0, 40.0]
    }
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        let mut out = Vec::with_capacity((BRICK * BRICK * BRICK) as usize);
        for _k in 0..BRICK {
            for _j in 0..BRICK {
                for i in 0..BRICK {
                    out.push((key.brick[0] * CORE + i) as f32 - 0.5);
                }
            }
        }
        Ok(out)
    }
}

#[test]
fn no_surface_lies_past_the_grid() {
    let gpu = gpu();
    let builder = IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(&gpu)));
    let source: Arc<dyn BrickSource> =
        Arc::new(Unclamped(VolumeGrid::new([40; 3], 1, 1.0, Vec3::ZERO)));
    // the plane x = 20 inside, only as far as the grid's last voxels
    let inside = pollster::block_on(builder.surface(&source, 0, 0, 20.0, 1_000_000)).unwrap();
    assert!(!inside.mesh.indices.is_empty());
    for p in &inside.mesh.positions {
        assert!(p.iter().all(|&c| (0.5..=39.5).contains(&c)), "{p:?}");
    }
    // a level the bricks hold only past the grid: nothing
    let past = pollster::block_on(builder.surface(&source, 0, 0, 50.0, 1_000_000)).unwrap();
    assert!(past.mesh.indices.is_empty());
}
