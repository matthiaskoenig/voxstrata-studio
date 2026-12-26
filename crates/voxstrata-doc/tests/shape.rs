//! What a scene looks like before a run: the box of avascular tissue, the outlines of lobules, and
//! the shapes a study names in them.

use std::path::Path;

use contracts::Scene;
use serde_json::{Value, json};
use voxstrata_doc::builder::shape::{
    BoxShape, Face, LobuleShape, MAX_LOBULE_POINTS, Mark, Outline, Shape, map_not_drawn, marks,
    shape,
};
use voxstrata_doc::command::{At, Part};

const CHANNEL_SCENE: &str = include_str!("studies/channel/scene.json");
const CHANNEL_STUDY: &str = include_str!("studies/channel/study.json");

fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn scene(value: Value) -> Scene {
    Scene::from_value(value, Path::new("scene.json")).expect("the contract takes the scene")
}

fn avascular(bounds: Value, voxel_um: f64) -> Scene {
    scene(json!({
        "version": "scene/1", "dimension": 3, "units": {"length": "um"},
        "mesh": {"format": "avascular", "bounds_um": bounds, "voxel_um": voxel_um}
    }))
}

/// Lobules of radius 300 with veins of 30 and 25 um, `change` made in their mesh.
fn lobules(dimension: u8, change: impl FnOnce(&mut Value)) -> Scene {
    let mut value = value(include_str!("studies/contracts/scene-lobules.json"));
    value["dimension"] = json!(dimension);
    value["mesh"]["rings"] = json!(0);
    value["mesh"]["jitter"] = json!(0.0);
    change(&mut value["mesh"]);
    scene(value)
}

fn of_box(shape: Shape) -> BoxShape {
    match shape {
        Shape::Box(shape) => shape,
        other => panic!("a box, not {other:?}"),
    }
}

fn of_lobules(shape: Shape) -> LobuleShape {
    match shape {
        Shape::Lobules(shape) => shape,
        other => panic!("lobules, not {other:?}"),
    }
}

fn why_none(shape: Shape) -> String {
    match shape {
        Shape::None(why) => why,
        other => panic!("nothing, not {other:?}"),
    }
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6
}

#[test]
fn the_channels_box_has_eight_by_one_by_one_voxels() {
    let shape = of_box(shape(&scene(value(CHANNEL_SCENE)), &value(CHANNEL_STUDY)));
    assert_eq!(shape.dims, [8, 1, 1]);
    assert_eq!(shape.voxel_um, 100.0);
    assert_eq!(shape.bounds, [[0.0, 0.0, 0.0], [800.0, 100.0, 100.0]]);
    let faces = shape.faces.iter();
    let faces: Vec<_> = faces.map(|(n, f)| (n.as_deref().unwrap(), *f)).collect();
    assert_eq!(
        faces,
        [
            (
                "x_min",
                Face {
                    axis: 0,
                    high: false
                }
            ),
            (
                "x_max",
                Face {
                    axis: 0,
                    high: true
                }
            ),
            (
                "y_min",
                Face {
                    axis: 1,
                    high: false
                }
            ),
            (
                "y_max",
                Face {
                    axis: 1,
                    high: true
                }
            ),
            (
                "z_min",
                Face {
                    axis: 2,
                    high: false
                }
            ),
            (
                "z_max",
                Face {
                    axis: 2,
                    high: true
                }
            ),
        ]
    );
}

#[test]
fn the_box_without_perfusion_is_one_bath() {
    for study in [json!({}), json!({"perfusion": null}), json!([1])] {
        let shape = of_box(shape(&scene(value(CHANNEL_SCENE)), &study));
        assert_eq!(shape.faces.len(), 6);
        assert!(
            shape
                .faces
                .iter()
                .all(|(name, _)| name.as_deref() == Some("bath"))
        );
    }
}

#[test]
fn a_box_of_too_many_voxels_is_told_and_not_counted() {
    // 5 000 000 000 voxels along x, which the contract takes and a u32 does not
    let long = avascular(json!([[0, 0, 0], [5e9, 1, 1]]), 1.0);
    let why = why_none(shape(&long, &json!({})));
    assert!(why.contains("on x") && why.contains("5000000000"), "{why}");
    // as many as fit are no work
    let most = avascular(json!([[0, 0, 0], [4_294_967_295u32, 1, 1]]), 1.0);
    assert_eq!(of_box(shape(&most, &json!({}))).dims, [u32::MAX, 1, 1]);
}

/// A picture is of 32 bit numbers: far from the origin these no longer tell a small box's corners
/// apart, nor the camera from what it looks at.
#[test]
fn a_box_too_far_away_for_its_size_is_told() {
    let at = |from: f64, size: f64| {
        let bounds = json!([[from, 0, 0], [from + size, size, size]]);
        shape(&avascular(bounds, size / 10.0), &json!({}))
    };
    for (from, size) in [(1e9, 10.0), (-1e9, 10.0), (1e7, 100.0)] {
        let why = why_none(at(from, size));
        assert!(
            why.contains("too far from the origin for its size"),
            "{why}"
        );
    }
    // a tissue block of 0.8 mm is 10 cm away without harm
    assert_eq!(of_box(at(1e5, 800.0)).dims, [10, 10, 10]);
}

#[test]
fn a_scene_that_was_not_checked_gives_a_reason() {
    let mut bad = avascular(json!([[0, 0, 0], [800, 100, 100]]), 100.0);
    let set = |scene: &mut Scene, bounds: [[f64; 3]; 2], voxel: f64| {
        scene.mesh = contracts::MeshSource::Avascular {
            bounds_um: bounds,
            voxel_um: voxel,
        };
    };
    for (bounds, voxel) in [
        ([[0.0; 3], [800.0, 100.0, 100.0]], 0.0),
        ([[0.0; 3], [800.0, 100.0, 100.0]], 33.0),
        ([[0.0; 3], [f64::NAN, 100.0, 100.0]], 100.0),
        ([[0.0; 3], [0.0; 3]], 100.0),
        ([[0.0; 3], [1e300, 1e300, 1e300]], 1e299),
    ] {
        set(&mut bad, bounds, voxel);
        assert!(!why_none(shape(&bad, &json!({}))).is_empty());
    }
}

#[test]
fn the_outline_of_a_plain_lobule_is_where_its_parameters_say() {
    let shape = of_lobules(shape(&lobules(2, |_| {}), &json!({})));
    let of = |tag: &str| -> Vec<&Vec<[f64; 2]>> {
        let chains = shape.chains.iter().filter(|(name, _)| name == tag);
        chains.map(|(_, points)| points).collect()
    };
    let central = of("central_wall");
    assert_eq!(central.len(), 1);
    assert!(
        central[0]
            .iter()
            .all(|p| (p[0].hypot(p[1]) - 30.0).abs() < 1e-9)
    );
    assert!(near(central[0][0], *central[0].last().unwrap()));
    // the corners of the hexagon, 300 um from the middle, the first straight up
    let half = 300.0 * 3.0f64.sqrt() / 2.0;
    let corners = [
        [0.0, -300.0],
        [half, -150.0],
        [half, 150.0],
        [0.0, 300.0],
        [-half, 150.0],
        [-half, -150.0],
    ];
    let portal = of("portal_wall");
    assert_eq!(portal.len(), 6);
    for corner in corners {
        let around = |chain: &&&Vec<[f64; 2]>| {
            let far = |p: &[f64; 2]| (p[0] - corner[0]).hypot(p[1] - corner[1]);
            chain.iter().all(|p| (far(p) - 25.0).abs() < 1e-6)
        };
        assert_eq!(portal.iter().filter(around).count(), 1, "{corner:?}");
    }
    assert_eq!(of("section_edge").len(), 6);
    assert_eq!(shape.chains.len(), 13);
    // from side to side the hexagon, and from top to bottom without its corners' veins
    let [lo, hi] = shape.bounds;
    assert!(
        near(lo, [-half, -287.5]) && near(hi, [half, 287.5]),
        "{lo:?} {hi:?}"
    );
}

#[test]
fn the_outline_with_jitter_is_the_recorded_one() {
    let scene = lobules(2, |mesh| {
        mesh["jitter"] = json!(0.2);
        mesh["seed"] = json!(7);
    });
    let shape = of_lobules(shape(&scene, &json!({})));
    let chains: Vec<_> = shape
        .chains
        .iter()
        .map(|(tag, points)| (tag.as_str(), points.len()))
        .collect();
    // (written down from voxstrata's own crate `lobules`, v0.3.0-rc.1)
    let [edge, portal] = ["section_edge", "portal_wall"];
    assert_eq!(
        chains,
        [
            (edge, 2),
            (portal, 12),
            (edge, 2),
            (portal, 12),
            (edge, 2),
            (portal, 12),
            (edge, 2),
            (portal, 12),
            (edge, 2),
            (portal, 13),
            (edge, 2),
            (portal, 12),
            ("central_wall", 39),
        ]
    );
    let [lo, hi] = shape.bounds;
    assert!(near(lo, [-233.1512947117388, -293.2954257648172]), "{lo:?}");
    assert!(near(hi, [277.65304593516345, 282.0850940721578]), "{hi:?}");
    // the vein moved with the seed: its first point is 30 um right of its middle
    let central = &shape.chains[12].1;
    assert!(near(central[0], [67.25358537503575, 3.9442959971964875]));
}

/// The voxels around vessels: their box is drawn, and no boundary is of a side of it.
#[test]
fn the_box_of_a_voxel_scene_has_sides_without_a_tag() {
    let voxels = scene(json!({
        "version": "scene/1", "dimension": 3, "units": {"length": "um"},
        "mesh": {
            "format": "voxels", "path": "set", "voxel_um": 100,
            "bounds_um": [[-100, 0, 0], [700, 400, 300]],
            "terminals": "trees", "terminal_ball_um": 200
        }
    }));
    let study = json!({"perfusion": {"boundaries": [{"tag": "V_root"}]}});
    let shape = of_box(shape(&voxels, &study));
    assert_eq!(shape.bounds, [[-100.0, 0.0, 0.0], [700.0, 400.0, 300.0]]);
    assert_eq!((shape.dims, shape.voxel_um), ([8, 4, 3], 100.0));
    assert_eq!(shape.faces.len(), 6);
    assert!(shape.faces.iter().all(|(name, _)| name.is_none()));
}

/// A map is drawn where a box is: near enough for the numbers of a picture.
#[test]
fn a_map_too_far_away_is_told() {
    let why = |lo: [f64; 2], hi: [f64; 2]| map_not_drawn([lo, hi]);
    assert_eq!(why([-5.0, -5.0], [4000.0, 3000.0]), None);
    assert_eq!(why([1e5, 0.0], [1e5 + 800.0, 800.0]), None);
    for (lo, hi) in [
        ([1e9, 0.0], [1e9 + 10.0, 10.0]),
        ([0.0, 0.0], [1e12, 1.0]),
        ([f64::NAN, 0.0], [1.0, 1.0]),
        ([0.0, 0.0], [f64::INFINITY, 1.0]),
    ] {
        let why = why(lo, hi).expect("it is not drawn");
        assert!(why.starts_with("The map is too far"), "{why}");
    }
}

#[test]
fn lobules_of_three_dimensions_wait_for_their_mesh() {
    let why = why_none(shape(&lobules(3, |_| {}), &json!({})));
    assert!(why.contains("Build the mesh"), "{why}");
}

#[test]
fn outlines_of_too_many_points_are_not_drawn() {
    let fine = |wall: f64| {
        let scene = lobules(2, |mesh| {
            mesh["rings"] = json!(4);
            mesh["size"]["wall_um"] = json!(wall);
        });
        shape(&scene, &json!({}))
    };
    let why = why_none(fine(1e-9));
    assert!(why.contains("wall_um"), "{why}");
    let points = of_lobules(fine(0.5))
        .chains
        .iter()
        .map(|(_, c)| c.len())
        .sum::<usize>();
    assert!(points <= MAX_LOBULE_POINTS, "{points}");
    let mut many = lobules(2, |_| {});
    let contracts::MeshSource::Lobules(spec) = &mut many.mesh else {
        unreachable!()
    };
    spec.rings = u32::MAX;
    assert!(why_none(shape(&many, &json!({}))).contains("rings"));
}

#[test]
fn a_mesh_of_a_file_is_drawn_once_it_is_built() {
    let gmsh = scene(json!({
        "version": "scene/1", "dimension": 2, "units": {"length": "um"},
        "mesh": {"format": "gmsh", "path": "tissue.msh"}
    }));
    assert!(why_none(shape(&gmsh, &json!({}))).contains("mesh"));
}

#[test]
fn the_marks_of_a_study_are_its_regions_and_its_starts() {
    let study = json!({"voxel": {
        "regions": [{"id": "core", "min_um": [0, 0, 0], "max_um": [100, 50, 20]}],
        "initial_states": [
            {"id": "a", "center_um": [1, 2, 3], "radius_um": 40, "inside": 1, "outside": 0},
            {"id": "b", "center_um": [1, 2, 3], "semiaxes_um": [10, 20, 30],
             "rotation_deg": [0, 0, 90], "inside": 1, "outside": 0}
        ],
        "exclusive": {"center_um": [9, 9, 9], "semiaxes_um": [5, 6, 7]}
    }});
    let found = marks(&study);
    let places: Vec<_> = found.iter().map(|m| m.at.pointer.as_str()).collect();
    assert_eq!(
        places,
        [
            "/voxel/regions/0",
            "/voxel/initial_states/0",
            "/voxel/initial_states/1",
            "/voxel/exclusive"
        ]
    );
    assert_eq!(
        found[0],
        Mark {
            at: At::new(Part::Study, "/voxel/regions/0"),
            name: "core".into(),
            outline: Outline::Cuboid {
                min: [0.0; 3],
                max: [100.0, 50.0, 20.0]
            },
        }
    );
    let Outline::Ellipsoid {
        semiaxes, sphere, ..
    } = found[1].outline
    else {
        panic!("{:?}", found[1]);
    };
    assert!(sphere && semiaxes == [40.0; 3]);
    // turned by 90 degrees about z, its first axis points along y
    let Outline::Ellipsoid { axes, sphere, .. } = found[2].outline else {
        panic!("{:?}", found[2]);
    };
    assert!(!sphere);
    assert!(axes[0][0].abs() < 1e-12 && (axes[0][1] - 1.0).abs() < 1e-12);
}

#[test]
fn a_mark_that_is_no_shape_yet_is_left_out() {
    let study = json!({"voxel": {
        "regions": [
            {"id": "flat", "min_um": [0, 0, 0], "max_um": [100, 0, 20]},
            {"id": "half", "min_um": [0, 0, 0]},
            {"id": "text", "min_um": ["0", 0, 0], "max_um": [1, 1, 1]}, null, 7
        ],
        "initial_states": [
            {"id": "neg", "center_um": [0, 0, 0], "radius_um": -1},
            {"id": "far", "center_um": [0, 0, 0], "radius_um": 1e300},
            {"id": "none", "center_um": [0, 0, 0]}
        ],
        "exclusive": {"center_um": [0, 0], "semiaxes_um": [1, 1, 1]}
    }});
    assert_eq!(marks(&study), []);
    for study in [
        json!(null),
        json!({"voxel": []}),
        json!({"voxel": {"regions": {}}}),
    ] {
        assert_eq!(marks(&study), []);
    }
}
