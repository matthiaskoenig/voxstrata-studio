//! The first layer: the JSON schema of a contract, which gives every fault of shape and range.
//!
//! A schema says of alternatives only that a value matches none of them. So the schema is
//! compiled in another form that takes the same values: the alternative a value names (by its
//! `format`, or by being a number or a table) is the one it is held against, and its errors are
//! told where they are.

use jsonschema::error::{TypeKind, ValidationErrorKind};
use jsonschema::{JsonType, ValidationError, Validator};
use serde_json::{Map, Value, json};

use super::{Layer, Level, Message, cut};
use crate::command::{At, Part};

/// A compiled schema.
#[derive(Debug)]
pub(super) struct Schema {
    validator: Validator,
    /// The version of the contract, for messages.
    version: &'static str,
}

impl Schema {
    /// Compiles the schema of the contract `version`.
    pub(super) fn new(mut schema: Value, version: &'static str) -> Schema {
        name_alternatives(&mut schema);
        Schema {
            validator: jsonschema::validator_for(&schema)
                .expect("the schema of a contract is a JSON schema"),
            version,
        }
    }

    /// Every fault of `value`, the file `part`.
    pub(super) fn messages(&self, value: &Value, part: Part) -> Vec<Message> {
        let mut messages = Vec::new();
        for error in self.validator.iter_errors(value) {
            let at = At::new(part, error.instance_path.as_str());
            let mut add = |at, text| {
                messages.push(Message {
                    level: Level::Error,
                    at,
                    text,
                    layer: Layer::Schema,
                });
            };
            match &error.kind {
                ValidationErrorKind::Required { property } => {
                    let key = property.as_str().unwrap_or_default();
                    add(
                        at.child(key),
                        format!("'{key}' is missing: give it a value."),
                    );
                }
                ValidationErrorKind::AdditionalProperties { unexpected }
                | ValidationErrorKind::UnevaluatedProperties { unexpected } => {
                    for key in unexpected {
                        let version = self.version;
                        // (Studio opens such a study to be read only)
                        let text = format!(
                            "{version} knows no '{}' here. Remove it in a text editor, or open the \
                             study with a version of Studio that knows it.",
                            cut(key)
                        );
                        add(at.child(key), text);
                    }
                }
                _ => add(at, words(&error)),
            }
        }
        messages
    }
}

/// What an error says, in plain words.
fn words(error: &ValidationError) -> String {
    use ValidationErrorKind as Kind;
    let value = error.instance.as_ref();
    let found = shown(value);
    match &error.kind {
        Kind::Type { kind } => {
            let expected = match kind {
                TypeKind::Single(kind) => type_name(*kind).to_owned(),
                TypeKind::Multiple(kinds) => {
                    let kinds = kinds.iter().filter(|kind| *kind != JsonType::Null);
                    let names: Vec<_> = kinds.map(type_name).collect();
                    names.join(" or ")
                }
            };
            format!("It must be {expected}, not {found}.")
        }
        Kind::ExclusiveMinimum { limit } => format!("It must be more than {limit}, not {found}."),
        Kind::Minimum { limit } => format!("It must be at least {limit}, not {found}."),
        Kind::ExclusiveMaximum { limit } => format!("It must be less than {limit}, not {found}."),
        Kind::Maximum { limit } => format!("It must be at most {limit}, not {found}."),
        Kind::MinItems { limit } => {
            format!("It must hold at least {limit}, and holds {}.", len(value))
        }
        Kind::MaxItems { limit } => {
            format!("It must hold at most {limit}, and holds {}.", len(value))
        }
        Kind::UniqueItems => "It holds the same value twice: remove one.".into(),
        Kind::MinLength { .. } => "It is empty: give it a text.".into(),
        Kind::Pattern { .. } => format!(
            "{found} is no id: an id starts with a letter and goes on with letters, digits and _."
        ),
        Kind::Enum { options } => {
            let options = options.as_array().map_or(&[][..], |options| options);
            let options: Vec<_> = options.iter().map(shown).collect();
            format!("It must be {}, not {found}.", options.join(" or "))
        }
        Kind::Constant { expected_value } => {
            format!("It must be {}, not {found}.", shown(expected_value))
        }
        // The keys of such a map are a list of names.
        Kind::PropertyNames { error } => words(error),
        // Three kinds are left of alternatives told apart by their fields alone: a boundary and
        // the shape of a start.
        Kind::OneOfNotValid | Kind::AnyOf => match has(value, "tag") {
            true => "The boundary holds nothing yet: give a fixed concentration (dirichlet) or a \
                 flux."
                .into(),
            false => "The region has no shape yet: give radius_um or semiaxes_um.".into(),
        },
        Kind::OneOfMultipleValid => {
            "The boundary holds two conditions: keep the fixed concentration (dirichlet) or the \
             flux."
                .into()
        }
        Kind::Not { .. } => {
            "The region has two shapes: keep radius_um, or semiaxes_um with rotation_deg.".into()
        }
        _ => format!("{error}."),
    }
}

fn has(value: &Value, key: &str) -> bool {
    value.get(key).is_some()
}

fn len(value: &Value) -> usize {
    value.as_array().map_or(0, Vec::len)
}

fn type_name(kind: JsonType) -> &'static str {
    match kind {
        JsonType::Array => "a list",
        JsonType::Boolean => "true or false",
        JsonType::Integer => "a whole number",
        JsonType::Null => "null",
        JsonType::Number => "a number",
        JsonType::Object => "a group of fields",
        JsonType::String => "a text",
    }
}

/// A value as a message names it: its start, where it is a long text.
fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => format!("'{}'", cut(text)),
        Value::Array(_) => type_name(JsonType::Array).into(),
        Value::Object(_) => type_name(JsonType::Object).into(),
        value => value.to_string(),
    }
}

/// Rewrites the alternatives in `schema` so that a value is held against the one it names. The
/// values the schema takes stay the same. Alternatives of another form stay as they are.
fn name_alternatives(schema: &mut Value) {
    match schema {
        Value::Object(node) => {
            node.values_mut().for_each(name_alternatives);
            for key in ["anyOf", "oneOf"] {
                if let Some(Value::Array(all)) = node.get(key)
                    && let Some(named) = named(&all.clone(), node)
                {
                    node.remove(key);
                    node.extend(named);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(name_alternatives),
        _ => {}
    }
}

/// The keywords that stand for the alternatives `all` of `node`, if these are of a known form.
/// They take the place of those the node has already.
fn named(all: &[Value], node: &Map<String, Value>) -> Option<Map<String, Value>> {
    let object = |value: Value| match value {
        Value::Object(object) => Some(object),
        _ => None,
    };
    // The words of a choice.
    let constants: Vec<_> = all.iter().filter_map(|s| s.get("const")).collect();
    if constants.len() == all.len() {
        return object(json!({ "enum": constants }));
    }
    // A value that may be left as null.
    let null = json!("null");
    if let [value, empty] = all
        && empty.get("type") == Some(&null)
    {
        return object(json!({ "if": { "type": "null" }, "else": value }));
    }
    // Types, as a number and a table.
    let types: Vec<_> = all.iter().filter_map(|s| s.get("type")).collect();
    let distinct = (types.iter().enumerate()).all(|(i, kind)| !types[..i].contains(kind));
    if types.len() == all.len() && distinct && types.iter().all(|kind| kind.is_string()) {
        let each = all.iter().zip(&types);
        let each: Vec<_> = each
            .map(|(schema, kind)| json!({ "if": { "type": kind }, "then": schema }))
            .collect();
        return object(json!({ "type": types, "allOf": each }));
    }
    // The formats of a mesh.
    let format = |schema: &Value| Some(schema.pointer("/properties/format/const")?.clone());
    let formats: Vec<_> = all.iter().filter_map(format).collect();
    if formats.len() == all.len() {
        let each = all.iter().zip(&formats).map(|(schema, format)| {
            let is =
                json!({ "properties": { "format": { "const": format } }, "required": ["format"] });
            json!({ "if": is, "then": schema })
        });
        return object(json!({
            "type": "object",
            "required": ["format"],
            "properties": { "format": { "enum": formats } },
            "allOf": each.collect::<Vec<_>>(),
        }));
    }
    // The shape of a start, whose fields lie among those of the start: all of them are the
    // start's, and which are given together is left to the alternatives.
    if node.get("unevaluatedProperties") == Some(&Value::Bool(false)) {
        let mut properties = node.get("properties")?.as_object()?.clone();
        for schema in all {
            properties.extend(schema.get("properties")?.as_object()?.clone());
        }
        let required: Vec<_> = (all.iter())
            .map(|s| json!({ "required": s["required"] }))
            .collect();
        return object(json!({
            "properties": properties,
            "additionalProperties": false,
            "unevaluatedProperties": true,
            "anyOf": required,
        }));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values in the place of each value of `value`, one at a time, and each key left out.
    fn changed(value: &Value) -> Vec<Value> {
        let mut all = vec![
            Value::Null,
            json!(true),
            json!(-1),
            json!(0),
            json!(0.5),
            json!(7),
            json!(""),
            json!("trees"),
            json!([]),
            json!([1, 2, 3]),
            json!({}),
            json!({"map": "m", "points": [[0, 1], [1, 2]]}),
            json!({"map": "m", "points": [[0, 1], [1, -2]]}),
        ];
        match value {
            Value::Object(object) => {
                for (key, inner) in object {
                    let mut without = object.clone();
                    without.remove(key);
                    all.push(without.into());
                    for inner in changed(inner) {
                        let mut object = object.clone();
                        object.insert(key.clone(), inner);
                        all.push(object.into());
                    }
                }
                for key in ["unknown", "dirichlet", "flux", "radius_um", "rotation_deg"] {
                    let mut with = object.clone();
                    with.insert(key.into(), json!(1));
                    all.push(with.into());
                }
            }
            Value::Array(items) => {
                for (i, inner) in items.iter().enumerate() {
                    for inner in changed(inner) {
                        let mut items = items.clone();
                        items[i] = inner;
                        all.push(items.into());
                    }
                }
            }
            _ => {}
        }
        all
    }

    /// That the rewritten schema takes `value` and its changes where the contract's does.
    fn assert_same(schema: Value, value: &Value) {
        let contract = jsonschema::validator_for(&schema).unwrap();
        let named = Schema::new(schema, "study/1");
        assert!(contract.is_valid(value), "{value}");
        let (mut taken, mut refused) = (0, 0);
        for value in changed(value) {
            let valid = contract.is_valid(&value);
            let messages = named.messages(&value, Part::Study);
            assert_eq!(messages.is_empty(), valid, "{value}: {messages:?}");
            match valid {
                true => taken += 1,
                false => refused += 1,
            }
        }
        assert!(
            taken > 0 && refused > 100,
            "{taken} taken, {refused} refused"
        );
    }

    #[test]
    fn the_rewritten_schemas_take_the_values_the_contracts_take() {
        let study = json!({
            "version": "study/1",
            "scene": "scene.json",
            "fields": [{
                "id": "S", "diffusion": 1, "porosity": {"map": "m", "points": [[0, 1], [1, 2]]},
                "phase": "blood", "boundaries": [{"tag": "a", "dirichlet": 1}],
            }],
            "perfusion": {
                "viscosity": 1, "k_across": 1, "boundaries": [{"tag": "a", "pressure": 1}],
                "terminal_conductance_total_um3_per_s_pa": {"A": 1},
            },
            "time": {"end": 1, "dt": 1, "outputs": [0, 1]},
            "voxel": {
                "precision": "double",
                "initial_states": [
                    {"id": "a", "center_um": [0, 0, 0], "radius_um": 1, "inside": 1, "outside": 0},
                    {"id": "b", "center_um": [0, 0, 0], "semiaxes_um": [1, 1, 1],
                     "rotation_deg": [0, 0, 0], "inside": 1, "outside": 0},
                ],
            },
        });
        assert_same(contracts::schema_study(), &study);
        let meshes = [
            json!({"format": "gmsh", "path": "a"}),
            json!({"format": "avascular", "voxel_um": 1, "bounds_um": [[0, 0, 0], [1, 1, 1]]}),
            json!({"format": "voxels", "path": "a", "voxel_um": 1, "terminals": "trees",
                   "bounds_um": [[0, 0, 0], [1, 1, 1]]}),
            json!({"format": "lobules", "centre": {"tag": "a"}, "corner": {"tag": "b"},
                   "outer_tag": "c", "area_tag": "d", "zonation": {"map": "z"}, "mesher": "own",
                   "axial": {"height_um": 1}}),
        ];
        for mesh in meshes {
            let scene = json!({
                "version": "scene/1", "dimension": 3, "units": {"length": "um"}, "mesh": mesh,
            });
            assert_same(contracts::schema_scene(), &scene);
        }
    }

    /// Alternatives of a new form in a later contract would be told as a whole only.
    #[test]
    fn no_alternatives_are_left_but_those_told_apart_by_their_fields() {
        fn left(schema: &Value, found: &mut Vec<String>) {
            match schema {
                Value::Object(node) => {
                    for (key, inner) in node {
                        if matches!(&**key, "anyOf" | "oneOf") {
                            found.push(inner.to_string());
                        }
                        left(inner, found);
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| left(item, found)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for mut schema in [contracts::schema_study(), contracts::schema_scene()] {
            name_alternatives(&mut schema);
            left(&schema, &mut found);
        }
        found.sort();
        assert_eq!(
            found,
            [
                r#"[{"required":["dirichlet"]},{"required":["flux"]}]"#,
                r#"[{"required":["radius_um","semiaxes_um"]},{"required":["radius_um","rotation_deg"]}]"#,
                r#"[{"required":["radius_um"]},{"required":["semiaxes_um"]}]"#,
            ]
        );
    }
}
