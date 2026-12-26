// The in-page measurement of docs/results/m3-performance.md: run with chrome-devtools-axi eval
// --full right after Studio's page was opened, in a window of 2560 x 1440. What it measures
// follows from the page's address:
//   ?store=<result>&p1.var=S                       the first picture
//   ?builder=<study.json>&store=<result>&p1.var=S  the same, then typing in a form beside the
//                                                  result, and from a key press to its message
//   ?scene=<demo> or ?builder=<study.json>         from a click on Run to the first time drawn
// The keys are events of the page, given to the element Studio reads the keyboard from: from there
// on the way is that of a key of the keyboard, the browser's own part before it is not in the times.
async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const frame = () => new Promise(r => requestAnimationFrame(r));
  const stats = () => typeof window.studio?.stats === 'function' ? JSON.parse(window.studio.stats()) : null;
  const q = (a, p) => { const b = [...a].sort((x, y) => x - y); return b[Math.min(b.length - 1, Math.round((b.length - 1) * p))]; };
  const spread = (a) => ({p50: q(a, 0.5), p90: q(a, 0.9), p99: q(a, 0.99), max: Math.max(...a), n: a.length});
  const until = async (what, ok) => {
    const from = performance.now();
    for (;;) {
      const s = stats();
      if (s && ok(s)) return s;
      if (performance.now() - from > 120000) throw new Error('waited too long: ' + what);
      await sleep(10);
    }
  };
  const out = {viewport: [innerWidth, innerHeight, devicePixelRatio], isolated: self.crossOriginIsolated};
  const options = new URLSearchParams(location.search);

  if (!options.has('store')) {
    let s = await until('Run is on', s => s.settled && s.study?.open?.errors === 0 && !s.study.run.off && s.study.run.run_at);
    await sleep(1500);  // (the service worker and the pages before are at rest)
    s = stats();
    const [x0, y0, x1, y1] = s.study.run.run_at;
    const [x, y] = [(x0 + x1) / 2, (y0 + y1) / 2];
    const el = document.elementFromPoint(x, y);
    const o = {clientX: x, clientY: y, bubbles: true, pointerId: 1, pointerType: 'mouse', button: 0, isPrimary: true};
    for (const [kind, buttons] of [['move', 0], ['down', 1], ['up', 0]]) {
      el.dispatchEvent(new PointerEvent('pointer' + kind, {...o, buttons}));
      el.dispatchEvent(new MouseEvent('mouse' + kind, {...o, buttons}));
    }
    const at = performance.now();
    let written = null, drawn = null, ended = null;
    for (;;) {
      const s = stats(), now = performance.now() - at;
      if (written === null && (s.study.run.written ?? 0) > 0) written = now;
      if (drawn === null && (s.written ?? 0) > 0 && s.settled && s.places?.panels?.length) drawn = now;
      if (ended === null && ['done', 'failed', 'broken'].includes(s.study.run.state)) ended = now;
      if (ended !== null && (drawn !== null || s.study.run.state !== 'done')) {
        const tail = {state: s.study.run.state, why: s.study.run.why, times: s.study.run.times, cores: s.study.run.cores};
        return JSON.stringify({...out, from_the_click_ms: {first_time_written: written, first_time_drawn: drawn, ended}, ...tail});
      }
      await sleep(10);
    }
  }

  let s = await until('the first picture', s => s.settled && s.places?.panels?.length);
  out.first_picture_s = performance.now() / 1000;
  if (!options.has('builder')) return JSON.stringify(out);

  await until('the study', s => s.study?.open?.errors === 0);
  const value = () => stats().study.open.study.fields[0].diffusion;
  const focus = async () => { window.studio.show_in_study('/fields/0/diffusion'); await sleep(1000); key('End', 35); await sleep(100); };
  const key = (name, code, text) => {
    const el = document.activeElement;
    const o = {key: name, code: name, keyCode: code, bubbles: true, cancelable: true};
    el.dispatchEvent(new KeyboardEvent('keydown', o));
    if (text) { el.value += text; el.dispatchEvent(new InputEvent('input', {data: text, inputType: 'insertText', bubbles: true})); }
    el.dispatchEvent(new KeyboardEvent('keyup', o));
  };

  // ten keys a second, every frame of the page timed
  await focus();
  const seconds = 10, gaps = [];
  const from = performance.now();
  let last = from, next = from, keys = 0;
  while (performance.now() - from < seconds * 1000 || keys % 2) {
    await frame();
    const now = performance.now(); gaps.push(now - last); last = now;
    if (now >= next) { next += 100; (keys % 2) ? key('Backspace', 8) : key('5', 53, '5'); keys += 1; }
  }
  const to = performance.now();
  await sleep(300);
  s = stats();
  const ticks = (s.worker_ticks || []).filter(t => t.at_ms >= performance.timeOrigin + from + 1000 && t.at_ms <= performance.timeOrigin + to);
  out.typing = {seconds: (to - from) / 1000, keys, fps: gaps.length / ((to - from) / 1000), frame_ms: spread(gaps), value: value(),
    worker: s.worker, worker_max_gap_ms: ticks.length ? Math.max(...ticks.map(t => t.max_gap_ms)) : null};

  // one key makes the number wrong, the next right again
  await focus();
  const answers = [];
  for (let i = 0; i < 60; i += 1) {
    const wrong = i % 2 === 0;
    key('Home', 36);
    const at = performance.now();
    if (wrong) key('-', 189, '-'); else key('Delete', 46);
    for (;;) {
      await frame();
      const errors = stats().study.open.errors;
      if (errors !== null && (errors > 0) === wrong) break;
      if (performance.now() - at > 10000) throw new Error('no answer: ' + errors + ' ' + value());
    }
    answers.push(performance.now() - at);
    await sleep(250);
  }
  out.key_to_message_ms = spread(answers);
  out.value = value();
  out.js_heap_mib = performance.memory ? performance.memory.usedJSHeapSize / 1048576 : null;
  return JSON.stringify(out);
}
