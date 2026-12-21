//! The whole view in a link (`docs/url.md`): a window opened from one, what it holds taken (its
//! variables, pins, time, camera, geometry, slide, theme and playback), what it holds that
//! Studio does not know said; the window's own link written on each change (the page's address,
//! Copy link) and the session carried to the next store.

use voxstrata_doc::query::{pairs_of, query_of};
use voxstrata_doc::{Document, Note, Source, Theme, nearest_time, resolve_var};
use voxstrata_ui::ThemeKind;
use voxstrata_ui::widgets::ToastKind;

use super::{Studio, StudioApp};
use crate::dataset::Dataset;
use crate::session::fixed_from_the_values;

/// The page a link of the window opens where the window is not a page (natively): Studio on
/// the web.
pub const STUDIO_PAGE: &str = "https://matthiaskoenig.github.io/voxstrata-studio/";

/// The least time between two writes of the address, s: the browser throttles a page which
/// rewrites its address more often, and a link changes as fast as the view only while it moves.
const WRITE_EVERY: f64 = 0.25;

/// The names of a page's own options, which its query holds beside the view's and which are no
/// part of a link: `render=main` (the page draws the panels itself) and `synthetic=<edge>` (the
/// synthetic field's edge, where the link opens no store).
pub const PAGE_OPTIONS: &[&str] = &["render", "synthetic"];

/// What a link opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    /// The store at the address (a result, a mesh result or a geometry), read with the token.
    Store(String),
    /// The server at the address, whose stores and runs the window lists.
    Server(String),
    /// The synthetic field: the link names no store.
    Synthetic,
}

/// A page's link: the view its query holds, what of it Studio does not know, and the page's
/// own options.
#[derive(Debug, Clone)]
pub struct PageLink {
    /// The view.
    pub view: Document,
    /// What the query holds that Studio does not know (said in the window).
    pub notes: Vec<Note>,
    /// The page's own options ([`PAGE_OPTIONS`]), in their order.
    page: Vec<(String, String)>,
}

impl PageLink {
    /// The link of the query `query` (with or without its `?`).
    pub fn read(query: &str) -> PageLink {
        let (page, view): (Vec<_>, Vec<_>) = pairs_of(query)
            .into_iter()
            .partition(|(k, _)| PAGE_OPTIONS.contains(&k.trim()));
        let (view, notes) = Document::from_pairs(view);
        PageLink { view, notes, page }
    }

    /// What the link opens: its store; a server, where its `server` (or a `store` that is the
    /// address of no store, as a server's own is) names one; a geometry alone; else the
    /// synthetic field.
    pub fn opens(&self) -> Opens {
        match (&self.view.source, &self.view.geometry) {
            (Some(Source::Server { url }), _) => Opens::Server(url.clone()),
            (Some(Source::Store { url }), _)
                if url.starts_with("http") && !crate::server_view::is_store_url(url) =>
            {
                Opens::Server(url.clone())
            }
            (Some(Source::Store { url }), _) => Opens::Store(url.clone()),
            (None, Some(geometry)) => Opens::Store(geometry.clone()),
            (None, None) => Opens::Synthetic,
        }
    }

    /// The page's option `name` (none: not given).
    pub fn option(&self, name: &str) -> Option<&str> {
        self.page
            .iter()
            .rev()
            .find(|(k, _)| k.trim() == name)
            .map(|(_, v)| v.as_str())
    }

    /// The page's query of a window's link `query` (its [`StudioApp::address`]): the view's,
    /// then the page's own options (without its `?`).
    pub fn page_query(&self, query: &str) -> String {
        let page = query_of(self.page.iter().map(|(k, v)| (k, v)));
        match (query.is_empty(), page.is_empty()) {
            (_, true) => query.to_owned(),
            (true, false) => page,
            (false, false) => format!("{query}&{page}"),
        }
    }
}

/// What is given the query of the window's link on each change (the page's address).
pub(super) type AddressWriter = Box<dyn FnMut(&str)>;

/// The address the window wrote last: the query of its link, and when.
#[derive(Debug)]
pub(super) struct Address {
    /// The query written (none yet: the page's own).
    written: Option<String>,
    /// When, s of the window's clock.
    at: f64,
}

impl Default for Address {
    fn default() -> Address {
        Address {
            written: None,
            at: f64::NEG_INFINITY,
        }
    }
}

/// `address` as a link names it: a directory on this machine by its absolute path (the link
/// opens from anywhere), a URL as it is.
pub(super) fn address_of(address: &str) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    if !address.is_empty() && !address.starts_with("http://") && !address.starts_with("https://") {
        let path = std::path::Path::new(address);
        return std::path::absolute(path)
            .unwrap_or_else(|_| path.to_owned())
            .display()
            .to_string();
    }
    address.to_owned()
}

/// The theme a choice `theme` shows, the system's `system` where there is none.
fn kind_of(theme: Option<Theme>, system: Option<egui::Theme>) -> ThemeKind {
    match theme {
        Some(Theme::Light) => ThemeKind::GraphiteLight,
        Some(Theme::Dark) => ThemeKind::GraphiteDark,
        Some(Theme::Contrast) => ThemeKind::HighContrast,
        None if system == Some(egui::Theme::Light) => ThemeKind::GraphiteLight,
        None => ThemeKind::GraphiteDark,
    }
}

/// The choice of the theme `kind` shows.
pub(super) fn theme_of(kind: ThemeKind) -> Theme {
    match kind {
        ThemeKind::GraphiteLight => Theme::Light,
        ThemeKind::GraphiteDark => Theme::Dark,
        ThemeKind::HighContrast => Theme::Contrast,
    }
}

/// The link's `text`: its query (what follows `?`, or all of it without one) and the token of
/// its fragment (`#token=...`).
#[cfg(any(test, not(target_arch = "wasm32")))]
fn link_of(text: &str) -> (&str, Option<String>) {
    let (rest, fragment) = text.split_once('#').unwrap_or((text, ""));
    let query = rest.split_once('?').map_or(rest, |(_, q)| q);
    let token = fragment
        .split('&')
        .find_map(|p| p.strip_prefix("token="))
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    (query, token)
}

impl StudioApp {
    /// The window of the link `text` (`?store=...&p1.var=...`, with or without the page before
    /// its `?`; a token in its fragment, `#token=`, else `VOXSTRATA_TOKEN`): its store (a
    /// directory or a URL), a server's stores, or a geometry alone, shown as the link holds it.
    /// What the link holds that Studio does not know is said.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_link(cc: &eframe::CreationContext<'_>, text: &str) -> Result<StudioApp, String> {
        let (query, token) = link_of(text);
        let token = token.or_else(|| std::env::var("VOXSTRATA_TOKEN").ok());
        let link = PageLink::read(query);
        let app = match link.opens() {
            Opens::Store(address) if address.starts_with("http") => StudioApp::new(
                cc,
                pollster::block_on(Dataset::open_url(&address, token.clone(), None))?,
            )?,
            Opens::Store(address) => {
                StudioApp::new(cc, Dataset::open(std::path::Path::new(&address), None)?)?
            }
            Opens::Server(address) => {
                let url = crate::Url::parse(&address).map_err(|e| format!("{address}: {e}"))?;
                StudioApp::server(cc, url, token.clone())?
            }
            Opens::Synthetic => StudioApp::new(cc, Dataset::synthetic(512, 4, 16))?,
        };
        Ok(app.with_view(link.view, link.notes, token))
    }

    /// The window, showing the view of a link `doc` (its store already open), its stores read
    /// with `token`; `notes`, what the link held that Studio does not know, said.
    pub fn with_view(
        mut self,
        doc: Document,
        notes: Vec<Note>,
        token: Option<String>,
    ) -> StudioApp {
        self.link_token = token.clone();
        self.theme_choice = doc.shared.theme;
        let reduced = self.reduced_motion;
        let ctx = self.base.ctx.clone();
        match &mut self.studio {
            Some(s) => {
                for note in notes {
                    s.toasts.add(&ctx, ToastKind::Warning, note.text, 8.0);
                }
                s.take_link(doc, token, !reduced);
            }
            None => {
                for note in notes {
                    self.toasts.add(&ctx, ToastKind::Warning, note.text, 8.0);
                }
            }
        }
        self
    }

    /// The window, where the reader asked the system for reduced motion (`on`): playback never
    /// starts by itself.
    pub fn with_reduced_motion(mut self, on: bool) -> StudioApp {
        self.reduced_motion = on;
        if on && let Some(s) = &mut self.studio {
            s.autoplay_due = false;
        }
        self
    }

    /// The window, whose link (Copy link) opens the page `base` (the web page's own address);
    /// natively [`STUDIO_PAGE`].
    pub fn with_link_base(mut self, base: &str) -> StudioApp {
        self.link_base = base.to_owned();
        self
    }

    /// The window, which gives `write` the query of its link on each change of the view, a few
    /// times a second at most and not while a pointer drags (the page's address).
    pub fn with_address_writer(mut self, write: Box<dyn FnMut(&str)>) -> StudioApp {
        self.on_address = Some(write);
        self
    }

    /// The query of the window's link as last written to its address (empty: none yet).
    pub fn address(&self) -> String {
        self.address.written.clone().unwrap_or_default()
    }

    /// The link of the view now, as Copy link copies it: the page, then the query.
    pub fn link(&self) -> String {
        let query = self.link_document().to_query();
        if query.is_empty() {
            self.link_base.clone()
        } else {
            format!("{}?{query}", self.link_base)
        }
    }

    /// Open `dataset` in place of the store shown, as a server's list does, showing the view of
    /// its link `link` (none: its first variable): the session's choices go to it, the camera
    /// only where the link gives one.
    pub fn open_store(&mut self, dataset: Dataset, link: Option<Document>) {
        self.open_dataset(dataset, None, link);
    }

    /// The points pinned, in their order.
    pub fn pinned(&self) -> Vec<[f64; 3]> {
        self.st().points.pins.iter().map(|p| p.at).collect()
    }

    /// Whether playback plays.
    pub fn playing(&self) -> bool {
        self.st().playback.playing
    }

    /// Play or pause, as the play button does.
    pub fn set_playing(&mut self, on: bool) {
        let s = self.st_mut();
        if s.playback.playing != on {
            let now = s.ctx.input(|i| i.time);
            s.toggle_play(now);
        }
    }

    /// The theme shown.
    pub fn theme(&self) -> ThemeKind {
        self.theme_kind
    }

    /// The document of the window's link: the store's, or the server's whose stores it lists.
    fn link_document(&self) -> Document {
        match &self.studio {
            Some(s) if !self.showing_server => s.link_document(),
            _ => {
                let mut d = Document::new(self.server.as_ref().map(|v| Source::Server {
                    url: v.base().to_string(),
                }));
                d.shared.theme = self.theme_choice;
                d
            }
        }
    }

    /// Show the theme chosen, else the system's.
    pub(super) fn follow_theme(&mut self, ctx: &egui::Context) {
        if let Some(s) = &self.studio {
            self.theme_choice = s.doc.shared.theme;
        }
        let want = kind_of(self.theme_choice, ctx.system_theme());
        if want != self.theme_kind {
            voxstrata_ui::set_theme(ctx, want);
            self.theme_kind = want;
        }
        if let Some(s) = &mut self.studio {
            s.theme_kind = want;
        }
    }

    /// Write the window's link to its address where it changed: not while the link's own work
    /// is under way (its points located, its geometry and slide opened), nor while a pointer
    /// drags, nor more often than [`WRITE_EVERY`].
    pub(super) fn follow_address(&mut self, ctx: &egui::Context) {
        if self.opening.is_some() || self.studio.as_ref().is_some_and(Studio::link_pending) {
            return;
        }
        let query = self.link_document().to_query();
        if self.address.written.as_deref() == Some(query.as_str()) {
            return;
        }
        if ctx.input(|i| i.pointer.any_down()) {
            // the release is a frame of its own
            return;
        }
        let now = ctx.input(|i| i.time);
        let wait = WRITE_EVERY - (now - self.address.at);
        if wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        if let Some(write) = &mut self.on_address {
            write(&query);
        }
        self.address = Address {
            written: Some(query),
            at: now,
        };
    }

    /// Copy the window's link, and say so.
    pub(super) fn copy_link(&mut self, ctx: &egui::Context) {
        ctx.copy_text(self.link());
        let said = "The link of this view is copied.".to_owned();
        match &mut self.studio {
            Some(s) => s.toasts.add(ctx, ToastKind::Success, said, 3.0),
            None => self.toasts.add(ctx, ToastKind::Success, said, 3.0),
        }
    }
}

impl Studio {
    /// Show the view of a link `link` (the store open), its geometry and slide read with
    /// `token`; playback starts by itself where it asks and `autoplay` allows. A panel of a
    /// variable the store has not is left out, and said.
    pub(super) fn take_link(&mut self, link: Document, token: Option<String>, autoplay: bool) {
        let ctx = self.ctx.clone();
        let images = self.dataset.fields.clone();
        let mut doc = link;
        if !images.is_empty() {
            for (i, panel) in doc.panels.iter().enumerate() {
                if resolve_var(&panel.variable, &images).is_none() {
                    self.toasts.add(
                        &ctx,
                        ToastKind::Warning,
                        format!(
                            "The link's p{}.var={} is not a variable of this store, so its \
                             panel is left out.",
                            i + 1,
                            panel.variable
                        ),
                        8.0,
                    );
                }
            }
            doc.resolve_vars(&images);
        } else {
            // a geometry of no rasters: its one panel, of no variable
            doc.panels.truncate(1);
            for panel in &mut doc.panels {
                panel.variable = self.dataset.field.clone();
            }
        }
        for panel in &mut doc.panels {
            if panel.variable.is_empty() {
                panel.variable = self.dataset.field.clone();
            }
        }
        let shared = std::mem::take(&mut doc.shared);
        self.doc.panels = doc.panels;
        let pins = shared.pins.clone();
        let time = shared.time;
        let camera = shared.camera;
        self.doc.shared = voxstrata_doc::Shared {
            // the window's own: its pins, its time, its cameras
            pins: Vec::new(),
            time: None,
            camera: None,
            ..shared
        };
        self.alone_in_3d();
        if let Some(t) = time
            && let Some(index) = nearest_time(&self.times, t)
        {
            self.time = index;
            self.rest = index;
        }
        self.reset_textures();
        self.views.clear();
        self.fit_views();
        if let Some(camera) = camera {
            self.doc.shared.camera = Some(camera);
            for view in &mut self.views {
                view.restore(camera);
            }
        }
        if !pins.is_empty() {
            self.pin_link_points(&pins);
        }
        // (a geometry shown alone is the store: the same not added over itself)
        let own = self.dataset.address.clone();
        if let Some(geometry) = doc.geometry.filter(|g| Some(address_of(g)) != own) {
            self.add_geometry(&geometry, token.clone());
        }
        if let Some(slide) = doc.slide {
            self.add_slide(&slide, token);
        }
        self.autoplay_due = autoplay && self.doc.shared.autoplay;
    }

    /// The document of the view's link: the window's document, its store, the points pinned,
    /// the time shown (that at which playback last rested, while it plays).
    pub(super) fn link_document(&self) -> Document {
        let mut d = self.doc.clone();
        d.source = self
            .dataset
            .address
            .clone()
            .map(|url| Source::Store { url });
        // a 3D geometry alone is shown in 3D, whole, without a link saying so
        if self.alone_3d() {
            for panel in &mut d.panels {
                if panel.settings.view == voxstrata_doc::ViewKind::ThreeD {
                    panel.settings.view = Default::default();
                }
            }
            if !d.shared.clip {
                d.shared.clip = voxstrata_doc::Shared::default().clip;
            }
        }
        // one panel of the store's first variable is what a link without one shows
        if let [panel] = d.panels.as_mut_slice()
            && self.dataset.fields.first().map(|f| &f.name) == Some(&panel.variable)
        {
            panel.variable.clear();
        }
        let index = if self.playback.playing {
            self.rest
        } else {
            self.time
        };
        d.shared.time = (index > 0)
            .then(|| self.times.get(index).copied())
            .flatten();
        let dim = if self.store_3d() { 3 } else { 2 };
        d.shared.pins = self
            .points
            .pins
            .iter()
            .map(|p| p.at[..dim].to_vec())
            .collect();
        d
    }

    /// Whether the work of a link is under way: its points located, its geometry and slide
    /// opened, its fixed ranges waiting for the store's values.
    fn link_pending(&self) -> bool {
        self.points.link.in_flight() > 0
            || self.geometry_adding > 0
            || self.slide_adding > 0
            || self
                .doc
                .panels
                .iter()
                .any(|p| fixed_from_the_values(&p.settings.range))
    }

    /// A frame of the link's and the session's work: playback started where the link asks
    /// once two times exist; a fixed range of the session set from the store's values once
    /// they are known; the time at rest kept.
    pub(super) fn follow_link(&mut self, ctx: &egui::Context) {
        if self.autoplay_due && self.times_written() >= 2 {
            self.autoplay_due = false;
            self.doc.shared.loop_ = true;
            if !self.playback.playing {
                self.toggle_play(ctx.input(|i| i.time));
            }
        }
        for i in 0..self.doc.panels.len() {
            if fixed_from_the_values(&self.doc.panels[i].settings.range)
                && let Some((_, [lo, hi])) = self.presenter.values_of(&self.doc, i)
            {
                self.doc.panels[i].settings.range = voxstrata_doc::RangeMode::Fixed { lo, hi };
            }
        }
        if !self.playback.playing {
            self.rest = self.time;
        }
    }

    /// The output times written so far (of a run still going: not every time it will have).
    fn times_written(&self) -> usize {
        match &self.dataset.store {
            Some(store) => (store.written() as usize).min(self.times.len()),
            None => self.times.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_its_query_and_its_fragments_token() {
        assert_eq!(
            link_of("https://h/studio/?store=x&time=2#token=abc"),
            ("store=x&time=2", Some("abc".to_owned()))
        );
        assert_eq!(link_of("?store=x"), ("store=x", None));
        assert_eq!(link_of("store=x"), ("store=x", None));
        assert_eq!(link_of("store=x#token="), ("store=x", None));
    }

    #[test]
    fn a_pages_options_are_kept_beside_the_view() {
        let link = PageLink::read("?store=http://h/s.zarr&render=main&time=2&synthetic=64");
        assert!(link.notes.is_empty(), "{:?}", link.notes);
        assert_eq!(link.option("render"), Some("main"));
        assert_eq!(link.option("synthetic"), Some("64"));
        assert_eq!(link.opens(), Opens::Store("http://h/s.zarr".to_owned()));
        assert_eq!(
            link.page_query("store=http://h/s.zarr&time=2"),
            "store=http://h/s.zarr&time=2&render=main&synthetic=64"
        );
        assert_eq!(link.page_query(""), "render=main&synthetic=64");
        assert_eq!(PageLink::read("").page_query("time=1"), "time=1");
    }

    #[test]
    fn a_link_opens_its_store_its_server_its_geometry_or_the_synthetic_field() {
        let opens = |q: &str| PageLink::read(q).opens();
        assert_eq!(
            opens("store=/d/a.zarr"),
            Opens::Store("/d/a.zarr".to_owned())
        );
        assert_eq!(
            opens("store=http://h:1/"),
            Opens::Server("http://h:1/".to_owned())
        );
        assert_eq!(
            opens("server=http://h:1/"),
            Opens::Server("http://h:1/".to_owned())
        );
        assert_eq!(
            opens("geometry=http://h/g.zarr"),
            Opens::Store("http://h/g.zarr".to_owned())
        );
        assert_eq!(opens("theme=light"), Opens::Synthetic);
    }

    #[test]
    fn the_theme_is_the_choice_else_the_systems() {
        assert_eq!(kind_of(None, None), ThemeKind::GraphiteDark);
        assert_eq!(
            kind_of(None, Some(egui::Theme::Light)),
            ThemeKind::GraphiteLight
        );
        assert_eq!(
            kind_of(Some(Theme::Dark), Some(egui::Theme::Light)),
            ThemeKind::GraphiteDark
        );
        assert_eq!(
            kind_of(Some(Theme::Contrast), None),
            ThemeKind::HighContrast
        );
        for kind in ThemeKind::ALL {
            assert_eq!(kind_of(Some(theme_of(kind)), None), kind);
        }
    }
}
