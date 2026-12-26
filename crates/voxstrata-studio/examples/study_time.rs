//! How Build mode keeps up in a real window: from a click on Run to the first time in the views,
//! the frames while a number is typed beside the result, and from a key press to the message of
//! the check. What `docs/results/m3-performance.md` records.
//!
//! `cargo run --release -p voxstrata-studio --example study_time -- <study.json> <simulator>
//! <folder of runs> [<seconds>] [<picture.png>]` runs the study once and prints a line of JSON per
//! measurement. The study needs a field with a number at `/fields/0/diffusion`; the folder of runs
//! is made where it is not there, and keeps the run.
//!
//! The window draws without a pause while it is measured, so that a frame that is late shows. The
//! keys are given to the window as the system gives them: one press and its text.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use serde_json::json;
use voxstrata_studio::StudioApp;
use voxstrata_studio::builder::run::Phase;
use voxstrata_studio::settings::Settings;

/// The number that is typed in, as a place in the study.
const FIELD: &str = "/fields/0/diffusion";

/// The time between two keys while frames are measured: ten keys a second.
const KEY_EVERY: Duration = Duration::from_millis(100);

/// How many changes to and from an error are timed.
const CHANGES: usize = 60;

/// The rest between a message and the next key.
const REST: Duration = Duration::from_millis(250);

/// How long any step may take.
const STEP: Duration = Duration::from_secs(900);

/// What the window does now.
enum Step {
    /// The study opens and is checked.
    Open,
    /// Run was clicked: until the first time is drawn, then until the run ended.
    Run {
        clicked: Instant,
        going: Option<f64>,
        store: Option<f64>,
        first: Option<f64>,
    },
    /// The field of [`FIELD`] is shown, and gets the focus.
    Focus { since: Instant, then: Next },
    /// Keys are typed and every frame is timed.
    Type {
        since: Instant,
        turned: bool,
        frames: Vec<f64>,
        keys: usize,
        next: Instant,
    },
    /// One key makes the number wrong, the next right again.
    Answer {
        pressed: Option<Instant>,
        wrong: bool,
        next: Instant,
        ms: Vec<f64>,
    },
    /// All is measured.
    Done,
}

/// What follows once the field has the focus.
#[derive(Clone, Copy)]
enum Next {
    Type { turned: bool },
    Answer,
}

struct Measured {
    app: StudioApp,
    seconds: f64,
    picture: Option<PathBuf>,
    step: Step,
    step_since: Instant,
    /// The start of the frame before.
    last: Option<Instant>,
    /// What the next frame gets.
    events: Vec<Event>,
}

fn key(key: Key, text: Option<&str>) -> Vec<Event> {
    let press = |pressed| Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let mut events = vec![press(true)];
    events.extend(text.map(|text| Event::Text(text.to_owned())));
    events.push(press(false));
    events
}

fn quantiles(mut ms: Vec<f64>) -> serde_json::Value {
    ms.sort_by(f64::total_cmp);
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    json!({ "p50": at(0.5), "p90": at(0.9), "p99": at(0.99), "max": at(1.0), "n": ms.len() })
}

/// The most memory the process had, MiB (VmHWM; Linux alone).
fn peak_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    let kib: f64 = line.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kib / 1024.0)
}

/// Saves what the window shows to `path`, where one was given.
fn keep_picture(ctx: &egui::Context, path: Option<PathBuf>) {
    let Some(path) = path else { return };
    ctx.request_screenshot(move |shot| {
        let [w, h] = shot.resolution().map(|n| n as u32);
        let bytes = shot.pixels().iter().flat_map(|p| p.to_array()).collect();
        if let Some(picture) = image::RgbaImage::from_raw(w, h, bytes)
            && let Err(e) = picture.save(&path)
        {
            eprintln!("{}: {e}", path.display());
        }
    });
}

impl Measured {
    fn go(&mut self, step: Step) {
        self.step = step;
        self.step_since = Instant::now();
    }

    /// Shows the field, for what is `then` typed in it.
    fn focus(&mut self, then: Next) {
        self.app.show_in_study_at(FIELD);
        let since = Instant::now();
        self.go(Step::Focus { since, then });
    }

    /// Looks at what the frame just drawn shows, and says what the next one gets.
    fn follow(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let since = |t: Instant| (now - t).as_secs_f64();
        assert!(
            self.step_since.elapsed() < STEP,
            "the window did not get on: {}",
            self.app.unsettled()
        );
        let errors = self.app.builder().and_then(|b| b.errors());
        let settled = self.app.settled();
        let size = ctx.input(|i| i.viewport_rect().size() * i.pixels_per_point);
        match &mut self.step {
            Step::Open => {
                let run = egui::Id::unique("build-run-button");
                let button = ctx.data(|d| d.get_temp::<egui::Rect>(run));
                let (Some(button), true, Some(0)) = (button, settled, errors) else {
                    return;
                };
                // (Run is off until the simulator and the compiler are found)
                if since(self.step_since) < 3.0 {
                    return;
                }
                println!("{}", json!({ "window_px": [size.x, size.y] }));
                self.click(button.center());
                self.go(Step::Run {
                    clicked: now,
                    going: None,
                    store: None,
                    first: None,
                });
            }
            Step::Run {
                clicked,
                going,
                store,
                first,
            } => {
                let at = since(*clicked);
                let Some(run) = self.app.study_run() else {
                    return;
                };
                if run.goes() && going.is_none() {
                    *going = Some(at);
                }
                if run.store.is_some() && store.is_none() {
                    *store = Some(at);
                }
                let drawn = settled && self.app.times_written().unwrap_or(0) > 0;
                if drawn && first.is_none() {
                    *first = Some(at);
                }
                if let (Phase::Ended(end), true) = (&run.state, settled && first.is_some()) {
                    println!(
                        "{}",
                        json!({
                            "run": format!("{end:?}"),
                            "folder": run.folder,
                            "from_the_click_s": {
                                "started": going, "store_told": store,
                                "first_time_drawn": first, "ended_and_drawn": at,
                            },
                            "peak_rss_mib": peak_mib(),
                        })
                    );
                    self.focus(Next::Type { turned: false });
                }
            }
            Step::Focus { since: shown, then } => {
                if since(*shown) < 1.0 || !settled {
                    return;
                }
                let then = *then;
                // (the cursor at the end of the number, whatever was selected)
                self.events.extend(key(Key::End, None));
                let next = now + KEY_EVERY;
                match then {
                    Next::Type { turned } => {
                        if turned {
                            self.app.set_all_3d();
                            self.app.turn_for(self.seconds + 1.0);
                        }
                        self.go(Step::Type {
                            since: now,
                            turned,
                            frames: Vec::new(),
                            keys: 0,
                            next,
                        });
                    }
                    Next::Answer => self.go(Step::Answer {
                        pressed: None,
                        wrong: false,
                        next: now + REST,
                        ms: Vec::new(),
                    }),
                }
            }
            Step::Type {
                since: began,
                turned,
                frames,
                keys,
                next,
            } => {
                if let Some(last) = self.last {
                    frames.push((now - last).as_secs_f64() * 1e3);
                }
                let turned = *turned;
                if since(*began) >= self.seconds && *keys % 2 == 0 {
                    let fps = frames.len() as f64 / since(*began);
                    println!(
                        "{}",
                        json!({
                            "typing_beside_a_result": true, "views_turn": turned,
                            "seconds": since(*began), "keys": *keys, "fps": fps,
                            "frame_ms": quantiles(std::mem::take(frames)),
                            "value": self.app.builder().and_then(|b| {
                                b.doc.value(voxstrata_doc::command::Part::Study).pointer(FIELD).cloned()
                            }),
                        })
                    );
                    // (a result one voxel thick has no 3D view to turn)
                    let dims = self.app.report()["grid"]["dims"].clone();
                    let turns = dims
                        .as_array()
                        .is_some_and(|dims| dims.iter().all(|n| n.as_u64() > Some(1)));
                    let then = match turns && !turned {
                        true => Next::Type { turned: true },
                        false => Next::Answer,
                    };
                    self.focus(then);
                } else if now >= *next {
                    *next = now + KEY_EVERY;
                    let typed = match *keys % 2 {
                        0 => key(Key::Num5, Some("5")),
                        _ => key(Key::Backspace, None),
                    };
                    *keys += 1;
                    self.events.extend(typed);
                }
            }
            Step::Answer {
                pressed,
                wrong,
                next,
                ms,
            } => {
                if let Some(at) = *pressed {
                    // (the messages are drawn in the frame that has the count)
                    let arrived = errors.is_some_and(|n| (n > 0) == *wrong);
                    if arrived {
                        ms.push((now - at).as_secs_f64() * 1e3);
                        *pressed = None;
                        *next = now + REST;
                        // (of the last wrong number: only the change back is timed after it)
                        if *wrong && ms.len() + 1 == CHANGES {
                            keep_picture(ctx, self.picture.take());
                        }
                    }
                    return;
                }
                if ms.len() >= CHANGES {
                    println!(
                        "{}",
                        json!({ "key_to_message_ms": quantiles(std::mem::take(ms)), "peak_rss_mib": peak_mib() })
                    );
                    self.go(Step::Done);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if now >= *next {
                    *wrong = !*wrong;
                    self.events.extend(key(Key::Home, None));
                    // (the time counts from here to the end of the frame that shows the answer)
                    self.events.extend(match *wrong {
                        true => key(Key::Minus, Some("-")),
                        false => key(Key::Delete, None),
                    });
                    *pressed = Some(now);
                }
            }
            Step::Done => {}
        }
    }

    fn click(&mut self, at: Pos2) {
        self.events.push(Event::PointerMoved(at));
        for pressed in [true, false] {
            self.events.push(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
    }
}

impl eframe::App for Measured {
    fn on_exit(&mut self) {
        self.app.on_exit();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);
        raw.focused = true;
        raw.events
            .retain(|e| !matches!(e, Event::WindowFocused(false)));
        raw.events.append(&mut self.events);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(ctx, frame);
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        self.app.output_hook(ctx, output);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
        let ctx = ui.ctx().clone();
        self.follow(&ctx);
        self.last = Some(Instant::now());
        ctx.request_repaint();
    }
}

fn main() -> eframe::Result {
    let _finish = voxstrata_studio::ending::FinishOnDrop;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [study, simulator, runs, rest @ ..] = args.as_slice() else {
        eprintln!(
            "study_time <study.json> <simulator> <folder of runs> [<seconds>] [<picture.png>]"
        );
        std::process::exit(2);
    };
    let seconds = rest.first().and_then(|s| s.parse().ok()).unwrap_or(15.0);
    let picture = rest.get(1).map(PathBuf::from);
    let runs = PathBuf::from(runs);
    std::fs::create_dir_all(&runs).expect("the folder of runs");
    let settings = Settings {
        simulator: Some(PathBuf::from(simulator)),
        runs: Some(runs),
        ..Settings::default()
    };
    let mut options = voxstrata_studio::native_options();
    options.viewport = options.viewport.with_inner_size([2560.0, 1440.0]);
    options.persist_window = false;
    let kept = std::env::temp_dir().join(format!("study-time-{}.ron", std::process::id()));
    options.persistence_path = Some(kept.clone());
    let study = study.clone();
    let ran = eframe::run_native(
        "Voxstrata Studio",
        options,
        Box::new(move |cc| {
            // (without a folder for its settings the window keeps them to itself)
            let mut app = StudioApp::launch(cc, Some(&study), None)?;
            app.set_settings(settings);
            Ok(Box::new(Measured {
                app,
                seconds,
                picture,
                step: Step::Open,
                step_since: Instant::now(),
                last: None,
                events: Vec::new(),
            }))
        }),
    );
    let _ = std::fs::remove_file(kept);
    ran
}
