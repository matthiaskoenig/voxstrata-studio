//! The scene of the study as it is drawn: made of the newest valid scene away from the window's
//! thread, and what a click in it and the form say to each other.

use egui::Context;
use serde_json::{Value, json};
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::Checked;
use voxstrata_doc::builder::shape::{Shape, shape};
use voxstrata_doc::command::{At, Command, Edit, Part};

use super::mesh_view::MeshView;
use super::outline::{field_index, section_name, section_of};
use super::scene_view::{ScenePick, SceneView};
use super::{Builder, absent};
use crate::reads::Reads;

/// What a drawing is of: the scene, and whether the perfusion names the faces of its box.
type Of = (contracts::Scene, bool);

/// The drawing of the newest valid scene. One is made at a time, natively on a thread of its own,
/// and of the scenes that wait only the newest is kept: each that comes is newer than the last. In
/// the browser, which has no thread for it, it is made as a task of the event loop: the work has a
/// bound ([`shape`]) and takes some milliseconds at most. Nobody waits for one that is under way as
/// the study or the window closes.
#[derive(Default)]
pub(super) struct Drawing {
    view: Option<SceneView>,
    /// What was asked for last.
    of: Option<Of>,
    /// Counts what was asked for: an answer to another number is let go.
    generation: u64,
    waits: bool,
    making: Reads<(u64, Shape)>,
    /// Whether the scene has errors as it is now, as far as is known.
    stale: bool,
    /// The revision whose marks are drawn.
    marks_of: Option<u64>,
}

impl Drawing {
    pub(super) fn settled(&self) -> bool {
        !self.waits && self.making.in_flight() == 0
    }

    /// Takes the mesh to draw, and whether it is that of the scene as it was.
    pub(super) fn set_mesh(&mut self, mesh: Option<(std::sync::Arc<MeshView>, bool)>) {
        if let Some(view) = &mut self.view {
            view.set_mesh(mesh);
        }
    }

    /// Takes the drawing that is made and asks for that of the scene `checked`; none while the
    /// study is being checked.
    fn follow(&mut self, ctx: &Context, doc: &StudyDoc, checked: Option<&Checked>) {
        for (generation, shape) in self.making.take() {
            // (one that is out of date is better than none, but no newer one is replaced)
            if generation <= self.generation {
                self.view = Some(SceneView::new(shape));
                self.marks_of = None;
            }
        }
        if let Some(why) = self.making.panics().pop() {
            let why = format!("Studio failed while it drew the scene: {why}.");
            self.view = Some(SceneView::new(Shape::None(why)));
        }
        if let Some(checked) = checked {
            self.stale = checked.scene.is_none();
            let named = !doc.value(Part::Study)["perfusion"].is_null();
            let same = |of: &Of| Some(&of.0) == checked.scene.as_ref() && of.1 == named;
            if let Some(scene) = &checked.scene
                && !self.of.as_ref().is_some_and(same)
            {
                self.of = Some((scene.clone(), named));
                self.generation += 1;
                self.waits = true;
            }
        }
        if self.waits
            && self.making.in_flight() == 0
            && let Some((scene, named)) = self.of.clone()
        {
            self.waits = false;
            let (generation, ctx) = (self.generation, ctx.clone());
            self.making.spawn(async move {
                // (whether there is a perfusion is all that a shape asks of the study)
                let study = if named {
                    json!({"perfusion": {}})
                } else {
                    json!({})
                };
                let made = shape(&scene, &study);
                ctx.request_repaint();
                (generation, made)
            });
        }
        // the shapes in it follow each edit, but those of a scene with errors stay as it does
        let revision = Some(doc.revision());
        if let Some(view) = &mut self.view
            && !self.stale
            && self.marks_of != revision
        {
            view.set_marks(doc.value(Part::Study));
            self.marks_of = revision;
        }
    }
}

/// What is offered at a part of the scene that no boundary names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Offer {
    /// The tag clicked.
    pub(crate) tag: String,
    /// The field, or the perfusion, that a boundary can be added to; none where none is selected.
    holder: Option<At>,
    /// What there is to say.
    pub(crate) text: String,
}

impl Offer {
    /// Whether there is something to add a boundary to.
    pub(crate) fn can_add(&self) -> bool {
        self.holder.is_some()
    }
}

/// The boundary, or the shape in the scene, that `at` is in.
fn part_of(at: &At) -> Option<At> {
    if at.part != Part::Study {
        return None;
    }
    let keys: Vec<&str> = at.pointer.split('/').skip(1).collect();
    let length = match keys.as_slice() {
        ["fields", _, "boundaries", _, ..] => 4,
        ["perfusion", "boundaries", _, ..] => 3,
        ["voxel", "regions" | "initial_states", _, ..] => 3,
        ["voxel", "exclusive", ..] => 2,
        _ => return None,
    };
    Some(At::new(at.part, format!("/{}", keys[..length].join("/"))))
}

impl Builder {
    pub(super) fn follow_drawing(&mut self, ctx: &Context) {
        let checked = self.checked.as_ref();
        let id = self.check_id();
        let checked = checked.filter(|(of, _)| *of == id).map(|(_, c)| c);
        self.drawing.follow(ctx, &self.doc, checked);
    }

    /// The scene as it is drawn; none before the first valid one is.
    pub(crate) fn scene_view(&self) -> Option<&SceneView> {
        self.drawing.view.as_ref()
    }

    /// The same, `study` in place of the study for the shapes in it.
    pub(crate) fn show_marks(&mut self, study: &Value) {
        if let Some(view) = &mut self.drawing.view {
            view.set_marks(study);
            // (the study's own come back in the next pass)
            self.drawing.marks_of = None;
        }
    }

    /// Whether the scene has errors, so that what is drawn is what it was.
    pub(crate) fn scene_stale(&self) -> bool {
        self.drawing.stale
    }

    /// What the scene looks like, as it is drawn (for tests).
    pub fn drawn_shape(&self) -> Option<&Shape> {
        self.scene_view().map(SceneView::shape)
    }

    /// The boundary, or the shape in the scene, that is selected: the one the form was used at
    /// last, or that was clicked in the view.
    pub fn picked(&self) -> Option<&At> {
        self.picked.as_ref().filter(|at| !absent(&self.doc, at))
    }

    /// Notes that the form is used at `at`: a place in another part is the one selected then.
    pub(super) fn note_picked(&mut self, at: &At) {
        if let Some(part) = part_of(at) {
            self.picked = Some(part);
        }
    }

    /// What of the scene is selected.
    pub(crate) fn picked_part(&self) -> Option<ScenePick> {
        let at = self.picked()?;
        if section_of(at) != self.selected {
            return None;
        }
        if at.pointer.starts_with("/voxel/") {
            return Some(ScenePick::Region(at.clone()));
        }
        let tag = self.doc.get(&at.child("tag"))?.as_str()?;
        Some(ScenePick::Tag(tag.to_owned()))
    }

    /// Selects what was clicked in the scene, and shows it in the form: the boundary of the field
    /// selected with that tag, else the perfusion's. Where there is none, what is offered.
    pub(crate) fn pick_in_scene(&mut self, pick: ScenePick) -> Option<Offer> {
        let tag = match pick {
            ScenePick::Region(at) => {
                self.go_to(at);
                return None;
            }
            ScenePick::Tag(tag) => tag,
        };
        let field = field_index(&self.selected).map(|_| self.selected.clone());
        let perfusion = At::new(Part::Study, "/perfusion");
        let perfusion = Some(perfusion).filter(|at| !absent(&self.doc, at));
        let there = [&field, &perfusion].into_iter().flatten().find_map(|of| {
            let list = of.child("boundaries");
            let mut boundaries = self.doc.get(&list)?.as_array()?.iter();
            let index = boundaries.position(|b| b["tag"].as_str() == Some(&tag))?;
            Some(list.child(index))
        });
        if let Some(at) = there {
            self.go_to(at);
            return None;
        }
        let holder = field.or(perfusion);
        let text = match &holder {
            Some(holder) => {
                let name = section_name(&self.doc, holder);
                let name = name.replacen("Perfusion", "The perfusion", 1);
                format!("{name} has no boundary at {tag}.")
            }
            None => format!("Select a field in the outline to give it a boundary at {tag}."),
        };
        let text = voxstrata_ui::widgets::form::one_line(&text).into_owned();
        Some(Offer { tag, holder, text })
    }

    /// Adds the boundary offered, and shows it in the form.
    pub(crate) fn add_boundary(&mut self, offer: &Offer) {
        let Some(holder) = &offer.holder else {
            return;
        };
        let list = holder.child("boundaries");
        let boundary = json!({"tag": offer.tag});
        let there = self.doc.get(&list);
        let (edit, index) = match there.and_then(Value::as_array).map(Vec::len) {
            Some(index) => {
                let (at, value) = (list.clone(), boundary);
                (Edit::Insert { at, index, value }, index)
            }
            None => {
                let (at, value) = (list.clone(), json!([boundary]));
                let keys = self.doc.get(holder).and_then(Value::as_object);
                let index = keys.map_or(0, serde_json::Map::len);
                match there {
                    // (a null, or what is no list, is replaced)
                    Some(_) => (Edit::Set { at, value }, 0),
                    None => (Edit::Insert { at, index, value }, 0),
                }
            }
        };
        self.edit(Command {
            label: "Add a boundary".into(),
            edits: vec![edit],
            merge: None,
        });
        self.go_to(list.child(index));
    }

    /// Writes `number`, to which a handle was dragged, at `at`: one step of undo.
    pub(crate) fn drag_done(&mut self, at: At, number: f64) {
        let value = super::editors::plain_number(number);
        if self.doc.get(&at).and_then(Value::as_f64) == Some(number) {
            return;
        }
        if let Some(mut command) = super::inspect::command(&self.doc, vec![Edit::Set { at, value }])
        {
            // (each drag is a step of its own)
            command.merge = None;
            self.edit(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::Place;

    #[test]
    fn a_place_is_in_the_part_that_is_drawn() {
        let of = |pointer: &str| part_of(&At::new(Part::Study, pointer)).map(|at| at.pointer);
        let some = |pointer: &str| Some(pointer.to_owned());
        assert_eq!(
            of("/fields/2/boundaries/1/tag"),
            some("/fields/2/boundaries/1")
        );
        assert_eq!(of("/fields/2/boundaries/1"), some("/fields/2/boundaries/1"));
        assert_eq!(
            of("/perfusion/boundaries/0/pressure"),
            some("/perfusion/boundaries/0")
        );
        assert_eq!(of("/voxel/exclusive/center_um/1"), some("/voxel/exclusive"));
        assert_eq!(of("/voxel/regions/3/min_um/0"), some("/voxel/regions/3"));
        assert_eq!(of("/fields/2/boundaries"), None);
        assert_eq!(of("/voxel/curve_dt"), None);
        assert_eq!(part_of(&At::new(Part::Scene, "/voxel/exclusive")), None);
    }

    #[test]
    fn an_older_scene_never_replaces_a_newer_one() {
        let ctx = Context::default();
        let doc = StudyDoc::blank();
        let checker = voxstrata_doc::builder::check::Checker::new();
        let mut drawing = Drawing::default();
        // three scenes asked for before the first is drawn
        for voxel in [100, 50, 25] {
            let mut scene = doc.value(Part::Scene).clone();
            scene["mesh"]["voxel_um"] = json!(voxel);
            let checked = checker.check(doc.value(Part::Study), &scene, &Default::default());
            assert!(checked.scene.is_some());
            drawing.follow(&ctx, &doc, Some(&checked));
        }
        let start = web_time::Instant::now();
        while !drawing.settled() {
            assert!(start.elapsed().as_secs() < 20);
            std::thread::sleep(std::time::Duration::from_millis(1));
            drawing.follow(&ctx, &doc, None);
        }
        let Some(Shape::Box(shape)) = drawing.view.as_ref().map(SceneView::shape) else {
            panic!("a box");
        };
        assert_eq!(shape.voxel_um, 25.0);
    }

    #[test]
    fn without_a_field_selected_a_bath_has_nothing_to_be_added_to() {
        let mut builder = Builder::new(StudyDoc::blank(), Place::New, 1);
        let offer = builder
            .pick_in_scene(ScenePick::Tag("bath".into()))
            .unwrap();
        assert!(!offer.can_add() && offer.text.contains("Select a field"));
        builder.add_boundary(&offer);
        assert_eq!(builder.doc.revision(), 0);
    }
}
