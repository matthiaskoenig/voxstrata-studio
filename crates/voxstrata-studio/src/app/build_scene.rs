//! The scene of the study in the middle of Build mode, before a run and over a result: its view,
//! what a click and a drag in it do, and what is said over it. What is drawn and picked is
//! [`SceneView`]'s.

use egui::{Align2, Key, Modifiers, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, vec2};
use serde_json::Value;
use voxstrata_doc::command::Part;
use voxstrata_doc::present::{KeyEntry, KeyMark, SetKey};
use voxstrata_doc::{Axis, Shared, View2d};
use voxstrata_render::{
    Budgets, Camera, FemError, Gpu, Layer, LayerKind, RenderScene, Renderer, View,
};
use voxstrata_ui::tokens::MARK_HALO;
use voxstrata_ui::widgets::form::one_line;
use voxstrata_ui::widgets::{
    Corner, OVERLAY_INSET, icon_button, over_view, overlay, overlay_rect, scale_bar, switch,
};
use voxstrata_ui::{icons, text_in, theme_in, weight};

use super::build::Ask;
use super::build_maps::{self, MapsUi};
use super::legends::{CHROME_GAP, format_length};
use super::{Base, empty_state, linear, nice_length, scene_label};
use crate::builder::mesh_view::{FEM, MeshView};
use crate::builder::scene_view::{Eye, Handle, Look, ScenePick, SceneSeen, SceneView, with_number};
use crate::builder::{Builder, Offer};
use crate::panel2d;
use crate::views::{ViewState, full_uv, pixels};

/// What is said over the last valid state of a scene that has errors.
const LAST_VALID: &str = "The scene has errors: this is its last valid state";

/// Tags, each with its colour.
type Coloured = Vec<(String, egui::Color32)>;

/// The key of the overlay that says this and the like, and of that with the maps.
const SAID: &str = "said";
const MAPS: &str = "maps";

/// The part of a flat view that its content fills.
const FIT: f32 = 0.8;

/// The radius of a handle, and how near the pointer takes it, points.
const HANDLE: f32 = 5.5;
const HANDLE_REACH: f32 = 11.0;

/// The width of the scale bar at most, points.
const SCALE_BAR: f32 = 90.0;

/// The most of its name that the way to a result takes, points.
const OPENING: f32 = 220.0;

/// A handle that is held.
struct Drag {
    handle: Handle,
    /// Where along its axis it was taken.
    from: f64,
    /// The number it stands for now.
    number: Option<f64>,
    /// The revision of the study it was taken in: an edit gives the drag up.
    revision: u64,
    /// The shape in the scene it is of: another one selected gives it up.
    of: ScenePick,
    /// Where the pointer took it.
    pressed: Pos2,
    /// The pass it was seen in last: one that passes without it gives it up.
    pass: u64,
}

/// What is offered at a side without a boundary, and where.
struct Offered {
    offer: Offer,
    at: Pos2,
    /// The revision and the section it was offered in.
    of: (u64, voxstrata_doc::command::At),
}

/// The view of the scene.
#[derive(Default)]
pub(super) struct SceneUi {
    /// Whether the scene is drawn over the result that is open.
    pub(super) over_result: bool,
    renderer: Option<Renderer>,
    /// Whether what the renderer was given is not all drawn yet, in the view that is drawn.
    behind: bool,
    texture: Option<(egui::TextureId, wgpu::TextureView)>,
    /// The document that is shown.
    document: u64,
    /// The camera of a box, and the box it was fitted to.
    orbit: Option<(ViewState, [glam::Vec3; 2])>,
    /// The framing of 2D lobules.
    framing: Shared,
    drag: Option<Drag>,
    offered: Option<Offered>,
    /// What was drawn last.
    seen: Option<SceneSeen>,
    /// The mesh the renderer has, by its number, or why it does not take it.
    mesh: Option<(u64, Result<(), String>)>,
    /// The maps that are shown, and the pictures they are drawn from.
    maps: MapsUi,
}

impl SceneUi {
    /// Whether all that is to be drawn is.
    pub(super) fn settled(&self) -> bool {
        !self.behind && self.maps.settled()
    }

    /// Begins a pass of the window, which may not draw the scene.
    pub(super) fn begin_pass(&mut self) {
        self.behind = false;
        self.maps.begin_pass();
    }

    /// What was drawn of the scene in the last frame; none where there was nothing to draw.
    pub(super) fn seen(&self) -> Option<&SceneSeen> {
        self.seen.as_ref()
    }

    /// The layers of the scene over a result, where they are asked for.
    pub(super) fn over(&self, ui: &Ui, builder: &Builder) -> Vec<Layer> {
        let view = builder.scene_view().filter(|_| self.over_result);
        let selected = builder.picked_part();
        let look = look(ui, builder, selected.as_ref());
        view.map(|view| view.layers(&look, None).0)
            .unwrap_or_default()
    }

    /// Draws the switch of the scene over a result.
    pub(super) fn switch(&mut self, ui: &mut Ui, builder: &Builder) {
        (self.seen, self.drag) = (None, None);
        let t = theme_in(ui);
        let view = builder.scene_view();
        let drawn = view.is_some_and(|view| view.bounds().is_some());
        ui.horizontal(|ui| {
            ui.set_min_height(t.sizes.control);
            let name = "Show the scene over the result";
            ui.add_enabled_ui(drawn, |ui| switch(ui, &mut self.over_result, name));
            ui.label(name);
            let says = match view {
                Some(view) if !drawn => view.nothing().map(|why| builder.without_mesh(why)),
                None => Some("The scene has errors.".to_owned()),
                Some(_) if self.over_result && builder.scene_stale() => Some(LAST_VALID.to_owned()),
                _ => None,
            };
            if let Some(says) = says {
                let says = RichText::new(says).color(t.palette.muted);
                ui.add(egui::Label::new(says).truncate());
            }
        });
        ui.add_space(4.0);
    }

    /// Draws the scene in the room there is, or why there is nothing to draw; what its buttons ask.
    /// `opening`: the address of a result on its way.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        base: &Base,
        builder: &mut Builder,
        opening: Option<&str>,
    ) -> Option<Ask> {
        self.seen = None;
        if self.document != builder.document() {
            self.document = builder.document();
            self.orbit = None;
            self.framing = Shared::default();
            (self.drag, self.offered) = (None, None);
            self.maps.forget(self.renderer.as_mut());
        }
        let view = builder.scene_view();
        let of_scene = view.and_then(SceneView::bounds);
        // (what nothing is drawn of before its mesh is there may have maps)
        let of_maps = || view.and_then(|_| build_maps::bounds(builder));
        let Some((lo, hi)) = of_scene.or_else(of_maps) else {
            (self.drag, self.offered) = (None, None);
            let nothing = view.and_then(SceneView::nothing);
            let why = match (opening, nothing) {
                (Some(address), _) => format!("Opening {address}\u{2026}"),
                (_, Some(_)) if builder.mesh_comes().is_some() => {
                    builder.mesh_comes().unwrap_or_default().into()
                }
                (_, _) if builder.scene_stale() => {
                    "The scene has errors. It is drawn once they are gone.".into()
                }
                (_, Some(why)) => builder.without_mesh(why),
                (_, None) => "The scene is being checked.".into(),
            };
            ui.add_space(18.0);
            empty_state(ui, icons::CUBE, "Nothing is drawn yet", &why);
            ui.add_space(10.0);
            let asked = ui.vertical_centered(|ui| result_button(ui, opening.is_none(), true));
            // (the maps of such a scene are what would be drawn: each says why it is not)
            ui.add_space(18.0);
            self.maps.list_alone(ui, builder);
            return asked.inner.then_some(Ask::Result);
        };
        let is_flat = of_scene.is_none() || view.is_some_and(SceneView::is_flat);
        let (rect, response) = panel2d::allocate(ui, "Scene");
        if !rect.is_positive() {
            self.drag = None;
            return None;
        }

        // the camera
        let mut moved = false;
        let camera = if is_flat {
            let size = (hi - lo).max(glam::Vec3::splat(1e-6));
            let fit = (size.x / rect.width()).max(size.y / rect.height()) / FIT;
            let middle = (lo + hi) * 0.5;
            let fitted = View2d {
                axis: Axis::Z,
                centre_um: [f64::from(middle.x), f64::from(middle.y)],
                um_per_point: f64::from(fit),
            };
            let before = self.framing.view2d;
            panel2d::interact(ui, &response, &mut self.framing, fitted);
            moved |= before != self.framing.view2d;
            let now = self.framing.view2d.unwrap_or(fitted);
            let centre = glam::vec3(now.centre_um[0] as f32, now.centre_um[1] as f32, 0.0);
            let height = now.um_per_point as f32 * rect.height();
            Camera::slice(voxstrata_render::Axis::Z, centre, height)
        } else {
            let orbit = orbit_of(&mut self.orbit, [lo, hi]);
            orbit.fit_to(rect.aspect_ratio());
            orbit.interact(ui, &response);
            if orbit.moving || orbit.spinning() {
                moved = true;
                ui.ctx().request_repaint();
            }
            orbit.camera()
        };
        let eye = Eye::new(camera, rect);
        let stale = builder.scene_stale();
        if moved {
            self.offered = None;
        }

        // what is selected (a side that is offered a boundary is lit as a selected one is), and its
        // handles, over the faces under them
        let offered = self.offered.as_ref();
        let selected = offered
            .map(|offered| ScenePick::Tag(offered.offer.tag.clone()))
            .or_else(|| builder.picked_part());
        let handles = |builder: &Builder, of: Option<&ScenePick>| match (of, builder.scene_view()) {
            (Some(ScenePick::Region(at)), Some(view)) if !stale && !builder.doc.read_only() => {
                view.handles(at, &eye)
            }
            _ => Vec::new(),
        };
        let clip = ui.clip_rect();
        ui.set_clip_rect(clip.intersect(rect));
        let mut over_handle = false;
        for handle in handles(builder, selected.as_ref()) {
            let Some(at) = eye.project(handle.at) else {
                continue;
            };
            let id = response.id.with((&handle.number.pointer, &handle.name));
            let place = Rect::from_center_size(at, vec2(2.0, 2.0) * HANDLE_REACH);
            let held = ui.interact(place, id, Sense::click_and_drag());
            held.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &handle.name));
            over_handle |= held.hovered() || held.dragged();
            if held.drag_started() {
                let pressed = ui.input(|i| i.pointer.press_origin());
                let from = pressed.and_then(|at| Some((at, handle.along(&eye, at)?)));
                let from = from.zip(selected.clone());
                self.drag = from.map(|((pressed, from), of)| Drag {
                    handle,
                    from,
                    number: None,
                    revision: builder.doc.revision(),
                    of,
                    pressed,
                    pass: ui.ctx().cumulative_pass_nr(),
                });
            }
        }
        self.follow_drag(ui, builder, &eye, selected.as_ref());
        let dragging = self.drag.is_some();

        // the picture
        let look = look(ui, builder, selected.as_ref());
        let view = builder.scene_view()?;
        let (lines, grid) = view.layers(&look, Some(&eye));
        // (the maps lie under the lines)
        let mut layers = self.maps.layers(builder);
        // (the faces of a flat mesh would hide them: its walls stand for it where a map is shown)
        let hides = is_flat && !layers.is_empty();
        let is_faces = |layer: &Layer| matches!(layer.kind, LayerKind::Fem(_));
        layers.extend(lines.into_iter().filter(|l| !(hides && is_faces(l))));
        let texture = self.draw(ui, base, builder, camera, &layers, rect);
        let t = theme_in(ui);
        let p = t.palette;
        egui::Image::new((texture, rect.size()))
            .uv(full_uv())
            .corner_radius(t.radii.control)
            .paint_at(ui, rect);
        let painter = ui.painter().clone();
        if let Some(of) = &selected {
            let tint = p.accent.gamma_multiply(if stale { 0.08 } else { 0.22 });
            for side in view.sides(of, &eye) {
                painter.add(Shape::convex_polygon(side.to_vec(), tint, Stroke::NONE));
            }
        }
        let letters = if is_flat {
            Vec::new()
        } else {
            axes(ui, &eye, lo, hi)
        };

        // what is under the pointer, and a click on it
        let marked = selected.as_ref().and_then(|of| view.name(of));
        let handles = handles(builder, selected.as_ref());
        let places = handles
            .into_iter()
            .filter_map(|handle| Some((handle.name, eye.project(handle.at)?)));
        let places: Vec<(String, Pos2)> = places.collect();
        let mut label = None;
        if let (Some(of), Some(name)) = (&selected, &marked)
            && let Some(at) = view.name_at(of, &eye).filter(|(at, _)| rect.contains(*at))
        {
            let handle = |at: &Pos2| Rect::from_center_size(*at, vec2(2.0, 2.0) * HANDLE);
            let mut taken = self.overlays(ui, rect, !self.said(builder).is_empty());
            taken.extend(letters);
            taken.extend(places.iter().map(|(_, at)| handle(at)));
            let around = scene_label::Around {
                lines: view.lines_seen(&eye),
                named: view.sides(of, &eye),
                sides: view.sides_in_front(&eye),
                taken,
                on_faces: view.is_named_on_faces(of),
            };
            label = Some(scene_label::beside(ui, rect, at, name, &around));
        }
        let free = !dragging && !over_handle && !response.dragged();
        let hover = response.hover_pos().filter(|_| free && response.hovered());
        let under = hover.and_then(|at| Some((at, view.pick(&eye, at)?)));
        if let Some((at, of)) = &under {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if selected.as_ref() != Some(of)
                && !crate::input::pointer_is_touch(ui.ctx())
                && let Some(name) = view.name(of)
            {
                scene_label::over(ui, rect, *at - vec2(0.0, 6.0), &name);
            }
        } else if over_handle || dragging {
            let icon = if dragging {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            };
            ui.ctx().set_cursor_icon(icon);
        }
        let clicked = response
            .clicked()
            .then(|| response.interact_pointer_pos())
            .flatten();
        let clicked = clicked.map(|at| (at, view.pick(&eye, at)));
        let key = view.colours(&look).into_iter();
        let mut key: Vec<_> = key.map(|(tag, colour)| (tag.to_owned(), colour)).collect();
        // (the faces of the areas are not drawn over a map)
        let mesh = view.mesh().filter(|_| !hides);
        let areas = mesh.map(|mesh| {
            let areas = mesh.area_colours();
            let areas = areas
                .map(|(tag, colour)| (tag.to_owned(), colour))
                .collect();
            (mesh.areas_are(), areas)
        });
        let areas: (_, Vec<_>) = areas.unwrap_or_default();
        for (_, at) in &places {
            painter.circle_filled(*at, HANDLE + 1.5, MARK_HALO);
            painter.circle(*at, HANDLE, p.overlay_text, Stroke::new(2.0, p.accent));
        }

        let asked = self.over_the_view(ui, builder, (&eye, is_flat), (&key, &areas), opening);
        key.extend(areas.1);
        if let Some((at, pick)) = clicked {
            self.offered = None;
            // (what is not there any more is not offered a boundary)
            if let Some(offer) = pick.and_then(|pick| builder.pick_in_scene(pick))
                && !stale
                && !builder.mesh_is_old()
            {
                self.offered = Some(Offered {
                    offer,
                    at,
                    of: (builder.doc.revision(), builder.selected.clone()),
                });
            }
            ui.ctx().request_repaint();
        }
        self.offer_ui(ui, builder, rect);
        let line = if response.has_focus() {
            p.accent
        } else {
            p.line
        };
        ui.painter().rect_stroke(
            rect,
            t.radii.control,
            Stroke::new(1.0, line),
            egui::StrokeKind::Inside,
        );
        ui.set_clip_rect(clip);
        self.seen = Some(SceneSeen {
            rect,
            eye,
            layers,
            grid,
            stale,
            marked,
            handles: places,
            label,
            key,
            maps: self.maps.place,
            map_pixels: self.maps.pixels_kept(builder),
        });
        asked
    }

    /// Goes on with the handle that is held: what is drawn follows it, and the study takes its
    /// number once it is let go. Escape gives it up, and so does whatever takes away what is held:
    /// another shape `selected`, an edit, a scene with errors, a pass in which this view was not
    /// drawn. A handle where it was pressed changes nothing.
    fn follow_drag(
        &mut self,
        ui: &Ui,
        builder: &mut Builder,
        eye: &Eye,
        selected: Option<&ScenePick>,
    ) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let pass = ui.ctx().cumulative_pass_nr();
        let (at, down, released) = ui.input(|i| {
            let p = &i.pointer;
            (p.latest_pos(), p.primary_down(), p.primary_released())
        });
        let escaped = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let goes_on = !escaped
            && pass <= drag.pass + 1
            && (down || released)
            && selected == Some(&drag.of)
            && drag.revision == builder.doc.revision()
            && !builder.doc.read_only()
            && !builder.scene_stale();
        if !goes_on {
            self.drag = None;
            let study = builder.doc.value(Part::Study).clone();
            builder.show_marks(&study);
            return;
        }
        drag.pass = pass;
        if let Some(at) = at {
            let along = drag.handle.along(eye, at).filter(|_| at != drag.pressed);
            match along.and_then(|along| drag.handle.moved(eye, along - drag.from)) {
                Some(number) => drag.number = Some(number),
                None if at == drag.pressed => drag.number = None,
                None => {}
            }
        }
        let number = drag.number;
        let place = drag.handle.number.clone();
        let mut study = None;
        if !down {
            self.drag = None;
            if let Some(number) = number {
                builder.drag_done(place, number);
            }
        } else if let Some(number) = number {
            study = Some(with_number(builder.doc.value(Part::Study), &place, number));
        }
        let study: Value = study.unwrap_or_else(|| builder.doc.value(Part::Study).clone());
        builder.show_marks(&study);
        ui.ctx().request_repaint();
    }

    /// Where the overlays of the view `rect`, with one below that at the top left where something is
    /// `said`, and what is offered in it, stand.
    fn overlays(&self, ui: &Ui, rect: Rect, said: bool) -> Vec<Rect> {
        let id = ui.scope_id().with("scene");
        let corners = [
            (Corner::TopLeft, "tl"),
            (Corner::TopRight, "tr"),
            (Corner::BottomLeft, "bl"),
            (Corner::BottomRight, "br"),
        ];
        let places =
            corners.map(|(corner, key)| overlay_rect(ui.ctx(), rect, corner, id.with(key)));
        let head = places[0].map_or(rect.top(), |head| head.bottom());
        let below = rect.with_min_y(head + CHROME_GAP - OVERLAY_INSET);
        let said = overlay_rect(ui.ctx(), below, Corner::TopLeft, id.with(SAID)).filter(|_| said);
        let offered = self.offered.as_ref();
        let offered = offered.map(|offered| offer_place(ui, rect, offered.at).1);
        places
            .into_iter()
            .chain([said, offered, self.maps.place])
            .flatten()
            .collect()
    }

    /// Draws `layers` through `camera` for a view of `rect`; the picture.
    fn draw(
        &mut self,
        ui: &Ui,
        base: &Base,
        builder: &Builder,
        camera: Camera,
        layers: &[Layer],
        rect: Rect,
    ) -> egui::TextureId {
        // (it draws lines, and the maps as slides: no bricks are kept for it)
        let renderer = self.renderer.get_or_insert_with(|| {
            let least = Budgets {
                gpu_atlas_bytes: 1,
                host_cache_bytes: 1,
                upload_bytes_per_frame: 1,
                ..Budgets::for_caps(&base.gpu.caps, cfg!(target_arch = "wasm32"))
            };
            Renderer::with_budgets(&base.gpu, least)
        });
        let scene = RenderScene {
            views: vec![View {
                id: 1,
                camera,
                background: linear(theme_in(ui).palette.view),
                layers: layers.iter().map(|layer| layer.id).collect(),
                volume_scale: 1.0,
            }],
            layers: layers.to_vec(),
            volume_bricks: None,
        };
        let size = pixels(ui, rect);
        let mesh = builder.scene_view().and_then(SceneView::mesh);
        give_mesh(&base.gpu, renderer, &mut self.mesh, mesh);
        self.maps
            .follow(ui.ctx(), &base.gpu, renderer, builder, |r| {
                r.slide_requests(&scene, 1, size)
            });
        let drawn = renderer.render_view(&base.gpu, &scene, 1, size);
        self.behind = !renderer.settled();
        if self.behind {
            // (the GPU is behind: it is asked again)
            ui.ctx().request_repaint();
        }
        let (device, linear) = (&base.gpu.device, wgpu::FilterMode::Linear);
        let picture = drawn.display;
        let id = match &self.texture {
            Some((id, registered)) => {
                if *registered != picture {
                    let mut to = base.egui_renderer.write();
                    to.update_egui_texture_from_wgpu_texture(device, &picture, linear, *id);
                }
                *id
            }
            None => {
                let mut to = base.egui_renderer.write();
                to.register_native_texture(device, &picture, linear)
            }
        };
        self.texture = Some((id, picture));
        id
    }

    /// Draws what stands at the view's corners, and the word on a scene with errors.
    fn over_the_view(
        &mut self,
        ui: &mut Ui,
        builder: &Builder,
        (eye, is_flat): (&Eye, bool),
        (walls, (areas_are, areas)): (&Coloured, &(&str, Coloured)),
        opening: Option<&str>,
    ) -> Option<Ask> {
        let (rect, id) = (eye.rect, ui.scope_id().with("scene"));
        let t = theme_in(ui);
        let view = builder.scene_view()?;
        let at =
            |ctx: &egui::Context, corner, key: &str| overlay_rect(ctx, rect, corner, id.with(key));
        let tools = at(ui.ctx(), Corner::TopRight, "tr");
        let room = tools.map_or(f32::INFINITY, |tools| {
            tools.left() - CHROME_GAP - rect.left() - OVERLAY_INSET - 18.0
        });
        overlay(ui, rect, Corner::TopLeft, id.with("tl"), |ui| {
            ui.set_max_width(room.max(24.0));
            ui.set_min_height(t.sizes.control - 4.0);
            ui.label(text_in(ui, "Scene", weight::SEMIBOLD));
            if let voxstrata_doc::builder::shape::Shape::Box(shape) = view.shape() {
                let [x, y, z] = shape.dims;
                let voxels = format!(
                    "{x} \u{d7} {y} \u{d7} {z} voxels of {} \u{b5}m",
                    shape.voxel_um
                );
                ui.add(egui::Label::new(RichText::new(voxels).weak()).truncate());
            }
        });
        let head = [at(ui.ctx(), Corner::TopLeft, "tl"), tools];
        let head = head.into_iter().flatten().map(|r| r.bottom());
        let head = head.fold(rect.top() + OVERLAY_INSET, f32::max);
        let below = rect.with_min_y(head + CHROME_GAP - OVERLAY_INSET);
        let said = self.said(builder);
        if !said.is_empty() {
            overlay(ui, below, Corner::TopLeft, id.with(SAID), |ui| {
                ui.set_max_width(rect.width() - 2.0 * OVERLAY_INSET - 18.0);
                ui.vertical(|ui| {
                    for (is_warning, said) in &said {
                        ui.horizontal(|ui| {
                            if *is_warning {
                                let warning = theme_in(ui).palette.warning;
                                ui.label(RichText::new(icons::WARNING).color(warning));
                            }
                            ui.add(egui::Label::new(said).wrap());
                        });
                    }
                });
            });
        }
        let mut ask = None;
        overlay(ui, rect, Corner::TopRight, id.with("tr"), |ui| {
            match opening {
                Some(address) => {
                    ui.set_max_width(OPENING.min(rect.width() * 0.6));
                    let word = RichText::new(format!("Opening {address}\u{2026}")).weak();
                    ui.add(egui::Label::new(word).truncate());
                }
                None if result_button(ui, true, false) => ask = Some(Ask::Result),
                None => {}
            }
            let name = if is_flat {
                "Fit the scene"
            } else {
                "Reset camera"
            };
            let keys = if is_flat { "Home" } else { "double-click" };
            if icon_button(ui, icons::ARROW_COUNTER_CLOCKWISE, name, Some(keys)).clicked() {
                self.framing.view2d = None;
                self.offered = None;
                if let Some((orbit, _)) = &mut self.orbit {
                    orbit.reset();
                }
                ui.ctx().request_repaint();
            }
        });
        // the colours of the walls and of the areas
        let key = |name: &str, of: &Coloured, mark: KeyMark| {
            let entries = of.iter().map(|(tag, colour)| KeyEntry {
                name: one_line(tag).into_owned(),
                colour: [colour.r(), colour.g(), colour.b()],
                mark,
            });
            SetKey {
                name: name.into(),
                entries: entries.collect(),
            }
        };
        let keys = [
            key("Boundaries", walls, KeyMark::Line),
            key(areas_are, areas, KeyMark::Area),
        ];
        let keys: Vec<SetKey> = keys.into_iter().filter(|k| !k.entries.is_empty()).collect();
        if !keys.is_empty() {
            let width = (rect.width() - 160.0).clamp(80.0, crate::geometry::KEY_WIDTH);
            overlay(ui, rect, Corner::BottomLeft, id.with("bl"), |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for key in &keys {
                        crate::geometry::key_ui(ui, key, Some(1.0), width);
                    }
                });
            });
        }
        let um = match (&self.orbit, is_flat) {
            (Some((orbit, _)), false) => 1.0 / orbit.points_per_unit(rect.height()),
            _ => match eye.camera.projection {
                voxstrata_render::Projection::Orthographic { height, .. } => height / rect.height(),
                voxstrata_render::Projection::Perspective { .. } => f32::NAN,
            },
        };
        let length = nice_length(um * SCALE_BAR);
        if length.is_finite() && length > 0.0 {
            overlay(ui, rect, Corner::BottomRight, id.with("br"), |ui| {
                scale_bar(ui, length / um, &format_length(length));
            });
        }
        // the maps, between what stands at the corners
        let said = overlay_rect(ui.ctx(), below, Corner::TopLeft, id.with(SAID))
            .filter(|_| !said.is_empty());
        let others = [
            said,
            at(ui.ctx(), Corner::TopRight, "tr"),
            at(ui.ctx(), Corner::BottomRight, "br"),
            at(ui.ctx(), Corner::BottomLeft, "bl").filter(|_| !keys.is_empty()),
        ];
        self.maps.list(ui, builder, rect, id.with(MAPS), others);
        ask
    }

    /// What is said over the scene, each a line, and whether it is a warning.
    fn said(&self, builder: &Builder) -> Vec<(bool, String)> {
        let stale = builder.scene_stale();
        // (a scene with errors is not another one yet)
        let changed = builder.mesh_says().filter(|_| !stale);
        let warnings = stale.then_some(LAST_VALID).into_iter().chain(changed);
        let warnings = warnings.map(|said| (true, said.to_owned()));
        let refused = self
            .mesh
            .as_ref()
            .and_then(|(_, taken)| taken.clone().err());
        let view = builder.scene_view();
        let of_view = view.map(|view| [view.nothing(), view.comes_later(), view.no_voxels()]);
        let of_view = of_view.into_iter().flatten().flatten();
        let colours = view.map(SceneView::colours_say).unwrap_or_default();
        warnings
            .chain(refused.map(|why| (true, why)))
            .chain(of_view.map(|said| (false, said.to_owned())))
            .chain(colours.into_iter().map(|said| (false, said)))
            .collect()
    }

    /// Draws what is offered at the side that was clicked, until something else is done.
    fn offer_ui(&mut self, ui: &mut Ui, builder: &mut Builder, rect: Rect) {
        let Some(Offered { offer, at, of }) = &self.offered else {
            return;
        };
        let now = (builder.doc.revision(), builder.selected.clone());
        if *of != now || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.offered = None;
            return;
        }
        let t = theme_in(ui);
        let (id, there) = offer_place(ui, rect, *at);
        let size = there.size();
        let width = OFFER.min(rect.width() - 2.0 * OVERLAY_INSET);
        let place = Rect::from_min_size(there.min, vec2(width, size.y));
        // (the view under it is not clicked through it)
        ui.interact(there, id, Sense::click_and_drag());
        let can_add = offer.can_add() && !builder.doc.read_only();
        let builder_of = egui::UiBuilder::new().max_rect(place);
        let (pressed, drawn) = over_view(ui, builder_of, |ui| {
            let p = theme_in(ui).palette;
            let shown = egui::Frame::new()
                .fill(p.overlay.to_opaque())
                .stroke(Stroke::new(1.0, p.overlay_line))
                .corner_radius(t.radii.control)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(&offer.text).wrap());
                    can_add && {
                        ui.add_space(4.0);
                        ui.button("Add a boundary").clicked()
                    }
                });
            (shown.inner, shown.response.rect.size())
        });
        if (drawn - size).length() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, drawn));
            ui.ctx().request_repaint();
        }
        if pressed {
            builder.add_boundary(offer);
            self.offered = None;
            ui.ctx().request_repaint();
        }
    }
}

/// Gives `renderer` the `mesh` that is drawn, once, and takes away one that is not any more. `has` is
/// what it has.
fn give_mesh(
    gpu: &Gpu,
    renderer: &mut Renderer,
    has: &mut Option<(u64, Result<(), String>)>,
    mesh: Option<&MeshView>,
) {
    if has.as_ref().map(|(number, _)| *number) == mesh.map(|mesh| mesh.number) {
        return;
    }
    renderer.remove_fem(gpu, FEM);
    renderer.set_atlas_budget(gpu, Some(1));
    *has = mesh.map(|mesh| {
        let give = |renderer: &mut Renderer| match &mesh.layout {
            Some(layout) => renderer.add_fem_laid_out(gpu, FEM, &mesh.geometry, layout),
            None => renderer.add_fem(gpu, FEM, &mesh.geometry),
        };
        let mut taken = give(renderer);
        if let Err(FemError::OverBudget { bytes, .. }) = taken {
            // (the renderer keeps a part of its budget for bricks, and at least one, of which
            // there are none here)
            renderer.set_atlas_budget(gpu, Some(bytes.saturating_mul(2).saturating_add(1 << 20)));
            taken = give(renderer);
        }
        let taken = taken.map_err(|why| match why {
            FemError::NoVertexStorage { .. } => {
                "This graphics card cannot draw meshes. The mesh is built, and its tags are known."
            }
            FemError::TooLarge { .. } | FemError::OverBudget { .. } => {
                "The mesh is too large for this graphics card to draw. It is built, and its tags \
                 are known."
            }
            FemError::Invalid(_) => "The mesh cannot be drawn: its faces do not fit together.",
        });
        (mesh.number, taken.map_err(str::to_owned))
    });
}

/// The widest what is offered is, points.
const OFFER: f32 = 260.0;

/// The id of what is offered at `at` in the view `rect`, and where it stands: by the size it had
/// in the last frame, as an overlay does.
fn offer_place(ui: &Ui, rect: Rect, at: Pos2) -> (egui::Id, Rect) {
    let id = ui.scope_id().with("offer");
    let size: egui::Vec2 = ui.data(|d| d.get_temp(id)).unwrap_or(vec2(OFFER, 72.0));
    let inside = rect.shrink(OVERLAY_INSET);
    let min = at + vec2(10.0, 10.0);
    let min = min.min(inside.max - size).max(inside.min);
    (id, Rect::from_min_size(min, size))
}

/// The camera about the box `bounds`: one that was moved stays where it is as the box changes.
fn orbit_of(
    orbit: &mut Option<(ViewState, [glam::Vec3; 2])>,
    bounds: [glam::Vec3; 2],
) -> &mut ViewState {
    let same = orbit.as_ref().is_some_and(|(_, of)| *of == bounds);
    if !same {
        let mut new = ViewState::new(bounds[0], bounds[1]);
        if let Some((old, _)) = orbit.as_ref().filter(|(old, _)| old.touched()) {
            new.restore(old.state());
        }
        *orbit = Some((new, bounds));
    }
    let new = || (ViewState::new(bounds[0], bounds[1]), bounds);
    &mut orbit.get_or_insert_with(new).0
}

fn look<'a>(ui: &Ui, builder: &Builder, selected: Option<&'a ScenePick>) -> Look<'a> {
    Look {
        selected,
        accent: theme_in(ui).palette.accent,
        scale: ui.pixels_per_point(),
        stale: builder.scene_stale(),
    }
}

/// Draws the way to a result, `on` while none is being opened; whether it is taken.
fn result_button(ui: &mut Ui, on: bool, large: bool) -> bool {
    let sizes = theme_in(ui).sizes;
    let height = if large {
        sizes.control_large
    } else {
        sizes.control
    };
    let label = format!("{}  Open a result", icons::FOLDER_OPEN);
    let button = egui::Button::new(label).min_size(vec2(0.0, height));
    let button = ui.add_enabled(on, button);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, "Open a result"));
    button.clicked()
}

/// Draws the letters of the axes at the ends of the three edges of the box `lo..hi` from its lower
/// corner, away from the box; where they stand.
fn axes(ui: &Ui, eye: &Eye, lo: glam::Vec3, hi: glam::Vec3) -> Vec<Rect> {
    let mut places = Vec::new();
    let Some(middle) = eye.project((lo + hi) * 0.5) else {
        return places;
    };
    let font = voxstrata_ui::font_in(ui, egui::FontId::proportional(theme_in(ui).text.small));
    let colour = theme_in(ui).palette.overlay_muted;
    for (axis, name) in ["x", "y", "z"].into_iter().enumerate() {
        let mut at = lo;
        at[axis] = hi[axis];
        if let Some(at) = eye.project(at) {
            let at = at + (at - middle).normalized() * 11.0;
            let painter = ui.painter();
            places.push(painter.text(at, Align2::CENTER_CENTER, name, font.clone(), colour));
        }
    }
    places
}
