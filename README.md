# Voxstrata Studio

One native and web tool for biomedical data at every scale: voxel simulations and their time
courses, FEM meshes, vessel graphs, whole-slide images and MRI/CT, in one micrometre frame. Studio
is the viewer and the model builder of [voxstrata](https://github.com/matthiaskoenig/voxstrata);
it replaces voxstrata-viewer, the slideviz viewer and visfem.

Its renderer, `voxstrata-render`, is a standalone wgpu crate with no dependency on any UI toolkit,
on voxstrata or on a file format, for use in other applications.

Status: v0.2.0 is released. Since v0.1.0 (milestone M1, the voxel results) it holds:

- **M2, parity with voxstrata-viewer.** Results of voxels (result/5) and of finite elements
  (result/4), geometries (geometry/1) and slides (OME-Zarr); slices, the 3D cutaway, volume and
  iso-surfaces, probe and pins, time courses, vessels, flow, totals; following a run, the demos run
  in the browser; the whole view in a link, and the `<voxstrata-studio>` element for other pages;
  headless pictures and movies. `docs/retiring-voxstrata-viewer.md` says what replaces the viewer.
- **M3, the model builder.** Studies opened, edited, checked, saved and run, on this machine, in the
  browser or on a server; scenes drawn before a run; the model editor of voxstrata-models started
  and shown from Studio. `docs/results/m3-builder.md` says what was built, and
  `docs/results/m3-rulings.md` what is open.

The design is `docs/superpowers/specs/2026-12-19-voxstrata-render-design.md` in the voxstrata
repository, that of the builder `docs/specs/2026-12-23-m3-model-builder-design.md`; the plans are
`docs/plans/`, the results of each milestone `docs/results/`.

## Building a study

`voxstrata-studio <study.json>` opens a study (study/1 with its scene/1) to be edited: its outline, a
form for each section, its scene drawn, and the messages of its check as you type. "New study" in the
start window begins one, and "Take in an archive" unpacks one of the model editor.

"Run" runs the study on one of three targets, and the result fills in the views as it is written:

- **this machine**: `voxstrata run` in a folder of its own. It needs the `voxstrata` program, named in
  the settings, by `VOXSTRATA_BIN` or on the `PATH`;
- **the browser**, on the web: lobules, a mesh you supply, and a box without vessels with a flow
  through it and a cell model (a new study has neither yet: [docs/builder.md](docs/builder.md#the-browser)
  says what to add);
- **a `voxstrata serve` server**, which runs the file it has: Studio sends it the path of the study
  in its served directory, and never the study.

"Model editor" starts the composition editor of voxstrata-models and opens it in your browser.
[docs/builder.md](docs/builder.md) is the guide to all of it.

## The movie of a run

A run with `voxel.movie` writes some of its fields a second time for playback (the group `movie`
of its result/5 store): at movie times of their own, dense where the run changes fast, from a
coarse level on, as integers of 8 or 16 bits. Studio shows such a store at its output times and
its movie times together, on one timeline:

- at an output time every image shows its float values, at every level, as written;
- at a movie time between two, a field of the movie shows the movie's values from the movie's
  finest level on (to half a step of its integers what the run computed: 0.2 % of the field's
  range at that time with 8 bits), and an image the movie does not hold, like the vessels' lumen,
  stays at the output time before;
- playback keeps the time the run simulates: the speed is the movie's shortest steps per second,
  and a longer step between two movie times takes as much longer, so the run does not seem to
  speed up where its movie is sparse;
- a run still writing is followed by its movie times as by its output times.

The float images of a run with `voxel.image_bits` (their bytes shuffled before zstd, the codec
`numcodecs.shuffle`) are read as any other.

## Headless

`voxstrata-batch render doc.json -o out.png` and `voxstrata-batch movie doc.json -o out.mp4` draw
a document's picture or movie without a window (`--size`, `--time`, `--times`, `--fps`,
`--json`; `--help` says more). `voxstrata-studio <store> <field> --bench 15` measures the desktop
window.

## In the browser

https://matthiaskoenig.github.io/voxstrata-studio/ runs Studio on WebGPU (Chrome or Edge; Safari
and Firefox are not tested yet). Without a store it offers to open one: by its address, or in Chrome
and Edge from a folder of this machine. A store of
`voxstrata serve --cors https://matthiaskoenig.github.io` opens with
`?store=<url of the store>&p1.var=<name>&time=<seconds>#token=<token>`.

The site carries the example stores (`xtask/examples.lock.json` pins them among voxstrata's
release assets, `cargo xtask examples` puts them beside the built page):

- a lobule in 2D: https://matthiaskoenig.github.io/voxstrata-studio/?store=examples/lobule-2d/result.zarr
- a lobule in 3D: https://matthiaskoenig.github.io/voxstrata-studio/?store=examples/lobule-3d/result.zarr&p1.view=3d
- vessel trees in a mesh: https://matthiaskoenig.github.io/voxstrata-studio/?store=examples/vessels-ged/result.zarr&p1.view=3d
- voxels with vessels and bile: https://matthiaskoenig.github.io/voxstrata-studio/?store=examples/voxel-bile-1000um/result.zarr
- vessel trees grown into a cube (`cube-quad-10` to `cube-quad-100000`): https://matthiaskoenig.github.io/voxstrata-studio/?store=examples/cube-quad-1000/geometry.zarr

## Crates

| Crate | What it is |
|---|---|
| `voxstrata-render` | the wgpu renderer: GPU context, residency, passes, picking, headless capture |
| `voxstrata-data` | the dataset model: grids, meshes, graphs, tile pyramids, time, units, frames |
| `voxstrata-io` | readers: Zarr v3/OME-Zarr, voxstrata contracts, VTK, slides, DICOM, NIfTI |
| `voxstrata-pipeline` | the demand-driven filter graph |
| `voxstrata-kernels` | GPU compute kernels with CPU twins: brick statistics, log histograms, marching cubes, contours |
| `voxstrata-doc` | the view/1 document, the study being built and its check, commands, undo |
| `voxstrata-compute` | runs on this machine, in the browser and on `voxstrata serve`; meshes; the model editor's service (SSH and Slurm come later) |
| `voxstrata-ui` | the Graphite design system on egui |
| `voxstrata-studio` | the application (native) |
| `voxstrata-studio-web` | the web entry (wasm, WebGPU) |
| `voxstrata-batch` | headless pictures and movies of a document |
| `voxstrata-devhost` | for the tests: a file server, a fake simulator and a fake model editor |

`cargo xtask check-deps` checks that every crate depends only on the crates below it.

## Licence

MIT.
