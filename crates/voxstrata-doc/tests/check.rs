//! Checking a study: each fault once, at a place a form can show, in words.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use contracts::{ContractError, Scene, Study};
use serde_json::{Value, json};
use voxstrata_data::sbml::{CellModel, Compartment, Parameter, Rule, Species, Stoichiometry};
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::place::place;
use voxstrata_doc::builder::check::{
    Checked, Checker, Engine, Layer, Level, MAX_MESSAGES, Named, offered, tags,
};
use voxstrata_doc::builder::facts::{Facts, FileFact, MapFault, MeshTag};
use voxstrata_doc::command::{At, Part};

static CHECKER: LazyLock<Checker> = LazyLock::new(Checker::new);

fn read(path: &str) -> Value {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/studies");
    serde_json::from_slice(&std::fs::read(dir.join(path)).unwrap()).unwrap()
}

/// A study and its scene.
type Pair = (Value, Value);

/// A field on a gmsh mesh in 2D.
fn fem() -> Pair {
    let study = read("contracts/study-minimal.json");
    (study, read("contracts/scene-minimal.json"))
}

/// Perfused tissue with a map, on a gmsh mesh in 2D.
fn mapped() -> Pair {
    let study = read("contracts/study-perfusion.json");
    (study, read("contracts/scene-maps.json"))
}

/// The perfused study on lobules, whose zonation is its map.
fn lobules() -> Pair {
    let study = read("contracts/study-perfusion.json");
    (study, read("contracts/scene-lobules.json"))
}

/// The lobules on the voxel engine.
fn lobule_voxels() -> Pair {
    let (mut study, scene) = lobules();
    edit(&mut study, "/fields/0/diffusion", json!(500));
    remove(&mut study, "/perfusion/k_along");
    remove(&mut study, "/perfusion/direction");
    edit(&mut study, "/voxel", json!({"voxel_um": 10}));
    (study, scene)
}

fn polygons() -> Pair {
    let (study, _) = fem();
    (study, read("contracts/scene-polygons.json"))
}

fn vessels() -> Pair {
    let (study, _) = fem();
    (study, read("contracts/scene-vessels.json"))
}

/// The editor's channel: perfused tissue with cells, on the voxel engine.
fn channel() -> Pair {
    (read("channel/study.json"), read("channel/scene.json"))
}

/// Tissue in a bath, on the voxel engine.
fn bath() -> Pair {
    let doc = StudyDoc::blank();
    (
        doc.value(Part::Study).clone(),
        doc.value(Part::Scene).clone(),
    )
}

/// The channel's cells in tissue whose vessel trees are simulated.
fn trees() -> Pair {
    let (mut study, mut scene) = channel();
    let mesh = json!({
        "format": "voxels", "path": "set", "voxel_um": 100,
        "bounds_um": [[0, 0, 0], [800, 800, 800]],
        "terminals": "trees", "terminal_ball_um": 200,
    });
    edit(&mut scene, "/mesh", mesh);
    let pressures = json!([{"tag": "V_root", "pressure": 500}]);
    edit(&mut study, "/perfusion/boundaries", pressures);
    for i in 0..2 {
        edit(
            &mut study,
            &format!("/fields/{i}/boundaries/0/tag"),
            json!("P_root"),
        );
    }
    (study, scene)
}

/// The same tissue with the ends of its vessels as beads.
fn beads() -> Pair {
    let (mut study, mut scene) = trees();
    edit(&mut scene, "/mesh/terminals", json!("beads"));
    remove(&mut scene, "/mesh/terminal_ball_um");
    let pressures =
        ["A_terminal", "P_terminal", "V_terminal"].map(|tag| json!({"tag": tag, "pressure": 500}));
    edit(&mut study, "/perfusion/boundaries", json!(pressures));
    for i in 0..2 {
        edit(
            &mut study,
            &format!("/fields/{i}/boundaries/0/tag"),
            json!("P_terminal"),
        );
    }
    (study, scene)
}

/// Sets the value at `pointer`, whose holder is there. `-` is the end of a list.
fn edit(value: &mut Value, pointer: &str, new: Value) {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    let parent = value.pointer_mut(parent).unwrap_or_else(|| {
        panic!("nothing holds {pointer}");
    });
    match parent {
        Value::Array(items) if key == "-" => items.push(new),
        Value::Array(items) => items[key.parse::<usize>().unwrap()] = new,
        parent => parent[key] = new,
    }
}

fn remove(value: &mut Value, pointer: &str) {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    let parent = value.pointer_mut(parent).unwrap().as_object_mut().unwrap();
    parent.shift_remove(key).unwrap();
}

fn species(id: &str, compartment: &str) -> Species {
    Species {
        id: id.into(),
        name: None,
        units: None,
        compartment: compartment.into(),
        reacts: true,
        boundary: false,
        constant: false,
        amount: false,
        rule: None,
    }
}

fn compartment(id: &str) -> Compartment {
    Compartment {
        id: id.into(),
        name: None,
        units: None,
        size: Some(1e-12),
        constant: true,
        rule: None,
        assigned: false,
    }
}

fn parameter(id: &str, units: &str, rule: Option<Rule>) -> Parameter {
    Parameter {
        id: id.into(),
        name: None,
        units: Some(units.into()),
        value: Some(1.0),
        unsaid: false,
        constant: rule.is_none(),
        rule,
        assigned: false,
    }
}

/// A cell model with the names of the channel's.
fn model() -> CellModel {
    CellModel {
        id: Some("cell".into()),
        species: vec![
            species("S_ext", "Vext"),
            species("P_ext", "Vext"),
            species("S", "Vli"),
            species("G", "store"),
        ],
        compartments: ["Vext", "Vli", "Vvoxel", "store", "spare"]
            .map(compartment)
            .into(),
        parameters: vec![
            parameter("Vmax", "per_min", None),
            parameter("dead", "dimensionless", Some(Rule::Rate)),
            parameter("stress", "dimensionless", Some(Rule::Assignment)),
            parameter("rate", "per_min", Some(Rule::Assignment)),
        ],
        stoichiometries: vec![Stoichiometry {
            id: "n".into(),
            rule: None,
        }],
        algebraic: false,
    }
}

/// What is known of the channel once all of it is read.
fn facts(model: CellModel) -> Facts {
    let found = |part, pointer: &str| (At::new(part, pointer), FileFact::Found);
    Facts {
        files: [
            found(Part::Study, "/scene"),
            found(Part::Study, "/cells/model"),
        ]
        .into(),
        model: Some(Arc::new(model)),
        ..Facts::default()
    }
}

fn check((study, scene): &Pair, facts: &Facts) -> Checked {
    CHECKER.check(study, scene, facts)
}

/// The places and levels of the messages.
fn told(checked: &Checked) -> Vec<(Level, String)> {
    let told = checked.messages.iter();
    told.map(|m| (m.level, format!("{}{}", m.at.part, m.at.pointer)))
        .collect()
}

/// The places of a check that finds errors alone.
fn errors(checked: &Checked) -> Vec<String> {
    let told = told(checked);
    assert!(
        told.iter().all(|(level, _)| *level == Level::Error),
        "{:?}",
        checked.messages
    );
    told.into_iter().map(|(_, at)| at).collect()
}

/// The text of the message at a place.
fn text<'a>(checked: &'a Checked, part: Part, pointer: &str) -> &'a str {
    let at = At::new(part, pointer);
    let mut found = checked.messages.iter().filter(|m| m.at == at);
    let message = found.next().unwrap_or_else(|| {
        panic!("nothing at {pointer}: {:?}", checked.messages);
    });
    assert_eq!(found.next(), None);
    &message.text
}

#[test]
fn a_checker_goes_to_another_thread() {
    fn sent<T: Send + Sync + 'static>() {}
    sent::<Checker>();
    sent::<Checked>();
}

#[test]
fn every_schema_error_is_told_with_its_pointer() {
    let (mut study, mut scene) = channel();
    edit(&mut study, "/fields/0/diffusion", json!(-1));
    edit(&mut study, "/fields/0/porosity", json!("half"));
    edit(&mut study, "/fields/1/id", json!("1P"));
    edit(
        &mut study,
        "/fields/1/diffusion",
        json!({"map": "m", "points": [[0, 1], [1, -2]]}),
    );
    edit(&mut study, "/fields/1/phase", json!("lymph"));
    remove(&mut study, "/perfusion/viscosity");
    edit(&mut study, "/perfusion/boundaries", json!([]));
    edit(&mut study, "/time/outputs", json!([0, 5, 5, 20]));
    edit(&mut study, "/cells/rtol", json!(0));
    edit(&mut study, "/voxel/a~b", json!(1));
    edit(
        &mut study,
        "/voxel/initial_states",
        json!([
            {"id": "a", "center_um": [0, 0], "radius_um": 0, "inside": 1, "outside": 0},
            {"id": "b", "center_um": [0, 0, 0], "inside": 1, "outside": 0},
            {"id": "c", "center_um": [0, 0, 0], "inside": 1, "outside": 0,
             "radius_um": 1, "semiaxes_um": [1, 1, 1]},
        ]),
    );
    edit(&mut scene, "/dimension", json!(4));
    remove(&mut scene, "/mesh/voxel_um");
    let checked = check(&(study, scene), &Facts::default());
    assert!(checked.study.is_none() && checked.scene.is_none());
    assert_eq!(checked.engine, Some(Engine::Voxel));
    let expected = [
        (
            "study/fields/0/diffusion",
            "It must be more than 0, not -1.",
        ),
        (
            "study/fields/0/porosity",
            "It must be a number or a group of fields, not 'half'.",
        ),
        (
            "study/fields/1/id",
            "'1P' is no id: an id starts with a letter and goes on with letters, digits and _.",
        ),
        (
            "study/fields/1/diffusion/points/1/1",
            "It must be more than 0, not -2.",
        ),
        (
            "study/fields/1/phase",
            "It must be 'blood' or 'bile', not 'lymph'.",
        ),
        (
            "study/perfusion/viscosity",
            "'viscosity' is missing: give it a value.",
        ),
        (
            "study/perfusion/boundaries",
            "It must hold at least 1, and holds 0.",
        ),
        (
            "study/time/outputs",
            "It holds the same value twice: remove one.",
        ),
        ("study/cells/rtol", "It must be more than 0, not 0."),
        (
            "study/voxel/a~0b",
            "study/1 knows no 'a~b' here. Remove it in a text editor, or open the study with a \
             version of Studio that knows it.",
        ),
        (
            "study/voxel/initial_states/0/center_um",
            "It must hold at least 3, and holds 2.",
        ),
        (
            "study/voxel/initial_states/0/radius_um",
            "It must be more than 0, not 0.",
        ),
        (
            "study/voxel/initial_states/1",
            "The region has no shape yet: give radius_um or semiaxes_um.",
        ),
        (
            "study/voxel/initial_states/2",
            "The region has two shapes: keep radius_um, or semiaxes_um with rotation_deg.",
        ),
        ("scene/dimension", "It must be at most 3, not 4."),
        (
            "scene/mesh/voxel_um",
            "'voxel_um' is missing: give it a value.",
        ),
    ];
    let found: BTreeSet<_> = (checked.messages.iter())
        .filter(|m| m.layer == Layer::Schema)
        .map(|m| (format!("{}{}", m.at.part, m.at.pointer), m.text.clone()))
        .collect();
    let expected: BTreeSet<_> = expected.map(|(at, text)| (at.into(), text.into())).into();
    assert_eq!(found, expected);
    assert_eq!(checked.errors(), expected.len());
}

#[test]
fn a_wrong_lobule_radius_is_told_at_the_radius_not_at_the_mesh() {
    let (study, mut scene) = lobules();
    edit(&mut scene, "/mesh/lobule_radius_um", json!(-300));
    let checked = check(&(study, scene), &Facts::default());
    assert_eq!(errors(&checked), ["scene/mesh/lobule_radius_um"]);
    assert_eq!(
        checked.messages[0].text,
        "It must be more than 0, not -300."
    );
    // only the scene is not read
    assert!(checked.study.is_some() && checked.scene.is_none());
}

#[test]
fn a_mesh_of_no_known_format_is_told_at_the_format() {
    let (study, mut scene) = fem();
    edit(&mut scene, "/mesh", json!({"format": "stl", "path": "a"}));
    let checked = check(&(study.clone(), scene.clone()), &Facts::default());
    assert_eq!(errors(&checked), ["scene/mesh/format"]);
    assert_eq!(checked.engine, None);
    edit(&mut scene, "/mesh", json!({}));
    let checked = check(&(study, scene), &Facts::default());
    assert_eq!(errors(&checked), ["scene/mesh/format"]);
}

#[test]
fn a_half_made_boundary_is_one_message_at_the_boundary() {
    let (mut study, scene) = bath();
    edit(&mut study, "/fields/0/boundaries/0", json!({"tag": "bath"}));
    let checked = check(&(study.clone(), scene.clone()), &Facts::default());
    assert_eq!(errors(&checked), ["study/fields/0/boundaries/0"]);
    let both = json!({"tag": "bath", "dirichlet": 1, "flux": 1});
    edit(&mut study, "/fields/0/boundaries/0", both);
    let checked = check(&(study, scene), &Facts::default());
    assert_eq!(errors(&checked), ["study/fields/0/boundaries/0"]);
}

#[test]
fn a_number_the_type_cannot_hold_is_told_at_its_place() {
    let (mut study, scene) = fem();
    edit(&mut study, "/mesh/refinements", json!(5_000_000_000_u64));
    let checked = check(
        &(study.clone(), scene.clone()),
        &Facts {
            mesh_tags: Some(edges(&["inlet", "wall"])),
            ..Facts::default()
        },
    );
    assert_eq!(errors(&checked), ["study/mesh/refinements"]);
    assert_eq!(checked.messages[0].layer, Layer::Contract);
}

#[test]
fn the_paths_of_what_is_read_stay_as_they_are_written() {
    let (study, scene) = mapped();
    let checked = check(&(study, scene), &Facts::default());
    let (study, scene) = (checked.study.unwrap(), checked.scene.unwrap());
    assert_eq!(study.scene, Path::new("scene-maps.json"));
    assert_eq!(scene.maps[0].path, Path::new("maps/zonation.tif"));
    assert_eq!(scene.mesh.path(), Some(Path::new("mesh.msh")));
}

#[test]
fn the_times_are_checked_also_where_another_rule_is_broken() {
    let (mut study, scene) = bath();
    let twin = study["fields"][0].clone();
    edit(&mut study, "/fields/-", twin);
    edit(&mut study, "/time/end", json!(70));
    let checked = check(&(study, scene), &Facts::default());
    assert_eq!(
        errors(&checked),
        ["study/fields/1/id", "study/time/outputs"]
    );
}

/// The first refusal of `contracts`, read as a run reads the files, and what it is a check of.
fn refusal((study, scene): &Pair) -> (String, Part) {
    let file = Path::new("study.json");
    let refused = |e: ContractError, part| Err((e.to_string(), part));
    let all = || -> Result<(), (String, Part)> {
        let typed = Scene::from_value(scene.clone(), file);
        let typed_scene = typed.or_else(|e| refused(e, Part::Scene).map(|()| unreachable!()))?;
        let typed = Study::from_value(study.clone(), file);
        let typed_study = typed.or_else(|e| refused(e, Part::Study).map(|()| unreachable!()))?;
        let voxel = CHECKER.check(study, scene, &Facts::default()).engine == Some(Engine::Voxel);
        contracts::check_maps(&typed_study, &typed_scene)
            .and_then(|()| contracts::check_cells(&typed_study, &typed_scene))
            .and_then(|()| match voxel {
                true => contracts::check_voxels(&typed_study, &typed_scene),
                false => contracts::check_fem(&typed_study, &typed_scene),
            })
            .or_else(|e| refused(e, Part::Study))
    };
    all().expect_err("a refusal")
}

/// A study for each message of the pinned contracts that JSON can lead to: the pair it is made
/// from, the edits (`study/...` or `scene/...`), words of the message, and its place.
///
/// Left out are the messages about numbers that are not finite, which JSON does not hold; about a
/// missing field, which are serde's; and those that a rule checked before them takes the place of.
type Row = (
    fn() -> Pair,
    Vec<(&'static str, Value)>,
    &'static str,
    &'static str,
);

// One row a line: a table of refusals.
#[rustfmt::skip]
fn rows() -> Vec<Row> {
    let table = || json!({"map": "zonation", "points": [[0, 1], [1, 2]]});
    let cells = |extra: Value| {
        let mut cells = channel().0["cells"].clone();
        for (key, value) in extra.as_object().unwrap() {
            cells[key] = value.clone();
        }
        cells
    };
    let start = |extra: Value| {
        let mut start = json!({"id": "a", "center_um": [0, 0, 0], "inside": 1, "outside": 0});
        for (key, value) in extra.as_object().unwrap() {
            start[key] = value.clone();
        }
        json!([start])
    };
    let near = |extra: Value| {
        let mut near = json!({"occupancy": "dead", "target": "t", "operator": "face_contact"});
        for (key, value) in extra.as_object().unwrap() {
            near[key] = value.clone();
        }
        json!([near])
    };
    let exclusive = || {
        json!({
            "version": "exclusive/1", "seed": 1, "step_s": 1, "tumor_fraction": 0.5,
            "resistant_fraction": 0.5, "center_um": [0, 0, 0], "semiaxes_um": [1, 1, 1],
        })
    };
    let inflow = |tag: &str, field: &str, points: Value| json!([{"tag": tag, "field": field, "points": points}]);
    let bile_field = |extra: Value| {
        let mut field = json!({"id": "B", "diffusion": 1, "phase": "bile"});
        for (key, value) in extra.as_object().unwrap() {
            field[key] = value.clone();
        }
        field
    };
    let bile = |extra: Value| {
        let mut bile = json!({});
        for (key, value) in extra.as_object().unwrap() {
            bile[key] = value.clone();
        }
        bile
    };
    let agent = |extra: Value| {
        let mut agent = json!({"field": "S", "cell_species": "S"});
        for (key, value) in extra.as_object().unwrap() {
            agent[key] = value.clone();
        }
        json!({"field_t": 3, "agents": [agent]})
    };
    vec![
        // the versions
        (fem, vec![("study/version", json!("study/2"))], "unsupported contract", "study/version"),
        (fem, vec![("scene/version", json!(null))], "missing string field", "scene/version"),
        // the scene
        (fem, vec![("scene/units/length", json!("mm"))], "length unit", "scene/units/length"),
        (fem, vec![("scene/dimension", json!(4))], "dimension must be", "scene/dimension"),
        (fem, vec![("scene/slide", json!({"name": "", "um_per_px": 1}))], "slide: name", "scene/slide/name"),
        (fem, vec![("scene/slide", json!({"name": "a", "um_per_px": 0}))], "slide: um_per_px", "scene/slide/um_per_px"),
        (mapped, vec![("scene/maps/0/id", json!("1"))], "map id '1'", "scene/maps/0/id"),
        (mapped, vec![("scene/maps/-", mapped().1["maps"][0].clone())], "duplicate map id", "scene/maps/1/id"),
        (mapped, vec![("scene/maps/0/um_per_px", json!(0))], "um_per_px must be", "scene/maps/0/um_per_px"),
        (mapped, vec![("scene/dimension", json!(3))], "maps are 2D", "scene/maps"),
        (polygons, vec![("scene/dimension", json!(3))], "polygons is 2D", "scene/mesh/format"),
        (polygons, vec![("scene/mesh/size/max_um", json!(0))], "size.max_um must be > 0", "scene/mesh/size/max_um"),
        (polygons, vec![("scene/mesh/size/dist_min_um", json!(-1))], "size.dist_min_um must be >= 0", "scene/mesh/size/dist_min_um"),
        (polygons, vec![("scene/mesh/size/min_um", json!(30))], "must be <= size.max_um", "scene/mesh/size/min_um"),
        (polygons, vec![("scene/mesh/size/dist_min_um", json!(300))], "must be < size.dist_max_um", "scene/mesh/size/dist_min_um"),
        (vessels, vec![("scene/dimension", json!(2))], "vessels is 3D", "scene/mesh/format"),
        (vessels, vec![("scene/mesh/bounds_um", json!([[0, 0, 0], [1, 0, 1]]))], "is no box", "scene/mesh/bounds_um"),
        (vessels, vec![("scene/mesh/radius_cutoff_um", json!(-1))], "radius_cutoff_um", "scene/mesh/radius_cutoff_um"),
        (vessels, vec![("scene/mesh/size/wall_um", json!(0))], "wall_um must be finite", "scene/mesh/size/wall_um"),
        (vessels, vec![("scene/mesh/size/interior_um", json!(1))], "interior_um must be finite", "scene/mesh/size/interior_um"),
        (vessels, vec![("scene/mesh/terminals", json!("points")), ("scene/mesh/size/bead_um", json!(1))], "carves nothing", "scene/mesh/size/bead_um"),
        (bath, vec![("scene/dimension", json!(2))], "avascular requires dimension", "scene/mesh/format"),
        (bath, vec![("scene/mesh/voxel_um", json!(0))], "voxel_um must be finite", "scene/mesh/voxel_um"),
        (bath, vec![("scene/mesh/bounds_um/1/0", json!(0))], "bounds_um is no box", "scene/mesh/bounds_um"),
        (bath, vec![("scene/mesh/bounds_um/1/0", json!(1e30))], "than a voxel index", "scene/mesh/bounds_um"),
        (bath, vec![("scene/mesh/bounds_um/1/0", json!(850))], "not a multiple", "scene/mesh/bounds_um"),
        (bath, vec![("scene/mesh/bounds_um/1", json!([1e14, 1e14, 100]))], "the grid of", "scene/mesh/voxel_um"),
        (trees, vec![("scene/dimension", json!(2))], "voxels is 3D", "scene/mesh/format"),
        (trees, vec![("scene/mesh/terminal_ball_um", json!(0))], "terminal_ball_um must be", "scene/mesh/terminal_ball_um"),
        (trees, vec![("scene/mesh/bead_um", json!(1))], "is the bead of", "scene/mesh/bead_um"),
        (trees, vec![("scene/mesh/terminal_ball_um", json!(null))], "needs mesh.terminal_ball_um", "scene/mesh/terminals"),
        (beads, vec![("scene/mesh/carve_lumen", json!(true))], "carve_lumen must be false", "scene/mesh/carve_lumen"),
        (beads, vec![("scene/mesh/terminal_ball_um", json!(1))], "is the exchange ball", "scene/mesh/terminal_ball_um"),
        (lobules, vec![("scene/mesh/axial", json!({}))], "mesh.axial is for", "scene/mesh/axial"),
        (lobules, vec![("scene/mesh/mesher", json!("mmg"))], "mesh.mesher", "scene/mesh/mesher"),
        (lobules, vec![("scene/mesh/lobule_radius_um", json!(0))], "lobule_radius_um must be", "scene/mesh/lobule_radius_um"),
        (lobules, vec![("scene/mesh/rings", json!(5))], "rings must be", "scene/mesh/rings"),
        (lobules, vec![("scene/mesh/jitter", json!(1))], "jitter must be", "scene/mesh/jitter"),
        (lobules, vec![("scene/mesh/centre/radius_um", json!(0))], "centre.radius_um must be", "scene/mesh/centre/radius_um"),
        (lobules, vec![("scene/mesh/centre/radius_um", json!(200))], "centre.radius_um + ", "scene/mesh/centre/radius_um"),
        (lobules, vec![("scene/mesh/corner/radius_um", json!(80))], "2 corner.radius_um", "scene/mesh/corner/radius_um"),
        (lobules, vec![("scene/dimension", json!(3)), ("scene/mesh/axial", json!({"height_um": 0}))], "axial.height_um", "scene/mesh/axial/height_um"),
        (lobules, vec![("scene/mesh/size/wall_um", json!(0))], "size.wall_um must be > 0", "scene/mesh/size/wall_um"),
        (lobules, vec![("scene/mesh/size/wall_um", json!(30))], "must be <= size.interior_um", "scene/mesh/size/wall_um"),
        (lobules, vec![("scene/mesh/zonation/map", json!("1"))], "zonation.map '1' must", "scene/mesh/zonation/map"),
        (lobules, vec![("scene/maps", mapped().1["maps"].clone())], "is also the id", "scene/mesh/zonation/map"),
        (lobules, vec![("scene/mesh/outer_tag", json!(""))], "outer_tag must not be empty", "scene/mesh/outer_tag"),
        (lobules, vec![("scene/mesh/area_tag", json!("a/b"))], "area_tag: the tag", "scene/mesh/area_tag"),
        (lobules, vec![("scene/mesh/centre/tag", json!("tissue"))], "equals area_tag", "scene/mesh/centre/tag"),
        // the study alone
        (fem, vec![("study/fields", json!([]))], "fields must not be empty", "study/fields"),
        (fem, vec![("study/fields/-", fem().0["fields"][0].clone())], "duplicate field id", "study/fields/1/id"),
        (fem, vec![("study/fields/0/id", json!("1"))], "field id '1'", "study/fields/0/id"),
        (fem, vec![("study/fields/0/diffusion", json!(0))], "diffusion must be > 0", "study/fields/0/diffusion"),
        (fem, vec![("study/fields/0/decay", json!(-1))], "decay must be >= 0", "study/fields/0/decay"),
        (fem, vec![("study/fields/0/source", json!({"map": "m", "points": []}))], "at least 2 points", "study/fields/0/source"),
        (fem, vec![("study/fields/0/porosity", json!({"map": "m", "points": [[1, 1], [0, 1]]}))], "strictly increasing", "study/fields/0/porosity"),
        (fem, vec![("study/fields/0/boundaries/1/tag", json!("inlet"))], "duplicate boundary tag", "study/fields/0/boundaries/1/tag"),
        (fem, vec![("study/fields/0/advection", json!(true))], "needs a 'perfusion' section", "study/fields/0/advection"),
        (mapped, vec![("study/perfusion/viscosity", json!(0))], "viscosity must be > 0", "study/perfusion/viscosity"),
        (mapped, vec![("study/perfusion/direction", json!(null))], "k_along is the permeability", "study/perfusion/k_along"),
        (mapped, vec![("study/perfusion/k_along", json!(null))], "k_along, the permeability", "study/perfusion/direction"),
        (mapped, vec![("study/perfusion/k_across", json!(0))], "k_across must be > 0", "study/perfusion/k_across"),
        (mapped, vec![("study/perfusion/direction/g0", json!(0))], "g0 must be > 0", "study/perfusion/direction/g0"),
        (mapped, vec![("study/perfusion/boundaries", json!([]))], "at least one boundary", "study/perfusion/boundaries"),
        (mapped, vec![("study/perfusion/boundaries/1/tag", json!("portal_wall"))], "duplicate tag", "study/perfusion/boundaries/1/tag"),
        (mapped, vec![("study/perfusion/terminal_conductance_total_um3_per_s_pa", json!({"A": 0}))], "tree 'A' must be > 0", "study/perfusion/terminal_conductance_total_um3_per_s_pa"),
        (channel, vec![("study/cells/rtol", json!(0))], "rtol must be > 0", "study/cells/rtol"),
        (channel, vec![("study/cells/time_unit_s", json!(0))], "time_unit_s must be > 0", "study/cells/time_unit_s"),
        (channel, vec![("study/cells/parameters", json!([{"id": "a", "value": 1}, {"id": "k", "value": {"map": "m", "points": []}}]))], "'k': value: table", "study/cells/parameters/1/value"),
        (channel, vec![("study/cells/parameters", json!([{"id": "k", "value": 1, "replace": {"map": "m", "above": 1, "value": {"map": "m", "points": []}}}]))], "replace.value: table", "study/cells/parameters/0/replace/value"),
        (fem, vec![("study/solver/linear_rtol", json!(1))], "linear_rtol must be", "study/solver/linear_rtol"),
        (fem, vec![("study/result", json!({"raster": {"um_per_px": 0, "levels": 1}}))], "um_per_px must be", "study/result/raster/um_per_px"),
        (fem, vec![("study/result", json!({"raster": {"um_per_px": 1, "levels": 0}}))], "levels must be", "study/result/raster/levels"),
        (fem, vec![("study/time/end", json!(0))], "time.end must be > 0", "study/time/end"),
        (fem, vec![("study/time/dt", json!(0))], "time.dt must be > 0", "study/time/dt"),
        (fem, vec![("study/time/outputs", json!([]))], "outputs must not be empty", "study/time/outputs"),
        (fem, vec![("study/time/outputs", json!([-1, 10]))], "outputs must be >= 0", "study/time/outputs"),
        (fem, vec![("study/time/outputs", json!([5, 0, 10]))], "strictly increasing", "study/time/outputs"),
        (fem, vec![("study/time/outputs", json!([0]))], "must end at time.end", "study/time/outputs"),
        // the options of the voxel engine
        (bath, vec![("study/voxel", json!({"exclusive": exclusive()}))], "requires an SBML", "study/voxel/exclusive"),
        (channel, vec![("study/voxel", json!({"exclusive": exclusive()})), ("study/voxel/exclusive/step_s", json!(0))], "positive step_s", "study/voxel/exclusive"),
        (channel, vec![("study/voxel", json!({"exclusive": exclusive()}))], "requires fixed steps", "study/voxel/exclusive"),
        (channel, vec![("study/voxel", json!({"exclusive": exclusive(), "neighborhoods": near(json!({}))})), ("study/time/dt", json!(0.5))], "cannot combine", "study/voxel/exclusive"),
        (channel, vec![("study/voxel", json!({"exclusive": exclusive()})), ("study/time/dt", json!(0.5)), ("study/cells/parameters", json!([{"id": "state_code", "value": 1}]))], "state_code", "study/voxel/exclusive"),
        (trees, vec![("study/voxel", json!({"exclusive": exclusive()})), ("study/time/dt", json!(0.5))], "requires an avascular scene for dynamic", "study/voxel/exclusive"),
        (bath, vec![("study/voxel", json!({"neighborhoods": near(json!({}))}))], "requires cells", "study/voxel/neighborhoods/0"),
        (channel, vec![("study/voxel/neighborhoods", near(json!({"occupancy": ""})))], "must name an SBML state", "study/voxel/neighborhoods/0/occupancy"),
        (channel, vec![("study/voxel/neighborhoods", near(json!({"target": ""})))], "must be a unique input", "study/voxel/neighborhoods/0"),
        (channel, vec![("study/voxel/neighborhoods", near(json!({"radius_um": 1})))], "takes no radius_um", "study/voxel/neighborhoods/0"),
        (channel, vec![("study/voxel/neighborhoods", near(json!({"operator": "radius_mean"})))], "requires finite radius_um", "study/voxel/neighborhoods/0"),
        (channel, vec![("study/voxel/neighborhoods", near(json!({"operator": "radius_mean", "radius_um": 1, "blocked_faces": [{"voxel": [0, 0, 0], "axis": "x"}]})))], "cannot use blocked_faces", "study/voxel/neighborhoods/0"),
        (channel, vec![("study/voxel/neighborhoods", near(json!({"operator": "radius_mean", "radius_um": 1e6})))], "less than 128", "study/voxel/neighborhoods/0/radius_um"),
        (channel, vec![("study/voxel/neighborhoods", near(json!({"blocked_faces": [{"voxel": [9, 0, 0], "axis": "x"}]})))], "interior faces", "study/voxel/neighborhoods/0/blocked_faces"),
        (trees, vec![("study/voxel/neighborhoods", near(json!({})))], "neighborhoods requires an avascular", "study/voxel/neighborhoods"),
        (channel, vec![("study/voxel/fluxes", json!(["S", "X"]))], "must name a unique field", "study/voxel/fluxes/1"),
        (trees, vec![("study/voxel/fluxes", json!(["S"]))], "fluxes requires an avascular", "study/voxel/fluxes"),
        (channel, vec![("study/voxel/cell_outputs", json!(["a", "a"]))], "unique nonempty assignment", "study/voxel/cell_outputs/1"),
        (channel, vec![("study/voxel/initial_states", start(json!({"id": "", "radius_um": 1})))], "unique nonempty state", "study/voxel/initial_states/0"),
        (channel, vec![("study/voxel/initial_states", start(json!({"radius_um": 0})))], "needs finite values", "study/voxel/initial_states/0"),
        (lobule_voxels, vec![("study/voxel/voxel_um", json!(0))], "voxel_um must be finite", "study/voxel/voxel_um"),
        (channel, vec![("study/voxel/curve_dt", json!(0))], "curve_dt must be finite", "study/voxel/curve_dt"),
        (channel, vec![("study/voxel/curve_dt", json!(1e-9))], "curve times of the totals", "study/voxel/curve_dt"),
        (trees, vec![("study/voxel/inflow_sampling", json!("step_mean"))], "needs voxel.inflow tables", "study/voxel/inflow_sampling"),
        (channel, vec![("study/voxel/inflow_sampling", json!("step_mean")), ("study/voxel/inflow", inflow("x_min", "S", json!([[0, 1], [20, 1]])))], "requires vessel trees", "study/voxel/inflow_sampling"),
        (trees, vec![("study/voxel/inflow", inflow("P_root", "X", json!([[0, 1]])))], "has no field 'X'", "study/voxel/inflow/0"),
        (trees, vec![("study/fields/-", bile_field(json!({}))), ("study/voxel/inflow", inflow("P_root", "B", json!([[0, 1]])))], "bile phase has no inflow", "study/voxel/inflow/0"),
        (trees, vec![("study/voxel/inflow", json!([{"tag": "P_root", "field": "S", "points": [[0, 1]]}, {"tag": "P_root", "field": "S", "points": [[0, 1]]}]))], "a second table", "study/voxel/inflow/1"),
        (trees, vec![("study/voxel/inflow", inflow("P_root", "S", json!([])))], "points must not be empty", "study/voxel/inflow/0/points"),
        (trees, vec![("study/voxel/inflow_sampling", json!("step_mean")), ("study/voxel/inflow", inflow("P_root", "S", json!([[0, 1]])))], "step_mean needs a table", "study/voxel/inflow/0"),
        (trees, vec![("study/voxel/inflow", inflow("P_root", "S", json!([[0, -1]])))], "finite concentration", "study/voxel/inflow/0"),
        (trees, vec![("study/voxel/inflow", inflow("P_root", "S", json!([[1, 1], [0, 1]])))], "times must be strictly", "study/voxel/inflow/0"),
        (trees, vec![("study/voxel/inflow", inflow("V_root", "S", json!([[0, 1]])))], "'V_root' is no inflow tag", "study/voxel/inflow/0/tag"),
        (channel, vec![("study/voxel/images", json!([{"images": []}]))], "images must not be empty", "study/voxel/images/0/images"),
        (channel, vec![("study/voxel/images", json!([{"times": [3]}]))], "is not one of time.outputs", "study/voxel/images/0/times"),
        (channel, vec![("study/voxel/images", json!([{"times": [5, 0]}]))], "strictly increasing", "study/voxel/images/0/times"),
        (channel, vec![("study/voxel/images", json!([{"images": ["mri"]}]))], "is no image of the run", "study/voxel/images/0/images"),
        (channel, vec![("study/voxel/images", json!([{"level": 1}]))], "above the coarsest level", "study/voxel/images/0/level"),
        (channel, vec![("study/voxel/regions", json!([{"id": "all", "min_um": [0, 0, 0], "max_um": [1, 1, 1]}]))], "the id must be non-empty", "study/voxel/regions/0"),
        (channel, vec![("study/voxel/regions", json!([{"id": "a", "min_um": [0, 0, 0], "max_um": [100, 100, 100]}, {"id": "a", "min_um": [0, 0, 0], "max_um": [100, 100, 100]}]))], "a second region", "study/voxel/regions/1"),
        (channel, vec![("study/voxel/regions", json!([{"id": "a", "min_um": [1, 0, 0], "max_um": [0, 1, 1]}]))], "min_um must be finite", "study/voxel/regions/0/min_um"),
        (channel, vec![("study/voxel/regions", json!([{"id": "a", "min_um": [0, 0, 0], "max_um": [1, 1, 1]}]))], "holds no voxel centre", "study/voxel/regions/0"),
        (channel, vec![("study/voxel/regions", vec![json!({"id": "a", "min_um": [0, 0, 0], "max_um": [1, 1, 1]}); 1001].into())], "at most 1000 regions", "study/voxel/regions"),
        (channel, vec![("study/voxel/mri", json!({"tr_s": 0}))], "tr_s must be finite", "study/voxel/mri/tr_s"),
        (channel, vec![("study/voxel/mri", json!({"flip_deg": 180}))], "flip_deg must be in", "study/voxel/mri/flip_deg"),
        (channel, vec![("study/voxel/mri", json!({"field_t": 2}))], "is no field strength", "study/voxel/mri/field_t"),
        (channel, vec![("study/voxel/mri", json!({"level": 1}))], "above the coarsest level", "study/voxel/mri/level"),
        (channel, vec![("study/voxel/mri", agent(json!({"field": "X"})))], "has no field 'X'", "study/voxel/mri/agents/0"),
        (channel, vec![("study/voxel/mri", agent(json!({}))), ("study/voxel/mri/agents/-", json!({"field": "S", "cell_species": "S"}))], "a second agent", "study/voxel/mri/agents/1"),
        (bath, vec![("study/voxel", json!({"mri": {"field_t": 3, "agents": [{"field": "tracer", "cell_species": "S"}]}}))], "has no cells", "study/voxel/mri/agents/0/cell_species"),
        (channel, vec![("study/voxel/mri", json!({"field_t": 3, "agents": [{"field": "S"}]}))], "cell_species names the species", "study/voxel/mri/agents/0"),
        (channel, vec![("study/voxel/mri", agent(json!({}))), ("study/cells/species", json!([{"field": "P", "species": "P_ext"}]))], "has one: the cells hold", "study/voxel/mri/agents/0/cell_species"),
        (channel, vec![("study/voxel/mri", agent(json!({"r1": {"bile": 1}})))], "is for a field of the bile", "study/voxel/mri/agents/0/r1/bile"),
        (trees, vec![("study/fields/-", bile_field(json!({}))), ("study/voxel/mri", json!({"field_t": 3, "agents": [{"field": "B", "cell_species": "S"}]}))], "cell_species is for a field", "study/voxel/mri/agents/0/cell_species"),
        (channel, vec![("study/voxel/mri", json!({"agents": [{"field": "S", "cell_species": "S"}]}))], "field_t is absent", "study/voxel/mri/field_t"),
        (trees, vec![("study/fields/-", bile_field(json!({}))), ("study/voxel/mri", json!({"field_t": 4.7, "agents": [{"field": "B"}]}))], "r1.bile is absent", "study/voxel/mri/agents/0/r1"),
        (trees, vec![("study/fields/-", bile_field(json!({}))), ("study/voxel/ct", json!({"hu0": 1, "agents": [{"field": "B", "k": [1, 1, 1]}]}))], "k is for a field", "study/voxel/ct/agents/0/k"),
        // the study against its scene: maps and cells
        (mapped, vec![("study/fields/0/diffusion/map", json!("z"))], "unknown map 'z'", "study/fields/0/diffusion/map"),
        (mapped, vec![("study/perfusion/direction/map", json!("z"))], "unknown map 'z'", "study/perfusion/direction/map"),
        (channel, vec![("study/cells/parameters", json!([{"id": "k", "value": {"map": "missing", "points": [[0, 1], [1, 2]]}}]))], "unknown map 'missing'", "study/cells/parameters/0/value/map"),
        (channel, vec![("study/cells/species/1/field", json!("X"))], "unknown field 'X'", "study/cells/species/1/field"),
        (channel, vec![("study/cells/split_step", json!(0))], "split_step must be > 0", "study/cells/split_step"),
        (channel, vec![("study/time/dt", json!(2))], "must be <= cells.split_step", "study/time/dt"),
        // the finite elements
        (fem, vec![("study/bile", json!({}))], "bile: the finite elements", "study/bile"),
        (fem, vec![("study/fields/0/phase", json!("bile"))], "have no bile phase", "study/fields/0/phase"),
        (fem, vec![("study/cells", cells(json!({"species": []})))], "volumes.voxel requires", "study/cells/volumes/voxel"),
        (fem, vec![("study/cells", cells(json!({"species": [], "volumes": {"blood": "a", "cells": "b", "bile": "c"}})))], "volumes.bile: the finite", "study/cells/volumes/bile"),
        // the voxel engine on tissue without vessels
        (bath, vec![("study/bile", json!({}))], "has no bile", "study/bile"),
        (bath, vec![("study/voxel", json!({"voxel_um": 1}))], "avascular tissue takes", "study/voxel"),
        (bath, vec![("study/fields/0/boundaries/0/tag", json!("x_min"))], "has one boundary, 'bath'", "study/fields/0/boundaries/0/tag"),
        (bath, vec![("study/fields/0/boundaries/0/dirichlet", json!(-1))], "concentration on 'bath'", "study/fields/0/boundaries/0"),
        (bath, vec![("study/fields/0/boundaries", json!([]))], "concentration on 'bath'", "study/fields/0/boundaries"),
        (channel, vec![("study/perfusion/k_across", table()), ("scene/dimension", json!(3))], "unknown map", "study/perfusion/k_across/map"),
        (channel, vec![("study/perfusion/terminal_conductance_total_um3_per_s_pa", json!({"A": 1}))], "takes no direction", "study/perfusion"),
        (channel, vec![("study/perfusion/boundaries/0/tag", json!("y_min"))], "requires opposite", "study/perfusion"),
        (channel, vec![("study/perfusion/boundaries/0/pressure", json!(1e300))], "unrepresentable", "study/perfusion"),
        (channel, vec![("study/fields/1/advection", json!(false))], "requires advection=true", "study/fields/1/advection"),
        (channel, vec![("study/fields/1/boundaries", json!([]))], "on the upstream", "study/fields/1/boundaries"),
        (channel, vec![("study/fields/1/boundaries/0/dirichlet", json!(-1))], "on the upstream", "study/fields/1/boundaries/0"),
        (channel, vec![("study/fields/1/boundaries/-", json!({"tag": "y_min", "dirichlet": 1}))], "on the upstream", "study/fields/1/boundaries/1"),
        (channel, vec![("study/fields/1/boundaries/0/tag", json!("x_max"))], "on the upstream", "study/fields/1/boundaries"),
        (channel, vec![("study/fields/1/boundaries/-", json!({"tag": "x_max", "dirichlet": 0}))], "same reservoir faces", "study/fields"),
        (bath, vec![("study/fields/0/id", json!("flow"))], "array of the vessel pieces", "study/fields/0/id"),
        (bath, vec![("study/fields/0/id", json!("mri"))], "the id is the name", "study/fields/0/id"),
        (bath, vec![("study/fields/0/porosity", json!(2))], "the blood's share", "study/fields/0/porosity"),
        (bath, vec![("study/fields/0/decay", json!(1))], "without a decay", "study/fields/0/decay"),
        (bath, vec![("study/fields/0/source", json!(1))], "without a source", "study/fields/0/source"),
        (bath, vec![("study/fields/0/initial", json!(-1))], "initial must be", "study/fields/0/initial"),
        (bath, vec![("study/fields/0/boundaries/0", json!({"tag": "bath", "flux": 1}))], "not a flux", "study/fields/0/boundaries/0"),
        (bath, vec![("study/fields/0/phase", json!("bile"))], "needs the study's bile", "study/fields/0/phase"),
        (bath, vec![("study/time/end", json!(1e9)), ("study/time/outputs", json!([1e9]))], "curve times of the totals", "study/voxel"),
        // on lobules
        (lobule_voxels, vec![("study/voxel", json!({}))], "voxel.voxel_um: a lobules scene", "study/voxel/voxel_um"),
        (lobule_voxels, vec![("study/perfusion", json!(null)), ("study/fields/0/advection", json!(false))], "is perfused on the voxel engine", "study/perfusion"),
        (lobule_voxels, vec![("study/perfusion/boundaries/0/tag", json!("section_edge"))], "is no wall of", "study/perfusion/boundaries/0/tag"),
        (lobule_voxels, vec![("study/perfusion/boundaries", json!([{"tag": "portal_wall", "pressure": 1}]))], "needs the pressure of", "study/perfusion/boundaries"),
        (lobule_voxels, vec![("study/perfusion/boundaries/0/pressure", json!(-1))], "must be above that of", "study/perfusion/boundaries/0/pressure"),
        (lobule_voxels, vec![("study/perfusion/k_across", table())], "k_across: the voxel engine", "study/perfusion/k_across"),
        (lobules, vec![("study/voxel", json!({"voxel_um": 10}))], "direction: the voxel engine", "study/perfusion/direction"),
        (lobule_voxels, vec![("study/perfusion/terminal_conductance_total_um3_per_s_pa", json!({"A": 1}))], "has no vessel trees", "study/perfusion/terminal_conductance_total_um3_per_s_pa"),
        (lobule_voxels, vec![("study/bile", json!({}))], "has no biliary tree", "study/bile"),
        (lobule_voxels, vec![("study/fields/0/boundaries/0/tag", json!("central_wall"))], "where the blood enters", "study/fields/0/boundaries/0/tag"),
        (lobule_voxels, vec![("study/fields/0/boundaries", json!([]))], "no dirichlet on", "study/fields/0/boundaries"),
        (lobule_voxels, vec![("study/fields/0/boundaries/0", json!({"tag": "portal_wall", "flux": 1}))], "no dirichlet on", "study/fields/0/boundaries/0"),
        (lobule_voxels, vec![("study/voxel/inflow", inflow("central_wall", "tracer", json!([[0, 1]])))], "voxel.inflow[0]: tag", "study/voxel/inflow/0/tag"),
        (lobule_voxels, vec![("study/fields/0/diffusion", table())], "takes a constant, not a table", "study/fields/0/diffusion"),
        (lobule_voxels, vec![("scene/maps", json!([{"id": "m", "path": "m", "units": "1", "um_per_px": 1, "origin_um": [0, 0]}])), ("study/cells", cells(json!({"parameters": [{"id": "k", "value": {"map": "m", "points": [[0, 1], [1, 2]]}}]}))), ("study/cells/species", json!([{"field": "tracer", "species": "S_ext"}]))], "zonation map 'zonation'", "study/cells/parameters/0"),
        (fem, vec![("study/voxel", json!({}))], "name no voxel grid", "study/voxel"),
        // on vessels
        (trees, vec![("study/voxel/voxel_um", json!(1))], "sets its voxel edge", "study/voxel/voxel_um"),
        (trees, vec![("study/perfusion", json!(null)), ("study/fields/0/advection", json!(false)), ("study/fields/1/advection", json!(false))], "a voxels scene is perfused", "study/perfusion"),
        (trees, vec![("study/perfusion/boundaries/-", json!({"tag": "X", "pressure": 1}))], "'X' is no tag of", "study/perfusion/boundaries/1/tag"),
        (trees, vec![("study/perfusion/boundaries/0/tag", json!("A_root"))], "needs the pressure of 'V_root'", "study/perfusion/boundaries"),
        (trees, vec![("scene/mesh/terminal_ball_um", json!(10))], "is smaller than", "scene/mesh/terminal_ball_um"),
        (beads, vec![("study/perfusion/terminal_conductance_total_um3_per_s_pa", json!({"A": 1}))], "read in the trees mode alone", "study/perfusion/terminal_conductance_total_um3_per_s_pa"),
        (trees, vec![("study/fields/1/boundaries/0/tag", json!("V_root"))], "is no inflow tag", "study/fields/1/boundaries/0/tag"),
        (beads, vec![("study/bile", json!({}))], "drains through", "study/bile"),
        (trees, vec![("study/bile", bile(json!({"fraction": 1})))], "fraction must be in", "study/bile/fraction"),
        (trees, vec![("study/bile", bile(json!({"k": 0})))], "bile.k must be", "study/bile/k"),
        (trees, vec![("study/bile", bile(json!({"terminal_ball_um": 1})))], "is below the voxel", "study/bile/terminal_ball_um"),
        (trees, vec![("study/bile", bile(json!({"fraction": 0.9})))], "leave the hepatocytes", "study/fields/0/porosity"),
        (trees, vec![("study/bile", json!({})), ("study/fields/-", bile_field(json!({"boundaries": [{"tag": "P_root", "dirichlet": 1}]})))], "remove boundary 'P_root'", "study/fields/2/boundaries/0"),
        (trees, vec![("study/bile", json!({})), ("study/fields/-", bile_field(json!({"porosity": 0.5})))], "leave out its porosity", "study/fields/2/porosity"),
        // the cells on the voxel engine
        (channel, vec![("study/cells/parameters", json!([{"id": "k", "value": 1, "replace": {"map": "m", "above": 1, "value": 1}}]))], "unknown map 'm'", "study/cells/parameters/0/replace/map"),
        (channel, vec![("study/cells/volumes/bile", json!("c"))], "has no bile section", "study/cells/volumes/bile"),
        (channel, vec![("study/cells/species/1/field", json!("S"))], "is linked to 'S_ext' already", "study/cells/species/1/field"),
        (channel, vec![("study/cells/species/1/species", json!("S_ext"))], "is linked already", "study/cells/species/1/species"),
        (channel, vec![("study/cells/species", json!([]))], "need a species linked", "study/cells/species"),
        (trees, vec![("study/bile", json!({})), ("study/fields/-", bile_field(json!({}))), ("study/cells/species/-", json!({"field": "B", "species": "B_ext"}))], "lives in cells.volumes.bile", "study/cells/species/2"),
        (channel, vec![("study/fields/1/porosity", json!(0.3))], "give two", "study/cells/species"),
        (channel, vec![("study/fields/0/porosity", json!(1)), ("study/fields/1/porosity", json!(1))], "leaves the cells no share", "study/fields/0/porosity"),
        (channel, vec![("study/cells/areas", json!(["a"]))], "no area tags", "study/cells/areas"),
        (channel, vec![("study/time/dt", json!(0.4)), ("study/voxel", json!({}))], "must be an even multiple", "study/cells/split_step"),
        (channel, vec![("study/voxel/curve_dt", json!(1.5))], "must be a whole multiple", "study/voxel/curve_dt"),
    ]
}

#[test]
fn each_contract_message_leads_to_its_field_or_section() {
    let mut wrong = Vec::new();
    for (base, edits, words, expected) in rows() {
        let mut pair = base();
        for (at, value) in edits {
            match at.split_once('/').unwrap() {
                ("study", at) => edit(&mut pair.0, &format!("/{at}"), value),
                (_, at) => edit(&mut pair.1, &format!("/{at}"), value),
            }
        }
        let (message, origin) = refusal(&pair);
        let at = place(&message, &pair.0, &pair.1, origin);
        let found = format!("{}{}", at.part, at.pointer);
        if !message.contains(words) || at.pointer.is_empty() || found != expected {
            wrong.push(format!("{expected}: {found}: {message}"));
        }
        // the whole check refuses the study as well
        if check(&pair, &Facts::default()).errors() == 0 {
            wrong.push(format!("{expected}: not an error of the check"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_message_that_names_nothing_leads_to_its_file() {
    let (study, scene) = fem();
    for part in [Part::Study, Part::Scene] {
        assert_eq!(place("no", &study, &scene, part), At::new(part, ""));
    }
}

fn edges(names: &[&str]) -> Vec<MeshTag> {
    let edge = |name: &&str| MeshTag {
        name: (*name).into(),
        dim: 1,
    };
    names.iter().map(edge).collect()
}

#[test]
fn a_boundary_on_an_unknown_tag_is_an_error_where_the_tags_are_known() {
    // told by the check of the contracts and by Studio's: one message
    let (mut study, scene) = bath();
    edit(&mut study, "/fields/0/boundaries/0/tag", json!("inlet"));
    let checked = check(&(study, scene), &Facts::default());
    assert_eq!(errors(&checked), ["study/fields/0/boundaries/0/tag"]);

    let (mut study, scene) = lobules();
    edit(&mut study, "/fields/0/boundaries/0/tag", json!("tissue"));
    edit(&mut study, "/perfusion/boundaries/1/tag", json!(""));
    let checked = check(&(study, scene), &Facts::default());
    assert_eq!(
        errors(&checked),
        [
            "study/fields/0/boundaries/0/tag",
            "study/perfusion/boundaries/1/tag"
        ]
    );
    assert_eq!(
        checked.messages[0].text,
        "The scene has no tag 'tissue'. The scene has central_wall, portal_wall, section_edge."
    );

    // a built mesh; its areas are no boundaries
    let mut mesh_tags = edges(&["inlet"]);
    mesh_tags.push(MeshTag {
        name: "wall".into(),
        dim: 2,
    });
    let facts = Facts {
        mesh_tags: Some(mesh_tags),
        ..Facts::default()
    };
    let checked = check(&fem(), &facts);
    assert_eq!(errors(&checked), ["study/fields/0/boundaries/1/tag"]);
}

#[test]
fn the_tags_of_a_mesh_not_built_are_a_warning() {
    let checked = check(&fem(), &Facts::default());
    assert_eq!(
        told(&checked),
        [
            (Level::Warning, "study/fields/0/boundaries/0/tag".into()),
            (Level::Warning, "study/fields/0/boundaries/1/tag".into()),
        ]
    );
    assert_eq!(checked.errors(), 0);
    let (study, scene) = fem();
    assert!(!tags(&scene, &study, &Facts::default()).known);
}

#[test]
fn an_avascular_scene_without_perfusion_has_the_tag_bath() {
    let of = |(study, scene): Pair| {
        let tags = tags(&scene, &study, &Facts::default());
        assert!(tags.known);
        tags.names
    };
    assert_eq!(of(bath()), ["bath"]);
    let faces = ["x_min", "x_max", "y_min", "y_max", "z_min", "z_max"];
    assert_eq!(of(channel()), faces);
    assert_eq!(of(trees()), ["A_root", "P_root", "V_root"]);
    assert_eq!(of(beads()), ["A_terminal", "P_terminal", "V_terminal"]);
    assert_eq!(
        of(lobules()),
        ["central_wall", "portal_wall", "section_edge"]
    );
    assert_eq!(check(&bath(), &Facts::default()).messages, []);
}

#[test]
fn a_species_the_model_lacks_is_named_with_those_it_has() {
    let (mut study, scene) = channel();
    edit(&mut study, "/cells/species/0/species", json!("Sext"));
    let checked = check(&(study, scene), &facts(model()));
    assert_eq!(errors(&checked), ["study/cells/species/0/species"]);
    assert_eq!(
        checked.messages[0].text,
        "The cell model has no species 'Sext'. It has S_ext, P_ext, S, G."
    );
    assert_eq!(checked.messages[0].layer, Layer::Study);
}

/// The list is of what can be chosen there: not a species the next message would refuse.
#[test]
fn a_species_the_model_lacks_is_named_with_those_that_can_be_exchanged() {
    let said = |model: CellModel| {
        let (mut study, scene) = channel();
        edit(&mut study, "/cells/species/0/species", json!("Sext"));
        let checked = check(&(study, scene), &facts(model));
        assert_eq!(errors(&checked)[0], "study/cells/species/0/species");
        checked.messages[0].text.clone()
    };
    let mut some = model();
    some.species[0].boundary = true;
    some.species[3].rule = Some(Rule::Assignment);
    assert_eq!(
        said(some),
        "The cell model has no species 'Sext'. It has P_ext, S. Its others cannot be exchanged \
         with a field."
    );
    let mut none = model();
    for species in &mut none.species {
        species.constant = true;
    }
    assert_eq!(
        said(none),
        "The cell model has no species 'Sext'. It has none that can be exchanged with a field."
    );
}

#[test]
fn a_species_that_cannot_be_exchanged_is_an_error() {
    let of = |change: fn(&mut Species), pair: Pair| {
        let mut model = model();
        change(&mut model.species[0]);
        let checked = check(&pair, &facts(model));
        let at = "/cells/species/0/species";
        match checked.errors() {
            0 => String::new(),
            _ => text(&checked, Part::Study, at).to_owned(),
        }
    };
    assert_eq!(of(|_| {}, channel()), "");
    assert!(of(|s| s.boundary = true, channel()).contains("a boundary species"));
    assert!(of(|s| s.constant = true, channel()).contains("it is constant"));
    let assigned = of(|s| s.rule = Some(Rule::Assignment), channel());
    assert!(assigned.contains("an assignment rule"));
    assert!(of(|s| s.rule = Some(Rule::Rate), channel()).contains("a rate rule"));
    assert!(of(|s| s.compartment = "Vli".into(), channel()).contains("compartment 'Vli'"));
    // The voxel engine exchanges an amount also where a rate rule sets it, the finite elements
    // do not.
    let amount = |s: &mut Species| {
        s.boundary = true;
        s.rule = Some(Rule::Rate);
        s.amount = true;
    };
    assert_eq!(of(amount, channel()), "");
    assert!(of(amount, fem_cells()).contains("a rate rule"));
}

/// The channel's cells on lobules, which the finite elements run.
fn fem_cells() -> Pair {
    let (mut study, scene) = lobules();
    let mut cells = channel().0["cells"].clone();
    remove(&mut cells, "/volumes/voxel");
    edit(
        &mut cells,
        "/species",
        json!([{"field": "tracer", "species": "S_ext"}]),
    );
    edit(&mut study, "/cells", cells);
    (study, scene)
}

#[test]
fn a_name_the_model_lacks_is_an_error_wherever_it_is_given() {
    let (mut study, scene) = channel();
    edit(&mut study, "/cells/volumes/cells", json!("V"));
    edit(
        &mut study,
        "/cells/parameters",
        json!([{"id": "Km", "value": 1}]),
    );
    edit(&mut study, "/voxel/cell_outputs", json!(["stress", "rate"]));
    let start =
        |id| json!({"id": id, "center_um": [0, 0, 0], "radius_um": 1, "inside": 1, "outside": 0});
    edit(
        &mut study,
        "/voxel/initial_states",
        json!([start("dead"), start("stress")]),
    );
    let checked = check(&(study, scene), &facts(model()));
    assert_eq!(
        errors(&checked),
        [
            "study/cells/volumes/cells",
            "study/cells/parameters/0/id",
            "study/voxel/cell_outputs/1",
            "study/voxel/initial_states/1/id",
        ]
    );
    assert_eq!(
        text(&checked, Part::Study, "/voxel/cell_outputs/1"),
        "'rate' is no dimensionless parameter of the cell model with an assignment rule. It has \
         stress."
    );
}

#[test]
fn what_is_offered_of_a_model_is_what_the_check_takes() {
    let mut given = model();
    given.species.push(Species {
        rule: Some(Rule::Assignment),
        ..species("enzyme", "Vli")
    });
    given.compartments.push(Compartment {
        rule: Some(Rule::Assignment),
        ..compartment("total")
    });
    let offered = |named| -> Vec<&str> {
        let offered = offered(&given, named).into_iter();
        offered.map(|offered| offered.id).collect()
    };
    assert_eq!(offered(Named::Species), ["S_ext", "P_ext", "S", "G"]);
    let compartments = ["Vext", "Vli", "Vvoxel", "store", "spare"];
    assert_eq!(offered(Named::Volume), compartments);
    let parameters = offered(Named::Parameter);
    assert_eq!(parameters[..2], ["Vmax", "dead"]);
    assert_eq!(parameters[2..], compartments);
    let written = [
        "S_ext", "P_ext", "S", "G", "enzyme", "dead", "stress", "rate", "total",
    ];
    assert_eq!(offered(Named::Output), written);
    assert_eq!(offered(Named::Image), ["stress"]);
    assert_eq!(offered(Named::Start), ["dead"]);
    // each other name is an error at its place, and none of these is
    let start =
        |id| json!({"id": id, "center_um": [0, 0, 0], "radius_um": 1, "inside": 1, "outside": 0});
    let species = given.species.iter().map(|s| &s.id);
    let all = species.chain(given.parameters.iter().map(|p| &p.id));
    let all: Vec<&String> = all
        .chain(given.compartments.iter().map(|c| &c.id))
        .collect();
    for id in all {
        for (named, pointer, value) in [
            (Named::Image, "/voxel/cell_outputs", json!([id])),
            (Named::Start, "/voxel/initial_states", json!([start(id)])),
            (Named::Output, "/cells/outputs", json!([id])),
            (Named::Volume, "/cells/volumes/cells", json!(id)),
        ] {
            let (mut study, scene) = match named {
                Named::Image | Named::Start => channel(),
                _ => fem_cells(),
            };
            edit(&mut study, pointer, value);
            let checked = check(&(study, scene), &facts(given.clone()));
            let place = At::new(Part::Study, pointer);
            let mut errors = checked.messages.iter().filter(|m| m.level == Level::Error);
            let refused = errors.any(|m| m.at.is_in(&place));
            assert_eq!(
                !refused,
                offered(named).contains(&id.as_str()),
                "{id} at {pointer}"
            );
        }
    }
}

#[test]
fn a_species_or_a_parameter_is_offered_where_an_engine_takes_it() {
    let mut given = model();
    let with = |id: &str, change: fn(&mut Species)| {
        let mut species = species(id, "Vext");
        change(&mut species);
        species
    };
    given.species.extend([
        with("assigned", |s| s.rule = Some(Rule::Assignment)),
        with("rated", |s| s.rule = Some(Rule::Rate)),
        with("rated_amount", |s| {
            s.rule = Some(Rule::Rate);
            s.amount = true;
        }),
        with("boundary", |s| s.boundary = true),
        with("constant", |s| s.constant = true),
        with("still", |s| s.reacts = false),
    ]);
    given.compartments.push(Compartment {
        rule: Some(Rule::Assignment),
        ..compartment("total")
    });
    let taken =
        |(mut study, scene): Pair, pointer: &str, value: &Value, change: &[(&str, &str)]| {
            for (pointer, id) in change {
                edit(&mut study, pointer, json!(id));
            }
            edit(&mut study, pointer, value.clone());
            let checked = check(&(study, scene), &facts(given.clone()));
            let place = At::new(Part::Study, pointer);
            let mut errors = checked.messages.iter().filter(|m| m.level == Level::Error);
            !errors.any(|m| m.at.is_in(&place))
        };
    let offers = |named, id: &str| offered(&given, named).iter().any(|of| of.id == id);
    for species in &given.species {
        // (its field is in the blood: that is then where the species is)
        let place = [("/cells/volumes/blood", species.compartment.as_str())];
        let engines = [(channel(), "S"), (fem_cells(), "tracer")].map(|(pair, field)| {
            let link = json!([{"field": field, "species": species.id}]);
            taken(pair, "/cells/species", &link, &place)
        });
        let offered = offers(Named::Species, &species.id);
        assert_eq!(
            offered,
            engines.contains(&true),
            "{}: {engines:?}",
            species.id
        );
    }
    let parameters = given.parameters.iter().map(|p| &p.id);
    let compartments = given.compartments.iter().map(|c| &c.id);
    for id in parameters.chain(compartments) {
        let set = json!([{"id": id, "value": 1}]);
        let engines =
            [channel(), fem_cells()].map(|pair| taken(pair, "/cells/parameters", &set, &[]));
        let offered = offers(Named::Parameter, id);
        assert_eq!(offered, engines.contains(&true), "{id}: {engines:?}");
    }
}

#[test]
fn a_parameter_of_the_study_is_one_the_engine_can_set() {
    let of = |(mut study, scene): Pair, id: &str, change: fn(&mut CellModel)| {
        let set = json!([{"id": id, "value": 1}]);
        edit(&mut study, "/cells/parameters", set);
        let mut model = model();
        change(&mut model);
        let checked = check(&(study, scene), &facts(model));
        let expected = match checked.errors() {
            0 => vec![],
            _ => vec!["study/cells/parameters/0/id".to_owned()],
        };
        assert_eq!(errors(&checked), expected, "{id}");
        checked.errors() == 0
    };
    let same = |_: &mut CellModel| {};
    for (id, voxel, fem) in [
        ("Vmax", true, true),
        // a compartment with no species in it, and one with
        ("spare", true, true),
        ("store", false, true),
        // those that follow the tissue
        ("Vext", false, true),
        ("Vli", false, true),
        ("Vvoxel", false, true),
        // set by rules
        ("stress", false, false),
        ("dead", false, true),
        // the start of a species, a stoichiometry
        ("S", false, true),
        ("n", false, true),
        ("nothing", false, false),
    ] {
        assert_eq!(of(channel(), id, same), voxel, "{id} on the voxel engine");
        assert_eq!(of(fem_cells(), id, same), fem, "{id} on finite elements");
    }
    // the value of the study takes the place of a size worked out at the start
    assert!(!of(channel(), "store", |m| m.compartments[3].assigned = true));
    // the voxel engine takes this compartment for the whole voxel where the study names none
    let (mut study, scene) = channel();
    remove(&mut study, "/cells/volumes/voxel");
    assert!(!of((study, scene), "Vvoxel", same));
}

#[test]
fn a_refused_compartment_says_what_to_change() {
    let of = |id: &str, voxel: bool| {
        let (mut study, scene) = channel();
        edit(
            &mut study,
            "/cells/parameters",
            json!([{"id": id, "value": 1}]),
        );
        if !voxel {
            remove(&mut study, "/cells/volumes/voxel");
        }
        let checked = check(&(study, scene), &facts(model()));
        text(&checked, Part::Study, "/cells/parameters/0/id").to_owned()
    };
    assert_eq!(
        of("Vext", true),
        "The compartment 'Vext' follows the tissue (cells.volumes.blood), so the study cannot set \
         its size as well: remove it here."
    );
    assert_eq!(
        of("Vvoxel", false),
        "The voxel engine takes the compartment 'Vvoxel' for the whole voxel, so the study cannot \
         set its size: remove it here."
    );
    assert_eq!(
        of("store", true),
        "The voxel engine holds the compartment 'store', which has species in it, at the size the \
         cell model gives it: remove it here, or change the size in the model."
    );
}

/// The messages at `cells.model`.
fn of_the_model(pair: &Pair, model: CellModel) -> Vec<(Level, String)> {
    let at = At::new(Part::Study, "/cells/model");
    let checked = check(pair, &facts(model));
    let told = checked.messages.iter().filter(|m| m.at == at);
    told.map(|m| (m.level, m.text.clone())).collect()
}

#[test]
fn a_whole_voxel_that_a_rule_sets_is_an_error_where_the_study_names_none() {
    // (the voxel engine then takes the compartment 'Vvoxel', and refuses one a rule sets)
    let ruled = |rule| {
        let mut model = model();
        model.compartments[2].rule = rule;
        model
    };
    let (mut unnamed, scene) = channel();
    assert_eq!(unnamed["cells"]["volumes"]["voxel"], "Vvoxel");
    remove(&mut unnamed, "/cells/volumes/voxel");
    let unnamed = (unnamed, scene);
    for rule in [Rule::Assignment, Rule::Rate] {
        let text = "The voxel engine does not run this cell model: a rule sets the size of the \
            compartment 'Vvoxel', which the engine takes for the whole voxel where the study \
            names none. Give cells.volumes.voxel a compartment no rule sets.";
        assert_eq!(
            of_the_model(&unnamed, ruled(Some(rule))),
            [(Level::Error, text.to_owned())]
        );
    }
    assert_eq!(of_the_model(&unnamed, ruled(None)), []);
    // one that is named has its message where it is named, and another takes its place
    let named = channel();
    assert_eq!(of_the_model(&named, ruled(Some(Rule::Rate))), []);
    let (mut other, scene) = channel();
    edit(&mut other, "/cells/volumes/voxel", json!("spare"));
    let checked = check(&(other, scene), &facts(ruled(Some(Rule::Rate))));
    assert_eq!(errors(&checked), [] as [&str; 0]);
    // the finite elements take no whole voxel
    assert_eq!(of_the_model(&fem_cells(), ruled(Some(Rule::Rate))), []);
}

#[test]
fn a_parameter_without_a_value_that_nothing_sets_is_an_error() {
    // (the simulator loads no such model, with either engine)
    let valueless = |change: fn(&mut CellModel)| {
        let mut model = model();
        (model.parameters[0].value, model.parameters[0].unsaid) = (None, true);
        change(&mut model);
        model
    };
    let text = "The cell model gives its parameter 'Vmax' no value, and neither an initial \
        assignment nor an assignment rule of it sets one: the simulator does not load such a \
        model. Give the parameter a value in the model.";
    for pair in [channel(), fem_cells()] {
        assert_eq!(
            of_the_model(&pair, valueless(|_| {})),
            [(Level::Error, text.to_owned())]
        );
        // a rate needs a value to start from
        let changing = valueless(|model| model.parameters[0].rule = Some(Rule::Rate));
        assert_eq!(of_the_model(&pair, changing).len(), 1);
        let assigned = valueless(|model| model.parameters[0].assigned = true);
        assert_eq!(of_the_model(&pair, assigned), []);
        let ruled = valueless(|model| model.parameters[0].rule = Some(Rule::Assignment));
        assert_eq!(of_the_model(&pair, ruled), []);
        // an algebraic rule may set it: which one it sets takes the model's math
        let algebraic = valueless(|model| model.algebraic = true);
        assert_eq!(of_the_model(&pair, algebraic), []);
        // a value that is no number is one to the simulator
        let no_number = valueless(|model| model.parameters[0].unsaid = false);
        assert_eq!(of_the_model(&pair, no_number), []);
        assert_eq!(of_the_model(&pair, model()), []);
    }
    // only the first of many is named
    let mut many = model();
    for parameter in &mut many.parameters[..2] {
        (parameter.value, parameter.unsaid, parameter.rule) = (None, true, None);
    }
    assert_eq!(of_the_model(&channel(), many).len(), 1);
}

#[test]
fn a_compartment_given_for_two_volumes_is_an_error_of_the_voxel_engine() {
    let with = |(mut study, scene): Pair, key: &str, id: &str| {
        edit(&mut study, &format!("/cells/volumes/{key}"), json!(id));
        errors(&check(&(study, scene), &facts(model())))
    };
    // the species of the study stay in the blood's compartment
    assert_eq!(
        with(channel(), "cells", "Vext"),
        ["study/cells/volumes/cells"]
    );
    assert_eq!(
        with(channel(), "voxel", "Vext"),
        ["study/cells/volumes/voxel"]
    );
    let (mut study, scene) = channel();
    remove(&mut study, "/cells/volumes/voxel");
    let default = with((study, scene), "cells", "Vvoxel");
    assert_eq!(default, ["study/cells/volumes/cells"]);
    assert_eq!(with(fem_cells(), "cells", "Vext"), Vec::<String>::new());
}

#[test]
fn a_parameter_that_is_a_linked_species_is_an_error_of_the_finite_elements() {
    let (mut study, scene) = fem_cells();
    let set = json!([{"id": "P_ext", "value": 1}, {"id": "S_ext", "value": 1}]);
    edit(&mut study, "/cells/parameters", set);
    let checked = check(&(study, scene), &facts(model()));
    assert_eq!(errors(&checked), ["study/cells/parameters/1/id"]);
}

#[test]
fn a_species_linked_twice_is_an_error_of_the_finite_elements() {
    let (mut study, scene) = fem_cells();
    let mut second = study["fields"][0].clone();
    edit(&mut second, "/id", json!("second"));
    edit(&mut study, "/fields/-", second);
    let link = json!({"field": "second", "species": "S_ext"});
    edit(&mut study, "/cells/species/-", link);
    let checked = check(&(study, scene), &facts(model()));
    assert_eq!(errors(&checked), ["study/cells/species/1/species"]);
}

const LISTED: usize = MAX_MESSAGES;

#[test]
fn past_a_number_of_messages_one_says_how_many_more_there_are() {
    let with = |count: usize| {
        let (mut study, scene) = lobules();
        let row = |i| json!({"tag": format!("t{i}"), "dirichlet": 1});
        let rows: Vec<_> = (0..count).map(row).collect();
        edit(&mut study, "/fields/0/boundaries", json!(rows));
        check(&(study, scene), &Facts::default())
    };
    let all = with(LISTED);
    assert_eq!((all.messages.len(), all.errors()), (LISTED, LISTED));
    let more = with(LISTED + 50);
    assert_eq!(more.messages.len(), LISTED + 1);
    assert_eq!(more.messages[..LISTED], all.messages[..]);
    // every error is counted
    assert_eq!(more.errors(), LISTED + 50);
    let last = more.messages.last().unwrap();
    assert_eq!(
        (last.level, &last.at),
        (Level::Error, &At::new(Part::Study, ""))
    );
    assert_eq!(
        last.text,
        "50 more messages are not listed, 50 of them errors."
    );
    let one = with(LISTED + 1);
    let last = &one.messages.last().unwrap().text;
    assert_eq!(last, "1 more message is not listed, 1 of them an error.");
}

#[test]
fn an_error_is_listed_before_any_number_of_warnings() {
    let (mut study, scene) = fem();
    let row = |i| json!({"tag": format!("t{i}"), "dirichlet": 1});
    let rows: Vec<_> = (0..LISTED + 50).map(row).collect();
    edit(&mut study, "/fields/0/boundaries", json!(rows));
    let (cells, _) = fem_cells();
    edit(&mut study, "/cells", cells["cells"].clone());
    edit(&mut study, "/cells/species/0/field", json!("oxygen"));
    edit(&mut study, "/cells/species/0/species", json!("x"));
    let checked = check(&(study, scene), &facts(model()));
    assert_eq!((checked.messages.len(), checked.errors()), (LISTED + 1, 1));
    text(&checked, Part::Study, "/cells/species/0/species");
    let last = checked.messages.last().unwrap();
    assert_eq!(last.level, Level::Warning);
    assert_eq!(last.text, "51 more messages are not listed.");
}

/// A study from an address may be of any size. With each message held against all before it, or
/// the model walked for each name, this one takes minutes; it takes a few seconds in a debug
/// build.
#[test]
fn the_time_of_a_check_grows_with_the_study_and_not_with_its_square() {
    const MANY: usize = 80_000;
    let started = std::time::Instant::now();
    let (mut study, scene) = channel();
    let row = |i| json!({"tag": format!("t{i}"), "dirichlet": 1});
    let rows: Vec<_> = (0..MANY).map(row).collect();
    edit(&mut study, "/fields/0/boundaries", json!(rows));
    let set: Vec<_> = (0..MANY)
        .map(|i| json!({"id": format!("k{i}"), "value": 1}))
        .collect();
    edit(&mut study, "/cells/parameters", json!(set));
    let mut model = model();
    model
        .parameters
        .extend((0..MANY).map(|i| parameter(&format!("p{i}"), "per_min", None)));
    let checked = check(&(study, scene), &facts(model));
    assert!(checked.errors() >= 2 * MANY);
    // the same of what the schema refuses
    let (mut study, scene) = channel();
    let row = |i| json!({"tag": format!("t{i}"), "dirichlet": "x"});
    let rows: Vec<_> = (0..MANY).map(row).collect();
    edit(&mut study, "/fields/0/boundaries", json!(rows));
    let checked = check(&(study, scene), &Facts::default());
    assert!(checked.errors() >= MANY);
    let took = started.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
}

#[test]
fn a_neighborhood_names_parameters_the_voxel_engine_can_use() {
    let with = |near: Value, change: fn(&mut CellModel)| {
        let (mut study, scene) = channel();
        edit(&mut study, "/voxel/neighborhoods", json!([near]));
        let mut model = model();
        model
            .parameters
            .push(parameter("near", "dimensionless", None));
        model
            .parameters
            .push(parameter("share", "dimensionless", None));
        change(&mut model);
        errors(&check(&(study, scene), &facts(model)))
    };
    let near = |occupancy: &str, target: &str, support: &str| {
        json!({"occupancy": occupancy, "target": target, "support_target": support,
               "operator": "face_contact"})
    };
    let at = |key| vec![format!("study/voxel/neighborhoods/0/{key}")];
    let none = Vec::<String>::new();
    assert_eq!(with(near("dead", "near", "share"), |_| {}), none);
    // a state of a rate rule is what is read
    for id in ["x", "stress", "near", "S"] {
        assert_eq!(
            with(near(id, "share", "near"), |_| {}),
            at("occupancy"),
            "{id}"
        );
    }
    // a free parameter is what is written
    for id in ["x", "stress", "dead", "Vmax", "Vvoxel"] {
        assert_eq!(
            with(near("dead", id, "share"), |_| {}),
            at("target"),
            "{id}"
        );
        let support = with(near("dead", "near", id), |_| {});
        assert_eq!(support, at("support_target"), "{id}");
    }
    let assigned = |m: &mut CellModel| m.parameters.last_mut().unwrap().assigned = true;
    assert_eq!(
        with(near("dead", "near", "share"), assigned),
        at("support_target")
    );
}

#[test]
fn an_output_only_an_algebraic_rule_could_set_is_a_warning() {
    let with = |(mut study, scene): Pair| {
        edit(&mut study, "/cells/outputs", json!(["free"]));
        let mut model = model();
        let mut free = parameter("free", "dimensionless", None);
        free.constant = false;
        model.parameters.push(free);
        check(&(study, scene), &facts(model))
    };
    let checked = with(fem_cells());
    let at = "study/cells/outputs/0".to_owned();
    assert_eq!(told(&checked), [(Level::Warning, at)]);
    assert_eq!(
        checked.messages[0].text,
        "Neither a reaction, a rate rule nor an assignment rule of the cell model sets 'free'. The \
         run refuses it as an output unless an algebraic rule does, which Studio does not read."
    );
    assert_eq!(with(channel()).messages, []);
}

#[test]
fn a_name_with_an_apostrophe_leads_to_its_own_place() {
    let place_of = |(study, scene): Pair| {
        let (message, origin) = refusal(&(study.clone(), scene.clone()));
        let at = place(&message, &study, &scene, origin);
        format!("{}{}", at.part, at.pointer)
    };
    let (mut study, scene) = mapped();
    edit(&mut study, "/fields/0/diffusion/map", json!("it's"));
    assert_eq!(place_of((study, scene)), "study/fields/0/diffusion/map");
    let (mut study, scene) = bath();
    edit(
        &mut study,
        "/fields/0/boundaries",
        json!([{"tag": "it", "dirichlet": 1}, {"tag": "it's", "flux": 1}]),
    );
    assert_eq!(place_of((study, scene)), "study/fields/0/boundaries/1");
    let (mut study, scene) = channel();
    edit(&mut study, "/cells/species/0/field", json!("a'b"));
    edit(&mut study, "/cells/species/0/species", json!("c'd"));
    assert_eq!(place_of((study, scene)), "study/cells/species/0/field");
}

#[test]
fn a_long_name_is_cut_where_it_is_quoted() {
    let long = "x".repeat(5000);
    let (mut study, scene) = channel();
    edit(&mut study, "/cells/species/0/species", json!(long));
    edit(&mut study, "/cells/volumes/cells", json!(long));
    edit(
        &mut study,
        "/cells/parameters",
        json!([{"id": long, "value": 1}]),
    );
    edit(&mut study, "/cells/outputs", json!([long]));
    edit(&mut study, "/perfusion/boundaries/0/tag", json!(long));
    edit(&mut study, "/voxel/cell_outputs", json!([long]));
    let mut model = model();
    model.species[2].id = long.clone();
    model.parameters[0].id = "y".repeat(5000);
    let mut facts = facts(model);
    let path = format!("{long}/cell.xml");
    edit(&mut study, "/cells/model", json!(path));
    let at = At::new(Part::Study, "/cells/model");
    facts.files.insert(at, FileFact::Missing);
    let checked = check(&(study, scene), &facts);
    let of_studio = checked.messages.iter().filter(|m| m.layer == Layer::Study);
    let texts: Vec<_> = of_studio.map(|m| &m.text).collect();
    assert!(texts.len() >= 6, "{texts:?}");
    for text in &texts {
        assert!(text.len() < 1200, "{} long: {}", text.len(), &text[..100]);
    }
    // of a path the end is kept, which names the file
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("...x") && t.contains("x/cell.xml is not there"))
    );

    let (mut study, scene) = channel();
    edit(&mut study, &format!("/{long}"), json!(1));
    let checked = check(&(study, scene), &Facts::default());
    assert!(checked.messages[0].text.len() < 200);
}

#[test]
fn a_compartment_a_rule_changes_is_refused_where_the_engine_refuses_it() {
    let at = |pair: Pair, compartment: usize| {
        let mut model = model();
        model.compartments[compartment].rule = Some(Rule::Assignment);
        errors(&check(&pair, &facts(model)))
    };
    assert_eq!(at(channel(), 0), ["study/cells/volumes/blood"]);
    assert_eq!(at(channel(), 3), ["study/cells/model"]);
    assert_eq!(at(fem_cells(), 3), Vec::<String>::new());
}

#[test]
fn an_output_the_cells_do_not_write_is_an_error_of_the_finite_elements() {
    let with = |(mut study, scene): Pair| {
        edit(
            &mut study,
            "/cells/outputs",
            json!(["S", "stress", "Vmax", "x"]),
        );
        told(&check(&(study, scene), &facts(model())))
    };
    let places = ["study/cells/outputs/2", "study/cells/outputs/3"];
    let told = |level| places.map(|at| (level, at.to_owned()));
    assert_eq!(with(fem_cells()), told(Level::Error));
    // the voxel engine writes none of them, and runs
    assert_eq!(with(channel()), told(Level::Warning));
}

#[test]
fn a_file_is_told_by_what_is_known_of_it() {
    let (study, scene) = channel();
    let at = At::new(Part::Study, "/cells/model");
    let with = |fact| {
        let facts = Facts {
            files: [(at.clone(), fact)].into(),
            ..Facts::default()
        };
        let checked = CHECKER.check(&study, &scene, &facts);
        let messages: Vec<_> = checked.messages.into_iter().collect();
        messages
            .into_iter()
            .map(|m| {
                assert_eq!(m.at, at);
                (m.level, m.text)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(with(FileFact::Found), []);
    let one = |level, text: &str| [(level, text.to_owned())];
    assert_eq!(
        with(FileFact::Missing),
        one(
            Level::Error,
            "cell.xml is not there: choose the cell model again."
        )
    );
    assert_eq!(
        with(FileFact::Unreadable("the file is not SBML".into())),
        one(
            Level::Error,
            "cell.xml cannot be read: the file is not SBML"
        )
    );
    assert_eq!(
        with(FileFact::Reading),
        one(Level::Note, "cell.xml is being read.")
    );
}

/// The simulator reads the maps a study names: what is wrong with another one blocks no run, and
/// neither does what only Studio does not do.
#[test]
fn a_map_is_an_error_where_a_run_would_fail_of_it() {
    let (study, mut scene) = mapped();
    let spare = json!({
        "id": "spare", "path": "spare.zarr", "units": "1", "um_per_px": 1, "origin_um": [0, 0]
    });
    scene["maps"].as_array_mut().unwrap().push(spare);
    let last = scene["maps"].as_array().unwrap().len() - 1;
    let used = scene["maps"][0]["id"].as_str().unwrap().to_owned();
    let said = |i: usize, facts: Facts| {
        let at = At::new(Part::Scene, format!("/maps/{i}/path"));
        let checked = CHECKER.check(&study, &scene, &facts);
        let mut of = checked.messages.into_iter().filter(|m| m.at == at);
        let one = of.next().map(|m| (m.level, m.text));
        assert!(of.next().is_none());
        one
    };
    let file = |i: usize, fact: FileFact| {
        let at = At::new(Part::Scene, format!("/maps/{i}/path"));
        said(
            i,
            Facts {
                files: [(at, fact)].into(),
                ..Facts::default()
            },
        )
    };
    let values = |i: usize, fault: MapFault| {
        let id = [used.clone(), "spare".into()][usize::from(i == last)].clone();
        said(
            i,
            Facts {
                map_faults: [(id, fault)].into(),
                ..Facts::default()
            },
        )
    };
    let not_used = "Nothing in the study uses it, so a run does not read it.";
    let level = |said: &Option<(Level, String)>| said.as_ref().map(|(level, _)| *level);
    let ends = |said: &Option<(Level, String)>, end: &str| said.as_ref().unwrap().1.ends_with(end);
    let why = || "it is so.".to_owned();
    for of in [
        &(|i| file(i, FileFact::Missing)) as &dyn Fn(usize) -> Option<(Level, String)>,
        &|i| file(i, FileFact::Unreadable(why())),
        &|i| values(i, MapFault::Broken(why())),
        // (the simulator fails at the first point it samples there)
        &|i| values(i, MapFault::Empty),
    ] {
        let (first, other) = (of(0), of(last));
        assert_eq!(level(&first), Some(Level::Error));
        assert!(!ends(&first, not_used));
        assert_eq!(level(&other), Some(Level::Warning));
        assert!(ends(&other, not_used), "{other:?}");
    }
    for i in [0, last] {
        for said in [
            file(i, FileFact::NotDrawn(why())),
            values(i, MapFault::NotDrawn(why())),
        ] {
            assert_eq!(level(&said), Some(Level::Warning));
            assert!(said.as_ref().unwrap().1.starts_with("Studio cannot draw "));
            assert!(ends(&said, "it is so. The simulator reads it."), "{said:?}");
        }
        assert_eq!(file(i, FileFact::Found), None);
    }
    // what is wrong with the file is said once
    let at = At::new(Part::Scene, "/maps/0/path");
    let both = Facts {
        files: [(at, FileFact::Unreadable(why()))].into(),
        map_faults: [(used.clone(), MapFault::Broken(why()))].into(),
        ..Facts::default()
    };
    assert_eq!(level(&said(0, both)), Some(Level::Error));
}

#[test]
fn a_path_that_is_empty_or_absent_is_an_error() {
    let (mut study, mut scene) = mapped();
    edit(&mut study, "/scene", json!(""));
    edit(&mut scene, "/mesh/path", json!(""));
    edit(&mut scene, "/maps/0/path", json!(""));
    let places = |study: &Value| -> Vec<_> {
        let checked = CHECKER.check(study, &scene, &Facts::default());
        let errors = told(&checked).into_iter();
        let errors = errors.filter(|(level, _)| *level == Level::Error);
        errors.map(|(_, at)| at).collect()
    };
    let expected = ["study/scene", "scene/mesh/path", "scene/maps/0/path"];
    assert_eq!(places(&study), expected);
    remove(&mut study, "/scene");
    assert_eq!(places(&study), expected);
}

#[test]
fn the_channel_study_has_no_message() {
    let checked = check(&channel(), &facts(model()));
    assert_eq!(checked.messages, []);
    assert!(checked.study.is_some() && checked.scene.is_some());
    assert_eq!(checked.engine, Some(Engine::Voxel));
    // nothing known of its files is no fault of the study
    assert_eq!(check(&channel(), &Facts::default()).messages, []);
    for pair in [trees(), beads(), lobules(), lobule_voxels(), fem_cells()] {
        assert_eq!(check(&pair, &Facts::default()).messages, []);
    }
}

#[test]
fn the_engine_of_a_study_is_the_simulators() {
    let dir = tempfile::tempdir().unwrap();
    let golden = [
        fem(),
        mapped(),
        lobules(),
        lobule_voxels(),
        polygons(),
        vessels(),
        channel(),
        bath(),
        trees(),
        beads(),
    ];
    let mut formats = BTreeSet::new();
    for (mut study, scene) in golden {
        formats.insert(scene["mesh"]["format"].as_str().unwrap().to_owned());
        edit(&mut study, "/scene", json!("scene.json"));
        std::fs::write(dir.path().join("scene.json"), scene.to_string()).unwrap();
        for voxel in [None, Some(json!(null)), Some(json!({}))] {
            study.as_object_mut().unwrap().shift_remove("voxel");
            if let Some(voxel) = voxel {
                edit(&mut study, "/voxel", voxel);
            }
            let path = dir.path().join("study.json");
            std::fs::write(&path, study.to_string()).unwrap();
            let expected = match contracts::runs_on_voxels(&path) {
                true => Engine::Voxel,
                false => Engine::Fem,
            };
            let checked = CHECKER.check(&study, &scene, &Facts::default());
            assert_eq!(checked.engine, Some(expected), "{study} {scene}");
        }
    }
    // every format of the contract
    assert_eq!(formats.len(), 6);
}

#[test]
fn every_error_is_counted_at_its_place_listed_or_not() {
    let (mut study, scene) = lobules();
    let row = |i| json!({"tag": format!("t{i}"), "dirichlet": 1});
    let rows: Vec<_> = (0..LISTED + 50).map(row).collect();
    edit(&mut study, "/fields/0/boundaries", json!(rows));
    let checked = check(&(study, scene), &Facts::default());
    let counts = checked.counts();
    let past = At::new(
        Part::Study,
        format!("/fields/0/boundaries/{}/tag", LISTED + 49),
    );
    assert!(checked.messages.iter().all(|m| m.at != past));
    assert_eq!(counts.get(&past), Some(&[1, 0]));
    let errors: usize = counts.values().map(|[errors, _]| errors).sum();
    assert_eq!(errors, checked.errors());
    // the message that stands for the others is of no place
    assert_eq!(counts.get(&At::new(Part::Study, "")), None);
    // warnings are counted beside them
    let (study, scene) = fem();
    let checked = check(&(study, scene), &Facts::default());
    let warnings = checked
        .messages
        .iter()
        .filter(|m| m.level == Level::Warning);
    let counted: usize = checked
        .counts()
        .values()
        .map(|[_, warnings]| warnings)
        .sum();
    assert_eq!(counted, warnings.count());
}
