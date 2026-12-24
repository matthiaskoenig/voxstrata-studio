//! What the window's callers read and set (the page, the tests), its screenshot and its
//! benchmark.

use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use voxstrata_doc::present::Presenter;
use voxstrata_doc::present::{ViewPort, VolumeLook};
use voxstrata_doc::{Document, Panel as DocPanel, ViewKind as PanelView};
use voxstrata_render::{LayerKind, VolumeId};

use super::legends::PanelChrome;
#[cfg(not(target_arch = "wasm32"))]
use super::{Bench, GAVE_UP};
use super::{Studio, StudioApp, Turning};
#[cfg(not(target_arch = "wasm32"))]
use crate::dataset::Dataset;
use crate::legend::LegendShown;
use crate::views::ViewState;

impl StudioApp {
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
    /// took, and close. It neither reads nor writes the settings of the user.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn screenshot_when_settled(mut self, path: std::path::PathBuf) -> StudioApp {
        self.screenshot = Some((path, std::time::Instant::now(), false));
        self.settings.detach();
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
        self.settings.detach();
        self
    }

    /// The benchmark's result, once measured.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn bench_report(&self) -> Option<&serde_json::Value> {
        self.bench_report.as_ref()
    }

    /// Wait at most `within` for the window to settle before a screenshot or a benchmark
    /// ([`SETTLE_WITHIN`] unless given): past it they give up, say why, and close the window.
    ///
    /// [`SETTLE_WITHIN`]: super::SETTLE_WITHIN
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
        self.give_up_for(ctx, why);
    }

    /// Give up on a screenshot or a benchmark because of `why`: say it, and close the window.
    #[cfg(not(target_arch = "wasm32"))]
    fn give_up_for(&mut self, ctx: &egui::Context, why: String) {
        eprintln!("{why}");
        let _ = GAVE_UP.set(why.clone());
        self.gave_up = Some(why);
        self.screenshot = None;
        self.bench = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn run_bench(&mut self, ctx: &egui::Context) {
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
            if settled && self.studio.is_none() {
                let why = "There is no store to measure: a benchmark plays one.".to_owned();
                self.give_up_for(ctx, why);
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
    pub(super) fn take_screenshot(&mut self, ctx: &egui::Context) {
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
        // (a store that does not open is told when the window is made, a study is read later)
        if let Some(why) = self.build.failed() {
            let why = format!("No picture was saved. {why}");
            return self.give_up_for(ctx, why);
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
        #[cfg(not(target_arch = "wasm32"))]
        if !self.settings.settled() || !self.recent.settled() || !self.taking_in.settled() {
            return false;
        }
        self.opening.is_none()
            && self.folders.in_flight() == 0
            && self.build.settled()
            && self.page.as_ref().is_none_or(|page| page.settled())
            && self.running.settled()
            && self
                .builder
                .as_ref()
                .is_none_or(crate::builder::Builder::settled)
            && self.server.as_ref().is_none_or(|v| !v.busy())
            && self.studio.as_ref().is_none_or(Studio::settled)
    }

    /// What keeps the window from settling, for a test that waited too long.
    pub fn unsettled(&self) -> String {
        if self.studio.is_none() {
            return format!(
                "no store open; opening {}, server busy {}, study being read or saved {}, checked {}",
                self.opening.is_some(),
                self.server.as_ref().is_some_and(|v| v.busy()),
                !self.build.settled(),
                self.builder.as_ref().is_none_or(|b| b.errors().is_some())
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
    pub(super) fn keep_turning(&mut self, ctx: &egui::Context) {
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
