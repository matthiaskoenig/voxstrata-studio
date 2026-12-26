//! Studies run on a `voxstrata serve` server, by a window and by a page alike: the server that is
//! asked, whether the study runs there, and what happens from the click on Run to the start.
//!
//! The server runs the file it has. It is sent the path of that, the folder of the result and the
//! options, and nothing of the study that is open. A server is asked once its address is meant: with
//! Enter, or as the field is left. The token is that of the server in the window's keyring, else it is
//! asked for as the view of a server does; it is kept once the server took it.
//!
//! A run of a server goes on there when the window closes, so that it does not hold the window.

mod form;

pub(super) use self::form::target_row;

use std::collections::HashSet;
use std::sync::Arc;

use egui::{Context, Rect};
use voxstrata_compute::run::server::{RUNS_NONE, ServerRunner, host_port, said_of};
use voxstrata_compute::run::{RunEnd, RunRequest, ServerOptions, TargetOptions};
use voxstrata_compute::serve::{Credential, ServeClient, ServeError, Url};
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::ToastKind;

use self::form::Places;
use super::StudioApp;
use super::page_runs::{Off, state_word, study_off};
use super::run_store::{LOOK_AGAIN, Opens};
use crate::builder::Builder;
use crate::builder::run::{BuilderRun, Phase, RunOf, Target};
use crate::new_run::RunFields;
use crate::reads::Reads;
use crate::server_view::{server_of, token_of};
use crate::token::{TokenAction, TokenPrompt};

/// What a server said that it is.
#[derive(Clone, Debug, PartialEq)]
struct Known {
    /// The version of its simulator.
    version: String,
    /// Whether it runs studies.
    runs: bool,
    /// The folders of its results and its runs: no other run is given one of them.
    taken: HashSet<String>,
}

/// What is known of the server whose address was given.
#[derive(Clone, Debug, Default, PartialEq)]
enum Server {
    /// No address was given yet.
    #[default]
    None,
    /// What was given is no address of a server.
    NoAddress,
    /// It is asked.
    Asked,
    /// It answered.
    Here(Known),
    /// It did not, or not as a server that takes runs.
    Refused(ServeError),
}

/// The runs on a server.
#[derive(Default)]
pub(super) struct ServerPart {
    /// Whether the next run is one on a server.
    pub(super) chosen: bool,
    run: Option<BuilderRun>,
    pub(super) opens: Opens,
    /// The address as it is typed, and as it was asked last.
    address: String,
    asked_address: String,
    /// An address that is meant, to be asked in the next pass.
    meant: Option<String>,
    /// Whether the server open in the window was looked at for the first address.
    looked: bool,
    base: Option<Url>,
    credential: Option<Credential>,
    server: Server,
    /// Each question has a number: an answer to another than the last is not taken.
    asks: Reads<(u64, Result<Known, ServeError>)>,
    number: u64,
    token: TokenPrompt,
    /// The document the paths are of.
    of: u64,
    /// What is typed of the run. Its folder is empty until one is typed: then it is
    /// [`ServerPart::out`].
    fields: RunFields,
    /// The folder of the last run, and its server.
    last: Option<(Url, String)>,
    /// The document Run was asked for.
    wish: Option<u64>,
    off: Option<Off>,
    /// The height of what the panel says, points.
    height: f32,
    places: Places,
}

/// The first folder below `runs` for a study called `name` that is not `taken`.
fn free_folder(name: &str, taken: &HashSet<String>) -> String {
    let safe = |c: char| match c {
        '/' | '\\' => '-',
        c if c.is_control() => '-',
        c => c,
    };
    let name: String = name.trim().chars().map(safe).collect();
    let name = name.trim_matches('.');
    let first = format!("runs/{}", if name.is_empty() { "study" } else { name });
    let others = (2..).map(|n| format!("{first}-{n}"));
    let mut all = std::iter::once(first.clone()).chain(others);
    all.find(|folder| !taken.contains(folder)).unwrap_or(first)
}

/// Why no run is started in the folder `out`, where the server has a result.
fn taken(out: &str) -> String {
    format!("The server has a result in {out} already. Name another folder.")
}

/// Asks the server of `client` what it is, and what it has.
async fn known(client: ServeClient) -> Result<Known, ServeError> {
    let info = client.info().await?;
    let mut known = Known {
        version: info.voxstrata,
        runs: info.runs,
        taken: HashSet::new(),
    };
    if known.runs {
        let runs = client.runs().await?.into_iter().map(|run| run.out);
        let stores = client.stores().await?.into_iter().map(|store| store.path);
        known.taken = runs.chain(stores).collect();
    }
    Ok(known)
}

impl ServerPart {
    /// The run, once one could be started: the one that goes, or the last.
    pub(super) fn run(&self) -> Option<&BuilderRun> {
        self.run.as_ref()
    }

    pub(super) fn run_mut(&mut self) -> Option<&mut BuilderRun> {
        self.run.as_mut()
    }

    pub(super) fn goes(&self) -> bool {
        self.run.as_ref().is_some_and(BuilderRun::goes)
    }

    pub(super) fn idle(&self) -> bool {
        let run = self.run.as_ref();
        run.is_none_or(|run| run.state == Phase::Idle)
    }

    pub(super) fn height(&self) -> f32 {
        self.height
    }

    /// Whether nothing is asked or opened. A run that goes does not count.
    pub(super) fn settled(&self) -> bool {
        self.asks.in_flight() == 0
            && self.wish.is_none()
            && self.meant.is_none()
            && self.opens.reads.in_flight() == 0
    }

    /// Whether the token is asked for.
    pub(super) fn asks(&self) -> bool {
        self.token.open
    }

    pub(super) fn state(&self) -> Result<(), String> {
        if self.wish.is_some() {
            return Err("The study runs in a moment: it is checked first.".into());
        }
        self.off.as_ref().map_or(Ok(()), |off| Err(off.why.clone()))
    }

    pub(super) fn stop(&mut self) {
        if let Some(run) = &mut self.run {
            run.stop(None);
        }
    }

    pub(super) fn drop_wish(&mut self) -> bool {
        self.wish.take().is_some()
    }

    /// The server in words.
    fn label(&self) -> String {
        self.base.as_ref().map(host_port).unwrap_or_default()
    }

    /// The folder of the result: the one that was typed, else the first that is free.
    fn out(&self, builder: &Builder) -> String {
        match self.fields.out.trim().is_empty() {
            true => self.free(builder),
            false => self.fields.out.clone(),
        }
    }

    /// The first folder for the study that is free on the server, as far as that is known.
    fn free(&self, builder: &Builder) -> String {
        let none = HashSet::new();
        let taken = match &self.server {
            Server::Here(known) => &known.taken,
            _ => &none,
        };
        free_folder(&builder.name(), taken)
    }

    /// The run as it is typed, whether its folder is free or not; or what is wrong with it.
    fn typed(&self, builder: &Builder) -> Result<ServerOptions, String> {
        let mut fields = self.fields.clone();
        fields.out = self.out(builder);
        if fields.engine != Some(voxstrata_doc::builder::check::Engine::Voxel) {
            // (its field is not there)
            fields.voxel_um.clear();
        }
        let address = self.base.as_ref().map_or("", |base| base.as_str());
        fields.options(address, self.credential.clone())
    }

    /// Whether the server has a result in the folder `out`.
    fn is_taken(&self, out: &str) -> bool {
        matches!(&self.server, Server::Here(known) if known.taken.contains(out))
    }

    /// Whether the last run wrote to the folder `out` of the server.
    fn is_of_last(&self, out: &str) -> bool {
        let last = self.last.as_ref();
        last.is_some_and(|(server, last)| Some(server) == self.base.as_ref() && last == out)
    }

    /// The run to be started; or why it is not.
    fn options(&self, builder: &Builder) -> Result<ServerOptions, String> {
        let options = self.typed(builder)?;
        match self.is_taken(&options.out) {
            true => Err(taken(&options.out)),
            false => Ok(options),
        }
    }

    /// Why no run can be started on the server, as far as it was asked and answered; none: it takes
    /// runs.
    fn refused(&self) -> Option<Off> {
        if self.meant.is_some() {
            return Some(Off::soon("Studio asks the server."));
        }
        if self.address.trim().is_empty() {
            return Some(Off::now("Give the address of the server."));
        }
        if self.is_typed() {
            return Some(Off::now("Press Enter in the address to ask the server."));
        }
        Some(Off::now(match &self.server {
            Server::None => "Give the address of the server.".to_owned(),
            Server::NoAddress => {
                "The address is not one of a server: that starts with http:// or https://."
                    .to_owned()
            }
            Server::Asked => return Some(Off::soon("Studio asks the server.")),
            Server::Refused(why) => said_of(&self.label(), why),
            Server::Here(known) if !known.runs => {
                format!("The server at {}: {RUNS_NONE}.", self.label())
            }
            Server::Here(_) => return None,
        }))
    }

    /// Whether the address was changed since it was asked.
    fn is_typed(&self) -> bool {
        self.address.trim() != self.asked_address
    }

    fn off_now(&self, builder: &Builder) -> Option<Off> {
        if let Some(off) = study_off(builder, self.goes()) {
            return Some(off);
        }
        self.refused()
            .or_else(|| self.options(builder).err().map(Off::now))
    }

    /// Asks the server what it is. `anew`: what is known of it holds until it answers.
    fn ask(&mut self, ctx: &Context, anew: bool) {
        let Some(base) = &self.base else {
            return;
        };
        if !anew {
            self.server = Server::Asked;
        }
        self.number += 1;
        let number = self.number;
        let client = ServeClient::new(base.clone(), self.credential.clone());
        self.asks
            .spawn_waking(ctx, async move { (number, known(client).await) });
    }

    /// Takes the answers of the server; a token that it took.
    fn follow_answers(&mut self) -> Option<Credential> {
        let mut took = None;
        for (number, answer) in self.asks.take() {
            if number != self.number {
                continue;
            }
            match answer {
                Ok(known) => {
                    self.server = Server::Here(known);
                    self.token.close();
                    took.clone_from(&self.credential);
                }
                Err(why) => {
                    match why {
                        ServeError::Unauthorized => self.token.ask(self.credential.is_some()),
                        _ => self.token.close(),
                    }
                    self.server = Server::Refused(why);
                }
            }
        }
        if let Some(why) = self.asks.panics().pop() {
            let why = format!("Studio failed while it asked: {why}");
            self.server = Server::Refused(ServeError::Network(why));
            self.token.close();
        }
        took
    }

    /// The study as it is now, as a run on the server is asked for. What is in it stays here, to find
    /// the place that a failure names.
    fn request(&self, builder: &Builder) -> Result<(RunRequest, RunOf), String> {
        let [study, scene] = [Part::Study, Part::Scene].map(|part| builder.doc.value(part));
        let request = RunRequest {
            name: builder.name(),
            study: study.clone(),
            scene: scene.clone(),
            files: Vec::new(),
            options: TargetOptions::Server(self.options(builder)?),
        };
        let of = RunOf {
            document: builder.document(),
            revision: builder.doc.revision(),
            name: builder.name(),
        };
        Ok((request, of))
    }

    /// What the tests of a page read of it.
    pub(super) fn report(&self, css: &dyn Fn(Rect) -> [f32; 4]) -> serde_json::Value {
        let run = self.run.as_ref();
        let store = run.and_then(|run| match &run.store {
            Some(voxstrata_compute::run::StoreAt::Url(url)) => Some(url.clone()),
            _ => None,
        });
        let asks = match &self.server {
            Server::Here(known) if known.runs => None,
            _ => self.refused().map(|off| off.why),
        };
        serde_json::json!({
            "chosen": self.chosen,
            "state": run.map(|run| state_word(&run.state)),
            "why": run.and_then(|run| match &run.state {
                Phase::Ended(RunEnd::Failed { message, .. }) => Some(message.clone()),
                Phase::Ended(RunEnd::Broken(broken)) => Some(format!("{broken:?}")),
                _ => None,
            }),
            "log": run.map(|run| &run.log),
            "off": self.state().err(),
            "server": asks,
            "asks_token": self.token.open,
            "store": store,
            "written": run.and_then(|run| run.progress.as_ref()).map(|progress| progress.written),
            "target_at": self.places.target.map(css),
            "address_at": self.places.address.map(css),
            "study_at": self.places.study.map(css),
            "stop_at": run.and_then(|run| run.stop_at).filter(|_| self.goes()).map(css),
        })
    }
}

impl StudioApp {
    /// Runs the study on the server, once the study here is checked and the server answered.
    pub(super) fn ask_server_run(&mut self) {
        let Some(builder) = &mut self.builder else {
            return;
        };
        builder.sort_points_left();
        let part = &mut self.running.server;
        part.wish = part.wish.or(Some(builder.document()));
        self.base.ctx.request_repaint();
    }

    /// Follows the server, its run and a click on Run, whether the window is drawn or not.
    pub(super) fn follow_server_runs(&mut self, ctx: &Context) {
        let Some(document) = self.builder.as_ref().map(Builder::document) else {
            return;
        };
        let part = &mut self.running.server;
        if !part.chosen {
            return;
        }
        if part.of != document {
            // (the paths are those of another study; the server is mostly the same)
            part.of = document;
            part.fields = RunFields::default();
        }
        if part.run.is_none() {
            let wakes = ctx.clone();
            let runner = ServerRunner::new(Arc::new(move || wakes.request_repaint()));
            part.run = Some(BuilderRun::new(Target::Server, Box::new(runner)));
        }
        if !std::mem::replace(&mut part.looked, true)
            && part.address.is_empty()
            && let Some(view) = self.server.as_ref().filter(|view| view.connected())
        {
            part.meant = Some(view.base().to_string());
        }
        if let Some(address) = part.meant.take() {
            self.ask_server_at(ctx, &address);
        }
        let part = &mut self.running.server;
        let took = part.follow_answers();
        let ended = part.run.as_mut().is_some_and(BuilderRun::follow);
        if let Some(token) = took {
            self.keep_credential(token);
        }
        self.follow_run_store(ctx, ended);
        let part = &mut self.running.server;
        if ended {
            // (it has one more result now, and may want another token)
            part.ask(ctx, true);
        }
        self.follow_server_wish(ctx);
        let (part, Some(builder)) = (&mut self.running.server, &self.builder) else {
            return;
        };
        let off = part.off_now(builder);
        // (a check mostly takes a moment: the button does not blink with every key)
        if !off.as_ref().is_some_and(|off| off.waits) || builder.checking() {
            part.off = off;
        }
        if part.wish.is_some() {
            ctx.request_repaint_after(LOOK_AGAIN);
        }
    }

    /// Asks the server at `address`, which is meant. A token in it is taken out of what is shown.
    fn ask_server_at(&mut self, ctx: &Context, address: &str) {
        let part = &mut self.running.server;
        let address = address.trim();
        part.address = address.to_owned();
        part.asked_address.clone_from(&part.address);
        part.token.close();
        // (an answer to what was asked before is not taken)
        part.number += 1;
        (part.base, part.credential) = (None, None);
        if address.is_empty() {
            part.server = Server::None;
            return;
        }
        let url = Url::parse(address).ok();
        let url = url.filter(|url| matches!(url.scheme(), "http" | "https"));
        let Some((url, base)) = url.and_then(|url| Some((url, server_of(address)?))) else {
            part.server = Server::NoAddress;
            return;
        };
        let given = token_of(&url).and_then(|token| Credential::new(base.as_str(), &token));
        let kept = self.credential_for(base.as_str());
        let part = &mut self.running.server;
        part.address = base.to_string();
        part.asked_address.clone_from(&part.address);
        part.credential = given.or(kept);
        part.base = Some(base);
        part.ask(ctx, false);
    }

    fn follow_server_wish(&mut self, ctx: &Context) {
        let (part, Some(builder)) = (&mut self.running.server, &mut self.builder) else {
            return;
        };
        let Some(wish) = part.wish else {
            return;
        };
        if wish != builder.document() {
            part.wish = None;
            return;
        }
        builder.sort_points_left();
        let request = match part.off_now(builder) {
            Some(off) if off.waits => return,
            Some(off) => Err(off.why),
            None => part.request(builder),
        };
        part.wish = None;
        match (request, &mut part.run) {
            (Ok((request, of)), Some(run)) => {
                if let TargetOptions::Server(options) = &request.options {
                    let server = part.base.clone();
                    part.last = server.map(|server| (server, options.out.clone()));
                }
                run.start(request, of);
                part.opens = Opens::of(run);
                // (its panel is where it is stopped)
                builder.outline_shown = true;
                ctx.request_repaint();
            }
            (Err(why), _) => {
                let why = format!("The study does not run. {why}");
                self.note(ctx, ToastKind::Error, why);
            }
            (Ok(_), None) => {}
        }
    }

    /// Asks for the token of the server, as the view of a server does.
    pub(super) fn server_token_dialog(&mut self, ctx: &Context) {
        // (the view of the server asks for its own first)
        if self.server.as_ref().is_some_and(|view| view.asks_token()) {
            return;
        }
        let part = &mut self.running.server;
        match part.token.show(ctx, &part.label()) {
            TokenAction::Connect(token) => {
                let base = part.base.as_ref();
                part.credential = base.and_then(|base| Credential::new(base.as_str(), &token));
                part.ask(ctx, false);
            }
            // (its answer, whichever, is not taken)
            TokenAction::Cancel => {
                part.number += 1;
                part.credential = None;
                part.server = Server::Refused(ServeError::Unauthorized);
            }
            TokenAction::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_gets_a_folder_that_is_free() {
        let taken: HashSet<String> = ["runs/a", "runs/a-2"].map(str::to_owned).into();
        assert_eq!(free_folder("a", &taken), "runs/a-3");
        assert_eq!(free_folder("liver 3", &taken), "runs/liver 3");
        assert_eq!(free_folder("a/../b", &taken), "runs/a-..-b");
        assert_eq!(free_folder("..", &taken), "runs/study");
    }
}
