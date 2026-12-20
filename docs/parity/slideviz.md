# Parity checklist: the slideviz viewer

Frozen in M0 (2026-12-20) from the slideviz napari viewer (`slideviz-view`: `src/slideviz/ui/`)
and the README. Studio retires the slideviz viewer (M5) when every item passes on the same
slides and sidecars. Analysis pipelines are out of scope; the outputs the viewer shows are in.
The viewer has no UI tests, so each item here gets its first test in Studio.

### Opening slides and formats
- [ ] `slideviz-view` starts a window titled "slideviz" with the slide list docked right and the scale bar visible (src/slideviz/ui/view.py:main)
- [ ] `--data` takes one or more folders sharing one slide list; SLIDEVIZ_DATA is the default without `--data` (src/slideviz/ui/view.py:main, README.md)
- [ ] Startup indexes each data folder with a progress bar (folder name, N slides) before the window opens (src/slideviz/ui/view.py:main)
- [ ] `--no-reindex` skips the rebuild and lists the existing index; error without an index or with an index built by older code (src/slideviz/ui/view.py:main)
- [ ] Without `--no-reindex` and without a data folder, startup fails with "no data directory"; a `--data` path that is not a directory fails (src/slideviz/ui/view.py:main)
- [ ] `--stain-reference` (or SLIDEVIZ_STAIN_REFERENCE) names the stain reference JSON; default stain_reference.json beside each data folder (src/slideviz/ui/view.py, README.md)
- [ ] `-v/--verbose` logs at debug level (src/slideviz/ui/view.py:main)
- [ ] Formats by suffix: .czi, .zarr (OME-Zarr), .ndpi, .ome.tiff, .scn, .crop (a box cut from another slide, e.g. a liver lobe); the longest matching suffix wins, case-insensitive. SVS is not supported by slideviz (src/slideviz/io/reader.py:BACKENDS, suffix_of)
- [ ] The header gives pixel size (um) and scene count; pixels are lazy multiscale pyramids fetched as the view is drawn (src/slideviz/io/reader.py:INFO, src/slideviz/ui/widget.py:_open)
- [ ] A file with several scenes opens one slide row per scene; the layer name carries "s<scene>" only then (src/slideviz/ui/widget.py:_open)
- [ ] A slide is found by stem across all formats in a folder; more than one matching format is an error (src/slideviz/io/reader.py:find_slide)
- [ ] The newest sidecar JSON per slide supplies registration, lab pieces/grade and a corrected animal ID; the sidecar folder is beside the image, or the indexed folder when the image lies outside it (src/slideviz/ui/widget.py:_sidecar, sidecar_folder; src/slideviz/data/registration.py:find_sidecar)
- [ ] Tiles are fetched asynchronously (1 GB cache, 4 workers) (src/slideviz/ui/view.py)
- [ ] An unreadable file, unsupported suffix or missing sidecar field shows "<file>: <ExceptionType>: <message>" in the status line; the remaining slides of the block still open (src/slideviz/ui/widget.py:_open_block, _load_block)

### Slide list, filters and info panel
- [ ] One entry per serial block, ordered by study, species, control before treated, condition, dose, diet weeks, animal, lobe order, lobe, block (src/slideviz/ui/widget.py:BLOCK_GROUP_SQL)
- [ ] Entry title: species, condition (plus diet and weeks for a non-standard diet, e.g. "x, hfd 12 wk"), dose "N mg/kg" or "dose unknown" for treated without dose (empty without substance), animal and case/round part, "lobe X" (src/slideviz/ui/widget.py:block_title, condition_text, dose_text)
- [ ] Filters Study, Species, Condition, Dose (mg/kg), Lobe, Has stain, each with "All"; each offers only the values left by the picks above it and keeps a pick that is still valid (src/slideviz/ui/widget.py:FILTERS, _fill_boxes, _filter_changed)
- [ ] Filter values: stains by name (H&E, CYP2E1, CYP1A2, HMGB1, else upper case), lobes as "lobe X" (src/slideviz/ui/widget.py:filter_text, STAIN_NAMES)
- [ ] "Has stain" lists blocks holding a slide of that stain; the block still loads with all its stains (src/slideviz/ui/widget.py:FILTERS)
- [ ] Single selection; selecting a block fills the info panel (rich text, wrapped) (src/slideviz/ui/widget.py:_show_info)
- [ ] Info panel: bold block title, study, folder (last two path parts), lab pieces label, lab grade (src/slideviz/ui/widget.py:_show_info)
- [ ] Per stain with something to say: "ID corrected: X"; registration lines; "not registered" for a non-H&E slide without registration (src/slideviz/ui/widget.py:_show_info)
- [ ] Registration lines: "rigid: <outline|VALIS|method>, <error> um" or ", Dice x.xxxx, <grade>"; "rotation x.x deg, scale x.xxx"; "non-rigid: median N um, p95 N um" (or method name) or "non-rigid: none" (src/slideviz/ui/widget.py:registration_lines)
- [ ] Necrosis per H&E slide: "Necrosis <scan>" with map date, "<area_E>% of tissue without lumina", plus ", drawn x%" when present; mouse runs keyed by animal are found when the block has one H&E (src/slideviz/ui/widget.py:_necrosis_lines, _necrosis_record)
- [ ] The newest necrosis run record holding the slide wins across dated reruns; unreadable records are logged and skipped (src/slideviz/ui/widget.py:_necrosis_record)
- [ ] "Simulated necrosis (SPT, best fit, <date>)" with "<lobule position label>: N%" per layer, H&E slides only (src/slideviz/ui/widget.py:_simulated_lines)
- [ ] "<stain> positive (readout, <date>)" for measured DAB/HMGB1 slides: "% of surviving tissue", "% of necrotic tissue" only when the necrotic share is at least 5%, "% of all tissue"; HMGB1 labelled "(nuclear)" (src/slideviz/ui/widget.py:_readout_lines, NECROTIC_SHOWN_PCT)

### Loading and layers
- [ ] Load (and double click) clears all layers and opens the selected block (src/slideviz/ui/widget.py:_replace)
- [ ] Add opens the selected block alongside the open ones (src/slideviz/ui/widget.py:_add)
- [ ] Clear empties the viewer and the status line (src/slideviz/ui/widget.py:_clear)
- [ ] A block loads its stains in order off the UI thread, each shown when ready; Load, Add, Clear and the list are disabled while loading (src/slideviz/ui/widget.py:_load_block, _set_busy)
- [ ] Activity line "<animal>: opening <stain> (i/n)" with a progress bar; its space is reserved when idle so nothing moves (src/slideviz/ui/widget.py:_step, _show_activity)
- [ ] After load, "loading pixels: N of M layers" shows while pixels are still fetched (src/slideviz/ui/widget.py:_poll_pixels)
- [ ] The status line carries only the current load's problems; after load it lists "<block>: overlaid, not registered: <stains>" (src/slideviz/ui/widget.py:_load_block)
- [ ] A layer that cannot be shown reports "<name>: <Type>: <msg>" without aborting the load (src/slideviz/ui/widget.py:_show)

### Stain images
- [ ] Each stain is an RGB multiscale layer named "<animal> · <Stain> stain[ sN][ <scan label>]", in um, opacity 0.7, additive blending so stains show through each other (src/slideviz/ui/widget.py:_add_stain, _open, layer_name)
- [ ] Only the reference slide (H&E when the block has one, sorted first) is visible; the other stains are added hidden (src/slideviz/ui/widget.py:_load_block, REFERENCE_STAIN)
- [ ] The scan label (text after "_<stain>_" in the slide name) tells several scans of one stain apart (src/slideviz/ui/widget.py:scan_label)
- [ ] The animal name is the block minus the substance prefix (apap_281mg_m1 gives 281mg_m1) (src/slideviz/ui/widget.py:animal_name)
- [ ] "Hide background" (default on): the white scan area and the staircase become transparent via an Otsu tissue mask on the unevened pixels; applies live to every open layer (src/slideviz/ui/widget.py:_levels_for, _apply_display)
- [ ] "Even out staining" (default on): divides out slide-wide staining gradients with per-slide flattening fields (flatten/<stem>_flatten.npz, single-scene files only); display only; applies live (src/slideviz/ui/widget.py:_flattening, _levels_for)
- [ ] Unreadable or absent flattening fields are logged and the raw slide shows (src/slideviz/ui/widget.py:_flattening)
- [ ] Slides with statistics are matched to the stain target of the data folder's stain reference, so a slide looks the same for everyone (src/slideviz/ui/widget.py:_matched, _stain_reference)
- [ ] Scale bar in um (src/slideviz/ui/view.py:main)

### Registration overlays
- [ ] Non-reference stains are placed by the sidecar's rigid registration as an affine from the pixel sizes of reference and slide (src/slideviz/ui/widget.py:_open; src/slideviz/data/registration.py:napari_affine)
- [ ] The reference slide is shown untransformed (src/slideviz/ui/widget.py:REFERENCE_STAIN)
- [ ] With a non-rigid field in the sidecar folder, the slide is warped onto the reference's pyramid grid at the reference's pixel size (src/slideviz/ui/widget.py:_open; src/slideviz/analysis/warp.py:nonrigid_levels, load_field)
- [ ] Slides without registration are overlaid unplaced and reported as not registered in status line and info panel (src/slideviz/ui/widget.py:_load_block, _show_info)

### Readout layers
- [ ] DAB/HMGB1 readout: `<stem>_readout.npz` (predictions dir beside the data folder) as hidden layer "<animal> · <STAIN> readout" (nuclear stains "(nuclear)"), discrete steps with per-step colour and alpha, nearest interpolation, on the reference grid; skipped if its reference is not this block's reference slide (src/slideviz/ui/widget.py:_load_readouts, STEP_COLOURS)
- [ ] Necrosis map: `<stem>_necrosis.npz` (or by animal for mouse runs with one H&E) as hidden layer "<animal> · necrosis (transformer)[ scan]", see-through call colour, 0..1 contrast, nearest, placed on the H&E pyramid level off the UI thread with activity "placing N necrosis maps" (src/slideviz/ui/widget.py:_load_necrosis, placed_maps; src/slideviz/analysis/prediction.py:add_call_layer, CALL_LOOK)
- [ ] Necrosis maps are added last, over the readouts (src/slideviz/ui/widget.py:_load_block)
- [ ] Simulated necrosis (SPT): `<stem>_simulated_necrosis.npz` per H&E slide gives hidden layers "necrosis (SPT simulation)" (orange Okabe-Ito, opacity follows value, 0..250) and "CYP2E1 pattern 6 (SPT input)" (gradient steps); the lobule-position label is appended only when the file holds several; a shape mismatch or wrong reference is rejected (src/slideviz/ui/widget.py:simulated_layers, _load_simulated)
- [ ] Class maps per H&E slide, hidden, opacity 0.42, class k in colour k and 0 clear: `_steatosis_view.npz` "fat, blue macro, orange micro (transformer)"; `_necrosis_label.npz` "necrosis label (checked)"; `_not_liver.npz` "not liver (probe)" (src/slideviz/ui/widget.py:CLASS_MAPS, class_layer, _load_classes)
- [ ] Attention: `<stem>_attention.npz` per H&E slide as hidden layer "attention (transformer)", magma over log2 -2..2, clear where there is no tile, opacity 0.8 (src/slideviz/ui/widget.py:attention_layer, _load_attention)
- [ ] Lobule borders: `<stem>_lobules.npz` per DAB slide as hidden black-line layer "lobule borders (from CYP2E1)" on the H&E partner's grid; rejected when measured on another non-rigid registration (sha256 mismatch) (src/slideviz/ui/widget.py:lobule_borders, _load_lobules)
- [ ] Prediction layers load only when the predictions dir exists; a bad file shows "<file>: <Type>: <msg>" and the others continue (src/slideviz/ui/widget.py:_load_*; src/slideviz/settings.py:predictions_dir)
- [ ] Overlays on one plane blend without depth (translucent) (src/slideviz/ui/widget.py:FLAT_BLENDING)
- [ ] Pipeline outputs the viewer reads: view/ (slides, newest sidecars, non-rigid fields, predictions/ maps; each sidecar lists its maps under layers with id, sha256, writer); _readout.npz, cyp2e1_readout*.json, _necrosis.npz, necrosis records, _simulated_necrosis.npz, simulated_necrosis*.json, _steatosis_view.npz, _necrosis_label.npz, _not_liver.npz, _attention.npz, _lobules.npz, flatten/_flatten.npz, stain_reference.json (src/slideviz/run.py:view, src/slideviz/ui/widget.py)

### Serial sections
- [ ] A block groups the serial sections (stains) of one animal; all load together and are overlaid in 2D in the reference frame (src/slideviz/ui/widget.py:BLOCK_SQL, _load_block)
- [ ] The viewer has no 3D view and no annotation editing; the lab pieces label and grade in the info panel are its only annotation-like data (src/slideviz/ui/widget.py:_show_info, README.md)

### Navigation and controls
- [ ] Turn: slider -180..180 with ticks every 90, label "N°", buttons "90 counterclockwise" and "90 clockwise" (wrapping at +-180); every layer turns about the world origin while the camera centre follows so the middle spot stays (src/slideviz/ui/widget.py:_turn_to, _turn_by, turned)
- [ ] A layer added after turning inherits the turn, composed on its own affine (src/slideviz/ui/widget.py:_place_new, _place)
- [ ] Layers the widget did not load keep their place when turning; non-2D layers are left alone (src/slideviz/ui/widget.py:_turn_to, _place_new)
- [ ] Tooltips: Hide background "Make the white scan area and the staircase transparent, leaving tissue"; Even out staining "Divide out slide-wide staining gradients for display; measurements use the raw pixels" (src/slideviz/ui/widget.py:__init__)
- [ ] Per layer: visibility, opacity, contrast and blending (napari's layer controls; no custom keybindings) (src/slideviz/ui/widget.py)
- [ ] No ruler or export in the viewer; numbers come from stored records in the info panel (src/slideviz/ui/widget.py)

### Sources
src/slideviz/ui/view.py, src/slideviz/ui/widget.py, src/slideviz/io/reader.py (lines 1-60),
src/slideviz/io/crop.py (suffix), src/slideviz/analysis/prediction.py (CALL_LOOK, add_call_layer),
src/slideviz/run.py and README.md (searched), the file list of tests/.
