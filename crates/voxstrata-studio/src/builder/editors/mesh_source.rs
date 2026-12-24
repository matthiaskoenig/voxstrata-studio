//! What the mesh of a scene is made from: one of six formats, and the switch between them.

use egui::Ui;
use serde_json::{Map, Value, json};
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::form::{Choice, Field, FormEdit};

use super::tag::maps;
use super::{BuilderEditors, notes_of};
use crate::builder::outline::SCENE;

/// A format of a mesh.
struct Format {
    /// Its name in a scene.
    name: &'static str,
    /// What it is, on one line.
    line: &'static str,
    /// The dimension it is of; none: either.
    dimension: Option<u8>,
    /// The values a new one starts with where it requires them: those of the examples of the
    /// contract (`docs/contracts.md`, and `docs/examples.md` for the sizes of polygons). A path is
    /// empty: the file of an example is on nobody's disk.
    example: fn() -> Value,
}

/// The formats, in the order of the contract. This is the one place with their example values.
const FORMATS: [Format; 6] = [
    Format {
        name: "gmsh",
        line: "A mesh made with gmsh, in 2D or 3D",
        dimension: None,
        example: || json!({"path": ""}),
    },
    Format {
        name: "polygons",
        line: "Outlines of tissue, meshed in 2D",
        dimension: Some(2),
        example: || {
            json!({
                "path": "",
                "size": {"min_um": 5, "max_um": 20, "dist_min_um": 10, "dist_max_um": 200},
            })
        },
    },
    Format {
        name: "lobules",
        line: "Hexagonal lobules made from numbers",
        dimension: None,
        example: || {
            json!({
                "centre": {"radius_um": 30, "tag": "central_wall"},
                "corner": {"radius_um": 25, "tag": "portal_wall"},
                "outer_tag": "field_cut",
                "area_tag": "tissue",
                "zonation": {"map": ZONATION},
            })
        },
    },
    Format {
        name: "vessels",
        line: "Vessel trees in tissue, meshed in 3D",
        dimension: Some(3),
        example: || {
            json!({
                "path": "",
                "bounds_um": [[-5000, -5000, 0], [110000, 110000, 25000]],
                "size": {"wall_um": 200, "interior_um": 5000},
            })
        },
    },
    Format {
        name: "voxels",
        line: "Vessel trees on a grid of voxels, in 3D",
        dimension: Some(3),
        example: || {
            json!({
                "path": "",
                "bounds_um": [[0, 0, 0], [100000, 100000, 20000]],
                "voxel_um": 400,
                "terminals": "trees",
                "terminal_ball_um": 4000,
            })
        },
    },
    Format {
        name: "avascular",
        line: "A box of tissue without vessels, in 3D",
        dimension: Some(3),
        example: || {
            json!({
                "bounds_um": [[0, 0, 0], [3000, 3000, 3000]],
                "voxel_um": 100,
            })
        },
    },
];

/// The map of new lobules.
const ZONATION: &str = "zonation";

/// The format called `name`.
fn format_of(name: Option<&Value>) -> Option<&'static Format> {
    let name = name?.as_str()?;
    FORMATS.iter().find(|format| format.name == name)
}

impl BuilderEditors<'_> {
    /// The row of the format of a mesh, with what it is under it.
    pub(super) fn mesh_format(&self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let format = format_of(field.value)?;
        if field.read_only {
            return None;
        }
        let edits = self.formats(ui, field);
        field.tell(ui, &format!("{}.", format.line));
        Some(edits)
    }

    /// A mesh that is not there or has no format known here: one is chosen over what there is.
    pub(super) fn mesh(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let format = field.value.and_then(|mesh| mesh.get("format"));
        if field.read_only || format_of(format).is_some() {
            return None;
        }
        let mut row = field.clone();
        row.name = "mesh format".into();
        row.title = "mesh format".into();
        row.required = true;
        let mut edits = Vec::new();
        if field.value.is_some_and(|mesh| !mesh.is_null()) {
            row.notes.clear();
            row.reveal = None;
            // (its text is not a format to show in the box)
            row.value = format;
            edits = self.formats(ui, &row);
            let notes = notes_of(field);
            edits.extend(self.form(ui, field, field.at(), &notes).edits);
        } else {
            edits.extend(self.formats(ui, &row));
        }
        Some(edits)
    }

    /// The row `field` that offers the formats.
    fn formats(&self, ui: &mut Ui, field: &Field<'_>) -> Vec<FormEdit> {
        let names = FORMATS.each_ref().map(|format| format.name);
        let more = |i: usize| Choice {
            beside: FORMATS.get(i).map(|format| format.line.into()),
            ..Choice::default()
        };
        let (chosen, _) = field.row(ui, |ui| field.choose(ui, &names, "", more));
        let chosen = chosen.and_then(|name| FORMATS.iter().find(|format| format.name == name));
        chosen.map_or_else(Vec::new, |format| {
            switched(self.doc.value(Part::Scene), format)
        })
    }
}

/// The edits that make the mesh of `scene` one of the format `to`: what both have is kept, and
/// what is missing then starts with the values of the example. The dimension goes with it.
fn switched(scene: &Value, to: &Format) -> Vec<FormEdit> {
    let root = &*SCENE;
    let variants = root["$defs"]["MeshSource"]["oneOf"].as_array();
    let schema = variants.into_iter().flatten().find(|schema| {
        let format = &schema["properties"]["format"]["const"];
        format == to.name
    });
    let Some(schema) = schema else {
        return Vec::new();
    };
    let mut example = (to.example)();
    if let Some(map) = example.pointer_mut("/zonation/map") {
        *map = free_map(scene).into();
    }
    let was = scene["mesh"].as_object().cloned().unwrap_or_default();
    let mut mesh = Map::new();
    mesh.insert("format".into(), to.name.into());
    for (key, value) in kept(root, schema, &was, &example) {
        mesh.entry(key).or_insert(value);
    }
    if mesh.get("terminals").is_some_and(|kind| kind != "trees") {
        // (the ball is one of trees, and refused beside others)
        mesh.shift_remove("terminal_ball_um");
    } else if mesh.contains_key("terminals")
        && let Some(ball) = example.get("terminal_ball_um")
    {
        mesh.entry("terminal_ball_um").or_insert(ball.clone());
    }
    let put = |key: &str, value: Value| {
        let pointer = format!("/{key}");
        match scene.get(key) {
            Some(_) => FormEdit::Set(pointer, value),
            None => {
                let place = scene.as_object().map_or(0, Map::len);
                FormEdit::Insert(pointer, place, value)
            }
        }
    };
    let mut edits = vec![put("mesh", Value::Object(mesh))];
    if let Some(dimension) = to.dimension
        && scene["dimension"] != dimension
    {
        edits.push(put("dimension", dimension.into()));
    }
    edits
}

/// What of `was` an object of `schema` may have too, and then what it requires besides, of
/// `example`.
fn kept(
    root: &Value,
    schema: &Value,
    was: &Map<String, Value>,
    example: &Value,
) -> Map<String, Value> {
    let mut mesh = Map::new();
    for (key, value) in was {
        let schema = resolved(root, &schema["properties"][key]);
        if !fits(root, schema, value) {
            continue;
        }
        let value = match value.as_object() {
            Some(inner) if schema["properties"].is_object() => {
                let inner = kept(root, schema, inner, &example[key]);
                if inner.is_empty() {
                    continue;
                }
                Value::Object(inner)
            }
            _ => value.clone(),
        };
        mesh.insert(key.clone(), value);
    }
    let required = schema["required"].as_array().into_iter().flatten();
    for key in required.filter_map(Value::as_str) {
        if let Some(value) = example.get(key) {
            mesh.entry(key).or_insert_with(|| value.clone());
        }
    }
    mesh
}

/// The schema that `schema` refers to, or itself.
fn resolved<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let target = schema["$ref"].as_str().and_then(|at| at.strip_prefix('#'));
    target
        .and_then(|pointer| root.pointer(pointer))
        .unwrap_or(schema)
}

/// Whether a value of `schema` may be of the kind of `value`: of its type, and one of its names. A
/// number out of its range is kept: the check says so.
fn fits(root: &Value, schema: &Value, value: &Value) -> bool {
    let schema = resolved(root, schema);
    for key in ["oneOf", "anyOf"] {
        if let Some(schemas) = schema[key].as_array() {
            return schemas.iter().any(|schema| fits(root, schema, value));
        }
    }
    if let Some(constant) = schema.get("const") {
        return constant == value;
    }
    if let Some(names) = schema["enum"].as_array() {
        return names.contains(value);
    }
    let is = |kind: &Value| match kind.as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("boolean") => value.is_boolean(),
        Some("number") => value.is_number(),
        Some("integer") => value.is_i64() || value.is_u64(),
        _ => false,
    };
    match &schema["type"] {
        Value::Array(kinds) => kinds.iter().any(is),
        kind => is(kind),
    }
}

/// A name for the map of new lobules that no map of `scene` has.
fn free_map(scene: &Value) -> String {
    let maps = maps(scene);
    let numbered = (2..).map(|n| format!("{ZONATION}_{n}"));
    let mut names = std::iter::once(ZONATION.to_owned()).chain(numbered);
    let free = names.find(|name| !maps.contains(&name.as_str()));
    free.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// A scene whose mesh is of the format `format`, as one that is switched to from a new one.
    fn scene_of(format: &Format) -> Value {
        let mut scene = json!({
            "version": contracts::SCENE_VERSION, "dimension": 2, "units": {"length": "um"}
        });
        switch(&mut scene, format);
        scene
    }

    fn switch(scene: &mut Value, to: &Format) {
        for edit in switched(scene, to) {
            match edit {
                FormEdit::Set(at, value) | FormEdit::Insert(at, _, value) => {
                    scene[&at[1..]] = value;
                }
                FormEdit::Remove(at) => panic!("{at} is removed"),
            }
        }
    }

    #[test]
    fn the_formats_are_those_of_the_contract_and_each_has_its_own_line() {
        let root = &*SCENE;
        let formats = root["$defs"]["MeshSource"]["oneOf"].as_array().unwrap();
        let formats = formats.iter().map(|f| &f["properties"]["format"]["const"]);
        let formats: Vec<_> = formats.map(|name| name.as_str().unwrap()).collect();
        assert_eq!(formats, FORMATS.each_ref().map(|format| format.name));
        for format in &FORMATS {
            // (it is one line of a form)
            assert!(format.line.len() < 45, "{}", format.line);
        }
    }

    #[test]
    fn a_switch_between_any_two_formats_is_a_scene_but_for_voxels_that_do_not_fill_the_box() {
        let mut refused = Vec::new();
        for from in &FORMATS {
            for to in &FORMATS {
                let mut scene = scene_of(from);
                switch(&mut scene, to);
                assert_eq!(scene["mesh"]["format"], to.name);
                if let Err(why) = contracts::Scene::from_value(scene, Path::new("scene.json")) {
                    refused.push((from.name, to.name, why.to_string()));
                }
            }
        }
        let pairs: Vec<_> = refused.iter().map(|(from, to, _)| (*from, *to)).collect();
        assert_eq!(pairs, [("vessels", "voxels")], "{refused:?}");
    }

    #[test]
    fn what_two_formats_call_the_same_is_kept_where_it_fits() {
        let mut scene = scene_of(&FORMATS[3]);
        scene["mesh"]["size"] = json!({"wall_um": 7, "interior_um": 70, "bead_um": 3});
        scene["mesh"]["terminals"] = json!("points");
        scene["mesh"]["mesher"] = json!("own");
        let vessels = scene.clone();
        // lobules have walls and an inside, and no beads
        switch(&mut scene, &FORMATS[2]);
        assert_eq!(
            scene["mesh"]["size"],
            json!({"wall_um": 7, "interior_um": 70})
        );
        assert_eq!(scene["mesh"]["mesher"], json!("own"));
        assert_eq!(scene["dimension"], json!(3));
        // polygons have none of these sizes
        let mut scene = vessels.clone();
        switch(&mut scene, &FORMATS[1]);
        let size = json!({"min_um": 5, "max_um": 20, "dist_min_um": 10, "dist_max_um": 200});
        assert_eq!(scene["mesh"]["size"], size);
        // voxels have no points
        let mut scene = vessels.clone();
        switch(&mut scene, &FORMATS[4]);
        assert_eq!(scene["mesh"]["terminals"], json!("trees"));
        // beads have no ball
        let mut scene = vessels;
        scene["mesh"]["terminals"] = json!("beads");
        switch(&mut scene, &FORMATS[4]);
        assert_eq!(scene["mesh"]["terminals"], json!("beads"));
        assert!(scene["mesh"]["terminal_ball_um"].is_null());
    }
}
