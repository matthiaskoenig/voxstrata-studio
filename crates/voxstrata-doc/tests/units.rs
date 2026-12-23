//! The units of the numbers of both contracts, held against their schemas.

use serde_json::Value;
use voxstrata_doc::builder::units::unit;
use voxstrata_doc::command::Part;

/// The pointers of the numbers `schema` allows, `*` for the items of a list of any length and
/// for the keys of a map.
fn numbers(root: &Value, schema: &Value, pointer: &str, found: &mut Vec<String>) {
    if let Some(target) = schema["$ref"].as_str() {
        let target = root.pointer(&target[1..]).expect("a schema");
        return numbers(root, target, pointer, found);
    }
    let of = |name: &str| match &schema["type"] {
        Value::Array(types) => types.iter().any(|t| t == name),
        one => one == name,
    };
    if of("number") || of("integer") {
        found.push(pointer.into());
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        for schema in schema[key].as_array().into_iter().flatten() {
            numbers(root, schema, pointer, found);
        }
    }
    for (key, schema) in schema["properties"].as_object().into_iter().flatten() {
        numbers(root, schema, &format!("{pointer}/{key}"), found);
    }
    for (i, schema) in schema["prefixItems"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        numbers(root, schema, &format!("{pointer}/{i}"), found);
    }
    if schema["items"].is_object() {
        match (schema["minItems"].as_u64(), schema["maxItems"].as_u64()) {
            (Some(n), Some(most)) if n == most => {
                for i in 0..n {
                    numbers(root, &schema["items"], &format!("{pointer}/{i}"), found);
                }
            }
            _ => numbers(root, &schema["items"], &format!("{pointer}/*"), found),
        }
    }
    if schema["additionalProperties"].is_object() {
        let schema = &schema["additionalProperties"];
        numbers(root, schema, &format!("{pointer}/*"), found);
    }
}

fn all(part: Part) -> Vec<String> {
    let schema = match part {
        Part::Study => contracts::schema_study(),
        Part::Scene => contracts::schema_scene(),
    };
    let mut found = Vec::new();
    numbers(&schema, &schema, "", &mut found);
    found.sort();
    found.dedup();
    found
}

#[test]
fn every_number_of_both_schemas_has_a_unit() {
    for (part, least) in [(Part::Study, 80), (Part::Scene, 25)] {
        let all = all(part);
        assert!(all.len() >= least, "{part}: {}", all.len());
        let without: Vec<_> = all.iter().filter(|p| unit(part, p).is_none()).collect();
        assert!(without.is_empty(), "{part}: {without:#?}");
    }
}

#[test]
fn a_unit_in_a_name_is_the_one_in_the_table() {
    // the contracts name a unit in many a key: the table says the same
    for part in [Part::Study, Part::Scene] {
        for pointer in all(part) {
            let key = pointer
                .split('/')
                .rfind(|key| key.parse::<usize>().is_err())
                .expect("a key");
            let named = [
                ("_um", "um"),
                ("_deg", "deg"),
                ("_pa", "Pa"),
                ("_per_s", "1/s"),
                ("_s", "s"),
            ];
            let exact = key.contains("um3_per_s_pa");
            if let Some((_, named)) = named.iter().find(|(end, _)| key.ends_with(end) && !exact) {
                assert_eq!(unit(part, &pointer), Some(*named), "{pointer}");
            }
        }
    }
}

#[test]
fn the_units_are_those_of_the_contracts() {
    let study = |pointer| unit(Part::Study, pointer);
    assert_eq!(study("/fields/*/diffusion"), Some("um^2/s"));
    assert_eq!(study("/fields/*/decay"), Some("1/s"));
    assert_eq!(study("/fields/*/source"), Some("mM/s"));
    assert_eq!(study("/fields/*/boundaries/*/flux"), Some("mM*um/s"));
    assert_eq!(study("/fields/*/boundaries/*/dirichlet"), Some("mM"));
    assert_eq!(study("/fields/*/porosity"), Some(""));
    assert_eq!(study("/perfusion/boundaries/*/pressure"), Some("Pa"));
    assert_eq!(study("/perfusion/k_across"), Some("um^2"));
    assert_eq!(study("/perfusion/viscosity"), Some("Pa*s"));
    assert_eq!(study("/perfusion/direction/g0"), Some("1/um"));
    assert_eq!(study("/time/outputs/*"), Some("s"));
    assert_eq!(unit(Part::Scene, "/mesh/jitter"), Some(""));
    // a place of a file is found as its pattern is
    assert_eq!(study("/fields/3/diffusion"), Some("um^2/s"));
    assert_eq!(study("/fields/3/diffusion/points/12/1"), Some("um^2/s"));
    assert_eq!(study("/voxel/inflow/0/points/2/0"), Some("s"));
    assert_eq!(study("/voxel/inflow/0/points/2/1"), Some("mM"));
    // no number, and no place at all
    assert_eq!(study("/fields/0/id"), None);
    assert_eq!(study("/fields/0"), None);
    assert_eq!(study(""), None);
}
