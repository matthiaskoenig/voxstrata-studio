import init, { run } from "./worker_spike.js";
self.onmessage = async (e) => {
  try {
    await init();
    await run(e.data.canvas, e.data.edge);
  } catch (err) {
    self.postMessage("error: " + err);
  }
};
