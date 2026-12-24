//! What a study names of the SBML model of its cells: chosen from the names the model has. While
//! the model is not known these are fields of text; why it is not is said once, at its file.

use std::rc::Rc;

use egui::Ui;
use serde_json::Value;
use voxstrata_doc::builder::check::{Named, Offered, offered};
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::form::{Choice, Field, FormEdit, control_width};

use super::{BuilderEditors, plain_number, row_of};

/// Where a study names the model, and what.
pub(super) const NAMES: [(&str, Named); 6] = [
    ("/cells/species/*/species", Named::Species),
    ("/cells/volumes/*", Named::Volume),
    ("/cells/parameters/*/id", Named::Parameter),
    ("/cells/outputs/*", Named::Output),
    ("/voxel/cell_outputs/*", Named::Image),
    ("/voxel/initial_states/*/id", Named::Start),
];

/// The species exchanged with the fields.
pub(super) const SPECIES: &str = "/cells/species";

/// Whether the two names of an exchange stand one over the other: beside each other they have no room
/// in a form this narrow.
fn stacked(ui: &Ui) -> bool {
    control_width(ui.available_width()).is_none()
}

/// What the list says where the model has none of `named`.
fn none_of(named: Named) -> &'static str {
    match named {
        Named::Species => "The cell model has no species that its reactions change.",
        Named::Volume => "The cell model has no compartment of a fixed size.",
        Named::Parameter => "The cell model has no parameter that a study can set.",
        Named::Output => "The cell model has no state and no rule.",
        Named::Image => "The cell model has no dimensionless parameter with an assignment rule.",
        Named::Start => "The cell model has no dimensionless parameter with a rate rule.",
    }
}

/// The value of `of` in the model with its unit; none where it gives none.
fn quantity(of: &Offered<'_>) -> Option<String> {
    let value = plain_number(of.value?).to_string();
    let units = of.units.filter(|units| *units != "dimensionless");
    Some(match units {
        Some(units) => format!("{value} {units}"),
        None => value,
    })
}

/// What the list says of `of`, one of `named`, after its name and on hover.
fn choice(named: Named, of: &Offered<'_>) -> Choice {
    let beside = match named {
        Named::Species => of.compartment.map(|id| format!("in {id}")),
        Named::Volume | Named::Parameter | Named::Start => quantity(of),
        Named::Output | Named::Image => None,
    };
    Choice {
        beside,
        description: of.name.map(Into::into),
        ..Choice::default()
    }
}

/// What is said of the parameter `of` under the row that names it.
fn in_model(of: &Offered<'_>) -> String {
    match (quantity(of), of.assigned) {
        (_, true) => "The model works its value out as a run starts.".into(),
        (Some(quantity), _) => format!("{quantity} in the model"),
        (None, _) => "The model gives it no value.".into(),
    }
}

impl<'a> BuilderEditors<'a> {
    /// What the model offers for a `named`, worked out once for a form; none while the model is not
    /// known.
    fn offered(&mut self, named: Named) -> Option<Rc<[Offered<'a>]>> {
        if let Some((_, known)) = self.offered.iter().find(|(of, _)| *of == named) {
            return Some(known.clone());
        }
        let found: Rc<[_]> = offered(self.facts.model.as_deref()?, named).into();
        self.offered.push((named, found.clone()));
        Some(found)
    }

    /// The row of `field`, a name of the model. `None` while the model is not known, and where
    /// nothing is edited: the form's own field of text is right there.
    pub(super) fn named(
        &mut self,
        ui: &mut Ui,
        field: &Field<'_>,
        named: Named,
    ) -> Option<Vec<FormEdit>> {
        if field.read_only {
            return None;
        }
        let names = self.offered(named)?;
        let more = |i: usize| choice(named, &names[i]);
        let edits = row_of(ui, field, |ui| {
            field.choose(ui, &names, none_of(named), more)
        });
        if named == Named::Parameter {
            let id = field.value.and_then(Value::as_str);
            if let Some(parameter) = names.iter().find(|of| Some(of.id) == id) {
                field.tell(ui, &in_model(parameter));
            }
        }
        Some(edits)
    }

    /// Draws the list of the exchanged species as a table: a species of the model and the field it
    /// is exchanged with, side by side.
    pub(super) fn species_list(&mut self, ui: &mut Ui, field: &Field<'_>) -> Vec<FormEdit> {
        let mut place = field.at();
        if !stacked(ui) {
            place = place.table(["cell species".into(), "field".into()]);
        }
        let notes = super::notes_inside(field);
        self.form(ui, field, place, &notes).edits
    }

    /// One row of that table. `None` for one with keys that the contract does not know: the form
    /// shows it.
    pub(super) fn species(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let object = field.value?.as_object()?;
        if object.keys().any(|key| key != "species" && key != "field") {
            return None;
        }
        let [mut species, exchanged] = [field.child("species")?, field.child("field")?];
        if field.reveal.as_ref() == Some(&field.pointer) {
            species.reveal = field.reveal.clone();
        }
        let names = self.offered(Named::Species);
        let study = self.doc.value(Part::Study);
        let fields = study["fields"].as_array().into_iter().flatten();
        let fields: Vec<&str> = fields.filter_map(|field| field["id"].as_str()).collect();
        let mut choose_species = |ui: &mut Ui| {
            let name = match &names {
                Some(names) if !field.read_only => {
                    let more = |i: usize| choice(Named::Species, &names[i]);
                    species.choose(ui, names, none_of(Named::Species), more)
                }
                _ => species.text(ui),
            };
            name.map(|name| species.give(name.into()))
        };
        let mut choose_field = |ui: &mut Ui| {
            let name = match field.read_only {
                false => {
                    let none = "The study has no field.";
                    exchanged.choose(ui, &fields, none, |_| Choice::default())
                }
                true => exchanged.text(ui),
            };
            name.map(|name| exchanged.give(name.into()))
        };
        if stacked(ui) {
            // one over the other, each with all the width: the number and the button that removes
            // the row are at the first
            let mut first = field.clone();
            first.name = format!("{}  cell species", field.name);
            first.notes.retain(|note| !exchanged.notes.contains(note));
            let (name, remove) = first.row(ui, choose_species);
            let mut second = exchanged.clone();
            second.required = true;
            let (of_field, _) = second.row(ui, choose_field);
            return Some(name.into_iter().chain(of_field).chain(remove).collect());
        }
        let (mut edits, remove) = field.row(ui, |ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            let half = |ui: &mut Ui, content: &mut dyn FnMut(&mut Ui) -> Option<FormEdit>| {
                let size = egui::vec2(width, ui.available_height());
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_width(width);
                    content(ui)
                })
                .inner
            };
            let name = half(ui, &mut choose_species);
            let of_field = half(ui, &mut choose_field);
            name.into_iter().chain(of_field).collect::<Vec<_>>()
        });
        edits.extend(remove);
        Some(edits)
    }
}
