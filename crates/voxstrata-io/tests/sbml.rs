//! The names of SBML cell models: those of the model of a channel, the roles and the
//! rules of small ones, and the refusals.

use std::time::{Duration, Instant};

use voxstrata_data::sbml::{CellModel, Parameter, Rule, Species};
use voxstrata_io::sbml::{MAX_BYTES, SbmlError, read};

const CHANNEL: &str = include_str!("sbml/channel.xml");
const ROLES: &str = include_str!("sbml/roles.xml");
const RULES: &str = include_str!("sbml/rules.xml");
const COMP: &str = include_str!("sbml/comp.xml");

fn model(sbml: &str) -> CellModel {
    read(sbml.as_bytes()).expect("a cell model")
}

/// Why `bytes` are refused, in words.
fn refusal(bytes: &[u8]) -> String {
    read(bytes).expect_err("a refusal").to_string()
}

fn species<'a>(model: &'a CellModel, id: &str) -> &'a Species {
    let found = model.species.iter().find(|s| s.id == id);
    found.unwrap_or_else(|| panic!("no species {id}"))
}

fn parameter<'a>(model: &'a CellModel, id: &str) -> &'a Parameter {
    let found = model.parameters.iter().find(|p| p.id == id);
    found.unwrap_or_else(|| panic!("no parameter {id}"))
}

/// An SBML document of level 3 with `inside` in its root element.
fn document(inside: &str) -> String {
    format!(
        "<sbml xmlns=\"http://www.sbml.org/sbml/level3/version2/core\" level=\"3\" \
         version=\"2\">{inside}</sbml>"
    )
}

#[test]
fn the_channel_model_gives_its_species_compartments_and_parameters() {
    let model = model(CHANNEL);
    assert_eq!(model.id.as_deref(), Some("channel_cell"));

    let compartments: Vec<_> = (model.compartments.iter())
        .map(|c| (&*c.id, c.name.as_deref(), c.size, c.units.as_deref()))
        .collect();
    let litre = Some("litre");
    assert_eq!(
        compartments,
        [
            ("V_blood", Some("blood of the voxel"), Some(2.5e-10), litre),
            ("V_cells", Some("cells of the voxel"), Some(7.5e-10), litre),
            ("V_voxel", None, Some(1e-9), litre),
        ]
    );
    assert!(model.compartments[0].assigned);

    let species: Vec<_> = (model.species.iter())
        .map(|s| (&*s.id, &*s.compartment, s.reacts, s.rule))
        .collect();
    assert_eq!(
        species,
        [
            ("D_blood", "V_blood", true, None),
            ("M_blood", "V_blood", true, None),
            ("D", "V_cells", true, None),
            ("M", "V_cells", true, None),
            ("enzyme", "V_cells", false, Some(Rule::Assignment)),
        ]
    );
    let drug = &model.species[0];
    assert_eq!(drug.name.as_deref(), Some("drug in the blood"));
    assert_eq!(drug.units.as_deref(), Some("mmole/litre"));

    assert_eq!(model.parameters.len(), 6);
    assert_eq!(
        *parameter(&model, "Km_D"),
        Parameter {
            id: "Km_D".into(),
            name: Some("half saturation of the turnover".into()),
            units: Some("mM".into()),
            value: Some(0.5),
            unsaid: false,
            constant: true,
            rule: None,
            assigned: false,
        }
    );
    let dead = parameter(&model, "dead");
    assert_eq!(
        (dead.rule, dead.constant, dead.value),
        (Some(Rule::Rate), false, Some(0.0))
    );
    // Its value is NaN in the file: the rule gives it.
    let v_max = parameter(&model, "V_max");
    assert_eq!((v_max.rule, v_max.value), (Some(Rule::Assignment), None));
    assert!(parameter(&model, "inflow").assigned);
}

#[test]
fn a_species_that_only_modifies_does_not_react() {
    let model = model(ROLES);
    let reacts: Vec<_> = (model.species.iter()).map(|s| (&*s.id, s.reacts)).collect();
    assert_eq!(
        reacts,
        [
            ("A", true),
            ("B", true),
            ("E", false),
            ("X", false),
            ("F", false),
            ("C", false),
        ]
    );
}

#[test]
fn a_boundary_species_and_a_constant_one_say_so() {
    // X is a reactant, and yet no reaction changes it.
    let model = model(ROLES);
    let held: Vec<_> = (model.species.iter())
        .map(|s| (&*s.id, s.reacts, s.boundary, s.constant))
        .collect();
    assert_eq!(
        held,
        [
            ("A", true, false, false),
            ("B", true, false, false),
            ("E", false, false, false),
            ("X", false, true, false),
            ("F", false, false, false),
            ("C", false, false, true),
        ]
    );
}

#[test]
fn a_species_says_whether_it_is_an_amount_and_a_state() {
    let model = model(CHANNEL);
    let enzyme = species(&model, "enzyme");
    assert!(enzyme.amount && !enzyme.is_state());
    let drug = species(&model, "D");
    assert!(!drug.amount && drug.is_state());
    let roles = self::model(ROLES);
    let states: Vec<_> = (roles.species.iter())
        .filter(|s| s.is_state())
        .map(|s| &*s.id)
        .collect();
    assert_eq!(states, ["A", "B", "E", "F"]);
    let rules = self::model(RULES);
    assert!(species(&rules, "grows").is_state());
    assert!(!species(&rules, "follows").is_state());
}

#[test]
fn a_stoichiometry_with_an_id_is_named_with_its_rule() {
    let model = model(&document(
        "<model><listOfRules><rateRule variable=\"n\"/></listOfRules><listOfReactions><reaction>\
         <listOfReactants><speciesReference id=\"n\" species=\"A\"/>\
         <speciesReference species=\"B\"/></listOfReactants>\
         <listOfProducts><speciesReference id=\"m\" species=\"C\"/></listOfProducts>\
         </reaction></listOfReactions></model>",
    ));
    let found: Vec<_> = (model.stoichiometries.iter())
        .map(|s| (&*s.id, s.rule))
        .collect();
    assert_eq!(found, [("n", Some(Rule::Rate)), ("m", None)]);
}

#[test]
fn a_compartment_says_what_sets_its_size() {
    let model = model(RULES);
    let compartments: Vec<_> = (model.compartments.iter())
        .map(|c| (&*c.id, c.constant, c.rule, c.assigned))
        .collect();
    assert_eq!(
        compartments,
        [
            ("cell", true, None, false),
            ("membrane", true, None, false),
            ("swells", false, Some(Rule::Rate), false),
            ("filled", true, None, true),
            ("follower", false, Some(Rule::Assignment), false),
            ("unsaid_size", false, None, false),
        ]
    );
}

#[test]
fn what_says_nothing_of_being_constant_is_so_by_its_level() {
    let entries = "<model><listOfCompartments><compartment id=\"c\"/></listOfCompartments>\
                   <listOfSpecies><species id=\"s\" compartment=\"c\"/></listOfSpecies>\
                   <listOfParameters><parameter id=\"p\"/></listOfParameters></model>";
    for (level, constant) in [(2, true), (3, false)] {
        let model = model(&format!("<sbml level=\"{level}\">{entries}</sbml>"));
        assert_eq!(model.compartments[0].constant, constant, "level {level}");
        assert_eq!(model.parameters[0].constant, constant, "level {level}");
        // A species is not, at any level.
        assert!(!model.species[0].constant, "level {level}");
        assert!(!model.species[0].boundary, "level {level}");
    }
}

#[test]
fn an_attribute_of_another_namespace_is_not_the_one_of_sbml() {
    let sbml = "<sbml xmlns:x=\"urn:x\" x:level=\"1\" level=\"2\"><model x:id=\"wrong\">\
                <listOfCompartments><compartment x:id=\"wrong\" id=\"c\"/></listOfCompartments>\
                <listOfSpecies><species x:id=\"wrong\" id=\"right\" x:name=\"wrong\" \
                x:compartment=\"wrong\" compartment=\"c\"/></listOfSpecies></model></sbml>";
    let model = model(sbml);
    assert_eq!(model.id, None);
    assert_eq!(model.compartments[0].id, "c");
    let species = &model.species[0];
    assert_eq!((&*species.id, &*species.compartment), ("right", "c"));
    assert_eq!(species.name, None);
}

#[test]
fn a_level_2_model_has_the_defaults_of_its_level() {
    let model = model(ROLES);
    let parameters: Vec<_> = (model.parameters.iter())
        .map(|p| (&*p.id, p.value, p.constant))
        .collect();
    // Not the parameter of the kinetic law.
    assert_eq!(
        parameters,
        [("Vmax", Some(2.0), true), ("free", Some(3.0), false)]
    );
    assert_eq!(model.compartments[1].size, None);
    // Nothing says what the substance is in.
    assert_eq!(species(&model, "X").units, None);
    assert_eq!(species(&model, "B").name.as_deref(), Some("the product"));
}

#[test]
fn rate_and_assignment_rules_are_told_apart() {
    let model = model(RULES);
    let parameters: Vec<_> = (model.parameters.iter())
        .map(|p| (&*p.id, p.value, p.constant, p.rule, p.assigned))
        .collect();
    assert_eq!(
        parameters,
        [
            ("state", Some(0.0), false, Some(Rule::Rate), false),
            ("output", None, false, Some(Rule::Assignment), false),
            ("start", None, true, None, true),
            ("given", Some(1.5e-3), true, None, false),
            ("unsaid", Some(1.0), false, None, false),
        ]
    );
    // a value that is no number is said, and one that is left out is not
    let unsaid = model.parameters.iter().filter(|p| p.unsaid);
    assert_eq!(unsaid.map(|p| &*p.id).collect::<Vec<_>>(), ["start"]);
    assert!(model.algebraic);
    assert!(!self::model(CHANNEL).algebraic);
    assert_eq!(species(&model, "grows").rule, Some(Rule::Rate));
    assert_eq!(species(&model, "follows").rule, Some(Rule::Assignment));
    assert_eq!(species(&model, "free").rule, None);
}

#[test]
fn units_an_entry_does_not_give_are_those_of_the_model() {
    let model = model(RULES);
    let units: Vec<_> = (model.compartments.iter())
        .map(|c| c.units.as_deref())
        .collect();
    assert_eq!(units[..2], [Some("litre"), Some("m2")]);
    assert_eq!(
        species(&model, "free").units.as_deref(),
        Some("mmole/litre")
    );
    assert_eq!(
        species(&model, "follows").units.as_deref(),
        Some("mmole/m2")
    );
}

#[test]
fn a_comp_model_is_refused_with_what_to_do() {
    assert_eq!(read(COMP.as_bytes()), Err(SbmlError::Submodels));
    let said = refusal(COMP.as_bytes());
    assert!(
        said.ends_with("flatten it first; the model editor exports a flat one"),
        "{said}"
    );
}

#[test]
fn a_file_that_is_no_sbml_says_so() {
    for (bytes, said) in [
        (&b"{\"version\": \"study/1\"}"[..], "it is not XML"),
        (b"", "it is not XML"),
        (b"PK\x03\x04\xff\xfe", "it is not UTF-8 text"),
        (b"<svg><model/></svg>", "it is XML of the kind <svg>"),
    ] {
        let refusal = refusal(bytes);
        assert!(refusal.starts_with("the file is not SBML: "), "{refusal}");
        assert!(refusal.contains(said), "{refusal}");
    }
}

#[test]
fn sbml_without_a_model_to_read_is_refused_with_the_reason() {
    assert_eq!(read(document("").as_bytes()), Err(SbmlError::NoModel));
    let level_1 = "<sbml level=\"1\" version=\"2\"><model name=\"old\"/></sbml>";
    assert_eq!(
        read(level_1.as_bytes()),
        Err(SbmlError::Level(Some("1".into())))
    );
    let no_level = "<sbml><model id=\"m\"/></sbml>";
    assert_eq!(read(no_level.as_bytes()), Err(SbmlError::Level(None)));
}

#[test]
fn a_file_with_a_dtd_is_refused() {
    let sbml = format!(
        "<!DOCTYPE sbml [<!ENTITY a \"b\">]>{}",
        document("<model id=\"m\"/>")
    );
    assert_eq!(read(sbml.as_bytes()), Err(SbmlError::Dtd));
}

#[test]
fn a_file_above_the_limit_is_refused() {
    // The largest one that is read is a model, so only the size refuses the next.
    let mut sbml = document("<model id=\"m\"/>").into_bytes();
    sbml.resize(MAX_BYTES, b' ');
    assert!(read(&sbml).is_ok());
    sbml.push(b' ');
    assert_eq!(read(&sbml), Err(SbmlError::TooLarge));
    assert!(refusal(&sbml).contains("64 MiB"));
}

#[test]
fn a_byte_order_mark_is_no_part_of_the_model() {
    let sbml = format!("\u{feff}{ROLES}");
    assert_eq!(model(&sbml), model(ROLES));
}

#[test]
fn units_too_long_for_an_id_are_refused() {
    let species = |i| format!("<species id=\"s{i}\" compartment=\"c\"/>");
    let sbml = |substance: &str, size: &str| {
        document(&format!(
            "<model substanceUnits=\"{substance}\" volumeUnits=\"{size}\"><listOfCompartments>\
             <compartment id=\"c\"/></listOfCompartments><listOfSpecies>{}</listOfSpecies></model>",
            (0..100).map(species).collect::<String>()
        ))
    };
    // Every species would hold a copy.
    let long = "u".repeat(1 << 20);
    for sbml in [sbml(&long, "litre"), sbml("mole", &long)] {
        assert_eq!(read(sbml.as_bytes()), Err(SbmlError::LongUnits));
    }
    // (also one just above an id's length: 1500000 species would hold 2 GB of them at 256 bytes)
    let above = "u".repeat(65);
    assert_eq!(
        read(sbml(&above, "litre").as_bytes()),
        Err(SbmlError::LongUnits)
    );
    let longest = "u".repeat(64);
    let model = model(&sbml(&longest, "litre"));
    assert_eq!(model.species[99].units, Some(format!("{longest}/litre")));
}

/// SBML whose root declares `prefixes` prefixes and whose model has `redeclared` elements that
/// declare one again.
fn namespaces(prefixes: usize, redeclared: usize) -> String {
    let prefixes: String = (0..prefixes)
        .map(|i| format!(" xmlns:p{i}=\"u\""))
        .collect();
    let elements = "<a xmlns:p0=\"v\"/>".repeat(redeclared);
    format!("<sbml level=\"3\"{prefixes}><model>{elements}</model></sbml>")
}

#[test]
fn namespaces_that_would_fill_the_memory_are_refused() {
    let refused = |sbml: String| {
        let error = read(sbml.as_bytes()).expect_err("a refusal");
        assert!(matches!(error, SbmlError::TooCostly(_)), "{error}");
        assert!(error.to_string().contains("namespaces"), "{error}");
    };
    // Many prefixes, and few that are declared again and again.
    refused(namespaces(50_000, 5_000));
    refused(namespaces(100, 400_000));
    // More than an annotated model has of both.
    model(&namespaces(40, 20_000));
}

#[test]
fn an_element_with_very_many_attributes_is_refused() {
    let sbml = |attributes: usize| {
        let attributes: String = (0..attributes).map(|i| format!(" a{i}=\"\"")).collect();
        document(&format!("<model{attributes}/>"))
    };
    let error = read(sbml(40_000).as_bytes()).expect_err("a refusal");
    assert!(matches!(error, SbmlError::TooCostly(_)), "{error}");
    assert!(error.to_string().contains("attributes"), "{error}");
    model(&sbml(1_000));
}

#[test]
fn attributes_with_a_long_common_start_are_refused_before_they_are_compared() {
    // (each is compared with those before it, byte by byte: fewer of them than the count alone
    // would refuse take as long where their names are long)
    let start = "a".repeat(500);
    let attributes: String = (0..20_000).map(|i| format!(" {start}{i}=\"\"")).collect();
    let sbml = document(&format!("<model{attributes}/>"));
    let began = Instant::now();
    let error = read(sbml.as_bytes()).expect_err("a refusal");
    assert!(matches!(error, SbmlError::TooCostly(_)), "{error}");
    assert!(error.to_string().contains("attributes"), "{error}");
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    // a model with long notes and many elements of a few attributes is far from the limit
    let notes = format!("<notes>{}</notes>", "x = y; ".repeat(20_000));
    let species = "<species id=\"s\" compartment=\"c\" substanceUnits=\"mole\"/>".repeat(50_000);
    model(&document(&format!(
        "<model>{notes}<listOfCompartments><compartment id=\"c\"/></listOfCompartments>\
         <listOfSpecies>{species}</listOfSpecies></model>"
    )));
}

#[test]
fn many_species_in_many_compartments_are_read_in_time() {
    // Reading takes about a second. Were every compartment looked at for every species, it would
    // take minutes, so the limit is far from both.
    const MANY: usize = 150_000;
    let compartments: String = (0..MANY)
        .map(|i| format!("<compartment id=\"c{i}\" units=\"litre\"/>"))
        .collect();
    let species = format!(
        "<species id=\"s\" compartment=\"c{}\" substanceUnits=\"mole\"/>",
        MANY - 1
    )
    .repeat(MANY);
    let sbml = document(&format!(
        "<model><listOfCompartments>{compartments}</listOfCompartments><listOfSpecies>{species}\
         </listOfSpecies></model>"
    ));
    let start = Instant::now();
    let model = model(&sbml);
    let took = start.elapsed();
    assert_eq!(model.species[MANY - 1].units.as_deref(), Some("mole/litre"));
    assert!(took < Duration::from_secs(20), "{took:?}");
}

#[test]
fn what_a_refusal_quotes_is_short() {
    let long = "9".repeat(1_000_000);
    let level = refusal(format!("<sbml level=\"{long}\"><model/></sbml>").as_bytes());
    assert!(level.contains("level 99999"), "{level}");
    let kind = refusal(format!("<k{long}/>").as_bytes());
    let xml = refusal(format!("<sbml><k{long}></sbml>").as_bytes());
    for said in [level, kind, xml] {
        assert!(said.contains("99..."), "{said}");
        assert!(said.len() < 400, "{} bytes", said.len());
    }
}
