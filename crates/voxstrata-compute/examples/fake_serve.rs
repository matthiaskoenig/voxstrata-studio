//! A fake `voxstrata serve` for the web app's end-to-end run (`cargo xtask web-e2e`): pages of one
//! origin may read it, it asks for a token, and a run it is asked for is the store it was given.
//!
//! `cargo run -p voxstrata-compute --features testing --example fake_serve -- <dir> <store> <origin>
//! <token>`: it has the study `s/a.json`, and serves the runs in `<dir>`, each a copy of `<store>`
//! (of two output times). While a run goes its events break off once. Its first line is its
//! address. Once its input ends it writes all it was asked, a request in a line of JSON, and ends.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, store, origin, token] = args.as_slice() else {
        eprintln!("usage: fake_serve <dir> <store> <origin> <token>");
        return std::process::ExitCode::FAILURE;
    };
    match native::serve(dir.as_ref(), store.as_ref(), origin, token) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fake_serve: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::io::{Read, Write};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use voxstrata_compute::serve::testing::{self, FakeServe};
    use voxstrata_compute::serve::{RunState, ServeMessage};

    /// The study it has.
    const STUDY: &str = "s/a.json";
    /// The output times of the store.
    const TIMES: u32 = 2;

    pub fn serve(dir: &Path, store: &Path, origin: &str, token: &str) -> std::io::Result<()> {
        let fake = FakeServe::start(Vec::new(), Some(token))
            .with_cors(origin)
            .with_study(STUDY)
            .with_files(dir);
        let mut out = std::io::stdout();
        writeln!(out, "{}", fake.base())?;
        out.flush()?;
        let ends = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let runs = scope.spawn(|| runs(&fake, dir, store, &ends));
            let read = std::io::stdin().read_to_end(&mut Vec::new());
            ends.store(true, Ordering::Relaxed);
            runs.join().expect("the runs")?;
            read
        })?;
        for asked in fake.asked() {
            let line = serde_json::json!({
                "what": asked.what, "headers": asked.headers, "body": asked.body,
            });
            writeln!(out, "{line}")?;
        }
        Ok(())
    }

    /// Does what each run is asked for, until it `ends`.
    fn runs(fake: &FakeServe, dir: &Path, store: &Path, ends: &AtomicBool) -> std::io::Result<()> {
        let mut done = 0;
        while !ends.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            let Some(mut run) = fake.runs().into_iter().nth(done) else {
                continue;
            };
            // its events break off once somebody listens, who comes again
            let listens = |times: usize| {
                while fake.connections() < times && !ends.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                std::thread::sleep(Duration::from_millis(300));
            };
            listens(2 * done + 1);
            fake.drop_streams();
            listens(2 * done + 2);
            copy(store, &dir.join(&run.out).join("result.zarr"))?;
            fake.event(&ServeMessage::Store(testing::store(&run.out, TIMES, TIMES)));
            run.state = RunState::Done;
            run.log_tail = vec!["t = 1 s".to_owned()];
            fake.event(&ServeMessage::Run(run));
            done += 1;
        }
        Ok(())
    }

    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for held in std::fs::read_dir(from)? {
            let held = held?;
            let there = to.join(held.file_name());
            if held.file_type()?.is_dir() {
                copy(&held.path(), &there)?;
            } else {
                std::fs::copy(held.path(), there)?;
            }
        }
        Ok(())
    }
}
