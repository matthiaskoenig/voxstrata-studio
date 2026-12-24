//! A study archive of the model editor taken in by the window: the archive and then the folder are
//! asked for, files that are there already are asked about before anything is written, and the
//! study is opened. The work on the files is that of [`crate::builder::take_in`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use voxstrata_data::BoxFuture;
use voxstrata_doc::command::{At, Command, Edit, Part};

use super::StudioApp;
use super::build::{FilePicker, Question};
use super::start::FolderFor;
use crate::builder::Builder;
use crate::builder::take_in::{Left, TakeInError, left_in};
use crate::reads::Reads;
use crate::unzip::Limits;

/// The path by which a tree study of the model editor names its vessels: a folder that every
/// machine has elsewhere.
const VESSELS: &str = "Rectangle_quad_10";

/// The most names of files that a question lists.
const NAMED: usize = 6;

/// An archive as it was read, and its path.
#[derive(Clone)]
struct Archive {
    path: PathBuf,
    bytes: Arc<[u8]>,
}

/// What came of an archive and a folder, and what was left there before.
type Taken = (Archive, PathBuf, Vec<Left>, Result<PathBuf, TakeInError>);

/// Files that are there in the folder of an archive.
struct Exists {
    archive: Archive,
    folder: PathBuf,
    names: Vec<String>,
    left: Vec<Left>,
}

/// An archive on its way into a folder.
#[derive(Default)]
pub(super) struct TakingIn {
    pick: Option<FilePicker>,
    picked: Reads<Option<Result<Archive, String>>>,
    /// The one a folder is asked for.
    archive: Option<Archive>,
    taken: Reads<Taken>,
    /// Asked: whether these files of the folder are replaced.
    exists: Option<Exists>,
    /// Told: what a Studio that was killed left in the folder of the study.
    left: Vec<Left>,
    /// The study that was taken in, until it is open.
    opens: Option<PathBuf>,
    /// Asked: where the vessels of this document are.
    vessels: Option<u64>,
}

impl TakingIn {
    pub(super) fn settled(&self) -> bool {
        self.picked.in_flight() == 0 && self.taken.in_flight() == 0
    }

    /// Whether files of an archive are being written.
    pub(super) fn writes(&self) -> bool {
        self.taken.in_flight() > 0
    }

    /// Whether a question waits for its answer.
    pub(super) fn asks(&self) -> bool {
        self.exists.is_some() || self.vessels.is_some() || !self.left.is_empty()
    }

    /// Whether an archive is being chosen, read or taken in.
    pub(super) fn busy(&self) -> bool {
        !self.settled() || self.archive.is_some() || self.exists.is_some()
    }
}

/// The system's own dialog.
fn pick_archive(start: Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose a study archive of the model editor")
        .add_filter("Study archive", &["zip"]);
    if let Some(start) = start {
        dialog = dialog.set_directory(start);
    }
    let asked = dialog.pick_file();
    Box::pin(async move { asked.await.map(|file| file.path().to_owned()) })
}

/// Reads the archive at `path`, unless it is larger than any that is taken in.
fn read(path: PathBuf) -> Result<Archive, String> {
    let most = Limits::default().bytes;
    let failed = |e: std::io::Error| format!("{}: {e}.", path.display());
    let size = std::fs::metadata(&path).map_err(failed)?.len();
    if size > most as u64 {
        return Err(format!(
            "{} is larger than {} MiB, which no study of the model editor is.",
            path.display(),
            most >> 20
        ));
    }
    let bytes = std::fs::read(&path).map_err(failed)?.into();
    Ok(Archive { path, bytes })
}

/// Says what is `left` of a taking in that nobody ended, and what to do with it.
fn told(left: &[Left]) -> Option<String> {
    let paths: Vec<_> = left.iter().map(|l| l.path.display().to_string()).collect();
    let mut said = match paths.as_slice() {
        [] => return None,
        [path] => format!(
            "{path} is left of an archive that Studio was taking in when it was ended. Delete it \
             if you do not need it."
        ),
        paths => format!(
            "{} are left of archives that Studio was taking in when it was ended. Delete them if \
             you do not need them.",
            paths.join(" and ")
        ),
    };
    for old in left.iter().filter_map(|left| left.replaced.as_ref()) {
        let old = old.display();
        said.push_str(&format!(" The files that it was replacing are in {old}."));
    }
    Some(said)
}

impl StudioApp {
    /// The window, which asks for a study archive with `pick` in place of the system's dialog.
    pub fn with_archive_picker(mut self, pick: FilePicker) -> StudioApp {
        self.taking_in.pick = Some(pick);
        self
    }

    /// Asks for an archive to take in, unless one is on its way.
    pub(super) fn pick_study_archive(&mut self) {
        if self.taking_in.busy() {
            return;
        }
        let asked = match &self.taking_in.pick {
            Some(pick) => pick(None),
            None => pick_archive(None),
        };
        let ctx = self.base.ctx.clone();
        self.taking_in.picked.spawn(async move {
            let archive = asked.await.map(read);
            ctx.request_repaint();
            archive
        });
    }

    /// The folder the archive lies in, where the dialog for the study's own starts.
    pub(super) fn archive_folder(&self) -> Option<PathBuf> {
        let archive = self.taking_in.archive.as_ref()?;
        archive.path.parent().map(Path::to_owned)
    }

    /// Takes what came of the archive, whether the window is drawn or not.
    pub(super) fn follow_taking_in(&mut self, ctx: &egui::Context) {
        for archive in self.taking_in.picked.take().into_iter().flatten() {
            match archive {
                Err(why) => self.not_taken_in(ctx, why),
                Ok(_) if self.folders.in_flight() > 0 => {
                    let why = "A folder is being chosen already. Finish or cancel that first.";
                    self.not_taken_in(ctx, why.to_owned());
                }
                Ok(archive) => {
                    self.taking_in.archive = Some(archive);
                    self.ask_folder(FolderFor::TakeIn);
                }
            }
        }
        for (archive, folder, left, taken) in self.taking_in.taken.take() {
            match taken {
                // (it is there, or nothing of it: the window closes)
                Ok(_) | Err(TakeInError::Exists(_)) if self.awaits_writes() => {}
                Ok(study) => {
                    self.taking_in.opens = Some(study.clone());
                    self.taking_in.left = left;
                    self.open_study(study);
                }
                Err(TakeInError::Exists(names)) => {
                    self.taking_in.exists = Some(Exists {
                        archive,
                        folder,
                        names,
                        left,
                    });
                }
                Err(TakeInError::Refused(why)) => self.not_taken_in(ctx, why),
                Err(TakeInError::Io { path, why }) => {
                    self.not_taken_in(ctx, format!("{}: {why}.", path.display()));
                }
            }
        }
        let panics = self.taking_in.picked.panics().into_iter();
        for why in panics.chain(self.taking_in.taken.panics()) {
            self.not_taken_in(ctx, format!("Studio failed at it: {why}."));
        }
        if !self.taking_in.settled() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    fn not_taken_in(&mut self, ctx: &egui::Context, why: String) {
        self.stay_open();
        self.study_failed(ctx, "The archive could not be taken in", why);
    }

    /// Takes the archive into the folder chosen for it; none was: it is forgotten.
    pub(super) fn take_in_to(&mut self, folder: Option<PathBuf>) {
        if let (Some(archive), Some(folder)) = (self.taking_in.archive.take(), folder) {
            self.take_archive_in(archive, folder, false);
        }
    }

    fn take_archive_in(&mut self, archive: Archive, folder: PathBuf, overwrite: bool) {
        let ctx = self.base.ctx.clone();
        // (what is known of where it came from is told by a model editor that runs, not by a file)
        let disk = &self.build.disk;
        let taken = disk.take_in(archive.bytes.clone(), folder.clone(), overwrite, None);
        self.taking_in.taken.spawn(async move {
            // (it was told with the question whether files are replaced)
            let left = match overwrite {
                true => Vec::new(),
                false => left_in(&folder),
            };
            let taken = taken.await;
            ctx.request_repaint();
            (archive, folder, left, taken)
        });
    }

    /// The study of the file `path` was opened, or another one with none: a tree study that was
    /// taken in just now gets the vessels of this machine.
    pub(super) fn vessels_for(&mut self, path: Option<&Path>) {
        self.taking_in.vessels = None;
        if path.is_none() || self.taking_in.opens.take().as_deref() != path {
            return;
        }
        let Some(builder) = &self.builder else {
            return;
        };
        let named = builder.doc.get(&At::new(Part::Scene, "/mesh/path"));
        if named.and_then(Value::as_str) != Some(VESSELS) || builder.doc.read_only() {
            return;
        }
        let document = builder.document();
        match self.settings().compose.vessels.clone() {
            Some(folder) => self.use_vessels(document, &folder),
            None => self.taking_in.vessels = Some(document),
        }
    }

    /// Names `folder` as that of the vessels in the scene of the study `document`: an edit as any
    /// other, which is seen, saved with the next Save and undone.
    fn use_vessels(&mut self, document: u64, folder: &Path) {
        let ctx = self.base.ctx.clone();
        let Some(folder) = folder.to_str() else {
            let why = format!(
                "The vessels are not set: the path {} is not Unicode text, and a scene cannot \
                 name it.",
                folder.display()
            );
            return self.note(&ctx, voxstrata_ui::widgets::ToastKind::Error, why);
        };
        let open = self.builder.as_mut();
        if let Some(builder) = open.filter(|b| Builder::document(b) == document) {
            builder.edit(Command {
                label: "Folder of the vessels".into(),
                edits: vec![Edit::Set {
                    at: At::new(Part::Scene, "/mesh/path"),
                    value: folder.into(),
                }],
                merge: None,
            });
        }
        ctx.request_repaint();
    }

    /// The folder of the vessels was chosen for the study `document`. The settings keep it.
    pub(super) fn vessels_chosen(&mut self, document: u64, folder: Option<PathBuf>) {
        let Some(folder) = folder else {
            return;
        };
        self.use_vessels(document, &folder);
        let mut settings = self.settings().clone();
        settings.compose.vessels = Some(folder);
        self.set_settings(settings);
    }

    /// Asks what is to be asked about an archive, over whatever the window shows.
    pub(super) fn take_in_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(Exists {
            folder,
            names,
            left,
            ..
        }) = &self.taking_in.exists
        {
            let one = names.len() == 1;
            let mut list = names.iter().take(NAMED).cloned().collect::<Vec<_>>();
            if names.len() > NAMED {
                list.push(format!("{} more", names.len() - NAMED));
            }
            let question = Question {
                id: "take-in-over",
                title: match one {
                    true => "Replace the file?".into(),
                    false => "Replace the files?".into(),
                },
                body: vec![
                    format!(
                        "{} already holds {} of the archive: {}.",
                        folder.display(),
                        if one { "a file" } else { "files" },
                        list.join(", ")
                    ),
                    match one {
                        true => "What it holds is lost.".into(),
                        false => "What they hold is lost.".into(),
                    },
                ]
                .into_iter()
                .chain(told(left))
                .collect(),
                buttons: &["Replace", "Cancel"],
                focus: 1,
            };
            match question.ask(ctx) {
                None => {}
                Some(0) => {
                    if let Some(exists) = self.taking_in.exists.take() {
                        self.take_archive_in(exists.archive, exists.folder, true);
                    }
                }
                Some(_) => self.taking_in.exists = None,
            }
            return;
        }
        if !self.taking_in.left.is_empty() {
            let question = Question {
                id: "left-behind",
                title: "An earlier archive was cut off".into(),
                body: std::iter::once("The study is taken in.".to_owned())
                    .chain(told(&self.taking_in.left))
                    .collect(),
                buttons: &["OK"],
                focus: 0,
            };
            if question.ask(ctx).is_some() {
                self.taking_in.left.clear();
            }
            return;
        }
        let Some(document) = self.taking_in.vessels else {
            return;
        };
        let question = Question {
            id: "folder-of-vessels",
            title: "Where are the vessels?".into(),
            body: vec![format!(
                "This study uses the vessels of the folder {VESSELS}, which is not in the archive. \
                 Choose where it is on this machine. The settings keep your choice."
            )],
            buttons: &["Choose the folder", "Later"],
            focus: 0,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                self.taking_in.vessels = None;
                self.ask_folder(FolderFor::Vessels { document });
            }
            Some(_) => self.taking_in.vessels = None,
        }
    }
}
