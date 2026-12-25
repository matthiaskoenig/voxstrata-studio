//! The flow lines of a clipped 3D view stay on the side the clip keeps, on voxels and on
//! meshes.

use std::sync::Arc;

use voxstrata_data::mesh::MeshSource;
use voxstrata_doc::Side;
use voxstrata_doc::present::{
    FlowData, FlowImages, FlowWant, MeshKept, MeshMade, MeshWant, PlaneKey, make, read_flow,
};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::result5::ResultStore;
use voxstrata_io::testing::{Result4Builder, Result5Builder};
use voxstrata_io::zarr3::FsStore;
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker};
use voxstrata_render::{Axis, Segment};

/// Whether `lines` hold segments on both sides of the plane at z = `at` um, and none of them on
/// a side the clip `keep` drops.
fn check(lines: &[Segment], keep: Option<Side>, at: f32) {
    let z = |s: &Segment| [s.a.z, s.b.z];
    let below = lines.iter().any(|s| z(s).iter().all(|&z| z < at - 1.0));
    let above = lines.iter().any(|s| z(s).iter().all(|&z| z > at + 1.0));
    match keep {
        None => assert!(below && above, "the lines run both ways through the plane"),
        Some(Side::Low) => {
            assert!(below, "the lines on the kept side");
            assert!(
                lines.iter().all(|s| z(s).iter().all(|&z| z <= at)),
                "no line beyond the plane"
            );
        }
        Some(Side::High) => {
            assert!(above, "the lines on the kept side");
            assert!(
                lines.iter().all(|s| z(s).iter().all(|&z| z >= at)),
                "no line beyond the plane"
            );
        }
    }
}

const SIDES: [Option<Side>; 3] = [None, Some(Side::Low), Some(Side::High)];

#[test]
fn the_flow_lines_of_voxels_stay_on_the_side_the_clip_keeps() {
    let dir = tempfile::tempdir().unwrap();
    // 40 um across, the fluid going up z
    let speed = |v: f32| move |_: u32, _: u32, _: u32, _: u32| v;
    Result5Builder::new([20, 20, 20], 2.0, &[0.0])
        .field("velocity_x", "um/s", speed(0.0))
        .field("velocity_y", "um/s", speed(0.0))
        .field("velocity_z", "um/s", speed(5.0))
        .write(dir.path());
    let store = pollster::block_on(ResultStore::open(Arc::new(FsStore::new(dir.path()))))
        .expect("the store opens");
    let names: Vec<String> = store.images().iter().map(|i| i.name.clone()).collect();
    let mut opened = std::collections::HashMap::new();
    for name in &names {
        opened.insert(
            name.clone(),
            pollster::block_on(store.field(name)).expect("the field"),
        );
    }
    let images = FlowImages::of(&names, &store.tags(), |n| opened.get(n).cloned());
    let velocity = images.velocity.as_ref().expect("the velocity");
    let key = velocity.key.clone();
    // the middle of the grid along z
    let (lo, hi) = velocity.source.z.grid().bounds();
    let at = 0.5 * (lo.z + hi.z);
    for keep in SIDES {
        let want = FlowWant::Lines {
            plane: PlaneKey {
                image: key.clone(),
                time: 0,
                level: 0,
                axis: Axis::Z,
                position: f64::from(at).to_bits(),
            },
            in_plane: false,
            keep,
        };
        let Ok(FlowData::Lines(lines)) = pollster::block_on(read_flow(&images, &want)) else {
            panic!("the lines");
        };
        check(&lines, keep, at);
    }
}

#[test]
fn the_flow_lines_of_a_mesh_stay_on_the_side_the_clip_keeps() {
    let dir = tempfile::tempdir().unwrap();
    // 4^3 cubes of 10 um, the fluid going up z
    Result4Builder::cubes([4; 3], 10.0, &[0.0])
        .field("glucose", |_, _| 1.0)
        .flow(|p| 1000.0 - 10.0 * p[2], |_| [0.0, 0.0, 5.0])
        .write(dir.path());
    let store = pollster::block_on(Result4Store::open(Arc::new(FsStore::new(dir.path()))))
        .expect("the store opens");
    let source: Arc<dyn MeshSource> = Arc::new(store);
    let maker = MeshMaker::new(Arc::new(MeshInput::new(&source.mesh())));
    let kept = MeshKept::new();
    // the middle of the box along z
    let at = 20.0f32;
    for keep in SIDES {
        let want = MeshWant::FlowLines {
            axis: Axis::Z,
            at: at.to_bits(),
            in_plane: false,
            keep,
        };
        let Ok(MeshMade::Lines(lines)) =
            pollster::block_on(make(&maker, source.as_ref(), &kept, &want))
        else {
            panic!("the lines");
        };
        check(&lines, keep, at);
    }
}
