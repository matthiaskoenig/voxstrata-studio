//! Pressure lines and flow arrows on a slice, flow lines through the bricks: the slice's values
//! read from the bricks crossing its plane, about ten round levels, no line inside a region of
//! one value, arrows on a grid of 10 um thinned by powers of two, none at zero velocity or on the
//! border, in-plane on a slice and coloured by the whole speed.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_pipeline::arrows::{self, VectorSource};
use voxstrata_pipeline::contours::{lines_on_slice, pressure_levels};
use voxstrata_pipeline::slice::{SliceValues, SliceValues3, read_slice};
use voxstrata_render::Axis;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};

/// A field of `dims` voxels of `voxel` um from the origin of the value `f(centre)` (um).
struct Field {
    grid: VolumeGrid,
    f: fn(Vec3) -> f32,
}

impl Field {
    fn of(dims: [u32; 3], voxel: f32, f: fn(Vec3) -> f32) -> Arc<dyn BrickSource> {
        Arc::new(Field {
            grid: VolumeGrid::new(dims, 2, voxel, Vec3::ZERO),
            f,
        })
    }
}

impl BrickSource for Field {
    fn grid(&self) -> VolumeGrid {
        self.grid
    }
    fn times(&self) -> u32 {
        1
    }
    fn value_range(&self) -> [f32; 2] {
        [0.0, 1.0]
    }
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        let dims = self.grid.level_dims(key.level.into());
        let size = self.grid.voxel_size_at(key.level.into());
        let mut out = Vec::with_capacity((BRICK * BRICK * BRICK) as usize);
        for k in 0..BRICK {
            for j in 0..BRICK {
                for i in 0..BRICK {
                    let v = [i, j, k].map(|t| t as i64 - 1);
                    let c = [0, 1, 2].map(|a| {
                        ((key.brick[a] as i64 * CORE as i64 + v[a]).clamp(0, dims[a] as i64 - 1)
                            as f32
                            + 0.5)
                            * size
                    });
                    out.push((self.f)(Vec3::from(c)));
                }
            }
        }
        Ok(out)
    }
}

/// A slice across z of `width` x `height` voxels of 1 um from the origin of the value `f(x, y)`.
fn slice(width: u32, height: u32, f: impl Fn(f64, f64) -> f32) -> SliceValues {
    let mut values = Vec::new();
    for j in 0..height {
        for i in 0..width {
            values.push(f(f64::from(i) + 0.5, f64::from(j) + 0.5));
        }
    }
    SliceValues {
        values,
        width,
        height,
        origin_um: [0.5, 0.5, 0.0],
        step_um: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    }
}

/// A velocity of `v(x, y)` on a slice across z of 200 x 200 um.
fn velocity(v: impl Fn(f64, f64) -> [f32; 3]) -> SliceValues3 {
    SliceValues3 {
        x: slice(200, 200, |x, y| v(x, y)[0]),
        y: slice(200, 200, |x, y| v(x, y)[1]),
        z: slice(200, 200, |x, y| v(x, y)[2]),
    }
}

#[test]
fn pressure_lines_are_about_ten_round_levels() {
    let (step, levels) = pressure_levels(0.0, 1000.0);
    assert_eq!(step, 100.0);
    assert_eq!(
        levels,
        (1..10).map(|k| f64::from(k) * 100.0).collect::<Vec<_>>()
    );
    // a step of 1, 2, 2.5 or 5 times a power of ten; never a level on a bound
    let (step, levels) = pressure_levels(-12.0, 13.0);
    assert_eq!(step, 2.5);
    assert_eq!(levels.first(), Some(&-10.0));
    assert_eq!(levels.last(), Some(&12.5));
    let (step, levels) = pressure_levels(1180.0, 1205.0);
    assert_eq!(step, 2.5);
    assert!(levels.iter().all(|l| *l > 1180.0 && *l < 1205.0));
    assert!((8..=12).contains(&levels.len()), "{levels:?}");
    // a range of one value has none
    assert!(pressure_levels(3.0, 3.0).1.is_empty());
}

#[test]
fn none_inside_constant_regions() {
    // 5 left of x = 20, rising by 1 per um right of it; no value above y = 30
    let s = slice(40, 40, |x, y| {
        if y > 30.0 {
            f32::NAN
        } else if x < 20.0 {
            5.0
        } else {
            5.0 + (x - 20.0) as f32
        }
    });
    let lines = lines_on_slice(&s, &[5.0, 10.0]);
    assert!(!lines.is_empty());
    for [a, b] in &lines {
        // along y on the plane, at x = 25.5 (10) or on the border of the plateau
        assert_eq!(a[2], 0.0);
        assert!((a[0] - b[0]).abs() < 1e-4, "{a:?} {b:?}");
        assert!(a[0] >= 19.5, "none inside the plateau: {a:?}");
        // none beside a voxel without a value
        assert!(a[1] <= 30.5 && b[1] <= 30.5, "{a:?} {b:?}");
    }
    assert!(lines.iter().any(|[a, _]| (a[0] - 25.0).abs() < 1e-4));
    // the lines lie on the slice's plane in the world
    let mut across = s.clone();
    across.origin_um = [7.0, 0.5, 0.5];
    across.step_um = [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let [a, _] = lines_on_slice(&across, &[10.0])[0];
    assert_eq!(a[0], 7.0);
    assert!((a[1] - 25.0).abs() < 1e-4, "{a:?}");
}

#[test]
fn arrows_thin_by_powers_of_two_when_zoomed_out() {
    let field = velocity(|_, _| [1.0, 0.0, 0.0]);
    let spacing = |px_per_um: f32| arrows::spacing(px_per_um, 10.0, 24.0);
    assert_eq!(spacing(2.4), 10.0);
    assert_eq!(spacing(2.0), 20.0);
    assert_eq!(spacing(0.5), 80.0);
    for px_per_um in [2.4, 0.5] {
        let s = spacing(px_per_um);
        let shown = arrows::grid(&field, 10.0, px_per_um, 24.0).arrows;
        // on the grid anchored at the origin, a spacing apart
        for a in shown.iter() {
            assert_eq!((f64::from(a.at.x) / s).fract(), 0.0, "{a:?}");
            assert_eq!((f64::from(a.at.y) / s).fract(), 0.0, "{a:?}");
            assert_eq!(a.at.z, 0.0);
        }
        let per_row = (200.0 / s).ceil() as usize - 1;
        assert_eq!(shown.len(), per_row * per_row, "{s} um apart");
        // all as fast, all full length: 0.8 of the spacing
        assert!(
            (shown[0].length - 0.8 * s as f32).abs() < 1e-3,
            "{}",
            shown[0].length
        );
    }
}

#[test]
fn no_arrow_at_zero_velocity_or_on_the_border() {
    // still left of x = 100, no tissue above y = 143
    let field = velocity(|x, y| {
        if y > 143.0 {
            [f32::NAN; 3]
        } else if x < 100.0 {
            [0.0; 3]
        } else {
            [0.0, 1.0, 0.0]
        }
    });
    let shown = arrows::grid(&field, 10.0, 2.4, 24.0).arrows;
    assert!(!shown.is_empty());
    for a in shown.iter() {
        // (a point on a voxel's face takes the voxel above it)
        assert!(a.at.x >= 100.0, "no arrow where it is still: {a:?}");
        assert!(a.at.y < 143.0, "none off the tissue: {a:?}");
        // at most twice the distance to the border along it, either way
        let to_border = (143.0f32 - a.at.y).min(a.at.y);
        assert!(a.length <= 2.0 * to_border + 1e-3, "{a:?}");
    }
    // the row next to the tissue's border is short
    let edge = shown.iter().find(|a| a.at.y == 140.0).unwrap();
    assert!(edge.length <= 6.0 && edge.length > 4.0, "{edge:?}");
    // a point on the grid's border has none
    assert!(shown.iter().all(|a| a.at.y > 0.0 && a.at.x < 200.0));
}

#[test]
fn an_arrow_on_a_slice_is_its_in_plane_projection_coloured_by_whole_speed() {
    let field = velocity(|_, _| [3.0, 4.0, 12.0]);
    let shown = arrows::grid(&field, 10.0, 2.4, 24.0);
    let a = shown.arrows[0];
    assert!((a.dir - Vec3::new(0.6, 0.8, 0.0)).length() < 1e-5, "{a:?}");
    assert_eq!(a.speed, 13.0);
    // its length that of the speed in its plane (5): as fast as all, full length
    assert_eq!(shown.full, 5.0);
    assert!((a.length - 8.0).abs() < 1e-3, "{}", a.length);
    // straight across the plane: none
    let across = velocity(|_, _| [0.0, 0.0, 2.0]);
    assert!(arrows::grid(&across, 10.0, 2.4, 24.0).arrows.is_empty());
}

#[test]
fn arrows_are_full_length_from_the_95th_percentile_of_their_speeds() {
    // speeds of 1 to 19 um/s across x, and hot spots of 10 mm/s on the last row
    let field = velocity(|x, y| {
        let speed = if y > 185.0 && x < 100.0 {
            1e4
        } else {
            (x / 10.0) as f32
        };
        [speed, 0.0, 0.0]
    });
    let shown = arrows::grid(&field, 10.0, 2.4, 24.0);
    let mut speeds: Vec<f32> = shown.arrows.iter().map(|a| a.speed).collect();
    speeds.sort_by(f32::total_cmp);
    // the speed as fast as 95 % of the arrows (the nearest rank), not the hot spot's
    let rank = (0.95 * speeds.len() as f32).ceil() as usize - 1;
    assert_eq!(shown.full, speeds[rank]);
    assert!(shown.full < 100.0, "{}", shown.full);
    let v0 = shown.full / 100.0;
    for a in shown.arrows.iter() {
        // a ln(1 + v / v0), 0.8 of the spacing from the 95th percentile on (the hot spot too)
        let expected = 8.0 * (1.0f32 + a.speed.min(shown.full) / v0).ln() / 101f32.ln();
        assert!((a.length - expected).abs() < 1e-3, "{a:?} {expected}");
    }
    // the arrows of the middling speeds are long enough to read their direction
    let middle = shown
        .arrows
        .iter()
        .find(|a| a.at.x == 90.0 && a.at.y == 100.0)
        .unwrap();
    assert!(middle.length > 0.5 * 8.0, "{middle:?}");
}

#[test]
fn a_slice_is_read_from_the_bricks_crossing_its_plane() {
    // 70 x 9 x 5 voxels of 2 um: two bricks along x; the value x + 100 y + 1000 z
    let source = Field::of([70, 9, 5], 2.0, |c| c.x + 100.0 * c.y + 1000.0 * c.z);
    let s = pollster::block_on(read_slice(source.as_ref(), 0, 0, Axis::Z, 4.5)).unwrap();
    assert_eq!((s.width, s.height), (70, 9));
    // the voxels of z index 2 (4 to 6 um), centres at 1, 3, 5 ... um; on the plane at 4.5
    assert_eq!(s.origin_um, [1.0, 1.0, 4.5]);
    assert_eq!(s.step_um, [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]]);
    assert_eq!(s.values[0], 1.0 + 100.0 + 5000.0);
    assert_eq!(s.values[69 + 70 * 8], 139.0 + 1700.0 + 5000.0);
    // across x: y to the right, z up
    let s = pollster::block_on(read_slice(source.as_ref(), 0, 1, Axis::X, 100.0)).unwrap();
    assert_eq!((s.width, s.height), (5, 3));
    assert_eq!(s.step_um, [[0.0, 4.0, 0.0], [0.0, 0.0, 4.0]]);
    assert_eq!(s.origin_um, [100.0, 2.0, 2.0]);
}

#[test]
fn flow_lines_follow_the_velocity_and_stop_where_it_has_no_value() {
    // flow along x of 2 um/s; no tissue past x = 60
    let vx = Field::of(
        [40, 20, 20],
        2.0,
        |c| if c.x > 60.0 { f32::NAN } else { 2.0 },
    );
    let zero = Field::of(
        [40, 20, 20],
        2.0,
        |c| if c.x > 60.0 { f32::NAN } else { 0.0 },
    );
    let field = VectorSource {
        x: vx,
        y: zero.clone(),
        z: zero,
    };
    let seeds = [Vec3::new(30.0, 20.0, 20.0)];
    let lines =
        pollster::block_on(arrows::lines_from_slice(&field, 0, 0, &seeds, 256, None)).unwrap();
    assert!(!lines.is_empty());
    for s in lines.iter() {
        assert!(
            (s.a.y - 20.0).abs() < 1e-3 && (s.a.z - 20.0).abs() < 1e-3,
            "{s:?}"
        );
        assert_eq!(s.value, 2.0);
    }
    let xs: Vec<f32> = lines.iter().flat_map(|s| [s.a.x, s.b.x]).collect();
    let (lo, hi) = xs
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    // both ways from the seed: back to the grid's border, on to the tissue's
    assert!(lo < 2.0, "{lo}");
    assert!(hi > 56.0 && hi <= 61.0, "{hi}");
    // the seeds of a slice: 16 x 16 in the middles of its cells
    let seeds = arrows::seeds(
        &VolumeGrid::new([40, 20, 20], 1, 2.0, Vec3::ZERO),
        Axis::Z,
        7.0,
        16,
    );
    assert_eq!(seeds.len(), 256);
    assert_eq!(seeds[0], Vec3::new(2.5, 1.25, 7.0));
}

#[test]
fn a_boundary_tag_is_outlined_where_the_field_ends_from_its_own_side() {
    use voxstrata_data::TagKind;
    use voxstrata_pipeline::contours::tag_outlines;
    // 4 x 3 voxels of 1 um: the domain the left two columns (x < 2); a vein's wall (bit 0,
    // outside) on the third column, the outer cut (bit 1, inside) on the first, a bead (bit 2,
    // a region) on the fourth
    let domain = slice(4, 3, |x, _| if x < 2.0 { 1.0 } else { 0.0 });
    let tags = slice(4, 3, |x, _| match x as u32 {
        0 => 2.0,
        2 => 1.0,
        3 => 4.0,
        _ => 0.0,
    });
    let kinds = [
        TagKind::BoundaryOutside,
        TagKind::BoundaryInside,
        TagKind::Region,
    ];
    let lines = tag_outlines(&tags, &domain, &kinds, 0b111);
    let length = |segments: &[[[f32; 3]; 2]]| -> f32 {
        segments
            .iter()
            .map(|[a, b]| ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt())
            .sum()
    };
    // the wall: along x = 2 (the border of the second and third columns), between the voxels'
    // centres and round the corners of the domain (marching squares cut them)
    let within = |segments: &[[[f32; 3]; 2]], lo: f32, hi: f32| {
        segments
            .iter()
            .flatten()
            .all(|p| p[0] >= lo - 1e-6 && p[0] <= hi + 1e-6)
    };
    assert!(within(&lines[0], 1.75, 2.0), "{:?}", lines[0]);
    let wall = length(&lines[0]);
    assert!(wall > 2.5 && wall < 3.0, "{wall}");
    // the cut: along the grid's sides where its voxels (the first column) are, x = 0 and the
    // first column's ends, up to the next voxel's centre
    assert!(within(&lines[1], 0.0, 1.0), "{:?}", lines[1]);
    let side: f32 = lines[1]
        .iter()
        .filter(|[a, b]| a[0] == 0.0 && b[0] == 0.0)
        .map(|[a, b]| (b[1] - a[1]).abs())
        .sum();
    assert!((side - 2.0).abs() < 1e-5, "{side}");
    let cut = length(&lines[1]);
    // a region tag: no outline
    assert!(lines[2].is_empty());
    // a tag not shown: none, and the border is no other tag's
    let lines = tag_outlines(&tags, &domain, &kinds, 0b010);
    assert!(lines[0].is_empty());
    assert!((length(&lines[1]) - cut).abs() < 1e-5);
}
