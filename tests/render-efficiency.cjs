// Offline WebView renderer regression. The required reference is a read-only
// local checkout. Only the two animation modules under test come from there.
const assert = require('node:assert/strict');
const path = require('node:path');
const { realpathSync } = require('node:fs');
const root = path.resolve(__dirname,'../web');
if (!process.argv[2]) {
  console.error('请提供原版参考目录，例如 node tests/render-efficiency.cjs ../Codex-DragonGirl');
  process.exit(2);
}
const reference = realpathSync(process.argv[2]);
for (const name of ['dragon-motion.js','dragon-expressions.js']) {
  const modulePath = base => realpathSync(path.join(base,'src','renderer',name));
  assert.notEqual(path.relative(modulePath(reference),modulePath(root)),'','参考目录不能指向 Rust 版自身');
}
const { chromium } = require('playwright');
const origin = 'http://tauri.localhost';

async function run(browser) {
  const page = await browser.newPage({viewport:{width:260,height:231}});
  const errors = [];
  page.setDefaultTimeout(10000);
  page.on('pageerror', error => errors.push(error.message));
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    const upstream = url.search === '?reference' &&
      /^\/src\/renderer\/dragon-(?:motion|expressions)\.js$/.test(url.pathname);
    const dir = upstream ? reference : root;
    const file = path.resolve(dir, '.' + url.pathname);
    if (!file.startsWith(dir + path.sep)) return route.abort();
    return route.fulfill({path:file});
  });
  await page.addInitScript(() => {
    const subscriptions = {};
    window.fullReads = 0;
    const read = CanvasRenderingContext2D.prototype.getImageData;
    CanvasRenderingContext2D.prototype.getImageData = function(x,y,w,h,...rest) {
      if (w === 1330 && h === 1182) window.fullReads++;
      return read.call(this,x,y,w,h,...rest);
    };
    window.deliver = (name,payload) => subscriptions[name]({payload});
    window.fixture = {
      settings:{soundEnabled:false,motion:false,blinkEnabled:false,eyeTracking:false,
        dragonOutfitId:'crimson-count',dragonHairstyleId:'double-buns',dragonEyeId:'custom',dragonEyeColor:'#46c984'},
      usage:null,instance:{taskState:'idle'}
    };
    window.__TAURI__ = {
      event:{listen:async(name,cb) => { subscriptions[name]=cb; }},
      core:{invoke:async (name,data) => {
        if (name === 'backend') return structuredClone(fixture);
        if (name === 'ready') window.shape = data;
      }}
    };
  });
  await page.goto(origin+'/index.html');
  await page.waitForFunction(() => window.shape && document.querySelector('#portrait')?.dataset.outfit === 'crimson-count');
  const start = await page.evaluate(() => {
    const full = node => node.width === 1330 && node.height === 1182;
    return {mask:shape.mask.length, reads:fullReads,
      allocated:[...document.querySelectorAll('#prayer-portrait,#prayer-half')].filter(full).length};
  });
  assert.equal(start.mask,260*231);
  assert.equal(start.allocated,0);
  // The shared foreground may read the entire image once. Replacing the
  // outfit must not read a second full-resolution copy for JS hit testing.
  assert.ok(start.reads <= 1);
  const prayer = () => page.evaluate(() => {
    deliver('expression',{name:'prayer',source:'preview'});
    const canvas=document.getElementById('prayer-portrait');
    if (canvas.hidden || !canvas.width) throw Error('prayer missing');
    const images = [canvas,document.getElementById('prayer-half')].map(layer =>
      layer.getContext('2d').getImageData(319,602,718,273).data);
    const sums = images.map(bytes => bytes.reduce((sum,b)=>sum+b,0));
    deliver('pet-visible',false);
    const after = [canvas.width,document.getElementById('prayer-half').width];
    deliver('pet-visible',true);
    return {sums,after};
  });
  const first = await prayer();
  assert.deepEqual(first.after,[0,0]);
  assert.ok(first.sums.every(n=>n>0));
  assert.deepEqual(await prayer(), first);
  // Keep the prayer active while switching between the fitted white composite
  // and the full-size eyelid atlas. Only end it once each route was exercised.
  const changeOutfit = async (outfit, tone = '#46c984') => {
    await page.evaluate(([dragonOutfitId, dragonEyeColor]) => {
      deliver('pet-state',{...fixture, settings:{...fixture.settings,dragonOutfitId,dragonEyeColor}});
    },[outfit,tone]);
    await page.waitForFunction(([outfit,tone]) => {
      const art = document.getElementById('portrait');
      return art.dataset.outfit === outfit && art.dataset.tone === tone;
    },[outfit,tone]);
    const state = await page.evaluate(() => {
      const closed = document.getElementById('prayer-portrait');
      const half = document.getElementById('prayer-half');
      const composite = closed.hasAttribute('data-composite');
      const pixels = c => c.getContext('2d').getImageData(...(composite
        ? [0,0,c.width,c.height] : [319,602,718,273])).data.reduce((sum,b)=>sum+b,0);
      return {pose:document.getElementById('character').dataset.expression,
        composite, closed:[closed.width,closed.height], half:[half.width,half.height],
        visible:!closed.hidden && half.hidden && !document.getElementById('prayer-hands').hidden,
        sums:(composite ? [closed] : [closed,half]).map(pixels)};
    });
    assert.equal(state.pose,'prayer');
    assert.equal(state.visible,true);
    assert.equal(state.composite,outfit === 'white');
    assert.deepEqual(state.closed,state.composite ? [260,231] : [1330,1182]);
    if (!state.composite) assert.deepEqual(state.half,[1330,1182]);
    assert.ok(state.sums.every(n=>n>0));
    return state.sums;
  };
  const finishPrayer = async () => {
    await page.evaluate(() => deliver('pet-click',false));
    await page.waitForFunction(() => document.getElementById('character').dataset.expression !== 'prayer');
    assert.deepEqual(await page.evaluate(() => ['prayer-portrait','prayer-half'].map(id => {
      const layer = document.getElementById(id);
      return [layer.hidden,layer.width*layer.height];
    })),[[true,0],[true,0]]);
  };
  await page.evaluate(() => deliver('expression','prayer'));
  const whitePrayer = await changeOutfit('white');
  const seasonalPrayer = await changeOutfit('pumpkin-witch');
  assert.deepEqual(seasonalPrayer,first.sums);
  assert.notEqual((await changeOutfit('pumpkin-witch','#c265f5'))[1],seasonalPrayer[1]);
  assert.deepEqual(await changeOutfit('moonlit-gala'),first.sums);
  assert.notEqual((await changeOutfit('moonlit-gala','#9052ac'))[1],first.sums[1]);
  assert.deepEqual(await changeOutfit('white'),whitePrayer);
  await finishPrayer();
  await page.evaluate(() => deliver('expression','prayer'));
  assert.deepEqual(await changeOutfit('mint-ghost'),first.sums);
  await finishPrayer();
  const stats = await page.evaluate(async () => {
    const motion = './src/renderer/dragon-motion.js', faces = './src/renderer/dragon-expressions.js';
    const {DragonMotion} = await import(motion);
    const {DragonFaces} = await import(faces);
    const oldMotion = (await import(motion+'?reference')).DragonMotion;
    const oldFaces = (await import(faces+'?reference')).DragonFaces;
    const image = document.getElementById('portrait');
    const layer = () => {
      const c=document.createElement('canvas');
      c.hidden=true;
      return c;
    };
    let compared = 0;
    const compare = (a,b) => {
      if (a.hidden!==b.hidden || a.width!==b.width || a.height!==b.height) throw Error('frame mismatch');
      if(a.hidden) return;
      const pixels = c => new Uint32Array(c.getContext('2d').getImageData(0,0,c.width,c.height).data.buffer);
      const left=pixels(a), right=pixels(b);
      for (let i=0;i<left.length;i++) if (left[i]!==right[i]) throw Error('pixel mismatch at '+i);
      compared++;
    };
    const a=new oldMotion(layer(),()=>{}), b=new DragonMotion(layer(),()=>{});
    const oldFace=new oldFaces(layer()), newFace=new DragonFaces(layer());
    const rect={width:260,height:231};
    const model={asset:image.dataset.asset,rect,visible:true,appearance:{settings:{motion:true}}};
    const frames = Array.from({length:100}, (_,i)=>[31*Math.sin(i/8),15*Math.cos(i/9),.17*Math.sin(i/3),-.12*Math.cos(i/4)]);
    const {loadDragonPortrait} = await import('./src/renderer/dragon-portrait.js');
    const white = await loadDragonPortrait(model.asset);
    // Exercise the unmasked cowlick as well as the covered hat.
    for (const [art,native] of [[image,true],[white,true],[white,false]]) {
      for(const m of [a,b]) m.configure(art,model,false,false,native);
      for (const frame of [[0,10,.03,0],frames[0],frames[10],frames[80],[30,0,0,0],frames[13]]) {
        a.paint(frame);
        b.paint(frame);
        compare(a.canvas,b.canvas);
      }
    }
    for(const f of [oldFace,newFace]) await f.prepare('heart');
    const idleMotion={canvas:{hidden:true}};
    const testFace = () => {
      oldFace.paint(image,idleMotion,'heart',.84,300,rect);
      newFace.paint(image,idleMotion,'heart',.84,300,rect);
      compare(oldFace.canvas,newFace.canvas);
    };
    testFace();
    const buffers = [newFace.composite,newFace.eyeCanvas,newFace.heartBase,newFace.heartArtwork];
    if (buffers.some(layer=>!layer)) throw Error('missing face buffer');
    const bytes = () => [...new Set(buffers)].reduce((n,c)=>n+c.width*c.height*4,0);
    const active = bytes();
    newFace.reset();
    // Observe timings only. Hardware speed and background load vary.
    const paint = m => {
      const start=performance.now();
      for (const frame of frames) m.paint(frame);
      return performance.now()-start;
    };
    const samples = [[],[]];
    for (let i=0;i<7;i++) {
      for(const n of [i%2,1-i%2]) samples[n].push(paint(n ? b : a));
    }
    a.reset(); b.reset();
    await new Promise(resolve=>setTimeout(resolve,3200));
    const idle = bytes();
    if (newFace.image || newFace.whiteEyes) throw Error('retained face');
    testFace();
    const median = values => values.sort((x,y)=>x-y)[3];
    return {compared,active,idle,msPer100Frames:samples.map(median)};
  });
  assert.equal(stats.idle,0);
  assert.equal(stats.compared,20,JSON.stringify(stats));
  assert.deepEqual(errors,[]);
  console.log({start,reference,prayerOutfitSwitch:true,...stats});
  await page.close();
}

(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')());
  try { await run(browser); } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode=1; });
