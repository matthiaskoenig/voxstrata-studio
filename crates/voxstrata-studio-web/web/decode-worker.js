// A decode worker of Voxstrata Studio: it fetches and decodes the bricks the loader asks for
// and hands them back as transferred buffers. Its first message carries the wasm module;
// messages that come while the wasm starts wait for it.
import init, { decode_message } from "./voxstrata_studio_web.js";

const early = [];
const hold = (event) => early.push(event.data);
self.addEventListener("message", hold);
self.addEventListener("message", async (event) => {
  early.shift();
  await init({ module_or_path: event.data.module });
  self.removeEventListener("message", hold);
  self.addEventListener("message", (e) => decode_message(e.data));
  for (const data of early) decode_message(data);
}, { once: true });
