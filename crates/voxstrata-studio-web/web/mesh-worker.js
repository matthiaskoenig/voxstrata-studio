// The mesh worker of Voxstrata Studio: it reads the mesh store the page opens, holds its mesh
// and makes the pieces the panels want on a WebGPU device of its own. Its first message carries
// the wasm module; messages that come while the wasm starts wait for it.
import init, { mesh_worker_message } from "./voxstrata_studio_web.js";

const early = [];
const hold = (event) => early.push(event.data);
self.addEventListener("message", hold);
self.addEventListener("message", async (event) => {
  early.shift();
  await init({ module_or_path: event.data.module });
  self.removeEventListener("message", hold);
  self.addEventListener("message", (e) => mesh_worker_message(e.data));
  for (const data of early) mesh_worker_message(data);
}, { once: true });
