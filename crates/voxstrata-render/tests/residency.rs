//! Brick residency: the grid of bricks, which bricks a view needs, and the LRU slots of the atlas.

use glam::Vec3;
use voxstrata_render::volume::{BrickKey, SlotAllocator, VolumeGrid, select_bricks};
use voxstrata_render::{Camera, Projection};

/// The hepatobiliary store at 200 um: 500 x 500 x 100 voxels, 4 levels.
fn bile_grid() -> VolumeGrid {
    VolumeGrid::new([500, 500, 100], 4, 200.0, Vec3::ZERO)
}

#[test]
fn levels_halve_rounding_up_and_bricks_cover_them() {
    let g = bile_grid();
    assert_eq!(g.level_dims(0), [500, 500, 100]);
    assert_eq!(g.level_dims(1), [250, 250, 50]);
    assert_eq!(g.level_dims(3), [63, 63, 13]);
    assert_eq!(g.bricks(0), [9, 9, 2]);
    assert_eq!(g.bricks(3), [2, 2, 1]);
    let pages: u32 = (0..4).map(|l| g.bricks(l).iter().product::<u32>()).sum();
    assert_eq!(g.page_count(), pages);
    // page indices are unique and dense
    let mut seen = vec![false; pages as usize];
    for l in 0..4u8 {
        let [bx, by, bz] = g.bricks(l.into());
        for z in 0..bz {
            for y in 0..by {
                for x in 0..bx {
                    let i = g.page_index(l, [x, y, z]) as usize;
                    assert!(!seen[i]);
                    seen[i] = true;
                }
            }
        }
    }
    assert!(seen.into_iter().all(|s| s));
}

#[test]
fn a_brick_covers_its_core_voxels_plus_an_apron() {
    let g = bile_grid();
    // brick 1 of level 1 covers level-1 voxels 62..124 (core), sampled 61..125 with the apron
    let (lo, hi) = g.brick_core_voxels(1, [1, 0, 0]);
    assert_eq!((lo[0], hi[0]), (62, 124));
    let (lo, hi) = g.brick_core_voxels(0, [8, 0, 1]);
    assert_eq!(
        (lo, hi),
        ([496, 0, 62], [500, 62, 100]),
        "the last bricks are clipped to the grid"
    );
}

fn camera(eye: Vec3, target: Vec3) -> Camera {
    Camera {
        eye,
        target,
        up: Vec3::Z,
        projection: Projection::Perspective {
            fov_y: 0.8,
            near: 10.0,
            far: 1e7,
        },
    }
}

#[test]
fn a_far_view_needs_only_the_coarsest_level() {
    let g = bile_grid();
    let centre = Vec3::new(50_000.0, 50_000.0, 10_000.0);
    let cam = camera(centre + Vec3::new(0.0, -2.0e6, 1.0e6), centre);
    let keys = select_bricks(&g, &cam, (1280, 720), 0, 10_000);
    assert!(!keys.is_empty());
    assert!(keys.iter().all(|k| k.level == 3), "{keys:?}");
}

#[test]
fn a_close_view_refines_near_the_eye_and_keeps_every_parent() {
    let g = bile_grid();
    let corner = Vec3::new(2_000.0, 2_000.0, 2_000.0);
    let cam = camera(corner + Vec3::new(-6_000.0, -6_000.0, 6_000.0), corner);
    let keys = select_bricks(&g, &cam, (640, 360), 5, 10_000);
    assert!(
        keys.iter().any(|k| k.level == 0),
        "the brick at the eye is at full resolution"
    );
    assert!(keys.iter().all(|k| k.time == 5));
    // coarse before fine
    assert!(keys.windows(2).all(|w| w[0].level >= w[1].level));
    // every brick's parent is selected too (the fallback while it loads)
    for k in keys.iter().filter(|k| k.level < 3) {
        let parent = k.parent();
        assert!(keys.contains(&parent), "{k:?} without {parent:?}");
    }
    // far bricks stay coarse: not every level-0 brick is selected
    let level0 = keys.iter().filter(|k| k.level == 0).count();
    assert!(level0 < 9 * 9 * 2, "{level0}");
}

#[test]
fn bricks_behind_the_camera_are_not_selected() {
    let g = bile_grid();
    // looking away from the volume
    let eye = Vec3::new(-10_000.0, 50_000.0, 10_000.0);
    let cam = camera(eye, eye + Vec3::new(-1.0, 0.0, 0.0));
    assert!(select_bricks(&g, &cam, (1280, 720), 0, 10_000).is_empty());
}

#[test]
fn the_selection_stops_refining_at_the_slot_budget() {
    let g = bile_grid();
    let corner = Vec3::new(2_000.0, 2_000.0, 2_000.0);
    let cam = camera(corner + Vec3::new(-6_000.0, -6_000.0, 6_000.0), corner);
    let keys = select_bricks(&g, &cam, (1280, 720), 0, 12);
    assert!(keys.len() <= 12, "{}", keys.len());
    assert!(
        keys.iter().any(|k| k.level == 3),
        "the coarsest level comes first"
    );
}

fn key(level: u8, x: u32) -> BrickKey {
    BrickKey {
        time: 0,
        level,
        brick: [x, 0, 0],
    }
}

#[test]
fn slots_are_reused_least_recently_used_first() {
    let mut a = SlotAllocator::new(2);
    let s0 = a.insert(key(0, 0), 1).expect("a free slot");
    let s1 = a.insert(key(0, 1), 1).expect("a free slot");
    assert_ne!(s0.slot, s1.slot);
    assert_eq!(a.get(key(0, 0)), Some(s0.slot));
    a.touch(key(0, 1), 2);
    // frame 3: key 0 was used last in frame 1, key 1 in frame 2: key 0 goes
    let s2 = a.insert(key(0, 2), 3).expect("an evicted slot");
    assert_eq!(s2.slot, s0.slot);
    assert_eq!(s2.evicted, Some(key(0, 0)));
    assert_eq!(a.get(key(0, 0)), None);
}

#[test]
fn slots_used_in_this_frame_are_never_evicted() {
    let mut a = SlotAllocator::new(1);
    a.insert(key(0, 0), 7).expect("a free slot");
    assert!(
        a.insert(key(0, 1), 7).is_none(),
        "the only slot holds a brick of this frame"
    );
    assert!(a.get(key(0, 0)).is_some());
}

#[test]
fn withheld_slots_hold_no_bricks() {
    let mut a = SlotAllocator::new(4);
    for x in 0..4 {
        a.insert(key(0, x), u64::from(x) + 1).expect("a free slot");
    }
    // two slots lent: the two least recently used bricks go
    let evicted = a.withhold(2);
    assert_eq!(evicted, vec![key(0, 0), key(0, 1)]);
    assert_eq!(a.usable(), 2);
    assert!(a.get(key(0, 2)).is_some() && a.get(key(0, 3)).is_some());
    // two bricks fill what is left: a third takes the place of the least recently used
    let s = a.insert(key(0, 9), 10).expect("an evicted slot");
    assert_eq!(s.evicted, Some(key(0, 2)));
    // given back, the slots take bricks again without evicting
    assert!(a.withhold(0).is_empty());
    let s = a.insert(key(0, 10), 11).expect("a free slot");
    assert_eq!(s.evicted, None);
    // all withheld: no brick at all
    assert_eq!(a.withhold(9).len(), 3);
    assert_eq!(a.usable(), 0);
    assert!(a.insert(key(0, 11), 12).is_none());
}
