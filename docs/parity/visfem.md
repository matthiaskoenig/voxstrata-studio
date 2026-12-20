# Parity checklist: visfem

Frozen in M0 (2026-12-20) from visfem's own docs and the code they describe. Studio retires
visfem (M7) when every item passes, checked against pictures of visfem on the same data. Items
that belong to visfem's web server rather than to viewing (command line, environment variables,
the landing page) are kept so that each one gets a decision: an equivalent in Studio, or a
recorded "not carried over".

### Formats and datasets
- [ ] Reads every format meshio and PyVista read: VTK, VTU, STL, OBJ, PLY (docs/index.md)
- [ ] Reads XDMF+HDF5 (.xdmf, .xmf with HDF5 companion), including FEniCS-style (one Temporal Collection per field) and single-collection time series (src/visfem/mesh.py)
- [ ] XDMF PolyLine topology is read as line cells (src/visfem/mesh.py)
- [ ] Reads PVD manifests as time series (docs/datasets.md, src/visfem/mesh.py)
- [ ] Reads a flat VTK series selected by a glob (e.g. `frame_*.vtk`, natural sorted) (docs/renderers.md)
- [ ] Reads an LS-DYNA d3plot database: a folder with a `d3plot` master file, per-step frames combined into one unstructured grid (docs/renderers.md, src/visfem/mesh.py)
- [ ] Reads FEBio 2.x `.feb` geometry (Nodes and Elements) with element types tri3, quad4, tet4, tet10, penta6, hex8, hex20; each Elements block becomes a `Part` cell array (src/visfem/febio.py, docs/index.md)
- [ ] A dataset is a folder of meshes plus a JSON descriptor; every JSON under `datasets/` is a descriptor except `*.meta.json` caches; the file name without `.json` is the dataset key and must be unique (docs/datasets.md)
- [ ] `data_path` must stay inside `datasets/`; absolute paths and `..` are rejected (docs/datasets.md)
- [ ] For a PVD dataset (`mesh_format` PVD) `data_path` is the `.pvd` file itself (docs/datasets.md)
- [ ] Required descriptor fields: data_path, name, pi, institution (at least one), biological_scale, organ_system (at least one), description (max 500 chars), mesh_format (docs/datasets.md)
- [ ] biological_scale accepts only subcellular, cell, tissue, organ, organ_system (docs/datasets.md)
- [ ] organ_system accepts only abdominal, bone, heart, kidney, liver, lung, musculoskeletal, torso, vasculature (docs/datasets.md)
- [ ] Optional descriptor fields work: references, spp_project, spp_badge, subgroup, sort_order, labels_file, render (docs/datasets.md)
- [ ] Unknown descriptor fields are rejected (docs/datasets.md)
- [ ] Datasets are sorted by sort_order within organ system or sub group, else by name (docs/datasets.md)
- [ ] `labels_file` (LabelIDs.txt) supplies region names per mesh; `region_labels` overrides it; `labels_mesh_key` picks the mesh section (docs/datasets.md, docs/renderers.md)
- [ ] An invalid descriptor is skipped with a log warning at startup; other datasets load (docs/datasets.md)
- [ ] Mesh metadata is cached in `*.meta.json` files (docs/datasets.md)
- [ ] Example data: 3D-IRCADb-01 (20 patients, per patient per organ meshes) and Open Knee(s) (8 specimens of 16 STL surfaces plus the FEBio Gen1 model converted to VTU) display correctly (docs/example-data.md)

### Renderers: inference
- [ ] `series` or `database` set gives `timeseries` (docs/renderers.md)
- [ ] `mesh_format` PVD, containing XDMF, or a folder with XDMF files gives `timeseries` (docs/renderers.md)
- [ ] A folder with `patient_<n>` folders gives `pvd_phase_series` when a patient has a phase `.pvd`, `patient_organs` when a patient has several `.vtk` meshes (docs/renderers.md)
- [ ] Otherwise `surface` with `mesh_file` set to the only surface mesh of the folder (docs/renderers.md)
- [ ] The whole render block is optional (docs/renderers.md)

### Renderers: surface
- [ ] Draws one solid coloured mesh from STL, VTU or OBJ (docs/renderers.md)
- [ ] `mesh_candidates` fallbacks are tried in order (e.g. .stl before .obj) (docs/renderers.md)

### Renderers: multi_part
- [ ] Merges several named part files, each coloured and labelled (e.g. arteries and veins) (docs/renderers.md)
- [ ] `parts` list of {stem, label}; stem is the path without extension relative to the dataset folder (docs/renderers.md)
- [ ] `part_extensions` tried per stem, default .ply, .vtk, .vtu, .stl, .obj (docs/renderers.md)
- [ ] `tube` {enabled, n_sides (8), stride (1)} draws line cells as tubes (docs/renderers.md)

### Renderers: region_id
- [ ] One mesh coloured by an integer cell array named by `region_array` (e.g. Material, PartId); `mesh_file` and `region_array` required (docs/renderers.md)
- [ ] Region names from `region_labels` (e.g. {"1": ["Ventricles"]}); an id may carry several alias names (docs/renderers.md, src/visfem/ui/right_panel.py)
- [ ] Optional fibre glyphs via `fiber` {array, stride, scale} oriented by a vector cell array (docs/renderers.md)
- [ ] A region legend is shown (docs/renderers.md, src/visfem/ui/right_panel.py)

### Renderers: scalar_field
- [ ] Static mesh coloured by a selectable scalar field; `mesh_file` and `fields` required (docs/renderers.md)
- [ ] `fields` is an ordered list of {name, label}; `default_field` shown first, else the first listed (docs/renderers.md)
- [ ] Continuous ramp and/or categorical zones; `categorical_fields` drawn as discrete zones with a region legend (docs/renderers.md)
- [ ] `percentile_clamp` (1 to 100, default 95) clamps the upper limit of the continuous ramp; the lower limit is the finite minimum (docs/renderers.md, src/visfem/engine/scene.py)
- [ ] Switching field updates the view in place keeping the camera (src/visfem/engine/selection.py)
- [ ] Vector fields are shown by magnitude (`<field>__mag`) (src/visfem/engine/scene.py)

### Renderers: timeseries
- [ ] Animates a scalar field over time from XDMF, PVD, a flat VTK series (`series` glob) or LS-DYNA d3plot (`database: "d3plot"`) (docs/renderers.md)
- [ ] `fields` selectable list; without it every field of the mesh is offered; `exclude_fields` drops discovered fields; `default_field` shown first (docs/renderers.md)
- [ ] A folder with several XDMF files lists each file as a selectable tree entry (src/visfem/ui/left_panel.py, src/visfem/engine/selection.py)

### Renderers: pvd_phase_series
- [ ] Region coloured phase surfaces per patient driven by a `.pvd` manifest (docs/renderers.md)
- [ ] `solid: true` draws every phase in one colour (docs/renderers.md)

### Renderers: patient_organs
- [ ] Per patient folders of per organ `.vtk` meshes (3D-IRCADb-01 layout) (docs/renderers.md)
- [ ] Patients are selectable from the dataset tree (src/visfem/ui/left_panel.py)

### Colour maps and palettes
- [ ] Categorical palettes: clinical (listed first; #7f7f7f #bcbd22 #d62728 #ff7f0e #2ca02c), paired (default, PyVista qual_paired, 11 colours), tableau (10), wong (8), tol_bright (7) (docs/renderers.md, src/visfem/engine/palettes.py)
- [ ] Continuous colormaps: viridis (default), plasma, cividis, inferno, turbo (docs/renderers.md, src/visfem/engine/palettes.py)
- [ ] An unknown palette or colormap name fails validation (docs/renderers.md)
- [ ] The palette picker shows name, label and 5 preview swatches; the colormap picker shows a gradient preview (src/visfem/engine/palettes.py, src/visfem/ui/right_panel.py)
- [ ] The palette picker is shown for a categorical active field, the colormap picker for a continuous one (src/visfem/ui/right_panel.py)
- [ ] Reverse colour order toggle (src/visfem/ui/right_panel.py)
- [ ] Per-region colour override via the legend swatch picker with Apply and Reset; "reset all" appears once any override exists (src/visfem/ui/right_panel.py)

### Time series
- [ ] Play/Pause animates the steps, wrapping to step 0 (src/visfem/ui/right_panel.py, src/visfem/engine/playback.py)
- [ ] Previous and next step buttons, disabled at the ends (src/visfem/ui/right_panel.py)
- [ ] Step slider with a step increment (keyframes at most a target count) (src/visfem/ui/right_panel.py, src/visfem/engine/playback.py)
- [ ] Playback speed cycles 0.5x, 1x, 1.5x, 2x, 4x, applied live while playing (src/visfem/ui/right_panel.py)
- [ ] The time readout shows `t = <value>` (1 decimal) when step times exist, else `n / N` (src/visfem/ui/right_panel.py)
- [ ] The playback section is shown only with more than one step (src/visfem/ui/right_panel.py)
- [ ] A series plays from memory while its keyframes fit the mesh cache (VISFEM_MESH_CACHE_MB, default 2048; 0 caches only the displayed mesh) (docs/usage.md)
- [ ] Controls are disabled while loading; a busy spinner is shown (src/visfem/ui/right_panel.py)

### Scalar bar and colour limits
- [ ] The scalar bar for continuous fields shows field label, gradient, min and max (src/visfem/ui/right_panel.py)
- [ ] Min and max limits are editable, applied on blur or Enter; the override is reapplied on step change (src/visfem/ui/right_panel.py, src/visfem/engine/selection.py)

### Camera and views
- [ ] Reset camera (src/visfem/ui/right_panel.py)
- [ ] Mesh opacity slider (default 0.9) applied to all actors (src/visfem/ui/right_panel.py, src/visfem/engine/scene.py)
- [ ] Show fibre glyphs toggle, only when the dataset has a fibre overlay (src/visfem/ui/right_panel.py)
- [ ] Gradient background that follows the light/dark theme (src/visfem/engine/scene.py)
- [ ] WebXR VR session (enter/exit, camera saved and restored); the toolbar VR button is currently commented out (docs/index.md, src/visfem/engine/xr_manager.py, src/visfem/ui/toolbar.py)

### Export
- [ ] Save screenshot (src/visfem/ui/toolbar.py, src/visfem/app.py)

### UI controls
- [ ] Toolbar: toggle data panel, toggle theme (light/dark), toggle fullscreen, save screenshot, toggle controls panel (src/visfem/ui/toolbar.py)
- [ ] Datasets tree grouped by organ system (under the first organ_system), with sub groups (src/visfem/ui/left_panel.py, docs/datasets.md)
- [ ] Dataset info: name, PI, institutions, biological scale, mesh format, mesh stats, references (links), all organ systems, SPP2311 badge/project; placeholder "Select a dataset to view metadata" (src/visfem/ui/left_panel.py, docs/datasets.md)
- [ ] Collapsible sections View, Fibers, Scalar Field, Color, Regions, Playback, Scalar Bar, each shown only when it applies (src/visfem/ui/right_panel.py)
- [ ] The Scalar Field section lists the fields; selecting one switches the view (src/visfem/ui/right_panel.py)
- [ ] A link `?model=<key>` (alias `?dataset=`) selects the dataset on open (docs/usage.md)
- [ ] Light and dark theme (docs/index.md, src/visfem/ui/theme.py)
- [ ] Landing page tiles link to models (docs/usage.md)

### Configuration and command line
- [ ] `visfem` equals `visfem serve`; trame options (--server, --port/-p, --host); default port 8080 on localhost; `--port 0` picks a free port; TRAME_ARGS overrides CLI options (docs/usage.md)
- [ ] An address already in use fails with a clear error (docs/usage.md)
- [ ] Data dir from DATA_DIR (alias VISFEM_DATA_DIR), else the repo's `data/`, else `./visfem_data` (docs/usage.md)
- [ ] VISFEM_DATASETS allowlist hides other datasets (docs/usage.md)
- [ ] VISFEM_LOG_LEVEL (default WARNING) (docs/usage.md)
- [ ] VISFEM_PRELOAD=1 loads all meshes at startup (docs/usage.md)
- [ ] VISFEM_SHOW_ERRORS=1 appends exception text to error messages; unset, it only names what failed (docs/usage.md)
- [ ] `visfem renderers`, `schema`, `example <renderer>`, `new-dataset <name> --renderer`, `validate-data` (docs/usage.md, docs/datasets.md)
- [ ] `visfem fetch-ircadb` (~820 MB, SHA-256 checked before extraction, `--keep-archive`) and `visfem fetch-openknee` (`--specimens`, `--no-gen1`, converts FEBio to VTU) (docs/example-data.md)

### Sources
docs/renderers.md, docs/datasets.md, docs/usage.md, docs/index.md, docs/example-data.md, README.md,
src/visfem/ui/{right_panel,left_panel,toolbar}.py, src/visfem/engine/{palettes,scene,selection,playback,xr_manager}.py,
src/visfem/{mesh,febio,app}.py. Not read: docs/installation.md, docs/deployment.md,
docs/development.md (installation and hosting, not viewing).
