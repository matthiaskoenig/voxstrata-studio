//! What a study names of its scene: a tag of its boundary, or one of its maps.

use egui::Ui;
use serde_json::Value;
use voxstrata_doc::builder::check::{Tags, tags};
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::form::{Field, FormEdit};

use super::BuilderEditors;

/// Draws a box to choose one of `tags` in for `field`; the one chosen just now. All are offered,
/// also those that are named already: that a tag is there twice is the contract's to say.
pub fn tag_picker(ui: &mut Ui, tags: &Tags, field: &Field<'_>) -> Option<String> {
    let names: Vec<&str> = tags.names.iter().map(String::as_str).collect();
    field.pick(ui, &names, "The scene has no tag.")
}

/// The ids of the maps a study may name: those of the scene, and the zonation of its lobules.
pub(super) fn maps(scene: &Value) -> Vec<&str> {
    let maps = scene["maps"].as_array().into_iter().flatten();
    let mut ids: Vec<&str> = maps.filter_map(|map| map["id"].as_str()).collect();
    let mesh = &scene["mesh"];
    if mesh["format"] == "lobules" {
        ids.extend(mesh["zonation"]["map"].as_str());
    }
    ids.retain(|id| !id.is_empty());
    ids
}

impl BuilderEditors<'_> {
    /// The row of a tag. `None` while the tags are not known, as before a mesh is built, and where
    /// nothing is edited: the form's own field of text is right there.
    pub(super) fn tag(&self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let [study, scene] = [Part::Study, Part::Scene].map(|part| self.doc.value(part));
        let tags = tags(scene, study, self.facts);
        if field.read_only || !tags.known {
            return None;
        }
        Some(named(ui, field, |ui| tag_picker(ui, &tags, field)))
    }

    /// The row of the id of a map.
    pub(super) fn map(&self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        if field.read_only {
            return None;
        }
        let maps = maps(self.doc.value(Part::Scene));
        let pick = |ui: &mut Ui| field.pick(ui, &maps, "The scene has no map.");
        Some(named(ui, field, pick))
    }
}

/// The row of `field` with the picker `pick`.
fn named(
    ui: &mut Ui,
    field: &Field<'_>,
    pick: impl FnOnce(&mut Ui) -> Option<String>,
) -> Vec<FormEdit> {
    let (name, remove) = field.row(ui, pick);
    let give = name.map(|name| field.give(name.into()));
    give.into_iter().chain(remove).collect()
}
