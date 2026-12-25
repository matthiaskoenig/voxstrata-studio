# Voxstrata Studio

One native and web tool for biomedical data at every scale: voxel simulations and their time
courses, FEM meshes, vessel graphs, whole-slide images and MRI/CT, in one micrometre frame. Studio
is the viewer and the model builder of [voxstrata](https://github.com/matthiaskoenig/voxstrata);
it replaces voxstrata-viewer, the slideviz viewer and visfem.

Its renderer, `voxstrata-render`, is a standalone wgpu crate with no dependency on any UI toolkit,
on voxstrata or on a file format, for use in other applications.

Status: v0.1.0 is released (milestone M1, the voxel results); this is milestone M2, not tagged yet:
parity with voxstrata-viewer. Results of voxels (result/5) and of finite elements (result/4),
geometries (geometry/1) and slides (OME-Zarr); slices, the 3D cutaway, volume and iso-surfaces,
probe and pins, time courses, vessels, flow, totals; following a run, the lobule and HCC demos run
in the browser; the whole view in a link, and the `<voxstrata-studio>` element for other pages;
headless pictures and movies. `docs/retiring-voxstrata-viewer.md` says what replaces the viewer.
The design is `docs/superpowers/specs/2026-12-19-voxstrata-render-design.md` in the voxstrata
repository; the plans are `docs/plans/`, the results of each milestone `docs/results/`.

## Build mode

`voxstrata-studio <study.json>` opens a study to be edited: its outline, a form for each section, the
messages of its check, undo and save. "New study" in the start window begins one.

"Run" runs the study on this machine, or in a page in the browser itself, or on a
`voxstrata serve` server. A server runs the file it has: Studio sends it the path of the study in
its served directory, and never the study.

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

## Crates

| Crate | What it is |
|---|---|
| `voxstrata-render` | the wgpu renderer: GPU context, residency, passes, picking, headless capture |
| `voxstrata-data` | the dataset model: grids, meshes, graphs, tile pyramids, time, units, frames |
| `voxstrata-io` | readers: Zarr v3/OME-Zarr, voxstrata contracts, VTK, slides, DICOM, NIfTI |
| `voxstrata-pipeline` | the demand-driven filter graph |
| `voxstrata-kernels` | GPU compute kernels with CPU twins: brick statistics, log histograms, marching cubes, contours |
| `voxstrata-doc` | the view/1 document, the study being built, commands, undo |
| `voxstrata-compute` | local, SSH, Slurm, voxstrata serve and browser runs |
| `voxstrata-ui` | the Graphite design system on egui |
| `voxstrata-studio` | the application (native) |
| `voxstrata-studio-web` | the web entry (wasm, WebGPU) |
| `voxstrata-batch` | headless pictures and movies of a document |

`cargo xtask check-deps` checks that every crate depends only on the crates below it.

## Licence

MIT.
