//! What the window opens: the store, the link or the server it was started with, an address typed
//! or a folder chosen; and what it shows where nothing opened, a form to open something with the
//! reason beside it.

use std::path::PathBuf;
use std::sync::mpsc;

use egui::{Frame, Panel, RichText, Ui};
use voxstrata_data::BoxFuture;
use voxstrata_ui::widgets::{Command, ToastKind};
use voxstrata_ui::{ThemeKind, icons, text, theme, weight};

use super::link::{self, PageLink};
use super::{Base, StudioApp, build, editor_pane, page_studies};
use crate::dataset::{Dataset, OpenError};
use crate::open_form::OpenAction;
use crate::server_view::{ServerView, server_to_ask};
use crate::stage::Link;

/// Asks the reader for a folder, starting at the one given; none: they chose none. (In a
/// browser the folder is named by its `folder:` address, `voxstrata_io::zarr3::folder`.)
pub type FolderPicker = Box<dyn Fn(Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>>>;

/// Saves a file by its name and its bytes where the reader's downloads go; or why not.
pub type FileSaver = Box<dyn Fn(&str, &[u8]) -> Result<(), String>>;

/// What a folder is chosen for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FolderFor {
    /// To open the store in it.
    Open,
    /// To save an export in it (`movie`: of every time).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Export {
        /// The movie, not the picture.
        movie: bool,
    },
    /// To save in it an input of the run the store keeps, its `inputs/<copy>`.
    Input(String),
    /// To save the study in it that was opened as the number `document`.
    Study {
        /// The number.
        document: u64,
    },
    /// To open the study in it, in a page.
    Shelf,
    /// To keep the runs in it.
    #[cfg(not(target_arch = "wasm32"))]
    Runs,
    /// To take a study archive in.
    #[cfg(not(target_arch = "wasm32"))]
    TakeIn,
    /// It is that of the vessels of the study `document`.
    #[cfg(not(target_arch = "wasm32"))]
    Vessels {
        /// The number.
        document: u64,
    },
}

/// The view a result of the model editor is to open in; a page opens none.
#[cfg(not(target_arch = "wasm32"))]
type OfEditor = Option<Box<PageLink>>;
#[cfg(target_arch = "wasm32")]
struct OfEditor;

/// A store that is no result of the model editor.
#[cfg(not(target_arch = "wasm32"))]
const NOT_OF_EDITOR: OfEditor = None;
#[cfg(target_arch = "wasm32")]
const NOT_OF_EDITOR: OfEditor = OfEditor;

/// A store on its way.
pub(super) struct Opening {
    /// Its address: a URL, or a directory.
    pub(super) address: String,
    /// Its path on the server it came from (none: not from a server's list).
    pub(super) path: Option<String>,
    /// Whether it is the store shown, made again since.
    pub(super) again: bool,
    /// The view it is to open in, where it is a result of the model editor.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) of_editor: OfEditor,
    /// The store, or why it did not open.
    pub(super) answer: mpsc::Receiver<Result<Dataset, OpenError>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl FolderFor {
    /// What the system's dialog says of it.
    fn title(&self) -> &'static str {
        match self {
            FolderFor::Open => "Choose the folder of a store",
            FolderFor::Shelf => "Choose the folder of a study",
            FolderFor::Export { .. } | FolderFor::Input(_) => "Choose a folder to save in",
            FolderFor::Study { .. } | FolderFor::TakeIn => "Choose a folder for the study",
            FolderFor::Runs => "Choose the folder of runs",
            FolderFor::Vessels { .. } => "Choose the folder of the vessels",
        }
    }
}

/// The system's own dialog.
#[cfg(not(target_arch = "wasm32"))]
fn system_folder(title: &str, start: Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
    if let Some(start) = start {
        dialog = dialog.set_directory(start);
    }
    let asked = dialog.pick_folder();
    Box::pin(async move { asked.await.map(|folder| folder.path().to_owned()) })
}

/// The system's own dialog, for whatever the folder is.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn system_picker() -> Option<FolderPicker> {
    Some(Box::new(|start| system_folder("Choose a folder", start)))
}

/// None until the page gives one ([`StudioApp::with_folder_picker`]).
#[cfg(target_arch = "wasm32")]
pub(super) fn system_picker() -> Option<FolderPicker> {
    None
}

impl StudioApp {
    /// The window of what `address` names: a link (`docs/url.md`), the address of a store or
    /// of a server (`#token=` its token, else `VOXSTRATA_TOKEN`), or a store's directory, on
    /// its variable `field` (none: its first); none: the form to open one. What does not open
    /// says why in the window, beside that form.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn launch(
        cc: &eframe::CreationContext<'_>,
        address: Option<&str>,
        field: Option<String>,
    ) -> Result<StudioApp, String> {
        use crate::server_view::{is_store_url, token_of};
        let Some(address) = address else {
            return StudioApp::start(cc, None);
        };
        let failed = |address: &str, why: String| StudioApp::start(cc, Some((address, &why)));
        // a link (its query, or the page's with it): what follows its `?` is the view; a
        // store's address keeps its own query
        if link::is_link(address) {
            let (_, token) = link::link_of(address);
            let token = token.or_else(|| std::env::var("VOXSTRATA_TOKEN").ok());
            let link = PageLink::read(link::link_of(address).0);
            let token = token.and_then(|t| link::credential_of_link(&link, &t));
            let store = match link.opens() {
                link::Opens::Store(store) => store,
                _ => String::new(),
            };
            return match StudioApp::open_link(cc, address) {
                Ok(app) => Ok(app),
                Err(why) => Ok(failed(&store, why)?.with_view(link, token)),
            };
        }
        if !(address.starts_with("http://") || address.starts_with("https://")) {
            let path = std::path::absolute(address).unwrap_or_else(|_| address.into());
            if build::is_study(&path) {
                let mut app = StudioApp::start(cc, None)?;
                app.open_study(path);
                return Ok(app);
            }
            return match Dataset::open(&path, field.as_deref()) {
                Ok(dataset) => StudioApp::new(cc, dataset),
                Err(why) => failed(address, why.to_string()),
            };
        }
        let mut url = match crate::Url::parse(address) {
            Ok(url) => url,
            Err(why) => return failed(address, format!("{address} is not an address: {why}")),
        };
        let token = token_of(&url).or_else(|| std::env::var("VOXSTRATA_TOKEN").ok());
        url.set_fragment(None);
        let token = token.and_then(|t| crate::server_view::credential_of(url.as_str(), &t));
        if !is_store_url(url.as_str()) {
            return StudioApp::server(cc, url, token);
        }
        let opened = Dataset::open_current(url.as_str(), token.clone(), field);
        match pollster::block_on(opened) {
            Ok(dataset) => StudioApp::new(cc, dataset),
            // its server asks for the token, then opens it
            Err(OpenError::Locked(_)) => {
                let link = PageLink::read(&format!("store={}", link::escaped(url.as_str())));
                Ok(StudioApp::server(cc, server_to_ask(&url), token.clone())?
                    .with_view(link, token))
            }
            Err(why) => failed(url.as_str(), why.to_string()),
        }
    }

    /// The window with no store: the form to open one, with the address asked for and why it did
    /// not open (`failed`; none: nothing was asked for).
    pub fn start(
        cc: &eframe::CreationContext<'_>,
        failed: Option<(&str, &str)>,
    ) -> Result<StudioApp, String> {
        let mut app = StudioApp::of(Base::new(cc)?, None, None);
        if let Some((address, why)) = failed {
            app.form.failed(Some(address), why);
        }
        Ok(app)
    }

    /// [`StudioApp::start`], the panels of the stores opened drawn in the render worker at the
    /// other end of `link`.
    pub fn start_with_link(
        cc: &eframe::CreationContext<'_>,
        failed: Option<(&str, &str)>,
        link: std::rc::Rc<dyn Link>,
    ) -> Result<StudioApp, String> {
        let mut app = StudioApp::start(cc, failed)?;
        app.base.link = Some(link);
        Ok(app)
    }

    /// Why what was asked for did not open (none: nothing failed).
    pub fn opening_failed(&self) -> Option<&str> {
        if let Some(why) = self.build.failed() {
            return Some(why);
        }
        match &self.server {
            Some(server) => server.form().reason(),
            None => self.form.reason(),
        }
    }

    /// The window, which asks for a folder (to open the store in it, to export into it) with
    /// `pick`: a browser's, or a test's in place of the system's dialog.
    pub fn with_folder_picker(mut self, pick: FolderPicker) -> StudioApp {
        self.pick_folder = Some(pick);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.system_folders = false;
        }
        self
    }

    /// The window, which saves the files the reader asks for with `save` (a page's download)
    /// instead of into a folder.
    pub fn with_file_saver(mut self, save: FileSaver) -> StudioApp {
        self.save_file = Some(save);
        self
    }

    /// Ask the server the window follows what it is, again.
    pub fn ask_server(&mut self) {
        let ctx = self.base.ctx.clone();
        if let Some(server) = &mut self.server {
            server.ask(&ctx);
        }
    }

    /// The dialog for a folder, which says `title`; none where the window has none.
    pub(super) fn folder_dialog(
        &self,
        title: &str,
        start: Option<PathBuf>,
    ) -> Option<BoxFuture<'static, Option<PathBuf>>> {
        let pick = self.pick_folder.as_ref()?;
        #[cfg(not(target_arch = "wasm32"))]
        if self.system_folders {
            return Some(system_folder(title, start));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = title;
        Some(pick(start))
    }

    /// Ask for a folder for `purpose`.
    pub(super) fn ask_folder(&mut self, purpose: FolderFor) {
        if self.folders.in_flight() > 0 {
            return;
        }
        let start = match purpose {
            FolderFor::Open | FolderFor::Shelf => None,
            FolderFor::Study { .. } => self.study_folder(),
            #[cfg(not(target_arch = "wasm32"))]
            FolderFor::Runs | FolderFor::Vessels { .. } => self.study_folder(),
            #[cfg(not(target_arch = "wasm32"))]
            FolderFor::TakeIn => self.archive_folder(),
            FolderFor::Export { .. } | FolderFor::Input(_) => self
                .export_last
                .clone()
                .or_else(|| std::env::current_dir().ok()),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let title = purpose.title();
        #[cfg(target_arch = "wasm32")]
        let title = "";
        let Some(asked) = self.folder_dialog(title, start) else {
            return;
        };
        let ctx = self.base.ctx.clone();
        self.folders
            .spawn_waking(&ctx, async move { (purpose, asked.await) });
    }

    /// Do what the folders chosen were asked for.
    pub(super) fn follow_folders(&mut self, ctx: &egui::Context) {
        for (purpose, folder) in self.folders.take() {
            // (these go on, or end, where none was chosen as well)
            match purpose {
                FolderFor::Study { document } => {
                    self.save_study_in(document, folder.as_deref());
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                FolderFor::Runs => {
                    self.runs_chosen(folder);
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                FolderFor::TakeIn => {
                    self.take_in_to(folder);
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                FolderFor::Vessels { document } => {
                    self.vessels_chosen(document, folder);
                    continue;
                }
                _ => {}
            }
            let Some(folder) = folder else {
                continue;
            };
            match purpose {
                FolderFor::Open => {
                    let kept = self.link_store.take().filter(|_| self.server.is_none());
                    self.start_open(ctx, folder.display().to_string(), None);
                    self.give_view(kept);
                }
                FolderFor::Shelf => self.open_study_folder(folder),
                #[cfg(not(target_arch = "wasm32"))]
                FolderFor::Export { movie } => {
                    self.export_last = Some(folder.clone());
                    if let Some(s) = &mut self.studio {
                        s.export(ctx, movie, folder);
                    }
                }
                #[cfg(target_arch = "wasm32")]
                FolderFor::Export { .. } => {}
                FolderFor::Input(stored) => {
                    self.export_last = Some(folder.clone());
                    if let Some(s) = &mut self.studio {
                        s.read_input(ctx, stored, Some(folder));
                    }
                }
                // (done above)
                _ => {}
            }
        }
        if let Some(stored) = self.studio.as_mut().and_then(|s| s.input_asked.take()) {
            let dir = self.base.export_dir.clone();
            match &mut self.studio {
                Some(s) if self.save_file.is_some() || dir.is_some() => {
                    s.read_input(ctx, stored, dir);
                }
                _ => self.ask_folder(FolderFor::Input(stored)),
            }
        }
        if let Some(s) = &mut self.studio {
            s.save_inputs(ctx, self.save_file.as_ref());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(movie) = self.studio.as_mut().and_then(|s| s.export_asked.take()) {
            match (&self.base.export_dir, &mut self.studio) {
                (Some(dir), Some(s)) => s.export(ctx, movie, dir.clone()),
                _ => self.ask_folder(FolderFor::Export { movie }),
            }
        }
    }

    /// Open the store at `address` (a URL, or a directory; `path` on the server it came from)
    /// off the window's thread; one made again since `address` was written, where it is now.
    pub(super) fn start_open(
        &mut self,
        ctx: &egui::Context,
        address: String,
        path: Option<String>,
    ) {
        self.open_off_thread(ctx, address, path, false, NOT_OF_EDITOR);
    }

    /// [`StudioApp::start_open`] for a result of the model editor, which is shown in `view`: the
    /// opening is marked as that from its start.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn start_open_of_editor(
        &mut self,
        ctx: &egui::Context,
        address: String,
        view: PageLink,
    ) {
        self.open_off_thread(ctx, address, None, false, Some(Box::new(view)));
    }

    /// Open the store shown again: it was made again since. Its view stays, on the server's
    /// list too; where it does not open, why shows over the views, with Retry.
    pub(super) fn open_again(&mut self, ctx: &egui::Context) {
        let Some(address) = self.studio.as_ref().and_then(|s| s.dataset.address.clone()) else {
            return;
        };
        self.open_off_thread(ctx, address, self.open_path.clone(), true, NOT_OF_EDITOR);
    }

    fn open_off_thread(
        &mut self,
        ctx: &egui::Context,
        address: String,
        path: Option<String>,
        again: bool,
        of_editor: OfEditor,
    ) {
        #[cfg(target_arch = "wasm32")]
        let OfEditor = of_editor;
        let token = self.credential_for(&address);
        let (sender, answer) = mpsc::channel();
        let wake = ctx.clone();
        let at = address.clone();
        let open = async move {
            let opened = Dataset::open_at(&at, token).await;
            let _ = sender.send(opened);
            wake.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || pollster::block_on(open));
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(open);
        if !again {
            // (a store opened again by itself leaves why another did not open where it is said)
            self.form.clear();
            if let Some(view) = &mut self.server {
                view.set_opening(path.clone());
            }
            // another asked for while the one shown opens again: that waits, and is found again
            if self.opening.as_ref().is_some_and(|o| o.again)
                && let Some(s) = &mut self.studio
            {
                s.refresh.ask();
            }
        }
        self.opening = Some(Opening {
            address,
            path,
            again,
            #[cfg(not(target_arch = "wasm32"))]
            of_editor,
            answer,
        });
    }

    /// Take the store being opened once it is, or say why it is not where it was asked for.
    pub(super) fn follow_opening(&mut self, ctx: &egui::Context) {
        let Some(opening) = &self.opening else {
            return;
        };
        let answer = match opening.answer.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(OpenError::Other("the reader stopped. Try again".to_owned()))
            }
        };
        let Some(Opening {
            address,
            path,
            again,
            #[cfg(not(target_arch = "wasm32"))]
            of_editor,
            ..
        }) = self.opening.take()
        else {
            return;
        };
        if let Some(view) = &mut self.server {
            view.set_opening(None);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(view) = of_editor {
            return self.show_editor_result(ctx, answer, *view);
        }
        match (answer, again) {
            (Ok(dataset), true) => {
                let link = self.studio.as_ref().map(|_| self.link_again());
                let listing = self.showing_server;
                self.open_dataset(dataset, path, link);
                self.showing_server = listing;
                self.note(
                    ctx,
                    ToastKind::Info,
                    "The store was made again: it shows its new values now.".to_owned(),
                );
            }
            (Ok(dataset), false) => {
                // the link's store opened: its view
                let link = self.link_store.take().map(|w| w.link);
                if self.server.as_ref().is_some_and(ServerView::is_none) {
                    // what answers there is no server to go back to
                    self.server = None;
                }
                self.open_dataset(dataset, path, link);
            }
            (Err(e), true) => {
                if let Some(s) = &mut self.studio {
                    s.refresh.fail(&e.to_string());
                }
            }
            (Err(OpenError::Locked(_)), false) if self.server.is_none() => {
                // its server asks for the token, and opens it once it has it
                let Ok(url) = crate::Url::parse(&address) else {
                    return;
                };
                let link = self
                    .link_store
                    .take()
                    .map_or_else(|| PageLink::read(""), |w| w.link);
                self.link_store = Some(link::LinkStore::new(address, link));
                self.server = Some(ServerView::new(ctx, server_to_ask(&url), None));
                self.showing_server = true;
            }
            (Err(e), false) => self.open_failed(&address, &e.to_string()),
        }
    }

    /// Say why the store at `address` did not open: beside the field to open another, in the
    /// server's list where it came from one, else alone.
    fn open_failed(&mut self, address: &str, why: &str) {
        self.tell_failed(why);
        if self.building() {
            // (the form to open another is not in sight)
            let ctx = self.base.ctx.clone();
            let why = format!("The result could not be opened. {why}");
            self.note(&ctx, ToastKind::Error, why);
        }
        match &mut self.server {
            Some(view) if !view.is_none() => view.form_mut().failed(None, why),
            _ => {
                self.server = None;
                self.form.failed(Some(address), why);
            }
        }
    }

    /// The view of the store shown, for the store made again in its place: a view at the last
    /// time written follows the new run from its own.
    pub(super) fn link_again(&self) -> PageLink {
        let Some(s) = &self.studio else {
            return PageLink::read("");
        };
        // the store's own, whatever the window shows: the server's list may be over it
        let mut document = s.link_document();
        if s.time + 1 >= s.times_written() {
            document.shared.time = None;
        }
        PageLink::read(&document.to_query_over(&s.link_defaults()))
    }

    /// Open `address` as typed: a store, a server whose stores to list, or a directory of this
    /// machine; what is none says so beside the field.
    pub(super) fn open_address(&mut self, ctx: &egui::Context, address: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        if std::path::Path::new(address).is_absolute() || std::path::Path::new(address).exists() {
            let path = std::path::absolute(address).unwrap_or_else(|_| address.into());
            if build::is_study(&path) {
                self.form.clear();
                return self.open_study(path);
            }
            return self.start_open(ctx, address.to_owned(), None);
        }
        if self.in_page() && page_studies::is_study_address(address) {
            self.form.clear();
            return self.open_study_at(address);
        }
        let url = match crate::Url::parse(address) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => url,
            _ => {
                let why = format!(
                    "{address} is not an address of a store or a server: one starts with \
                     http:// or https://."
                );
                match &mut self.server {
                    Some(view) => view.form_mut().failed(None, &why),
                    None => self.form.failed(None, &why),
                }
                return;
            }
        };
        let token = crate::server_view::token_of(&url)
            .and_then(|t| crate::server_view::credential_of(url.as_str(), &t));
        if let Some(token) = &token {
            self.keep_credential(token.clone());
        }
        if crate::server_view::is_store_url(url.as_str()) {
            let mut store = url.clone();
            store.set_fragment(None);
            let known = crate::server_view::server_of_store(url.as_str());
            // the token of a store given by its address is the one to read it with; its server
            // that whose stores it is under (else its host's root)
            if token.is_some() || (known.is_some() && self.server.is_none()) {
                self.server = Some(ServerView::new(ctx, server_to_ask(&url), token));
            }
            self.start_open(ctx, store.to_string(), None);
        } else {
            self.form.clear();
            self.server = Some(ServerView::new(ctx, url, token));
            self.showing_server = true;
        }
    }

    /// The window with no store and no server: the form to open one.
    pub(super) fn start_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = theme(&ctx);
        let p = t.palette;
        self.bare_title_bar(ui);
        let folders = self.pick_folder.is_some();
        let busy = self.opening.as_ref().map(|o| o.address.clone());
        let (mut action, mut ask) = (None, None);
        // (the pane is taken out while the rest of the window is asked)
        let mut editor = self.editor_pane.take();
        let margin = egui::Margin::same(24);
        let (_, by_editor) = editor_pane::central(ui, editor.as_deref_mut(), margin, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(560.0));
                    ui.label(text("Open a store", weight::SEMIBOLD).size(t.text.title));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "A result (voxels or a mesh) or a geometry, by its address or in a \
                                 folder of this machine; or a server started with voxstrata serve.",
                        )
                        .color(p.muted),
                    );
                    ui.add_space(16.0);
                    action = self.form.show(ui, folders, busy.is_none());
                    if let Some(address) = &busy {
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("Opening {address}\u{2026}"))
                                        .color(p.muted),
                                )
                                .truncate(),
                            );
                        });
                    }
                    ui.add_space(32.0);
                    ask = self.start_study(ui);
                    ask = self.start_demos(ui).or(ask);
                    #[cfg(not(target_arch = "wasm32"))]
                    self.recent_studies(ui);
                });
        });
        self.editor_pane = editor;
        ask = ask.or(by_editor);
        self.take_open_action(&ctx, action);
        if let Some(ask) = ask {
            self.do_build(ask);
        }
        self.toasts.show(&ctx);
    }

    /// The way to a study, under the form to open a store; what its buttons ask.
    fn start_study(&self, ui: &mut Ui) -> Option<build::Ask> {
        let t = theme(ui.ctx());
        let p = t.palette;
        let mut ask = None;
        ui.label(text("Build a study", weight::SEMIBOLD).size(t.text.title));
        ui.add_space(4.0);
        let page = self.page_folders();
        let about = match page {
            None => {
                "What is simulated, and the tissue it is simulated on. A study is edited and \
                 checked here, saved in a folder of this machine, and run. One of the model \
                 editor is taken in from its archive."
            }
            Some(_) => {
                "What is simulated, and the tissue it is simulated on. A study is edited and \
                 checked here, and saved as a ZIP archive to download, which opens here again. One \
                 on a server is opened by the address of its study.json, in the field above."
            }
        };
        ui.label(RichText::new(about).color(p.muted));
        ui.add_space(12.0);
        if let Some((failed, why)) = self.build.failure() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(icons::WARNING).color(p.error).size(16.0));
                let title = text(failed, weight::SEMIBOLD);
                ui.label(title.color(p.error));
            });
            ui.add(egui::Label::new(why).wrap());
            ui.add_space(10.0);
        }
        ui.add_enabled_ui(self.study_opening().is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                let new = (icons::FILE_PLUS, "New study", build::Ask::New);
                let buttons = match page {
                    None => vec![
                        (icons::FOLDER_OPEN, "Open study", build::Ask::Open),
                        new,
                        (icons::FILE_ZIP, "Take in an archive", build::Ask::TakeIn),
                    ],
                    Some(folders) => {
                        let folder = (icons::FOLDER_OPEN, "Open study folder", build::Ask::Open);
                        let zip = (icons::FILE_ZIP, "Open study ZIP", build::Ask::TakeIn);
                        folders
                            .then_some(folder)
                            .into_iter()
                            .chain([zip, new])
                            .collect()
                    }
                };
                for (icon, label, asked) in buttons {
                    let button = egui::Button::new(format!("{icon}  {label}"))
                        .min_size(egui::vec2(0.0, t.sizes.control_large));
                    let button = ui.add(button);
                    button.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
                    });
                    if button.clicked() {
                        ask = Some(asked);
                    }
                }
            });
        });
        if let Some(from) = self.study_opening_words() {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0));
                let opening = format!("Opening {from}\u{2026}");
                ui.add(egui::Label::new(RichText::new(opening).color(p.muted)).truncate());
            });
        }
        ask
    }

    /// The demos of a page, under the way to a study; the one that was chosen.
    fn start_demos(&self, ui: &mut Ui) -> Option<build::Ask> {
        self.running.page.as_ref()?.demos()?;
        let t = theme(ui.ctx());
        let mut ask = None;
        ui.add_space(32.0);
        ui.label(text("Demos", weight::SEMIBOLD).size(t.text.title));
        ui.add_space(4.0);
        let about = "A liver lobule whose cells take up a drug from the blood that flows through \
                     it, in the plane or as a slab. Each opens as a study, and runs in this browser.";
        ui.label(RichText::new(about).color(t.palette.muted));
        ui.add_space(12.0);
        ui.add_enabled_ui(self.study_opening().is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for demo in crate::builder::demos::Demo::ALL {
                    let button = egui::Button::new(demo.title());
                    let button = button.min_size(egui::vec2(0.0, t.sizes.control_large));
                    if ui.add(button).clicked() {
                        ask = Some(build::Ask::Demo(demo));
                    }
                }
            });
        });
        ask
    }

    /// Do what the form to open something was told; the view of a link whose store did not
    /// open goes to the next.
    pub(super) fn take_open_action(&mut self, ctx: &egui::Context, action: Option<OpenAction>) {
        match action {
            None => {}
            Some(OpenAction::Folder) => self.ask_folder(FolderFor::Open),
            Some(OpenAction::Address(address)) => {
                let kept = self.link_store.take().filter(|_| self.server.is_none());
                self.open_address(ctx, &address);
                self.give_view(kept);
            }
        }
    }

    /// Show the store being opened in the view of `kept`, a link whose store did not open.
    fn give_view(&mut self, kept: Option<link::LinkStore>) {
        if let (Some(kept), Some(opening)) = (kept, &self.opening) {
            self.link_store = Some(link::LinkStore::asked(opening.address.clone(), kept.link));
        }
    }

    /// The title bar of a window which shows no store.
    pub(super) fn bare_title_bar(&mut self, ui: &mut Ui) {
        let t = theme(ui.ctx());
        let p = t.palette;
        let mut ask = None;
        Panel::top("title-bar")
            .exact_size(40.0)
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(text("voxstrata", weight::SEMIBOLD).size(t.text.title));
                    ui.label(RichText::new("studio").color(p.muted).size(t.text.title));
                    if self.builder.is_some() {
                        ui.add_space(4.0);
                        ask = build::mode_switch(ui, false);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let search = voxstrata_ui::widgets::icon_button(
                            ui,
                            voxstrata_ui::icons::MAGNIFYING_GLASS,
                            "Search commands",
                            Some("Ctrl K"),
                        );
                        if search.clicked() {
                            self.palette.open = true;
                        }
                        if self.has_model_editor() {
                            ask = ask.take().or(build::model_editor_button(ui));
                        }
                    });
                });
            });
        if let Some(ask) = ask {
            self.do_build(ask);
        }
    }

    /// The commands of a window which shows its server's list, or no store at all.
    fn bare_commands(&self) -> Vec<Command> {
        let mut out = Vec::new();
        if self.pick_folder.is_some() {
            out.push(Command::new("open.folder", "File", "Open folder"));
        }
        if let Some(server) = &self.server {
            if self.studio.is_some() {
                out.push(Command::new("server.back", "Server", "Back to the store"));
            }
            out.push(Command::new(
                "server.ask",
                "Server",
                "Ask the server again (its stores and runs)",
            ));
            if server.takes_runs() {
                out.push(Command::new("server.run", "Server", crate::new_run::TITLE));
            }
            if server.wants_token() {
                out.push(Command::new("server.token", "Server", "Give the token"));
            }
            for store in server.stores() {
                out.push(Command::new(
                    &format!("store.{}", store.path),
                    "Store",
                    &format!("Open {}", store.path),
                ));
            }
        }
        if !self.link_query().is_empty() || self.builder.is_some() {
            out.push(Command::new("link.copy", "View", "Copy link of this view"));
        }
        out.extend(build::commands(
            self.builder.as_ref(),
            self.building(),
            self.running.runs().then(|| self.running.goes()),
            self.running.meshes(),
            self.page_folders(),
        ));
        #[cfg(not(target_arch = "wasm32"))]
        {
            out.extend(self.model_editor.commands(self.building()));
            out.push(super::settings::command());
        }
        out.extend(ThemeKind::ALL.map(|kind| {
            Command::new(
                &format!("theme.{kind:?}"),
                "Window",
                &format!("Theme {}", kind.label()),
            )
        }));
        out
    }

    /// The command palette of a window which shows its server's list, or no store at all.
    pub(super) fn bare_palette(&mut self, ctx: &egui::Context) {
        let commands = self.bare_commands();
        let Some(id) = self.palette.show(ctx, &commands) else {
            return;
        };
        if let Some(ask) = build::asked_by(&id) {
            return self.do_build(ask);
        }
        match id.as_str() {
            "open.folder" => self.ask_folder(FolderFor::Open),
            "server.back" => self.showing_server = false,
            "server.ask" => self.ask_server(),
            "link.copy" => self.copy_asked = true,
            #[cfg(not(target_arch = "wasm32"))]
            super::settings::OPEN => self.settings.ask(),
            "server.run" => {
                if let Some(server) = &mut self.server {
                    server.new_run();
                }
            }
            "server.token" => {
                if let Some(server) = &mut self.server {
                    server.ask_token();
                }
            }
            _ => {
                if let Some(path) = id.strip_prefix("store.") {
                    let url = self.server.as_ref().and_then(|v| v.url_of(path));
                    if let Some(url) = url {
                        self.link_store = None;
                        self.start_open(ctx, url, Some(path.to_owned()));
                    }
                } else if let Some(kind) = id.strip_prefix("theme.").and_then(|name| {
                    ThemeKind::ALL
                        .into_iter()
                        .find(|k| format!("{k:?}") == name)
                }) {
                    self.choose_theme(kind);
                }
            }
        }
    }

    /// Show the theme `kind` from now on, in the store open too.
    fn choose_theme(&mut self, kind: ThemeKind) {
        let theme = Some(link::theme_of(kind));
        self.theme_choice = theme;
        if let Some(s) = &mut self.studio {
            s.doc.shared.theme = theme;
        }
        self.base.ctx.request_repaint();
    }
}
