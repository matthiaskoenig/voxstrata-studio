//! The maps of the study's scene: each opened, and its range worked out, away from the window's
//! thread, for the view that draws them and for the tables that name them.
//!
//! They are read anew when the valid scene is another one, or when one of their paths leads
//! elsewhere or to something else, and not when a file changes by itself; but for one that is
//! broken, once the user comes back to the window. What was asked for has a number, which every read
//! looks at before each of its chunks: one that is out of date ends there, and its answer is let go.
//! Until the new answer is there the old one is drawn.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use contracts::{MapSpec, Scene};
use egui::Context;
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_doc::builder::facts::{FileFact, MapFact, MapFault};
use voxstrata_doc::builder::shape::map_not_drawn;
use voxstrata_doc::command::{At, Part};
use voxstrata_io::IoError;
use voxstrata_io::map::{MapImage, Survey};
use voxstrata_render::{Colormap, Rgba8Tile, SlideId, TileKey};

use super::checks::CheckId;
use super::files::{Files, with_stop};
use super::{Builder, Place};
use crate::open_form::sentence;
use crate::reads::Reads;
use crate::tiles::{TileSource, read_error};

/// The colours of a map: those a field of a result has at first.
pub(crate) const COLOURS: Colormap = Colormap::Viridis;

/// What is said of a map where there are no files, as in a page.
const NO_FILES: &str = "A page reads no files of this machine, so the map is not drawn.";

/// The maps read at once: each may hold a chunk of the largest size.
const AT_ONCE: usize = 2;

/// A map that was read and can be drawn.
pub(crate) struct ReadMap {
    /// The number of its picture: another one where anything of it is another.
    pub(crate) id: SlideId,
    pub(crate) image: MapImage,
    /// The least and the greatest value that is finite.
    pub(crate) range: [f64; 2],
    survey: Survey,
    spec: MapSpec,
}

impl TileSource for ReadMap {
    fn tile(&self, key: TileKey) -> BoxFuture<'_, Result<Rgba8Tile, DataError>> {
        Box::pin(async move {
            let tile = self.image.tile(key, self.range, COLOURS).await;
            tile.map_err(read_error)
        })
    }
}

/// How far a map is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum State {
    /// It waits, or is being read.
    Reading,
    /// It can be drawn.
    Ready,
    /// Why it is not drawn, as a sentence; and what is known of its values.
    Not(String, MapFact),
}

/// A map of the scene.
pub(crate) struct SceneMap {
    pub(crate) spec: MapSpec,
    path: Option<PathBuf>,
    file: Option<FileFact>,
    pub(crate) state: State,
    /// What of it is drawn: while it is read anew, what it was.
    pub(crate) drawn: Option<Arc<ReadMap>>,
    /// What its values have against them, for the check: while they are read anew, what they had.
    fault: Option<MapFault>,
}

impl SceneMap {
    fn fact(&self) -> MapFact {
        match (&self.state, &self.drawn) {
            (State::Not(_, fact), _) => *fact,
            // (what it was, while it is read anew)
            (_, Some(map)) => map.survey.values.map_or(MapFact::Empty, MapFact::Range),
            (_, None) => MapFact::Reading,
        }
    }
}

/// What a read says: none where it was told to stop.
type Answer = Result<Option<(MapImage, Survey)>, Failed>;

/// Why a map was not read.
enum Failed {
    /// It is none that Studio draws.
    Opening(IoError),
    /// Its values cannot be read.
    Reading(IoError),
}

/// The maps of the newest valid scene.
#[derive(Default)]
pub(crate) struct Maps {
    pub(crate) all: Vec<SceneMap>,
    /// The scene they are of, and the check that found it valid last.
    of: Option<Scene>,
    checked: Option<CheckId>,
    /// Whether what is known of them is to be told.
    changed: bool,
    /// The number of what was asked for last. The reads look at it.
    asked: Arc<AtomicU64>,
    reads: Reads<(u64, usize, Answer)>,
    /// Those not begun yet.
    due: VecDeque<usize>,
    /// The pictures made so far.
    pictures: SlideId,
}

impl Drop for Maps {
    fn drop(&mut self) {
        // (what is still read is for nobody)
        self.asked.fetch_add(1, Ordering::Relaxed);
    }
}

impl Maps {
    pub(super) fn settled(&self) -> bool {
        self.due.is_empty() && self.reads.in_flight() == 0
    }

    /// What is known of the values of each, by its id.
    fn facts(&self) -> BTreeMap<String, MapFact> {
        let facts = self.all.iter().map(|map| (map.spec.id.clone(), map.fact()));
        facts.collect()
    }

    /// What their values have against them, by their ids.
    fn faults(&self) -> BTreeMap<String, MapFault> {
        let faults = self.all.iter();
        let faults = faults.filter_map(|map| Some((map.spec.id.clone(), map.fault.clone()?)));
        faults.collect()
    }

    /// Reads those anew whose values could not be read: they may have been written since.
    pub(super) fn read_the_broken(&mut self) {
        for (i, map) in self.all.iter_mut().enumerate() {
            let stops_a_run = matches!(map.fault, Some(MapFault::Broken(_) | MapFault::Empty));
            if stops_a_run && map.state != State::Reading {
                map.state = State::Reading;
                self.due.push_back(i);
                self.changed = true;
            }
        }
    }

    /// Asks for the maps of `scene`: each with where it is, or why it is nowhere, and what is known
    /// of the file there.
    fn ask(&mut self, scene: &Scene, at: Vec<(Result<PathBuf, String>, Option<FileFact>)>) {
        let same = |(map, (path, file)): (&SceneMap, &(Result<PathBuf, _>, _))| {
            map.path.as_ref() == path.as_ref().ok() && map.file == *file
        };
        if self.of.as_ref() == Some(scene) && self.all.iter().zip(&at).all(same) {
            return;
        }
        self.asked.fetch_add(1, Ordering::Relaxed);
        self.changed = true;
        self.due.clear();
        self.of = Some(scene.clone());
        let mut before = std::mem::take(&mut self.all);
        for (i, (spec, (path, file))) in scene.maps.iter().zip(at).enumerate() {
            let was = before.iter().position(|map| map.spec.id == spec.id);
            let was = was.map(|i| before.swap_remove(i));
            let state = match &path {
                Err(why) => State::Not(why.clone(), MapFact::Failed),
                Ok(_) if file == Some(FileFact::Missing) => {
                    State::Not("Nothing is at its path.".into(), MapFact::Failed)
                }
                Ok(_) => {
                    self.due.push_back(i);
                    State::Reading
                }
            };
            let path = path.ok();
            // (another file is not what is known of this one)
            let was = was.filter(|was| was.path == path && state == State::Reading);
            let (drawn, fault) = was.map_or((None, None), |was| (was.drawn, was.fault));
            self.all.push(SceneMap {
                spec: spec.clone(),
                path,
                file,
                state,
                drawn,
                fault,
            });
        }
    }

    /// Takes the answers that are there and begins what waits.
    fn follow(&mut self, ctx: &Context, disk: &Arc<dyn Files>) {
        let now = self.asked.load(Ordering::Relaxed);
        let mut answers = self.reads.take();
        answers.retain(|(asked, ..)| *asked == now);
        self.changed |= !answers.is_empty();
        for (_, i, answer) in answers {
            self.answered(i, answer);
        }
        // (why is on the standard error: words for who writes Studio)
        if !self.reads.panics().is_empty() {
            // (which of them it was is not known: the answer of another one is still taken)
            self.changed = true;
            let due = &self.due;
            let begun = self.all.iter_mut().enumerate();
            for (_, map) in begun.filter(|(i, map)| map.state == State::Reading && !due.contains(i))
            {
                let why = "Studio failed while it read the map. Write the map again, or open the \
                           study again."
                    .to_owned();
                map.fault = Some(MapFault::NotDrawn(why.clone()));
                map.state = State::Not(why, MapFact::Failed);
                map.drawn = None;
            }
        }
        while self.reads.in_flight() < AT_ONCE
            && let Some(i) = self.due.pop_front()
        {
            let map = &self.all[i];
            let Some(path) = map.path.clone() else {
                continue;
            };
            let Some(store) = disk.map(path) else {
                self.changed = true;
                self.all[i].state = State::Not(NO_FILES.into(), MapFact::Failed);
                self.all[i].fault = None;
                continue;
            };
            let spec = map.spec.clone();
            let (asked, ctx) = (self.asked.clone(), ctx.clone());
            self.reads.spawn(async move {
                let go_on = || asked.load(Ordering::Relaxed) == now;
                let read = async {
                    let image = MapImage::open(store, &spec).await;
                    let image = image.map_err(Failed::Opening)?;
                    let survey = image.survey(&go_on).await.map_err(Failed::Reading)?;
                    Ok(survey.map(|survey| (image, survey)))
                };
                let answer = read.await;
                ctx.request_repaint();
                (now, i, answer)
            });
        }
    }

    fn answered(&mut self, i: usize, answer: Answer) {
        let map = &mut self.all[i];
        let before = map.drawn.take();
        let not_drawn = |why: String| (why.clone(), Some(MapFault::NotDrawn(why)));
        let ((why, fault), fact) = match answer {
            // (one that was told to stop is not of what is asked for now)
            Ok(None) => {
                map.drawn = before;
                return;
            }
            Err(Failed::Opening(why)) => (not_drawn(with_stop(&why.to_string())), MapFact::Failed),
            Err(Failed::Reading(why)) => {
                let why = with_stop(&why.to_string());
                ((why.clone(), Some(MapFault::Broken(why))), MapFact::Failed)
            }
            Ok(Some((image, survey))) => match (survey.values, survey.range) {
                (None, _) => {
                    let why = "No pixel of it has a value.".to_owned();
                    ((why, Some(MapFault::Empty)), MapFact::Empty)
                }
                (Some(values), None) => {
                    let why = "all its values are infinite, so there is no scale to draw it on.";
                    (not_drawn(why.to_owned()), MapFact::Range(values))
                }
                (Some(values), Some(range)) => {
                    let large = range.iter().any(|v| !(*v as f32).is_finite());
                    let large = large.then(|| {
                        "its values are too large to be drawn: a picture is of 32 bit numbers."
                            .to_owned()
                    });
                    match map_not_drawn(image.bounds_um()).or(large) {
                        Some(why) => (not_drawn(why), MapFact::Range(values)),
                        None => {
                            // (its picture stays, with the tiles that are read)
                            let same = before.filter(|drawn| {
                                drawn.survey == survey
                                    && drawn.spec == map.spec
                                    && drawn.image.size() == image.size()
                            });
                            map.drawn = Some(same.unwrap_or_else(|| {
                                self.pictures += 1;
                                Arc::new(ReadMap {
                                    id: self.pictures,
                                    image,
                                    range,
                                    survey,
                                    spec: map.spec.clone(),
                                })
                            }));
                            (map.state, map.fault) = (State::Ready, None);
                            return;
                        }
                    }
                }
            },
        };
        map.state = State::Not(sentence(&why), fact);
        map.fault = fault;
    }
}

impl Builder {
    /// Reads the maps of the newest valid scene, once their files were looked at.
    pub(super) fn follow_maps(&mut self, ctx: &Context, disk: &Arc<dyn Files>) {
        let id = self.check_id();
        if self.maps.checked != Some(id)
            && self.looked()
            && let Some(checked) = self.current()
        {
            if let Some(scene) = checked.scene.clone() {
                let at = (0..scene.maps.len()).map(|i| {
                    let at = At::new(Part::Scene, format!("/maps/{i}/path"));
                    let named = self.files.iter().find(|(file, _)| file.at == at);
                    let path = named.map(|(_, path)| path.clone());
                    let path = path.ok_or_else(|| self.nowhere().to_owned());
                    (path, self.facts.files.get(&at).cloned())
                });
                let at = at.collect();
                self.maps.ask(&scene, at);
            }
            self.maps.checked = Some(id);
        }
        self.maps.follow(ctx, disk);
        if std::mem::take(&mut self.maps.changed) {
            // (no check asks for the range, so what was checked is not out of date)
            self.facts.maps = self.maps.facts();
            let faults = self.maps.faults();
            if faults != self.facts.map_faults {
                self.facts.map_faults = faults;
                self.facts_read += 1;
            }
        }
    }

    /// Why the path of a map leads nowhere.
    fn nowhere(&self) -> &'static str {
        match self.place {
            Place::Memory { .. } => {
                "This study is not in a folder, so there is nowhere to read its map from."
            }
            Place::New | Place::Disk(_) => {
                "Save the study first: the path of the map goes from its folder."
            }
        }
    }

    /// The maps of the scene as it is drawn.
    pub(crate) fn scene_maps(&self) -> &[SceneMap] {
        &self.maps.all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use voxstrata_doc::builder::StudyDoc;

    /// In the browser a study is in memory: its maps are said to be nowhere, and none is read.
    #[test]
    fn of_a_study_in_memory_no_map_is_read() {
        let mut scene = StudyDoc::blank().value(Part::Scene).clone();
        scene["dimension"] = json!(2);
        scene["mesh"] = json!({"format": "gmsh", "path": "mesh.msh"});
        scene["maps"] = json!([{
            "id": "fat", "path": "fat.zarr", "units": "1", "um_per_px": 1, "origin_um": [0, 0]
        }]);
        let scene = Scene::from_value(scene, "scene.json".as_ref()).unwrap();
        let place = Place::Memory { name: "a".into() };
        let builder = Builder::new(StudyDoc::blank(), place, 1);
        let mut maps = Maps::default();
        maps.ask(&scene, vec![(Err(builder.nowhere().into()), None)]);
        assert!(maps.settled());
        let State::Not(why, MapFact::Failed) = &maps.all[0].state else {
            panic!("{:?}", maps.all[0].state);
        };
        assert!(why.contains("not in a folder"), "{why}");
    }
}
