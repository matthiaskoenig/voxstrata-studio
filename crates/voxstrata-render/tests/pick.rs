//! Picks: the layer under a pixel of a view and the point of it there, read back from the GPU
//! (for a volume the point of its first opacity, for a cutaway the point of its faces, for a
//! mesh the point of its triangles) or, for a slice, the point of its plane.

mod common;

use glam::Vec3;
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    Axis, Camera, Colormap, CutawayLayer, Hit, Layer, LayerKind, MeshLayer, RenderScene, Scale,
    SliceLayer, TriMesh, View, VolumeLayer, VolumeMode,
};

const VOLUME: u64 = 4;

/// Looking down z at the middle of a 32 x 32 grid from above, one pixel a voxel.
fn down_z() -> Camera {
    Camera {
        eye: Vec3::new(16.0, 16.0, 300.0),
        target: Vec3::new(16.0, 16.0, 0.0),
        up: Vec3::Y,
        projection: voxstrata_render::Projection::Orthographic {
            height: 32.0,
            near: 1.0,
            far: 1000.0,
        },
    }
}

fn scene(layers: Vec<Layer>) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: down_z(),
            background: [0.0, 0.0, 0.0, 1.0],
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    }
}

fn layer(id: u64, kind: LayerKind) -> Layer {
    Layer {
        id,
        visible: true,
        kind,
    }
}

/// The pick at `pixel` of view 1 of `scene`, drawn first.
fn pick(
    gpu: &voxstrata_render::Gpu,
    r: &mut voxstrata_render::Renderer,
    scene: &RenderScene,
    pixel: [u32; 2],
) -> Option<Hit> {
    r.render_view(gpu, scene, 1, (32, 32));
    pollster::block_on(r.pick(gpu, 1, pixel, None))
}

fn grid() -> VolumeGrid {
    VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO)
}

fn close(a: Vec3, b: Vec3, tolerance: f32) -> bool {
    (a - b).abs().max_element() <= tolerance
}

#[test]
fn a_pick_on_a_slice_reads_the_plane_point() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|_| 0.5);
    let slice = SliceLayer {
        volume: VOLUME,
        time: 0,
        axis: Axis::Z,
        position: 7.5,
        level: 0,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        edges: false,
        opacity: 1.0,
    };
    let s = scene(vec![layer(10, LayerKind::Slice(slice))]);
    let hit = pick(&gpu, &mut r, &s, [8, 20]).expect("the slice is under the pixel");
    assert_eq!(hit.layer, 10);
    // the centre of pixel (8, 20): x 8.5, y 32 - 20.5, on the plane
    assert!(
        close(hit.position, Vec3::new(8.5, 11.5, 7.5), 1e-3),
        "{:?}",
        hit.position
    );
    // a hidden layer is not picked
    let mut hidden = s.clone();
    hidden.layers[0].visible = false;
    assert_eq!(pick(&gpu, &mut r, &hidden, [8, 20]), None);
}

#[test]
fn a_pick_on_a_volume_reads_the_first_opacity_point() {
    let gpu = common::gpu();
    // opaque below z = 10, clear above it
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|v: [u32; 3]| {
        if v[2] < 10 { 1.0 } else { 0.0 }
    });
    let volume = VolumeLayer {
        min_level: 0,
        volume: VOLUME,
        time: 0,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        density: 1.0,
        opacity: [0.0, 1.0],
        mode: VolumeMode::Composite,
        step: 0.25,
        clip: None,
    };
    let s = scene(vec![layer(11, LayerKind::Volume(volume))]);
    let hit = pick(&gpu, &mut r, &s, [8, 20]).expect("the volume is under the pixel");
    assert_eq!(hit.layer, 11);
    assert!(
        close(hit.position, Vec3::new(8.5, 11.5, 10.0), 1.0),
        "{:?}",
        hit.position
    );
    // a clear volume gives nothing
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|_| 0.0);
    assert_eq!(pick(&gpu, &mut r, &s, [8, 20]), None);
}

#[test]
fn a_pick_on_a_cutaway_reads_its_face_and_one_on_a_mesh_its_triangle() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|_| 0.5);
    let square = TriMesh {
        positions: vec![
            [0.0, 0.0, 25.0],
            [32.0, 0.0, 25.0],
            [32.0, 32.0, 25.0],
            [0.0, 32.0, 25.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
    };
    r.add_mesh(&gpu, 9, &square);
    let cutaway = CutawayLayer {
        min_level: 0,
        volume: VOLUME,
        time: 0,
        clip: None,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        edges: false,
        lumen_grey: [0.0; 4],
        // see-through, as in the iso mode: picked all the same
        opacity: 0.3,
        cut_face: false,
    };
    let mesh = MeshLayer {
        mesh: 9,
        colour: [1.0, 1.0, 1.0, 1.0],
        clip: None,
        lit: true,
    };
    let only_cutaway = scene(vec![layer(12, LayerKind::Cutaway(cutaway))]);
    let hit = pick(&gpu, &mut r, &only_cutaway, [8, 20]).expect("the box's top");
    assert_eq!(hit.layer, 12);
    assert!(
        close(hit.position, Vec3::new(8.5, 11.5, 20.0), 0.05),
        "{:?}",
        hit.position
    );
    // the square above the box is nearer
    let both = scene(vec![
        layer(12, LayerKind::Cutaway(cutaway)),
        layer(13, LayerKind::Mesh(mesh)),
    ]);
    let hit = pick(&gpu, &mut r, &both, [8, 20]).expect("the square");
    assert_eq!(hit.layer, 13);
    assert!(
        close(hit.position, Vec3::new(8.5, 11.5, 25.0), 0.05),
        "{:?}",
        hit.position
    );
}

#[test]
fn a_pick_leaves_the_renderer_settled() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &|v: [u32; 3]| {
        if v[2] < 10 { 1.0 } else { 0.0 }
    });
    let volume = VolumeLayer {
        min_level: 0,
        volume: VOLUME,
        time: 0,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        density: 1.0,
        opacity: [0.0, 1.0],
        mode: VolumeMode::Composite,
        step: 0.25,
        clip: None,
    };
    let s = scene(vec![layer(11, LayerKind::Volume(volume))]);
    r.render_view(&gpu, &s, 1, (32, 32));
    r.collect_feedback(&gpu, true);
    assert!(r.settled(), "{}", r.settle_report());
    // the pick's rays mark the bricks they use too: their feedback is read like a frame's
    pollster::block_on(r.pick(&gpu, 1, [8, 20], None));
    r.collect_feedback(&gpu, true);
    assert!(r.settled(), "{}", r.settle_report());
}
