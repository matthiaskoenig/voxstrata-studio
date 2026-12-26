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
27. Every page of Studio that names none of `store`, `server`, `synthetic` and `editor` is cross-origin
    isolated, so a
    study that is begun there, or opened from a ZIP archive or a folder, runs on all cores. The first
    visit of a browser loads such a page twice (its service worker has to take it). A page
    that was opened to show a store or the model editor alone is left as its host sends it (the editor
    then stands in an ordinary frame, in every browser); a study opened there runs on one core, the page's address
    then holds a bare `builder`, and the panel says what helps: save, reload, open the study again. If
    wrong: the rule is one line in `index.html` and the same line in `coi.js`. What it costs: on an
    isolated page the model editor's frame is `credentialless`, so the editor starts there without the
    cookies and the storage the browser keeps for its host. An earlier ruling left the first page as it
    was, with one core and a remedy ("a link") that such a study does not have.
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

### After the review of the whole branch

41. A control that is named "Settings" leads to the settings: the gear of View mode keeps its menu for
    the theme, and has "Open settings" in it on the desktop.
42. A study of more than 32 MiB is saved, with a warning that it will not open again as it is. It is not
    refused: the user would lose the work.
43. "Stop and close" stops what the question names: the run on this machine, the mesh that is built and
    the model editor's service. A run on a server goes on.
44. The RPC core of the model editor refuses whatever it cannot read strictly as one JSON object, and
    sends the service the call written out from what it read, never the bytes as they came.
45. "Edit the model" is a button above the outline of a study that came from the model editor, and a
    command of the palette there. A study from elsewhere has neither.
46. In a narrow window "Stop" is its icon alone, in the room of "Run".
47. Buttons in a row at the right are laid from the left, so that Tab goes through them as they are
    read: in every question, in both title bars and in the model editor's dialog.
48. A backslash in a name is written as it is, and doubled only where it would read as the beginning of
    an escape.
49. `cargo build` at the root builds what is shipped (`default-members`): not the stand-ins of the tests
    and not `xtask`.
50. The page's old run panel runs the HCC demo alone. Its lobule branch in the page and in the run worker
    is removed; the lobule's inputs in the panel itself stay, with M2's tests of them, until Task 20.
51. No error is shown in the window as a program prints it. A decoder that refuses a chunk is said as
    "the bytes cannot be read as zstd" (or the codec it is), not in the words of its library.
52. A page that was opened to show the model editor alone (`editor`, and neither `scene` nor
    `builder`) is not isolated, as a page that shows a store is not: nothing runs there, and the
    editor stands in an ordinary frame in every browser.
53. A switch that is off has, in the light theme, an edge in the colour of quiet text. A hairline is
    lost on a light ground.

### After the first run of CI

54. `cargo xtask web-e2e` is no job of CI. Its workflow (`.github/workflows/web-e2e.yml`) is started
    by hand only; `ci.yml` does not call it, and `pages.yml` deploys as it did before M3, without
    waiting for it. A hosted runner has no graphics card: Chrome draws WebGPU in software there, the
    one run took 110 minutes, and 10 of the 117 checks failed
    ([open item 4](#open-items)). A job of two hours cannot gate a pull request, and checks that
    bound frames and times cannot hold without a GPU. The checks are run with `cargo xtask web-e2e`
    on a machine with a graphics card before a release. What it costs: nothing checks the page in
    a browser for a pull request, and what is deployed to GitHub Pages was not driven in a browser
    by CI; a fault of the page is found only by whoever runs the command. If wrong: a runner with
    a GPU (self-hosted, or a larger hosted one) makes it a job again with `workflow_call` and one
    line in each of the two workflows.
55. The workers a link names stay in the link, also where they are all the machine has
    (`workers=3` on four threads). Only the Cores input set to all the machine has is no choice,
    and leaves `workers` out. Before, such a link lost its `workers` on that machine, and ran on
    every core of a larger one. The hosted runner has four threads, and the check of the element's
    run failed there for this. What it costs: a link someone wrote by hand with all the cores of
    a small machine keeps that number on a large one.

56. A process's log is closed before its end is told, and the folder of a finished mesh is given
    its name again and again for two seconds where Windows refuses it. On Windows every mesh
    failed with "Access is denied": a folder with an open file in it cannot be renamed there, and
    the log of the mesher was open in it. The retry is for a program that looks through new
    files and holds one for a moment. What it costs: a mesh that cannot be put in place on
    Windows is said two seconds later.
57. A word of the simulator's error that starts at a root is a path on every system, also without
    a drive on Windows (`/home/a/cells/time/result.zarr`). Before, `cells` in such a path was
    taken for the section of the study on Windows. What it costs: nothing known.
58. What the tests leave out on Windows and macOS, each said at its place in the test:
    - Windows has no way to ask a program to end that it could refuse, so
      `the_window_draws_while_a_run_is_stopping` does not check there that the kill was waited
      for; and `a_stopped_mesh_leaves_no_half_mesh_in_the_store_of_meshes` (compute) does not
      check there that the folder is gone, as the stop ends the simulator alone and what it
      started keeps the folder (open item 1).
    - The checks that nothing is left of a process (`supervised::nothing_is_left_of`) read
      process groups and run on Unix alone.
    - Windows takes a folder's name with a space at its end for the name without it, so the
      Settings do not say "It ends with a space." there, and the test passes that case over.
    - Windows names a program found on `PATH` with the ending as its list of endings writes it
      (`python.EXE` for `python.exe`). It is the same file; the test expects that spelling there
      (open item 14).
    - macOS lets a second program listen on a port that is held, so xtask's
      `a_port_that_is_held_refuses` runs elsewhere; an ignored signal is open item 13; and
      `closing_stops_the_service_while_the_window_draws` asks for 10 frames there in place of 20.
    What it costs: these behaviours are not held by a test on that system.
59. On Windows CI runs the tests with `cargo xtask tests`: `cargo test` of the workspace, and
    once more each test program that died of an access violation (open item 15). A test that
    fails is not run again, a program that dies twice fails the job, and so does any other
    death. The log says which program was run again. Without it about every second run of the
    job failed for a death that no test caused. What it costs: a fault of memory in a library
    that shows itself rarely is passed over by CI, and stands in the log only. If wrong: the step
    is `cargo test --workspace --locked --no-fail-fast` again, as on macOS.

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
4. **`cargo xtask web-e2e` does not hold on a hosted runner, and is not run by CI**
   ([ruling 54](#after-the-first-run-of-ci)). The job ran once, for the first push of the branch
   (Chrome for Testing 159.0.8154.112, chrome-devtools-axi 0.1.46, WebGPU on lavapipe, four
   threads): the pinned Chrome started with its sandbox, the run took 110 minutes of the 120 it
   had, and 10 of the 117 checks failed. All 117 pass on a machine with a GPU. The ten:
   - `a_run_in_the_element_takes_its_scene_and_workers_and_says_why_it_is_on_one_core`: a fault
     of Studio, on any machine of four threads. Fixed (ruling 55), and seen to pass on four cores.
   - `main_thread_blocks_do_not_stall_the_view` (gaps of 2 to 3.4 s between frames) and
     `a_geometry_store_opens_and_draws` (34 frames while orbiting): the bounds on frames, made for
     a GPU.
   - `a_lobule_study_runs_from_the_builder_and_fills` (the palette did not open within 60 s after
     the run), `a_run_ends_with_its_worker_and_with_its_page` (the run was broken, as it should
     be, but the study was not checked again yet when the check looked) and
     `a_hidden_page_follows_its_run_and_shows_the_newest_time_again` (16 passes of the window
     counted while the page was hidden): seen only on the hosted runner. Each passes here, also
     with the browser held to four cores.
   - `the_hcc_page_holds_at_390_and_1280_px` (the picture of the dark 3D view was white) and
     `the_wheel_scrolls_the_page_and_zooms_with_ctrl_or_once_the_element_is_clicked` (at 360 px
     the hint found no room clear of the panel's overlays, and covered the one at the bottom
     left): seen only on the hosted runner. Both pass here, also with the browser held to four
     cores. The runner has other fonts, and the hint is laid out by the browser: a hint that is
     wider there is the likely cause, and nobody has seen it.
   - `the_run_page_holds_at_390_and_1280_px` (at 1280 px the views grew by 22 px and the time
     bar went down by 34 px as output times came). Here it failed once in 18 runs, at 390 px in
     the slab's page, and the message of that run was not kept. So something does move in a
     rare order of events, and it is not found.
   - `the_elements_wasm_tests_pass_in_chrome`: it ended without a result and said nothing. The
     same tests pass in the `wasm` job, with the runner's own Chrome. The check now says the last
     lines of what it ran.
5. **What is left of `app.rs`**: 2263 lines, and beside it `app/build.rs` (1881), `app/link.rs` (1481),
   `app/views.rs` (1163), `app/points.rs` (958), `app/start.rs` (915) and `app/access.rs` (873), whose name
   says little: it holds construction, accessors, screenshots and a few actions.
6. **Not verified by anybody**: the list is in [m3-builder.md](m3-builder.md#not-verified).
7. **M2's runner is still in the code** for the HCC demo (Task 20): `run_panel::Runner` and `RunPanel`
   stand beside the new `Runner` of `voxstrata-compute`, and the page has two paths for a run. Both read
   the run worker's messages, the old one without the checks of lengths the new one has. It goes when the
   HCC demo becomes a builder study.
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
13. **On macOS a signal that was ignored when Studio started ends it all the same.** A Studio under
    `nohup`, or in the background of a script, is to stay when SIGHUP or SIGINT comes. Linux says in
    `/proc` what was ignored at the start. macOS says it only through `sigaction`, which is `unsafe`
    code, and the workspace forbids that (as for open item 1). So Studio is ended there, in order: its
    programs stopped and its files finished. The test of it
    (`a_signal_that_was_ignored_at_the_start_stays_ignored`) runs on Linux alone.
14. **On Windows a program found on `PATH` is named with the ending in capitals** (`python.EXE`),
    as `PATHEXT` or Studio's own list writes it, and not as the file is named. It starts the same
    file. To name it as the folder does, the folder has to be read for it.
15. **On Windows in CI a test program of voxstrata-studio dies now and then of an access
    violation** (`0xc0000005`), before one of its tests has ended, so no test is named: `builder`
    in one run and `input` in another, of four runs. The same programs passed in the other runs.
    The workspace has no `unsafe` code, so they die in a library below it; the tests draw on
    WARP there, whose older release died the same way in the mesh kernels
    (`ci/windows/warp.ps1`). Nobody has seen where: it needs a Windows machine, or a job that
    keeps the dump of the program. Until then CI runs such a program once more
    ([ruling 59](#after-the-first-run-of-ci)).

## Small faults, still open

What the review of the whole branch found was fixed in one pass, and is not listed any more. These are
left, each with why.

**Documents and checks**

- One digit typed in a study with two tables of 40 321 points held the window for about 50 ms, one frame
  in 100 for more than 63 to 66 ms and the longest for 139 ms; its message came after 87 to 89 ms
  (median). See [the performance page](m3-performance.md#from-a-key-press-to-its-message). An edit now
  copies, compares and checks only the file it touches; this was not measured again.
- Of a key written twice in a file only the last is kept, without a word, as every reader of JSON does.
- A drag that ends where it began leaves a step of undo that changes nothing.
- A message past the 200 that are listed is counted, but its place cannot be asked for.
- Names in `voxel.neighborhoods` are typed, not chosen.
- The loop that follows a program Studio started is written three times (the model editor's service, a
  run, a mesh build), each with its own flag, its ring of lines and its wait. A fix in one has to be
  found in the other two by hand. Proposal: one followed process in `compute/src/process.rs`, which gives
  its lines and its end to a closure. It was not built in the pass of fixes, because it changes how all
  three end, and that needs its own tests with the real programs.

**The window**

- In a panel about 120 points wide the probe's text is cut at the edge. Not looked at in the pass.
- Long lines of the log scroll sideways in the narrow panel: rows of one height are what lets 5000 lines
  be laid out in sight only.
- After a reload the page offers a draft even when it equals the study shown.
- Some text fields (the address in Data, the start page, New run) have automatic ids. Read, not tried:
  nothing above them changes while one is typed in.
- The rule that drops words from a full status bar has no test. The bar is wrong for one frame when the
  service ends at the wrong moment.
- Rows that are laid from the right and hold one control, or words, are as they were: only rows of
  several buttons were turned (ruling 47).
- A file dialog of the page that a browser closes without telling leaves the window "not settled" for the
  tests. It draws nothing and blocks nothing. Every browser with WebGPU tells.

**Runs and meshes**

- With no study open, a run is not followed.
- The folder for a result on a server is remembered at the click, so a run the server refuses still counts
  as the last one there. It is forgotten when the window closes.
- About 15 places ask whether the target is a server; one state would be simpler. The fault this hid
  (ruling 43) is fixed, the places are as they were.
- Refusals of the engine that need its mathematics (overlapping triangles, a pressure on an inner tag)
  are found by the run only.

**The web**

- An edit less than a quarter of a second before the tab is closed is lost (2 s for a study over 4 MiB).
  [url.md](../url.md#a-study) says so now.
- Two tabs with one address share a draft; the last edit wins. A tab does not notice when another
  discards it.
- After save, edit, reload and restore, "Copy link" does not say that the address holds an older study.
- A check whose fault ends the worker is tried again in the page, where it would end the page.
- Drafts of a version with other fields are never deleted.
- Without the worker the page reads a supplied mesh itself, and only the native tests try its limits.
- The metadata of a store may be 32 MiB (64 before); the largest real one is 9.2 MiB.
- A run of `web-e2e` takes two free ports for its browser a moment before the browser binds them. Another
  program can take one in between; the run then fails at its first check. Chrome could choose the port
  itself (`--remote-debugging-port=0`), but chrome-devtools-axi starts the browser and has to be told the
  port before. Left as it is.
- Two runs of `web-e2e` at once take each other's pictures: a run removes the `e2e-*.png` of the run
  before from the folder they share.
- What a browser throws at a read of a store is said by its message, no longer as the program prints
  the value. No test: it is the page's code alone, and no check makes a browser throw there.
- The element's script takes its tests' stand-in only where it is a function (an element of the host page
  with that id was taken for it before). No test: the element's tests all run with the stand-in.
- A page that is not served safely says in the run panel that the end of a run's worker is not noticed
  there. It is said with the reason for one core and was not tried in a browser: such a page needs
  another machine.

**The model editor**

- A request that fails for another reason than its time is told as "does not answer".
- The host's own answers to a broken request (400, 431) lack its four security headers.
- The library that opens the browser writes the address with its one-time ticket to the debug log. Nothing
  collects that log today; keep it so.
- `python` and `/usr/bin/python` count as two programs. Files of early builds may name the folder Studio was
  started in.
- A host with a `_` in its name, or an IPv6 address, gets no `frame-src` limit (said in
  [url.md](../url.md)); see [For the owner to decide](#for-the-owner-to-decide).
- A frame the browser could not make is told in the pane now ("This browser made no frame for the model
  editor"), with the reason in the console. Tested with a stand-in frame; not seen in a browser.

**Tests**

- 13 picture tests fail when `VOXSTRATA_BIN` is set for the whole workspace: set it for the tests that need
  the simulator only.
- Not tested: the end of `main` and of the watchdog; an answer of the service over 256 MiB; a redirect of
  the service; a request body of exactly the limit; a body that stalls (408); an ignored proxy; a
  notification while the service is gone.
- Could fail by chance: tests of `model_editor.rs` that take a port another has just let go; three limits
  on the clock (`compose_service.rs`, `model_editor.rs`);
  `the_probe_follows_the_view_under_a_resting_pointer`, whose fault was fixed by reading and never seen
  again. One stand-in of `model_editor.rs` waits without a limit. None was seen to fail in this pass.
- `compose_service.rs` compares a count with itself. The engine's refusal "without uptake or release" is held
  only against the engine's source text.
- Not tested: the limit on the size of a store in a folder chosen in the page; the sentence "the browser
  asks nothing of such an address" (`compute/src/serve/web.rs`), which the check of the address before it
  leaves almost out of reach; a study that turns read-only while something of it is dragged.
- No picture shows the model editor's dialog in the smallest window.
- No picture shows the colours of volumes in 3D. The paths of Windows are tested on Unix only.
- For several parts the tests were written after the code (parts of the maps, the meshes, the web page).
  In the pass of fixes: the limit of a kept input of a run and the guard of a layout had no failing run
  before the fix, only a test that did not compile; the test that Escape after typing a program starts
  nothing passed as it was written; the window's report of where its keys go was written with its test.
- The example `write_voxels.rs` writes over an earlier store without removing it; the picture tests leave an
  empty folder in the temporary folder.

## For the owner to decide

- **The focus ring and the edge of a wrong field** have nearly the same red-orange in both themes. One of the
  two needs another colour.
- **The hint of an empty pane** is balanced over two lines and leaves a third of the pane empty.
- **The weight of text in the light theme**: [m3-open-decisions.md](m3-open-decisions.md).
- **Icons over the views in the light theme** have up to 9 % less ink than in the dark theme; words are
  made up for by a heavier cut, and the icon font has one weight in the program. Proposal: load the bold
  cut of the icon font for the icons over the views in the light theme. It makes the page's program
  larger, which is why it was not built.
- **Letters the fonts lack**, for example Chinese, are drawn as boxes. A font that has them adds megabytes
  to the page's program.
- **The colour bar of a field that is 0 everywhere** reads 0 to 0, which is true and says little.
- **An editor whose host a policy cannot name** (`my_host`, `[::1]`) is shown in the pane without the
  limit to its own origin, as [url.md](../url.md) says. Proposal: such an address gets the new tab only,
  and the paragraph in url.md goes. It was not built, because it takes the pane away from an editor that
  works today.
- **The real page of voxstrata-models in the web pane, with a ZIP downloaded from it, was tried by
  nobody.** It is the pane's one purpose. To try by hand: whether the service lets its page be shown in a
  frame at all, whether the page works in a `credentialless` frame (it starts without its storage on
  a page of a run or of a study, ruling 27), and whether Chrome lets the sandboxed frame start the download.
- **Whether the pane asks before it shows a link's editor.** A link `?editor=https://any.host/` puts that
  host's page beside the views under "Model editor" with no question. Decide whether a first "Show the
  editor of this host?" is wanted.
- **Whether a named, possibly remote, service may make Studio open any path of this machine as a store.**
  It only reads, and the design says so. Decide whether a path outside the folders Studio knows is asked
  about first.
- **Whether the window can be closed while a service that will not end is being stopped.** The dialog has
  no "Close now". Decide whether it gets one.
- **Whether a field under a question keeps the keyboard.** A question asks for the focus only where
  nothing has it; nobody tried it with a field in focus. Decide whether a question always takes it.
- **`open_dataset` names the server that is followed as the origin of a local store.** It is M2's.
  Decide whether a local store has an origin at all.
- **On Windows, a stop ends the process alone**, so what it started lives on (a launcher's Python, the
  service's simulation), and a Studio that is killed leaves its children on every system. Decide whether
  the workspace may hold the `unsafe` code, or a small helper program, that this needs (open item 1).
- **The one-time ticket is on the browser's command line for a moment**, where another user of the machine
  can read it. The service's own port asks no secret. Decide whether the service gets one.
- **A token goes over plain http to a server that is not on this machine**, as in M2. Decide whether
  Studio warns or refuses.
- **A run on this machine and a mesh build have no limit on the clock.** Decide whether one is wanted;
  the design leaves the stop to the user.
- **An answer of the service of up to 256 MiB is read into memory whole**, several times its size, up to
  16 at once. Decide whether the limit is lowered.
- **Two shader changes were read and not drawn**: the division of a tile's colour by its alpha, and the
  cut at the near plane for glyphs. Decide whether a picture of each is wanted.
- **A signal ends Studio without the question about unsaved changes, and a study on the desktop has no
  draft.** Both are rulings. Decide whether the desktop keeps drafts too.
- **After a ZIP is downloaded its draft is let go**, so a reload of a study from a folder or a ZIP shows
  nothing. Decide whether the page keeps such a study until another is opened.
- **Whether saving is durable on Windows** (a rename over an open file, the rights of a folder): not
  tried, no machine. Decide who tries it.
- **Whether the readers of a mesh and of a map hold indices and chunk names from outside to their
  bounds**, which the drawing relies on: no reviewer took it. Decide who reads `mesh_json::read` and
  `map::files_of` for it.
- **On a page that is not isolated the editor's frame is an ordinary one**, so the editor's cookies go
  along. Documented. Decide whether the frame is `credentialless` everywhere.
- **Hooks for tests are in the shipped page** (`window.studio.fail_kernel_pool`, `show_in_study` and
  others), as in M2. Decide whether a build for release leaves them out.
- **A browser's own error page in the frame counts as loaded**: a page cannot tell. Documented. Nothing to
  decide unless the service gets a way to say that it is there.
- **The 400 weight of body text and the font file that was made again**: a ruling. Decide from
  [m3-open-decisions.md](m3-open-decisions.md).
- **Ctrl in the guide where a Mac has Cmd**: nobody tried the desktop on a Mac. Decide who does.
- **The system's file dialog** was opened by hand in a window of its own and not from the fields that use
  it. Decide whether that is enough.
- **Whether the reader of a store should follow redirects without a token** (ruling 24): the reviewers
  agreed with it; it stays the owner's to confirm.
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
