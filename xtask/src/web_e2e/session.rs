//! The browser session of a run of the web E2E: each run has one of its own, so that two on one
//! machine (two checkouts, two agents) never share a browser, and a run that ended without
//! stopping its browser is in the way of none after it.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

/// How long a browser nobody asks for anything stays: longer than any check waits, and the end
/// of one whose run was killed.
const IDLE: Duration = Duration::from_secs(30 * 60);

/// A session of chrome-devtools-axi.
pub(super) struct Session {
    name: String,
    /// The port of its bridge. (The one chrome-devtools-axi takes else comes from the name, and
    /// two names can come to one.)
    port: Option<u16>,
}

impl Session {
    /// The session of the process `pid`, a run which began `began` after 1970. (The number of a
    /// process comes again, with a time that is another.)
    fn of(pid: u32, began: Duration) -> Session {
        Session {
            name: format!("voxstrata-web-e2e-{pid}-{:x}", began.as_millis()),
            port: free_port(),
        }
    }

    /// That of this run.
    pub(super) fn own() -> &'static Session {
        static OWN: OnceLock<Session> = OnceLock::new();
        OWN.get_or_init(|| {
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
            Session::of(std::process::id(), now.unwrap_or_default())
        })
    }

    /// Its name, which no other run has.
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// chrome-devtools-axi with `args` in this session.
    pub(super) fn axi(&self, args: &[&str]) -> Command {
        let mut command = Command::new("npx");
        command
            .args(["-y", "chrome-devtools-axi"])
            .args(args)
            .env("CHROME_DEVTOOLS_AXI_SESSION", &self.name)
            .env(
                "CHROME_DEVTOOLS_AXI_IDLE_TIMEOUT_MS",
                IDLE.as_millis().to_string(),
            );
        // (one of the environment would put every run on it)
        match self.port {
            Some(port) => command.env("CHROME_DEVTOOLS_AXI_PORT", port.to_string()),
            None => command.env_remove("CHROME_DEVTOOLS_AXI_PORT"),
        };
        command
    }

    /// Where chrome-devtools-axi keeps what it knows of the session.
    fn state(&self) -> Option<PathBuf> {
        let kept = std::env::home_dir()?.join(".chrome-devtools-axi/sessions");
        Some(kept.join(&self.name))
    }
}

/// A port of this machine nothing listens on.
pub(super) fn free_port() -> Option<u16> {
    let bound = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr());
    bound.ok().map(|at| at.port())
}

/// Ends the browser of the run as it is dropped, and forgets its session: also where a check
/// panicked.
pub(super) struct Ends(pub(super) &'static Session);

impl Drop for Ends {
    fn drop(&mut self) {
        match self.0.axi(&["stop"]).output() {
            Ok(out) if out.status.success() => {
                if let Some(state) = self.0.state() {
                    let _ = std::fs::remove_dir_all(state);
                }
            }
            _ => eprintln!("the browser session {} was not stopped", self.0.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(command: &Command, name: &str) -> Option<String> {
        let mut all = command.get_envs();
        let value = all.find(|(n, _)| *n == name)?.1?;
        Some(value.to_string_lossy().into_owned())
    }

    #[test]
    fn each_run_has_a_session_of_its_own() {
        let at = Duration::from_millis;
        let run = Session::of(4711, at(1_798_000_000_000));
        // another at the same moment, and one later whose process has the same number
        let beside = Session::of(4712, at(1_798_000_000_000));
        let after = Session::of(4711, at(1_798_000_000_001));
        assert_ne!(run.name(), beside.name());
        assert_ne!(run.name(), after.name());
        // the names chrome-devtools-axi takes
        for session in [&run, &beside, &after, Session::own()] {
            let name = session.name();
            assert!(name.len() <= 64, "{name}");
            let fits = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
            assert!(name.chars().all(fits), "{name}");
        }
        assert_eq!(Session::own().name(), Session::own().name());
    }

    #[test]
    fn a_run_opens_and_stops_its_own_session_alone() {
        let run = Session::of(4711, Duration::from_millis(1));
        for asked in ["open", "stop"] {
            let command = run.axi(&[asked]);
            let session = env(&command, "CHROME_DEVTOOLS_AXI_SESSION");
            assert_eq!(session.as_deref(), Some(run.name()));
            let port = env(&command, "CHROME_DEVTOOLS_AXI_PORT");
            assert_eq!(port, run.port.map(|port| port.to_string()));
            assert!(command.get_args().any(|arg| arg == asked));
        }
        // what a killed run leaves ends by itself
        let idle = env(&run.axi(&["open"]), "CHROME_DEVTOOLS_AXI_IDLE_TIMEOUT_MS");
        assert_eq!(idle.as_deref(), Some("1800000"));
    }
}
