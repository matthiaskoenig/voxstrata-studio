# M3: rulings, open items and requests

What was decided while building M3 without asking first, what is known and still open, and what
Studio would like from two other repositories. `Task N` is the task of
[the plan](../plans/2026-12-23-m3.md).

Decisions of taste have their own page with pictures:
[m3-open-decisions.md](m3-open-decisions.md) (the weight of text in the light theme).

- [Rulings](#rulings): decided, with the cost if wrong
- [Accepted limits](#accepted-limits): known, and left as they are
- [Open items](#open-items): the larger ones
- [Small faults, still open](#small-faults-still-open)
- [For the owner to decide](#for-the-owner-to-decide)
- [Requests to other repositories](#requests-to-other-repositories): nothing of it was filed

## Rulings

### The document and its check

1. The plan's 24 decisions hold as written, except where a ruling below says otherwise.
2. A changed file is written out anew: the order of its keys and every value stay, and a number that
   was not touched may be spelled differently (`1e-09` as `1e-9`). Keeping the text of untouched values
   needs an editor for JSON text. If wrong: that editor, inside `StudyDoc::bytes`, and noisier diffs
   until then.
3. Removing a value removes its key and never writes `null`, which the schema refuses in places.
4. Of a species the check also knows `boundary` and `constant`. Without them it could not tell some
   studies the simulator refuses. If wrong: two fields too many.
5. Compartments count as parameters of the cell model, as they do for the engine.
6. A wrong name in `cells.outputs` is a warning for the voxel engine, which ignores the list, and an
   error for finite elements. `volumes.cells` naming a parameter is an error.
7. A map is an error exactly where the simulator would refuse it and the study uses it. A map nothing
   uses, or that only Studio cannot draw, is a warning. If wrong: a late failure in the simulator once
   it reads other maps than today.
8. The cell model in the tests was written for them. The first one was a copy of a real model with its
   author's name and address and another licence; it is in no commit.
9. A new kind of mesh starts with an empty path, and the check says that a file is missing. If wrong:
   one click more.
10. Changing the kind of mesh keeps the scene's maps, even where the new kind refuses them. The check
    says so; dropping them silently would lose work.
11. Typing in a table and the sorting after it are one step of undo.

### Look

12. Body text has the font's weight 400, as the design system says. Before, the font's thinnest weight
    was used by mistake. It changes the whole program. If wrong: one line and a run of the pictures.
13. The light theme has no text correction (gamma 1.0), and heavier text over the dark views. See
    [the page with the pictures](m3-open-decisions.md).
14. The areas and volumes of a mesh are coloured where there is more than one, not only the walls. If
    wrong: a busier picture.

### Runs and processes

15. Studio stops what it started on every way out it can see: closing, a panic, the watchdog, and the
    signals SIGTERM, SIGINT and SIGHUP (one more dependency, `signal-hook`).
16. The settings are a file of their own, `settings.json`, not a key in eframe's storage, which cannot
    keep an unreadable file aside or the fields of another window.
17. A program named in the settings is started only once the name is meant: at Enter, when the field is
    left, or when the dialog opens. While typing only the file is looked at.
18. The folder of a run is told as an event of its own (`RunEvent::Folder`), so a run that fails early
    still says where it lies.
19. What this machine refuses depends on the options too, so `refusal` takes all of them.
20. `dynamic` coupling is told once: not by the target where the contracts refuse the model already.
21. The key of a kept mesh also holds the simulator's version and the mesher `VOXSTRATA_MESHER` names.
    If wrong: meshes are built again after an update for nothing.
22. Taking a study in writes all its files or none, and refuses links, files named twice, encrypted
    archives and ZIP64. It names an older `voxstrata-studio.json` in the folder and removes it, so that
    the study does not point to another composition.
23. A server gets the path of the study only, and the panel says in one sentence more than planned that
    changes made here are not run.
24. The reader of a store follows redirects without a token, because object stores redirect public reads.
    Studies do not, see 25.

### The web

25. No redirect is followed for a study or its files, not even inside its folder: a page cannot see
    where one leads. A study behind a DOI or a release link needs its final address.
26. Only the exact key chords are Studio's. Ctrl+Shift+S no longer saves.
27. The first page is not cross-origin isolated, so a study begun there runs on one core, and the panel
    says so. Isolating it would load every first visit twice.
28. A link with a `store` and a demo `scene` opens the store alone, as in M2, and says that the scene was
    left out.
29. An edited demo counts as a study with unsaved changes and is asked about.

### The model editor

30. The composition editor of voxstrata-models is hosted by Studio, not rewritten and not put into a
    webview, which would need system packages that are not everywhere. If wrong: a rewrite is a milestone.
31. Studio's host answers `HEAD` itself, because the real service says 501 to it.
32. An answer of `/rpc` is labelled JSON when its status is 200, and plain text otherwise.
33. The host's cookie also reaches other servers on 127.0.0.1. A local program can call the service's own
    port without any secret, so nothing is lost. Think again if the service gets a secret of its own.
34. The host checks `Host` before the cookie, and limits the size of a request's head (`hyper` is a
    direct dependency for it).
35. A study taken in remembers its service by the program and the working folder. No hash of the whole
    command is kept: arguments can hold a secret, and the folder may be shared. Two services of one
    program with other arguments count as the same.
36. The page allows its frame only the editor's own origin (`frame-src`), so that a redirect to Studio's
    own pages is never loaded there. If wrong: an editor that sends its user to another host for a
    sign-in works only in the new tab.

### Tasks

37. `app.rs` was split and is held below about 2300 lines, from 6477.
38. Task 20, the HCC demo as a builder study, was left out by the owner's decision. M2's runner stays for
    that demo.
39. Task 27: the desktop was measured in a compositor without a screen, on the real GPU, because windows
    of the user were open on the desktop.
40. Task 27: a read of a store that is asked for counts as going on, so that a run's view ends at its
    last time.

## Accepted limits

- On macOS, Cmd+Q cannot be asked about. Studio stops the run without a question.
- A save that takes longer than 10 seconds is left undone when the window is told to close now.
- Two builds of the simulator with one version share their meshes.
- A map in one chunk of more than about 4096 x 4096 pixels has no picture and no range. It says so.
- A file that another program made larger than 32 MiB is not replaced; the reason is given.
- A second run asked for while one goes is refused by a line in the log only.
- A path with a space can lead a simulator's message to the wrong field, where it is neither the
  study's, the scene's nor the folder's.
- A study of another version is taken in and refused when it is opened.
- Leaving a table field after undoing a part of the typing ends redo.
- A scene that was never valid shows no list of its maps.
- The legend and the panel of maps lie over the view and can cover a part of the mesh or the map, as in the
  pictures of the scene `polygons` and of a map under a scene. The view can be moved and zoomed. If wrong:
  the first view leaves them room.

## Open items

1. **A Studio that is killed (SIGKILL, or a crash of the system's making) leaves its children running**:
   the simulator goes on. On Windows the children of the model editor's service also outlive a normal
   stop, because only the service itself is ended. Both need `unsafe` code or a small helper program: a
   death signal on Linux, a job object on Windows. The workspace forbids `unsafe`.
2. **The trees of a `voxels` scene before a run.** Only the box is drawn, because Studio does not read
   the Arrow files of the trees. It needs one reader and one layer.
3. **The model editor in a window of Studio's own** (approach D of the design). It is a tab of the browser
   until a webview may be installed.
4. **`cargo xtask web-e2e` is not in CI.** CI builds the page and tests the element in headless Chrome.
   The other checks in a browser run by hand only.
5. **What is left of `app.rs`**: 2263 lines, and beside it `app/build.rs` (1881), `app/link.rs` (1481),
   `app/views.rs` (1163), `app/points.rs` (958), `app/start.rs` (915) and `app/access.rs` (873), whose name
   says little: it holds construction, accessors, screenshots and a few actions.
6. **Not verified by anybody**: the list is in [m3-builder.md](m3-builder.md#not-verified).
7. **M2's runner is still in the code** for the HCC demo (Task 20).
8. **A boundary inside a block is not seen when it is selected.** The terminals of a `vessels` mesh lie in
   its middle and the block is drawn opaque, so nothing in the view changes. Seen in the pictures of
   Task 27.
9. **A view that is turned with a flick and switched to 2D in the same half second may never rest**: its
   turning slows down only while it is drawn in 3D. Found by reading and with a measuring program; not
   reproduced by hand. The window would draw without pause until the view is 3D again.
10. **One frame of 81 to 98 ms while typing on the desktop**, about once in ten seconds. A key pressed in it
    waits: the longest time from a key to its message was 120 ms. See
    [the performance page](m3-performance.md#typing-beside-a-result). The cause was not looked for.
11. **The first picture of the large study in 3D took 1.509 s in Chrome**, with the study open beside it. That
    is 0.009 s over the 1.5 s that were set for the channel, in the one run that was made. The channel took
    1.45 s in the same place, so there is little room. See
    [the performance page](m3-performance.md#first-picture).
12. **Build mode and the start page show no way to the settings.** They open there with Ctrl+K and "Settings",
    and with a button in the model editor's dialog, whose name does not say so. A window narrower than 720
    points shows none in View mode either. Proposal: the gear of View mode, with the same menu, in both title
    bars, left of the search; in a narrow window the command stays the only way, as for the model editor.

## Small faults, still open

Most are for one pass of fixes over the whole branch. **First** marks those to fix before the merge.

**Documents and checks**

- **First.** The voxel engine refuses every study of a model whose assignment rule sets `Vvoxel`, where
  `volumes.voxel` is absent. The check says nothing.
- **First.** A parameter without a value, which nothing sets, is refused by both engines and passes.
- **First.** A cell model with 32 000 long attribute names on one element takes 31 s to read, and one with
  1.5 million species 2.1 GB (`io/src/sbml.rs`). The limits have to be lower.
- **First.** One digit typed in a study with two tables of 40 321 points holds the window for about 50 to
  70 ms, and its message comes after 87 to 89 ms (median). See
  [the performance page](m3-performance.md#from-a-key-press-to-its-message).
- **First.** A tag with a backslash is written `a\b` in the message and `a\\b` in the box.
- **First.** For a damaged piece of a map the decoder's reason is lost; the message after a panic repeats
  itself; "0.00001 to infinity" is said as "0 to infinity".
- **First.** The message for an unknown species also lists species that cannot be exchanged.
- Of a key written twice in a file only the last is kept, without a word.
- A drag that ends where it began leaves a step of undo that changes nothing.
- A message past the 200 that are listed is counted, but its place cannot be asked for.
- The comment of `check` in `builder/mod.rs` leaves out that an empty scene path passes.
- Names in `voxel.neighborhoods` are typed, not chosen.

**The window**

- **First.** Over the views in the light theme, some words are too bold at one pixel per point (the
  shadow is the light theme's), icons are too faint, and the store's notice and the number in a hollow
  pin keep the thin weight.
- **First.** In a panel about 120 points wide the probe's text is cut at the edge.
- **First.** Letters the fonts lack, for example Chinese, are drawn as boxes.
- **First.** `outputs` that are missing have a button "Add" where other lists have a plus.
- **First.** The colour bar of a field that is 0 everywhere reads 0 to 0. Long lines of the log scroll
  sideways in the narrow panel.
- After a reload the page offers a draft even when it equals the study shown.
- In a narrow window "Stop" is wider than "Run", so Save and Undo move by 24 points when a run starts.
- Some text fields (the address in Data, the start page, New run) have automatic ids and may lose the
  focus when something above them changes.
- The rule that drops words from a full status bar was given a test late, and "Model editor" in it is not
  measured. The bar is wrong for one frame when the service ends at the wrong moment.

**Runs and meshes**

- **First.** A study taken in while the window waits to close is not opened if the close is then
  called off. The question about an existing folder may name `voxstrata-studio.json` as if it came from
  the archive.
- **First.** A mesh build that fails, of a study that was left and opened again, says "Not built yet"
  without the reason. "Stop" does not reach the second question for the simulator's version (10 s at most
  with a simulator that hangs).
- With no study open, a run is not followed.
- The folder for a result on a server is remembered at the click, so a run the server refuses still counts
  as the last one there. It is forgotten when the window closes.
- An answer of a server that breaks off is told in the words of the HTTP library.
- About 15 places ask whether the target is a server; one state would be simpler.
- Refusals of the engine that need its mathematics (overlapping triangles, a pressure on an inner tag)
  are found by the run only.

**The web**

- **First.** Two checks of `web-e2e` (`opening.rs`) are left out without a line when the example stores are
  missing, and the mesh worker's checks depend on one of those stores.
- **First.** The page does not say what happens when a file dialog is closed in a browser that tells
  nothing of it: the window may wait for ever and keep drawing.
- An edit less than a quarter of a second before the tab is closed is lost (2 s for a study over 4 MiB).
- Two tabs with one address share a draft; the last edit wins. A tab does not notice when another
  discards it.
- After save, edit, reload and restore, "Copy link" does not say that the address holds an older study.
- A check whose fault ends the worker is tried again in the page, where it would end the page.
- Drafts of a version with other fields are never deleted.
- Without the worker the page reads a supplied mesh itself, and only the native tests try its limits.
- The metadata of a store may be 32 MiB (64 before); the largest real one is 9.2 MiB. `Result5::input` has
  no limit.

**The model editor**

- **First.** The host looks at the first byte to refuse a batch of calls. One behind a byte order mark, or
  a call with `NaN`, gets past it to the service, which could then open the user's Studio by itself. It has
  to refuse what it cannot parse.
- A simulation counts as ended a moment before its end is told.
- Any failed request is told as "does not answer", also one with a bad path.
- The host's own answers to a broken request (400, 431) lack its four security headers.
- The library that opens the browser writes the address with its one-time ticket to the debug log. Nothing
  collects that log today; keep it so.
- `python` and `/usr/bin/python` count as two programs. Files of early builds may name the folder Studio was
  started in.
- A host with a `_` in its name, or an IPv6 address, gets no `frame-src` limit (said in
  [url.md](../url.md)). The warning for a frame that cannot be made was not seen in a browser.

**Documentation**

- **First.** `docs/url.md`, on the element's token, can be read in two ways: "do neither" against "else set
  the token after it". It should say: do not point `store`, `server` or `geometry` to another host while
  the token is the first host's; set the new token after the change.

**Tests**

- **First.** Not tested: that Escape after typing a program starts nothing; the settings file when the
  rename fails; the end of `main` and of the watchdog; one test does not check that its first stand-in left
  nothing.
- 13 picture tests fail when `VOXSTRATA_BIN` is set for the whole workspace: set it for the tests that need
  the simulator only.
- Not tested: a fragment of an answer over 256 MiB, a request body of exactly the limit, a body that
  stalls (408), an ignored proxy, a notification while the service is gone.
- Could fail by chance: tests that take a port another has just let go (`compose_rpc.rs`,
  `model_editor.rs`); three limits on the clock (`compose_service.rs`, `model_editor.rs`);
  `the_probe_follows_the_view_under_a_resting_pointer`, whose fault was fixed by reading and never seen
  again. `is_alone` and one stand-in wait without a limit.
- `compose_service.rs` compares a count with itself. The engine's refusal "without uptake or release" is held
  only against the engine's source text.
- Not tested: the limit on the size of a store in a folder chosen in the page; the sentence "the browser
  asks nothing of such an address" (`compute/src/serve/web.rs`), which the check of the address before it
  leaves almost out of reach; a study that turns read-only while something of it is dragged.
- No picture shows the model editor's dialog in the smallest window.
- No picture shows the colours of volumes in 3D. The paths of Windows are tested on Unix only.
- For several parts the tests were written after the code (parts of the maps, the meshes, the web page).
- The example `write_voxels.rs` writes over an earlier store without removing it; the picture tests leave an
  empty folder in the temporary folder.

## For the owner to decide

- **The focus ring and the edge of a wrong field** have nearly the same red-orange in both themes. One of the
  two needs another colour.
- **The hint of an empty pane** is balanced over two lines and leaves a third of the pane empty.
- **The weight of text in the light theme**: [m3-open-decisions.md](m3-open-decisions.md).
- **A file that keeps the spelling of untouched numbers** (ruling 2), if studies are kept in git.
- **A possible fault of the simulator**: `Coefficient::eval` seems to index out of bounds when the sample of a
  map is not a number. Found by reading; no run was tried.

## Requests to other repositories

Nothing of this was filed. Each has a title, the reason, what Studio does without it, and an interface.

### voxstrata: `voxstrata run --check`, a dry run

- **Why.** Some rules are only in the engines: the mathematics of the cell model, the sizes, a pressure on an
  inner tag. A study can pass every check of Studio and fail as it starts.
- **Without it.** Studio repeats what it can of these rules, held against the engine's own answers by tests.
  The rest is told when the run fails.
- **Interface.** `voxstrata run <study> --check [--engine ..] [--voxel-um ..] [--device ..]`: reads and
  prepares the study as a run does, writes nothing, computes no step. Exit code 0 or 1. On stdout one JSON
  object: `{"ok": false, "messages": [{"file": "study", "pointer": "/cells/model", "text": ".."}]}`.

### voxstrata: a way to upload a study to `voxstrata serve`, and its directory in the server's information

- **Why.** A server runs only studies that lie in its directory. A study made in Studio has to be copied there
  by hand, and the user has to know which directory it is.
- **Without it.** Studio asks for the path of the study on the server and says in the panel that the server runs
  the file it has.
- **Interface.** `PUT /studies/<name>/<file>` with the token, only where the server was started with
  `--allow-upload`, with a limit on the size, refusing paths out of the folder and files that are there unless
  `?replace=1`. And in the answer that names the version: `"root": "/data/studies"`, `"upload": true`.

### voxstrata: runs of several reacting fields without vessels in the wasm engine

- **Why.** The model editor's channel has two fields and a reaction. It runs on a machine and not in the browser.
- **Without it.** The browser target refuses it with each reason and names the desktop program.
- **Interface.** The entry point of today, taking a study with more than one field and species with reactions
  for `avascular` scenes, and `voxel.curve_dt`. One value or function of the bundle that says what it takes
  would spare Studio its copy of the rules.

### voxstrata: a JSON pointer with each error of `contracts`, and all errors

- **Why.** The typed read stops at the first error and says it in a sentence. A form needs the field.
- **Without it.** Studio checks against the schema first, which gives all errors with their pointers, and finds
  the field of a contract's message by its words. After one rule is mended the next one shows.
- **Interface.** `Study::check_all(&Value) -> Vec<ContractError>` beside the reads of today, with
  `ContractError { pointer: String, message: String }`, and the same for `Scene` and `check_cells`,
  `check_maps`, `check_voxels`, `check_fem`.

### voxstrata-models: CORS for a named Studio origin

- **Why.** On the web Studio cannot speak with the editor's service, which allows no other origin. A study comes
  as a downloaded ZIP, a result cannot be opened in Studio, and "Edit the model" is missing.
- **Without it.** The web page shows the editor in a pane and nothing more.
- **Interface.** `compose serve --allow-origin https://matthiaskoenig.github.io` (may be given more than once,
  never `*`): `Access-Control-Allow-Origin` with that origin on `/rpc`, and an answer to the preflight. Because
  any page of that origin could then call it, a secret in the address that opens the service would go with it.
  Or the editor passes chosen calls to the page around it with `postMessage`, to that origin only.
