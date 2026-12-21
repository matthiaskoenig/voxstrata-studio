// The service worker of Studio's page, scoped to its folder: it makes the page of a run in the
// browser (a query with `scene`) cross-origin isolated, which a static host (GitHub Pages)
// cannot do by itself. An isolated page has SharedArrayBuffer, which the run's kernel workers
// need to share the cells' work over the cores.
//
// The page registers it for a run (index.html) and loads once more when it takes control
// (guarded in sessionStorage, so a page it cannot isolate stays on one core and never loads in a
// loop). `coi=0` in the page's query leaves the page as the server sends it, not isolated. Other
// pages of the folder (a store, a server) are left as they are too.
//
// Each resource of an isolated page must be of its origin or opt in: Cross-Origin-Embedder-Policy
// require-corp blocks a resource of another origin which sends neither CORP nor CORS.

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

/** Whether the page of `url` is a run to isolate: `scene` in its query, and not `coi=0`. */
function isARun(url) {
  return url.searchParams.has("scene") && url.searchParams.get("coi") !== "0";
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  const url = new URL(request.url);
  // of another origin: not this worker's to answer
  if (url.origin !== origin) return;
  // a page which is no run, or one which asks not to be isolated
  if (request.mode === "navigate" && !isARun(url)) return;
  // a request of the developer tools which a service worker may not fetch
  if (request.cache === "only-if-cached" && request.mode !== "same-origin") return;
  event.respondWith(fetch(request).then(isolated));
});
