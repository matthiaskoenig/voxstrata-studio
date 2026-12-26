//! The window's frame: what eframe calls in every pass, the window of the store open, that of the
//! server followed, and a dataset opened in it.

use egui::{Color32, Frame, Panel, Ui};
use voxstrata_doc::present::Presenter;
use voxstrata_ui::theme;
use voxstrata_ui::widgets::ToastKind;

use super::panes::{Middle, Panes};
#[cfg(not(target_arch = "wasm32"))]
use super::settings;
use super::{
    DOCK_TABBED, Dock, DrawnFlow, NARROW, Pane, STATS, Studio, StudioApp, VIEWS_TABBED, build,
    editor_pane, layout, link,
};
use crate::builder::Builder;
use crate::dataset::Dataset;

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

    /// eframe calls it now and then, and as the window closes. The settings have a file of their
    /// own: what eframe keeps is written whole by each window that closes, over what another one
    /// changed.
    #[cfg(not(target_arch = "wasm32"))]
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.settings.save();
    }

    /// Every program Studio started ends before Studio does, and every file is written or taken back
    /// (this may wait). `main` sees to it as well, but on macOS Cmd+Q ends the process without going
    /// back there.
    #[cfg(not(target_arch = "wasm32"))]
    fn on_exit(&mut self) {
        self.settings.finish();
        crate::ending::finish();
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
        self.follow_saves(ctx);
        self.follow_runs(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.follow_taking_in(ctx);
            self.follow_writes(ctx);
            self.follow_model_editor(ctx);
        }
        self.hold_close(ctx);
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
        self.begin_editor_pane();
        self.follow_theme(&ctx);
        self.follow_server(&ctx);
        self.follow_link_store(&ctx);
        self.follow_folders(&ctx);
        self.follow_build(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.follow_settings(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.follow_recent(&ctx);
        // (a check that is done just now turns Run on in this pass)
        self.follow_runs(&ctx);
        self.follow_draft(&ctx);
        self.draft_bar(ui);
        if self.building() && self.studio.is_some() {
            self.store_ui(ui, frame);
        } else if self.building() {
            self.model_editor_bar(ui);
            self.build_ui(ui);
        } else if self.studio.is_none() && self.run.is_some() {
            self.run_ui(ui);
        } else if self.studio.is_none() && self.server.is_none() {
            self.model_editor_bar(ui);
            self.start_ui(ui);
            self.bare_palette(&ctx);
        } else if self.studio.is_none() || (self.server.is_some() && self.showing_server) {
            self.model_editor_bar(ui);
            self.server_ui(ui);
            self.bare_palette(&ctx);
        } else {
            self.store_ui(ui, frame);
        }
        if let Some(view) = &mut self.server {
            view.dialogs(&ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.model_editor_dialog(&ctx);
            self.settings_dialog(&ctx);
            self.ask_remove_meshes(&ctx);
        }
        self.build_dialogs(&ctx);
        self.place_editor_pane(&ctx);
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
    /// The window of the store open; in Build mode its views, with the study's panels around
    /// them in place of its own.
    fn store_ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let page = self.page_folders();
        let (building, saving) = (self.building(), self.saving());
        let (run, goes) = (self.running.state(), self.running.goes());
        let mut asks = Vec::new();
        let editor = self.has_model_editor();
        #[cfg(not(target_arch = "wasm32"))]
        let mut pressed = None;
        let Some(s) = self.studio.as_mut() else {
            return;
        };
        let builder = self.builder.as_mut();
        let has_study = builder.is_some();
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
        if !building {
            s.shortcuts(&ctx);
        }
        s.update_points(&ctx);
        let mut commands = s.commands();
        if building {
            // (the store's side panels are not in sight)
            commands.retain(|c| !c.id.starts_with("panel."));
        }
        commands.extend(build::commands(
            builder.as_deref(),
            building,
            self.running.runs().then(|| self.running.goes()),
            self.running.meshes(),
            page,
        ));
        #[cfg(not(target_arch = "wasm32"))]
        {
            commands.extend(self.model_editor.commands(building));
            commands.push(settings::command());
        }
        if let Some(id) = s.palette.show(&ctx, &commands) {
            match build::asked_by(&id) {
                Some(ask) => asks.push(ask),
                #[cfg(not(target_arch = "wasm32"))]
                None if id == settings::OPEN => self.settings.ask(),
                None => s.run(&ctx, &id),
            }
        }

        let bar = |fill: Color32, x: f32| {
            Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(x as i8, 0))
        };
        // (the study's, while it is shown)
        let study = builder.filter(|_| building);
        if let Some(builder) = &study {
            asks.extend(build::title_bar(ui, builder, saving, &run, goes, editor));
        } else {
            Panel::top("title-bar")
                .exact_size(40.0)
                .frame(bar(p.panel, 12.0))
                .show(ui, |ui| asks.extend(s.title_bar(ui, has_study, editor)));
        }
        Panel::bottom("status-bar")
            .exact_size(24.0)
            .frame(bar(p.panel, 12.0))
            .show(ui, |ui| {
                let cpu_ms = frame.info().cpu_usage.map(|c| c * 1000.0);
                #[cfg(not(target_arch = "wasm32"))]
                let needs = self.model_editor.bar_needs(ui);
                #[cfg(target_arch = "wasm32")]
                let needs = 0.0;
                s.status_bar(ui, cpu_ms, needs, |_ui| {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        pressed = self.model_editor.bar_ui(_ui);
                    }
                });
            });
        let mut asked = None;
        let running = &mut self.running;
        let (idle, height, scrolls) = (running.idle(), running.height(), running.scrolls());
        let mut show = |ui: &mut Ui, b: &mut Builder| asked = running.panel(ui, b);
        #[cfg(not(target_arch = "wasm32"))]
        let way_back = self.model_editor.way_back();
        #[cfg(target_arch = "wasm32")]
        let way_back: Option<bool> = None;
        let mut back = false;
        let under = build::Under {
            idle,
            height,
            scrolls,
            show: &mut show,
            way_back: way_back.map(|on| (on, &mut back)),
        };
        let views = study.is_none_or(|b| build::panels(ui, b, under));
        asks.extend(asked);
        asks.extend(back.then_some(build::Ask::EditModel));
        // a store of no times and no slice to move (a slide's geometry) has no timeline
        if views && (!s.times.is_empty() || s.presenter.slice_bar(&s.doc).is_some()) {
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
        s.scene_over = match &self.builder {
            Some(builder) if building => self.build.scene.over(ui, builder),
            _ => Vec::new(),
        };
        s.narrow = ui.ctx().content_rect().width() < NARROW;
        let (left, right) = if building {
            (false, false)
        } else if s.narrow {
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
        let stands =
            (self.editor_pane.as_ref()).map(|_| editor_pane::Stands::of(ui.available_width()));
        let share = match stands {
            Some(editor_pane::Stands::Beside) => {
                (self.editor_pane.as_ref()).map_or(1.0, |pane| pane.views_share())
            }
            _ => 1.0,
        };
        // (tiles laid again would drop the border that is dragged)
        let held =
            stands == self.tree_editor && stands.is_some() && ui.input(|i| i.pointer.any_down());
        let dock = if held {
            self.tree_dock
        } else if ui.available_height() < VIEWS_TABBED {
            Dock::WithViews
        } else if ui.available_width() * share < DOCK_TABBED {
            Dock::Tabbed
        } else {
            Dock::Beside
        };
        if s.has_totals() != self.tree_totals
            || dock != self.tree_dock
            || stands != self.tree_editor
        {
            self.tree_totals = s.has_totals();
            (self.tree_dock, self.tree_editor) = (dock, stands);
            let editor = self.editor_pane.as_deref().zip(stands);
            self.tree = layout(self.tree_totals, dock, editor);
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
        if views {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(p.bg).inner_margin(editor_pane::TILES))
                .show(ui, |ui| {
                    if let Some(builder) = self.builder.as_ref().filter(|_| building) {
                        self.build.scene.switch(ui, builder);
                    }
                    s.dock_tabs.clear();
                    let mut panes = Panes {
                        middle: Middle::Store(s),
                        editor: self.editor_pane.as_deref_mut(),
                        ask: None,
                        p,
                    };
                    self.tree.ui(&mut panes, ui);
                    asks.extend(panes.ask);
                    if let Some(editor) = &mut self.editor_pane {
                        editor.remember(&self.tree);
                    }
                });
        }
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
        let busy = s.work().iter().any(|w| w.frames);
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
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pressed) = pressed {
            self.do_in_bar(pressed);
        }
        for ask in asks {
            self.do_build(ask);
        }
    }

    /// The window of the server: its stores and runs.
    fn server_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.bare_title_bar(ui);
        let back = self.studio.is_some();
        let folders = self.pick_folder.is_some();
        let mut action = crate::server_view::ServerAction::None;
        let editor = self.editor_pane.as_deref_mut();
        let margin = egui::Margin::same(24);
        let (_, ask) = editor_pane::central(ui, editor, margin, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(view) = &mut self.server {
                        action = view.ui(ui, back, folders);
                    }
                });
        });
        if let Some(ask) = ask {
            self.do_build(ask);
        }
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
    pub(super) fn note(&mut self, ctx: &egui::Context, kind: ToastKind, text: String) {
        match &mut self.studio {
            Some(s) => s.toasts.add(ctx, kind, text, 6.0),
            None => self.toasts.add(ctx, kind, text, 6.0),
        }
    }

    /// Show the store `dataset` opened (`path` on the server), as its link `link` holds it
    /// (none: its first variable). The session's choices go to it; the camera only where its
    /// link gives one.
    pub(super) fn open_dataset(
        &mut self,
        dataset: Dataset,
        path: Option<String>,
        link: Option<link::PageLink>,
    ) {
        let theme_kind = self
            .studio
            .as_ref()
            .map_or(self.theme_kind, |s| s.theme_kind);
        // (the messages of the window and of the store before go on in the store that comes)
        let mut said = std::mem::take(&mut self.toasts);
        if let Some(old) = &mut self.studio {
            self.session.keep(&old.doc, old.dataset.mesh().is_some());
            self.theme_choice = old.doc.shared.theme;
            said.take_from(&mut old.toasts);
        }
        // the last store's GPU memory goes before the next takes its own
        self.studio = None;
        self.build.scene.over_result = false;
        let label = self.server.as_ref().map(|v| v.label().to_owned());
        self.tell_opened(&dataset);
        let mut studio = Studio::new(&self.base, dataset, theme_kind, label);
        studio.toasts.take_from(&mut said);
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
        let editor = self.editor_pane.as_deref().zip(self.tree_editor);
        self.tree = layout(self.tree_totals, self.tree_dock, editor);
        self.studio = Some(Box::new(studio));
        self.open_path = path;
        self.showing_server = false;
    }
}
