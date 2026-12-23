# M2 results: parity with voxstrata-viewer

M2 closes [the viewer's checklist](../parity/voxstrata-viewer.md): the finite elements, the slides,
the address, the element and the runs in the browser.

## The checklist

| Status | Items |
| --- | --- |
| covered: ticked, with the tests that show the item | 172 |
| not carried over, as M1 recorded | 5 |
| partial or open | 0 |

- The five not carried over are the pages of the viewer's own site (its `?open=1`, its example
  pages, the store and slide of its page's address, a store of another origin there) and readers
  registered for addresses other than http(s).
- The sixth of M1's list, a narrow element, is covered: Studio has an element since.
- The names of every ticked item were looked up in the sources by a script: each test exists. That
  a test shows its item was judged by its name, and by its body where that left a doubt; the items
  ticked before this closing were not all read again.

### What the check found

Some items were ticked, or thought done, while the window did not do them:

- **A finite element store did not play.** Play waited for bricks of the next time, and a mesh
  has none: the time stood still. No test played a mesh. Found by the benchmark, not by the
  checklist. Now what the mesh draws next is asked for ahead
  (`a_mesh_store_plays_through_its_times`).
- **No image opened in log.** The rule existed with its tests, and nothing called it; nor did the
  legend say how a log range starts, or why a range is drawn linear. All three are done
  (`studio/tests/colour.rs`).
- **Walls past the 32nd were left out in silence.** The panel names them now.

## Side by side

The viewer (`voxstrata-viewer` at 900b44b, its build of 2026-12-18) and Studio (this branch), in
headless Chrome with WebGPU on the Intel UHD 770, windows of 1400 x 900; Studio's desktop window on
the same GPU. The same store, variable, slice and time; each at the camera it opens with.

| | viewer | Studio in Chrome | Studio, desktop |
| --- | --- | --- | --- |
| 7 lobules, 3D cutaway, 60 s | [viewer](m2-pictures/viewer-lobules-3d.webp) | [web](m2-pictures/studio-web-lobules-3d.webp) | [desktop](m2-pictures/studio-native-lobules-3d.webp) |
| 7 lobules, slice z = 75 um, 4 s | [viewer](m2-pictures/viewer-lobules-2d.webp) | [web](m2-pictures/studio-web-lobules-2d.webp) | |
| vessels, 3D cutaway, 60 s | [viewer](m2-pictures/viewer-vessels-3d.webp) | [web](m2-pictures/studio-web-vessels-3d.webp) | [desktop](m2-pictures/studio-native-vessels-3d.webp) |
| 2D lobule, run in the browser, 30 min | [viewer](m2-pictures/viewer-lobule-run.webp) | [web](m2-pictures/studio-web-lobule-run.webp) | |
| slide fixture `tissue` under a mesh | [viewer](m2-pictures/viewer-slide.webp) | [web](m2-pictures/studio-web-slide.webp) | |
| bile-200um, slice z = 10 000 um | [viewer](m2-pictures/viewer-bile-2d.webp) | [web](m2-pictures/studio-web-bile-2d.webp) | |

The bile pictures are not of one time: each app opened at its own (the viewer at 24.2 min, Studio at
30 min); M1 compared that store at one time. The log scale of Studio's picture, at the same time and
in the same theme, is [here](m2-pictures/studio-web-bile-log.webp). The lobule run gives the same figures in both: 3 512
cells, 170 fmol/um of S and 197 amol/um of P at 30 min, -1.08 pmol/um and 125 fmol/um of them from the
cells, and a portal inflow of 5 950 um2/s.

### Found and fixed

1. **Cut vessels were speckled.** The end of a vessel lies on the plane of the tissue's cut face,
   and the two showed by turns, pixel by pixel; so did the ends of two trees which cross. The ends
   are drawn just before the face, the lower tree's first
   (`the_caps_of_tubes_are_whole_on_the_cut_face_of_a_mesh`,
   `where_the_caps_of_two_trees_cross_the_lower_tree_is_in_front`).
2. **The cut face was darker than its legend.** The light of the camera shaded it: yellow read as
   olive. It is flat now, as the voxel cutaway's.
3. **Walls were not tinted** in the cutaway.

The first pictures of this comparison still showed four defects, which are fixed too; the pictures
above are of after:

4. **Two pieces of one tree which meet were speckled** at the joint, where their lumens differ. The
   ends of all pieces on a face now have exactly the face's depth, and one of them is drawn
   (`where_two_pieces_of_a_tree_meet_on_a_cut_one_cap_is_drawn`).
5. **The dark halo of the walls' outlines was broken**, in 2D at each bend and in 3D along whole
   edges: each piece of a line was drawn alone, its halo over the piece before it, and half of it
   lay behind the face. A line is now joined at its bends and lies on its face
   (`a_ring_of_segments_is_whole_and_even_at_its_bends`,
   `a_line_on_a_face_seen_at_an_angle_is_drawn_over_its_whole_width`).
6. **Pale green specks on the cut face of the vessel store** were the biliary tree: its vessels are
   84 to 187 um in radius where a pixel is about 300 um, and each pixel a vessel touched was drawn
   in full or not at all. The end of a vessel up to two pixels wide is now
   drawn by the share it covers of each pixel near it, in a window three pixels wide, and whole only
   from four pixels on. A vessel which the cut meets across is a soft dot: at (742, 345) of the
   pictures one pixel is still the brightest, by 43 of 255 over its surroundings where it was 60 to
   66, with tinted pixels beside it. One which the cut meets along is a thin pale green line, as in
   the viewer. Both are vessels of the store and stay to be seen
   (`the_cap_of_a_vessel_about_a_pixel_wide_covers_its_share`).
7. **After a lobule run the cells' totals and the portal inflow were missing.** The totals start
   with the amounts, what each substance received from the cells (less than nothing: taken up) and
   the inflow of the first, those of like size in a lane of their own, so each curve can be read; the
   run's panel says the blood's portal inflow
   (`a_runs_totals_show_amounts_and_inflow_and_keep_their_size`,
   `the_panel_runs_and_stops_a_fake_run_keeping_its_frames`).

Asking of each capability of the checklist whether both kinds of store do it found two more, fixed
as well (`studio/tests/both_kinds.rs`): a mesh's slice at its lower bound was empty, and a voxel
image kept once had a flat time course where a mesh's pressure has none.

### Different, and left so

- **The 3D view opens at another angle**: 26 degrees above the slice, where the viewer looks down
  more steeply. It is Studio's own opening view, one for voxels, meshes and geometries, low enough
  that a block's sides and its depth are seen with its cut face. It hides nothing the viewer's
  angle showed: the clip takes away all that lies above the cut face, so the face, its walls'
  outlines and the vessels on it are all in view; the face is seen more foreshortened.
- **The view opens smaller.** Studio fits the box of the data into 72 % of the panel, the viewer
  the tissue into nearly all of it, and Studio's panel shares the window with the time courses. The
  reader zooms or folds the panes away.
- **The background is dark in both themes**, a decision of Studio's design.
- **The colours of the walls** are Studio's own, and it writes a tag's name as the store has it
  (`portal_wall`).
- **After a lobule run** the viewer shows the pressure lines and arrows at once; Studio when they are
  switched on.
- **The time of a run** is in seconds in Studio's time bar, in minutes in the viewer's.
- **The totals of bile-200um**: neither plots them, the store being older than their names. The
  viewer shows an error over the picture, Studio says it in the totals' own pane.
