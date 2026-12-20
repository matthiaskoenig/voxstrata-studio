//! The main window: title bar, data panel, docked views, inspector, timeline and status bar.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, mpsc};

use egui::{Color32, Frame, Key, KeyboardShortcut, Modifiers, Panel, RichText, Stroke, Ui, vec2};
use egui_tiles::{Behavior, SimplificationOptions, TileId, Tiles, Tree, UiResponse};
use voxstrata_doc::present::{
    IsoDrawn, IsoWant, PanelNote, Presenter, Sources, ViewPort, VolumeLook, scale_of,
};
use voxstrata_doc::{
    Document, Iso, Mode3d, Panel as DocPanel, PanelSettings, ViewKind as PanelView,
};
use voxstrata_kernels::Kernels;
use voxstrata_pipeline::iso::{IsoBuilder, triangle_limit};
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use voxstrata_render::{Colormap, Gpu, LayerKind, MeshId, Renderer, Scale, VolumeId, VolumeMode};
use voxstrata_ui::widgets::{
    Colorbar, Command, CommandPalette, Corner, ListRow, RowState, Timeline, TimelineAction,
    ToastKind, Toasts, ValueSlider, field, format_value, icon_button, kbd, overlay, pill,
    primary_button, scale_bar, section, segmented, switch,
};
use voxstrata_ui::{ThemeKind, icons, set_theme, text, theme, weight};

use crate::dataset::Dataset;
use crate::iso_jobs::IsoJobs;
use crate::loader::Loader;
use crate::playback::{Playback, Step};
use crate::probe::Aim;
use crate::views::{ScaleController, ViewState, full_uv, pixels};
use crate::{panel2d, slice_bar};
use points::Points;
use voxstrata_data::schedule::{Priority, Request};

mod points;

/// The iso-surfaces kept uploaded beyond those the panels draw (the last levels and times, for
/// going back).
const ISO_MESHES: usize = 24;

/// Frames kept for the performance plot.
const STATS: usize = 300;

/// A pane of the docking area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    /// A view (index into the views).
    View(usize),
    /// Frame times.
    Performance,
    /// The pinned points' time courses.
    Courses,
}

/// A field opened for the window, or why it could not be.
type Opened = Result<Dataset, String>;

/// The window's state apart from its docking tree.
struct Studio {
    dataset: Dataset,
    /// The field asked for and not open yet.
    opening: Option<String>,
    /// Fields opened for the window (switching field).
    opened: (mpsc::Sender<Opened>, mpsc::Receiver<Opened>),
    gpu: Gpu,
    renderer: Renderer,
    egui_renderer: Arc<egui::mutex::RwLock<egui_wgpu::Renderer>>,
    adapter: String,
    volume: VolumeId,
    grid: VolumeGrid,
    loader: Loader,
    times: Vec<f64>,
    /// What the window shows, panel by panel.
    doc: Document,
    /// Turns the document into pictures, brick requests and notes.
    presenter: Presenter,
    /// What the panels said in their last frame.
    notes: Vec<PanelNote>,
    /// The bricks the panels drawn this frame want.
    wanted: Vec<BrickKey>,
    volume_visible: bool,
    bounds_visible: bool,
    views: Vec<ViewState>,
    time: usize,
    playback: Playback,
    /// What playback has to say (the store cannot keep its speed).
    play_note: Option<String>,
    left_tab: usize,
    show_left: bool,
    show_right: bool,
    /// 0: half resolution while the camera moves, 1: always full.
    motion_quality: usize,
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
    palette: CommandPalette,
    toasts: Toasts,
    theme_kind: ThemeKind,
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
}

/// Voxstrata Studio's main window.
pub struct StudioApp {
    tree: Tree<Pane>,
    s: Studio,
    /// Save a picture of the window once it settled, then close (native).
    #[cfg(not(target_arch = "wasm32"))]
    screenshot: Option<(std::path::PathBuf, std::time::Instant, bool)>,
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

fn workers() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(2).clamp(2, 12))
}

impl StudioApp {
    /// The window for `dataset`, on the device eframe created.
    pub fn new(cc: &eframe::CreationContext<'_>, dataset: Dataset) -> Result<StudioApp, String> {
        let render_state = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("Voxstrata Studio needs the wgpu renderer")?;
        voxstrata_ui::install(&cc.egui_ctx, ThemeKind::GraphiteDark);
        let info = render_state.adapter.get_info();
        let gpu = Gpu::from_device(
            &info,
            render_state.device.clone(),
            render_state.queue.clone(),
        );
        let renderer = Renderer::new(&gpu);
        let motion_scale = ScaleController::for_class(gpu.caps.class);
        let iso_jobs = IsoJobs::new(IsoBuilder::new(gpu.clone(), Arc::new(Kernels::new(&gpu))));
        let triangle_limit = triangle_limit(&gpu.caps);
        let adapter = adapter_label(&info.name, info.backend);
        let mut s = Studio {
            grid: dataset.source.grid(),
            loader: Loader::new(dataset.source.clone(), workers()),
            times: Vec::new(),
            doc: Document::new(None),
            presenter: Presenter::new(&Document::new(None), Sources::new()),
            notes: Vec::new(),
            wanted: Vec::new(),
            opening: None,
            opened: mpsc::channel(),
            dataset,
            gpu,
            renderer,
            egui_renderer: render_state.renderer.clone(),
            adapter,
            volume: 0,
            volume_visible: true,
            bounds_visible: true,
            views: Vec::new(),
            time: 0,
            playback: Playback::new(0),
            play_note: None,
            left_tab: 0,
            show_left: true,
            show_right: true,
            motion_quality: 0,
            motion_scale,
            iso_jobs,
            iso_meshes: Vec::new(),
            points: Points::default(),
            next_mesh: 1,
            triangle_limit,
            palette: CommandPalette::default(),
            toasts: Toasts::default(),
            theme_kind: ThemeKind::GraphiteDark,
            failure_told: false,
            uploads_total: 0,
            stats: VecDeque::new(),
            uploads: 0,
            requests: 0,
            view_bg: Color32::BLACK,
            busy: false,
        };
        s.show_source();
        Ok(StudioApp {
            tree: layout(s.doc.panels.len()),
            s,
            #[cfg(not(target_arch = "wasm32"))]
            screenshot: None,
        })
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

    /// Save a picture of the window to `path` once every brick arrived, report the time that
    /// took, and close.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn screenshot_when_settled(mut self, path: std::path::PathBuf) -> StudioApp {
        self.screenshot = Some((path, std::time::Instant::now(), false));
        self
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

    /// Whether every brick the views asked for has arrived and nothing moves (for tests and
    /// screenshots).
    pub fn settled(&self) -> bool {
        self.s.requests == 0
            && self.s.opening.is_none()
            && self.s.loader.pending() == 0
            && self.s.renderer.settled()
            && !self.s.playback.playing
            && !self.s.views.iter().any(ViewState::spinning)
            && !self.s.iso_jobs.busy()
            && !self.s.points.busy()
    }

    /// What keeps the window from settling, for a test that waited too long.
    pub fn unsettled(&self) -> String {
        format!(
            "requests {}, opening {:?}, loader pending {}, renderer settled {} ({}), atlas {}/{}, \
             playing {}, spinning {}, adapter {}",
            self.s.requests,
            self.s.opening,
            self.s.loader.pending(),
            self.s.renderer.settled(),
            self.s.renderer.settle_report(),
            self.s.renderer.atlas_used(),
            self.s.renderer.atlas_slots(),
            self.s.playback.playing,
            self.s.views.iter().any(ViewState::spinning),
            self.s.adapter,
        )
    }

    /// The field shown.
    pub fn field(&self) -> &str {
        &self.s.dataset.field
    }

    /// The number of messages (toasts) the window has shown so far.
    pub fn messages_shown(&self) -> usize {
        self.s.toasts.added()
    }

    /// Forget the frame times so far (their number depends on how fast bricks arrived: pictures
    /// compared across runs start without them).
    pub fn clear_frame_times(&mut self) {
        self.s.stats.clear();
    }

    /// The time shown (index).
    pub fn time(&self) -> usize {
        self.s.time
    }

    /// Show time `index` (clamped to the last).
    pub fn with_time(mut self, index: usize) -> StudioApp {
        self.s.time = index.min(self.s.times.len().saturating_sub(1));
        self
    }

    /// How the 3D views draw the volume.
    pub fn volume_look(&self) -> VolumeLook {
        self.s.presenter.look.volume
    }

    /// The document the window shows.
    pub fn document(&self) -> &Document {
        &self.s.doc
    }

    /// The slice's position along its axis (um); none for a 2D result.
    pub fn slice_position(&self) -> Option<f64> {
        self.s.presenter.slice_bar(&self.s.doc).map(|b| b.position)
    }

    /// The size of panel `index` on the screen, points.
    pub fn panel_points(&self, index: usize) -> egui::Vec2 {
        self.s
            .views
            .get(index)
            .map_or(egui::Vec2::ZERO, |v| v.rect.size())
    }

    /// The bricks uploaded since the window opened.
    pub fn uploads_total(&self) -> u64 {
        self.s.uploads_total
    }
}

/// The panels on top, side by side, performance below.
fn layout(panels: usize) -> Tree<Pane> {
    let mut tiles = Tiles::default();
    let panes: Vec<TileId> = (0..panels.max(1))
        .map(|i| tiles.insert_pane(Pane::View(i)))
        .collect();
    let views = tiles.insert_horizontal_tile(panes);
    let courses = tiles.insert_pane(Pane::Courses);
    let performance = tiles.insert_pane(Pane::Performance);
    let dock = tiles.insert_horizontal_tile(vec![courses, performance]);
    set_shares(&mut tiles, dock, &[(courses, 2.0), (performance, 1.0)]);
    let root = tiles.insert_vertical_tile(vec![views, dock]);
    set_shares(&mut tiles, root, &[(views, 3.0), (dock, 1.0)]);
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

fn color(c: [f32; 3]) -> Color32 {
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

/// A length in micrometres in its natural unit.
fn format_length(um: f32) -> String {
    if um >= 1000.0 {
        format!("{} mm", um / 1000.0)
    } else {
        format!("{um} \u{00b5}m")
    }
}

impl Studio {
    /// Register the dataset's source with the renderer and reset what depends on it.
    fn show_source(&mut self) {
        let source = self.dataset.source.clone();
        self.volume += 1;
        // the store's extent sets how its values become half floats on the GPU
        self.grid = source.grid().with_values(source.value_range());
        self.renderer.add_volume(&self.gpu, self.volume, self.grid);
        self.loader = Loader::new(source.clone(), workers());
        self.times = source.time_values();
        self.time = self.time.min(self.times.len().saturating_sub(1));
        // every panel shows the field (one panel per variable comes with more variables)
        let field = self.dataset.field.clone();
        if self.doc.panels.is_empty() {
            self.doc.panels.push(DocPanel {
                variable: field.clone(),
                settings: PanelSettings::default(),
            });
        }
        for panel in &mut self.doc.panels {
            panel.variable = field.clone();
        }
        let mut sources = Sources::new();
        sources.insert(field, source);
        let mut look = self.presenter.look;
        // about the same look at any size: an optical depth of a few across the grid
        let edge = self.grid.dims.into_iter().max().unwrap_or(1) as f32;
        look.volume.density = (8.0 / edge).clamp(0.002, 0.2);
        self.presenter = Presenter::new(&self.doc, sources).numbered_from(self.volume);
        self.presenter.look = look;
        self.presenter.set_atlas_slots(self.renderer.atlas_slots());
        self.presenter.set_triangle_limit(self.triangle_limit);
        for (_, mesh) in self.iso_meshes.drain(..) {
            self.renderer.remove_mesh(mesh);
        }
        let (lo, hi) = self.grid.bounds();
        // the points stay (the probe reads no value where the new grid has none)
        self.points.pins.set_grid(Some((
            lo.to_array().map(f64::from),
            hi.to_array().map(f64::from),
        )));
        self.views = (0..self.doc.panels.len())
            .map(|_| ViewState::new(lo, hi))
            .collect();
    }

    /// Ask for the iso-surfaces the panels want and upload those built; forget the oldest
    /// unwanted ones past [`ISO_MESHES`].
    fn update_iso(&mut self, ctx: &egui::Context) {
        let wants = self.presenter.iso_wants(&self.doc);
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
                    self.renderer.add_mesh(&self.gpu, mesh, &surface.mesh);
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
            self.renderer.remove_mesh(mesh);
            self.presenter.forget_iso(&want);
        }
    }

    /// The three iso levels of panel `index` in its variable's units: a value entered stays, a
    /// field emptied turns its level off, the button brings the default levels back.
    fn iso_fields(&mut self, ui: &mut Ui, index: usize, id: egui::Id) {
        let Some(settings) = self.doc.panels.get(index).map(|p| p.settings.clone()) else {
            return;
        };
        let raw = match settings.range {
            voxstrata_doc::RangeMode::Fixed { lo, hi } => [lo, hi],
            _ => self.dataset.source.value_range().map(f64::from),
        };
        let values = voxstrata_doc::present::iso_values(&settings.iso, self.scale(index), raw);
        let mut iso = settings.iso;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new("Iso").weak());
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
                            .desired_width(52.0)
                            .font(egui::TextStyle::Monospace),
                    )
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
        scale_of(&self.doc, index, self.dataset.source.as_ref()).unwrap_or_default()
    }

    /// The mode of the 3D panels (the first panel's: they share it).
    fn mode(&self) -> Mode3d {
        self.doc
            .panels
            .first()
            .map_or(Mode3d::Cutaway, |p| p.settings.mode)
    }

    /// Show the 3D panels in `mode`.
    fn set_mode(&mut self, mode: Mode3d) {
        for panel in &mut self.doc.panels {
            panel.settings.mode = mode;
        }
    }

    /// The colour map of panel `index`.
    fn colormap(&self, index: usize) -> Colormap {
        self.doc
            .panels
            .get(index)
            .map_or(Colormap::Viridis, |p| p.settings.colormap.into())
    }

    /// Ask for field `name` of the store; [`Studio::receive`] shows it once open.
    fn switch_field(&mut self, name: &str) {
        if name == self.dataset.field {
            return;
        }
        if let Some(opener) = &self.dataset.opener {
            self.opening = Some(name.to_owned());
            opener(name.to_owned(), self.opened.0.clone());
        }
    }

    fn label(&self) -> String {
        let units = self.dataset.source.units();
        if units.is_empty() {
            self.dataset.field.clone()
        } else {
            format!("{} [{units}]", self.dataset.field)
        }
    }

    fn sample(&self) -> impl Fn(f32) -> Color32 + use<> {
        let map = self.colormap(0);
        move |t| color(map.sample(t))
    }

    /// Upload the bricks that arrived; report the ones that failed once each.
    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(opened) = self.opened.1.try_recv() {
            self.opening = None;
            match opened {
                Ok(dataset) => {
                    self.dataset = dataset;
                    self.show_source();
                }
                Err(e) => self.toasts.add(ctx, ToastKind::Error, e, 6.0),
            }
        }
        if self.opening.is_some() {
            // the browser opens a field over the network: look again soon
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        self.uploads = 0;
        for (key, result) in self.loader.poll() {
            // a failure counts towards the brick's retries in the loader's scheduler
            if let Ok(texels) = result {
                self.renderer
                    .upload_brick(&self.gpu, self.volume, key, &texels);
                self.uploads += 1;
                self.uploads_total += 1;
            }
        }
        let failed = self.loader.failed();
        if failed.is_empty() {
            self.failure_told = false;
        } else if !self.failure_told {
            self.failure_told = true;
            let (_, why) = &failed[0];
            self.toasts.add(
                ctx,
                ToastKind::Error,
                format!("Bricks could not be read: {why}"),
                8.0,
            );
        }
    }

    /// Ask for the bricks the views need, coarse first, the newest list replacing the last;
    /// while playing, the same bricks of the times ahead as far as the atlas holds them.
    fn request(&mut self, ctx: &egui::Context) {
        if let Some(due) = self.loader.next_due() {
            ctx.request_repaint_after(due);
        }
        // the bricks that failed for good are not wished for (until asked to read them again)
        let failed: std::collections::HashSet<BrickKey> =
            self.loader.failed().into_iter().map(|(k, _)| k).collect();
        // the panels' wishes of this frame, coarse first, without what the atlas holds
        let mut keys: Vec<BrickKey> = Vec::new();
        for key in std::mem::take(&mut self.wanted) {
            if !keys.contains(&key)
                && !failed.contains(&key)
                && !self.renderer.is_resident(self.volume, key)
            {
                keys.push(key);
            }
        }
        keys.sort_by_key(|k| std::cmp::Reverse(k.level));
        self.requests = keys.len();
        let mut requests: Vec<Request> = keys
            .into_iter()
            .map(|key| Request {
                key,
                source: 0,
                priority: Priority::Visible,
            })
            .collect();
        if self.playback.playing {
            // the bricks shown now, of the times ahead
            let shown = self.renderer.resident_keys(self.volume, self.time as u32);
            let slots = u64::from(self.renderer.atlas_slots());
            let free = slots.saturating_sub(shown.len() as u64);
            let per_time = shown.len().max(1) as u64;
            for (n, t) in self.playback.ahead(free, per_time).into_iter().enumerate() {
                for key in &shown {
                    let key = BrickKey { time: t, ..*key };
                    if !self.renderer.is_resident(self.volume, key) {
                        requests.push(Request {
                            key,
                            source: 0,
                            priority: Priority::Prefetch(n as u8),
                        });
                    }
                }
            }
        }
        self.loader.request(requests);
    }

    /// A frame of playback: the next time once its bricks arrived (the bricks shown now, at
    /// their levels).
    fn play(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.playback.count = self.times.len() as u32;
        self.playback.time = self.time as u32;
        let shown = self.renderer.resident_keys(self.volume, self.time as u32);
        let (renderer, volume) = (&self.renderer, self.volume);
        let ready = |t: u32| {
            !shown.is_empty()
                && shown
                    .iter()
                    .all(|k| renderer.is_resident(volume, BrickKey { time: t, ..*k }))
        };
        if let Step::Advance(t) = self.playback.tick(now, ready) {
            self.time = t as usize;
        }
        self.play_note = self.playback.note();
    }

    fn commands(&self) -> Vec<Command> {
        let mut out = vec![
            Command::new("view.reset", "View", "Reset cameras").shortcut("Home"),
            Command::new("play.toggle", "Time", "Play or pause").shortcut("Space"),
            Command::new("time.first", "Time", "First time"),
            Command::new("time.last", "Time", "Last time"),
            Command::new("data.retry", "Data", "Read the bricks that failed again"),
            Command::new("mode.cutaway", "Rendering", "Cutaway"),
            Command::new("mode.composite", "Rendering", "Volume rendering"),
            Command::new(
                "mode.mip",
                "Rendering",
                "Maximum intensity projection (MIP)",
            ),
            Command::new("panel.left", "Window", "Show or hide the data panel").shortcut("Ctrl B"),
            Command::new("panel.right", "Window", "Show or hide the inspector").shortcut("Ctrl I"),
        ];
        for map in Colormap::ALL {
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
            "play.toggle" => self.toggle_play(now),
            "time.first" => self.show_time(0, now),
            "time.last" => self.show_time(self.times.len().saturating_sub(1), now),
            "data.retry" => self.loader.retry_failed(),
            "mode.cutaway" => self.set_mode(Mode3d::Cutaway),
            "mode.composite" => {
                self.presenter.look.volume.mode = VolumeMode::Composite;
                self.set_mode(Mode3d::Volume);
            }
            "mode.mip" => {
                self.presenter.look.volume.mode = VolumeMode::Mip;
                self.set_mode(Mode3d::Volume);
            }
            "panel.left" => self.show_left = !self.show_left,
            "panel.right" => self.show_right = !self.show_right,
            _ => {
                if let Some(name) = id.strip_prefix("colormap.") {
                    if let Some(map) = Colormap::ALL.into_iter().find(|m| m.label() == name) {
                        for panel in &mut self.doc.panels {
                            panel.settings.colormap = map.into();
                        }
                    }
                } else if let Some(name) = id.strip_prefix("theme.") {
                    if let Some(kind) = ThemeKind::ALL
                        .into_iter()
                        .find(|k| format!("{k:?}") == name)
                    {
                        self.theme_kind = kind;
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
        if pressed(Key::Home, Modifiers::NONE) {
            self.run(ctx, "view.reset");
        }
    }

    // --- chrome -----------------------------------------------------------------------------

    fn title_bar(&mut self, ui: &mut Ui) {
        let t = theme(ui.ctx());
        let p = t.palette;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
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
            ui.painter().text(
                rect.left_center() + vec2(10.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("{}   Search commands", icons::MAGNIFYING_GLASS),
                egui::FontId::proportional(t.text.body),
                p.muted,
            );
            let mut k = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_min_max(
                        rect.right_top() - vec2(54.0, 0.0),
                        rect.max,
                    ))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            kbd(&mut k, "Ctrl K");
            if response.clicked() {
                self.palette.open = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let gear = icon_button(ui, icons::GEAR_SIX, "Settings", None);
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
                        set_theme(ui.ctx(), self.theme_kind);
                    }
                });
                ui.add_enabled_ui(false, |ui| {
                    primary_button(ui, &format!("{}  Run study", icons::PLAY))
                        .on_disabled_hover_text(
                            "Studies run with remote compute, which comes in M4",
                        );
                });
            });
        });
    }

    fn status_bar(&self, ui: &mut Ui, cpu_ms: Option<f32>) {
        let t = theme(ui.ctx());
        let p = t.palette;
        let mono = |s: String| {
            RichText::new(s)
                .monospace()
                .size(t.text.small)
                .color(p.muted)
        };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let fetching = self.loader.pending();
            let (dot, state) = if let Some(field) = &self.opening {
                (p.warning, format!("opening {field}"))
            } else if let Some(note) = &self.play_note {
                (p.warning, note.clone())
            } else if fetching > 0 {
                (p.warning, format!("fetching {fetching} bricks"))
            } else if let n @ 1.. = self.loader.failed().len() {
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
            ui.label(mono(format!(
                "atlas {} / {} bricks",
                self.renderer.atlas_used(),
                self.renderer.atlas_slots()
            )));
            let g = &self.grid;
            ui.label(mono(format!(
                "{} \u{00d7} {} \u{00d7} {} \u{00b7} {} levels \u{00b7} {} \u{00b5}m",
                g.dims[0],
                g.dims[1],
                g.dims[2],
                g.levels,
                format_value(g.voxel_size)
            )));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(mono(self.adapter.clone()));
                if let Some(ms) = cpu_ms {
                    ui.label(mono(format!("{ms:.1} ms cpu")));
                }
            });
        });
    }

    fn timeline(&mut self, ui: &mut Ui) {
        if self.presenter.slice_bar(&self.doc).is_some() {
            let (lo, hi) = self.grid.bounds();
            let bounds = [0, 1, 2].map(|a| [f64::from(lo[a]), f64::from(hi[a])]);
            let any_3d = self
                .doc
                .panels
                .iter()
                .any(|p| p.settings.view == PanelView::ThreeD);
            let mut mode = self.mode();
            let shared = &mut self.doc.shared;
            let three_d = any_3d.then_some(slice_bar::ThreeD {
                mode: &mut mode,
                clip: &mut shared.clip,
                side: &mut shared.side,
            });
            slice_bar::show(ui, &mut shared.slice, bounds, three_d);
            if mode != self.mode() {
                self.set_mode(mode);
            }
            ui.add_space(6.0);
        }
        let mut resident = Vec::new();
        let mut coarse = Vec::new();
        for (time, finest) in self.renderer.resident_times(self.volume) {
            if finest == 0 {
                resident.push(time as usize);
            } else {
                coarse.push(time as usize);
            }
        }
        let (resident, coarse) = (ranges(resident), ranges(coarse));
        let unit = self.dataset.source.time_unit();
        let (_, action) = Timeline {
            times: &self.times,
            current: &mut self.time,
            playing: &mut self.playback.playing,
            held: &mut self.playback.hold,
            speed: &mut self.playback.speed,
            resident: &resident,
            coarse: &coarse,
            unit: &unit,
        }
        .show(ui);
        let now = ui.ctx().input(|i| i.time);
        match action {
            TimelineAction::PlayToggled => {
                // the widget flipped it; the play command does it as the viewer does
                self.playback.playing = !self.playback.playing;
                self.toggle_play(now);
            }
            TimelineAction::Seek | TimelineAction::Speed => self.show_time(self.time, now),
            TimelineAction::None => {}
        }
    }

    fn data_panel(&mut self, ui: &mut Ui) {
        let t = theme(ui.ctx());
        let p = t.palette;
        segmented(ui, &mut self.left_tab, &["Data", "Pipeline", "Model"], None);
        ui.add_space(8.0);
        match self.left_tab {
            0 => {
                section(ui, "Sources");
                ListRow::new(&self.dataset.name)
                    .icon(icons::DATABASE)
                    .mono_tag(&self.dataset.contract)
                    .show(ui);
                let mid = color(self.colormap(0).sample(0.6));
                let fields = self.dataset.fields.clone();
                for f in &fields {
                    let shown = f.name == self.dataset.field;
                    let mut row = ListRow::new(&f.name)
                        .indent(1)
                        .tag(&f.units)
                        .state(if shown {
                            RowState::Selected
                        } else {
                            RowState::Normal
                        });
                    row = row.dot(if shown { mid } else { p.muted });
                    if row.show(ui).clicked() {
                        self.switch_field(&f.name);
                    }
                }
                ui.add_space(8.0);
                section(ui, "Layers");
                let volume_label = format!("{} \u{00b7} volume", self.dataset.field);
                let row = ListRow::new(&volume_label)
                    .icon(if self.volume_visible {
                        icons::EYE
                    } else {
                        icons::EYE_SLASH
                    })
                    .state(if self.volume_visible {
                        RowState::Active
                    } else {
                        RowState::Off
                    })
                    .show(ui)
                    .on_hover_text("Click to show or hide");
                if row.clicked() {
                    self.volume_visible = !self.volume_visible;
                }
                let row = ListRow::new("bounds \u{00b7} box")
                    .icon(if self.bounds_visible {
                        icons::EYE
                    } else {
                        icons::EYE_SLASH
                    })
                    .state(if self.bounds_visible {
                        RowState::Normal
                    } else {
                        RowState::Off
                    })
                    .show(ui)
                    .on_hover_text("Click to show or hide");
                if row.clicked() {
                    self.bounds_visible = !self.bounds_visible;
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

    fn inspector(&mut self, ui: &mut Ui) {
        let t = theme(ui.ctx());
        let p = t.palette;
        ui.horizontal(|ui| {
            ui.label(text(self.dataset.field.as_str(), weight::SEMIBOLD).size(t.text.title));
            ui.label(RichText::new("volume").color(p.muted).size(t.text.title));
        });
        ui.add_space(6.0);
        // the volume's look, where a panel draws it
        let volume_mode = self.mode() == Mode3d::Volume
            && self
                .doc
                .panels
                .iter()
                .any(|p| p.settings.view == PanelView::ThreeD);
        if volume_mode {
            let mut mode = match self.presenter.look.volume.mode {
                VolumeMode::Composite => 0,
                VolumeMode::Mip => 1,
            };
            if segmented(ui, &mut mode, &["Volume", "MIP"], None).changed() {
                self.presenter.look.volume.mode = [VolumeMode::Composite, VolumeMode::Mip][mode];
                self.set_mode(Mode3d::Volume);
            }
            ui.add_space(8.0);
        }
        section(ui, "Colour");
        let mut colormap = self.colormap(0);
        field(ui, "Map", |ui| {
            egui::ComboBox::from_id_salt("colormap")
                .selected_text(colormap.label())
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for map in Colormap::ALL {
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
        for panel in &mut self.doc.panels {
            panel.settings.colormap = colormap.into();
        }
        let sample = self.sample();
        field(ui, "", |ui| {
            voxstrata_ui::widgets::colormap_bar(ui, 10.0, &sample)
        });
        let units = self.dataset.source.units();
        let source_range = self.dataset.source.value_range();
        let span = (source_range[1] - source_range[0]).abs().max(1e-6);
        field(ui, "Range", |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = ((ui.available_width() - 40.0) / 2.0).max(40.0);
            let old = self.scale(0).ends();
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
            if ends != old {
                // a value entered fixes the range
                for panel in &mut self.doc.panels {
                    panel.settings.range = voxstrata_doc::RangeMode::Fixed {
                        lo: f64::from(ends[0]),
                        hi: f64::from(ends[1]),
                    };
                }
            }
            if icon_button(
                ui,
                icons::ARROW_COUNTER_CLOCKWISE,
                "Full range of the data",
                None,
            )
            .clicked()
            {
                for panel in &mut self.doc.panels {
                    panel.settings.range = voxstrata_doc::RangeMode::AllTimes;
                }
            }
        });
        if !units.is_empty() {
            field(ui, "", |ui| {
                ui.label(RichText::new(&units).color(p.muted).size(t.text.small))
            });
        }
        ui.add_space(8.0);
        if volume_mode {
            section(ui, "Opacity");
            field(ui, "From", |ui| {
                ValueSlider::new(
                    "Opacity from",
                    &mut self.presenter.look.volume.opacity[0],
                    0.0..=0.99,
                )
                .decimals(2)
                .show(ui)
            });
            self.presenter.look.volume.opacity[1] = self.presenter.look.volume.opacity[1]
                .max(self.presenter.look.volume.opacity[0] + 0.01);
            field(ui, "Full at", |ui| {
                ValueSlider::new(
                    "Opacity full at",
                    &mut self.presenter.look.volume.opacity[1],
                    0.01..=1.0,
                )
                .decimals(2)
                .show(ui)
            });
            self.presenter.look.volume.opacity[0] = self.presenter.look.volume.opacity[0]
                .min(self.presenter.look.volume.opacity[1] - 0.01);
            field(ui, "Density", |ui| {
                ValueSlider::new(
                    "Density",
                    &mut self.presenter.look.volume.density,
                    0.001..=1.0,
                )
                .logarithmic(true)
                .decimals(3)
                .show(ui)
            });
            ui.add_space(8.0);
            section(ui, "Quality");
            field(ui, "Step", |ui| {
                ValueSlider::new("Step", &mut self.presenter.look.volume.step, 0.25..=2.0)
                    .unit("vx")
                    .decimals(2)
                    .show(ui)
            });
            field(ui, "Moving", |ui| {
                segmented(ui, &mut self.motion_quality, &["Adaptive", "Full"], None)
            })
            .on_hover_text(
                "The volume's resolution while the camera moves: as fine as the frame budget allows, \
                 or full",
            );
            ui.add_space(8.0);
        }
        if self.mode() == Mode3d::Iso
            && self
                .doc
                .panels
                .iter()
                .any(|p| p.settings.view == PanelView::ThreeD)
        {
            section(ui, "Iso-surfaces");
            field(ui, "Tissue", |ui| {
                ValueSlider::new(
                    "Tissue opacity",
                    &mut self.doc.shared.tissue_opacity,
                    0.0..=1.0,
                )
                .decimals(2)
                .show(ui)
            })
            .on_hover_text("The opacity of the boundary over the iso-surfaces");
            ui.add_space(8.0);
        }
        section(ui, "Display");
        field(ui, "Bounds", |ui| {
            switch(ui, &mut self.bounds_visible, "Show bounds")
        });
        field(ui, "Volume", |ui| {
            switch(ui, &mut self.volume_visible, "Show volume")
        });
    }

    // --- views ------------------------------------------------------------------------------

    fn view_ui(&mut self, ui: &mut Ui, index: usize) {
        let t = theme(ui.ctx());
        let p = t.palette;
        let Some(panel) = self.doc.panels.get(index) else {
            return;
        };
        let variable = panel.variable.clone();
        let three_d = panel.settings.view == PanelView::ThreeD && self.grid.dims[2] > 1;
        let panel_mode = panel.settings.mode;
        let (rect, response) = panel2d::allocate(ui, &format!("Panel {}: {variable}", index + 1));
        let size = pixels(ui, rect);
        let port = ViewPort {
            panel: index,
            size: [size.0, size.1],
            scale: ui.pixels_per_point(),
        };
        {
            let view = &mut self.views[index];
            if view.needs_fit() && rect.is_positive() {
                view.fit(rect.aspect_ratio());
            }
            view.rect = rect;
        }
        let mut points_per_um = None;
        if three_d {
            let view = &mut self.views[index];
            view.interact(ui, &response);
            points_per_um = Some(view.points_per_unit(rect.height()));
        } else if let Some(fitted) = self.presenter.view2d(&self.doc, &port) {
            panel2d::interact(ui, &response, &mut self.doc.shared, fitted);
            let framing = self.presenter.view2d(&self.doc, &port).unwrap_or(fitted);
            points_per_um = Some((1.0 / framing.um_per_point) as f32);
        }
        // the document's time and the panel's picture
        self.doc.shared.time = self.times.get(self.time).copied();
        self.presenter.look.background = linear(self.view_bg);
        self.presenter.look.bounds = self
            .bounds_visible
            .then(|| linear(Color32::from_rgb(0x5a, 0x61, 0x6a)));
        let (mut scene, requests, notes) = self.presenter.frame(&self.doc, &[port]);
        let id = Presenter::view_id(index);
        if three_d {
            // the orbit's camera: the view keeps its inertia
            let view = &self.views[index];
            for v in &mut scene.views {
                v.camera = view.camera();
                // moving at the scale whose frames meet the target; at rest at full resolution
                v.volume_scale = if (view.moving || view.spinning()) && self.motion_quality == 0 {
                    self.motion_scale.scale()
                } else {
                    1.0
                };
            }
        }
        for layer in &mut scene.layers {
            if matches!(layer.kind, LayerKind::Volume(_) | LayerKind::Cutaway(_)) {
                layer.visible = self.volume_visible;
            }
        }
        self.wanted.extend(requests.into_iter().map(|r| r.key));
        if three_d {
            for (volume, key) in self.renderer.volume_requests(&self.gpu, &scene, id, size) {
                if volume == self.volume {
                    self.wanted.push(key);
                }
            }
        }
        self.notes.retain(|n| n.panel != index);
        self.notes.extend(notes);
        let rendered = self.renderer.render_view(&self.gpu, &scene, id, size);
        let view = &mut self.views[index];
        // the target's texture changes only with its size
        let texture = match view.texture {
            Some((id, registered)) => {
                if registered != size {
                    self.egui_renderer
                        .write()
                        .update_egui_texture_from_wgpu_texture(
                            &self.gpu.device,
                            &rendered.texture,
                            wgpu::FilterMode::Linear,
                            id,
                        );
                }
                id
            }
            None => self.egui_renderer.write().register_native_texture(
                &self.gpu.device,
                &rendered.texture,
                wgpu::FilterMode::Linear,
            ),
        };
        view.texture = Some((texture, size));
        egui::Image::new((texture, rect.size()))
            .uv(full_uv())
            .corner_radius(t.radii.control)
            .paint_at(ui, rect);
        // the probe and the pinned points
        let aim = match (three_d, panel_mode) {
            (false, _) => Aim::Plane,
            (true, Mode3d::Iso) => Aim::Surfaces,
            (true, _) => Aim::Solid,
        };
        let among = (aim == Aim::Surfaces).then(|| {
            scene
                .layers
                .iter()
                .filter(|l| matches!(l.kind, LayerKind::Mesh(_)))
                .map(|l| l.id)
                .collect::<Vec<_>>()
        });
        let plane = if three_d {
            None
        } else {
            self.presenter
                .slice_bar(&self.doc)
                .map(|bar| (bar.axis.index(), bar.position))
        };
        let markers = scene
            .views
            .iter()
            .find(|v| v.id == id)
            .map(|v| self.draw_markers(ui, index, rect, &v.camera, plane))
            .unwrap_or_default();
        self.point_input(ui, index, &response, aim, among, rendered.redrawn, &markers);
        let focused = response.has_focus();
        ui.painter().rect_stroke(
            rect,
            t.radii.control,
            Stroke::new(1.0, if focused { p.accent } else { p.line }),
            egui::StrokeKind::Inside,
        );
        let oid = ui.scope_id().with(("view", index));
        let what = if three_d {
            let mode = match (panel_mode, self.presenter.look.volume.mode) {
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
        overlay(ui, rect, Corner::TopLeft, oid.with("tl"), |ui| {
            ui.label(text(variable.as_str(), weight::SEMIBOLD));
            ui.label(RichText::new(what).weak());
            for note in &notes {
                ui.label(RichText::new(note).color(p.warning).size(t.text.small));
            }
        });
        let store_3d = self.grid.dims[2] > 1;
        overlay(ui, rect, Corner::TopRight, oid.with("tr"), |ui| {
            ui.horizontal(|ui| {
                if store_3d {
                    let mut kind = usize::from(three_d);
                    if segmented(ui, &mut kind, &["2D", "3D"], Some(84.0)).changed() {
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
                        self.views[index].reset();
                    } else {
                        self.doc.shared.view2d = None;
                    }
                }
            });
        });
        if let Some(&now) = self.times.get(self.time) {
            let unit = self.dataset.source.time_unit();
            overlay(ui, rect, Corner::BottomLeft, oid.with("bl"), |ui| {
                ui.vertical(|ui| {
                    self.probe_readout(ui, index);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("t").weak());
                        ui.label(RichText::new(format_value(now as f32)).monospace().strong());
                        if !unit.is_empty() {
                            ui.label(RichText::new(unit).weak());
                        }
                    });
                });
            });
        }
        if rect.width() > 360.0 {
            let sample = self.sample();
            let label = self.label();
            let range = self.scale(index).ends();
            let iso_mode = three_d && panel_mode == Mode3d::Iso;
            overlay(ui, rect, Corner::BottomRight, oid.with("br"), |ui| {
                if iso_mode {
                    self.iso_fields(ui, index, oid.with("iso"));
                }
                Colorbar {
                    sample: &sample,
                    range,
                    label: &label,
                    width: 150.0,
                }
                .show(ui);
            });
        }
        // a scale bar of about a sixth of the view's width
        if let Some(ppu) = points_per_um
            && ppu.is_finite()
            && ppu > 0.0
            && rect.width() > 200.0
        {
            let length = nice_length(rect.width() / 6.0 / ppu);
            let bar = length * ppu;
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(
                egui::Rect::from_center_size(
                    rect.center_bottom() - vec2(0.0, 22.0),
                    vec2(bar.max(60.0) + 8.0, 20.0),
                ),
            ));
            scale_bar(&mut child, bar, &format_length(length));
        }
    }

    fn performance_ui(&mut self, ui: &mut Ui) {
        let t = theme(ui.ctx());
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
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        ui.horizontal(|ui| {
            ui.label(text("Frame time", weight::SEMIBOLD));
            if let Some(&(_, last, _)) = self.stats.back() {
                ui.label(
                    RichText::new(format!("{last:.1} ms"))
                        .monospace()
                        .color(p.muted),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new("60 fps").color(p.muted).size(t.text.small));
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 8.0), egui::Sense::hover());
                ui.painter()
                    .hline(r.x_range(), r.center().y, Stroke::new(1.0, p.muted));
            });
        });
        let points: egui_plot::PlotPoints = self
            .stats
            .iter()
            .enumerate()
            .map(|(i, &(_, ms, _))| [i as f64, f64::from(ms)])
            .collect();
        egui_plot::Plot::new("frame-times")
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .show_background(false)
            .show_grid([false, true])
            .include_y(0.0)
            .include_y(20.0)
            .y_axis_min_width(28.0)
            .show_x(false)
            .show_axes([false, true])
            .include_x(0.0)
            .include_x(STATS as f64)
            .y_axis_formatter(|m, _| format!("{:.0}", m.value))
            .show(&mut ui, |plot| {
                plot.hline(
                    egui_plot::HLine::new("60 fps", 1000.0 / 60.0)
                        .color(p.muted)
                        .style(egui_plot::LineStyle::dashed_dense()),
                );
                plot.line(
                    egui_plot::Line::new("frame time", points)
                        .color(p.accent)
                        .width(1.5),
                );
            });
    }
}

fn empty_state(ui: &mut Ui, icon: &str, title: &str, body: &str) {
    let t = theme(ui.ctx());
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
}

impl Behavior<Pane> for Panes<'_> {
    fn pane_ui(&mut self, ui: &mut Ui, _tile_id: TileId, pane: &mut Pane) -> UiResponse {
        match *pane {
            Pane::View(i) => self.s.view_ui(ui, i),
            Pane::Performance => self.s.performance_ui(ui),
            Pane::Courses => self.s.courses_ui(ui),
        }
        UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        match *pane {
            Pane::View(i) => self
                .s
                .doc
                .panels
                .get(i)
                .map_or_else(String::new, |p| p.variable.clone())
                .into(),
            Pane::Performance => "Performance".into(),
            Pane::Courses => "Time courses".into(),
        }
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

    fn resize_stroke(&self, ui: &Ui, _resize_id: egui::Id, state: egui::HighlightState) -> Stroke {
        let p = theme(ui.ctx()).palette;
        match state {
            egui::HighlightState::Idle => Stroke::NONE,
            egui::HighlightState::Hovered => Stroke::new(1.0, p.line),
            egui::HighlightState::Active => Stroke::new(1.0, p.accent),
        }
    }
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let s = &mut self.s;
        let t = theme(&ctx);
        let p = t.palette;
        s.view_bg = p.view;
        s.renderer.collect_feedback(&s.gpu, false);
        s.receive(&ctx);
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
        Panel::bottom("timeline")
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| s.timeline(ui));
        if s.show_left {
            Panel::left("data-panel")
                .resizable(true)
                .default_size(240.0)
                .size_range(200.0..=360.0)
                .frame(Frame::new().fill(p.panel).inner_margin(10))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| s.data_panel(ui));
                });
        }
        if s.show_right {
            Panel::right("inspector")
                .resizable(true)
                .default_size(260.0)
                .size_range(220.0..=380.0)
                .frame(Frame::new().fill(p.panel).inner_margin(10))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| s.inspector(ui));
                });
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg).inner_margin(6))
            .show(ui, |ui| {
                self.tree.ui(&mut Panes { s }, ui);
            });
        let s = &mut self.s;
        s.update_iso(&ctx);
        s.request(&ctx);
        s.toasts.show(&ctx);

        // frame intervals while the window repaints continuously (idle gaps are not frames)
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.unstable_dt) * 1000.0;
        if s.busy {
            s.stats.push_back((now, dt, s.uploads));
        }
        if s.views.iter().any(|v| v.moving || v.spinning()) {
            s.motion_scale.next(dt);
        }
        while s.stats.len() > STATS {
            s.stats.pop_front();
        }
        let busy = s.requests > 0
            || s.loader.pending() > 0
            || !s.renderer.settled()
            || s.playback.playing
            || s.iso_jobs.busy()
            || s.points.busy()
            || s.views.iter().any(|v| v.moving || v.spinning());
        if busy {
            ctx.request_repaint();
        }
        s.busy = busy;
        #[cfg(not(target_arch = "wasm32"))]
        self.take_screenshot(&ctx);
    }
}

/// The adapter in the status bar: its name and its API (a browser names no adapter).
fn adapter_label(name: &str, backend: wgpu::Backend) -> String {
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
