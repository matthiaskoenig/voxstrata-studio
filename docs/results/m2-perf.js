// The in-page measurement of docs/results/m2-performance.md: run with chrome-devtools-axi eval
// --full on Studio opened with p1.view=3d (p1.mode for the mode) and a window of 2560 x 1440.
// As m1-perf.js, for meshes too: the view is 3D from the start, the first picture is the first
// settled window with a panel, and the times played are counted as they are shown.
async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const stats = () => JSON.parse(window.studio.stats());
  const t0 = performance.now();
  // the first picture: from the page's start (navigation) to the first settled frame with bricks
  let s;
  for (;;) {
    if (typeof window.studio?.stats === 'function') { s = stats(); if (s.settled && s.places?.panels?.length) break; }
    await sleep(20);
  }
  const first = performance.now();
  const fire = (x, y, kind, buttons) => {
    const el = document.elementFromPoint(x, y);
    const o = {clientX: x, clientY: y, bubbles: true, pointerId: 1, pointerType: 'mouse', button: 0, buttons, isPrimary: true};
    if (kind === 'move') { el.dispatchEvent(new PointerEvent('pointermove', o)); el.dispatchEvent(new MouseEvent('mousemove', o)); }
    if (kind === 'down') { el.dispatchEvent(new PointerEvent('pointerdown', o)); el.dispatchEvent(new MouseEvent('mousedown', o)); }
    if (kind === 'up') { el.dispatchEvent(new PointerEvent('pointerup', o)); el.dispatchEvent(new MouseEvent('mouseup', o)); el.dispatchEvent(new MouseEvent('click', o)); }
  };
  const click = (x, y) => { fire(x, y, 'move', 0); fire(x, y, 'down', 1); fire(x, y, 'up', 0); };
  const [x0, y0, x1, y1] = s.places.panels[0];
  const [px0, py0, px1, py1] = s.places.play;
  click((px0 + px1) / 2, (py0 + py1) / 2);  // play
  // turn: a drag across the panel for the measured seconds, a step every 16 ms
  const cx = (x0 + x1) / 2, cy = (y0 + y1) / 2;
  const seconds = 15;
  let shown = stats().time, steps = 0;
  const from = performance.now();
  fire(cx, cy, 'move', 0); fire(cx, cy, 'down', 1);
  let k = 0, mainGaps = [], last = performance.now();
  while (performance.now() - from < seconds * 1000) {
    k += 1;
    const x = cx + 200 * Math.sin(k / 30);
    fire(x, cy, 'move', 1);
    await new Promise(r => requestAnimationFrame(r));
    const now = performance.now(); mainGaps.push(now - last); last = now;
    if (k % 6 === 0) { const t = stats().time; if (t !== shown) { shown = t; steps += 1; } }
  }
  fire(cx, cy, 'up', 0);
  const to = performance.now();
  s = stats();
  const ticks = (s.worker_ticks || []).filter(t => t.at_ms >= performance.timeOrigin + from + 1000 && t.at_ms <= performance.timeOrigin + to);
  const q = (a, p) => { const b = [...a].sort((x, y) => x - y); return b[Math.min(b.length - 1, Math.round((b.length - 1) * p))]; };
  return JSON.stringify({
    viewport: [innerWidth, innerHeight, devicePixelRatio],
    first_picture_s: first / 1000,
    worker: s.worker,
    worker_fps: ticks.length ? ticks.reduce((a, t) => a + t.ticks, 0) / ticks.length : null,
    worker_max_gap_ms: ticks.length ? Math.max(...ticks.map(t => t.max_gap_ms)) : null,
    main_fps: mainGaps.length / ((to - from) / 1000),
    main_gap_ms: {p50: q(mainGaps, 0.5), p90: q(mainGaps, 0.9), max: Math.max(...mainGaps)},
    playback_steps_per_s: steps / ((to - from) / 1000),
    playing: s.playing,
    js_heap_mib: performance.memory ? performance.memory.usedJSHeapSize / 1048576 : null,
  });
}
