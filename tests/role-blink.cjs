// Run with node tests/role-blink.cjs using the same Playwright setup as frontend.cjs.
const assert = require('node:assert/strict');
const path = require('node:path');
const { chromium } = require('playwright');
const root = path.resolve(__dirname, '../web');
const origin = 'http://tauri.localhost';

async function checkRoles() {
  const { DRAGON_COS, DOULONG } = await import('./src/shared/dragon-cos.js');
  const { dragonHairstyle } = await import('./src/shared/dragon-gear.js');
  const { EYE_ARTWORK } = await import('./src/shared/gaze.js');
  const { loadDragonPortrait } = await import('./src/renderer/dragon-portrait.js');
  const { EyeTracker } = await import('./src/renderer/eyes.js');
  const asset = new URL(dragonHairstyle('loose').image, location.href).href;
  const failures = [];
  const output = new OffscreenCanvas(720, 300).getContext('2d', { willReadFrequently: true });
  const at = (x, y) => 4 * ((y - 570) * 720 + x - 300);

  // A stale iris edge leaves two dark runs separated by skin. Exclude the face
  // outline and hair using the artwork's clean eyelid layer, never a golden image.
  function doubleRimRows(frame, clean, rightEye) {
    let rows = 0;
    const start = rightEye ? 753 : 716;
    for (let y = start; y < start + 66; y++) {
      let rim = false, gap = false;
      for (let offset = 0; offset <= 56; offset++) {
        const x = rightEye ? 926 - offset : 391 + offset;
        const i = at(x, y);
        if (clean[i + 3] < 250 || clean[i + 1] < 200) continue;
        const green = frame[i + 1];
        if (gap && green < 150) { rows++; break; }
        if (rim && offset < 30 && green >= 195) gap = true;
        // At low resolution interpolation also darkens the last 1–2 skin pixels
        // next to the cheek. A detached rim has skin on the outer side too.
        const outside = at(x + (rightEye ? 3 : -3), y);
        if (offset <= 24 && green < 180 && clean[outside + 1] >= 200 && clean[outside + 3] >= 250) rim = true;
      }
    }
    return rows;
  }

  // The iris still has to follow the pointer while the fringe stays put.
  function irisEdge(frame) {
    for (let x = 605; x >= 510; x--) {
      if (frame[at(x, 730) + 1] < 150) return x;
    }
    return NaN;
  }

  for (const { id } of [...DRAGON_COS, DOULONG]) {
    const image = await loadDragonPortrait(asset, undefined, { dragonCosId: id });
    const clean = image.whiteBlinkClean.getContext('2d').getImageData(300, 570, 720, 300).data;
    for (const scale of [.34, 1]) {
      const tracker = new EyeTracker(document.createElement('div'));
      tracker.resolution = scale;
      tracker.patches = EYE_ARTWORK.eyes.map((eye, i) => tracker.createPatch(image, eye, i));
      function render(x, blink, y = 0) {
        tracker.current = { x, y };
        tracker.blink = blink;
        tracker.paint();
        output.clearRect(0, 0, 720, 300);
        output.drawImage(image, -300, -570);
        for (const { canvas, eye } of tracker.patches) {
          if (!canvas.hidden) output.drawImage(canvas, eye.x - 300, eye.y - 570, eye.width, eye.height);
        }
        return output.getImageData(0, 0, 720, 300).data;
      }
      const right = render(1, .2), left = render(-1, .2), closed = render(1, 1);
      const label = id + ' @ ' + scale;
      if (!(irisEdge(right) - irisEdge(left) > 6)) failures.push(label + ' iris did not follow gaze');
      for (const [frame, rightEye] of [[right, false], [left, true]]) {
        const split = doubleRimRows(frame, clean, rightEye);
        if (split > 3) failures.push(label + (rightEye ? ' right' : ' left') + ' double iris rim on ' + split + ' rows');
      }

      // Above the new eyelash and below the iris there must be no old dark arc.
      const up = render(0, .2, -1), down = render(0, .2, 1);
      for (const [frame, x0, y0] of [[up, 425, 629], [up, 807, 648], [down, 790, 849]]) {
        let dark = 0;
        for (let x = x0; x < x0 + 50; x++) for (let y = y0; y < y0 + 10; y++) {
          if (frame[at(x, y) + 1] < 135) dark++;
        }
        if (dark > 3) failures.push(label + ' residual arc at ' + x0 + ',' + y0 + ' dark=' + dark);
      }

      const opposite = render(-1, 1);
      if (!closed.every((value, i) => value === opposite[i])) failures.push(label + ' closed eyes moved');

      // Both strips sit above the moving lash. Switching gaze must leave bangs fixed.
      for (const [x0, y0] of [[525, 610], [716, 620]]) {
        let changed = 0;
        for (let x = x0; x < x0 + 50; x++) for (let y = y0; y < y0 + 20; y++) {
          const i = at(x, y);
          if (Math.abs(right[i + 1] - left[i + 1]) > 20) changed++;
        }
        if (changed > 5) failures.push(label + ' fringe moved at x=' + x0 + ' on ' + changed + ' pixels');
      }

      // Across the centre of each shut eye expect skin above one opaque eyelash.
      for (const [x0, y0] of [[455, 708], [790, 744]]) {
        let pigment = 0, ink = 0;
        for (let x = x0; x < x0 + 60; x++) for (let y = y0; y < y0 + 80; y++) {
          const g = closed[at(x, y) + 1];
          if (y < y0 + 25 && g < 190) pigment++;
          if (g < 100) ink++;
        }
        if (pigment > 5 || ink < 60 * 15 || ink > 60 * 30)
          failures.push(label + ' incomplete closure at x=' + x0 + ' pigment=' + pigment + ' ink=' + ink);
      }
    }
  }
  return failures;
}

(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')());
  try {
    const page = await browser.newPage();
    await page.route('**/*', route => {
      const url = new URL(route.request().url());
      if (url.origin !== origin) return route.abort();
      if (url.pathname === '/') return route.fulfill({ contentType: 'text/html', body: '<!doctype html>' });
      const file = path.resolve(root, '.' + url.pathname);
      if (!file.startsWith(root + path.sep)) return route.abort();
      return route.fulfill({ path: file });
    });
    await page.goto(origin);
    assert.deepEqual(await page.evaluate(checkRoles), []);
    console.log('Role blink checks passed at 34% and 100% eye resolution.');
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
