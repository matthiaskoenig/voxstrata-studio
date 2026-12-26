//! What the window shows, as a page's tests read it (`window.studio.stats()`).

use super::StudioApp;

impl StudioApp {
    /// Where the keys go: what is typed into the palette (none: it is closed), and whether a field
    /// has the keyboard. A check that types waits for these.
    fn keys_report(&self) -> serde_json::Value {
        let palette = match &self.studio {
            Some(s) => &s.palette,
            None => &self.palette,
        };
        serde_json::json!({
            "palette": palette.open.then(|| palette.query()),
            "field": !palette.open && self.base.ctx.egui_wants_keyboard_input(),
        })
    }

    /// What the window shows, for a page's tests (`window.studio.stats()`): whether it rests,
    /// where its panels are drawn and on which adapters, the time shown, the bricks read, the probe's reading and the
    /// pinned points with their time courses.
    pub fn report(&self) -> serde_json::Value {
        // the theme shown, as a link names it
        let theme = serde_json::to_value(super::link::theme_of(self.theme_kind))
            .unwrap_or(serde_json::Value::Null);
        // the run panel of a page of a run in the browser (null: none)
        let run = self.run_panel().map_or(serde_json::Value::Null, |p| {
            p.report(self.base.ctx.zoom_factor())
        });
        let Some(s) = self.studio.as_ref() else {
            // in the page's CSS pixels
            let zoom = self.base.ctx.zoom_factor();
            let page = |r: egui::Rect| {
                [
                    r.min.x * zoom,
                    r.min.y * zoom,
                    r.max.x * zoom,
                    r.max.y * zoom,
                ]
            };
            // the field to open another address in
            let form = self.server.as_ref().map_or(&self.form, |v| v.form());
            // the server's stores, where their names are, in the page's CSS pixels
            let stores: Vec<serde_json::Value> = self
                .server
                .as_ref()
                .map(|v| v.store_rects())
                .unwrap_or_default()
                .iter()
                .map(|(path, r)| serde_json::json!({ "path": path, "rect": page(*r) }))
                .collect();
            // the time bar a run's page holds for its store
            let timeline = self
                .run
                .as_ref()
                .map_or(egui::Rect::NOTHING, |r| r.timeline);
            return serde_json::json!({
                "store": null,
                "study": self.study_report(),
                "editor": self.editor_report(),
                "keys": self.keys_report(),
                // what the messages over the window say
                "messages": self.toasts.texts().collect::<Vec<_>>(),
                "run": run,
                "places": { "timeline": page(timeline) },
                "written": 0,
                "settled": self.settled(),
                "theme": theme,
                "address_field": form.rect().map(page),
                "open_folder": form.folder_rect().map(page),
                // why the last store asked for did not open
                "unopened": form.reason(),
                "asks_token": self.server.as_ref().is_some_and(|v| v.asks_token()),
                "connected": self.server.as_ref().is_some_and(|v| v.connected()),
                "server_stores": stores,
            });
        };
        let probe = match &s.points.reading {
            Some((
                panel,
                reading @ crate::probe::ProbeReading::Value {
                    per_panel,
                    level,
                    position_um,
                    flow,
                },
            )) => serde_json::json!({
                "panel": panel,
                // null: no value there, or not read (said in `unread`)
                "values": per_panel
                    .iter()
                    .map(|(name, v)| (name, v.clone().ok().flatten()))
                    .collect::<Vec<_>>(),
                "unread": reading.unread(),
                "level": level,
                "resampled": s.presenter.draws_resampled(&s.doc, *panel),
                "at": position_um,
                // how far off the surface the point may lie by its pick's error, um
                "error": match s.points.at_pin {
                    Some(n) => s.points.pins.iter().find(|p| p.number == n).map(|p| p.error),
                    None => s
                        .points
                        .probe_hit
                        .and_then(|(_, _, hit)| hit)
                        .map(|hit| f64::from(hit.error)),
                },
                "flow": flow.as_ref().map(|f| serde_json::json!({
                    "pressure": f.pressure.clone().ok().flatten(),
                    "speed": f.speed().ok().flatten(),
                    "velocity": f.velocity.clone().ok().flatten(),
                })),
                "at_pin": s.points.at_pin,
                // none: no vessel rows; false: no vessel there
                "vessel": match &s.points.vessel {
                    None => serde_json::Value::Null,
                    Some(None) => serde_json::Value::Bool(false),
                    Some(Some(v)) => serde_json::json!({ "tree": v.tree, "radius": v.radius }),
                },
            }),
            Some((_, other)) => serde_json::json!({ "text": other.text() }),
            None => serde_json::Value::Null,
        };
        let look = s.volume_look();
        let to = |v: f32| (f64::from(v) * 1000.0).round() / 1000.0;
        let volume = serde_json::json!({
            "opacity": look.opacity.map(to),
            "density": to(look.density),
            "step": to(look.step),
            "projection": s.doc.shared.volume.projection,
        });
        // the page's CSS pixels
        let css = |r: egui::Rect| {
            let z = s.marks.zoom;
            [r.min.x * z, r.min.y * z, r.max.x * z, r.max.y * z]
        };
        let panels: Vec<[f32; 4]> = s.views.iter().map(|v| css(v.rect)).collect();
        let toggles: Vec<Option<[f32; 4]>> =
            s.chrome.iter().map(|c| c.view_toggle.map(css)).collect();
        // each panel's overlays (by corner), those which come and go (the notes, the probe's
        // readout), its scale bar and where a hint would cover none of them
        let chrome: Vec<serde_json::Value> = s
            .chrome
            .iter()
            .map(|c| {
                let by_key = |all: &[(&str, egui::Rect)]| {
                    all.iter()
                        .map(|(k, r)| ((*k).to_owned(), serde_json::json!(css(*r))))
                        .collect::<serde_json::Map<_, _>>()
                };
                serde_json::json!({
                    "overlays": by_key(&c.overlays),
                    "floating": by_key(&c.floating),
                    "scale_bar": c.scale_bar.map(css),
                    "hint_rooms": c.hint_rooms.iter().map(|r| css(*r)).collect::<Vec<_>>(),
                })
            })
            .collect();
        let places = serde_json::json!({
            "play": css(s.marks.play),
            "rail": css(s.marks.rail),
            "modes": css(s.marks.modes),
            "back": css(s.marks.back),
            "copy_link": css(s.marks.copy_link),
            "timeline": css(s.marks.timeline),
            "totals": css(s.marks.totals),
            // the dock's tabs shown, by their titles
            "tabs": s.dock_tabs.iter().map(|(t, r)| (t.clone(), serde_json::json!(css(*r)))).collect::<serde_json::Map<_, _>>(),
            "panels": panels,
            "view_toggles": toggles,
            "chrome": chrome,
        });
        // the Frame time plot as drawn last (none: its pane not shown): its pane, its plot's
        // frame and the values labelled on its axis, ms
        let frame_times = s
            .frame_times_drawn
            .as_ref()
            .zip(s.frame_times_rect)
            .map(|(d, pane)| {
                serde_json::json!({
                    "pane": css(pane),
                    "frame": css(d.frame),
                    "labels": d.labels,
                })
            });
        let pins: Vec<serde_json::Value> = s
            .points
            .pins
            .iter()
            .map(|p| serde_json::json!({ "number": p.number, "at": p.at, "error": p.error }))
            .collect();
        let courses: Vec<serde_json::Value> = s
            .points
            .lanes
            .iter()
            .map(|lane| {
                let lines: Vec<serde_json::Value> = lane
                    .lines
                    .iter()
                    .map(|l| serde_json::json!({ "pin": l.pin, "values": l.values }))
                    .collect();
                serde_json::json!({ "variable": lane.variable, "lines": lines })
            })
            .collect();
        // the frames of the last seconds, drawn while the view moved or loaded: when (s) and
        // how long after the frame before (ms)
        let frame_ms: Vec<[f64; 2]> = s
            .stats
            .iter()
            .map(|&(at, ms, _)| [at, f64::from(ms)])
            .collect();
        // the geometry's layers each panel drew, by kind
        let geometry_drawn: Vec<serde_json::Value> = s
            .geometry_drawn
            .iter()
            .map(|counts| {
                let kinds: serde_json::Map<String, serde_json::Value> = super::GEOMETRY_KINDS
                    .iter()
                    .zip(counts)
                    .filter(|(_, n)| **n > 0)
                    .map(|(k, n)| ((*k).to_owned(), (*n).into()))
                    .collect();
                serde_json::Value::Object(kinds)
            })
            .collect();
        let mut report = serde_json::json!({
            "store": s.dataset.name,
            "run": run,
            // the output times the store holds so far
            "written": self.times_written(),
            // each panel's view: "2d", "3d"
            "panel_views": s.doc.panels.iter().map(|p| p.settings.view).collect::<Vec<_>>(),
            "theme": theme,
            "showing_server": self.showing_server,
            "geometry": s.geometry.as_ref().map(|g| g.shown.name.clone()),
            "geometry_drawn": geometry_drawn,
            // the slide under the store: its name, what it is, and its tiles on the device
            "slide": s.slide.as_ref().map(|slide| serde_json::json!({
                "name": slide.slide.name,
                "note": slide.note,
                "visible": slide.visible,
                "tiles": s.stage.tiles_resident(),
                "tiles_failed": s.stage.tiles_failed().len(),
            })),
            "settled": self.settled(),
            "worker": s.stage.is_remote(),
            "adapter": s.adapter,
            "worker_adapter": s.stage.worker_adapter(),
            "render_note": s.render_note,
            "time": s.time,
            "playing": s.playback.playing,
            "uploads": s.uploads_total,
            "atlas": [s.stage.atlas_used(), s.stage.atlas_slots()],
            "surfaces": s.stage.fem_bytes(),
            "times": s.times.len(),
            "mesh_worker": s.dataset.remote_mesh.is_some(),
            "failed": s.stage.failed().len(),
            // why the first brick which failed for good did
            "failed_why": s.stage.failed().first().map(|(_, _, why)| why.to_string()),
            "mesh_failed": s.presenter.mesh_failures(),
            // the iso-surfaces of voxels built and kept, by the level of their bricks
            "iso_built": s
                .iso_meshes
                .iter()
                .map(|(want, _)| serde_json::json!({ "lod": want.lod, "value": want.value }))
                .collect::<Vec<_>>(),
            // the segments of lines and the arrows drawn, the panels drawing vessel trees
            "flow_drawn": s.flow_drawn,
            // the vector overlays the store offers, by their labels (Off first)
            "vectors": s.presenter.flow_offer().overlays.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>(),
            // the grid of the first panel's variable (a voxel store's)
            "grid": s.doc.panels.first().and_then(|p| s.presenter.source(&p.variable)).map(|src| {
                let g = src.grid();
                serde_json::json!({ "dims": g.dims, "voxel_um": g.voxel_size })
            }),
            // each panel's variable and the colour map it draws in
            "panel_variables": s.doc.panels.iter().map(|p| p.variable.clone()).collect::<Vec<_>>(),
            "panel_maps": (0..s.doc.panels.len()).map(|i| s.presenter.colormap(&s.doc, i).label()).collect::<Vec<_>>(),
            "tubes_drawn": s.tubes_drawn,
            "probe": probe,
            "pins": pins,
            "courses": courses,
            // the points off the mesh, which have no course (and say so)
            "courses_lost": s.points.courses.lost(),
            "course_level": s.points.courses.level(),
            "places": places,
            "frame_ms": frame_ms,
            "frame_times": frame_times,
            // the frames the window ran (an element hidden runs none)
            "frames": self.base.ctx.cumulative_frame_nr(),
            // each panel's camera (its 3D view's), the angles in degrees
            "cameras": s.views.iter().map(|v| v.state()).collect::<Vec<_>>(),
        });
        // what the layers show, and whether somebody moved the first panel's camera
        report["study"] = self.study_report();
        report["editor"] = self.editor_report();
        report["keys"] = self.keys_report();
        report["messages"] = s.toasts.texts().collect();
        report["shown"] = serde_json::json!({
            "data": s.doc.shared.data_shown,
            "bounds": s.doc.shared.bounds_shown,
            "geometry": s.doc.shared.geometry_shown,
        });
        report["camera_moved"] = s
            .views
            .first()
            .is_some_and(crate::views::ViewState::touched)
            .into();
        // how the volume views draw, to 0.001
        report["volume"] = volume;
        // the totals shown, as read: their times (s) and values (null: not written)
        report["totals"] = s
            .totals
            .courses()
            .into_iter()
            .map(|c| {
                serde_json::json!({
                    "letter": c.letter.to_string(),
                    "name": c.name,
                    "times": c.times,
                    "values": c.values,
                })
            })
            .collect();
        report
    }
}
