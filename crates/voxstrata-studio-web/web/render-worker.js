// The render worker of Voxstrata Studio: its own WebGPU device, renderer and brick loader,
// drawing the panels into the canvases the page hands it. Its first message carries the wasm
// module (compiled once by the page) and the size of its decode pool; messages that come while
// the wasm starts wait for it.
import init, { render_worker_start, render_worker_message } from "./voxstrata_studio_web.js";

const early = [];
const hold = (event) => early.push(event.data);
self.addEventListener("message", hold);
self.addEventListener("message", async (event) => {
  early.shift();
  const { module, pool } = event.data;
  await init({ module_or_path: module });
  self.removeEventListener("message", hold);
  self.addEventListener("message", (e) => render_worker_message(e.data));
  for (const data of early) render_worker_message(data);
  await render_worker_start(module, pool);
}, { once: true });
