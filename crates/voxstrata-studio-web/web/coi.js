// The service worker of Studio's page, scoped to its folder: it makes the page of a run in the
// browser (a query with `scene`) and that of a study (`builder`) cross-origin isolated, which a
// static host (GitHub Pages) cannot do by itself. An isolated page has SharedArrayBuffer, which the run's kernel workers
// need to share the cells' work over the cores.
//
// The page registers it for these (index.html) and loads once more when it takes control
// (guarded in sessionStorage, so a page it cannot isolate stays on one core and never loads in a
// loop). `coi=0` in the page's query leaves the page as the server sends it, not isolated. Other
// pages of the folder (a store, a server) are left as they are too, and their requests pass by.
//
// Each resource of an isolated page must be of its origin or opt in: Cross-Origin-Embedder-Policy
// require-corp blocks a resource of another origin which sends neither CORP nor CORS. The frame of a
// model editor (`editor`) is of another origin and sends neither: it is `credentialless`
// (src/editor.rs), which such a page may show.

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

/** The origin this worker serves: that of its scope. */
const origin = new URL(self.registration.scope).origin;

/** `response` with the headers of an isolated page (COOP, COEP and CORP). */
function isolated(response) {
  // an opaque response or a redirect cannot be built again (and is none of the page's)
  if (response.status === 0) return response;
  const headers = new Headers(response.headers);
  headers.set("Cross-Origin-Opener-Policy", "same-origin");
  headers.set("Cross-Origin-Embedder-Policy", "require-corp");
  headers.set("Cross-Origin-Resource-Policy", "same-origin");
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

/** Whether the page of `url` is to be isolated: `scene` or `builder` in its query, not `coi=0`. */
function isIsolated(url) {
  const query = url.searchParams;
  return (query.has("scene") || query.has("builder")) && query.get("coi") !== "0";
}

/**
 * Whether the worker script `request` is to be isolated: asked by a page that is, or by a worker
 * (a run's run worker its kernel workers, a render worker its decode workers): a worker of an
 * isolated worker may only start where its response says it is isolated too, and a worker
 * cannot tell whose page it serves, so every worker's own workers are isolated (which only
 * holds their reads of other origins to CORS, as Studio's reads are). Who asked is the
 * request's referrer: of the same origin, the whole address of the page or of the worker.
 */
function toIsolate(request) {
  if (!request.referrer || request.referrer === "about:client") return false;
  const by = new URL(request.referrer);
  return by.origin === origin && (isIsolated(by) || by.pathname.endsWith(".js"));
}

// Only two kinds of request are answered here: the navigation to a page that is to be
// isolated, and the script of a worker, which a page isolated may start only where its response
// says it is isolated too. Every other request (a store's chunks and a slide's tiles read in
// ranges, the page's scripts and modules) goes to the network as if no service worker were
// there: its range, its 206 and its body as they stream are the server's.
self.addEventListener("fetch", (event) => {
  const request = event.request;
  const url = new URL(request.url);
  // of another origin: not this worker's to answer
  if (url.origin !== origin) return;
  // a request of the developer tools which a service worker may not fetch (its `fetch` refuses
  // `only-if-cached` but in the mode `same-origin`): the browser answers it
  if (request.cache === "only-if-cached" && request.mode !== "same-origin") return;
  if (request.mode === "navigate") {
    // a page which is of neither, or one which asks not to be isolated
    if (isIsolated(url)) event.respondWith(fetch(request).then(isolated));
    return;
  }
  if (
    (request.destination === "worker" || request.destination === "sharedworker") &&
    toIsolate(request)
  ) {
    event.respondWith(fetch(request).then(isolated));
  }
});
