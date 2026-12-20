//! `voxstrata-studio [<store> [<field>]]`: open a result store, or the synthetic field with
//! `--synthetic <edge>` (the default without a store); `--screenshot <png>` saves the window once
//! every brick arrived and closes it. A store may be an address (`http://host:port/...`): of a
//! store `voxstrata serve` serves, or of the server itself, whose stores and runs the window
//! lists; its token comes from the address (`#token=...`) or `VOXSTRATA_TOKEN`.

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
                     <store>: a directory, or the address of a store or of a server (voxstrata serve);\n\
                     \x20 a server's token: #token=<token> in its address, or VOXSTRATA_TOKEN\n\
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
            let app = app.with_time(time);
            Ok(Box::new(match screenshot {
                Some(path) => app.screenshot_when_settled(path),
                None => app,
            }))
        }),
    )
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
