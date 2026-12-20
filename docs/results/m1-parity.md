# M1 results: parity with voxstrata-viewer

M1 carries the voxel (result/5) items of the viewer's checklist (`docs/parity/voxstrata-viewer.md`,
frozen in M0). Each of its items now names the tests that show it, or says what is open.

## The checklist

| Status | Items | What the checklist says |
| --- | --- | --- |
| covered | 78 | ticked, with the tests that show the item |
| partial | 49 | not ticked: the tests that show part of it, and the part open |
| open | 16 | not ticked: what is missing |
| not carried over | 6 | the docs site's example pages and the viewer's custom element sizing |
| M2 | 23 | unchanged: the FEM (result/4) items, slides, URL state and browser runs |

The map was made by reading the test names against each item. Spot checks back it up, but not
every test body was read: a "covered" item is shown by tests named for it.

### Open items

- **The session across stores.** A new store does not keep looping, speed, edges, or each
  variable's colour map, range mode and scale (lines 29, 124 and 218).
- **The legend's description.** There is no info button (i) beside a legend that opens the
  image's description (line 42). The description is in About this run.
- **Tag outlines.** Tag and wall outlines are not drawn on a slice (line 69).
- **Touch.** There is no touch test for turning, pinching, tapping to pin, or tapping a marker
  to remove it (lines 82 and 113). egui maps touch to its pointer, and pinch is wired.
- **The probe at a pin.** It does not show the perfusion at the pinned point, marked
  "at point n", while the cursor is away (line 134).
- **No tests for code that exists.** These work but nothing tests them:
  - the all-times range shown before any frame (line 47);
  - saturation (line 48);
  - log labels keeping apart on the colour bar (line 53);
  - a total's highlight on hover (line 154);
  - disabled settings that give their reason (lines 173 and 177);
  - device-pixel ratio 2 (line 179);
  - the token field's place through a retry (line 193).

## Side by side

The pictures compare the viewer (`voxstrata-viewer` at 900b44b, built from source) with Studio
(this branch). Both show bile-200um (set 10 with trees and the bile phase, 500 x 500 x 100 voxels
of 200 um, 181 times), `ged`, at 300 s, on the slice z = 10 000 um and in the 3D cutaway. Chrome
ran headless with WebGPU on the Intel UHD 770. Studio's desktop pictures come from voxstrata-batch:
its pictures are Studio's panels pixel for pixel
(`render_writes_the_picture_studio_shows`).

| | viewer | Studio in Chrome | Studio's renderer, desktop |
| --- | --- | --- | --- |
| 2D | [viewer-ged-2d-300s.png](m1-pictures/viewer-ged-2d-300s.png) | [studio-web-ged-2d-300s.png](m1-pictures/studio-web-ged-2d-300s.png) | [studio-native-ged-2d-300s.png](m1-pictures/studio-native-ged-2d-300s.png) |
| 3D | [viewer-ged-3d-300s.png](m1-pictures/viewer-ged-3d-300s.png) | [studio-web-ged-3d-300s.png](m1-pictures/studio-web-ged-3d-300s.png) | [studio-native-ged-3d-300s.png](m1-pictures/studio-native-ged-3d-300s.png) |

### Found and fixed

1. **Blank panels at every time without level 0.**
   - *What happened:* Studio drew bile-200um's slice empty at 177 of its 181 times. The 3D views
     showed the lumen's grey, the probe said "no value", and the time courses had gaps.
   - *Why:* the engine writes level 0 of a large grid at 0, 600, 1 200 and 1 800 s only. The
     M1 tests' stores wrote every level at every time, so no test could see it.
   - *The fix:* a source now names the finest level written at each time, from each level's
     `range`. Slices, cutaways, volumes and iso-surfaces draw no finer level. The probe reads
     that level and names it (`level 1`). A course reads a level held at every time.
   - *Tests:*
     - `an_image_with_level_0_at_some_times_names_the_finest_level_of_each`
     - `a_time_without_level_0_draws_from_the_finest_level_written`
     - `at_a_time_without_level_0_the_probe_reads_the_finest_level_written`
     - `a_course_over_times_without_level_0_reads_a_level_held_at_every_time`
2. **A store named other than `result.zarr`.** `?store=` took it for a server and said
   "No server". Any path ending in `.zarr` now opens as a store.
3. **What the final review found** (after the pictures above):
   - *A run followed live:* the finest level of each time was read once, at open. Every time
     written afterwards drew from the coarsest level. The store now reads its levels' ranges
     again as it grows, and a source refuses a level its time does not hold, so no NaN brick
     poses as data. Playback asks for the level each time holds, and the timeline marks such
     a time as loaded.
   - *The panel says why it is coarser:* "Level 0 is not written at this time: drawn from
     level 1." The flow reads the finest level its images hold.
   - *Fields of a few percent about a mean far from 0* (0.80 to 0.82, 37.0 to 37.5) drew in
     bands. Their half floats are now measured from the end of the extent nearer 0. The
     extent is the one the store records per time, so the default range is exact (it was the
     coarsest level at three times). A live run whose values outgrow the extent is
     normalised again.
   - *"This time"* now follows the time shown.
   - *A lost device in the web worker* comes back on a new one with the same picture, without
     a reload. The desktop window, on eframe's device, does not.
   - *Tests:*
     - `a_store_that_grows_names_the_finest_level_and_extent_of_its_new_times`
     - `a_level_a_time_does_not_hold_is_not_read_as_nan`
     - `playback_runs_through_times_without_level_0`
     - `a_time_without_level_0_says_the_level_it_is_drawn_from`
     - `the_flow_reads_the_finest_level_its_images_hold`
     - `tiny_and_huge_values_draw_as_their_float32_colours`, with the new cases
     - `a_followed_store_draws_its_new_times_as_a_store_opened_afresh`
     - `the_range_of_this_time_follows_the_time_shown`
     - `a_lost_device_in_the_worker_comes_back_with_the_same_picture`
     - web-e2e `a_lost_device_comes_back_without_a_reload`

### Differences that remain

- **The 3D view's first framing.**
  - The viewer fits the box to the panel and looks from a corner, so the box fills about 55 %
    of the panel's width and most of its height.
  - Studio fits the sphere around the box, so a flat box (100 x 100 x 20 mm) fills about 45 %.
  - **Fit view** and the wheel close the gap. A fit to the box's projected corners is left for
    M2.
- **Lumens on a slice.** Lumens (no value) show the panel's background in both: white in the
  viewer's light page, near black in Studio's dark theme.
- **The bounding box.** Studio draws the grid's bounds as a thin box in 3D (**Bounds** in the
  inspector); the viewer draws none.
- **The totals of this store.** Neither plots them, since they were written before the engine
  named them. The viewer says so in a red note over the panels. Studio says so in the Totals
  pane.
- **The colour bar and the range.** These agree: 0 to 0.5 mM over all times, viridis.
