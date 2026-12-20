//! About this run: the record a voxel run keeps of itself in its store (`provenance` of the
//! result/5 attributes), section by section as voxstrata-viewer's run record shows it: the input
//! files, the run, its runtimes, the engine, the voxels, the composition of the tissue, the
//! machine and the settings as run. Each section is read on its own: a damaged one says so while
//! the others show; one the record lacks is not recorded. A store without a record has none.

use std::collections::BTreeMap;

use contracts::{
    CompositionRecord, DeviceChoice, EngineRecord, InfrastructureRecord, InputFile, Precision,
    RunRecord, RuntimesRecord, SimulationRecord, VoxelDevice, VoxelsRecord,
};
use egui::{RichText, Ui};
use serde::de::DeserializeOwned;
use serde_json::Value;
use voxstrata_doc::format::{NBSP, format_count, format_number};
use voxstrata_ui::{text, theme, weight};

/// The title of the dialog and of the button which opens it.
pub const TITLE: &str = "About this run";

/// What a section the record lacks says.
pub const NOT_RECORDED: &str = "Not recorded.";

/// `bytes` in binary units to 3 digits (`2.00 GiB`).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1023.5 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes}{NBSP}B")
    } else {
        format!("{}{NBSP}{}", format_number(v, 3), UNITS[unit])
    }
}

/// A wall time: `3.00 s` below a minute, then `3 min 05 s`, then `1 h 02 min`.
pub fn format_duration(s: f64) -> String {
    if !s.is_finite() {
        return String::new();
    }
    if s < 59.995 {
        return format!("{}{NBSP}s", format_number(s, 3));
    }
    let whole = s.round() as u64;
    if whole < 3600 {
        format!("{} min {:02} s", whole / 60, whole % 60)
    } else {
        let minutes = (s / 60.0).round() as u64;
        format!("{} h {:02} min", minutes / 60, minutes % 60)
    }
}

/// The seconds since 1970 of an RFC 3339 time in UTC (`2026-12-09T13:57:32Z`, maybe with a
/// fraction or an offset); none for another text.
pub fn rfc3339_seconds(t: &str) -> Option<f64> {
    let b = t.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi) = (num(11..13)?, num(14..16)?);
    let mut rest = t.get(17..)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    let sec: f64 = rest[..end].parse().ok()?;
    rest = &rest[end..];
    let offset = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let oh: i64 = rest.get(1..3)?.parse().ok()?;
            let om: i64 = rest.get(4..6)?.parse().ok()?;
            sign * (oh * 3600 + om * 60)
        }
    };
    // days from 1970-01-01 of a date of the proleptic Gregorian calendar
    let (y, m) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + h * 3600 + mi * 60 - offset) as f64 + sec)
}

/// A time of the record as shown: `2026-12-09 13:57:32 UTC`.
pub fn format_utc(t: &str) -> String {
    match (rfc3339_seconds(t), t.get(..19)) {
        (Some(_), Some(head)) if t.ends_with(['Z', 'z']) => {
            format!("{} UTC", head.replace(['T', 't'], " "))
        }
        _ => t.to_owned(),
    }
}

/// The words of a device.
fn device(d: VoxelDevice) -> &'static str {
    match d {
        VoxelDevice::Cpu => "CPU",
        VoxelDevice::Cuda => "CUDA",
    }
}

/// What was used, with what was asked for where it differs (`CUDA (asked for auto)`).
fn device_text(used: VoxelDevice, asked: DeviceChoice) -> String {
    let same = matches!(
        (used, asked),
        (VoxelDevice::Cpu, DeviceChoice::Cpu) | (VoxelDevice::Cuda, DeviceChoice::Cuda)
    );
    let asked = match asked {
        DeviceChoice::Auto => "auto",
        DeviceChoice::Cpu => "the CPU",
        DeviceChoice::Cuda => "CUDA",
    };
    if same {
        device(used).to_owned()
    } else {
        format!("{} (asked for {asked})", device(used))
    }
}

fn precision(p: Precision) -> &'static str {
    match p {
        Precision::Single => "single",
        Precision::Double => "double",
    }
}

/// A command line as a shell takes it: words with a space or a quote quoted.
fn shell_line(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            if !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./=:,@+%".contains(c))
            {
                w.clone()
            } else {
                format!("'{}'", w.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A volume in um^3 as shown.
fn um3(v: f64) -> String {
    format!("{}{NBSP}µm³", format_number(v, 3))
}

/// The phases of a run in the order they run, then the others by name (not the total).
fn phases(p: &BTreeMap<String, f64>) -> Vec<(&str, f64)> {
    const ORDER: [&str; 7] = [
        "setup",
        "perfusion",
        "bile",
        "transport",
        "cells",
        "observation",
        "output",
    ];
    let mut out: Vec<(&str, f64)> = ORDER
        .iter()
        .filter_map(|&n| p.get_key_value(n).map(|(k, &v)| (k.as_str(), v)))
        .collect();
    out.extend(
        p.iter()
            .filter(|(k, _)| !ORDER.contains(&k.as_str()) && k.as_str() != "total")
            .map(|(k, &v)| (k.as_str(), v)),
    );
    out
}

/// The facts of a section: its names on the left, their values on the right.
fn facts(ui: &mut Ui, id: &str, rows: &[(&str, String)]) {
    let t = theme(ui.ctx());
    egui::Grid::new(("about-facts", id))
        .num_columns(2)
        .spacing([16.0, 4.0])
        .min_col_width(96.0)
        .show(ui, |ui| {
            for (name, value) in rows {
                ui.label(RichText::new(*name).color(t.palette.muted));
                ui.add(egui::Label::new(value.as_str()).wrap());
                ui.end_row();
            }
        });
}

/// A table: its heads, then its rows.
fn table(ui: &mut Ui, id: &str, heads: &[&str], rows: &[Vec<String>]) {
    let t = theme(ui.ctx());
    egui::Grid::new(("about-table", id))
        .num_columns(heads.len())
        .spacing([16.0, 4.0])
        .striped(false)
        .show(ui, |ui| {
            for head in heads {
                ui.label(
                    RichText::new(*head)
                        .color(t.palette.muted)
                        .size(t.text.small),
                );
            }
            ui.end_row();
            for row in rows {
                for cell in row {
                    ui.label(cell);
                }
                ui.end_row();
            }
        });
}

/// A section: its title, then its body from the record's part `key` read as `T`; not recorded
/// where the record lacks it, damaged where it reads as no `T`.
fn part<T: DeserializeOwned>(
    ui: &mut Ui,
    record: &Value,
    key: &str,
    title: &str,
    body: impl FnOnce(&mut Ui, T),
) {
    let t = theme(ui.ctx());
    ui.add_space(10.0);
    ui.label(text(title, weight::SEMIBOLD).size(t.text.body));
    ui.add_space(2.0);
    match record.get(key) {
        None | Some(Value::Null) => {
            ui.label(RichText::new(NOT_RECORDED).color(t.palette.muted));
        }
        Some(v) => match serde_json::from_value::<T>(v.clone()) {
            Ok(v) => body(ui, v),
            Err(e) => {
                ui.label(
                    RichText::new(format!("This section of the record is damaged: {e}."))
                        .color(t.palette.error),
                );
            }
        },
    }
}

fn simulation(ui: &mut Ui, s: SimulationRecord) {
    let row = |input: &str, f: &InputFile| {
        vec![
            input.to_owned(),
            f.name.clone(),
            format_bytes(f.bytes),
            f.sha256.chars().take(16).collect(),
            if f.stored.is_some() {
                "stored".to_owned()
            } else {
                "not stored".to_owned()
            },
        ]
    };
    let mut rows = vec![row("Study", &s.study), row("Scene", &s.scene)];
    if let Some(f) = &s.vessels {
        rows.push(row("Vessel set", f));
    }
    if let Some(f) = &s.cell_model {
        rows.push(row("Cell model", f));
    }
    table(
        ui,
        "inputs",
        &["Input", "File", "Size", "SHA-256", "Copy"],
        &rows,
    );
}

fn run(ui: &mut Ui, r: RunRecord) {
    let wall = r
        .ended_utc
        .as_deref()
        .and_then(|end| Some(rfc3339_seconds(end)? - rfc3339_seconds(&r.started_utc)?));
    let precision_text = if r.precision_used == r.precision_requested {
        precision(r.precision_used).to_owned()
    } else {
        format!(
            "{} (asked for {})",
            precision(r.precision_used),
            precision(r.precision_requested)
        )
    };
    facts(
        ui,
        "run",
        &[
            ("Started", format_utc(&r.started_utc)),
            (
                "Ended",
                r.ended_utc
                    .as_deref()
                    .map_or_else(|| "not yet".to_owned(), format_utc),
            ),
            ("Wall time", wall.map(format_duration).unwrap_or_default()),
            ("Threads", r.threads.to_string()),
            ("Processes", r.ranks.to_string()),
            ("Device", device_text(r.device_used, r.device_requested)),
            ("Precision", precision_text),
        ],
    );
    ui.add_space(4.0);
    let line = shell_line(&r.command);
    let response = ui.add(
        egui::Label::new(
            RichText::new(&line)
                .monospace()
                .size(theme(ui.ctx()).text.small),
        )
        .wrap(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &line));
}

fn runtimes(ui: &mut Ui, r: Option<RuntimesRecord>) {
    let t = theme(ui.ctx());
    let Some(r) = r else {
        ui.label(RichText::new("Not recorded: the run has not ended.").color(t.palette.muted));
        return;
    };
    let shown = phases(&r.phases);
    let longest = shown.iter().fold(0.0_f64, |m, &(_, v)| m.max(v));
    egui::Grid::new("about-phases")
        .num_columns(3)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for (name, s) in &shown {
                ui.label(RichText::new(*name).color(t.palette.muted));
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(120.0, 10.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, t.palette.control);
                let share = if longest > 0.0 {
                    (s / longest) as f32
                } else {
                    0.0
                };
                let mut bar = rect;
                bar.set_width((rect.width() * share).max(1.0));
                ui.painter().rect_filled(bar, 2.0, t.palette.accent);
                ui.label(format_duration(*s));
                ui.end_row();
            }
        });
    if !r.batches.is_empty() {
        ui.add_space(6.0);
        let rows: Vec<Vec<String>> = r
            .batches
            .iter()
            .map(|b| {
                vec![
                    b.fields.join(", "),
                    format_duration(b.plan_s),
                    format_duration(b.steps_s),
                    format_duration(b.output_s),
                ]
            })
            .collect();
        table(ui, "batches", &["Fields", "Plan", "Steps", "Output"], &rows);
    }
    let mut memory: Vec<(String, String)> = Vec::new();
    if let Some(b) = r.host_peak_bytes {
        memory.push((
            "Host memory".to_owned(),
            format!("{} at its peak", format_bytes(b)),
        ));
    }
    for (i, &b) in r.device_peak_bytes.iter().enumerate() {
        memory.push((
            format!("GPU {i} memory"),
            format!("{} at its peak", format_bytes(b)),
        ));
    }
    if !memory.is_empty() {
        ui.add_space(6.0);
        let rows: Vec<(&str, String)> = memory
            .iter()
            .map(|(n, v)| (n.as_str(), v.clone()))
            .collect();
        facts(ui, "memory", &rows);
    }
}

fn engine(ui: &mut Ui, e: EngineRecord) {
    let commit = match (&e.commit, e.dirty) {
        (Some(c), Some(true)) => format!("{}, with changes beyond it", &c[..c.len().min(12)]),
        (Some(c), _) => c[..c.len().min(12)].to_owned(),
        (None, _) => "unknown".to_owned(),
    };
    facts(
        ui,
        "engine",
        &[
            ("Version", e.version),
            ("Commit", commit),
            ("Build", e.profile),
            ("Compiler", e.rustc),
            (
                "CUDA",
                if e.cuda {
                    "built with CUDA"
                } else {
                    "built without CUDA"
                }
                .to_owned(),
            ),
        ],
    );
}

fn voxels(ui: &mut Ui, v: VoxelsRecord) {
    let [x, y, z] = v.dims;
    let extent = v
        .dims
        .map(|d| format_number(d as f64 * v.voxel_um / 1000.0, 3));
    let corner = v.min_um.map(|c| format_number(c, 3));
    let mut rows = vec![
        (
            "Voxels".to_owned(),
            format!("{} ({x} × {y} × {z})", format_count(v.voxels)),
        ),
        (
            "Voxel edge".to_owned(),
            format!("{}{NBSP}µm", format_number(v.voxel_um, 3)),
        ),
        (
            "Extent".to_owned(),
            format!("{} × {} × {}{NBSP}mm", extent[0], extent[1], extent[2]),
        ),
        (
            "Corner".to_owned(),
            format!("{}, {}, {}{NBSP}µm", corner[0], corner[1], corner[2]),
        ),
    ];
    for (i, [a, b, c]) in v.levels.iter().enumerate() {
        rows.push((format!("Level {i}"), format!("{a} × {b} × {c}")));
    }
    let rows: Vec<(&str, String)> = rows.iter().map(|(n, v)| (n.as_str(), v.clone())).collect();
    facts(ui, "voxels", &rows);
}

fn composition(ui: &mut Ui, c: CompositionRecord) {
    let none = || "none".to_owned();
    facts(
        ui,
        "composition",
        &[
            (
                "Tissue",
                format!("{} voxels", format_count(c.tissue_voxels)),
            ),
            ("Tissue volume", um3(c.tissue_um3)),
            ("Blood volume", um3(c.blood_um3)),
            ("Bile volume", c.bile_um3.map_or_else(none, um3)),
            (
                "Secreting voxels",
                c.secreting_voxels.map_or_else(none, format_count),
            ),
            ("Held voxels", format_count(c.held_voxels)),
        ],
    );
    let trees: std::collections::BTreeSet<&String> = c
        .pieces
        .keys()
        .chain(c.terminals.keys())
        .chain(c.roots.keys())
        .chain(c.lumen_um3.keys())
        .collect();
    if !trees.is_empty() {
        ui.add_space(6.0);
        let count = |m: &BTreeMap<String, u64>, k: &String| {
            m.get(k).map(|&n| format_count(n)).unwrap_or_default()
        };
        let rows: Vec<Vec<String>> = trees
            .into_iter()
            .map(|k| {
                vec![
                    k.clone(),
                    count(&c.pieces, k),
                    count(&c.terminals, k),
                    count(&c.roots, k),
                    c.lumen_um3.get(k).map(|&v| um3(v)).unwrap_or_default(),
                ]
            })
            .collect();
        table(
            ui,
            "trees",
            &["Tree", "Pieces", "Terminals", "Roots", "Lumen"],
            &rows,
        );
    }
}

fn infrastructure(ui: &mut Ui, i: InfrastructureRecord) {
    let mut rows = vec![
        ("Host".to_owned(), i.host),
        ("System".to_owned(), i.os),
        ("Kernel".to_owned(), i.kernel),
        (
            "CPU".to_owned(),
            format!("{}, {} logical CPUs", i.cpu, i.cores),
        ),
        (
            "Memory".to_owned(),
            if i.memory_bytes > 0 {
                format_bytes(i.memory_bytes)
            } else {
                "unknown".to_owned()
            },
        ),
    ];
    for d in i.devices {
        let [major, minor] = d.compute_capability;
        rows.push((
            format!("GPU {}", d.index),
            format!(
                "{}, compute {major}.{minor}, {}",
                d.name,
                format_bytes(d.memory_bytes)
            ),
        ));
        if let Some(bus) = d.pci_bus_id {
            rows.push(("PCI bus".to_owned(), bus));
        }
        if let Some(uuid) = d.uuid {
            rows.push(("UUID".to_owned(), uuid));
        }
        rows.push(("Driver".to_owned(), d.driver));
    }
    let rows: Vec<(&str, String)> = rows.iter().map(|(n, v)| (n.as_str(), v.clone())).collect();
    facts(ui, "infrastructure", &rows);
}

fn settings(ui: &mut Ui, s: Value) {
    let t = theme(ui.ctx());
    ui.label(
        RichText::new("The study as the run loaded it, its defaults filled in.")
            .color(t.palette.muted),
    );
    egui::CollapsingHeader::new("The settings (JSON)")
        .id_salt("about-settings")
        .show(ui, |ui| {
            let json = serde_json::to_string_pretty(&s).unwrap_or_default();
            ui.add(
                egui::Label::new(RichText::new(json).monospace().size(t.text.small))
                    .selectable(true),
            );
        });
}

/// The record `record` of the store `store` in a dialog while `open`; Escape, a click beside it
/// or its close button close it.
pub fn show(ctx: &egui::Context, open: &mut bool, store: &str, record: &Value) {
    if !*open {
        return;
    }
    let t = theme(ctx);
    let height = (ctx.content_rect().height() - 96.0).max(240.0);
    let response =
        voxstrata_ui::widgets::dialog(ctx, egui::Id::unique("about-this-run")).show(ctx, |ui| {
            ui.set_width(720.0);
            let mut close = false;
            ui.horizontal(|ui| {
                ui.label(text(TITLE, weight::SEMIBOLD).size(t.text.title));
                ui.label(
                    RichText::new(store)
                        .color(t.palette.muted)
                        .size(t.text.title),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = voxstrata_ui::widgets::icon_button(
                        ui,
                        voxstrata_ui::icons::X,
                        "Close",
                        Some("Esc"),
                    )
                    .clicked();
                });
            });
            egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    part(ui, record, "simulation", "Simulation", simulation);
                    ui.columns(2, |columns| {
                        let [left, right] = columns else {
                            return;
                        };
                        part(left, record, "run", "Run", run);
                        part(left, record, "runtimes", "Runtimes", runtimes);
                        part(left, record, "engine", "Engine", engine);
                        part(right, record, "voxels", "Voxels", voxels);
                        part(right, record, "composition", "Composition", composition);
                        part(
                            right,
                            record,
                            "infrastructure",
                            "Infrastructure",
                            infrastructure,
                        );
                    });
                    part(ui, record, "settings", "Settings", settings);
                });
            close
        });
    if response.inner || response.should_close() {
        *open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_sizes_read_as_the_viewer_writes_them() {
        assert_eq!(format_duration(3.0), "3.00\u{a0}s");
        assert_eq!(format_duration(210.0), "3 min 30 s");
        assert_eq!(format_duration(65.0), "1 min 05 s");
        assert_eq!(format_duration(3720.0), "1 h 02 min");
        assert_eq!(format_bytes(2 << 30), "2.00\u{a0}GiB");
        assert_eq!(format_bytes(512), "512\u{a0}B");
        assert_eq!(
            format_utc("2026-12-09T13:57:32Z"),
            "2026-12-09 13:57:32 UTC"
        );
        let a = rfc3339_seconds("2026-12-09T13:57:32Z").unwrap();
        let b = rfc3339_seconds("2026-12-09T15:01:02.5+01:00").unwrap();
        assert_eq!(b - a, 210.5);
        assert_eq!(rfc3339_seconds("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(shell_line(&["a b".into(), "c".into()]), "'a b' c");
    }
}
