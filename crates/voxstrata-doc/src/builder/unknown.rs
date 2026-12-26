//! The fields of a study and its scene that the pinned contracts do not know.
//!
//! A value is walked beside the JSON schema of its contract. Only names are looked at: a value of
//! the wrong type or a missing one is an error to fix, while a field of a later version is one
//! Studio could only damage.

use std::sync::LazyLock;

use serde_json::{Map, Value};

use crate::command::{At, Part};

/// The schemas of the two contracts, which `contracts` makes anew each time it is asked.
static STUDY: LazyLock<Value> = LazyLock::new(contracts::schema_study);
static SCENE: LazyLock<Value> = LazyLock::new(contracts::schema_scene);

/// The unknown fields of the two values, the study's first, each in the order of its file.
pub(super) fn fields(study: &Value, scene: &Value) -> Vec<At> {
    let mut unknown = fields_of(Part::Study, study);
    unknown.append(&mut fields_of(Part::Scene, scene));
    unknown
}

/// The unknown fields of the file `part` with the value `value`, in its order.
pub(super) fn fields_of(part: Part, value: &Value) -> Vec<At> {
    let schema = match part {
        Part::Study => &*STUDY,
        Part::Scene => &*SCENE,
    };
    let mut unknown = Vec::new();
    let walk = Walk { root: schema };
    walk.value(value, &[schema], At::new(part, ""), &mut unknown);
    unknown
}

struct Walk<'a> {
    /// The whole schema, which `$ref` points into.
    root: &'a Value,
}

impl<'a> Walk<'a> {
    /// Adds the unknown fields in `value`, which any of `schemas` may describe.
    fn value(&self, value: &Value, schemas: &[&'a Value], at: At, unknown: &mut Vec<At>) {
        match value {
            Value::Object(object) => {
                let mut nodes = Vec::new();
                for schema in schemas {
                    self.nodes(schema, object, &mut nodes);
                }
                for (key, value) in object {
                    match self.field(key, &nodes) {
                        Some(schemas) => self.value(value, &schemas, at.child(key), unknown),
                        None => unknown.push(at.child(key)),
                    }
                }
            }
            Value::Array(items) => {
                let mut nodes = Vec::new();
                for schema in schemas {
                    self.nodes(schema, &Map::new(), &mut nodes);
                }
                let schemas: Vec<_> = nodes.iter().filter_map(|n| n.get("items")).collect();
                for (i, item) in items.iter().enumerate() {
                    self.value(item, &schemas, at.child(i), unknown);
                }
            }
            _ => {}
        }
    }

    /// The schemas of the field `key` of an object described by `nodes`; none if they do not
    /// know it. An object no schema closes takes every field.
    fn field(&self, key: &str, nodes: &[&'a Value]) -> Option<Vec<&'a Value>> {
        let mut schemas = Vec::new();
        let mut closed = false;
        for node in nodes {
            if let Some(schema) = node.get("properties").and_then(|p| p.get(key)) {
                schemas.push(schema);
            }
            match node.get("additionalProperties") {
                Some(Value::Bool(open)) => closed |= !open,
                Some(schema) if self.names(node, key) => schemas.push(schema),
                Some(_) => closed = true,
                None => {}
            }
            closed |= node.get("unevaluatedProperties") == Some(&Value::Bool(false));
        }
        (!schemas.is_empty() || !closed).then_some(schemas)
    }

    /// Whether the map `node` takes the key `key`: its `propertyNames` are a list of constants.
    fn names(&self, node: &'a Value, key: &str) -> bool {
        let Some(names) = node.get("propertyNames") else {
            return true;
        };
        let mut nodes = Vec::new();
        self.nodes(names, &Map::new(), &mut nodes);
        let mut constants = nodes.iter().filter_map(|n| n.get("const")).peekable();
        constants.peek().is_none() || constants.any(|c| c == key)
    }

    /// Adds `schema` and the schemas it is made of (`$ref`, `allOf`, `anyOf`, `oneOf`) that may
    /// describe `object`. Of alternatives told apart by a constant, as the formats of a mesh are,
    /// those of another constant are left out, unless the object's is none of them.
    fn nodes(&self, schema: &'a Value, object: &Map<String, Value>, nodes: &mut Vec<&'a Value>) {
        nodes.push(schema);
        let target = schema.get("$ref").and_then(Value::as_str);
        if let Some(target) = target.and_then(|r| self.root.pointer(r.strip_prefix('#')?)) {
            self.nodes(target, object, nodes);
        }
        for part in list(schema, "allOf") {
            self.nodes(part, object, nodes);
        }
        for key in ["anyOf", "oneOf"] {
            let all = list(schema, key);
            let named: Vec<_> = all.iter().filter(|s| !contradicts(s, object)).collect();
            if named.is_empty() {
                all.iter().for_each(|s| self.nodes(s, object, nodes));
            } else {
                named.iter().for_each(|s| self.nodes(s, object, nodes));
            }
        }
    }
}

fn list<'a>(schema: &'a Value, key: &str) -> &'a [Value] {
    schema.get(key).and_then(Value::as_array).map_or(&[], |v| v)
}

/// Whether a field of `object` is another constant than the one `schema` gives it.
fn contradicts(schema: &Value, object: &Map<String, Value>) -> bool {
    let properties = schema.get("properties").and_then(Value::as_object);
    properties.into_iter().flatten().any(|(key, property)| {
        match (property.get("const"), object.get(key)) {
            (Some(constant), Some(value)) => constant != value,
            _ => false,
        }
    })
}
