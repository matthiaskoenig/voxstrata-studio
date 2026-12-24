// The run worker of Studio's page: a run of voxstrata's live API (the @voxstrata/wasm bundle
// served beside the page) on a pool of kernel workers, its output written as the keys of a
// result/4 store and posted to the page as it comes (crates/voxstrata-studio-web/src/run).
//
// The page asks for one run ({type: "run", bundle, scene, study, sbml, workers, modules?}) and
// gets, in order: "compiled" (voxstrata's modules, for the next worker), "meshing", "meshed",
// the chunks of the mesh and "written" 0; then for each output time "progress", its "chunks"
// and "written"; at the end "done", or "failed" with voxstrata's message. The chunks of an
// output time are posted before the "written" that counts it, so the page's store is complete
// below "written" whenever the run is stopped. Rows of an output time not computed are never
// written: the store's fill value (NaN) stands for them, as in a store of `voxstrata run`.
//
// A run of voxels ({type: "voxels", bundle, study, scene, sbml, workers, memoryPages, images,
// lineage, modules?}: the HCC demo's, its study and scene made by the page) gets, in order:
// "compiled", "setting-up", "voxels" (the run set up: its output times, its memory, its cell
// groups, the engine's build and the study it resolved), then for each output time one "frame"
// holding all of it: the images asked for (float32, x fastest), the exact lineage (uint32), the
// events since the time before and the balance; at the end "done", or "failed". The page writes
// a frame into its store and counts it at once, so a stop between two messages keeps every
// frame posted.
//
// A study of the builder is asked with either type too, and then holds its values and not where
// they are: "study", "scene" and "mesh" (the text of a mesh.json, where the scene is meshed
// elsewhere) and "sbml" as bytes. Nothing of it is fetched. Such an ask names a "lock", which this
// worker holds while it lives, and the page then waits for: a worker that is gone says nothing.
// "started" is its first word, and a failure before voxstrata was loaded says stage "bundle".
//
// A stop ends this worker (and its pool with it): nothing runs on in the background.

const encoder = new TextEncoder();

/** Post `message` to the page, the buffers of `transfer` moved. */
function post(message, transfer = []) {
  self.postMessage(message, transfer);
}

/** The text of an error of voxstrata (or of anything else that went wrong). */
function messageOf(error) {
  if (error && typeof error.message === "string" && error.message) return error.message;
  return String(error);
}

const decoder = new TextDecoder();

/** Hold the lock `name` until this worker ends, then say "started". */
async function begin(name) {
  if (name && self.navigator?.locks) {
    await new Promise((held) => {
      const until = () => {
        held();
        return new Promise(() => {});
      };
      self.navigator.locks.request(name, until).catch(held);
    });
  }
  post({ type: "started" });
}

/** What the page gave as bytes: the text of them; anything else as it is. */
function given(value) {
  return value instanceof Uint8Array ? decoder.decode(value) : value;
}

/** The keys of a result/4 store, gathered for one message. */
class Chunks {
  constructor() {
    this.keys = [];
    this.values = [];
  }

  /** Set `key` to the bytes of `view` (copied, so that a view of voxstrata's own is kept). */
  bytes(key, view) {
    const copy = new Uint8Array(view.byteLength);
    copy.set(new Uint8Array(view.buffer, view.byteOffset, view.byteLength));
    this.keys.push(key);
    this.values.push(copy);
  }

  /** Set `key` to `value` as JSON. */
  json(key, value) {
    this.keys.push(key);
    this.values.push(encoder.encode(JSON.stringify(value)));
  }

  /** The group at `path` with `attributes`. */
  group(path, attributes = {}) {
    this.json(meta(path), { zarr_format: 3, node_type: "group", attributes });
  }

  /** The array at `path`: its shape, chunk shape, dtype and attributes. */
  array(path, shape, chunk, dtype, attributes = {}) {
    this.json(meta(path), {
      zarr_format: 3,
      node_type: "array",
      shape,
      data_type: dtype,
      chunk_grid: { name: "regular", configuration: { chunk_shape: chunk.map((n) => Math.max(n, 1)) } },
      chunk_key_encoding: { name: "default", configuration: { separator: "/" } },
      fill_value: dtype.startsWith("float") ? "NaN" : 0,
      codecs: [{ name: "bytes", configuration: { endian: "little" } }],
      attributes,
    });
  }

  /** The array at `path` of `values` whole, in one chunk (none for an empty one). */
  whole(path, shape, dtype, values, attributes = {}) {
    this.array(path, shape, shape, dtype, attributes);
    if (shape.every((n) => n > 0)) this.bytes(`${path}/c/${shape.map(() => 0).join("/")}`, values);
  }

  /** Post the keys gathered to the page, their buffers moved. */
  post() {
    if (this.keys.length === 0) return;
    post({ type: "chunks", keys: this.keys, values: this.values }, this.values.map((v) => v.buffer));
    this.keys = [];
    this.values = [];
  }
}

/** The key of the metadata of the node at `path`. */
function meta(path) {
  return path ? `${path}/zarr.json` : "zarr.json";
}

/** The smallest and the largest finite value of `values`, NaN for none. */
function extent(values) {
  let lo = Infinity;
  let hi = -Infinity;
  for (const v of values) {
    if (Number.isFinite(v)) {
      if (v < lo) lo = v;
      if (v > hi) hi = v;
    }
  }
  return lo <= hi ? [lo, hi] : [NaN, NaN];
}

/** The output times of a study which ends at `end`, one each `every` s from 0. */
function outputs(end, every) {
  const times = [];
  for (let t = 0; t < end - 1e-9; t += every) times.push(t);
  times.push(end);
  return times;
}

/** voxstrata's modules: those the page kept from the last run, else compiled here. */
async function compiled(bundle, kept) {
  if (kept) return kept;
  const compile = (path) => WebAssembly.compileStreaming(fetch(`${bundle}/${path}`));
  const [voxstrata, compiler, mathlib] = await Promise.all([
    compile("voxstrata.wasm"),
    compile("sbmlsim-core/compiler.wasm"),
    compile("sbmlsim-core/mathlib.wasm"),
  ]);
  const modules = { voxstrata, compiler, mathlib };
  post({ type: "compiled", modules });
  return modules;
}

/** The text at `url`, or why not. */
async function fetched(url, how) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url} could not be read (${response.status})`);
  return how === "json" ? response.json() : response.text();
}

/**
 * The kernel pool of `workers` workers and the cores the run is on; one core, and why (a word
 * the page says in its own: `not-isolated`, `pool-failed`), where the pool cannot start.
 * `fail` makes its workers fail as they start (the page's tests).
 */
async function pooled(api, bundle, workers, fail, options = {}) {
  if (workers < 1) return { pool: null, cores: 1, why: "" };
  if (!self.crossOriginIsolated || typeof SharedArrayBuffer === "undefined") {
    return { pool: null, cores: 1, why: "not-isolated" };
  }
  try {
    const pool = await api.createKernelPool({
      workers,
      spawn: () => {
        if (fail) throw new Error("the page's test stopped the kernel workers");
        return new Worker(new URL(`${bundle}/kernel-worker.mjs`), { type: "module" });
      },
      stallSeconds: 10,
      ...options,
    });
    return { pool, cores: workers + 1, why: "" };
  } catch (error) {
    console.warn(`The kernel workers did not start: ${messageOf(error)}`);
    return { pool: null, cores: 1, why: "pool-failed" };
  }
}

/** What a demo's run is of, read from the bundle. */
async function ofBundle(api, ask) {
  const [demo, sbml, sceneOf] = await Promise.all([
    fetched(ask.study.url, "json"),
    fetched(ask.sbml, "text"),
    ask.scene.url ? fetched(ask.scene.url, "json") : null,
  ]);
  const scene = sceneOf ?? api.lobuleScene(ask.scene.lobule, ask.scene.tags);
  const { end, every } = ask.study;
  const study = { ...demo, time: { ...demo.time, end, outputs: outputs(end, every) } };
  return { study, scene, sbml };
}

/** What a run of the page's own values is of. */
function ofPage(ask) {
  const values = { study: ask.study, scene: ask.scene, sbml: given(ask.sbml) };
  values.memory = { maximumPages: ask.memoryPages };
  if (ask.mesh) values.mesh = JSON.parse(given(ask.mesh));
  return values;
}

/** The run the page asks for. */
async function run(ask) {
  const started = performance.now();
  const seconds = () => (performance.now() - started) / 1000;
  const bundle = ask.bundle;
  const api = await import(`${bundle}/voxstrata.mjs`);
  const modules = await compiled(bundle, ask.modules);
  running.loaded = true;
  const { study, scene, ...values } = ask.study.url ? await ofBundle(api, ask) : ofPage(ask);
  post({ type: "meshing" });
  const { pool, cores, why } = await pooled(api, bundle, ask.workers, ask.failPool === true);
  running.pool = pool;
  const sim = await api.createSimulation({ ...modules, ...values, scene, study, pool });
  const m = sim.meta;
  const T = sim.times.length;
  const mesh = sim.mesh;
  const dim = mesh.dimension;
  const V = mesh.vertices.length / dim;
  const N = mesh.cells.length / (dim + 1);
  const C = sim.cellIds.length;
  const quality = sim.meshQuality() ?? {};
  const angle = dim === 2 ? quality.min_angle_deg : quality.min_dihedral_deg;
  post({
    type: "meshed",
    elements: N,
    dimension: dim,
    quality: Number.isFinite(angle) ? angle : NaN,
    seconds: seconds(),
    bytesPerTime: 8 * (V * m.fields.length + C * m.cell_values.length),
    times: T,
    cores,
    why,
  });

  // the store's root, its mesh and what does not change with time: written 0
  const root = (written) => ({ ...m, written, complete: written === T });
  const chunks = new Chunks();
  chunks.group("", root(0));
  chunks.whole("time", [T], "float64", sim.times);
  for (const g of ["mesh", "mesh/tags", "mesh/facets", "fields", "cells", "extents", "extents/fields", "extents/cells"]) {
    chunks.group(g);
  }
  chunks.whole("mesh/vertices", [V, dim], "float64", mesh.vertices);
  chunks.whole("mesh/cells", [N, dim + 1], "uint32", mesh.cells);
  chunks.whole("mesh/element", [N], "uint64", mesh.element);
  for (const [name, cells] of Object.entries(mesh.tags)) {
    chunks.whole(`mesh/tags/${name}`, [cells.length], "uint32", cells);
  }
  for (const [name, facets] of Object.entries(mesh.facets)) {
    chunks.whole(`mesh/facets/${name}`, [facets.length / dim, dim], "uint32", facets);
  }
  chunks.whole("cells/element", [C], "uint64", sim.cellIds);
  const timed = [
    ...m.fields.map((f) => ({ key: `fields/${f.id}`, per: V, values: () => sim.field(f.id) })),
    ...m.cell_values.map((n) => ({ key: `cells/${n}`, per: C, values: () => sim.cellValues(n) })),
  ];
  for (const t of timed) {
    chunks.array(t.key, [T, t.per], [1, t.per], "float64");
    t.extents = new Float64Array(2 * T).fill(NaN);
    chunks.array(`extents/${t.key}`, [T, 2], [T, 2], "float64");
  }
  if (m.flow && sim.flow) {
    chunks.group("flow");
    chunks.whole("flow/pressure", [V], "float64", sim.flow.pressure, { units: "Pa" });
    chunks.whole("flow/velocity", [N, dim], "float64", sim.flow.velocity, { units: "um/s" });
  }
  if (m.vessels && sim.vessels) {
    const v = sim.vessels;
    const k = v.radius.length;
    chunks.group("vessels", { trees: [...v.trees] });
    chunks.whole("vessels/start", [k, 3], "float64", v.start, { units: "um" });
    chunks.whole("vessels/end", [k, 3], "float64", v.end, { units: "um" });
    chunks.whole("vessels/radius", [k], "float64", v.radius, { units: "um" });
    chunks.whole("vessels/tree", [k], "uint8", v.tree);
  }
  if (m.properties) {
    chunks.group("properties", { names: sim.properties.map((p) => p.name) });
    for (const property of sim.properties) {
      const attributes = {
        units: property.units,
        description: property.description,
        location: property.location,
      };
      const path = `properties/${property.name}`;
      chunks.whole(path, [property.values.length], "float64", property.values, attributes);
    }
  }
  const totalsOf = () => (m.totals ? sim.totals() : []);
  const totals = totalsOf();
  if (m.totals) {
    chunks.group("totals", { names: totals.map((t) => t.name) });
    for (const total of totals) {
      const attributes = { units: total.units, description: total.description };
      chunks.array(`totals/${total.name}`, [T], [T], "float64", attributes);
    }
  }
  const runGroup = () => {
    if (m.run) chunks.group("run", sim.runInfo() ?? {});
  };
  runGroup();
  chunks.post();
  post({ type: "written", written: 0 });

  // each output time: its rows, their extents, the totals so far, then written
  for (let index = 0; index !== null; index = sim.step()) {
    const { phases, perfusion } = sim.summary();
    post({
      type: "progress",
      index,
      time: sim.time,
      cells: phases.cells ?? 0,
      transport: phases.transport ?? 0,
      seconds: seconds(),
      // the steady flow in through each pressure tag
      flows: perfusion?.tag_flows ?? {},
      cores,
      why,
    });
    for (const t of timed) {
      const values = t.values();
      if (t.per > 0) chunks.bytes(`${t.key}/c/${index}/0`, values);
      const [lo, hi] = extent(values);
      t.extents[2 * index] = lo;
      t.extents[2 * index + 1] = hi;
      chunks.bytes(`extents/${t.key}/c/0/0`, t.extents);
    }
    for (const total of totalsOf()) {
      chunks.bytes(`totals/${total.name}/c/0`, total.values);
    }
    runGroup();
    chunks.group("", root(index + 1));
    chunks.post();
    post({ type: "written", written: index + 1 });
  }
  post({ type: "done", seconds: seconds() });
  sim.free();
  pool?.terminate();
}

/** The values of `view` as float32, a copy (NaN where voxstrata has none). */
function float32(view) {
  return Float32Array.from(view);
}

/** The values of `view` as uint32, exactly: the lineage's ids, each a whole number. */
function uint32(view) {
  const out = new Uint32Array(view.length);
  for (let i = 0; i < view.length; i += 1) {
    const v = view[i];
    if (!(Number.isInteger(v) && v >= 0 && v <= 0xffffffff)) {
      throw new Error(`a lineage id is not a whole number of 32 bits (${v})`);
    }
    out[i] = v;
  }
  return out;
}

/** The voxel run the page asks for. */
async function voxels(ask) {
  const started = performance.now();
  const seconds = () => (performance.now() - started) / 1000;
  const bundle = ask.bundle;
  const api = await import(`${bundle}/voxstrata.mjs`);
  const modules = await compiled(bundle, ask.modules);
  running.loaded = true;
  const loaded = seconds();
  post({ type: "setting-up" });
  // each group of cells counts: a small grid's few go to the pool too
  const { pool, cores, why } = await pooled(api, bundle, ask.workers, ask.failPool === true, {
    minPoints: 1,
  });
  running.pool = pool;
  const sim = await api.createVoxelSimulation({
    ...modules,
    sbml: given(ask.sbml),
    scene: ask.scene,
    study: ask.study,
    memory: { maximumPages: ask.memoryPages },
    pool,
  });
  running.sim = sim;
  const build = sim.buildInfo();
  post({
    type: "voxels",
    times: Array.from(sim.times),
    memoryBytes: sim.memoryBytes,
    groupedCells: sim.groupedCells,
    build,
    resolved: sim.resolvedStudy(),
    loaded,
    seconds: seconds(),
    cores,
    why,
  });
  const readers = ask.images.map((image) => {
    switch (image.kind) {
      case "field":
        return () => sim.field(image.id);
      case "cell":
        return () => sim.cellValues(image.id);
      case "property":
        return () => sim.property(image.id);
      case "flux":
        return () => sim.flux(image.id, image.axis);
      default:
        throw new Error(`the page asked for an image of no kind voxstrata reads (${image.kind})`);
    }
  });
  const exclusive = ask.lineage.length > 0;
  let simulation = 0;
  for (;;) {
    const stepStart = performance.now();
    const index = sim.step();
    simulation += (performance.now() - stepStart) / 1000;
    if (index === null) break;
    const images = readers.map((read) => float32(read()));
    const lineage = ask.lineage.map((id) => uint32(sim.cellValues(id)));
    post(
      {
        type: "frame",
        index,
        time: sim.time,
        images,
        lineage,
        events: exclusive ? sim.events() : [],
        balance: exclusive ? sim.balance() : null,
        memoryBytes: sim.memoryBytes,
        simulation,
        seconds: seconds(),
        cores,
        why,
      },
      [...images.map((v) => v.buffer), ...lineage.map((v) => v.buffer)],
    );
  }
  post({ type: "done", seconds: seconds() });
  sim.free();
  running.sim = null;
  pool?.terminate();
}

let asked = false;

/** What the run holds which ends with it: its kernel pool; whether voxstrata is loaded. */
const running = { pool: null, sim: null, loaded: false };

self.addEventListener("message", (event) => {
  const ask = event.data;
  // one run a worker: the page starts another for the next
  if (!ask || (ask.type !== "run" && ask.type !== "voxels") || asked) return;
  asked = true;
  const go = ask.type === "voxels" ? voxels : run;
  const ready = ask.lock === undefined ? Promise.resolve() : begin(ask.lock);
  ready.then(() => go(ask)).catch((error) => {
    // a run failed lets its kernel workers go (the page ends this worker too)
    running.pool?.terminate();
    running.pool = null;
    const stage = running.loaded ? "run" : "bundle";
    post({ type: "failed", message: messageOf(error), stage });
  });
});
