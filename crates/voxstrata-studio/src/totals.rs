//! The totals of a run over time (voxstrata-viewer's `TotalsPlot`): the time courses the engine
//! writes (`totals/*`), at most [`MAX_TOTALS`] at once, each with a letter and a colour, lanes
//! by unit and magnitude, the time shown marked and the legend's values at it. They start with the fields'
//! amounts; Choose lists every total by its group. A store's totals are read again whenever more
//! output times are written; a read which fails is told until one succeeds (Retry, or the next
//! times written).

use egui::{Color32, Key, RichText, Stroke, Ui};
use voxstrata_doc::format::{NBSP, display_units, format_number};
use voxstrata_io::result5::{TotalGroup, TotalSeries, Totals};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::{MORE_BELOW, list_end, more_below, scroll_fades_at};

use crate::axes::{
    Y_LABEL_SPACING, next_nice, nice_step, time_grid, value_grid, with_grid, y_axis,
};
use crate::dataset::StoreInfo;
use crate::reads::Reads;

/// What the legend shows of a total with no value at the time shown.
pub const NO_VALUE: &str = "–";

/// The most totals plotted at once.
pub const MAX_TOTALS: usize = 8;

/// The letters of the totals shown, by slot.
pub const LETTERS: [char; MAX_TOTALS] = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H'];

/// The note in place of the plot of a store whose totals have no `long_name`.
pub const UNNAMED: &str = "The totals of this store were written before the engine named them: \
                           run it again to plot them.";

/// The note under Choose when [`MAX_TOTALS`] are shown.
pub const FULL: &str = "At most 8 at once.";

/// The groups in the order Choose lists them, with their headings.
pub const GROUPS: [(TotalGroup, &str); 5] = [
    (TotalGroup::Amounts, "Amounts"),
    (TotalGroup::Flows, "Flows through each boundary tag"),
    (TotalGroup::Uptake, "Uptake into the cells"),
    (TotalGroup::Balance, "Balance"),
    (TotalGroup::Regions, "Regions"),
];

/// The colour of slot `slot` (voxstrata-viewer's `--_total-1..8`, light and dark).
pub fn colour(slot: usize, dark: bool) -> Color32 {
    const LIGHT: [[u8; 3]; MAX_TOTALS] = [
        [136, 34, 85],
        [70, 110, 170],
        [170, 90, 70],
        [51, 34, 136],
        [25, 85, 45],
        [150, 60, 140],
        [115, 115, 30],
        [20, 95, 105],
    ];
    const DARK: [[u8; 3]; MAX_TOTALS] = [
        [240, 160, 170],
        [136, 204, 238],
        [221, 204, 119],
        [185, 185, 250],
        [100, 175, 95],
        [215, 125, 200],
        [185, 180, 60],
        [110, 205, 190],
    ];
    let [r, g, b] = if dark { DARK } else { LIGHT }[slot % MAX_TOTALS];
    Color32::from_rgb(r, g, b)
}

/// The ink of a letter on [`colour`].
fn ink(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(11, 11, 11)
    } else {
        Color32::WHITE
    }
}

/// What an amount's units say: mol per this (`""`, `/µm` in 2D, `/s`, `/(µm·s)`); `None` for
/// units which are no amount (mM um^3, or um^2 in 2D, each maybe per s).
fn amount_suffix(units: &str) -> Option<&'static str> {
    let rest = units.strip_prefix("mM")?;
    let rest = rest.strip_prefix('*').or_else(|| rest.strip_prefix(' '))?;
    match rest {
        "um^3" => Some(""),
        "um^2" => Some("/µm"),
        "um^3/s" => Some("/s"),
        "um^2/s" => Some("/(µm·s)"),
        _ => None,
    }
}

/// mol in one mM um^3.
const MOL_PER_MM_UM3: f64 = 1e-18;

/// The SI prefix for `mol` of magnitude `m` (a mol and below, an amol at least).
fn mol_prefix(m: f64) -> (f64, &'static str) {
    const PREFIXES: [(f64, &str); 7] = [
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "µ"),
        (1e-9, "n"),
        (1e-12, "p"),
        (1e-15, "f"),
        (1e-18, "a"),
    ];
    PREFIXES
        .into_iter()
        .find(|&(p, _)| m >= p * (1.0 - 5e-4))
        .unwrap_or((1e-18, "a"))
}

/// A total's value as the legend shows it: an amount in mol to 3 digits with its own prefix
/// (`1.50 fmol`), another with its units; an exact zero with the lane's units.
pub fn format_total(v: f64, units: &str, lane_units: &str) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v == 0.0 {
        return if lane_units.is_empty() {
            "0.00".to_owned()
        } else {
            format!("0.00{NBSP}{lane_units}")
        };
    }
    if let Some(suffix) = amount_suffix(units) {
        let mol = v * MOL_PER_MM_UM3;
        let (scale, prefix) = mol_prefix(to_3(mol.abs()));
        return format!("{}{NBSP}{prefix}mol{suffix}", format_number(mol / scale, 3));
    }
    let shown = shown_units(units);
    if shown.is_empty() {
        format_number(v, 3)
    } else {
        format!("{}{NBSP}{shown}", format_number(v, 3))
    }
}

/// `v` to three significant digits.
fn to_3(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let e = v.abs().log10().floor() as i32 - 2;
    (v / 10f64.powi(e)).round() * 10f64.powi(e)
}

/// The units as shown (`1`, dimensionless, shows none).
fn shown_units(units: &str) -> String {
    if units == "1" {
        String::new()
    } else {
        display_units(units)
    }
}

/// What a lane of `units` holds.
fn lane_name(units: &str) -> &'static str {
    if units.ends_with("/s") {
        "Rates"
    } else if amount_suffix(units).is_some() {
        "Amounts"
    } else if units == "mM" {
        "Concentrations"
    } else if units == "1" || units.is_empty() {
        "Dimensionless"
    } else {
        "Values"
    }
}

/// A lane: the totals shown of one unit, scaled to its units.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    /// What it holds and in what (`Amounts (fmol)`).
    pub title: String,
    /// The units of its values as plotted (`fmol`; empty: none).
    pub units: String,
    /// Per total shown in it: its slot and the factor to its units.
    pub lines: Vec<(usize, f64)>,
}

/// How many times the largest value of a lane's smallest total its largest total's may be: more,
/// and the small one's curve would lie flat on the zero line.
const LANE_RATIO: f64 = 5.0;

/// The largest finite value of a total, signs apart; 0 without one.
fn magnitude(s: &TotalSeries) -> f64 {
    let finite = s.values.iter().filter(|v| v.is_finite());
    finite.fold(0.0, |m, v| m.max(v.abs()))
}

/// The lanes of the totals in `slots`: those of one unit and of like magnitude (within
/// [`LANE_RATIO`]) share one, in the order of their first total. A total which is zero
/// throughout is with the smallest of its unit.
pub fn lanes(totals: &Totals, slots: &[Option<usize>]) -> Vec<Lane> {
    let mut shown: Vec<(usize, &TotalSeries, f64)> = slots
        .iter()
        .enumerate()
        .filter_map(|(slot, series)| {
            let s = totals.series.get((*series)?)?;
            Some((slot, s, magnitude(s)))
        })
        .collect();
    // from the largest: each opens a lane or joins the last of its unit
    shown.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
    let mut lanes: Vec<(String, f64, Lane)> = Vec::new();
    for (slot, s, size) in shown {
        let joined = lanes
            .iter_mut()
            .rev()
            .find(|(units, _, _)| *units == s.units)
            .filter(|(_, largest, _)| size == 0.0 || size * LANE_RATIO >= *largest);
        match joined {
            Some((_, _, lane)) => lane.lines.push((slot, 1.0)),
            None => lanes.push((
                s.units.clone(),
                size,
                Lane {
                    title: String::new(),
                    units: String::new(),
                    lines: vec![(slot, 1.0)],
                },
            )),
        }
    }
    for (_, _, lane) in &mut lanes {
        lane.lines.sort_by_key(|&(slot, _)| slot);
    }
    lanes.sort_by_key(|(_, _, lane)| lane.lines[0].0);
    lanes
        .into_iter()
        .map(|(units, largest, mut lane)| {
            let shown = if let Some(suffix) = amount_suffix(&units) {
                let (scale, prefix) = mol_prefix(largest * MOL_PER_MM_UM3);
                for line in &mut lane.lines {
                    line.1 = MOL_PER_MM_UM3 / scale;
                }
                format!("{prefix}mol{suffix}")
            } else {
                shown_units(&units)
            };
            lane.title = if shown.is_empty() {
                lane_name(&units).to_owned()
            } else {
                format!("{} ({shown})", lane_name(&units))
            };
            lane.units = shown;
            lane
        })
        .collect()
}

/// The index of the last of `time` at or before `t` (to 1e-9 relative); none before the first.
pub fn index_at(time: &[f64], t: f64) -> Option<usize> {
    let tolerance = 1e-9 * t.abs().max(1.0);
    time.iter().rposition(|&x| x <= t + tolerance)
}

/// The totals first shown: the fields' amounts (not the cells' states), then, where the boundary
/// tag `inflow` is named (a run's portal veins), what each of them received from the cells and
/// what flows in through that tag of the first (what the veins bring), at most [`MAX_TOTALS`];
/// else the first total.
pub fn first_shown(totals: &Totals, inflow: Option<&str>) -> Vec<usize> {
    let mut shown: Vec<usize> = totals
        .series
        .iter()
        .enumerate()
        .filter(|(_, s)| s.group == TotalGroup::Amounts && !s.name.starts_with("cells."))
        .map(|(i, _)| i)
        .collect();
    if let Some(tag) = inflow {
        let fields: Vec<&str> = shown
            .iter()
            .filter_map(|&i| totals.series[i].name.strip_suffix(".amount"))
            .collect();
        let of_cells = fields.iter().map(|f| format!("{f}.from_cells"));
        let through = fields.first().map(|f| format!("{f}.inflow.{tag}"));
        let more: Vec<usize> = of_cells
            .chain(through)
            .filter_map(|name| totals.series.iter().position(|s| s.name == name))
            .collect();
        shown.extend(more);
    }
    shown.truncate(MAX_TOTALS);
    if shown.is_empty() && !totals.series.is_empty() {
        vec![0]
    } else {
        shown
    }
}

/// What the total `name` of a result/4 store is called, which the store does not name (the
/// names of `docs/contracts.md`, result/4 `totals`): `glucose amount`, `glucose in through
/// portal`, `ATP in the cells`; a name of no known form is called by itself.
pub fn mesh_total_name(name: &str) -> String {
    if let Some(rest) = name.strip_prefix("cells.")
        && let Some(species) = rest.strip_suffix(".amount")
    {
        return format!("{species} in the cells");
    }
    if let Some((field, tag)) = name.split_once(".inflow.") {
        return format!("{field} in through {tag}");
    }
    const TERMS: [(&str, &str); 9] = [
        (".amount", "amount"),
        (".storage_rate", "rate of change"),
        (".source", "source"),
        (".exchange", "exchange with the cells"),
        (".positivity", "positivity correction"),
        (".advection_defect", "advection defect"),
        (".residual", "balance residual"),
        (".from_cells", "from the cells"),
        (".inflow", "inflow"),
    ];
    TERMS
        .iter()
        .find_map(|(suffix, what)| {
            let field = name.strip_suffix(suffix)?;
            (!field.is_empty()).then(|| format!("{field} {what}"))
        })
        .unwrap_or_else(|| name.to_owned())
}

/// What a total is called: its long name, else (an old store) its name.
fn label(s: &TotalSeries) -> &str {
    s.long_name.as_deref().unwrap_or(&s.name)
}

/// A read of the totals: the store's identity and the times written it was asked at.
type Read = (usize, Result<Option<Totals>, String>);

/// The totals of a store over time and the ones shown.
#[derive(Default)]
pub struct TotalsView {
    reads: Reads<Read>,
    /// The store the totals are of (its address).
    store: usize,
    /// The output times written when the last read was asked; none: read again.
    asked: Option<u32>,
    totals: Option<Totals>,
    error: Option<String>,
    /// Per slot (letter) the total shown, by its name (kept over reads).
    slots: [Option<String>; MAX_TOTALS],
    /// Whether the first totals were chosen (on the first read with any), or a link's.
    chosen: bool,
    /// Whether a link chose them ([`TotalsView::choose`]): they are its until they are read.
    given: bool,
    /// The slot highlighted (its legend entry or line pointed at or focused).
    highlighted: Option<usize>,
    /// The boundary tag whose inflows are shown first, beside the amounts (a run's portal
    /// veins).
    inflow: Option<String>,
    /// The lines drawn last, as drawn (for tests).
    drawn: Vec<TotalLine>,
    /// The lanes drawn last, as drawn (for tests).
    drawn_lanes: Vec<DrawnLane>,
    /// The view of the lanes as drawn last: those within it show.
    drawn_view: Option<egui::Rect>,
    /// Where the time axis was drawn last.
    drawn_axis: Option<egui::Rect>,
    /// The view of the legend as drawn last: what of it shows.
    drawn_legend: Option<egui::Rect>,
    /// Whether the time axis under the lanes is named (else the pane's header names its unit).
    time_named: bool,
    /// The height of the time axis under the last lane, points.
    axis_height: f32,
}

/// The height of a lane with room (its plot's, but the time axis'): two labels up it,
/// points.
const LANE_FLOOR: f32 = 2.0 * Y_LABEL_SPACING * (1.0 + 2.0 * crate::axes::MARGIN);

/// The height of a lane where the pane is too low for all of them at [`LANE_FLOOR`]: a label at
/// its top and one at its bottom, points. Lower still, they scroll.
const LANE_LEAST: f32 = 1.01 * Y_LABEL_SPACING * (1.0 + 2.0 * crate::axes::MARGIN);

/// The room between two lanes, points: the end labels of both are further apart than two of one
/// lane, and the lower one's caption stands in it ([`CAPTION`]).
const LANE_GAP: f32 = 20.0;

/// The room under a lane the lanes' view ends on, points: the lower half of its lowest label.
const UNDER: f32 = 7.0;

/// The room of a lane's unit as a caption over it, points: a line of small text, and what keeps
/// it off the plot.
const CAPTION: f32 = 16.0;

/// The room over the first lane, points: the half of its top label over its plot's edge, which
/// the lanes' scroll area would cut.
const LANE_TOP: f32 = 6.0;

/// The opacity of the lines not highlighted while one is.
const DIMMED: f32 = 0.35;

/// A total's line as it was drawn last.
#[derive(Clone, Debug, PartialEq)]
pub struct TotalLine {
    /// Its letter.
    pub letter: char,
    /// Its width, points.
    pub width: f32,
    /// Its opacity, 0 to 1.
    pub alpha: f32,
    /// Whether it is the one highlighted; none while none is.
    pub highlighted: Option<bool>,
}

impl TotalsView {
    /// Take the reads that came back; read the totals of `store` again where more output times
    /// were written, it is another store, or Retry asked.
    pub fn poll(&mut self, store: Option<&StoreInfo>) {
        let id = store.map_or(0, StoreInfo::id);
        if id != self.store {
            // (a link's totals are of the store it opens: they come before its first poll)
            let given = self.given && self.totals.is_none() && self.store == 0;
            *self = TotalsView {
                store: id,
                inflow: self.inflow.take(),
                slots: if given {
                    std::mem::take(&mut self.slots)
                } else {
                    Default::default()
                },
                chosen: given,
                given,
                ..TotalsView::default()
            };
        }
        for (from, read) in self.reads.take() {
            if from != self.store {
                continue;
            }
            match read {
                Ok(totals) => {
                    self.error = None;
                    self.totals = totals;
                    self.choose_first();
                }
                Err(e) => self.error = Some(e),
            }
        }
        let Some(store) = store.filter(|s| s.has_totals()) else {
            return;
        };
        let written = store.written();
        if self.reads.in_flight() == 0 && self.asked != Some(written) {
            self.asked = Some(written);
            let read = store.totals();
            self.reads.spawn(async move { (id, read.await) });
        }
    }

    /// The totals shown first, once there are any; the slots of totals no longer there freed.
    fn choose_first(&mut self) {
        let Some(totals) = &self.totals else {
            return;
        };
        for slot in &mut self.slots {
            if slot
                .as_ref()
                .is_some_and(|n| !totals.series.iter().any(|s| &s.name == n))
            {
                *slot = None;
            }
        }
        if !self.chosen && !totals.series.is_empty() {
            self.chosen = true;
            for (slot, i) in first_shown(totals, self.inflow.as_deref())
                .into_iter()
                .enumerate()
            {
                self.slots[slot] = Some(totals.series[i].name.clone());
            }
        }
    }

    /// Show the totals `slots` (by slot, an empty name a free one) in place of the first ones,
    /// as a link holds them; none: the first ones, unless some are chosen already.
    pub fn choose(&mut self, slots: Option<Vec<String>>) {
        let Some(given) = slots else {
            return;
        };
        self.slots = Default::default();
        for (slot, name) in self.slots.iter_mut().zip(given) {
            *slot = (!name.is_empty()).then_some(name);
        }
        self.chosen = true;
        self.given = true;
    }

    /// The totals shown by slot (an empty name: a free one) where they are not the first ones
    /// ([`first_shown`]): what a link holds of them. None too before any are read, unless a
    /// link gave them.
    pub fn chosen(&self) -> Option<Vec<String>> {
        let names = |slots: &[Option<String>]| -> Vec<String> {
            let last = slots.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
            slots[..last]
                .iter()
                .map(|s| s.clone().unwrap_or_default())
                .collect()
        };
        let Some(totals) = self.totals.as_ref().filter(|_| self.chosen) else {
            return self.given.then(|| names(&self.slots));
        };
        let first: Vec<String> = first_shown(totals, self.inflow.as_deref())
            .into_iter()
            .take(MAX_TOTALS)
            .map(|i| totals.series[i].name.clone())
            .collect();
        let shown = names(&self.slots);
        (shown != first).then_some(shown)
    }

    /// Show first, beside each field's amount, what flows in of it through the boundary tag
    /// `tag` (a run's portal veins).
    pub fn show_inflow_through(&mut self, tag: &str) {
        self.inflow = Some(tag.to_owned());
    }

    /// Read again at the next poll.
    pub fn retry(&mut self) {
        self.asked = None;
    }

    /// Whether a read is out.
    pub fn busy(&self) -> bool {
        self.reads.in_flight() > 0
    }

    /// Why the last read failed (until one succeeds).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the store's totals have no long names (written before the engine named them).
    fn unnamed(&self) -> bool {
        self.totals
            .as_ref()
            .is_some_and(|t| t.series.iter().any(|s| s.long_name.is_none()))
    }

    /// Per slot the index of the series shown.
    fn shown_series(&self) -> Vec<Option<usize>> {
        let Some(totals) = self.totals.as_ref().filter(|_| !self.unnamed()) else {
            return vec![None; MAX_TOTALS];
        };
        self.slots
            .iter()
            .map(|n| {
                n.as_ref()
                    .and_then(|n| totals.series.iter().position(|s| &s.name == n))
            })
            .collect()
    }

    /// The totals shown: their letters and what they are.
    pub fn shown(&self) -> Vec<(char, String)> {
        let Some(totals) = &self.totals else {
            return Vec::new();
        };
        self.shown_series()
            .into_iter()
            .enumerate()
            .filter_map(|(slot, i)| i.map(|i| (LETTERS[slot], label(&totals.series[i]).to_owned())))
            .collect()
    }

    /// The courses of the totals shown, as read.
    pub fn courses(&self) -> Vec<Course> {
        let Some(totals) = &self.totals else {
            return Vec::new();
        };
        self.shown_series()
            .into_iter()
            .enumerate()
            .filter_map(|(slot, i)| {
                let s = &totals.series[i?];
                Some(Course {
                    letter: LETTERS[slot],
                    name: s.name.clone(),
                    times: totals.time.clone(),
                    values: s
                        .values
                        .iter()
                        .map(|v| v.is_finite().then_some(*v))
                        .collect(),
                })
            })
            .collect()
    }

    /// The lanes plotted.
    pub fn lanes(&self) -> Vec<Lane> {
        self.totals
            .as_ref()
            .map(|t| lanes(t, &self.shown_series()))
            .unwrap_or_default()
    }

    /// The last time the totals reached (a finite value of any total); none before any.
    pub fn reached(&self) -> Option<f64> {
        let totals = self.totals.as_ref()?;
        (0..totals.time.len())
            .rev()
            .find(|&k| {
                totals
                    .series
                    .iter()
                    .any(|s| s.values.get(k).is_some_and(|v| v.is_finite()))
            })
            .map(|k| totals.time[k])
    }

    /// Show the total `name`, in the lowest free slot, or let it go; false where all slots are
    /// taken.
    pub fn toggle(&mut self, name: &str) -> bool {
        if let Some(slot) = self.slots.iter().position(|n| n.as_deref() == Some(name)) {
            self.slots[slot] = None;
            return true;
        }
        match self.slots.iter().position(Option::is_none) {
            Some(slot) => {
                self.slots[slot] = Some(name.to_owned());
                true
            }
            None => false,
        }
    }

    /// The lines drawn last, as drawn.
    pub fn drawn_lines(&self) -> Vec<TotalLine> {
        self.drawn.clone()
    }

    /// The lanes drawn last, as drawn.
    pub fn drawn_lanes(&self) -> Vec<DrawnLane> {
        self.drawn_lanes.clone()
    }

    /// The view of the lanes as drawn last (none: not drawn): the lanes within it show.
    pub fn drawn_view(&self) -> Option<egui::Rect> {
        self.drawn_view
    }

    /// The view of the legend as drawn last (none: not drawn): its entries within it show.
    pub fn drawn_legend(&self) -> Option<egui::Rect> {
        self.drawn_legend
    }

    /// Where the time axis was drawn last: its marks and its name (none: no lanes drawn).
    pub fn drawn_axis(&self) -> Option<egui::Rect> {
        self.drawn_axis
    }

    /// The totals over time: Choose, the lanes, the legend; `times` the output times (their
    /// unit is the plot's), `shown` the time shown in s.
    pub fn show(&mut self, ui: &mut Ui, times: &[f64], shown: f64) {
        let t = theme_in(ui);
        let p = t.palette;
        let has_any = self.totals.as_ref().is_some_and(|t| !t.series.is_empty());
        let unnamed = self.unnamed();
        let series = self.shown_series();
        let mut retry = false;
        let choose = ui
            .horizontal(|ui| {
                let at = self.totals.as_ref().and_then(|t| index_at(&t.time, shown));
                let said = match (&self.totals, at) {
                    (Some(t), Some(k)) if has_any && !unnamed => {
                        let unit = voxstrata_doc::format::time_unit(times);
                        format!(
                            "Values at {}",
                            voxstrata_doc::format::format_time(t.time[k], unit)
                        )
                    }
                    _ => String::new(),
                };
                ui.label(RichText::new(said).color(p.muted).size(t.text.small));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled(has_any && !unnamed, egui::Button::new("Choose"))
                        .on_hover_text("Choose the totals to plot")
                })
                .inner
            })
            .inner;
        // Choose: every total by its group, over the window
        let choose_width = CHOOSE.min(ui.ctx().content_rect().width() - 24.0);
        let popup = egui::Popup::from_toggle_button_response(&choose)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .align(egui::RectAlign::TOP_END)
            .align_alternatives(&[egui::RectAlign::TOP_END, egui::RectAlign::BOTTOM_END])
            .width(choose_width);
        let popup_id = popup.get_id();
        let choosing = popup.is_open();
        if let Some(totals) = self.totals.take() {
            popup.show(|ui| self.choose_ui(ui, &totals, choose_width >= CHOOSE));
            self.totals = Some(totals);
        }
        if choosing && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            egui::Popup::close_id(ui.ctx(), popup_id);
        }
        if let Some(error) = &self.error {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(error_sentence(error))
                        .color(p.error)
                        .size(t.text.small),
                );
                retry = ui.button("Retry").clicked();
            });
        }
        if retry {
            self.retry();
        }
        if unnamed {
            ui.add_space(6.0);
            ui.label(RichText::new(UNNAMED).color(p.muted));
            return;
        }
        let Some(totals) = self.totals.take() else {
            if self.error.is_none() {
                ui.add_space(6.0);
                let note = if self.busy() {
                    "Reading the totals…"
                } else {
                    "The totals arrive with the first output time."
                };
                ui.label(RichText::new(note).color(p.muted));
            }
            return;
        };
        self.plot_ui(ui, &totals, &series, times, shown);
        self.totals = Some(totals);
    }

    /// Choose: per group its totals, a box each; at most [`MAX_TOTALS`]. The groups in two
    /// columns where `two`, else in one (a window too narrow for two).
    fn choose_ui(&mut self, ui: &mut Ui, totals: &Totals, two: bool) {
        let t = theme_in(ui);
        let p = t.palette;
        let dark = t.is_dark();
        let full = self.slots.iter().all(Option::is_some);
        ui.label(
            RichText::new(if full {
                FULL
            } else {
                "Choose up to 8 totals to plot over time."
            })
            .color(p.muted)
            .size(t.text.small),
        );
        let mut toggled = None;
        let groups: Vec<(&str, Vec<&TotalSeries>)> = GROUPS
            .iter()
            .map(|&(group, heading)| {
                let members = totals.series.iter().filter(|s| s.group == group).collect();
                (heading, members)
            })
            .filter(|(_, members): &(&str, Vec<&TotalSeries>)| !members.is_empty())
            .collect();
        // two columns of groups, one where the window is too narrow for two
        let column = if two {
            COLUMN
        } else {
            ui.available_width().min(COLUMN)
        };
        egui::ScrollArea::vertical()
            .id_salt("choose-totals")
            .max_height(440.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("choose-totals-groups")
                    .num_columns(if two { 2 } else { 1 })
                    .spacing([16.0, 10.0])
                    .min_col_width(column)
                    .max_col_width(column)
                    .show(ui, |ui| {
                        for (k, (heading, members)) in groups.iter().enumerate() {
                            ui.vertical(|ui| {
                                ui.set_width(column);
                                voxstrata_ui::widgets::section(ui, heading);
                                for s in members {
                                    let slot = self
                                        .slots
                                        .iter()
                                        .position(|n| n.as_deref() == Some(s.name.as_str()));
                                    let mut on = slot.is_some();
                                    ui.horizontal(|ui| {
                                        let response = ui.add_enabled(
                                            on || !full,
                                            egui::Checkbox::new(&mut on, label(s)),
                                        );
                                        if let Some(slot) = slot {
                                            badge(ui, slot, dark);
                                        }
                                        let hint = if s.description.is_empty() {
                                            label(s).to_owned()
                                        } else {
                                            format!("{}: {}", label(s), s.description)
                                        };
                                        if response.on_hover_text(hint).changed() {
                                            toggled = Some(s.name.clone());
                                        }
                                    });
                                }
                            });
                            if !two || k % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
            });
        if let Some(name) = toggled {
            self.toggle(&name);
        }
    }

    /// The lanes and the legend.
    fn plot_ui(
        &mut self,
        ui: &mut Ui,
        totals: &Totals,
        series: &[Option<usize>],
        times: &[f64],
        shown: f64,
    ) {
        let t = theme_in(ui);
        let p = t.palette;
        if series.iter().all(Option::is_none) {
            ui.add_space(6.0);
            ui.label(RichText::new("Choose totals to plot them over time.").color(p.muted));
            return;
        }
        let lanes = lanes(totals, series);
        let plotted = Plotted {
            lanes: &lanes,
            totals,
            series,
        };
        let at = index_at(&totals.time, shown);
        let avail = ui.available_size();
        let mut highlighted = None;
        // the lanes' gaps and the time axis under the last (named where the legend is beside
        // the lanes; under them, the pane's header names the time's unit)
        let beside = avail.x >= LEGEND + 8.0 + NARROWEST_PLOT;
        // (and under them, where the lanes would need more than their room with it: the
        // header's time names its unit)
        let between = LANE_GAP * lanes.len().saturating_sub(1) as f32;
        let named = between + time_axis(ui, true);
        // (over the first lane, its caption where its unit does not fit along it)
        let n = lanes.len().max(1) as f32;
        let bare = (avail.y - LANE_TOP - named) / n;
        let head = match lanes.first() {
            Some(first) if !along(ui, first, bare.max(LANE_LEAST)) => {
                // the caption apart from the header's words over it, of which it is no second
                // line; but where that room is what all the lanes at their least just lack
                let needs =
                    |head: f32| head + between + time_axis(ui, false) - 2.0 + n * LANE_LEAST;
                let all = |head: f32| needs(head) <= avail.y + 0.5;
                if beside && all(CAPTION) && !all(CAPTION + 4.0) {
                    CAPTION
                } else {
                    CAPTION + 4.0
                }
            }
            _ => LANE_TOP,
        };
        // (clear of the header, whose words stand over it where the lanes have the whole width)
        let head = if beside { head } else { head + 4.0 };
        let room = |gaps: f32| (avail.y - head - gaps) / n;
        self.time_named = beside && room(named) >= LANE_FLOOR;
        self.axis_height = time_axis(ui, self.time_named);
        if room(between + self.axis_height) < LANE_FLOOR {
            // (low lanes, for which each point counts, without the room under its labels)
            self.axis_height -= 2.0;
        }
        let gaps = between + self.axis_height;
        if beside {
            ui.horizontal_top(|ui| {
                let plot_width = avail.x - LEGEND - 8.0;
                ui.vertical(|ui| {
                    ui.set_width(plot_width);
                    let height = room(gaps).max(LANE_LEAST);
                    let size = [plot_width, height];
                    self.scrolled_lanes_ui(
                        ui,
                        &plotted,
                        times,
                        shown,
                        size,
                        [avail.y, head],
                        &mut highlighted,
                    );
                });
                ui.vertical(|ui| {
                    ui.set_width(LEGEND);
                    let output =
                        egui::ScrollArea::vertical()
                            .id_salt("totals-legend")
                            .show(ui, |ui| {
                                legend_ui(ui, &plotted, at, false, &mut highlighted);
                            });
                    self.drawn_legend = Some(output.inner_rect);
                });
            });
        } else {
            // too narrow for both side by side: the legend under the lanes, a line a total; its
            // room all of it where the lanes keep their height, else what they leave (three
            // lines at least, scrolled), the lanes taking the rest and scrolling in it where it
            // is less than they need
            let entries: usize = lanes.iter().map(|l| l.lines.len()).sum();
            let legend = entries as f32 * (LINE + LINE_GAP) + 6.0;
            let least = (3.0 * (LINE + LINE_GAP)).min(legend);
            let left = avail.y - 10.0 - head - gaps;
            let legend_room = if left - LANE_FLOOR * n >= legend {
                legend
            } else {
                // the lanes scroll: the legend whole where it leaves a lane in view with the
                // line which says how many follow, else what that leaves (with its own line)
                let a_lane = head + LANE_LEAST + UNDER + self.axis_height + MORE_BELOW;
                legend.min((avail.y - 10.0 - a_lane).max(least + MORE_BELOW))
            };
            let height = ((avail.y - 10.0 - head - gaps - legend_room) / n).max(LANE_LEAST);
            let fill = p.panel;
            self.scrolled_lanes_ui(
                ui,
                &plotted,
                times,
                shown,
                [avail.x, height],
                [avail.y - 10.0 - legend_room, head],
                &mut highlighted,
            );
            ui.add_space(6.0);
            // what the lanes left, as they were drawn: where that is less than the legend, it
            // ends on a whole entry with how many follow said under it
            let room = ui.available_height().max(least);
            let rows: Vec<[f32; 2]> = (0..entries)
                .map(|k| {
                    let top = k as f32 * (LINE + LINE_GAP);
                    [top, top + LINE]
                })
                .collect();
            let kept = ui.scope_id().with("totals-legend-offset");
            let offset: f32 = ui.ctx().data(|d| d.get_temp(kept)).unwrap_or_default();
            let end = list_end(&rows, offset + room);
            let output = egui::ScrollArea::vertical()
                .id_salt("totals-legend")
                .min_scrolled_height(0.0)
                .max_height(end.map_or(room, |(end, _)| end - offset))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = LINE_GAP;
                    legend_ui(ui, &plotted, at, true, &mut highlighted);
                });
            let now = output.state.clamped_offset().y;
            ui.ctx().data_mut(|d| d.insert_temp(kept, now));
            scroll_fades_at(ui, &output, fill, [true, end.is_none()]);
            self.drawn_legend = Some(output.inner_rect);
            if let Some((_, hidden)) = end {
                more_below(ui, output.inner_rect, hidden);
                ui.add_space(MORE_BELOW);
            }
        }
        if highlighted != self.highlighted {
            self.highlighted = highlighted;
            ui.ctx().request_repaint();
        }
    }

    /// The lanes ([`TotalsView::lanes_ui`]) in the room `[height, head]` (points high, with so
    /// much over the first): where they need more they scroll, the view ending on a whole lane
    /// with how many follow said under it.
    #[expect(clippy::too_many_arguments)]
    fn scrolled_lanes_ui(
        &mut self,
        ui: &mut Ui,
        plotted: &Plotted<'_>,
        times: &[f64],
        shown: f64,
        size: [f32; 2],
        [room, head]: [f32; 2],
        highlighted: &mut Option<usize>,
    ) {
        let [width, mut height] = size;
        let axis = self.axis_height;
        let n = plotted.lanes.len();
        // (under a lane but the last the lower half of its lowest label)
        let rows = |height: f32, last: f32| -> Vec<[f32; 2]> {
            (0..n)
                .map(|k| {
                    let top = head + k as f32 * (height + LANE_GAP);
                    let under = if k + 1 == n { last } else { UNDER };
                    [top, top + height + under]
                })
                .collect()
        };
        // where the lanes need more than their room they scroll, and the time axis, the last
        // lane's else, is under them all: in view wherever they are scrolled to
        let pinned = rows(height, axis).last().is_some_and(|r| r[1] > room + 0.5);
        let (rows, room) = if pinned {
            let room = room - axis;
            // the lanes in view fill their room: as many as show whole at this height with the
            // line under them, each as high as that leaves
            let taken = |m: usize, height: f32| {
                head + m as f32 * height + (m - 1) as f32 * LANE_GAP + UNDER + MORE_BELOW
            };
            let whole = (1..n)
                .rev()
                .find(|&m| taken(m, height) <= room)
                .unwrap_or(1);
            height += ((room - taken(whole, height)) / whole as f32).max(0.0);
            (rows(height, UNDER), room)
        } else {
            (rows(height, axis), room)
        };
        let size = [width, height];
        let kept = ui.scope_id().with("totals-lanes-offset");
        let offset: f32 = ui.ctx().data(|d| d.get_temp(kept)).unwrap_or_default();
        let end = list_end(&rows, offset + room);
        let output = egui::ScrollArea::vertical()
            .id_salt("totals-lanes")
            // (as low as a single lane: no lower bound of its own, which would show a part of
            // the next)
            .min_scrolled_height(0.0)
            .max_height(end.map_or(room, |(end, _)| end - offset))
            .show(ui, |ui| {
                ui.add_space(head);
                self.lanes_ui(ui, plotted, times, shown, size, pinned, highlighted);
                if pinned {
                    ui.add_space(UNDER);
                }
            });
        let now = output.state.clamped_offset().y;
        ui.ctx().data_mut(|d| d.insert_temp(kept, now));
        self.drawn_view = Some(output.inner_rect);
        scroll_fades_at(
            ui,
            &output,
            theme_in(ui).palette.panel,
            [true, end.is_none()],
        );
        if let (Some(_), Some(lane)) = (end, self.drawn_lanes.first()) {
            // (the view ends under a lane's lowest label, which reaches into the room of the
            // next lane's caption beside it: that caption's top is not shown)
            let view = output.inner_rect;
            let caption = egui::Rect::from_min_max(
                egui::pos2(lane.frame.left() - 1.0, view.bottom() - (UNDER - 3.0)),
                view.right_bottom(),
            );
            ui.painter()
                .rect_filled(caption, 0.0, theme_in(ui).palette.panel);
        }
        if pinned {
            let spacing = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
            self.axis_ui(ui, plotted, times, width);
            ui.spacing_mut().item_spacing.y = spacing;
        }
        if let Some((_, hidden)) = end {
            // (under the lanes, and under their time axis where it is under them)
            let list = output.inner_rect.with_max_y(ui.cursor().top());
            more_below(ui, list, hidden);
            ui.add_space(MORE_BELOW);
        }
    }

    /// The lanes, each `size` (width, height), over the output times `times` with the time
    /// `shown` marked; `pinned`: without the time axis, which is under them all
    /// ([`TotalsView::axis_ui`]); `highlighted` set to the total pointed at.
    #[expect(clippy::too_many_arguments)]
    fn lanes_ui(
        &mut self,
        ui: &mut Ui,
        plotted: &Plotted<'_>,
        times: &[f64],
        shown: f64,
        size: [f32; 2],
        pinned: bool,
        highlighted: &mut Option<usize>,
    ) {
        // (the gaps between the lanes are their own, counted in their heights)
        ui.spacing_mut().item_spacing.y = 0.0;
        let t = theme_in(ui);
        let p = t.palette;
        let dark = t.is_dark();
        let unit = voxstrata_doc::format::time_unit(times);
        let [plot_width, height] = size;
        let Plotted {
            lanes,
            totals,
            series,
        } = *plotted;
        let highlighted_now = self.highlighted;
        let mut drawn = Vec::new();
        let mut drawn_lanes = Vec::new();
        // one span of time for all the lanes, edge to edge: the times any total shown has a
        // value at and the time shown, with the room about them (a lane of its own span, as a
        // rate's which has no value at the first output time, would not lie over the axis)
        let over = shown_times(plotted, shown).map(|[lo, hi]| {
            let room = f64::from(crate::axes::MARGIN) * (hi - lo);
            [(lo - room) / unit.seconds, (hi + room) / unit.seconds]
        });
        for (k, lane) in lanes.iter().enumerate() {
            let last = k + 1 == lanes.len();
            // the last lane is the time axis' higher (but where the lanes scroll: the axis is
            // under them then, in view)
            let with_axis = last && !pinned;
            let x_axis = if with_axis { self.axis_height } else { 0.0 };
            let height = height + x_axis;
            if k > 0 {
                ui.add_space(LANE_GAP);
            }
            // the unit along the lane where it is high enough, else as a caption over it (the
            // legend's values name it too)
            let fits = along(ui, lane, height - x_axis);
            let plot_height = height;
            let units = if fits {
                lane.units.clone()
            } else {
                String::new()
            };
            // at least two values labelled up the lane: its bounds round out to two steps of
            // the labels' (a total which hardly changes otherwise has a single label)
            let values = lane.lines.iter().flat_map(|&(slot, factor)| {
                series[slot]
                    .map(|i| &totals.series[i])
                    .into_iter()
                    .flat_map(move |s| s.values.iter().map(move |v| v * factor))
                    .filter(|v| v.is_finite())
            });
            let bounds = two_steps(values, plot_height - x_axis);
            drawn_lanes.push(DrawnLane {
                units: lane.units.clone(),
                along: fits,
                bounds,
                height: plot_height - x_axis,
                rect: egui::Rect::NOTHING,
                lines: Vec::new(),
                frame: egui::Rect::NOTHING,
                time: [0.0; 2],
            });
            let top_left = ui.cursor().min;
            let first = totals.time.first().map_or(0.0, |t| t / unit.seconds);
            let end = totals.time.last().map_or(0.0, |t| t / unit.seconds);
            let mut lines: Vec<Vec<[f64; 2]>> = Vec::new();
            let response = with_grid(egui_plot::Plot::new(("totals", k)))
                .height(plot_height)
                .include_y(bounds[0])
                .include_y(bounds[1])
                .width(plot_width)
                .allow_drag(false)
                .allow_zoom(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .show_background(false)
                .show_grid([false, true])
                .y_grid_spacer(value_grid)
                .x_grid_spacer(time_grid(first, end))
                .show_axes([with_axis, true])
                .custom_x_axes(vec![crate::axes::x_axis(if with_axis && self.time_named {
                    unit.name
                } else {
                    ""
                })])
                .custom_y_axes(vec![y_axis(units)])
                .show(ui, |plot| {
                    if let Some([lo, hi]) = over {
                        plot.set_plot_bounds_x(lo..=hi);
                    }
                    plot.vline(
                        egui_plot::VLine::new("time shown", shown / unit.seconds).color(p.muted),
                    );
                    for &(slot, factor) in &lane.lines {
                        let Some(s) = series[slot].map(|i| &totals.series[i]) else {
                            continue;
                        };
                        // the line highlighted stands out, the others step back
                        let (width, alpha) = match highlighted_now {
                            Some(h) if h == slot => (2.5, 1.0),
                            Some(_) => (1.5, DIMMED),
                            None => (1.5, 1.0),
                        };
                        let colour = colour(slot, dark).gamma_multiply(alpha);
                        drawn.push(TotalLine {
                            letter: LETTERS[slot],
                            width,
                            alpha,
                            highlighted: highlighted_now.map(|h| h == slot),
                        });
                        let mut runs: Vec<Vec<[f64; 2]>> = vec![Vec::new()];
                        for (k, &v) in s.values.iter().enumerate() {
                            match totals.time.get(k) {
                                Some(&time) if v.is_finite() => runs
                                    .last_mut()
                                    .expect("a run")
                                    .push([time / unit.seconds, v * factor]),
                                _ => runs.push(Vec::new()),
                            }
                        }
                        for run in runs.into_iter().filter(|r| !r.is_empty()) {
                            lines.push(run.clone());
                            let name = label(s).to_owned();
                            if run.len() == 1 {
                                plot.points(
                                    egui_plot::Points::new(name, run)
                                        .id(("total", slot))
                                        .color(colour)
                                        .radius(2.0),
                                );
                            } else {
                                plot.line(
                                    egui_plot::Line::new(name, run)
                                        .id(("total", slot))
                                        .color(colour)
                                        .width(width),
                                );
                            }
                        }
                    }
                });
            let lines: Vec<Vec<egui::Pos2>> = lines
                .iter()
                .map(|line| {
                    line.iter()
                        .map(|&p| response.transform.position_from_point(&p.into()))
                        .collect()
                })
                .collect();
            if !fits && !lane.units.is_empty() {
                // over the plot, from its left edge: clear of its lines and of the axis' labels
                let frame = *response.transform.frame();
                let text = RichText::new(&lane.units).color(p.muted).size(t.text.small);
                let at = egui::Rect::from_min_max(
                    frame.left_top() - egui::vec2(0.0, CAPTION),
                    egui::pos2(top_left.x + plot_width, frame.top()),
                );
                // a child of its own: the lanes' layout goes on under the plot, not under it
                ui.new_child(egui::UiBuilder::new().max_rect(at))
                    .add(egui::Label::new(text).selectable(false));
            }
            if let Some(lane) = drawn_lanes.last_mut() {
                lane.lines = lines;
                lane.frame = *response.transform.frame();
                let over = response.transform.bounds().range_x();
                lane.time = [*over.start(), *over.end()];
                // its caption, and its plot with its axes
                let caption = if fits { 0.0 } else { CAPTION };
                lane.rect = egui::Rect::from_min_max(
                    top_left - egui::vec2(0.0, caption),
                    egui::pos2(top_left.x + plot_width, ui.min_rect().bottom()),
                );
            }
            response.response.clone().on_hover_text(&lane.title);
            if let Some(item) = response.hovered_plot_item {
                *highlighted =
                    (0..MAX_TOTALS).find(|&slot| item == egui_plot::ItemId::new(("total", slot)));
            }
        }
        // (the time axis: under the last lane's frame, where it is not under them all)
        self.drawn_axis = drawn_lanes.last().filter(|_| !pinned).map(|lane| {
            egui::Rect::from_min_max(lane.frame.left_bottom(), lane.rect.right_bottom())
        });
        self.drawn = drawn;
        self.drawn_lanes = drawn_lanes;
    }

    /// The time axis alone, `width` wide, over the times of the lanes drawn: under the lanes
    /// where they scroll, so that it stays in view.
    fn axis_ui(&mut self, ui: &mut Ui, plotted: &Plotted<'_>, times: &[f64], width: f32) {
        let Some(over) = self.drawn_lanes.first().map(|lane| lane.time) else {
            return;
        };
        let unit = voxstrata_doc::format::time_unit(times);
        let first = plotted
            .totals
            .time
            .first()
            .map_or(0.0, |t| t / unit.seconds);
        let end = plotted.totals.time.last().map_or(0.0, |t| t / unit.seconds);
        // (a plot of no height but its axis'; its value axis as wide as the lanes', unmarked)
        let response = with_grid(egui_plot::Plot::new("totals-time"))
            .height(self.axis_height + 1.0)
            .width(width)
            .allow_drag(false)
            .allow_zoom(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .show_background(false)
            .show_grid(false)
            .show_x(false)
            .show_y(false)
            .x_grid_spacer(time_grid(first, end))
            .show_axes([true, true])
            .custom_x_axes(vec![crate::axes::x_axis(if self.time_named {
                unit.name
            } else {
                ""
            })])
            .custom_y_axes(vec![y_axis(String::new()).formatter(|_, _| String::new())])
            .show(ui, |plot| {
                plot.set_plot_bounds_x(over[0]..=over[1]);
                plot.set_plot_bounds_y(0.0..=1.0);
            });
        let frame = *response.transform.frame();
        self.drawn_axis = Some(egui::Rect::from_min_max(
            frame.left_bottom(),
            egui::pos2(frame.right(), ui.min_rect().bottom()),
        ));
    }
}

/// Whether the unit of `lane` fits along its axis, `height` points high; else it is a caption
/// over the lane.
fn along(ui: &Ui, lane: &Lane, height: f32) -> bool {
    let galley = egui::WidgetText::from(lane.units.as_str()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    galley.size().x + 8.0 <= height
}

/// The height of the time axis under the last lane: its labels, and its name where `named`,
/// points.
fn time_axis(ui: &Ui, named: bool) -> f32 {
    let rows = if named { 2.0 } else { 1.0 };
    rows * (ui.text_style_height(&egui::TextStyle::Body) + 4.0) + 4.0
}

/// The times (s) from the first to the last at which a total plotted has a value, with the
/// time `shown`; none where they are one time.
fn shown_times(plotted: &Plotted<'_>, shown: f64) -> Option<[f64; 2]> {
    let (mut lo, mut hi) = (shown, shown);
    for lane in plotted.lanes {
        for &(slot, _) in &lane.lines {
            let Some(s) = plotted.series[slot].map(|i| &plotted.totals.series[i]) else {
                continue;
            };
            for (&time, v) in plotted.totals.time.iter().zip(&s.values) {
                if v.is_finite() {
                    lo = lo.min(time);
                    hi = hi.max(time);
                }
            }
        }
    }
    (hi > lo).then_some([lo, hi])
}

/// The bounds of a lane `height` points high (its plot's) over `values`: rounded out to the
/// least step of the labels (1, 2 or 5 times a power of ten, at least [`Y_LABEL_SPACING`]
/// apart) such that two steps or more span them (one in a lane too low for three labels).
pub fn two_steps(values: impl Iterator<Item = f64>, height: f32) -> [f64; 2] {
    let (mut lo, mut hi) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    });
    if !lo.is_finite() || !hi.is_finite() {
        return [0.0, 1.0];
    }
    let constant = hi - lo <= 1e-9 * hi.abs().max(lo.abs()).max(1e-30);
    if constant {
        // a total which does not change: a span about it
        let pad = (hi.abs() * 0.05).max(1e-12);
        lo = (lo - pad).max(-f64::MAX);
        hi = (hi + pad).min(f64::MAX);
    }
    // the labels' step: the least nice one which keeps them apart over a span of two steps, or of
    // one where the lane is too low for two (the plot's room about them takes its share)
    let spacing = f64::from(Y_LABEL_SPACING);
    let height = f64::from(height) / (1.0 + 2.0 * f64::from(crate::axes::MARGIN));
    let least = if height + 0.01 < 2.0 * spacing {
        1.0
    } else {
        2.0
    };
    let height = height.max(least * spacing);
    if least < 2.0 && lo < 0.0 && hi > 0.0 {
        // a low lane about zero, which no two steps fit: zero and a step to the farther side,
        // the nearer side as high as its values; where those are too high for it, their own span,
        // zero alone labelled (the legend has the values)
        let far = hi.max(-lo);
        let near = hi.min(-lo);
        let step = nice_step(far).max(far);
        return match (step / (step + near) * height >= spacing, hi > -lo) {
            (true, true) => [lo, step],
            (true, false) => [-step, hi],
            (false, _) => [lo, hi],
        };
    }
    // (half the span, of the halves: the span of values at both ends of the numbers is beyond
    // them)
    let mut step = nice_step(hi / 2.0 - lo / 2.0);
    // a few steps up always end the search but at the ends of the numbers, where a step or a
    // bound is no number any more: there the values' own span is all there is to show
    for _ in 0..STEP_ROUNDS {
        let a = (lo / step).floor() * step;
        let b = (hi / step).ceil() * step;
        let b = b.max(a + least * step);
        if !(a.is_finite() && b.is_finite() && a < b) {
            break;
        }
        if step / (b - a) * height >= f64::from(Y_LABEL_SPACING) {
            return [a, b];
        }
        if least < 2.0 && !constant && b - a > 3.0 * (hi - lo) {
            // a low lane about a round number, which every step has as a bound: the curve
            // filling it is worth more than a second label
            return [lo, hi];
        }
        step = next_nice(step);
    }
    [lo, hi]
}

/// The most steps tried for a lane's bounds ([`two_steps`]): each is the next nice one, about
/// three a decade, and a lane's labels are apart within a few.
const STEP_ROUNDS: usize = 64;

/// The course of a total shown, as read.
#[derive(Clone, Debug, PartialEq)]
pub struct Course {
    /// Its letter.
    pub letter: char,
    /// Its name in the store.
    pub name: String,
    /// The times, s.
    pub times: Vec<f64>,
    /// Its value at each (none: not written).
    pub values: Vec<Option<f64>>,
}

/// A lane as it was drawn last.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnLane {
    /// Its units.
    pub units: String,
    /// Whether they are written along its axis (else as a caption over it).
    pub along: bool,
    /// Its bounds up the plot.
    pub bounds: [f64; 2],
    /// The height of its plot, points (its axis' but the time axis').
    pub height: f32,
    /// Where it is: its caption where it has one, its plot with its axes.
    pub rect: egui::Rect,
    /// Its lines, where they run.
    pub lines: Vec<Vec<egui::Pos2>>,
    /// Its plot's frame, within its axes.
    pub frame: egui::Rect,
    /// The times at the left and the right edge of its frame, in the time axis' unit.
    pub time: [f64; 2],
}

/// The width of a column of Choose.
const COLUMN: f32 = 230.0;

/// The width of Choose: two columns and the gap between them.
const CHOOSE: f32 = 2.0 * COLUMN + 16.0;

/// The width of the legend beside the lanes.
const LEGEND: f32 = 190.0;

/// The lanes' width at their narrowest beside the legend; narrower, the legend goes under them.
const NARROWEST_PLOT: f32 = 200.0;

/// The height of a line of the legend under the lanes, and the gap between two.
const LINE: f32 = 16.0;
const LINE_GAP: f32 = 2.0;

/// The totals plotted: their lanes, the store's totals and the series of the slots.
#[derive(Clone, Copy)]
struct Plotted<'a> {
    lanes: &'a [Lane],
    totals: &'a Totals,
    series: &'a [Option<usize>],
}

/// The legend of the totals `plotted`, their values at the output time `at`: each on two lines
/// (its name, its value), else `one_line`; `highlighted` set to the total pointed at or focused.
fn legend_ui(
    ui: &mut Ui,
    plotted: &Plotted<'_>,
    at: Option<usize>,
    one_line: bool,
    highlighted: &mut Option<usize>,
) {
    for lane in plotted.lanes {
        for &(slot, _) in &lane.lines {
            let Some(s) = plotted.series[slot].map(|i| &plotted.totals.series[i]) else {
                continue;
            };
            // a dash where the total has no value at the time shown (a run before its first
            // output time)
            let value = at
                .and_then(|k| s.values.get(k))
                .map(|&v| format_total(v, &s.units, &lane.units))
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| NO_VALUE.to_owned());
            let response = legend_entry(ui, slot, s, &value, one_line);
            if response.hovered() || response.has_focus() {
                *highlighted = Some(slot);
            }
        }
    }
}

/// The letter of slot `slot` on its colour.
fn badge(ui: &mut Ui, slot: usize, dark: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, colour(slot, dark));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        LETTERS[slot],
        egui::FontId::proportional(10.5),
        ink(dark),
    );
}

/// A total of the legend: its letter, what it is and its value at the time shown; focusable,
/// its description on hover.
fn legend_entry(
    ui: &mut Ui,
    slot: usize,
    s: &TotalSeries,
    value: &str,
    one_line: bool,
) -> egui::Response {
    let t = theme_in(ui);
    let p = t.palette;
    let dark = t.is_dark();
    let shown = RichText::new(value)
        .monospace()
        .size(t.text.small)
        .color(p.text);
    // its name whole, wrapped where it is long, never cut short
    let name = |ui: &mut Ui| {
        ui.add(
            egui::Label::new(RichText::new(label(s)).size(t.text.small))
                .wrap()
                .selectable(false),
        );
    };
    let row = ui
        .push_id(("total", slot), |ui| {
            ui.horizontal_top(|ui| {
                badge(ui, slot, dark);
                if one_line {
                    // the value at the right end, the name before it
                    let value_width = ui
                        .fonts_mut(|f| {
                            f.layout_no_wrap(
                                value.to_owned(),
                                egui::FontId::monospace(t.text.small),
                                p.text,
                            )
                        })
                        .size()
                        .x;
                    let room = (ui.available_width() - value_width - 8.0).max(40.0);
                    let layout = egui::Layout::top_down(egui::Align::Min);
                    ui.allocate_ui_with_layout(egui::vec2(room, LINE), layout, |ui| {
                        ui.set_width(room);
                        name(ui);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.label(shown);
                    });
                } else {
                    // its value right under its name: the next total's further off
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        name(ui);
                        ui.label(shown);
                    });
                }
            })
            .response
        })
        .inner;
    let response = ui.interact(
        row.rect,
        ui.scope_id().with(("total-entry", slot)),
        egui::Sense::focusable_noninteractive(),
    );
    let said = format!("{} {}: {value}", LETTERS[slot], label(s));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &said));
    if response.has_focus() {
        ui.painter().rect_stroke(
            row.rect.expand(2.0),
            3.0,
            Stroke::new(1.0, p.accent),
            egui::StrokeKind::Outside,
        );
    }
    let hint = if s.description.is_empty() {
        label(s).to_owned()
    } else {
        format!("{}: {}", label(s), s.description)
    };
    response.on_hover_text(hint)
}

/// `the totals could not be read: why`, as a sentence.
fn error_sentence(why: &str) -> String {
    let why = why.trim_end_matches('.');
    format!("The totals could not be read: {why}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result4_total_is_called_as_its_name_says() {
        let named = [
            "glucose.amount",
            "glucose.inflow.wall",
            "glucose.residual",
            "glucose.storage_rate",
            "glucose.from_cells",
            "cells.ged.amount",
            "glucose.exchange",
            "odd",
        ]
        .map(mesh_total_name);
        assert_eq!(
            named,
            [
                "glucose amount",
                "glucose in through wall",
                "glucose balance residual",
                "glucose rate of change",
                "glucose from the cells",
                "ged in the cells",
                "glucose exchange with the cells",
                "odd",
            ]
        );
    }

    #[test]
    fn the_bounds_of_values_at_the_end_of_the_numbers_are_found() {
        // on a thread of its own: a search which has no end is told, not waited for
        for values in [
            vec![1e308, 1.7e308],
            vec![-1.7e308, 1.7e308],
            vec![f64::MAX, f64::MAX],
            vec![-f64::MAX, 0.0],
            vec![f64::MIN_POSITIVE, 2.0 * f64::MIN_POSITIVE],
            vec![5e-324, 1e-323],
        ] {
            for height in [LANE_LEAST, 200.0] {
                let (tell, told) = std::sync::mpsc::channel();
                let given = values.clone();
                std::thread::spawn(move || tell.send(two_steps(given.into_iter(), height)));
                let bounds = told.recv_timeout(std::time::Duration::from_secs(5));
                assert!(bounds.is_ok(), "no bounds for {values:?} in 5 s");
                let [a, b] = bounds.unwrap();
                assert!(
                    a < b && a.is_finite() && b.is_finite(),
                    "{values:?}: {a} to {b}"
                );
                for v in &values {
                    assert!((a..=b).contains(v), "{v} in {a} to {b}");
                }
            }
        }
    }

    #[test]
    fn a_low_lane_whose_values_cross_zero_has_two_labels() {
        // on a thread of its own: a search for its bounds which has no end is told, not waited for
        for (values, want) in [
            (vec![0.002, -0.4, -1.08], Some(2.0)),
            (vec![-0.001, 0.17], Some(0.2)),
            (vec![0.0, 0.17], Some(0.2)),
            (vec![-3.0, 4.0], None),
            (vec![99.9, 100.1], None),
        ] {
            let (tell, told) = std::sync::mpsc::channel();
            let given = values.clone();
            std::thread::spawn(move || tell.send(two_steps(given.into_iter(), LANE_LEAST)));
            let bounds = told.recv_timeout(std::time::Duration::from_secs(5));
            assert!(bounds.is_ok(), "no bounds for {values:?} in 5 s");
            let [a, b] = bounds.unwrap();
            for v in &values {
                assert!((a..=b).contains(v), "{v} in {a} to {b}");
            }
            let Some(want) = want else {
                // no two labels without flattening the curve: its values fill it
                assert_eq!([a, b], [values[0], values[1]]);
                continue;
            };
            // zero and one step from it, far enough apart for their labels
            let far = a.abs().max(b.abs());
            assert!((far - want).abs() < 1e-12, "{values:?}: {a} to {b}");
            let apart = far / (b - a) * f64::from(LANE_LEAST) / 1.1;
            assert!(
                apart >= f64::from(Y_LABEL_SPACING),
                "{values:?}: {apart} pt"
            );
        }
    }

    #[test]
    fn amounts_show_in_mol_with_their_own_prefix() {
        assert_eq!(format_total(1500.0, "mM*um^3", "fmol"), "1.50\u{a0}fmol");
        assert_eq!(format_total(200.0, "mM*um^3", "fmol"), "200\u{a0}amol");
        assert_eq!(
            format_total(-1.6e5, "mM*um^3", "pmol"),
            "\u{2212}160\u{a0}fmol"
        );
        assert_eq!(format_total(999.6, "mM*um^3", "fmol"), "1.00\u{a0}fmol");
        assert_eq!(format_total(0.0, "mM*um^3", "fmol"), "0.00\u{a0}fmol");
        assert_eq!(format_total(1.5, "mM", "mM"), "1.50\u{a0}mM");
        assert_eq!(format_total(1e-14, "1", ""), "1.00e\u{2212}14");
        assert_eq!(format_total(f64::NAN, "mM", "mM"), "");
    }

    #[test]
    fn the_time_shown_is_the_last_at_or_before() {
        let time = [0.0, 0.5, 1.0];
        assert_eq!(index_at(&time, -0.1), None);
        assert_eq!(index_at(&time, 0.0), Some(0));
        assert_eq!(index_at(&time, 0.9999999999), Some(2));
        assert_eq!(index_at(&time, 0.75), Some(1));
        assert_eq!(index_at(&time, 5.0), Some(2));
    }
}
