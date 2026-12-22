//! The probe: the value of each panel's variable at the point under the pointer, at the time
//! shown, and below them the steady perfusion there (its pressure and speed) where the store
//! has one.
//!
//! Of a voxel store the values are as stored (float32) at the finest level written then, which
//! it names (`level 0`); "no value" where the store holds none (a lumen), "Off the grid" beside
//! the grid. Of a mesh ([`MeshPoints`]) the point is located in the cell holding it, where the
//! mesh is held (here, or in the mesh worker): a field's value is interpolated by the point's
//! barycentric weights in it, a cell value's is the cell's, flat, both in float64; "Off the
//! mesh" where no cell holds it. Over a panel drawing a mesh's volume the readout says that what
//! the panel draws is resampled (the value read is still the store's at the point). In the iso
//! mode, where only a surface gives a point, "Point at a surface".
//!
//! Each row stands alone: a value that could not be read says "not read", and below the rows
//! why and what to do; the other rows are read still.
//!
//! A value is always of the time shown: a new time empties it until its own arrives, while a
//! move keeps the last value until the next.

use std::sync::Arc;

use voxstrata_data::DataError;
use voxstrata_data::mesh::MeshSource;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::format::format_quantity;
use voxstrata_doc::present::PointsWant;
use voxstrata_render::Hit;
use voxstrata_render::volume::VolumeGrid;

use crate::mesh_bricks::Resampler;
use crate::reads::Reads;

/// What the panel under the pointer picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aim {
    /// The point of a slice's plane (none beside the grid).
    Plane,
    /// A surface only (the iso mode).
    Surfaces,
    /// The faces of a cutaway, the cloud of a volume (none beside them).
    Solid,
}

/// The images of a voxel store's perfusion: its pressure and its velocity's components.
#[derive(Clone, Default)]
pub struct BrickFlow {
    /// The pressure.
    pub pressure: Option<Arc<dyn BrickSource>>,
    /// The velocity along x, y and z.
    pub velocity: Option<[Arc<dyn BrickSource>; 3]>,
}

/// A variable of a mesh as the probe reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshProbeVar {
    /// Its name, as the panels name it.
    pub name: String,
    /// Its key in the store ([`voxstrata_data::mesh::MeshVar::key`]).
    pub key: String,
    /// Its units.
    pub units: String,
}

/// The variables of a mesh, read at points where the mesh is held.
#[derive(Clone)]
pub struct MeshPoints {
    /// The mesh store (its times).
    pub source: Arc<dyn MeshSource>,
    /// The variables the panels show, each once.
    pub vars: Vec<MeshProbeVar>,
    /// Where the mesh is held: there each point is located and its values read.
    pub reader: Resampler,
    /// The perfusion's pressure (its key and units), where the store has a perfusion.
    pub flow: Option<MeshProbeVar>,
}

/// What the probe and the time courses read at points.
#[derive(Clone)]
pub enum Readable {
    /// A brick source per variable (a voxel store's fields, a mesh's volume), and the
    /// perfusion's images where the store has them.
    Bricks {
        /// Per variable its name and bricks.
        vars: Vec<(String, Arc<dyn BrickSource>)>,
        /// The perfusion.
        flow: BrickFlow,
    },
    /// A mesh's variables.
    Mesh(MeshPoints),
}

impl From<&[(String, Arc<dyn BrickSource>)]> for Readable {
    fn from(vars: &[(String, Arc<dyn BrickSource>)]) -> Readable {
        Readable::Bricks {
            vars: vars.to_vec(),
            flow: BrickFlow::default(),
        }
    }
}

impl From<&Vec<(String, Arc<dyn BrickSource>)>> for Readable {
    fn from(vars: &Vec<(String, Arc<dyn BrickSource>)>) -> Readable {
        Readable::from(vars.as_slice())
    }
}

impl From<&Readable> for Readable {
    fn from(r: &Readable) -> Readable {
        r.clone()
    }
}

impl Readable {
    /// The variables which change over time in a store of `times` output times, the ones the
    /// time courses read: not those the same at every time, which the probe tells (of voxels the
    /// images kept once, of a mesh its pressure and its properties).
    pub fn over_time(&self, times: u32) -> Readable {
        match self {
            Readable::Bricks { vars, flow } => Readable::Bricks {
                vars: vars
                    .iter()
                    .filter(|(_, source)| times <= 1 || source.times() > 1)
                    .cloned()
                    .collect(),
                flow: flow.clone(),
            },
            Readable::Mesh(m) => {
                let steady: Vec<String> = m
                    .source
                    .variables()
                    .into_iter()
                    .filter(|v| {
                        matches!(
                            v.kind,
                            voxstrata_data::mesh::MeshVarKind::Pressure
                                | voxstrata_data::mesh::MeshVarKind::Property { .. }
                        )
                    })
                    .map(|v| v.key())
                    .collect();
                let mut m = m.clone();
                m.vars.retain(|v| !steady.contains(&v.key));
                Readable::Mesh(m)
            }
        }
    }

    /// The names of the variables, in order.
    pub fn names(&self) -> Vec<String> {
        match self {
            Readable::Bricks { vars, .. } => vars.iter().map(|(n, _)| n.clone()).collect(),
            Readable::Mesh(m) => m.vars.iter().map(|v| v.name.clone()).collect(),
        }
    }

    /// The units of variable `name`.
    pub fn units(&self, name: &str) -> String {
        match self {
            Readable::Bricks { vars, .. } => vars
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, s)| s.units())
                .unwrap_or_default(),
            Readable::Mesh(m) => m
                .vars
                .iter()
                .find(|v| v.name == name)
                .map(|v| v.units.clone())
                .unwrap_or_default(),
        }
    }

    /// Whether the store has a perfusion the probe reads.
    pub fn has_flow(&self) -> bool {
        match self {
            Readable::Bricks { flow, .. } => flow.pressure.is_some() || flow.velocity.is_some(),
            Readable::Mesh(m) => m.flow.is_some(),
        }
    }

    /// Whether points are read off a mesh (none: off a grid).
    pub fn is_mesh(&self) -> bool {
        matches!(self, Readable::Mesh(_))
    }

    /// What tells one store's variables from another's: a new one reads its points again.
    pub fn identity(&self) -> Vec<String> {
        match self {
            Readable::Bricks { vars, .. } => vars
                .iter()
                .map(|(n, s)| format!("{n}@{:p}", Arc::as_ptr(s).cast::<()>()))
                .collect(),
            Readable::Mesh(m) => m
                .vars
                .iter()
                .map(|v| format!("{}@{:p}", v.key, Arc::as_ptr(&m.source).cast::<()>()))
                .collect(),
        }
    }

    /// The output times (s, or the source's unit).
    pub fn time_values(&self) -> Vec<f64> {
        match self {
            Readable::Bricks { vars, .. } => vars
                .first()
                .map(|(_, s)| s.time_values())
                .unwrap_or_default(),
            Readable::Mesh(m) => m.source.times(),
        }
    }

    /// The number of leading output times written of every variable.
    pub fn written(&self) -> u32 {
        match self {
            Readable::Bricks { vars, .. } => {
                vars.iter().map(|(_, s)| s.written()).min().unwrap_or(0)
            }
            Readable::Mesh(m) => m.source.written(),
        }
    }
}

/// A value the probe read: none where the store holds no value there (or it is not read yet);
/// or why it could not be read, in a message whole (what happened, what to do). Each row of the
/// readout stands alone: one that fails leaves the others read.
pub type ProbeValue = Result<Option<f64>, String>;

/// The steady perfusion at a point.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowAt {
    /// The pressure (none: no value there), or why it could not be read.
    pub pressure: ProbeValue,
    /// Its units.
    pub pressure_units: String,
    /// The fluid velocity (none: no value there), or why it could not be read.
    pub velocity: Result<Option<[f64; 3]>, String>,
    /// Its units.
    pub velocity_units: String,
}

impl FlowAt {
    /// The speed: the velocity's length.
    pub fn speed(&self) -> ProbeValue {
        self.velocity
            .clone()
            .map(|v| v.map(|v| v.iter().map(|c| c * c).sum::<f64>().sqrt()))
    }
}

/// What the probe says.
#[derive(Clone, Debug, PartialEq)]
pub enum ProbeReading {
    /// The values of the panels' variables at the point.
    Value {
        /// Per panel its variable and the value (none: no value there, or not read yet), or
        /// why it could not be read.
        per_panel: Vec<(String, ProbeValue)>,
        /// The level read; none of a mesh, whose values are read at the point itself.
        level: Option<u8>,
        /// The point, um.
        position_um: [f64; 3],
        /// The steady perfusion there, where the store has one (none: not read yet).
        flow: Option<FlowAt>,
    },
    /// The point is beside the grid.
    OffTheGrid,
    /// No cell of the mesh holds the point.
    OffTheMesh,
    /// The iso mode found no surface under the pointer.
    PointAtASurface,
}

impl ProbeReading {
    /// What a reading without values says.
    pub fn text(&self) -> Option<&'static str> {
        match self {
            ProbeReading::Value { .. } => None,
            ProbeReading::OffTheGrid => Some("Off the grid"),
            ProbeReading::OffTheMesh => Some("Off the mesh"),
            ProbeReading::PointAtASurface => Some("Point at a surface"),
        }
    }

    /// The rows that could not be read, each named (its variable, `pressure`, `speed`) with
    /// why.
    pub fn unread(&self) -> Vec<(String, String)> {
        let ProbeReading::Value {
            per_panel, flow, ..
        } = self
        else {
            return Vec::new();
        };
        let flow = flow
            .iter()
            .flat_map(|f| [("pressure", f.pressure.clone()), ("speed", f.speed())]);
        per_panel
            .iter()
            .map(|(name, v)| (name.as_str(), v.clone()))
            .chain(flow)
            .filter_map(|(name, v)| v.err().map(|why| (name.to_owned(), why)))
            .collect()
    }

    /// The name of the level read: `level 0`, and `level 0 \u{00b7} resampled` over a panel
    /// drawing a volume resampled from a mesh (its value is the store's at the point; what the
    /// panel draws there is resampled).
    pub fn level_text(level: u8, resampled: bool) -> String {
        if resampled {
            format!("level {level} \u{00b7} resampled")
        } else {
            format!("level {level}")
        }
    }
}

/// A value as the probe shows it: `1.50 mM`, or `no value`.
pub fn value_text(value: Option<f64>, units: &str) -> String {
    value.map_or_else(|| "no value".to_owned(), |v| format_quantity(v, units, 3))
}

/// What a row of the readout says in place of a value that could not be read (its reason is
/// said below the rows).
pub const NOT_READ: &str = "not read";

/// The message of the value of `name` that `e` kept from being read: what happened, and the
/// one thing to do, as Studio says it everywhere ([`voxstrata_doc::said`]).
fn unread_data(name: &str, e: &DataError) -> String {
    voxstrata_doc::said::values_unread(name, e)
}

/// The voxel of `grid`'s level `level` holding `p`, none beyond the grid's box (its faces are
/// the grid's).
pub fn voxel_at(grid: &VolumeGrid, level: u32, p: [f64; 3]) -> Option<[u32; 3]> {
    let size = f64::from(grid.voxel_size_at(level));
    let dims = grid.level_dims(level);
    let (lo, hi) = grid.bounds();
    let inside = (0..3).all(|a| {
        let slack = 1e-4 * f64::from(grid.voxel_size);
        p[a] >= f64::from(lo[a]) - slack && p[a] <= f64::from(hi[a]) + slack
    });
    inside.then(|| {
        [0, 1, 2].map(|a| {
            let v = ((p[a] - f64::from(grid.origin[a])) / size).floor();
            (v.max(0.0) as u32).min(dims[a].saturating_sub(1))
        })
    })
}

/// A read's key: of a grid the voxel, time and level, and the point's bits where a source reads
/// the point itself ([`BrickSource::resampled`]: its values are at points, not voxels); of a
/// mesh the time and the point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Voxel([u32; 3], u32, u8, Option<[u64; 3]>),
    Point(u32, [u64; 3]),
}

impl Key {
    fn time(self) -> u32 {
        match self {
            Key::Voxel(_, t, _, _) | Key::Point(t, _) => t,
        }
    }
}

/// What a read found: per variable its value (or why it could not be read), whether the point is
/// on the mesh (always of a grid), the perfusion there.
#[derive(Clone, Debug, Default)]
struct Found {
    values: Vec<ProbeValue>,
    on_mesh: bool,
    flow: Option<FlowAt>,
    /// Where on the mesh the point read lies (the point picked lies off its surface by the
    /// pick's error, a mesh far from the origin by its precision too); none: where picked.
    placed: Option<[f64; 3]>,
}

impl Found {
    /// Whether a value of it could not be read.
    fn failed(&self) -> bool {
        self.values.iter().any(Result::is_err)
            || self
                .flow
                .as_ref()
                .is_some_and(|f| f.pressure.is_err() || f.velocity.is_err())
    }
}

/// The probe of a window.
#[derive(Default)]
pub struct Probe {
    reads: Reads<(Key, Found)>,
    /// The read wanted last and the one running.
    wanted: Option<Key>,
    running: Option<Key>,
    /// The last values read, and their key.
    last: Option<(Key, Found)>,
    /// Whether the last values are read again (some could not be read, and the user asked).
    again: bool,
}

impl Probe {
    /// A probe.
    pub fn new() -> Probe {
        Probe::default()
    }

    /// Read the point again where a value of it could not be read (the user asked).
    pub fn retry(&mut self) {
        self.again = self.last.as_ref().is_some_and(|(_, found)| found.failed());
    }

    /// Whether the value of the point asked for last has not arrived yet.
    pub fn loading(&self) -> bool {
        self.wanted.is_some() && self.last.as_ref().map(|l| l.0) != self.wanted
    }

    /// The reading at `hit` (of a panel picking as `aim`) of `what` (the variables' bricks, or a
    /// mesh's: [`Readable`]) at output time `time`: none where the panel picks nothing and says
    /// nothing.
    pub fn at(
        &mut self,
        hit: Option<Hit>,
        aim: Aim,
        what: impl Into<Readable>,
        time: u32,
    ) -> Option<ProbeReading> {
        let what = what.into();
        self.collect();
        let Some(hit) = hit else {
            self.wanted = None;
            return match aim {
                Aim::Plane if what.is_mesh() => Some(ProbeReading::OffTheMesh),
                Aim::Plane => Some(ProbeReading::OffTheGrid),
                Aim::Surfaces => Some(ProbeReading::PointAtASurface),
                Aim::Solid => None,
            };
        };
        let position_um = hit.position.to_array().map(f64::from);
        match &what {
            Readable::Bricks { vars, flow } => self.at_bricks(vars, flow, position_um, time),
            Readable::Mesh(mesh) => self.at_mesh(mesh, position_um, f64::from(hit.error), time),
        }
    }

    fn at_bricks(
        &mut self,
        vars: &[(String, Arc<dyn BrickSource>)],
        flow: &BrickFlow,
        position_um: [f64; 3],
        time: u32,
    ) -> Option<ProbeReading> {
        let (_, first) = vars.first()?;
        let grid = first.grid();
        // the finest level written at this time (a store may hold level 0 at some times only)
        let level = vars
            .iter()
            .map(|(_, s)| s.finest_level(time))
            .max()
            .unwrap_or(0);
        let Some(voxel) = voxel_at(&grid, u32::from(level), position_um) else {
            self.wanted = None;
            return Some(ProbeReading::OffTheGrid);
        };
        let point = vars
            .iter()
            .any(|(_, s)| s.resampled())
            .then(|| position_um.map(f64::to_bits));
        let key = Key::Voxel(voxel, time, level, point);
        if self.start(key) {
            let sources = vars.to_vec();
            let flow = flow.clone();
            self.reads.spawn(async move {
                let mut values = Vec::with_capacity(sources.len());
                for (name, source) in &sources {
                    let read = source.sample_at(time, level, voxel, position_um).await;
                    values.push(match read {
                        Ok(v) => Ok(v.map(f64::from)),
                        Err(e) => Err(unread_data(name, &e)),
                    });
                }
                let flow = read_brick_flow(&flow, time, position_um).await;
                (
                    key,
                    Found {
                        values,
                        on_mesh: true,
                        flow,
                        placed: None,
                    },
                )
            });
        }
        Some(self.reading(
            vars.iter().map(|(n, _)| n.clone()).collect(),
            Some(level),
            position_um,
        ))
    }

    /// The reading of `mesh` at `position_um`, picked with the pick's `error` (um).
    fn at_mesh(
        &mut self,
        mesh: &MeshPoints,
        position_um: [f64; 3],
        error: f64,
        time: u32,
    ) -> Option<ProbeReading> {
        if mesh.vars.is_empty() && mesh.flow.is_none() {
            self.wanted = None;
            return None;
        }
        let key = Key::Point(time, position_um.map(f64::to_bits));
        if self.start(key) {
            let mesh = mesh.clone();
            self.reads.spawn(async move {
                let found = read_mesh(&mesh, time, position_um, error).await;
                (key, found)
            });
        }
        // off the mesh, as the last read of this time found (until the next arrives)
        if let Some((k, found)) = &self.last
            && k.time() == time
            && !found.on_mesh
        {
            return Some(ProbeReading::OffTheMesh);
        }
        Some(self.reading(
            mesh.vars.iter().map(|v| v.name.clone()).collect(),
            None,
            position_um,
        ))
    }

    /// Want the read of `key`: whether to start it (none running, not read last).
    fn start(&mut self, key: Key) -> bool {
        self.wanted = Some(key);
        if self.running.is_none() && (self.again || self.last.as_ref().map(|l| l.0) != Some(key)) {
            self.running = Some(key);
            self.again = false;
            true
        } else {
            false
        }
    }

    /// The reading of the variables `names` with the last values while they are of the time
    /// wanted.
    fn reading(
        &self,
        names: Vec<String>,
        level: Option<u8>,
        position_um: [f64; 3],
    ) -> ProbeReading {
        let time = self.wanted.map(Key::time);
        let found = self
            .last
            .as_ref()
            .filter(|(k, _)| Some(k.time()) == time)
            .map(|(_, f)| f);
        // where the point read lies on the mesh, once the read of this very point is in
        let position_um = self
            .last
            .as_ref()
            .filter(|(k, _)| Some(*k) == self.wanted)
            .and_then(|(_, f)| f.placed)
            .unwrap_or(position_um);
        ProbeReading::Value {
            per_panel: names
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    let v = found.and_then(|f| f.values.get(i).cloned());
                    (name, v.unwrap_or(Ok(None)))
                })
                .collect(),
            level,
            position_um,
            flow: found.and_then(|f| f.flow.clone()),
        }
    }

    /// The pointer is off the panels: nothing is wanted, and the read running ends unseen.
    pub fn leave(&mut self) {
        self.collect();
        self.wanted = None;
    }

    /// Take the reads that ended.
    fn collect(&mut self) {
        for (key, found) in self.reads.take() {
            if self.running == Some(key) {
                self.running = None;
            }
            self.last = Some((key, found));
        }
    }

    /// Whether reads are running (the window draws again when they end).
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }
}

/// The time index of `source` at time `time`: a steady image has one.
fn time_of(source: &dyn BrickSource, time: u32) -> u32 {
    time.min(source.times().saturating_sub(1))
}

/// The value of `source` (of `name`) at point `p` at time `time`, at the finest level written
/// then, or why it could not be read.
async fn read_brick_at(name: &str, source: &dyn BrickSource, time: u32, p: [f64; 3]) -> ProbeValue {
    let time = time_of(source, time);
    let level = source.finest_level(time);
    let Some(voxel) = voxel_at(&source.grid(), u32::from(level), p) else {
        return Ok(None);
    };
    match source.sample_at(time, level, voxel, p).await {
        Ok(v) => Ok(v.map(f64::from)),
        Err(e) => Err(unread_data(name, &e)),
    }
}

/// The perfusion of a voxel store at `p` at time `time` (none: the store has none).
async fn read_brick_flow(flow: &BrickFlow, time: u32, p: [f64; 3]) -> Option<FlowAt> {
    if flow.pressure.is_none() && flow.velocity.is_none() {
        return None;
    }
    let pressure = match &flow.pressure {
        Some(s) => read_brick_at("pressure", s.as_ref(), time, p).await,
        None => Ok(None),
    };
    let mut velocity = Ok(None);
    if let Some(components) = &flow.velocity {
        velocity = read_velocity(components, time, p).await;
    }
    Some(FlowAt {
        pressure,
        pressure_units: flow
            .pressure
            .as_ref()
            .map(|s| s.units())
            .unwrap_or_default(),
        velocity,
        velocity_units: flow
            .velocity
            .as_ref()
            .map(|c| c[0].units())
            .unwrap_or_default(),
    })
}

/// The velocity of a voxel store's components at `p` at time `time`: none where a component
/// has no value there.
async fn read_velocity(
    components: &[Arc<dyn BrickSource>; 3],
    time: u32,
    p: [f64; 3],
) -> Result<Option<[f64; 3]>, String> {
    let mut v = [0.0; 3];
    for ((slot, source), name) in v.iter_mut().zip(components).zip(["x", "y", "z"]) {
        let name = format!("the velocity along {name}");
        match read_brick_at(&name, source.as_ref(), time, p).await? {
            Some(c) => *slot = c,
            None => return Ok(None),
        }
    }
    Ok(Some(v))
}

/// What `mesh` holds at `p` (picked with the pick's `error`, um) at time `time`: its variables'
/// values, and the perfusion where the store has one; each standing alone, a value that could
/// not be read said why.
async fn read_mesh(mesh: &MeshPoints, time: u32, p: [f64; 3], error: f64) -> Found {
    let mut keys: Vec<String> = mesh.vars.iter().map(|v| v.key.clone()).collect();
    if let Some(pressure) = &mesh.flow {
        keys.push(pressure.key.clone());
    }
    let want = PointsWant {
        vars: keys,
        time,
        points: vec![p],
        velocity: mesh.flow.is_some(),
        // a point picked on the surface: read within the pick's error of it
        picked: vec![Some(error)],
    };
    let read = match mesh.reader.read_points(&want).await {
        Ok(read) => read,
        Err(e) => {
            // where the mesh is held could not read: every row says why
            let why = voxstrata_doc::said::unread("The values here", &e);
            return Found {
                values: vec![Err(why.clone()); mesh.vars.len()],
                on_mesh: true,
                flow: mesh.flow.as_ref().map(|pressure| FlowAt {
                    pressure: Err(why.clone()),
                    pressure_units: pressure.units.clone(),
                    velocity: Err(why),
                    velocity_units: "um/s".to_owned(),
                }),
                placed: None,
            };
        }
    };
    let names = mesh
        .vars
        .iter()
        .map(|v| v.name.as_str())
        .chain(mesh.flow.as_ref().map(|pressure| pressure.name.as_str()));
    let mut values: Vec<ProbeValue> = read
        .values
        .into_iter()
        .zip(names)
        .map(|(read, name)| match read {
            Ok(v) => Ok(v[0]),
            Err(e) => Err(unread_data(name, &e)),
        })
        .collect();
    let flow = mesh.flow.as_ref().map(|pressure| FlowAt {
        pressure: values.pop().unwrap_or(Ok(None)),
        pressure_units: pressure.units.clone(),
        velocity: Ok(read.velocity.first().copied().flatten()),
        velocity_units: "um/s".to_owned(),
    });
    Found {
        values,
        on_mesh: read.on_mesh[0],
        flow,
        placed: read.placed.first().copied().flatten(),
    }
}
