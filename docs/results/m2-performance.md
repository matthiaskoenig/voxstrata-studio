# M2 results: performance

All runs are of 2026-12-23, on the code of fa5389a, on one machine: Intel Core with the integrated
**Intel UHD 770** (ADL-S GT1, the 30 fps target), 20 threads, 62 GiB of memory, Linux 7.0, stores on
the local SSD. There is no discrete GPU in it, so the 60 fps target of one is not measured. The output
of every run, with its command, is in [`m2-performance-raw.txt`](m2-performance-raw.txt). Chrome's
memory and the probe were measured on 1b8d6a8, before the last change of the vessels' caps and of the
totals, which touches neither; of the comparison with an earlier build only rates and medians were kept.

| Store | What it is |
| --- | --- |
| `lobules7-h150-308f3c9` | FEM (result/4): 7 lobules, 88 618 vertices, 451 779 tetrahedra, 12 times; `tracer` |
| `example-vessels-ged-308f3c9` | FEM (result/4): a block with four vessel trees, 103 132 vertices, 553 482 tetrahedra, 7 times; `ged` |
| bile-200um | voxels (result/5): 500 x 500 x 100, 4 levels, 181 times; `ged`, for comparison with M1 |
| `cube-quad-100000` (8db7f98) | geometry/1: vascular trees of 100 000 terminals |

## The desktop window

**How.** So as to open no windows on a desktop in use (and a window on a locked one gets no frames),
the window ran in a compositor of its own on the same GPU, with no screen:
`gnome-shell --headless --virtual-monitor 2560x1440@60` (46.0). It gave the window 2486 x 1376
pixels, 93 % of 1440p. Its frames are not held to the display's 60 Hz, so a rate above 60 says how
much room there is, not what a screen shows. The release build, and for each store:

```sh
voxstrata-studio "?store=<store>&p1.view=3d&p1.mode=<cutaway|volume>" --size 2560x1440 --bench 15
```

It turns the 3D view all the time while it plays at 2 times a second.

| Store, mode | First picture | fps | Frame p50 / p90 / p99 / max, ms | Playback | Peak memory |
| --- | --- | --- | --- | --- | --- |
| lobules7, cutaway | 0.50 s | 85 | 9.4 / 19.7 / 21.2 / 86 | 2.00 / s | 247 MiB |
| lobules7, volume | 0.54 s | 82 | 9.9 / 19.6 / 47.4 / 82 | 1.99 / s | 301 MiB |
| vessels-ged, cutaway | 0.54 s | 81 | 10.3 / 19.8 / 21.1 / 73 | 2.00 / s | 266 MiB |
| vessels-ged, volume | 0.68 s | 72 | 11.5 / 19.9 / 21.2 / 72 | 2.00 / s | 324 MiB |
| bile-200um, cutaway | 0.58 s | 55 | 17.0 / 20.6 / 53.3 / 77 | 2.00 / s | 333 MiB |
| bile-200um, volume | 0.55 s | 40 | 24.1 / 28.5 / 46.1 / 88 | 2.00 / s | 316 MiB |

The first picture is counted from the process's start; the files were most likely in the system's cache. The
memory is the process's own (VmHWM), which on an integrated GPU may leave out part of what the
driver holds. One frame of each run took 70 to 90 ms; which one was not looked into.

Until this measurement a finite element store did not play at all: the first runs of the
benchmark reported 0 steps a second. That is fixed (m2-parity.md), and the table is of the fixed
build. The whole caps of the vessels (m2-parity.md) cost bile-200um about 2 to 3 ms a frame: the
build before them drew it at 59 and 46 fps, measured beside the one after it.

## In Chrome

**How.** Headless Chrome with WebGPU on Vulkan, a window of 2560 x 1440 at a device-pixel ratio of
1, the page and the stores from one local server. The script is [`m2-perf.js`](m2-perf.js): it waits
for the first settled picture, plays at 2 times a second and drags the view for 15 s.

| Store, mode | First picture | Render worker | Its longest gap | Page: p50 / p90 / max, ms | Playback |
| --- | --- | --- | --- | --- | --- |
| lobules7, cutaway | 1.56 s | 60.6 fps | 17.9 ms | 16.6 / 18.6 / 27.3 | 1.93 / s |
| lobules7, volume | 1.59 s | 60.5 fps | 49.6 ms | 16.6 / 18.6 / 70.6 | 1.93 / s |
| vessels-ged, cutaway | 1.83 s | 60.4 fps | 17.1 ms | 16.6 / 19.0 / 23.7 | 1.93 / s |
| vessels-ged, volume | 2.00 s | 60.7 fps | 17.8 ms | 16.6 / 19.1 / 24.0 | 1.93 / s |

- The rate is the display's 60 Hz, which caps it. One frame of lobules7 in volume mode took 50 ms in the
  worker and 71 ms on the page. The run before had no such frame; its figures were not kept in the raw
  file, so none are quoted here. It was not looked into.
- The first picture is counted from the navigation, with the 16.5 MB of wasm loaded and compiled.
  **It misses "about a second"**, by 0.6 to 1.0 s (M1 had 1.4 to 1.6 s for voxels). See below.
- The playback counts whole steps in 15 s (29 of 30), so 1.93 is 2 a second to within a step.
- **Memory** while playing, the proportional share (PSS) of the processes: the page 341 MiB
  (lobules7) and 377 MiB (vessels-ged), Chrome's GPU process 137 and 140 MiB. The page's JavaScript
  heap alone is 3 to 9 MiB.

### What the first picture costs

From three rounds a store and mode, of the page with marks in it; how long each step takes, ms:

| Step | lobules7 | vessels-ged |
| --- | --- | --- |
| the page read, the wasm compiled and started | 105 to 156 | 132 to 145 |
| the mesh worker started, the store opened in it | 575 to 592 | 969 to 1 018 |
| the render worker started, the window made | 105 to 174 | 109 to 188 |
| the window's first frame, up to the first question to the mesh worker | 92 to 98 | 94 to 97 |
| cutaway: the surfaces cut in the mesh worker | 348 to 377 | 388 to 458 |
| cutaway: sent to the render worker, drawn and settled | 63 to 66 | 62 to 65 |
| volume: the bricks made of the mesh, drawn and settled | 617 to 741 | 631 to 792 |
| **the first picture**, cutaway | at 1 355 to 1 422 | at 1 862 to 1 873 |
| **the first picture**, volume | at 1 537 to 1 724 | at 1 958 to 2 225 |

- Two steps take most of it: the opening of the store, and the making of what is drawn. The opening is
  a third to two fifths of the time for lobules7 (0.6 s) and about half for vessels-ged (1.0 s). For
  lobules7 in volume mode the bricks take longer than the opening.
- They follow each other: the render worker is started only after the store is open, and nothing is
  asked of the mesh worker before the window's first frame. The start of the render worker and the
  window's first frame, 0.2 to 0.3 s together, could run beside the opening.
- The desktop has its first picture of the same stores in 0.5 to 0.7 s altogether.
- Not split further: what the opening does inside the mesh worker, and in volume mode the making of the
  bricks from their drawing.
- The wasm, from a local server, is under 0.1 s; over a network its download comes on top.

Not changed here: it is a miss, for a later milestone.

`cargo xtask web-e2e` times three more views while they turn, in the worker at 2560 x 1440, on the
final build: the volume of a mesh, a mesh with its vessel trees, flow lines and pressure lines, and a
small cube's geometry with its trees and terminals: 16.7 ms a frame each (p95 16.8 to 16.9 ms), the display's
rate.

## Trees of 100 000 terminals

`cube-quad-100000` alone, in 3D, in the desktop window as above, at the view the store opens with
(the whole cube, turning). The store holds four trees of 200 001 edges each, drawn as 800 004 pieces,
and 400 004 terminal points. **It meets the target of 30 fps at this view** since its trees and
terminals are drawn anew; before, it missed it at 6.5 fps.

| Drawn | Window | Before: fps | Before: frame p50, ms | After: fps | After: frame p50 / p90 / p99, ms |
| --- | --- | --- | --- | --- | --- |
| tubes and terminals (the default) | 2552 x 1376 | 6.5 | 151 | 60 | 14.9 / 19.8 / 22.7 |
| tubes and terminals | 1280 x 720 | 6.9 | 145 | 65 | 12.7 / 19.8 / 22.8 |
| lines and terminals (`p1.vessels=lines`) | 2552 x 1376 | 12 | 84 | 63 | 13.6 / 19.9 / 47.5 |
| lines and terminals | 1280 x 720 | 12 | 84 | 79 | 10.4 / 19.7 / 21.0 |
| terminals alone (`p1.vessels=off`) | 2552 x 1376 | 13 | 76 | 116 | 7.3 / 9.2 / 20.9 |
| terminals alone | 1280 x 720 | 13 | 75 | 209 | 4.4 / 5.1 / 19.1 |

"Before" is the build of commit 32c6812 (the tubes and points of the first measurement, whose
figures it repeats), "after" the build with the change, both measured on 2026-12-23 by the same
commands in the same headless shell (the raw file has every line).

**What cost the time before.** The first reading of these figures, that the cost was the number of
things drawn and not the pixels they cover, was wrong for the terminals:

- *The terminals: the pixels they fill.* A marker's size was fixed on the screen (5 px radius), so
  400 004 of them filled the same number of pixels in a small window as in a large one, three times
  over (inside, rim's depth, rim's colour), each pixel with a depth of its own, which the GPU cannot
  reject early. That is why a quarter of the pixels took the same 76 ms. They also hid the trees.
- *The tubes: vertices first, then pixels.* Each piece ran 36 vertices (28.8 million a frame), and
  each of its pixels met a capsule by a ray, with a depth of its own. At this view nearly every
  piece is under a pixel wide.

**What changed.**

- A set of more than 20 000 pieces is put on the GPU by the cells of its box, in each from the widest
  piece to the narrowest. A cell out of the view is not drawn. In a cell, the pieces whose radius is
  under a threshold at the cell's nearest place are drawn as flat strips facing the camera, shaded as
  cylinders, without a ray and without a depth of their own; the others are capsules as before, from
  8 shared corners a piece. The threshold is 1.5 px of radius in a view of 1100 x 620 and grows with
  the pixels (about 2.2 px in the view of the 2552 x 1376 window); it grows from 0 with the number of
  pieces between 20 000 and 200 000, so a smaller tree is drawn as it was. A piece a plane cuts is
  always a capsule, with its cap. At this view all but a few thousand of the 800 004 pieces are
  flat (the count was read in a trial and is not kept in the raw file).
- The terminals of a set of more than 1 024 points are drawn smaller where they are dense on the
  screen, down to 1 px of radius, and past that a part of them alone, the same from frame to frame,
  more of them the nearer the view: so that their discs cover at most half of the place the set
  takes on the screen. Under 2 px a point is drawn in one pass. At this view in the 1280 x 720
  window about one in fifty of the 400 004 is drawn, which the status bar says (it said 8 237;
  the status bar's text is not in the raw file). The trees show among them.
- A piece's colour is found once a piece, not once a pixel, and a piece no plane may cut is met
  without the planes.

**What it does not reach.** With the camera inside the cube, where thousands of pieces are many
pixels wide and lie in many layers behind each other, the 2552 x 1376 window draws 19 fps (51 ms a
frame) 80 mm from the cube's middle and 23 fps (44 ms) 8 mm from it; before it drew 5.2 and 8.0 fps
there. **That misses 30 fps.** Trials which took the parts away in turn put the larger part of
what is left on the capsules, whose pixels are met by a ray in every layer because a depth of
their own keeps the GPU from rejecting the hidden ones, and less on the terminals and the flat
pieces; drawing still more pieces flat did not close it. The figures of these trials were not
kept in the raw file and are not given here. The next step would be to draw the wide pieces which
no plane cuts as real geometry, whose hidden pixels the GPU rejects; it was not done.

The first picture takes 0.55 to 0.62 s (0.41 to 0.44 s before: the pieces and points are put in
order once), the memory is 285 MiB (261 to 265 MiB before). The stores of 10 to 10 000 terminals
named beside this one were not on this machine: that small trees are drawn as before rests on the
tests and the pictures of the small fixtures, not on a measurement.

## The probe on a refined mesh

The probe finds the cell under a point by a uniform grid of buckets and a scan of one bucket. On
a strongly refined mesh one bucket can hold very many cells. Measured with
`cargo run --release -p voxstrata-studio --example locate_time -- <stores>`, about 20 000 points at the
middle of cells, on one thread:

| Mesh | Cells | Most cells in a bucket met | Making the grid | Time a point p50 / p99 / max |
| --- | --- | --- | --- | --- |
| lobules7 | 451 779 | 246 | 87 ms | 1.2 / 4.7 / 28 us |
| vessels-ged | 553 482 | 790 | 110 ms | 1.6 / 9.0 / 35 us |
| made: uniform | 546 750 | 48 | 54 ms | 0.5 / 1.3 / 28 us |
| made: edges 1 to 100 | 546 750 | 4 374 | 48 ms | 1.3 / 42 / 123 us |
| made: edges 1 to 10 000 | 546 750 | 82 944 | 49 ms | 34 / 2 249 / 2 655 us |

A probe reads one point a frame, so even the last costs under 3 ms; the scan stays.

## Against the targets

| Target | Result |
| --- | --- |
| 30 fps on the iGPU at 1440p while interacting and playing | met for both FEM stores in both modes: 72 to 85 fps in the desktop window (93 % of 1440p, no screen), 60 fps in Chrome |
| the same, trees of 100 000 terminals | met at the view the store opens with: 60 fps at 2552 x 1376 (6.5 fps before the trees and terminals were drawn anew); **missed** with the camera inside the cube: 19 to 23 fps |
| 60 fps on a discrete GPU | not measured: there is none here |
| first picture about a second | met on the desktop: 0.5 to 0.7 s; **missed** in Chrome: 1.6 to 2.0 s (1.4 to 2.2 s over all runs); the opening of the store and the making of what is drawn take most of it |

Still to do by hand, on the unlocked desktop: the command above, for the figures on a real screen.
