# Studio's link

A link of Studio holds the whole view: the store, the variables of its panels and how each is
drawn, the time, the pinned points, the slice, the camera, the overlays and the theme. The page
writes it into its address as the view changes, so a reload shows the same view and the address
can be shared as it is. "Copy link" (beside Settings in the title bar, and in the command
palette) copies it, on the web as natively (a store in a directory of this machine has no web link: see
[Natively](#natively)).

```
https://…/voxstrata-studio/?store=http://host:8000/stores/lobule.zarr&p1.var=oxygen&p2.var=lactate&p2.view=3d&p2.mode=volume&time=2&pins=12.5,30,40;100,60,50&slice=y:40&cam=100,60,22.5,30,20,400
```

The link is read by one parser (`voxstrata_doc::query`, `Document::from_query` and
`Document::from_pairs`, or `Document::from_pairs_over` over a kind of store's defaults), and
written by one (`Document::to_query`, or `Document::to_query_over`). The
[`<voxstrata-studio>` element](#the-element) takes the same names and value types as
attributes.

## The rules

- Each name has one type of value. A switch is `1` or `0`; a list is separated by `,`; points
  are separated by `;`.
- A value at its default is left out, and so is a name whose value is empty. The defaults are
  those of the kind of store the link opens (see [Defaults of a kind of store](#defaults-of-a-kind-of-store)):
  the link keeps whatever the reader chose, and the defaults decide only what it leaves out.
- The names of a panel's settings start with its number: `p1.var=S&p2.var=P`. Panels are
  numbered from 1, and up to 16 are read. Gaps in the numbers close up, and an empty
  `pN.var=` keeps a panel of the store's first variable.
- A name given twice takes its last value.
- Names and values are escaped as a URL's query is (`%XX`, a space as `+` or `%20`). The
  characters `- _ . ~ : / , ; ! $ ' ( ) * @ ?` are written as they are, so addresses read
  cleanly.
- What Studio does not know is said in the window and left out of the address it writes. An
  unknown name is dropped. An unknown value is shown as the default, and the message names the
  value that was expected.
- A token never goes in the query (see [The token](#the-token)).

## The view

| Name | Value | Default |
| --- | --- | --- |
| `store` | The store: a URL, or a directory on this machine (natively). On the web an address relative to the page names a store of the page's own host (`store=examples/lobule-2d/result.zarr`, an example of Studio's site). It is a result (result/4, result/5) or a geometry (geometry/1). The address of a server, rather than a store, lists that server's stores. A store URL's own query (a presigned URL's) is part of it, sent with each of its files, and is escaped in the link. | none |
| `server` | A server (`voxstrata serve`) whose stores and runs the window lists. With `store`: the server whose list the store was opened from (an address which answered as no server is not named). The window shows its list (asking for its token where the tab has none), then the store, and Back goes to the list. | none |
| `geometry` | A geometry store (geometry/1) drawn over the store, in its um frame. Without a store, the geometry alone is the store. | none |
| `slide` | An OME-Zarr slide drawn under the store, in its slide frame. | none |
| `builder` | A study to edit (see [A study](#a-study)), by its `study.json`: on the web an `http` or `https` address, natively a path. It may stand with `store`: the study is shown, and the store beside it. Opening a link starts no run. | none |
| `time` | The time shown, in seconds. The nearest time of the store is shown (the earlier of two that are as near), clamped to the first and last: an output time or, of a store with a movie (`voxel.movie`), one of its movie times. While playing, the link keeps the time at which playback last rested. A store still being written opens at its last written time, so its link holds `time=0` where the first is shown. | of voxels, the time at which their first variable is the largest; else the first time (of a store still being written: its last written) |
| `pins` | The pinned points, `x,y` or `x,y,z` in um, separated by `;`. At most 8 are kept. | none |
| `slice` | The slice: the axis shown, `x`, `y` or `z`, with `:position` (um) after it or not, then the other axes' positions, `axis:position`, separated by `,`: `slice=y:40,x:12.5,z:-3`. Each axis keeps its own position. | `z`, each axis at its middle |
| `frame` | How the 2D panels frame the slice: `cx,cy,um_per_point`. | fitted |
| `cam` | The 3D camera: `tx,ty,tz,yaw,pitch,distance`, with the target in um, the angles in degrees and the distance > 0. It is written only once the camera has been moved, and a link's camera is kept for the store it comes with. | fitted to the view's shape: a camera nobody moved is fitted again whenever the view changes its shape, so a window of the same size shows the same picture |
| `clip` | Whether the 3D cutaway is clipped by the slice: `1` or `0`. | `1` |
| `side` | The side of the slice that is cut away: `below` or `above`. | `below` |
| `tissue.opacity` | The tissue's opacity, from 0 to 1. | `1` |
| `volume.opacity` | Where in the colour range the volume view's opacity starts and where it is full, `from,full`: two shares from 0 to 1, the first below the second. | `0.04,0.9` |
| `volume.density` | The opacity of a voxel where it is full, above 0 and at most 1. | the store's own (by its size) |
| `volume.projection` | How the rays make the volume view's picture: `composite`, or `maximum` (the largest value along each). | `composite` |
| `volume.step` | The rays' step in voxels, from 0.25 to 2. | `0.5` |
| `volume.moving` | The volume while the camera moves: `adaptive` (as fine as the frame budget allows) or `full`. | `adaptive` |
| `vessels.trees` | The vessel trees shown, by name (`none`: none). | all |
| `vessels.opacity` | The vessels' opacity, from 0 to 1. | `1` |
| `vessels.whole` | Whether the trees are drawn whole, rather than cut by the store's box: `1` or `0`. | `0` |
| `geometry.shown` | Whether the geometry is drawn: `1` or `0`. | `1` |
| `slide.shown` | Whether the slide is drawn: `1` or `0`. | `1` |
| `slide.opacity` | The slide's opacity, from 0 to 1. | `1` |
| `slide.data` | The opacity of the data over a slide which shows, from 0 to 1: the slide shows through. Without a slide the data has its own opacity. | `0.6` |
| `data.shown` | Whether the data is drawn (the volume, the mesh or the raster of each panel): `1` or `0`. | `1` |
| `bounds.shown` | Whether the store's bounds are drawn: `1` or `0`. | `1` |
| `geometry.areas` | Whether the geometry's areas are `filled` or `outlined`. | filled where nothing is drawn under them, outlined over data |
| `totals` | The totals plotted over time, by their names in the store, in the order of their letters (`glucose.balance,,glucose.amount.cells`: the second letter free); `none` for none. A name the store does not have is left out. | the store's first ones |
| `loop` | Whether playback loops: `1` or `0`. | `1` |
| `speed` | Output times per second while playing (> 0). A store with a movie plays in the time it simulates: the speed is the movie's shortest steps per second, and a longer step between two movie times takes as much longer. | `2` |
| `autoplay` | Whether playback starts by itself, looping, once the store has two times. It never starts by itself when the reader asked the system for reduced motion. | `0` |
| `theme` | `light`, `dark` or `contrast`. | the system's |
| `budget` | The GPU atlas of the bricks, in MiB (> 0). A new budget makes the atlas again, its bricks read again. | the device's own (by its kind; on the web at most 512) |
| `scene` | A run in the browser (see [A run in the browser](#a-run-in-the-browser)) of the lobule demo: `lobule2d` (the lobule in 2D, of the `lobule.*`), `slab3d` (a slab of one lobule 75 um high, in 3D) or `slab3d150` (150 um high); or of the HCC demo: `hcc` (a tumour in a box of liver voxels, see [The HCC demo](#the-hcc-demo)). Beside a store or a server, which opens alone, and beside a `builder` it is said and left out. | none |
| `workers` | For a run in the browser: the kernel workers of its pool, 0 to 256; the run is on one core more (its own worker computes too), so `workers=0` runs on one core. | the machine's cores, less one |
| `lobule.*` | The lobule demo's inputs (`scene=lobule2d`; a slab's lobule is fixed, so a slab takes `lobule.minutes` alone): see [A run in the browser](#a-run-in-the-browser). On another page they are said and left out. | the demo's |
| `hcc.*` | The HCC demo's inputs (`scene=hcc`): see [The HCC demo](#the-hcc-demo). On another page they are said and left out. | the demo's |

## A panel

Each name follows the panel's `pN.`.

| Name | Value | Default |
| --- | --- | --- |
| `var` | The variable, by its name or a prefix of it. | the store's first |
| `view` | `2d` or `3d`. | `2d` |
| `mode` | The 3D mode: `cutaway`, `iso` or `volume`. | `cutaway` |
| `map` | The colormap: `viridis`, `cividis`, `magma`, `diverging` or `grey`. An image of states (whose store names its categories) is drawn in the categorical map whatever the panel's, and only it: the categorical map is neither offered for a measure nor named by a link. | `viridis` |
| `range` | The colour range: `all` (over all times), `time` (this time) or `lo,hi`. | `all` |
| `scale` | `linear` or `log`. | the image's own: `log` where most of its values span more than three decades, else `linear` |
| `iso` | Up to 3 iso levels, each a number, `off`, or empty for one of the store's own: `iso=,0.5,off`. | the store's own |
| `edges` | Whether the edges are drawn: `1` or `0`. | the store's own |
| `tags` | The tags shown, by name (`none`: none). | all |
| `vectors` | `velocity`, `flux:<field>` or `off`. | `off` |
| `lines.pressure` | The pressure lines: `1` or `0`. | `0` |
| `lines.flow` | The flow lines: `1` or `0`. | `0` |
| `arrows` | The flow arrows: `1` or `0`. | `0` |
| `arrows.opacity` | The arrows' opacity, from 0 to 1. | `1` |
| `vessels` | How the vessels are drawn: `tubes`, `lines` or `off`. | `tubes` |
| `vessels.colour` | What colours the vessels: `lumen` or `tree`. | `lumen` |

A variable the store does not have is said, and its panel is left out. The message names the
panel by the number the link gave it (`p3.var=nope`), before gaps close up.

## Defaults of a kind of store

A link leaves out what is at the defaults of the kind of store it opens, and the same link read
over those defaults gives the same view:

| Kind | Defaults that differ |
| --- | --- |
| A result, or a geometry with rasters | none: those of the tables above |
| A 3D geometry with no raster | each panel `view=3d`; `clip=0` |
| A run in the browser of a slab (`scene=slab3d`, `slab3d150`) or of the HCC demo (`scene=hcc`) | each panel `view=3d` |

So a 3D geometry shown alone opens in 3D, unclipped, and its link does not repeat that; a link
of it in 2D or clipped says `p1.view=2d` or `clip=1`.

## What is said

The window says what a link held that it could not take, for a few seconds, in words such as
these:

- The link's p1.mode=wavy is not cutaway, iso or volume, so the cutaway is shown.
- The link's colour is not a setting Studio knows, so it is left out.
- The link's p2.var=nope is not a variable of this store, so its panel is left out.
- The link pins 9 points and Studio pins at most 8, so the last 1 is left out.
- The link's panel 17 is past the 16 panels Studio shows, so it is left out.
- The link's budget=abc is not a whole number of MiB above 0, so the device's own budget is
  used.
- The link's hcc.dose and hcc.grid are the HCC demo's inputs (scene=hcc), so they are left out.

## The token

A store behind `voxstrata serve` is read with a token. The token goes only in the link's
fragment, which is never sent to a server: `…?store=http://host:8000/stores/a.zarr#token=…`.
The page takes the token out of its address as it starts, and keeps it for the tab in its
entry of the history (`history.state.token`). A reload, Back or Forward reads the store with
it again. The token never appears in the query, the address bar, "Copy link" or a shared link.
A token in the query is said and left out. Natively, the token comes from the link's fragment
or from `VOXSTRATA_TOKEN`.

### Where a token goes

A token is the token of one server: the server of the link's `server`, else the server its
`store` is under (`<server>g/<generation>/stores/<store>` or `<server>stores/<store>`, the server
under any path), else the store's host. It is sent with requests to that server, under its path,
and with no other request:

- A `geometry`, a `slide` or a second store on another host (another scheme, name or port) is
  read without it, whether the link names it, the reader types its address, or a server's list
  points there. A server which asks for a token of its own shows its prompt, and that token is
  again its own.
- A redirect is followed without it. In a browser a request which carries a token follows no
  redirect at all (a page cannot see where one leads), and Studio says that the server sends
  its reader on to another address.
- A token kept for the tab is kept with its server (`history.state.token` and `tokenFor`): a
  reload reads only that server with it, whatever the address names by then.
- A token typed at a prompt is the token of the server which asked.

The window holds one token a server. What is read asks for the token of its own address and
gets none for any other, so the rule does not depend on which part of Studio reads.

A token typed at a server's prompt is kept for the tab the same way, once the server takes it,
and never goes in the address. A link of a store and its server (`store=…&server=…`) opens the
server's list first. Where the tab has no token, the server asks for it, and the store opens
once it is typed. The store waits for the server to answer what it is: while the server is
down, the list says so and offers Retry, and the store opens once the server answers again.
The address keeps the link meanwhile. A reload never fails: with no token it asks again. A
store of a server (its address `<server>g/<generation>/stores/<store>` or
`<server>stores/<store>`, the server under any path) which cannot be opened by itself shows
that server's list, which asks for its token or says why the store does not open. A store of
no server known says why it does not open.

## The address

The page rewrites its address with `history.replaceState`, so the history gains no entries,
and its state (the token) is kept. The address is rewritten at most four times a second, and
not while a pointer is down (a camera or slider drag writes once, at its end). It is also not
rewritten while the link's own work is still under way: its points being located, its geometry or slide being opened, or the values being read
for a range the session fixes. Until the values arrive, the panel shows its default range, and
neither the address nor "Copy link" holds anything but values. A read that fails lets the
address go, with the default range. While a link's store waits for its server, the address is
the link.

## Opening

A link that names nothing shows a form that opens a store or a server by its address. The same
form shows, with the reason, where a store does not open: it is not there, its server does not
answer, or the server does not let the page read it. A store whose server asks for a token shows
that server's list, which asks for it.

**Open folder** opens a store in a folder of the machine: natively, and in a browser that has
the File System Access API (Chrome, Edge). No link can name a folder chosen in a browser, so the
address leaves the store out, and a reload asks for the folder again.

A store that `voxstrata serve` serves again after its run was made again has a new address. An
old link opens the store at its new one, which the address then names.

### What a server of a store needs

A store is read by ranges of its files, so its server answers a `Range` request with 206 and
`Content-Range`. A server that takes no range counted from a file's end (`bytes=-N`) works too:
Studio then learns the file's length first. A token goes only to the server it was given for
([Where a token goes](#where-a-token-goes)); without one, no `Authorization` header is sent. A store on another origin than the page needs a
CORS rule on its host: for the page's origin, the methods `GET` and `HEAD` and the header `Range`
(and `Authorization` with a token), exposing `Content-Range`, `Content-Length`,
`Content-Encoding` and `ETag`. A bucket on S3 also needs `s3:ListBucket`, else it answers 403,
not 404, for a file that is not there.

## The page's options

These names belong to the page, not to the view. They are kept in its address beside the link:

- `render=main` draws the panels on the page's thread, not in a render worker.
- `synthetic=<edge>` shows a synthetic field of that edge, where the link opens no store. (An
  element without a store shows one of 256.)
- `coi=0` leaves the page as the server sends it, not cross-origin isolated: a run is on one core.
  It is Studio's page's alone: an element does not take it.
- `editor=https://…/` shows the page of a model editor ([builder.md](builder.md#the-model-editor))
  in a pane beside the views, or in a tab where the window is too narrow for both. It is Studio's page's alone, as `coi` is, and stays
  in the page's address (percent-encode an `&` or `#` in it):
  - **Which addresses.** `http` and `https`, without a user name or password. On an `https` page
    an `http` address only of this machine (`localhost`, `127.0.0.1`, `[::1]`). Not one of
    Studio's own origin, whose page could undo its sandbox. A refused address is said, and left
    out of the page's address.
  - **A study comes as its ZIP.** The editor downloads the Study ZIP, and "Open a ZIP" in the pane
    opens it in the builder. Studio sends the editor nothing and reads no message of it.
  - **The frame** is in a sandbox and gets no referrer. It is loaded once, when the pane is first in
    sight, and hidden while a dialog, a menu or the palette is open. "Open in a new tab" is in the
    pane's header. An editor that has not answered after 20 seconds is said, with its address. One
    whose service does not run (a refused connection), or whose server forbids frames
    (`X-Frame-Options`, `frame-ancestors`), shows the browser's own error in the pane: a page
    cannot tell that from an editor, and the new tab is the way on.
  - **One origin.** The page's policy (`Content-Security-Policy: frame-src`, set before the frame is
    made) lets the frame show the address's own origin alone, http also led on to https. A redirect
    or a link to any other host or port, Studio's own included, is not asked for: the pane says that
    the editor leads on, and offers the new tab. The policy matters for Studio's own origin, because
    the sandbox does not protect there: with `allow-scripts` and `allow-same-origin` a page of that
    origin could reach into Studio's page, take off its sandbox and read what the browser keeps
    for Studio. A policy can name only a host of letters, digits, `-` and single dots. One with
    another character (`my_host`), or an IPv6 address (`[::1]`), is shown without a policy: if that
    editor leads on to a page of a third host, the pane shows it; if it leads on to Studio's origin,
    the frame is taken away only once that page has loaded, and its scripts may have run. Give such
    an editor by another name of its host, or by its IPv4 address (`127.0.0.1`).
  - **On an isolated page** (one of a run or of a study, see
    [below](#a-run-in-the-browser)) the frame is `credentialless`: the editor starts without the
    cookies and the storage the browser keeps for its host, so a sign-in there is not known here. A
    browser without such frames says so and offers the new tab. On a page that is not isolated
    (one that shows a store or the editor alone, and every page with `coi=0`) the frame is an
    ordinary one and the editor is the one the browser knows.
    A frame the browser could not make is said as that, with the new tab as the way on.

## A study

`?builder=https://…/study.json` opens a study to edit it ([builder.md](builder.md) is the guide to
editing and running one; here is what the link does). The page reads the study, the scene it
names, and the files they name (a cell model, a mesh, maps), by their paths from the study:

- **Nothing goes along.** The study's server gets no token and no cookies of the reader. One that
  answers 401 is not asked again: "The study needs a sign-in: download it and open it as a ZIP."
- **One server, one folder.** A path that leads to another server or out of the study's folder, an
  absolute path, and one with a backslash are not read; the study's check names each of them. A
  redirect is not followed, wherever it leads: no other server hears of it, and the study or the
  file is refused with a sentence. Give the address the study is at.
- **Limits.** A study and a scene hold at most 32 MiB each, a cell model 16 MiB, the files together
  512 MiB and 1000 files. The files of a map are found by its metadata, of at most 1 MiB; a folder of
  vessels is not read from a server, which does not list it.
- **CORS.** A server on another origin has to allow the page to read, as for a store (see
  [What a server of a store needs](#what-a-server-of-a-store-needs)).

Without a link the page opens a study from a ZIP archive, and in Chrome and Edge from a folder. Of
several studies in it (`study.json` at its root is taken alone) the reader chooses one.

A page has no disk: Save downloads `<name>.zip` with the study, its scene and its files, by their
paths from the study. An absolute path is written there as the name of its file, which the message
says. The same study is the same archive, byte for byte, and it opens again as the same.

What is not saved is kept as a draft in the browser (its IndexedDB): a quarter of a second after the
last edit, or 2 s where the study's files are more than 4 MiB. What was edited since is written down
as the page is left (in the tab's `sessionStorage`), so an edit is there after a reload at any
moment; where it cannot be written down, the browser asks whether to leave. That note lasts as long
as its tab: an edit made less than a quarter of a second (2 s for the larger studies) before the tab
is closed is lost. After a reload the page
offers "Restore the study <name> of <time>" and "Discard", the newest draft first and then the next.
An offer stays until it is answered, also while another study is edited. The page keeps the five
newest drafts for each address it is served at. A study of more than 64 MiB with its files has no
draft, and saving it lets the draft go. An element keeps none.

A link names a study only where others can open it. The link of a study from an address holds that
address, without the changes made since; one from an archive, a folder or a new one is in no link.
"Copy link" says both. While a study that no link names is open, the page's address holds a bare
`builder`, which opens nothing: it only says that the page is one of a study, so that it is made
cross-origin isolated when it is loaded ([A run in the browser](#a-run-in-the-browser)). "Copy link"
leaves it out.

In Build mode Ctrl+S, Ctrl+Z, Ctrl+Shift+Z, Ctrl+B, Ctrl+I, Ctrl+J and Ctrl+K (Cmd on a Mac) are
Studio's in a browser as well: the browser does not do what it does with them elsewhere.

## A run in the browser

`?scene=lobule2d` (or `slab3d`, `slab3d150`) opens the lobule demo: a study of voxstrata's live
inputs, which the page holds beside its engine, edited as any [study](#a-study) is. The start page
lists the demos too. Run computes it in the browser: voxstrata's live API (`@voxstrata/wasm`, of the
voxstrata tag the workspace pins) in a worker of the page. The demo's form is shown first. It holds
the scene, the lobule's values (radius, rings, jitter, seed, the central and portal veins' radii),
the mesh's sizes at the walls and inside, and the duration in minutes, with an output each minute.
These are values of the study and of its scene: an edit is undone as any other, and shows in the
forms of the study's parts too. A slab's lobule is fixed. The cores are chosen under Run, where the
run says how far it is, its mesh, the cores it is on, and the time its cells and its transport took.

Each input of the form is a name of the link, written in the page's address while it is away
from the demo's default, so that a reload (or the link copied) runs the same; a value of a link out
of bounds is said, and the default used:

| Name | Value | Default |
|---|---|---|
| `lobule.radius` | The lobule's radius, whole um, 100 to 600. | `300` |
| `lobule.rings` | The rings of neighbouring lobules, 0 to 4. | `0` |
| `lobule.jitter` | How far the veins are moved, a fraction of the radius to a hundredth, 0 to 0.25. | `0` |
| `lobule.seed` | The seed of the jitter, 0 to 9999. | `0` |
| `lobule.central` | The central vein's radius, whole um, 1 to 200. | `30` |
| `lobule.portal` | The portal veins' radius, whole um, 1 to 200. | `25` |
| `lobule.wall` | The mesh's element size at the veins' walls, whole um, 2 to 100. | `8` |
| `lobule.interior` | The mesh's element size inside, whole um, 2 to 200. | `30` |
| `lobule.minutes` | The time simulated, whole minutes, 1 to 1440 (a slab's too). | `30` |

The lobule's own (all but `lobule.minutes`) are the 2D lobule's: a slab's page says them and
leaves them out.

The study takes more than these names hold: a radius of 250.5 um, an output every 30 s, another
diffusion. The link then says so ("The link does not hold every change made here", and as it is
copied): it names the inputs it can, and "Save the study" downloads the whole.

A demo that was edited is a study with changes that are not saved, also where its link holds them all:
what would replace it asks first, and the browser keeps its draft, which restores as the demo.

The run's store opens with its first output time, and the view follows it as its output times come:
the time bar fills, the newest time is shown (until the reader goes back to an earlier one), and
a pinned point's course grows. Stop ends the run and keeps the times computed; a stop while
voxstrata loads ends it with nothing. An error of voxstrata is shown with its message, and a new
run may start, as may one after an error which came once times were computed (those stay). The
store is held in the page's memory, at most 1 GiB of output times (the web's host budget): a run
which would keep more is refused once its mesh is made, with what to change. A run which ends,
fails or is refused ends its worker and its kernel workers. Leaving the page (or taking the
element out of its page) stops the run, and its times go with it. The totals show each field's
amount in mol and what flows in of the first (the substrate) through the portal veins, a dash
before the first output time.

The run's kernel workers need a cross-origin isolated page. Studio's page is made one by its
service worker (`coi.js`), which it registers and then loads once more, the first time a browser
opens it: for a run (`scene`), for a study (`builder`), and for every page that names none of
`store`, `server`, `synthetic` and `editor`, which is where a study is begun or opened from a ZIP
archive or a folder. A page that was opened to show a store or the model editor alone is left as its
host sends it. A study opened on such a page
runs on one core, and the panel says what helps: save the study, reload the page (its address holds
`builder` since the study was opened, so it is isolated now) and open the study again.
The service worker answers only the navigation to a page it isolates and the scripts of its workers; every other request
(a store's or a slide's reads of ranges) passes it by as if it were not there. Where the page
cannot be isolated (`coi=0`, a page not served over https or from this machine, a browser without
service workers, a service worker which did not start, or a pool which did not start), the run is on
one core and the panel says why; a pool which did not start is tried again by the next run. A page
that is not served safely has no way either to hear that a run's worker died: such a run says that
it is running until Stop. An element runs with its page's isolation:
it never isolates its page itself.

## The HCC demo

`?scene=hcc` runs the HCC demo in the browser: a tumour of hepatocellular carcinoma in a box of
liver 3 mm a side, given lenvatinib through its inlet face (x = 0), simulated by voxstrata's voxel
engine (`createVoxelSimulation`) in the run's worker. The panel holds its form, each input a
name of the link (a value out of bounds is said, and the default used); the page's address
holds the form's values as they change, so a reload runs the same inputs:

| Name | Value | Default |
| --- | --- | --- |
| `hcc.model` | `exclusive` (one cell or state per voxel, its lineage and its events) or `continuous` (the share of each population in each voxel). | `exclusive` |
| `hcc.grid` | The voxels a side: 10, 15, 20, 25, 30, 40, 50 or 60 (voxels of 300 to 50 um). | `20` |
| `hcc.axes` | The tumour's semi-axes along x, y and z, um, each 50 to 1500: `600,400,500`. | `600,400,500` |
| `hcc.rotation` | The tumour's rotation about x, then y, then z, degrees, each -180 to 180. | `0,0,30` |
| `hcc.dose` | The lenvatinib at the inlet face, nM, 0 to 40 (`0`: a control without drug). | `4` |
| `hcc.flow` | How the drug comes: `convection` (with the fluid, by the inlet's pressure) or `diffusion`. | `convection` |
| `hcc.pressure` | The inlet's pressure with convection, Pa, 0 to 200. | `60` |
| `hcc.days` | The time simulated, whole days, 1 to 168. | `28` |
| `hcc.seed` | The seed of the exclusive model's events, 0 to 4294967295. | `42` |
| `hcc.events` | The interval of the exclusive model's events, min: 15, 30, 60, 120, 180 or 360. | `60` |
| `hcc.init` | How the exclusive model's tumour starts: `burden` (the study's share of tumour cells) or `dense` (every voxel of the ellipsoid). | `burden` |
| `hcc.memory` | The engine's memory limit, MiB: 128, 256, 512, 1024, 2048 or 4096 (see below). | `1024` |
| `hcc.keep` | The result's memory limit, MiB: 64, 128, 256, 512 or 1024 (at most the page's 1 GiB). | `1024` |

The engine's memory is its wasm memory's maximum (`memory.maximumPages`, of 64 KiB). The bundle
takes any number of pages from 1 to 65536 and lists no limits of its own, so the form offers the
powers of two from 128 MiB to 4096 MiB, wasm32's whole address space: a list keeps the link's
values few, and a step of the form a doubling. Both
limits are clamped to what the page holds: the form offers only those within the page's budget
of output times (1 GiB on the web), a run asks for at most that and never for more than wasm32's
65536 pages. A link's larger one is shown and run at the largest within it, with a note saying
so, and the address then names the limit run.

The exclusive model writes an output time at 0, 6 h and each day; the continuous model those of
its study up to the duration. The page reads the bundle's study and scene (`live/hcc/`) and makes
the run of the form: the box at the grid's voxel size, the dose and the pressure at the inlet, the
duration and the output times, the tumour's ellipsoid, the events' seed and interval. The run's
store is a `result/5` store in the page's memory (each output time written whole as the worker
posts it, so a run stopped between two of its messages keeps every time it posted); it opens in
3D as its first time is set up and follows the run as the lobule's does. Its images are the
drug, the pressure and the fluid's velocity, the cells' outputs and the drug's flux; the
exclusive model's tissue states (`cells.state`: liver, sensitive tumour, resistant tumour, dead,
cleared) are an image of categories (the attribute `categories` of its group names them), drawn
in the categorical map, each state its own colour, named in a key in place of the colour bar and
by the probe. Besides the run's phases, the panel says the engine's memory and its limit, the
cell model's groups, and the voxels in each state with the events so far. A run whose output
times would take more than the result's limit, or the page's 1 GiB, is refused as soon as it is
planned, before its worker starts, saying what to change. A failure says what to do about it:
the demo's files which could not be read, reload the page; the run's worker which failed, run it
again; the engine out of its memory, raise its limit or choose a smaller grid; another error of
voxstrata's, change the inputs.

Download ZIP saves the run's store, `result.zarr/`, once a time is computed and the run is not
going: its images, the exclusive model's lineage exactly as uint32 (`diagnostics/clone`,
`parent`, `cell_id`: the float32 images are exact only below 2^24), each output time's events,
balance and states (`diagnostics/events/<t>.json`), and the inputs: the scene, the study, the
cell model and the composition the run read, the study as the engine resolved it
(`study.resolved.json`), the limits asked for (`resources.json`) and what the run took
(`runtime.json`: its status, threads, memory, output times, events and phases). The archive is
saved through the page (a `Blob` and a link's `download`), never touching its address or its
history, in an element as in the page. The `Blob` is made of pieces of at most 8 MiB, each
copied out of the page's memory and into the browser's at once, so that saving holds about one
copy of the archive besides the run's store.

## The element

Another page (a docs page) shows Studio with the `<voxstrata-studio>` element, which
`element.js` (beside the web app) defines:

```html
<script type="module" src="https://…/voxstrata-studio/element.js"></script>
<voxstrata-studio store="http://host:8000/stores/lobule.zarr" p1.var="oxygen" time="2">
</voxstrata-studio>
```

- **Attributes** are the link's names and values, read by the same parser. The page's own
  attributes (`id`, `class`, `style`, `hidden`, `data-*`, `aria-*`, ...) are left alone: a
  change of them leaves the view as the reader set it. What Studio does not know is said in the
  element's `error` event and in the console, in the words of [What is said](#what-is-said)
  with "The element's" for "The link's", and left out. A change of Studio's attributes shows
  their view, in place for the store shown (on a run's page, the `lobule.*` and `hcc.*` changed
  are the next run's inputs, the reader's other edits of the form kept; a run going keeps its
  own, and a change made while it goes is taken as it ends); another store starts the element
  anew, as does a change of an element that could not start (a store corrected). A name added
  later that Studio does not know is said as the element next starts. `render` and `synthetic` are the
  element's options, as they are the page's (`coi` is not: the page's isolation is the page's).
- **Events** (they do not bubble): `change`, once the view is first shown and on each change of
  it (as often as the page's address would be written), with `detail.query` (the link's query,
  without `?`) and `detail.document` (the view's document); `open`, for each store opened, with
  `detail.store`, `detail.name` and `detail.format`; `error`, for each warning and error (told
  once while it shows, and again where it happens again), with `detail.message` and
  `detail.kind` (`warning` or `error`).
- **The address is the page's.** Studio's code never reads or writes its page's address or
  history; the page follows the view through `change`. (eframe, which runs Studio's window,
  reads `location` for its own information and listens to `hashchange` and `popstate`; it never
  writes them.) `cargo xtask check-deps` holds every module of `voxstrata-studio-web` but the
  full page's, and `element.js`, to this. "Copy link" in the element copies the link of
  Studio's own page, beside `element.js`.
- **The focus is the page's.** An element starting (or starting anew) leaves the page's focus
  where it is; the reader gives it the focus by a click in it or a Tab, also while it starts.
- **The wheel** over an element scrolls the page. It zooms Studio's view with Ctrl held (Cmd on
  a Mac), by a pinch, or once the reader clicked the element, until the focus leaves it; the
  wheel alone over it says so: "Hold Ctrl and scroll to zoom, or click the figure first."
  The page's own wheel listeners see a wheel over the element in their capture phase only:
  the element stops it on its way in when it is the page's (the browser still scrolls the
  page), and Studio stops it when it zooms, so it never bubbles out of the element.
- **The token** of a locked store is the element's `token` property, set by the page's script
  (also before `element.js` defines the element: the element takes it as it is defined). It is
  never an attribute (a page's markup is read by anyone who reads the page; a `token` attribute
  is said and left out), never in an event, never in a link copied and never in the console. A
  token typed at a server's prompt in the element is kept in its `token`, for the server which
  took it.

  A token the page sets is bound to one server and goes to no other host
  ([Where a token goes](#where-a-token-goes)). The binding is made as the page sets things,
  from the element's attributes of that moment, never from what the element shows later:
  - `token` is set and the attributes name a server: it is that server's. They name it by
    `server`, else by `store`, else by `geometry`.
  - `token` is set and they name none: it is bound to no server and sent nowhere, until the
    first change of `store`, `server` or `geometry` which names a server. It is bound to that
    one as the change is made. A store set after it, also before Studio's code has loaded, is
    read without the token.
  - An address relative to the page names the page's own host (resolved against the
    document's base address).
  - The binding stays: a `store` the page changes to another host, a store the reader types,
    an element taken out of the page and put back are read without the token.
  - Setting `token` again, also to the value it has, drops the binding and binds anew by the
    attributes of that moment. `token = null` drops the token and its binding.

  So a page sets `token` after the attributes it belongs to, and a page which moves its element
  to another server sets `token` again after them. An element in the page's markup has all its
  attributes as `element.js` defines it: a token set before that (by an inline script) is
  bound by them together, `server`, else `store`, else `geometry`, whatever their order in the
  markup.

  After a token set early, wait for `customElements.whenDefined("voxstrata-studio")` before
  changing `store`, `server` or `geometry` to another host. The element sees only the attributes
  it has as it is defined, so a token set before such a change would be bound to the other host
  and sent there.
- **Its size:** the element is a block as wide as its container; where the page fits it to its
  content (a float, an inline block, a centred flex row), it is 640 px wide, at most the
  window's width less 64 px (so it fits a phone's column), and a flex row narrower than that
  narrows it. In a fitted wrapper in a column narrower than the window less 64 px, give it a
  width of its own. Its height is the page's CSS, else 16 by 10 of its width and at least
  480 px, what Studio's bars and a panel take. Its canvas follows the element's own size. Hidden (`hidden`, a closed
  `<details>`, `display: none`), it draws nothing until it is shown.
- **Its theme:** the page's `color-scheme` where the element is (light or dark; the system's
  where the page offers both, or says none), unless its `theme` attribute names one. It follows
  the scheme as the page changes it on any element the element is in, by a stylesheet in the
  page's `<head>`, or as the system's changes.
- **Several on a page:** each element has a wasm instance, a canvas and workers of its own (at
  most 4 decode workers), so one that fails leaves the others drawing. Its memory budgets are
  its own too: its GPU atlas (the device's own budget, on the web at most 512 MiB, or its
  `budget` attribute), its slides' tiles and its host cache of chunks read (up to 1 GiB on the
  web), so several elements on a page take several times the memory; a page of many elements
  gives each a smaller `budget`. Taken out of its page, or in a page left for the
  back/forward cache, an element lets its workers and its device go; put back, or shown again,
  it starts anew and shows the view it showed last. Its wasm instance is kept for the next
  element, which starts in it as in a new one.

## Natively

`voxstrata-studio '<link>'` opens a link (one "Copy link" gave, or only its query
`'?store=…&p1.var=…'`). A link is the query, starting with `?`; Studio's page; or the URL of
any page (served elsewhere, by `cargo xtask web --serve`, without its last `/`) whose query
holds Studio's names alone. `voxstrata-studio <store> [<field>]` still opens a store by itself,
and a store URL with a query of its own (a presigned URL, its path that of a store) is a store,
not a link, whatever the names of its query. An address whose query holds other names is a
server's.

A store, a geometry or a slide in a directory of this machine, or a study in a file of it, has no
web link: no page can
read it. "Copy link" of such a view copies the query alone (`?store=/abs/path/run.zarr&…`), and
says which of them is local and how to open it: "The link of this view is copied. Its geometry
is a directory on this machine, so no web page can open it: paste it in quotes after
voxstrata-studio in a terminal on this machine." A view of URLs alone copies the web page's
link, as on the web.

`builder` is a path natively. An address there is said and left out: download the study, and open its
file. The start window offers the last five studies that were opened or saved, the newest as
"Continue with <name>"; opening one starts nothing.

## The session

Some choices go with the reader from one store to the next (opened from a server's list): the
looping, the speed, the edges, and each variable's colormap, range mode and scale. A fixed
range starts again from the new store's values, once they are read. A value the new store's
link gives wins. A panel's settings start from the defaults when its variable is added again.
A camera is kept only for the store it came with: another store opens fitted.
