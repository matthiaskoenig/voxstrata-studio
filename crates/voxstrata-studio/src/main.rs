//! `voxstrata-studio [<store> [<field>]]`: open a result store, or the synthetic field with
//! `--synthetic <edge>` (the default without a store); `--screenshot <png>` saves the window once
//! every brick arrived and closes it, or fails when the window did not settle within `--wait`. A store may be an address (`http://host:port/...`): of a
//! store `voxstrata serve` serves, or of the server itself, whose stores and runs the window
//! lists; its token comes from the address (`#token=...`) or `VOXSTRATA_TOKEN`.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let started = std::time::Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut synthetic: u32 = 512;
    let mut screenshot: Option<std::path::PathBuf> = None;
    let mut bench: Option<f64> = None;
    let mut wait = voxstrata_studio::SETTLE_WITHIN;
    let mut size: Option<[f32; 2]> = None;
    let mut time: usize = 0;
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--synthetic" => {
                synthetic = it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    eprintln!("--synthetic needs an edge length in voxels");
                    std::process::exit(2)
                });
            }
            "--time" => {
                time = it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| {
                    eprintln!("--time needs the index of an output time");
                    std::process::exit(2)
                });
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
                    "voxstrata-studio [<store> [<field>]] [--synthetic <edge>] [--time <index>] [--screenshot <png>] [--bench <s>] [--wait <s>] [--size <WxH>]\n\n\
                     <store>: a directory, or the address of a store or of a server (voxstrata serve);\n\
                     \x20 a server's token: #token=<token> in its address, or VOXSTRATA_TOKEN\n\
                     --screenshot: save the window once every brick arrived, then close\n\
                     --bench: after the first picture, turn the 3D views while playing for <s> seconds;\n\
                     \x20 print the first picture's time, the frame times and the playback rate as JSON\n\
                     --wait: how long --screenshot and --bench wait for the window to settle (300 s);\n\
                     \x20 past it they say what is still busy and fail\n\
                     --size: the window's inner size in points"
                );
                return Ok(());
            }
            _ => positional.push(a.clone()),
        }
    }
    if let Some(lost) = match (&screenshot, bench) {
        (Some(_), _) => Some("so no picture was saved"),
        (None, Some(_)) => Some("so nothing was measured"),
        (None, None) => None,
    } {
        watch(wait, lost);
    }
    let ran = eframe::run_native(
        "Voxstrata Studio",
        {
            let mut options = voxstrata_studio::native_options();
            if let Some(size) = size {
                options.viewport = options.viewport.with_inner_size(size);
                // the size asked for, not the one the last window was left at
                options.persist_window = false;
            }
            options
        },
        Box::new(move |cc| {
            let app = match positional.first() {
                Some(address)
                    if address.starts_with("http://") || address.starts_with("https://") =>
                {
                    open_address(cc, address, positional.get(1).cloned())
                }
                Some(store) => voxstrata_studio::StudioApp::open(
                    cc,
                    std::path::Path::new(store),
                    positional.get(1).map(String::as_str),
                ),
                None => voxstrata_studio::StudioApp::new(
                    cc,
                    voxstrata_studio::Dataset::synthetic(synthetic, 4, 16),
                ),
            };
            let app = app.map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            let app = app.with_time(time).settle_within(wait);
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
    // the window closed because it did not settle in time (said when it gave up)
    if voxstrata_studio::gave_up_waiting().is_some() {
        std::process::exit(1);
    }
    ran
}

/// Give up on a screenshot or a benchmark (what it would lose: `lost`) whose window is not
/// drawn at all, which the window itself cannot tell (it runs only when drawn): a hidden window,
/// or one on a locked screen, is not. The window says what keeps it busy when it is drawn but
/// does not settle within `wait`; this says so a little later, and ends the process.
#[cfg(not(target_arch = "wasm32"))]
fn watch(wait: std::time::Duration, lost: &'static str) {
    std::thread::spawn(move || {
        std::thread::sleep(wait + std::time::Duration::from_secs(5));
        if !voxstrata_studio::settled_once() && voxstrata_studio::gave_up_waiting().is_none() {
            eprintln!(
                "The window did not settle within {} s, {lost}: it was not drawn (a hidden \
                 window, or one on a locked screen, is not). --wait sets how long to wait.",
                wait.as_secs_f64()
            );
            std::process::exit(1);
        }
    });
}

/// The window of a store or a server at `address`.
#[cfg(not(target_arch = "wasm32"))]
fn open_address(
    cc: &eframe::CreationContext<'_>,
    address: &str,
    field: Option<String>,
) -> Result<voxstrata_studio::StudioApp, String> {
    use voxstrata_studio::server_view::{is_store_url, token_of};
    let mut url = voxstrata_studio::Url::parse(address).map_err(|e| format!("{address}: {e}"))?;
    let token = token_of(&url).or_else(|| std::env::var("VOXSTRATA_TOKEN").ok());
    url.set_fragment(None);
    if is_store_url(url.as_str()) {
        let dataset = pollster::block_on(voxstrata_studio::Dataset::open_url(
            url.as_str(),
            token,
            field,
        ))?;
        voxstrata_studio::StudioApp::new(cc, dataset)
    } else {
        voxstrata_studio::StudioApp::server(cc, url, token)
    }
}

/// The browser starts Studio from `voxstrata-studio-web`.
#[cfg(target_arch = "wasm32")]
fn main() {}
