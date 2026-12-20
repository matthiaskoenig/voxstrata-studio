//! Volume sources cut bricks (core plus a clamped apron) out of multiscale fields.

use voxstrata_data::volume::{BrickSource, Synthetic, assemble_brick};
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};

fn texel(b: &[f32], i: u32, j: u32, k: u32) -> f32 {
    b[(i + BRICK * (j + BRICK * k)) as usize]
}

/// The value of voxel (x, y, z): every voxel distinct, exact in f32.
fn code(x: u32, y: u32, z: u32) -> f32 {
    (x + 1000 * y + 100_000 * z) as f32
}

#[test]
fn a_brick_is_its_core_plus_an_apron_clamped_at_the_grid() {
    let grid = VolumeGrid {
        dims: [100, 70, 10],
        levels: 1,
        voxel_size: 1.0,
        origin: glam::Vec3::ZERO,
    };
    let fetch = |lo: [u32; 3], hi: [u32; 3]| {
        let mut out = Vec::new();
        for z in lo[2]..hi[2] {
            for y in lo[1]..hi[1] {
                for x in lo[0]..hi[0] {
                    out.push(code(x, y, z));
                }
            }
        }
        Ok(out)
    };
    let b = assemble_brick(
        &grid,
        BrickKey {
            time: 0,
            level: 0,
            brick: [0, 0, 0],
        },
        fetch,
    )
    .unwrap();
    assert_eq!(b.len() as u32, BRICK.pow(3));
    assert_eq!(
        texel(&b, 1, 1, 1),
        code(0, 0, 0),
        "the core starts after the apron"
    );
    assert_eq!(
        texel(&b, 0, 0, 0),
        code(0, 0, 0),
        "the apron repeats the edge of the grid"
    );
    assert_eq!(
        texel(&b, 63, 2, 3),
        code(62, 1, 2),
        "the apron reaches into the next brick"
    );
    assert_eq!(
        texel(&b, 5, 5, 20),
        code(4, 4, 9),
        "beyond the grid the last voxel repeats"
    );
    let b = assemble_brick(
        &grid,
        BrickKey {
            time: 0,
            level: 0,
            brick: [1, 1, 0],
        },
        fetch,
    )
    .unwrap();
    assert_eq!(texel(&b, 0, 0, 1), code(CORE - 1, CORE - 1, 0));
    assert_eq!(
        texel(&b, 1 + 37, 1 + 7, 1),
        code(99, 69, 0),
        "the last voxel of the grid"
    );
    assert_eq!(texel(&b, 60, 60, 1), code(99, 69, 0));
}

#[test]
fn the_synthetic_volume_has_1_6e9_voxels_with_empty_space_and_moves_in_time() {
    let s = Synthetic::new(1170, 6, 50);
    let g = s.grid();
    assert_eq!(g.dims, [1170, 1170, 1170]);
    assert!(u64::from(g.dims[0]).pow(3) > 1_600_000_000);
    assert_eq!(g.bricks(5), [1, 1, 1], "the coarsest level is one brick");
    assert_eq!(s.times(), 50);
    let coarse = s
        .brick(BrickKey {
            time: 0,
            level: 5,
            brick: [0, 0, 0],
        })
        .unwrap();
    let later = s
        .brick(BrickKey {
            time: 25,
            level: 5,
            brick: [0, 0, 0],
        })
        .unwrap();
    let [lo, hi] = s.value_range();
    assert!(coarse.iter().all(|v| (lo..=hi).contains(v)));
    let empty = coarse.iter().filter(|v| **v < 0.02 * hi).count();
    assert!(
        empty > coarse.len() / 4,
        "a quarter or more is empty: {empty}"
    );
    assert!(coarse.iter().any(|v| *v > 0.5 * hi), "and some is bright");
    assert_ne!(coarse, later, "the field moves");
}

#[test]
fn a_sample_is_the_voxel_of_the_brick_holding_it() {
    let s = Synthetic::new(200, 3, 4);
    for (level, voxel) in [(0u8, [0, 0, 0]), (0, [61, 62, 130]), (1, [99, 5, 63])] {
        let brick = s
            .brick(BrickKey {
                time: 2,
                level,
                brick: voxel.map(|v| v / CORE),
            })
            .unwrap();
        let [i, j, k] = voxel.map(|v| v % CORE + 1);
        let want = texel(&brick, i, j, k);
        let got = ready(s.sample(2, level, voxel)).unwrap();
        assert_eq!(
            got.map(f32::to_bits),
            Some(want.to_bits()),
            "{level} {voxel:?}"
        );
    }
}

/// Run a future that is ready at once.
fn ready<T>(f: impl std::future::Future<Output = T>) -> T {
    let mut f = std::pin::pin!(f);
    let waker = std::task::Waker::noop();
    match f.as_mut().poll(&mut std::task::Context::from_waker(waker)) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("the sample waited"),
    }
}
