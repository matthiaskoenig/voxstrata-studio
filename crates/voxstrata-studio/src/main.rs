//! `voxstrata-studio [<store> [<field>]]`: open a result store, or the synthetic field with
//! `--synthetic <edge>` (the default without a store); `--screenshot <png>` saves the window once
//! every brick arrived and closes it.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut synthetic: u32 = 512;
    let mut screenshot: Option<std::path::PathBuf> = None;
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
            "-h" | "--help" => {
                println!(
                    "voxstrata-studio [<store> [<field>]] [--synthetic <edge>] [--time <index>] [--screenshot <png>]\n\n\
                     --screenshot: save the window once every brick arrived, then close"
                );
                return Ok(());
            }
            _ => positional.push(a.clone()),
        }
    }
    eframe::run_native(
        "Voxstrata Studio",
        voxstrata_studio::native_options(),
        Box::new(move |cc| {
            let app = match positional.first() {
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
            let app = app.with_time(time);
            Ok(Box::new(match screenshot {
                Some(path) => app.screenshot_when_settled(path),
                None => app,
            }))
        }),
    )
}

/// The browser starts Studio from `voxstrata-studio-web`.
#[cfg(target_arch = "wasm32")]
fn main() {}
