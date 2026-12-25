//! The mesh `voxstrata mesh` writes (`mesh.json`), read.

use serde_json::{Value, json};
use voxstrata_data::mesh::NO_INDEX;
use voxstrata_io::mesh_json::{read, read_to_run};

/// Two triangles of two tags, one side tagged twice.
fn plane() -> Value {
    json!({
        "tags": [
            {"name": "inlet", "value": 1, "dim": 1},
            {"name": "outer", "value": 1, "dim": 1},
            {"name": "tissue", "value": 1, "dim": 2},
            {"name": "tumour", "value": 1, "dim": 2},
        ],
        "vertices": [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
        "triangles": [[0, 1, 2], [0, 2, 3]],
        "triangle_tags": [3, 2],
        "edges": [[0, 3], [1, 2], [0, 3]],
        "edge_tags": [0, 0, 1],
    })
}

/// Two tetrahedra on a face.
fn space() -> Value {
    json!({
        "tags": [
            {"name": "wall", "value": 1, "dim": 2},
            {"name": "tissue", "value": 1, "dim": 3},
        ],
        "vertices": [[0, 0, 0], [10, 0, 0], [0, 10, 0], [0, 0, 10], [0, 0, -10]],
        "tetrahedra": [[0, 1, 2, 3], [0, 2, 1, 4]],
        "tetrahedron_tags": [1, 1],
        "faces": [[0, 1, 2]],
        "face_tags": [0],
        "cell_fields": [["size", [1.0, 2.0]]],
    })
}

/// What `read` says against `value`.
fn refusal(value: &Value) -> String {
    let bytes = value.to_string();
    let why = read(bytes.as_bytes()).err();
    why.unwrap_or_else(|| panic!("read: {bytes}")).to_string()
}

/// `value` with the one at `pointer` replaced.
fn with(mut value: Value, pointer: &str, new: Value) -> Value {
    *value.pointer_mut(pointer).unwrap() = new;
    value
}

/// The simulator reads what a browser made of the file, where 1.0 is 1.
#[test]
fn a_tag_has_any_number_that_is_whole() {
    let of = |value: &str| {
        let text = plane().to_string();
        let text = text.replacen("\"value\":1", &format!("\"value\":{value}"), 1);
        read_to_run(text.as_bytes(), 2).map_err(|why| why.to_string())
    };
    for value in ["1.0", "-3", "2e3", "-0.0", "2147483647.0", "-2147483648"] {
        assert!(of(value).is_ok(), "{value}: {:?}", of(value).err());
    }
    let deep = format!("{}{}", "[".repeat(50), "]".repeat(50));
    for value in [
        "1.5",
        "2147483648.0",
        "2147483648",
        "1e300",
        "\"1\"",
        "null",
        "true",
        "{\"a\": 1}",
        &deep,
    ] {
        let why = of(value).unwrap_err();
        assert!(
            why.ends_with("has no whole number as its value."),
            "{value}: {why}"
        );
    }
}

/// The fields over the cells are the simulator's: their shape is held against what it reads.
#[test]
fn the_fields_of_the_cells_are_names_with_numbers() {
    let of = |fields: Value| {
        let text = with(space(), "/cell_fields", fields).to_string();
        // (this one is not turned as the simulator has them: what is said of that is past the fields)
        read_to_run(text.as_bytes(), 3).unwrap_err().to_string()
    };
    let odd = "Its field 'cell_fields' is not a list of names, each with its numbers.";
    for fields in [
        json!([]),
        json!([["size", []]]),
        json!([["a", [1, 2.5]], ["b", [0.0]]]),
    ] {
        assert!(!of(fields.clone()).contains(odd), "{fields}");
    }
    for fields in [
        json!(null),
        json!({"size": [1.0]}),
        json!(["size"]),
        json!([["size"]]),
        json!([["size", 1.0]]),
        json!([[1, [1.0]]]),
        json!([["size", ["1"]]]),
        json!([["size", [null]]]),
        json!([["size", [1.0], 2]]),
    ] {
        let why = of(fields.clone());
        assert!(why.ends_with(odd), "{fields}: {why}");
    }
    // (for drawing they are passed over)
    assert!(
        read(
            with(space(), "/cell_fields", json!(1))
                .to_string()
                .as_bytes()
        )
        .is_ok()
    );
}

#[test]
fn a_2d_and_a_3d_mesh_json_read_with_their_tags() {
    let mesh = read(plane().to_string().as_bytes()).unwrap();
    assert_eq!(mesh.dim, 2);
    assert_eq!(mesh.vertices[2], [10.0, 10.0, 0.0]);
    assert_eq!(mesh.cells, [[0, 1, 2, NO_INDEX], [0, 2, 3, NO_INDEX]]);
    assert_eq!(mesh.element, [0, 1]);
    let tags = [("tissue".to_owned(), vec![1]), ("tumour".into(), vec![0])];
    assert_eq!(mesh.cell_tags, tags);
    let walls = [
        ("inlet".to_owned(), vec![[0, 3, NO_INDEX], [1, 2, NO_INDEX]]),
        ("outer".into(), vec![[0, 3, NO_INDEX]]),
    ];
    assert_eq!(mesh.facet_tags, walls);

    let mesh = read(space().to_string().as_bytes()).unwrap();
    assert_eq!(mesh.dim, 3);
    assert_eq!(mesh.vertices[4], [0.0, 0.0, -10.0]);
    assert_eq!(mesh.cells, [[0, 1, 2, 3], [0, 2, 1, 4]]);
    assert_eq!(mesh.cell_tags, [("tissue".to_owned(), vec![0, 1])]);
    assert_eq!(mesh.facet_tags, [("wall".to_owned(), vec![[0, 1, 2]])]);
}

#[test]
fn a_tag_of_two_values_is_one_tag() {
    let mesh = with(plane(), "/tags/1/name", json!("inlet"));
    let mesh = read(mesh.to_string().as_bytes()).unwrap();
    let walls = vec![[0, 3, NO_INDEX], [1, 2, NO_INDEX]];
    assert_eq!(mesh.facet_tags, [("inlet".to_owned(), walls)]);
}

#[test]
fn a_mesh_json_with_a_bad_index_is_refused() {
    for (value, says) in [
        (
            with(plane(), "/triangles/1/2", json!(4)),
            "Triangle 1 names vertex 4, and the mesh has 4 vertices, counted from 0.",
        ),
        (
            with(plane(), "/edges/0/1", json!(9)),
            "Edge 0 names vertex 9",
        ),
        (
            with(plane(), "/triangle_tags/0", json!(7)),
            "Triangle 0 names tag 7, and the mesh has 4 tags, counted from 0.",
        ),
        (
            with(plane(), "/triangle_tags/0", json!(0)),
            "Triangle 0 has the tag 'inlet', which is not one of triangles.",
        ),
        (
            with(plane(), "/edge_tags/2", json!(2)),
            "Edge 2 has the tag 'tissue', which is not one of edges.",
        ),
        (
            with(space(), "/tetrahedra/0/3", json!(5)),
            "Tetrahedron 0 names vertex 5",
        ),
        (
            with(space(), "/faces/0/0", json!(4_294_967_295_u32)),
            "Face 0 names vertex 4294967295",
        ),
        (
            with(space(), "/face_tags/0", json!(1)),
            "Face 0 has the tag 'tissue', which is not one of faces.",
        ),
    ] {
        let said = refusal(&value);
        assert!(said.contains(says), "{said}");
    }
}

#[test]
fn a_mesh_json_whose_arrays_do_not_fit_is_refused() {
    for (value, says) in [
        (
            with(plane(), "/triangle_tags", json!([2])),
            "It has 2 triangles and 1 tags of them.",
        ),
        (
            with(plane(), "/edge_tags", json!([0, 0, 1, 1])),
            "It has 3 edges and 4 tags of them.",
        ),
        (
            with(space(), "/tetrahedron_tags", json!([])),
            "It has 2 tetrahedra and 0 tags of them.",
        ),
        (
            with(
                with(plane(), "/triangles", json!([])),
                "/triangle_tags",
                json!([]),
            ),
            "It has no cell.",
        ),
        (
            with(plane(), "/tags/0/dim", json!(3)),
            "The tag 'inlet' is of dimension 3, in a mesh of dimension 2.",
        ),
    ] {
        let said = refusal(&value);
        assert!(said.contains(says), "{said}");
    }
}

#[test]
fn a_mesh_json_with_a_degenerate_cell_or_a_coordinate_past_all_bounds_is_refused() {
    for (value, says) in [
        (
            with(plane(), "/triangles/0/1", json!(0)),
            "Triangle 0 names a vertex twice.",
        ),
        (
            with(plane(), "/edges/1", json!([2, 2])),
            "Edge 1 names a vertex twice.",
        ),
        (
            with(plane(), "/vertices/3", json!([20.0, 20.0])),
            "Triangle 1 is flat: its corners are on a line.",
        ),
        (
            with(space(), "/vertices/3", json!([3, 3, 0])),
            "Tetrahedron 0 is flat: its corners are in a plane.",
        ),
        (
            with(plane(), "/vertices/1/0", json!(1e300)),
            "Vertex 1 is farther away than Studio draws.",
        ),
        (
            with(plane(), "/vertices/1", json!([1.0, 2.0, 3.0])),
            "Vertex 1 has 3 coordinates, in a mesh of dimension 2.",
        ),
        (
            with(space(), "/vertices/1", json!([1.0, 2.0])),
            "Vertex 1 has 2 coordinates, in a mesh of dimension 3.",
        ),
    ] {
        let said = refusal(&value);
        assert!(said.contains(says), "{said}");
    }
}

#[test]
fn what_is_no_mesh_json_is_refused_in_words() {
    let both = {
        let mut both = plane();
        both["tetrahedra"] = json!([]);
        both
    };
    let long = "x".repeat(100_000);
    for (bytes, says) in [
        (
            r#"{"tags": [], "vertices": []}"#.to_owned(),
            "It has neither triangles nor tetrahedra.",
        ),
        (both.to_string(), "It has both triangles and tetrahedra."),
        (String::new(), "It is not the JSON of a mesh"),
        (plane().to_string()[..200].to_owned(), "It is not the JSON"),
        ("[1, 2]".to_owned(), "It is not the JSON of a mesh"),
        (
            plane().to_string().replacen("10.0", "NaN", 1),
            "It is not the JSON of a mesh",
        ),
        (
            plane().to_string().replacen("10.0", "1e999", 1),
            "It is not the JSON of a mesh",
        ),
        (
            with(plane(), "/triangles/0/0", json!(-1)).to_string(),
            "It is not the JSON of a mesh",
        ),
        (
            with(plane(), "/triangles/0/0", json!(long)).to_string(),
            "It is not the JSON of a mesh",
        ),
        (
            with(plane(), "/vertices/0", json!([1, 2, 3, 4])).to_string(),
            "It is not the JSON of a mesh",
        ),
    ] {
        let said = read(bytes.as_bytes()).unwrap_err().to_string();
        assert!(said.contains(says), "{said}");
        assert!(said.starts_with("The mesh cannot be read. "), "{said}");
        assert!(said.len() < 400, "{} bytes", said.len());
    }
}
