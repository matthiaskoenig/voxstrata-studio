# Building and running a study

A **study** (`study.json`, study/1) says what is simulated: the fields, their boundaries, the flow,
the cells, the times. It names a **scene** (`scene.json`, scene/1), the tissue it is simulated on.
Studio opens the two, edits them, checks them as you type, runs them, and shows the result in the
same window. This page is about the desktop program; [On the web](#on-the-web) says what differs in
a browser. The names of links and their limits are in [url.md](url.md).

The examples use a small study called `channel`: a box of 8 x 1 x 1 voxels with the fields `S` and
`P`. `S` flows in at one end and the cells turn it into `P`.

![Build mode with a result: the outline on the left, the views, the form on the right](results/m3-pictures/build-native-dark.webp)

## Opening a study

- `voxstrata-studio channel/study.json` in a terminal, or "Open study" in the start window.
- "New study" begins with one field in a small box, without errors. It asks for its folder at
  the first save.
- "Take in an archive" unpacks a study of the model editor; see [The model editor](#the-model-editor).
- The start window lists the last five studies. Opening one starts nothing.

"View" and "Build" in the title bar switch between looking at results and building. The study stays
open in both. Ctrl+K searches every command.

A study with a field Studio does not know, for example of a newer voxstrata, opens to be read only:
saving it could lose what Studio does not understand. The message names the field.

## Editing

The outline on the left lists the sections of the study. A section that is not there yet has an
"Add". The form on the right shows the one selected.

- **Numbers** have their unit beside them. A coefficient such as `diffusion` or `decay` is a number,
  or comes from a map of the scene ("From a map") through a table of points.
- **Boundaries** name a part of the tissue by its tag, for example `x_min`, and give a fixed
  concentration or a flux. The list offers the tags the scene has.
- **Cells** offers the species and parameters of the cell model (an SBML file) by name.
- **Time** fills the output times: give the distance in "every" and click "Fill".

You can also work in the drawing. Click a face or a wall to select its boundary; one without a
boundary offers to make one. Drag the handles of an ellipsoid or a box to change its size: that is
one step of undo.

Undo is Ctrl+Z, redo Ctrl+Shift+Z. Ctrl+B, Ctrl+I and Ctrl+J show or hide the outline, the form and
the messages.

## Messages

The study is checked after every change, and the bar at the bottom counts the errors and warnings. A
message is also shown at its field, and the outline marks the section. Click one in the list to go to
its field.

- An **error** is something the simulator would refuse. The study can be saved, but Run is off.
- A **warning** does not stop a run. Tags are only a warning while the mesh of the scene is not
  built, because nobody knows them yet.

Some faults only the simulator finds, for example a mesh it cannot make. A run that fails then shows
the simulator's words, and leads to the field where they name one.

## Saving

Ctrl+S writes `study.json` and `scene.json`. A file you did not change is not touched. In one you
changed, the order of the keys and every value stay, but it is laid out anew and a number may be
spelled differently (`1e-09` as `1e-9`).

Studio asks before it writes over a file that another program changed since, and before it changes a
scene that another study uses too. "Save as" writes the study to another folder.

## Scenes and meshes

The `format` of a scene's mesh says what the tissue is made of, and what you see before a run:

| format | the tissue | drawn before a run |
|---|---|---|
| `avascular` | a box of voxels without vessels | the box and its voxels |
| `voxels` | a box of voxels with vessel trees | the box and its voxels; the trees come with the first result |
| `lobules` in 2D | liver lobules | their outline |
| `lobules` in 3D | liver lobules with a height | their mesh, once it is built |
| `polygons` | areas drawn in a GeoJSON file, in 2D | the mesh, once it is built |
| `gmsh` | a mesh made with gmsh | the mesh, once it is built |
| `vessels` | a block of tissue around vessel trees, in 3D | the mesh, once it is built |

"Build the mesh" runs `voxstrata mesh`. The mesh is kept in the folder of runs (`meshes/`) and found
again when the same scene is opened. If you change the scene, the old mesh stays in the view, grey,
with "The scene changed: build the mesh again". The settings can remove the meshes kept.

The maps of a scene (2D images of a value) are drawn under it, each with a switch.

![The mesh of a lobule in 3D, its boundary portal_wall selected](results/m3-pictures/scene-lobules-light.webp)

## Running

"Run" saves the study and runs it on the **target** chosen in the panel on the left. The result opens
by itself and fills as its times are written. You can go on editing: a run is of the study as it was
at the click, and the panel says so once you changed something.

### This machine

Studio starts `voxstrata run` in a new folder.

- **What it needs**: the simulator (see [The settings](#the-settings)). A study with cells also needs
  a compiler, because the simulator compiles the cell model: C++ (`$CXX` or `c++`) for the voxel
  engine, C (`$CC` or `cc`) for finite elements. Studio looks for both first and says what is missing.
- **What it refuses**: the exclusive cell model with `dynamic` coupling (the browser runs it), a CUDA
  device for tissue
  without vessels or for a study with `initial_states` or `cell_outputs`, and an engine, a voxel edge
  or a device that does not go with the study.
- **Where it lies**: Studio asks once for a folder of runs. Each run gets its own folder in it,
  `channel-001`, `channel-002` and so on, and never writes over an earlier one. In it are the study
  and scene that ran, `run.log` with all the simulator said, and `out/result.zarr`, the result.
- **Stop** asks the simulator to end, and kills it after 10 seconds. The times written until then stay.
- **Closing** Studio while a run goes asks first, then stops the run. Studio leaves no run behind.
  (If Studio itself is killed, its runs go on: stop `voxstrata` by hand.)

### The browser

Only on the web. The browser runs a part of what the simulator can:

- `lobules`, in 2D and 3D, without maps from files;
- `polygons`, `gmsh` and `vessels`, if you give it the `mesh.json` that `voxstrata mesh` made;
- `avascular`, a box without vessels, if the study has all of these: one field; a flow through the
  box (`perfusion` with a pressure on two opposite faces); a cell model (`cells`) with one species
  linked to the field and with `cells.volumes.blood`; a `voxel` section, which may be empty; a fixed
  time step (`adaptive` off); and at most 128 voxels along an axis. The exclusive cell model runs
  there too, with a concentration on both pressure faces.

It never runs `voxels`. The channel is refused, because it has two fields and a reaction. A study
from "New study" does not run as it is made: it has one field in a small box, and no flow, no cells
and no `voxel` section. Add these three, and Run is on. Each reason is listed under the target, with
its field. The result is in the page's memory: "Download the result" keeps it.

A run uses all cores of the machine where the page is cross-origin isolated. Studio's page is,
unless it was opened to show a store or the model editor alone (`store`, `server`, `synthetic` or
`editor` in its address, and neither `scene` nor `builder`): a study
opened on such a page runs on one core, and the
panel says what helps (save the study, reload the page, open the study again).

### A server

A `voxstrata serve` server runs **the file it has**. Studio cannot send it a study: put the study in
the directory the server serves, then give the address of the server, the path of the study there and
the folder for its result. What you changed in Studio is not run unless you save it there.

Studio refuses an address that is no `voxstrata serve`, a server that allows no runs, a path outside
the served directory, and a folder that holds a result already. A run on a server goes on when Studio
closes; "Stop" ends it.

## The settings

Open them with Ctrl+K and "Settings". That works in every window of Studio on the desktop. While a result
is viewed, the title bar also has a gear: its menu has the theme, and "Open settings". The title bar of
Build mode and of the start page has no gear, and a very narrow window has none either. In the dialog of
the model editor the button "Settings" leads there too.

In the browser there are no such settings; the gear's menu has the theme only.

![The settings](results/m3-pictures/settings-dark.webp)

| Setting | What it is |
|---|---|
| Simulator | The program `voxstrata`. Empty: the one `VOXSTRATA_BIN` names, else the first on the `PATH`. |
| Folder of runs | Where runs and meshes are kept. |
| Command | How the model editor's service is started, one argument a line. |
| Working folder | Where that command runs. |
| Compositions | The folder with the models of the editor. Empty: those that come with it. |
| Results | Where the editor keeps its results. |
| Vessels | The folder `Rectangle_quad_10`, which studies with vessel trees need. |
| Service address | A service that runs already, instead of the command. |

They are in `settings.json` in Studio's data folder (on Linux
`~/.local/share/voxstratastudio/settings.json`) and are the same for every window.

## The model editor

The model editor makes the cell and tissue model: the composition editor of voxstrata-models, a web
page with a service behind it. Studio starts the service and shows the page in your browser.

1. **Install** voxstrata-models for a Python, and name that Python in the first line of "Command", for
   example `/home/me/voxstrata-models/.venv/bin/python`. Set "Working folder" to the folder of
   voxstrata-models.
2. **Start** it with the "Model editor" button in the title bar (in a Build window narrower than 720
   points the button has no room: press Ctrl+K and choose "Model editor"). The dialog shows what the service
   says, and "Open in the browser" opens the page. "Copy the address" is for a browser that does not
   open by itself; an address works once, within a minute.
3. **Look at a result**: "Open in Studio" in the editor shows it in this window, at the same field,
   time and slice.
4. **Take a study in**: open the export dialog in the editor. The status bar then offers "Study from
   the model editor: channel" with "Take into the builder". Choose a folder; Studio writes the study
   there and opens it. For a study with vessel trees it enters the folder "Vessels" of the settings.
   An archive you downloaded is taken in with "Take in an archive".
5. **Go back** with "Edit the model": it opens the composition the study came from. The button is in
   Build mode, above the outline of a study that came from the editor; the same command is in the
   palette there (Ctrl+K, "Edit the model"). A study from elsewhere has neither. A composition that
   was never saved in the editor cannot be found again, and Studio says so.

The service ends with Studio. A service you started yourself, named in "Service address", is used and
left running.

## On the web

<https://matthiaskoenig.github.io/voxstrata-studio/> does the same with these differences:

- **Opening**: by the address of a `study.json` (`?builder=https://...`), from a ZIP, or in Chrome and
  Edge from a folder. The start page also lists the demos.
- **Saving** downloads a ZIP, which opens again here and as a folder on the desktop. Until then the
  browser keeps a draft, which the page offers after a reload.
- **Running**: in the browser, or on a server. Not on this machine. A new study does not run in the
  browser as it is made ([The browser](#the-browser) says what to add).
- **Meshes** are not built in a page. For the formats that need one, give it a `mesh.json`.
- **The model editor** is a pane beside the views, opened by its address (`?editor=https://...`). It
  is only shown: a study comes from it as the ZIP it downloads, with "Open a ZIP". On every page but
  one that shows a store the editor starts without the cookies and the storage the browser
  keeps for its host, so a sign-in there is not known in the pane.

A link names a study by its address, never the changes you made. [url.md](url.md) has the details.
