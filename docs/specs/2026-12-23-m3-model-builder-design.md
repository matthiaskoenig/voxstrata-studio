# M3 - the model builder, with the composition editor

Date: 2026-12-23. Status: written while the owner was away, on their instruction "continue with
the plan; incorporate the GUI builder based on Vue; no feedback". Every decision below is a
**(call)** of the designer unless it quotes the Studio design
(`voxstrata/docs/superpowers/specs/2026-12-19-voxstrata-render-design.md`, "the spec" below) or
the owner. Each call is open to correction; the cost of a wrong one is stated in "Calls". A builder
checked the first version against the code; the answers taken are built into the text and listed
with their evidence in "Settled after the builder check".

## Intent

The spec's M3 reads: "Model builder: scene/1 and study/1 editing on the data, validation, runs
locally and in the browser, live attach." The owner added: incorporate the Vue composition editor
of `voxstrata-models` (`editor/`, served by `python -m voxstrata_models.compose serve`).

The two tools are complementary, and M3 joins them into one path from a cell model to a result:

1. The **composition editor** authors the cell and tissue model: library SBML models as
   instances, joins, ports, phases, the mapping of compartments to voxel phases, domains and
   per-voxel fields. It writes `*.composition.json`, comp and flat SBML, a domain map and a study
   archive (cell.xml, scene.json, study.json, domains.json, tissue.composition.json). Its logic is
   Python (sbmlsim-core, sbmlutils) and stays there.
2. **Studio's builder** takes a study (from the editor, from disk, or new), edits its scene/1 and
   study/1 against the data they act on, validates it, runs it and shows the result while it is
   written.

After M3 a user can: open Studio, start the editor from it, compose a model, send the study to
Studio's builder, change the scene and the study there, run it on their machine, and watch the
result fill in the views M1 and M2 built. The studies the editor makes run on the machine only. The
browser runs the studies its wasm engine accepts: lobules, a supplied mesh, and avascular tissue
with one passive field (see "Runs").

## What exists today (measured 2026-12-23)

- `voxstrata-doc` holds view/1 only. It has no commands, no undo and redo, no patches, and no
  scene/1 or study/1 content, although the spec places all of these there (spec lines 266-268).
- Natively Studio runs nothing: it asks a `voxstrata serve` server to start a run of a study that
  already lies in the served directory (`new_run.rs`, `ServeClient`). The run panel with the
  lobule and HCC demos is web only and feeds fixed templates to `@voxstrata/wasm`.
- `voxstrata run` has no `--check`; `voxstrata serve` has no upload route.
- `@voxstrata/wasm` compiles any SBML cell model, but reads no files and accepts a narrow set of
  studies ("Runs" lists them).
- Studio draws stores (result/4, result/5, geometry/1). It has no reader for what a scene/1 names:
  gmsh meshes, `polygons/1`, the Arrow vessel graphs, or the `mesh.json` of `voxstrata mesh`.
- The `contracts` crate (voxstrata tag v0.3.0-rc.1) has `scene::Scene` and `study::Study` with
  serde and JSON Schema; the schemas are `schemas/scene-1.schema.json` and
  `schemas/study-1.schema.json` in voxstrata.
- Studio links no webview and no GTK (a stated choice in `Cargo.toml`), spawns no process except
  ffmpeg in `voxstrata-batch`, and opens no URL in a browser.
- The editor speaks JSON-RPC 2.0 over `POST /rpc` to its service, or over `postMessage` to a host
  page when opened with `?host=<origin>`. Its service sends no CORS headers, and with `--studio`
  it refuses cross-site requests. `runs.open {id, field, time, depth}` starts the Studio binary
  named by `--studio` with a link (`?store=<path>&p1.var=<field>&time=<t>&slice=z:<um>`).
- The machine has no `webkit2gtk-4.1` development package, and system packages are not installed
  without the owner's word.

## Goals

1. A builder document: one study/1 with its scene/1 and the files they name, edited as the JSON
   that was written and checked through the pinned `contracts` types, with commands, undo and redo.
2. Editing on the data: the scene's geometry drawn in Studio's views as far as it is known before a
   run ("Geometry before a result"); a field, a boundary or a domain picked there is the one
   selected in the forms.
3. Validation as the user types, in plain words, each message leading to its field.
4. Runs: natively as a `voxstrata run` process on the machine; in the browser with
   `@voxstrata/wasm` for the studies it accepts; on a `voxstrata serve` server for a study that
   lies there. The result opens by itself and fills while it is written.
5. The composition editor started, shown and stopped from Studio, its results opened in the same
   Studio, and its study archive taken into the builder.
6. M2's two carried items: the warning in `docs/url.md` on an early token, and a check of the
   token's binding that CI runs.

## Non-goals

- Rewriting the composition editor or any of its Python logic in Rust.
- SSH hosts and Slurm (M4). Uploading a study to a `voxstrata serve` server (needs a route in
  voxstrata).
- Drawing free regions on slides (M5 brings annotations). M3 picks what the data already names:
  mesh tags, geometry sets, vessel trees, boxes and planes given by numbers and dragged handles.
- The PBPK system view of the editor (hidden there today).
- Changes in `voxstrata` or `voxstrata-models`. Both are read only for this milestone; what M3
  would need from them is listed under "Asked of the other repositories".

## Anti-goals

- A second place where a study can be wrong: Studio must never run, or save without saying so, a
  study the simulator refuses for a reason Studio could have told, and never drop a field it does
  not know.
- A builder that holds the window: no validation, file read or process wait on the UI thread.
- A token, a path of the user's disk or a study's content sent to any server other than the one
  the user chose.

## Approaches to the editor's place in Studio

**A. Rewrite the editor in egui.** One code base and one look. It fails on the logic: comp
flattening, unit checks, equations and study generation are sbmlsim-core and sbmlutils in Python,
and 18 000 lines of a moving front end would be chased by hand. Rejected.

**B. Embed a webview in the Studio window.** What "the webview of voxstrata Studio" in the
editor's docs suggests. Researched 2026-12-23: `wry` 0.58 embeds as a child only on Windows,
macOS and X11, needs GTK 3 and webkit2gtk beside winit, and has open focus bugs on X11;
`egui_webview` 0.3 (three weeks old) uses a CEF of more than 1 GiB on Linux, unsandboxed by
default, with no navigation allow-list. Neither meets Studio's standard on Linux today, and both
break the no-GTK choice. Rejected for M3.

**C. Studio as the editor's host, the page in a browser surface (chosen).** Studio owns the
service's life and stands between the page and the service:

- Natively Studio starts the composition service as a child process and runs a small loopback
  host. The host serves the editor's page (passed through from the service) and answers `/rpc`:
  a few methods Studio handles itself, every other one is passed to the service. The page is
  shown in the system browser. The editor needs no change: it sees a service at its own origin,
  started so that it offers "Open in Studio" ("The composition editor" below).
- On the web the page app shows the editor in an iframe beside the views, at an address the user
  gives (`editor=<url>`).

It adds no native dependency, works on Wayland, keeps a crash of the page or of Python out of the
renderer's process, and the host is the one place where Studio sees what the editor asks. Its
cost: natively the editor is a browser tab, not a pane of the window.

**D. A helper process with its own webview window (wry and tao).** The same host as C with a
window Studio owns in place of a browser tab. It is the better native surface and stays
compatible with C, but needs webkit2gtk packages this machine lacks. Left as a follow-up; C's
host is built so that D only replaces "open the browser".

## Design

### Documents and commands (`voxstrata-doc`)

- `voxstrata-doc` gains what the spec promised: `Command`s applied to a document, an undo stack,
  and patches (the change a command made, enough to undo and to tell the views what changed).
  view/1 editing moves onto commands where M3 touches it; the rest of view/1 is not rewritten.
- A new document kind, the **builder document**: the study/1 and the scene/1 as the two JSON values
  that were written, where they were read from, and the side files they name (cell model XML, maps,
  meshes, vessel sets). A command is an edit at a JSON pointer of one of the two; its patch is the
  inverse edit. Half-made input is therefore part of the document and of its undo stack.
- The typed `contracts::Study` and `contracts::Scene` are derived from the JSON off the UI thread
  and are absent while it is invalid. Nothing is written from them: reading through `contracts`
  makes paths absolute and fills in defaults.
- **Reading and saving.**
  - Paths stay as the user wrote them. They are resolved only for use, against the directory of the
    file that names them (`cells.model` and `scene` against the study's, the rest against the
    scene's).
  - The bytes read are kept: a file not changed since is saved as those bytes. A changed file is
    written pretty-printed, its keys in their order, with no default added.
  - Saving is allowed with errors, and says how many there are. Running is not.
  - A file with a field the pinned types do not know is opened read only with the fields named, and
    saving it is refused (spec, settled 1). Only `scene/1` and `study/1` as pinned are written.
- **Natively** a study is a study.json on disk. Each file is saved atomically (temp file, rename).
  Side files are held by path. A new study asks for its folder at its first save.
- **On the web** a study opens from an HTTP address, a picked folder or a ZIP. It is held in memory
  with the bytes of its side files and saved as a ZIP download (`zip.rs` writes it). A draft is
  kept in browser storage, and the builder offers to restore it after a reload.
- view/1 gains `builder`, the study's address, so a link or a restart returns to it: natively the
  path of the study.json, on the web an HTTP address only. A study from a folder or a ZIP has no
  address; its draft brings it back.
- `voxstrata-doc` takes the `contracts` dependency. `xtask/src/deps.rs` lists only the workspace's
  own crates and does not change for it.

### Validation

Three layers, all off the UI thread, each message with a level, a JSON pointer and plain words:

1. the JSON Schema of the pinned contract (compiled once), which gives every error and its pointer;
2. the typed read through `contracts`;
3. cross-checks: the public checks of `contracts` called as they are (`check_maps`, `check_cells`,
   `check_voxels` for a study of the voxel engine, `check_fem` for one of the finite elements,
   `TimeSpec::validate`), never written again in Studio. Studio adds what they do not know: the
   scene and the files a study names exist and open; boundaries name tags of the scene and cells
   name species and parameters of the SBML model; what the chosen target refuses ("Runs").

- The errors of `contracts` carry a message and no pointer, and each check stops at its first. A
  mapping from message to pointer leads to the field where the message names one, and to the
  section (field, cells, perfusion, mesh) where it does not. A test runs it over the messages of
  the pinned version.
- The tags of a mesh from a file are known only once the mesh is built. Until then a tag Studio
  cannot find is a warning; afterwards it is an error.

The simulator's own dry run does not exist yet (`voxstrata run --check`). Until it does, the run
itself is the last check: a refused run shows the simulator's message at the field it names when
it names one.

### The builder in the window

- A third way to work beside viewing and the run demos: **Build**. The window keeps its views;
  the left panel becomes the study's outline (scene, fields, time, cells, perfusion, bile, voxel,
  mesh, solver, result), the right panel the form of what is selected, a list of messages sits
  at the bottom, and Run is in the title bar.
- `app.rs` is split along the way where M3 adds to it (M2's parked item): the builder lives in
  its own modules from the start.

#### Forms

- Forms are generated from the contract's JSON Schema (spec line 449) by one form component in
  `voxstrata-ui`: numbers, enumerations, optional groups, lists and maps, a description as hover
  text, the message of a field under it.
- **Units** are not in the schemas as data. Studio keeps a table from JSON pointer (with `*` for a
  list's items) to unit; a test walks both schemas and fails for a numeric field without an entry
  (dimensionless is an entry).
- **Hand-made editors** for the four constructs a generated form cannot express:
  - `MeshSource`: six variants by `format`; a switch keeps the values both variants have, drops the
    others, and is one step of undo;
  - `Coefficient`: a number, or a map with its table of points;
  - `BoundarySpec`: a tag with either a fixed concentration or a flux;
  - `InitialState`: a sphere by its radius, or an ellipsoid by its semi-axes and rotation.
- Known fields get better editors on top: a tag picker, a file picker, a time table, and pickers of
  the model's species, compartments and parameters. The last need a small SBML reader in Studio
  (ids, names, units, and which species take part in reactions; no math).

#### Geometry before a result

A scene/1 holds parameters and paths, not geometry. What the builder draws, and what can be picked,
depends on `mesh.format`:

| Format | Drawn before a run | Tags known from |
| --- | --- | --- |
| `avascular` | the box and its voxel grid, computed | the six faces, `x_min` to `z_max` |
| `lobules` | in 2D the outline, computed; the mesh once built | the scene |
| `gmsh`, `polygons`, `vessels` | the mesh once built | the mesh |
| `voxels` | the box and its voxel grid, computed | the terminals' mode (`A_root`, ...) |

- The trees of a `voxels` scene are not drawn before a run: M3 has no Arrow reader. The panel says
  that they are drawn after the first run.
- **Build the mesh** is a button, natively only. It runs `voxstrata mesh <scene> --out <dir>` as a
  child process, off the UI thread and stoppable like a run. Studio reads its `mesh.json` (a new
  reader in `voxstrata-io`) into the `FemMesh` M2 draws, and keeps it under a hash of the scene and
  the files it names. A changed scene shows the old mesh as out of date.
- `voxstrata mesh` refuses `avascular` and `voxels` scenes, so the button is not offered there.
- On the web a mesh is drawn when the user supplies its `mesh.json`; the computed drawings work as
  they do natively.
- **Maps** are 2D Zarr v3 arrays, read by the existing reader and drawn as layers.
- The drawings go through the existing renderers. Selection goes both ways between views and forms.

### Runs (`voxstrata-compute`)

- A **compute target** is one of: this machine (a `voxstrata run` child process), the browser
  (the run worker), a `voxstrata serve` server. A new `Runner` in `voxstrata-compute` serves the
  three: it takes the study, the scene, the side files and the target's options, and reports
  progress, log, store and end. It replaces M2's trait, whose request and messages are shaped by
  the two demos and which sits in `voxstrata-studio`; the run panel moves onto it.
- Each target has a function that says why it refuses a study, as validation messages. A refusal
  disables the target and shows the reason.

#### This machine

- The binary is found by a setting, `VOXSTRATA_BIN` or `PATH`, in this order. A study with cells
  also needs a compiler, because the simulator compiles the cell model at the start: C++ (`$CXX` or
  `c++`) for the voxel engine on the CPU, C (`$CC` or `cc`) for the finite elements. Studio looks
  for it first and says what is missing.
- The study is saved, then copied into a new subfolder of the run folder the user chose once. The
  copy holds study.json and scene.json, the paths to side files made absolute, and is what runs; a
  later edit does not change what the run was. A new subfolder each time matters, because
  `voxstrata run` removes the outputs of an earlier run in its `--out`.
- stdout and stderr are kept in the subfolder and shown. The result store opens when its root
  appears and is refreshed as M2 does for stores on disk.
- **Stop** does what `voxstrata serve` does. On Unix the run has its own process group, which gets
  SIGTERM, and SIGKILL after 10 s (through a safe wrapper: the workspace forbids `unsafe`). On
  Windows the process is killed. The simulator handles no signal, so the store of a stopped run
  stays incomplete and is shown as such.
- A closing Studio asks, then stops its children. No run is detached in M3.
- The exclusive model with `dynamic` coupling (the HCC demo's) is refused here: the native engine
  does not run it, although the schema and `check_voxels` accept it.

#### The browser

`browser_refusal(study, scene, side files)` mirrors the limits of the pinned wasm engine. It lets
through:

1. `lobules` scenes without file maps;
2. `gmsh`, `polygons` or `vessels` scenes without file maps, with a `mesh.json` the user supplies;
3. `avascular` scenes with one field, one linked species that no reaction and no rate rule changes,
   constant cell parameters, a pair of pressure faces, a fixed time step, at most 128 voxels per
   axis (729 000 in all for the exclusive model), and none of `cells.areas`, `voxel.images`, `mri`,
   `ct`, `regions`, `curve_dt` or `neighborhoods`.

Cells need the `batched` solver. `voxels` scenes never run in the browser. No study of the
composition editor does either: its channel has two reacting fields and a `curve_dt`, its trees are
a `voxels` scene. A test runs the function beside the engine's own answer on a study of each kind.

**The demos** become studies opened in the builder. Existing `?scene=` links (`lobule2d`, the slabs,
`hcc`) keep working and open it; the special forms of the lobule and of HCC edit the document
through commands. The images to read and the lineage to export are derived from the study (its
fields, cells, `cell_outputs`, `fluxes` and `exclusive`); the engine's memory is an option of the
target. The demos' files are in the web bundle, so the demos are offered on the web only. HCC with
the exclusive model runs in the browser only.

#### A server

Unchanged from M2 for a study that lies in the served directory; the builder offers it only then and
says why otherwise.

### The composition editor (`voxstrata-compute`, the app)

- **The service** is a child process Studio starts from settings: the command line (default
  `python -m voxstrata_models.compose serve`), the working folder, the compositions' root, the
  results folder, the vessels folder (`Rectangle_quad_10`).
  - Studio adds `--host 127.0.0.1 --port 0`, `--root`, `--results`, `--vessels` where set,
    `--studio <its own executable>` and `--simulator <the voxstrata binary>` where found. Without
    `--studio` the editor hides its "Open in Studio" button; without `--simulator` it cannot run.
  - The port is parsed from the line the service prints when it listens,
    `Serving <root> on http://<host>:<port>` (the last address in the line).
  - Studio watches the process, shows its state, restarts it on request and stops it on exit.
  - Alternatively the user names a service that already runs. It may lack `--studio`, so the host
    sets `saved.studio` to true in the results of `runs.list`, `runs.open` and
    `composition.simulate`. Its results open only where their store is a path on this machine.
- **The host** is a loopback HTTP listener in Studio (native only) bound to 127.0.0.1 on a free
  port. It checks `Host` and `Origin` against itself and carries a per-start secret in a cookie
  set by the first, one-time address. `GET` passes the editor's files through. `POST /rpc` goes
  to one RPC core. It answers calls side by side: `composition.simulate` blocks its caller for up
  to 120 s, so the host waits longer than that for it and serves the others meanwhile.
- **The RPC core** (plain Rust, native only) decides per method: handle, watch or pass.
  - `runs.open` **with** `field` is handled. The call carries `{id, field, time, depth}`, no store
    and no um. Studio asks the service for `runs.list`, takes the `store` of the run `id`, reads
    the grid from the store's root and opens the result in this window at the field, the time and
    the slice z = min_um[2] + (depth + 0.5) * voxel_um. It answers `{launched: true}`, or an error
    in words the editor shows. **Without** `field` the call is the editor's own preview and passes.
  - `composition.domains` with an archive is watched. The editor sends it by itself whenever its
    export dialog is open and something changes, so only the latest archive is kept, and Studio
    shows one quiet entry, "Study from the model editor: <id>", which the next one replaces. "Take
    into the builder" is an action on it. No dialog opens by itself.
  - `composition.simulate` is watched. The user asked for that run, so its end is announced, with
    "Open the result".
  - Everything else passes unchanged, with the 16 MiB limit of the service.
- **Taking a study in:** the archive's five files (cell.xml, scene.json, study.json, domains.json,
  tissue.composition.json) are written to a folder the user picks and opened as a builder document.
  A tree study names its vessels as `Rectangle_quad_10` beside scene.json, which is not in the
  archive: Studio sets `mesh.path` to the vessels folder of the settings, or asks for it.
- **"Edit the model"** returns to the composition the study came from. Its path, relative to the
  service's root, is kept beside the study. The editor opens it with `?path=<path>`, but shows its
  first file when that one is missing, so Studio checks first and says when the composition was
  never saved or is gone.
- **Natively** "Model editor" opens the host's address in the system browser. **On the web** a
  pane holds an iframe at the `editor` address (`credentialless` on an isolated page); Studio
  cannot stand between page and service there, because the service allows no other origin, so
  the web pane shows the editor and nothing more. A study made there reaches the web builder as
  the ZIP the editor downloads.

### Tests and gates

M2's gates stand (format, both clippies, tests on both adapters with pictures, check-deps,
web-e2e, the pinned picture run). New: a fake composition service and a fake `voxstrata` binary
in `voxstrata-devhost` for process and RPC tests; the real service and the real binary are used
by tests that skip with a printed line where they are absent; the token binding gets a check in
the headless element test CI runs, with a fixture result that has no geometry of its own.

## Calls

1. "The GUI builder based on Vue" is the composition editor of voxstrata-models, and
   "incorporate" means Studio hosts it (approach C), not a rewrite. If wrong: the host and the
   service supervision are small and stay useful; a rewrite would be a milestone of its own.
2. Natively the editor is a browser tab in M3; an owned window (approach D) follows when
   webkit2gtk may be installed. If wrong: one task, "open the browser" becomes "open the helper".
3. The builder is a third way to work in the one window, not a second window. If wrong: the
   panels move, the document and forms stay.
4. Forms come from the JSON Schema with hand-made editors on top. If wrong: more hand-made forms.
5. No change in voxstrata or voxstrata-models. If wrong: the items below are quick to take up.
6. Regions are picked and given by numbers, not drawn freehand, in M3.
7. The lobule and HCC demos become builder studies; their special forms stay as editors over the
   same document.
8. The document is the JSON as written; the typed values are derived. If wrong: every command, form
   and message is addressed by pointer, so this is the most costly call to take back.
9. A study with errors can be saved, not run. If wrong: one condition on Save.
10. The browser target covers three kinds of study and refuses the rest with the reason. If wrong:
    the refusal function loosens as the wasm engine grows; nothing else changes.
11. Geometry is computed where the scene gives it and built by `voxstrata mesh` on request
    elsewhere; no Arrow reader, so the trees of a `voxels` scene appear after the first run. If
    wrong: one reader and one layer more.
12. On the web a study lives in memory with a draft in browser storage and is saved as a ZIP. If
    wrong: writing to a picked folder is added for the browsers that allow it.
13. A new `Runner` replaces M2's trait. If wrong: the adapters are redone, the targets stay.
14. A run gets its own subfolder with a copy of the study, stops as `voxstrata serve` stops one, and
    ends with Studio. If wrong: detached runs need a record on disk and adoption at start, which M4
    brings for remote jobs anyway.
15. A study from the editor is offered as one quiet entry, never a dialog. If wrong: a notice more.
16. The vessels folder is a setting, and taking in a tree study rewrites its `mesh.path`. If wrong:
    the user places the folder beside scene.json, as the editor's dialog says.

## Settled after the builder check

A builder read the first version against the code on 2026-12-23. These are the eight questions it
raised and the answers taken. S is this repository, V is voxstrata (contracts as pinned), M is
voxstrata-models (its working tree of that day, so its line numbers may move).

1. **What the browser can run.** Lobules, a supplied mesh, and avascular tissue with one passive
   field; editor studies run on this machine only. The bundle compiles any SBML
   (S `crates/voxstrata-studio-web/web/run-worker.js:125`), but reads no files and refuses `voxels`
   scenes and file maps (V `crates/voxstrata-wasm/src/lib.rs:413-440`), takes a single field
   (`crates/voxstrata-wasm/src/voxel.rs:76`) and a passive solute (`:149-156`, `:370`). The editor's
   channel has two fields and a `curve_dt` (M `src/voxstrata_models/compose/studies.py:264-272`).
2. **Geometry before a result.** Computed for `avascular` and 2D `lobules`, from `voxstrata mesh`
   for the meshed formats, box and grid alone for `voxels` until the first run. A scene holds only
   paths and parameters (V `crates/contracts/src/scene.rs:97-137`); `voxstrata mesh` refuses
   `avascular` and `voxels` (V `crates/mesh/src/lib.rs:920-923`); the fixed tags are in
   V `crates/contracts/src/voxel.rs:66` and `:315-334`.
3. **What the document is.** The two JSON values as written, the typed values derived. The typed
   read refuses a half-made boundary (V `crates/contracts/src/study.rs:733`), validates and stops at
   the first error (`:881-890`), and makes paths absolute (`:888`; `scene.rs:736`, `:765`, `:783`).
4. **Where a study lives on the web.** In memory with its side files, from an address, a folder or a
   ZIP, saved as a ZIP, with a draft in browser storage. The folder picker asks to read only
   (S `crates/voxstrata-studio-web/src/folder.rs:24`), and it has no address for a link.
5. **The demos.** They become builder studies on the web, HCC with the exclusive model in the
   browser only: the native engine refuses its `dynamic` coupling
   (V `crates/voxel/src/run.rs:345-352`). M2's request and messages are shaped by the demos
   (S `crates/voxstrata-studio/src/run_panel.rs:249-260`, `:431`, `:450`), and the trait's crate is
   one `voxstrata-compute` may not depend on (S `xtask/src/deps.rs:26`), hence the new `Runner`.
6. **When "Take into the builder" is offered.** One quiet entry with the latest archive. The editor
   asks for `composition.domains` by itself on every change while its dialog is open
   (M `editor/src/components/DomainDialog.vue:49`), and its "Study ZIP" is a download that sends no
   call (`:85`).
7. **The vessels of a tree study.** A folder in the settings, written into `mesh.path` on taking in.
   The archive names `Rectangle_quad_10` without holding it (M `studies.py:188`, `:235`;
   `service.py:425`) and has a fifth file, `tissue.composition.json` (`studies.py:310`).
8. **Stopping and closing.** As `voxstrata serve` does it: process group, SIGTERM, SIGKILL after
   10 s (V `crates/serve/src/runs.rs:59`, `:489`, `:506`); a kill on Windows, which CI builds
   (S `.github/workflows/ci.yml:59`); a subfolder per run, because a run removes earlier outputs
   (V `crates/voxstrata/src/run.rs:171`); no detach.

The check also corrected how the editor is hosted: the button that needs `saved.studio`
(M `editor/src/components/VoxelResults.vue:182`, `runner.py:116`), the slice of `runs.open`
(`runner.py:184`), the line with the port (`__main__.py:182-183`), the editor's `?path=`
(`editor/src/App.vue:64`), the 120 s of a simulation (`runner.py:37`), and devhost's listener, which
answers GET and HEAD only (S `crates/voxstrata-devhost/src/lib.rs:148`).

## Asked of the other repositories (not done here)

- voxstrata:
  - `voxstrata run --check` (a dry run);
  - an upload or a write route in `voxstrata serve`, so a study made in Studio can run on a server;
  - avascular runs with several reacting fields in the wasm engine, so the editor's channel study
    can run in the browser;
  - from the validation of `contracts`, a JSON pointer with each error, and all errors instead of
    the first only.
- voxstrata-models: CORS for a named Studio origin (or the editor passing only chosen methods to
  its host), so the web Studio can stand between page and service.

## Left to the builder

- Module and type names, the exact command set, the patch encoding.
- The HTTP listener's crate. The one in `voxstrata-devhost` does not fit: it serves GET and HEAD
  only and reads no request bodies.
- Which known fields get hand-made editors first, beyond the four constructs above, tags, species,
  files and time.
- The order of the tasks, except: M2's carried items first, documents and commands before forms,
  the RPC core before the host.
- The first end-to-end slice (proposed): the editor's channel study taken in, a boundary edited, run
  natively, and watched as it fills. It needs no vessels, mesher or map reader.
