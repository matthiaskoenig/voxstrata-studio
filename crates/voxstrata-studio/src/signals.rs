//! What Studio does where it is told to end from outside: by a signal (`kill`, Ctrl+C in the
//! terminal it was started from, the end of that terminal), or by Ctrl+C and its like on Windows.
//! No question is asked then: the programs it started are stopped, the files it writes are
//! finished or taken back, and it ends.
//!
//! Nothing is done in the handler of a signal itself, where hardly anything is allowed. It wakes a
//! thread, which does the rest.

use std::io;

use crate::ending::finish;

/// Watches for the signals that end a program, from now on.
///
/// SIGTERM, SIGINT and SIGHUP stop the processes of Studio and wait for them and for the files
/// being written ([`finish`]); Studio then ends by
/// that same signal, as it would without this, so who started it sees the usual status (128 and
/// the number of the signal, in a shell). A window that is open is not asked.
#[cfg(unix)]
pub fn watch() -> io::Result<()> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;
    use signal_hook::low_level::emulate_default_handler;

    let mut watched = vec![SIGTERM, SIGINT, SIGHUP];
    // (a script starts a program in its background with SIGINT ignored, and `nohup` one that is to
    // outlive its terminal with SIGHUP: they are not ended by them then)
    watched.retain(|signal| *signal == SIGTERM || !is_ignored(*signal));
    let mut signals = Signals::new(watched)?;
    let thread = std::thread::Builder::new().name("signals".to_owned());
    thread.spawn(move || {
        if let Some(signal) = signals.forever().next() {
            finish();
            let _ = emulate_default_handler(signal);
            // (it does not come back from a signal that ends a program)
            std::process::exit(128 + signal);
        }
    })?;
    Ok(())
}

/// Whether this process was started with `signal` ignored, as far as the system says it: Linux
/// does, in `/proc`. Elsewhere (macOS) only `sigaction` would, which is `unsafe`: nothing counts
/// as ignored there, and a Studio under `nohup` is still ended by SIGHUP.
#[cfg(unix)]
fn is_ignored(signal: i32) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let ignored = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    let ignored = ignored.and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok());
    ignored.is_some_and(|mask| mask & (1 << (signal - 1)) != 0)
}

/// Watches for Ctrl+C, Ctrl+Break, the console closing and the user signing off, from now on: the
/// processes of Studio are stopped and waited for, and Studio ends with the status Windows gives
/// a program ended by Ctrl+C.
#[cfg(windows)]
pub fn watch() -> io::Result<()> {
    /// `STATUS_CONTROL_C_EXIT`.
    const CONTROL_C: u32 = 0xc000_013a;
    // (it is called on a thread of its own)
    ctrlc::set_handler(|| {
        finish();
        std::process::exit(CONTROL_C.cast_signed());
    })
    .map_err(io::Error::other)
}
