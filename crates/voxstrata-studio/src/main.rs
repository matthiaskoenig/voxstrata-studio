//! `voxstrata-studio [<store> [<field>] | <study.json> | <link>]`: open a store, a study in Build
//! mode, a link's view (`docs/url.md`: a link Copy link gave, or its query
//! `?store=...&p1.var=...`), or the synthetic field with
//! `--synthetic <edge>`; without either the window offers to open one; `--screenshot <png>` saves the window once
//! every brick arrived and closes it, or fails when the window did not open, or did not settle,
//! within `--wait`. A store may be an address (`http://host:port/...`): of a store
//! `voxstrata serve` serves, or of the server itself, whose stores and runs the window lists;
//! its token comes from the address (`#token=...`) or `VOXSTRATA_TOKEN`.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let started = std::time::Instant::now();
    // no program Studio started outlives it, and no file stays half written, not after a panic either
    let _finish = voxstrata_studio::ending::FinishOnDrop;
    // nor after a signal, which unwinds nothing
    if let Err(e) = voxstrata_studio::signals::watch() {
        eprintln!("Studio does not watch for signals: {e}");
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut synthetic: Option<u32> = None;
    let mut screenshot: Option<std::path::PathBuf> = None;
    let mut bench: Option<f64> = None;
    let mut wait = voxstrata_studio::SETTLE_WITHIN;
    let mut size: Option<[f32; 2]> = None;
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--synthetic" => {
                synthetic = Some(it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    eprintln!("--synthetic needs an edge length in voxels");
                    std::process::exit(2)
                }));
            }
            "--screenshot" => {
                screenshot = it.next().map(Into::into);
            }
            "--bench" => {
                bench = Some(it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    eprintln!("--bench needs the seconds to measure");
                    std::process::exit(2)
                }));
            }
            "--wait" => {
                wait = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .and_then(|s| std::time::Duration::try_from_secs_f64(s).ok())
                    .unwrap_or_else(|| {
                        eprintln!("--wait needs the seconds to wait for the window to settle");
                        std::process::exit(2)
                    });
            }
            "--size" => {
                size = it
                    .next()
                    .and_then(|v| v.split_once('x'))
                    .and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]))
                    .or_else(|| {
                        eprintln!("--size needs WxH in points");
                        std::process::exit(2)
                    });
            }
            "-h" | "--help" => {
                println!(
                    "voxstrata-studio [<store> [<field>] | <study.json> | <link>] [--synthetic <edge>] [--screenshot <png>] [--bench <s>] [--wait <s>] [--size <WxH>]\n\n\
                     without a store, a study or a link the window offers to open one\n\
                     <store>: a directory, or the address of a store or of a server (voxstrata serve);\n\
                     \x20 a server's token: #token=<token> in its address, or VOXSTRATA_TOKEN\n\
                     <study.json>: a study, opened to be edited (Build mode)\n\
                     <link>: a view's link (Copy link), or its query: '?store=<store>&p1.var=<field>'\n\
                     \x20 with the geometry, the slide, the time, the pins and the camera (docs/url.md)\n\
                     --screenshot: save the window once every brick arrived, then close\n\
                     --bench: after the first picture, turn the 3D views while playing for <s> seconds;\n\
                     \x20 print the first picture's time, the frame times and the playback rate as JSON\n\
                     --wait: how long --screenshot and --bench wait for the window to open (its store\n\
                     \x20 opened too), and then for it to settle (300 s); past it they say what kept\n\
                     \x20 them and fail\n\
                     --size: the window's inner size in points"
                );
                return Ok(());
            }
            _ => positional.push(a.clone()),
        }
    }
    // a screenshot or a benchmark of a window which is not drawn at all gives up too
    let pulse = match (&screenshot, bench) {
        (Some(_), _) => Some("so no picture was saved"),
        (None, Some(_)) => Some("so nothing was measured"),
        (None, None) => None,
    }
    .map(|lost| {
        use voxstrata_studio::watchdog::{GRACE, Pulse, watch};
        let pulse = std::sync::Arc::new(Pulse::starting(started));
        watch(pulse.clone(), wait, GRACE, lost, |why| {
            // the window said so itself when it gave up, and is closing
            if voxstrata_studio::gave_up_waiting().is_none() {
                eprintln!("{why}");
                // (an exit drops nothing)
                voxstrata_studio::ending::finish();
                std::process::exit(1);
            }
        });
        pulse
    });
    let strict = screenshot.is_some() || bench.is_some();
    // a window of a size asked for, a picture and a measurement start from nothing kept and
    // keep nothing: the size the last window was left at would win over the one asked for
    let apart = (size.is_some() || strict)
        .then(|| std::env::temp_dir().join(format!("voxstrata-studio-{}.ron", std::process::id())));
    let ran = eframe::run_native(
        "Voxstrata Studio",
        {
            let mut options = voxstrata_studio::native_options();
            if let Some(size) = size {
                options.viewport = options.viewport.with_inner_size(size);
            }
            if let Some(apart) = &apart {
                options.persist_window = false;
                options.persistence_path = Some(apart.clone());
            }
            options
        },
        Box::new(move |cc| {
            let address = positional.first().map(String::as_str);
            let field = positional.get(1).cloned();
            let app = match (address, synthetic) {
                (None, Some(edge)) => voxstrata_studio::StudioApp::new(
                    cc,
                    voxstrata_studio::Dataset::synthetic(edge, 4, 16),
                ),
                _ => voxstrata_studio::StudioApp::launch(cc, address, field),
            };
            // a picture or a benchmark of a store which did not open is none: it fails
            let app = app.and_then(|app| match app.opening_failed() {
                Some(why) if strict => Err(why.to_owned()),
                _ => Ok(app),
            });
            let app = app.map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            let app = app.settle_within(wait);
            // (a picture and a measurement are the same whatever the user set)
            let app = match voxstrata_studio::settings::folder() {
                Some(folder) if !strict => app.with_settings(folder),
                _ => app,
            };
            let app = match pulse {
                Some(pulse) => app.watched(pulse),
                None => app,
            };
            let app = match screenshot {
                Some(path) => app.screenshot_when_settled(path),
                None => app,
            };
            Ok(Box::new(match bench {
                Some(seconds) => app.bench_when_settled(seconds, started),
                None => app,
            }))
        }),
    );
    // (here too, since the exit below drops nothing; the window is closed: this may wait)
    voxstrata_studio::ending::finish();
    if let Some(apart) = &apart {
        // (written when the window closes; a run which wrote none left none)
        let _ = std::fs::remove_file(apart);
    }
    // the window closed because it did not settle in time (said when it gave up)
    if voxstrata_studio::gave_up_waiting().is_some() {
        std::process::exit(1);
    }
    ran
}

/// The browser starts Studio from `voxstrata-studio-web`.
#[cfg(target_arch = "wasm32")]
fn main() {}
