// Compare the three rendering adapters to an independent local checkout.
const assert = require('node:assert/strict');
const { realpathSync } = require('node:fs');
const path = require('node:path');
const { chromium } = require('playwright');
const current = realpathSync(process.argv[3] || path.resolve(__dirname, '../web'));
const reference = realpathSync(process.argv[2] || path.resolve(__dirname, '../../Codex-DragonGirl'));
const origin = 'http://tauri.localhost';
const sources = ['dragon-expressions', 'dragon-motion', 'eyes'].map(name => '/src/renderer/' + name + '.js');
for (const file of sources) {
  assert.notEqual(realpathSync(reference + file), realpathSync(current + file), 'Use an independent reference');
}

async function run(browser) {
  const page = await browser.newPage();
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    if (url.pathname === '/') return route.fulfill({contentType:'text/html', body:'<!doctype html>'});
    const root = url.search === '?reference' && sources.includes(url.pathname) ? reference : current;
    const file = path.resolve(root, '.' + url.pathname);
    if (!file.startsWith(root + path.sep)) return route.abort();
    return route.fulfill({path:file});
  });
  await page.goto(origin);
  const stats = await page.evaluate(async sources => {
    const { DEFAULT_CHARACTER_ASSET: asset } = await import('/src/shared/characters.js');
    const { dragonOutfit } = await import('/src/shared/dragon-gear.js');
    const { loadDragonPortrait, tintedDragonPortrait } = await import('/src/renderer/dragon-portrait.js');
    const canvas = () => Object.assign(document.createElement('canvas'), {hidden:true});
    const pair = await Promise.all(['?reference', ''].map(async suffix => {
      const [{ DragonFaces }, { DragonMotion }, { EyeTracker }] =
        await Promise.all(sources.map(src => import(src + suffix)));
      const face = new DragonFaces(canvas());
      if (!await face.prepare('heart')) throw Error('Missing atlas');
      return {face, motion:new DragonMotion(canvas(), () => {}), eyes:new EyeTracker(document.createElement('div'))};
    }));
    const counts = {face:0, motion:0, gaze:0};
    const compare = (group, stage, select) => {
      const [a, b] = pair.map(select);
      if (a.hidden || b.hidden || a.width !== b.width || a.height !== b.height) throw Error(stage + ' geometry');
      const bytes = c => new Uint32Array(c.getContext('2d').getImageData(0, 0, c.width, c.height).data.buffer);
      const left = bytes(a), right = bytes(b);
      for (let i = 0; i < left.length; i++) {
        if (left[i] !== right[i]) throw Error(group + ' ' + stage + ' pixel ' + i + ' ' + left[i] + ' vs ' + right[i]);
      }
      counts[group]++;
    };
    const footprint = f => [...new Set([f.composite, f.eyeCanvas, f.heartBase, f.heartArtwork])]
      .reduce((sum,c) => sum + c.width * c.height * 4, 0);
    let bytes;
    for (const [outfit, tone] of [['crimson-count', '#46c984'], ['crimson-count', null], ['white', null], ['moonlit-gala', '#9052ac']]) {
      const image = tintedDragonPortrait(await loadDragonPortrait(asset, dragonOutfit(outfit)), tone);
      Object.assign(image.dataset, {asset, outfit, tone:tone || 'original'});
      const model = {asset, visible:true, rect:{x:0,y:0,width:156,height:139},
        appearance:{settings:{motion:true,blinkEnabled:false}}};
      const pose = {scaleX:1,scaleY:1,translateY:0};
      for (const {motion,eyes} of pair) {
        motion.configure(image,model,false,false);
        eyes.configure(image,model,pose);
      }
      for (const shift of [[43.2,22,.24,-.205],[-43.2,-22,-.072,.0615],[.02,.15,0,0],[0,0,.21,-.18],[31,12,0,0]]) {
        for (const {motion} of pair) motion.paint(shift);
        compare('motion', outfit + shift, p => p.motion.canvas);
      }
      for (const [x,y,blink] of [[1,0,0],[0,-1,0],[-.35,.44,.5],[.3,.2,1],[-.2,-.9,0]]) {
        for (const {eyes} of pair) {
          eyes.current = {x,y};
          eyes.blink = blink;
          eyes.paint();
        }
        for (const i of [0,1]) compare('gaze', outfit + [x,y,blink,i], p => p.eyes.patches[i].canvas);
      }
      for (const {motion} of pair) motion.configure(image,model,false,false,true);
      for (const name of ['heart', 'spiral-eyes', 'white-eyes', 'grin']) {
        for (const amount of [.27,.84,1]) {
          for (const {face,motion} of pair) {
            face.paint(image,motion,name,amount,amount * 945,model.rect);
          }
          compare('face', outfit + tone + name + amount, p => p.face.canvas);
          bytes ??= pair.map(p => footprint(p.face));
        }
      }
      for (const {motion,eyes} of pair) {
        motion.reset();
        eyes.reset();
      }
    }
    return {counts, bytes};
  }, sources);
  assert.deepEqual(stats.counts, {face:48, motion:20, gaze:40});
  assert.ok(stats.bytes[1] < stats.bytes[0]);
  console.log(stats);
}

(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')());
  try { await run(browser); } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
