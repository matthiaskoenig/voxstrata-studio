# M0 spike (a): brick-pool volume rendering

Date: 2026-12-19. Code: `crates/voxstrata-render/src/volume`, `crates/voxstrata-data/src/volume`,
bench `crates/voxstrata-data/examples/volume_bench.rs`.

## What was built

- Multiscale volumes are streamed as 64^3 bricks (62^3 core plus a one-voxel apron) into an
  r16float 3D atlas. The atlas is sized by the budgets: a square base and as many layers as the
  budget leaves (1000 bricks, 500 MiB on the iGPU; 252 bricks on lavapipe).
- Each volume has a page table (slot + 1 per brick of every level) and per-brick value ranges in
  storage buffers. Slots are reused least recently used first, and never while the current frame
  uses them.
- The ray march goes brick by brick. At each brick it takes the level whose voxel is about one
  pixel, plus a LOD bias. It uses the finest resident level from there up, and a coarser stand-in
  covers only the wanted brick. Bricks whose value range is transparent are skipped whole.
- Ray-guided feedback: the rays mark the bricks they used and the next finer brick they were
  missing, one level a round. The host reads this back asynchronously and touches the used bricks
  in the LRU.
  - A missing brick is asked for only when the stand-in's range says something below it is
    visible, so empty space is never loaded at full resolution.
  - The host asks for the coarsest bricks first, up to the per-frame upload budget.
  - When the bricks a view needs outgrow the atlas (85 %), the LOD bias rises by half a level. It
    falls again when they fit with room to spare (40 %). Without this, a 1440p view thrashed
    forever: 400 frames, 25 600 bricks, never complete.
- Time-keyed residency: bricks are keyed by time. When the time changes, the page table is
  rebuilt from the bricks of the new time that are already resident. The last time's misses are
  carried over as a prediction, so playback asks for the fine bricks before the first frame of the
  new time.
- Volume scale per view: volumes are ray marched at a lower resolution (0.5 per axis) into their
  own target and drawn over the view. The host lowers the scale while the camera moves and
  restores it at rest. The LOD follows the lower resolution, so fewer bricks are needed.
- Sources (voxstrata-data):
  - `ZarrField` reads a result/5 field with zarrs. Shards of 64^3 chunks; a GPU brick is cut from
    up to 8 store chunks.
  - `Synthetic` is an analytic 1170^3 (1.6e9 voxel) field of moving blobs and tubes in empty
    space, evaluated per brick on the CPU.

## Measurements

Headless (`Gpu::headless`, offscreen target, `device.poll(Wait)` after each frame, so frame time
includes the GPU). The workstation has no discrete GPU, so the dGPU and the Chrome numbers are
still open. The camera orbits at 2.2 x the bounding radius. First picture is counted from an empty
atlas.

| Data | Adapter | View | First picture | Full picture | Orbit, scale 1 | Orbit, scale 0.5 | Play, scale 0.5 |
|---|---|---|---|---|---|---|---|
| bile-200um ged (25e6 voxels, 4 levels) | Intel UHD 770 (ADL-S GT1) | 2560x1440 | 223 ms | 957 ms, 200 bricks | 58 ms (17 fps) | 18.5 ms (54 fps) | 15.5 ms (64 fps)* |
| bile-100um ged t=60 (200e6, 5 levels) | Intel UHD 770 | 2560x1440 | 202 ms | 2.99 s, 721 bricks | 88 ms (11 fps) | 16.2 ms (62 fps) | 14.8 ms (68 fps)* |
| synthetic 1170^3 (1.6e9, 6 levels) | Intel UHD 770 | 2560x1440 | 377 ms | 7.6 s, 889 bricks** | 94.5 ms (11 fps) | 19.4 ms (51 fps) | 28.0 ms (36 fps) |
| synthetic 1170^3 | Intel UHD 770 | 1280x720 | 513 ms | 1.7 s, 278 bricks | 18.5 ms (54 fps) | - | - |
| bile-200um ged | llvmpipe (lavapipe) | 1280x720 | 179 ms | 818 ms, 166 bricks | 63 ms (16 fps) | 26.8 ms (37 fps) | 17.7 ms (56 fps)* |

\* The local reference copies hold data only at times 0, 60, 120 and 180. The other times are fill
values, so the play column of the stores measures mostly empty times. Play numbers for real time
courses need a complete store.
\*\* 4.4 s of the 7.6 s is the CPU evaluating the analytic field, and the 32 MiB/frame upload
budget (64 bricks) paces the rest.

Against the design's targets for an iGPU (first picture < 1 s, 30 fps interaction at 1440p,
full-resolution refine after a pause < 4 s):

- First picture: met everywhere (0.18-0.51 s).
- Interaction at 1440p: met with volume scale 0.5 (51-62 fps). Not met at full scale (11-17 fps),
  which is what full scale is for: the still picture after a pause.
- Refine after a pause: met for the stores (0.96 s and 2.99 s), not for the synthetic field
  (7.6 s, bound by CPU generation, not by the renderer).

## Findings for M1

1. Volume scale during interaction is necessary on an iGPU and must be part of the view contract
   from the start (done: `View::volume_scale`). An adaptive controller that picks the scale from
   the measured frame time belongs in the host.
2. Full-scale ray marching costs about 1.5 ns per pixel-sample on the UHD 770. Next steps, in
   order of expected gain:
   - a step of one voxel at rest instead of half;
   - occupancy (min/max) per 8^3 block inside a brick, for finer empty-space skipping;
   - GPU timestamps per pass (the adapter has TIMESTAMP_QUERY) instead of wall time.
3. Value ranges of a mean pyramid underestimate the fine maximum. The transparency test on coarse
   stand-ins is therefore not conservative. Stores should carry per-chunk min/max (max pyramid)
   as metadata, which needs a result/6 contract change in voxstrata.
4. Fetching runs between frames in the bench. The app must fetch on worker threads with a
   latest-wins queue, so a slow store never stalls a frame (the ParaViz idea in the design).
5. r16float holds values up to 65504 with 11 bits of mantissa. Fields with larger ranges need
   normalisation at upload (offset/scale per volume) or an r32float atlas; to decide in M1.
6. Lines are drawn over volumes without depth compositing; M1 needs the volume pass to write a
   depth of first opacity, or lines composited into the march.

## Headless

Every number above was measured headless: no window, no surface, an offscreen target read back
or waited on. CI runs the same code on lavapipe. Nothing in the renderer or the sources needs a
display, so the `voxstrata-batch` binary (design, Deployment modes) builds on it as it is.
