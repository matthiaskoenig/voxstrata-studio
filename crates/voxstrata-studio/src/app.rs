//! The main window: title bar, data panel, docked views, inspector, timeline and status bar.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, mpsc};

use crate::legend::{LegendPlace, LegendShown};
use egui::{Color32, Frame, Key, KeyboardShortcut, Modifiers, Panel, RichText, Stroke, Ui, vec2};
use egui_tiles::{Behavior, SimplificationOptions, TileId, Tiles, Tree, UiResponse};
use voxstrata_doc::present::{
    Clearance, IsoDrawn, IsoWant, MESH_TUBES, PanelNote, Presenter, Sources, VesselTrees, ViewPort,
    VolumeLook,
};
use voxstrata_doc::{
    Document, Iso, Mode3d, Panel as DocPanel, PanelSettings, Projection, ViewKind as PanelView,
};
use voxstrata_kernels::Kernels;
use voxstrata_pipeline::iso::{IsoBuilder, triangle_limit};
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use voxstrata_render::{Colormap, Gpu, LayerKind, MeshId, Scale, VolumeId, VolumeMode};
use voxstrata_ui::widgets::{
    Colorbar, Command, CommandPalette, Corner, ListRow, OVERLAY_INSET, RowState, Timeline,
    TimelineAction, ToastKind, Toasts, ValueSlider, field, format_value, icon_button, kbd,
    over_view, overlay, overlay_rect, pill, primary_button, scale_bar, scale_bar_backed, section,
    segmented, switch,
};
use voxstrata_ui::{ThemeKind, icons, set_theme, text, theme, theme_in, weight};

use crate::dataset::Dataset;
use crate::iso_jobs::IsoJobs;
use crate::playback::{Playback, Step};
use crate::probe::Aim;
use crate::stage::{Link, Stage};
use crate::views::{ScaleController, ViewState, full_uv, pixels};
use crate::{panel2d, slice_bar};
use points::Points;
pub(crate) use points::axis_label;
use voxstrata_data::schedule::{Priority, Request};
use voxstrata_data::volume::BrickSource;
use voxstrata_data::{Credential, Keyring};

#[cfg(not(target_arch = "wasm32"))]
mod export;
mod host;
mod inputs;
mod link;
mod link_pins;
mod occlusion;
mod points;
pub use host::Told;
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

    /// The window for the result store at `path` (field `field`, or its first).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(
        cc: &eframe::CreationContext<'_>,
        path: &std::path::Path,
        field: Option<&str>,
    ) -> Result<StudioApp, String> {
        StudioApp::new(cc, Dataset::open(path, field)?)
    }

    /// Save the exports into `dir` (else into a folder the reader chooses at each).
    pub fn with_export_dir(mut self, dir: std::path::PathBuf) -> StudioApp {
        self.base.export_dir = Some(dir);
        self
    }

    /// Save a picture of the window to `path` once every brick arrived, report the time that
    /// took, and close.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn screenshot_when_settled(mut self, path: std::path::PathBuf) -> StudioApp {
        self.screenshot = Some((path, std::time::Instant::now(), false));
        self
    }

    /// Measure the window: the time from `started` (the process's start) to the first settled
    /// picture, then for `seconds` the 3D
    /// views of every panel turning (a quarter turn a second) while the times play; print the
    /// result as one JSON line and close.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn bench_when_settled(mut self, seconds: f64, started: std::time::Instant) -> StudioApp {
        self.bench = Some(Bench {
            seconds,
            started,
            first: None,
            running: None,
            last: None,
        });
        self
    }

    /// The benchmark's result, once measured.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn bench_report(&self) -> Option<&serde_json::Value> {
        self.bench_report.as_ref()
    }

    /// Wait at most `within` for the window to settle before a screenshot or a benchmark
    /// ([`SETTLE_WITHIN`] unless given): past it they give up, say why, and close the window.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn settle_within(mut self, within: std::time::Duration) -> StudioApp {
        self.settle_within = within;
        self
    }

    /// Tell `pulse` that the window opened, and of every frame it draws: a watchdog
    /// ([`crate::watchdog::watch`]) then ends a screenshot or a benchmark whose window is not
    /// drawn, which the window itself cannot tell.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn watched(mut self, pulse: std::sync::Arc<crate::watchdog::Pulse>) -> StudioApp {
        pulse.opened(std::time::Instant::now());
        self.pulse = Some(pulse);
        self
    }

    /// Why a screenshot or a benchmark gave up (the window did not settle in time), if one did.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn gave_up(&self) -> Option<&str> {
        self.gave_up.as_deref()
    }

    /// Give up on a screenshot or a benchmark, `lost` saying what is not done: say why, and
    /// close the window.
    #[cfg(not(target_arch = "wasm32"))]
    fn give_up(&mut self, ctx: &egui::Context, lost: &str) {
        let why = format!(
            "The window did not settle within {} s, {lost} (--wait sets how long to wait). \
             Still busy: {}.",
            self.settle_within.as_secs_f64(),
            self.unsettled()
        );
        eprintln!("{why}");
        let _ = GAVE_UP.set(why.clone());
        self.gave_up = Some(why);
        self.screenshot = None;
        self.bench = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run_bench(&mut self, ctx: &egui::Context) {
        let settled = self.settled();
        let Some(bench) = &mut self.bench else {
            return;
        };
        let now = std::time::Instant::now();
        ctx.request_repaint();
        if bench.first.is_none() {
            if !settled && bench.started.elapsed() >= self.settle_within {
                self.give_up(ctx, "so nothing was measured");
                return;
            }
            if settled {
                bench.first = Some(bench.started.elapsed().as_secs_f64());
                bench.running = Some((now, Vec::new(), Vec::new()));
                let s = self.st_mut();
                for panel in &mut s.doc.panels {
                    panel.settings.view = PanelView::ThreeD;
                }
                let t = ctx.input(|i| i.time);
                if !s.playback.playing {
                    s.toggle_play(t);
                }
            }
            return;
        }
        let interval = bench.last.map(|l| (now - l).as_secs_f64() * 1e3);
        bench.last = Some(now);
        let Some((since, frames, shown)) = &mut bench.running else {
            return;
        };
        frames.extend(interval);
        let elapsed = (now - *since).as_secs_f64();
        let (seconds, first) = (bench.seconds, bench.first.unwrap_or(0.0));
        let done = elapsed >= seconds;
        let mut frames = std::mem::take(frames);
        let mut shown = std::mem::take(shown);
        let s = self.st_mut();
        shown.push(s.time);
        for view in &mut s.views {
            view.keep_turning(std::f32::consts::FRAC_PI_2);
        }
        if !done {
            if let Some(Bench {
                running: Some((_, f, t)),
                ..
            }) = &mut self.bench
            {
                *f = frames;
                *t = shown;
            }
            return;
        }
        frames.sort_by(f64::total_cmp);
        let at = |q: f64| frames[((frames.len() - 1) as f64 * q).round() as usize];
        let steps = shown.windows(2).filter(|w| w[0] != w[1]).count();
        let rss_mib = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("VmHWM:"))
                    .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<f64>().ok())
            })
            .map(|kib| kib / 1024.0);
        let size = ctx.input(|i| i.viewport_rect().size() * i.pixels_per_point);
        let report = serde_json::json!({
            "adapter": s.adapter.clone(),
            "window_px": [size.x.round(), size.y.round()],
            "first_picture_s": first,
            "seconds": elapsed,
            "frames": frames.len(),
            "fps": frames.len() as f64 / elapsed,
            "frame_ms": { "p50": at(0.5), "p90": at(0.9), "p99": at(0.99), "max": at(1.0) },
            "playback": { "speed_per_s": s.playback.speed, "steps_per_s": steps as f64 / elapsed },
            "peak_rss_mib": rss_mib,
        });
        println!("{report}");
        self.bench = None;
        self.bench_report = Some(report);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn take_screenshot(&mut self, ctx: &egui::Context) {
        let settled = self.settled();
        let Some((path, started, requested)) = &mut self.screenshot else {
            return;
        };
        if *requested {
            return;
        }
        if !settled {
            if started.elapsed() >= self.settle_within {
                self.give_up(ctx, "so no picture was saved");
                return;
            }
            ctx.request_repaint();
            return;
        }
        *requested = true;
        let (path, seconds) = (path.clone(), started.elapsed().as_secs_f64());
        let window = ctx.clone();
        ctx.request_screenshot(move |shot| {
            let [w, h] = shot.resolution();
            let bytes: Vec<u8> = shot.pixels().iter().flat_map(|c| c.to_array()).collect();
            match image::RgbaImage::from_raw(w as u32, h as u32, bytes).map(|i| i.save(&path)) {
                Some(Ok(())) => println!("settled in {seconds:.2} s; saved {}", path.display()),
                _ => eprintln!("the picture could not be saved to {}", path.display()),
            }
            window.send_viewport_cmd(egui::ViewportCommand::Close);
            window.request_repaint();
        });
        ctx.request_repaint();
    }

    /// How many pictures of panels egui's renderer holds (for tests: none of a panel gone stays).
    pub fn pictures_held(&self) -> usize {
        let renderer = self.base.egui_renderer.read();
        (0..1024)
            .filter(|id| renderer.texture(&egui::TextureId::User(*id)).is_some())
            .count()
    }

    /// Whether every brick the views asked for has arrived and nothing moves (for tests and
    /// screenshots).
    pub fn settled(&self) -> bool {
        self.opening.is_none()
            && self.folders.in_flight() == 0
            && self.server.as_ref().is_none_or(|v| !v.busy())
            && self.studio.as_ref().is_none_or(Studio::settled)
    }

    /// What keeps the window from settling, for a test that waited too long.
    pub fn unsettled(&self) -> String {
        if self.studio.is_none() {
            return format!(
                "no store open; opening {}, server busy {}",
                self.opening.is_some(),
                self.server.as_ref().is_some_and(|v| v.busy())
            );
        }
        format!(
            "requests {}, opening {:?}, {}, atlas {}/{}, \
             playing {}, spinning {}, iso busy {}, points ({}), lumen reads {}, samples {}, flow busy {}, \
             totals busy {}, adapter {}",
            self.st().requests,
            self.st().opening,
            self.st().stage.report(),
            self.st().stage.atlas_used(),
            self.st().stage.atlas_slots(),
            self.st().playback.playing,
            self.st().views.iter().any(ViewState::spinning),
            self.st().iso_jobs.busy(),
            self.st().points.report(),
            self.st().lumen_reads.in_flight(),
            self.st().samples.pending(),
            self.st().flow.busy(),
            self.st().totals.busy(),
            self.st().adapter,
        ) + &format!(
            ", mesh busy {}, mesh settled {}, refresh busy {}, opening {}, server busy {}",
            self.st()
                .mesh_jobs
                .as_ref()
                .is_some_and(crate::mesh::MeshJobs::busy),
            self.st().presenter.mesh_settled(),
            self.st().refresh.busy(),
            self.opening.is_some(),
            self.server.as_ref().is_some_and(|v| v.busy())
        )
    }

    /// The variable of the first panel.
    pub fn field(&self) -> &str {
        self.st()
            .doc
            .panels
            .first()
            .map_or(self.st().dataset.field.as_str(), |p| p.variable.as_str())
    }

    /// The totals shown over time: their letters and what they are.
    pub fn totals_shown(&self) -> Vec<(char, String)> {
        self.st().totals.shown()
    }

    /// The lines of the totals as drawn last.
    pub fn totals_lines(&self) -> Vec<crate::totals::TotalLine> {
        self.st().totals.drawn_lines()
    }

    /// Show the total `name`, or stop showing it; whether it is shown.
    pub fn toggle_total(&mut self, name: &str) -> bool {
        self.st_mut().totals.toggle(name)
    }

    /// Where the time courses' plots were drawn last, with their axes.
    pub fn course_plots(&self) -> Vec<egui::Rect> {
        self.st().points.plots.clone()
    }

    /// The lanes of the totals as drawn last.
    pub fn totals_drawn_lanes(&self) -> Vec<crate::totals::DrawnLane> {
        self.st().totals.drawn_lanes()
    }

    /// The view of the totals' lanes as drawn last (none: not drawn): the lanes within it show.
    pub fn totals_drawn_view(&self) -> Option<egui::Rect> {
        self.st().totals.drawn_view()
    }

    /// The view of the totals' legend as drawn last (none: not drawn).
    pub fn totals_drawn_legend(&self) -> Option<egui::Rect> {
        self.st().totals.drawn_legend()
    }

    /// Where the totals' time axis was drawn last (none: no lanes drawn).
    pub fn totals_drawn_axis(&self) -> Option<egui::Rect> {
        self.st().totals.drawn_axis()
    }

    /// Panel `index`'s legend as it was drawn last (none: none drawn).
    pub fn legend(&self, index: usize) -> Option<LegendShown> {
        self.st().legends.get(index).cloned().flatten()
    }

    /// The lanes of the totals shown (a lane per unit).
    pub fn totals_lanes(&self) -> usize {
        self.st().totals.lanes().len()
    }

    /// Show time `index` (clamped to the last).
    pub fn set_time(&mut self, index: usize) {
        let s = self.st_mut();
        s.time = index.min(s.times.len().saturating_sub(1));
    }

    /// The output time each panel shows (index).
    pub fn panel_times(&self) -> Vec<u32> {
        let mut doc = self.st().doc.clone();
        doc.shared.time = self.st().times.get(self.st().time).copied();
        (0..doc.panels.len())
            .map(|i| self.st().presenter.panel_time(&doc, i))
            .collect()
    }

    /// The plane each 2D panel's slice shows (axis, position).
    pub fn panel_slices(&mut self) -> Vec<(voxstrata_render::Axis, f32)> {
        let s = self.st_mut();
        let doc = s.doc.clone();
        (0..doc.panels.len())
            .filter_map(|i| {
                let port = ViewPort {
                    panel: i,
                    size: [200, 200],
                    scale: 1.0,
                    clear: ViewPort::CLEAR,
                };
                let (scene, _, _) = s.presenter.frame(&doc, &[port]);
                scene.layers.iter().find_map(|l| match &l.kind {
                    LayerKind::Slice(slice) => Some((slice.axis, slice.position)),
                    _ => None,
                })
            })
            .collect()
    }

    /// The camera of panel `index`'s 3D view.
    pub fn camera(&self, index: usize) -> voxstrata_render::Camera {
        self.st().views[index].camera()
    }

    /// The window with the browser's GPU budgets (for tests of a page's budget).
    pub fn with_web_budgets(mut self) -> StudioApp {
        let s = self.st_mut();
        s.stage.use_web_budgets();
        let vars: Vec<(String, VolumeId)> = s.vars.iter().map(|(n, &id)| (n.clone(), id)).collect();
        for (name, id) in vars {
            if let Some(source) = s.presenter.source(&name).cloned() {
                let spec = s.spec_of(&name);
                if let Err(e) = s.add_volume(id, source, spec) {
                    eprintln!("{name}: {e}");
                }
            }
        }
        s.presenter.set_atlas_slots(s.stage.atlas_slots());
        s.reset_textures();
        self
    }

    /// Show a panel of each of the variables `names`, in their order.
    pub fn show_variables(&mut self, names: &[&str]) {
        let s = self.st_mut();
        let settings = s
            .doc
            .panels
            .first()
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        s.doc.panels = names
            .iter()
            .map(|n| DocPanel {
                variable: (*n).to_owned(),
                settings: settings.clone(),
            })
            .collect();
        s.reset_textures();
        s.fit_views();
    }

    /// Add the geometry store at `address` (a directory, or a URL) over the store shown, as
    /// the sources' Add does: opened off the window's thread, said where it is not added.
    pub fn add_geometry(&mut self, address: &str) {
        self.st_mut().add_geometry(address);
    }

    /// The name of the geometry drawn (none: none).
    pub fn geometry_name(&self) -> Option<String> {
        self.st().geometry.as_ref().map(|g| g.shown.name.clone())
    }

    /// Show the OME-Zarr slide at `address` (a directory, or a URL) under the store shown:
    /// opened off the window's thread, refused where it is not of the store's slide frame.
    pub fn add_slide(&mut self, address: &str) {
        self.st_mut().add_slide(address);
    }

    /// The name of the slide under the store (none: none).
    pub fn slide_name(&self) -> Option<String> {
        self.st().slide.as_ref().map(|s| s.slide.name.clone())
    }

    /// What the slide bar says of the slide besides its name (a registered stain's warp).
    pub fn slide_note(&self) -> Option<String> {
        self.st().slide.as_ref().and_then(|s| s.note.clone())
    }

    /// Whether the slide is drawn, and its opacity (none: no slide).
    pub fn slide_look(&self) -> Option<(bool, f32)> {
        self.st().slide.as_ref().map(|s| (s.visible, s.opacity))
    }

    /// Whether the geometry is drawn (its switch).
    pub fn geometry_shown(&self) -> bool {
        self.st().doc.shared.geometry_shown
    }

    /// Show or hide the slide, as its switch does.
    pub fn show_slide(&mut self, visible: bool) {
        self.st_mut().show_slide(visible);
    }

    /// The tiles of the slide on the window's device (none where a worker draws).
    pub fn slide_tiles(&self) -> Vec<voxstrata_render::TileKey> {
        self.st().stage.slide_tiles(crate::slide::SLIDE_ID)
    }

    /// How many panels share the slide's budget on the window's device (none where a worker
    /// draws).
    pub fn slide_views(&self) -> usize {
        self.st().stage.slide_views()
    }

    /// The slide's tiles that failed for good.
    pub fn tiles_failed(&self) -> usize {
        self.st().stage.tiles_failed().len()
    }

    /// The layers panel `index` drew last, where they are kept ([`Self::keep_drawn`]).
    pub fn layers_drawn(&self, index: usize) -> Vec<voxstrata_render::Layer> {
        self.st()
            .kept_layers
            .as_ref()
            .and_then(|k| k.get(index).cloned())
            .unwrap_or_default()
    }

    /// The camera panel `index` drew with last, where the layers are kept
    /// ([`Self::keep_drawn`]).
    pub fn camera_drawn(&self, index: usize) -> Option<voxstrata_render::Camera> {
        self.st().kept_cameras.get(index).copied().flatten()
    }

    /// The keys of the geometry's sets the legend of panel `index` shows.
    pub fn geometry_keys(&self, index: usize) -> Vec<voxstrata_doc::present::SetKey> {
        let s = self.st();
        s.presenter.geometry_keys(&s.doc, index)
    }

    /// The opacity panel `index` fills the geometry's areas at, as its legend shows them; none
    /// where they are outlines alone (or not drawn).
    pub fn areas_fill(&self, index: usize) -> Option<f32> {
        self.st().areas_fill(index)
    }

    /// The panels which drew vessel trees in the last frame.
    pub fn tubes_drawn(&self) -> usize {
        self.st().tubes_drawn
    }

    /// The segments of lines (pressure lines, flow lines) and the arrows the panels drew in the
    /// last frame.
    pub fn flow_drawn(&self) -> [usize; 2] {
        self.st().flow_drawn
    }

    /// Keep the layers, the lines and the arrows the panels draw, for [`Self::layers_drawn`],
    /// [`Self::lines_drawn`] and [`Self::arrows_drawn`] (a test's: the window keeps none of
    /// them otherwise).
    pub fn keep_drawn(&mut self) {
        let s = self.st_mut();
        s.drawn_flow.get_or_insert_default();
        s.kept_layers.get_or_insert_default();
    }

    /// The layers of lines the panels drew in the last frame (pressure lines, flow lines, the
    /// outlines of tags), where they are kept ([`Self::keep_drawn`]).
    pub fn lines_drawn(&self) -> Vec<voxstrata_render::LinesLayer> {
        self.st()
            .drawn_flow
            .as_ref()
            .map_or_else(Vec::new, |d| d.lines.clone())
    }

    /// The flow arrows the panels drew in the last frame.
    pub fn arrows_drawn(&self) -> Vec<voxstrata_render::Arrow> {
        self.st().drawn_flow.as_ref().map_or_else(Vec::new, |d| {
            d.arrows.iter().flat_map(|a| a.iter().copied()).collect()
        })
    }

    /// The reads of the record of the run made since About this run opened (for tests).
    pub fn record_reads(&self) -> u32 {
        self.st().record.reads_made()
    }

    /// The legend of panel `panel`'s flow in the last frame.
    pub fn flow_legend(&self, panel: usize) -> Option<voxstrata_doc::present::FlowLegend> {
        self.st().presenter.flow_legend(panel)
    }

    /// The lumen concentrations the tubes of the first panel's variable show.
    pub fn tube_values(&self) -> Option<Vec<f32>> {
        let id = self
            .st()
            .vars
            .get(&self.st().doc.panels.first()?.variable)?;
        self.st().lumen.get(id).map(|(_, v)| v.clone())
    }

    /// Show the light theme from the next frame.
    pub fn set_light(&mut self) {
        self.theme_choice = Some(voxstrata_doc::Theme::Light);
        if let Some(s) = &mut self.studio {
            s.doc.shared.theme = Some(voxstrata_doc::Theme::Light);
        }
    }

    /// The times the atlas holds of the first variable shown, as the timeline marks them: all
    /// of it (from the finest level the store holds at that time), and coarser only.
    pub fn loaded_times(&self) -> (Vec<usize>, Vec<usize>) {
        self.st().loaded_times()
    }

    /// Lose the render worker's device, as a browser does where a tab is put away or the
    /// driver resets (for tests; nothing where the window draws itself).
    pub fn lose_worker_device(&mut self) {
        self.st_mut().stage.lose_worker_device();
    }

    /// The mesh store the mesh worker holds (in the browser), whose device a test can lose.
    pub fn remote_mesh(&self) -> Option<Arc<crate::mesh_worker::RemoteMesh>> {
        self.studio.as_ref()?.dataset.remote_mesh.clone()
    }

    /// The number of messages (toasts) the window has shown so far: its store's, or the
    /// window's before a store opens (a run's page).
    pub fn messages_shown(&self) -> usize {
        match &self.studio {
            Some(s) => s.toasts.added(),
            None => self.toasts.added(),
        }
    }

    /// Forget the frame times so far (their number depends on how fast bricks arrived: pictures
    /// compared across runs start without them).
    pub fn clear_frame_times(&mut self) {
        self.st_mut().stats.clear();
    }

    /// Note a frame of `ms` (for tests of the Frame time pane).
    pub fn note_frame_time(&mut self, ms: f32) {
        let s = self.st_mut();
        let uploads = s.uploads;
        s.stats.push_back((0.0, ms, uploads));
    }

    /// The time shown (index).
    pub fn time(&self) -> usize {
        self.st().time
    }

    /// How the 3D views draw the volume.
    pub fn volume_look(&self) -> VolumeLook {
        self.st().volume_look()
    }

    /// Pin the points of a link (`?pins=`: each of 2 or 3 coordinates) after those pinned: a
    /// point of the other dimension than the store's, one off the mesh (or the grid), and one
    /// beyond the eighth are not pinned, each said.
    pub fn pin_points(&mut self, points: &[Vec<f64>]) {
        self.st_mut().pin_link_points(points);
    }

    /// The number of the point highlighted: in the legend, or by a tap on its marker.
    pub fn highlighted(&self) -> Option<u8> {
        self.st().points.highlight()
    }

    /// Where the probe reads, and on which panel (none: it reads nowhere).
    pub fn probe_point(&self) -> Option<(usize, [f64; 3])> {
        match &self.st().points.reading {
            Some((panel, crate::probe::ProbeReading::Value { position_um, .. })) => {
                Some((*panel, *position_um))
            }
            _ => None,
        }
    }

    /// The document the window shows.
    pub fn document(&self) -> &Document {
        &self.st().doc
    }

    /// The document the window shows, to change as its controls do (tests).
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.st_mut().doc
    }

    /// What panel `index`'s legend says of its iso-surfaces (of cell values: their mean at the
    /// vertices).
    pub fn mesh_legend(&self, index: usize) -> Option<String> {
        self.st().presenter.mesh_legend(index).map(str::to_owned)
    }

    /// The slice's position along its axis (um); none for a 2D result.
    pub fn slice_position(&self) -> Option<f64> {
        self.st()
            .presenter
            .slice_bar(&self.st().doc)
            .map(|b| b.position)
    }

    /// The size of panel `index` on the screen, points.
    pub fn panel_points(&self, index: usize) -> egui::Vec2 {
        self.st()
            .views
            .get(index)
            .map_or(egui::Vec2::ZERO, |v| v.rect.size())
    }

    /// The bricks uploaded since the window opened.
    pub fn uploads_total(&self) -> u64 {
        self.st().uploads_total
    }

    /// The top of the Frame time plot's axis as drawn last, ms (for tests).
    pub fn frame_times_top(&self) -> Option<f64> {
        self.st().frame_times_drawn.as_ref().map(|d| d.top)
    }

    /// The values labelled on the Frame time plot's axis as drawn last, ms (for tests).
    pub fn frame_times_labels(&self) -> Vec<f64> {
        self.st()
            .frame_times_drawn
            .as_ref()
            .map(|d| d.labels.clone())
            .unwrap_or_default()
    }

    /// Where the totals' pane was drawn last (nothing: none drawn).
    pub fn totals_rect(&self) -> egui::Rect {
        self.st().marks.totals
    }

    /// Where the Frame time plot's area was drawn last (for tests).
    pub fn frame_times_frame(&self) -> Option<egui::Rect> {
        self.st().frame_times_drawn.as_ref().map(|d| d.frame)
    }

    /// Where the Frame time pane's content was drawn last (for tests).
    pub fn frame_times_rect(&self) -> Option<egui::Rect> {
        self.st().frame_times_rect
    }

    /// Where panel `index`'s overlays and scale bar were drawn last (for tests).
    pub fn panel_chrome(&self, index: usize) -> Option<PanelChrome> {
        self.st().chrome.get(index).cloned()
    }

    /// Where a hint over the panel under `at` (else over the first panel) covers none of its
    /// overlays ([`PanelChrome::hint_rooms`]), in the page's CSS pixels as `at` is: left, top,
    /// right, bottom of each; none without a store open.
    pub fn hint_rooms(&self, at: [f32; 2]) -> Vec<[f32; 4]> {
        self.hint_rects(at, |c| c.hint_rooms.as_slice())
    }

    /// Where such a hint may stand over the panel's overlays where it fits none of its rooms:
    /// within the panel, under its tools and clear of its readout ([`PanelChrome::hint_over`]), in
    /// the page's CSS pixels.
    pub fn hint_over(&self, at: [f32; 2]) -> Vec<[f32; 4]> {
        self.hint_rects(at, |c| c.hint_over.as_slice())
    }

    /// The rects `of` the panel under `at` (else of the first), in the page's CSS pixels as
    /// `at` is.
    fn hint_rects(
        &self,
        at: [f32; 2],
        of: impl Fn(&PanelChrome) -> &[egui::Rect],
    ) -> Vec<[f32; 4]> {
        let Some(s) = self.studio.as_ref() else {
            return Vec::new();
        };
        let z = s.marks.zoom;
        let at = egui::pos2(at[0] / z, at[1] / z);
        s.chrome
            .iter()
            .find(|c| c.panel.contains(at))
            .or(s.chrome.first())
            .map(of)
            .into_iter()
            .flatten()
            .map(|r| [r.min.x * z, r.min.y * z, r.max.x * z, r.max.y * z])
            .collect()
    }

    /// Turn the 3D views about the vertical at a quarter turn a second for `seconds`, as a
    /// release after a drag does but without slowing down (the benchmark's interaction; a
    /// page's tests measure its frames).
    pub fn turn_for(&mut self, seconds: f64) {
        self.turning = Some(Turning::For(seconds));
        if let Some(s) = &self.studio {
            s.ctx.request_repaint();
        }
    }

    /// Draw the perfusion on every panel: its pressure lines, its arrows and its flow lines
    /// (for a page's tests, which reach no switch).
    pub fn show_flow(&mut self) {
        let Some(s) = self.studio.as_mut() else {
            return;
        };
        for panel in &mut s.doc.panels {
            panel.settings.pressure_lines = true;
            panel.settings.arrows = true;
            panel.settings.flow_lines = true;
        }
        s.ctx.request_repaint();
    }

    /// The views turned this frame while [`StudioApp::turn_for`] lasts.
    fn keep_turning(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let until = match self.turning {
            None => return,
            Some(Turning::For(seconds)) => now + seconds,
            Some(Turning::Until(until)) => until,
        };
        if now >= until {
            self.turning = None;
            return;
        }
        self.turning = Some(Turning::Until(until));
        if let Some(s) = self.studio.as_mut() {
            for view in &mut s.views {
                view.keep_turning(std::f32::consts::FRAC_PI_2);
            }
        }
        ctx.request_repaint();
    }

    /// Show every panel in 3D.
    pub fn set_all_3d(&mut self) {
        for panel in &mut self.st_mut().doc.panels {
            panel.settings.view = PanelView::ThreeD;
        }
    }

    /// Panel `index`'s picture as the window drew it last, drawn again and read back (none
    /// where a render worker draws it).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture_panel(&mut self, index: usize) -> Option<image::RgbaImage> {
        self.st_mut().stage.capture(index as u64)
    }

    /// Export the document as shown into `dir` (`movie`: over every time), as the commands do.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_to(&mut self, movie: bool, dir: std::path::PathBuf) {
        let ctx = self.base.ctx.clone();
        self.st_mut().export(&ctx, movie, dir);
    }

    /// The document's picture at `size` pixels as it is shown now (its time, look and data), drawn
    /// by voxstrata-batch with every brick read: what Export picture writes.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_picture(
        &mut self,
        size: [u32; 2],
    ) -> Result<image::RgbaImage, voxstrata_batch::BatchError> {
        let mut batch = (self.st().export_batch()?)()?;
        pollster::block_on(batch.frame(size, None))
    }

    /// What a pick at the middle of panel `index` finds, waiting for it (a few seconds at most).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn pick_center(&mut self, index: usize) -> Option<voxstrata_render::Hit> {
        let s = self.st_mut();
        let (w, h) = s.stage.size_of(index as u64)?;
        let mut pick = s
            .stage
            .pick(Presenter::view_id(index), [w / 2, h / 2], None);
        for _ in 0..5000 {
            if let Some(hit) = pick.try_get() {
                return hit;
            }
            s.stage.receive();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        None
    }

    /// The server the window follows.
    pub fn server_view(&self) -> Option<&crate::server_view::ServerView> {
        self.server.as_ref()
    }

    /// Say `label` where the server's address is said ([`ServerView::show_as`], for the
    /// pictures of tests).
    ///
    /// [`ServerView::show_as`]: crate::server_view::ServerView::show_as
    pub fn show_server_as(&mut self, label: &str) {
        if let Some(view) = &mut self.server {
            view.show_as(label);
        }
    }

    /// Whether the window shows the server (its stores and runs) rather than a store.
    pub fn showing_server(&self) -> bool {
        self.studio.is_none() || (self.server.is_some() && self.showing_server)
    }

    /// The name of the store open.
    pub fn store_name(&self) -> Option<&str> {
        self.studio.as_ref().map(|s| s.dataset.name.as_str())
    }

    /// Read the store again (Refresh).
    pub fn refresh(&mut self) {
        self.st_mut().refresh.ask();
    }

    /// Read a store being written again every `every` (rather than every 3 s).
    pub fn with_refresh_every(mut self, every: std::time::Duration) -> StudioApp {
        self.refresh_every = every;
        if let Some(s) = &mut self.studio {
            s.refresh.set_every(every);
        }
        self
    }

    /// Why the store could not be read again (shown over the views), until it could.
    pub fn refresh_failed(&self) -> Option<String> {
        self.st().refresh.failed().map(str::to_owned)
    }

    /// What the panels say (such as that their time is not written).
    pub fn notes(&self) -> Vec<String> {
        self.st().notes.iter().map(|n| n.text.clone()).collect()
    }

    /// What panel `panel` said in the last frame (for tests).
    pub fn panel_notes(&self, panel: usize) -> Vec<String> {
        let notes = self.st().notes.iter().filter(|n| n.panel == panel);
        notes.map(|n| n.text.clone()).collect()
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

/// What a panel's legend shows: its colour bar's colours, label, range, scale and marks; the
/// categories of an image of states; the mesh's line; the flow's legend; the geometry's keys.
struct LegendParts {
    sample: Box<dyn Fn(f32) -> Color32>,
    label: String,
    range: [f32; 2],
    log: bool,
    /// What set a log scale's low end, or why it is drawn linear.
    rule: Option<String>,
    /// The iso levels (a panel in the iso mode's).
    marks: Vec<f32>,
    iso: bool,
    values: bool,
    categories: Option<Vec<String>>,
    mesh_legend: Option<String>,
    flow: Option<voxstrata_doc::present::FlowLegend>,
    keys: Vec<voxstrata_doc::present::SetKey>,
    /// The keys of a geometry which is hidden: not drawn, their room kept (a fitted slice is
    /// where it is with the geometry shown, whether it was ever shown in this window or not).
    hidden_keys: Vec<voxstrata_doc::present::SetKey>,
    fill: Option<f32>,
}

impl LegendParts {
    /// Whether its box in the corner has something to show: a colour bar or the states'
    /// categories (with the iso levels, the flow's legend), the mesh's line.
    fn body(&self) -> bool {
        self.iso || self.values || self.mesh_legend.is_some()
    }

    /// Whether it has more than its colour bar's box: the geometry's keys, in a box of theirs.
    fn extras(&self) -> bool {
        !self.keys.is_empty()
    }

    /// The colour bar of it `width` wide.
    fn bar(&self, width: f32) -> Colorbar<'_> {
        Colorbar {
            sample: &self.sample,
            range: self.range,
            label: &self.label,
            width,
            log: self.log,
            marks: &self.marks,
        }
    }

    /// It as drawn, its bar laid out as `bar`, at `place`.
    fn shown(&self, bar: voxstrata_ui::widgets::ColorbarLayout, place: LegendPlace) -> LegendShown {
        LegendShown {
            range: self.range,
            log: self.log,
            note: bar.note,
            ticks: bar.ticks.iter().map(|t| t.value).collect(),
            marks: self.marks.clone(),
            place,
        }
    }
}

/// The geometry's keys of a legend, their rows at most `room` wide (and as wide as the bar of
/// `bar_width` where that is wider).
fn legend_extras(ui: &mut Ui, parts: &LegendParts, bar_width: f32, room: f32) {
    let width = room
        .min(crate::geometry::KEY_WIDTH)
        .max(bar_width.min(room));
    for key in parts.keys.iter().chain(&parts.hidden_keys) {
        crate::geometry::key_ui(ui, key, parts.fill, width);
    }
}

/// Why the 3D view's modes show none chosen: the 3D panels' differ.
const MODES_DIFFER: &str = "The panels differ: each draws its own mode. Choose one for all.";

/// The width of a panel's colour bar, points.
const LEGEND_BAR: f32 = 150.0;

/// The width of a row of iso levels: its name, its three fields and, where a level was entered,
/// the button which restores the defaults.
fn iso_row_width(ui: &Ui, reset: bool) -> f32 {
    let t = theme_in(ui);
    let name = egui::WidgetText::from(RichText::new("Iso"))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x;
    let field = ISO_FIELD + 2.0 * ui.spacing().button_padding.x;
    let gaps = if reset { 4.0 } else { 3.0 } * 4.0;
    name + 3.0 * field + gaps + if reset { t.sizes.control } else { 0.0 }
}

/// The width of the text of an iso level's field, points.
const ISO_FIELD: f32 = 52.0;

/// The gap between a panel's overlays, its scale bar and its slice, points.
const CHROME_GAP: f32 = 4.0;

/// The height of a panel's scale bar, its label above its line, points.
const SCALE_BAR_HEIGHT: f32 = 20.0;

/// The narrowest room for a scale bar between a panel's overlays at its bottom: else it sits
/// above them.
const SCALE_BAR_ROOM: f32 = 64.0;

/// Where a panel's overlays and scale bar are, in the window's points (for tests): the panel,
/// its slice (a 2D panel's, as fitted or framed), its overlays by corner (`tl`, `tr`, `bl`,
/// `br`) and its scale bar.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelChrome {
    /// The panel.
    pub panel: egui::Rect,
    /// The slice of a 2D panel.
    pub slice: Option<egui::Rect>,
    /// The overlays drawn, by corner.
    pub overlays: Vec<(&'static str, egui::Rect)>,
    /// The scale bar, its label included.
    pub scale_bar: Option<egui::Rect>,
    /// The 2D / 3D toggle (none where the panel has none).
    pub view_toggle: Option<egui::Rect>,
    /// The overlays over the picture, which come and go: the notes and the probe's readout.
    pub floating: Vec<(&'static str, egui::Rect)>,
    /// The markers of the pinned points drawn.
    pub markers: Vec<points::Marker>,
    /// Where a hint over the panel covers none of its overlays, its scale bar nor its probe's
    /// readout (where it is drawn, else where it was last): the band across its middle, then
    /// the one beside what is at its left, those of them with room.
    pub hint_rooms: Vec<egui::Rect>,
    /// Where a hint may cover the panel's overlays: within it, under its tools and clear of
    /// its probe's readout (under it where it is at the panel's top, else above it; none where
    /// they leave no room).
    pub hint_over: Option<egui::Rect>,
}

/// Where a hint over the panel at `rect` covers none of its `overlays` (by corner), its
/// `toggle`, its `notes` (under the top left one), its scale `bar` and its probe's `readout`
/// (above the bottom left one): the band across its middle, between what is at its top and
/// what is at its bottom, then the one beside what is at its left (the notes, the readout and
/// the time), between what is at its top and its bottom there; those with room. (Which one a
/// hint fits is the hint's to tell.)
fn hint_rooms(
    rect: egui::Rect,
    overlays: &[(&'static str, egui::Rect)],
    toggle: Option<egui::Rect>,
    notes: Option<egui::Rect>,
    bar: Option<egui::Rect>,
    readout: Option<egui::Rect>,
) -> Vec<egui::Rect> {
    let corner = |key: &'static str| overlays.iter().find(|(k, _)| *k == key).map(|(_, r)| *r);
    let head = [corner("tl"), corner("tr"), toggle, notes];
    let foot = [corner("bl"), corner("br"), corner("keys"), bar, readout];
    // the room between `left` and `right` below what is at the top there and above what is at
    // the bottom
    let room = |left: f32, right: f32| {
        let there = |r: &egui::Rect| r.right() > left && r.left() < right;
        let top = head
            .iter()
            .flatten()
            .filter(|r| there(r))
            .map(|r| r.bottom())
            .fold(rect.top() + OVERLAY_INSET, f32::max);
        let bottom = foot
            .iter()
            .flatten()
            .filter(|r| there(r))
            .map(|r| r.top())
            .fold(rect.bottom() - OVERLAY_INSET, f32::min);
        egui::Rect::from_min_max(
            egui::pos2(left, top + CHROME_GAP),
            egui::pos2(right, bottom - CHROME_GAP),
        )
    };
    let (left, right) = (rect.left() + OVERLAY_INSET, rect.right() - OVERLAY_INSET);
    let beside = [notes, readout, corner("bl")]
        .into_iter()
        .flatten()
        .map(|r| r.right() + CHROME_GAP)
        .fold(left, f32::max);
    [room(left, right), room(beside, right)]
        .into_iter()
        .filter(|r| r.width() > 0.0 && r.height() > 0.0)
        .collect()
}

/// The bands of a panel its overlays and scale bar take, from the overlays as they were drawn
/// last: what a fitted slice leaves clear of them (the bands at the top and the bottom, the
/// legend's corner where the scale bar sits beside it), and the row the scale bar is centred in
/// (between the overlays at the bottom where there is room, else above them).
struct Bands {
    clear: Clearance,
    bar_row: Option<egui::Rect>,
}

/// The bands of the panel at `rect` whose overlays are `oid`'s, with what is shown: the time
/// (bottom left), the legend (bottom right) and the scale bar; `keys` the size of the geometry's
/// keys above the legend (in its corner where there is none), where their room is kept.
fn bands(
    ctx: &egui::Context,
    rect: egui::Rect,
    oid: egui::Id,
    [time, legend, bar]: [bool; 3],
    keys: Option<egui::Vec2>,
) -> Bands {
    let size = |corner, key: &str, default: egui::Vec2| {
        overlay_rect(ctx, rect, corner, oid.with(key)).map_or(default, |r| r.size())
    };
    let tl = size(Corner::TopLeft, "tl", vec2(0.0, 28.0));
    let tr = size(Corner::TopRight, "tr", vec2(0.0, 28.0));
    let top = OVERLAY_INSET + tl.y.max(tr.y) + CHROME_GAP;
    let bl = time.then(|| size(Corner::BottomLeft, "bl", vec2(48.0, 28.0)));
    // the legend's corner: its box, and the geometry's keys' above it
    let br = match (
        legend.then(|| size(Corner::BottomRight, "br", vec2(170.0, 36.0))),
        keys,
    ) {
        (Some(s), Some(k)) => Some(vec2(s.x.max(k.x), s.y + CHROME_GAP + k.y)),
        (s, k) => s.or(k),
    };
    let row = bl.map_or(0.0, |s| s.y).max(br.map_or(0.0, |s| s.y));
    let left = rect.left() + OVERLAY_INSET + bl.map_or(0.0, |s| s.x + CHROME_GAP);
    let right = rect.right() - OVERLAY_INSET - br.map_or(0.0, |s| s.x + CHROME_GAP);
    let bottom = rect.bottom() - OVERLAY_INSET;
    let bands = |bottom: f32, corner: [f32; 2]| Clearance {
        top,
        bottom,
        corner,
    };
    if !bar {
        return Bands {
            clear: bands(OVERLAY_INSET + row + CHROME_GAP, [0.0, 0.0]),
            bar_row: None,
        };
    }
    if right - left >= SCALE_BAR_ROOM {
        // between the overlays at the bottom: the time and the bar a band, the legend a corner
        let low = bl.map_or(0.0, |s| s.y).max(SCALE_BAR_HEIGHT);
        let corner = br.map_or([0.0, 0.0], |s| {
            [
                OVERLAY_INSET + s.x + CHROME_GAP,
                OVERLAY_INSET + s.y + CHROME_GAP,
            ]
        });
        Bands {
            clear: bands(OVERLAY_INSET + low + CHROME_GAP, corner),
            bar_row: Some(egui::Rect::from_min_max(
                egui::pos2(left, bottom - SCALE_BAR_HEIGHT),
                egui::pos2(right, bottom),
            )),
        }
    } else {
        // above them
        let y = bottom - row - if row > 0.0 { CHROME_GAP } else { 0.0 };
        Bands {
            clear: bands(
                OVERLAY_INSET + (bottom - y) + SCALE_BAR_HEIGHT + CHROME_GAP,
                [0.0, 0.0],
            ),
            bar_row: Some(egui::Rect::from_min_max(
                egui::pos2(rect.left() + OVERLAY_INSET, y - SCALE_BAR_HEIGHT),
                egui::pos2(rect.right() - OVERLAY_INSET, y),
            )),
        }
    }
}

/// The lines of the notes of a panel which fit whole in an overlay in the top left of `room`:
/// as many notes as fit, in order, and where some do not, a line saying how many are left out
/// (marked true; none where not even that fits).
fn fitting_notes(ui: &Ui, notes: &[String], room: egui::Rect) -> Vec<(String, bool)> {
    let t = theme_in(ui);
    // the overlay's frame: its margin and its line
    let (margin, line) = (egui::vec2(8.0, 4.0), 1.0);
    let width = room.width() - 2.0 * (OVERLAY_INSET + margin.x + line);
    let mut left = room.height() - 2.0 * (OVERLAY_INSET + margin.y + line);
    let gap = ui.spacing().item_spacing.y;
    let height = |text: &str| {
        egui::WidgetText::from(RichText::new(text).size(t.text.small))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Wrap),
                width.max(1.0),
                egui::FontSelection::Default,
            )
            .size()
            .y
    };
    let more = |n: usize| {
        if n == 1 {
            "1 more note: a taller panel shows it.".to_owned()
        } else {
            format!("{n} more notes: a taller panel shows them.")
        }
    };
    let mut out: Vec<(String, bool)> = Vec::new();
    for (i, note) in notes.iter().enumerate() {
        let after = notes.len() - i - 1;
        // this note, and the line for those after it where they would not fit
        let need = height(note);
        let fits = need <= left;
        let rest_fits = after == 0 || {
            let rest: f32 = notes[i + 1..].iter().map(|n| gap + height(n)).sum();
            need + rest <= left || need + gap + height(&more(after)) <= left
        };
        if !(fits && rest_fits) {
            let said = more(notes.len() - i);
            if height(&said) <= left {
                out.push((said, true));
            }
            break;
        }
        out.push((note.clone(), false));
        left -= need + gap;
    }
    out
}

/// A length in micrometres in its natural unit.
fn format_length(um: f32) -> String {
    if um >= 1000.0 {
        format!("{} mm", um / 1000.0)
    } else {
        format!("{um} \u{00b5}m")
    }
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

    /// What panel `index`'s legend shows.
    fn legend_parts(&self, index: usize) -> LegendParts {
        let variable = self
            .doc
            .panels
            .get(index)
            .map_or_else(String::new, |p| p.variable.clone());
        let settings = self
            .doc
            .panels
            .get(index)
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        let voxstrata_pipeline::range::Resolved { scale, note } = self
            .presenter
            .resolved(&self.doc, index)
            .unwrap_or_else(|| voxstrata_pipeline::range::Resolved {
                scale: Scale::default(),
                note: None,
            });
        let three_d = settings.view == PanelView::ThreeD && self.store_3d();
        let iso = three_d && settings.mode == Mode3d::Iso;
        let marks = if iso {
            let raw = match settings.range {
                voxstrata_doc::RangeMode::Fixed { lo, hi } => [lo, hi],
                _ => self.presenter.caps(&self.doc, index).range,
            };
            voxstrata_doc::present::iso_values(&settings.iso, scale, raw)
                .into_iter()
                .map(|(_, v)| v)
                .collect()
        } else {
            Vec::new()
        };
        LegendParts {
            sample: Box::new(self.sample(index)),
            label: self.label(index),
            range: scale.ends(),
            log: matches!(scale, Scale::Log { .. }),
            // (the bar itself notes a plain log scale)
            rule: note.filter(|n| n != "log"),
            marks,
            iso,
            values: !variable.is_empty(),
            categories: self.presenter.categories(&variable).map(<[String]>::to_vec),
            mesh_legend: self.presenter.mesh_legend(index).map(str::to_owned),
            flow: self.presenter.flow_legend(index),
            keys: if self.doc.shared.geometry_shown {
                self.presenter.geometry_keys(&self.doc, index)
            } else {
                Vec::new()
            },
            hidden_keys: if self.doc.shared.geometry_shown {
                Vec::new()
            } else {
                self.presenter.geometry_keys(&self.doc, index)
            },
            fill: self.areas_fill(index),
        }
    }

    /// The box of panel `index`'s legend: its iso levels (entered on it), the mesh's line, the
    /// flow's legend and its colour bar (`width` wide, the flow's as wide as the wider) or its
    /// categories; the colour bar as laid out, where one is drawn.
    fn legend_body(
        &mut self,
        ui: &mut Ui,
        index: usize,
        parts: &LegendParts,
        (width, room): (f32, f32),
        iso_id: egui::Id,
    ) -> Option<voxstrata_ui::widgets::ColorbarLayout> {
        let t = theme_in(ui);
        let mut width = width;
        if parts.iso {
            // the levels' fields whole: the box (and its bar) as wide as their row, within room
            let reset = self
                .doc
                .panels
                .get(index)
                .is_some_and(|p| p.settings.iso != [Iso::Auto; 3]);
            width = width.max(iso_row_width(ui, reset)).min(room.max(width));
            ui.set_min_width(width);
            self.iso_fields(ui, iso_id, index);
        }
        if let Some(legend) = &parts.mesh_legend {
            ui.label(RichText::new(legend).weak().size(t.text.small));
        }
        if !parts.values {
            return None;
        }
        let mut bar = parts.bar(width);
        if let Some(flow) = &parts.flow {
            let before = ui.min_rect().width();
            crate::flow_ui::legend(ui, flow, bar.drawn_width(ui));
            bar.width = bar.width.max(ui.min_rect().width()).max(before);
        }
        match &parts.categories {
            Some(names) => {
                crate::categories::key_ui(ui, &parts.label, names);
                None
            }
            None => {
                let layout = bar.layout(ui);
                bar.show(ui);
                if let Some(rule) = &parts.rule {
                    // within the bar's width: the legend grows no wider for it
                    ui.scope(|ui| {
                        ui.set_max_width(layout.width);
                        let rule = RichText::new(rule.as_str()).weak().size(t.text.small);
                        ui.add(egui::Label::new(rule).wrap());
                    });
                }
                Some(layout)
            }
        }
    }

    /// The legends of the panels too small to hold them, in the side panel: each named by its
    /// panel, as over a panel; where each is drawn.
    fn side_legends(&mut self, ui: &mut Ui) {
        // the panels whose legends are here, which have something to show
        let aside: Vec<(usize, LegendParts)> = (0..self.doc.panels.len())
            .filter(|&i| self.legend_aside.get(i).copied().unwrap_or(false))
            .map(|i| (i, self.legend_parts(i)))
            .filter(|(_, parts)| parts.body() || parts.extras())
            .collect();
        if aside.is_empty() {
            return;
        }
        let t = theme_in(ui);
        section(ui, "Legends");
        for (i, parts) in aside {
            let width = ui.available_width();
            let block = ui.vertical(|ui| {
                let name = match &self.geometry {
                    Some(g) if parts.label.is_empty() => g.shown.name.clone(),
                    _ => self.doc.panels[i].variable.clone(),
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Panel {} \u{00b7} {name}", i + 1))
                            .color(t.palette.muted)
                            .size(t.text.small),
                    )
                    .wrap(),
                );
                let id = ui.scope_id().with(("aside-iso", i));
                let bar = self.legend_body(ui, i, &parts, (width, width), id);
                if parts.extras() {
                    legend_extras(ui, &parts, width, width);
                }
                bar
            });
            if let Some(bar) = block.inner {
                let place = LegendPlace::SidePanel(block.response.rect);
                if let Some(slot) = self.legends.get_mut(i) {
                    *slot = Some(parts.shown(bar, place));
                }
            }
            ui.add_space(8.0);
        }
    }

    /// The three iso levels of panel `index` in its variable's units: a value entered stays, a
    /// field emptied turns its level off, the button brings the default levels back.
    fn iso_fields(&mut self, ui: &mut Ui, id: egui::Id, index: usize) {
        let Some(settings) = self.doc.panels.get(index).map(|p| p.settings.clone()) else {
            return;
        };
        let raw = match settings.range {
            voxstrata_doc::RangeMode::Fixed { lo, hi } => [lo, hi],
            _ => self.presenter.caps(&self.doc, index).range,
        };
        let values = voxstrata_doc::present::iso_values(&settings.iso, self.scale(index), raw);
        let mut iso = settings.iso;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let name = ui.label(RichText::new("Iso").weak());
            for (slot, level) in iso.iter_mut().enumerate() {
                let shown = values
                    .iter()
                    .find(|(s, _)| *s == slot)
                    .map(|&(_, v)| level_text(v))
                    .unwrap_or_default();
                let key = id.with(slot);
                // the text being edited stays as typed until the field is left
                let mut text: String = ui.data_mut(|d| d.get_temp::<String>(key)).unwrap_or(shown);
                let response = ui
                    .add(
                        egui::TextEdit::singleline(&mut text)
                            .id(key.with("edit"))
                            .desired_width(ISO_FIELD)
                            .font(egui::TextStyle::Monospace),
                    )
                    .labelled_by(name.id)
                    .on_hover_text(format!("Iso level {} (empty: off)", slot + 1));
                if response.has_focus() {
                    ui.data_mut(|d| d.insert_temp(key, text.clone()));
                }
                if response.lost_focus() {
                    ui.data_mut(|d| d.remove::<String>(key));
                    let entered = text.trim();
                    let entered = if entered.is_empty() {
                        Some(Iso::Off)
                    } else {
                        entered
                            .parse::<f32>()
                            .ok()
                            .filter(|v| v.is_finite())
                            .map(Iso::At)
                    };
                    if let Some(entered) = entered {
                        *level = entered;
                    }
                }
            }
            if settings.iso != [Iso::Auto; 3]
                && icon_button(
                    ui,
                    icons::ARROW_COUNTER_CLOCKWISE,
                    "Default iso levels",
                    None,
                )
                .clicked()
            {
                iso = [Iso::Auto; 3];
            }
        });
        self.doc.panels[index].settings.iso = iso;
        ui.add_space(4.0);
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

    // --- chrome -----------------------------------------------------------------------------

    fn title_bar(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some(server) = &self.back_label {
                let back = icon_button(
                    ui,
                    icons::ARROW_LEFT,
                    &format!("Back to the server {server}"),
                    None,
                );
                self.marks.back = back.rect;
                if back.clicked() {
                    self.back_asked = true;
                }
            }
            if self.narrow {
                // a phone: the panels' buttons, the store's name, the search as an icon
                for (icon, label, id) in [
                    (icons::SIDEBAR, "Data", "panel.left"),
                    (icons::SLIDERS_HORIZONTAL, "Inspector", "panel.right"),
                ] {
                    if icon_button(ui, icon, label, None).clicked() {
                        self.run(ui.ctx(), id);
                    }
                }
                // the name in the room the search leaves, cut short with an ellipsis beyond
                let room =
                    (ui.available_width() - t.sizes.control - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(
                    vec2(room, t.sizes.control),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_max_width(room);
                        ui.add(
                            egui::Label::new(text(self.dataset.name.as_str(), weight::MEDIUM))
                                .truncate(),
                        )
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, icons::MAGNIFYING_GLASS, "Search commands", None).clicked() {
                        self.palette.open = true;
                    }
                });
                return;
            }
            ui.label(text("voxstrata", weight::SEMIBOLD).size(t.text.title));
            ui.label(RichText::new("studio").color(p.muted).size(t.text.title));
            ui.add_space(8.0);
            ui.label(RichText::new("/").color(p.line));
            ui.label(text(self.dataset.name.as_str(), weight::MEDIUM));
            pill(ui, &self.dataset.contract, p.muted, false);
            // the search field opens the command palette
            let available = ui.available_width();
            let search_width = 320.0f32.min(available - 260.0).max(120.0);
            ui.add_space(((available - search_width) / 2.0 - 140.0).max(8.0));
            let (rect, response) =
                ui.allocate_exact_size(vec2(search_width, 26.0), egui::Sense::click());
            let response = response.on_hover_text("Search commands");
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Search commands")
            });
            let fill = if response.hovered() {
                p.control_hover
            } else {
                p.control
            };
            ui.painter().rect(
                rect,
                t.radii.control,
                fill,
                Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
            // the label, and the shortcut where both fit: else the label alone, else "Search"
            let font = egui::FontId::proportional(t.text.body);
            let label = |words: &str| {
                ui.painter().layout_no_wrap(
                    format!("{}   {words}", icons::MAGNIFYING_GLASS),
                    font.clone(),
                    p.muted,
                )
            };
            let (shortcut, inset) = (54.0, 10.0);
            let full = label("Search commands");
            let room = rect.width() - 2.0 * inset;
            let (galley, with_kbd) = if full.size().x + 8.0 + shortcut <= room {
                (full, true)
            } else if full.size().x <= room {
                (full, false)
            } else {
                (label("Search"), false)
            };
            ui.painter().with_clip_rect(rect).galley(
                rect.left_center() + vec2(inset, -0.5 * galley.size().y),
                galley,
                p.muted,
            );
            if with_kbd {
                let mut k = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_max(
                            rect.right_top() - vec2(shortcut, 0.0),
                            rect.max,
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                kbd(&mut k, "Ctrl K");
            }
            if response.clicked() {
                self.palette.open = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let gear = icon_button(ui, icons::GEAR_SIX, "Settings", None);
                let copy = icon_button(ui, icons::LINK, "Copy link", None);
                self.marks.copy_link = copy.rect;
                if copy.clicked() {
                    self.copy_asked = true;
                }
                egui::Popup::menu(&gear).show(|ui| {
                    ui.set_min_width(260.0);
                    section(ui, "Theme");
                    let mut index = ThemeKind::ALL
                        .iter()
                        .position(|k| *k == self.theme_kind)
                        .unwrap_or(0);
                    let labels: Vec<&str> = ThemeKind::ALL.iter().map(|k| k.label()).collect();
                    if segmented(ui, &mut index, &labels, None).changed() {
                        self.theme_kind = ThemeKind::ALL[index];
                        self.doc.shared.theme = Some(link::theme_of(self.theme_kind));
                        set_theme(ui.ctx(), self.theme_kind);
                    }
                });
                // a run in this page has its own Run, in its panel
                if !self.dataset.live {
                    ui.add_enabled_ui(false, |ui| {
                        primary_button(ui, &format!("{}  Run study", icons::PLAY))
                            .on_disabled_hover_text(
                                "Studies run with remote compute, which comes in M4",
                            );
                    });
                }
            });
        });
    }

    fn status_bar(&self, ui: &mut Ui, cpu_ms: Option<f32>) {
        let t = theme_in(ui);
        let p = t.palette;
        let mono = |s: String| {
            RichText::new(s)
                .monospace()
                .size(t.text.small)
                .color(p.muted)
        };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let fetching = self.stage.pending();
            let (dot, state) = if let Some(field) = self.opening.first() {
                (p.warning, format!("opening {field}"))
            } else if let Some(note) = &self.play_note {
                (p.warning, note.clone())
            } else if fetching > 0 {
                (p.warning, format!("fetching {fetching} bricks"))
            } else if let Some(making) = self.mesh_jobs.as_ref().and_then(crate::mesh::making) {
                (p.warning, making)
            } else if let n @ 1.. = self.stage.failed().len() {
                let bricks = if n == 1 { "brick" } else { "bricks" };
                (p.error, format!("{n} {bricks} could not be read"))
            } else {
                (p.success, "ready".to_owned())
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (r, _) = ui.allocate_exact_size(vec2(6.0, 6.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 3.0, dot);
                ui.label(mono(state));
            });
            // on a phone, what is held where it fits beside the state, and no more
            let held = mono(crate::mesh::held(&self.stage, &self.dataset));
            if self.narrow {
                let width = egui::WidgetText::from(held.clone())
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        f32::INFINITY,
                        egui::TextStyle::Monospace,
                    )
                    .size()
                    .x;
                if width <= ui.available_width() {
                    ui.label(held);
                }
                return;
            }
            ui.label(held);
            let g = &self.grid;
            let what = match (self.presenter.mesh_source(), &self.dataset.geometry) {
                (Some(mesh), _) => crate::mesh::describe(&mesh.summary()),
                (None, Some(geometry)) => {
                    geometry.describe(self.points_drawn.get(self.selected).copied().flatten())
                }
                (None, None) => format!(
                    "{} \u{00d7} {} \u{00d7} {} \u{00b7} {} \u{00b7} {} \u{00b5}m",
                    g.dims[0],
                    g.dims[1],
                    g.dims[2],
                    if g.levels == 1 {
                        "1 level".to_owned()
                    } else {
                        format!("{} levels", g.levels)
                    },
                    format_value(g.voxel_size)
                ),
            };
            ui.label(mono(what));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let adapter = self.stage.worker_adapter().unwrap_or(&self.adapter);
                ui.label(mono(adapter.to_owned()));
                if let Some(note) = &self.render_note {
                    ui.label(mono(note.clone()));
                }
                if let Some(ms) = cpu_ms {
                    ui.label(mono(format!("{ms:.1} ms cpu")));
                }
            });
        });
    }

    fn timeline(&mut self, ui: &mut Ui) {
        self.marks.modes = egui::Rect::NOTHING;
        if self.presenter.slice_bar(&self.doc).is_some() {
            let (lo, hi) = self.store_bounds();
            let bounds = [0, 1, 2].map(|a| [f64::from(lo[a]), f64::from(hi[a])]);
            let any_3d = self
                .doc
                .panels
                .iter()
                .any(|p| p.settings.view == PanelView::ThreeD);
            let mut mode = self.mode();
            let off = slice_bar::modes_off(&self.presenter, &self.doc);
            let values = self.doc.panels.iter().any(|p| !p.variable.is_empty());
            // the 3D panels' modes, where they differ: none shown chosen
            let mut modes = self
                .doc
                .panels
                .iter()
                .filter(|p| p.settings.view == PanelView::ThreeD)
                .map(|p| p.settings.mode);
            let first = modes.next();
            let mixed = modes.any(|m| Some(m) != first).then_some(MODES_DIFFER);
            let mut chosen = false;
            let shared = &mut self.doc.shared;
            let three_d = any_3d.then_some(slice_bar::ThreeD {
                mode: &mut mode,
                clip: &mut shared.clip,
                side: &mut shared.side,
                off,
                tabs: &mut self.marks.modes,
                mixed,
                chosen: &mut chosen,
            });
            slice_bar::show(ui, &mut shared.slice, bounds, values, three_d);
            if chosen || mode != self.mode() {
                self.set_mode(mode);
            }
            ui.add_space(6.0);
        }
        if self.times.is_empty() {
            // (no times: the slice alone)
            return;
        }
        let (resident, coarse) = self.loaded_times();
        let (resident, coarse) = (ranges(resident), ranges(coarse));
        // (a long run's seconds read in hours or days)
        let (per, unit) =
            voxstrata_ui::widgets::readable_unit(&self.times, &self.dataset.time_unit());
        let shown: Vec<f64> = self.times.iter().map(|t| t / per).collect();
        let (_, action, [play, rail]) = Timeline {
            times: &shown,
            current: &mut self.time,
            playing: &mut self.playback.playing,
            held: &mut self.playback.hold,
            speed: &mut self.doc.shared.speed,
            resident: &resident,
            coarse: &coarse,
            unit: &unit,
        }
        .show_with_rail(ui);
        self.marks = Marks {
            zoom: ui.ctx().zoom_factor(),
            play,
            rail,
            ..self.marks
        };
        let now = ui.ctx().input(|i| i.time);
        match action {
            TimelineAction::PlayToggled => {
                // the widget flipped it; the play command does it as the viewer does
                self.playback.playing = !self.playback.playing;
                self.toggle_play(now);
            }
            TimelineAction::Seek | TimelineAction::Speed => {
                self.playback.speed = self.doc.shared.speed;
                self.show_time(self.time, now);
            }
            TimelineAction::None => {}
        }
    }

    fn data_panel(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        segmented(ui, &mut self.left_tab, &["Data", "Pipeline", "Model"], None);
        ui.add_space(8.0);
        match self.left_tab {
            0 => {
                section(ui, "Sources");
                // a geometry's icon, alone or added over a result
                ListRow::new(&self.dataset.name)
                    .icon(if self.dataset.geometry.is_some() {
                        icons::POLYGON
                    } else {
                        icons::DATABASE
                    })
                    .mono_tag(&self.dataset.contract)
                    .show(ui);
                if self.has_record() {
                    let about = ListRow::new(crate::about::TITLE)
                        .indent(1)
                        .icon(icons::INFO)
                        .show(ui);
                    about.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, crate::about::TITLE)
                    });
                    if about.clicked() {
                        self.about_open = true;
                    }
                }
                // the rasters of a geometry added over the store are listed under it
                let added = self
                    .geometry
                    .clone()
                    .filter(|_| self.dataset.geometry.is_none());
                let (own, of_added): (Vec<_>, Vec<_>) =
                    self.dataset.fields.clone().into_iter().partition(|f| {
                        added
                            .as_ref()
                            .is_none_or(|g| !g.rasters.iter().any(|r| r.name == f.name))
                    });
                self.field_rows(ui, &own);
                if let Some(g) = &added {
                    ListRow::new(&g.shown.name)
                        .icon(icons::POLYGON)
                        .mono_tag(contracts::GEOMETRY_VERSION)
                        .show(ui);
                    self.field_rows(ui, &of_added);
                }
                self.add_geometry_ui(ui);
                self.add_slide_ui(ui);
                ui.add_space(8.0);
                section(ui, "Layers");
                let has_values = self
                    .doc
                    .panels
                    .get(self.selected)
                    .is_some_and(|p| !p.variable.is_empty());
                // each layer's row names it and, kept whole where the name is shortened,
                // its kind
                let variable = self
                    .doc
                    .panels
                    .get(self.selected)
                    .map_or(String::new(), |p| p.variable.clone());
                let noun = self.drawn_noun(self.selected);
                if has_values {
                    let row = ListRow::new(&variable)
                        .kind(noun)
                        .icon(if self.doc.shared.data_shown {
                            icons::EYE
                        } else {
                            icons::EYE_SLASH
                        })
                        .state(if self.doc.shared.data_shown {
                            RowState::Active
                        } else {
                            RowState::Off
                        })
                        .show(ui)
                        .on_hover_text("Click to show or hide");
                    if row.clicked() {
                        self.doc.shared.data_shown = !self.doc.shared.data_shown;
                    }
                }
                let row = ListRow::new("bounds")
                    .kind("box")
                    .icon(if self.doc.shared.bounds_shown {
                        icons::EYE
                    } else {
                        icons::EYE_SLASH
                    })
                    .state(if self.doc.shared.bounds_shown {
                        RowState::Normal
                    } else {
                        RowState::Off
                    })
                    .show(ui)
                    .on_hover_text("Click to show or hide");
                if row.clicked() {
                    self.doc.shared.bounds_shown = !self.doc.shared.bounds_shown;
                }
                if let Some(g) = &self.geometry {
                    let row = ListRow::new(&g.shown.name)
                        .kind("geometry")
                        .icon(if self.doc.shared.geometry_shown {
                            icons::EYE
                        } else {
                            icons::EYE_SLASH
                        })
                        .state(if self.doc.shared.geometry_shown {
                            RowState::Normal
                        } else {
                            RowState::Off
                        })
                        .show(ui)
                        .on_hover_text("Click to show or hide");
                    if row.clicked() {
                        self.doc.shared.geometry_shown = !self.doc.shared.geometry_shown;
                    }
                    if g.has_areas() {
                        let on = self.doc.shared.geometry_shown && self.areas_filled(self.selected);
                        let row = ui
                            .add_enabled_ui(self.doc.shared.geometry_shown, |ui| {
                                ListRow::new(&g.shown.name)
                                    .kind("areas")
                                    .indent(1)
                                    .icon(if on { icons::EYE } else { icons::EYE_SLASH })
                                    .state(if on { RowState::Normal } else { RowState::Off })
                                    .show(ui)
                                    .on_hover_text("Click to fill the areas or not")
                                    .on_disabled_hover_text("The geometry is hidden")
                            })
                            .inner;
                        if row.clicked() {
                            self.doc.shared.areas_filled = Some(!self.areas_filled(self.selected));
                        }
                    }
                }
                ui.add_space(8.0);
                section(ui, "Remote");
                ui.label(
                    RichText::new("No hosts. SSH and Slurm hosts come with remote compute.")
                        .color(p.muted)
                        .size(t.text.small),
                );
            }
            1 => empty_state(
                ui,
                icons::FLOW_ARROW,
                "Pipelines",
                "Derived fields and filters come with the pipeline milestone.",
            ),
            _ => empty_state(
                ui,
                icons::CUBE_TRANSPARENT,
                "Model",
                "The model builder follows FEM parity.",
            ),
        }
    }

    /// The rows of the variables `fields` in the sources: a click shows one in the selected
    /// panel.
    /// Returns where each row is.
    fn field_rows(&mut self, ui: &mut Ui, fields: &[voxstrata_data::ImageInfo]) -> Vec<egui::Rect> {
        let p = theme_in(ui).palette;
        let mid = color(self.colormap(self.selected).sample(0.6));
        let mut rows = Vec::with_capacity(fields.len());
        for f in fields {
            let shown = self.doc.panels.iter().any(|p| p.variable == f.name);
            let units = if f.units == "1" { "" } else { f.units.as_str() };
            let mut row = ListRow::new(&f.name).indent(1).tag(units).state(if shown {
                RowState::Selected
            } else {
                RowState::Normal
            });
            row = row.dot(if shown { mid } else { p.muted });
            let row = row.show(ui);
            if row.clicked() {
                self.switch_field(&f.name);
            }
            rows.push(row.rect);
        }
        rows
    }

    /// The sources' Add: a geometry store over the store shown, by its directory or URL (a row
    /// which opens the field to type it in).
    fn add_geometry_ui(&mut self, ui: &mut Ui) {
        // a geometry alone has no store to lie over
        if self.dataset.geometry.is_some() {
            ui.add_enabled_ui(false, |ui| {
                ListRow::new("Add a geometry")
                    .icon(icons::PLUS)
                    .state(RowState::Off)
                    .show(ui)
                    .on_disabled_hover_text(
                        "A geometry is added over a result: open the result to add this one \
                         over it",
                    )
            });
            return;
        }
        if !self.geometry_field_open {
            let row = ListRow::new("Add a geometry")
                .icon(icons::PLUS)
                .state(RowState::Off)
                .show(ui)
                .on_hover_text(
                    "Draw a geometry store (geometry/1, as voxstrata import writes it) over this \
                     store, in its um frame",
                );
            if row.clicked() {
                self.geometry_field_open = true;
            }
            return;
        }
        let added = address_field(
            ui,
            &mut self.geometry_address,
            if cfg!(target_arch = "wasm32") {
                "http://…/geometry.zarr"
            } else {
                "geometry.zarr or http://…"
            },
            "Add a geometry store",
            self.geometry_adding == 0,
        );
        match added {
            Some(Some(address)) => {
                self.add_geometry(&address);
                self.geometry_field_open = false;
            }
            Some(None) => self.geometry_field_open = false,
            None => {}
        }
    }

    /// The sources' Add of a slide: an OME-Zarr slide under the store shown, in its slide frame,
    /// by its directory or URL (a row which opens the field to type it in). A slide not of the
    /// store's frame is refused once opened, saying why.
    fn add_slide_ui(&mut self, ui: &mut Ui) {
        if !self.slide_field_open {
            let row = ListRow::new("Add a slide")
                .icon(icons::PLUS)
                .state(RowState::Off)
                .show(ui)
                .on_hover_text(
                    "Draw an OME-Zarr slide under this store, in its slide frame, aligned to it",
                );
            if row.clicked() {
                self.slide_field_open = true;
            }
            return;
        }
        let added = address_field(
            ui,
            &mut self.slide_address,
            if cfg!(target_arch = "wasm32") {
                "http://…/slide.ome.zarr"
            } else {
                "slide.ome.zarr or http://…"
            },
            "Add a slide",
            self.slide_adding == 0,
        );
        match added {
            Some(Some(address)) => {
                self.add_slide(&address);
                self.slide_field_open = false;
            }
            Some(None) => self.slide_field_open = false,
            None => {}
        }
    }

    fn inspector(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        self.side_legends(ui);
        let i = self.selected.min(self.doc.panels.len().saturating_sub(1));
        let variable = self
            .doc
            .panels
            .get(i)
            .map_or_else(String::new, |p| p.variable.clone());
        // a panel of a geometry alone is named by it
        let title = match &self.geometry {
            Some(g) if variable.is_empty() => g.shown.name.clone(),
            _ => variable.clone(),
        };
        // its name whole (wrapped), what the panel draws, and the (i) of its description after
        // the name's last line
        let info = self
            .dataset
            .fields
            .iter()
            .find(|f| f.name == variable)
            .cloned();
        let what = if self.doc.panels.len() > 1 {
            format!("panel {}", i + 1)
        } else {
            // what the panel draws, as its layer names it
            self.drawn_noun(i).to_owned()
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add(
                egui::Label::new(text(title.as_str(), weight::SEMIBOLD).size(t.text.title)).wrap(),
            );
            ui.label(RichText::new(what).color(p.muted).size(t.text.title));
            if let Some(info) = &info {
                crate::legend::info_button(ui, info);
            }
        });
        // what the variable is: its kind, its units, whether it changes over time
        if let Some(info) = &info {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::legend::image_line(info))
                        .color(p.muted)
                        .size(t.text.small),
                )
                .wrap(),
            );
        }
        ui.add_space(6.0);
        // the volume's look, where a panel draws it
        let volume_mode = self.mode() == Mode3d::Volume
            && self
                .doc
                .panels
                .iter()
                .any(|p| p.settings.view == PanelView::ThreeD);
        if volume_mode {
            let projections = [Projection::Composite, Projection::Maximum];
            let mut mode = usize::from(self.doc.shared.volume.projection == projections[1]);
            if segmented(ui, &mut mode, &["Volume", "MIP"], None).changed() {
                self.doc.shared.volume.projection = projections[mode];
                self.set_mode(Mode3d::Volume);
            }
            ui.add_space(8.0);
        }
        // the colours of the values shown (none for a geometry alone); an image of states'
        // are its categories'
        let categories = self.presenter.categories(&variable).map(<[String]>::to_vec);
        if let Some(names) = &categories {
            section(ui, "Colour");
            crate::categories::key_ui(ui, "", names);
        } else if !variable.is_empty() {
            section(ui, "Colour");
            let mut colormap = self.colormap(i);
            field(ui, "Map", |ui| {
                egui::ComboBox::from_id_salt("colormap")
                    .selected_text(colormap.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        // (the categorical map is for states alone: a measure's values are
                        // not categories)
                        for map in Colormap::ALL
                            .into_iter()
                            .filter(|m| *m != Colormap::Categorical)
                        {
                            ui.selectable_value(&mut colormap, map, map.label());
                        }
                    })
                    .response
                    .widget_info(|| {
                        let mut info =
                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Colour map");
                        info.current_text_value = Some(colormap.label().to_owned());
                        info
                    });
            });
            if let Some(panel) = self.doc.panels.get_mut(i) {
                panel.settings.colormap = colormap.into();
            }
            let sample = self.sample(i);
            field(ui, "", |ui| {
                voxstrata_ui::widgets::colormap_bar(ui, 10.0, &sample)
            });
            let (mut units, full) = self
                .presenter
                .values_of(&self.doc, i)
                .unwrap_or_else(|| (String::new(), [0.0, 1.0]));
            if units == "1" {
                units.clear();
            }
            // what the range spans, then its ends (a value entered fixes it)
            let caps = self.presenter.caps(&self.doc, i);
            let steady = self.steady(i);
            let n = (self.doc.panels.len() > 1).then_some(i + 1);
            if let Some(panel) = self.doc.panels.get_mut(i) {
                crate::settings_popover::range_ui(ui, &mut panel.settings, &caps, steady, n);
            }
            let span = ((full[1] - full[0]).abs() as f32).max(1e-6);
            field(ui, "", |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let w = ((ui.available_width() - 40.0) / 2.0).max(40.0);
                let old = self.scale(i).ends();
                let mut ends = old;
                for (k, end) in ends.iter_mut().enumerate() {
                    ui.add_sized(
                        [w, t.sizes.control],
                        egui::DragValue::new(end)
                            .speed(span / 400.0)
                            .custom_formatter(|v, _| format_value(v as f32)),
                    )
                    .widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::SpinButton,
                            true,
                            if k == 0 { "Range from" } else { "Range to" },
                        )
                    });
                }
                if ends != old
                    && let Some(panel) = self.doc.panels.get_mut(i)
                {
                    // a value entered fixes the range
                    panel.settings.range = voxstrata_doc::RangeMode::Fixed {
                        lo: f64::from(ends[0]),
                        hi: f64::from(ends[1]),
                    };
                }
                if icon_button(
                    ui,
                    icons::ARROW_COUNTER_CLOCKWISE,
                    "Full range of the data",
                    None,
                )
                .clicked()
                    && let Some(panel) = self.doc.panels.get_mut(i)
                {
                    panel.settings.range = voxstrata_doc::RangeMode::AllTimes;
                }
            });
            if !units.is_empty() {
                field(ui, "", |ui| {
                    ui.label(RichText::new(&units).color(p.muted).size(t.text.small))
                });
            }
            if let Some(panel) = self.doc.panels.get_mut(i) {
                crate::settings_popover::log_ui(ui, &mut panel.settings, &caps, n);
            }
            ui.add_space(8.0);
        }
        if volume_mode {
            let mut look = self.volume_look();
            section(ui, "Opacity");
            field(ui, "From", |ui| {
                ValueSlider::new("Opacity from", &mut look.opacity[0], 0.0..=0.99)
                    .decimals(2)
                    .show(ui)
            });
            look.opacity[1] = look.opacity[1].max(look.opacity[0] + 0.01);
            field(ui, "Full at", |ui| {
                ValueSlider::new("Opacity full at", &mut look.opacity[1], 0.01..=1.0)
                    .decimals(2)
                    .show(ui)
            });
            look.opacity[0] = look.opacity[0].min(look.opacity[1] - 0.01);
            field(ui, "Density", |ui| {
                ValueSlider::new("Density", &mut look.density, 0.001..=1.0)
                    .logarithmic(true)
                    .decimals(3)
                    .show(ui)
            });
            ui.add_space(8.0);
            section(ui, "Quality");
            field(ui, "Step", |ui| {
                ValueSlider::new("Step", &mut look.step, 0.25..=2.0)
                    .unit("vx")
                    .decimals(2)
                    .show(ui)
            });
            self.set_volume_look(look);
            field(ui, "Moving", |ui| {
                let full = &mut self.doc.shared.volume.full_moving;
                let mut at = usize::from(*full);
                let r = segmented(ui, &mut at, &["Adaptive", "Full"], None);
                *full = at == 1;
                r
            })
            .on_hover_text(
                "The volume's resolution while the camera moves: as fine as the frame budget allows, \
                 or full",
            );
            ui.add_space(8.0);
        }
        // where a panel draws iso-surfaces (a mesh of triangles draws none)
        if self.mode() == Mode3d::Iso
            && self.doc.panels.iter().enumerate().any(|(i, p)| {
                p.settings.view == PanelView::ThreeD && {
                    let caps = self.presenter.caps(&self.doc, i);
                    caps.three_d && caps.iso
                }
            })
        {
            section(ui, "Iso-surfaces");
            // over a slide shown, the opacity over the slide (the slide bar's too)
            let opacity = match &mut self.slide {
                Some(slide) if slide.visible => &mut slide.data_opacity,
                _ => &mut self.doc.shared.tissue_opacity,
            };
            field(ui, "Tissue", |ui| {
                ValueSlider::new("Tissue opacity", opacity, 0.0..=1.0)
                    .decimals(2)
                    .show(ui)
            })
            .on_hover_text("The opacity of the boundary over the iso-surfaces");
            ui.add_space(8.0);
        }
        if let Some((trees, lumen)) = self.presenter.vessels().map(|v| (v.trees.clone(), v.lumen))
            && self
                .doc
                .panels
                .get(i)
                .is_some_and(|p| p.settings.view == PanelView::ThreeD)
            && self.store_3d()
        {
            crate::vessels::show(ui, &mut self.doc.shared, &trees);
            crate::vessels::panel(ui, &mut self.doc.panels[i].settings, lumen);
            ui.add_space(8.0);
        }
        if i < self.doc.panels.len() && !variable.is_empty() {
            let caps = self.presenter.caps(&self.doc, i);
            let tags = self.presenter.outline_tags();
            let settings = &mut self.doc.panels[i].settings;
            crate::legend::tags_ui(
                ui,
                settings,
                &tags,
                caps.reason(voxstrata_doc::present::Setting::Tags),
                i + 1,
            );
        }
        if i < self.doc.panels.len() {
            let caps = self.presenter.caps(&self.doc, i);
            let n = (self.doc.panels.len() > 1).then_some(i + 1);
            let offer = self.presenter.flow_offer();
            if crate::flow_ui::show(ui, &mut self.doc.panels[i].settings, &offer, &caps, n) {
                ui.add_space(8.0);
            }
        }
        section(ui, "Display");
        field(ui, "Bounds", |ui| {
            switch(ui, &mut self.doc.shared.bounds_shown, "Show bounds")
        });
        let (label, hint) = if self.dataset.mesh().is_some() {
            ("Mesh", "Show mesh")
        } else if self.rasters.contains_key(&variable) {
            ("Raster", "Show raster")
        } else {
            ("Volume", "Show volume")
        };
        if !variable.is_empty() {
            field(ui, label, |ui| {
                switch(ui, &mut self.doc.shared.data_shown, hint)
            });
            let caps = self.presenter.caps(&self.doc, i);
            let n = (self.doc.panels.len() > 1).then_some(i + 1);
            if let Some(panel) = self.doc.panels.get_mut(i) {
                crate::settings_popover::edges_ui(ui, &mut panel.settings, &caps, n);
            }
        }
        if let Some(g) = &self.geometry {
            let has_areas = g.has_areas();
            field(ui, "Geometry", |ui| {
                switch(ui, &mut self.doc.shared.geometry_shown, "Show geometry")
            });
            if has_areas {
                let mut filled = self.areas_filled(self.selected);
                let changed = field(ui, "Areas", |ui| {
                    ui.add_enabled_ui(self.doc.shared.geometry_shown, |ui| {
                        switch(ui, &mut filled, "Fill the areas")
                    })
                    .inner
                });
                if changed.changed() {
                    self.doc.shared.areas_filled = Some(filled);
                }
            }
        }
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

    /// The chips of the variables over the panels, laid out by their number.
    fn views_ui(&mut self, ui: &mut Ui) {
        let images = self.dataset.fields.clone();
        let store_3d = self.store_3d();
        let action = ui
            .horizontal(|ui| {
                // a geometry of no rasters has no variable to show or add; the chips wrap
                // before the buttons at the right end
                let t = theme_in(ui);
                let buttons = if store_3d {
                    2.0 * t.sizes.control + 2.0 * ui.spacing().item_spacing.x + 8.0
                } else {
                    0.0
                };
                let room = (ui.available_width() - buttons).max(0.0);
                let action = if images.is_empty() {
                    crate::chips::ChipAction::None
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(room, t.sizes.control),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_max_width(room);
                            crate::chips::show(ui, &mut self.doc, &images)
                        },
                    )
                    .inner
                };
                if store_3d {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // on where every panel is in its view; neither where they differ
                        let mixed = self
                            .doc
                            .panels
                            .windows(2)
                            .any(|w| w[0].settings.view != w[1].settings.view)
                            .then_some("the panels differ: some are in 2D, some in 3D");
                        for (icon, label, kind) in [
                            (icons::CUBE, "Show all panels in 3D", PanelView::ThreeD),
                            (icons::SQUARE, "Show all panels in 2D", PanelView::TwoD),
                        ] {
                            let on = mixed.is_none()
                                && self
                                    .doc
                                    .panels
                                    .first()
                                    .is_some_and(|p| p.settings.view == kind);
                            let button = voxstrata_ui::widgets::choice_icon_button(
                                ui, icon, label, on, mixed,
                            );
                            if button.clicked() {
                                for panel in &mut self.doc.panels {
                                    panel.settings.view = kind;
                                }
                            }
                        }
                    });
                }
                action
            })
            .inner;
        match action {
            crate::chips::ChipAction::Added(i) => {
                self.reset_textures();
                let (lo, hi) = self.store_bounds();
                let mut view = ViewState::new(lo, hi);
                if let Some(first) = self.views.first() {
                    view.follow(first);
                }
                self.views.insert(i.min(self.views.len()), view);
                self.selected = i;
            }
            crate::chips::ChipAction::Removed(i) => {
                self.reset_textures();
                if i < self.views.len() && self.views.len() > 1 {
                    self.views.remove(i);
                }
                self.notes.clear();
            }
            crate::chips::ChipAction::Switched(_) | crate::chips::ChipAction::None => {}
        }
        self.fit_views();
        ui.add_space(4.0);
        if let Some(slide) = &mut self.slide {
            let was = slide.visible;
            let changed = crate::slide_bar::show(ui, slide);
            if changed.visible {
                let now = slide.visible;
                slide.visible = was;
                self.show_slide(now);
            }
            ui.add_space(4.0);
        }
        let area = ui.available_rect_before_wrap();
        let rects = crate::panels::layout(self.doc.panels.len(), area.width());
        for (i, r) in rects.iter().enumerate() {
            let rect = egui::Rect::from_min_max(
                area.min + r.min.to_vec2() * area.size(),
                area.min + r.max.to_vec2() * area.size(),
            );
            // a gap between panels, none at the area's border
            let gap = 3.0;
            let rect = egui::Rect::from_min_max(
                rect.min
                    + vec2(
                        if r.min.x > 0.0 { gap } else { 0.0 },
                        if r.min.y > 0.0 { gap } else { 0.0 },
                    ),
                rect.max
                    - vec2(
                        if r.max.x < 1.0 { gap } else { 0.0 },
                        if r.max.y < 1.0 { gap } else { 0.0 },
                    ),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .id_salt(("panel", i))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            self.view_ui(&mut child, i);
            if self.doc.panels.len() > 1 && i == self.selected {
                // the panel the inspector shows
                let p = theme_in(ui).palette;
                ui.painter().rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(1.5, p.accent),
                    egui::StrokeKind::Inside,
                );
            }
        }
        self.place_canvases(ui.ctx());
        if let Some(why) = self.refresh.failed().map(str::to_owned) {
            self.refresh_failed_ui(ui, area, &why);
        }
        ui.advance_cursor_after_rect(area);
    }

    /// Why the store could not be read again, over the top of the views, with Retry.
    fn refresh_failed_ui(&mut self, ui: &Ui, area: egui::Rect, why: &str) {
        let t = theme_in(ui);
        let p = t.palette;
        egui::Area::new(egui::Id::unique("refresh-failed"))
            .pivot(egui::Align2::CENTER_TOP)
            // below the panels' own bars
            .fixed_pos(area.center_top() + vec2(0.0, 48.0))
            .constrain_to(area.shrink(8.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.overlay)
                    .stroke(Stroke::new(1.0, p.error))
                    .corner_radius(t.radii.popover)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width((area.width() - 48.0).max(200.0));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icons::WARNING).color(p.error).size(16.0));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{}: {why}", crate::refresh::FAILED))
                                        .color(p.overlay_text),
                                )
                                .wrap(),
                            );
                            if ui.button("Retry").clicked() {
                                self.refresh.ask();
                            }
                        });
                    });
            });
    }

    /// Read the store again when due; at more times written, drop what the views hold of them
    /// and follow them from the last time.
    fn follow_store(&mut self, ctx: &egui::Context, now: f64) {
        let followed = match (&self.dataset.store, self.dataset.mesh()) {
            (Some(store), _) => Some(crate::refresh::Followed::Voxels(store.clone())),
            (None, Some(mesh)) => Some(crate::refresh::Followed::Mesh(mesh)),
            (None, None) => None,
        };
        let Some((before, after)) = self.refresh.poll(ctx, followed, now) else {
            return;
        };
        // the mesh's values of the times written since are read (what was not written is asked
        // for again)
        self.presenter.retry_mesh();
        for &id in self.vars.values() {
            for t in before..after {
                self.stage.forget_time(id, t);
            }
        }
        // a variable whose values grew beyond what its half floats hold is normalised again,
        // and its bricks read again
        let vars: Vec<(String, VolumeId)> =
            self.vars.iter().map(|(n, &id)| (n.clone(), id)).collect();
        for (name, id) in vars {
            let Some(source) = self.presenter.source(&name).cloned() else {
                continue;
            };
            // its scale by its newest values
            self.take_sample(id, &name, source.clone());
            let holds = self
                .normalised
                .get(&id)
                .is_none_or(|g| g.holds_values(source.value_range()));
            if holds {
                continue;
            }
            let spec = self.spec_of(&name);
            if let Err(e) = self.add_volume(id, source.clone(), spec) {
                eprintln!("{name}: {e}");
                continue;
            }
            for t in 0..source.times() {
                self.stage.forget_time(id, t);
            }
        }
        // a view at the last time written follows the run
        if !self.playback.playing && self.time + 1 >= before as usize && after > 0 {
            self.show_time(after as usize - 1, now);
        }
        self.stage.retry_failed();
        self.samples.retry_failed();
    }

    fn view_ui(&mut self, ui: &mut Ui, index: usize) {
        let t = theme_in(ui);
        let p = t.palette;
        let Some(panel) = self.doc.panels.get(index) else {
            return;
        };
        let variable = panel.variable.clone();
        let three_d = panel.settings.view == PanelView::ThreeD && self.store_3d();
        let panel_mode = panel.settings.mode;
        let (rect, response) = panel2d::allocate(ui, &format!("Panel {}: {variable}", index + 1));
        let size = pixels(ui, rect);
        let oid = ui.scope_id().with(("view", index));
        // the legend over the panel where it holds it, else in the side panel where shown
        let in_panel = crate::legend::holds(rect, self.side_shown);
        if self.legend_aside.len() <= index {
            self.legend_aside.resize(index + 1, false);
        }
        // (in the side panel once it is opened, on a phone)
        self.legend_aside[index] = !in_panel;
        // the legend's box where it has something to show (a geometry alone has but its keys)
        let parts = in_panel.then(|| self.legend_parts(index));
        let body = parts.as_ref().is_some_and(LegendParts::body);
        let shown = [
            self.times.get(self.time).is_some(),
            body,
            rect.width() > 200.0,
        ];
        // the geometry's keys keep their room while a geometry is added, shown or not: the
        // fitted slice stays where it is as they come and go
        let keys = self.geometry.as_ref().filter(|_| in_panel).and_then(|_| {
            ui.ctx()
                .data(|d| d.get_temp::<egui::Vec2>(oid.with("keys")))
        });
        let bands = bands(ui.ctx(), rect, oid, shown, keys);
        let port = ViewPort {
            panel: index,
            size: [size.0, size.1],
            scale: ui.pixels_per_point(),
            clear: bands.clear,
        };
        if self.chrome.len() <= index {
            self.chrome.resize(
                index + 1,
                PanelChrome {
                    panel: egui::Rect::NOTHING,
                    slice: None,
                    overlays: Vec::new(),
                    scale_bar: None,
                    view_toggle: None,
                    floating: Vec::new(),
                    markers: Vec::new(),
                    hint_rooms: Vec::new(),
                    hint_over: None,
                },
            );
        }
        if self.clears.len() <= index {
            self.clears.resize(index + 1, ViewPort::CLEAR);
        }
        if self.legends.len() <= index {
            self.legends.resize(index + 1, None);
        }
        self.clears[index] = bands.clear;

        {
            let view = &mut self.views[index];
            // (fitted again where the view's shape changed and nobody moved its camera: one
            // address shows one picture at one size, whatever sizes the window had before)
            if rect.is_positive() {
                view.fit_to(rect.aspect_ratio());
            }
            view.rect = rect;
        }
        let mut points_per_um = None;
        if response.clicked() || response.drag_started() {
            self.selected = index;
        }
        if three_d {
            let view = &mut self.views[index];
            view.interact(ui, &response);
            points_per_um = Some(view.points_per_unit(rect.height()));
            // the 3D panels share one camera, which the document keeps
            if view.moving || view.spinning() || response.double_clicked() {
                let (head, tail) = self.views.split_at_mut(index);
                let (this, rest) = tail.split_first_mut().expect("the panel's view");
                for other in head.iter_mut().chain(rest.iter_mut()) {
                    other.follow(this);
                }
            }
            // a link holds the camera where the user (or a link) put it, not a fitted one
            let view = &self.views[index];
            self.doc.shared.camera = view.touched().then(|| view.state());
        } else if let Some(fitted) = self.presenter.view2d(&self.doc, &port) {
            panel2d::interact(ui, &response, &mut self.doc.shared, fitted);
            let framing = self.presenter.view2d(&self.doc, &port).unwrap_or(fitted);
            points_per_um = Some((1.0 / framing.um_per_point) as f32);
        }
        // the document's time and the panel's picture
        self.doc.shared.time = self.times.get(self.time).copied();
        self.presenter.look.background = linear(self.view_bg);
        // (drawn where the document shows them: the presenter's to hide)
        self.presenter.look.bounds = Some(linear(voxstrata_ui::tokens::VIEW_BOUNDS));
        // the tags' colours stand out on the views' background (dark in either theme)
        self.presenter.look.tags = crate::mesh::tag_colours();
        // a surface whose values could not be read: bare, in the theme's neutral
        self.presenter.look.bare = linear(voxstrata_ui::theme_in(ui).palette.muted);
        self.presenter.set_coarser(self.stage.volumes_coarser());
        for (id, why) in self.stage.take_volume_refusals() {
            self.presenter.volume_refused(id, why);
        }
        // the slide under the data as the document keeps it: the presenter draws the data over
        // it at its opacity over a slide, and shows and hides the layers as the document says
        if let Some(slide) = &self.slide {
            self.doc.shared.slide_shown = slide.visible;
            self.doc.shared.slide_opacity = slide.opacity;
            self.doc.shared.data_over_slide = slide.data_opacity.clamp(0.0, 1.0);
        }
        self.presenter
            .set_slide(self.slide.as_ref().map(crate::slide::Shown::layer));
        let (mut scene, requests, mut notes) = self.presenter.frame(&self.doc, &[port]);
        // the mesh's surfaces of this frame go on the stage before it draws
        crate::mesh::apply(&mut self.presenter, &mut self.stage);
        if scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Tubes(_)))
        {
            self.tubes_drawn += 1;
        }
        // (the geometry's chains are no flow)
        let flow_layers = scene
            .layers
            .iter()
            .filter(|l| !voxstrata_doc::present::is_geometry_layer(l.id));
        for layer in flow_layers {
            match &layer.kind {
                LayerKind::Lines(l) => {
                    self.flow_drawn[0] += l.segments.len();
                    if let Some(kept) = &mut self.drawn_flow {
                        kept.lines.push(l.clone());
                    }
                }
                LayerKind::Glyphs(g) => {
                    self.flow_drawn[1] += g.arrows.len();
                    if let Some(kept) = &mut self.drawn_flow {
                        kept.arrows.push(g.arrows.clone());
                    }
                }
                _ => {}
            }
        }
        let id = Presenter::view_id(index);
        if !scene.views.iter().any(|v| v.id == id) {
            // the variable is not open (yet)
            ui.painter().rect_filled(rect, 0.0, self.view_bg);
            let failed = self.unopened.contains(&variable);
            let what = if failed {
                format!("{variable} could not be opened.")
            } else {
                format!("Opening {variable}\u{2026}")
            };
            // the words in the middle, and under them the button to read it again
            let middle = egui::Rect::from_center_size(
                rect.center(),
                vec2(rect.width() - 16.0, t.sizes.control_large + 32.0),
            );
            let place = egui::UiBuilder::new()
                .max_rect(middle)
                .layout(egui::Layout::top_down(egui::Align::Center));
            let again = over_view(ui, place, |ui| {
                let muted = theme_in(ui).palette.muted;
                ui.add(
                    egui::Label::new(RichText::new(what).size(t.text.body).color(muted)).truncate(),
                );
                failed && {
                    let again = ui.button("Retry");
                    again.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("Read {variable} again"),
                        )
                    });
                    again.clicked()
                }
            });
            if again {
                self.open_unopened(&variable);
            }
            return;
        }
        if three_d {
            // the orbit's camera: the view keeps its inertia
            let view = &self.views[index];
            for v in &mut scene.views {
                v.camera = view.camera();
                // moving at the scale whose frames meet the target; at rest at full resolution
                v.volume_scale =
                    if (view.moving || view.spinning()) && !self.doc.shared.volume.full_moving {
                        self.motion_scale.scale()
                    } else {
                        1.0
                    };
            }
        }
        let mut kinds = [0; GEOMETRY_KINDS.len()];
        for layer in &scene.layers {
            if voxstrata_doc::present::is_geometry_layer(layer.id) && layer.visible {
                kinds[match layer.kind {
                    LayerKind::Tubes(_) => 0,
                    LayerKind::Points(_) => 1,
                    LayerKind::Fem(_) => 2,
                    LayerKind::Lines(_) => 3,
                    _ => 4,
                }] += 1;
            }
        }
        if self.geometry_drawn.len() <= index {
            self.geometry_drawn.resize(index + 1, kinds);
        }
        self.geometry_drawn[index] = kinds;
        // how many of the geometry's points this panel draws: of a dense set a part
        let camera = scene.views.iter().find(|v| v.id == id).map(|v| v.camera);
        let points_drawn = camera.and_then(|camera| {
            let made = [self.dataset.geometry.as_ref(), self.geometry.as_ref()];
            let mut drawn = None;
            for layer in &scene.layers {
                if let LayerKind::Points(points) = &layer.kind
                    && layer.visible
                    && voxstrata_doc::present::is_geometry_layer(layer.id)
                    && let Some(of) = made
                        .iter()
                        .flatten()
                        .find_map(|m| m.points_drawn(points, &camera, size))
                {
                    drawn = Some(drawn.unwrap_or(0) + of.drawn);
                }
            }
            drawn
        });
        if self.points_drawn.len() <= index {
            self.points_drawn.resize(index + 1, None);
        }
        self.points_drawn[index] = points_drawn;
        if self.kept_layers.is_some() {
            if self.kept_cameras.len() <= index {
                self.kept_cameras.resize(index + 1, None);
            }
            self.kept_cameras[index] = scene.views.iter().find(|v| v.id == id).map(|v| v.camera);
        }
        if let Some(kept) = &mut self.kept_layers {
            if kept.len() <= index {
                kept.resize(index + 1, Vec::new());
            }
            kept[index] = scene.layers.clone();
        }
        // the picture is drawn without the bricks which could not be read: said over it
        let time_shown = self.presenter.panel_time(&self.doc, index);
        let unread = self.stage.failed().into_iter().find(|(v, k, _)| {
            let of = |r: &Request| r.source == *v && r.key == *k;
            if three_d {
                self.vars.get(&variable) == Some(v) && k.time == time_shown
            } else {
                requests.iter().any(of)
            }
        });
        if let Some((_, _, why)) = unread {
            notes.push(PanelNote {
                panel: index,
                text: voxstrata_doc::said::unread_text(&format!("Some values of {variable}"), &why),
            });
        }
        self.wanted
            .extend(requests.into_iter().map(|r| (r.source, r.key)));
        self.notes.retain(|n| n.panel != index);
        self.notes.extend(notes);
        let drawn = self
            .stage
            .draw(index as u64, scene.clone(), id, size, three_d);
        self.wanted.extend(drawn.requests);
        match drawn.texture {
            Some(rendered) => {
                let view = &mut self.views[index];
                // egui shows the target drawn: registered again where it is another one (its
                // size changed, or it was made anew)
                let texture = match &view.texture {
                    Some((id, registered)) => {
                        let id = *id;
                        if *registered != rendered {
                            self.egui_renderer
                                .write()
                                .update_egui_texture_from_wgpu_texture(
                                    &self.gpu.device,
                                    &rendered,
                                    wgpu::FilterMode::Linear,
                                    id,
                                );
                        }
                        id
                    }
                    None => self.egui_renderer.write().register_native_texture(
                        &self.gpu.device,
                        &rendered,
                        wgpu::FilterMode::Linear,
                    ),
                };
                view.texture = Some((texture, rendered));
                egui::Image::new((texture, rect.size()))
                    .uv(full_uv())
                    .corner_radius(t.radii.control)
                    .paint_at(ui, rect);
            }
            None => self.show_canvas(ui, index, rect),
        }
        // the probe and the pinned points
        let aim = match (three_d, panel_mode) {
            (false, _) => Aim::Plane,
            (true, Mode3d::Iso) => Aim::Surfaces,
            (true, _) => Aim::Solid,
        };
        // the probe reads the data: the iso-surfaces in iso mode, else every layer but the
        // geometry's (its areas, lines and points lie over the data and are never hit)
        let geometry = scene
            .layers
            .iter()
            .any(|l| voxstrata_doc::present::is_geometry_layer(l.id));
        let among = if aim == Aim::Surfaces {
            Some(
                scene
                    .layers
                    .iter()
                    .filter(|l| matches!(l.kind, LayerKind::Mesh(_)))
                    .map(|l| l.id)
                    .collect::<Vec<_>>(),
            )
        } else if geometry {
            Some(
                scene
                    .layers
                    .iter()
                    .filter(|l| !voxstrata_doc::present::is_geometry_layer(l.id))
                    .map(|l| l.id)
                    .collect(),
            )
        } else {
            None
        };
        let plane = if three_d {
            None
        } else {
            self.presenter
                .slice_bar(&self.doc)
                .map(|bar| (bar.axis.index(), bar.position))
        };
        // the clip of the panel's layers (one for all of them)
        let view = scene.views.iter().find(|v| v.id == id);
        let clip = view.and_then(|v| {
            scene
                .layers
                .iter()
                .filter(|l| l.visible && v.layers.contains(&l.id))
                .find_map(|l| layer_clip(&l.kind))
        });
        if index == 0 {
            self.points.tube_layers.clear();
        }
        self.points.tube_layers.extend(
            scene
                .layers
                .iter()
                .filter(|l| matches!(l.kind, LayerKind::Tubes(_)))
                .filter(|l| view.is_some_and(|v| v.layers.contains(&l.id)))
                .map(|l| l.id),
        );
        self.follow_hidden(index, rect, ui.pixels_per_point(), &scene, drawn.redrawn);
        let markers = view
            .map(|v| self.draw_markers(ui, index, rect, &v.camera, plane, clip))
            .unwrap_or_default();
        self.point_input(ui, index, &response, aim, among, drawn.redrawn, &markers);
        let focused = response.has_focus();
        ui.painter().rect_stroke(
            rect,
            t.radii.control,
            Stroke::new(1.0, if focused { p.accent } else { p.line }),
            egui::StrokeKind::Inside,
        );
        let what = if three_d {
            let mode = match (panel_mode, self.volume_look().mode) {
                (Mode3d::Cutaway, _) => "cutaway",
                (Mode3d::Iso, _) => "iso",
                (Mode3d::Volume, VolumeMode::Composite) => "volume",
                (Mode3d::Volume, VolumeMode::Mip) => "MIP",
            };
            format!("{mode} \u{00b7} 3D")
        } else {
            match self.presenter.slice_bar(&self.doc) {
                Some(bar) => format!(
                    "{} = {} \u{00b5}m",
                    ["x", "y", "z"][bar.axis.index()],
                    format_value(bar.position as f32)
                ),
                None => "2D".to_owned(),
            }
        };
        let notes: Vec<String> = self
            .notes
            .iter()
            .filter(|n| n.panel == index)
            .map(|n| n.text.clone())
            .collect();
        // a narrow panel leaves 2D and 3D to the settings and the buttons over the panels, and
        // the plane to the slice bar
        let roomy = rect.width() >= 300.0;
        // a panel of the geometry alone (of no raster) is named by it
        let alone = self.geometry.as_ref().filter(|_| variable.is_empty());
        let (title, what) = match alone {
            Some(g) => (
                g.shown.name.clone(),
                if three_d {
                    "geometry \u{00b7} 3D"
                } else {
                    "geometry \u{00b7} 2D"
                }
                .to_owned(),
            ),
            None => (variable.clone(), what),
        };
        // the probe's readout comes and goes with the pointer: above the time and the scale
        // bar's row, over the picture, so that it never moves the fitted slice; in a panel too
        // low for it there, at the panel's top, and what it would cover (the title, which it
        // names, the time, the scale bar) is not drawn while it is
        let probe_id = oid.with("probe");
        let time =
            overlay_rect(ui.ctx(), rect, Corner::BottomLeft, oid.with("bl")).filter(|_| shown[0]);
        let floor = time
            .map(|t| t.top())
            .into_iter()
            .chain(bands.bar_row.map(|r| r.top()))
            .fold(f32::INFINITY, f32::min);
        let readout_height =
            overlay_rect(ui.ctx(), rect, Corner::BottomLeft, probe_id).map_or(0.0, |r| r.height());
        let above = rect.with_max_y(
            (floor - CHROME_GAP + OVERLAY_INSET)
                .max(rect.top() + readout_height + 2.0 * OVERLAY_INSET)
                .min(rect.bottom()),
        );
        let readout = self
            .reads_on(index)
            .then(|| overlay_rect(ui.ctx(), above, Corner::BottomLeft, probe_id))
            .flatten();
        let covered = |at: Option<egui::Rect>| {
            at.zip(readout)
                .is_some_and(|(at, readout)| at.intersects(readout))
        };
        let title_at = overlay_rect(ui.ctx(), rect, Corner::TopLeft, oid.with("tl"));
        let title_drawn = !covered(title_at);
        // the legend and the geometry's keys likewise, and where the panel is too low to hold
        // the legend under its tools (their rooms kept, so that nothing moves as they go)
        let at = |corner, key: &str| overlay_rect(ui.ctx(), rect, corner, oid.with(key));
        let legend_drawn = {
            let legend = at(Corner::BottomRight, "br");
            let reaches_tools = legend
                .zip(at(Corner::TopRight, "tr"))
                .is_some_and(|(legend, tools)| legend.top() < tools.bottom() + CHROME_GAP);
            !covered(legend) && !reaches_tools
        };
        // what the tools leave of the panel's width at its top, for the content of an overlay
        // in its left corner (its margins and its line apart)
        let beside_tools = at(Corner::TopRight, "tr").map_or(f32::INFINITY, |tools| {
            (tools.left() - CHROME_GAP - rect.left() - OVERLAY_INSET - 18.0).max(24.0)
        });
        if title_drawn {
            // the title ends before the tools: without what the view is where both do not fit,
            // and cut short where it alone does not
            let width = |text: egui::WidgetText| {
                text.into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
                .size()
                .x
            };
            let name = text(title.as_str(), weight::SEMIBOLD);
            let what = RichText::new(what).weak();
            let both = width(name.clone().into())
                + ui.spacing().item_spacing.x
                + width(what.clone().into());
            overlay(ui, rect, Corner::TopLeft, oid.with("tl"), |ui| {
                ui.set_max_width(beside_tools);
                ui.add(egui::Label::new(name).truncate());
                if roomy && both <= beside_tools {
                    ui.label(what);
                }
            });
        }
        let store_3d = self.store_3d();
        let mut view_toggle = None;
        overlay(ui, rect, Corner::TopRight, oid.with("tr"), |ui| {
            ui.horizontal(|ui| {
                if store_3d && roomy {
                    let mut kind = usize::from(three_d);
                    let toggle = segmented(ui, &mut kind, &["2D", "3D"], Some(84.0));
                    view_toggle = Some(toggle.rect);
                    if toggle.changed() {
                        self.doc.panels[index].settings.view =
                            [PanelView::TwoD, PanelView::ThreeD][kind];
                    }
                }
                if icon_button(
                    ui,
                    icons::ARROW_COUNTER_CLOCKWISE,
                    if three_d {
                        "Reset camera"
                    } else {
                        "Fit the slice"
                    },
                    Some(if three_d { "double-click" } else { "Home" }),
                )
                .clicked()
                {
                    if three_d {
                        self.views.iter_mut().for_each(ViewState::reset);
                    } else {
                        self.doc.shared.view2d = None;
                    }
                }
                if self.doc.panels.len() > 1 {
                    let gear = icon_button(
                        ui,
                        icons::GEAR_SIX,
                        &format!("Settings of panel {}", index + 1),
                        None,
                    );
                    let caps = self.presenter.caps(&self.doc, index);
                    let flow = self.presenter.flow_offer();
                    let tags = self.presenter.outline_tags();
                    let steady = self.steady(index);
                    let offered = crate::settings_popover::Offered {
                        caps: &caps,
                        flow: &flow,
                        tags: &tags,
                        steady,
                    };
                    crate::settings_popover::show(ui, &gear, index, &mut self.doc, &offered);
                }
            });
        });
        // (the time, as the legend, only where the panel holds it under what is at its top)
        let time_drawn = self.times.get(self.time).is_some()
            && !covered(time)
            && !time.zip(title_at).is_some_and(|(time, title)| {
                title_drawn && time.top() < title.bottom() + CHROME_GAP
            });
        if let Some(&now) = self.times.get(self.time)
            && time_drawn
        {
            let (per, unit) =
                voxstrata_ui::widgets::readable_unit(&self.times, &self.dataset.time_unit());
            let now = now / per;
            overlay(ui, rect, Corner::BottomLeft, oid.with("bl"), |ui| {
                ui.label(RichText::new("t").weak());
                ui.label(RichText::new(format_value(now as f32)).monospace().strong());
                if !unit.is_empty() {
                    ui.label(RichText::new(unit).weak());
                }
            });
        }
        // the legend over the panel where it holds it, else in the side panel (where that is
        // shown): its colour bar (and the iso levels, the mesh's line, the flow's) in the
        // corner, the geometry's keys in their own box above it, which comes and goes with the
        // geometry without moving the fitted slice
        let mut keys_rect = None;
        if let Some(parts) = parts {
            // the overlay's room: the panel's width but its insets, margins and stroke, and the
            // time's box beside it on the bottom row
            let beside = time.map_or(0.0, |t| t.width() + CHROME_GAP);
            let room = (rect.width() - 2.0 * OVERLAY_INSET - 18.0 - beside).max(0.0);
            let bar_width = LEGEND_BAR.min(room);
            let (shown_bar, br) = if body {
                let body = |ui: &mut Ui| {
                    ui.vertical(|ui| {
                        self.legend_body(ui, index, &parts, (bar_width, room), oid.with("iso"))
                    })
                    .inner
                };
                let (corner, id) = (Corner::BottomRight, oid.with("br"));
                let bar = if legend_drawn {
                    overlay(ui, rect, corner, id, body)
                } else {
                    voxstrata_ui::widgets::overlay_room(ui, rect, corner, id, body)
                };
                let at = overlay_rect(ui.ctx(), rect, Corner::BottomRight, oid.with("br"));
                (bar.filter(|_| legend_drawn), at)
            } else {
                (None, None)
            };
            let keys_at = |ui: &Ui| {
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                overlay_rect(ui.ctx(), above, Corner::BottomRight, oid.with("keys"))
            };
            if parts.extras() && !covered(keys_at(ui)) {
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                overlay(ui, above, Corner::BottomRight, oid.with("keys"), |ui| {
                    ui.vertical(|ui| legend_extras(ui, &parts, bar_width, room));
                });
                keys_rect = overlay_rect(ui.ctx(), above, Corner::BottomRight, oid.with("keys"));
            } else if parts.extras() {
                // (under the readout: their room alone)
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                voxstrata_ui::widgets::overlay_room(
                    ui,
                    above,
                    Corner::BottomRight,
                    oid.with("keys"),
                    |ui| {
                        ui.vertical(|ui| legend_extras(ui, &parts, bar_width, room));
                    },
                );
            } else if !parts.hidden_keys.is_empty() {
                // the keys of a geometry which is hidden: their room alone
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                voxstrata_ui::widgets::overlay_room(
                    ui,
                    above,
                    Corner::BottomRight,
                    oid.with("keys"),
                    |ui| {
                        ui.vertical(|ui| legend_extras(ui, &parts, bar_width, room));
                    },
                );
            }
            if let (Some(at), Some(bar)) = (br, shown_bar) {
                self.legends[index] = Some(parts.shown(bar, LegendPlace::Panel(at)));
            }
        }
        // the readout over the legend where a low panel has no room beside it
        let mut probe_rect = None;
        if self.reads_on(index) {
            let legend = overlay_rect(ui.ctx(), rect, Corner::BottomRight, oid.with("br"))
                .filter(|_| shown[1]);
            if let Some(readout) = readout
                && (covered(legend) || covered(keys_rect))
            {
                ui.painter()
                    .rect_filled(readout.intersect(rect), t.radii.control, p.view);
            }
            // (its room: from the panel's top to the parts at its bottom, but its margins and its
            // line)
            let room = floor.min(rect.bottom() - OVERLAY_INSET + CHROME_GAP)
                - CHROME_GAP
                - rect.top()
                - OVERLAY_INSET
                - 10.0;
            // (beside the tools it ends before them: its place wraps there)
            let tools = overlay_rect(ui.ctx(), rect, Corner::TopRight, oid.with("tr"));
            let limit = readout
                .zip(tools)
                .filter(|(readout, tools)| readout.top() < tools.bottom() + CHROME_GAP)
                .map(|_| beside_tools);
            overlay(ui, above, Corner::BottomLeft, probe_id, |ui| {
                ui.vertical(|ui| {
                    if let Some(limit) = limit {
                        ui.set_max_width(limit);
                    }
                    self.probe_readout(ui, index, room);
                });
            });
            probe_rect = overlay_rect(ui.ctx(), above, Corner::BottomLeft, probe_id);
        }
        // the notes come and go (with the time, the budget): below the title and the controls,
        // over the picture, so that they never move the fitted slice; above the probe and the
        // overlays at the bottom, as many as there is room for
        let mut notes_rect = None;
        if !notes.is_empty() {
            let ctx = ui.ctx().clone();
            let at = |corner, key: &str| overlay_rect(&ctx, rect, corner, oid.with(key));
            let head = [at(Corner::TopLeft, "tl"), at(Corner::TopRight, "tr")]
                .into_iter()
                .flatten()
                .map(|r| r.bottom())
                .fold(rect.top() + OVERLAY_INSET, f32::max);
            let floor = [
                probe_rect,
                at(Corner::BottomLeft, "bl").filter(|_| shown[0]),
                at(Corner::BottomRight, "br").filter(|_| shown[1]),
                keys_rect,
            ]
            .into_iter()
            .flatten()
            .map(|r| r.top())
            .fold(rect.bottom() - OVERLAY_INSET, f32::min);
            let room = egui::Rect::from_min_max(
                egui::pos2(rect.left(), head + CHROME_GAP - OVERLAY_INSET),
                egui::pos2(rect.right(), floor - CHROME_GAP + OVERLAY_INSET),
            );
            let fitting = fitting_notes(ui, &notes, room);
            if !fitting.is_empty() {
                overlay(ui, room, Corner::TopLeft, oid.with("notes"), |ui| {
                    ui.vertical(|ui| {
                        let p = voxstrata_ui::theme_in(ui).palette;
                        for (note, left_out) in &fitting {
                            let colour = if *left_out { p.muted } else { p.warning };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(note).color(colour).size(t.text.small),
                                )
                                .wrap(),
                            );
                        }
                    });
                });
                notes_rect = overlay_rect(ui.ctx(), room, Corner::TopLeft, oid.with("notes"));
            }
        }
        // where the slice lies (a 2D panel's)
        let slice = (!three_d)
            .then(|| self.presenter.slice_rect(&self.doc, &port))
            .flatten()
            .map(|[x0, y0, x1, y1]| {
                egui::Rect::from_min_max(rect.min + vec2(x0, y0), rect.min + vec2(x1, y1))
            });
        // a scale bar of about a sixth of the view's width, in its row (between the overlays at
        // the bottom, else above them), centred on the picture as far as the row lets it
        let mut drawn_bar = None;
        if let Some(ppu) = points_per_um
            && ppu.is_finite()
            && ppu > 0.0
            && let Some(row) = bands.bar_row
            && !covered(Some(row))
        {
            let length = nice_length((rect.width() / 6.0).min(row.width() - 8.0) / ppu);
            let bar = length * ppu;
            let width = (bar.max(60.0) + 8.0).min(row.width());
            let middle = slice.map_or(rect.center().x, |s| s.center().x);
            let x = middle.clamp(
                row.left() + 0.5 * width,
                (row.right() - 0.5 * width).max(row.left() + 0.5 * width),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_center_size(
                        egui::pos2(x, row.center().y),
                        vec2(width, row.height()),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::Center)),
            );
            // over a slide (light where it has no tissue) on a backing, else lost there
            let label = format_length(length);
            let over_slide = self.slide.as_ref().is_some_and(|s| s.visible);
            drawn_bar = Some(if over_slide {
                scale_bar_backed(&mut child, bar, &label).rect
            } else {
                scale_bar(&mut child, bar, &label).rect
            });
        }
        // where it all is, for tests
        let ctx = ui.ctx().clone();
        let mut overlays: Vec<(&'static str, egui::Rect)> = [
            (Corner::TopLeft, "tl", title_drawn),
            (Corner::TopRight, "tr", true),
            (Corner::BottomLeft, "bl", shown[0] && time_drawn),
            (Corner::BottomRight, "br", shown[1] && legend_drawn),
        ]
        .into_iter()
        .filter(|(_, _, on)| *on)
        .filter_map(|(corner, key, _)| {
            Some((key, overlay_rect(&ctx, rect, corner, oid.with(key))?))
        })
        .collect();
        if let Some(keys) = keys_rect {
            overlays.push(("keys", keys));
        }
        let floating = [("notes", notes_rect), ("probe", probe_rect)]
            .into_iter()
            .filter_map(|(key, r)| Some((key, r?)))
            .collect();
        // the probe's readout where it is drawn, else where it was last (a pointer on the panel
        // brings it back)
        let readout =
            probe_rect.or_else(|| overlay_rect(&ctx, above, Corner::BottomLeft, probe_id));
        let hint_rooms = hint_rooms(rect, &overlays, view_toggle, notes_rect, drawn_bar, readout);
        let tools = overlay_rect(&ctx, rect, Corner::TopRight, oid.with("tr"))
            .map_or(rect.top(), |r| r.bottom());
        // (under the tools, and under the readout at the panel's top or above it at its bottom)
        let within = rect.shrink(CHROME_GAP).with_min_y(tools + CHROME_GAP);
        let hint_over = Some(match readout {
            Some(r) if r.center().y < rect.center().y => {
                within.with_min_y(within.top().max(r.bottom() + CHROME_GAP))
            }
            Some(r) => within.with_max_y(r.top() - CHROME_GAP),
            None => within,
        })
        .filter(|r| r.is_positive());
        self.chrome[index] = PanelChrome {
            panel: rect,
            slice,
            overlays,
            scale_bar: drawn_bar,
            view_toggle,
            floating,
            markers,
            hint_rooms,
            hint_over,
        };
    }

    /// Panel `index`'s picture is its canvas under the window (drawn by the render worker):
    /// egui leaves the panel's `rect` clear and says where the canvas goes. Its corners take the
    /// colour around the panel, as the picture's do on the window's own thread.
    fn show_canvas(&mut self, ui: &mut Ui, index: usize, rect: egui::Rect) {
        let t = theme_in(ui);
        let radius = f32::from(t.radii.control);
        ui.painter().add(egui::Shape::Clear(rect));
        ui.painter()
            .with_clip_rect(rect.intersect(ui.clip_rect()))
            .rect_stroke(
                rect,
                t.radii.control,
                Stroke::new(radius, t.palette.bg),
                egui::StrokeKind::Outside,
            );
        self.canvases
            .push((index, rect.intersect(ui.clip_rect()), rect));
    }

    /// The panels' canvases of this frame, in a layer behind the window's: the panels' own
    /// widgets, in front, keep the pointer over them (the canvases take none).
    fn place_canvases(&mut self, ctx: &egui::Context) {
        let canvases = std::mem::take(&mut self.canvases);
        if canvases.is_empty() {
            return;
        }
        let radius = f32::from(theme(ctx).radii.control);
        let area = egui::Id::unique("studio-view-canvases");
        let layer = egui::Area::new(area)
            .order(egui::Order::Background)
            .fixed_pos(egui::Pos2::ZERO)
            .interactable(false)
            .show(ctx, |ui| {
                for &(index, clip, rect) in &canvases {
                    let id = egui::Id::unique(("studio-view-canvas", index));
                    ui.set_clip_rect(clip);
                    egui::EmbeddedView::new(id).clear(false).show_in(ui, rect);
                    self.stage.show_below(id, index as u64, radius);
                }
            })
            .response
            .layer_id;
        // the window's own layer goes right after the canvases' (in front of them)
        ctx.set_sublayer(layer, egui::LayerId::background());
    }

    fn performance_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect(
            rect,
            t.radii.control,
            p.panel,
            Stroke::new(1.0, p.line),
            egui::StrokeKind::Inside,
        );
        let inner = rect.shrink(8.0);
        self.frame_times_rect = Some(inner);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        let samples: Vec<f32> = self.stats.iter().map(|&(_, ms, _)| ms).collect();
        self.frame_times_drawn = Some(crate::frame_times::show(&mut ui, &samples, STATS));
    }
}

/// The field to type the address of a store to add in, `label` its name, and its Add button
/// (`enabled`: not while one is being added): the address added (on Add or Enter), none where
/// Escape closed it, nothing yet otherwise.
fn address_field(
    ui: &mut Ui,
    address: &mut String,
    hint: &str,
    label: &str,
    enabled: bool,
) -> Option<Option<String>> {
    let t = theme_in(ui);
    ui.add_space(2.0);
    let done = ui
        .horizontal(|ui| {
            let button_width = 48.0;
            let edit = ui.add(
                egui::TextEdit::singleline(address)
                    .hint_text(hint)
                    .font(egui::TextStyle::Small)
                    .desired_width(
                        ui.available_width() - button_width - ui.spacing().item_spacing.x,
                    ),
            );
            edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
            // Enter adds as the button does: not while one is being added
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && enabled;
            let escape = edit.has_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            let add = ui.add_enabled(
                enabled,
                egui::Button::new(RichText::new("Add").size(t.text.small))
                    .min_size(vec2(button_width, 0.0)),
            );
            if (add.clicked() || enter) && !address.trim().is_empty() {
                Some(Some(std::mem::take(address)))
            } else if escape {
                address.clear();
                Some(None)
            } else {
                None
            }
        })
        .inner;
    ui.add_space(2.0);
    done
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

struct Panes<'a> {
    s: &'a mut Studio,
    /// The theme's colours (the tab bars').
    p: voxstrata_ui::tokens::Palette,
}

impl Behavior<Pane> for Panes<'_> {
    fn pane_ui(&mut self, ui: &mut Ui, _tile_id: TileId, pane: &mut Pane) -> UiResponse {
        match *pane {
            Pane::Views => self.s.views_ui(ui),
            Pane::Performance => self.s.performance_ui(ui),
            Pane::Courses => self.s.courses_ui(ui),
            Pane::Totals => self.s.totals_ui(ui),
        }
        UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        match *pane {
            Pane::Views => "Views".into(),
            Pane::Performance => "Performance".into(),
            Pane::Courses => "Time courses".into(),
            Pane::Totals => "Totals over time".into(),
        }
    }

    fn on_tab_button(
        &mut self,
        tiles: &mut Tiles<Pane>,
        tile_id: TileId,
        button_response: egui::Response,
    ) -> egui::Response {
        if let Some(egui_tiles::Tile::Pane(pane)) = tiles.get(tile_id) {
            let title = self.tab_title_for_pane(pane).text().to_owned();
            self.s.dock_tabs.push((title, button_response.rect));
        }
        button_response
    }

    fn simplification_options(&self) -> SimplificationOptions {
        SimplificationOptions {
            all_panes_must_have_tabs: false,
            ..Default::default()
        }
    }

    fn gap_width(&self, _style: &egui::Style) -> f32 {
        6.0
    }

    fn tab_bar_height(&self, _style: &egui::Style) -> f32 {
        28.0
    }

    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> Color32 {
        self.p.bg
    }

    fn tab_bg_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &Tiles<Pane>,
        _tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> Color32 {
        if state.active {
            self.p.panel
        } else {
            Color32::TRANSPARENT
        }
    }

    fn tab_outline_stroke(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &Tiles<Pane>,
        _tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> Stroke {
        if state.active {
            Stroke::new(1.0, self.p.line)
        } else {
            Stroke::NONE
        }
    }

    fn tab_bar_hline_stroke(&self, _visuals: &egui::Visuals) -> Stroke {
        Stroke::new(1.0, self.p.line)
    }

    fn tab_text_color(
        &self,
        _visuals: &egui::Visuals,
        _tiles: &Tiles<Pane>,
        _tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> Color32 {
        if state.active {
            self.p.text
        } else {
            self.p.muted
        }
    }

    fn tab_title_spacing(&self, _visuals: &egui::Visuals) -> f32 {
        12.0
    }

    fn resize_stroke(&self, ui: &Ui, _resize_id: egui::Id, state: egui::HighlightState) -> Stroke {
        let p = theme_in(ui).palette;
        match state {
            egui::HighlightState::Idle => Stroke::NONE,
            egui::HighlightState::Hovered => Stroke::new(1.0, p.line),
            egui::HighlightState::Active => Stroke::new(1.0, p.accent),
        }
    }
}

impl eframe::App for StudioApp {
    /// The page's handle reaches the app (its `stats`).
    #[cfg(target_arch = "wasm32")]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(&mut *self)
    }

    fn persist_egui_memory(&self) -> bool {
        // an element's window keeps nothing in its page's storage: its view is its attributes
        self.teller.is_none()
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.clock = raw_input.time;
    }

    /// eframe calls it first in every pass, and alone where it runs no ui pass (a window
    /// minimised or occluded, a page hidden): a run's messages are taken (its frames into its
    /// store, the budget kept), its store read again as it grows and the view kept at its
    /// newest time. What the ui pass does (playback among it) waits until the window is shown.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = self.clock.take().unwrap_or_else(|| ctx.input(|i| i.time));
        self.follow_run(ctx);
        if let Some(s) = self.studio.as_mut() {
            s.follow_store(ctx, now);
            // (one store opens at a time: this one once the other did, or did not)
            if self.opening.is_none() && s.refresh.take_made_again() {
                self.open_again(ctx);
            }
        }
        self.follow_opening(ctx);
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        // the panels' canvases under the window go where egui put them
        if let Some(s) = self.studio.as_mut() {
            s.stage
                .place(&output.platform_output.embedded_views, ctx.zoom_factor());
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.follow_theme(&ctx);
        self.follow_server(&ctx);
        self.follow_link_store(&ctx);
        self.follow_folders(&ctx);
        if self.studio.is_none() && self.run.is_some() {
            self.run_ui(ui);
        } else if self.studio.is_none() && self.server.is_none() {
            self.start_ui(ui);
            self.bare_palette(&ctx);
        } else if self.studio.is_none() || (self.server.is_some() && self.showing_server) {
            self.server_ui(ui);
            self.bare_palette(&ctx);
        } else {
            self.store_ui(ui, frame);
        }
        if let Some(view) = &mut self.server {
            view.dialogs(&ctx);
        }
        self.keep_turning(&ctx);
        if std::mem::take(&mut self.copy_asked) {
            self.copy_link(&ctx);
        }
        self.follow_address(&ctx);
        self.tell_element();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(pulse) = &self.pulse {
                pulse.beat(std::time::Instant::now());
            }
            self.take_screenshot(&ctx);
            self.run_bench(&ctx);
        }
    }
}

impl StudioApp {
    /// The window of the store open.
    fn store_ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let Some(s) = self.studio.as_mut() else {
            return;
        };
        let t = theme(&ctx);
        let p = t.palette;
        s.view_bg = p.view;
        s.tubes_drawn = 0;
        s.flow_drawn = [0; 2];
        if let Some(kept) = &mut s.drawn_flow {
            *kept = DrawnFlow::default();
        }
        s.receive(&ctx);
        s.modes_allowed();
        s.follow_link(&ctx);
        s.play(&ctx);
        s.shortcuts(&ctx);
        s.update_points(&ctx);
        if let Some(id) = s.palette.show(&ctx, &s.commands()) {
            s.run(&ctx, &id);
        }

        let bar = |fill: Color32, x: f32| {
            Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(x as i8, 0))
        };
        Panel::top("title-bar")
            .exact_size(40.0)
            .frame(bar(p.panel, 12.0))
            .show(ui, |ui| s.title_bar(ui));
        Panel::bottom("status-bar")
            .exact_size(24.0)
            .frame(bar(p.panel, 12.0))
            .show(ui, |ui| {
                s.status_bar(ui, frame.info().cpu_usage.map(|c| c * 1000.0))
            });
        // a store of no times and no slice to move (a slide's geometry) has no timeline
        if !s.times.is_empty() || s.presenter.slice_bar(&s.doc).is_some() {
            let shown = Panel::bottom("timeline")
                .frame(
                    Frame::new()
                        .fill(p.panel)
                        .inner_margin(egui::Margin::symmetric(12, 8)),
                )
                .show(ui, |ui| s.timeline(ui));
            s.marks.timeline = shown.response.rect;
        } else {
            s.marks.timeline = egui::Rect::NOTHING;
        }
        s.narrow = ui.ctx().content_rect().width() < NARROW;
        let (left, right) = if s.narrow {
            (s.narrow_left, s.narrow_right)
        } else {
            (s.show_left, s.show_right)
        };
        // a run's page shows its panel in place of the data panel
        if let Some(run) = &mut self.run {
            run.beside(ui, s, left);
        } else if left {
            Panel::left("data-panel")
                .resizable(true)
                .default_size(240.0)
                .size_range(200.0..=360.0)
                .frame(Frame::new().fill(p.panel).inner_margin(10))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| s.data_panel(ui));
                });
        }
        s.side_shown = right;
        s.legends.clear();
        s.legends.resize(s.doc.panels.len(), None);
        s.legend_aside.truncate(s.doc.panels.len());
        if right {
            Panel::right("inspector")
                .resizable(true)
                .default_size(260.0)
                .size_range(220.0..=380.0)
                .frame(Frame::new().fill(p.panel).inner_margin(10))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| s.inspector(ui));
                });
        }
        let info = s.dataset.info();
        s.totals.poll(info.as_ref());
        let now = ctx.input(|i| i.time);
        s.record.poll(info.as_ref(), s.about_open, now);
        if s.about_open
            && let Some(due) = s.record.next_read_in(now)
        {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(due));
        }
        // the dock's panes as tabs where the room left for them is too narrow for two, and
        // beside the views' own tab where it is too low for the views over the dock
        let dock = if ui.available_height() < VIEWS_TABBED {
            Dock::WithViews
        } else if ui.available_width() < DOCK_TABBED {
            Dock::Tabbed
        } else {
            Dock::Beside
        };
        if s.has_totals() != self.tree_totals || dock != self.tree_dock {
            self.tree_totals = s.has_totals();
            self.tree_dock = dock;
            self.tree = layout(self.tree_totals, dock);
        }
        // a geometry of no rasters has no values to follow over time: no time courses
        let courses = !s.dataset.fields.is_empty();
        let pane =
            self.tree.tiles.iter().find_map(|(id, t)| {
                matches!(t, egui_tiles::Tile::Pane(Pane::Courses)).then_some(*id)
            });
        if let Some(pane) = pane
            && self.tree.tiles.is_visible(pane) != courses
        {
            self.tree.tiles.set_visible(pane, courses);
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg).inner_margin(6))
            .show(ui, |ui| {
                s.dock_tabs.clear();
                self.tree.ui(&mut Panes { s, p }, ui);
            });
        let can_save = self.save_file.is_some()
            || self.base.export_dir.is_some()
            || cfg!(not(target_arch = "wasm32")) && self.pick_folder.is_some();
        let Some(s) = self.studio.as_mut() else {
            return;
        };
        s.update_iso(&ctx);
        s.update_lumen();
        s.take_slide_refusals(&ctx);
        if let Some(jobs) = &mut s.mesh_jobs {
            jobs.update(&mut s.presenter);
        }
        for failed in s.flow.update(&mut s.presenter) {
            s.toasts.add(&ctx, ToastKind::Error, failed, 6.0);
        }
        s.request(&ctx);
        // the views of panels closed are let go (not those only not drawn this frame)
        let open: Vec<_> = (0..s.doc.panels.len()).map(Presenter::view_id).collect();
        s.stage.keep_views(&open);
        s.stage.end_frame();
        if s.about_open {
            match (s.record.record(), s.record.error()) {
                // the record shown stays, the read which failed said in it
                (Some(record), failed) => {
                    let asked = crate::about::show(
                        &ctx,
                        &mut s.about_open,
                        &s.dataset.name,
                        record,
                        s.record.last_output(),
                        failed,
                        can_save,
                    );
                    if asked.is_some() {
                        s.input_asked = asked;
                    }
                }
                (None, Some(why)) => {
                    s.toasts.add(
                        &ctx,
                        ToastKind::Error,
                        format!("Studio could not read the record of the run: {why}."),
                        6.0,
                    );
                    s.about_open = false;
                }
                (None, None) => {}
            }
        }
        s.toasts.show(&ctx);

        // frame intervals while the window repaints continuously (idle gaps are not frames);
        // with a render worker, the worker's frames
        let now = ctx.input(|i| i.time);
        let moving = s.views.iter().any(|v| v.moving || v.spinning());
        if s.stage.is_remote() {
            let mut uploads = s.uploads;
            // a frame after a rest has no frame time: the pane shows frames only
            for interval in s.stage.take_frames().iter().filter_map(|f| f.interval_ms) {
                s.stats
                    .push_back((now, interval, std::mem::take(&mut uploads)));
                if moving {
                    s.motion_scale.next(interval);
                }
            }
        } else {
            let dt = ctx.input(|i| i.unstable_dt) * 1000.0;
            if s.busy {
                s.stats.push_back((now, dt, s.uploads));
            }
            if moving {
                s.motion_scale.next(dt);
            }
        }
        while s.stats.len() > STATS {
            s.stats.pop_front();
        }
        let busy = s.requests > 0
            || !s.stage.settled()
            || s.playback.playing
            || s.iso_jobs.busy()
            || s.points.busy()
            || s.lumen_reads.in_flight() > 0
            || s.samples.pending() > 0
            || s.flow.busy()
            || s.totals.busy()
            || s.record.busy()
            || s.refresh.busy()
            || s.mesh_jobs
                .as_ref()
                .is_some_and(crate::mesh::MeshJobs::needs_frame)
            || s.presenter.mesh_needs_frame()
            || s.views.iter().any(|v| v.moving || v.spinning());
        if busy {
            ctx.request_repaint();
        }
        s.busy = busy;
        if std::mem::take(&mut s.back_asked) {
            self.showing_server = true;
        }
        if std::mem::take(&mut s.copy_asked) {
            self.copy_asked = true;
        }
    }

    /// The window of the server: its stores and runs.
    fn server_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = theme(&ctx);
        let p = t.palette;
        self.bare_title_bar(ui);
        let back = self.studio.is_some();
        let folders = self.pick_folder.is_some();
        let mut action = crate::server_view::ServerAction::None;
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg).inner_margin(24))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(view) = &mut self.server {
                            action = view.ui(ui, back, folders);
                        }
                    });
            });
        match action {
            crate::server_view::ServerAction::None => {}
            crate::server_view::ServerAction::Back => self.showing_server = false,
            crate::server_view::ServerAction::Open { url, path } => {
                self.link_store = None;
                self.start_open(&ctx, url, Some(path));
            }
            crate::server_view::ServerAction::Address(address) => {
                self.take_open_action(&ctx, Some(crate::open_form::OpenAction::Address(address)))
            }
            crate::server_view::ServerAction::Folder => {
                self.take_open_action(&ctx, Some(crate::open_form::OpenAction::Folder));
            }
        }
        match &mut self.studio {
            Some(s) => s.toasts.show(&ctx),
            None => self.toasts.show(&ctx),
        }
    }

    /// Take what came from the server.
    fn follow_server(&mut self, ctx: &egui::Context) {
        let Some(view) = &mut self.server else {
            return;
        };
        view.poll(ctx);
        let grown = view.take_grown();
        let notes = view.take_notes();
        if view.busy() {
            ctx.request_repaint();
        }
        if let Some(s) = &mut self.studio
            && !grown.is_empty()
        {
            // (a store opened by a link has no path of the list yet)
            if self.open_path.is_none()
                && let (Some(view), Some(url)) = (&self.server, &s.dataset.address)
            {
                self.open_path = view.path_of(url).map(str::to_owned);
            }
            if grown.iter().any(|p| Some(p) == self.open_path.as_ref()) {
                s.refresh.ask();
            }
        }
        // the store may be open before its server said what it is: its link names it then
        if let (Some(s), Some(view)) = (&mut self.studio, &self.server)
            && s.from_server.is_none()
            && view.connected()
            && s.dataset
                .address
                .as_ref()
                .is_some_and(|a| a.starts_with(view.base().as_str()))
        {
            s.from_server = Some(view.base().to_string());
            s.back_label = Some(view.label().to_owned());
        }
        for (kind, text) in notes {
            self.note(ctx, kind, text);
        }
    }

    /// Say `text` in a message.
    fn note(&mut self, ctx: &egui::Context, kind: ToastKind, text: String) {
        match &mut self.studio {
            Some(s) => s.toasts.add(ctx, kind, text, 6.0),
            None => self.toasts.add(ctx, kind, text, 6.0),
        }
    }

    /// Show the store `dataset` opened (`path` on the server), as its link `link` holds it
    /// (none: its first variable). The session's choices go to it; the camera only where its
    /// link gives one.
    fn open_dataset(
        &mut self,
        dataset: Dataset,
        path: Option<String>,
        link: Option<link::PageLink>,
    ) {
        let theme_kind = self
            .studio
            .as_ref()
            .map_or(self.theme_kind, |s| s.theme_kind);
        if let Some(old) = &self.studio {
            self.session.keep(&old.doc, old.dataset.mesh().is_some());
            self.theme_choice = old.doc.shared.theme;
        }
        // the last store's GPU memory goes before the next takes its own
        self.studio = None;
        let label = self.server.as_ref().map(|v| v.label().to_owned());
        self.tell_opened(&dataset);
        let mut studio = Studio::new(&self.base, dataset, theme_kind, label);
        studio.refresh.set_every(self.refresh_every);
        // (a server which answered as one: an address no server answers at names none)
        studio.from_server = self
            .server
            .as_ref()
            .filter(|v| v.connected())
            .map(|v| v.base().to_string());
        let link = link.unwrap_or_else(|| link::PageLink::read(""));
        studio.keys = self.keys.clone();
        studio.take_link(&link, !self.reduced_motion);
        if studio.doc.shared.theme.is_none() {
            studio.doc.shared.theme = self.theme_choice;
        }
        let mesh = studio.dataset.mesh().is_some();
        let fixed = self.session.give(&mut studio.doc, mesh);
        studio.fixed_due = fixed
            .into_iter()
            .map(|i| studio.doc.panels[i].variable.clone())
            .collect();
        self.tree_totals = studio.has_totals();
        self.tree = layout(self.tree_totals, self.tree_dock);
        self.studio = Some(studio);
        self.open_path = path;
        self.showing_server = false;
    }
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
