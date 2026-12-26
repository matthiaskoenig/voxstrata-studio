//! The names in an SBML cell model (levels 2 and 3), for a study to refer to.
//!
//! Elements are found by their local names, so every version's namespace is read alike. No math
//! is read: whether a model can be run is for the simulator to say.

use std::collections::{HashMap, HashSet};

use roxmltree::{Document, Node};
use voxstrata_data::sbml::{CellModel, Compartment, Parameter, Rule, Species, Stoichiometry};

/// The largest file that is read, in bytes.
pub const MAX_BYTES: usize = 64 << 20;

/// The longest name of units that is read, in bytes: an id is far shorter. The units of a model
/// are written into each of its species, so a long one is held once for each of them.
pub const MAX_UNITS: usize = 64;

/// The most characters a message quotes from the file.
const MAX_QUOTED: usize = 100;

/// The most prefixes a file may bind to namespaces. A model with every package and its
/// annotations has a few dozen.
const MAX_PREFIXES: usize = 128;

/// The most namespace bindings the parser may have to hold, two bytes each.
const MAX_BINDINGS: usize = 32 << 20;

/// The most pairs of attributes the parser may have to compare, twice over: about a second.
const MAX_ATTRIBUTE_PAIRS: usize = 1 << 30;

/// The most bytes of attribute names the parser may have to compare: about a second too. Names
/// that begin alike are compared byte by byte, so few attributes with long names cost as much
/// as many with short ones.
const MAX_ATTRIBUTE_BYTES: usize = 1 << 30;

/// Why a file is not read as a cell model.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SbmlError {
    /// It is above [`MAX_BYTES`].
    #[error("the file is larger than {} MiB, the most Studio reads of a cell model", MAX_BYTES >> 20)]
    TooLarge,
    /// It is something else: what it is.
    #[error("the file is not SBML: {0}")]
    NotSbml(String),
    /// It holds a document type definition.
    #[error("the file holds a DTD, which Studio does not read: remove its <!DOCTYPE> part")]
    Dtd,
    /// It is of a level that is not read, or gives none.
    #[error("the file is SBML of {}, and Studio reads levels 2 and 3", level(.0))]
    Level(Option<String>),
    /// It is SBML that holds no model.
    #[error("the SBML file holds no model")]
    NoModel,
    /// It names units by a text above [`MAX_UNITS`].
    #[error(
        "the file names units by a text of more than {MAX_UNITS} bytes: units are named by the id \
         of a unit definition"
    )]
    LongUnits,
    /// Reading it would take more memory or time than any real model does: what of it would.
    #[error("the file is not read, as it could use up the memory or take very long: {0}")]
    TooCostly(&'static str),
    /// The model is put together from submodels.
    #[error(
        "the model is made of submodels (SBML comp): flatten it first; the model editor exports \
         a flat one"
    )]
    Submodels,
}

fn level(found: &Option<String>) -> String {
    match found {
        Some(level) => format!("level {level}"),
        None => "no stated level".into(),
    }
}

/// The names in the SBML file `bytes`.
///
/// An entry without an id is left out, as is a species without a compartment: nothing can refer
/// to it.
pub fn read(bytes: &[u8]) -> Result<CellModel, SbmlError> {
    if bytes.len() > MAX_BYTES {
        return Err(SbmlError::TooLarge);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| SbmlError::NotSbml("it is not UTF-8 text".into()))?;
    bound_parsing(text)?;
    // A DTD is refused by the parser's defaults.
    let document = Document::parse(text).map_err(|e| match e {
        roxmltree::Error::DtdDetected => SbmlError::Dtd,
        e => SbmlError::NotSbml(format!("it is not XML ({})", quoted(&e.to_string()))),
    })?;
    let root = document.root_element();
    let kind = root.tag_name().name();
    if kind != "sbml" {
        return Err(SbmlError::NotSbml(format!(
            "it is XML of the kind <{}>",
            quoted(kind)
        )));
    }
    let level_3 = match attribute(root, "level").map(str::trim) {
        Some("2") => false,
        Some("3") => true,
        level => return Err(SbmlError::Level(level.map(quoted))),
    };
    let model = children(root, "model").next().ok_or(SbmlError::NoModel)?;
    if entries(model, "listOfSubmodels", "submodel")
        .next()
        .is_some()
    {
        return Err(SbmlError::Submodels);
    }
    if long_units(model) {
        return Err(SbmlError::LongUnits);
    }
    Ok(names(model, level_3))
}

/// Refuses XML on which the parser would do more work than its size accounts for.
///
/// Two things of roxmltree 0.21 grow faster than the text. An element with an `xmlns` gets a copy
/// of every binding in scope, of which there is one per prefix, and each name is looked up among
/// them; and each attribute is compared with those before it in its element. Both are bounded
/// from above by the text alone: a declaration holds `xmlns`, an attribute holds `=`, and no
/// attribute goes on past a `<`. Text and comments may count too, which only makes the bound
/// stricter.
fn bound_parsing(text: &str) -> Result<(), SbmlError> {
    let mut prefixes = HashSet::new();
    let mut declarations = 0_usize;
    for (at, xmlns) in text.match_indices("xmlns") {
        declarations += 1;
        if let Some(rest) = text[at + xmlns.len()..].strip_prefix(':') {
            // A prefix holds no colon: a name with a second one is an error to the parser. Ending
            // at it keeps the search from running on over `xmlns:xmlns:...`.
            let end = rest.find(|c: char| matches!(c, '=' | ':') || c.is_ascii_whitespace());
            prefixes.insert(&rest[..end.unwrap_or(rest.len())]);
        }
        // The default namespace and the prefix `xml` are bound beside them.
        if prefixes.len() > MAX_PREFIXES || declarations * (prefixes.len() + 2) > MAX_BINDINGS {
            return Err(SbmlError::TooCostly("it declares too many XML namespaces"));
        }
    }
    let (mut pairs, mut compared) = (0_usize, 0_usize);
    for element in text.split('<') {
        let attributes = element.bytes().filter(|&b| b == b'=').count();
        pairs = pairs.saturating_add(attributes.saturating_mul(attributes));
        // Each attribute is held against the names before it, which are no longer than the tag
        // together. (One attribute is compared with none.)
        let tag = tag_of(element);
        let named = tag.bytes().filter(|&b| b == b'=').count();
        let others = named.saturating_sub(1);
        compared = compared.saturating_add(others.saturating_mul(tag.len()));
        if pairs > MAX_ATTRIBUTE_PAIRS || compared > MAX_ATTRIBUTE_BYTES {
            return Err(SbmlError::TooCostly(
                "an element of it has too many attributes",
            ));
        }
    }
    Ok(())
}

/// What of `element`, the text behind a `<`, may be its tag: up to the first `>` that stands in
/// no quoted value. The text after the tag has no names to compare. Where the quotes are not
/// those of a tag (a comment, or XML that is refused anyway) more is taken, never less: up to
/// where they stop pairing the parser reads them the same way.
fn tag_of(element: &str) -> &str {
    let mut quote = None;
    for (at, byte) in element.bytes().enumerate() {
        match (quote, byte) {
            (None, b'>') => return &element[..at],
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
    }
    element
}

/// Whether the model or one of its entries names units by more than [`MAX_UNITS`] bytes. No
/// real file does: the name is an id.
fn long_units(model: Node) -> bool {
    let long = |node: Node, names: &[&str]| {
        (names.iter()).any(|name| attribute(node, name).is_some_and(|u| u.len() > MAX_UNITS))
    };
    long(
        model,
        &["substanceUnits", "volumeUnits", "areaUnits", "lengthUnits"],
    ) || entries(model, "listOfCompartments", "compartment").any(|c| long(c, &["units"]))
        || entries(model, "listOfSpecies", "species").any(|s| long(s, &["substanceUnits"]))
        || entries(model, "listOfParameters", "parameter").any(|p| long(p, &["units"]))
}

/// The names in `model`. A `constant` left out is what the simulator takes it for: true for a
/// compartment and a parameter of level 2, whose default it is, and false in level 3, which has
/// no default, and for a species.
fn names(model: Node, level_3: bool) -> CellModel {
    let rules = rules(model);
    let rule = |id: &str| rules.get(id).copied();
    let reacting = reacting(model);
    let assigned: HashSet<&str> = entries(model, "listOfInitialAssignments", "initialAssignment")
        .filter_map(|a| attribute(a, "symbol"))
        .collect();
    // Looked up once: a hostile model has as many attributes as entries.
    let model_substance = attribute(model, "substanceUnits");
    let [length, area, volume] =
        ["lengthUnits", "areaUnits", "volumeUnits"].map(|name| attribute(model, name));

    let compartments: Vec<Compartment> = entries(model, "listOfCompartments", "compartment")
        .filter_map(|c| {
            let id = text(c, "id")?;
            Some(Compartment {
                name: text(c, "name"),
                units: attribute(c, "units")
                    .or(match number(c, "spatialDimensions") {
                        Some(1.0) => length,
                        Some(2.0) => area,
                        // Also where it does not say.
                        _ => volume,
                    })
                    .map(Into::into),
                size: number(c, "size"),
                constant: flag(c, "constant").unwrap_or(!level_3),
                rule: rule(&id),
                assigned: assigned.contains(id.as_str()),
                id,
            })
        })
        .collect();
    let size_units: HashMap<&str, Option<&str>> = compartments
        .iter()
        .map(|c| (c.id.as_str(), c.units.as_deref()))
        .collect();
    let species = entries(model, "listOfSpecies", "species")
        .filter_map(|s| {
            let id = text(s, "id")?;
            let compartment = text(s, "compartment")?;
            let substance = attribute(s, "substanceUnits").or(model_substance);
            let size = size_units.get(compartment.as_str()).copied().flatten();
            let boundary = flag(s, "boundaryCondition").unwrap_or(false);
            Some(Species {
                name: text(s, "name"),
                units: substance
                    .zip(size)
                    .map(|(substance, size)| format!("{substance}/{size}")),
                reacts: reacting.contains(id.as_str()) && !boundary,
                boundary,
                constant: flag(s, "constant").unwrap_or(false),
                amount: flag(s, "hasOnlySubstanceUnits").unwrap_or(false),
                rule: rule(&id),
                compartment,
                id,
            })
        })
        .collect();
    let parameters = entries(model, "listOfParameters", "parameter")
        .filter_map(|p| {
            let id = text(p, "id")?;
            Some(Parameter {
                name: text(p, "name"),
                units: text(p, "units"),
                value: number(p, "value"),
                unsaid: attribute(p, "value").is_none(),
                constant: flag(p, "constant").unwrap_or(!level_3),
                rule: rule(&id),
                assigned: assigned.contains(id.as_str()),
                id,
            })
        })
        .collect();
    let stoichiometries = references(model)
        .filter_map(|reference| {
            let id = text(reference, "id")?;
            Some(Stoichiometry {
                rule: rule(&id),
                id,
            })
        })
        .collect();
    CellModel {
        id: text(model, "id"),
        species,
        compartments,
        parameters,
        stoichiometries,
        algebraic: entries(model, "listOfRules", "algebraicRule")
            .next()
            .is_some(),
    }
}

/// The rule of each variable that has one. An algebraic rule names none.
fn rules<'a>(model: Node<'a, '_>) -> HashMap<&'a str, Rule> {
    [
        ("assignmentRule", Rule::Assignment),
        ("rateRule", Rule::Rate),
    ]
    .into_iter()
    .flat_map(|(name, rule)| {
        entries(model, "listOfRules", name)
            .filter_map(move |r| Some((attribute(r, "variable")?, rule)))
    })
    .collect()
}

/// The species that are a reactant or a product of a reaction.
fn reacting<'a>(model: Node<'a, '_>) -> HashSet<&'a str> {
    references(model)
        .filter_map(|reference| attribute(reference, "species"))
        .collect()
}

/// The reactants and products of the reactions.
fn references<'a, 'input: 'a>(model: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    entries(model, "listOfReactions", "reaction").flat_map(|reaction| {
        ["listOfReactants", "listOfProducts"]
            .into_iter()
            .flat_map(move |list| entries(reaction, list, "speciesReference"))
    })
}

/// The elements `name` directly in `node`.
fn children<'a, 'input: 'a>(
    node: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

/// The elements `name` of the list `list` of `node`.
fn entries<'a, 'input: 'a>(
    node: Node<'a, 'input>,
    list: &'static str,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    children(node, list).flat_map(move |list| children(list, name))
}

/// The attribute `name` of no namespace, as those of SBML's core are. roxmltree's own lookup by
/// name takes one of any namespace.
fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.namespace().is_none() && a.name() == name)
        .map(|a| a.value())
}

/// `text` as a message quotes it: its start, where it is long.
fn quoted(text: &str) -> String {
    match text.char_indices().nth(MAX_QUOTED) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.into(),
    }
}

fn text(node: Node, name: &str) -> Option<String> {
    attribute(node, name).map(Into::into)
}

/// A number, where it is given as one and is not NaN. SBML's infinities (`INF`) are read.
fn number(node: Node, name: &str) -> Option<f64> {
    let value: f64 = attribute(node, name)?.trim().parse().ok()?;
    (!value.is_nan()).then_some(value)
}

fn flag(node: Node, name: &str) -> Option<bool> {
    match attribute(node, name)?.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}
