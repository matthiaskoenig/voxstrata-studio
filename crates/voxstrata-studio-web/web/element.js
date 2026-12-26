// <voxstrata-studio>: Voxstrata Studio in a page of its own choosing (a docs page), as a custom
// element. A page loads it with <script type="module" src=".../element.js">, beside the wasm and
// the workers' scripts of `cargo xtask web`.
//
//   <voxstrata-studio store="https://host/stores/run/result.zarr" p1.var="oxygen" time="60">
//   </voxstrata-studio>
//
// Attributes: the names and values of Studio's link (docs/url.md), read by its parser; the
// page's own (id, class, style, hidden, data-*, aria-*, ...) are left alone, and a change of them
// leaves the view as the reader set it. What Studio does not know is said in an `error` event
// and in the console, and left out. A change of Studio's attributes shows their view: in place
// for the store shown, else Studio starts anew (also where it could not start before).
//
// Properties: `token`, the bearer token of `voxstrata serve` for a locked store. It is never an
// attribute (the page's markup is read by anyone who reads the page), never in an event, never
// in a link copied and never in the console; a token typed at a server's prompt in the element
// is kept in it. A token set before this script defined the element (an inline script of the
// page) is taken as the element is defined. A token the page sets is bound to one server and
// goes to no other host: the server its attributes name as it is set (`server`, else `store`'s,
// else `geometry`'s; an address relative to the page is the page's own host), and where they
// name none, the first server a later change of them names, as that change is made. It stays
// that server's until the page sets `token` again (also to the value it has), which binds it
// anew by the attributes of that moment; `token = null` drops it. So: set `token` after the
// attributes it belongs to, and set it again after moving the element to another server.
//
// Events (not bubbling): `change` once the view is first shown and on each change of it, its
// detail `{ query, document }` (the query of its link, as Studio's page would hold it in its
// address, and the view's document); `open` for each store opened, `{ store, name, format }`;
// `error` for each warning and error, `{ message, kind }` (kind "warning" or "error").
//
// The page owns its address, its history and its focus. Studio's code never reads or writes the
// page's address or history (eframe, which runs the window, reads `location` for its own
// information and listens to `hashchange` and `popstate`, never writing them), and an element
// starting never takes the page's focus: the reader gives it by a click or a Tab.
//
// The wheel over the element scrolls the page; it zooms Studio's view with Ctrl (Cmd on a Mac)
// held, by a pinch, or once the reader clicked the element (until they click elsewhere). Either
// way it stops in the element: the page's listeners see it in their capture phase only.
//
// Sizing: the element is a block as wide as its container (where the page fits it to its content,
// 640 px, at most the window's width less 64 px; a flex row narrower than that narrows it); its
// height is the page's CSS, else 16 by 10 of its width and at least 480 px, what Studio's bars and
// a panel take. Its canvas follows the element's own size; hidden (or in a closed <details>), it
// draws nothing until it is shown. Theme: the page's `color-scheme` where the element is (light or
// dark; the system's where the page offers both or says none), unless the element's `theme`
// attribute names one (light, dark, contrast).
//
// Each element runs in a wasm instance of its own on the page's thread, with its own workers and
// its own memory budgets (its `budget` attribute sets its atlas), so that one which fails leaves
// the others drawing. An element taken out of its page (or in a page gone into the browser's
// back/forward cache) lets its workers and its device go; put back (or shown again), it starts
// anew, showing the view it showed last.

const BASE = new URL("./", import.meta.url);

// the browsers with WebGPU
const BROWSERS =
  "a recent Chrome, Edge or Safari (version 26 or later), or Firefox on Windows or macOS";

// what the wheel alone does over an element, said as the reader scrolls over it
const MAC = /Mac|iPhone|iPad/.test(navigator.userAgentData?.platform ?? navigator.platform ?? "");
const WHEEL_HINT = `Hold ${MAC ? "Cmd" : "Ctrl"} and scroll to zoom, or click the figure first.`;
const HINT_MS = 2000;

// the wasm, compiled once for every element and its workers
let compiled;
const compile = () =>
  (compiled ??= WebAssembly.compileStreaming(fetch(new URL("voxstrata_studio_web_bg.wasm", BASE))));

// Studio's code, imported: a new instance of it, `{ glue, module }` (its functions, and the
// compiled wasm its workers start from).
//
// `window.__voxstrataStudioCode` is the tests' alone (tests/element.rs): a function in place of
// this import, set before this script runs and read once, here. With it the element's own work
// is checked without the wasm and without WebGPU. It is no option of a page: only a function is
// taken (an element of the page with this id is `window`'s property of this name too).
let made = 0;
const testCode = window.__voxstrataStudioCode;
const studioCode =
  typeof testCode === "function" ? testCode :
  (async () => {
    const module = await compile();
    made += 1;
    const glue = await import(new URL(`voxstrata_studio_web.js?instance=${made}`, BASE).href);
    await glue.default({ module_or_path: module });
    return { glue, module };
  });

// The instances let go, kept for the next element: a module imported is never freed by the
// browser, so an instance is made only where none is free.
const free = [];
const instance = async () => free.pop() ?? studioCode();

// The names of Studio's attributes (the link's parser's), from the first instance: the element
// follows a change of these alone.
let NAMES = null;

// why WebGPU cannot draw here ("": it can), asked once for the page
let missing;
const webgpu = () =>
  (missing ??= navigator.gpu
    ? navigator.gpu.requestAdapter().then((a) => (a ? "" : "no adapter"), () => "no adapter")
    : Promise.resolve("no navigator.gpu"));

const STYLE = `
  :host {
    display: block; position: relative; overflow: hidden; max-width: 100%; min-width: 0;
    /* its width where the page fits it to its content: 640 px, less on a phone */
    container-type: inline-size; contain-intrinsic-inline-size: min(640px, 100vw - 64px);
  }
  :host([hidden]) { display: none; }
  /* the element's height where the page gives none: 16 by 10 of its width, at least what
     Studio's bars and a panel take */
  .size { height: max(480px, 62.5cqi); }
  .frame { position: absolute; inset: 0; }
  .studio { display: block; width: 100%; height: 100%; outline: none; }
  .status, .hint { font: 13px system-ui, sans-serif; pointer-events: none; }
  .status {
    position: absolute; inset: 0; display: flex; align-items: center; justify-content: center;
    box-sizing: border-box; padding: 24px; text-align: center; overflow: hidden;
    overflow-wrap: anywhere;
    color: var(--status-text, inherit); background: var(--status-back, transparent);
  }
  .status:empty { display: none; }
  /* centred in its inset, where Studio says it may stand (#placeHint) */
  .hint {
    position: absolute; inset: 0 24px; margin: auto; width: fit-content; height: fit-content;
    box-sizing: border-box; padding: 8px 14px; border-radius: 6px;
    text-align: center; color: var(--hint-text, inherit);
    background: var(--hint-back, transparent); border: 1px solid var(--hint-line, transparent);
    opacity: 0; transition: opacity 0.2s;
  }
  .hint.shown { opacity: 1; }
  /* where a view leaves it little room: as Studio's small text, a little closer to its edges than
     its overlays (beside a phone's readout "scroll to zoom," has but a few pixels to spare) */
  .hint.compact { font-size: 11px; line-height: 1.25; padding: 4px 6px; }
  /* over a low view's overlays, in the place Studio gives (under its tools, and under the
     probe's readout at its top or above it at its bottom): at that place's bottom */
  .hint[data-fit="over"] { margin: auto auto 0; }
`;

class VoxstrataStudio extends HTMLElement {
  // The attributes which can name the server a token is for (voxstrata_studio's
  // TOKEN_ATTRIBUTES, held the same by its test): each change of them is heard as it is made.
  static observedAttributes = ["store", "server", "geometry"];

  #token = null;
  // The server the token is for, and the only host it is sent to: bound once, by the rule of
  // `token_server` over the moments kept below, or the server which took a token typed in the
  // element. Never what the element shows by now (a store its reader typed, the view it starts
  // anew with, its attributes as it starts), and kept over every start. null: not bound, and
  // sent nowhere.
  #tokenFor = null;
  // The moments a token not bound yet is bound by, each copied as it was: the one at which the
  // page set the token, and each change after it of an attribute which can name a server. A
  // moment is the page's base address and those attributes, as they were then. The first which
  // names a server binds the token, and no moment is kept after it. (They wait here only where
  // Studio's code, which holds the rule, is not loaded yet.)
  #tokenAt = [];
  // The attributes which can name a server, as they are: those the element has as it is made
  // (all of a page's markup, where the element is defined after it was parsed: one moment,
  // whatever their order there), then each change of them as it is told.
  #named = new Map();
  // the query of the view shown last: an element started anew shows it
  #view = null;
  // Studio's attributes as the view shows them (their names and values)
  #shown = null;
  // the instance it runs in: { glue, module, started, handle, failed, again, focused }
  #run = null;
  // counts the starts: what an earlier start tells is not heard
  #generation = 0;
  // the instance being let go, which a start waits for
  #letting = Promise.resolve();
  // the page's colour scheme where the element is, as last shown
  #scheme = null;
  #frame;
  #canvas;
  #status;
  #hint;
  #hintTimer = 0;
  #hintFrame = 0;
  #attributes = new MutationObserver(() => this.#attributesChanged());
  #page = new MutationObserver(() => this.#followPage());
  #media = matchMedia("(prefers-color-scheme: dark)");
  #onMedia = () => this.#followPage(true);
  // a stylesheet of the page loaded (its colour scheme may be another)
  #onLoad = (event) => {
    if (event.target instanceof HTMLLinkElement) this.#followPage();
  };
  #onHide = (event) => {
    if (event.persisted) this.#stop();
  };
  #onShow = (event) => {
    if (event.persisted && this.isConnected && !this.#run) this.#start();
  };

  constructor() {
    super();
    const root = this.attachShadow({ mode: "open" });
    root.innerHTML = `<style>${STYLE}</style><div class="size"></div><div class="frame" part="frame"><canvas class="studio" part="canvas"></canvas><div class="status" role="status"></div><div class="hint" aria-hidden="true"></div></div>`;
    this.#frame = root.querySelector(".frame");
    this.#canvas = root.querySelector(".studio");
    this.#status = root.querySelector(".status");
    this.#hint = root.querySelector(".hint");
    // the wheel alone scrolls the page: Studio is not given it (its default, the page's scroll,
    // is left to the browser)
    this.#frame.addEventListener("wheel", (event) => this.#wheel(event), {
      capture: true,
      passive: true,
    });
    // a click in the element during its start: the focus it then takes is the reader's
    this.addEventListener(
      "pointerdown",
      () => {
        if (this.#run) this.#run.focused = true;
      },
      { capture: true },
    );
    // The attributes it has already (an element of the page's markup, defined now): a token
    // set before is bound by all of them, by the rule's rank, not by the first written. (The
    // callbacks which tell them next tell nothing new. An element made by script has none.)
    for (const name of VoxstrataStudio.observedAttributes) {
      const value = this.getAttribute(name);
      if (value !== null) this.#named.set(name, value);
    }
    // a token the page set before the element was defined: an own property of the element,
    // over the class's; taken, and set through it
    if (Object.hasOwn(this, "token")) {
      const token = this.token;
      delete this.token;
      this.token = token;
    }
  }

  /** The bearer token locked stores are read with; set, Studio starts anew with it. */
  get token() {
    return this.#token;
  }

  set token(value) {
    const token = value == null || value === "" ? null : String(value);
    const [was, wasFor] = [this.#token, this.#tokenFor];
    // set again, also to the value it has: bound anew, by this moment
    this.#token = token;
    this.#tokenFor = null;
    this.#tokenAt = [];
    this.#moment();
    // (the same token of the same server: Studio runs on)
    const same = token === was && this.#tokenFor === wasFor && this.#tokenAt.length === 0;
    if (this.#run && !same) this.#restart();
  }

  attributeChangedCallback(name, _old, value) {
    // (told what is known: the attributes an element of the markup had as it was defined)
    if ((this.#named.get(name) ?? null) === value) return;
    if (value === null) this.#named.delete(name);
    else this.#named.set(name, value);
    // the first change which names a server binds a token set before it: Studio, started
    // without the token, starts anew with it
    if (this.#moment() && this.#run?.started) this.#restart();
  }

  // Keep this moment for a token bound to no server yet, and bind it where the moments kept
  // name one. Whether it is bound now.
  #moment() {
    if (this.#token === null || this.#tokenFor !== null) return false;
    this.#tokenAt.push([document.baseURI, ...[...this.#named].flat()]);
    return this.#bind(this.#run?.glue);
  }

  // Bind the token to the first server its moments name, by Studio's rule (`glue`'s, once it
  // is loaded): the moments alone are asked, never the element as it is by now. Whether it is
  // bound now.
  #bind(glue) {
    if (!glue || this.#token === null || this.#tokenFor !== null) return false;
    this.#tokenFor = glue.token_server(this.#tokenAt) ?? null;
    this.#tokenAt = [];
    return this.#tokenFor !== null;
  }

  /** What the element shows, as JSON (for a page's tests); "null" before Studio runs. */
  stats() {
    return this.#run?.handle ? this.#run.handle.stats() : "null";
  }

  connectedCallback() {
    this.#observe();
    this.#watchPage();
    this.#media.addEventListener("change", this.#onMedia);
    document.addEventListener("load", this.#onLoad, true);
    addEventListener("pagehide", this.#onHide);
    addEventListener("pageshow", this.#onShow);
    // moved within the page: it runs on
    if (!this.#run) this.#start();
    else this.#followPage();
  }

  disconnectedCallback() {
    this.#attributes.disconnect();
    this.#page.disconnect();
    this.#media.removeEventListener("change", this.#onMedia);
    document.removeEventListener("load", this.#onLoad, true);
    removeEventListener("pagehide", this.#onHide);
    removeEventListener("pageshow", this.#onShow);
    // taken out, not moved: its workers and its device go
    queueMicrotask(() => {
      if (!this.isConnected) this.#stop();
    });
  }

  // Follow a change of Studio's attributes (once their names are known).
  #observe() {
    if (NAMES && this.isConnected) this.#attributes.observe(this, { attributeFilter: NAMES });
  }

  // Studio's attributes now, their names and values.
  #studios() {
    const names = new Set(NAMES ?? []);
    return JSON.stringify(
      this.getAttributeNames()
        .filter((name) => names.has(name))
        .sort()
        .map((name) => [name, this.getAttribute(name)]),
    );
  }

  // Follow where the page sets its colour scheme over the element: the attributes of each
  // element it is in (a class, a style, a data-theme), the page's stylesheets, the system's.
  #watchPage() {
    this.#page.disconnect();
    for (let node = this.parentNode; node; ) {
      if (node instanceof Element) this.#page.observe(node, { attributes: true });
      node = node instanceof ShadowRoot ? node.host : node.parentNode;
    }
    if (document.head) {
      this.#page.observe(document.head, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ["media", "disabled", "href"],
      });
    }
  }

  async #start() {
    const generation = ++this.#generation;
    // ready: its instance; started: Studio in it
    const run = { focused: this.matches(":focus-within") };
    this.#run = run;
    this.#say("Opening Voxstrata Studio...");
    run.ready = this.#letting.then(instance);
    // The focus eframe takes as Studio starts (its text agent, an <input> it adds beside the
    // canvas, focused as it attaches) is given back to where it was in the page, or let go. A
    // focus the reader moves in (a click, a Tab) is theirs, and so is all after it.
    const tabbing = (event) => {
      if (event.key !== "Tab") return;
      run.tabbing = true;
      // the focus moves in the key's own task
      setTimeout(() => (run.tabbing = false));
    };
    const giveBack = (event) => {
      if (run !== this.#run || run.focused) return;
      if (run.tabbing || !(event.target instanceof HTMLInputElement)) {
        run.focused = true;
        return;
      }
      const back = event.relatedTarget;
      if (back instanceof HTMLElement && back.isConnected && back !== this) {
        back.focus({ preventScroll: true });
      } else {
        event.target.blur();
      }
    };
    document.addEventListener("keydown", tabbing, true);
    this.shadowRoot.addEventListener("focusin", giveBack);
    try {
      Object.assign(run, await run.ready);
      if (generation !== this.#generation) return;
      NAMES ??= run.glue.studio_attributes();
      this.#bind(run.glue);
      this.#observe();
      this.#colour();
      const why = await webgpu();
      if (why) throw `WebGPU is not available (${why}). Voxstrata Studio needs ${BROWSERS}.`;
      if (generation !== this.#generation) return;
      this.#shown = this.#studios();
      run.started = run.glue.start_element(
        this,
        this.#canvas,
        this.#status,
        run.module,
        BASE.href,
        this.#view,
        this.#token,
        this.#tokenFor,
        (kind, detail) => this.#tell(generation, kind, detail),
        (token, server) => {
          this.#token = token;
          this.#tokenFor = server;
          this.#tokenAt = [];
        },
      );
      run.handle = await run.started;
      if (generation !== this.#generation) return;
      this.#followPage(true);
      // the attributes changed while it started
      if (run.again && !run.handle.show(this)) this.#restart();
    } catch (e) {
      if (generation !== this.#generation) return;
      run.failed = true;
      // what it started of its workers goes
      run.glue?.let_go();
      // the attributes changed while it started: their view, not the old one's failure
      if (run.again) {
        this.#restart();
        return;
      }
      const message = typeof e === "string" ? e : String(e?.message ?? e);
      this.#say(message);
      this.#tell(generation, "error", { message, kind: "error" });
    } finally {
      this.shadowRoot.removeEventListener("focusin", giveBack);
      document.removeEventListener("keydown", tabbing, true);
    }
  }

  // Let the instance go (its runner, its device, its workers), and keep it for the next start.
  #stop() {
    const run = this.#run;
    this.#run = null;
    this.#generation += 1;
    if (!run) return;
    this.#letting = (async () => {
      let kept;
      try {
        kept = await run.ready;
      } catch {
        // no instance was made
        return;
      }
      let handle = null;
      try {
        handle = await run.started;
      } catch {
        // Studio did not start: its workers go below
      }
      if (handle) {
        handle.destroy();
      } else {
        kept.glue.let_go();
      }
      // one which failed is not started again
      if (!handle?.has_panicked()) free.push(kept);
      handle?.free();
    })();
  }

  #restart() {
    this.#stop();
    if (this.isConnected) this.#start();
  }

  #attributesChanged() {
    const shown = this.#studios();
    if (shown === this.#shown) return;
    this.#shown = shown;
    // the attributes are the view now
    this.#view = null;
    this.#colour();
    const run = this.#run;
    if (!run) return;
    // it could not start: anew, with these
    if (run.failed) {
      this.#restart();
      return;
    }
    if (!run.handle) {
      run.again = true;
      return;
    }
    if (!run.handle.show(this)) this.#restart();
  }

  // The page's colour scheme where the element is changed (or may have: `always`, the system's).
  #followPage(always = false) {
    const glue = this.#run?.glue;
    if (!glue) return;
    const scheme = glue.scheme_of(this);
    if (!always && scheme === this.#scheme) return;
    this.#scheme = scheme;
    this.#colour();
    this.#run?.handle?.follow_page(this);
  }

  // The colours of the status and the hint: the theme shown's.
  #colour() {
    const glue = this.#run?.glue;
    if (!glue) return;
    const [back, text, hintBack, hintLine, hintText] = glue.colours_of(this);
    const set = (name, value) => this.#frame.style.setProperty(name, value);
    set("--status-back", back);
    set("--status-text", text);
    set("--hint-back", hintBack);
    set("--hint-line", hintLine);
    set("--hint-text", hintText);
  }

  // The wheel over the element: Studio's with Ctrl or Cmd held (a pinch is one), or once the
  // reader is in the element; else the page's, and the element says how to zoom.
  #wheel(event) {
    if (event.ctrlKey || event.metaKey || this.matches(":focus-within")) return;
    event.stopPropagation();
    this.#hint.textContent = WHEEL_HINT;
    this.#hint.classList.add("shown");
    clearTimeout(this.#hintTimer);
    this.#hintTimer = setTimeout(() => this.#hint.classList.remove("shown"), HINT_MS);
    // over the view under the pointer, clear of its overlays: followed frame by frame while
    // shown, as the probe's readout comes with the pointer
    const r = this.#canvas.getBoundingClientRect();
    const [x, y] = [event.clientX - r.left, event.clientY - r.top];
    cancelAnimationFrame(this.#hintFrame);
    const follow = () => {
      this.#placeHint(x, y);
      if (this.#hint.classList.contains("shown")) this.#hintFrame = requestAnimationFrame(follow);
    };
    follow();
  }

  // The hint centred in a room Studio leaves clear over the view at (x, y) of the canvas (its
  // title, tools, notes, time, readout, legend and scale bar uncovered): the first it fits in,
  // as it is or else compact. Where it fits none, compact under the view's tools and clear of
  // its probe's readout, over its other overlays (never over the bars beside the view); where
  // the view is too low for that it is not shown. Its `data-fit` says which: "room", "over" or
  // "none".
  #placeHint(x, y) {
    const handle = this.#run?.handle;
    const rooms = handle ? handle.hint_rooms(x, y) : [];
    const over = handle ? handle.hint_over(x, y) : [];
    // (the window busy: where it was)
    if (rooms === undefined || over === undefined) return;
    const hint = this.#hint;
    const frame = hint.parentElement;
    // whether it fits in the place `[left, top, right, bottom]`, laid out there
    const fits = ([left, top, right, bottom]) => {
      hint.style.inset =
        `${top}px ${frame.clientWidth - right}px ${frame.clientHeight - bottom}px ${left}px`;
      return hint.offsetWidth < right - left + 1 && hint.offsetHeight < bottom - top + 1;
    };
    const place = (places, compact, fit) => {
      hint.classList.toggle("compact", compact);
      hint.dataset.fit = fit;
      for (let i = 0; i + 4 <= places.length; i += 4) {
        if (fits(places.slice(i, i + 4))) return true;
      }
      return false;
    };
    hint.style.visibility = "";
    if (place(rooms, false, "room") || place(rooms, true, "room") ||
      place(over, true, "over")) return;
    hint.dataset.fit = "none";
    hint.style.visibility = "hidden";
  }

  #say(text) {
    this.#status.textContent = text;
  }

  // What Studio told of the start `generation`: an event, and each warning and error in the
  // console. (Studio tells a message once while it shows, and again where it happens again.)
  #tell(generation, kind, detail) {
    if (generation !== this.#generation) return;
    if (kind === "change") this.#view = detail.query;
    if (kind === "error") {
      const log = detail.kind === "error" ? console.error : console.warn;
      log(`voxstrata-studio: ${detail.message}`);
    }
    this.dispatchEvent(new CustomEvent(kind, { detail }));
  }
}

if (!customElements.get("voxstrata-studio")) {
  customElements.define("voxstrata-studio", VoxstrataStudio);
}
