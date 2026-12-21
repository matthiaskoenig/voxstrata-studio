//! A `voxstrata serve` and what it serves: its stores (their kind, the times written and their
//! state) and its runs, updated from its events as they come; a store's name opens it, New run
//! starts one, Stop stops one. A server asking for its token asks once, naming itself; an
//! address that is no server says so once, with the form to open another address.

use std::collections::HashSet;

use egui::{Color32, RichText, Ui};
use voxstrata_compute::serve::{
    EventStream, RunRecord, RunState, ServeClient, ServeError, ServeInfo, ServeMessage, StoreEntry,
    StoreState, StreamEvent, Url,
};
use voxstrata_ui::widgets::{ToastKind, icon_button, pill, primary_button, section};
use voxstrata_ui::{icons, text, theme_in, weight};

use crate::new_run::{NewRunAction, NewRunForm};
use crate::reads::Reads;
use crate::token::{TokenAction, TokenPrompt};

/// What the view says of an address where no server answers.
pub const NO_SERVER: &str = "answers as voxstrata serve";

/// The hint of the field to open another address.
pub const ADDRESS_HINT: &str = "http://host:port/ or the URL of a store";

/// The connection to the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Connection {
    /// Asking what the server is, or connecting to its events.
    Asking,
    /// Its events come.
    Open,
    /// Its events dropped; they connect again by themselves.
    Lost(String),
    /// It asks for its token.
    NeedsToken,
    /// Nothing at the address answers as `voxstrata serve`.
    NoServer,
    /// It could not be asked.
    Failed(String),
}

/// What the view was told.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerAction {
    /// Nothing.
    None,
    /// Open the store at `url` (its `path` on the server).
    Open {
        /// The URL of its `result.zarr`.
        url: String,
        /// Its path below the served directory.
        path: String,
    },
    /// Open another address (a server or a store).
    Address(String),
    /// Show the store open.
    Back,
}

/// A request to the server about a run.
enum Call {
    Started(Result<RunRecord, ServeError>),
    Stopped(String, Result<RunRecord, ServeError>),
}

/// A server, its stores and runs.
pub struct ServerView {
    client: ServeClient,
    /// The server in words: its host and port.
    label: String,
    state: Connection,
    info: Option<ServeInfo>,
    stores: Vec<StoreEntry>,
    runs: Vec<RunRecord>,
    events: Option<EventStream>,
    asked: Reads<Result<ServeInfo, ServeError>>,
    calls: Reads<Call>,
    token: TokenPrompt,
    form: NewRunForm,
    /// The address typed to open instead.
    address: String,
    /// Where the field to type it in was drawn last (none: not drawn).
    address_rect: Option<egui::Rect>,
    /// Where each store's name was drawn last, by its path (for a page's tests).
    store_rects: Vec<(String, egui::Rect)>,
    /// How many times the server answered what it is.
    answers: u64,
    /// The token the reader typed, until the server answers.
    typed: Option<String>,
    /// The token the reader typed and the server took, until the window keeps it.
    accepted: Option<String>,
    notes: Vec<(ToastKind, String)>,
    /// The stores written further since asked.
    grown: Vec<String>,
    /// The store being opened.
    opening: Option<String>,
    stopping: HashSet<String>,
}

/// The server's address in words: host and port.
fn host_port(url: &Url) -> String {
    match (url.host_str(), url.port_or_known_default()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        _ => url.to_string(),
    }
}

impl ServerView {
    /// The server at `base`, asked with `token`.
    pub fn new(ctx: &egui::Context, base: Url, token: Option<String>) -> ServerView {
        let client = ServeClient::new(base, token);
        let mut view = ServerView {
            label: host_port(client.base()),
            client,
            state: Connection::Asking,
            info: None,
            stores: Vec::new(),
            runs: Vec::new(),
            events: None,
            asked: Reads::default(),
            calls: Reads::default(),
            token: TokenPrompt::default(),
            form: NewRunForm::default(),
            address: String::new(),
            address_rect: None,
            store_rects: Vec::new(),
            answers: 0,
            typed: None,
            accepted: None,
            notes: Vec::new(),
            grown: Vec::new(),
            opening: None,
            stopping: HashSet::new(),
        };
        view.ask(ctx);
        view
    }

    /// Ask what the server is (again).
    fn ask(&mut self, ctx: &egui::Context) {
        self.state = Connection::Asking;
        self.events = None;
        let client = self.client.clone();
        self.asked.spawn(async move { client.info().await });
        ctx.request_repaint();
    }

    /// The server's root.
    pub fn base(&self) -> &Url {
        self.client.base()
    }

    /// Where the field to type another address in was drawn last, in points (none: not
    /// drawn), for a page's tests.
    pub fn address_rect(&self) -> Option<egui::Rect> {
        self.address_rect
    }

    /// Where each store's name (which opens it) was drawn last, by its path, in points, for a
    /// page's tests.
    pub fn store_rects(&self) -> &[(String, egui::Rect)] {
        &self.store_rects
    }

    /// Whether the server took the token the window reads it with (its info came).
    pub fn connected(&self) -> bool {
        self.info.is_some()
    }

    /// How many times the server answered what it is, with the token the window reads it with
    /// (0: not yet; not while it asks for a token, is down or is no server). Each answer after a
    /// Retry or a token typed counts again.
    pub fn answers(&self) -> u64 {
        self.answers
    }

    /// The token the reader typed, once the server took it (once).
    pub fn take_accepted_token(&mut self) -> Option<String> {
        self.accepted.take()
    }

    /// The server in words.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The token the server took (or was given).
    pub fn token(&self) -> Option<String> {
        self.client.token().map(str::to_owned)
    }

    /// The connection.
    pub fn connection(&self) -> &Connection {
        &self.state
    }

    /// The stores listed.
    pub fn stores(&self) -> &[StoreEntry] {
        &self.stores
    }

    /// The runs listed.
    pub fn runs(&self) -> &[RunRecord] {
        &self.runs
    }

    /// Whether the token prompt shows.
    pub fn asks_token(&self) -> bool {
        self.token.open
    }

    /// Whether something was asked of the server and is not answered yet.
    pub fn busy(&self) -> bool {
        self.asked.in_flight() > 0
            || self.calls.in_flight() > 0
            || (self.state == Connection::Asking && self.events.is_some())
    }

    /// What the view has to say since the last call.
    pub fn take_notes(&mut self) -> Vec<(ToastKind, String)> {
        std::mem::take(&mut self.notes)
    }

    /// The stores written further since the last call, by path.
    pub fn take_grown(&mut self) -> Vec<String> {
        std::mem::take(&mut self.grown)
    }

    /// The store `path` is being opened (none: no more).
    pub fn set_opening(&mut self, path: Option<String>) {
        self.opening = path;
    }

    /// Take what came from the server.
    pub fn poll(&mut self, ctx: &egui::Context) {
        for answer in self.asked.take() {
            match answer {
                Ok(info) => {
                    self.info = Some(info);
                    self.answers += 1;
                    // the token typed is the server's
                    if let Some(token) = self.typed.take() {
                        self.accepted = Some(token);
                    }
                    let wake = ctx.clone();
                    self.events = Some(self.client.events(move || wake.request_repaint()));
                }
                Err(e) => self.refused(e),
            }
        }
        let events = self
            .events
            .as_ref()
            .map(EventStream::take)
            .unwrap_or_default();
        for event in events {
            match event {
                StreamEvent::Open => self.state = Connection::Open,
                StreamEvent::Message(m) => self.apply(m),
                StreamEvent::Dropped { error, .. } if error == ServeError::Unauthorized => {
                    self.refused(error);
                }
                StreamEvent::Dropped { error, .. } => {
                    self.state = Connection::Lost(error.to_string());
                }
            }
        }
        for call in self.calls.take() {
            match call {
                Call::Started(Ok(run)) => {
                    self.form.started();
                    self.notes
                        .push((ToastKind::Success, format!("The run {} started.", run.id)));
                    self.upsert_run(run);
                }
                Call::Started(Err(ServeError::Unauthorized)) => {
                    self.form
                        .refused("The server did not take the token.".to_owned());
                    self.refused(ServeError::Unauthorized);
                }
                Call::Started(Err(e)) => self.form.refused(refusal_text(&e)),
                Call::Stopped(id, Ok(run)) => {
                    self.stopping.remove(&id);
                    self.notes
                        .push((ToastKind::Info, format!("The run {id} was stopped.")));
                    self.upsert_run(run);
                }
                Call::Stopped(id, Err(e)) => {
                    self.stopping.remove(&id);
                    self.notes.push((
                        ToastKind::Error,
                        format!("The run {id} could not be stopped: {}", refusal_text(&e)),
                    ));
                }
            }
        }
    }

    /// The server refused or is none.
    fn refused(&mut self, error: ServeError) {
        self.events = None;
        match error {
            ServeError::Unauthorized => {
                // asked once: again only when a token given was refused
                if self.state != Connection::NeedsToken {
                    self.token.ask(self.client.token().is_some());
                }
                self.state = Connection::NeedsToken;
            }
            ServeError::NoServer => self.state = Connection::NoServer,
            e => self.state = Connection::Failed(e.to_string()),
        }
    }

    fn apply(&mut self, message: ServeMessage) {
        match message {
            ServeMessage::Store(entry) => {
                match self.stores.iter_mut().find(|s| s.path == entry.path) {
                    Some(s) => {
                        if s.written != entry.written || s.generation != entry.generation {
                            self.grown.push(entry.path.clone());
                        }
                        *s = entry;
                    }
                    None => {
                        self.stores.push(entry);
                        self.stores.sort_by(|a, b| a.path.cmp(&b.path));
                    }
                }
            }
            ServeMessage::Run(run) => self.upsert_run(run),
            ServeMessage::Info(info) => self.info = Some(info),
            ServeMessage::Error { message } => self.notes.push((ToastKind::Error, message)),
            // serve-1's events are a `store` per store and a `run` per run (the lists are the
            // answers of `GET /api/stores` and `/api/runs`, never events)
            ServeMessage::Stores { .. }
            | ServeMessage::Runs { .. }
            | ServeMessage::RunRequest(_) => {}
        }
    }

    fn upsert_run(&mut self, run: RunRecord) {
        match self.runs.iter_mut().find(|r| r.id == run.id) {
            Some(r) => *r = run,
            None => self.runs.push(run),
        }
    }

    /// The prompts over the window: the token, the new run.
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        match self.token.show(ctx, &self.label) {
            TokenAction::Connect(token) => {
                self.typed = Some(token.clone());
                self.client = ServeClient::new(self.client.base().clone(), Some(token));
                self.ask(ctx);
            }
            TokenAction::Cancel | TokenAction::None => {}
        }
        if let NewRunAction::Start(request) = self.form.show(ctx) {
            let client = self.client.clone();
            self.calls
                .spawn(async move { Call::Started(client.start(request).await) });
        }
    }

    /// The view: the server, its stores and runs (`back`: a store is open to go back to).
    pub fn ui(&mut self, ui: &mut Ui, back: bool) -> ServerAction {
        let t = theme_in(ui);
        let p = t.palette;
        let mut action = ServerAction::None;
        ui.set_max_width(ui.available_width().min(960.0));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if back && icon_button(ui, icons::ARROW_LEFT, "Back to the store", None).clicked() {
                action = ServerAction::Back;
            }
            ui.label(text("Server", weight::SEMIBOLD).size(t.text.title));
            ui.label(RichText::new(&self.label).color(p.muted).size(t.text.title));
            let (state, color) = match &self.state {
                Connection::Asking => ("Connecting".to_owned(), p.muted),
                Connection::Open => ("Connected".to_owned(), p.success),
                Connection::Lost(_) => ("Connecting again".to_owned(), p.warning),
                Connection::NeedsToken => ("Needs its token".to_owned(), p.warning),
                Connection::NoServer => ("No server".to_owned(), p.error),
                Connection::Failed(_) => ("Not reached".to_owned(), p.error),
            };
            let r = pill(ui, &state, color, true);
            if let Connection::Lost(why) = &self.state {
                r.on_hover_text(format!("The events dropped: {why}"));
            }
            if self.info.as_ref().is_some_and(|i| i.runs) && self.state == Connection::Open {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, crate::new_run::TITLE).clicked() {
                        self.form.show_form();
                    }
                });
            }
        });
        ui.add_space(12.0);
        match self.state.clone() {
            Connection::NoServer => {
                ui.label(format!("Nothing at {} {NO_SERVER}.", self.label));
                ui.add_space(6.0);
                // (a server down a moment answers again)
                if ui.button("Retry").clicked() {
                    self.ask(ui.ctx());
                }
                ui.add_space(8.0);
                if let Some(a) = self.address_form(ui) {
                    action = a;
                }
            }
            Connection::Failed(why) => {
                ui.label(
                    RichText::new(format!("The server could not be asked: {why}")).color(p.error),
                );
                ui.add_space(6.0);
                if ui.button("Retry").clicked() {
                    self.ask(ui.ctx());
                }
                ui.add_space(8.0);
                if let Some(a) = self.address_form(ui) {
                    action = a;
                }
            }
            Connection::NeedsToken if !self.token.open => {
                ui.label(format!("The server at {} asks for its token.", self.label));
                ui.add_space(6.0);
                if ui.button("Give the token").clicked() {
                    self.token.ask(false);
                }
            }
            _ => {
                if let Some(a) = self.stores_ui(ui, p.muted) {
                    action = a;
                }
                if self.info.as_ref().is_some_and(|i| i.runs) || !self.runs.is_empty() {
                    ui.add_space(16.0);
                    self.runs_ui(ui, p.muted);
                }
            }
        }
        action
    }

    fn stores_ui(&mut self, ui: &mut Ui, muted: Color32) -> Option<ServerAction> {
        let t = theme_in(ui);
        let p = t.palette;
        section(ui, "Stores");
        if self.stores.is_empty() {
            let words = if self.state == Connection::Open {
                "No stores below the served directory yet."
            } else {
                "The stores come once the server's events do."
            };
            ui.label(RichText::new(words).color(muted));
            return None;
        }
        let mut action = None;
        egui::Grid::new("server-stores")
            .num_columns(4)
            .spacing([24.0, 8.0])
            .min_col_width(80.0)
            .show(ui, |ui| {
                for head in ["Store", "Kind", "Times written", "State"] {
                    ui.label(RichText::new(head).color(muted).size(t.text.small));
                }
                ui.end_row();
                self.store_rects.clear();
                for store in &self.stores {
                    ui.horizontal(|ui| {
                        let name = ui.link(&store.path);
                        self.store_rects.push((store.path.clone(), name.rect));
                        if name.clicked() {
                            action = Some(ServerAction::Open {
                                url: self.client.store_url(store),
                                path: store.path.clone(),
                            });
                        }
                        if self.opening.as_deref() == Some(store.path.as_str()) {
                            ui.add(egui::Spinner::new().size(12.0));
                        }
                    });
                    ui.label(&store.format);
                    if store.times == 0 {
                        // a geometry: no output times
                        ui.label(RichText::new("-").color(muted));
                    } else {
                        ui.label(format!("{} of {}", store.written, store.times));
                    }
                    let (state, color) = match store.state {
                        StoreState::Running => ("running", p.text),
                        StoreState::Done => ("done", p.success),
                        StoreState::Failed => ("failed", p.error),
                    };
                    pill(ui, state, color, true);
                    ui.end_row();
                }
            });
        action
    }

    fn runs_ui(&mut self, ui: &mut Ui, muted: Color32) {
        let t = theme_in(ui);
        let p = t.palette;
        section(ui, "Runs");
        if self.runs.is_empty() {
            ui.label(RichText::new("No runs started through this server yet.").color(muted));
            return;
        }
        let mut stop = None;
        egui::Grid::new("server-runs")
            .num_columns(5)
            .spacing([24.0, 8.0])
            .min_col_width(60.0)
            .show(ui, |ui| {
                for head in ["Run", "Study", "Output", "State", ""] {
                    ui.label(RichText::new(head).color(muted).size(t.text.small));
                }
                ui.end_row();
                for run in &self.runs {
                    ui.label(RichText::new(&run.id).monospace());
                    ui.label(&run.study);
                    ui.label(&run.out);
                    let (state, color) = match run.state {
                        RunState::Starting => ("starting", p.muted),
                        RunState::Running => ("running", p.text),
                        RunState::Done => ("done", p.success),
                        RunState::Failed => ("failed", p.error),
                        RunState::Stopped => ("stopped", p.warning),
                    };
                    let r = pill(ui, state, color, true);
                    if let Some(last) = run.log_tail.last() {
                        r.on_hover_text(last);
                    }
                    if matches!(run.state, RunState::Starting | RunState::Running) {
                        if self.stopping.contains(&run.id) {
                            ui.add(egui::Spinner::new().size(12.0));
                        } else if icon_button(ui, icons::STOP, &format!("Stop {}", run.id), None)
                            .clicked()
                        {
                            stop = Some(run.id.clone());
                        }
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
            });
        if let Some(id) = stop {
            self.stopping.insert(id.clone());
            let client = self.client.clone();
            self.calls
                .spawn(async move { Call::Stopped(id.clone(), client.stop(&id).await) });
        }
    }

    /// The form to open another address; the address given.
    fn address_form(&mut self, ui: &mut Ui) -> Option<ServerAction> {
        let mut action = None;
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.address)
                    .hint_text(ADDRESS_HINT)
                    .desired_width(360.0),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Address"));
            self.address_rect = Some(r.rect);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Open").clicked() || enter) && !self.address.trim().is_empty() {
                action = Some(ServerAction::Address(self.address.trim().to_owned()));
            }
        });
        action
    }
}

/// A refusal in words.
fn refusal_text(e: &ServeError) -> String {
    match e {
        ServeError::Refused { message, .. } => message.clone(),
        e => e.to_string(),
    }
}

/// Whether `url` is that of a store (a `.zarr` directory, or below `stores/`), not of a server.
pub fn is_store_url(url: &str) -> bool {
    let path = url
        .split(['#', '?'])
        .next()
        .unwrap_or(url)
        .trim_end_matches('/');
    path.ends_with(".zarr") || path.contains("/stores/")
}

/// The server a store's address `url` is under, as serve-1 serves its stores
/// (`<server>g/<generation>/stores/<store>` or `<server>stores/<store>`), whatever path the
/// server is under (a proxy's prefix); none where the address is not of that shape.
pub fn server_of_store(url: &str) -> Option<Url> {
    let mut server = Url::parse(url).ok()?;
    let path = server.path().to_owned();
    let parts: Vec<&str> = path.split('/').collect();
    let generation = |p: &str| p.len() == 12 && p.bytes().all(|b| b.is_ascii_hexdigit());
    // `stores` at `i`, a store's name after it
    let stores = |i: usize| parts[i] == "stores" && parts.get(i + 1).is_some_and(|p| !p.is_empty());
    let pinned = (2..parts.len())
        .find(|&i| stores(i) && parts[i - 2] == "g" && generation(parts[i - 1]))
        .map(|i| i - 2);
    let at = pinned.or_else(|| (0..parts.len()).find(|&i| stores(i)))?;
    server.set_path(&format!("{}/", parts[..at].join("/")));
    server.set_query(None);
    server.set_fragment(None);
    Some(server)
}

/// The token in the fragment of `url` (`#token=...`), as the server prints its address.
pub fn token_of(url: &Url) -> Option<String> {
    url.fragment()?
        .split('&')
        .find_map(|p| p.strip_prefix("token="))
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::server_of_store;

    #[test]
    fn a_stores_server_is_the_path_before_its_stores() {
        let server = |url: &str| server_of_store(url).map(|u| u.to_string());
        assert_eq!(
            server("http://h:8000/g/0123456789ab/stores/runs/a/result.zarr"),
            Some("http://h:8000/".to_owned())
        );
        // a server under a proxy's prefix, or the dev host's /locked/served/
        assert_eq!(
            server("https://lab.org/tools/serve/g/0123456789ab/stores/runs/a/result.zarr?x=1#t"),
            Some("https://lab.org/tools/serve/".to_owned())
        );
        assert_eq!(
            server("http://127.0.0.1:9/locked/served/g/0123456789ab/stores/cube"),
            Some("http://127.0.0.1:9/locked/served/".to_owned())
        );
        // the generation-free route; a store whose own path holds `stores`
        assert_eq!(
            server("http://h/p/stores/runs/stores/a/result.zarr"),
            Some("http://h/p/".to_owned())
        );
        assert_eq!(
            server("http://h/p/g/0123456789ab/stores/x/stores/a"),
            Some("http://h/p/".to_owned())
        );
        // no server known
        assert_eq!(server("http://h/data/a.zarr"), None);
        assert_eq!(server("http://h/stores/"), None);
    }

    use super::*;

    #[test]
    fn an_address_is_of_a_store_or_of_a_server() {
        assert!(is_store_url(
            "http://h:8080/g/0123/stores/runs/a/result.zarr"
        ));
        assert!(is_store_url("http://h:8080/stores/runs/a/result.zarr/"));
        // a store of any name (as the viewer's `?result=` takes it)
        assert!(is_store_url("http://h:8080/runs/bile200.zarr"));
        assert!(is_store_url("http://h:8080/runs/bile200.zarr/"));
        assert!(!is_store_url("http://h:8080/runs/"));
        assert!(!is_store_url("http://h:8080/"));
        assert!(!is_store_url("http://h:8080/#token=abc"));
        let url = Url::parse("http://h:8080/#token=abc").unwrap();
        assert_eq!(token_of(&url).as_deref(), Some("abc"));
        assert_eq!(token_of(&Url::parse("http://h:8080/").unwrap()), None);
        assert_eq!(host_port(&url), "h:8080");
    }
}
