//! The whole view in a link (`docs/url.md`): a window opened from one, what it holds taken (its
//! variables, pins, time, camera, geometry, slide, theme and playback), what it holds that
//! Studio does not know said; the window's own link written on each change (the page's address,
//! Copy link) and the session carried to the next store.

use std::collections::BTreeMap;

use voxstrata_compute::serve::{Url, is_loopback};
use voxstrata_data::Credential;
use voxstrata_doc::query::{Given, MAX_PANELS, NAMES, PANEL_NAMES, is_name, pairs_of, query_of};
use voxstrata_doc::{
    BrowserRun, Document, Note, Source, Theme, ViewKind, nearest_time, resolve_var,
};
use voxstrata_ui::ThemeKind;
use voxstrata_ui::widgets::ToastKind;

use super::{Studio, StudioApp};
use crate::dataset::Dataset;

/// The page a link of the window opens where the window is not a page (natively): Studio on
/// the web. A link of a store in a directory of this machine has no page: it is its query alone
/// (`?store=/…`), which `voxstrata-studio '<link>'` opens.
pub const STUDIO_PAGE: &str = "https://matthiaskoenig.github.io/voxstrata-studio/";

/// The least time between two writes of the address, s: the browser throttles a page which
/// rewrites its address more often, and a link changes as fast as the view only while it moves.
const WRITE_EVERY: f64 = 0.25;

/// The names of a page's own options, which its query holds beside the view's and which are no
/// part of a link: `render=main` (the page draws the panels itself) and `synthetic=<edge>` (the
/// synthetic field's edge, where the link opens no store).
pub const PAGE_OPTIONS: &[&str] = &["render", "synthetic"];

/// The options of Studio's own page alone, which an element does not take: `coi=0` (a run in
/// the browser without cross-origin isolation, on one core) and `editor=<url>` (the model editor
/// beside the views: the author of another page cannot place one there).
pub const PAGE_ONLY_OPTIONS: &[&str] = &["coi", "editor"];

/// Whether `name` is an option of a page ([`PAGE_OPTIONS`], [`PAGE_ONLY_OPTIONS`]).
fn is_page_option(name: &str) -> bool {
    let name = name.trim();
    PAGE_OPTIONS.contains(&name) || PAGE_ONLY_OPTIONS.contains(&name)
}

/// The attributes of a `<voxstrata-studio>` element that are Studio's: the link's names (the
/// panels' of `p1.` to `p16.`), the page's options, and `token`, which is said and left out
/// (it belongs in the element's property). The element follows a change of these alone; the
/// page's own attributes (`class`, `style`, `hidden`, `data-*`, ...) leave its view as it is.
pub fn element_attributes() -> Vec<String> {
    let panels =
        (1..=MAX_PANELS).flat_map(|n| PANEL_NAMES.iter().map(move |own| format!("p{n}.{own}")));
    NAMES
        .iter()
        .chain(voxstrata_doc::hcc::NAMES)
        .chain(voxstrata_doc::lobule::NAMES)
        .chain(PAGE_OPTIONS)
        .chain(&["token"])
        .map(|name| (*name).to_owned())
        .chain(panels)
        .collect()
}

/// What of the link `d` names a directory of this machine (`store`, `geometry`, `slide`), or a file
/// of it (`study`).
fn local_parts(d: &Document) -> Vec<&'static str> {
    let store = match &d.source {
        Some(Source::Store { url, .. }) => Some(url),
        _ => None,
    };
    [
        ("store", store),
        ("geometry", d.geometry.as_ref()),
        ("slide", d.slide.as_ref()),
        ("study", d.builder.as_ref()),
    ]
    .into_iter()
    .filter(|(_, a)| a.is_some_and(|a| !is_http(a)))
    .map(|(part, _)| part)
    .collect()
}

/// What Copy link says of a link of which `parts` ([`local_parts`]) are on this machine.
fn copied_said(parts: &[&str]) -> String {
    let its: Vec<String> = parts.iter().map(|p| format!("its {p}")).collect();
    let (named, is) = match its.as_slice() {
        [] => return "The link of this view is copied.".to_owned(),
        [_] if parts == ["study"] => ("its study".to_owned(), "is a file"),
        [one] => (one.clone(), "is a directory"),
        [rest @ .., last] => {
            let are = match parts.contains(&"study") {
                true => "are",
                false => "are directories",
            };
            (format!("{} and {last}", rest.join(", ")), are)
        }
    };
    let mut named = named;
    named.replace_range(..1, "I");
    format!(
        "The link of this view is copied. {named} {is} on this machine, so no web page can open \
         it: paste it in quotes after voxstrata-studio in a terminal on this machine."
    )
}

/// What a link opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    /// The store at the address (a result, a mesh result or a geometry), read with the token.
    Store(String),
    /// The store at the first address, opened from the list of the server at the second: the
    /// server's list shows (it asks for its token where the tab has none), then the store.
    StoreOfServer(String, String),
    /// The server at the address, whose stores and runs the window lists.
    Server(String),
    /// A run in the browser of the scene named (`scene=`): the link names no store.
    Run(String),
    /// The synthetic field, where the link asks for it (`synthetic=<edge>`).
    Synthetic,
    /// Nothing: the link names no store, no server and no run (the form to open one).
    Nothing,
}

/// A link: the view its query holds (read over the defaults of the store it opens once that is
/// open), what of it Studio does not know, and the page's own options.
#[derive(Debug, Clone)]
pub struct PageLink {
    /// The view, over the defaults of no kind of store: what it opens, its theme.
    pub view: Document,
    /// What the query holds that Studio does not know (said in the window).
    pub notes: Vec<Note>,
    /// The view's names and values, in their order.
    pairs: Vec<(String, String)>,
    /// The page's own options ([`PAGE_OPTIONS`]), in their order.
    page: Vec<(String, String)>,
    /// Who gave it: a link, or an element's attributes.
    given: Given,
}

impl PageLink {
    /// The link of the query `query` (with or without its `?`).
    pub fn read(query: &str) -> PageLink {
        PageLink::of_pairs(pairs_of(query), Given::Link)
    }

    /// The link of the attributes `attributes` (names and values, in their order) of a
    /// `<voxstrata-studio>` element: read as a link's query is, what it holds that Studio does
    /// not know said of the element.
    pub fn of_element(attributes: impl IntoIterator<Item = (String, String)>) -> PageLink {
        PageLink::of_pairs(attributes.into_iter().collect(), Given::Element)
    }

    /// The link of an element started anew (moved back into its page, shown again from the
    /// browser's back/forward cache): the view it showed last, `view` (its last `change`'s
    /// query, of Studio's names alone), and the page's options of its attributes `attributes`.
    pub fn resumed(view: &str, attributes: impl IntoIterator<Item = (String, String)>) -> PageLink {
        let options = attributes
            .into_iter()
            .filter(|(k, _)| PAGE_OPTIONS.contains(&k.trim()));
        PageLink::of_pairs(
            pairs_of(view).into_iter().chain(options).collect(),
            Given::Element,
        )
    }

    fn of_pairs(pairs: Vec<(String, String)>, given: Given) -> PageLink {
        let (page, pairs): (Vec<_>, Vec<_>) =
            pairs.into_iter().partition(|(k, _)| is_page_option(k));
        let (view, notes) = Document::from_pairs_given(
            &Document::new(None),
            pairs.iter().map(|(k, v)| (k, v)),
            given,
        );
        PageLink {
            view,
            notes,
            pairs,
            page,
            given,
        }
    }

    /// What the link opens: its store (and the server it came from); a server, where its
    /// `server` (or a `store` that is the address of no store, as a server's own is) names one;
    /// a geometry alone; the synthetic field, where the page's options ask for it; else nothing.
    pub fn opens(&self) -> Opens {
        match (&self.view.source, &self.view.geometry) {
            (Some(Source::Server { url }), _) => Opens::Server(url.clone()),
            (Some(Source::Store { url, .. }), _)
                if url.starts_with("http") && !crate::server_view::is_store_url(url) =>
            {
                Opens::Server(url.clone())
            }
            (
                Some(Source::Store {
                    url,
                    server: Some(server),
                }),
                _,
            ) => Opens::StoreOfServer(url.clone(), server.clone()),
            (Some(Source::Store { url, .. }), _) => Opens::Store(url.clone()),
            (None, Some(geometry)) => Opens::Store(geometry.clone()),
            (None, None) => match &self.view.run.scene {
                Some(scene) => Opens::Run(scene.clone()),
                None if self.option("synthetic").is_some() => Opens::Synthetic,
                None => Opens::Nothing,
            },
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

    /// The address of the model editor that the page at `page` is to show beside its views (its
    /// option `editor`), or why it does not show that one; none: none is given. The option of one
    /// that is refused is dropped, for the page's address is written again with what is kept.
    pub fn take_editor(&mut self, page: &str) -> Option<Result<EditorAddress, String>> {
        let given = self.option("editor")?.trim();
        if given.is_empty() {
            return None;
        }
        let read = EditorAddress::read(given, page);
        if read.is_err() {
            self.page.retain(|(name, _)| name.trim() != "editor");
        }
        Some(read)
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

    /// The view over the defaults `base` of the kind of store it opens.
    fn over(&self, base: &Document) -> Document {
        Document::from_pairs_over(base, self.pairs.iter().map(|(k, v)| (k, v))).0
    }

    /// The variables the link names, by the number of their panel as it writes it.
    fn variables(&self) -> BTreeMap<usize, String> {
        let mut out = BTreeMap::new();
        for (name, value) in &self.pairs {
            let numbered = name
                .trim()
                .strip_prefix('p')
                .and_then(|rest| rest.strip_suffix(".var"))
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| (1..=MAX_PANELS).contains(n));
            if let Some(n) = numbered {
                out.insert(n, value.clone());
            }
        }
        out
    }
}

/// The address of a model editor that a page may show beside its views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorAddress(Url);

impl EditorAddress {
    /// The address `given`, where the page at `page` may show it; else why not, in a sentence that
    /// does not repeat it (it may hold a password).
    fn read(given: &str, page: &str) -> Result<EditorAddress, String> {
        let why = |why: &str| Err(format!("The model editor of the link is left out: {why}"));
        let url = Url::parse(given)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"));
        let Some(url) = url else {
            return why("its address has to be a whole one, with http:// or https://.");
        };
        if !url.username().is_empty() || url.password().is_some() {
            return why("its address holds a user name or a password. Give it without them.");
        }
        let page = Url::parse(page).ok();
        // (a frame of Studio's own origin could take off its sandbox)
        if page.as_ref().is_none_or(|p| p.origin() == url.origin()) {
            return why("its address is on Studio's own host. Give one on another host or port.");
        }
        let secure = page.is_some_and(|p| p.scheme() == "https");
        if secure && url.scheme() == "http" && !is_loopback(&url) {
            return why(
                "this page is read over https, and shows an editor read over http only from this \
                 machine (localhost). Give an https address.",
            );
        }
        Ok(EditorAddress(url))
    }

    /// The address.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The Content-Security-Policy by which a page lets its frames show pages of this address's
    /// origin alone, also where the address leads on by a redirect; none: such a policy cannot name
    /// the host. By its grammar (`host-part`) that is labels of letters, digits and `-` between
    /// single dots, with or without one more dot at the end: no IPv6 address, and no `my_host`.
    pub fn frame_policy(&self) -> Option<String> {
        let host = self.0.host_str()?;
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let mut labels = host.strip_suffix('.').unwrap_or(host).split('.');
        let named = labels.all(|label| !label.is_empty() && label.chars().all(plain));
        named.then(|| format!("frame-src {}", self.0.origin().ascii_serialization()))
    }

    /// Its host, with the port where it names one.
    pub fn host(&self) -> String {
        let host = self.0.host_str().unwrap_or_default();
        match self.0.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        }
    }
}

/// Whether the text `text` given to `voxstrata-studio` is a link of Studio, not the address of a
/// store or a server: its query (`?…`), Studio's page, or any page's URL whose query is of
/// Studio's names alone (a page served elsewhere, a page's address without its last `/`). A
/// store's address keeps its own query (a presigned URL's), whatever its names.
pub fn is_link(text: &str) -> bool {
    if text.starts_with('?') || text.starts_with(STUDIO_PAGE) {
        return true;
    }
    if !is_http(text) {
        return false;
    }
    let text = text.split('#').next().unwrap_or(text);
    let Some((path, query)) = text.split_once('?') else {
        return false;
    };
    if crate::server_view::is_store_url(path) {
        return false;
    }
    let pairs = pairs_of(query);
    !pairs.is_empty() && pairs.iter().all(|(k, _)| is_name(k) || is_page_option(k))
}

/// What is given the query of the window's link on each change (the page's address).
pub(super) type AddressWriter = Box<dyn FnMut(&str)>;

/// What is given a token the reader typed and a server took, to keep for the tab: the token
/// with the server it is for.
pub(super) type TokenKeeper = Box<dyn FnMut(&Credential)>;

/// The token `token` given with the link `link` (in its fragment, the element's property, the
/// environment), as that of the server it is for: the link's server, else that of its store. A
/// geometry, a slide or anything else the link names on another host is not that server, and
/// is read without it.
pub fn credential_of_link(link: &PageLink, token: &str) -> Option<Credential> {
    match link.opens() {
        Opens::StoreOfServer(_, address) | Opens::Server(address) | Opens::Store(address) => {
            crate::server_view::credential_of(&address, token)
        }
        Opens::Run(_) | Opens::Synthetic | Opens::Nothing => None,
    }
}

/// The attributes of a `<voxstrata-studio>` element which can name the server its token is for
/// ([`token_server_of_element`]): `element.js` hears each change of these as it is made.
pub const TOKEN_ATTRIBUTES: [&str; 3] = ["store", "server", "geometry"];

/// The server a token is for which a page sets on its `<voxstrata-studio>` element, by the
/// element's attributes `attributes` of one moment and the address `base` its page resolved
/// addresses against at that moment (`document.baseURI`): the server they name, else that of
/// their store; an address relative to the page is the page's own. None where they name
/// neither at an `http` address. The moment is the page's ([`token_server_first_named`]): what
/// the element shows later (a store its reader typed, the view it starts anew with) is not
/// asked.
pub fn token_server_of_element(
    attributes: impl IntoIterator<Item = (String, String)>,
    base: Option<&str>,
) -> Option<String> {
    let attributes = attributes.into_iter().map(|(name, value)| {
        let whole = base
            .filter(|_| TOKEN_ATTRIBUTES.contains(&name.trim()))
            .and_then(|base| crate::server_view::whole_address(&value, base));
        (name, whole.unwrap_or(value))
    });
    let server = match PageLink::of_element(attributes).opens() {
        Opens::StoreOfServer(_, address) | Opens::Server(address) | Opens::Store(address) => {
            crate::server_view::server_of(&address)
        }
        Opens::Run(_) | Opens::Synthetic | Opens::Nothing => None,
    }?;
    matches!(server.scheme(), "http" | "https").then(|| server.to_string())
}

/// The server the token of a `<voxstrata-studio>` element is bound to: that of the first of
/// `moments` whose attributes name one ([`token_server_of_element`]). The moments are, in
/// their order, the one at which the page set the token and, while it is bound to none, each
/// change of [`TOKEN_ATTRIBUTES`] after it; each is the element's attributes and its page's
/// base address as they were then. Nothing later than the first moment which names a server
/// is asked: not a store the page sets next, not the attributes as the element starts.
pub fn token_server_first_named(
    moments: impl IntoIterator<Item = (Vec<(String, String)>, Option<String>)>,
) -> Option<String> {
    moments
        .into_iter()
        .find_map(|(attributes, base)| token_server_of_element(attributes, base.as_deref()))
}

/// The token `token` of an element as that of the server `token_for` it was bound to
/// ([`token_server_first_named`], or the server which took a token its reader typed). A token
/// bound to no server opens nothing and is sent nowhere: there is no other way from an
/// element's token to a request, whatever the element shows.
pub fn credential_of_element(token: Option<&str>, token_for: Option<&str>) -> Option<Credential> {
    Credential::new(token_for?, token?)
}

/// The store of a link to open from the server's list, and the link.
#[derive(Debug)]
pub(super) struct LinkStore {
    /// Its address.
    store: String,
    /// The link, whose view it shows.
    pub(super) link: PageLink,
    /// The server's answer it was last asked for after ([`ServerView::answers`]); none: not
    /// yet.
    ///
    /// [`ServerView::answers`]: crate::server_view::ServerView::answers
    tried: Option<u64>,
}

impl LinkStore {
    /// The store `store` of the link `link`, to open once its server answers.
    pub(super) fn new(store: String, link: PageLink) -> LinkStore {
        LinkStore {
            store,
            link,
            tried: None,
        }
    }

    /// The store `store`, being opened already, which shows the view of `link`.
    pub(super) fn asked(store: String, link: PageLink) -> LinkStore {
        LinkStore {
            store,
            link,
            tried: Some(0),
        }
    }
}

/// `value` as a link's query holds it.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn escaped(value: &str) -> String {
    let pair = query_of([(&"v".to_owned(), &value.to_owned())]);
    pair.strip_prefix("v=").unwrap_or(&pair).to_owned()
}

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
    if !address.is_empty() && !is_http(address) {
        let path = std::path::Path::new(address);
        return std::path::absolute(path)
            .unwrap_or_else(|_| path.to_owned())
            .display()
            .to_string();
    }
    address.to_owned()
}

/// Whether `address` is a URL (not a directory of this machine).
fn is_http(address: &str) -> bool {
    address.starts_with("http://") || address.starts_with("https://")
}

/// Whether `address` is of a folder chosen in the browser, which no link can name: it lasts as
/// long as its page.
pub(super) fn is_folder(address: &str) -> bool {
    address.starts_with("folder:")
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
pub(super) fn link_of(text: &str) -> (&str, Option<String>) {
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
        let token = token.and_then(|t| credential_of_link(&link, &t));
        let server = |address: &str| -> Result<StudioApp, String> {
            let url = crate::Url::parse(address).map_err(|e| format!("{address}: {e}"))?;
            StudioApp::server(cc, url, token.clone())
        };
        let app = match link.opens() {
            Opens::Store(address) if is_http(&address) => StudioApp::new(
                cc,
                pollster::block_on(Dataset::open_current(&address, token.clone(), None))?,
            )?,
            Opens::Store(address) => {
                StudioApp::new(cc, Dataset::open(std::path::Path::new(&address), None)?)?
            }
            // the server's list, then the store from it (with the view)
            Opens::StoreOfServer(_, address) | Opens::Server(address) => server(&address)?,
            Opens::Synthetic => {
                let edge = link.option("synthetic").and_then(|e| e.parse().ok());
                StudioApp::new(cc, Dataset::synthetic(edge.unwrap_or(512), 4, 16))?
            }
            Opens::Nothing => StudioApp::start(cc, None)?,
            Opens::Run(scene) => {
                return Err(format!(
                    "scene={scene} runs a demo (the lobule's, or the HCC tumour's) in \
                     Studio's page in a browser; this window opens stores and servers"
                ));
            }
        };
        Ok(app.with_view(link, token))
    }

    /// The window, showing the view of a link `link`, its stores read with `token`; what the
    /// link held that Studio does not know said. Where the window shows a server's list (the
    /// link's store is of that server, or could not be opened by itself), the link's store is
    /// opened from it; where that fails for want of a token, again once the server took one.
    pub fn with_view(mut self, link: PageLink, token: Option<Credential>) -> StudioApp {
        self.show_view(link, token);
        self
    }

    /// Keep `credential`: what is read from its server from now on is read with it.
    pub(super) fn keep_credential(&mut self, credential: Credential) {
        if let Some(s) = &mut self.studio {
            s.keys.keep(credential.clone());
        }
        self.keys.keep(credential);
    }

    /// The token to read `address` with: the one the server shown took, where the address is
    /// that server's, else the one given for the address' own server; none for any other.
    pub(super) fn credential_for(&self, address: &str) -> Option<Credential> {
        self.server
            .as_ref()
            .and_then(|v| v.credential())
            .filter(|c| c.covers(address))
            .or_else(|| self.keys.for_address(address))
    }

    /// Show the view of `link`, as [`StudioApp::with_view`] does.
    pub(super) fn show_view(&mut self, link: PageLink, token: Option<Credential>) {
        if let Some(token) = token {
            self.keep_credential(token);
        }
        self.theme_choice = link.view.shared.theme;
        if let Some(builder) = &link.view.builder {
            self.take_builder(builder, link.given.of());
            if link.view.run.scene.is_some() && self.run.is_none() {
                let of = link.given.of();
                let said = format!("{of} scene is left out: its builder names the study.");
                self.note(&self.base.ctx.clone(), ToastKind::Warning, said);
            }
        } else if self.run.is_none() && link.view.run.scene.is_some() {
            let alone = match link.opens() {
                Opens::Store(_) if link.view.source.is_none() => Some("geometry"),
                Opens::Store(_) | Opens::StoreOfServer(..) => Some("store"),
                Opens::Server(_) => Some("server"),
                Opens::Run(_) | Opens::Synthetic | Opens::Nothing => None,
            };
            let has_demos = self
                .running
                .page
                .as_ref()
                .is_some_and(|p| p.demos().is_some());
            match alone {
                Some(alone) if has_demos => {
                    let of = link.given.of();
                    let said = format!("{of} scene is left out: its {alone} opens alone.");
                    self.note(&self.base.ctx.clone(), ToastKind::Warning, said);
                }
                Some(_) => {}
                None => self.take_demo(&link.view.run, link.given.of()),
            }
        }
        let reduced = self.reduced_motion;
        let ctx = self.base.ctx.clone();
        for note in &link.notes {
            self.note(&ctx, ToastKind::Warning, note.text.clone());
        }
        // a run's page: its inputs (the element's attributes) are the next run's
        if let Some(run) = &mut self.run {
            run.panel.take_inputs(&link);
        }
        match &mut self.studio {
            Some(s) => s.take_link(&link, !reduced),
            None => {
                let store = match link.opens() {
                    Opens::StoreOfServer(store, _) | Opens::Store(store)
                        if self.server.is_some() =>
                    {
                        Some(store)
                    }
                    _ => None,
                };
                if let Some(run) = &mut self.run {
                    // the view of the run's store, once it opens
                    run.keep_link(link);
                } else if let Some(store) = store {
                    // opened once the server answered (with the token typed, where it asks)
                    self.link_store = Some(LinkStore::new(store, link));
                } else if self.server.is_none() {
                    // its store did not open: its view is that of the next
                    self.link_store = Some(LinkStore::asked(String::new(), link));
                }
            }
        }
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

    /// The window, which says `why` as it opens: something its page was asked for is left out.
    pub fn with_warning(mut self, why: String) -> StudioApp {
        self.note(&self.base.ctx.clone(), ToastKind::Warning, why);
        self
    }

    /// The window, which gives `write` the query of its link on each change of the view, a few
    /// times a second at most and not while a pointer drags (the page's address).
    pub fn with_address_writer(mut self, write: Box<dyn FnMut(&str)>) -> StudioApp {
        self.on_address = Some(write);
        self
    }

    /// The window, which gives `keep` a token the reader typed once its server took it (the
    /// page keeps it for the tab, never in its address), so that a reload reads with it.
    pub fn with_token_keeper(mut self, keep: Box<dyn FnMut(&Credential)>) -> StudioApp {
        self.on_token = Some(keep);
        self
    }

    /// The query of the window's link as last written to its address (empty: none yet).
    pub fn address(&self) -> String {
        self.address.written.clone().unwrap_or_default()
    }

    /// The link of the view now, as Copy link copies it: the page, then the query; of a store
    /// (or a geometry or slide) in a directory of this machine, its query alone, which
    /// `voxstrata-studio '<link>'` opens (no page reads a directory of this machine).
    pub fn link(&self) -> String {
        let query = self.link_query();
        if self.link_is_local() {
            format!("?{query}")
        } else if query.is_empty() {
            self.link_base.clone()
        } else {
            format!("{}?{query}", self.link_base)
        }
    }

    /// Whether the window's link names a directory of this machine.
    fn link_is_local(&self) -> bool {
        !local_parts(&self.link_document()).is_empty()
    }

    /// Open `dataset` in place of the store shown, as a server's list does, showing the view of
    /// its link `link` (none: its first variable): the session's choices go to it, the camera
    /// only where the link gives one.
    pub fn open_store(&mut self, dataset: Dataset, link: Option<PageLink>) {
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

    /// The bytes of the atlas's budget on the window's device (none where a worker draws).
    pub fn atlas_budget(&self) -> Option<u64> {
        self.st().stage.atlas_budget()
    }

    /// The bricks the atlas holds.
    pub fn atlas_slots(&self) -> u32 {
        self.st().stage.atlas_slots()
    }

    /// The document of the window's link: the store's; the link's whose store waits for its
    /// server; or the server's whose stores it lists.
    pub(super) fn link_document(&self) -> Document {
        let mut d = self.view_document();
        d.builder = self.builder_link();
        // (a store's link opens the store alone)
        let page = self.running.page.as_ref();
        if self.run.is_none() && page.is_some_and(|page| page.demos().is_some()) {
            match self.demo_run() {
                Some(run) if d.source.is_none() => d.run = run,
                _ => d.run = BrowserRun::default(),
            }
        }
        d
    }

    /// The view of the link of a page that opened no store, for the first there is.
    pub(super) fn link_view(&mut self) -> Option<PageLink> {
        let is_view = |waiting: &mut LinkStore| waiting.store.is_empty();
        self.link_store.take_if(is_view).map(|waiting| waiting.link)
    }

    /// The page's link is not that of the study any more: neither is its view.
    pub(super) fn forget_link_view(&mut self) {
        self.link_view();
    }

    /// The same without the study.
    pub(super) fn view_document(&self) -> Document {
        match &self.studio {
            Some(s) if !self.showing_server => s.link_document(),
            None if let Some(waiting) = &self.link_store => {
                let mut d = waiting.link.view.clone();
                d.shared.theme = self.theme_choice;
                d
            }
            None if let Some(run) = &self.run => {
                let mut d = run.document();
                d.shared.theme = self.theme_choice;
                d
            }
            _ => {
                let mut d = Document::new(self.server.as_ref().map(|v| Source::Server {
                    url: v.base().to_string(),
                }));
                d.shared.theme = self.theme_choice;
                d
            }
        }
    }

    /// The document of the view told to an element: its link's, each panel naming its variable
    /// (a link leaves out the first variable of a store of one panel).
    fn told_document(&self) -> Document {
        let mut d = self.link_document();
        if let Some(s) = self.studio.as_ref().filter(|_| !self.showing_server) {
            for (panel, shown) in d.panels.iter_mut().zip(&s.doc.panels) {
                if panel.variable.is_empty() {
                    panel.variable = shown.variable.clone();
                }
            }
        }
        d
    }

    /// The query of the window's link, its defaults those of the kind of store it shows.
    pub(super) fn link_query(&self) -> String {
        let base = match &self.studio {
            Some(s) if !self.showing_server => s.link_defaults(),
            _ => Document::new(None),
        };
        self.link_document().to_query_over(&base)
    }

    /// Show the theme chosen, else the system's.
    pub(super) fn follow_theme(&mut self, ctx: &egui::Context) {
        if let Some(s) = &self.studio {
            self.theme_choice = s.doc.shared.theme;
        }
        let want = kind_of(self.theme_choice, self.page_theme.or(ctx.system_theme()));
        if want != self.theme_kind {
            voxstrata_ui::set_theme(ctx, want);
            self.theme_kind = want;
        }
        if let Some(s) = &mut self.studio {
            s.theme_kind = want;
        }
    }

    /// Keep a token the reader typed once the server took it (for the tab: a reload reads with
    /// it); open the link's store from the server's list once the server answered what it is
    /// (not while it asks for its token or is down; at once where what answers is no server),
    /// and again on each answer
    /// after (a Retry, a token typed) where it did not open.
    pub(super) fn follow_link_store(&mut self, ctx: &egui::Context) {
        if let Some(token) = self.server.as_mut().and_then(|v| v.take_accepted_token()) {
            self.keep_credential(token.clone());
            if let Some(keep) = &mut self.on_token {
                keep(&token);
            }
        }
        let Some(server) = &self.server else {
            return;
        };
        // what answers is no server: the store may be there for itself (a static host), else
        // its own error says why not
        let answers = if server.is_none() {
            u64::MAX
        } else {
            server.answers()
        };
        if answers == 0 || self.opening.is_some() {
            return;
        }
        if let Some(waiting) = self
            .link_store
            .as_mut()
            .filter(|w| w.tried != Some(answers))
        {
            waiting.tried = Some(answers);
            let store = waiting.store.clone();
            self.start_open(ctx, store, None);
        }
    }

    /// The query of the page's address where that of the window's link is `link`: the same, and a
    /// bare `builder` where a study is open that no link names (a new one, one of an archive or of
    /// a folder; not a demo, which its `scene` names). The page of a study is isolated as it is loaded, for a run on all cores
    /// (`index.html`), and a page that was opened for a store is not: with this it is, once it is
    /// loaded again. A bare `builder` opens nothing.
    fn address_of(&self, link: &str) -> String {
        // (a demo is named by its `scene`, which isolates the page as well)
        let demo = link.split('&').any(|part| part.starts_with("scene="));
        let named = demo || self.builder_link().is_some();
        if !self.in_page() || self.builder.is_none() || named {
            return link.to_owned();
        }
        match link.is_empty() {
            true => "builder".to_owned(),
            false => format!("{link}&builder"),
        }
    }

    /// Write the window's link to its address where it changed: not while the link's own work
    /// is under way (its store, points, geometry and slide opened, its session's ranges read),
    /// nor while a pointer drags, nor more often than [`WRITE_EVERY`].
    pub(super) fn follow_address(&mut self, ctx: &egui::Context) {
        if self.opening.is_some() || self.studio.as_deref().is_some_and(Studio::link_pending) {
            return;
        }
        let link = self.link_query();
        let query = self.address_of(&link);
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
        let document = self.told_document();
        self.tell_view(&link, document);
        self.address = Address {
            written: Some(query),
            at: now,
        };
    }

    /// Copy the window's link, and say so.
    pub(super) fn copy_link(&mut self, ctx: &egui::Context) {
        ctx.copy_text(self.link());
        let folder = self
            .studio
            .as_ref()
            .and_then(|s| s.dataset.address.as_deref())
            .is_some_and(is_folder);
        let mut said = if folder && !self.showing_server {
            "The link of this view is copied. It cannot name the store, a folder of this \
             machine: open the link, then open the folder there."
                .to_owned()
        } else {
            copied_said(&local_parts(&self.link_document()))
        };
        if let Some(more) = self.study_said() {
            said = format!("{said} {more}");
        }
        self.note(ctx, ToastKind::Success, said);
    }
}

impl Studio {
    /// The defaults of the kind of store shown, which its link leaves out: a 3D geometry of no
    /// raster is shown in 3D, unclipped; a run's slab in 3D.
    pub(super) fn link_defaults(&self) -> Document {
        let mut d = Document::new(None);
        if self.alone_3d() || self.dataset.opens_in_3d {
            d.panels[0].settings.view = ViewKind::ThreeD;
        }
        if self.alone_3d() {
            d.shared.clip = false;
        }
        d
    }

    /// Leave out of `shown`, the vessel trees named by what `of` says (`The link's`), those the
    /// store has not, and say so; all of its trees where none is left.
    fn trees_known(&mut self, ctx: &egui::Context, shown: &mut Option<Vec<String>>, of: &str) {
        let trees = match (&self.dataset.store, self.dataset.vessels()) {
            (Some(store), _) if store.vessels().is_some() => {
                crate::dataset::VesselsOf::of(store.vessels().expect("its vessels"))
                    .trees
                    .to_vec()
            }
            (_, Some(v)) => v.trees.to_vec(),
            _ => return,
        };
        let Some(named) = shown else {
            return;
        };
        let unknown: Vec<String> = named
            .iter()
            .filter(|t| !trees.contains(t))
            .cloned()
            .collect();
        if unknown.is_empty() {
            return;
        }
        named.retain(|t| trees.contains(t));
        let one = unknown.len() == 1;
        let instead = if named.is_empty() {
            *shown = None;
            "all of them are shown"
        } else if one {
            "it is left out"
        } else {
            "they are left out"
        };
        self.toasts.add(
            ctx,
            ToastKind::Warning,
            format!(
                "{of} vessels.trees={} {} of this store ({}), so {instead}.",
                unknown.join(","),
                if one { "is no tree" } else { "are no trees" },
                trees.join(", ")
            ),
            8.0,
        );
    }

    /// Show the view of a link `link` (the store open), read over the defaults of its kind of
    /// store; its geometry and slide read with `token`; playback starts by itself where it asks
    /// and `autoplay` allows. A panel of a variable the store has not is left out, and said by
    /// the number the link gave it.
    pub(super) fn take_link(&mut self, link: &PageLink, autoplay: bool) {
        let ctx = self.ctx.clone();
        self.given = link.given;
        let images = self.dataset.fields.clone();
        let mut doc = link.over(&self.link_defaults());
        if !images.is_empty() {
            for (n, variable) in link.variables() {
                if !variable.is_empty() && resolve_var(&variable, &images).is_none() {
                    self.toasts.add(
                        &ctx,
                        ToastKind::Warning,
                        format!(
                            "{} p{n}.var={variable} is not a variable of this store, so its \
                             panel is left out.",
                            link.given.of()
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
        let mut shared = std::mem::take(&mut doc.shared);
        // (a geometry added has trees of its own, not read yet)
        if doc.geometry.is_none() {
            self.trees_known(&ctx, &mut shared.trees, link.given.of());
        }
        self.doc.panels = doc.panels;
        self.doc.run = doc.run;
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
        if let Some(slide) = &mut self.slide {
            slide.visible = self.doc.shared.slide_shown;
            slide.opacity = self.doc.shared.slide_opacity;
            slide.data_opacity = self.doc.shared.data_over_slide;
        }
        self.totals.choose(self.doc.shared.totals.take());
        if let Some(t) = time
            && let Some(index) = nearest_time(&self.times, t)
        {
            self.time = index;
            self.rest = index;
        }
        self.drop_views();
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
            self.add_geometry(&geometry);
        }
        if let Some(slide) = doc.slide {
            self.add_slide(&slide);
        }
        self.autoplay_due = autoplay && self.doc.shared.autoplay;
    }

    /// The document of the view's link: the window's document, its store (and the server it
    /// came from), the points pinned, the time shown (that at which playback last rested,
    /// while it plays) where it is not the one the store opens at, the geometry's and the
    /// slide's look.
    pub(super) fn link_document(&self) -> Document {
        let mut d = self.doc.clone();
        d.source = self
            .dataset
            .address
            .clone()
            .filter(|address| !is_folder(address))
            .map(|url| Source::Store {
                url,
                server: self.from_server.clone(),
            });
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
        d.shared.time = (index != self.opens_at())
            .then(|| self.times.get(index).copied())
            .flatten();
        let dim = if self.store_3d() { 3 } else { 2 };
        d.shared.pins = self
            .points
            .pins
            .iter()
            .map(|p| p.at[..dim].to_vec())
            .collect();
        if let Some(slide) = &self.slide {
            d.shared.slide_shown = slide.visible;
            d.shared.slide_opacity = slide.opacity;
            d.shared.data_over_slide = slide.data_opacity;
        }
        d.shared.totals = self.totals.chosen();
        d
    }

    /// The output time the store opens at without a link's: the last written of a store
    /// still being written or of a run in this page; of a whole store of voxels that where its
    /// first variable shows the most; else the first.
    pub(super) fn opens_at(&self) -> usize {
        match self.written_of() {
            Some((written, times)) if written < times || self.dataset.live => {
                written.saturating_sub(1) as usize
            }
            _ => self
                .dataset
                .shows_most
                .min(self.times.len().saturating_sub(1)),
        }
    }

    /// The output times the store (of voxels, or a mesh) holds so far, of all it will hold.
    fn written_of(&self) -> Option<(u32, u32)> {
        match (&self.dataset.store, self.dataset.mesh()) {
            (Some(store), _) => Some((store.written(), store.times())),
            (None, Some(mesh)) => Some((mesh.written(), self.times.len() as u32)),
            (None, None) => None,
        }
    }

    /// Whether the work of a link is under way: its points located, its geometry and slide
    /// opened, its session's fixed ranges waiting for the values being read.
    fn link_pending(&self) -> bool {
        self.points.link.in_flight() > 0
            || self.geometry_adding > 0
            || self.slide_adding > 0
            || !self.fixed_due.is_empty()
    }

    /// Whether the values of `variable` are still being read: its field opened, or its mesh
    /// made (not where that failed).
    fn values_coming(&self, variable: &str) -> bool {
        if self.unopened.iter().any(|n| n == variable) {
            return false;
        }
        if self.dataset.mesh().is_some() {
            return self.mesh_jobs.as_ref().is_some_and(|j| j.busy());
        }
        !self.vars.contains_key(variable)
    }

    /// A frame of the link's and the session's work: playback started where the link asks
    /// once two times exist; a fixed range of the session set at the store's values once they
    /// are read (none where they cannot be: the default range stays); the time at rest kept;
    /// the atlas's budget taken.
    pub(super) fn follow_link(&mut self, ctx: &egui::Context) {
        if self.autoplay_due && self.times_written() >= 2 {
            self.autoplay_due = false;
            self.doc.shared.loop_ = true;
            if !self.playback.playing {
                self.toggle_play(ctx.input(|i| i.time));
            }
        }
        for variable in std::mem::take(&mut self.fixed_due) {
            let panels: Vec<usize> = (0..self.doc.panels.len())
                .filter(|&i| self.doc.panels[i].variable == variable)
                .collect();
            let values = panels
                .iter()
                .find_map(|&i| self.presenter.values_of(&self.doc, i));
            match values {
                Some((_, [lo, hi])) => {
                    for i in panels {
                        let range = &mut self.doc.panels[i].settings.range;
                        // the user's own range stays
                        if *range == voxstrata_doc::RangeMode::default() {
                            *range = voxstrata_doc::RangeMode::Fixed { lo, hi };
                        }
                    }
                }
                None if !panels.is_empty() && self.values_coming(&variable) => {
                    self.fixed_due.push(variable);
                }
                // the values cannot be read, or no panel shows the variable: the default stays
                None => {}
            }
        }
        if !self.playback.playing {
            self.rest = self.time;
        }
        if self.budget_applied != self.doc.shared.budget_mib {
            self.budget_applied = self.doc.shared.budget_mib;
            self.stage.set_atlas_budget(self.budget_applied);
            self.presenter.set_atlas_slots(self.stage.atlas_slots());
        }
    }

    /// The output times written so far (of a run still going: not every time it will have).
    pub(super) fn times_written(&self) -> usize {
        match self.written_of() {
            Some((written, _)) => (written as usize).min(self.times.len()),
            None => self.times.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_elements_attributes_are_the_links_names_its_pages_options_and_the_token() {
        let names = super::element_attributes();
        for name in [
            "store",
            "time",
            "theme",
            "budget",
            "render",
            "synthetic",
            "token",
            "hcc.dose",
            "hcc.grid",
            "lobule.radius",
            "lobule.minutes",
            "p1.var",
            "p16.vessels.colour",
            "data.shown",
            "bounds.shown",
            "geometry.areas",
            "slide.data",
            "totals",
        ] {
            assert!(names.iter().any(|n| n == name), "{name}");
        }
        for page in ["class", "style", "hidden", "id", "p17.var", "data-x"] {
            assert!(!names.iter().any(|n| n == page), "{page}");
        }
        // the link's names, the HCC demo's and the lobule's, the page's options, the token, and
        // each panel's
        assert_eq!(
            names.len(),
            voxstrata_doc::query::NAMES.len()
                + voxstrata_doc::hcc::NAMES.len()
                + voxstrata_doc::lobule::NAMES.len()
                + 2
                + 1
                + 16 * 16
        );
    }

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
    fn a_link_is_told_from_a_store_or_a_server_whose_address_holds_a_query() {
        assert!(is_link("?store=/d/a.zarr&p1.var=g"));
        assert!(is_link(&format!("{STUDIO_PAGE}?store=http://h/a.zarr")));
        // the page without its last `/`, a page served elsewhere, a page of the dev host
        assert!(is_link(&format!(
            "{}?store=http://h/a.zarr&time=2",
            STUDIO_PAGE.trim_end_matches('/')
        )));
        assert!(is_link(
            "https://lab.example.org/tools/studio/index.html?store=http://h/a.zarr&p12.map=magma#token=t"
        ));
        assert!(is_link(
            "http://127.0.0.1:8080/?server=http://h:8000/&theme=light"
        ));
        assert!(is_link(
            "http://127.0.0.1:8080/?store=http://h/a.zarr&render=main"
        ));
        // a value not known: still a link, said as it opens
        assert!(is_link("http://127.0.0.1:8080/?p1.mode=wavy"));
        // a presigned store: its query is its own, even of Studio's names
        assert!(!is_link(
            "https://bucket.s3/a.zarr?X-Amz-Signature=abc&X-Amz-Expires=60"
        ));
        assert!(!is_link("https://bucket.s3/a.zarr?time=2"));
        assert!(!is_link(
            "http://h:8000/g/0123456789ab/stores/runs/a/result.zarr?sig=x"
        ));
        // a server, a store, a directory
        assert!(!is_link("http://h:8000/"));
        assert!(!is_link("http://h:8000/#token=abc"));
        assert!(!is_link("http://h:8000/?zoom=3&store=x"));
        assert!(!is_link("http://h/a.zarr"));
        assert!(!is_link("/d/a.zarr"));
    }

    #[test]
    fn copy_link_names_what_of_the_link_is_on_this_machine() {
        let said = |q: &str| copied_said(&local_parts(&PageLink::read(q).view));
        let how = "on this machine, so no web page can open it: paste it in quotes after \
                   voxstrata-studio in a terminal on this machine.";
        assert_eq!(
            said("store=/d/run/result.zarr"),
            format!("The link of this view is copied. Its store is a directory {how}")
        );
        assert_eq!(
            said("store=http://h/a.zarr&geometry=/d/g.geometry.zarr"),
            format!("The link of this view is copied. Its geometry is a directory {how}")
        );
        assert_eq!(
            said("store=http://h/a.zarr&slide=/d/he.ome.zarr"),
            format!("The link of this view is copied. Its slide is a directory {how}")
        );
        assert_eq!(
            said("store=/d/a.zarr&geometry=/d/g.zarr&slide=/d/s.zarr"),
            format!(
                "The link of this view is copied. Its store, its geometry and its slide are \
                 directories {how}"
            )
        );
        assert_eq!(
            said("store=http://h/a.zarr&slide=http://h/s.zarr"),
            "The link of this view is copied."
        );
    }

    #[test]
    fn an_element_started_anew_shows_its_last_view_and_its_pages_options() {
        let attributes = [
            ("store", "http://h/a.zarr"),
            ("zoom", "2"),
            ("render", "main"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()));
        let link = PageLink::resumed("store=http://h/a.zarr&p1.var=S&time=2", attributes);
        // the view's names alone: the attributes' notes were said as it first started
        assert!(link.notes.is_empty(), "{:?}", link.notes);
        assert_eq!(link.view.panels[0].variable, "S");
        assert_eq!(link.view.shared.time, Some(2.0));
        assert_eq!(link.option("render"), Some("main"));
        assert_eq!(link.given, Given::Element);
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
    fn a_link_opens_its_store_its_server_its_geometry_the_synthetic_field_or_nothing() {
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
            opens("store=http://h:1/stores/a.zarr&server=http://h:1/"),
            Opens::StoreOfServer(
                "http://h:1/stores/a.zarr".to_owned(),
                "http://h:1/".to_owned()
            )
        );
        assert_eq!(
            opens("geometry=http://h/g.zarr"),
            Opens::Store("http://h/g.zarr".to_owned())
        );
        assert_eq!(opens("theme=light"), Opens::Nothing);
        assert_eq!(opens("synthetic=64&theme=light"), Opens::Synthetic);
        assert_eq!(opens("scene=slab3d"), Opens::Run("slab3d".to_owned()));
        assert_eq!(
            opens("store=/d/a.zarr&scene=slab3d"),
            Opens::Store("/d/a.zarr".to_owned())
        );
    }

    #[test]
    fn coi_is_an_option_of_the_page_alone() {
        let link = PageLink::read("scene=lobule2d&coi=0&workers=3");
        assert!(link.notes.is_empty(), "{:?}", link.notes);
        assert_eq!(link.option("coi"), Some("0"));
        assert_eq!(link.view.run.workers, Some(3));
        assert_eq!(
            link.page_query("scene=lobule2d&workers=3"),
            "scene=lobule2d&workers=3&coi=0"
        );
        assert!(!element_attributes().iter().any(|a| a == "coi"));
        assert!(is_link("https://h/studio/?scene=lobule2d&coi=0"));
    }

    #[test]
    fn a_link_numbers_its_variables_as_it_writes_them() {
        let link = PageLink::read("p1.var=a&p3.var=nope&p20.var=x");
        assert_eq!(
            link.variables().into_iter().collect::<Vec<_>>(),
            [(1, "a".to_owned()), (3, "nope".to_owned())]
        );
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
