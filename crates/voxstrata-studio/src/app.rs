//! The main window: title bar, data panel, docked views, inspector, timeline and status bar.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, mpsc};

use crate::legend::LegendShown;
use egui::{Color32, Key, KeyboardShortcut, Modifiers, RichText, Stroke, Ui};
use egui_tiles::{TileId, Tiles, Tree};
use voxstrata_doc::present::{
    Clearance, IsoDrawn, IsoWant, MESH_TUBES, PanelNote, Presenter, Sources, VesselTrees,
    VolumeLook,
};
use voxstrata_doc::{
    Document, Mode3d, Panel as DocPanel, PanelSettings, Projection, ViewKind as PanelView,
};
use voxstrata_kernels::Kernels;
use voxstrata_pipeline::iso::{IsoBuilder, triangle_limit};
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use voxstrata_render::{Colormap, Gpu, LayerKind, MeshId, Scale, VolumeId};
use voxstrata_ui::widgets::{Command, CommandPalette, ToastKind, Toasts};
use voxstrata_ui::{ThemeKind, set_theme, text, theme_in, weight};

use crate::dataset::Dataset;
use crate::iso_jobs::IsoJobs;
use crate::playback::{Playback, Step};
use crate::stage::{Link, Stage};
use crate::views::{ScaleController, ViewState};
use points::Points;
pub(crate) use points::axis_label;
use voxstrata_data::schedule::{Priority, Request};
use voxstrata_data::volume::BrickSource;
use voxstrata_data::{Credential, Keyring};

mod access;
mod bars;
mod data_panel;
#[cfg(not(target_arch = "wasm32"))]
mod export;
mod host;
mod inputs;
mod inspector;
mod legends;
mod link;
mod link_pins;
mod occlusion;
mod panes;
mod points;
pub use host::Told;
pub use legends::PanelChrome;
pub use link::{
    Opens, PAGE_OPTIONS, PageLink, STUDIO_PAGE, TOKEN_ATTRIBUTES, credential_of_element,
    credential_of_link, element_attributes, is_link, token_server_first_named,
    token_server_of_element,
};
pub use start::{FileSaver, FolderPicker};
mod readable;
mod run;
mod start;

pub use points::Marker;
mod report;
mod views;
mod window;

/// The iso-surfaces kept uploaded beyond those the panels draw (the last levels and times, for
/// going back).
const ISO_MESHES: usize = 24;

/// Frames kept for the performance plot.
const STATS: usize = 300;

/// A pane of the docking area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    /// The panels, a variable each, and their chips.
    Views,
    /// Frame times.
    Performance,
    /// The pinned points' time courses.
    Courses,
    /// The run's totals over time.
    Totals,
}

/// A field opened for the window, or why it could not be.
type Opened = Result<Dataset, String>;

/// An export finished: where it was written, and the name it was to have; or why none was.
type Exported = Result<(std::path::PathBuf, String), String>;

/// Where the timeline's controls were last drawn (points, and the page's CSS pixels per point).
#[derive(Clone, Copy, Debug)]
struct Marks {
    zoom: f32,
    play: egui::Rect,
    rail: egui::Rect,
    /// The 3D modes' tabs.
    modes: egui::Rect,
    /// Back to the server (nothing: none).
    back: egui::Rect,
    /// Copy link (nothing: not shown, where the top bar is narrow).
    copy_link: egui::Rect,
    /// The timeline's panel (nothing: none).
    timeline: egui::Rect,
    /// The totals' pane (nothing: none drawn).
    totals: egui::Rect,
}

impl Default for Marks {
    fn default() -> Marks {
        Marks {
            zoom: 1.0,
            play: egui::Rect::NOTHING,
            modes: egui::Rect::NOTHING,
            rail: egui::Rect::NOTHING,
            back: egui::Rect::NOTHING,
            copy_link: egui::Rect::NOTHING,
            timeline: egui::Rect::NOTHING,
            totals: egui::Rect::NOTHING,
        }
    }
}

/// The layers of lines and the arrows the panels drew in a frame (their data shared with the
/// scene's).
#[derive(Default)]
struct DrawnFlow {
    lines: Vec<voxstrata_render::LinesLayer>,
    arrows: Vec<std::sync::Arc<[voxstrata_render::Arrow]>>,
}

/// The window's state apart from its docking tree.
struct Studio {
    dataset: Dataset,
    /// The variables asked for and not open yet.
    opening: Vec<String>,
    /// Fields opened for the window (switching field).
    opened: (mpsc::Sender<Opened>, mpsc::Receiver<Opened>),
    /// Exports finished: the file written, or why none was.
    exports: (mpsc::Sender<Exported>, mpsc::Receiver<Exported>),
    /// An export asked for, its folder not known yet (true: the movie).
    #[cfg(not(target_arch = "wasm32"))]
    export_asked: Option<bool>,
    /// The input of the run asked for to be saved (its `inputs/<copy>`).
    input_asked: Option<String>,
    /// The inputs read to be saved: each one's file name, where it goes (none: the page's own
    /// downloads), and its bytes.
    input_reads: crate::reads::Reads<inputs::InputRead>,
    /// Where each panel's overlays and scale bar are (for tests).
    chrome: Vec<PanelChrome>,
    /// Each panel's legend as it was drawn last (none: none drawn).
    legends: Vec<Option<LegendShown>>,
    /// Whether each panel's legend is in the side panel (the panel too small to hold it).
    legend_aside: Vec<bool>,
    /// Whether the side panel (the inspector) is shown.
    side_shown: bool,
    /// Where the Frame time pane's content is (for tests).
    frame_times_rect: Option<egui::Rect>,
    /// The dock's tabs shown last, by their titles.
    dock_tabs: Vec<(String, egui::Rect)>,
    /// The top of the Frame time plot's axis as drawn, ms (for tests).
    frame_times_drawn: Option<crate::frame_times::Drawn>,
    /// What each panel's slice keeps clear of its overlays: an export frames its slices alike.
    clears: Vec<Clearance>,
    gpu: Gpu,
    /// Where the panels are drawn and their bricks read.
    stage: Stage,
    egui_renderer: Arc<egui::mutex::RwLock<egui_wgpu::Renderer>>,
    adapter: String,
    /// The variables open, by name: their volumes in the renderer.
    vars: std::collections::BTreeMap<String, VolumeId>,
    /// How each volume's values became half floats on the GPU (from its extent when added).
    normalised: std::collections::HashMap<VolumeId, VolumeGrid>,
    /// Where each variable open is read again elsewhere (a render or decode worker).
    specs: std::collections::HashMap<String, Option<crate::bridge::SourceSpec>>,
    /// What the status bar says of where the panels are drawn.
    render_note: Option<String>,
    /// Whether the render worker's failure was told.
    worker_failure_told: bool,
    /// The panels drawn by the render worker this frame: their rects, and the parts shown.
    canvases: Vec<(usize, egui::Rect, egui::Rect)>,
    /// Where the timeline's controls are, for a page's tests.
    marks: Marks,
    /// The id of the last volume registered.
    next_volume: VolumeId,
    /// The variables that could not be opened (not asked for again).
    unopened: Vec<String>,
    /// The store's grid (that of its first variable; of a mesh, a grid over its box).
    grid: VolumeGrid,
    /// What the mesh panels want made, made off the frame (a mesh store).
    mesh_jobs: Option<crate::mesh::MeshJobs>,
    /// The window's context: what is made off the frame wakes it.
    ctx: egui::Context,
    /// The panel the inspector shows.
    selected: usize,
    times: Vec<f64>,
    /// What the window shows, panel by panel.
    doc: Document,
    /// Turns the document into pictures, brick requests and notes.
    presenter: Presenter,
    /// What the panels said in their last frame.
    notes: Vec<PanelNote>,
    /// The bricks the panels drawn this frame want, by volume.
    wanted: Vec<(VolumeId, BrickKey)>,
    views: Vec<ViewState>,
    time: usize,
    playback: Playback,
    /// What playback has to say (the store cannot keep its speed).
    play_note: Option<String>,
    left_tab: usize,
    show_left: bool,
    show_right: bool,
    /// Whether the window is narrow (a phone): the side panels open over the views on demand.
    narrow: bool,
    /// The side panels open in a narrow window.
    narrow_left: bool,
    narrow_right: bool,
    /// The resolution moving 3D views draw their volumes at, from the frame times.
    motion_scale: ScaleController,
    /// The iso-surfaces on their way.
    iso_jobs: IsoJobs,
    /// The iso-surfaces uploaded, oldest first, and their meshes.
    iso_meshes: Vec<(IsoWant, MeshId)>,
    /// The id of the next mesh.
    next_mesh: MeshId,
    /// The most triangles the device holds.
    triangle_limit: u32,
    /// The probe, the pinned points and their time courses.
    points: Points,
    /// The lumen concentrations each variable's tubes show, and the time they are of.
    lumen: std::collections::HashMap<VolumeId, (u32, Vec<f32>)>,
    /// The lumen reads running, by variable and time.
    lumen_reads: crate::reads::Reads<(VolumeId, u32, Vec<f32>)>,
    /// The samples of the images' values being taken (each by its volume and name): they say
    /// which open in log.
    samples: crate::samples::Samples,
    lumen_running: std::collections::HashSet<(VolumeId, u32)>,
    /// The panels which drew tubes in the last frame.
    tubes_drawn: usize,
    /// The flow's planes and lines read for the presenter.
    flow: crate::flow::FlowHost,
    /// The segments of lines and the arrows the panels drew in the last frame.
    flow_drawn: [usize; 2],
    /// The lines and the arrows themselves, where a test asked to keep them
    /// ([`StudioApp::keep_drawn`]): shared with the scene, never copied.
    drawn_flow: Option<DrawnFlow>,
    palette: CommandPalette,
    toasts: Toasts,
    /// The theme shown (the document's choice, else the system's).
    theme_kind: ThemeKind,
    /// The tokens the window was given, each for its server: what is added over the store is
    /// read with the one of its own address ([`Studio::credential_for`]).
    keys: Keyring,
    /// The time shown when playback last rested: a link holds it while playing.
    rest: usize,
    /// Whether playback starts by itself once the store has two times (a link's `autoplay`).
    autoplay_due: bool,
    /// Who gave the view shown (a link, an element's attributes): what its notes name.
    given: voxstrata_doc::query::Given,
    /// The variables whose range the session fixes at the store's values once they are read.
    fixed_due: Vec<String>,
    /// The server whose list the store was opened from (its link names it: Back goes there).
    from_server: Option<String>,
    /// The atlas's budget taken, MiB (none: the device's own).
    budget_applied: Option<u32>,
    /// Whether the bricks that failed for good were told: once until none has failed, not once
    /// per brick.
    failure_told: bool,
    /// Bricks uploaded since the window opened.
    uploads_total: u64,
    /// Per frame: seconds since start, frame interval (ms), bricks uploaded.
    stats: VecDeque<(f64, f32, u32)>,
    uploads: u32,
    requests: usize,
    /// The views' background (the theme's).
    view_bg: Color32,
    /// Whether the last frame asked for the next.
    busy: bool,
    /// The run's totals over time.
    totals: crate::totals::TotalsView,
    /// Whether About this run is open.
    about_open: bool,
    /// The record of the run About this run shows.
    record: crate::about::RecordView,
    /// The reads of a store still being written.
    refresh: crate::refresh::StoreRefresh,
    /// The server the store came from, to go back to (its name).
    back_label: Option<String>,
    /// Whether Back was clicked.
    back_asked: bool,
    /// Whether Copy link was clicked.
    copy_asked: bool,
    /// The geometry drawn: the store's own (a geometry store), or one added over it.
    geometry: Option<Arc<crate::geometry::Made>>,
    /// The rasters of the geometries shown, by their variables' names.
    rasters: std::collections::HashMap<String, crate::geometry::RasterOpen>,
    /// The geometries being added over the store (each by its address), sent once made.
    geometry_added: (mpsc::Sender<GeometryAdded>, mpsc::Receiver<GeometryAdded>),
    /// How many are being added.
    geometry_adding: usize,
    /// How many were asked for: the number of the last, the only one shown or told once made.
    geometry_asked: u64,
    /// The slide under the store, once accepted in its frame.
    slide: Option<crate::slide::Shown>,
    /// The slides being opened (each by its address), sent once open.
    slide_added: (mpsc::Sender<SlideAdded>, mpsc::Receiver<SlideAdded>),
    /// How many are being opened.
    slide_adding: usize,
    /// How many were asked for: the number of the last, the only one shown or told once open.
    slide_asked: u64,
    /// Whether the slide's tiles that failed for good were said.
    tiles_failure_told: bool,
    /// The address typed to add a geometry.
    geometry_address: String,
    /// Whether the field to type it in is open.
    geometry_field_open: bool,
    /// The address typed to add a slide.
    slide_address: String,
    /// Whether the field to type it in is open.
    slide_field_open: bool,
    /// The geometry's layers each panel drew last, by kind ([`GEOMETRY_KINDS`]).
    geometry_drawn: Vec<[u32; GEOMETRY_KINDS.len()]>,
    /// The points of the geometry each panel drew in the last frame (none where it drew no
    /// point set).
    points_drawn: Vec<Option<u32>>,
    /// The layers each panel drew last, where they are kept ([`StudioApp::keep_drawn`]; a
    /// test's: the window keeps none otherwise).
    kept_layers: Option<Vec<Vec<voxstrata_render::Layer>>>,
    /// The cameras the panels drew with last, where the layers are kept.
    kept_cameras: Vec<Option<voxstrata_render::Camera>>,
}

/// The kinds of the geometry's layers the window counts per panel (for its report).
const GEOMETRY_KINDS: [&str; 5] = ["tubes", "points", "areas", "lines", "other"];

/// A geometry added over the store: the number it was asked for by, its address, and it as made
/// off the window's thread, or why it is
/// not.
type GeometryAdded = (u64, String, Result<crate::geometry::Made, String>);

/// A slide added under the store: the number it was asked for by, its address, and it as opened
/// off the window's thread, or why it is
/// not.
type SlideAdded = (u64, String, crate::slide::Added);

impl Drop for Studio {
    fn drop(&mut self) {
        // the views' pictures are the egui renderer's, which outlives the store
        self.reset_textures();
    }
}

/// What a window keeps across the stores it opens: the device, egui's renderer and their name.
struct Base {
    gpu: Gpu,
    egui_renderer: Arc<egui::mutex::RwLock<egui_wgpu::Renderer>>,
    adapter: String,
    /// The render worker the panels are drawn in (none: on the window's thread).
    link: Option<std::rc::Rc<dyn Link>>,
    /// What the status bar says of where the panels are drawn.
    render_note: Option<String>,
    /// The window's context: what is made off the frame wakes it.
    ctx: egui::Context,
    /// Where the exports go (none: the working directory).
    export_dir: Option<std::path::PathBuf>,
}

impl Base {
    fn new(cc: &eframe::CreationContext<'_>) -> Result<Base, String> {
        let render_state = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("Voxstrata Studio needs the wgpu renderer")?;
        voxstrata_ui::install(&cc.egui_ctx, ThemeKind::GraphiteDark);
        let info = render_state.adapter.get_info();
        Ok(Base {
            gpu: Gpu::from_device(
                &info,
                render_state.device.clone(),
                render_state.queue.clone(),
            )
            .with_downlevel(render_state.adapter.get_downlevel_capabilities().flags),
            egui_renderer: render_state.renderer.clone(),
            adapter: adapter_label(&info.name, info.backend),
            link: None,
            render_note: None,
            ctx: cc.egui_ctx.clone(),
            export_dir: None,
        })
    }
}

/// Voxstrata Studio's main window.
pub struct StudioApp {
    tree: Tree<Pane>,
    /// Whether the tree has the totals' pane.
    tree_totals: bool,
    /// How the tree's dock stands ([`DOCK_TABBED`], [`VIEWS_TABBED`]).
    tree_dock: Dock,
    base: Base,
    /// The store open (none: a server's list only, so far).
    studio: Option<Studio>,
    /// The server the window follows.
    server: Option<crate::server_view::ServerView>,
    /// Whether the window shows the server rather than the store open.
    showing_server: bool,
    /// The store on its way.
    opening: Option<start::Opening>,
    /// The form to open a store where none is open, and why the last did not open.
    form: crate::open_form::OpenForm,
    /// The command palette where no store shows.
    palette: CommandPalette,
    /// Asks the reader for a folder (none: a browser which cannot).
    pick_folder: Option<start::FolderPicker>,
    /// Saves a file as the page's download (none: into a folder).
    save_file: Option<start::FileSaver>,
    /// The folders asked for.
    folders: crate::reads::Reads<(start::FolderFor, Option<std::path::PathBuf>)>,
    /// The folder the last export went to.
    export_last: Option<std::path::PathBuf>,
    /// The path on the server of the store open.
    open_path: Option<String>,
    /// The messages while no store is open.
    toasts: Toasts,
    /// The theme shown.
    theme_kind: ThemeKind,
    /// The theme chosen (none: the system's), while no store is open.
    theme_choice: Option<voxstrata_doc::Theme>,
    /// What goes with the user from a store to the next.
    session: crate::session::Session,
    /// The address the window wrote last (the query of its link) and when.
    address: link::Address,
    /// Where the address goes on each change (the page's: its `history.replaceState`).
    on_address: Option<link::AddressWriter>,
    /// Where a token the reader typed goes once its server took it (the page's tab).
    on_token: Option<link::TokenKeeper>,
    /// What the window tells the element that holds it (none: no element does).
    teller: Option<host::Teller>,
    /// The page's colour scheme, which an element shows unless it names a theme (none: the
    /// system's).
    page_theme: Option<egui::Theme>,
    /// The store of a link still to open from the server's list, and the link.
    link_store: Option<link::LinkStore>,
    /// The page the window's link opens (Copy link): the page's own on the web.
    link_base: String,
    /// The tokens the window was given, each for its server (the tab's: in memory only). What
    /// is read asks it for the token of its own address ([`StudioApp::credential_for`]).
    keys: Keyring,
    /// Whether the reader asked the system for reduced motion: no playback by itself.
    reduced_motion: bool,
    /// Whether Copy link was clicked.
    copy_asked: bool,
    /// The time of the pass under way, as its raw input gave it (s; none: not given, as by a
    /// test's harness): the pass `logic` runs alone in has no input time of its own.
    clock: Option<f64>,
    /// How often a store being written is read again (tests: sooner).
    refresh_every: std::time::Duration,
    /// Save a picture of the window once it settled, then close (native).
    #[cfg(not(target_arch = "wasm32"))]
    screenshot: Option<(std::path::PathBuf, std::time::Instant, bool)>,
    /// Measure the window, then close (native): see [`StudioApp::bench_when_settled`].
    #[cfg(not(target_arch = "wasm32"))]
    bench: Option<Bench>,
    /// The benchmark's result, once measured.
    #[cfg(not(target_arch = "wasm32"))]
    bench_report: Option<serde_json::Value>,
    /// How long a screenshot or a benchmark waits for the window to settle.
    #[cfg(not(target_arch = "wasm32"))]
    settle_within: std::time::Duration,
    /// Why a screenshot or a benchmark gave up: the window did not settle in time.
    #[cfg(not(target_arch = "wasm32"))]
    gave_up: Option<String>,
    /// The signs of life a watchdog looks at: [`StudioApp::watched`].
    #[cfg(not(target_arch = "wasm32"))]
    pulse: Option<std::sync::Arc<crate::watchdog::Pulse>>,
    /// The 3D views turning: [`StudioApp::turn_for`].
    turning: Option<Turning>,
    /// The run of a page of a run in the browser (`?scene=`).
    run: Option<run::RunPage>,
}

/// How long a screenshot or a benchmark waits for the window to settle, unless told
/// ([`StudioApp::settle_within`]).
#[cfg(not(target_arch = "wasm32"))]
pub const SETTLE_WITHIN: std::time::Duration = std::time::Duration::from_secs(300);

/// Why a screenshot or a benchmark of the process gave up, once one did: the window closes,
/// and the process ends with it ([`gave_up_waiting`]).
#[cfg(not(target_arch = "wasm32"))]
static GAVE_UP: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Why a screenshot or a benchmark of this process gave up waiting for its window to settle,
/// if one did: `voxstrata-studio` then ends with a failure.
#[cfg(not(target_arch = "wasm32"))]
pub fn gave_up_waiting() -> Option<&'static str> {
    GAVE_UP.get().map(String::as_str)
}

/// How long the 3D views turn ([`StudioApp::turn_for`]).
#[derive(Clone, Copy, Debug)]
enum Turning {
    /// For so many seconds, from the next frame.
    For(f64),
    /// Until then (the window's clock, s).
    Until(f64),
}

/// The benchmark of the window: the first picture, then turning the 3D views while playing.
#[cfg(not(target_arch = "wasm32"))]
struct Bench {
    seconds: f64,
    started: std::time::Instant,
    /// The first picture settled, s.
    first: Option<f64>,
    /// Since then: when the measuring began, the frames' intervals (ms), the time shown at each
    /// frame.
    running: Option<(std::time::Instant, Vec<f64>, Vec<usize>)>,
    last: Option<std::time::Instant>,
}

/// The native window options: the device eframe creates is the one the renderer needs.
#[cfg(not(target_arch = "wasm32"))]
pub fn native_options() -> eframe::NativeOptions {
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.device_descriptor = Arc::new(Gpu::device_descriptor);
        setup.power_preference = wgpu::PowerPreference::HighPerformance;
    }
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Voxstrata Studio")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0]),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        ..Default::default()
    }
}

/// The width (points) below which the window is narrow (a phone): the side panels are hidden
/// until asked for, the title and status bars hold less.
const NARROW: f32 = 720.0;

/// The width of the window's middle (between the side panels) under which the dock's panes
/// (the time courses, the totals) are tabs, not side by side, points: two panes of 300 pt.
pub const DOCK_TABBED: f32 = 600.0;

/// The height of the window's middle (between its bars) under which the views and the dock's
/// panes are tabs, the views' first, points: lower, the dock's plots would have no room for
/// their axes, and the views none for their overlays.
pub const VIEWS_TABBED: f32 = 320.0;

/// How the window's tiles stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dock {
    /// The dock's panes side by side under the views.
    Beside,
    /// The dock's panes as tabs under the views.
    Tabbed,
    /// The views and the dock's panes as tabs, the views' shown.
    WithViews,
}

fn workers() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(2).clamp(2, 12))
}

impl StudioApp {
    /// The window for `dataset`, on the device eframe created.
    pub fn new(cc: &eframe::CreationContext<'_>, dataset: Dataset) -> Result<StudioApp, String> {
        let base = Base::new(cc)?;
        let studio = Studio::new(&base, dataset, ThemeKind::GraphiteDark, None);
        Ok(StudioApp::of(base, Some(studio), None))
    }

    /// The window for `dataset`, its panels drawn in the render worker at the other end of
    /// `link` (the web build).
    pub fn with_link(
        cc: &eframe::CreationContext<'_>,
        dataset: Dataset,
        link: std::rc::Rc<dyn Link>,
    ) -> Result<StudioApp, String> {
        let mut base = Base::new(cc)?;
        base.link = Some(link);
        let studio = Studio::new(&base, dataset, ThemeKind::GraphiteDark, None);
        Ok(StudioApp::of(base, Some(studio), None))
    }

    /// [`StudioApp::server`], the panels of the stores opened drawn in the render worker at the
    /// other end of `link`.
    pub fn server_with_link(
        cc: &eframe::CreationContext<'_>,
        base: voxstrata_compute::serve::Url,
        token: Option<Credential>,
        link: std::rc::Rc<dyn Link>,
    ) -> Result<StudioApp, String> {
        let server = crate::server_view::ServerView::new(&cc.egui_ctx, base, token);
        let mut base = Base::new(cc)?;
        base.link = Some(link);
        Ok(StudioApp::of(base, None, Some(server)))
    }

    /// The window, whose status bar says where its panels are drawn (`note`: on the window's
    /// thread, where a render worker could not draw).
    pub fn with_render_note(mut self, note: &str) -> StudioApp {
        self.base.render_note = Some(note.to_owned());
        if let Some(s) = self.studio.as_mut() {
            s.render_note = Some(note.to_owned());
        }
        self
    }

    /// The window of the server at `base` (`voxstrata serve`), asked with `token`: its stores
    /// and runs, a store opened from them.
    pub fn server(
        cc: &eframe::CreationContext<'_>,
        base: voxstrata_compute::serve::Url,
        token: Option<Credential>,
    ) -> Result<StudioApp, String> {
        let server = crate::server_view::ServerView::new(&cc.egui_ctx, base, token);
        Ok(StudioApp::of(Base::new(cc)?, None, Some(server)))
    }

    fn of(
        base: Base,
        studio: Option<Studio>,
        server: Option<crate::server_view::ServerView>,
    ) -> StudioApp {
        let totals = studio.as_ref().is_some_and(Studio::has_totals);
        StudioApp {
            tree: layout(totals, Dock::Beside),
            tree_totals: totals,
            tree_dock: Dock::Beside,
            base,
            showing_server: studio.is_none(),
            studio,
            server,
            opening: None,
            form: Default::default(),
            palette: CommandPalette::default(),
            save_file: None,
            pick_folder: start::system_picker(),
            folders: Default::default(),
            export_last: None,
            open_path: None,
            toasts: Toasts::default(),
            theme_kind: ThemeKind::GraphiteDark,
            theme_choice: None,
            session: Default::default(),
            address: Default::default(),
            on_address: None,
            on_token: None,
            teller: None,
            page_theme: None,
            link_store: None,
            link_base: STUDIO_PAGE.to_owned(),
            keys: Keyring::default(),
            reduced_motion: false,
            copy_asked: false,
            clock: None,
            refresh_every: crate::refresh::EVERY,
            #[cfg(not(target_arch = "wasm32"))]
            screenshot: None,
            #[cfg(not(target_arch = "wasm32"))]
            bench: None,
            turning: None,
            #[cfg(not(target_arch = "wasm32"))]
            bench_report: None,
            #[cfg(not(target_arch = "wasm32"))]
            settle_within: SETTLE_WITHIN,
            #[cfg(not(target_arch = "wasm32"))]
            gave_up: None,
            #[cfg(not(target_arch = "wasm32"))]
            pulse: None,
            run: None,
        }
    }

    fn st(&self) -> &Studio {
        self.studio.as_ref().expect("a store is open")
    }

    fn st_mut(&mut self) -> &mut Studio {
        self.studio.as_mut().expect("a store is open")
    }
}

impl Studio {
    /// Whether every brick the views asked for has arrived and nothing moves.
    fn settled(&self) -> bool {
        self.requests == 0
            && self.opening.is_empty()
            && self.stage.settled()
            && !self.playback.playing
            && !self.views.iter().any(ViewState::spinning)
            && !self.iso_jobs.busy()
            && !self.points.busy()
            && self.lumen_reads.in_flight() == 0
            && self.samples.pending() == 0
            && !self.flow.busy()
            && !self.totals.busy()
            && !self.record.busy()
            && self.input_reads.in_flight() == 0
            && !self.refresh.busy()
            && self.mesh_jobs.as_ref().is_none_or(|j| !j.busy())
            && self.presenter.mesh_settled()
            && self.geometry_adding == 0
            && self.slide_adding == 0
    }

    /// The store `dataset` on the window's device, in `theme_kind`; `back_label`: the server it
    /// came from.
    fn new(
        base: &Base,
        dataset: Dataset,
        theme_kind: ThemeKind,
        back_label: Option<String>,
    ) -> Studio {
        let gpu = base.gpu.clone();
        let stage = match &base.link {
            Some(link) => Stage::remote(&gpu, link.clone()),
            None => Stage::local(&gpu, workers()),
        };
        let motion_scale = ScaleController::for_class(gpu.caps.class);
        let iso_jobs = IsoJobs::new(IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(&gpu))));
        let triangle_limit = triangle_limit(&gpu.caps);
        let mut s = Studio {
            grid: crate::mesh::grid_of(&dataset),
            mesh_jobs: None,
            ctx: base.ctx.clone(),
            vars: std::collections::BTreeMap::new(),
            normalised: Default::default(),
            specs: std::collections::HashMap::new(),
            render_note: base.render_note.clone(),
            worker_failure_told: false,
            canvases: Vec::new(),
            marks: Marks::default(),
            next_volume: 0,
            unopened: Vec::new(),
            selected: 0,
            times: Vec::new(),
            doc: Document::new(None),
            presenter: Presenter::new(&Document::new(None), Sources::new()),
            notes: Vec::new(),
            wanted: Vec::new(),
            opening: Vec::new(),
            opened: mpsc::channel(),
            exports: mpsc::channel(),
            #[cfg(not(target_arch = "wasm32"))]
            export_asked: None,
            input_asked: None,
            input_reads: crate::reads::Reads::default(),
            chrome: Vec::new(),
            legends: Vec::new(),
            legend_aside: Vec::new(),
            side_shown: true,
            frame_times_rect: None,
            dock_tabs: Vec::new(),
            frame_times_drawn: None,
            clears: Vec::new(),
            dataset,
            gpu,
            stage,
            egui_renderer: base.egui_renderer.clone(),
            adapter: base.adapter.clone(),
            views: Vec::new(),
            time: 0,
            playback: Playback::new(0),
            play_note: None,
            left_tab: 0,
            show_left: true,
            show_right: true,
            narrow: false,
            narrow_left: false,
            narrow_right: false,
            motion_scale,
            iso_jobs,
            iso_meshes: Vec::new(),
            points: Points::default(),
            lumen: Default::default(),
            lumen_reads: Default::default(),
            samples: Default::default(),
            lumen_running: Default::default(),
            tubes_drawn: 0,
            flow: Default::default(),
            flow_drawn: [0; 2],
            drawn_flow: None,
            next_mesh: 1,
            triangle_limit,
            palette: CommandPalette::default(),
            toasts: Toasts::default(),
            theme_kind,
            keys: Keyring::default(),
            rest: 0,
            autoplay_due: false,
            given: voxstrata_doc::query::Given::Link,
            fixed_due: Vec::new(),
            from_server: None,
            budget_applied: None,
            failure_told: false,
            uploads_total: 0,
            stats: VecDeque::new(),
            uploads: 0,
            requests: 0,
            view_bg: voxstrata_ui::Theme::new(theme_kind).palette.view,
            busy: false,
            totals: Default::default(),
            about_open: false,
            record: crate::about::RecordView::default(),
            refresh: Default::default(),
            back_label,
            back_asked: false,
            copy_asked: false,
            geometry: None,
            rasters: std::collections::HashMap::new(),
            geometry_added: mpsc::channel(),
            geometry_adding: 0,
            geometry_asked: 0,
            slide: None,
            slide_added: mpsc::channel(),
            slide_adding: 0,
            slide_asked: 0,
            tiles_failure_told: false,
            geometry_address: String::new(),
            geometry_field_open: false,
            slide_address: String::new(),
            slide_field_open: false,
            geometry_drawn: Vec::new(),
            points_drawn: Vec::new(),
            kept_layers: None,
            kept_cameras: Vec::new(),
        };
        s.doc.source = s
            .dataset
            .address
            .clone()
            .map(|url| voxstrata_doc::Source::Store { url, server: None });
        s.show_source();
        // a store still being written opens at its last time written: the run as it goes
        s.time = s.opens_at();
        // a run's totals show what flows in through its portal veins beside the amounts
        if s.dataset.live {
            s.totals.show_inflow_through(crate::run_panel::PORTAL_TAG);
        }
        s
    }
}

/// The tiles of the window: the views over the dock, whose panes (the time courses, the
/// totals where the store has them, the frame times) are side by side, or tabs where the
/// window is too narrow for them (the totals' tab shown first); or, where the window is too
/// low for the views over the dock, the views and the dock's panes as tabs (the views' shown).
fn layout(totals: bool, dock: Dock) -> Tree<Pane> {
    let mut tiles = Tiles::default();
    let views = tiles.insert_pane(Pane::Views);
    let courses = tiles.insert_pane(Pane::Courses);
    let performance = tiles.insert_pane(Pane::Performance);
    if dock == Dock::WithViews {
        let mut panes = vec![views, courses];
        panes.extend(totals.then(|| tiles.insert_pane(Pane::Totals)));
        panes.push(performance);
        let root = tiles.insert_tab_tile(panes);
        return Tree::new(egui::Id::unique("studio-tiles"), root, tiles);
    }
    let tabbed = dock == Dock::Tabbed;
    let dock = if tabbed {
        let mut panes = vec![courses];
        let first = totals.then(|| tiles.insert_pane(Pane::Totals));
        panes.extend(first);
        panes.push(performance);
        let dock = tiles.insert_tab_tile(panes);
        if let (Some(first), Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs)))) =
            (first, tiles.get_mut(dock))
        {
            tabs.set_active(first);
        }
        dock
    } else if totals {
        let totals = tiles.insert_pane(Pane::Totals);
        let tabs = tiles.insert_tab_tile(vec![totals, performance]);
        let dock = tiles.insert_horizontal_tile(vec![courses, tabs]);
        set_shares(&mut tiles, dock, &[(courses, 1.0), (tabs, 1.5)]);
        dock
    } else {
        let dock = tiles.insert_horizontal_tile(vec![courses, performance]);
        set_shares(&mut tiles, dock, &[(courses, 2.0), (performance, 1.0)]);
        dock
    };
    let root = tiles.insert_vertical_tile(vec![views, dock]);
    // the totals' lanes and legend want height: the more where they have a tab's width alone
    let below = match (totals, tabbed) {
        (true, true) => 2.25,
        (true, false) => 1.55,
        (false, _) => 1.0,
    };
    set_shares(&mut tiles, root, &[(views, 3.0), (dock, below)]);
    Tree::new(egui::Id::unique("studio-tiles"), root, tiles)
}

fn set_shares(tiles: &mut Tiles<Pane>, container: TileId, shares: &[(TileId, f32)]) {
    if let Some(egui_tiles::Tile::Container(egui_tiles::Container::Linear(linear))) =
        tiles.get_mut(container)
    {
        for &(id, share) in shares {
            linear.shares.set_share(id, share);
        }
    }
}

/// The clip of a layer of `kind`, where it is cut.
fn layer_clip(kind: &LayerKind) -> Option<voxstrata_render::Clip> {
    match kind {
        LayerKind::Volume(l) => l.clip,
        LayerKind::Cutaway(l) => l.clip,
        LayerKind::Mesh(l) => l.clip,
        LayerKind::Tubes(l) => l.clip,
        LayerKind::Points(l) => l.clip,
        LayerKind::Fem(l) => l.clip,
        _ => None,
    }
}

pub(crate) fn color(c: [f32; 3]) -> Color32 {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

fn linear(c: Color32) -> [f32; 4] {
    egui::Rgba::from(c).to_array()
}

/// Consecutive indices as ranges.
fn ranges(mut indices: Vec<usize>) -> Vec<Range<usize>> {
    indices.sort_unstable();
    let mut out: Vec<Range<usize>> = Vec::new();
    for i in indices {
        match out.last_mut() {
            Some(r) if r.end == i => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// A length near `target` of the form 1, 2 or 5 times a power of ten.
fn nice_length(target: f32) -> f32 {
    let base = 10f32.powf(target.log10().floor());
    [5.0, 2.0, 1.0]
        .into_iter()
        .map(|m| m * base)
        .find(|&l| l <= target)
        .unwrap_or(base)
}

impl Studio {
    /// Volume `id` of `source`, its values normalised for half floats from its extent now.
    fn add_volume(
        &mut self,
        id: VolumeId,
        source: Arc<dyn BrickSource>,
        spec: Option<crate::bridge::SourceSpec>,
    ) -> Result<(), String> {
        let grid = source.grid().with_values(source.value_range());
        self.stage.add_volume(id, grid, source, spec)?;
        self.normalised.insert(id, grid);
        Ok(())
    }

    fn spec_of(&self, name: &str) -> Option<crate::bridge::SourceSpec> {
        self.specs.get(name).cloned().flatten()
    }

    fn has_totals(&self) -> bool {
        self.dataset.info().is_some_and(|s| s.has_totals())
    }

    /// Whether the store keeps the record of its run.
    fn has_record(&self) -> bool {
        self.dataset.info().is_some_and(|s| s.has_record())
    }

    /// The run's totals over time.
    fn totals_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        let rect = ui.available_rect_before_wrap();
        self.marks.totals = rect;
        ui.painter().rect(
            rect,
            t.radii.control,
            p.panel,
            Stroke::new(1.0, p.line),
            egui::StrokeKind::Inside,
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)));
        let shown = self.times.get(self.time).copied().unwrap_or(0.0);
        self.totals.show(&mut child, &self.times, shown);
    }

    fn show_source(&mut self) {
        let source = self.dataset.bricks();
        // the store's extent sets how its values become half floats on the GPU
        self.grid = crate::mesh::grid_of(&self.dataset);
        self.times = self.dataset.times();
        self.time = self.time.min(self.times.len().saturating_sub(1));
        let field = self.dataset.field.clone();
        if self.doc.panels.is_empty() {
            self.doc.panels.push(DocPanel {
                variable: field.clone(),
                settings: PanelSettings::default(),
            });
        }
        self.alone_in_3d();
        // a panel of no variable yet shows the dataset's field
        for panel in &mut self.doc.panels {
            if panel.variable.is_empty() {
                panel.variable = field.clone();
            }
        }
        // the presenter forgets the mesh it showed, the stage its surfaces
        self.presenter.set_mesh(None);
        crate::mesh::apply(&mut self.presenter, &mut self.stage);
        self.mesh_jobs = None;
        let mut look = self.presenter.look;
        look.volume.density = voxstrata_doc::present::volume_density(&self.grid);
        self.presenter = Presenter::new(&self.doc, Sources::new());
        self.presenter.look = look;
        self.presenter.set_atlas_slots(self.stage.atlas_slots());
        self.presenter.set_triangle_limit(self.triangle_limit);
        // a grid past the device draws no cloud: its panels say why
        self.presenter
            .set_volume_limits(voxstrata_render::volume::VolumeLimits::of(
                &self.gpu.caps.limits,
            ));
        self.flow.open(self.dataset.store.clone());
        for (_, id) in std::mem::take(&mut self.vars) {
            self.stage.remove_volume(id);
            self.stage.remove_tubes(id);
            self.lumen.remove(&id);
        }
        for (_, mesh) in self.iso_meshes.drain(..) {
            self.stage.remove_mesh(mesh);
        }
        if let Some(made) = self.dataset.geometry.clone() {
            self.show_geometry(made);
        }
        if let Some(source) = source {
            let spec = self.dataset.spec.clone();
            self.add_var(&field, source, spec);
        }
        self.add_mesh_tubes();
        let ctx = self.ctx.clone();
        self.mesh_jobs = crate::mesh::show(
            &self.dataset,
            &self.gpu,
            &mut self.stage,
            &mut self.presenter,
            Arc::new(move || ctx.request_repaint()),
        );
        let (lo, hi) = self.store_bounds();
        // the points stay (the probe reads no value where the new grid has none). A mesh has
        // no box to hold them in: its locator says where a point lies on it, and the box drawn
        // around it (in float32) cuts through the vertices of its outer faces
        self.points.pins.set_grid(
            self.dataset
                .mesh()
                .is_none()
                .then(|| (lo.to_array().map(f64::from), hi.to_array().map(f64::from))),
        );
        self.drop_views();
        self.fit_views();
    }

    /// Whether the store is a 3D geometry of no raster, shown in 3D and whole by default.
    pub(super) fn alone_3d(&self) -> bool {
        self.dataset
            .geometry
            .as_ref()
            .is_some_and(|g| g.shown.three_d && g.rasters.is_empty())
    }

    /// A 3D geometry of no raster shows its trees and points in 3D, whole: no data is cut
    /// ([`Studio::link_defaults`], which its link leaves out; a link in 2D or clipped says so).
    fn alone_in_3d(&mut self) {
        if self.alone_3d() || self.dataset.opens_in_3d {
            for panel in &mut self.doc.panels {
                panel.settings.view = PanelView::ThreeD;
            }
        }
        if self.alone_3d() {
            self.doc.shared.clip = false;
        }
    }

    /// Draw the geometry `made`, in place of the one drawn: its pieces on the stage, its rasters
    /// among the variables. Nothing of the one drawn stays: its pieces, its rasters' volumes
    /// and their rows; a panel which showed a raster the new geometry has not shows the
    /// store's field.
    fn show_geometry(&mut self, made: Arc<crate::geometry::Made>) {
        if let Some(old) = self.geometry.take() {
            old.forget(&mut self.stage, &mut self.presenter);
            for r in &old.rasters {
                self.rasters.remove(&r.name);
                self.dataset.fields.retain(|f| f.name != r.name);
                self.drop_var(&r.name);
            }
            let field = self.dataset.field.clone();
            for panel in &mut self.doc.panels {
                if old.rasters.iter().any(|r| r.name == panel.variable)
                    && !made.rasters.iter().any(|r| r.name == panel.variable)
                {
                    panel.variable = field.clone();
                }
            }
        }
        made.apply(&mut self.stage, &mut self.presenter);
        // the areas' triangles take their bytes from the atlas
        self.presenter.set_atlas_slots(self.stage.atlas_slots());
        for r in &made.rasters {
            if let Some(open) = made.raster(&r.name) {
                self.rasters.insert(r.name.clone(), open);
            }
            if !self.dataset.fields.iter().any(|f| f.name == r.name) {
                self.dataset.fields.push(r.info.clone());
            }
            // a raster that could not be drawn is said again where a panel shows it
            self.unopened.retain(|n| *n != r.name);
        }
        self.geometry = Some(made);
    }

    /// Forget variable `name`: its volume on the stage and in the presenter, its tubes, lumen
    /// and iso-surfaces. A panel which shows it opens it again.
    fn drop_var(&mut self, name: &str) {
        if let Some(id) = self.vars.remove(name) {
            self.stage.remove_volume(id);
            self.stage.remove_tubes(id);
            self.lumen.remove(&id);
            self.normalised.remove(&id);
        }
        self.presenter.remove_source(name);
        self.specs.remove(name);
        self.unopened.retain(|n| n != name);
        let (dropped, kept) = std::mem::take(&mut self.iso_meshes)
            .into_iter()
            .partition(|(w, _)| w.variable == name);
        self.iso_meshes = kept;
        for (_, mesh) in dropped {
            self.stage.remove_mesh(mesh);
        }
    }

    /// Add the geometry store at `address` (a directory, or a URL) over the store shown: opened
    /// and made off the window's thread; refused where it is in another slide's frame, or where
    /// the window shows a geometry alone (no store to lie over).
    fn add_geometry(&mut self, address: &str) {
        let address = link::address_of(address.trim());
        if address.is_empty() {
            return;
        }
        if let Some(alone) = &self.dataset.geometry {
            let why = geometry_alone_refusal(&address, &alone.shown.name);
            let ctx = self.ctx.clone();
            self.toasts.add(&ctx, ToastKind::Error, why, 8.0);
            return;
        }
        let taken: Vec<String> = self
            .dataset
            .fields
            .iter()
            .map(|f| f.name.clone())
            .filter(|n| !self.rasters.contains_key(n))
            .collect();
        let slide = self.dataset.slide();
        let token = self.credential_for(&address);
        let sender = self.geometry_added.0.clone();
        let wake = self.ctx.clone();
        self.geometry_adding += 1;
        self.geometry_asked += 1;
        let asked = self.geometry_asked;
        let work = async move {
            let made = open_geometry(address.clone(), token, taken, slide).await;
            let _ = sender.send((asked, address, made));
            wake.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || pollster::block_on(work));
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(work);
    }

    /// Open the slide at `address` (a directory, or a URL read with the token given for its
    /// server, if any) off the window's thread, to lie under the store once accepted in its
    /// frame.
    fn add_slide(&mut self, address: &str) {
        let address = link::address_of(address.trim());
        if address.is_empty() {
            return;
        }
        let token = self.credential_for(&address);
        let sender = self.slide_added.0.clone();
        let wake = self.ctx.clone();
        self.slide_adding += 1;
        self.slide_asked += 1;
        let asked = self.slide_asked;
        let work = async move {
            let opened = crate::slide::open(address.clone(), token).await;
            let _ = sender.send((asked, address, opened));
            wake.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || pollster::block_on(work));
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(work);
    }

    /// The slide frame of the store shown: its own, or that of the geometry over it.
    fn slide_frame(&self) -> Option<contracts::Slide> {
        self.dataset.slide().or_else(|| {
            self.geometry
                .as_ref()
                .and_then(|g| g.store.frame_slide().cloned())
        })
    }

    /// Show the slide `opened` under the store where it is of the store's frame (the data then
    /// drawn see-through over it, at first); else say why not.
    fn show_opened_slide(
        &mut self,
        ctx: &egui::Context,
        address: String,
        opened: crate::slide::Opened,
    ) {
        let frame = self.slide_frame();
        let note = match crate::slide::accept(frame.as_ref(), &opened.slide) {
            Ok(note) => note,
            Err(why) => {
                self.toasts.add(ctx, ToastKind::Error, why, 8.0);
                return;
            }
        };
        let id = crate::slide::SLIDE_ID;
        let generation =
            match self
                .stage
                .add_slide(id, opened.slide.clone(), Some(opened.spec.clone()))
            {
                Ok(generation) => generation,
                Err(why) => {
                    let why = crate::slide::refused(&opened.slide.name, &opened.spec.url, &why);
                    self.toasts.add(ctx, ToastKind::Error, why, 8.0);
                    return;
                }
            };
        self.tiles_failure_told = false;
        let mut shown = crate::slide::Shown::new(opened, note, generation);
        // as the link holds it
        shown.visible = self.doc.shared.slide_shown;
        shown.opacity = self.doc.shared.slide_opacity;
        shown.data_opacity = self.doc.shared.data_over_slide;
        self.slide = Some(shown);
        self.doc.slide = Some(address);
    }

    /// Let go of the slide where the worker does not show it, saying why.
    fn take_slide_refusals(&mut self, ctx: &egui::Context) {
        for (id, generation, why) in self.stage.take_slide_refusals() {
            // the refusal of this very add (not of a slide it replaced since)
            let this = self
                .slide
                .as_ref()
                .is_some_and(|s| id == crate::slide::SLIDE_ID && s.generation == generation);
            if !this {
                continue;
            }
            if let Some(slide) = self.slide.take() {
                self.stage.remove_slide(id);
                self.doc.slide = None;
                let why = crate::slide::refused(&slide.slide.name, &slide.spec.url, &why);
                self.toasts.add(ctx, ToastKind::Error, why, 8.0);
            }
        }
    }

    /// Show or hide the slide; shown again, the tiles that failed are read again.
    fn show_slide(&mut self, visible: bool) {
        let Some(slide) = &mut self.slide else {
            return;
        };
        let again = visible && !slide.visible;
        slide.visible = visible;
        if again {
            self.stage.retry_tiles();
            self.tiles_failure_told = false;
        }
    }

    /// The token to read `address` with: the one given for its server, else that of the store
    /// shown where it is of the same server; none for any other address.
    fn credential_for(&self, address: &str) -> Option<Credential> {
        self.keys
            .for_address(address)
            .or_else(|| self.store_credential().filter(|c| c.covers(address)))
    }

    /// The token the store shown is read with (none: none, or on this machine's disk).
    fn store_credential(&self) -> Option<Credential> {
        match &self.dataset.spec {
            Some(crate::bridge::SourceSpec::Store { token, .. }) => token.clone(),
            _ => self
                .geometry
                .as_ref()
                .and_then(|g| g.at().and_then(|(_, t)| t.clone())),
        }
    }

    /// Show `source` as variable `name`: a volume of the renderer, read by the loader.
    fn add_var(
        &mut self,
        name: &str,
        source: Arc<dyn BrickSource>,
        spec: Option<crate::bridge::SourceSpec>,
    ) {
        if self.vars.contains_key(name) {
            return;
        }
        self.next_volume += 1;
        let id = self.next_volume;
        if let Err(e) = self.add_volume(id, source.clone(), spec.clone()) {
            // (a store on this machine's disk, which a render worker cannot open)
            self.unopened.push(name.to_owned());
            eprintln!("{name}: {e}");
            return;
        }
        self.specs.insert(name.to_owned(), spec);
        self.presenter.insert_source(name, source.clone(), id);
        self.take_sample(id, name, source);
        if let Some(info) = self.dataset.fields.iter().find(|f| f.name == name) {
            self.presenter.set_categories(name, info.categories.clone());
        }
        self.add_tubes(id);
        self.vars.insert(name.to_owned(), id);
    }

    /// Take a sample of the values of image `name` of `source`, volume `id`: it says whether the
    /// image opens in log and where a log range from 0 starts. A mesh's bricks, resampled from
    /// it, need none: its values set its scale.
    fn take_sample(&mut self, id: VolumeId, name: &str, source: Arc<dyn BrickSource>) {
        if source.resampled() {
            return;
        }
        self.samples.take(id, name, source);
    }

    /// The store's vessel pieces as the tubes of volume `id` (their values arrive by time).
    fn add_tubes(&mut self, id: VolumeId) {
        let Some(v) = self.dataset.store.as_ref().and_then(|s| s.vessels()) else {
            return;
        };
        let v = crate::dataset::VesselsOf::of(v);
        let not_drawn = self.stage.add_tubes(id, &v.tubes());
        self.presenter.set_vessels(Some(VesselTrees {
            trees: v.trees.to_vec(),
            not_drawn,
            lumen: true,
        }));
    }

    /// The vessel trees of a mesh store as its tubes ([`MESH_TUBES`]), coloured by tree: a
    /// mesh store keeps no concentrations in their lumen.
    fn add_mesh_tubes(&mut self) {
        self.stage.remove_tubes(MESH_TUBES);
        if self.dataset.mesh().is_none() {
            return;
        }
        let Some(v) = self.dataset.vessels() else {
            return;
        };
        let (tubes, trees) = (v.tubes(), v.trees.to_vec());
        let not_drawn = self.stage.add_tubes(MESH_TUBES, &tubes);
        self.presenter.set_vessels(Some(VesselTrees {
            trees,
            not_drawn,
            lumen: false,
        }));
    }

    /// Read the lumen concentrations of the time shown for the variables whose 3D panels draw
    /// the trees; give the tubes those that arrived.
    fn update_lumen(&mut self) {
        for (id, time, values) in self.lumen_reads.take() {
            self.lumen_running.remove(&(id, time));
            if self.vars.values().any(|&v| v == id) {
                self.stage.set_tube_values(id, &values);
                self.lumen.insert(id, (time, values));
            }
        }
        let Some(store) = self.dataset.store.clone() else {
            return;
        };
        if store.vessels().is_none() {
            return;
        }
        let time = self.time as u32;
        let wanted: Vec<(String, VolumeId)> = self
            .doc
            .panels
            .iter()
            .filter(|p| {
                p.settings.view == PanelView::ThreeD
                    && p.settings.vessel_style != voxstrata_doc::VesselStyle::Off
            })
            .filter_map(|p| {
                self.vars
                    .get(&p.variable)
                    .map(|&id| (p.variable.clone(), id))
            })
            .collect();
        for (name, id) in wanted {
            let shown = self.lumen.get(&id).map(|(t, _)| *t);
            let running = self.lumen_running.iter().any(|(v, _)| *v == id);
            if shown == Some(time) || running {
                continue;
            }
            self.lumen_running.insert((id, time));
            let store = store.clone();
            self.lumen_reads.spawn(async move {
                let values = match store.vessels() {
                    // a variable without lumen values (a property) draws its trees' colours
                    Some(v) => v
                        .lumen(&name, time)
                        .await
                        .unwrap_or_else(|_| vec![f32::NAN; v.radius.len()]),
                    None => Vec::new(),
                };
                (id, time, values)
            });
        }
    }

    /// Open the variables the panels show and the window has not opened yet.
    fn open_vars(&mut self) {
        let wanted: Vec<String> = self.doc.panels.iter().map(|p| p.variable.clone()).collect();
        for name in wanted {
            // a mesh's variables are open with it
            if self.vars.contains_key(&name)
                || self.presenter.mesh_var(&name).is_some()
                || self.opening.contains(&name)
                || self.unopened.contains(&name)
            {
                continue;
            }
            // a geometry's raster: its bricks are in memory
            if let Some((bricks, spec)) = self.rasters.get(&name).cloned() {
                match bricks {
                    Ok(bricks) => self.add_var(&name, bricks, spec),
                    Err(why) => {
                        let ctx = self.ctx.clone();
                        self.toasts.add(&ctx, ToastKind::Error, why, 8.0);
                        self.unopened.push(name);
                    }
                }
                continue;
            }
            if let Some(opener) = &self.dataset.opener {
                self.opening.push(name.clone());
                opener(name, self.opened.0.clone());
            } else {
                self.unopened.push(name);
            }
        }
        self.open_mesh_volumes();
    }

    /// Show the variables of the mesh whose volume a panel draws as the bricks of its volume
    /// ([`crate::mesh_bricks`]): made on the loader's threads, or by the mesh worker.
    fn open_mesh_volumes(&mut self) {
        self.presenter
            .set_mesh_volumes_made(crate::mesh::volumes_made(&self.dataset));
        let Some(resampler) = crate::mesh::resampler(&self.dataset, self.mesh_jobs.as_ref()) else {
            return;
        };
        for name in self.presenter.mesh_volumes(&self.doc) {
            if self.vars.contains_key(&name) || self.unopened.contains(&name) {
                continue;
            }
            let opened = crate::mesh::volume_source(
                &self.dataset,
                &self.presenter,
                &name,
                resampler.clone(),
            );
            match opened {
                Some((bricks, spec)) => self.add_var(&name, bricks, spec),
                None => self.unopened.push(name),
            }
        }
    }

    /// What the store's data is: a volume of voxels, or a mesh.
    fn data_noun(&self) -> &'static str {
        if self.dataset.mesh().is_some() {
            "mesh"
        } else {
            "volume"
        }
    }

    /// Whether panel `index` draws data (a raster or a result) under the geometry.
    fn data_under(&self, index: usize) -> bool {
        voxstrata_doc::present::data_under(&self.doc, index)
    }

    /// Whether panel `index` fills the geometry's areas: as asked, else where nothing is drawn
    /// under them (over data they are outlines alone, its colours read true).
    fn areas_filled(&self, index: usize) -> bool {
        voxstrata_doc::present::areas_filled(&self.doc, index)
    }

    /// The opacity panel `index` fills the geometry's areas at; none where it does not.
    fn areas_fill(&self, index: usize) -> Option<f32> {
        let drawn = self.geometry.as_ref().is_some_and(|g| g.has_areas())
            && self.doc.shared.geometry_shown
            && self.areas_filled(index);
        drawn.then(|| voxstrata_doc::present::area_opacity(self.data_under(index)))
    }

    /// What panel `index` draws of the store's data: its volume (of voxels, or a mesh's in the
    /// volume mode), or its mesh.
    fn drawn_noun(&self, index: usize) -> &'static str {
        if let Some(p) = self.doc.panels.get(index) {
            if p.variable.is_empty() && self.geometry.is_some() {
                return "geometry";
            }
            if self.rasters.contains_key(&p.variable) {
                return "raster";
            }
        }
        let volume_of_mesh = self.doc.panels.get(index).is_some_and(|p| {
            p.settings.view == voxstrata_doc::ViewKind::ThreeD
                && p.settings.mode == voxstrata_doc::Mode3d::Volume
                && self.store_3d()
        });
        if volume_of_mesh {
            "volume"
        } else {
            self.data_noun()
        }
    }

    /// The box of the store: of its grid, or of its mesh.
    fn store_bounds(&self) -> (glam::Vec3, glam::Vec3) {
        self.store_box().0
    }

    /// Whether the store is of three dimensions (a grid more than a voxel thick, or a mesh of
    /// tetrahedra).
    fn store_3d(&self) -> bool {
        self.store_box().1
    }

    /// The store's box and whether it is 3D, as the presenter sees it (the window's grid
    /// before a panel shows the store).
    fn store_box(&self) -> ((glam::Vec3, glam::Vec3), bool) {
        self.presenter
            .store_box(&self.doc)
            .unwrap_or_else(|| (self.grid.bounds(), self.grid.dims[2] > 1))
    }

    /// A view state per panel, the 3D panels turned as the first.
    fn fit_views(&mut self) {
        let (lo, hi) = self.store_bounds();
        let n = self.doc.panels.len().max(1);
        self.views.truncate(n);
        while self.views.len() < n {
            let mut view = ViewState::new(lo, hi);
            if let Some(first) = self.views.first() {
                view.follow(first);
            }
            self.views.push(view);
        }
        self.selected = self.selected.min(n - 1);
    }

    /// Ask for the iso-surfaces the panels want and upload those built; forget the oldest
    /// unwanted ones past [`ISO_MESHES`].
    fn update_iso(&mut self, ctx: &egui::Context) {
        let wants = self.presenter.iso_wants(&self.doc);
        // the coarser ones which stand in for those not built yet come first, all of them
        let stand_ins: Vec<IsoWant> = wants
            .iter()
            .filter_map(|want| self.presenter.iso_stand_in(want))
            .collect();
        let wants: Vec<IsoWant> = stand_ins.into_iter().chain(wants).collect();
        let same = |a: &IsoWant, b: &IsoWant| {
            (&a.variable, a.time, a.lod, a.value.to_bits())
                == (&b.variable, b.time, b.lod, b.value.to_bits())
        };
        for want in &wants {
            if self.iso_meshes.iter().any(|(w, _)| same(w, want)) {
                continue;
            }
            if let Some(source) = self.presenter.source(&want.variable).cloned() {
                self.iso_jobs.ask(want, source, self.triangle_limit);
            }
        }
        for (want, result) in self.iso_jobs.take() {
            match result {
                Ok(surface) => {
                    let mesh = self.next_mesh;
                    self.next_mesh += 1;
                    self.stage.add_mesh(mesh, &surface.mesh);
                    self.presenter.set_iso(
                        &want,
                        IsoDrawn {
                            mesh,
                            triangles: surface.mesh.triangles() as u32,
                            complete: surface.complete,
                            span: surface.span,
                        },
                    );
                    self.iso_meshes.push((want, mesh));
                }
                Err(e) => self.toasts.add(
                    ctx,
                    ToastKind::Error,
                    format!("The iso-surfaces could not be drawn ({e})."),
                    6.0,
                ),
            }
        }
        while self.iso_meshes.len() > ISO_MESHES {
            let Some(i) = self
                .iso_meshes
                .iter()
                .position(|(w, _)| !wants.iter().any(|want| same(w, want)))
            else {
                break;
            };
            let (want, mesh) = self.iso_meshes.remove(i);
            self.stage.remove_mesh(mesh);
            self.presenter.forget_iso(&want);
        }
    }

    /// Whether panel `index`'s variable is the same at every time.
    fn steady(&self, index: usize) -> bool {
        let variable = self.doc.panels.get(index).map(|p| p.variable.as_str());
        self.dataset
            .fields
            .iter()
            .find(|f| Some(f.name.as_str()) == variable)
            .is_some_and(|f| {
                use voxstrata_data::ImageKind;
                matches!(
                    f.kind,
                    ImageKind::Property | ImageKind::Tags | ImageKind::Domain
                )
            })
    }

    /// The colour scale of panel `index`.
    fn scale(&self, index: usize) -> Scale {
        self.presenter.scale(&self.doc, index).unwrap_or_default()
    }

    /// The mode of the 3D panels (the first panel's: they share it).
    fn mode(&self) -> Mode3d {
        self.doc
            .panels
            .first()
            .map_or(Mode3d::Cutaway, |p| p.settings.mode)
    }

    /// Give each panel whose 3D mode its store cannot draw (a document given in the volume mode
    /// on a mesh, or in the iso or volume mode on a flat store) the cutaway, which every store
    /// has: its controls show what it draws. Only what is known for certain says so: a voxel
    /// panel whose variable is not open yet (opening, failed or just chosen) keeps its mode.
    fn modes_allowed(&mut self) {
        let mesh = self.presenter.mesh_box().is_some();
        for i in 0..self.doc.panels.len() {
            if !mesh
                && self
                    .presenter
                    .source(&self.doc.panels[i].variable)
                    .is_none()
            {
                continue;
            }
            let setting = match self.doc.panels[i].settings.mode {
                Mode3d::Cutaway => continue,
                Mode3d::Iso => voxstrata_doc::present::Setting::Iso,
                Mode3d::Volume => voxstrata_doc::present::Setting::Volume,
            };
            if self.presenter.caps(&self.doc, i).reason(setting).is_some() {
                self.doc.panels[i].settings.mode = Mode3d::Cutaway;
            }
        }
    }

    /// Show the 3D panels in `mode`.
    fn set_mode(&mut self, mode: Mode3d) {
        for panel in &mut self.doc.panels {
            panel.settings.mode = mode;
        }
    }

    /// The colour map of panel `index`.
    fn colormap(&self, index: usize) -> Colormap {
        self.presenter.colormap(&self.doc, index)
    }

    /// Show field `name` in the selected panel (its variable switched in place).
    fn switch_field(&mut self, name: &str) {
        let index = self.selected.min(self.doc.panels.len().saturating_sub(1));
        if let Some(panel) = self.doc.panels.get_mut(index)
            && panel.variable != name
        {
            panel.variable = name.to_owned();
            panel.settings.range = Default::default();
            panel.settings.iso = Default::default();
        }
    }

    /// The colour bar's label of panel `index`: its variable and units.
    fn label(&self, index: usize) -> String {
        let Some(panel) = self.doc.panels.get(index) else {
            return String::new();
        };
        let units = self
            .dataset
            .fields
            .iter()
            .find(|f| f.name == panel.variable)
            .map(|f| f.units.clone())
            .unwrap_or_default();
        // ("1": a ratio, of no units)
        if units.is_empty() || units == "1" {
            panel.variable.clone()
        } else {
            format!("{} [{units}]", panel.variable)
        }
    }

    /// The colours of panel `index`'s map.
    fn sample(&self, index: usize) -> impl Fn(f32) -> Color32 + use<> {
        let map = self.colormap(index);
        move |t| color(map.sample(t))
    }

    /// Upload the bricks that arrived; report the ones that failed once each.
    fn receive(&mut self, ctx: &egui::Context) {
        self.open_vars();
        let now = ctx.input(|i| i.time);
        for (id, name, sample) in self.samples.receive(now) {
            if self.vars.get(&name) == Some(&id) {
                self.presenter.set_sample(&name, sample);
            }
        }
        if let Some(due) = self.samples.next_due() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((due - now).max(0.0)));
        }
        while let Ok(exported) = self.exports.1.try_recv() {
            match exported {
                Ok((path, name)) => {
                    let said = inputs::saved_at(&path, &name);
                    self.toasts.add(ctx, ToastKind::Success, said, 6.0);
                }
                Err(why) => self.toasts.add(
                    ctx,
                    ToastKind::Error,
                    format!("The export failed: {why}."),
                    8.0,
                ),
            }
        }
        while let Ok(opened) = self.opened.1.try_recv() {
            match opened {
                Ok(dataset) => {
                    self.opening.retain(|n| *n != dataset.field);
                    if let Some(source) = dataset.bricks() {
                        self.add_var(&dataset.field.clone(), source, dataset.spec);
                    }
                }
                Err(e) => {
                    // the variables asked for are not asked for again
                    self.unopened.append(&mut self.opening);
                    self.toasts.add(ctx, ToastKind::Error, e, 6.0);
                }
            }
        }
        while let Ok((asked, address, added)) = self.geometry_added.1.try_recv() {
            self.geometry_adding = self.geometry_adding.saturating_sub(1);
            // (one asked for since takes its place, whichever is made first)
            if asked != self.geometry_asked {
                continue;
            }
            match added {
                Ok(made) => {
                    self.show_geometry(Arc::new(made));
                    self.doc.geometry = Some(address);
                }
                Err(why) => self.toasts.add(ctx, ToastKind::Error, why, 8.0),
            }
        }
        // a slide opened while a geometry is being added waits for its frame
        if self.geometry_adding == 0 {
            while let Ok((asked, address, added)) = self.slide_added.1.try_recv() {
                self.slide_adding = self.slide_adding.saturating_sub(1);
                if asked != self.slide_asked {
                    continue;
                }
                match added {
                    Ok(opened) => self.show_opened_slide(ctx, address, opened),
                    Err(why) => self.toasts.add(ctx, ToastKind::Error, why, 8.0),
                }
            }
        }
        if !self.opening.is_empty() {
            // the browser opens a field over the network: look again soon
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        self.uploads = self.stage.receive();
        // the atlas shrinks as FEM surfaces take its bytes (a geometry's areas, a mesh's): the
        // presenter shares among the panels what it holds now
        self.presenter.set_atlas_slots(self.stage.atlas_slots());
        self.uploads_total += u64::from(self.uploads);
        if let Some(why) = self.stage.worker_failed()
            && !self.worker_failure_told
        {
            self.worker_failure_told = true;
            let text = format!("The panels can no longer be drawn: {why}");
            self.toasts.add(ctx, ToastKind::Error, text, 8.0);
        }
        let tiles_failed = self.stage.tiles_failed();
        if tiles_failed.is_empty() {
            self.tiles_failure_told = false;
        } else if !self.tiles_failure_told
            && let Some(slide) = &self.slide
        {
            self.tiles_failure_told = true;
            let (_, _, why) = &tiles_failed[0];
            let subject = format!("Tiles of the slide {}", slide.slide.name);
            let said = voxstrata_doc::said::unread(&subject, why);
            let text = format!(
                "{} Hide the slide and show it again to read them again.",
                said.trim_end()
            );
            self.toasts.add(ctx, ToastKind::Error, text, 8.0);
        }
        let failed = self.stage.failed();
        if failed.is_empty() {
            self.failure_told = false;
        } else if !self.failure_told {
            self.failure_told = true;
            let (_, _, why) = &failed[0];
            if matches!(why, voxstrata_data::DataError::MadeAgain) {
                // its server says the store was made again: its metadata is read, and it is
                // opened again
                self.refresh.ask();
                return;
            }
            self.toasts.add(
                ctx,
                ToastKind::Error,
                voxstrata_doc::said::unread("Some bricks", why),
                8.0,
            );
        }
    }

    /// Read again what could not be read: the bricks, the mesh's pieces and values, the
    /// probe's values and the points' courses.
    fn retry_failed(&mut self) {
        self.stage.retry_failed();
        self.samples.retry_failed();
        self.presenter.retry_mesh();
        self.points.probe.retry();
        self.points.courses.retry();
        self.unopened.clear();
    }

    /// Read variable `name`, which could not be opened, again.
    fn open_unopened(&mut self, name: &str) {
        self.unopened.retain(|n| n != name);
        self.ctx.request_repaint();
    }

    /// Ask for the bricks the views need, coarse first, the newest list replacing the last;
    /// while playing, the same bricks of the times ahead as far as the atlas holds them.
    fn request(&mut self, ctx: &egui::Context) {
        if let Some(due) = self.stage.next_due() {
            ctx.request_repaint_after(due);
        }
        // the bricks that failed for good are not wished for (until asked to read them again)
        let failed: std::collections::HashSet<(VolumeId, BrickKey)> = self
            .stage
            .failed()
            .into_iter()
            .map(|(v, k, _)| (v, k))
            .collect();
        // the times written so far, by volume: a later time is not asked for (the store is
        // being written; its bricks come once they are)
        let written: std::collections::HashMap<VolumeId, u32> = self
            .vars
            .iter()
            .filter_map(|(name, &id)| Some((id, self.presenter.source(name)?.written())))
            .collect();
        let is_written =
            |volume: VolumeId, key: BrickKey| written.get(&volume).is_none_or(|&w| key.time < w);
        // a brick of a level its time does not hold (the store writes its finest levels at some
        // times only) is the brick of the finest level holding it
        let sources = self.volume_sources();
        let held = |volume: VolumeId, key: BrickKey| held_in(&sources, volume, key);
        // the panels' wishes of this frame, coarse first, without what the atlas holds
        let mut keys: Vec<(VolumeId, BrickKey)> = Vec::new();
        for (volume, key) in std::mem::take(&mut self.wanted) {
            let key = held(volume, key);
            if !keys.contains(&(volume, key))
                && is_written(volume, key)
                && !failed.contains(&(volume, key))
                && !self.stage.is_resident(volume, key)
            {
                keys.push((volume, key));
            }
        }
        keys.sort_by_key(|(_, k)| std::cmp::Reverse(k.level));
        self.requests = keys.len();
        let mut requests: Vec<Request> = keys
            .into_iter()
            .map(|(volume, key)| Request {
                key,
                source: volume,
                priority: Priority::Visible,
            })
            .collect();
        if self.playback.playing {
            // the bricks shown now, of the times ahead, of every variable shown
            let volumes = self.shown_volumes();
            let shown: Vec<(VolumeId, BrickKey)> = volumes
                .iter()
                .flat_map(|&v| {
                    self.stage
                        .resident_keys(v, self.time as u32)
                        .into_iter()
                        .map(move |k| (v, k))
                })
                .collect();
            let slots = u64::from(self.stage.atlas_slots());
            let free = slots.saturating_sub(shown.len() as u64);
            let per_time = shown.len().max(1) as u64;
            for (n, t) in self.playback.ahead(free, per_time).into_iter().enumerate() {
                for &(volume, key) in &shown {
                    let key = held(volume, BrickKey { time: t, ..key });
                    if is_written(volume, key)
                        && !self.stage.is_resident(volume, key)
                        && !requests.iter().any(|r| r.source == volume && r.key == key)
                    {
                        requests.push(Request {
                            key,
                            source: volume,
                            priority: Priority::Prefetch(n as u8),
                        });
                    }
                }
            }
        }
        let written = written.into_iter().collect();
        self.stage.request(requests, written);
    }

    /// The times the atlas holds of the first variable shown, as the timeline marks them: all
    /// of it (from the finest level the store holds at that time), and coarser only.
    fn loaded_times(&self) -> (Vec<usize>, Vec<usize>) {
        let (mut resident, mut coarse) = (Vec::new(), Vec::new());
        let first = self.shown_volumes().first().copied().unwrap_or_default();
        let source = self.volume_sources().remove(&first);
        for (time, finest) in self.stage.resident_times(first) {
            let held = source.as_ref().map_or(0, |s| s.finest_level(time));
            if finest <= held {
                resident.push(time as usize);
            } else {
                coarse.push(time as usize);
            }
        }
        (resident, coarse)
    }

    /// The source of each volume.
    fn volume_sources(&self) -> std::collections::HashMap<VolumeId, Arc<dyn BrickSource>> {
        self.vars
            .iter()
            .filter_map(|(name, &id)| Some((id, self.presenter.source(name)?.clone())))
            .collect()
    }

    /// The volumes of the variables the panels show.
    fn shown_volumes(&self) -> Vec<VolumeId> {
        let mut out: Vec<VolumeId> = self
            .doc
            .panels
            .iter()
            .filter_map(|p| self.vars.get(&p.variable).copied())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// A frame of playback: the next time once its bricks arrived (the bricks shown now, at
    /// their levels) and what the mesh draws then is made.
    fn play(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.playback.count = self.times.len() as u32;
        self.playback.time = self.time as u32;
        // the document holds looping and the speed: a link's, the session's, the timeline's
        self.playback.looping = self.doc.shared.loop_;
        self.playback.speed = self.doc.shared.speed;
        // nobody sees a window minimised or occluded, nor a page hidden (eframe tells the Page
        // Visibility API's hidden as occluded): playback waits. eframe runs no ui pass for such
        // a window, so playback (in the ui pass) waits there anyway, but a ui pass run all the
        // same (for a screenshot natively, or a test's) holds it too. A run followed does not
        // wait: `logic` follows it
        self.playback.hidden = ctx.input(|i| {
            let v = i.viewport();
            v.minimized == Some(true) || v.occluded == Some(true)
        });
        let shown: Vec<(VolumeId, BrickKey)> = self
            .shown_volumes()
            .into_iter()
            .flat_map(|v| {
                self.stage
                    .resident_keys(v, self.time as u32)
                    .into_iter()
                    .map(move |k| (v, k))
            })
            .collect();
        // what the mesh draws at the next time, asked for as soon as this one is shown
        let next = self
            .playback
            .playing
            .then(|| self.playback.next())
            .flatten();
        let mesh = next.and_then(|t| self.presenter.mesh_ready(t));
        let stage = &self.stage;
        let sources = self.volume_sources();
        // the bricks shown now, at the time `t`, of the level it holds
        let ready = |t: u32| {
            (mesh.is_some() || !shown.is_empty())
                && mesh.unwrap_or(true)
                && shown.iter().all(|&(v, k)| {
                    stage.is_resident(v, held_in(&sources, v, BrickKey { time: t, ..k }))
                })
        };
        if let Step::Advance(t) = self.playback.tick(now, ready) {
            self.time = t as usize;
        }
        self.play_note = self.playback.note();
    }

    fn commands(&self) -> Vec<Command> {
        let mut out = vec![
            Command::new("view.reset", "View", "Reset cameras"),
            Command::new("link.copy", "View", "Copy link of this view"),
            Command::new("play.toggle", "Time", "Play or pause").shortcut("Space"),
            Command::new("time.first", "Time", "First time"),
            Command::new("time.last", "Time", "Last time"),
            Command::new("data.retry", "Data", "Read the data that failed again"),
            Command::new("data.totals", "Data", "Read the totals again"),
            Command::new(
                "data.refresh",
                "Data",
                "Read the store again (its times written)",
            ),
            Command::new("mode.cutaway", "Rendering", "Cutaway"),
            Command::new("mode.composite", "Rendering", "Volume rendering"),
            Command::new(
                "mode.mip",
                "Rendering",
                "Maximum intensity projection (MIP)",
            ),
            Command::new("view.bounds", "View", "Show or hide the bounds"),
            Command::new("view.data", "View", "Show or hide the data"),
            Command::new("panel.left", "Window", "Show or hide the data panel").shortcut("Ctrl B"),
            Command::new("panel.right", "Window", "Show or hide the inspector").shortcut("Ctrl I"),
        ];
        #[cfg(not(target_arch = "wasm32"))]
        out.extend([
            Command::new("file.export_picture", "File", "Export picture (PNG)"),
            Command::new(
                "file.export_movie",
                "File",
                "Export movie of every time (MP4)",
            ),
        ]);
        // (the categorical map is an image of states' own, never chosen)
        for map in Colormap::ALL
            .into_iter()
            .filter(|m| *m != Colormap::Categorical)
        {
            out.push(Command::new(
                &format!("colormap.{}", map.label()),
                "Rendering",
                &format!("Colour map {}", map.label()),
            ));
        }
        for kind in ThemeKind::ALL {
            out.push(Command::new(
                &format!("theme.{kind:?}"),
                "Window",
                &format!("Theme {}", kind.label()),
            ));
        }
        if self.has_record() {
            out.push(Command::new("data.about", "Data", crate::about::TITLE));
        }
        if self.dataset.opener.is_some() {
            for f in &self.dataset.fields {
                out.push(Command::new(
                    &format!("field.{}", f.name),
                    "Data",
                    &format!("Show field {}", f.name),
                ));
            }
        }
        out
    }

    /// Play or pause at `now` (s): at the end with looping off, play shows the first time.
    fn toggle_play(&mut self, now: f64) {
        self.playback.time = self.time as u32;
        self.playback.count = self.times.len() as u32;
        self.playback.toggle(now);
        self.time = self.playback.time as usize;
    }

    /// Show time `t` (chosen by the user): playback's beat starts again from it.
    fn show_time(&mut self, t: usize, now: f64) {
        self.time = t.min(self.times.len().saturating_sub(1));
        self.playback.show(self.time as u32, now);
    }

    fn run(&mut self, ctx: &egui::Context, id: &str) {
        let now = ctx.input(|i| i.time);
        match id {
            "view.reset" => {
                self.views.iter_mut().for_each(ViewState::reset);
                self.doc.shared.view2d = None;
            }
            "view.bounds" => self.doc.shared.bounds_shown = !self.doc.shared.bounds_shown,
            "view.data" => self.doc.shared.data_shown = !self.doc.shared.data_shown,
            "play.toggle" => self.toggle_play(now),
            "link.copy" => self.copy_asked = true,
            "time.first" => self.show_time(0, now),
            "time.last" => self.show_time(self.times.len().saturating_sub(1), now),
            "data.retry" => self.retry_failed(),
            "data.totals" => self.totals.retry(),
            "data.refresh" => self.refresh.ask(),
            "data.about" => self.about_open = !self.about_open,
            #[cfg(not(target_arch = "wasm32"))]
            "file.export_picture" => self.export_asked = Some(false),
            #[cfg(not(target_arch = "wasm32"))]
            "file.export_movie" => self.export_asked = Some(true),
            "mode.cutaway" => self.set_mode(Mode3d::Cutaway),
            "mode.composite" => {
                self.doc.shared.volume.projection = Projection::Composite;
                self.set_mode(Mode3d::Volume);
            }
            "mode.mip" => {
                self.doc.shared.volume.projection = Projection::Maximum;
                self.set_mode(Mode3d::Volume);
            }
            "panel.left" if self.narrow => {
                self.narrow_left = !self.narrow_left;
                self.narrow_right = false;
            }
            "panel.right" if self.narrow => {
                self.narrow_right = !self.narrow_right;
                self.narrow_left = false;
            }
            "panel.left" => self.show_left = !self.show_left,
            "panel.right" => self.show_right = !self.show_right,
            _ => {
                if let Some(name) = id.strip_prefix("colormap.") {
                    if let Some(map) = Colormap::ALL.into_iter().find(|m| m.label() == name)
                        && let Some(panel) = self.doc.panels.get_mut(self.selected)
                    {
                        panel.settings.colormap = map.into();
                    }
                } else if let Some(name) = id.strip_prefix("theme.") {
                    if let Some(kind) = ThemeKind::ALL
                        .into_iter()
                        .find(|k| format!("{k:?}") == name)
                    {
                        self.theme_kind = kind;
                        self.doc.shared.theme = Some(link::theme_of(kind));
                        set_theme(ctx, kind);
                    }
                } else if let Some(name) = id.strip_prefix("field.") {
                    self.switch_field(name);
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |key, modifiers| {
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
        };
        if pressed(Key::B, Modifiers::COMMAND) {
            self.run(ctx, "panel.left");
        }
        if pressed(Key::I, Modifiers::COMMAND) {
            self.run(ctx, "panel.right");
        }
        // (Home is a view's own key, where it has the focus or the pointer rests on it:
        // `crate::input`)
    }

    // --- views ------------------------------------------------------------------------------

    /// Forget the textures egui shows of the panels (the panels changed places).
    fn reset_textures(&mut self) {
        for view in &mut self.views {
            if let Some((id, _)) = view.texture.take() {
                self.egui_renderer.write().free_texture(&id);
            }
        }
    }

    /// How the volume views draw: the store's own look, with what the document sets.
    fn volume_look(&self) -> VolumeLook {
        self.presenter.look.volume.with(&self.doc.shared.volume)
    }

    /// Keep in the document what `look`, of the controls, changes of the look shown: what is
    /// the store's own is not named by a link.
    fn set_volume_look(&mut self, look: VolumeLook) {
        let (shown, own) = (self.volume_look(), self.presenter.look.volume);
        let set = &mut self.doc.shared.volume;
        if look.opacity != shown.opacity {
            set.opacity = (look.opacity != own.opacity).then_some(look.opacity);
        }
        if look.density != shown.density {
            set.density = (look.density != own.density).then_some(look.density);
        }
        if look.step != shown.step {
            set.step = (look.step != own.step).then_some(look.step);
        }
    }

    /// Forget the panels' views and the textures egui shows of them.
    fn drop_views(&mut self) {
        self.reset_textures();
        self.views.clear();
    }
}

fn empty_state(ui: &mut Ui, icon: &str, title: &str, body: &str) {
    let t = theme_in(ui);
    let p = t.palette;
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(icon).size(28.0).color(p.muted));
        ui.add_space(6.0);
        ui.label(text(title, weight::SEMIBOLD));
        ui.label(RichText::new(body).color(p.muted).size(t.text.small));
    });
}

/// Why the geometry at `address` is not added to a window which shows the geometry `shown`
/// alone.
fn geometry_alone_refusal(address: &str, shown: &str) -> String {
    format!(
        "The geometry {address} could not be added: this window shows the geometry {shown} \
         alone, and a geometry is added over a result. Open the result, then add the geometry \
         over it."
    )
}

/// The geometry store at `address` (a directory, or a URL read with `token`), made to lie over
/// a store of the variables `taken` in the frame of `slide`; or why it does not.
async fn open_geometry(
    address: String,
    token: Option<Credential>,
    taken: Vec<String>,
    slide: Option<contracts::Slide>,
) -> Result<crate::geometry::Made, String> {
    let failed = |why: &str| {
        format!(
            "The geometry {address} could not be added: {}.",
            why.trim_end_matches('.')
        )
    };
    let http = address.starts_with("http://") || address.starts_with("https://");
    let store: Arc<dyn voxstrata_io::zarr3::Store> = if http {
        Arc::new(voxstrata_io::zarr3::HttpStore::new(&address, token.clone()))
    } else {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Arc::new(voxstrata_io::zarr3::FsStore::new(std::path::Path::new(
                &address,
            )))
        }
        #[cfg(target_arch = "wasm32")]
        {
            return Err(failed(
                "the browser reads a store over HTTP only (http://…)",
            ));
        }
    };
    let not_geometry = |what: &str| {
        failed(&format!(
            "it is {what}, not a geometry store. Add the geometry voxstrata import wrote \
             (geometry/1)"
        ))
    };
    let store = match voxstrata_io::open_any(store).await {
        Ok(voxstrata_io::Opened::Geometry(store)) => store,
        Ok(voxstrata_io::Opened::Mesh(_)) => return Err(not_geometry("a result (result/4)")),
        Ok(voxstrata_io::Opened::Voxels(_)) => return Err(not_geometry("a result (result/5)")),
        Err(e) => return Err(failed(&e.to_string())),
    };
    if let Some(why) = crate::geometry::frame_refusal(store.frame_slide(), slide.as_ref()) {
        return Err(why);
    }
    let name = if http {
        crate::dataset::store_name(&address)
    } else {
        std::path::Path::new(&address)
            .file_name()
            .map_or_else(|| address.clone(), |n| n.to_string_lossy().into_owned())
    };
    let at = http.then(|| (address.clone(), token));
    Ok(crate::geometry::Made::of(&name, store, at, &taken))
}

/// The adapter in the status bar: its name and its API (a browser names no adapter).
pub(crate) fn adapter_label(name: &str, backend: wgpu::Backend) -> String {
    let api = match backend {
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::Dx12 => "DirectX 12",
        wgpu::Backend::Gl => "OpenGL",
        wgpu::Backend::BrowserWebGpu => "WebGPU",
        wgpu::Backend::Noop => "no GPU",
    };
    if name.is_empty() {
        api.to_owned()
    } else {
        format!("{name} \u{00b7} {api}")
    }
}

/// The text of an iso level's field: 3 significant digits, or as many more as say it exactly
/// (2.00, 0.900, 4.991), in fixed point.
fn level_text(v: f32) -> String {
    for digits in 3..=9 {
        let r = voxstrata_pipeline::iso::to_precision(f64::from(v), digits);
        if r as f32 == v || digits == 9 {
            let exponent = if r == 0.0 {
                0
            } else {
                r.abs().log10().floor() as i32
            };
            let decimals = (digits as i32 - 1 - exponent).max(0) as usize;
            return format!("{r:.decimals$}");
        }
    }
    v.to_string()
}

/// Brick `key` of `volume`, of the level its time holds (see [`held_key`]).
fn held_in(
    sources: &std::collections::HashMap<VolumeId, Arc<dyn BrickSource>>,
    volume: VolumeId,
    key: BrickKey,
) -> BrickKey {
    match sources.get(&volume) {
        Some(source) => held_key(key, source.finest_level(key.time)),
        None => key,
    }
}

/// Brick `key`, or where its time holds no level finer than `finest`, the brick of level
/// `finest` holding its voxels.
fn held_key(key: BrickKey, finest: u8) -> BrickKey {
    if key.level >= finest {
        return key;
    }
    let up = finest - key.level;
    BrickKey {
        level: finest,
        brick: key.brick.map(|b| b >> up),
        ..key
    }
}

#[cfg(test)]
mod tests {
    use super::{adapter_label, level_text};

    #[test]
    fn an_iso_level_shows_three_digits_or_as_many_as_say_it() {
        assert_eq!(level_text(2.0), "2.00");
        assert_eq!(level_text(0.9), "0.900");
        assert_eq!(level_text(4.991), "4.991");
        assert_eq!(level_text(178.0), "178");
        assert_eq!(level_text(5.62), "5.62");
        assert_eq!(level_text(1234.0), "1234");
    }

    #[test]
    fn the_status_bar_names_the_adapter_and_its_api() {
        assert_eq!(adapter_label("", wgpu::Backend::BrowserWebGpu), "WebGPU");
        assert_eq!(
            adapter_label("llvmpipe", wgpu::Backend::Vulkan),
            "llvmpipe \u{00b7} Vulkan"
        );
    }
}
