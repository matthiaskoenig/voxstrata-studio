//! Meshes: triangles in a flat colour lit by the light at the camera on either side, cut by a
//! clip; the cutaway's boundary drawn see-through over them.

mod common;

use glam::Vec3;
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    Axis, Camera, Clip, Colormap, CutawayLayer, Layer, LayerKind, MeshLayer, Projection,
    RenderScene, Scale, Side, TriMesh, View,
};

const VOLUME: u64 = 4;
const MESH: u64 = 7;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// A square in the plane z = `z` over x, y in 0..`size`, facing +z.
fn square(size: f32, z: f32) -> TriMesh {
    TriMesh {
        positions: vec![
            [0.0, 0.0, z],
            [size, 0.0, z],
            [size, size, z],
            [0.0, size, z],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

/// Looking down z at the middle of a 32 x 32 square from above, x right and y up.
fn from_above() -> Camera {
    Camera {
        eye: Vec3::new(16.0, 16.0, 300.0),
        target: Vec3::new(16.0, 16.0, 0.0),
        up: Vec3::Y,
        projection: Projection::Orthographic {
            height: 32.0,
            near: 1.0,
            far: 1000.0,
        },
    }
}

fn scene(camera: Camera, layers: Vec<Layer>) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera,
            background: BLACK,
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    }
}

fn mesh_layer(colour: [f32; 4], clip: Option<Clip>) -> Layer {
    Layer {
        id: 2,
        visible: true,
        kind: LayerKind::Mesh(MeshLayer {
            mesh: MESH,
            colour,
            clip,
            lit: true,
        }),
    }
}

fn rgb(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let p = img.get_pixel(x, y).0;
    [p[0], p[1], p[2]]
}

/// The linear colour of place `t` of the viridis map.
fn viridis(t: f32) -> [f32; 4] {
    let [r, g, b] = Colormap::Viridis
        .sample(t)
        .map(|c| common::linear((c * 255.0).round() as u8));
    [r, g, b, 1.0]
}

#[test]
fn iso_colours_are_their_levels() {
    let gpu = common::gpu();
    let mut r = common::resident(
        &gpu,
        VOLUME,
        VolumeGrid::new([8; 3], 1, 1.0, Vec3::ZERO),
        0,
        &|_| 0.0,
    );
    // a face turned to the camera takes its colour whole: the legend's colour of its level
    r.add_mesh(&gpu, MESH, &square(32.0, 0.0));
    for t in [0.25, 0.5, 0.75] {
        let colour = viridis(t);
        let img = pollster::block_on(r.capture(
            &gpu,
            &scene(from_above(), vec![mesh_layer(colour, None)]),
            1,
            (32, 32),
        ));
        let want = Colormap::Viridis
            .sample(t)
            .map(|c| (c * 255.0).round() as u8);
        let got = rgb(&img, 16, 16);
        assert!(
            got.iter()
                .zip(want.iter())
                .all(|(a, b)| a.abs_diff(*b) <= 1),
            "{got:?} against {want:?} at {t}"
        );
    }
    // seen from behind it is lit too; turned, by the light at the camera
    let sphere = sphere(10.0, Vec3::splat(16.0));
    r.add_mesh(&gpu, MESH, &sphere);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene(
            Camera::orbit(Vec3::splat(16.0), 60.0, 0.7, 0.4),
            vec![mesh_layer(viridis(0.5), None)],
        ),
        1,
        (96, 96),
    ));
    common::assert_golden(&gpu, "iso_sphere", &img, 3, 0.01);
}

#[test]
fn a_clip_cuts_a_mesh() {
    let gpu = common::gpu();
    let mut r = common::resident(
        &gpu,
        VOLUME,
        VolumeGrid::new([8; 3], 1, 1.0, Vec3::ZERO),
        0,
        &|_| 0.0,
    );
    r.add_mesh(&gpu, MESH, &square(32.0, 0.0));
    let clip = Clip::across(Axis::X, 16.0, Side::Below);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene(from_above(), vec![mesh_layer(viridis(0.5), Some(clip))]),
        1,
        (32, 32),
    ));
    assert_ne!(rgb(&img, 8, 16), [0, 0, 0], "the side kept");
    assert_eq!(rgb(&img, 24, 16), [0, 0, 0], "the side cut away");
    // removed, it draws nothing
    r.remove_mesh(MESH);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene(from_above(), vec![mesh_layer(viridis(0.5), None)]),
        1,
        (32, 32),
    ));
    assert_eq!(rgb(&img, 8, 16), [0, 0, 0]);
}

#[test]
fn the_boundary_is_see_through_by_the_opacity_slider() {
    let gpu = common::gpu();
    // a grid of grey 0.5 values on the grey map, a white square inside it
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &|_| 0.5);
    r.add_mesh(&gpu, MESH, &square(32.0, 10.0));
    let boundary = |opacity: f32| Layer {
        id: 3,
        visible: true,
        kind: LayerKind::Cutaway(CutawayLayer {
            min_level: 0,
            volume: VOLUME,
            time: 0,
            clip: None,
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Grey,
            edges: false,
            lumen_grey: [0.0; 4],
            opacity,
            cut_face: false,
        }),
    };
    let white = [1.0, 1.0, 1.0, 1.0];
    let shot = |r: &mut voxstrata_render::Renderer, opacity: f32| {
        let img = pollster::block_on(r.capture(
            &gpu,
            &scene(
                from_above(),
                vec![mesh_layer(white, None), boundary(opacity)],
            ),
            1,
            (32, 32),
        ));
        common::linear(img.get_pixel(16, 16).0[0])
    };
    let grey = common::linear(Colormap::Grey.table()[128][0]);
    // opaque: the boundary's grey; clear: the square inside
    assert!((shot(&mut r, 1.0) - grey).abs() < 0.01);
    assert!((shot(&mut r, 0.0) - 1.0).abs() < 0.01);
    // between: the top face over the square, the bottom face hidden under it
    let half = shot(&mut r, 0.5);
    let want = 0.5 * grey + 0.5 * 1.0;
    assert!((half - want).abs() < 0.02, "{half} against {want}");
    // with nothing inside, the near face over the far one, both seen
    r.remove_mesh(MESH);
    let empty = shot(&mut r, 0.5);
    let want = 0.5 * grey + 0.25 * grey;
    assert!((empty - want).abs() < 0.02, "{empty} against {want}");
}

/// A sphere of `radius` about `centre`: latitude-longitude triangles.
fn sphere(radius: f32, centre: Vec3) -> TriMesh {
    let (rings, segments) = (16u32, 32u32);
    let mut mesh = TriMesh::default();
    for i in 0..=rings {
        let theta = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..segments {
            let phi = std::f32::consts::TAU * j as f32 / segments as f32;
            let n = Vec3::new(
                theta.sin() * phi.cos(),
                theta.sin() * phi.sin(),
                theta.cos(),
            );
            mesh.positions.push((centre + n * radius).to_array());
            mesh.normals.push(n.to_array());
        }
    }
    for i in 0..rings {
        for j in 0..segments {
            let a = i * segments + j;
            let b = i * segments + (j + 1) % segments;
            let (c, d) = (a + segments, b + segments);
            mesh.indices.extend([a, c, b, b, c, d]);
        }
    }
    mesh
}

#[test]
fn an_opaque_boundary_opened_by_the_clip_is_a_box_seen_into() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &|_| 0.5);
    let boundary = Layer {
        id: 3,
        visible: true,
        kind: LayerKind::Cutaway(CutawayLayer {
            min_level: 0,
            volume: VOLUME,
            time: 0,
            clip: Some(Clip::across(Axis::Z, 10.0, Side::Below)),
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Grey,
            edges: false,
            lumen_grey: [0.0; 4],
            opacity: 1.0,
            cut_face: false,
        }),
    };
    let img =
        pollster::block_on(r.capture(&gpu, &scene(from_above(), vec![boundary]), 1, (32, 32)));
    // through the opening of the clip, no cut face: the box's floor, lit as the grey it is
    let seen = common::linear(img.get_pixel(16, 16).0[0]);
    let grey = common::linear(Colormap::Grey.table()[128][0]);
    assert!((seen - grey).abs() < 0.01, "{seen} against {grey}");
}
