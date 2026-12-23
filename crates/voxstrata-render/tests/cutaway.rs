//! The cutaway: the faces of the box the clip keeps of the grid, the cut face as the slice there,
//! the grid's sides lit, a lumen in its grey on either theme.

mod common;

use glam::Vec3;
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    Axis, Camera, Clip, Colormap, CutawayLayer, Layer, LayerKind, Projection, RenderScene, Scale,
    Side, SliceLayer, View,
};

const VOLUME: u64 = 9;
const DARK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const LIGHT: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const LUMEN: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

fn grid() -> VolumeGrid {
    VolumeGrid::new([40, 30, 20], 1, 1.0, Vec3::ZERO)
}

/// Values rising along x, y and z, each voxel its own.
fn ramp([x, y, z]: [u32; 3]) -> f32 {
    (x as f32 + 40.0 * y as f32 + 1200.0 * z as f32) / 24_000.0
}

fn cutaway(clip: Option<Clip>) -> CutawayLayer {
    CutawayLayer {
        min_level: 0,
        volume: VOLUME,
        time: 0,
        clip,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Viridis,
        edges: false,
        lumen_grey: LUMEN,
        opacity: 1.0,
        cut_face: true,
    }
}

fn scene(camera: Camera, background: [f32; 4], kind: LayerKind) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera,
            background,
            layers: vec![3],
            volume_scale: 1.0,
        }],
        layers: vec![Layer {
            id: 3,
            visible: true,
            kind,
        }],
    }
}

/// Looking down z at `centre` from above, x to the right and y up, `height` um tall (pixel row
/// h / 2 - 1 holds the voxels just above the centre's y).
fn from_above(centre: Vec3, height: f32) -> Camera {
    Camera {
        eye: centre + Vec3::Z * 200.0,
        target: centre,
        up: Vec3::Y,
        projection: Projection::Orthographic {
            height,
            near: 1.0,
            far: 1000.0,
        },
    }
}

fn rgb(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let p = img.get_pixel(x, y).0;
    [p[0], p[1], p[2]]
}

#[test]
fn the_cut_face_equals_the_slice() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &ramp);
    // the part above z = 10 seen from below: its face on the plane
    let camera = Camera::slice(Axis::Z, Vec3::new(20.0, 15.0, 10.0), 30.0);
    let clip = Clip::across(Axis::Z, 10.0, Side::Above);
    let cut = pollster::block_on(r.capture(
        &gpu,
        &scene(camera, DARK, LayerKind::Cutaway(cutaway(Some(clip)))),
        1,
        (80, 60),
    ));
    let slice = pollster::block_on(r.capture(
        &gpu,
        &scene(
            camera,
            DARK,
            LayerKind::Slice(SliceLayer {
                volume: VOLUME,
                time: 0,
                axis: Axis::Z,
                position: 10.0,
                level: 0,
                scale: Scale::Linear { lo: 0.0, hi: 1.0 },
                colormap: Colormap::Viridis,
                edges: false,
                opacity: 1.0,
            }),
        ),
        1,
        (80, 60),
    ));
    let mut bad = 0;
    for (a, b) in cut.pixels().zip(slice.pixels()) {
        if a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 1) {
            bad += 1;
        }
    }
    assert_eq!(bad, 0, "{bad} of {} pixels differ", 80 * 60);
}

#[test]
fn flip_shows_the_other_side() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &ramp);
    let camera = from_above(Vec3::new(20.0, 15.0, 10.0), 40.0);
    let shot = |r: &mut voxstrata_render::Renderer, keep| {
        let clip = Clip::across(Axis::Z, 10.5, keep);
        pollster::block_on(r.capture(
            &gpu,
            &scene(camera, DARK, LayerKind::Cutaway(cutaway(Some(clip)))),
            1,
            (80, 80),
        ))
    };
    // below the plane kept: from above, the cut face, unlit, the slice's colours
    let low = shot(&mut r, Side::Below);
    let want = Colormap::Viridis
        .sample(ramp([20, 15, 10]))
        .map(|c| (c * 255.0).round() as u8);
    let got = rgb(&low, 40, 39);
    assert!(
        got.iter()
            .zip(want.iter())
            .all(|(a, b)| a.abs_diff(*b) <= 2),
        "{got:?} against {want:?}"
    );
    // above it kept: the grid's top face, lit head-on, the colours of its last layer
    let high = shot(&mut r, Side::Above);
    let want = Colormap::Viridis
        .sample(ramp([20, 15, 19]))
        .map(|c| (c * 255.0).round() as u8);
    let got = rgb(&high, 40, 39);
    assert!(
        got.iter()
            .zip(want.iter())
            .all(|(a, b)| a.abs_diff(*b) <= 2),
        "{got:?} against {want:?}"
    );
    // turned, both sides golden
    let turned = Camera::orbit(Vec3::new(20.0, 15.0, 10.0), 90.0, 0.7, 0.5);
    for (name, keep) in [("cutaway_low", Side::Below), ("cutaway_high", Side::Above)] {
        let clip = Clip::across(Axis::Z, 10.5, keep);
        let img = pollster::block_on(r.capture(
            &gpu,
            &scene(turned, DARK, LayerKind::Cutaway(cutaway(Some(clip)))),
            1,
            (128, 128),
        ));
        common::assert_golden(&gpu, name, &img);
    }
}

#[test]
fn clip_off_shows_the_whole_surface() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &ramp);
    let camera = from_above(Vec3::new(20.0, 15.0, 10.0), 40.0);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene(camera, DARK, LayerKind::Cutaway(cutaway(None))),
        1,
        (80, 80),
    ));
    let want = Colormap::Viridis
        .sample(ramp([20, 15, 19]))
        .map(|c| (c * 255.0).round() as u8);
    let got = rgb(&img, 40, 39);
    assert!(
        got.iter()
            .zip(want.iter())
            .all(|(a, b)| a.abs_diff(*b) <= 2)
    );
    let turned = Camera::orbit(Vec3::new(20.0, 15.0, 10.0), 90.0, 0.7, 0.5);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene(turned, DARK, LayerKind::Cutaway(cutaway(None))),
        1,
        (128, 128),
    ));
    common::assert_golden(&gpu, "cutaway_whole", &img);
}

#[test]
fn a_cut_lumen_reads_as_a_lumen_on_either_theme() {
    let gpu = common::gpu();
    // a vessel along z through the middle: no value in its lumen
    let vessel = |[x, y, z]: [u32; 3]| {
        let (dx, dy) = (x as f32 + 0.5 - 20.0, y as f32 + 0.5 - 15.0);
        if dx * dx + dy * dy < 36.0 {
            f32::NAN
        } else {
            ramp([x, y, z])
        }
    };
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &vessel);
    let camera = from_above(Vec3::new(20.0, 15.0, 10.0), 40.0);
    let clip = Clip::across(Axis::Z, 10.5, Side::Below);
    let grey = common::srgb(LUMEN[0]);
    for background in [DARK, LIGHT] {
        let img = pollster::block_on(r.capture(
            &gpu,
            &scene(camera, background, LayerKind::Cutaway(cutaway(Some(clip)))),
            1,
            (80, 80),
        ));
        // the lumen's middle: its grey, not the page
        let got = rgb(&img, 40, 39);
        assert!(
            got.iter().all(|c| c.abs_diff(grey) <= 1),
            "{got:?} on {background:?}"
        );
        // the tissue beside it: its colour
        let want = Colormap::Viridis
            .sample(ramp([32, 15, 10]))
            .map(|c| (c * 255.0).round() as u8);
        let got = rgb(&img, 64, 39);
        assert!(
            got.iter()
                .zip(want.iter())
                .all(|(a, b)| a.abs_diff(*b) <= 2)
        );
    }
}

#[test]
fn the_cut_face_draws_the_voxel_edges_as_the_slice() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &ramp);
    // 6 px a voxel: the edges show
    let camera = Camera::slice(Axis::Z, Vec3::new(20.0, 15.0, 10.0), 10.0);
    let clip = Clip::across(Axis::Z, 10.0, Side::Above);
    let mut layer = cutaway(Some(clip));
    layer.edges = true;
    let cut = pollster::block_on(r.capture(
        &gpu,
        &scene(camera, DARK, LayerKind::Cutaway(layer)),
        1,
        (90, 60),
    ));
    let slice = pollster::block_on(r.capture(
        &gpu,
        &scene(
            camera,
            DARK,
            LayerKind::Slice(SliceLayer {
                volume: VOLUME,
                time: 0,
                axis: Axis::Z,
                position: 10.0,
                level: 0,
                scale: Scale::Linear { lo: 0.0, hi: 1.0 },
                colormap: Colormap::Viridis,
                edges: true,
                opacity: 1.0,
            }),
        ),
        1,
        (90, 60),
    ));
    let darker = |img: &image::RgbaImage| {
        (0..90)
            .filter(|&x| {
                let a = rgb(img, x, 32);
                let b = rgb(img, (x + 3) % 90, 32);
                a.iter().map(|&c| u32::from(c)).sum::<u32>() + 30
                    < b.iter().map(|&c| u32::from(c)).sum::<u32>()
            })
            .count()
    };
    assert!(darker(&slice) >= 10, "the slice draws its edges");
    let mut bad = 0;
    for (a, b) in cut.pixels().zip(slice.pixels()) {
        if a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 2) {
            bad += 1;
        }
    }
    assert!(bad <= 90 * 60 / 100, "{bad} of {} pixels differ", 90 * 60);
}

/// The outline of the part kept is smooth: a pixel it crosses takes as much of the face's colour
/// as the part covers of it, over what is behind.
#[test]
fn the_silhouette_is_antialiased() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|_| 1.0);
    let centre = Vec3::new(20.0, 15.0, 10.0);
    let turn = 0.2f32;
    let up = Vec3::new(turn.sin(), turn.cos(), 0.0);
    let right = Vec3::new(turn.cos(), -turn.sin(), 0.0);
    let camera = Camera {
        up,
        ..from_above(centre, 60.0)
    };
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let size = 96u32;
    let um = 60.0 / size as f32;
    let shot = |r: &mut voxstrata_render::Renderer, clip, background| {
        let layer = cutaway(clip);
        pollster::block_on(r.capture(
            &gpu,
            &scene(camera, background, LayerKind::Cutaway(layer)),
            1,
            (size, size),
        ))
    };
    // whole, and cut across the view: the cut's edge is an outline as the box's are
    for (clip, right_end) in [
        (None, 40.0),
        (Some(Clip::across(Axis::X, 25.0, Side::Below)), 25.0),
    ] {
        let img = shot(&mut r, clip, DARK);
        let full = linear(img.get_pixel(size / 2 - 4, size / 2).0[0]);
        assert!(full > 0.5, "the face is bright: {full}");
        let (mut worst, mut partial) = (0.0f32, 0);
        for (x, y, p) in img.enumerate_pixels() {
            // the share of the pixel the box covers
            const N: u32 = 24;
            let mut inside = 0;
            for i in 0..N * N {
                let sx = x as f32 + ((i % N) as f32 + 0.5) / N as f32 - size as f32 / 2.0;
                let sy = size as f32 / 2.0 - y as f32 - ((i / N) as f32 + 0.5) / N as f32;
                let at = centre + (right * sx + up * sy) * um;
                if at.x > 0.0 && at.x < right_end && at.y > 0.0 && at.y < 30.0 {
                    inside += 1;
                }
            }
            let covered = inside as f32 / (N * N) as f32;
            partial += u32::from(covered > 0.05 && covered < 0.95);
            worst = worst.max((linear(p.0[0]) / full - covered).abs());
        }
        assert!(partial > 60, "{partial}");
        assert!(worst < 0.1, "a pixel is {worst} off its share of the face");
    }
}

/// The box around the grid, drawn with the part kept, leaves no dots along its outline: an edge
/// the outline runs along is hidden all along it.
#[test]
fn the_box_leaves_no_dots_on_the_silhouette() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|_| 0.5);
    let centre = Vec3::new(20.0, 15.0, 10.0);
    let camera = Camera {
        eye: centre + Vec3::new(-60.0, -90.0, 70.0),
        target: centre,
        up: Vec3::Z,
        projection: Projection::Perspective {
            fov_y: 0.6,
            near: 1.0,
            far: 1000.0,
        },
    };
    let mut layer = cutaway(None);
    layer.scale = Scale::Linear { lo: 0.0, hi: 1.0 };
    let mut both = scene(camera, DARK, LayerKind::Cutaway(layer));
    let (min, max) = grid().bounds();
    both.layers.push(Layer {
        id: 4,
        visible: true,
        kind: LayerKind::Box(voxstrata_render::BoxLayer {
            min,
            max,
            color: [1.0, 0.0, 1.0, 1.0],
            fill: Default::default(),
        }),
    });
    both.views[0].layers.push(4);
    let size = (320, 240);
    let img = pollster::block_on(r.capture(&gpu, &both, 1, size));
    let faces = pollster::block_on(r.capture(
        &gpu,
        &scene(camera, DARK, LayerKind::Cutaway(layer)),
        1,
        size,
    ));
    // the pixels of the outline: those next to one outside
    let outside = |x: i32, y: i32| {
        (0..size.0 as i32).contains(&x)
            && (0..size.1 as i32).contains(&y)
            && faces.get_pixel(x as u32, y as u32).0[..3] == [0, 0, 0]
    };
    let (mut outline, mut dots) = (0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y) = (x as i32, y as i32);
        if outside(x, y) {
            dots += u32::from(p.0[..3] != [0, 0, 0]);
        } else if [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .any(|(i, j)| outside(x + i, y + j))
        {
            outline += 1;
            dots += u32::from(p.0[0] > 200 && p.0[1] < 80);
        }
    }
    assert!(outline > 300, "{outline}");
    // (the edges across the faces end on it: their three ends)
    assert!(dots <= 6, "{dots} of {outline} pixels show the box");
}

/// The box around the grid, filled by the part a clip keeps: its outline is drawn where the part
/// is not, above the cut, and nowhere along the part, neither over an edge between two of its
/// faces nor as dots beside its outline.
#[test]
fn the_outline_of_a_box_the_part_kept_fills_is_drawn_where_the_part_is_not() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|_| 0.5);
    let centre = Vec3::new(20.0, 15.0, 10.0);
    // (the view Studio opens a grid with, from above its nearest corner)
    let camera = Camera {
        eye: centre + Vec3::new(60.0, -70.0, 45.0),
        target: centre,
        up: Vec3::Z,
        projection: Projection::Perspective {
            fov_y: 0.6,
            near: 1.0,
            far: 1000.0,
        },
    };
    let clip = Clip::across(voxstrata_render::Axis::Z, 10.0, Side::Below);
    let mut layer = cutaway(Some(clip));
    layer.scale = Scale::Linear { lo: 0.0, hi: 1.0 };
    let (min, max) = grid().bounds();
    let size = (640, 480);
    let with = |r: &mut voxstrata_render::Renderer, fill| {
        let mut both = scene(camera, DARK, LayerKind::Cutaway(layer));
        both.layers.push(Layer {
            id: 4,
            visible: true,
            kind: LayerKind::Box(voxstrata_render::BoxLayer {
                min,
                max,
                color: [1.0, 0.0, 1.0, 1.0],
                fill,
            }),
        });
        both.views[0].layers.push(4);
        pollster::block_on(r.capture(&gpu, &both, 1, size))
    };
    let img = with(&mut r, voxstrata_render::BoxFill::Kept(clip));
    // (the line's magenta, which no face has)
    let line = |p: &image::Rgba<u8>| p.0[0] > 100 && p.0[1] < 60 && p.0[2] > 100;
    // whether the outline is drawn at the place `at` of the world, to a pixel
    let view_proj = camera.view_proj(size.0 as f32 / size.1 as f32);
    let drawn_at = |img: &image::RgbaImage, at: Vec3| {
        let clip = view_proj * at.extend(1.0);
        let x = ((clip.x / clip.w * 0.5 + 0.5) * size.0 as f32) as i32;
        let y = ((0.5 - clip.y / clip.w * 0.5) * size.1 as f32) as i32;
        (-1..=1).any(|j| {
            (-1..=1).any(|i| {
                let (x, y) = (x + i, y + j);
                (0..size.0 as i32).contains(&x)
                    && (0..size.1 as i32).contains(&y)
                    && line(img.get_pixel(x as u32, y as u32))
            })
        })
    };
    // along the part, on the edges which rise from its foot (that between its two faces towards
    // the eye, and the two of its outline) and along its foot: no line
    for (x, y) in [(40.0, 0.0), (0.0, 0.0), (40.0, 30.0)] {
        for z in [1.0, 3.0, 5.0, 7.0, 9.0] {
            let at = Vec3::new(x, y, z);
            assert!(
                !drawn_at(&img, at),
                "the outline is drawn along the part at {at}"
            );
        }
        // above the cut: the line
        for z in [11.0, 14.0, 17.0, 19.0] {
            let at = Vec3::new(x, y, z);
            assert!(drawn_at(&img, at), "the outline is not drawn at {at}");
        }
    }
    for t in [0.1, 0.3, 0.5, 0.7, 0.9] {
        for at in [
            Vec3::new(40.0 * t, 0.0, 0.0),
            Vec3::new(40.0, 30.0 * t, 0.0),
        ] {
            assert!(
                !drawn_at(&img, at),
                "the outline is drawn along the part at {at}"
            );
        }
    }
    // and no dot beside the part: every pixel of the outline is one of the lines above the cut
    let mut alone = scene(camera, DARK, LayerKind::Cutaway(layer));
    alone.layers[0] = Layer {
        id: 3,
        visible: true,
        kind: LayerKind::Box(voxstrata_render::BoxLayer {
            min,
            max,
            color: [1.0, 0.0, 1.0, 1.0],
            fill: voxstrata_render::BoxFill::Kept(clip),
        }),
    };
    let alone = pollster::block_on(r.capture(&gpu, &alone, 1, size));
    let above = alone.pixels().filter(|p| line(p)).count();
    assert!(
        above > 600,
        "the outline above the cut is drawn: {above} pixels"
    );
    let stray: Vec<(u32, u32)> = img
        .enumerate_pixels()
        .filter(|(x, y, p)| line(p) && !line(alone.get_pixel(*x, *y)))
        .map(|(x, y, _)| (x, y))
        .collect();
    assert!(
        stray.is_empty(),
        "pixels of the outline off its lines: {stray:?}"
    );
    // a box nothing fills keeps all of its outline (what the part hides of it aside)
    let whole = with(&mut r, voxstrata_render::BoxFill::Nothing);
    let all = whole.pixels().filter(|p| line(p)).count();
    assert!(
        all >= above,
        "{all} pixels of the whole outline, {above} above the cut"
    );
    // one a body fills wholly has no outline to draw
    let none = with(&mut r, voxstrata_render::BoxFill::Whole);
    assert_eq!(none.pixels().filter(|p| line(p)).count(), 0);
}
