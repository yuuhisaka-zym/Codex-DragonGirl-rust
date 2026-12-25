// Exercise the shipped overlay, with a virtual clock and only the Tauri boundary mocked.
const assert = require('node:assert/strict');
const path = require('node:path');
const { chromium } = require('playwright');
const root = path.resolve(__dirname,'../web');
const origin = 'http://tauri.localhost';

function installFixture() {
  const frames = new Map();
  const calls = [];
  let next = 0, receive;
  window.requestAnimationFrame = callback => { frames.set(++next,callback); return next; };
  window.cancelAnimationFrame = id => frames.delete(id);
  window.__TAURI__ = {
    event:{listen:async (name,callback) => {
      if (name !== 'wave-origin') throw Error(name);
      receive = callback;
    }},
    core:{invoke:async name => {
      if (!receive) throw Error('Wave signaled before binding its origin listener');
      calls.push(name);
    }}
  };
  window.waveTest = {
    calls,
    move:payload => receive({payload}),
    step(ms) {
      if (frames.size !== 1) throw Error('Expected a single active wave at '+ms+'ms');
      const [id,draw] = frames.entries().next().value;
      frames.delete(id);
      draw(10000 + ms);
      return {pending:frames.size,calls};
    },
    // Sample in CSS units, regardless of the backing store's DPI / memory cap.
    sample(x,y) {
      const canvas = document.querySelector('canvas');
      const {width,height} = canvas;
      const context = canvas.getContext('2d');
      const pixel = (v,size,css) => Math.max(0,Math.min(size-1,Math.floor(v*size/css)));
      const row = context.getImageData(0,pixel(y,height,innerHeight),width,1).data;
      const offset = pixel(x,width,innerWidth)*4;
      const levels = new Set();
      for (let i=0; i<width; i++) {
        const alpha = row[4*i+3];
        if (Math.abs(i*innerWidth/width-x)>150 && alpha>=12) levels.add(alpha);
      }
      return {width,height,rgba:Array.from(row.slice(offset,offset+4)),levels:levels.size};
    }
  };
}

async function check(browser,deviceScaleFactor,outside) {
  const viewport = {width:1280,height:780};
  const page = await browser.newPage({viewport,deviceScaleFactor,reducedMotion:'reduce'});
  const errors = [];
  page.on('pageerror',e => errors.push(e.message));
  await page.route('**/*',route => {
    const url = new URL(route.request().url());
    const file = path.resolve(root,'.'+url.pathname);
    if (url.origin !== origin || !file.startsWith(root+path.sep)) return route.abort();
    return route.fulfill({path:file});
  });
  await page.addInitScript(installFixture);
  try {
    await page.goto(origin+'/src/renderer/prayer-wave.html');
    await page.waitForFunction(()=>waveTest.calls.length>0,null,{polling:25,timeout:5000});
    assert.deepEqual(errors,[]);
    assert.deepEqual(await page.evaluate(()=>waveTest.calls),['wave_ready']);
    const canvas = page.locator('canvas');
    assert.deepEqual(await canvas.boundingBox(),{x:0,y:0,...viewport});
    assert.equal(await canvas.evaluate(el=>getComputedStyle(el).pointerEvents),'none');

    // A 60% pet in the lower right. In desktop mode both axes may lie outside Codex.
    const box = {left:(outside ? -300 : 1124)/1280,top:(outside ? 900 : 641)/780,
      width:156/1280,height:139/780};
    const palm = outside ? [0,780] : [1202,641+139*.89];
    const sample = (x,y)=>page.evaluate(([x,y])=>waveTest.sample(x,y),[x,y]);
    const step = ms=>page.evaluate(ms=>waveTest.step(ms),ms);
    await page.evaluate(payload=>waveTest.move(payload),box);
    await step(0);
    const flash = await sample(...palm);
    const ratio = Math.min(deviceScaleFactor,2,Math.sqrt(5000000/(1280*780)));
    assert.deepEqual([flash.width,flash.height],[Math.round(1280*ratio),Math.round(780*ratio)]);
    assert.ok(flash.rgba[3]>190 && flash.rgba[2]>235,'Missing palm flash');
    assert.equal((await sample(640,390)).rgba[3],0,'Background must be transparent');

    // A tiny character-sized ripple cannot reach this area or show a wide gradient.
    await step(1250);
    const band = await sample(...palm);
    assert.ok(band.levels>=30,'No continuous gradient beyond 150px');
    assert.ok(band.rgba[3]<55,'Flash should have faded');
    const distance = Math.hypot(Math.max(palm[0],1280-palm[0]),palm[1]);
    const p = 1250/8000;
    const width = 80*(1-p)**1.5+30;
    const crest = 10+(distance+24)*(1-(1-p)**3)+.308*width;
    const [r,g,b,a] = (await sample(palm[0]+(outside?crest:-crest),palm[1])).rgba;
    assert.ok(b>r && r>g && g>145 && a>95 && a<155,'Wrong violet crest at '+crest);

    // Resize the host and send a new normalized position without resetting the clock.
    const large = {width:1800,height:1000};
    await page.setViewportSize(large);
    await page.evaluate(()=>window.dispatchEvent(new Event('resize')));
    await step(2020);
    const scaled = await sample(palm[0]*large.width/1280,palm[1]*large.height/780);
    assert.ok(scaled.rgba[3]>=18 && scaled.rgba[3]<55,'Resize lost the palm afterglow or restarted the flash');
    await page.evaluate(()=>waveTest.move({left:.8,top:.78,width:.1,height:.2}));
    await step(2900);
    const corner = await sample(10,10);
    const scale = Math.min(deviceScaleFactor,2,Math.sqrt(5000000/(1800*1000)));
    assert.deepEqual([corner.width,corner.height],[Math.round(1800*scale),Math.round(1000*scale)]);
    assert.ok(corner.rgba[3]<12,'Ripple reached the far corner too soon');
    const moved = await sample(1530,958);
    assert.ok(moved.rgba[3]>=15 && moved.rgba[3]<45 && moved.levels>=30,'Reposition lost the wave');
    let peak = 0;
    for (const ms of [4600,4900,5200,5400,5600,5800]) {
      await step(ms);
      peak = Math.max(peak,(await sample(10,10)).rgba[3]);
    }
    assert.ok(peak>=12,'Far corner never reached');
    assert.deepEqual(await step(7999),{pending:1,calls:['wave_ready']});
    assert.ok((await sample(10,10)).rgba[3]<2,'Ripple did not fade');
    assert.deepEqual(await step(8000),{pending:0,calls:['wave_ready','wave_finished']});
    assert.deepEqual(errors,[]);
    console.log({deviceScaleFactor,outside,levels:band.levels,farCornerPeak:peak,finishedMs:8000});
  } finally { await page.close(); }
}

(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')());
  try {
    await check(browser,1,false);
    await check(browser,1.5,true);
    await check(browser,2.5,false);
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode=1; });
