//! The totals of a run over time (voxstrata-viewer's `TotalsPlot`): the time courses the engine
//! writes (`totals/*`), at most [`MAX_TOTALS`] at once, each with a letter and a colour, a lane
//! per unit, the time shown marked and the legend's values at it. They start with the fields'
//! amounts; Choose lists every total by its group. A store's totals are read again whenever more
//! output times are written; a read which fails is told until one succeeds (Retry, or the next
//! times written).

use egui::{Color32, Key, RichText, Stroke, Ui};
use voxstrata_doc::format::{NBSP, display_units, format_number};
use voxstrata_io::result5::{TotalGroup, TotalSeries, Totals};
use voxstrata_ui::theme_in;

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

/// The lanes of the totals in `slots` (a lane per unit, in the order of their first total).
pub fn lanes(totals: &Totals, slots: &[Option<usize>]) -> Vec<Lane> {
    let mut lanes: Vec<(String, Lane)> = Vec::new();
    for (slot, series) in slots.iter().enumerate() {
        let Some(s) = series.and_then(|i| totals.series.get(i)) else {
            continue;
        };
        match lanes.iter_mut().find(|(units, _)| *units == s.units) {
            Some((_, lane)) => lane.lines.push((slot, 1.0)),
            None => lanes.push((
                s.units.clone(),
                Lane {
                    title: String::new(),
                    units: String::new(),
                    lines: vec![(slot, 1.0)],
                },
            )),
        }
    }
    lanes
        .into_iter()
        .map(|(units, mut lane)| {
            let shown = if let Some(suffix) = amount_suffix(&units) {
                let largest = lane
                    .lines
                    .iter()
                    .filter_map(|&(slot, _)| slots[slot].map(|i| &totals.series[i]))
                    .flat_map(|s| s.values.iter())
                    .filter(|v| v.is_finite())
                    .fold(0.0_f64, |m, v| m.max(v.abs()));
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
/// tag `inflow` is named (a run's portal veins), what flows in through it of the first field
/// (what the veins bring), at most [`MAX_TOTALS`]; else the first total.
pub fn first_shown(totals: &Totals, inflow: Option<&str>) -> Vec<usize> {
    let mut amounts: Vec<usize> = totals
        .series
        .iter()
        .enumerate()
        .filter(|(_, s)| s.group == TotalGroup::Amounts && !s.name.starts_with("cells."))
        .map(|(i, _)| i)
        .take(MAX_TOTALS)
        .collect();
    let first_field = amounts
        .first()
        .and_then(|&i| totals.series[i].name.strip_suffix(".amount"));
    if let Some(name) = inflow
        .zip(first_field)
        .map(|(tag, f)| format!("{f}.inflow.{tag}"))
        && let Some(i) = totals.series.iter().position(|s| s.name == name)
        && amounts.len() < MAX_TOTALS
    {
        amounts.push(i);
    }
    if amounts.is_empty() && !totals.series.is_empty() {
        vec![0]
    } else {
        amounts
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
    /// Whether the first totals were chosen (on the first read with any).
    chosen: bool,
    /// The slot highlighted (its legend entry or line pointed at or focused).
    highlighted: Option<usize>,
    /// The boundary tag whose inflows are shown first, beside the amounts (a run's portal
    /// veins).
    inflow: Option<String>,
}

impl TotalsView {
    /// Take the reads that came back; read the totals of `store` again where more output times
    /// were written, it is another store, or Retry asked.
    pub fn poll(&mut self, store: Option<&StoreInfo>) {
        let id = store.map_or(0, StoreInfo::id);
        if id != self.store {
            *self = TotalsView {
                store: id,
                inflow: self.inflow.take(),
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
        let gaps = 6.0 * lanes.len().saturating_sub(1) as f32;
        if avail.x >= LEGEND + 8.0 + NARROWEST_PLOT {
            ui.horizontal_top(|ui| {
                let plot_width = avail.x - LEGEND - 8.0;
                ui.vertical(|ui| {
                    ui.set_width(plot_width);
                    let height = ((avail.y - 4.0 - gaps) / lanes.len().max(1) as f32).max(40.0);
                    self.lanes_ui(
                        ui,
                        &plotted,
                        times,
                        shown,
                        [plot_width, height],
                        &mut highlighted,
                    );
                });
                ui.vertical(|ui| {
                    ui.set_width(LEGEND);
                    egui::ScrollArea::vertical()
                        .id_salt("totals-legend")
                        .show(ui, |ui| {
                            legend_ui(ui, &plotted, at, false, &mut highlighted);
                        });
                });
            });
        } else {
            // too narrow for both side by side: the legend under the lanes, a line a total,
            // scrolled where the lanes at their lowest leave too little room for all
            let entries: usize = lanes.iter().map(|l| l.lines.len()).sum();
            let legend = entries as f32 * (LINE + LINE_GAP) + 6.0;
            let height = ((avail.y - 4.0 - gaps - legend) / lanes.len().max(1) as f32).max(40.0);
            self.lanes_ui(
                ui,
                &plotted,
                times,
                shown,
                [avail.x, height],
                &mut highlighted,
            );
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("totals-legend")
                .max_height((avail.y - 4.0 - height * lanes.len() as f32 - gaps - 6.0).max(LINE))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = LINE_GAP;
                    legend_ui(ui, &plotted, at, true, &mut highlighted);
                });
        }
        if highlighted != self.highlighted {
            self.highlighted = highlighted;
            ui.ctx().request_repaint();
        }
    }

    /// The lanes, each `size` (width, height), over the output times `times` with the time
    /// `shown` marked; `highlighted` set to the total pointed at.
    fn lanes_ui(
        &self,
        ui: &mut Ui,
        plotted: &Plotted<'_>,
        times: &[f64],
        shown: f64,
        size: [f32; 2],
        highlighted: &mut Option<usize>,
    ) {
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
        for (k, lane) in lanes.iter().enumerate() {
            let last = k + 1 == lanes.len();
            // the unit along the lane where the lane is high enough for it (the legend's values
            // name it too)
            let along = egui::WidgetText::from(lane.units.as_str()).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            );
            let x_axis = if last {
                2.0 * along.size().y + 4.0
            } else {
                0.0
            };
            let units = if along.size().x + 8.0 <= height - x_axis {
                lane.units.clone()
            } else {
                String::new()
            };
            if k > 0 {
                ui.add_space(6.0);
            }
            let response = egui_plot::Plot::new(("totals", k))
                .height(height)
                .width(plot_width)
                .allow_drag(false)
                .allow_zoom(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .show_background(false)
                .show_grid([false, true])
                .show_axes([last, true])
                .custom_x_axes(vec![
                    egui_plot::AxisHints::new_x()
                        .label(if last { unit.name } else { "" })
                        .formatter(|m, _| crate::app::axis_label(m.value))
                        .label_spacing(28.0..=48.0),
                ])
                .custom_y_axes(vec![
                    egui_plot::AxisHints::new_y()
                        .label(units)
                        .formatter(|m, _| crate::app::axis_label(m.value))
                        .min_thickness(48.0)
                        .label_spacing(16.0..=28.0),
                ])
                .show(ui, |plot| {
                    plot.vline(
                        egui_plot::VLine::new("time shown", shown / unit.seconds).color(p.muted),
                    );
                    for &(slot, factor) in &lane.lines {
                        let Some(s) = series[slot].map(|i| &totals.series[i]) else {
                            continue;
                        };
                        let colour = colour(slot, dark);
                        let width = if self.highlighted == Some(slot) {
                            2.5
                        } else {
                            1.5
                        };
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
            response.response.clone().on_hover_text(&lane.title);
            if let Some(item) = response.hovered_plot_item {
                *highlighted =
                    (0..MAX_TOTALS).find(|&slot| item == egui_plot::ItemId::new(("total", slot)));
            }
        }
    }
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
    let name = |ui: &mut Ui| {
        ui.add(
            egui::Label::new(RichText::new(label(s)).size(t.text.small))
                .truncate()
                .selectable(false),
        );
    };
    let row = ui
        .push_id(("total", slot), |ui| {
            if one_line {
                // the value at the right end, the name truncated before it, on a line of its
                // own height
                let size = egui::vec2(ui.available_width(), LINE);
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_height(LINE);
                    badge(ui, slot, dark);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(shown.clone());
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), name);
                    });
                })
                .response
            } else {
                ui.horizontal(|ui| {
                    badge(ui, slot, dark);
                    name(ui);
                })
                .response
            }
        })
        .inner;
    if !one_line {
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.label(shown);
        });
    }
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
