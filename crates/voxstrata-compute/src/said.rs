//! What a simulator wrote to its standard error, as far as it tells why it failed.

#[cfg(not(target_arch = "wasm32"))]
use crate::process::Ended;

/// The most characters of a message of the simulator that are repeated. (Those of the contracts
/// are up to some 400 long.)
const LONGEST_MESSAGE: usize = 1000;

/// The lines that tell why a simulator failed, so far.
#[derive(Default)]
pub(crate) struct Said {
    /// What follows `error:` in its last line that begins with that.
    pub(crate) error: Option<String>,
    /// Its last line that is not blank.
    last: Option<String>,
}

impl Said {
    /// It wrote `line`.
    pub(crate) fn hear(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let error = line.strip_prefix("error:").map(str::trim);
        if let Some(error) = error.filter(|error| !error.is_empty()) {
            self.error = Some(error.to_owned());
        }
        self.last = Some(line.to_owned());
    }

    /// Why a simulator failed that ended as the sentence `how` says: its own error, or that.
    pub(crate) fn why(&self, how: &str) -> String {
        if let Some(error) = &self.error {
            return cut_at(error, LONGEST_MESSAGE);
        }
        match &self.last {
            Some(last) => format!("{how} Its last line: {}", cut_at(last, LONGEST_MESSAGE)),
            None => how.to_owned(),
        }
    }
}

/// How a simulator of this machine `ended`, in a sentence.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn how(ended: &Ended) -> String {
    match ended {
        Ended::Signal(signal) => {
            format!("The simulator was ended by signal {signal}, which Studio did not send.")
        }
        Ended::Code(code) => format!("The simulator failed with code {code}."),
        Ended::Stopped => "The simulator was stopped.".to_owned(),
    }
}

/// `line` without the space around it, cut after `most` characters.
pub(crate) fn cut_at(line: &str, most: usize) -> String {
    let line = line.trim();
    match line.char_indices().nth(most) {
        Some((end, _)) => format!("{}\u{2026}", &line[..end]),
        None => line.to_owned(),
    }
}
