//! Slides: the tiles of a pyramid on the plane z = 0, placed by the slide frame, without seams
//! between tiles, only the tiles in view asked for, coarser or finer tiles standing in for those
//! missing, brightness, contrast and opacity, a plane behind what lies on it in 3D, and back
//! after a lost device.

mod common;

use glam::{DVec2, Vec3};
use voxstrata_render::slide::{SlideLevel, SlidePyramid, choose_level, plan};
use voxstrata_render::{
    Axis, Budgets, Camera, Layer, LayerKind, RenderScene, Renderer, Rgba8Tile, SlideLayer, TileKey,
    View,
};

const SLIDE: u64 = 4;
const UM_PER_PX: f64 = 0.5;
const BACKGROUND: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// A pyramid of `levels` levels over `size` pixels of level 0 in tiles of `tile`, placed by the
/// slide frame (level k pixel j centred at (j 2^k + (2^k - 1) / 2) um_per_px).
fn pyramid(size: [u32; 2], tile: u32, levels: u32) -> SlidePyramid {
    SlidePyramid {
        levels: (0..levels)
            .map(|k| {
                let f = 1u32 << k;
                let centre = f64::from(f - 1) / 2.0 * UM_PER_PX;
                SlideLevel {
                    size: [size[0].div_ceil(f), size[1].div_ceil(f)],
                    tile: [tile, tile],
                    um_per_px: f64::from(f) * UM_PER_PX,
                    origin_um: [centre, centre],
                }
            })
            .collect(),
    }
}

/// Tile `key` of `pyramid`, its pixel (row, col) of its level `f(row, col)`.
fn tile_of(pyramid: &SlidePyramid, key: TileKey, f: &dyn Fn(u32, u32) -> [u8; 3]) -> Rgba8Tile {
    let level = &pyramid.levels[usize::from(key.level)];
    let [rows, cols] = level.tile_size(key.tile);
    let mut pixels = Vec::with_capacity((rows * cols * 4) as usize);
    for i in 0..rows {
        for j in 0..cols {
            let [r, g, b] = f(
                key.tile[0] * level.tile[0] + i,
                key.tile[1] * level.tile[1] + j,
            );
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
    }
    Rgba8Tile {
        size: [rows, cols],
        pixels,
    }
}

/// Every tile of every level of `pyramid` uploaded, in an order mixing neighbours' arrival.
fn upload_all(
    gpu: &voxstrata_render::Gpu,
    r: &mut Renderer,
    pyramid: &SlidePyramid,
    f: &dyn Fn(u8, u32, u32) -> [u8; 3],
) {
    for (k, level) in pyramid.levels.iter().enumerate() {
        let [tr, tc] = level.tiles();
        let mut keys: Vec<TileKey> = (0..tr)
            .flat_map(|row| {
                (0..tc).map(move |col| TileKey {
                    level: k as u8,
                    tile: [row, col],
                })
            })
            .collect();
        // every other first, then the rest: aprons filled from both sides
        keys.sort_by_key(|t| ((t.tile[0] + t.tile[1]) % 2, t.tile));
        for key in keys {
            let tile = tile_of(pyramid, key, &|i, j| f(k as u8, i, j));
            assert!(r.upload_slide_tile(gpu, SLIDE, key, &tile), "{key:?}");
        }
    }
}

fn slide_layer(brightness: f32, contrast: f32, opacity: f32) -> SlideLayer {
    SlideLayer {
        slide: SLIDE,
        brightness,
        contrast,
        opacity,
    }
}

fn scene(camera: Camera, layers: Vec<Layer>) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera,
            background: BACKGROUND,
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    }
}

fn slide_scene(camera: Camera, layer: SlideLayer) -> RenderScene {
    scene(
        camera,
        vec![Layer {
            id: 9,
            visible: true,
            kind: LayerKind::Slide(layer),
        }],
    )
}

/// A 2D view along z centred on world `centre`, `px_per_um` device pixels a micrometre.
fn view_2d(centre: [f64; 2], size: (u32, u32), px_per_um: f64) -> Camera {
    Camera::slice(
        Axis::Z,
        Vec3::new(centre[0] as f32, centre[1] as f32, 0.0),
        (f64::from(size.1) / px_per_um) as f32,
    )
}

fn rgb(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let p = img.get_pixel(x, y).0;
    [p[0], p[1], p[2]]
}

/// A smooth picture: no two neighbours alike, no edges.
fn smooth(i: u32, j: u32) -> [u8; 3] {
    [
        (40 + i * 3 % 200) as u8,
        (30 + j * 3 % 200) as u8,
        (100 + (i + j) % 100) as u8,
    ]
}

#[test]
fn a_slide_lies_where_the_slide_frame_puts_its_pixels() {
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let p = pyramid([64, 96], 32, 2);
    r.add_slide(SLIDE, p.clone());
    // a mark at level 0 pixel (row 10, col 20); level 1 marked at its pixel (row 30, col 40)
    let marked = |k: u8, i: u32, j: u32| {
        if (k == 0 && (i, j) == (10, 20)) || (k == 1 && (i, j) == (30, 40)) {
            [250, 20, 40]
        } else {
            [236, 236, 236]
        }
    };
    upload_all(&gpu, &mut r, &p, &marked);
    let size = (200, 200);
    // level 0 at 8 device pixels a pixel (16 a micrometre): its pixel (10, 20) centred at
    // (20 * 0.5, 10 * 0.5) um
    let at = [10.0, 5.0];
    let img = pollster::block_on(r.capture(
        &gpu,
        &slide_scene(view_2d(at, size, 16.0), slide_layer(0.0, 1.0, 1.0)),
        1,
        size,
    ));
    // the pixel covers device pixels 96..104 around the view's centre at 100
    for (x, y, red) in [
        (97, 97, true),
        (102, 102, true),
        (94, 100, false),
        (100, 105, false),
    ] {
        let c = rgb(&img, x, y);
        assert_eq!(c[0] == 250 && c[1] == 20, red, "{x} {y}: {c:?}");
    }
    // level 1 alone (level 0 not there): its pixel (30, 40) centred at (40 2 + 1/2, 30 2 + 1/2)
    // 0.5 um
    let mut r = Renderer::new(&gpu);
    r.add_slide(SLIDE, p.clone());
    let one = SlidePyramid {
        levels: vec![p.levels[0], p.levels[1]],
    };
    for row in 0..one.levels[1].tiles()[0] {
        for col in 0..one.levels[1].tiles()[1] {
            let key = TileKey {
                level: 1,
                tile: [row, col],
            };
            assert!(r.upload_slide_tile(
                &gpu,
                SLIDE,
                key,
                &tile_of(&one, key, &|i, j| marked(1, i, j))
            ));
        }
    }
    let at = [40.25, 30.25];
    let img = pollster::block_on(r.capture(
        &gpu,
        &slide_scene(view_2d(at, size, 16.0), slide_layer(0.0, 1.0, 1.0)),
        1,
        size,
    ));
    // a level 1 pixel is 1 um: 16 device pixels, around the centre
    for (x, y, red) in [
        (93, 93, true),
        (106, 106, true),
        (90, 100, false),
        (100, 110, false),
    ] {
        let c = rgb(&img, x, y);
        assert_eq!(c[0] == 250 && c[1] == 20, red, "{x} {y}: {c:?}");
    }
}

#[test]
fn no_seams_between_tiles() {
    let gpu = common::gpu();
    let size = (160, 120);
    // one image in tiles of 16, and in one tile: alike wherever drawn
    let tiled = pyramid([64, 64], 16, 1);
    let whole = pyramid([64, 64], 64, 1);
    let mut pictures = Vec::new();
    for p in [&tiled, &whole] {
        let mut r = Renderer::new(&gpu);
        r.add_slide(SLIDE, p.clone());
        upload_all(&gpu, &mut r, p, &|_, i, j| smooth(i, j));
        let mut shots = Vec::new();
        // magnified across the corner of four tiles (16, 16) at 6.5 device pixels a pixel, and
        // minified at 0.7
        for (centre, zoom) in [([7.9, 8.1], 13.0), ([16.0, 16.0], 1.4)] {
            shots.push(pollster::block_on(r.capture(
                &gpu,
                &slide_scene(view_2d(centre, size, zoom), slide_layer(0.0, 1.0, 1.0)),
                1,
                size,
            )));
        }
        pictures.push(shots);
    }
    for (a, b) in pictures[0].iter().zip(&pictures[1]) {
        let worst = a
            .pixels()
            .zip(b.pixels())
            .flat_map(|(x, y)| (0..3).map(move |c| x.0[c].abs_diff(y.0[c])))
            .max()
            .unwrap_or(0);
        assert!(worst <= 1, "the tiled picture differs by up to {worst}");
    }
    // the magnified pixels are sharp: within a pixel one colour
    let a = &pictures[0][0];
    let (cx, cy) = (80.0, 60.0);
    let device_of = |j: f64, i: f64| {
        // pixel j's centre at j 0.5 um; 13 device pixels a micrometre around (7.9, 8.1)
        (
            (cx + (j * 0.5 - 7.9) * 13.0) as u32,
            (cy + (i * 0.5 - 8.1) * 13.0) as u32,
        )
    };
    for (i, j) in [(15.0, 15.0), (16.0, 16.0), (16.0, 15.0)] {
        let (x, y) = device_of(j, i);
        let expected = smooth(i as u32, j as u32);
        for (dx, dy) in [(0, 0), (2, 0), (0, 2), (-2, -2)] {
            let c = rgb(a, (x as i32 + dx) as u32, (y as i32 + dy) as u32);
            assert!(
                c.iter().zip(expected).all(|(p, q)| p.abs_diff(q) <= 1),
                "pixel {i} {j} at {x}+{dx} {y}+{dy}: {c:?} not {expected:?}"
            );
        }
    }
}

#[test]
fn only_visible_tiles_load() {
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    // 4096 x 4096 pixels in tiles of 256, six levels
    let p = pyramid([4096, 4096], 256, 6);
    r.add_slide(SLIDE, p.clone());
    let size = (400, 300);
    let layer = slide_layer(0.0, 1.0, 1.0);
    // at 2 device pixels a pixel (4 a micrometre) around (300, 200) um: level 0, its tiles in
    // view (100 um by 75 um: columns of 250..350 um, rows of 162.5..237.5 um)
    let s = slide_scene(view_2d([300.0, 200.0], size, 4.0), layer);
    let wanted = r.slide_requests(&s, 1, size);
    let mut keys: Vec<TileKey> = wanted
        .iter()
        .map(|(id, k)| {
            assert_eq!(*id, SLIDE);
            *k
        })
        .collect();
    // first the coarsest level's tile under the view (the whole slide in one 128 x 128 tile),
    // which stands in for the rest until they come; then level 0 nearest the centre (300,
    // 200) um: pixel (400, 600), tile (1, 2)
    let coarsest = TileKey {
        level: 5,
        tile: [0, 0],
    };
    assert_eq!(keys[0], coarsest);
    assert_eq!(
        keys[1],
        TileKey {
            level: 0,
            tile: [1, 2]
        }
    );
    keys.sort();
    assert_eq!(
        keys,
        vec![
            TileKey {
                level: 0,
                tile: [1, 1]
            },
            TileKey {
                level: 0,
                tile: [1, 2]
            },
            coarsest,
        ]
    );
    // zoomed out to a device pixel of 3 um (6 level 0 pixels): level 2, whose pixel is 2 um
    let s = slide_scene(view_2d([1024.0, 1024.0], size, 1.0 / 3.0), layer);
    let wanted = r.slide_requests(&s, 1, size);
    assert!(!wanted.is_empty());
    assert_eq!(wanted[0].1, coarsest);
    assert!(wanted[1..].iter().all(|(_, k)| k.level == 2), "{wanted:?}");
    // a view off the slide asks for nothing
    let s = slide_scene(view_2d([-5000.0, 300.0], size, 4.0), layer);
    assert!(r.slide_requests(&s, 1, size).is_empty());
    // a hidden slide asks for nothing
    let mut s = slide_scene(view_2d([300.0, 200.0], size, 4.0), layer);
    s.layers[0].visible = false;
    assert!(r.slide_requests(&s, 1, size).is_empty());
    // the tiles uploaded are asked for no more, and drawn
    let s = slide_scene(view_2d([300.0, 200.0], size, 4.0), layer);
    for (_, key) in r.slide_requests(&s, 1, size) {
        let tile = tile_of(&p, key, &|_, _| [200, 100, 50]);
        assert!(r.upload_slide_tile(&gpu, SLIDE, key, &tile));
    }
    assert!(r.slide_requests(&s, 1, size).is_empty());
    let shown = r.render_view(&gpu, &s, 1, size).slides;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1.level, 0);
    assert_eq!(shown[0].1.tiles, 2);
    assert_eq!(shown[0].1.resident, 2);
    // a view where no tile is there yet draws from the coarsest at once, once it is
    let mut r = Renderer::new(&gpu);
    r.add_slide(SLIDE, p.clone());
    let wanted = r.slide_requests(&s, 1, size);
    let tile = tile_of(&p, wanted[0].1, &|_, _| [200, 100, 50]);
    assert!(r.upload_slide_tile(&gpu, SLIDE, wanted[0].1, &tile));
    let img = pollster::block_on(r.capture(&gpu, &s, 1, size));
    assert_eq!(rgb(&img, 200, 150), [200, 100, 50]);
}

#[test]
fn a_tile_not_there_is_drawn_from_a_coarser_or_a_finer_one() {
    let p = pyramid([1024, 1024], 256, 3);
    // the part of the world level 0's first 2 x 2 tiles cover (pixel j from (j - 1/2) 0.5 um)
    let area = [-0.25, -0.25, 255.75, 255.75];
    let centre = DVec2::new(128.0, 128.0);
    // level 0 in view: 4 tiles; only the coarsest level there, its one tile standing in for all
    let only = |k: u8| move |t: &TileKey| t.level == k;
    let shown = plan(&p, area, centre, 0.5, 1000, only(2));
    assert_eq!(shown.level, 0);
    assert_eq!(shown.visible.len(), 4);
    assert_eq!(shown.quads.len(), 4);
    assert!(shown.quads.iter().all(|q| q.key
        == TileKey {
            level: 2,
            tile: [0, 0]
        }));
    // level 1 in view, only level 0 there: the finer tiles of each
    let shown = plan(&p, area, centre, 1.0, 1000, only(0));
    assert_eq!(shown.level, 1);
    assert_eq!(
        shown.visible,
        vec![TileKey {
            level: 1,
            tile: [0, 0]
        }]
    );
    assert_eq!(shown.quads.len(), 4);
    assert!(shown.quads.iter().all(|q| q.key.level == 0));
    // nothing there: nothing drawn
    assert!(
        plan(&p, area, centre, 0.5, 1000, |_| false)
            .quads
            .is_empty()
    );
    // the level whose pixel is the coarsest not coarser than the screen's
    assert_eq!(choose_level(&p, 0.3), 0);
    assert_eq!(choose_level(&p, 0.5), 0);
    assert_eq!(choose_level(&p, 1.99), 1);
    assert_eq!(choose_level(&p, 50.0), 2);
    // a share of the budget too small for the level's tiles in view: a coarser level
    let shown = plan(&p, area, centre, 0.5, 2, |_| false);
    assert_eq!(shown.level, 1);
}

#[test]
fn brightness_contrast_opacity() {
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let p = pyramid([32, 32], 32, 1);
    r.add_slide(SLIDE, p.clone());
    upload_all(&gpu, &mut r, &p, &|_, _, j| {
        if j < 16 {
            [100, 100, 100]
        } else {
            [200, 150, 50]
        }
    });
    let size = (64, 64);
    let mut shot = |layer: SlideLayer| {
        pollster::block_on(r.capture(
            &gpu,
            &slide_scene(view_2d([8.0, 8.0], size, 4.0), layer),
            1,
            size,
        ))
    };
    // the stored colours, then changed in sRGB: (c - 1/2) contrast + 1/2 + brightness
    let expected = |c: u8, brightness: f32, contrast: f32| {
        let v = (f32::from(c) / 255.0 - 0.5) * contrast + 0.5 + brightness;
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    for (brightness, contrast) in [(0.0, 1.0), (0.2, 1.0), (-0.3, 1.0), (0.0, 1.8), (0.1, 0.4)] {
        let img = shot(slide_layer(brightness, contrast, 1.0));
        // a pixel of the left, then of the right
        for (x, c) in [(10, [100, 100, 100]), (50, [200, 150, 50])] {
            let got = rgb(&img, x, 32);
            for ch in 0..3 {
                let want = expected(c[ch], brightness, contrast);
                assert!(
                    got[ch].abs_diff(want) <= 1,
                    "{brightness} {contrast} at {x}: {got:?} channel {ch} not {want}"
                );
            }
        }
    }
    // at 0.4 opacity over the black background
    let img = shot(slide_layer(0.0, 1.0, 0.4));
    let got = rgb(&img, 50, 32);
    for (ch, c) in [200u8, 150, 50].into_iter().enumerate() {
        let want = common::srgb(common::linear(c) * 0.4);
        assert!(
            got[ch].abs_diff(want) <= 1,
            "{got:?} channel {ch} not {want}"
        );
    }
}

#[test]
fn a_slide_is_a_plane_behind_what_lies_on_it_and_under_all_in_2d() {
    use voxstrata_render::{MeshLayer, TriMesh};
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let p = pyramid([64, 64], 64, 1);
    r.add_slide(SLIDE, p.clone());
    upload_all(&gpu, &mut r, &p, &|_, _, _| [236, 236, 236]);
    // squares over the slide's middle: on z = 0, a little below it, and above it (behind the
    // plane seen from below, as a 2D view along z sees it)
    let square = |z: f32| TriMesh {
        positions: vec![
            [8.0, 8.0, z],
            [24.0, 8.0, z],
            [24.0, 24.0, z],
            [8.0, 24.0, z],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
    };
    r.add_mesh(&gpu, 1, &square(0.0));
    r.add_mesh(&gpu, 2, &square(-2.0));
    r.add_mesh(&gpu, 3, &square(5.0));
    let mesh = |mesh| Layer {
        id: 10,
        visible: true,
        kind: LayerKind::Mesh(MeshLayer {
            mesh,
            colour: [0.1, 0.3, 0.9, 1.0],
            clip: None,
            lit: false,
        }),
    };
    let slide = Layer {
        id: 9,
        visible: true,
        kind: LayerKind::Slide(slide_layer(0.0, 1.0, 1.0)),
    };
    let size = (64, 64);
    let blue = |c: [u8; 3]| i32::from(c[2]) > i32::from(c[0]) + 40;
    let above = Camera::orbit(Vec3::new(16.0, 16.0, 0.0), 60.0, 0.3, 0.9);
    let below = Camera::orbit(Vec3::new(16.0, 16.0, 0.0), 60.0, 0.3, -0.9);
    // (camera, mesh, whether the mesh is seen over the slide at the centre)
    for (n, (camera, id, seen)) in [
        // on the plane: over it
        (above, 1, true),
        (below, 1, true),
        // in front of it from below
        (below, 2, true),
        // behind it from below: hidden
        (below, 3, false),
        // a 2D view along z (from -z): under all, the mesh behind the plane over it too
        (view_2d([16.0, 16.0], size, 1.5), 3, true),
    ]
    .into_iter()
    .enumerate()
    {
        let s = scene(camera, vec![slide.clone(), mesh(id)]);
        let img = pollster::block_on(r.capture(&gpu, &s, 1, size));
        let c = rgb(&img, 32, 32);
        assert_eq!(blue(c), seen, "case {n}: {c:?}");
        if !seen {
            assert_eq!(c, [236, 236, 236], "case {n}: the slide");
        }
    }
    // never picked
    let s = scene(view_2d([16.0, 16.0], size, 1.5), vec![slide]);
    pollster::block_on(r.capture(&gpu, &s, 1, size));
    assert!(pollster::block_on(r.pick(&gpu, 1, [32, 32], None)).is_none());
}

#[test]
fn the_tiles_stay_within_the_budget_but_those_drawn() {
    let gpu = common::gpu();
    let tile_bytes = 34 * 34 * 4;
    let budgets = Budgets {
        gpu_slide_bytes: 6 * tile_bytes,
        ..Renderer::new(&gpu).budgets()
    };
    let mut r = Renderer::with_budgets(&gpu, budgets);
    let p = pyramid([256, 256], 32, 1);
    r.add_slide(SLIDE, p.clone());
    let size = (40, 40);
    // a view of the tiles (0, 0), (0, 1)
    let s = slide_scene(view_2d([16.0, 8.0], size, 1.6), slide_layer(0.0, 1.0, 1.0));
    for (_, key) in r.slide_requests(&s, 1, size) {
        assert!(r.upload_slide_tile(&gpu, SLIDE, key, &tile_of(&p, key, &|_, _| [9, 9, 9])));
    }
    r.render_view(&gpu, &s, 1, size);
    let shown = r.slide_tiles(SLIDE);
    // more tiles than the budget holds: the ones shown stay
    for row in 2..8 {
        for col in 0..2 {
            let key = TileKey {
                level: 0,
                tile: [row, col],
            };
            assert!(r.upload_slide_tile(&gpu, SLIDE, key, &tile_of(&p, key, &|_, _| [9, 9, 9])));
        }
    }
    assert!(r.slide_bytes() <= 6 * tile_bytes, "{}", r.slide_bytes());
    let now = r.slide_tiles(SLIDE);
    for key in &shown {
        assert!(now.contains(key), "{key:?} shown was dropped");
    }
    // a slide removed takes its tiles
    r.remove_slide(SLIDE);
    assert_eq!(r.slide_bytes(), 0);
    assert!(r.slide_tiles(SLIDE).is_empty());
}

#[test]
fn a_lost_device_draws_the_slide_again() {
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let p = pyramid([64, 64], 16, 2);
    r.add_slide(SLIDE, p.clone());
    upload_all(&gpu, &mut r, &p, &|_, i, j| smooth(i, j));
    let size = (80, 80);
    let s = slide_scene(view_2d([16.0, 16.0], size, 2.5), slide_layer(0.1, 1.2, 1.0));
    let before = pollster::block_on(r.capture(&gpu, &s, 1, size));
    gpu.device.destroy();
    let gpu = common::gpu();
    r.recover(&gpu);
    // the tiles are asked for again
    let again = r.slide_requests(&s, 1, size);
    assert!(!again.is_empty());
    for (id, key) in again {
        assert_eq!(id, SLIDE);
        let tile = tile_of(&p, key, &|i, j| {
            if key.level == 0 {
                smooth(i, j)
            } else {
                [0, 0, 0]
            }
        });
        assert!(r.upload_slide_tile(&gpu, id, key, &tile));
    }
    let after = pollster::block_on(r.capture(&gpu, &s, 1, size));
    let worst = before
        .pixels()
        .zip(after.pixels())
        .flat_map(|(a, b)| (0..4).map(move |c| a.0[c].abs_diff(b.0[c])))
        .max()
        .unwrap_or(0);
    assert!(worst <= 1, "the pictures differ by up to {worst}");
}

#[test]
fn a_view_no_longer_drawn_gives_back_its_share_of_the_budget() {
    let gpu = common::gpu();
    let tile_bytes = 34 * 34 * 4;
    // room for 4 tiles: a view alone shows the 4 tiles of level 0 in view, two views share it
    // and each shows the one tile of level 1 there
    let budgets = Budgets {
        gpu_slide_bytes: 4 * tile_bytes,
        ..Renderer::new(&gpu).budgets()
    };
    let mut r = Renderer::with_budgets(&gpu, budgets);
    let p = pyramid([64, 64], 32, 2);
    r.add_slide(SLIDE, p.clone());
    let size = (40, 40);
    let s = |view: u64| {
        let mut s = slide_scene(
            view_2d([16.0, 16.0], size, 1.25),
            slide_layer(0.0, 1.0, 1.0),
        );
        s.views[0].id = view;
        s
    };
    let level = |r: &Renderer, view: u64| {
        let layer = s(view).layers[0].id;
        r.slide_plan(&s(view), view, layer, size)
            .expect("a plan")
            .level
    };
    r.render_view(&gpu, &s(1), 1, size);
    assert_eq!(level(&r, 1), 0);
    r.render_view(&gpu, &s(2), 2, size);
    assert_eq!(level(&r, 1), 1, "half the budget");
    // the second view closed: the first has the whole budget again
    assert_eq!(r.slide_views(), 2);
    r.keep_views(&[1]);
    assert_eq!(r.slide_views(), 1);
    assert_eq!(level(&r, 1), 0);
    // and a view kept stays
    r.keep_views(&[1]);
    assert_eq!(level(&r, 1), 0);
}

#[test]
fn a_tile_larger_than_the_gpu_textures_is_said() {
    use voxstrata_render::slide::{most_tile_side, oversized_tile};
    let p = pyramid([256, 256], 32, 2);
    // a tile and the texel of its neighbours on each side
    assert_eq!(oversized_tile(&p, 34), None);
    assert_eq!(oversized_tile(&p, 33), Some([32, 32]));
    assert_eq!(most_tile_side(34), 32);
    // nor is it put on the GPU
    let gpu = common::gpu();
    let mut tight = gpu.clone();
    tight.caps.limits.max_texture_dimension_2d = 33;
    let mut r = Renderer::new(&gpu);
    r.add_slide(SLIDE, p.clone());
    let key = TileKey {
        level: 0,
        tile: [0, 0],
    };
    assert!(!r.upload_slide_tile(&tight, SLIDE, key, &tile_of(&p, key, &|_, _| [9, 9, 9])));
}

/// A pixel of a tile may be clear, as where a map has no value: what is behind shows there, and the
/// colours beside it stay what they are up to the edge, however it is filtered.
#[test]
fn a_clear_pixel_shows_what_is_behind_and_darkens_no_other() {
    let gpu = common::gpu();
    let p = pyramid([64, 64], 32, 1);
    let blue = [0.0, 0.0, 1.0, 1.0];
    for px_per_um in [16.0, 1.6] {
        let mut r = Renderer::new(&gpu);
        r.add_slide(SLIDE, p.clone());
        for (row, col) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let key = TileKey {
                level: 0,
                tile: [row, col],
            };
            let mut tile = tile_of(&p, key, &|_, _| [200, 200, 0]);
            for (i, pixel) in tile.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                // (its lower half)
                if row * 32 + i as u32 / 32 >= 32 {
                    pixel.fill(0);
                }
            }
            assert!(r.upload_slide_tile(&gpu, SLIDE, key, &tile));
        }
        // the edge between the halves is in the middle of the view
        let size = (32, 32);
        let edge = 31.5 * UM_PER_PX;
        let mut s = slide_scene(
            view_2d([edge, edge], size, px_per_um),
            slide_layer(0.0, 1.0, 1.0),
        );
        s.views[0].background = blue;
        let img = pollster::block_on(r.capture(&gpu, &s, 1, size));
        assert_eq!(rgb(&img, 16, 4), [200, 200, 0], "{px_per_um}");
        assert_eq!(rgb(&img, 16, 28), [0, 0, 255], "{px_per_um}");
        for y in 0..32 {
            // (between the two there is a mix of them, and nothing darker)
            let [red, green, b] = rgb(&img, 16, y);
            assert_eq!(red, green);
            let whole = common::linear(red) / common::linear(200) + common::linear(b);
            assert!((whole - 1.0).abs() < 0.05, "{px_per_um} at {y}: {red} {b}");
        }
    }
}
