//! Studio's URL grammar: a [`Document`] as the query of a link, and as the attributes of the
//! embedded element (`docs/url.md`).
//!
//! Each name holds one kind of value. What every panel shares has a plain name (`time=960`,
//! `cam=...`); a panel's own settings are under its number, from 1 (`p1.var=S&p2.var=P`). What is
//! the default is left out, so a store alone is `store=<address>`. A name or a value Studio does
//! not know is said in a [`Note`] and left out, the default shown instead; an empty value is the
//! default, said nothing of. The token of a server never goes into a query: it stays in the
//! fragment of a link (`#token=...`).

use std::collections::BTreeMap;

use crate::document::{
    Axis, CameraState, Colormap, Document, Iso, MAX_PINS, Mode3d, Note, Panel, Projection,
    RangeMode, Shared, Side, SliceState, Source, Theme, VectorOverlay, VesselColour, VesselStyle,
    View2d, ViewKind,
};

/// The most panels a link holds (`p1.` to `p16.`).
pub const MAX_PANELS: usize = 16;

/// The names of what the panels share, in the order a query writes them.
pub const NAMES: &[&str] = &[
    "store",
    "server",
    "geometry",
    "slide",
    "builder",
    "scene",
    "workers",
    "time",
    "pins",
    "slice",
    "frame",
    "cam",
    "clip",
    "side",
    "tissue.opacity",
    "volume.opacity",
    "volume.density",
    "volume.projection",
    "volume.step",
    "volume.moving",
    "vessels.trees",
    "vessels.opacity",
    "vessels.whole",
    "geometry.shown",
    "slide.shown",
    "slide.opacity",
    "slide.data",
    "data.shown",
    "bounds.shown",
    "geometry.areas",
    "totals",
    "loop",
    "speed",
    "autoplay",
    "theme",
    "budget",
];

/// Whether `name` is a name of the grammar: one of [`NAMES`], or a panel's setting
/// (`p<number>.` and one of [`PANEL_NAMES`]), whatever its number.
pub fn is_name(name: &str) -> bool {
    let name = name.trim();
    if NAMES.contains(&name)
        || crate::hcc::NAMES.contains(&name)
        || crate::lobule::NAMES.contains(&name)
    {
        return true;
    }
    name.strip_prefix('p')
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(n, own)| {
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && PANEL_NAMES.contains(&own)
        })
}

/// The names of a panel's own settings (after its `p<number>.`), in the order a query writes
/// them.
pub const PANEL_NAMES: &[&str] = &[
    "var",
    "view",
    "mode",
    "map",
    "range",
    "scale",
    "iso",
    "edges",
    "tags",
    "vectors",
    "lines.pressure",
    "lines.flow",
    "arrows",
    "arrows.opacity",
    "vessels",
    "vessels.colour",
];

/// The most workers a link asks for.
const MAX_WORKERS: u32 = 256;

/// How far a point of a link (`pins=`, each coordinate written to a tenth of a um) may lie
/// from where it was pinned, um: half a tenth along each axis (0.05 x sqrt 3 = 0.0866),
/// rounded up. A point pinned on a mesh's surface is read within it when the link is opened.
pub const LINK_POINT_REACH: f64 = 0.087;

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
/// spaces, controls and non-ASCII) as `%XX`; the separators of the grammar and of an address
/// stay as they are, so that the address reads.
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

/// `v` to 0.1, as positions and the camera are written.
fn tenth(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    // -0 is written 0
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

/// `v` (above 0) to four significant digits, as the zoom of the 2D framing is written.
fn four_digits(v: f64) -> String {
    let decimals = (3 - v.abs().log10().floor() as i32).max(0) as usize;
    let text = format!("{v:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// A finite number of `text`.
fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The numbers of `text` joined by `,`; none where one is not a number.
fn numbers(text: &str) -> Option<Vec<f64>> {
    text.split(',').map(number).collect()
}

/// A switch: `1` on, `0` off.
fn switch(text: &str) -> Option<bool> {
    match text {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

fn switch_text(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// An opacity: a share from 0 to 1.
fn share(text: &str) -> Option<f32> {
    number(text)
        .filter(|v| (0.0..=1.0).contains(v))
        .map(|v| v as f32)
}

/// An opacity to 0.01.
fn share_text(v: f32) -> String {
    format!("{}", (f64::from(v) * 100.0).round() / 100.0)
}

/// `v` to 0.001, as the volume's look is written.
fn thousandth(v: f32) -> String {
    format!("{}", (f64::from(v) * 1000.0).round() / 1000.0)
}

/// The names of a list (`a,b`), `none` for none.
fn names(text: &str) -> Vec<String> {
    if text == "none" {
        return Vec::new();
    }
    text.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The names of a list by place (`a,,c`: the second place free), `none` for none; the free
/// places after the last name are not kept.
fn slots(text: &str) -> Vec<String> {
    if text == "none" {
        return Vec::new();
    }
    let mut slots: Vec<String> = text.split(',').map(|t| t.trim().to_owned()).collect();
    while slots.last().is_some_and(String::is_empty) {
        slots.pop();
    }
    slots
}

fn slots_text(slots: &[String]) -> String {
    let last = slots.iter().rposition(|s| !s.is_empty());
    match last {
        None => "none".to_owned(),
        Some(last) => slots[..=last].join(","),
    }
}

fn names_text(names: &[String]) -> String {
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(",")
    }
}

/// The word of `value` among `words` (each with its value).
fn word<T: Copy>(value: &str, words: &[(&str, T)]) -> Option<T> {
    words.iter().find(|(w, _)| *w == value).map(|&(_, v)| v)
}

/// The word of `value` among `words`.
fn word_of<T: PartialEq + Copy>(value: T, words: &[(&'static str, T)]) -> &'static str {
    words
        .iter()
        .find(|(_, v)| *v == value)
        .map_or("", |&(w, _)| w)
}

const VIEWS: &[(&str, ViewKind)] = &[("2d", ViewKind::TwoD), ("3d", ViewKind::ThreeD)];
const MODES: &[(&str, Mode3d)] = &[
    ("cutaway", Mode3d::Cutaway),
    ("iso", Mode3d::Iso),
    ("volume", Mode3d::Volume),
];
const MAPS: &[(&str, Colormap)] = &[
    ("viridis", Colormap::Viridis),
    ("cividis", Colormap::Cividis),
    ("magma", Colormap::Magma),
    ("diverging", Colormap::Diverging),
    ("grey", Colormap::Grey),
];
const SCALES: &[(&str, bool)] = &[("linear", false), ("log", true)];
const STYLES: &[(&str, VesselStyle)] = &[
    ("tubes", VesselStyle::Tubes),
    ("lines", VesselStyle::Lines),
    ("off", VesselStyle::Off),
];
const COLOURS: &[(&str, VesselColour)] =
    &[("lumen", VesselColour::Lumen), ("tree", VesselColour::Tree)];
const SIDES: &[(&str, Side)] = &[("below", Side::Low), ("above", Side::High)];
const THEMES: &[(&str, Theme)] = &[
    ("light", Theme::Light),
    ("dark", Theme::Dark),
    ("contrast", Theme::Contrast),
];
const PROJECTIONS: &[(&str, Projection)] = &[
    ("composite", Projection::Composite),
    ("maximum", Projection::Maximum),
];
const MOVING: &[(&str, bool)] = &[("adaptive", false), ("full", true)];
const AREAS: &[(&str, bool)] = &[("outlined", false), ("filled", true)];
const AXES: &[(&str, Axis)] = &[("x", Axis::X), ("y", Axis::Y), ("z", Axis::Z)];

/// Who gave the names and values a document is read from, as its notes name it: a link (the
/// page's address, Copy link's, the command line's) or the attributes of the
/// `<voxstrata-studio>` element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Given {
    /// A link.
    #[default]
    Link,
    /// The attributes of an element.
    Element,
}

impl Given {
    /// Whose names and values a note speaks of: "The link's", "The element's".
    pub fn of(self) -> &'static str {
        match self {
            Given::Link => "The link's",
            Given::Element => "The element's",
        }
    }

    /// Who gave them, as a note's subject: "The link", "The element".
    pub fn by(self) -> &'static str {
        match self {
            Given::Link => "The link",
            Given::Element => "The element",
        }
    }

    /// What is said of a token among the names: left out (a link's query goes to every server,
    /// an element's attributes are the page's), and where to give it instead.
    fn token_note(self) -> Note {
        Note::new(match self {
            Given::Link => {
                "The link holds a token in its query, where every server it goes to sees it, so \
                 it is left out. Give the token after # instead: #token=..."
            }
            Given::Element => {
                "The element holds a token in an attribute, where anyone who reads the page sees \
                 it, so it is left out. Set the element's token property instead."
            }
        })
    }
}

/// What `given`'s `name=value` says where its value is not `expected`, the default (`instead`)
/// taken.
fn not(given: Given, name: &str, value: &str, expected: &str, instead: &str) -> Note {
    Note::new(format!(
        "{} {name}={value} is not {expected}, so {instead}.",
        given.of()
    ))
}

/// The inputs of a demo a link gave, by group (0: the HCC demo's `hcc.*`, 1: the 2D lobule's
/// own `lobule.*`, 2: the lobule scenes' `lobule.minutes`), and what is said of them: theirs
/// only where their scene runs.
#[derive(Default)]
struct Inputs {
    /// The names given, each once, in their order.
    given: Vec<String>,
    /// What is said of their values.
    notes: Vec<Note>,
}

impl Inputs {
    /// The scenes of the lobule demo.
    const LOBULE_SCENES: [&str; 3] = ["lobule2d", "slab3d", "slab3d150"];

    /// The group of the input `name`; none: it is no demo's input.
    fn group(name: &str) -> Option<usize> {
        if crate::hcc::NAMES.contains(&name) {
            Some(0)
        } else if crate::lobule::LOBULE_NAMES.contains(&name) {
            Some(1)
        } else if crate::lobule::NAMES.contains(&name) {
            Some(2)
        } else {
            None
        }
    }

    /// Whether the inputs of `group` are kept on the page of `scene`.
    fn kept(group: usize, scene: &str) -> bool {
        match group {
            0 => scene == "hcc",
            1 => scene == "lobule2d",
            _ => Inputs::LOBULE_SCENES.contains(&scene),
        }
    }

    /// What `given`'s inputs `names` of `group` say on a page which is not their scene's.
    fn elsewhere(group: usize, given: Given, names: &[String]) -> Note {
        let (whose, scenes) = match group {
            0 => ("the HCC demo's", "scene=hcc"),
            1 => ("the 2D lobule's", "scene=lobule2d"),
            _ => ("the lobule demo's", "scene=lobule2d, slab3d or slab3d150"),
        };
        let listed = match names {
            [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => names.join(""),
        };
        Note::new(if names.len() == 1 {
            format!(
                "{} {listed} is {whose} input ({scenes}), so it is left out.",
                given.of()
            )
        } else {
            format!(
                "{} {listed} are {whose} inputs ({scenes}), so they are left out.",
                given.of()
            )
        })
    }
}

/// What `given`'s `name` says where it is not a setting Studio knows.
fn unknown(given: Given, name: &str) -> Note {
    Note::new(format!(
        "{} {name} is not a setting Studio knows, so it is left out.",
        given.of()
    ))
}

/// The value of a panel's `name` read into `panel`; what it says where it is not one.
fn read_panel(
    given: Given,
    name: &str,
    full: &str,
    value: &str,
    panel: &mut Panel,
) -> Result<(), Vec<Note>> {
    let s = &mut panel.settings;
    let bad = |expected: &str, instead: &str| Err(vec![not(given, full, value, expected, instead)]);
    match name {
        "var" => panel.variable = value.to_owned(),
        "view" => match word(value, VIEWS) {
            Some(v) => s.view = v,
            None => return bad("2d or 3d", "the 2D slice is shown"),
        },
        "mode" => match word(value, MODES) {
            Some(v) => s.mode = v,
            None => return bad("cutaway, iso or volume", "the cutaway is shown"),
        },
        "map" => match word(value, MAPS) {
            Some(v) => s.colormap = v,
            None => {
                return bad(
                    "viridis, cividis, magma, diverging or grey",
                    "viridis is shown",
                );
            }
        },
        "range" => {
            s.range = match value {
                "all" => RangeMode::AllTimes,
                "time" => RangeMode::ThisTime,
                _ => match numbers(value).filter(|v| v.len() == 2) {
                    Some(v) => RangeMode::Fixed { lo: v[0], hi: v[1] },
                    None => {
                        return bad(
                            "all, time or two numbers lo,hi",
                            "the range of all times is shown",
                        );
                    }
                },
            }
        }
        "scale" => match word(value, SCALES) {
            Some(v) => s.log = Some(v),
            None => return bad("linear or log", "the image's own scale is shown"),
        },
        "iso" => {
            let mut notes = Vec::new();
            let entries: Vec<&str> = value.split(',').collect();
            for (slot, entry) in entries.iter().take(3).enumerate() {
                let t = entry.trim();
                s.iso[slot] = match t {
                    "" => Iso::Auto,
                    "off" => Iso::Off,
                    _ => match t.parse::<f32>().ok().filter(|v| v.is_finite()) {
                        Some(v) => Iso::At(v),
                        None => {
                            notes.push(Note::new(format!(
                                "{} {full}={value} holds {t}, which is not a number, off or \
                                 empty, so that level is the default.",
                                given.of()
                            )));
                            Iso::Auto
                        }
                    },
                };
            }
            if entries.len() > 3 {
                notes.push(Note::new(format!(
                    "{} {full}={value} holds {} levels and a panel has 3, so the others are left \
                     out.",
                    given.of(),
                    entries.len()
                )));
            }
            if !notes.is_empty() {
                return Err(notes);
            }
        }
        "edges" => match switch(value) {
            Some(v) => s.edges = Some(v),
            None => return bad("1 or 0", "the store's own edges are shown"),
        },
        "tags" => s.tags = Some(names(value)),
        "vectors" => {
            s.vectors = match value {
                "off" => VectorOverlay::Off,
                "velocity" => VectorOverlay::Velocity,
                _ => match value.strip_prefix("flux:").filter(|f| !f.is_empty()) {
                    Some(field) => VectorOverlay::Flux(field.to_owned()),
                    None => {
                        return bad("velocity, flux:<field> or off", "no vectors are drawn");
                    }
                },
            }
        }
        "lines.pressure" => match switch(value) {
            Some(v) => s.pressure_lines = v,
            None => return bad("1 or 0", "the pressure lines are off"),
        },
        "lines.flow" => match switch(value) {
            Some(v) => s.flow_lines = v,
            None => return bad("1 or 0", "the flow lines are off"),
        },
        "arrows" => match switch(value) {
            Some(v) => s.arrows = v,
            None => return bad("1 or 0", "the flow arrows are off"),
        },
        "arrows.opacity" => match share(value) {
            Some(v) => s.arrows_opacity = v,
            None => return bad("a share from 0 to 1", "the arrows are opaque"),
        },
        "vessels" => match word(value, STYLES) {
            Some(v) => s.vessel_style = v,
            None => return bad("tubes, lines or off", "the vessels are drawn as tubes"),
        },
        "vessels.colour" => match word(value, COLOURS) {
            Some(v) => s.vessel_colour = v,
            None => return bad("lumen or tree", "the lumen colours the vessels"),
        },
        _ => {
            return Err(vec![unknown(given, full)]);
        }
    }
    Ok(())
}

/// The pinned points of `value` (`x,y,z;x,y,z`, or `x,y;x,y` of a 2D store), the first
/// [`MAX_PINS`] of two or three coordinates: which dimension the store has, the window that
/// opens it says.
fn pins(given: Given, value: &str, notes: &mut Vec<Note>) -> Vec<Vec<f64>> {
    let mut points = Vec::new();
    for p in value.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        match numbers(p).filter(|c| c.len() == 2 || c.len() == 3) {
            Some(c) => points.push(c),
            None => notes.push(Note::new(format!(
                "{} point {p} is not x,y or x,y,z in um, so it is left out.",
                given.of()
            ))),
        }
    }
    if points.len() > MAX_PINS {
        let over = points.len() - MAX_PINS;
        notes.push(Note::new(format!(
            "{} pins {} points and Studio pins at most {MAX_PINS}, so the last {over} {} left \
             out.",
            given.by(),
            points.len(),
            if over == 1 { "is" } else { "are" }
        )));
        points.truncate(MAX_PINS);
    }
    points
}

/// The value of what the panels share, `name`, read into `d`; what it says where it is not one.
/// The 2D framing waits in `frame` for the slice's axis.
fn read_shared(
    given: Given,
    name: &str,
    value: &str,
    d: &mut Document,
    frame: &mut Option<([f64; 2], f64)>,
    notes: &mut Vec<Note>,
) {
    let bad = |expected: &str, instead: &str| Some(not(given, name, value, expected, instead));
    let mut said = None;
    let s: &mut Shared = &mut d.shared;
    match name {
        // a store and the server whose list it was opened from, in either order
        "store" => {
            let server = match d.source.take() {
                Some(Source::Server { url }) => Some(url),
                Some(Source::Store { server, .. }) => server,
                None => None,
            };
            d.source = Some(Source::Store {
                url: value.to_owned(),
                server,
            })
        }
        "server" => {
            d.source = Some(match d.source.take() {
                Some(Source::Store { url, .. }) => Source::Store {
                    url,
                    server: Some(value.to_owned()),
                },
                _ => Source::Server {
                    url: value.to_owned(),
                },
            })
        }
        "geometry" => d.geometry = Some(value.to_owned()),
        "slide" => d.slide = Some(value.to_owned()),
        "builder" => d.builder = Some(value.to_owned()),
        "scene" => d.run.scene = Some(value.to_owned()),
        "workers" => match value
            .parse::<u32>()
            .ok()
            .filter(|n| (0..=MAX_WORKERS).contains(n))
        {
            Some(n) => d.run.workers = Some(n),
            None => {
                said = bad(
                    &format!("a whole number of workers from 0 to {MAX_WORKERS}"),
                    "as many as the machine offers are used",
                )
            }
        },
        "time" => match number(value) {
            Some(t) => s.time = Some(t),
            None => said = bad("a number of seconds", "the store opens at its own time"),
        },
        "pins" => s.pins = pins(given, value, notes),
        "slice" => match slice(value) {
            Some(slice) => s.slice = slice,
            None => {
                said = bad(
                    "the axis shown (x, y or z, with :<position in um> after it or not), then \
                     the other axes' positions (axis:<position in um>), separated by commas",
                    "the slice across z through the middle is shown",
                )
            }
        },
        "frame" => match numbers(value).filter(|v| v.len() == 3 && v[2] > 0.0) {
            Some(v) => *frame = Some(([v[0], v[1]], v[2])),
            None => {
                said = bad(
                    "three numbers x,y,zoom with the zoom (um per point) above 0",
                    "the slice is fitted to the panels",
                )
            }
        },
        "cam" => match numbers(value).filter(|v| v.len() == 6 && v[5] > 0.0) {
            Some(v) => {
                s.camera = Some(CameraState {
                    target: [v[0], v[1], v[2]],
                    yaw: v[3],
                    pitch: v[4],
                    distance: v[5],
                })
            }
            None => {
                said = bad(
                    "six numbers tx,ty,tz,yaw,pitch,distance with the distance above 0",
                    "the camera is fitted to the store",
                )
            }
        },
        "clip" => match switch(value) {
            Some(v) => s.clip = v,
            None => said = bad("1 or 0", "the clip is on"),
        },
        "side" => match word(value, SIDES) {
            Some(v) => s.side = v,
            None => said = bad("below or above", "the side below is kept"),
        },
        "tissue.opacity" => match share(value) {
            Some(v) => s.tissue_opacity = v,
            None => said = bad("a share from 0 to 1", "the tissue is opaque"),
        },
        "volume.opacity" => match value.split_once(',').map(|(a, b)| (share(a), share(b))) {
            Some((Some(from), Some(full))) if from < full => s.volume.opacity = Some([from, full]),
            _ => {
                said = bad(
                    "two shares from 0 to 1 joined by a comma, the first below the second",
                    "the default opacity is shown",
                )
            }
        },
        "volume.density" => match number(value).filter(|v| *v > 0.0 && *v <= 1.0) {
            Some(v) => s.volume.density = Some(v as f32),
            None => {
                said = bad(
                    "a number above 0 and at most 1",
                    "the store's own density is shown",
                )
            }
        },
        "volume.projection" => match word(value, PROJECTIONS) {
            Some(v) => s.volume.projection = v,
            None => said = bad("composite or maximum", "the volume is composited"),
        },
        "volume.step" => match number(value).filter(|v| (0.25..=2.0).contains(v)) {
            Some(v) => s.volume.step = Some(v as f32),
            None => {
                said = bad(
                    "a number of voxels from 0.25 to 2",
                    "the step is half a voxel",
                )
            }
        },
        "volume.moving" => match word(value, MOVING) {
            Some(v) => s.volume.full_moving = v,
            None => {
                said = bad(
                    "adaptive or full",
                    "a moving volume is as fine as the frame budget allows",
                )
            }
        },
        "vessels.trees" => s.trees = Some(names(value)),
        "vessels.opacity" => match share(value) {
            Some(v) => s.vessel_opacity = v,
            None => said = bad("a share from 0 to 1", "the vessels are opaque"),
        },
        "vessels.whole" => match switch(value) {
            Some(v) => s.whole_trees = v,
            None => said = bad("1 or 0", "the trees are cut by the store's box"),
        },
        "geometry.shown" => match switch(value) {
            Some(v) => s.geometry_shown = v,
            None => said = bad("1 or 0", "the geometry shows"),
        },
        "slide.shown" => match switch(value) {
            Some(v) => s.slide_shown = v,
            None => said = bad("1 or 0", "the slide shows"),
        },
        "slide.opacity" => match share(value) {
            Some(v) => s.slide_opacity = v,
            None => said = bad("a share from 0 to 1", "the slide is opaque"),
        },
        "slide.data" => match share(value) {
            Some(v) => s.data_over_slide = v,
            None => {
                said = bad(
                    "a share from 0 to 1",
                    "the data over a slide lets it show through",
                )
            }
        },
        "data.shown" => match switch(value) {
            Some(v) => s.data_shown = v,
            None => said = bad("1 or 0", "the data shows"),
        },
        "bounds.shown" => match switch(value) {
            Some(v) => s.bounds_shown = v,
            None => said = bad("1 or 0", "the bounds show"),
        },
        "geometry.areas" => match word(value, AREAS) {
            Some(v) => s.areas_filled = Some(v),
            None => {
                said = bad(
                    "filled or outlined",
                    "the areas are filled where nothing is drawn under them",
                )
            }
        },
        "totals" => s.totals = Some(slots(value)),
        "loop" => match switch(value) {
            Some(v) => s.loop_ = v,
            None => said = bad("1 or 0", "playback loops"),
        },
        "speed" => match number(value).filter(|v| *v > 0.0) {
            Some(v) => s.speed = v as f32,
            None => {
                said = bad(
                    "a number of times a second above 0",
                    "playback shows 2 times a second",
                )
            }
        },
        "autoplay" => match switch(value) {
            Some(v) => s.autoplay = v,
            None => said = bad("1 or 0", "playback waits for Play"),
        },
        "theme" => match word(value, THEMES) {
            Some(v) => s.theme = Some(v),
            None => said = bad("light, dark or contrast", "the system's theme is shown"),
        },
        "budget" => match value.parse::<u32>().ok().filter(|v| *v > 0) {
            Some(v) => s.budget_mib = Some(v),
            None => {
                said = bad(
                    "a whole number of MiB above 0",
                    "the device's own budget is used",
                )
            }
        },
        "token" => notes.push(given.token_note()),
        name if crate::hcc::NAMES.contains(&name) => {
            if let Err((expected, instead)) = crate::hcc::read(&mut d.run.hcc, name, value) {
                said = bad(&expected, &instead);
            }
        }
        name if crate::lobule::NAMES.contains(&name) => {
            if let Err((expected, instead)) = crate::lobule::read(&mut d.run.lobule, name, value) {
                said = bad(&expected, &instead);
            }
        }
        _ => notes.push(unknown(given, name)),
    }
    notes.extend(said);
}

/// The slice of a link's `slice=`: the axis shown, with its position or not, then the other
/// axes' positions (`y:40,x:12.5`); none where it is not one.
fn slice(value: &str) -> Option<SliceState> {
    let mut slice = SliceState::default();
    for (i, entry) in value.split(',').enumerate() {
        let (axis, at) = entry.split_once(':').unwrap_or((entry, ""));
        let axis = word(axis, AXES)?;
        if i == 0 {
            slice.axis = axis;
        }
        match (at.is_empty(), i) {
            // the axis shown, at the middle
            (true, 0) => slice.position_um[axis.index()] = None,
            (true, _) => return None,
            (false, _) => slice.position_um[axis.index()] = Some(number(at)?),
        }
    }
    Some(slice)
}

/// The link's `slice=` of `slice`: the axis shown, then the positions of the others.
fn slice_text(slice: &SliceState) -> String {
    let at = |axis: Axis| {
        let name = word_of(axis, AXES);
        match slice.position_um[axis.index()] {
            Some(v) => format!("{name}:{}", tenth(v)),
            None => name.to_owned(),
        }
    };
    let mut entries = vec![at(slice.axis)];
    for axis in [Axis::X, Axis::Y, Axis::Z] {
        if axis != slice.axis && slice.position_um[axis.index()].is_some() {
            entries.push(at(axis));
        }
    }
    entries.join(",")
}

/// The number of the panel of a name `p<number>.<name>`, and its name.
fn panel_name(name: &str) -> Option<(usize, &str)> {
    let rest = name.strip_prefix('p')?;
    let (number, name) = rest.split_once('.')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = number.parse::<usize>().ok().filter(|n| *n >= 1)?;
    Some((number, name))
}

/// The names and values of the query `query` (with or without its `?`), decoded, in its order.
pub fn pairs_of(query: &str) -> Vec<(String, String)> {
    let query = query.strip_prefix('?').unwrap_or(query);
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// The query of the names and values `pairs`, escaped (without its `?`): [`pairs_of`] reads it
/// back.
pub fn query_of<K: AsRef<str>, V: AsRef<str>>(pairs: impl IntoIterator<Item = (K, V)>) -> String {
    pairs
        .into_iter()
        .map(|(k, v)| format!("{}={}", encode(k.as_ref()), encode(v.as_ref())))
        .collect::<Vec<_>>()
        .join("&")
}

impl Document {
    /// The document of the query `query` (with or without its `?`), and what it could not take.
    pub fn from_query(query: &str) -> (Document, Vec<Note>) {
        Document::from_pairs(pairs_of(query))
    }

    /// The document of the names and values `pairs`, in their order (as the query holds them,
    /// decoded; or as an element's attributes), and what it could not take. A name given twice
    /// takes its last value.
    pub fn from_pairs<K: AsRef<str>, V: AsRef<str>>(
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> (Document, Vec<Note>) {
        Document::from_pairs_over(&Document::new(None), pairs)
    }

    /// [`Document::from_pairs`] over the defaults of a kind of store `base`: what the pairs do
    /// not give is `base`'s, a panel's settings those of its first panel. (A 3D geometry of no
    /// raster is shown in 3D, unclipped: a link of it says only a 2D or a clipped view.)
    pub fn from_pairs_over<K: AsRef<str>, V: AsRef<str>>(
        base: &Document,
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> (Document, Vec<Note>) {
        Document::from_pairs_given(base, pairs, Given::Link)
    }

    /// [`Document::from_pairs_over`] of the names and values `given` gave (a link's, or an
    /// element's attributes), its notes naming who gave them.
    pub fn from_pairs_given<K: AsRef<str>, V: AsRef<str>>(
        base: &Document,
        pairs: impl IntoIterator<Item = (K, V)>,
        given: Given,
    ) -> (Document, Vec<Note>) {
        let template = base
            .panels
            .first()
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        // the sources are the link's alone
        let mut d = Document {
            panels: base.panels.clone(),
            shared: base.shared.clone(),
            ..Document::new(None)
        };
        let mut notes = Vec::new();
        let mut panels: BTreeMap<usize, Panel> = BTreeMap::new();
        let mut past: Vec<usize> = Vec::new();
        let mut frame = None;
        // a demo's inputs given, and what is said of them: theirs only on its pages
        let mut inputs: [Inputs; 3] = Default::default();
        for (name, value) in pairs {
            let (name, value) = (name.as_ref().trim(), value.as_ref());
            if let Some((number, own)) = panel_name(name) {
                if number > MAX_PANELS {
                    if !past.contains(&number) {
                        past.push(number);
                        notes.push(Note::new(format!(
                            "{} panel {number} is past the {MAX_PANELS} panels Studio shows, so \
                             it is left out.",
                            given.of()
                        )));
                    }
                    continue;
                }
                if !PANEL_NAMES.contains(&own) {
                    notes.push(unknown(given, name));
                    continue;
                }
                let panel = panels.entry(number).or_insert_with(|| Panel {
                    variable: String::new(),
                    settings: template.clone(),
                });
                if value.is_empty() && own != "var" {
                    continue;
                }
                if let Err(said) = read_panel(given, own, name, value, panel) {
                    notes.extend(said);
                }
                continue;
            }
            if value.is_empty() && name != "token" {
                if !is_name(name) {
                    notes.push(unknown(given, name));
                }
                continue;
            }
            if let Some(group) = Inputs::group(name) {
                let inputs = &mut inputs[group];
                if !inputs.given.iter().any(|g| g == name) {
                    inputs.given.push(name.to_owned());
                }
                read_shared(given, name, value, &mut d, &mut frame, &mut inputs.notes);
                continue;
            }
            read_shared(given, name, value, &mut d, &mut frame, &mut notes);
        }
        let scene = d.run.scene.clone().unwrap_or_default();
        for (group, inputs) in inputs.into_iter().enumerate() {
            if Inputs::kept(group, &scene) {
                notes.extend(inputs.notes);
                continue;
            }
            if inputs.given.is_empty() {
                continue;
            }
            match group {
                0 => d.run.hcc = crate::hcc::HccRun::default(),
                1 => {
                    let minutes = d.run.lobule.minutes;
                    d.run.lobule = crate::lobule::LobuleRun {
                        minutes,
                        ..Default::default()
                    };
                }
                _ => d.run.lobule.minutes = None,
            }
            notes.push(Inputs::elsewhere(group, given, &inputs.given));
        }
        if !panels.is_empty() {
            d.panels = panels.into_values().collect();
        }
        if let Some((centre_um, um_per_point)) = frame {
            d.shared.view2d = Some(View2d {
                axis: d.shared.slice.axis,
                centre_um,
                um_per_point,
            });
        }
        (d, notes)
    }

    /// The query of the document: each setting away from its default, in the order of [`NAMES`]
    /// and, after the sources, each panel's in that of [`PANEL_NAMES`] (empty for a default
    /// document).
    pub fn to_query(&self) -> String {
        self.to_query_over(&Document::new(None))
    }

    /// [`Document::to_query`] over the defaults of a kind of store `base`
    /// ([`Document::from_pairs_over`] reads it back): each setting away from `base`'s, a
    /// panel's from those of its first panel.
    pub fn to_query_over(&self, base: &Document) -> String {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut put = |name: &str, value: String| out.push((name.to_owned(), value));
        match &self.source {
            Some(Source::Store { url, server }) => {
                put("store", url.clone());
                if let Some(server) = server {
                    put("server", server.clone());
                }
            }
            Some(Source::Server { url }) => put("server", url.clone()),
            None => {}
        }
        if let Some(g) = &self.geometry {
            put("geometry", g.clone());
        }
        if let Some(s) = &self.slide {
            put("slide", s.clone());
        }
        if let Some(b) = &self.builder {
            put("builder", b.clone());
        }
        if let Some(scene) = &self.run.scene {
            put("scene", scene.clone());
        }
        if let Some(n) = self.run.workers {
            put("workers", n.to_string());
        }
        // (a demo's inputs only on its pages)
        let scene = self.run.scene.as_deref().unwrap_or_default();
        if Inputs::kept(0, scene) {
            for (name, value) in crate::hcc::written(&self.run.hcc) {
                put(name, value);
            }
        }
        for (name, value) in crate::lobule::written(&self.run.lobule) {
            let group = Inputs::group(name).unwrap_or_default();
            if Inputs::kept(group, scene) {
                put(name, value);
            }
        }
        let many = self.panels.len() > 1;
        let default = base
            .panels
            .first()
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        for (i, panel) in self.panels.iter().enumerate() {
            let mut put = |name: &str, value: String| put(&format!("p{}.{name}", i + 1), value);
            let s = &panel.settings;
            if many || !panel.variable.is_empty() {
                put("var", panel.variable.clone());
            }
            if s.view != default.view {
                put("view", word_of(s.view, VIEWS).to_owned());
            }
            if s.mode != default.mode {
                put("mode", word_of(s.mode, MODES).to_owned());
            }
            // (the categorical map is drawn for an image of states whatever the panel's: a link
            // does not name it)
            if s.colormap != default.colormap && s.colormap != Colormap::Categorical {
                put("map", word_of(s.colormap, MAPS).to_owned());
            }
            if s.range != default.range {
                match s.range {
                    RangeMode::AllTimes => put("range", "all".to_owned()),
                    RangeMode::ThisTime => put("range", "time".to_owned()),
                    RangeMode::Fixed { lo, hi } => put("range", format!("{lo},{hi}")),
                }
            }
            if let Some(log) = s.log.filter(|_| s.log != default.log) {
                put("scale", word_of(log, SCALES).to_owned());
            }
            if s.iso != default.iso {
                let levels: Vec<String> = s
                    .iso
                    .iter()
                    .map(|i| match i {
                        Iso::Auto => String::new(),
                        Iso::Off => "off".to_owned(),
                        Iso::At(v) => format!("{v}"),
                    })
                    .collect();
                put("iso", levels.join(","));
            }
            if let Some(on) = s.edges.filter(|_| s.edges != default.edges) {
                put("edges", switch_text(on).to_owned());
            }
            if let Some(tags) = s.tags.as_ref().filter(|_| s.tags != default.tags) {
                put("tags", names_text(tags));
            }
            if s.vectors != default.vectors {
                match &s.vectors {
                    VectorOverlay::Off => put("vectors", "off".to_owned()),
                    VectorOverlay::Velocity => put("vectors", "velocity".to_owned()),
                    VectorOverlay::Flux(field) => put("vectors", format!("flux:{field}")),
                }
            }
            if s.pressure_lines != default.pressure_lines {
                put("lines.pressure", switch_text(s.pressure_lines).to_owned());
            }
            if s.flow_lines != default.flow_lines {
                put("lines.flow", switch_text(s.flow_lines).to_owned());
            }
            if s.arrows != default.arrows {
                put("arrows", switch_text(s.arrows).to_owned());
            }
            if s.arrows_opacity != default.arrows_opacity {
                put("arrows.opacity", share_text(s.arrows_opacity));
            }
            if s.vessel_style != default.vessel_style {
                put("vessels", word_of(s.vessel_style, STYLES).to_owned());
            }
            if s.vessel_colour != default.vessel_colour {
                put(
                    "vessels.colour",
                    word_of(s.vessel_colour, COLOURS).to_owned(),
                );
            }
        }
        let s = &self.shared;
        let d = &base.shared;
        if let Some(t) = s.time {
            put("time", format!("{t}"));
        }
        if !s.pins.is_empty() {
            let pins: Vec<String> = s
                .pins
                .iter()
                .map(|p| p.iter().map(|v| tenth(*v)).collect::<Vec<_>>().join(","))
                .collect();
            put("pins", pins.join(";"));
        }
        if s.slice != d.slice {
            put("slice", slice_text(&s.slice));
        }
        if let Some(v) = s.view2d.filter(|v| v.axis == s.slice.axis) {
            put(
                "frame",
                format!(
                    "{},{},{}",
                    tenth(v.centre_um[0]),
                    tenth(v.centre_um[1]),
                    four_digits(v.um_per_point)
                ),
            );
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
            put(
                "cam",
                v.iter().map(|v| tenth(*v)).collect::<Vec<_>>().join(","),
            );
        }
        if s.clip != d.clip {
            put("clip", switch_text(s.clip).to_owned());
        }
        if s.side != d.side {
            put("side", word_of(s.side, SIDES).to_owned());
        }
        if s.tissue_opacity != d.tissue_opacity {
            put("tissue.opacity", share_text(s.tissue_opacity));
        }
        let v = &s.volume;
        if let Some([from, full]) = v.opacity {
            put(
                "volume.opacity",
                format!("{},{}", thousandth(from), thousandth(full)),
            );
        }
        if let Some(density) = v.density {
            put("volume.density", four_digits(density.into()));
        }
        if v.projection != d.volume.projection {
            put(
                "volume.projection",
                word_of(v.projection, PROJECTIONS).to_owned(),
            );
        }
        if let Some(step) = v.step {
            put("volume.step", thousandth(step));
        }
        if v.full_moving != d.volume.full_moving {
            put("volume.moving", word_of(v.full_moving, MOVING).to_owned());
        }
        if let Some(trees) = &s.trees {
            put("vessels.trees", names_text(trees));
        }
        if s.vessel_opacity != d.vessel_opacity {
            put("vessels.opacity", share_text(s.vessel_opacity));
        }
        if s.whole_trees != d.whole_trees {
            put("vessels.whole", switch_text(s.whole_trees).to_owned());
        }
        if s.geometry_shown != d.geometry_shown {
            put("geometry.shown", switch_text(s.geometry_shown).to_owned());
        }
        if s.slide_shown != d.slide_shown {
            put("slide.shown", switch_text(s.slide_shown).to_owned());
        }
        if s.slide_opacity != d.slide_opacity {
            put("slide.opacity", share_text(s.slide_opacity));
        }
        if s.data_over_slide != d.data_over_slide {
            put("slide.data", share_text(s.data_over_slide));
        }
        if s.data_shown != d.data_shown {
            put("data.shown", switch_text(s.data_shown).to_owned());
        }
        if s.bounds_shown != d.bounds_shown {
            put("bounds.shown", switch_text(s.bounds_shown).to_owned());
        }
        if let Some(filled) = s.areas_filled {
            put("geometry.areas", word_of(filled, AREAS).to_owned());
        }
        if let Some(totals) = &s.totals {
            put("totals", slots_text(totals));
        }
        if s.loop_ != d.loop_ {
            put("loop", switch_text(s.loop_).to_owned());
        }
        if s.speed != d.speed {
            put("speed", format!("{}", s.speed));
        }
        if s.autoplay != d.autoplay {
            put("autoplay", switch_text(s.autoplay).to_owned());
        }
        if let Some(theme) = s.theme {
            put("theme", word_of(theme, THEMES).to_owned());
        }
        if let Some(mib) = s.budget_mib.filter(|_| s.budget_mib != d.budget_mib) {
            put("budget", mib.to_string());
        }
        out.iter()
            .map(|(k, v)| format!("{k}={}", encode(v)))
            .collect::<Vec<_>>()
            .join("&")
    }
}
