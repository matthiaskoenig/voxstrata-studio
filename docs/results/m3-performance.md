# M3 results: performance

Measured on 2026-12-26 on one machine: Intel Core i7-12700 (20 threads) with its integrated **Intel
UHD 770** (the 30 fps target), 62 GiB of memory, Linux 7.0, files on the local SSD, voxstrata
0.3.0-rc.1, Chrome 159. Every command with its output is in
[`m3-performance-raw.txt`](m3-performance-raw.txt).

**Other programs were running**: three windows of Studio and a model editor service of the user's, at
rest, on the same GPU. They were left alone.

| | Target | Desktop | Chrome |
|---|---|---|---|
| First picture of the finished channel | < 1 s, web < 1.5 s | **0.27 to 0.34 s** | **1.26 to 1.38 s**; 1.45 s with its study open beside it |
| The same of the large study in 3D, its study open beside it | the same | not measured | **1.51 s**: 0.01 s over |
| Frames while typing beside a result, 1440p | 30 fps | **124 to 138 fps**; 70 to 91 with the view turning | **60 fps** |
| Key press to its message, channel | none set; above 200 ms is an open item | **21 to 23 ms**, longest 120 | **49 to 50 ms**, longest 60 |
| Click on Run to the first time drawn | none set | **0.56 to 0.58 s** (channel) | **0.90 to 1.18 s** (2D lobule) |
| Memory, largest study at hand | M2's budgets | **432 to 451 MiB**; 450 and 460 MiB with the long tables | **524 MiB** (the page) |

The target of the first picture was set for the channel, and the channel meets it. **One run was slower
than 1.5 s**: the first picture of the large study in 3D in Chrome, with the study open beside it, took
1.509 s. It was measured once. It is [an open item](m3-rulings.md#open-items). The targets for frames and
memory are met. So is the limit of 200 ms for a key press. One single long frame while typing is an open
item too, see [below](#typing-beside-a-result).

## The studies

| Name | Voxels | What |
|---|---|---|
| channel | 8 x 1 x 1 | the example study: fields `S` and `P`, cells that turn `S` into `P`, 20 s, 4 output times |
| block | 64 x 48 x 48 | the same in a larger box |
| large | 256 x 192 x 192 (9.4 million) | the same again; the largest study without a biological model at hand |

**The HCC study was not measured.** It is the largest study of the design, but the owner put it out of
the scope of M3: the general program comes first. So no number here speaks for it. Its check reads a
larger cell model, which is what a key press waits for.

## How

- **Desktop.** The release build in a compositor of its own without a screen, on the real GPU, so that no
  window opened on the user's desktop. The window was 2552 x 1376 pixels, 95 % of 1440p. Its frames are
  not held to 60 Hz: more than 60 says how much room there is. The program `study_time`
  (`crates/voxstrata-studio/examples/study_time.rs`) puts keys and clicks into Studio's own window as
  events, clicks Run, and times frames and answers. Three runs of each study.
- **Chrome.** Headless with WebGPU on the same GPU, window 2560 x 1440, by `docs/results/m3-perf.js`. Its
  keys are events in the page: the browser's own way from the keyboard to the page is not in the
  times.

## First picture

In seconds, from the start of the process, or of the page's load, to the first whole picture of the
result. Each number is one run.

| Result | Desktop, the result alone | Chrome, the result alone | Chrome, its study open beside it |
|---|---|---|---|
| channel | 0.34, 0.27, 0.27 | 1.30, 1.38, 1.26, 1.28 | 1.45, 1.45 |
| block | | | 1.42 |
| large, a slice | | | 1.45 |
| large, in 3D | | | **1.51** (1.509) |

In Chrome the program was in the browser's cache. A first visit was not measured. It has to download the
program, a file of 24.0 MB before any compression by the server. It was built without `wasm-opt`,
which was not installed, so it was not made smaller by it.

## Typing beside a result

A digit typed and taken back in `diffusion`, ten keys a second for ten seconds, with the result shown.
Every key changes the study, which is checked.

| Study | Desktop, fps | Frame p50 / p90 / p99 / max, ms | With the 3D view turning, fps | Chrome, fps |
|---|---|---|---|---|
| channel | 134, 135, 130 | 6.8 / 8.5 / 20 / 96 | (one voxel thick: no 3D view) | 60 |
| block | 124, 138, 134 | 6.9 / 8.8 / 21 / 95 | 91, 70, 72 | 60 |
| large | 128, 130, 136 | 6.8 / 8.7 / 21 / 97 | 70, 71, 70 | 60 |

(Each frame time is the worst of the three runs.) On the desktop each phase of ten seconds had a longest
frame of 81 to 98 ms. A key pressed in it is answered late; that is where the longest times of the next
table come from. It is seen without typing too: the runs that only open a store have one of 81 to 83 ms.
The cause was not looked for, and it is [an open item](m3-rulings.md#open-items). Chrome's longest frame was
35 ms.

## From a key press to its message

A minus typed before a number makes it wrong, deleting it makes it right: 60 changes. The time runs from the
key to the end of the frame that shows the new result of the check.

| Study | Desktop p50 / p90 / max, ms (three runs) | Chrome p50 / p90 / max, ms |
|---|---|---|
| channel | 23 / 38 / 96, 21 / 26 / 37, 23 / 37 / 120 | 50 / 53 / 59, 49 / 54 / 60 |
| block | 20 / 26 / 94, 20 / 36 / 88, 20 / 35 / 97 | 49 / 53 / 58 |
| large | 22 / 38 / 107, 20 / 38 / 96, 20 / 38 / 95 | 50 / 55 / 57; in 3D 49 / 54 / 59 |

The size of the tissue does not matter, only that of the study's text and cell model. A study with long
tables is slower. Measured on the desktop with a 2D lobule scene, whose field has a table for its decay and
one for its source:

| Points in each table | Key to message p50 / p90 / max, ms | Frames while typing, fps | Frame p50 / p90 / p99 / max, ms |
|---|---|---|---|
| 3 | 26 / 41 / 50 | 95 | 8 / 19 / 20 / 86 |
| 40 321 | 89 / 105 / 161, 87 / 103 / 108 | 60, 58 | 9 / 47 / 66 / 139, 11 / 48 / 63 / 132 |

About one frame in six has a key in it, and those are the slow ones: a digit holds the window for about
50 ms, one frame in 100 takes more than 63 to 66 ms, and the longest took 139 ms. Studio held 450 and
460 MiB with this study.

After these numbers were taken, an edit was changed to copy, compare and check only the file of the
study it touches, which is the work a digit costs here. The long tables were not measured again.

## From Run to the first time in the views

Desktop, in seconds after the click. "The simulator alone" is `voxstrata run` without Studio, from its start to
the first time in its store, timed by [`m3-simulator-time.py`](m3-simulator-time.py).

| Study | The simulator alone | Studio: process started | first time drawn | Studio's share |
|---|---|---|---|---|
| channel | 0.08 to 0.12 | 0.01 | 0.57, 0.56, 0.58 | 0.4 to 0.5 s |
| block | 0.10 to 0.14 | 0.01 to 0.02 | 0.57, 0.56, 0.57 | 0.4 to 0.5 s |
| large | 3.35, 3.38 | 0.01 | 4.07, 3.78, 4.02 | 0.4 to 0.7 s |

Studio's share is mostly waiting: it tries to open the new store every quarter of a second. The channel and the
block had ended by then, but for one run of the block, so their first picture is already that of the last time. While a long run goes, Studio
looks for new times every 3 s.

The simulator compiles the cell model the first time it sees it. With an empty cache the channel took
0.35 to 0.37 s in all instead of 0.20 to 0.25 s.

In the browser the channel is refused, so two other studies stand for it, in seconds after the click:

| Study | Its first time written by the engine | drawn | ended |
|---|---|---|---|
| the 2D lobule demo | 0.47, 0.47, 0.64, 0.60 | 1.18, 0.90, 1.02, 0.98 | 2.1, 2.2, 3.7, 3.6 |
| a box without vessels, one field | 0.21, 0.23, 0.21 | 0.71, 0.74, 0.71 | 0.21, 0.23, 0.21 |

The engine's start (its worker, its workers for each core, the mesh) is in the first column.

## Memory

| | channel | block | large | Budget of M2 |
|---|---|---|---|---|
| Desktop, the most it held (VmHWM) | 321 to 324 MiB | 337 to 340 MiB | 432 to 451 MiB | 512 MiB for the bricks on this GPU and 2 GiB for those in memory |
| Chrome, the page (PSS) | | | 524 MiB, and 127 MiB in the GPU process | 512 MiB on the GPU and 1 GiB in memory |

The budgets are those of [M2's plan](../plans/2026-12-20-m2.md#global-constraints) ("Budgets
(defaults)"): 1 GiB on the GPU and 2 GiB in memory on the desktop, 512 MiB and 1 GiB on the web. An
integrated GPU gets half of the first, 512 MiB (`Budgets::for_caps` in
`crates/voxstrata-render/src/budgets.rs`). They limit the bricks, not the whole process, so a process
below their sum is a weak check.

With the lobule run and its result shown the page held 649 MiB and the GPU process 205 MiB. The desktop's peaks in
[M2](m2-performance.md) were 247 to 333 MiB, without a study open. The integrated GPU has no memory of its own, so its share is not told apart.
