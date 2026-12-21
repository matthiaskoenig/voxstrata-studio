//! The stores of the finite element engine, contract `result/4` (voxstrata `docs/contracts.md`):
//! a 2D or 3D mesh (`mesh/*`), the P1 fields `fields/<id>` and the cell values `cells/<value>`
//! per output time with their extents (`extents/*`), and what does not change with time: the
//! steady perfusion (`flow/*`), the vessel trees (`vessels/*`), the fixed properties
//! (`properties/*`), the time courses (`totals/*`) and the information of the run (`run`).
//!
//! A store may still be written: the root's `written` counts the leading output times done, a
//! later time reads as [`DataError::NotWritten`], and [`MeshSource::refresh`] sees the times
//! added since.

mod mesh;
mod values;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

use contracts::{PRE_VOXSTRATA_REFUSED, RESULT_VERSION, ResultMeta};
use serde_json::Value;
use voxstrata_data::mesh::{
    FemMesh, Location, MeshSource, MeshSummary, MeshVar, MeshVarKind, NO_INDEX,
};
use voxstrata_data::{BoxFuture, DataError};

pub use values::DEFAULT_VALUE_CACHE;
use values::{ValueArray, Values, read_extents};

use crate::result5::totals::course;
use crate::result5::{TotalGroup, TotalSeries, Totals, Vessels};
use crate::zarr3::{Array, Store, metadata};
use crate::{IoError, refused};

/// The steady perfusion of a run: the pressure at the vertices and the velocity of the cells.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow4 {
    /// The pressure at each vertex in Pa.
    pub pressure: Arc<[f64]>,
    /// The mean velocity over each cell in um/s (z 0 in 2D).
    pub velocity: Arc<[[f64; 3]]>,
}

/// A property fixed over the run, as the store describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyInfo {
    /// Its name (`mesh.volume`, `zonation`).
    pub name: String,
    /// The units of its values.
    pub units: String,
    /// What it is, in a sentence.
    pub description: String,
    /// Where its values are.
    pub location: Location,
}

/// A result/4 store: its mesh, the descriptions of its variables, the extents of each output
/// time, the perfusion and the vessels; the values and the time courses are read on demand.
pub struct Result4Store {
    store: Arc<dyn Store>,
    /// The root attributes as last read.
    meta: RwLock<ResultMeta>,
    written: AtomicU32,
    mesh: Arc<FemMesh>,
    /// Its summary, made once.
    summary: MeshSummary,
    variables: Vec<MeshVar>,
    values: Values,
    cell_of_value: Arc<[u32]>,
    flow: Option<Flow4>,
    /// The largest speed of the flow, made once.
    peak_speed: Option<f64>,
    vessels: Option<Vessels>,
    properties: Vec<PropertyInfo>,
    /// Held by a refresh: one at a time, so `written` and the extents never go back.
    refreshing: futures_util::lock::Mutex<()>,
}

impl std::fmt::Debug for Result4Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Result4Store")
            .field("dim", &self.mesh.dim)
            .field("cells", &self.mesh.cells.len())
            .field("variables", &self.variables)
            .field("written", &self.written)
            .finish()
    }
}

/// The root attributes of the root group `root` (its `zarr.json`), checked against the contract.
/// A store of another version is refused, saying what it is and what is read.
fn meta_of(root: &Value) -> Result<ResultMeta, IoError> {
    let attributes = &root["attributes"];
    if attributes.get("slidesim").is_some() {
        return Err(refused(PRE_VOXSTRATA_REFUSED));
    }
    let Some(version) = attributes.get("version") else {
        return Err(refused("the store has no result/4 attributes"));
    };
    let meta = ResultMeta::from_value(attributes.clone());
    if version.as_str() != Some(RESULT_VERSION) {
        return Err(refused(meta.err().map_or_else(
            || format!("the store is of version {version}"),
            |e| e.to_string(),
        )));
    }
    meta.map_err(|e| IoError::Contract(e.to_string()))
}

/// The group of the total `name` of a result/4 store (the names of `docs/contracts.md`,
/// result/4 `totals`).
fn total_group(name: &str) -> TotalGroup {
    const BALANCE: [&str; 6] = [
        ".storage_rate",
        ".source",
        ".exchange",
        ".positivity",
        ".advection_defect",
        ".residual",
    ];
    if name.contains(".inflow.") {
        TotalGroup::Flows
    } else if name.starts_with("cells.") || name.ends_with(".from_cells") {
        TotalGroup::Uptake
    } else if BALANCE.iter().any(|b| name.ends_with(b)) {
        TotalGroup::Balance
    } else {
        TotalGroup::Amounts
    }
}

/// What the total `name` of a result/4 store is called (the names of `docs/contracts.md`,
/// result/4 `totals`, which the store does not name): `glucose amount`, `glucose in through
/// portal`, `ATP in the cells`; a name of no known form is called by itself.
pub fn total_label(name: &str) -> String {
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

/// The text of attribute `key` of the array metadata `meta` (empty without it).
fn text(meta: &Value, key: &str) -> String {
    meta["attributes"][key]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Per cell of `mesh`, the index of its element among `elements` (ascending); [`NO_INDEX`]
/// where its element holds no cells.
fn cell_of_value(mesh: &FemMesh, elements: &[u64]) -> Arc<[u32]> {
    mesh.element
        .iter()
        .map(|e| elements.binary_search(e).map_or(NO_INDEX, |i| i as u32))
        .collect()
}

/// The perfusion of the store, checked against the mesh (`n` cells, `v` vertices).
async fn read_flow(store: &dyn Store, dim: usize, n: u64, v: u64) -> Result<Flow4, IoError> {
    let (pressure, velocity) = futures_util::future::join(
        mesh::whole_f64(store, "flow/pressure"),
        mesh::whole_f64(store, "flow/velocity"),
    )
    .await;
    let (pressure, _) = pressure?;
    mesh::check_shape("flow/pressure", &pressure, Some(v), None)?;
    let (velocity, _) = velocity?;
    mesh::check_shape("flow/velocity", &velocity, Some(n), Some(dim as u64))?;
    Ok(Flow4 {
        pressure: pressure.values.into(),
        velocity: velocity
            .values
            .chunks_exact(dim)
            .map(|u| [u[0], u[1], if dim == 3 { u[2] } else { 0.0 }])
            .collect(),
    })
}

/// The names of the properties of the store (the attribute `names` of the group `properties`).
async fn property_names(store: &dyn Store) -> Result<Vec<String>, IoError> {
    let group = metadata(store, "properties").await?;
    Ok(group["attributes"]["names"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

impl Result4Store {
    /// Open the result/4 store `store`: its root attributes, its mesh, the descriptions of its
    /// variables and their extents, its perfusion and its vessels. A store of another contract
    /// is refused, saying which.
    pub async fn open(store: Arc<dyn Store>) -> Result<Result4Store, IoError> {
        let root = metadata(store.as_ref(), "").await?;
        Result4Store::open_root(store, &root).await
    }

    /// Open the result/4 store `store` whose root group `root` (its `zarr.json`) was read.
    pub(crate) async fn open_root(
        store: Arc<dyn Store>,
        root: &Value,
    ) -> Result<Result4Store, IoError> {
        let meta = meta_of(root)?;
        let s = store.as_ref();
        let written = AtomicU32::new(meta.written as u32);
        let dim = meta.dimension as usize;
        // what holds no values over time, at once
        let (mesh, elements, names, vessels) = futures_util::future::join4(
            mesh::read(s, &meta),
            mesh::whole_u64(s, "cells/element"),
            async {
                if meta.properties {
                    property_names(s).await
                } else {
                    Ok(Vec::new())
                }
            },
            async {
                if meta.vessels {
                    Vessels::open(store.clone(), None).await
                } else {
                    Ok(None)
                }
            },
        )
        .await;
        let mesh = Arc::new(mesh?);
        let elements = elements?;
        mesh::check_shape("cells/element", &elements, None, None)?;
        let (names, vessels) = (names?, vessels?);
        let (n, v) = (mesh.cells.len() as u64, mesh.vertices.len() as u64);
        let c = elements.shape[0];
        let times = meta.times.len() as u64;
        // the arrays of values and the extents of the timed ones
        let mut variables: Vec<MeshVar> = meta
            .fields
            .iter()
            .map(|f| MeshVar {
                name: f.id.clone(),
                units: f.units.clone(),
                kind: MeshVarKind::Field,
                description: String::new(),
            })
            .chain(meta.cell_values.iter().map(|name| MeshVar {
                name: name.clone(),
                units: String::new(),
                kind: MeshVarKind::CellValue,
                description: String::new(),
            }))
            .collect();
        let timed: Vec<String> = variables.iter().map(MeshVar::key).collect();
        let property_keys: Vec<String> = names.iter().map(|p| format!("properties/{p}")).collect();
        let arrays: Vec<&String> = timed.iter().chain(&property_keys).collect();
        let (metas, extents, flow) = futures_util::future::join3(
            futures_util::future::join_all(arrays.iter().map(|k| metadata(s, k))),
            read_extents(s, &timed, times),
            async {
                if meta.flow {
                    read_flow(s, dim, n, v).await.map(Some)
                } else {
                    Ok(None)
                }
            },
        )
        .await;
        let flow = flow?;
        let mut values = HashMap::with_capacity(arrays.len());
        let mut properties = Vec::with_capacity(names.len());
        for (key, array_meta) in arrays.into_iter().zip(metas) {
            let array_meta = array_meta?;
            let array = Array::from_metadata(key, &array_meta)?;
            let shape = array.shape().to_vec();
            let is_timed = key.starts_with("fields/") || key.starts_with("cells/");
            let property = if is_timed {
                let per = if key.starts_with("fields/") { v } else { c };
                if shape != [times, per] {
                    return Err(mesh::bad_shape(key, &shape, &format!("[{times}, {per}]")));
                }
                None
            } else {
                let name = &key["properties/".len()..];
                let location = match text(&array_meta, "location").as_str() {
                    "cell" => Location::Cell,
                    "point" => Location::Point,
                    other => {
                        return Err(IoError::Contract(format!(
                            "{key} is located at \"{other}\"; result/4 says cell or point"
                        )));
                    }
                };
                let per = if location == Location::Cell { n } else { v };
                if shape != [per] {
                    return Err(mesh::bad_shape(key, &shape, &format!("[{per}]")));
                }
                Some(PropertyInfo {
                    name: name.to_owned(),
                    units: text(&array_meta, "units"),
                    description: text(&array_meta, "description"),
                    location,
                })
            };
            values.insert(
                key.clone(),
                ValueArray {
                    array,
                    timed: is_timed,
                },
            );
            properties.extend(property);
        }
        let values = Values::new(values, extents?, DEFAULT_VALUE_CACHE);
        if let Some(flow) = &flow {
            variables.push(MeshVar {
                name: "pressure".to_owned(),
                units: "Pa".to_owned(),
                kind: MeshVarKind::Pressure,
                description: String::new(),
            });
            values.set_fixed_extent("flow/pressure", &flow.pressure);
        }
        variables.extend(properties.iter().map(|p| MeshVar {
            name: p.name.clone(),
            units: p.units.clone(),
            kind: MeshVarKind::Property {
                location: p.location,
            },
            description: p.description.clone(),
        }));
        Ok(Result4Store {
            cell_of_value: cell_of_value(&mesh, &elements.values),
            meta: RwLock::new(meta),
            written,
            summary: mesh.summary(),
            mesh,
            variables,
            values,
            peak_speed: flow
                .as_ref()
                .map(|f| voxstrata_data::mesh::peak_speed(&f.velocity)),
            flow,
            vessels,
            properties,
            refreshing: futures_util::lock::Mutex::new(()),
            store,
        })
    }

    /// The root attributes, as last read.
    pub fn meta(&self) -> ResultMeta {
        self.meta.read().expect("the root attributes").clone()
    }

    /// Keep up to `bytes` of values from now on (the host's budget; 0: none), forgetting those
    /// kept. By default [`DEFAULT_VALUE_CACHE`].
    pub fn set_value_cache(&self, bytes: usize) {
        self.values.set_budget(bytes);
    }

    /// The steady perfusion (`None`: the run has none).
    pub fn flow(&self) -> Option<Flow4> {
        self.flow.clone()
    }

    /// The vessel trees (`None`: the store has none). They carry no flow and no concentrations.
    pub fn vessels(&self) -> Option<&Vessels> {
        self.vessels.as_ref()
    }

    /// The properties fixed over the run, in the store's order; their values are those of the
    /// variables `properties/<name>`.
    pub fn properties(&self) -> &[PropertyInfo] {
        &self.properties
    }

    /// The time courses as written so far (`None`: the store has none), at the output times.
    pub async fn totals(&self) -> Result<Option<Totals>, IoError> {
        if !self.meta.read().expect("the root attributes").totals {
            return Ok(None);
        }
        let s = self.store.as_ref();
        let group = metadata(s, "totals").await?;
        let names: Vec<String> = group["attributes"]["names"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|n| n.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let paths: Vec<String> = names.iter().map(|n| format!("totals/{n}")).collect();
        let read = futures_util::future::join_all(paths.iter().map(|p| course(s, p))).await;
        let mut series = Vec::with_capacity(names.len());
        for (name, read) in names.into_iter().zip(read) {
            let (values, meta) = read?;
            series.push(TotalSeries {
                group: total_group(&name),
                // a result/4 total has no long name: it is called as its name says
                long_name: Some(
                    meta["attributes"]["long_name"]
                        .as_str()
                        .map_or_else(|| total_label(&name), str::to_owned),
                ),
                units: text(&meta, "units"),
                description: text(&meta, "description"),
                values,
                name,
            });
        }
        Ok(Some(Totals {
            time: self.meta().times,
            series,
        }))
    }

    /// The information of the run as last written (`None`: the store has none): the attributes
    /// of the group `run` as they are, a `contracts::RunInfo` of the voxstrata that wrote them
    /// (whose keys differ between versions).
    pub async fn run(&self) -> Result<Option<Value>, IoError> {
        if !self.meta.read().expect("the root attributes").run {
            return Ok(None);
        }
        let mut group = metadata(self.store.as_ref(), "run").await?;
        Ok(Some(group["attributes"].take()))
    }

    /// Read the root attributes again: the output times written since (true when there are
    /// more), with their extents.
    async fn refresh_store(&self) -> Result<bool, IoError> {
        let _one = self.refreshing.lock().await;
        let s = self.store.as_ref();
        let root = metadata(s, "").await?;
        let meta = meta_of(&root)?;
        let before = self.written.load(Ordering::Acquire);
        let written = meta.written as u32;
        // a run changes no more than how far it got; anything else is another store
        let same = {
            let now = self.meta.read().expect("the root attributes");
            let mut seen = meta.clone();
            seen.written = now.written;
            seen.complete = now.complete;
            seen == *now && written >= before
        };
        let counts = |m: Result<Value, DataError>| m.map(|m| m["shape"][0].as_u64());
        let (vertices, cells) =
            futures_util::future::join(metadata(s, "mesh/vertices"), metadata(s, "mesh/cells"))
                .await;
        let mesh = (counts(vertices)?, counts(cells)?);
        let ours = (
            Some(self.mesh.vertices.len() as u64),
            Some(self.mesh.cells.len() as u64),
        );
        if !same || mesh != ours {
            return Err(IoError::Contract(
                "the store was made again with another mesh, other times or other values: \
                 open it again"
                    .to_owned(),
            ));
        }
        if written > before {
            let timed: Vec<String> = self
                .variables
                .iter()
                .filter(|v| v.timed())
                .map(MeshVar::key)
                .collect();
            let extents =
                read_extents(self.store.as_ref(), &timed, meta.times.len() as u64).await?;
            // the extents first: a reader of the new times finds theirs
            self.values.set_extents(extents);
        }
        self.written.fetch_max(written, Ordering::AcqRel);
        *self.meta.write().expect("the root attributes") = meta;
        Ok(written > before)
    }
}

impl MeshSource for Result4Store {
    fn mesh(&self) -> Arc<FemMesh> {
        self.mesh.clone()
    }

    fn velocity(&self) -> Option<Arc<[[f64; 3]]>> {
        self.flow.as_ref().map(|f| f.velocity.clone())
    }

    fn peak_speed(&self) -> Option<f64> {
        self.peak_speed
    }

    fn summary(&self) -> MeshSummary {
        self.summary.clone()
    }

    fn times(&self) -> Vec<f64> {
        self.meta.read().expect("the root attributes").times.clone()
    }

    fn written(&self) -> u32 {
        self.written.load(Ordering::Acquire)
    }

    fn variables(&self) -> Vec<MeshVar> {
        self.variables.clone()
    }

    fn values(&self, var: &str, time: u32) -> BoxFuture<'_, Result<Arc<[f64]>, DataError>> {
        if var == "flow/pressure"
            && let Some(flow) = &self.flow
        {
            return Box::pin(std::future::ready(Ok(flow.pressure.clone())));
        }
        let var = var.to_owned();
        Box::pin(async move {
            self.values
                .get(self.store.as_ref(), &var, time, self.written())
                .await
        })
    }

    fn extent(&self, var: &str, time: Option<u32>) -> Option<[f64; 2]> {
        self.values.extent(var, time, self.written())
    }

    fn cell_of_value(&self) -> Arc<[u32]> {
        self.cell_of_value.clone()
    }

    fn refresh(&self) -> BoxFuture<'_, Result<bool, DataError>> {
        Box::pin(async move {
            self.refresh_store().await.map_err(|e| match e {
                IoError::Data(e) => e,
                IoError::Contract(m) => DataError::Metadata(m),
            })
        })
    }
}
