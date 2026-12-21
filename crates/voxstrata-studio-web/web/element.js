// <voxstrata-studio>: Voxstrata Studio in a page of its own choosing (a docs page), as a custom
// element. A page loads it with <script type="module" src=".../element.js">, beside the wasm and
// the workers' scripts of `cargo xtask web`.
//
//   <voxstrata-studio store="https://host/stores/run/result.zarr" p1.var="oxygen" time="60">
//   </voxstrata-studio>
//
// Attributes: the names and values of Studio's link (docs/url.md), read by its parser; the
// page's own (id, class, style, data-*, aria-*, ...) are left alone. What Studio does not know
// is said once, in an `error` event and in the console, and left out. A change of the
// attributes shows their view: in place for the store shown, else Studio starts anew.
//
// Properties: `token`, the bearer token of `voxstrata serve` for a locked store. It is never an
// attribute (the page's markup is read by anyone who reads the page), never in an event and
// never in the console; a token typed at a server's prompt in the element is kept in it.
//
// Events (not bubbling): `change` once the view is first shown and on each change of it, its
// detail `{ query, document }` (the query of its link, as Studio's page would hold it in its
// address, and the view's document); `open` for each store opened, `{ store, name, format }`;
// `error` for each warning and error, `{ message, kind }` (kind "warning" or "error").
//
// The element never reads or writes its page's address or history: the page owns them.
//
// Sizing: the element is a block as wide as its container; its height is the page's CSS, else
// 16 by 10 of its width. Its canvas follows the element's own size. Theme: the page's
// `color-scheme` (light or dark; the system's where the page offers both), unless the element's
// `theme` attribute names one (light, dark, contrast).
//
// Each element runs in a wasm instance of its own on the page's thread, with its own workers, so
// that one which fails leaves the others drawing. An element taken out of its page (or in a page
// gone into the browser's back/forward cache) lets its workers and its device go; put back (or
// shown again), it starts anew, showing the view it showed last.

const BASE = new URL("./", import.meta.url);

// the browsers with WebGPU
const BROWSERS =
  "a recent Chrome, Edge or Safari (version 26 or later), or Firefox on Windows or macOS";

// the wasm, compiled once for every element and its workers
let compiled;
const compile = () =>
  (compiled ??= WebAssembly.compileStreaming(fetch(new URL("voxstrata_studio_web_bg.wasm", BASE))));

// The instances let go, kept for the next element: a module imported is never freed by the
// browser, so an instance is made only where none is free.
const free = [];
let made = 0;
async function instance() {
  const kept = free.pop();
  if (kept) return kept;
  const module = await compile();
  made += 1;
  const glue = await import(new URL(`voxstrata_studio_web.js?instance=${made}`, BASE).href);
  await glue.default({ module_or_path: module });
  return { glue, module };
}

// why WebGPU cannot draw here ("": it can), asked once for the page
let missing;
const webgpu = () =>
  (missing ??= navigator.gpu
    ? navigator.gpu.requestAdapter().then((a) => (a ? "" : "no adapter"), () => "no adapter")
    : Promise.resolve("no navigator.gpu"));

const STYLE = `
  :host { display: block; position: relative; overflow: hidden; container-type: inline-size; }
  :host([hidden]) { display: none; }
  /* the element's height where the page gives none: 16 by 10 of its width, at least what
     Studio's bars and a panel take */
  .size { height: max(480px, 62.5cqi); }
  .frame { position: absolute; inset: 0; }
  .studio { display: block; width: 100%; height: 100%; outline: none; }
  .status {
    position: absolute; inset: 0; display: flex; align-items: center; justify-content: center;
    box-sizing: border-box; padding: 24px; text-align: center; overflow: hidden;
    font: 13px system-ui, sans-serif; overflow-wrap: anywhere; pointer-events: none;
    color: var(--status-text, inherit); background: var(--status-back, transparent);
  }
  .status:empty { display: none; }
`;

class VoxstrataStudio extends HTMLElement {
  #token = null;
  // the query of the view shown last: an element started anew shows it
  #view = null;
  // the messages said for these attributes, each once
  #said = new Set();
  // the instance it runs in: { glue, module, started, handle }
  #run = null;
  // counts the starts: what an earlier start tells is not heard
  #generation = 0;
  // the instance being let go, which a start waits for
  #letting = Promise.resolve();
  #frame;
  #canvas;
  #status;
  #attributes = new MutationObserver(() => this.#attributesChanged());
  #page = new MutationObserver(() => this.#followPage());
  #media = matchMedia("(prefers-color-scheme: dark)");
  #onMedia = () => this.#followPage();
  #onHide = (event) => {
    if (event.persisted) this.#stop();
  };
  #onShow = (event) => {
    if (event.persisted && this.isConnected && !this.#run) this.#start();
  };

  constructor() {
    super();
    const root = this.attachShadow({ mode: "open" });
    root.innerHTML = `<style>${STYLE}</style><div class="size"></div><div class="frame" part="frame"><canvas class="studio" part="canvas"></canvas><div class="status" role="status"></div></div>`;
    this.#frame = root.querySelector(".frame");
    this.#canvas = root.querySelector(".studio");
    this.#status = root.querySelector(".status");
  }

  /** The bearer token locked stores are read with; set, Studio starts anew with it. */
  get token() {
    return this.#token;
  }

  set token(value) {
    const token = value == null || value === "" ? null : String(value);
    if (token === this.#token) return;
    this.#token = token;
    if (this.#run) this.#restart();
  }

  /** What the element shows, as JSON (for a page's tests); "null" before Studio runs. */
  stats() {
    return this.#run?.handle ? this.#run.handle.stats() : "null";
  }

  connectedCallback() {
    this.#attributes.observe(this, { attributes: true });
    for (const part of [document.documentElement, document.body]) {
      if (part) this.#page.observe(part, { attributes: true });
    }
    this.#media.addEventListener("change", this.#onMedia);
    addEventListener("pagehide", this.#onHide);
    addEventListener("pageshow", this.#onShow);
    // moved within the page: it runs on
    if (!this.#run) this.#start();
  }

  disconnectedCallback() {
    this.#attributes.disconnect();
    this.#page.disconnect();
    this.#media.removeEventListener("change", this.#onMedia);
    removeEventListener("pagehide", this.#onHide);
    removeEventListener("pageshow", this.#onShow);
    // taken out, not moved: its workers and its device go
    queueMicrotask(() => {
      if (!this.isConnected) this.#stop();
    });
  }

  async #start() {
    const generation = ++this.#generation;
    // ready: its instance; started: Studio in it
    const run = {};
    this.#run = run;
    this.#say("Opening Voxstrata Studio...");
    run.ready = this.#letting.then(instance);
    try {
      Object.assign(run, await run.ready);
      if (generation !== this.#generation) return;
      this.#colour();
      const why = await webgpu();
      if (why) throw `WebGPU is not available (${why}). Voxstrata Studio needs ${BROWSERS}.`;
      if (generation !== this.#generation) return;
      run.started = run.glue.start_element(
        this,
        this.#canvas,
        this.#status,
        run.module,
        BASE.href,
        this.#view,
        this.#token,
        (kind, detail) => this.#tell(generation, kind, detail),
        (token) => {
          this.#token = token;
        },
      );
      run.handle = await run.started;
      if (generation !== this.#generation) return;
      this.#followPage();
      // the attributes changed while it started
      if (run.again && !run.handle.show(this)) this.#restart();
    } catch (e) {
      if (generation !== this.#generation) return;
      // what it started of its workers goes
      run.glue?.let_go();
      const message = typeof e === "string" ? e : String(e?.message ?? e);
      this.#say(message);
      this.#tell(generation, "error", { message, kind: "error" });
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
    // the attributes are the view now, their notes said anew
    this.#said.clear();
    this.#view = null;
    this.#colour();
    const run = this.#run;
    if (!run) return;
    if (!run.handle) {
      run.again = true;
      return;
    }
    if (!run.handle.show(this)) this.#restart();
  }

  // The page's colour scheme changed, or the system's.
  #followPage() {
    this.#colour();
    this.#run?.handle?.follow_page(this);
  }

  // The status's colours: the theme shown.
  #colour() {
    const glue = this.#run?.glue;
    if (!glue) return;
    const [back, text] = glue.colours_of(this);
    this.#frame.style.setProperty("--status-back", back);
    this.#frame.style.setProperty("--status-text", text);
  }

  #say(text) {
    this.#status.textContent = text;
  }

  // What Studio told of the start `generation`: an event, and each warning and error once in the
  // console.
  #tell(generation, kind, detail) {
    if (generation !== this.#generation) return;
    if (kind === "change") this.#view = detail.query;
    if (kind === "error") {
      if (this.#said.has(detail.message)) return;
      this.#said.add(detail.message);
      const log = detail.kind === "error" ? console.error : console.warn;
      log(`voxstrata-studio: ${detail.message}`);
    }
    this.dispatchEvent(new CustomEvent(kind, { detail }));
  }
}

if (!customElements.get("voxstrata-studio")) {
  customElements.define("voxstrata-studio", VoxstrataStudio);
}
