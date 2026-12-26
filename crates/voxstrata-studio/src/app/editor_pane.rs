//! The pane of a page that shows a model editor beside the views: an address its reader gave
//! (`editor=`), which the page lays in a frame over the pane's rectangle. Studio cannot look into
//! that frame, sends nothing to it and reads no message of it: a study made there comes into the
//! builder as its archive. (A window of a machine opens its own editor in the browser instead:
//! [`super::model_editor`].)

use egui::{
    Context, CornerRadius, Frame, Label, Margin, Rect, RichText, Stroke, StrokeKind, TextWrapMode,
    Ui, WidgetText, vec2,
};
use egui_tiles::{Container, Tile, TileId, Tiles, Tree};
use voxstrata_ui::{icons, text, theme_in, weight};

use super::build::Ask;
use super::link::EditorAddress;
use super::panes::{Middle, Panes};
use super::{Pane, StudioApp, empty_state, set_shares};

/// The least width of a window's middle in which the editor stands beside the views, not behind
/// them in a tab, points: two panes of 440 pt.
const BESIDE: f32 = 880.0;

/// The least width of the pane in which its buttons stand beside its title, not in a row of their
/// own, points.
const ONE_ROW: f32 = 480.0;

/// The names of the pane's buttons.
const OPEN_TAB: &str = "Open in a new tab";
const OPEN_ZIP: &str = "Open a ZIP";

/// The margin around the tiles of a window, points.
pub(super) const TILES: i8 = 6;

/// How long the editor may take to load before the pane says that it did not, s.
const LOAD_LIMIT: f64 = 20.0;

/// How far a frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorLoads {
    /// It is on its way.
    Waiting,
    /// It is there.
    Loaded,
    /// This browser cannot show another host's page in this one, which is isolated.
    Unsupported,
    /// It leads on to another origin than its address's own, by a redirect or by a link followed in
    /// it: the browser kept that page out.
    Elsewhere,
    /// Its address led to a page of Studio's own origin, which no policy kept out
    /// ([`EditorAddress::frame_policy`]): it is taken away.
    OwnOrigin,
    /// The browser made no frame for it, or took none into the page: its console says why.
    Failed,
}

/// The frame of the page that holds the editor.
pub trait EditorFrame {
    /// Begins to load the editor, hidden, in the size of `at` (left, top, width, height; the
    /// page's CSS pixels).
    fn load(&mut self, at: [f32; 4]);
    /// How far it is.
    fn loads(&self) -> EditorLoads;
    /// Shows it at `at` (as [`EditorFrame::load`] takes it); none: it is hidden, and stays loaded.
    fn place(&mut self, at: Option<[f32; 4]>);
    /// Opens the editor in a tab of its own.
    fn open_in_tab(&self);
}

/// How the pane stands with the views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stands {
    /// Beside them.
    Beside,
    /// Behind them, in a tab.
    Tabbed,
}

/// The pane.
pub(super) struct EditorPane {
    address: EditorAddress,
    frame: Box<dyn EditorFrame>,
    /// When it began to load (the window's clock, s); none: it was not in sight yet.
    began: Option<f64>,
    /// Where the frame goes in the pass under way, points; none: it is hidden.
    at: Option<Rect>,
    /// Its part of the width it shares with the views.
    share: f32,
    /// Whether its tab was the one chosen.
    chosen: bool,
    /// The tiles of a window without a store.
    bare: Option<(Stands, Tree<Pane>)>,
    /// The tabs drawn, by their titles.
    pub(super) tabs: Vec<(String, Rect)>,
    /// Whether the pane says that it did not load in time.
    late: bool,
    /// Where its buttons are, while they are drawn: Open a ZIP, and Open in a new tab.
    buttons: [Option<Rect>; 2],
}

/// Adds the pane to `tiles` with `main`, which holds the views; the new root.
pub(super) fn join(
    tiles: &mut Tiles<Pane>,
    main: TileId,
    pane: &EditorPane,
    stands: Stands,
) -> TileId {
    let editor = tiles.insert_pane(Pane::Editor);
    if stands == Stands::Beside {
        let root = tiles.insert_horizontal_tile(vec![main, editor]);
        set_shares(
            tiles,
            root,
            &[(main, 1.0 - pane.share), (editor, pane.share)],
        );
        return root;
    }
    // (views that are in tabs with the dock's panes get one more)
    let root = match tiles.get_mut(main) {
        Some(Tile::Container(Container::Tabs(tabs))) => {
            tabs.children.insert(1, editor);
            main
        }
        _ => tiles.insert_tab_tile(vec![main, editor]),
    };
    if let (true, Some(Tile::Container(Container::Tabs(tabs)))) = (pane.chosen, tiles.get_mut(root))
    {
        tabs.set_active(editor);
    }
    root
}

/// Draws `main` in the middle of a window without a store, `margin` around it, and the pane with
/// it: what `main` gave (none: its tab is not the one chosen), and what the pane asks.
pub(super) fn central<R>(
    ui: &mut Ui,
    editor: Option<&mut EditorPane>,
    margin: Margin,
    main: impl FnOnce(&mut Ui) -> R,
) -> (Option<R>, Option<Ask>) {
    let p = theme_in(ui).palette;
    let fill = Frame::new().fill(p.bg);
    let Some(editor) = editor else {
        let shown = egui::CentralPanel::default()
            .frame(fill.inner_margin(margin))
            .show(ui, main);
        return (Some(shown.inner), None);
    };
    // (the tiles have a margin of their own)
    let inside = margin - Margin::same(TILES);
    let (mut main, mut gave, mut ask) = (Some(main), None, None);
    let mut middle = |ui: &mut Ui| {
        let Some(main) = main.take() else { return };
        gave = Some(Frame::new().inner_margin(inside).show(ui, main).inner);
    };
    egui::CentralPanel::default()
        .frame(fill.inner_margin(TILES))
        .show(ui, |ui| {
            let stands = Stands::of(ui.available_width());
            let kept = editor.bare.take().filter(|(of, _)| *of == stands);
            let mut tree = kept.map_or_else(
                || {
                    let mut tiles = Tiles::default();
                    let views = tiles.insert_pane(Pane::Views);
                    let root = join(&mut tiles, views, editor, stands);
                    Tree::new(egui::Id::unique("studio-bare-tiles"), root, tiles)
                },
                |(_, tree)| tree,
            );
            let mut panes = Panes {
                middle: Middle::Other(&mut middle),
                editor: Some(&mut *editor),
                ask: None,
                p,
            };
            tree.ui(&mut panes, ui);
            ask = panes.ask;
            editor.remember(&tree);
            editor.bare = Some((stands, tree));
        });
    (gave, ask)
}

impl Stands {
    /// How it stands in a middle `width` points wide.
    pub(super) fn of(width: f32) -> Stands {
        match width < BESIDE {
            true => Stands::Tabbed,
            false => Stands::Beside,
        }
    }
}

impl EditorPane {
    /// Keeps how the reader arranged it in `tree`, for the next one.
    pub(super) fn remember(&mut self, tree: &Tree<Pane>) {
        let Some(editor) = tree.tiles.find_pane(&Pane::Editor) else {
            return;
        };
        let parent = tree.tiles.parent_of(editor);
        match parent.and_then(|id| tree.tiles.get_container(id)) {
            Some(Container::Tabs(tabs)) => self.chosen = tabs.active == Some(editor),
            Some(Container::Linear(linear)) if linear.children.len() == 2 => {
                let all: f32 = linear.children.iter().map(|id| linear.shares[*id]).sum();
                if all > 0.0 {
                    self.share = (linear.shares[editor] / all).clamp(0.1, 0.9);
                }
            }
            _ => {}
        }
    }

    /// The views' part of the width they share with it.
    pub(super) fn views_share(&self) -> f32 {
        1.0 - self.share
    }

    /// Whether the frame is laid in the pass under way.
    fn is_laid(&self, ctx: &Context) -> bool {
        self.frame.loads() == EditorLoads::Loaded && !covered(ctx)
    }

    /// Begins a pass: it is hidden, unless it is drawn.
    fn begin(&mut self) {
        (self.at, self.late, self.buttons) = (None, false, [None; 2]);
        self.tabs.clear();
    }

    /// Draws the pane; what its button asks.
    pub(super) fn ui(&mut self, ui: &mut Ui) -> Option<Ask> {
        let t = theme_in(ui);
        let p = t.palette;
        let outer = ui.available_rect_before_wrap();
        let line = Stroke::new(1.0, p.line);
        let mut corners = CornerRadius::from(t.radii.control);
        if self.is_laid(ui.ctx()) {
            // (square below, as the frame's are)
            (corners.sw, corners.se) = (0, 0);
        }
        ui.painter()
            .rect(outer, corners, p.panel, line, StrokeKind::Inside);
        let spacing = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
        let ask = Frame::new()
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| self.header(ui))
            .inner;
        let top = ui.available_rect_before_wrap().top();
        ui.painter().hline(outer.x_range(), top + 0.5, line);
        let rect = outer.shrink(1.0).with_min_y(top + 1.0);
        let rect = rect.intersect(ui.clip_rect());
        if rect.is_positive() {
            let mut body = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            body.spacing_mut().item_spacing.y = spacing;
            self.body(&mut body, rect);
        }
        ui.advance_cursor_after_rect(outer);
        ask
    }

    /// Names the editor, says how a study comes from it, and has the pane's buttons.
    fn header(&mut self, ui: &mut Ui) -> Option<Ask> {
        let t = theme_in(ui);
        let mut ask = None;
        ui.spacing_mut().item_spacing.y = 4.0;
        let one_row = ui.available_width() >= ONE_ROW;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if one_row {
                    // (from the left in here too: the keyboard goes in the order they are laid in)
                    let size = vec2(self.buttons_width(ui), ui.spacing().interact_size.y);
                    let from_left = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, from_left, |ui| ask = self.buttons(ui));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(text("Model editor", weight::MEDIUM));
                    let host = RichText::new(self.address.host()).color(t.palette.muted);
                    ui.add(Label::new(host).truncate())
                        .on_hover_text(self.address.as_str());
                });
            });
        });
        let how = "A study made here comes into the builder as its Study ZIP.";
        let how = RichText::new(how).color(t.palette.muted).size(t.text.small);
        ui.add(Label::new(how).wrap());
        if !one_row {
            ui.add_space(2.0);
            ui.horizontal(|ui| ask = self.buttons(ui));
        }
        ask
    }

    /// The names of the pane's buttons, in their order. The tab is always there but for a page of
    /// Studio's own, for the browser does not tell an editor from its own page which says that none
    /// answered.
    fn button_names(&self) -> &'static [&'static str] {
        match self.frame.loads() {
            EditorLoads::OwnOrigin => &[OPEN_ZIP],
            _ => &[OPEN_TAB, OPEN_ZIP],
        }
    }

    /// The width of the pane's buttons in a row, points.
    fn buttons_width(&self, ui: &Ui) -> f32 {
        let names = self.button_names();
        let room = 2.0 * ui.spacing().button_padding.x;
        let width = |name: &&str| {
            let name = WidgetText::from(*name);
            let extend = Some(TextWrapMode::Extend);
            let laid = name.into_galley(ui, extend, f32::INFINITY, egui::TextStyle::Button);
            laid.size().x + room
        };
        let between = ui.spacing().item_spacing.x * (names.len() - 1) as f32;
        names.iter().map(width).sum::<f32>() + between
    }

    /// Opens the editor in a tab, and a ZIP.
    fn buttons(&mut self, ui: &mut Ui) -> Option<Ask> {
        let mut ask = None;
        for &name in self.button_names() {
            let button = ui.button(name);
            if name == OPEN_TAB {
                let button = button.on_hover_text("Where nothing shows here, the tab may say why");
                self.buttons[1] = Some(button.rect);
                if button.clicked() {
                    self.frame.open_in_tab();
                }
            } else {
                let button =
                    button.on_hover_text("Open the Study ZIP that the model editor downloaded");
                self.buttons[0] = Some(button.rect);
                ask = button.clicked().then_some(Ask::TakeIn);
            }
        }
        ask
    }

    /// The frame's place at `rect`, or what there is to say in it.
    fn body(&mut self, ui: &mut Ui, rect: Rect) {
        let now = ui.input(|i| i.time);
        let began = *self.began.get_or_insert_with(|| {
            self.frame.load(css(ui.ctx(), rect));
            now
        });
        match self.frame.loads() {
            EditorLoads::Loaded => {
                // (a dialog or a menu is drawn over it, and takes the keyboard from it)
                if !self.is_laid(ui.ctx()) {
                    // (one that closes by itself draws no pass)
                    let soon = std::time::Duration::from_millis(100);
                    ui.ctx().request_repaint_after(soon);
                } else {
                    let id = egui::Id::unique("model-editor-frame");
                    egui::EmbeddedView::new(id).show_in(ui, rect);
                    self.at = Some(rect);
                }
            }
            EditorLoads::Waiting if now - began < LOAD_LIMIT => {
                let left = LOAD_LIMIT - (now - began);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(left));
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Spinner::new().size(20.0));
                    ui.add_space(8.0);
                    let said = format!("Loading the editor of {}\u{2026}", self.address.host());
                    ui.label(RichText::new(said).color(theme_in(ui).palette.muted));
                });
            }
            EditorLoads::Waiting => {
                self.late = true;
                let address = self.address.as_str();
                let why = format!(
                    "{address} did not load within {LOAD_LIMIT} seconds. Its service may not be \
                     running, or may be slow to answer."
                );
                say(ui, "The model editor did not load", &why);
            }
            EditorLoads::Unsupported => say(
                ui,
                "This browser does not show the model editor here",
                "This page is isolated from other hosts, as a run on all cores needs it, and \
                 this browser shows none of their pages in it. The editor works in a new tab.",
            ),
            EditorLoads::Elsewhere => say(
                ui,
                "The model editor is not shown",
                "It leads on to a page of another host or port, which is not shown here. Open the \
                 editor in a new tab instead.",
            ),
            EditorLoads::OwnOrigin => say(
                ui,
                "The model editor is not shown",
                "Its address leads on to a page of Studio's own host. Give the address of one on \
                 another host or port.",
            ),
            EditorLoads::Failed => say(
                ui,
                "The model editor is not shown",
                "This browser made no frame for the model editor: its console says why. The \
                 editor works in a new tab.",
            ),
        }
    }

    /// What the pane shows, for a page's tests, in the page's CSS pixels.
    fn report(&self, ctx: &Context) -> serde_json::Value {
        let at = |rect: Rect| {
            let [x, y, w, h] = css(ctx, rect);
            [x, y, x + w, y + h]
        };
        let tabs = self.tabs.iter();
        let tabs = tabs.map(|(title, rect)| (title.clone(), serde_json::json!(at(*rect))));
        serde_json::json!({
            "host": self.address.host(),
            "asked": self.began.is_some(),
            "loads": format!("{:?}", self.frame.loads()),
            "late": self.late,
            "at": self.at.map(at),
            "open_zip_at": self.buttons[0].map(at),
            "open_tab_at": self.buttons[1].map(at),
            "tabs": tabs.collect::<serde_json::Map<_, _>>(),
        })
    }
}

/// Says `title` and `why` in the place of the frame.
fn say(ui: &mut Ui, title: &str, why: &str) {
    Frame::new()
        .inner_margin(Margin::symmetric(24, 0))
        .show(ui, |ui| empty_state(ui, icons::GRAPH, title, why));
}

/// Whether a dialog, a menu or the palette is open over the window.
fn covered(ctx: &Context) -> bool {
    egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer().is_some())
}

/// `rect` (points) in the page's CSS pixels, on whole pixels of the screen: left, top, width,
/// height.
fn css(ctx: &Context, rect: Rect) -> [f32; 4] {
    use egui::emath::GuiRounding as _;
    let rect = rect.round_to_pixels(ctx.pixels_per_point()) * ctx.zoom_factor();
    [rect.min.x, rect.min.y, rect.width(), rect.height()]
}

impl StudioApp {
    /// The window of a page that shows the model editor at `address` beside its views, in `frame`.
    pub fn with_editor_pane(
        mut self,
        address: EditorAddress,
        frame: Box<dyn EditorFrame>,
    ) -> StudioApp {
        self.editor_pane = Some(Box::new(EditorPane {
            address,
            frame,
            began: None,
            at: None,
            share: 0.5,
            chosen: false,
            bare: None,
            tabs: Vec::new(),
            late: false,
            buttons: [None; 2],
        }));
        self
    }

    /// Begins a pass of the pane.
    pub(super) fn begin_editor_pane(&mut self) {
        if let Some(pane) = &mut self.editor_pane {
            pane.begin();
        }
    }

    /// Lays the frame where the pane was drawn, or hides it.
    pub(super) fn place_editor_pane(&mut self, ctx: &Context) {
        let Some(pane) = &mut self.editor_pane else {
            return;
        };
        let at = pane.at.map(|rect| css(ctx, rect));
        pane.frame.place(at);
        // (what opened over it in this pass is drawn over it, and hides it from the next on)
        if pane.at.is_some() && covered(ctx) {
            ctx.request_repaint();
        }
    }

    /// What the pane shows, for a page's tests; null: the window has none.
    pub(super) fn editor_report(&self) -> serde_json::Value {
        let pane = self.editor_pane.as_ref();
        pane.map_or(serde_json::Value::Null, |p| p.report(&self.base.ctx))
    }
}
