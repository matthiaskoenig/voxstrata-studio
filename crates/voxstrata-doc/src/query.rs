//! A document as the voxstrata-viewer's URL holds it (its `docs/index.md`, "URL parameters"):
//! `result`, `store`, `vars`, `time`, `pins`, `slice`, `view`, `mode`, `cam`, `clip`, `side`,
//! `iso`, `budget`, `theme`, `trees`, `vop`, `wtrees`, `aop`, `plines`, `arrows`, `edges`,
//! `tags`, `flines`, `vectors`, `vstyle`, `vcolour` and `autoplay`.
//!
//! A panel's parameter (`view`, `mode`, `edges`, `tags`, `plines`, `arrows`, `flines`,
//! `vectors`, `vstyle`, `vcolour`) is one value for every panel, or one per panel joined by `;`,
//! an empty entry for the default. A value which is not known is shown as the default and said
//! in a [`Note`], in the viewer's words.

use crate::document::{
    Axis, CameraState, DEFAULT_BUDGET_MIB, Document, Iso, MAX_PINS, Mode3d, Note, Panel,
    PanelSettings, Side, Source, Theme, VectorOverlay, VesselColour, VesselStyle, ViewKind,
};

/// The value of a hex digit.
fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// `text` with its `%XX` escapes and `+` decoded, as a browser's `URLSearchParams` reads it.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h * 16 + l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` escaped for a query value: what would end or change it (`&`, `#`, `%`, `+`, `=`,
/// spaces, controls and non-ASCII) as `%XX`; the separators of the grammar stay as they are.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        let plain = b.is_ascii_alphanumeric() || b"-_.~:/,;!$'()*@?".contains(&b);
        if plain {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `v` to 0.1, as the viewer writes positions and the camera.
fn tenth(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    // -0 is written 0
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

/// A finite number of `text`.
fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The numbers of `text` joined by `,`; none where one is not a number.
fn numbers(text: &str) -> Option<Vec<f64>> {
    text.split(',').map(number).collect()
}

/// A switch: `1` on, `0` or empty off.
fn switch(text: &str) -> Option<bool> {
    match text {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

fn switch_text(on: bool) -> String {
    if on { "1" } else { "0" }.to_owned()
}

/// What a switch of another value says.
fn switch_note(what: &str, text: &str) -> String {
    format!("{what} {text} are neither 1 nor 0: they are off.")
}

/// An opacity, a share from 0 to 1.
fn opacity(text: &str) -> Option<f32> {
    number(text)
        .filter(|v| (0.0..=1.0).contains(v))
        .map(|v| v as f32)
}

/// An opacity to 0.01.
fn opacity_text(v: f32) -> String {
    format!("{}", (f64::from(v) * 100.0).round() / 100.0)
}

/// The values per panel of a panel's parameter `text` for `n` panels: `None` is the default.
/// What `read` does not take is said by `note_of`; entries beyond the panels are said too.
fn per_panel<T: Clone>(
    text: Option<&str>,
    n: usize,
    what: &str,
    read: impl Fn(&str) -> Option<T>,
    note_of: impl Fn(&str) -> String,
    notes: &mut Vec<Note>,
) -> Vec<Option<T>> {
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        return vec![None; n];
    };
    let mut read_one = |part: &str| {
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        let value = read(part);
        if value.is_none() {
            notes.push(Note::new(note_of(part)));
        }
        value
    };
    if !text.contains(';') {
        let value = read_one(text);
        return vec![value; n];
    }
    let parts: Vec<&str> = text.split(';').collect();
    let mut values: Vec<Option<T>> = parts.iter().take(n).map(|p| read_one(p)).collect();
    values.resize(n, None);
    if parts.len() > n && parts[n..].iter().any(|p| !p.trim().is_empty()) {
        notes.push(Note::new(format!(
            "{what} are of {} panels, not {n}: the others are left out.",
            parts.len()
        )));
    }
    values
}

/// A panel's parameter as the URL holds it: one value while every panel has it (none while that
/// is the default), else the panels' in their order.
fn write_per_panel(values: Vec<String>, default: &str) -> Option<String> {
    let first = values.first()?.clone();
    if values.iter().all(|v| *v == first) {
        return (first != default).then_some(first);
    }
    Some(values.join(";"))
}

/// The tags of a panel's entry: `none` for none.
fn tags(text: &str) -> Option<Option<Vec<String>>> {
    Some(Some(if text == "none" {
        Vec::new()
    } else {
        text.split(',')
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect()
    }))
}

fn tags_text(tags: &Option<Vec<String>>) -> String {
    match tags {
        None => String::new(),
        Some(t) if t.is_empty() => "none".to_owned(),
        Some(t) => t.join(","),
    }
}

fn vectors(text: &str) -> Option<VectorOverlay> {
    match text {
        "off" => Some(VectorOverlay::Off),
        "velocity" => Some(VectorOverlay::Velocity),
        _ => text
            .strip_prefix("flux.")
            .filter(|f| !f.is_empty())
            .map(|f| VectorOverlay::Flux(f.to_owned())),
    }
}

fn vectors_text(v: &VectorOverlay) -> String {
    match v {
        VectorOverlay::Off => "off".to_owned(),
        VectorOverlay::Velocity => "velocity".to_owned(),
        VectorOverlay::Flux(f) => format!("flux.{f}"),
    }
}

fn view_text(v: ViewKind) -> &'static str {
    match v {
        ViewKind::TwoD => "2d",
        ViewKind::ThreeD => "3d",
    }
}

fn mode_text(m: Mode3d) -> &'static str {
    match m {
        Mode3d::Cutaway => "cutaway",
        Mode3d::Iso => "iso",
        Mode3d::Volume => "volume",
    }
}

fn style_text(s: VesselStyle) -> &'static str {
    match s {
        VesselStyle::Tubes => "tubes",
        VesselStyle::Lines => "lines",
        VesselStyle::Off => "off",
    }
}

fn colour_text(c: VesselColour) -> &'static str {
    match c {
        VesselColour::Lumen => "lumen",
        VesselColour::Tree => "tree",
    }
}

fn axis_text(a: Axis) -> &'static str {
    match a {
        Axis::X => "x",
        Axis::Y => "y",
        Axis::Z => "z",
    }
}

fn iso_text(iso: &[Iso; 3]) -> String {
    iso.iter()
        .map(|i| match i {
            Iso::Auto => String::new(),
            Iso::Off => "off".to_owned(),
            Iso::At(v) => format!("{v}"),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// The iso levels of `text`, three per panel (`,`), the panels' joined by `;`.
fn iso_levels(text: &str, n: usize, notes: &mut Vec<Note>) -> Vec<[Iso; 3]> {
    let mut out = vec![[Iso::Auto; 3]; n];
    let panels: Vec<&str> = text.split(';').collect();
    for (p, part) in panels.iter().take(n).enumerate() {
        let entries: Vec<&str> = part.split(',').collect();
        for (k, entry) in entries.iter().take(3).enumerate() {
            let t = entry.trim();
            if t.is_empty() {
                continue;
            }
            out[p][k] = if t == "off" {
                Iso::Off
            } else if let Some(v) = number(t) {
                Iso::At(v as f32)
            } else {
                notes.push(Note::new(format!(
                    "The iso level {t} is not a number: the default level is shown."
                )));
                Iso::Auto
            };
        }
        if entries.len() > 3 {
            notes.push(Note::new(format!(
                "A panel has 3 iso levels, not {}: the others are left out.",
                entries.len()
            )));
        }
    }
    if panels.len() > n {
        notes.push(Note::new(format!(
            "The iso levels are of {} panels, not {n}: the others are left out.",
            panels.len()
        )));
    }
    out
}

/// The pinned points of `text` (`x,y,z;x,y,z`), the first [`MAX_PINS`] of three coordinates.
fn pins(text: &str, notes: &mut Vec<Note>) -> Vec<[f64; 3]> {
    let points: Vec<Vec<f64>> = text
        .split(';')
        .filter_map(|p| numbers(p.trim()))
        .filter(|p| p.len() == 2 || p.len() == 3)
        .collect();
    let (on, other): (Vec<Vec<f64>>, Vec<Vec<f64>>) =
        points.into_iter().partition(|p| p.len() == 3);
    if !other.is_empty() {
        let named: Vec<String> = other
            .iter()
            .map(|p| p.iter().map(|v| tenth(*v)).collect::<Vec<_>>().join(","))
            .collect();
        let result = format!("the result is 3D: {}.", named.join("; "));
        notes.push(Note::new(if other.len() == 1 {
            format!("A 2D point dropped, {result}")
        } else {
            format!("{} 2D points dropped, {result}", other.len())
        }));
    }
    if on.len() > MAX_PINS {
        notes.push(Note::new(format!(
            "At most {MAX_PINS} points: {} dropped.",
            on.len() - MAX_PINS
        )));
    }
    on.into_iter()
        .take(MAX_PINS)
        .map(|p| [p[0], p[1], p[2]])
        .collect()
}

impl Document {
    /// The document of the query `query` (with or without its `?`), and what it could not take.
    pub fn from_query(query: &str) -> (Document, Vec<Note>) {
        let query = query.strip_prefix('?').unwrap_or(query);
        let mut params: Vec<(String, String)> = Vec::new();
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let (k, v) = (decode(k), decode(v));
            params.retain(|(key, _)| *key != k);
            params.push((k, v));
        }
        let get = |key: &str| {
            params
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        let mut notes = Vec::new();
        let source = get("result")
            .filter(|u| !u.is_empty())
            .map(|url| Source::Store {
                url: url.to_owned(),
            })
            .or_else(|| {
                get("store")
                    .filter(|u| !u.is_empty())
                    .map(|url| Source::Server {
                        url: url.to_owned(),
                    })
            });
        let mut d = Document::new(source);
        let vars: Vec<String> = get("vars")
            .map(|v| {
                v.split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if !vars.is_empty() {
            d.panels = vars
                .into_iter()
                .map(|variable| Panel {
                    variable,
                    settings: PanelSettings::default(),
                })
                .collect();
        }
        let n = d.panels.len();
        let n_ = &mut notes;
        macro_rules! panel_param {
            ($key:literal, $what:expr, $read:expr, $note:expr, $field:ident) => {
                let values = per_panel(get($key), n, $what, $read, $note, n_);
                for (panel, value) in d.panels.iter_mut().zip(values) {
                    if let Some(v) = value {
                        panel.settings.$field = v;
                    }
                }
            };
        }
        panel_param!(
            "view",
            "The view",
            |t| match t {
                "2d" => Some(ViewKind::TwoD),
                "3d" => Some(ViewKind::ThreeD),
                _ => None,
            },
            |t| format!("The view {t} is not known: the 2D slice is shown."),
            view
        );
        panel_param!(
            "mode",
            "The 3D mode",
            |t| match t {
                "cutaway" => Some(Mode3d::Cutaway),
                "iso" => Some(Mode3d::Iso),
                "volume" => Some(Mode3d::Volume),
                _ => None,
            },
            |t| format!("The 3D mode {t} is not known: the cutaway is shown."),
            mode
        );
        panel_param!(
            "edges",
            "The edges",
            |t| switch(t).map(Some),
            |t| switch_note("The edges", t),
            edges
        );
        panel_param!(
            "tags",
            "The tags outlined",
            tags,
            |t| format!("The tags outlined {t} are not known."),
            tags
        );
        panel_param!(
            "plines",
            "The pressure lines",
            switch,
            |t| switch_note("The pressure lines", t),
            pressure_lines
        );
        panel_param!(
            "arrows",
            "The flow arrows",
            switch,
            |t| switch_note("The flow arrows", t),
            arrows
        );
        panel_param!(
            "flines",
            "The flow lines",
            switch,
            |t| switch_note("The flow lines", t),
            flow_lines
        );
        panel_param!(
            "vectors",
            "A panel's vectors",
            vectors,
            |t| format!(
                "A panel's vectors {t} is none of velocity, flux.<field>, off: none is shown."
            ),
            vectors
        );
        panel_param!(
            "vstyle",
            "A panel's vessel style",
            |t| match t {
                "tubes" => Some(VesselStyle::Tubes),
                "lines" => Some(VesselStyle::Lines),
                "off" => Some(VesselStyle::Off),
                _ => None,
            },
            |t| format!("A panel's vessel style {t} is none of tubes, lines, off: tubes is shown."),
            vessel_style
        );
        panel_param!(
            "vcolour",
            "A panel's vessel colour",
            |t| match t {
                "lumen" => Some(VesselColour::Lumen),
                "tree" => Some(VesselColour::Tree),
                _ => None,
            },
            |t| format!("A panel's vessel colour {t} is none of lumen, tree: lumen is shown."),
            vessel_colour
        );
        if let Some(text) = get("iso").filter(|t| !t.is_empty()) {
            for (panel, iso) in d.panels.iter_mut().zip(iso_levels(text, n, &mut notes)) {
                panel.settings.iso = iso;
            }
        }
        let s = &mut d.shared;
        s.time = get("time").and_then(number);
        if let Some(text) = get("pins").filter(|t| !t.is_empty()) {
            s.pins = pins(text, &mut notes);
        }
        if let Some((axis, at)) = get("slice").map(|t| t.split_once(':').unwrap_or((t, ""))) {
            let axis = match axis.trim() {
                "x" => Some(Axis::X),
                "y" => Some(Axis::Y),
                "z" => Some(Axis::Z),
                _ => None,
            };
            if let Some(axis) = axis {
                s.slice.axis = axis;
                s.slice.position_um[axis.index()] = number(at);
            }
        }
        match get("clip").unwrap_or("") {
            "" | "on" => s.clip = true,
            "off" => s.clip = false,
            t => notes.push(Note::new(format!(
                "The clip {t} is neither on nor off: the clip is on."
            ))),
        }
        match get("side").unwrap_or("") {
            "" | "below" => s.side = Side::Low,
            "above" => s.side = Side::High,
            t => notes.push(Note::new(format!(
                "The side {t} is neither below nor above: the side below is kept."
            ))),
        }
        if let Some(t) = get("cam").filter(|t| !t.is_empty()) {
            match numbers(t).filter(|v| v.len() == 6 && v[5] > 0.0) {
                Some(v) => {
                    s.camera = Some(CameraState {
                        target: [v[0], v[1], v[2]],
                        yaw: v[3],
                        pitch: v[4],
                        distance: v[5],
                    })
                }
                None => notes.push(Note::new(format!(
                    "The camera {t} is not one: the default view is shown."
                ))),
            }
        }
        if let Some(t) = get("budget").filter(|t| !t.is_empty()) {
            match number(t).filter(|v| *v > 0.0) {
                Some(v) => s.budget_mib = v.ceil() as u32,
                None => notes.push(Note::new(format!(
                    "The budget {t} is not a number of MiB above 0: {DEFAULT_BUDGET_MIB} MiB are \
                     used."
                ))),
            }
        }
        s.theme = match get("theme") {
            Some("light") => Some(Theme::Light),
            Some("dark") => Some(Theme::Dark),
            _ => None,
        };
        s.trees = match get("trees").unwrap_or("") {
            "" => None,
            "none" => Some(Vec::new()),
            t => Some(
                t.split(',')
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
                    .collect(),
            ),
        };
        if let Some(t) = get("vop").filter(|t| !t.is_empty()) {
            match opacity(t) {
                Some(v) => s.vessel_opacity = v,
                None => notes.push(Note::new(format!(
                    "The vessels' opacity {t} is not a share from 0 to 1: they are opaque."
                ))),
            }
        }
        match get("wtrees").unwrap_or("") {
            "" | "0" => s.whole_trees = false,
            "1" => s.whole_trees = true,
            t => notes.push(Note::new(format!(
                "The whole trees {t} is neither 1 nor 0: the trees are cut by the mesh's box."
            ))),
        }
        s.autoplay = get("autoplay") == Some("1");
        if let Some(t) = get("aop").filter(|t| !t.is_empty()) {
            match opacity(t) {
                Some(v) => {
                    for p in &mut d.panels {
                        p.settings.arrows_opacity = v;
                    }
                }
                None => notes.push(Note::new(format!(
                    "The arrows' opacity {t} is not a share from 0 to 1: they are opaque."
                ))),
            }
        }
        (d, notes)
    }

    /// The query of the document, as the viewer writes its URL: without what is the default
    /// (empty for a default document).
    pub fn to_query(&self) -> String {
        let mut out: Vec<(&str, String)> = Vec::new();
        match &self.source {
            Some(Source::Store { url }) => out.push(("result", url.clone())),
            Some(Source::Server { url }) => out.push(("store", url.clone())),
            None => {}
        }
        let vars: Vec<&str> = self.panels.iter().map(|p| p.variable.as_str()).collect();
        if vars.iter().any(|v| !v.is_empty()) {
            out.push(("vars", vars.join(",")));
        }
        let s = &self.shared;
        if let Some(t) = s.time {
            out.push(("time", format!("{t}")));
        }
        if !s.pins.is_empty() {
            let pins: Vec<String> = s
                .pins
                .iter()
                .map(|p| p.iter().map(|v| tenth(*v)).collect::<Vec<_>>().join(","))
                .collect();
            out.push(("pins", pins.join(";")));
        }
        let at = s.slice.position_um[s.slice.axis.index()];
        if s.slice.axis != Axis::Z || at.is_some() {
            let axis = axis_text(s.slice.axis);
            out.push((
                "slice",
                at.map_or_else(|| axis.to_owned(), |v| format!("{axis}:{}", tenth(v))),
            ));
        }
        let panel = |f: &dyn Fn(&PanelSettings) -> String| -> Vec<String> {
            self.panels.iter().map(|p| f(&p.settings)).collect()
        };
        let mut per_panel = |key: &'static str, values: Vec<String>, default: &str| {
            if let Some(v) = write_per_panel(values, default) {
                out.push((key, v));
            }
        };
        per_panel("view", panel(&|p| view_text(p.view).to_owned()), "2d");
        per_panel("mode", panel(&|p| mode_text(p.mode).to_owned()), "cutaway");
        let isos = panel(&|p| iso_text(&p.iso));
        if isos.iter().any(|i| i != ",,") {
            out.push(("iso", isos.join(";")));
        }
        if let Some(c) = &s.camera {
            let v = [
                c.target[0],
                c.target[1],
                c.target[2],
                c.yaw,
                c.pitch,
                c.distance,
            ];
            out.push((
                "cam",
                v.iter().map(|v| tenth(*v)).collect::<Vec<_>>().join(","),
            ));
        }
        if !s.clip {
            out.push(("clip", "off".to_owned()));
        }
        if s.side == Side::High {
            out.push(("side", "above".to_owned()));
        }
        if s.budget_mib != DEFAULT_BUDGET_MIB {
            out.push(("budget", s.budget_mib.to_string()));
        }
        if let Some(theme) = s.theme {
            out.push((
                "theme",
                match theme {
                    Theme::Light => "light",
                    Theme::Dark => "dark",
                }
                .to_owned(),
            ));
        }
        if let Some(trees) = &s.trees {
            out.push((
                "trees",
                if trees.is_empty() {
                    "none".to_owned()
                } else {
                    trees.join(",")
                },
            ));
        }
        if s.vessel_opacity != 1.0 {
            out.push(("vop", opacity_text(s.vessel_opacity)));
        }
        if s.whole_trees {
            out.push(("wtrees", "1".to_owned()));
        }
        let aop = self
            .panels
            .first()
            .map_or(1.0, |p| p.settings.arrows_opacity);
        if aop != 1.0 {
            out.push(("aop", opacity_text(aop)));
        }
        let mut per_panel = |key: &'static str, values: Vec<String>, default: &str| {
            if let Some(v) = write_per_panel(values, default) {
                out.push((key, v));
            }
        };
        per_panel("plines", panel(&|p| switch_text(p.pressure_lines)), "0");
        per_panel("arrows", panel(&|p| switch_text(p.arrows)), "0");
        per_panel(
            "edges",
            panel(&|p| p.edges.map_or(String::new(), switch_text)),
            "",
        );
        per_panel("tags", panel(&|p| tags_text(&p.tags)), "");
        per_panel("flines", panel(&|p| switch_text(p.flow_lines)), "0");
        per_panel("vectors", panel(&|p| vectors_text(&p.vectors)), "off");
        per_panel(
            "vstyle",
            panel(&|p| style_text(p.vessel_style).to_owned()),
            "tubes",
        );
        per_panel(
            "vcolour",
            panel(&|p| colour_text(p.vessel_colour).to_owned()),
            "lumen",
        );
        if s.autoplay {
            out.push(("autoplay", "1".to_owned()));
        }
        out.iter()
            .map(|(k, v)| format!("{k}={}", encode(v)))
            .collect::<Vec<_>>()
            .join("&")
    }
}
