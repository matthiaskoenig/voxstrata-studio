//! Studies in a page, which has no disk: they are opened from an address, a ZIP archive or a folder
//! that the user chose, and saved as a ZIP archive to download. What is not saved is kept as a
//! draft over a reload.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Frame, Label, Margin, Panel, RichText, ScrollArea, Ui};
use voxstrata_data::BoxFuture;
use voxstrata_doc::BrowserRun;
use voxstrata_doc::builder::StudyDoc;
use voxstrata_ui::widgets::{ToastKind, dialog, primary_button, secondary_button};
use voxstrata_ui::{text, theme, theme_in, weight};

use super::StudioApp;
use super::build::{Got, Next, Where};
use crate::builder::demos::Demo;
use crate::builder::draft::{Drafts, Keeper};
use crate::builder::gather::{Shelf, Web, Zipped, candidates, gather};
use crate::builder::{ArchiveJob, Builder, Place, study_name};
use crate::zip::Part;

/// The most characters of a study's name on the button that restores it.
const MOST_NAME: usize = 32;

/// An archive that was chosen: its name and its bytes, or why it cannot be read, in a sentence.
pub type PickedArchive = Result<(String, Vec<u8>), String>;

/// Asks the reader for an archive; none: they chose none.
pub type ArchivePicker = Box<dyn Fn() -> BoxFuture<'static, Option<PickedArchive>>>;

/// Downloads a file by its name and the parts of its bytes; or says why not.
pub type ArchiveSaver =
    Arc<dyn Fn(String, Vec<Part>) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// What a page gives its window to work with studies.
pub struct PageStudies {
    /// Asks for an archive to open.
    pub pick_archive: ArchivePicker,
    /// Reads the folder chosen by its address, which a [`super::FolderPicker`] gave.
    pub folder: Box<dyn Fn(PathBuf) -> Arc<dyn Shelf>>,
    /// Downloads an archive.
    pub save_archive: ArchiveSaver,
    /// Where drafts are kept; none: nowhere.
    pub drafts: Option<std::rc::Rc<dyn Drafts>>,
    /// A time (ms since 1970-01-01 UTC) as the reader writes it.
    pub when: fn(f64) -> String,
}

/// The same with what is under way.
pub(super) struct PagePart {
    gives: PageStudies,
    keeper: Option<Keeper>,
    /// Where the buttons of the draft are, while one is offered: Restore and Discard.
    draft_at: Option<[egui::Rect; 2]>,
}

impl PagePart {
    pub(super) fn settled(&self) -> bool {
        self.keeper.as_ref().is_none_or(Keeper::settled)
    }
}

/// The studies of a folder or an archive, of which one is to be chosen.
#[derive(Clone)]
pub(super) struct Several {
    /// What the folder or the archive is called.
    pub(super) name: String,
    pub(super) shelf: Arc<dyn Shelf>,
    pub(super) studies: Vec<String>,
}

/// The last name of `path`, of an archive without its ending.
pub(super) fn shelf_name(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let short = name
        .len()
        .checked_sub(4)
        .and_then(|n| name.split_at_checked(n));
    match short {
        Some((start, end)) if !start.is_empty() && end.eq_ignore_ascii_case(".zip") => start.into(),
        _ => name.into(),
    }
}

/// The study at `path` of the folder or archive `name`, or which there are.
async fn of_shelf(
    name: String,
    shelf: Arc<dyn Shelf>,
    study: Option<String>,
) -> Result<Got, String> {
    let study = match study {
        Some(study) => study,
        None => {
            let mut studies = candidates(shelf.as_ref()).await?;
            if studies.len() > 1 {
                return Ok(Got::Several(Several {
                    name,
                    shelf,
                    studies,
                }));
            }
            studies.pop().unwrap_or_default()
        }
    };
    let (doc, files) = gather(shelf.as_ref(), &study).await?;
    let place = Place::Memory {
        name: study_name(&Path::new(&name).join(&study)),
        files,
        address: None,
    };
    Ok(Got::Study(Box::new(doc), place))
}

/// The study at `address`.
async fn of_address(address: String) -> Result<Got, String> {
    let (web, study) = Web::new(&address)?;
    let (doc, files) = gather(&web, &study).await?;
    let place = Place::Memory {
        name: name_at(&address),
        files,
        address: Some(address),
    };
    Ok(Got::Study(Box::new(doc), place))
}

/// What the study at `address` is called.
pub(super) fn name_at(address: &str) -> String {
    let url = crate::Url::parse(address).ok();
    let path = url.map(|mut url| {
        url.set_query(None);
        url.set_fragment(None);
        let host = url.origin().ascii_serialization();
        let mut root = url.clone();
        root.set_path("/");
        let path = crate::builder::below(&root, &url).unwrap_or_default();
        Path::new(host.rsplit('/').next().unwrap_or_default()).join(path)
    });
    path.map_or_else(|| address.into(), |path| study_name(&path))
}

/// Whether `address` is typed as that of a study.
pub(super) fn is_study_address(address: &str) -> bool {
    let url = crate::Url::parse(address).ok();
    url.is_some_and(|url| matches!(url.scheme(), "http" | "https") && url.path().ends_with(".json"))
}

/// Reads what is at `from`, which is no file of a disk.
pub(super) async fn read(from: Where) -> Result<Got, String> {
    match from {
        Where::File(path) => Err(format!("{} is on no disk.", path.display())),
        Where::Address(address) => of_address(address).await,
        Where::Archive { name, bytes } => {
            let shelf = Zipped::open(bytes).await?;
            of_shelf(name, Arc::new(shelf), None).await
        }
        Where::Shelf { name, shelf, study } => of_shelf(name, shelf, study).await,
        Where::Demo(asked) => {
            let read = crate::builder::demos::read(&asked).await;
            read.map(|read| Got::Demo(Box::new(read)))
        }
    }
}

impl StudioApp {
    /// The window of a page, which works with studies by what `gives`.
    pub fn with_page_studies(mut self, gives: PageStudies) -> StudioApp {
        let ctx = self.base.ctx.clone();
        let keeper = gives.drafts.clone().map(|drafts| Keeper::new(drafts, ctx));
        self.page = Some(PagePart {
            gives,
            keeper,
            draft_at: None,
        });
        self
    }

    /// Whether the window is one of a page.
    pub(super) fn in_page(&self) -> bool {
        self.page.is_some()
    }

    /// Whether the window can open the model editor: one of a machine, which can start its service.
    pub(super) fn has_model_editor(&self) -> bool {
        cfg!(not(target_arch = "wasm32")) && !self.in_page()
    }

    /// Opens the study at the http address `address`, once the one open is saved or given up.
    pub fn open_study_at(&mut self, address: &str) {
        match Web::new(address) {
            Ok(_) => self.leave(Next::Open(Where::Address(address.to_owned()))),
            Err(why) => {
                let ctx = self.base.ctx.clone();
                self.study_failed(&ctx, "The study could not be opened", why);
            }
        }
    }

    /// Asks for an archive to open.
    pub(super) fn pick_archive(&mut self) {
        let Some(page) = &self.page else {
            return;
        };
        // (a browser may not tell that its dialog was closed: a question may stay without an answer)
        let asked = (page.gives.pick_archive)();
        let ctx = self.base.ctx.clone();
        self.build.archives_picked.spawn_waking(&ctx, asked);
    }

    /// Opens the study in the folder chosen at `path`.
    pub(super) fn open_study_folder(&mut self, path: PathBuf) {
        let Some(page) = &self.page else {
            return;
        };
        let name = shelf_name(&path.to_string_lossy());
        let shelf = (page.gives.folder)(path);
        self.leave(Next::Open(Where::Shelf {
            name,
            shelf,
            study: None,
        }));
    }

    /// Takes the archives that were chosen.
    pub(super) fn follow_archives(&mut self, ctx: &egui::Context) {
        for picked in self.build.archives_picked.take().into_iter().flatten() {
            match picked {
                Ok((name, bytes)) => {
                    let (name, bytes) = (shelf_name(&name), bytes.into());
                    self.leave(Next::Open(Where::Archive { name, bytes }));
                }
                Err(why) => self.study_failed(ctx, "The study could not be opened", why),
            }
        }
    }

    // --- saving ---------------------------------------------------------------------------------

    /// Downloads the study as an archive, whether it is changed or not.
    pub(super) fn save_archive(&mut self) {
        let (Some(builder), Some(page)) = (&mut self.builder, &self.page) else {
            return;
        };
        let ctx = self.base.ctx.clone();
        let job = match builder.archive_job() {
            Ok(job) => job,
            Err(why) => return self.not_saved(&ctx, &why),
        };
        let save = page.gives.save_archive.clone();
        self.build.archives.spawn_waking(&ctx, async move {
            let done = match job.pack().await {
                Ok(parts) => save(job.name.clone(), parts).await,
                Err(why) => Err(why),
            };
            (job, done)
        });
    }

    pub(super) fn take_archive(
        &mut self,
        ctx: &egui::Context,
        job: ArchiveJob,
        done: Result<(), String>,
    ) {
        match done {
            Ok(()) => {
                let of = self.builder.as_mut();
                if let Some(builder) = of.filter(|b| b.document() == job.of.0) {
                    builder.archived(job);
                    self.after_save();
                }
            }
            Err(why) => self.not_saved(ctx, &crate::builder::files::with_stop(&why)),
        }
    }

    // --- choosing one of several ----------------------------------------------------------------

    /// Asks which of the studies in a folder or an archive is opened.
    pub(super) fn ask_which(&mut self, ctx: &egui::Context) {
        let Some(several) = &self.build.several else {
            return;
        };
        let t = theme(ctx);
        let (mut chosen, mut closes) = (None, false);
        let screen = ctx.content_rect().size();
        let shown = dialog(ctx, egui::Id::unique("which-study")).show(ctx, |ui| {
            ui.set_width(400.0f32.min(screen.x - 64.0));
            ui.label(text("Which study?", weight::SEMIBOLD).size(t.text.title));
            ui.add_space(6.0);
            let said = format!("{} holds {} studies.", several.name, several.studies.len());
            ui.add(Label::new(RichText::new(said).color(t.palette.muted)).wrap());
            ui.add_space(10.0);
            let height = (screen.y - 240.0).clamp(80.0, 400.0);
            ScrollArea::vertical().max_height(height).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for study in &several.studies {
                    let size = egui::vec2(ui.available_width(), t.sizes.control_large);
                    let row = egui::Button::new(study.as_str()).min_size(size).truncate();
                    if ui.add(row).on_hover_text(study).clicked() {
                        chosen = Some(study.clone());
                    }
                }
            });
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                closes = secondary_button(ui, "Cancel", 72.0).clicked();
            });
        });
        closes |= shown.should_close();
        if chosen.is_none() && !closes {
            return;
        }
        let Some(Several { name, shelf, .. }) = self.build.several.take() else {
            return;
        };
        match chosen {
            Some(study) => {
                let next = Next::Open(Where::Shelf {
                    name,
                    shelf,
                    study: Some(study),
                });
                // (what was given up for the archive was asked about before it was read)
                match self.given_up() {
                    true => self.go(next),
                    false => self.leave(next),
                }
            }
            // (the study that was given up for it stays)
            None => self.build.give_nothing_up(),
        }
        ctx.request_repaint();
    }

    // --- the draft ------------------------------------------------------------------------------

    /// Keeps the draft of the study open where it is due.
    pub(super) fn follow_draft(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.keep_draft_at(ctx, now, false);
    }

    /// Keeps what is not saved now: the page is hidden, and may not come back.
    pub fn keep_draft(&mut self) {
        let ctx = self.base.ctx.clone();
        let now = ctx.input(|i| i.time);
        self.keep_draft_at(&ctx, now, true);
    }

    /// The page is left: what is not kept yet is written down at once. False: it could not, and
    /// leaving now loses it.
    pub fn leave_page(&mut self) -> bool {
        let keeper = self.page.as_mut().and_then(|page| page.keeper.as_mut());
        keeper.is_none_or(|keeper| keeper.leave(self.builder.as_ref()))
    }

    fn keep_draft_at(&mut self, ctx: &egui::Context, now: f64, at_once: bool) {
        let keeper = self.page.as_mut().and_then(|page| page.keeper.as_mut());
        let Some(keeper) = keeper else {
            return;
        };
        for said in keeper.follow(ctx, self.builder.as_ref(), now, at_once) {
            self.note(ctx, ToastKind::Warning, said);
        }
    }

    /// The study `document` is the draft `id`, restored.
    pub(super) fn draft_restored(&mut self, id: u64) {
        let document = self.builder.as_ref().map(Builder::document);
        let keeper = self.page.as_mut().and_then(|page| page.keeper.as_mut());
        if let (Some(keeper), Some(document)) = (keeper, document) {
            keeper.restored(&self.base.ctx, document, id);
        }
    }

    /// Offers the draft of a study that was not saved before the page was opened, over the window.
    pub(super) fn draft_bar(&mut self, ui: &mut Ui) {
        let Some(page) = &mut self.page else {
            return;
        };
        page.draft_at = None;
        let Some(draft) = page.keeper.as_ref().and_then(|k| k.offered.as_ref()) else {
            return;
        };
        let p = theme_in(ui).palette;
        // (the button stands whole in a narrow page)
        let mut name: String = draft.name.chars().take(MOST_NAME).collect();
        if name.len() < draft.name.len() {
            name.push('…');
        }
        let label = format!(
            "Restore the study {name} of {}",
            (page.gives.when)(draft.at_ms)
        );
        let (mut restores, mut discards) = (false, false);
        let frame = Frame::new()
            .fill(p.panel)
            .inner_margin(Margin::symmetric(12, 6));
        Panel::top("draft").frame(frame).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                let restore = primary_button(ui, &label);
                let discard = secondary_button(ui, "Discard", 72.0);
                (restores, discards) = (restore.clicked(), discard.clicked());
                page.draft_at = Some([restore.rect, discard.rect]);
                let said = "It was not saved when this page was left.";
                let said = RichText::new(said).color(p.muted);
                // (on a line of its own where it does not fit beside them)
                ui.add(egui::Label::new(said).extend());
            });
        });
        let draft = restores.then(|| draft.clone());
        if let Some(draft) = draft {
            self.leave(Next::Restore(Box::new(draft)));
        } else if discards && let Some(keeper) = &mut page.keeper {
            keeper.discard(ui.ctx());
        }
    }

    /// Opens `draft`, or says why not.
    pub(super) fn restore(&mut self, draft: crate::builder::draft::Draft) {
        let id = draft.id;
        match draft.open() {
            Ok((doc, place, demo)) => {
                match demo {
                    Some(demo) => self.show_study_of(doc, place, demo),
                    None => self.show_study(doc, place),
                }
                if let Some(builder) = &mut self.builder {
                    builder.mesh_from_draft();
                }
                self.draft_restored(id);
            }
            Err(why) => {
                let ctx = self.base.ctx.clone();
                self.study_failed(&ctx, "The study could not be opened", why);
            }
        }
    }

    /// A new study, where this window keeps one.
    pub(super) fn new_study(&self) -> (StudyDoc, Place) {
        let place = match self.in_page() {
            true => Place::new_in_memory(),
            false => Place::New,
        };
        (StudyDoc::blank(), place)
    }

    /// What the window shows of studies, for a page's tests.
    pub(super) fn study_report(&self) -> serde_json::Value {
        let zoom = self.base.ctx.zoom_factor();
        let css = |r: egui::Rect| [r.min.x, r.min.y, r.max.x, r.max.y].map(|v| v * zoom);
        let study = self.builder.as_ref().map(|b| {
            let files = match &b.place {
                Place::Memory { files, .. } => files.paths(),
                _ => Vec::new(),
            };
            let value = |part| b.doc.value(part).clone();
            serde_json::json!({
                "name": b.name(),
                "unsaved": b.unsaved(),
                "errors": b.errors(),
                "study": value(voxstrata_doc::command::Part::Study),
                "scene": value(voxstrata_doc::command::Part::Scene),
                "demo": b.demo_link().map(|(demo, _, holds)| serde_json::json!({
                    "id": demo.id(), "linked": holds, "fields_at": b.demo_fields_at(&css),
                })),
                "files": files,
                "panels": [b.outline_shown, b.form_shown, b.messages_shown],
                // a field asked for that the form has not shown yet
                "reveals": b.reveals(),
            })
        });
        let seen = self.scene_seen();
        serde_json::json!({
            "open": study,
            "building": self.building(),
            "opening": self.study_opening_words(),
            "failed": self.build.failed(),
            "choose": self.build.several.as_ref().map(|s| &s.studies),
            "saving": self.saving(),
            "checked_by_worker": self.build.checked_by_worker(),
            "scene": seen.map(|s| serde_json::json!({
                "rect": css(s.rect), "layers": s.layers.len(), "stale": s.stale,
            })),
            "run": self.page_run_report(&css),
            "draft_at": self.page.as_ref().and_then(|p| p.draft_at).map(|at| at.map(css)),
        })
    }

    // --- the link -------------------------------------------------------------------------------

    /// The demo as the window's link names it; none where none is open or on its way.
    pub(super) fn demo_run(&self) -> Option<BrowserRun> {
        let asked = match self.study_opening() {
            Some(Where::Demo(asked)) => Some(asked),
            Some(_) => return None,
            None => self.build.asked_demo.as_ref(),
        };
        let (demo, lobule) = match asked {
            // (a slab has the duration alone)
            Some(asked) if asked.demo.is_slab() => (asked.demo, asked.run.lobule.of_slab()),
            Some(asked) => (asked.demo, asked.run.lobule.clone()),
            None => {
                let (demo, lobule, _) = self.builder.as_ref()?.demo_link()?;
                (demo, lobule)
            }
        };
        Some(BrowserRun {
            scene: Some(demo.id().to_owned()),
            workers: self.running.page.as_ref().and_then(|page| page.workers()),
            lobule,
            ..BrowserRun::default()
        })
    }

    /// Opens the demo a link names in `run`, or gives the one that is open its inputs. `of` is whose
    /// they are.
    pub(super) fn take_demo(&mut self, run: &BrowserRun, of: &str) {
        let page = self.running.page.as_mut();
        let Some(page) = page.filter(|page| page.demos().is_some()) else {
            return;
        };
        let Some(scene) = &run.scene else {
            return;
        };
        let demo = Demo::of(scene).unwrap_or(Demo::Lobule2d);
        let open = self.builder.as_mut();
        if let Some(builder) = open.filter(|b| b.demo_link().is_some_and(|(of, ..)| of == demo)) {
            return builder.take_inputs(run.lobule.clone());
        }
        page.take_workers(run.workers);
        if Demo::of(scene).is_none() {
            let ctx = self.base.ctx.clone();
            let said = format!(
                "{of} scene={scene} is not lobule2d, slab3d, slab3d150 or hcc, so the 2D lobule is \
                 shown."
            );
            self.note(&ctx, ToastKind::Warning, said);
        }
        self.open_demo(demo, run.lobule.clone(), run.lobule.clone());
    }

    /// The study as the window's link names it; none where no link can.
    pub(super) fn builder_link(&self) -> Option<String> {
        if let Some(from) = self.study_opening() {
            return from.link();
        }
        match self.builder.as_ref().map(|b| &b.place) {
            Some(Place::Disk(path)) => Some(path.display().to_string()),
            Some(Place::Memory { address, .. }) => address.clone(),
            Some(Place::New) => None,
            None => self.build.asked.clone(),
        }
    }

    /// Opens the study `builder` of a link, and starts nothing; one that this window cannot open is
    /// said and left out.
    pub(super) fn take_builder(&mut self, builder: &str, of: &str) {
        if self.builder_link().as_deref() == Some(builder) {
            return;
        }
        let ctx = self.base.ctx.clone();
        let web = builder.contains("://");
        let left_out = match (self.in_page(), web) {
            (true, _) => match Web::new(builder) {
                Ok(_) => return self.open_study_at(builder),
                Err(why) => why,
            },
            #[cfg(not(target_arch = "wasm32"))]
            (false, false) => {
                let path = std::path::absolute(builder).unwrap_or_else(|_| builder.into());
                return self.open_study(path);
            }
            _ => "Only Studio's page in a browser opens a study by its address. Download it, and \
                  open its file here."
                .into(),
        };
        let said = format!("{of} builder is left out. {left_out}");
        self.note(&ctx, ToastKind::Warning, said);
    }

    /// What Copy link says of the study open, where its link does not hold all of it.
    pub(super) fn study_said(&self) -> Option<&'static str> {
        let builder = self.builder.as_ref()?;
        if let Some((.., holds)) = builder.demo_link() {
            if self.view_document().source.is_some() {
                return Some("The demo is not in it: the link of a store opens the store alone.");
            }
            let more = "Not every change made to the study is in it: save it, and hand on the ZIP \
                        archive.";
            return (!holds).then_some(more);
        }
        match &builder.place {
            Place::New => Some("The study is not in it: it is not saved yet."),
            Place::Memory { address: None, .. } => {
                Some("The study is not in it: save it, and hand on the ZIP archive.")
            }
            Place::Memory { .. } if builder.differs() => {
                Some("It opens the study at its address, without the changes made here.")
            }
            Place::Disk(_) if builder.unsaved() => {
                Some("It opens the study as it was saved, without the changes since.")
            }
            _ => None,
        }
    }
}
