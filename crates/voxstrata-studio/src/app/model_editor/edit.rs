//! "Edit the model": from a study back to the composition it came from. The file beside the study
//! says which that is and of which service; its path is told to that service alone. The service is
//! started where none runs, and asked first whether it still has the composition: the editor itself
//! would open another one without a word.

use std::path::PathBuf;
use std::sync::Arc;

use egui::{Context, OpenUrl};
use serde_json::Value;
use voxstrata_compute::compose::upstream::Upstream;
use voxstrata_ui::widgets::ToastKind;

use super::told::shown;
use super::{Status, service_of};
use crate::Url;
use crate::app::StudioApp;
use crate::app::build::Question;
use crate::app::settings::named;
use crate::builder::Place;
use crate::builder::take_in::{Origin, OriginService, OwnFolder, origin_in};
use crate::reads::Reads;
use crate::settings::Item;

/// What the window calls the way back.
const NOT_OPENED: &str = "The model is not opened.";

/// A study open, by its number and its file.
type Of = (u64, PathBuf);

/// What the file beside a study says; none: there is none.
type Found = Option<Result<Origin, String>>;

/// The composition that is to be opened, and the service that has it.
#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    composition: String,
    service: OriginService,
}

/// Whether a service has a composition for its editor to open.
struct Answer {
    /// The number of the service that was asked.
    service: u64,
    /// What it was asked for: it says nothing of any other.
    wanted: Wanted,
    /// Why not, in sentences.
    has: Result<(), String>,
}

/// The way back to the composition of the study open.
#[derive(Default)]
pub(super) struct Editing {
    /// The study whose origin is known, or looked up.
    of: Option<Of>,
    origins: Reads<Found>,
    origin: Found,
    /// What is to be opened.
    wanted: Option<Wanted>,
    /// Whether the service was started for it.
    started: bool,
    /// The service that the settings name.
    named: Reads<OriginService>,
    asked: Reads<Answer>,
    /// Told: the study is of the first of these, and the editor works with the second.
    other: Option<[OriginService; 2]>,
}

impl Editing {
    pub(super) fn settled(&self) -> bool {
        self.origins.in_flight() + self.named.in_flight() + self.asked.in_flight() == 0
    }

    pub(super) fn asks(&self) -> bool {
        self.other.is_some()
    }

    /// Whether the study open says where it came from, and is not being led back there already.
    pub(super) fn is_on(&self) -> bool {
        self.origin.is_some() && self.wanted.is_none()
    }

    /// Whether the study open has a way back to its model: whether that can be gone now.
    pub(super) fn way_back(&self) -> Option<bool> {
        self.origin.is_some().then(|| self.is_on())
    }

    /// Whether the service is being asked for the composition.
    pub(super) fn is_asking(&self) -> bool {
        self.asked.in_flight() > 0
    }

    /// Opens nothing any more. What is answered yet is nobody's.
    pub(super) fn give_up(&mut self) {
        self.wanted = None;
        self.started = false;
        self.asked = Reads::default();
        self.named = Reads::default();
    }

    /// Takes what was found beside the study open; whether that is something new.
    fn take_origin(&mut self) -> bool {
        // (they are of this study alone: another one begins them anew)
        let mut found = self.origins.take();
        let panics = self.origins.panics().into_iter();
        found.extend(panics.map(|why| {
            Some(Err(format!(
                "Studio failed at reading where the study came from: {why}."
            )))
        }));
        let found = found.pop();
        let is_new = found.is_some();
        self.origin = found.unwrap_or(self.origin.take());
        is_new
    }
}

/// The folder `path` in the one way it is written in; one that is not there stays as it is. This
/// waits for the disk.
fn whole(path: PathBuf) -> PathBuf {
    dunce::canonicalize(&path).unwrap_or(path)
}

/// `service` in the one way it is written in, so that two of them can be compared. This waits for
/// the disk.
pub(super) fn as_known(service: OriginService) -> OriginService {
    match service {
        OriginService::Started { root, own } => OriginService::Started {
            root: root.map(whole),
            own: own.map(|own| OwnFolder {
                dir: own.dir.map(whole),
                ..own
            }),
        },
        OriginService::Named { address } => OriginService::Named {
            address: Url::parse(&address).map_or(address, |mut url| {
                // (who asks is no part of what is asked, and is not to be kept beside a study)
                let _ = url.set_username("");
                let _ = url.set_password(None);
                url.set_query(None);
                url.set_fragment(None);
                url.to_string()
            }),
        },
    }
}

/// What `service` has its compositions in, in words.
fn place_of(service: &OriginService) -> String {
    match service {
        OriginService::Started {
            root: Some(root), ..
        } => shown(&root.display().to_string()),
        OriginService::Started {
            own: Some(OwnFolder { dir: Some(dir), .. }),
            ..
        } => {
            let dir = shown(&dir.display().to_string());
            format!("the own folder of a service started in {dir}")
        }
        OriginService::Started { .. } => "a service's own folder".to_owned(),
        OriginService::Named { address } => format!("the service at {}", shown(address)),
    }
}

/// That a study is `of` another service than the one that is `there`, in sentences.
fn told_apart(of: &OriginService, there: &OriginService) -> String {
    if let (
        OriginService::Started { own: Some(own), .. },
        OriginService::Started {
            own: Some(other), ..
        },
    ) = (of, there)
        && own.dir == other.dir
        && let Some((program, other)) = own.program.as_ref().zip(other.program.as_ref())
    {
        // (their place is one, or not known: it would be named twice)
        return format!(
            "The study came from a service of the program {}. The model editor works with one of \
             the program {}.",
            shown(program),
            shown(other)
        );
    }
    format!(
        "The study came from a composition in {}. The model editor works with {}.",
        place_of(of),
        place_of(there)
    )
}

/// How the settings name `service`, in words.
fn setting_of(service: &OriginService) -> String {
    let all = [Item::Root, Item::Address, Item::Dir, Item::Command];
    let [root, address, dir, command] = all.map(|item| named(item).0);
    match service {
        OriginService::Started {
            root: Some(folder), ..
        } => format!(
            "Set \"{root}\" to {} in the Settings, and leave \"{address}\" empty.",
            shown(&folder.display().to_string())
        ),
        OriginService::Started { own: Some(own), .. } => {
            let mut said = match &own.dir {
                Some(folder) => format!(
                    "Leave \"{root}\" and \"{address}\" empty in the Settings, and set \"{dir}\" to {}.",
                    shown(&folder.display().to_string())
                ),
                None => {
                    format!("Leave \"{root}\", \"{address}\" and \"{dir}\" empty in the Settings.")
                }
            };
            if let Some(program) = &own.program {
                said += &format!(" \"{command}\" is to start with {}.", shown(program));
            }
            said
        }
        OriginService::Started { .. } => {
            format!("Leave \"{root}\" and \"{address}\" empty in the Settings.")
        }
        OriginService::Named { address: at } => {
            format!("Set \"{address}\" to {} in the Settings.", shown(at))
        }
    }
}

/// Whether the service behind `upstream` has the composition of `wanted` for its editor to open; why
/// not, in sentences.
fn has(upstream: &dyn Upstream, wanted: &Wanted) -> Result<(), String> {
    let call = br#"{"jsonrpc": "2.0", "id": 1, "method": "composition.list", "params": {}}"#;
    let (_, body) = upstream.post(call).map_err(|e| e.to_string())?;
    let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
    if let Some(message) = answer["error"]["message"].as_str() {
        let message = shown(message);
        return Err(format!("The model editor's service refuses: {message}"));
    }
    let list = answer["result"].as_array().ok_or(
        "Studio cannot read the list of compositions of the model editor's service.".to_owned(),
    )?;
    let is_it = |entry: &&Value| entry["path"] == wanted.composition.as_str();
    let path = shown(&wanted.composition);
    match list.iter().find(is_it) {
        // (the editor lists those apart, and opens another one in its place)
        Some(entry) if entry["pbpk"] == true => Err(format!(
            "{path} is a model of a whole body now, which the editor does not open at its start. \
             Choose it there."
        )),
        Some(_) => Ok(()),
        None => Err(format!(
            "{path} is not in {} any more. Put it back there, or save the model again in the model \
             editor and take its study in anew.",
            place_of(&wanted.service)
        )),
    }
}

impl StudioApp {
    /// Opens the composition in the model editor that the study open came from.
    pub(in crate::app) fn edit_model(&mut self) {
        let ctx = self.base.ctx.clone();
        let editing = &mut self.model_editor.editing;
        if !editing.is_on() {
            return;
        }
        let why = match &editing.origin {
            None => return,
            Some(Err(why)) => why.clone(),
            Some(Ok(Origin {
                composition: None, ..
            })) => "The composition was never saved. Save it in the model editor, and take its \
                    study in again."
                .to_owned(),
            Some(Ok(Origin {
                composition: Some(composition),
                service,
            })) => {
                editing.wanted = Some(Wanted {
                    composition: composition.clone(),
                    service: service.clone(),
                });
                editing.started = false;
                return ctx.request_repaint();
            }
        };
        self.note(&ctx, ToastKind::Error, format!("{NOT_OPENED} {why}"));
    }

    /// Looks where the study open came from, and goes on with opening its composition.
    pub(super) fn follow_editing(&mut self, ctx: &Context) {
        self.follow_origin(ctx);
        self.follow_wanted(ctx);
    }

    fn follow_origin(&mut self, ctx: &Context) {
        let editing = &mut self.model_editor.editing;
        let open = self.builder.as_ref().and_then(|b| match &b.place {
            Place::Disk(path) => Some((b.document(), path)),
            _ => None,
        });
        // (compared in every pass: a path is copied only where it is another)
        let known = editing
            .of
            .as_ref()
            .map(|(document, path)| (*document, path));
        if open != known {
            // (what was asked for the study before is not opened over this one)
            if open.map(|(document, _)| document) != known.map(|(document, _)| document) {
                editing.give_up();
            }
            editing.of = open.map(|(document, path)| (document, path.clone()));
            editing.origin = None;
            editing.origins = Reads::default();
            if let Some((_, path)) = editing.of.clone() {
                editing.origins.spawn_waking(ctx, async move {
                    let origin = path.parent().and_then(origin_in);
                    origin.map(|origin| {
                        let origin = origin?;
                        let service = as_known(origin.service);
                        Ok(Origin { service, ..origin })
                    })
                });
            }
        }
        if editing.take_origin() {
            ctx.request_repaint();
        }
    }

    fn follow_wanted(&mut self, ctx: &Context) {
        let ready = self.settings.is_read() && !self.settings.shown();
        let part = &mut self.model_editor;
        let (named, asked) = (part.editing.named.take(), part.editing.asked.take());
        let mut panics = part.editing.named.panics();
        panics.extend(part.editing.asked.panics());
        let Some(wanted) = part.editing.wanted.clone() else {
            return;
        };
        if let Some(why) = panics.pop() {
            let why = format!("Studio failed at it: {why}.");
            return self.model_not_opened(ctx, &why);
        }
        // the service has it, or not: one that was started again since is asked again
        let number = part.started;
        let is_mine = |answer: &Answer| answer.service == number && answer.wanted == wanted;
        let answer = asked.into_iter().rfind(is_mine);
        match (answer.map(|answer| answer.has), &part.host) {
            (Some(Ok(())), Some(host)) => {
                let address = host.address(Some(&wanted.composition));
                ctx.open_url(OpenUrl::new_tab(address));
                return part.editing.give_up();
            }
            (Some(Err(why)), _) => return self.model_not_opened(ctx, &why),
            _ => {}
        }
        // the one that the settings name is started where it is the study's
        if let Some(service) = named.into_iter().next_back() {
            if !service.is(&wanted.service) {
                part.editing.other = Some([wanted.service, service]);
                return part.editing.give_up();
            }
            part.editing.started = true;
            part.shown = true;
            part.start();
            return ctx.request_repaint();
        }
        if !part.editing.settled() {
            return;
        }
        match part.status() {
            Status::Starting | Status::Stopping => {}
            Status::Running(_) => {
                if let Some(origin) = part.origin.clone()
                    && !origin.is(&wanted.service)
                {
                    part.editing.other = Some([wanted.service, origin]);
                    return part.editing.give_up();
                }
                if let Some(why) = part.no_host.clone() {
                    return self.model_not_opened(ctx, &why);
                }
                let upstream = part.service.as_ref().and_then(|service| service.upstream());
                if let (Some(upstream), Some(_)) = (upstream, &part.host) {
                    part.editing.asked.spawn_waking(ctx, async move {
                        let upstream: Arc<dyn Upstream> = upstream;
                        Answer {
                            service: number,
                            has: has(&*upstream, &wanted),
                            wanted,
                        }
                    });
                }
            }
            // (why it does not run is said by its dialog)
            Status::Off | Status::Ended(_) if part.editing.started => part.editing.give_up(),
            Status::Off | Status::Ended(_) if ready => {
                let compose = self.settings.compose().clone();
                let named = async move { service_of(&compose) };
                part.editing.named.spawn_waking(ctx, named);
            }
            Status::Off | Status::Ended(_) => {}
        }
    }

    fn model_not_opened(&mut self, ctx: &Context, why: &str) {
        self.model_editor.editing.give_up();
        // (its dialog would be over the message)
        self.model_editor.shown = false;
        self.note(ctx, ToastKind::Error, format!("{NOT_OPENED} {why}"));
    }

    /// Tells that the study came from another service than the one there is, and leads to the
    /// settings.
    pub(in crate::app) fn other_service_dialog(&mut self, ctx: &Context) {
        let Some([of, there]) = &self.model_editor.editing.other else {
            return;
        };
        let runs = matches!(self.model_editor.status(), Status::Running(_));
        let then = match runs {
            true => " Then start the model editor again.",
            false => "",
        };
        let question = Question {
            id: "another-model-editor",
            title: "The model is somewhere else".into(),
            body: vec![told_apart(of, there), format!("{}{then}", setting_of(of))],
            buttons: &["Settings", "Cancel"],
            focus: 0,
        };
        if let Some(pressed) = question.ask(ctx) {
            self.model_editor.editing.other = None;
            if pressed == 0 {
                self.model_editor.shown = false;
                self.settings.ask();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_at_reading_the_origin_is_the_answer_of_the_command() {
        let mut editing = Editing::default();
        let ctx = Context::default();
        editing
            .origins
            .spawn_waking(&ctx, async { panic!("the disk is odd") });
        let started = std::time::Instant::now();
        while !editing.take_origin() {
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(editing.is_on(), "the command is missing");
        let why = editing.origin.unwrap().unwrap_err();
        assert!(why.contains("the disk is odd"), "{why}");
    }
}
