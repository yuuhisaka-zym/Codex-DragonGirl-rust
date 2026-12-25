// Real-time headless Chromium check, using only local files and a mock Tauri bridge.
// node tests/frame-pacing.cjs [--mode=auto|native|eco] [--scale=0.6] [--stock] [web-dir ...]
// Measures JS canvas submissions and visual-state changes, not GPU presentation
// times, desktop input, or the WebView2 process tree. No virtual clock or sleeps.
const assert = require('node:assert/strict');
const path = require('node:path');
const { parseArgs } = require('node:util');
const { chromium } = require('playwright');

const { values, positionals } = parseArgs({
  options: { stock: { type:'boolean', default:false }, mode: { type: 'string', default: 'auto' }, scale: { type: 'string', default: '0.6' } },
  allowPositionals: true
});
const mode = values.mode, scale = Number(values.scale);
assert(['auto', 'native', 'eco'].includes(mode) && scale >= 0.5 && scale <= 1.5);
const width = Math.round(260 * scale), height = Math.round(260 * scale * 1182 / 1330);

function install({ mode, scale }) {
  let seed = 312627;
  Math.random = () => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 2 ** 32;
  const events = new Map();
  window.deliver = (name, payload) => events.get(name)({ payload });
  window.__TAURI__ = {
    event: { listen: async (name, cb) => { events.set(name, cb); } },
    core: { invoke: async (name, data) => {
      if (name === 'backend' && data.method === 'pet-state') {
        return {
          appearance: { scale },
          settings: { dragonFrameRate: mode, motion: true, soundEnabled: false },
          instance: { taskState: 'idle' }, usage: { text: '测试' }
        };
      }
      if (name === 'ready') window.readyWidth = data.width;
    }}
  };
}

// Executed on the actual pet page. Keep both the display clock and the
// character's own updates: an idle rAF loop alone cannot prove animation.
async function measure() {
  const el = document.querySelector('#character');
  const motion = document.querySelector('#dragon-motion');
  const frame = () => new Promise(requestAnimationFrame);
  const round = n => Math.round(n * 100) / 100;
  function stats(times) {
    if (times.length < 2) throw Error('No animation samples');
    const gaps = times.slice(1).map((t, i) => t - times[i]).sort((a, b) => a - b);
    const elapsed = times.at(-1) - times[0];
    return {
      frames: times.length, fps: round(1000 * gaps.length / elapsed),
      p95Ms: round(gaps[Math.ceil(gaps.length * .95) - 1]),
      maxMs: round(gaps.at(-1)), over50ms: gaps.filter(n => n > 50.1).length
    };
  }

  // Drive gaze with the same time-based trajectory at every refresh rate.
  // A single frame can touch multiple ear and hair patches.
  const display = [], draws = [];
  const prototype = CanvasRenderingContext2D.prototype;
  const write = prototype.putImageData;
  prototype.putImageData = function (...args) {
    const result = write.apply(this, args);
    const t = document.timeline.currentTime;
    if (this.canvas === motion && draws.at(-1) !== t) draws.push(t);
    return result;
  };
  function cursor(t) {
    deliver('pet-cursor', { x: innerWidth * (.5 + 2 * Math.sin(t / 240)),
      y: innerHeight * (.5 + .8 * Math.cos(t / 240)) });
  }
  const start = await frame();
  let t = start;
  while (t - start < 3000) {
    cursor(t - start);
    t = await frame();
    if (t - start >= 600) display.push(t);
  }
  prototype.putImageData = write;
  const follow = stats(draws.filter(n => n >= display[0] && n <= display.at(-1)));
  deliver('pet-cursor', { x: innerWidth / 2, y: innerHeight / 2 });

  const edge = phase => deliver('pet-gesture', { phase, x: innerWidth / 2, y: innerHeight / 2 });
  // The first observed vertical compression is the feedback event. This
  // excludes time spent outside the page before a native event is delivered.
  async function press(hold) {
    await frame();
    const begin = performance.now();
    edge('press');
    if (!hold) edge('release');
    let firstMs, minY = 1, y, released = !hold;
    do {
      await frame();
      const m = new DOMMatrixReadOnly(getComputedStyle(el).transform);
      y = Math.hypot(m.c, m.d);
      minY = Math.min(minY, y);
      const elapsed = performance.now() - begin;
      if (y < .999 && firstMs == null) firstMs = round(elapsed);
      if (!released && elapsed >= 750) {
        if (Math.abs(y - .91) > .003) throw Error('Missing hold pose');
        edge('release');
        released = true;
      }
    } while (performance.now() - begin < (hold ? 1500 : 750));
    if (firstMs == null || minY > .97 || Math.abs(y - 1) > .003) throw Error('Missing press feedback or rebound');
    return { firstMs, minY: round(minY), releasedY: round(y) };
  }
  const taps = [await press(false), await press(false)];
  const hold = await press(true);

  // Score entrance and exit separately, excluding the intentional still pose.
  const enter = [], exit = [], prayerClock = [];
  let previous = 0, firstMs, peakMs;
  const begin = performance.now();
  deliver('expression', { name: 'prayer', source: 'preview' });
  if (el.dataset.expression !== 'prayer') throw Error('Prayer did not start');
  while (el.dataset.expression === 'prayer') {
    if (performance.now() - begin > 5000) throw Error('Prayer did not finish');
    const now = await frame();
    prayerClock.push(now);
    const amount = Number(el.style.getPropertyValue('--prayer-energy-opacity'));
    if (amount > previous) {
      enter.push(now);
      firstMs ??= round(performance.now() - begin);
      if (amount >= .999) peakMs ??= round(performance.now() - begin);
    }
    if (amount < previous) exit.push(now);
    previous = amount;
  }
  if (peakMs == null) throw Error('Prayer did not reach its peak');
  return { follow, followRaf: stats(display), taps, hold,
    prayer: { firstMs, peakMs, enter: stats(enter), exit: stats(exit), raf: stats(prayerClock) } };
}

async function run(browser, folder) {
  const root = path.resolve(folder);
  const errors = [];
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 1 });
  try {
    await context.route('**/*', async route => {
      const url = new URL(route.request().url());
      const file = path.resolve(root, '.' + url.pathname);
      if (url.origin === 'http://tauri.localhost' && file.startsWith(root + path.sep)) {
        try { return await route.fulfill({ path: file }); } catch (error) { errors.push(error.message); }
      } else errors.push(url.href);
      await route.abort();
    });
    await context.addInitScript(install, { mode, scale });
    const page = await context.newPage();
    page.on('pageerror', error => errors.push(error.message));
    page.on('console', msg => { if (msg.type() === 'error') errors.push(msg.text()); });
    await page.goto('http://tauri.localhost/index.html');
    await page.waitForFunction(w => window.readyWidth === w, width, { timeout: 10000 });
    const result = await page.evaluate(measure);
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({ folder: path.relative(process.cwd(), root), browser: browser.version(),
      mode, scale, stock:values.stock, ...result }));
  } finally { await context.close(); }
}

(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')(values.stock));
  try {
    const folders = positionals.length ? positionals : [path.resolve(__dirname, '../web')];
    for (const folder of folders) await run(browser, folder);
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
