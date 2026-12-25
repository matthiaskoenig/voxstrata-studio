//! What Studio says when values could not be read, from one place: what happened in plain
//! words, and the one thing to do, which follows from the cause ([`DataError`]). The probe's
//! readout, the panels' notes and the time courses say it alike.
//!
//! The raw detail (a decoder's words, a path, an HTTP status) is not said: it goes to the log
//! ([`set_log`]), where it helps to find what broke.

use std::sync::OnceLock;

use voxstrata_data::DataError;

/// What the store's data being damaged (or in a format of its own) says, and what to do.
pub const DAMAGED: &str = "the store's data is damaged or not in a format Studio reads. Write the store again, or \
     open another.";

/// What a store which did not answer says, and what to do.
pub const UNREACHABLE: &str =
    "the store did not answer. Check that it can be reached, then try again.";

/// What a store made again while it was shown says: it is opened again by itself.
pub const MADE_AGAIN: &str = "the store was made again. It is opened again now.";

/// Where the raw details go: set once by the host (the browser's console); else the standard
/// error stream.
static LOG: OnceLock<fn(&str)> = OnceLock::new();

/// Send the raw details of failed reads to `log` (the first call holds).
pub fn set_log(log: fn(&str)) {
    let _ = LOG.set(log);
}

/// Log `line`, a raw detail.
fn log(line: &str) {
    match LOG.get() {
        Some(log) => log(line),
        None => eprintln!("{line}"),
    }
}

/// What Studio says of `subject` (`The values of oxygen`, `The time courses`) that `e` kept
/// from being read: a sentence of what happened and the one thing to do; the raw detail of
/// `e`, if any, logged.
pub fn unread(subject: &str, e: &DataError) -> String {
    if matches!(
        e,
        DataError::Store { .. }
            | DataError::Unreachable(_)
            | DataError::NoStore { .. }
            | DataError::Metadata(_)
    ) {
        log(&format!("{subject} could not be read: {e}"));
    }
    unread_text(subject, e)
}

/// The words of [`unread`], nothing logged: of what is said anew in every frame, and was logged
/// as it failed.
pub fn unread_text(subject: &str, e: &DataError) -> String {
    match e {
        DataError::NotWritten => format!(
            "{subject} are not written at this time yet: choose an earlier time, or wait until \
             the run writes it."
        ),
        DataError::Store { .. } | DataError::Unreachable(_) | DataError::NoStore { .. } => {
            format!("{subject} could not be read: {UNREACHABLE}")
        }
        DataError::Metadata(_) => {
            format!("{subject} could not be read: {DAMAGED}")
        }
        DataError::MadeAgain => {
            format!("{subject} could not be read: {MADE_AGAIN}")
        }
        DataError::Locked { .. } | DataError::NoRanges { .. } => {
            format!(
                "{subject} could not be read: {}.",
                e.to_string().trim_end_matches('.')
            )
        }
        // what failed says what happened and what to do in its own words
        DataError::Failed(why) => {
            format!(
                "{subject} could not be read: {}.",
                why.trim_end_matches('.')
            )
        }
    }
}

/// What Studio says of the values of `name`: [`unread`].
pub fn values_unread(name: &str, e: &DataError) -> String {
    unread(&format!("The values of {name}"), e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cause_says_what_happened_and_one_thing_to_do() {
        let said = |e: DataError| values_unread("oxygen", &e);
        assert_eq!(
            said(DataError::NotWritten),
            "The values of oxygen are not written at this time yet: choose an earlier time, or \
             wait until the run writes it."
        );
        // the raw detail is left out (it is logged)
        assert_eq!(
            said(DataError::Store {
                what: "fields/oxygen/c/1/0".into(),
                message: "HTTP 503".into(),
            }),
            "The values of oxygen could not be read: the store did not answer. Check that it can \
             be reached, then try again."
        );
        assert_eq!(
            said(DataError::Unreachable("no server answers at h".into())),
            "The values of oxygen could not be read: the store did not answer. Check that it can \
             be reached, then try again."
        );
        assert_eq!(
            said(DataError::MadeAgain),
            "The values of oxygen could not be read: the store was made again. It is opened \
             again now."
        );
        assert_eq!(
            said(DataError::Metadata(
                "fields/oxygen/c/1/0: zstd: BadMagicNumber(1768910963)".into()
            )),
            "The values of oxygen could not be read: the store's data is damaged or not in a \
             format Studio reads. Write the store again, or open another."
        );
        // what failed says what to do in its own words, once
        assert_eq!(
            said(DataError::Failed(
                "the mesh worker stopped; reload the page to start it again.".into()
            )),
            "The values of oxygen could not be read: the mesh worker stopped; reload the page to \
             start it again."
        );
    }
}
