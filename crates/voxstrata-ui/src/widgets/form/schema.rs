//! What a JSON Schema says of a value, as far as a form can draw it.
//!
//! A schema is read strictly: a keyword that changes which values are allowed and that is not
//! known here makes the whole value one the form shows and does not edit ([`Kind::Unknown`]).

use serde_json::{Map, Value};

/// Keywords which describe or limit a value without changing what kind it is. A limit is not
/// looked at: who checks the value says what is out of range.
const QUIET: &[&str] = &[
    "$schema",
    "$defs",
    "$comment",
    "title",
    "description",
    "default",
    "examples",
    "deprecated",
    "format",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "pattern",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "uniqueItems",
    "minProperties",
    "maxProperties",
];

/// How many `$ref` are followed to one schema; a circle of them ends here.
const MAX_REFS: usize = 16;

/// The most numbers of a list of a fixed length that are drawn in one row.
const MAX_ROW: u64 = 4;

/// One value of an enumeration.
#[derive(Clone, Copy, Debug)]
pub(super) struct Choice<'a> {
    /// The value.
    pub(super) value: &'a Value,
    /// What it means.
    pub(super) description: Option<&'a str>,
}

/// What a value is, as the form draws it.
#[derive(Clone, Debug)]
pub(super) enum Kind<'a> {
    /// One value and no other.
    Constant(&'a Value),
    /// One of some values.
    Choice(Vec<Choice<'a>>),
    /// A number.
    Number {
        /// A whole one.
        whole: bool,
    },
    /// A text.
    Text,
    /// True or false.
    Switch,
    /// A fixed count of numbers, or rows of them (the lengths, the outer one first).
    Numbers {
        /// How many rows, none for a plain list of numbers.
        rows: Option<usize>,
        /// How many numbers in a row.
        columns: usize,
        /// Whole ones.
        whole: bool,
    },
    /// Any count of items.
    List {
        /// The schema of an item.
        item: &'a Value,
        /// The most items.
        most: Option<usize>,
    },
    /// Keys of the user's, each with a value of one schema.
    Map {
        /// The schema of a value.
        item: &'a Value,
        /// The keys allowed, where they are listed.
        keys: Option<Vec<&'a str>>,
    },
    /// An object with known keys.
    Group(Group<'a>),
    /// One of several schemas that are not of one kind.
    Alternatives(Vec<&'a Value>),
    /// Something the form does not know.
    Unknown,
}

/// The keys of an object.
#[derive(Clone, Debug, Default)]
pub(super) struct Group<'a> {
    /// The keys and their schemas: the required ones first, in the order the schema requires
    /// them, then the others.
    pub(super) fields: Vec<(&'a str, &'a Value)>,
    /// The required keys.
    pub(super) required: Vec<&'a str>,
    /// Sets of keys of which an object has only one.
    pub(super) apart: Vec<Vec<&'a str>>,
}

impl Group<'_> {
    /// The key of `object` that keeps `key` out of it: one of another set of
    /// [`Group::apart`].
    pub(super) fn kept_out_by(&self, key: &str, object: &Map<String, Value>) -> Option<&str> {
        self.apart.iter().find(|set| set.contains(&key))?;
        self.apart
            .iter()
            .filter(|set| !set.contains(&key))
            .flatten()
            .find(|other| object.contains_key(**other))
            .copied()
    }
}

/// A schema read for the form.
#[derive(Clone, Debug)]
pub(super) struct Shape<'a> {
    /// What the value means.
    pub(super) description: Option<&'a str>,
    /// What is taken where there is no value.
    pub(super) default: Option<&'a Value>,
    /// Whether null is a value of it.
    pub(super) nullable: bool,
    /// What the value is.
    pub(super) kind: Kind<'a>,
}

/// Reads `schema`, whose `$ref` point into `root`.
pub(super) fn shape<'a>(root: &'a Value, schema: &'a Value) -> Shape<'a> {
    let mut shape = Shape {
        description: None,
        default: None,
        nullable: false,
        kind: Kind::Unknown,
    };
    let mut node = schema;
    for _ in 0..MAX_REFS {
        // the words nearest to the use of a schema say most of it
        shape.description = shape.description.or(node["description"].as_str());
        shape.default = shape.default.or(node.get("default"));
        if let Some(target) = node.get("$ref") {
            let target = target.as_str().and_then(|r| r.strip_prefix('#'));
            match target.and_then(|pointer| root.pointer(pointer)) {
                Some(target) if only(node, &["$ref"]) => node = target,
                _ => return shape,
            }
        } else if let Some(inner) = or_null(node) {
            shape.nullable = true;
            node = inner;
        } else {
            let (kind, nullable) = kind(root, node);
            shape.nullable |= nullable;
            shape.kind = kind;
            return shape;
        }
    }
    shape
}

/// Whether `node` has no keyword but `known` and the quiet ones.
fn only(node: &Value, known: &[&str]) -> bool {
    node.as_object().is_some_and(|node| {
        node.keys()
            .all(|key| known.contains(&key.as_str()) || QUIET.contains(&key.as_str()))
    })
}

fn list<'a>(node: &'a Value, key: &str) -> Vec<&'a Value> {
    node[key]
        .as_array()
        .map_or_else(Vec::new, |v| v.iter().collect())
}

/// The other schema of an `anyOf` of one schema and null.
fn or_null(node: &Value) -> Option<&Value> {
    let is_null = |schema: &&Value| schema["type"] == "null";
    let [a, b] = node.get("anyOf")?.as_array()?.as_slice() else {
        return None;
    };
    if !only(node, &["anyOf"]) {
        return None;
    }
    match (is_null(&a), is_null(&b)) {
        (false, true) => Some(a),
        (true, false) => Some(b),
        _ => None,
    }
}

/// The type of `node` other than null, and whether it takes null.
fn type_of(node: &Value) -> (Option<&str>, bool) {
    match &node["type"] {
        Value::String(one) => (Some(one), false),
        Value::Array(types) => {
            let mut others = types.iter().filter(|t| *t != "null");
            let nullable = types.iter().any(|t| t == "null");
            match (others.next(), others.next()) {
                (Some(one), None) => (one.as_str(), nullable),
                _ => (None, nullable),
            }
        }
        _ => (None, false),
    }
}

/// What `node` (no `$ref`) describes, and whether it takes null.
fn kind<'a>(root: &'a Value, node: &'a Value) -> (Kind<'a>, bool) {
    let (name, nullable) = type_of(node);
    let kind = if let Some(constant) = node.get("const") {
        known(node, &["type", "const"], Kind::Constant(constant))
    } else if node.get("enum").is_some() {
        let choices = list(node, "enum")
            .into_iter()
            .filter(|value| !value.is_null())
            .map(|value| Choice {
                value,
                description: None,
            })
            .collect();
        known(node, &["type", "enum"], Kind::Choice(choices))
    } else if node.get("properties").is_none()
        && (node.get("oneOf").is_some() || node.get("anyOf").is_some())
    {
        alternatives(node)
    } else {
        match name {
            Some("object") => object(root, node),
            Some("array") => array(root, node),
            Some("number") => known(node, &["type"], Kind::Number { whole: false }),
            Some("integer") => known(node, &["type"], Kind::Number { whole: true }),
            Some("string") => known(node, &["type"], Kind::Text),
            Some("boolean") => known(node, &["type"], Kind::Switch),
            // a contract may leave the type of an object with keys out
            None if node.get("properties").is_some() && node.get("type").is_none() => {
                object(root, node)
            }
            _ => Kind::Unknown,
        }
    };
    (kind, nullable)
}

/// `kind` where `node` has no keyword but `keywords` and the quiet ones.
fn known<'a>(node: &Value, keywords: &[&str], kind: Kind<'a>) -> Kind<'a> {
    if only(node, keywords) {
        kind
    } else {
        Kind::Unknown
    }
}

/// A `oneOf` or an `anyOf` which stands alone: of constants an enumeration.
fn alternatives(node: &Value) -> Kind<'_> {
    let key = if node.get("oneOf").is_some() {
        "oneOf"
    } else {
        "anyOf"
    };
    let schemas = list(node, key);
    let choices: Option<Vec<Choice<'_>>> = schemas
        .iter()
        .map(|schema| {
            Some(Choice {
                value: schema
                    .get("const")
                    .filter(|_| only(schema, &["const", "type"]))?,
                description: schema["description"].as_str(),
            })
        })
        .collect();
    let kind = match choices {
        Some(choices) => Kind::Choice(choices),
        None => Kind::Alternatives(schemas),
    };
    known(node, &[key], kind)
}

fn array<'a>(root: &'a Value, node: &'a Value) -> Kind<'a> {
    let length = node["minItems"]
        .as_u64()
        .filter(|n| Some(*n) == node["maxItems"].as_u64())
        .filter(|n| (1..=MAX_ROW).contains(n))
        .map(|n| n as usize);
    let whole_of = |schema: &'a Value| match shape(root, schema) {
        Shape {
            kind: Kind::Number { whole },
            nullable: false,
            ..
        } => Some(whole),
        _ => None,
    };
    if node.get("prefixItems").is_some() {
        // a point: as many numbers as the list says, each with limits of its own
        let numbers: Option<Vec<bool>> = list(node, "prefixItems")
            .into_iter()
            .map(whole_of)
            .collect();
        return match (numbers, length) {
            (Some(numbers), Some(columns))
                if numbers.len() == columns && only(node, &["type", "prefixItems"]) =>
            {
                Kind::Numbers {
                    rows: None,
                    columns,
                    whole: numbers.iter().all(|whole| *whole),
                }
            }
            _ => Kind::Unknown,
        };
    }
    let Some(item) = node.get("items").filter(|item| item.is_object()) else {
        return Kind::Unknown;
    };
    if !only(node, &["type", "items"]) {
        return Kind::Unknown;
    }
    if let Some(length) = length {
        if let Some(whole) = whole_of(item) {
            return Kind::Numbers {
                rows: None,
                columns: length,
                whole,
            };
        }
        if let Kind::Numbers {
            rows: None,
            columns,
            whole,
        } = shape(root, item).kind
        {
            return Kind::Numbers {
                rows: Some(length),
                columns,
                whole,
            };
        }
    }
    Kind::List {
        item,
        most: node["maxItems"].as_u64().map(|n| n as usize),
    }
}

fn object<'a>(root: &'a Value, node: &'a Value) -> Kind<'a> {
    let more = node.get("additionalProperties");
    let Some(properties) = node.get("properties").and_then(Value::as_object) else {
        // without known keys it is a map, or anything at all
        let Some(item) = more.filter(|item| item.is_object()) else {
            return Kind::Unknown;
        };
        let keys = match node
            .get("propertyNames")
            .map(|names| shape(root, names).kind)
        {
            None | Some(Kind::Text) => None,
            Some(Kind::Choice(choices)) => {
                Some(choices.iter().filter_map(|c| c.value.as_str()).collect())
            }
            Some(_) => return Kind::Unknown,
        };
        let map = Kind::Map { item, keys };
        return known(
            node,
            &["type", "additionalProperties", "propertyNames"],
            map,
        );
    };
    if more.is_some_and(|more| !more.is_boolean()) {
        return Kind::Unknown;
    }
    let texts = |value: &'a Value, key| -> Vec<&'a str> {
        list(value, key)
            .into_iter()
            .filter_map(Value::as_str)
            .collect()
    };
    let mut group = Group {
        required: texts(node, "required"),
        ..Group::default()
    };
    for key in &group.required {
        if let Some((key, schema)) = properties.get_key_value(*key) {
            group.fields.push((key, schema));
        }
    }
    let others = properties
        .iter()
        .filter(|(key, _)| !group.required.contains(&key.as_str()));
    group
        .fields
        .extend(others.map(|(key, schema)| (key.as_str(), schema)));

    let mut keywords = vec![
        "type",
        "properties",
        "required",
        "additionalProperties",
        "unevaluatedProperties",
    ];
    for key in ["oneOf", "anyOf"] {
        if node.get(key).is_none() {
            continue;
        }
        keywords.push(key);
        for schema in list(node, key) {
            if !only(schema, &["type", "properties", "required"]) {
                return Kind::Unknown;
            }
            let mut set = texts(schema, "required");
            let own = schema["properties"].as_object();
            for key in own.into_iter().flat_map(Map::keys) {
                if !set.contains(&key.as_str()) {
                    set.push(key);
                }
            }
            for key in &set {
                if let Some((key, schema)) = own.and_then(|own| own.get_key_value(*key)) {
                    group.fields.push((key, schema));
                }
            }
            group.apart.push(set);
        }
        // the sets are apart where `oneOf` says so, or a `not` of each two keys of two sets
        let apart = if key == "oneOf" {
            node.get("not").is_none()
        } else {
            keywords.push("not");
            parted(&group.apart, &node["not"])
        };
        let each_once = group.apart.iter().enumerate().all(|(i, set)| {
            let others = &group.apart[i + 1..];
            !set.is_empty() && !others.iter().flatten().any(|key| set.contains(key))
        });
        if !apart || !each_once {
            return Kind::Unknown;
        }
    }
    known(node, &keywords, Kind::Group(group))
}

/// Whether `not` refuses each two keys of two of the sets `apart`, and nothing else.
fn parted(apart: &[Vec<&str>], not: &Value) -> bool {
    let refused: Vec<Vec<&str>> = list(not, "anyOf")
        .iter()
        .map(|schema| {
            list(schema, "required")
                .into_iter()
                .filter_map(Value::as_str)
                .collect()
        })
        .collect();
    let set_of = |key: &str| apart.iter().position(|set| set.contains(&key));
    let across = refused.iter().all(|keys| match keys.as_slice() {
        [a, b] => matches!((set_of(a), set_of(b)), (Some(a), Some(b)) if a != b),
        _ => false,
    });
    let all = apart.iter().enumerate().all(|(i, set)| {
        set.iter().all(|a| {
            apart[i + 1..].iter().flatten().all(|b| {
                refused
                    .iter()
                    .any(|keys| keys.contains(a) && keys.contains(b))
            })
        })
    });
    only(not, &["anyOf"]) && across && all
}

/// The first of `schemas` that describes `value`, where one does: by the constants an object
/// has, else by its type.
pub(super) fn of_value<'a>(
    root: &'a Value,
    schemas: &[&'a Value],
    value: &Value,
) -> Option<&'a Value> {
    schemas
        .iter()
        .copied()
        .find(|schema| match shape(root, schema).kind {
            Kind::Group(group) => {
                value.is_object()
                    && group
                        .fields
                        .iter()
                        .all(|(key, schema)| match shape(root, schema).kind {
                            Kind::Constant(constant) => value.get(*key) == Some(constant),
                            _ => true,
                        })
            }
            kind => fits(&kind, value),
        })
}

/// Whether `value` is of the kind `kind`, so that its editor can show it.
pub(super) fn fits(kind: &Kind<'_>, value: &Value) -> bool {
    match kind {
        Kind::Constant(constant) => value == *constant,
        // one that is not offered is shown, and another can be chosen
        Kind::Choice(_) => !value.is_object() && !value.is_array() && !value.is_null(),
        Kind::Number { .. } => value.is_number(),
        Kind::Text => value.is_string(),
        Kind::Switch => value.is_boolean(),
        Kind::Numbers {
            rows: None,
            columns,
            ..
        } => value
            .as_array()
            .is_some_and(|v| v.len() <= *columns && v.iter().all(Value::is_number)),
        Kind::Numbers {
            rows: Some(rows),
            columns,
            whole,
        } => {
            let row = Kind::Numbers {
                rows: None,
                columns: *columns,
                whole: *whole,
            };
            value
                .as_array()
                .is_some_and(|v| v.len() <= *rows && v.iter().all(|v| fits(&row, v)))
        }
        Kind::List { .. } => value.is_array(),
        Kind::Map { .. } | Kind::Group(_) => value.is_object(),
        Kind::Alternatives(_) | Kind::Unknown => false,
    }
}

/// What `kind` is called where a value is not of it.
pub(super) fn called(kind: &Kind<'_>) -> String {
    match kind {
        Kind::Constant(constant) => plain(constant),
        Kind::Choice(_) => "one of the listed values".into(),
        Kind::Number { whole: false } => "a number".into(),
        Kind::Number { whole: true } => "a whole number".into(),
        Kind::Text => "a text".into(),
        Kind::Switch => "true or false".into(),
        Kind::Numbers {
            rows: None,
            columns,
            ..
        } => format!("{columns} numbers"),
        Kind::Numbers {
            rows: Some(rows),
            columns,
            ..
        } => format!("{rows} rows of {columns} numbers"),
        Kind::List { .. } => "a list".into(),
        Kind::Map { .. } => "a table of names and values".into(),
        Kind::Group(group) => {
            let keys = match group.required.as_slice() {
                [] => return "an object".into(),
                keys => keys.join(", "),
            };
            format!("an object with {keys}")
        }
        Kind::Alternatives(_) | Kind::Unknown => "another value".into(),
    }
}

/// What an alternative is called: by its first constant, else by its kind.
pub(super) fn alternative(root: &Value, schema: &Value) -> String {
    let kind = shape(root, schema).kind;
    if let Kind::Group(group) = &kind {
        for (_, schema) in &group.fields {
            if let Kind::Constant(constant) = shape(root, schema).kind {
                return plain(constant);
            }
        }
    }
    called(&kind)
}

/// A value on one line: a text without its quotes, a number without a fraction of zero.
pub(super) fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => {
            let text = number.to_string();
            text.strip_suffix(".0").map(Into::into).unwrap_or(text)
        }
        other => other.to_string(),
    }
}

/// A description as prose: its lines joined, the marks of code and links taken off.
pub(super) fn prose(description: &str) -> String {
    let joined: Vec<String> = description
        .split("\n\n")
        .map(|paragraph| paragraph.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    joined
        .join("\n\n")
        .replace("[`", "")
        .replace("`]", "")
        .replace('`', "")
}
