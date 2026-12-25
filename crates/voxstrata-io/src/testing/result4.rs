//! Small result/4 stores for tests, written as the finite element engine writes them (voxstrata
//! `docs/contracts.md`): the mesh and its tags, a row per output time of each field and cell
//! value (rows not written yet hold no chunk), the extents of every output time in one chunk,
//! and the perfusion, the vessel trees, the properties and the totals.

use std::path::Path;
use std::sync::Arc;

use contracts::{RESULT_VERSION, ResultField, ResultMeta, ResultTag};
use serde_json::{Value, json};
use voxstrata_data::mesh::Location;
use zarrs::array::{Array, ArraySubset, Element};
use zarrs::filesystem::FilesystemStore;

use super::{TotalSpec, VesselSpec, group, write_json};

/// The value of a field at (time index, point).
type NodalFn = Box<dyn Fn(u32, [f64; 3]) -> f64>;
/// The value of a cell value at (time index, index of the element among those with cells).
type CellFn = Box<dyn Fn(u32, usize) -> f64>;
/// The pressure at a point.
type PressureFn = Box<dyn Fn([f64; 3]) -> f64>;
/// The velocity of a cell, by its index.
type VelocityFn = Box<dyn Fn(usize) -> [f64; 3]>;

/// Writes a small result/4 store.
pub struct Result4Builder {
    dim: u8,
    vertices: Vec<[f64; 3]>,
    /// The vertices of each cell (the first `dim + 1`).
    cells: Vec<[u32; 4]>,
    element: Vec<u64>,
    times: Vec<f64>,
    written: Option<u32>,
    fields: Vec<(String, NodalFn)>,
    cell_elements: Vec<u64>,
    cell_values: Vec<(String, CellFn)>,
    cell_tags: Vec<(String, Vec<u32>)>,
    facet_tags: Vec<(String, Vec<[u32; 3]>)>,
    flow: Option<(PressureFn, VelocityFn)>,
    vessels: Option<VesselSpec>,
    properties: Vec<(String, String, Location, Vec<f64>)>,
    totals: Vec<TotalSpec>,
    /// The attributes of the group `run`.
    run: Option<Value>,
    slide: Option<contracts::Slide>,
}

/// The signed volume of tetrahedron `c` of `v`, six times over.
fn volume(v: &[[f64; 3]], c: [u32; 4]) -> f64 {
    let [a, b, cc, d] = c.map(|i| v[i as usize]);
    let e = |p: [f64; 3]| [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let (u, w, x) = (e(b), e(cc), e(d));
    u[0] * (w[1] * x[2] - w[2] * x[1]) - u[1] * (w[0] * x[2] - w[2] * x[0])
        + u[2] * (w[0] * x[1] - w[1] * x[0])
}

/// The smallest and the largest finite value of `values` (NaN, NaN without one).
fn extent(values: &[f64]) -> [f64; 2] {
    values
        .iter()
        .filter(|v| v.is_finite())
        .fold([f64::NAN; 2], |[lo, hi], &v| {
            if lo.is_nan() {
                [v, v]
            } else {
                [lo.min(v), hi.max(v)]
            }
        })
}

/// The array `path` of `dir` of `shape` in chunks `chunk` (bytes and zstd, as the engine writes
/// it) with `values` in its leading `rows` rows; no chunk for the rows after.
#[allow(clippy::too_many_arguments)]
fn write_array<T: Element>(
    storage: &Arc<FilesystemStore>,
    dir: &Path,
    path: &str,
    shape: &[u64],
    chunk: &[u64],
    dtype: &str,
    attributes: Value,
    rows: u64,
    values: &[T],
) {
    let fill = if dtype.starts_with("float") {
        json!("NaN")
    } else {
        json!(0)
    };
    write_json(
        dir,
        path,
        &json!({
            "zarr_format": 3,
            "node_type": "array",
            "shape": shape,
            "data_type": dtype,
            "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": chunk}},
            "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
            "fill_value": fill,
            "codecs": [
                {"name": "bytes", "configuration": {"endian": "little"}},
                {"name": "zstd", "configuration": {"level": 3, "checksum": false}}
            ],
            "attributes": attributes
        }),
    );
    if rows == 0 || shape.contains(&0) {
        return;
    }
    let array = Array::open(storage.clone(), &format!("/{path}")).expect("the array");
    let mut ranges: Vec<_> = shape.iter().map(|&n| 0..n).collect();
    ranges[0] = 0..rows;
    let per_row: u64 = shape[1..].iter().product();
    array
        .store_array_subset(
            &ArraySubset::new_with_ranges(&ranges),
            &values[..(rows * per_row) as usize],
        )
        .expect("the array's values");
}

/// An array written whole in one chunk.
fn whole<T: Element>(
    storage: &Arc<FilesystemStore>,
    dir: &Path,
    path: &str,
    shape: &[u64],
    dtype: &str,
    attributes: Value,
    values: &[T],
) {
    let chunk: Vec<u64> = shape.iter().map(|&n| n.max(1)).collect();
    write_array(
        storage, dir, path, shape, &chunk, dtype, attributes, shape[0], values,
    );
}

impl Result4Builder {
    fn new(dim: u8, vertices: Vec<[f64; 3]>, cells: Vec<[u32; 4]>, element: Vec<u64>) -> Self {
        Result4Builder {
            dim,
            vertices,
            cells,
            element,
            times: Vec::new(),
            written: None,
            fields: Vec::new(),
            cell_elements: Vec::new(),
            cell_values: Vec::new(),
            cell_tags: Vec::new(),
            facet_tags: Vec::new(),
            flow: None,
            vessels: None,
            properties: Vec::new(),
            totals: Vec::new(),
            run: None,
            slide: None,
        }
    }

    /// A 3D store of `n` cubes (x, y, z) of edge `h` um from the origin, each split into six
    /// tetrahedra of positive volume (one element per cube), at the output times `times` (s),
    /// every time written. Vertex (i, j, k) of the lattice is `i + (n[0] + 1) (j + (n[1] + 1) k)`.
    pub fn cubes(n: [u32; 3], h: f64, times: &[f64]) -> Result4Builder {
        let index = |i: u32, j: u32, k: u32| i + (n[0] + 1) * (j + (n[1] + 1) * k);
        let mut vertices = Vec::new();
        for k in 0..=n[2] {
            for j in 0..=n[1] {
                for i in 0..=n[0] {
                    vertices.push([i, j, k].map(|c| h * f64::from(c)));
                }
            }
        }
        let mut cells = Vec::new();
        let mut element = Vec::new();
        let paths = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    for path in paths {
                        let mut at = [i, j, k];
                        let mut cell = [index(i, j, k); 4];
                        for (s, axis) in path.into_iter().enumerate() {
                            at[axis] += 1;
                            cell[s + 1] = index(at[0], at[1], at[2]);
                        }
                        if volume(&vertices, cell) < 0.0 {
                            cell.swap(2, 3);
                        }
                        cells.push(cell);
                        element.push(u64::from(i + n[0] * (j + n[1] * k)));
                    }
                }
            }
        }
        Result4Builder {
            times: times.to_vec(),
            ..Result4Builder::new(3, vertices, cells, element)
        }
    }

    /// A 2D store of `n` squares (x, y) of edge `h` um from the origin, each split into two
    /// counterclockwise triangles (one element per square), at the output times `times` (s).
    /// Vertex (i, j) of the lattice is `i + (n[0] + 1) j`.
    pub fn squares(n: [u32; 2], h: f64, times: &[f64]) -> Result4Builder {
        let index = |i: u32, j: u32| i + (n[0] + 1) * j;
        let mut vertices = Vec::new();
        for j in 0..=n[1] {
            for i in 0..=n[0] {
                vertices.push([h * f64::from(i), h * f64::from(j), 0.0]);
            }
        }
        let mut cells = Vec::new();
        let mut element = Vec::new();
        for j in 0..n[1] {
            for i in 0..n[0] {
                let [a, b, c, d] = [
                    index(i, j),
                    index(i + 1, j),
                    index(i + 1, j + 1),
                    index(i, j + 1),
                ];
                cells.push([a, b, c, 0]);
                cells.push([a, c, d, 0]);
                element.extend([u64::from(i + n[0] * j); 2]);
            }
        }
        Result4Builder {
            times: times.to_vec(),
            ..Result4Builder::new(2, vertices, cells, element)
        }
    }

    /// The store with each vertex at `f` of where it was (a map increasing along each axis
    /// keeps the cells' volumes positive).
    pub fn moved(mut self, f: impl Fn([f64; 3]) -> [f64; 3]) -> Self {
        self.vertices.iter_mut().for_each(|v| *v = f(*v));
        self
    }

    /// The field `name` (mM) of value `f(t, vertex)`.
    pub fn field(mut self, name: &str, f: impl Fn(u32, [f64; 3]) -> f64 + 'static) -> Self {
        self.fields.push((name.to_owned(), Box::new(f)));
        self
    }

    /// The coarse elements which hold cells (`cells/element`, ascending).
    pub fn cell_elements(mut self, elements: Vec<u64>) -> Self {
        self.cell_elements = elements;
        self
    }

    /// The cell value `name` of value `f(t, c)` for the `c`th element with cells.
    pub fn cell_value(mut self, name: &str, f: impl Fn(u32, usize) -> f64 + 'static) -> Self {
        self.cell_values.push((name.to_owned(), Box::new(f)));
        self
    }

    /// The tag `name` of the cells `cells`.
    pub fn cell_tag(mut self, name: &str, cells: Vec<u32>) -> Self {
        self.cell_tags.push((name.to_owned(), cells));
        self
    }

    /// The tag `name` of the facets `facets` (their vertices; the first two in 2D).
    pub fn facet_tag(mut self, name: &str, facets: Vec<[u32; 3]>) -> Self {
        self.facet_tags.push((name.to_owned(), facets));
        self
    }

    /// The perfusion: the pressure `pressure(vertex)` and the velocity `velocity(cell)` (its
    /// first two components in 2D).
    pub fn flow(
        mut self,
        pressure: impl Fn([f64; 3]) -> f64 + 'static,
        velocity: impl Fn(usize) -> [f64; 3] + 'static,
    ) -> Self {
        self.flow = Some((Box::new(pressure), Box::new(velocity)));
        self
    }

    /// The vessel trees (their flow and lumen are not written: result/4 has none).
    pub fn vessels(mut self, vessels: VesselSpec) -> Self {
        self.vessels = Some(vessels);
        self
    }

    /// The property `name` in `units` at `location`, of `values`; its description is
    /// "What `name` is.".
    pub fn property(
        mut self,
        name: &str,
        units: &str,
        location: Location,
        values: Vec<f64>,
    ) -> Self {
        self.properties
            .push((name.to_owned(), units.to_owned(), location, values));
        self
    }

    /// The time courses, one value per output time.
    pub fn totals(mut self, series: Vec<TotalSpec>) -> Self {
        self.totals = series;
        self
    }

    /// The information of the run: the attributes of the group `run`, as they are.
    pub fn run(mut self, attributes: Value) -> Self {
        self.run = Some(attributes);
        self
    }

    /// The store in the um frame of `slide` (as a slide's scene).
    pub fn slide(mut self, slide: contracts::Slide) -> Self {
        self.slide = Some(slide);
        self
    }

    /// Only the first `n` output times written (a run still going).
    pub fn written(mut self, n: u32) -> Self {
        self.written = Some(n);
        self
    }

    /// Write the store into `dir` (over what is there: a run that went on).
    pub fn write(&self, dir: &Path) {
        let t = self.times.len() as u64;
        let written = self.written.unwrap_or(t as u32);
        let dim = u32::from(self.dim);
        let mut tags: Vec<ResultTag> = self
            .cell_tags
            .iter()
            .map(|(name, _)| ResultTag {
                name: name.clone(),
                dim,
            })
            .chain(self.facet_tags.iter().map(|(name, _)| ResultTag {
                name: name.clone(),
                dim: dim - 1,
            }))
            .collect();
        tags.sort_by(|a, b| a.name.cmp(&b.name));
        let meta = ResultMeta {
            version: RESULT_VERSION.to_owned(),
            study: "test.study.json".to_owned(),
            scene: "test.scene.json".to_owned(),
            dimension: dim,
            refinements: 0,
            times: self.times.clone(),
            written: written as usize,
            complete: written as usize == self.times.len(),
            fields: self
                .fields
                .iter()
                .map(|(id, _)| ResultField {
                    id: id.clone(),
                    units: "mM".to_owned(),
                })
                .collect(),
            cell_values: self.cell_values.iter().map(|(n, _)| n.clone()).collect(),
            tags,
            raster: None,
            slide: self.slide.clone(),
            flow: self.flow.is_some(),
            vessels: self.vessels.is_some(),
            properties: !self.properties.is_empty(),
            totals: !self.totals.is_empty(),
            run: self.run.is_some(),
        };
        meta.check().expect("the builder writes valid attributes");
        write_json(
            dir,
            "",
            &group(serde_json::to_value(&meta).expect("the attributes are JSON")),
        );
        let storage = Arc::new(FilesystemStore::new(dir).expect("the store"));
        let s = &storage;
        let d = self.dim as usize;
        let (v, n) = (self.vertices.len() as u64, self.cells.len() as u64);
        whole(s, dir, "time", &[t], "float64", json!({}), &self.times);
        self.write_mesh(s, dir);
        // the values per output time and their extents
        for name in [
            "fields",
            "cells",
            "extents",
            "extents/fields",
            "extents/cells",
        ] {
            write_json(dir, name, &group(json!({})));
        }
        let c = self.cell_elements.len() as u64;
        whole(
            s,
            dir,
            "cells/element",
            &[c],
            "uint64",
            json!({}),
            &self.cell_elements,
        );
        let mut timed: Vec<(String, u64, Vec<f64>)> = Vec::new();
        for (id, f) in &self.fields {
            let rows = (0..t as u32).flat_map(|t| self.vertices.iter().map(move |&p| f(t, p)));
            timed.push((format!("fields/{id}"), v, rows.collect()));
        }
        for (name, f) in &self.cell_values {
            let rows = (0..t as u32).flat_map(|t| (0..c as usize).map(move |e| f(t, e)));
            timed.push((format!("cells/{name}"), c, rows.collect()));
        }
        for (key, per, values) in &timed {
            let rows = u64::from(written);
            write_array(
                s,
                dir,
                key,
                &[t, *per],
                &[1, (*per).max(1)],
                "float64",
                json!({}),
                rows,
                values,
            );
            let extents: Vec<f64> = values
                .chunks_exact((*per).max(1) as usize)
                .enumerate()
                .flat_map(|(i, row)| {
                    if (i as u64) < rows {
                        extent(row)
                    } else {
                        [f64::NAN; 2]
                    }
                })
                .collect();
            let path = format!("extents/{key}");
            whole(s, dir, &path, &[t, 2], "float64", json!({}), &extents);
        }
        if let Some((pressure, velocity)) = &self.flow {
            write_json(dir, "flow", &group(json!({})));
            let p: Vec<f64> = self.vertices.iter().map(|&x| pressure(x)).collect();
            let units = |u: &str| json!({ "units": u });
            whole(s, dir, "flow/pressure", &[v], "float64", units("Pa"), &p);
            let u: Vec<f64> = (0..n as usize)
                .flat_map(|c| velocity(c)[..d].to_vec())
                .collect();
            let shape = [n, d as u64];
            whole(
                s,
                dir,
                "flow/velocity",
                &shape,
                "float64",
                units("um/s"),
                &u,
            );
        }
        if let Some(vessels) = &self.vessels {
            write_json(dir, "vessels", &group(json!({"trees": vessels.trees})));
            let k = vessels.radius.len() as u64;
            let um = json!({"units": "um"});
            for (name, points) in [("start", &vessels.start), ("end", &vessels.end)] {
                let path = format!("vessels/{name}");
                let flat = points.concat();
                whole(s, dir, &path, &[k, 3], "float64", um.clone(), &flat);
            }
            let path = "vessels/radius";
            whole(s, dir, path, &[k], "float64", um, &vessels.radius);
            let path = "vessels/tree";
            whole(s, dir, path, &[k], "uint8", json!({}), &vessels.tree);
        }
        if !self.properties.is_empty() {
            let names: Vec<&str> = self.properties.iter().map(|p| p.0.as_str()).collect();
            write_json(dir, "properties", &group(json!({ "names": names })));
            for (name, units, location, values) in &self.properties {
                let location = match location {
                    Location::Cell => "cell",
                    Location::Point => "point",
                };
                let attributes = json!({
                    "units": units,
                    "description": format!("What {name} is."),
                    "location": location
                });
                let path = format!("properties/{name}");
                let shape = [values.len() as u64];
                whole(s, dir, &path, &shape, "float64", attributes, values);
            }
        }
        if !self.totals.is_empty() {
            let names: Vec<&str> = self.totals.iter().map(|s| s.name.as_str()).collect();
            write_json(dir, "totals", &group(json!({ "names": names })));
            for total in &self.totals {
                let attributes = json!({"units": total.units, "description": format!("The total {}.", total.name)});
                let path = format!("totals/{}", total.name);
                whole(s, dir, &path, &[t], "float64", attributes, &total.values);
            }
        }
        if let Some(run) = &self.run {
            write_json(dir, "run", &group(run.clone()));
        }
    }

    /// The mesh and its tags.
    fn write_mesh(&self, s: &Arc<FilesystemStore>, dir: &Path) {
        let d = self.dim as usize;
        let (v, n) = (self.vertices.len() as u64, self.cells.len() as u64);
        for name in ["mesh", "mesh/tags", "mesh/facets"] {
            write_json(dir, name, &group(json!({})));
        }
        let flat: Vec<f64> = self.vertices.iter().flat_map(|p| p[..d].to_vec()).collect();
        let shape = [v, d as u64];
        whole(s, dir, "mesh/vertices", &shape, "float64", json!({}), &flat);
        let flat: Vec<u32> = self.cells.iter().flat_map(|c| c[..=d].to_vec()).collect();
        let shape = [n, d as u64 + 1];
        whole(s, dir, "mesh/cells", &shape, "uint32", json!({}), &flat);
        let path = "mesh/element";
        whole(s, dir, path, &[n], "uint64", json!({}), &self.element);
        for (name, cells) in &self.cell_tags {
            let path = format!("mesh/tags/{name}");
            let shape = [cells.len() as u64];
            whole(s, dir, &path, &shape, "uint32", json!({}), cells);
        }
        for (name, facets) in &self.facet_tags {
            let flat: Vec<u32> = facets.iter().flat_map(|f| f[..d].to_vec()).collect();
            let path = format!("mesh/facets/{name}");
            let shape = [facets.len() as u64, d as u64];
            whole(s, dir, &path, &shape, "uint32", json!({}), &flat);
        }
    }
}
