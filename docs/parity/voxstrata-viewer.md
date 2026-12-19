# Parity checklist: voxstrata-viewer

Frozen in M0 (2026-12-20) from voxstrata-viewer's `docs/` pages and its end-to-end tests
(`e2e/*.spec.ts`). Studio retires the viewer at the end of M2 when every item passes, checked
against pictures of the viewer on the same data.

Which milestone carries a section: **M1** the voxel (result/5) items of Opening data,
Variables and panels, Colour, Slices, 3D view, Probe, Time playback, Vessels and flow, Totals,
Panel settings, Keyboard and mouse, and Live updates; **M2** the FEM (result/4) items, Slides
underlay, URL state and the custom element, and Browser runs. An item that names neither kind
of store applies to both.

### Opening data
- [ ] `?result=<url>` opens a result/4 or result/5 store at its first time on its first variable, without the example's view (docs/index.md, URL parameters)
- [ ] A store of any other root zarr.json version is refused naming the version; a store written by slidesim is refused with "written by slidesim: rerun it with voxstrata" (docs/index.md, URL parameters)
- [ ] Without a store the form opens one by URL, or from a local folder via **Open folder** in Chrome/Edge (docs/index.md; e2e/shell.spec.ts, a_store_opens_from_a_local_folder)
- [ ] `?open=1` opens the URL and folder picker on an example page; `?result=` takes precedence (docs/index.md)
- [ ] A store opened from the form goes into the URL so a reload shows it again (docs/index.md; e2e/site.spec.ts, site_page_opens_a_store_of_its_form_as_a_reload_shows_it)
- [ ] A missing store says so; an unreachable store names CORS; a failed open shows the reason beside a field for another URL (docs/index.md; e2e/shell.spec.ts, a_missing_store_says_so, an_unreachable_store_names_cors)
- [ ] A browser without WebGPU gets a message naming Chrome, Edge, Safari 26+ and Firefox (Windows/macOS), no fallback renderer (docs/index.md, Browser support; e2e/shell.spec.ts, without_webgpu_the_browsers_are_named)
- [ ] A store on S3/R2-style object storage opens and draws, with explicit Range reads, no Authorization header, and a suffix-range fallback that reads Content-Range (docs/index.md; e2e/object-storage.spec.ts)
- [ ] Stores need byte-range (206) servers including suffix ranges; cross-origin needs CORS with Range (docs/index.md, Open a voxel result)
- [ ] A store still being written opens, its time bar ends at the last written time, it refreshes every few seconds or at once with **Refresh**, and a view at the last time follows new times (docs/index.md, What it shows; e2e/shell.spec.ts, partial_store_slider_ends_at_written)
- [ ] A failed refresh shows over the canvas (e2e/shell.spec.ts, a_failed_refresh_shows_over_the_canvas)
- [ ] A store with an image written at one time only offers every time; a panel whose image is not written at the time shown says "Not written at this time." (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] The overview, 3D, vessel and voxel example pages open in their own view (2D, 3D, 3D, one viewer) (e2e/site.spec.ts)
- [ ] The site page opens the store and slide of its URL and takes the documentation's palette (e2e/site.spec.ts)
- [ ] The voxel page opens a store of another origin (e2e/site.spec.ts)
- [ ] A new store keeps the session's looping, edges, and each variable's colormap, range mode and scale (docs/index.md, The session; e2e/shell.spec.ts, the_session_keeps_its_choices_for_another_store)
- [ ] A store of a `voxstrata serve` URL scheme other than http(s) opens via registered readers (docs/index.md, A server's stores and runs)

### Variables and panels
- [ ] Variables show as chips; a chip's list switches its panel in place, its button removes it (the last has none), **Add** adds a panel (docs/index.md, What it shows; e2e/shell.spec.ts, variables_are_added_removed_and_in_the_url)
- [ ] Adding the last variable focuses its chip; variables can be changed by keyboard (e2e/shell.spec.ts, adding_the_last_variable_focuses_its_chip, variables_by_keyboard)
- [ ] Variable kinds: fields (P1), cell values (flat), Perfusion pressure, Properties, voxel images, grouped as chips (docs/index.md; e2e/shell-voxel.spec.ts, the_variables_of_a_voxel_store_are_chips_grouped_as_for_fem)
- [ ] `?vars=` selects variables by name with prefixes `cells:`, `flow:`, `property:`; unknown names dropped, fallback to the first variable (docs/index.md, URL parameters)
- [ ] Panel layout: 1 fills, 2 side by side (stacked under 700 px), 3-4 a 2x2 grid, more ceil(sqrt(n)) columns; each names its variable (docs/index.md; e2e/shell.spec.ts, layout_by_the_number_of_variables)
- [ ] Panels share one camera, time, probe, pinned points, slide, lines and opacity (docs/index.md; e2e/shell-voxel.spec.ts, panels_share_the_time)
- [ ] The layout holds from 390 px up in light and dark, with no horizontal scroll (docs/index.md; e2e/shell.spec.ts, layout_at_390_px, layout_at_1280_px; e2e/shell3d.spec.ts)
- [ ] Four panels at 1400x900 keep legends within the side panel; a long total name shows whole in the legend (e2e/shell-voxel.spec.ts)
- [ ] A narrow element sizes its canvas by its own width (e2e/shell.spec.ts, a_narrow_element_sizes_its_canvas_by_its_own_width)
- [ ] A legend's info button (i) opens the image description and follows its name also where it wraps (docs/index.md; e2e/shell-voxel.spec.ts)

### Colour, range and log
- [ ] Per-panel colormaps: viridis (default), cividis, magma, diverging, grey (docs/index.md, What it shows)
- [ ] Range modes: auto all times (default), auto this time, fixed (entering a value fixes it); a steady property offers Auto and Fixed only (docs/index.md; e2e/shell.spec.ts, range_modes; e2e/shell-voxel.spec.ts, a_steady_voxel_property_offers_auto_and_fixed)
- [ ] The all-times range is shown at once from the store's recorded extents, with no frame loaded (docs/index.md; e2e/shell.spec.ts, the_range_over_all_times_is_shown_at_once)
- [ ] A range narrower than the data saturates (e2e/render.spec.ts, a_range_narrower_than_the_data_saturates_where_the_field_does)
- [ ] The **Tissue** opacity slider sets the opacity of the mesh colours, also over a slide (docs/index.md)
- [ ] The **log** switch colours by ln(v/lo)/ln(hi/lo), evenly per decade; ticks at decades; the note says `log` (docs/index.md; e2e/shell.spec.ts, the_log_switch_colours_decades_evenly)
- [ ] Log on a range from 0 starts above 0 by rule (least value above 0 for this time; 6 decades below high for all-times/fixed) and the note names the rule (docs/index.md; e2e/shell.spec.ts, log_on_a_range_from_0_starts_by_the_rule_of_its_mode)
- [ ] A log range never spans more than 30 decades; a nearly flat range (<1.001) stays linear with the note "linear: the range is too narrow for log" (docs/index.md; e2e/shell.spec.ts, a_nearly_flat_range_in_log_is_coloured_as_in_linear)
- [ ] Log labels on the bar keep apart (e2e/shell.spec.ts, the_labels_of_a_log_scale_keep_apart)
- [ ] A voxel image opens in log when its sample spans more than 3 decades; the log state is the same whichever time the session opened at (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] Log ticked on a range from 0 starts at the bulk's low end for a voxel store (e2e/shell-voxel.spec.ts, log_ticked_on_a_range_from_0_starts_at_the_bulk_s_low)
- [ ] Each voxel variable has a colour bar with the FEM range modes (e2e/shell-voxel.spec.ts)
- [ ] A voxel store opens at the time where its first variable shows the most; a field whose least voxel is far below its bulk opens on a linear range (docs/index.md; e2e/shell-voxel.spec.ts, a_fresh_view_opens_where_its_first_image_shows_the_most)

### Slices (2D view)
- [ ] A 2D result draws nodal fields (P1) and cell values (flat) (e2e/render.spec.ts, renders_a_nodal_field, renders_cell_values_flat)
- [ ] A 3D result opens on its slice across z at mid-height (docs/index.md, 3D results; e2e/shell3d.spec.ts, opens_on_z_at_mid_height)
- [ ] The slice bar chooses the axis x/y/z (each axis keeps its position), with a slider and an exact position field in um to 0.1 um (docs/index.md; e2e/shell3d.spec.ts, axes_and_slider_change_the_picture)
- [ ] Slider keys: arrow = 1% of the extent, Shift+arrow = 0.1 um, PageUp/PageDown = 10%, Home/End = bounds (docs/index.md, 3D results)
- [ ] A slice position beyond the mesh is clamped to the bound (docs/index.md; e2e/shell3d.spec.ts, slice_position_is_clamped)
- [ ] Across z: x right, y down; across x or y, z points up (docs/index.md; e2e/shell-voxel.spec.ts, a_z_slice_is_drawn_as_the_fem_picture_with_y_down)
- [ ] A plane that cuts nothing shows no picture and says so (docs/index.md; e2e/shell3d.spec.ts, a_plane_which_cuts_nothing_says_so)
- [ ] Two panels share the slice; a 2D result has no slice controls (e2e/shell3d.spec.ts)
- [ ] Edges of the cut draw once, fade where small, and a thin cut's sides draw as one line (docs/index.md; e2e/render.spec.ts)
- [ ] Tag/wall outlines draw on a slice; tags of cells (tissue) have no outline (docs/index.md; e2e/render.spec.ts, edges_and_tags_draw)
- [ ] The GPU slice equals the CPU reference slice (e2e/gpu-slice.spec.ts)
- [ ] A slice recovers from device loss, and a failing slice says so (e2e/render.spec.ts)
- [ ] A voxel store opens on its slice at mid-height; a voxel slice at level 0 equals the stored values; NaN draws as background (docs/index.md; e2e/shell-voxel.spec.ts, e2e/voxel-slice.spec.ts)
- [ ] A voxel store flat along z is a 2D result; one flat along x says why its volume draws nothing (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] Voxel edges draw at the level drawn, hidden below 4 px, toggled by the Edges switch (docs/index.md; e2e/voxel-slice.spec.ts, e2e/shell-voxel.spec.ts)
- [ ] A panel drawn from a coarser level says so in the notes ("Drawn from level 0 where the budget holds it...") (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] `?budget=` sets the atlas MiB (default 256); a non-number is noted and the default used; a new budget rebuilds the atlas (docs/index.md; e2e/shell-voxel.spec.ts)

### 3D view, isosurfaces, volume
- [ ] The 2D/3D switch shows for 3D results only; `?view=3d|2d` per panel (docs/index.md; e2e/shell3d.spec.ts)
- [ ] Modes: cutaway (default), iso, volume; an unknown mode falls back to cutaway with a note (docs/index.md; e2e/shell3d.spec.ts)
- [ ] Camera: drag turns, right drag or Shift+drag pans, wheel/pinch zooms, double click/tap resets, **Fit view** resets (docs/index.md, The 3D view; e2e/shell3d.spec.ts)
- [ ] By touch: one finger turns, two pinch and pan, tap pins, double tap resets (e2e/shell3d.spec.ts)
- [ ] Turning one panel turns all 3D panels (e2e/shell3d.spec.ts)
- [ ] Clip by the slice plane on/off, flip keeps the other side (`?clip=`, `?side=`); moving the slice moves the clip (docs/index.md; e2e/render3d.spec.ts)
- [ ] The cut face equals the 2D slice values (docs/index.md; e2e/render3d.spec.ts)
- [ ] Boundary colours lit by a headlight; missing values on the surface drawn as missing (e2e/render3d.spec.ts)
- [ ] Edges fade with size; wall checkboxes tint wall faces and outline the cut; tags past the 32nd are told (e2e/render3d.spec.ts)
- [ ] Iso mode: three levels per panel, defaults at 25/50/75% of the colour range, editable in the variable's units, following the range until edited (docs/index.md; e2e/shell3d.spec.ts)
- [ ] An edited level stays in units; reopening iso keeps the entered levels or those of a link; another store forgets them (e2e/shell3d.spec.ts)
- [ ] Each panel has its own levels; `?iso=a,b,c;...` with `off` entries; bad values shown as default with a note (docs/index.md; e2e/shell3d.spec.ts)
- [ ] Iso surfaces take the colormap colour of their level, also in log scale (e2e/render3d.spec.ts)
- [ ] The boundary is see-through by the Opacity slider over iso-surfaces (e2e/shell3d.spec.ts)
- [ ] A level outside the field draws nothing and says why; a uniform field says so (e2e/shell3d.spec.ts)
- [ ] Iso of cell values averages to vertices and the legend says so (e2e/shell3d.spec.ts)
- [ ] An iso surface over the device limit (about 2.8 million triangles) is told incomplete (docs/index.md; e2e/render3d.spec.ts)
- [ ] A voxel iso-surface of a linear field is its plane, and no surface crosses voxels without tissue (e2e/voxel-iso.spec.ts)
- [ ] Volume mode: a see-through cloud coloured by the colormap, the opacity slider scales it, low values clear, missing values clear, the clip cuts it (docs/index.md; e2e/shell3d.spec.ts)
- [ ] A turn or clip drag draws coarse frames, then the picture at rest (e2e/shell3d.spec.ts)
- [ ] The voxel volume composites to analytic opacity, MIP shows the largest value on each ray, NaN is transparent (e2e/voxel-volume.spec.ts)
- [ ] A grid the GPU refuses draws no cloud and says why (e2e/render3d.spec.ts)
- [ ] The voxel cutaway shows the faces the clip keeps; lumens show neutral grey on either theme; the cut follows the side flip (docs/index.md, Voxel results; e2e/shell-voxel.spec.ts)
- [ ] The slice bar moves the cut of a volume (e2e/shell-voxel.spec.ts)
- [ ] `?cam=tx,ty,tz,yaw,pitch,distance` restores the camera; another store drops it unless given with it (docs/index.md; e2e/shell3d.spec.ts)

### Probe and pinned points
- [ ] The probe shows the value of each panel's variable under the cursor; the other panels mark the point (docs/index.md; e2e/shell.spec.ts, probe_reads_the_data, probe_follows_the_view)
- [ ] The slice probe shows x, y, z of the plane point; the 3D probe reads the picked surface, cut face or cloud point; iso mode asks "Point at a surface" (docs/index.md; e2e/shell3d.spec.ts)
- [ ] The voxel probe reads the stored value at the finest level and names it (`level 0`), says "no value" in lumens and "Off the grid" outside (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] The probe follows the view under a resting pointer; a tap reads it on touch (e2e/shell-voxel.spec.ts)
- [ ] A click pins a point (at most 8; the 9th click says so); numbered, coloured, marked in every panel; numbers kept across stores (docs/index.md; e2e/shell.spec.ts)
- [ ] Pinned points' time courses plot per variable lane, one line per point, growing as times arrive (docs/index.md; e2e/shell.spec.ts)
- [ ] The point legend lists points with coordinates; hover/focus highlights marker and line; remove by marker click, remove button (focus moves on) or **Clear**; keyboard operable (docs/index.md; e2e/shell.spec.ts)
- [ ] Touch: a tap on a marker highlights it, a second removes it (e2e/shell.spec.ts)
- [ ] A click off the mesh pins nothing and says so (docs/index.md)
- [ ] `?pins=x,y;x,y` (x,y,z in 3D) restores points; other-dimension, off-mesh and beyond-8 points are dropped with messages (docs/index.md; e2e/shell.spec.ts)
- [ ] A point off the slice is drawn hollow; a point in the clipped part is faded (e2e/shell-voxel.spec.ts; e2e/shell3d.spec.ts)
- [ ] A voxel pin off the grid is refused "The pinned point is off the grid"; a click in iso between surfaces asks "Click a surface to pin a point." (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] Voxel pin courses load progressively, name their level ("Values from level 1"), say "Loading n of m times", show gaps as no value (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] The time course keeps its size and lanes while loading (e2e/shell.spec.ts)

### Time playback
- [ ] Slider (arrows, Home, End), Play/Pause, loop (on by default), speed 0.5/1/2/5/10 per s (default 2), time shown with unit (docs/index.md; e2e/shell.spec.ts)
- [ ] With loop off, Play at the end shows the first time at once (docs/index.md)
- [ ] Loop and speed persist for the next store (docs/index.md)
- [ ] Scrubbing draws the last requested time (e2e/shell.spec.ts, scrub_draws_the_last_requested)
- [ ] A store too slow for the speed slows playback and says so in a note over the panels (docs/index.md; e2e/shell.spec.ts)
- [ ] Playback holds while the slider is dragged and while the page is hidden (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] `?time=` picks the nearest output time (the earlier of two as near), clamps outside, and updates on move/pause (docs/index.md; e2e/shell.spec.ts)
- [ ] `?autoplay=1` starts looping playback once two times exist, but not with reduced motion (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] A voxel store's playback steps once the next bricks have arrived and stays bounded in memory over many times (e2e/shell-voxel.spec.ts)

### Vessels and flow
- [ ] Results with a perfusion offer Pressure (Perfusion group, steady, no time course); the probe shows pressure, speed and velocity components (docs/index.md; e2e/flow.spec.ts)
- [ ] The probe shows perfusion at the pinned point when the cursor is away, marked "at point n" (docs/index.md; e2e/flow.spec.ts)
- [ ] A store without perfusion has no pressure/flow controls; `plines=1` changes nothing (docs/index.md; e2e/contours.spec.ts)
- [ ] **Pressure lines** draw about ten round-level contours, exact for P1; the legend says "Pressure lines every N Pa"; none inside constant regions (docs/index.md; e2e/contours.spec.ts)
- [ ] **Flow arrows** on a 10 um grid, thinned by powers of two when zoomed out (24 CSS px min), log length, coloured by speed, none at zero velocity or at the border (docs/index.md; e2e/arrows.spec.ts)
- [ ] **Arrows** opacity 0 draws none; `?aop=` 0-1 (docs/index.md; e2e/arrows.spec.ts)
- [ ] On a slice an arrow is the in-plane projection coloured by the whole speed (docs/index.md; e2e/arrows.spec.ts)
- [ ] Lines and arrows draw in 2D, on the 3D surface and cut; `plines`/`arrows` are per panel in the URL (docs/index.md; e2e/contours.spec.ts)
- [ ] Voxel pressure lines and flow lines/arrows draw from the store; a store without velocities turns flow off with a note (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] Voxel **Vectors** overlay: Off, Fluid velocity, or `<substance> flux`; 2D arrows, 3D lines from the slice; log-magnitude colour; zero velocity shows a message; vectors replace the Lines bar flow (docs/index.md; e2e/voxel-flow.spec.ts; e2e/shell-voxel.spec.ts)
- [ ] Vessel trees group: a checkbox per tree with swatch, opacity slider, whole-trees option (docs/index.md; e2e/vessels-shell.spec.ts)
- [ ] A result without vessel trees has no controls and no vessel in the probe (e2e/vessels-shell.spec.ts)
- [ ] Trees shown, opacity and whole-trees persist in the address and after reload; unknown values are said (`?trees=`, `?vop=`, `?wtrees=`) (docs/index.md; e2e/vessels-shell.spec.ts)
- [ ] Tubes are drawn at their radius, coloured by tree or lumen concentration, clipped by the box and the clip plane, with caps on the cut face (docs/index.md; e2e/vessels.spec.ts)
- [ ] Tubes are hidden by opaque tissue and see-through when tissue is see-through; trees past 32 are not drawn and said (e2e/vessels.spec.ts)
- [ ] A pick of a tube reads its tree and radius (e2e/vessels.spec.ts; e2e/vessels-shell.spec.ts)
- [ ] Voxel vessel style `tubes`/`lines`/`off` and colour `lumen`/`tree`; trees filter and fade tubes (docs/index.md; e2e/shell-voxel.spec.ts)

### Totals plots and run information
- [ ] **Totals over time**: a lane per unit, the time shown marked, a legend with the values at that time (docs/index.md; e2e/info.spec.ts)
- [ ] Starts with field amounts; **Choose** lists groups (Amounts, Flows through each boundary tag, Uptake into the cells, Balance), at most 8, each with letter and colour (docs/index.md)
- [ ] Hover/focus of a total entry highlights its line; a line says what the total is (docs/index.md)
- [ ] Totals grow with a growing run (e2e/info.spec.ts)
- [ ] Voxel totals use the engine's long names, a Regions group, finer times than outputs; old stores without long_name show a "run it again" note (docs/index.md; e2e/shell-voxel.spec.ts)
- [ ] A failed totals/run read is told until a read succeeds (docs/index.md; e2e/info.spec.ts)
- [ ] **Properties** group: steady, per vertex or per cell, with units and description; `?vars=mesh.volume`; leaves the field picture unchanged (docs/index.md; e2e/info.spec.ts)
- [ ] **About this run** lists study, scene, builds, threads, solver settings, timings and the study/scene JSON; a store without run info has no panel (docs/index.md; e2e/info.spec.ts)
- [ ] The voxel About record shows MRI inputs and r1 with sources; old stores say "not recorded"; a damaged section says so while others show; opens/closes from the keyboard (e2e/shell-voxel.spec.ts)

### Slides underlay
- [ ] `?slide=<url>` draws an OME-Zarr 0.4 (Zarr v2, bioformats2raw) or 0.5 (v3) slide under the mesh, aligned to it (docs/index.md, Slides; e2e/slide.spec.ts)
- [ ] A slide of another pixel size or name, or under a result without `slide`, is refused with a message naming both (docs/index.md; e2e/slide.spec.ts)
- [ ] A registered sibling slide is accepted and labelled "registered, median n um", with full detail in its title and About (docs/index.md; e2e/slide.spec.ts)
- [ ] The toolbar names the slide and has show/hide, brightness, contrast and opacity; the mesh is at 60% opacity over a slide at first (docs/index.md; e2e/slide.spec.ts)
- [ ] Only visible tiles load, with no seams between tiles; failed tiles retry; a lost device redraws the slide (e2e/slide.spec.ts)

### Panel settings
- [ ] A settings button (top right of each panel) opens that panel's own controls; a one-panel viewer has none (docs/index.md, The settings of a panel; e2e/panel-settings.spec.ts)
- [ ] Panels can have different views/modes; a link restores them (`?view=3d;2d`) (e2e/panel-settings.spec.ts)
- [ ] The toolbar shows a mixed state where panels differ; **Apply to all panels** copies a panel's settings (e2e/panel-settings.spec.ts)
- [ ] Settings a panel cannot draw are disabled with the reason in their title (docs/index.md; e2e/panel-settings.spec.ts)
- [ ] The settings popover closes on Escape and on a click outside, and covers the button of the panel under it (e2e/panel-settings.spec.ts)
- [ ] Each panel outlines its own tags; tag filters list the store's tags; a store without tags filters by vessel trees (e2e/panel-settings.spec.ts; e2e/shell-voxel.spec.ts)
- [ ] Edges, tags, flines, vstyle, vcolour are per-panel URL values with the `;` grammar; unknown values noted and shown as default (docs/index.md)
- [ ] The edges and pressure-lines boxes say why a volume or iso view draws none (e2e/shell-voxel.spec.ts)
- [ ] Panels share one WebGPU device; device loss recovers with the same picture (docs/index.md; e2e/render.spec.ts)
- [ ] Rendering is right at device-pixel ratio 1 and 2 (e2e/render.spec.ts; e2e/slide.spec.ts)

### URL state and sharing
- [ ] `?theme=light|dark` sets the scheme, otherwise the docs toggle or the system (docs/index.md; e2e/shell.spec.ts)
- [ ] The view restores from the URL alone (vars, pins, slice, view, mode, cam, time) (e2e/shell-voxel.spec.ts)
- [ ] URL values the viewer does not know are said and rewritten (e2e/shell3d.spec.ts)
- [ ] A moved clip keeps the view in the address and on resize (e2e/shell3d.spec.ts)
- [ ] The `<voxstrata-viewer>` custom element takes the same attributes and fires events (`open`, `vars`, `pins`, `slice`, `time`, `view`, ...) with the value in `detail[0]`, in an open shadow root following the page's `color-scheme` (docs/index.md, The custom element)

### Live updates from voxstrata serve
- [ ] A server root lists its stores with kind, times written and state (running, done, failed, stopped) (docs/index.md; e2e/serve.spec.ts)
- [ ] The list updates from server events without reload and reconnects after a drop (docs/index.md)
- [ ] A store's name opens it and the viewer draws each time soon after it is written; Back returns to the list (docs/index.md; e2e/serve.spec.ts)
- [ ] A server needing a token asks once, naming the server; the `#token=` fragment opens the store and leaves the address bar; the token is per tab (docs/index.md; e2e/serve.spec.ts, e2e/token.spec.ts)
- [ ] The token field keeps its place through a retry and a refusal; cancel leaves a neutral note (e2e/token.spec.ts)
- [ ] An address that is no server is said once, with the form for opening a store by URL (docs/index.md; e2e/serve.spec.ts)
- [ ] **New run** dialog (Study, Output, Engine, Voxel edge um, Threads); Enter starts, Escape closes; server refusals (400, 409, token/origin) show under the form (docs/index.md)
- [ ] A started run streams into the viewer; **Stop** stops it and the viewer says the run was stopped (docs/index.md; e2e/serve.spec.ts)

### Browser runs
- [ ] Lobule demo: Run meshes and simulates in the browser, Stop ends it and keeps the computed times; the time bar fills and follows the newest frame until scrubbed back (docs/showcase/lobule-demo.md; e2e/live.spec.ts)
- [ ] Scenes 2D, 3D 75 um, 3D 150 um (`?scene=slab3d`, `?scene=slab3d150`); the 3D slab opens in the 3D view with its first frame (docs/showcase/lobule-demo.md; e2e/live.spec.ts)
- [ ] Parameters: radius, rings 0-4, jitter and seed, vein radii, mesh sizes, simulated time, cores (docs/showcase/lobule-demo.md)
- [ ] The totals panel shows amounts in mol with SI prefixes and inflow, and keeps its size before the first frame (docs/showcase/lobule-demo.md; e2e/info-live.spec.ts)
- [ ] Pinned points grow as frames arrive (e2e/live.spec.ts)
- [ ] Errors of voxstrata show with their message, then a new run works (e2e/live.spec.ts)
- [ ] Without cross-origin isolation the page runs on one core and says why; `?workers=N`, `?coi=0`; it settles when the service worker fails or the pool does not start (docs/showcase/lobule-demo.md; e2e/live.spec.ts)
- [ ] The live page holds at 390 px and 1280 px with nothing moving as frames come (e2e/live.spec.ts)
- [ ] A run stopped while loading cancels; one stopped between worker messages keeps the frames of its store (e2e/live.spec.ts; e2e/hcc-live.spec.ts)
- [ ] HCC demo: model (exclusive/continuous), grid 10-60, tumour axes, rotation, dose slider 0-40 nM (accessible), flow, pressure, duration, seed, event interval, initialization, CPU threads, memory limits (docs/showcase/hcc-demo.md; e2e/hcc-live.spec.ts)
- [ ] An HCC run draws in 3D, offers Vectors, shows run information and runtime data (threads, memory); a zero-dose control can start after a stop (docs/showcase/hcc-demo.md; e2e/hcc-live.spec.ts)
- [ ] HCC at 50 um renders a 60 cubed grid; exclusive HCC has categorical states and a rounded ellipsoid initial tumour with a resistant core (e2e/hcc-live.spec.ts)
- [ ] An HCC run downloads a ZIP with state images, exact uint32 lineage arrays, per-output event logs, inputs/resources.json and inputs/runtime.json; exclusive HCC lineage export is exact (docs/showcase/hcc-demo.md; e2e/hcc-live.spec.ts)

### Keyboard and mouse
- [ ] On the focused canvas (Tab, focus ring) arrows pan by a tenth of the smaller side, +/- zoom about the centre, Home or 0 fits (docs/index.md; e2e/shell.spec.ts; e2e/shell-voxel.spec.ts)
- [ ] Mouse: drag pans, wheel zooms, click pins, double click fits (docs/index.md; e2e/shell.spec.ts)
- [ ] Keys of the 3D canvas reset the view (e2e/shell3d.spec.ts)
- [ ] Time slider keys: arrows, Home, End (docs/index.md)
- [ ] Settings persist as above (colormap, range mode, scale, loop, speed, edges); a panel's settings reset when its variable is added again (docs/index.md, The settings of a panel)

### Sources
docs/index.md (all sections, some 3D and voxel parts skimmed), docs/serve.md, docs/development.md
(Live mode), docs/showcase/lobule-demo.md, docs/showcase/hcc-demo.md, and the test names of every
e2e/*.spec.ts (arrows, contours, flow2d, flow, gpu-slice, hcc-live, info-live, info, iso, live,
object-storage, panel-settings, render, render3d, serve, shell3d, shell, shell-voxel, site, slide,
token, vessels-shell, vessels, volume, voxel-atlas, voxel-flow, voxel-iso, voxel-slice,
voxel-volume). Not read: docs/superpowers/ and docs/results/ (plans and benchmarks).
