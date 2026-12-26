//! Studies run in the page's own engine: whether the page runs the study, from the click on Run to
//! the start, and the store of the run in the views.
//!
//! The run gets the study's values and files from what the page holds. Nothing is read again, and
//! nothing is sent anywhere. What the browser does not run is refused before its worker is started,
//! with every reason at its field; so is what is larger than a page keeps, where that is known by
//! then. A run that told its plan goes on once the store of the one before is out of the way, and
//! only while its study is open.

use std::sync::Arc;

use egui::{Context, ScrollArea, Ui, WidgetInfo};
use serde_json::json;
use voxstrata_compute::run::browser::{self, browser_refusal, keep_refusal};
use voxstrata_compute::run::{
    BrowserOptions, RunEnd, RunFile, RunRequest, RunState, Runner, TargetOptions,
};
use voxstrata_doc::builder::Role;
use voxstrata_doc::builder::check::Message;
use voxstrata_doc::command::Part;
use voxstrata_doc::hcc::ENGINE_MIB;
use voxstrata_ui::widgets::form::line_under;
use voxstrata_ui::widgets::{ToastKind, section};
use voxstrata_ui::{icons, theme_in};

use super::StudioApp;
use super::build::Ask;
use super::link::PageLink;
use super::page_studies::{ArchivePicker, PickedArchive};
use super::server_runs::{ServerPart, target_row};
use crate::builder::checks::CheckId;
use crate::builder::files::with_stop;
use crate::builder::gather::Shelf;
use crate::builder::run::{BuilderRun, Phase, RunOf, Target, live_lines, pick, show_failure};
use crate::builder::supplied::SupplyState;
use crate::builder::{Builder, Place, archive_name, named};
use crate::dataset::Dataset;
use crate::live_voxels;
use crate::reads::Reads;

/// Makes what runs studies in the page; it is given the window it wakes.
pub type MakePageRunner = Box<dyn FnOnce(Context) -> Box<dyn Runner>>;

/// What a page gives its window to run studies.
pub struct PageRuns {
    /// Makes the runner.
    pub make: MakePageRunner,
    /// The hardware threads of the machine.
    pub threads: u32,
    /// The most bytes of output times that are kept of a run.
    pub keep_bytes: u64,
    /// Asks for the `mesh.json` of a scene.
    pub pick_mesh: ArchivePicker,
    /// The folder of the demos' studies and scenes, voxstrata's live inputs; none: the page has no
    /// demos.
    pub demos: Option<Arc<dyn Shelf>>,
}

/// Why Run is off.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Off {
    /// The reason, and what to do.
    pub(super) why: String,
    /// Whether it goes by itself in a moment: a click waits for that.
    pub(super) waits: bool,
}

impl Off {
    pub(super) fn now(why: impl Into<String>) -> Off {
        let why = why.into();
        Off { why, waits: false }
    }

    pub(super) fn soon(why: &str) -> Off {
        let why = why.to_owned();
        Off { why, waits: true }
    }
}

/// Why the study of `builder` runs nowhere now, while a run `goes` or none; none: it may.
pub(super) fn study_off(builder: &Builder, goes: bool) -> Option<Off> {
    if builder.doc.read_only() {
        let unknown = builder.doc.unknown();
        return Some(Off::now(format!(
            "This version of Studio does not know {}, and does not run what it cannot check. Open \
             the study with a newer version, or take {} out in a text editor.",
            named(&builder.doc, unknown),
            if unknown.len() == 1 { "it" } else { "them" }
        )));
    }
    if goes {
        return Some(Off::now("A run is going. Stop it first."));
    }
    if builder.current().is_none() {
        return Some(Off::soon("The study is being checked."));
    }
    builder.first_error().map(Off::now)
}

/// How often the store of a run is opened that does not open.
const MOST_OPENS: u32 = 5;

/// The store of a run on its way into the views.
#[derive(Default)]
struct Opens {
    reads: Reads<(u32, Result<Dataset, String>)>,
    /// The run whose store was asked for last.
    asked: Option<u32>,
    /// How often that of this run did not open, and the times written as it was asked for last.
    failed: Option<(u32, u32)>,
    written: u32,
    /// The run whose store the page holds for the views.
    held: Option<u32>,
}

impl Drop for Opens {
    fn drop(&mut self) {
        for run in self.held.into_iter().chain(self.asked) {
            live_voxels::release(run);
        }
    }
}

/// The runs of a page.
pub(super) struct PagePart {
    run: BuilderRun,
    threads: u32,
    keep_bytes: u64,
    pick_mesh: ArchivePicker,
    /// The cores and the memory (MiB) that were chosen, where they were.
    cores: Option<u32>,
    /// The most cores that can be chosen: the machine's, or those a link asked for.
    most_cores: u32,
    demos: Option<Arc<dyn Shelf>>,
    memory: Option<u32>,
    /// Why the browser does not run the study of this check, with its mesh or without.
    judged: Option<((CheckId, bool), Vec<Message>)>,
    off: Option<Off>,
    /// The document Run was asked for.
    wish: Option<u64>,
    /// The files chosen as a mesh, and the document each is for.
    picked: Reads<(u64, Option<PickedArchive>)>,
    opens: Opens,
    /// Why the result was not saved the last time.
    not_saved: Option<String>,
    /// The height of what the panel says, points.
    height: f32,
    /// How often the run was seen to have written more, at the last look at the store.
    seen: u32,
    /// Where the button is that asks for a mesh.json, while it is shown.
    supply_at: Option<egui::Rect>,
    /// Where the button is that saves the result, while it is shown.
    download_at: Option<egui::Rect>,
}

impl PagePart {
    fn new(ctx: &Context, gives: PageRuns) -> PagePart {
        PagePart {
            run: BuilderRun::new(Target::Browser, (gives.make)(ctx.clone())),
            threads: gives.threads.max(1),
            keep_bytes: gives.keep_bytes,
            pick_mesh: gives.pick_mesh,
            cores: None,
            most_cores: gives.threads.max(1),
            demos: gives.demos,
            memory: None,
            judged: None,
            off: None,
            wish: None,
            picked: Reads::default(),
            opens: Opens::default(),
            not_saved: None,
            height: 0.0,
            seen: 0,
            supply_at: None,
            download_at: None,
        }
    }

    pub(super) fn run(&self) -> &BuilderRun {
        &self.run
    }

    pub(super) fn settled(&self) -> bool {
        self.wish.is_none() && self.picked.in_flight() == 0 && self.opens.reads.in_flight() == 0
    }

    pub(super) fn idle(&self) -> bool {
        self.run.state == Phase::Idle
    }

    pub(super) fn height(&self) -> f32 {
        self.height
    }

    pub(super) fn state(&self) -> Result<(), String> {
        if self.wish.is_some() {
            return Err("The study runs in a moment: it is checked first.".into());
        }
        self.off.as_ref().map_or(Ok(()), |off| Err(off.why.clone()))
    }

    pub(super) fn stop(&mut self) {
        self.run.stop(None);
    }

    pub(super) fn drop_wish(&mut self) -> bool {
        self.wish.take().is_some()
    }

    /// Why a run is on one core here.
    fn alone(&self) -> Option<&str> {
        let isolation = self.run.isolation.as_ref()?;
        isolation.why.as_deref().filter(|_| !isolation.isolated)
    }

    fn cores(&self) -> u32 {
        match self.alone() {
            Some(_) => 1,
            None => self.cores.unwrap_or(self.threads).min(self.most_cores),
        }
    }

    /// The folder of the demos; none: the page has none.
    pub(super) fn demos(&self) -> Option<&Arc<dyn Shelf>> {
        self.demos.as_ref()
    }

    /// The kernel workers of a run, one less than its cores, as a link names them; none where
    /// nothing was chosen: it is on all the machine has. (Those a link named stay, also where they
    /// are all this machine has: another machine has more.)
    pub(super) fn workers(&self) -> Option<u32> {
        self.cores.map(|cores| cores.saturating_sub(1))
    }

    /// Takes the workers a link asks for, more than the machine has threads too; none: all it has.
    pub(super) fn take_workers(&mut self, workers: Option<u32>) {
        self.cores = workers.map(|workers| workers.saturating_add(1));
        self.most_cores = self.threads.max(self.cores.unwrap_or(1));
    }

    /// Looks at the study as it is now, where that is not done yet.
    fn judge(&mut self, builder: &Builder) {
        let Some(checked) = builder.current() else {
            return;
        };
        let has_mesh = builder.mesh_json().is_some();
        let of = (builder.check_id(), has_mesh);
        if self.judged.as_ref().is_some_and(|judged| judged.0 == of) {
            return;
        }
        let [study, scene] = [Part::Study, Part::Scene].map(|part| builder.doc.value(part));
        let mut refused = browser_refusal(study, scene, checked, &builder.facts, has_mesh);
        refused.extend(keep_refusal(study, scene, self.keep_bytes));
        self.judged = Some((of, refused));
    }

    /// Why the browser does not run the study, as far as that is known now.
    fn refused(&self) -> &[Message] {
        self.judged.as_ref().map_or(&[], |(_, refused)| refused)
    }

    fn off_now(&self, builder: &Builder) -> Option<Off> {
        if let Some(off) = study_off(builder, self.run.goes()) {
            return Some(off);
        }
        let of = (builder.check_id(), builder.mesh_json().is_some());
        if self.judged.as_ref().is_none_or(|judged| judged.0 != of) {
            return Some(Off::soon("The study is being checked."));
        }
        let refused = self.refused();
        let first = &refused.first()?.text;
        Some(Off::now(match refused.len() {
            1 => first.clone(),
            n => format!("{first} The panel of the run lists all {n} reasons."),
        }))
    }

    /// Draws the panel of the run; what its button asks.
    pub(super) fn panel(
        &mut self,
        ui: &mut Ui,
        builder: &mut Builder,
        server: &mut ServerPart,
    ) -> Option<Ask> {
        let mut stops = false;
        self.supply_at = None;
        self.download_at = None;
        // (every reason is there to be read, however low the window is)
        let shown = ScrollArea::vertical().id_salt("page-run").show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            if builder.needs_mesh_json() {
                self.mesh_ui(ui, builder);
                ui.add_space(8.0);
            }
            section(ui, "Run");
            ui.add_space(2.0);
            let goes = self.run.goes();
            target_row(ui, self.run.target, server, goes || self.wish.is_some());
            ui.add_enabled_ui(!goes, |ui| self.options_ui(ui));
            if !goes {
                self.refused_ui(ui, builder);
            }
            stops = self.run.show(ui, builder);
            self.download_ui(ui);
        });
        let fill = theme_in(ui).palette.panel;
        voxstrata_ui::widgets::scroll_fades(ui, &shown, fill);
        let height = shown.content_size.y;
        if (self.height - height).abs() > 0.5 {
            self.height = height;
            ui.ctx().request_repaint();
        }
        stops.then_some(Ask::Stop)
    }

    fn options_ui(&mut self, ui: &mut Ui) {
        let p = theme_in(ui).palette;
        let cores = self.cores();
        if let Some(why) = self.alone() {
            let why = format!("1 core: {why}");
            line_under(ui, (icons::INFO, p.muted), &why, p.muted);
        } else if self.most_cores > 1 {
            let names: Vec<String> = (1..=self.most_cores).map(|n| n.to_string()).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            if let Some(picked) = pick(ui, "Cores", cores as usize - 1, &names) {
                // (all the machine has is no choice: the link says nothing of it)
                let picked = picked as u32 + 1;
                self.cores = (picked != self.threads).then_some(picked);
            }
        }
        let names = ENGINE_MIB.map(|mib| match mib {
            1024.. => format!("{} GiB", mib / 1024),
            mib => format!("{mib} MiB"),
        });
        let mut all = vec!["Automatic"];
        all.extend(names.iter().map(String::as_str));
        let of_size = |mib: u32| ENGINE_MIB.iter().position(|of| *of == mib);
        let chosen = self.memory.and_then(of_size).map_or(0, |at| at + 1);
        if let Some(picked) = pick(ui, "Memory", chosen, &all) {
            self.memory = picked.checked_sub(1).map(|at| ENGINE_MIB[at]);
        }
    }

    /// Every reason why the browser does not run the study; one leads to its field.
    fn refused_ui(&self, ui: &mut Ui, builder: &mut Builder) {
        let mut chosen = None;
        for message in self.refused() {
            let at = show_failure(ui, builder, &message.text, Some(&message.at));
            chosen = chosen.or(at);
        }
        if let Some(at) = chosen {
            builder.go_to(at);
        }
    }

    /// The mesh of a scene that is meshed elsewhere: which there is, and the button that asks for it.
    fn mesh_ui(&mut self, ui: &mut Ui, builder: &Builder) {
        let p = theme_in(ui).palette;
        section(ui, "Mesh");
        ui.add_space(2.0);
        let state = builder.supply_state();
        let (icon, color, word) = match &state {
            SupplyState::None => (icons::CIRCLE_DASHED, p.muted, "Not supplied yet".to_owned()),
            SupplyState::Reading => (
                icons::CIRCLE_NOTCH,
                p.accent,
                "Reading the mesh\u{2026}".to_owned(),
            ),
            SupplyState::Here(name, _) => (icons::CHECK_CIRCLE, p.success, name.clone()),
            SupplyState::Old => (icons::WARNING, p.warning, "Out of date".to_owned()),
        };
        line_under(ui, (icon, color), &word, p.text);
        match &state {
            SupplyState::Here(_, what) => {
                line_under(ui, (icons::INFO, p.muted), what, p.muted);
            }
            SupplyState::Old => {
                let why = "It was supplied for the scene as it was.";
                line_under(ui, (icons::INFO, p.muted), why, p.muted);
            }
            _ => {}
        }
        if let Some(why) = builder.supply_refused() {
            line_under(ui, (icons::WARNING_CIRCLE, p.error), why, p.text);
        }
        let on = state != SupplyState::Reading;
        let label = match state {
            SupplyState::Here(..) => "Supply another mesh.json",
            _ => "Supply its mesh.json",
        };
        let button = ui.add_enabled(on, egui::Button::new(label));
        let button = button.on_hover_text(
            "Choose the mesh.json that voxstrata mesh wrote for this scene. It stays in this page.",
        );
        self.supply_at = Some(button.rect);
        if button.clicked() {
            // (asked at once: the browser wants the reader's click)
            let (asked, of) = ((self.pick_mesh)(), builder.document());
            self.picked.spawn_waking(ui.ctx(), async move {
                let picked = asked.await;
                (of, picked)
            });
        }
    }

    /// The button that saves the result of the run, which nothing else keeps.
    fn download_ui(&mut self, ui: &mut Ui) {
        if self.run.goes() || self.run.store.is_none() {
            return;
        }
        let Some(live) = &self.run.live else {
            return;
        };
        ui.add_space(4.0);
        let label = format!("{}  Download the result", icons::DOWNLOAD_SIMPLE);
        let button = ui.add(egui::Button::new(label));
        self.download_at = Some(button.rect);
        let what = "Save the result as a ZIP archive: it goes with this page";
        let button = button.on_hover_text(what);
        button.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Download the result"));
        if let Some(why) = &self.not_saved {
            let p = theme_in(ui).palette;
            let why = format!("The result was not saved. {}", with_stop(why));
            line_under(ui, (icons::WARNING_CIRCLE, p.error), &why, p.text);
        }
        if !button.clicked() {
            return;
        }
        let name = self.run.of.as_ref().map_or("study", |of| of.name.as_str());
        let name = archive_name(&format!("{name}-result"));
        let parts = live.archive();
        let saved = parts.and_then(|parts| self.run.runner.save(&name, &parts));
        self.not_saved = saved.err();
    }

    /// The study as it is now, as a run gets it: all of what the page holds.
    fn request(&self, builder: &Builder) -> Result<(RunRequest, RunOf), String> {
        let Place::Memory { files, .. } = &builder.place else {
            return Err("A page runs what it holds, and this study is on a disk.".to_owned());
        };
        let [mut study, scene] = [Part::Study, Part::Scene].map(|p| builder.doc.value(p).clone());
        study["scene"] = json!("scene.json");
        let mut sent = Vec::new();
        for (file, path) in files.named(&builder.doc) {
            let bytes = match file.role {
                Role::CellModel => files.get(&path.to_string_lossy()),
                Role::Mesh | Role::Polygons | Role::Vessels => builder.mesh_json(),
                _ => None,
            };
            let bytes = bytes.cloned().ok_or_else(|| {
                let path = path.display();
                format!("The page does not hold {path}. Open the study again.")
            })?;
            let path = file.path;
            sent.push(RunFile { path, bytes });
        }
        let options = BrowserOptions {
            workers: self.cores() - 1,
            memory_pages: self
                .memory
                .map(|mib| mib.saturating_mul(16).min(browser::WASM32_PAGES)),
        };
        let request = RunRequest {
            name: builder.name(),
            study,
            scene,
            files: sent,
            options: TargetOptions::Browser(options),
        };
        let of = RunOf {
            document: builder.document(),
            revision: builder.doc.revision(),
            name: builder.name(),
        };
        Ok((request, of))
    }
}

/// How far a run is, in the word the tests of a page know it by.
pub(super) fn state_word(state: &Phase) -> &'static str {
    match state {
        Phase::Idle => "idle",
        Phase::Going(RunState::Starting) => "starting",
        Phase::Going(RunState::Meshing) => "meshing",
        Phase::Going(RunState::SettingUp) => "setting-up",
        Phase::Going(RunState::Running) => "running",
        Phase::Going(RunState::Stopping) => "stopping",
        Phase::Ended(RunEnd::Done { .. }) => "done",
        Phase::Ended(RunEnd::Stopped) => "stopped",
        Phase::Ended(RunEnd::Failed { .. }) => "failed",
        Phase::Ended(RunEnd::Broken(_)) => "broken",
    }
}

impl StudioApp {
    /// The window of a page, which runs its studies by what `gives`.
    pub fn with_page_runs(mut self, gives: PageRuns) -> StudioApp {
        self.running.page = Some(PagePart::new(&self.base.ctx, gives));
        self
    }

    /// Runs the study as it is now in the page, once it is checked.
    pub(super) fn ask_page_run(&mut self) {
        let (Some(builder), Some(page)) = (&mut self.builder, &mut self.running.page) else {
            return;
        };
        // (a table is put in order first: what is checked is what runs)
        builder.sort_points_left();
        page.wish = page.wish.or(Some(builder.document()));
        self.base.ctx.request_repaint();
    }

    /// Follows the run of the page and a click on Run, whether the window is drawn or not.
    pub(super) fn follow_page_runs(&mut self, ctx: &Context) {
        let Some(page) = &mut self.running.page else {
            return;
        };
        let ended = page.run.follow();
        let goes = page.run.goes();
        if let Some(builder) = &mut self.builder {
            builder.hold_inputs(goes);
        }
        let document = self.builder.as_ref().map(Builder::document);
        // what was planned goes on, or its study is gone
        if page.run.live.as_ref().is_some_and(|live| live.waits) {
            let of = page.run.of.as_ref().map(|of| of.document);
            if of != document {
                page.run.stop(None);
            } else if page.opens.reads.in_flight() == 0 {
                page.run.proceed();
            }
        }
        for (of, picked) in page.picked.take() {
            let builder = self.builder.as_mut().filter(|b| b.document() == of);
            match (builder, picked) {
                (Some(builder), Some(Ok((name, bytes)))) => builder.supply_mesh(ctx, name, bytes),
                (Some(builder), Some(Err(why))) => builder.supply_failed(with_stop(&why)),
                _ => {}
            }
        }
        self.follow_page_store(ctx, ended);
        self.follow_page_wish(ctx);
        let (Some(page), Some(builder)) = (&mut self.running.page, &self.builder) else {
            return;
        };
        page.judge(builder);
        let off = page.off_now(builder);
        // (a check mostly takes a moment: the button does not blink with every key)
        if !off.as_ref().is_some_and(|off| off.waits) || builder.checking() {
            page.off = off;
        }
    }

    fn follow_page_wish(&mut self, ctx: &Context) {
        let (Some(page), Some(builder)) = (&mut self.running.page, &mut self.builder) else {
            return;
        };
        if page.wish.is_none() {
            return;
        }
        if page.wish != Some(builder.document()) {
            page.wish = None;
            return;
        }
        page.judge(builder);
        let request = match page.off_now(builder) {
            Some(off) if off.waits => return,
            Some(off) => Err(off.why),
            None => page.request(builder),
        };
        page.wish = None;
        match request {
            Ok((request, of)) => {
                let less = builder.demo_link().map(|(demo, ..)| demo.less());
                page.run.start_in_page(request, of, page.keep_bytes, less);
                (page.seen, page.not_saved) = (0, None);
                // (its panel is where it is stopped)
                builder.outline_shown = true;
                ctx.request_repaint();
            }
            Err(why) => {
                let why = format!("The study does not run. {why}");
                self.note(ctx, ToastKind::Error, why);
            }
        }
    }

    /// Shows the store of the run once it holds a time, and has it read again as it grows.
    fn follow_page_store(&mut self, ctx: &Context, ended: bool) {
        let Some(page) = &mut self.running.page else {
            return;
        };
        let now = page.run.live.as_ref().map(|live| live.number);
        let mut opened = None;
        for (number, dataset) in page.opens.reads.take() {
            match dataset {
                // (a later run took its place)
                _ if Some(number) != now => live_voxels::release(number),
                Ok(dataset) => opened = Some((number, dataset)),
                Err(why) => {
                    live_voxels::release(number);
                    // (the next time may tell what the first did not, and a read may fail once)
                    let before = page.opens.failed.filter(|(of, _)| *of == number);
                    let failed = before.map_or(0, |(_, times)| times) + 1;
                    page.opens.failed = Some((number, failed));
                    if failed < MOST_OPENS {
                        page.opens.asked = None;
                        continue;
                    }
                    let why = format!("The result could not be opened. {}", with_stop(&why));
                    self.note(ctx, ToastKind::Error, why);
                    return;
                }
            }
        }
        if let Some((number, mut dataset)) = opened {
            if let Some(name) = page.run.of.as_ref().map(|of| &of.name) {
                dataset.name.clone_from(name);
            }
            dataset.page_run = Some(number);
            let before = page.opens.held.replace(number);
            // (the same study's next result opens as the last one was looked at)
            let was = self.studio.as_ref().and_then(|s| s.dataset.page_run);
            let again = before.is_some() && was == before;
            let same = again.then(|| {
                let shown = self.studio.as_ref().map(|s| s.dataset.name.clone());
                (shown.as_ref() == Some(&dataset.name)).then(|| self.link_query())
            });
            let link = same.flatten().map(|query| PageLink::read(&query));
            // (the first is looked at as the page's link says)
            let link = link.or_else(|| self.link_view());
            self.open_dataset(dataset, None, link);
            if let Some(builder) = &mut self.builder {
                builder.show_views();
            }
            if let Some(before) = before.filter(|before| *before != number) {
                live_voxels::release(before);
            }
            if let Some(s) = &mut self.studio {
                // (more may have been written while it opened)
                s.refresh.ask();
            }
        }
        let Some(page) = &mut self.running.page else {
            return;
        };
        let Some(live) = &page.run.live else {
            return;
        };
        let is_shown = |s: &super::Studio| s.dataset.page_run == Some(live.number);
        if (live.written > page.seen || ended)
            && let Some(s) = self.studio.as_mut().filter(|s| is_shown(s))
        {
            page.seen = live.written;
            s.refresh.ask();
        }
        if live.written == 0 || page.opens.asked == Some(live.number) {
            return;
        }
        // one that did not open is opened again once it holds more, or holds all it will
        let has_failed = page.opens.failed.is_some_and(|(of, _)| of == live.number);
        if has_failed && live.written == page.opens.written && page.run.goes() {
            return;
        }
        page.opens.written = live.written;
        // from here the views may want it: an open that comes to nothing lets it go
        let (number, store, in_3d) = (live.number, live.store.clone(), live.in_3d);
        live_voxels::hold(number);
        page.opens.asked = Some(number);
        page.opens.reads.spawn_waking(ctx, async move {
            let opened = Dataset::open_live(store, number, String::new(), in_3d).await;
            (number, opened)
        });
    }

    /// The run of the page, for its tests.
    pub(super) fn page_run_report(
        &self,
        css: &dyn Fn(egui::Rect) -> [f32; 4],
    ) -> serde_json::Value {
        let Some(page) = &self.running.page else {
            return serde_json::Value::Null;
        };
        let run = &page.run;
        let state = state_word(&run.state);
        let live = run.live.as_ref();
        let why = match &run.state {
            Phase::Ended(RunEnd::Failed { message, .. }) => Some(message.clone()),
            Phase::Ended(RunEnd::Broken(broken)) => Some(format!("{broken:?}")),
            _ => None,
        };
        let at = match &run.state {
            Phase::Ended(RunEnd::Failed { at, .. }) => at.as_ref(),
            _ => None,
        };
        let refused = page.refused().iter();
        let in_bar = || {
            self.base
                .ctx
                .data(|d| d.get_temp(super::build::stop_place()))
        };
        json!({
            "state": state,
            "why": why,
            "at": at.map(|at| json!([at.part, at.pointer])),
            "off": page.state().err(),
            "server": self.running.server.report(css),
            "refused": refused.map(|m| json!([m.at.pointer, m.text])).collect::<Vec<_>>(),
            "written": live.map(|live| live.written),
            "times": live.map(|live| live.times.len()),
            "cores": live.and_then(|live| live.mode.as_ref()).map(|mode| mode.cores),
            "shown": self.studio.as_ref().and_then(|s| s.dataset.page_run),
            "supply_at": page.supply_at.map(css),
            "supply_refused": self.builder.as_ref().and_then(Builder::supply_refused),
            "download_at": page.download_at.map(css),
            "number": live.map(|live| live.number),
            // the lines under its state, and where its buttons are
            "alone": page.alone(),
            "lines": live.map(|live| {
                let lines = live_lines(live).into_iter();
                lines.map(|(_, line)| line).collect::<Vec<_>>()
            }),
            "run_at": self.base.ctx.data(|d| d.get_temp(super::build::run_place())).map(css),
            // (that of the panel, or of the bar of a narrow window)
            "stop_at": run.stop_at.or_else(in_bar).filter(|_| run.goes()).map(css),
        })
    }
}
