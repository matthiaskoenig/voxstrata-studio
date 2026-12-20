//! The `voxstrata-batch` command line: `render` and `movie` of a document.
//!
//! ```text
//! voxstrata-batch render doc.json -o out.png [--size WxH] [--time T]
//! voxstrata-batch movie doc.json -o out.mp4 [--size WxH] [--times A:B] [--fps N]
//! common: [--adapter N|name] [--json]; voxstrata-batch adapters
//! ```
//!
//! Exit codes: 0 done, 1 failed, 2 a bad command line or document (the message names the
//! field).

use std::path::PathBuf;
use std::process::ExitCode;

use voxstrata_batch::{BatchError, MovieOutput};

const USAGE: &str = "usage:
  voxstrata-batch render doc.json -o out.png [--size WxH] [--time T] [--adapter N|name] [--json]
  voxstrata-batch movie doc.json -o out.mp4 [--size WxH] [--times A:B] [--fps N] [--adapter N|name] [--json]
  voxstrata-batch adapters";

/// The picture's size when none is asked for.
const DEFAULT_SIZE: [u32; 2] = [1280, 720];

struct Args {
    command: String,
    doc: PathBuf,
    out: PathBuf,
    size: [u32; 2],
    time: Option<f64>,
    times: Option<(u32, u32)>,
    fps: u32,
    adapter: Option<String>,
    json: bool,
}

/// A bad command line: what was wrong.
fn parse(args: &[String]) -> Result<Args, String> {
    let mut it = args.iter();
    let command = it.next().cloned().ok_or("a command: render or movie")?;
    if command != "render" && command != "movie" {
        return Err(format!(
            "{command}: not a command (render, movie, adapters)"
        ));
    }
    let mut a = Args {
        command,
        doc: PathBuf::new(),
        out: PathBuf::new(),
        size: DEFAULT_SIZE,
        time: None,
        times: None,
        fps: 10,
        adapter: None,
        json: false,
    };
    let mut doc = None;
    let mut out = None;
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name}: a value"));
        match arg.as_str() {
            "-o" | "--output" => out = Some(PathBuf::from(value("-o")?)),
            "--size" => {
                let v = value("--size")?;
                let (w, h) = v.split_once(['x', 'X']).ok_or(format!("--size {v}: WxH"))?;
                a.size = [
                    w.parse().map_err(|_| format!("--size {v}: WxH"))?,
                    h.parse().map_err(|_| format!("--size {v}: WxH"))?,
                ];
            }
            "--time" => {
                let v = value("--time")?;
                a.time = Some(v.parse().map_err(|_| format!("--time {v}: a time"))?);
            }
            "--times" => {
                let v = value("--times")?;
                let (from, to) = v.split_once(':').ok_or(format!("--times {v}: A:B"))?;
                a.times = Some((
                    from.parse().map_err(|_| format!("--times {v}: A:B"))?,
                    to.parse().map_err(|_| format!("--times {v}: A:B"))?,
                ));
            }
            "--fps" => {
                let v = value("--fps")?;
                a.fps = v.parse().map_err(|_| format!("--fps {v}: a number"))?;
            }
            "--adapter" => a.adapter = Some(value("--adapter")?),
            "--json" => a.json = true,
            other if other.starts_with('-') => return Err(format!("{other}: not an option")),
            other if doc.is_none() => doc = Some(PathBuf::from(other)),
            other => return Err(format!("{other}: one document only")),
        }
    }
    a.doc = doc.ok_or("a document (doc.json)")?;
    a.out = out.ok_or("-o: where to write")?;
    Ok(a)
}

/// Say `event` (a JSON object) on its own line when `json`, else `text`.
fn say(json: bool, event: serde_json::Value, text: &str) {
    if json {
        println!("{event}");
    } else if !text.is_empty() {
        println!("{text}");
    }
}

fn run(a: &Args) -> Result<PathBuf, BatchError> {
    let doc = voxstrata_batch::read_document(&a.doc)?;
    pollster::block_on(async {
        let gpu = voxstrata_batch::gpu(a.adapter.as_deref()).await?;
        if a.command == "render" {
            say(
                a.json,
                serde_json::json!({ "event": "frame", "index": 1, "of": 1 }),
                "",
            );
            let picture = voxstrata_batch::render(&gpu, &doc, a.size, a.time).await?;
            picture
                .save(&a.out)
                .map_err(|e| BatchError::Output(format!("{}: {e}", a.out.display())))?;
            Ok(a.out.clone())
        } else {
            let times = a.times.map_or(0..=u32::MAX, |(from, to)| from..=to);
            let json = a.json;
            let mut progress = |index: usize, of: usize| {
                say(
                    json,
                    serde_json::json!({ "event": "frame", "index": index, "of": of }),
                    &format!("frame {index} of {of}"),
                );
            };
            let made =
                voxstrata_batch::movie(&gpu, &doc, a.size, times, a.fps, &a.out, &mut progress)
                    .await?;
            Ok(match made {
                MovieOutput::Mp4(path) | MovieOutput::Frames(path) => path,
            })
        }
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(
        args.first().map(String::as_str),
        Some("--help" | "-h" | "help")
    ) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.first().map(String::as_str) == Some("adapters") {
        for (i, name) in pollster::block_on(voxstrata_batch::adapters())
            .iter()
            .enumerate()
        {
            println!("{i}: {name}");
        }
        return ExitCode::SUCCESS;
    }
    let json = args.iter().any(|a| a == "--json");
    let a = match parse(&args) {
        Ok(a) => a,
        Err(why) => {
            say(
                json,
                serde_json::json!({ "event": "error", "kind": "usage", "message": why }),
                "",
            );
            eprintln!("{why}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&a) {
        Ok(path) => {
            say(
                a.json,
                serde_json::json!({ "event": "done", "path": path }),
                &format!("wrote {}", path.display()),
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            let kind = match e {
                BatchError::Document(_) => "document",
                BatchError::Data(_) => "data",
                BatchError::Gpu(_) => "gpu",
                BatchError::NotSettled(_) => "not_settled",
                BatchError::Output(_) => "output",
            };
            say(
                a.json,
                serde_json::json!({ "event": "error", "kind": kind, "message": e.to_string() }),
                "",
            );
            eprintln!("{e}");
            if matches!(e, BatchError::Document(_)) {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
