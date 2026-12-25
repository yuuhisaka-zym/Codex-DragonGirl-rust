// Playwright drives the real pet and canvas modules. Only the native IPC
// boundary is mocked, so no desktop mouse, live account or tray is involved.
const assert = require('node:assert/strict');
const path = require('node:path');
const { chromium } = require('playwright');

const root = path.resolve(__dirname, '../web');
const origin = 'http://tauri.localhost';

function installBridge() {
  const handlers = new Map();
  window.deliver = (name, payload) => handlers.get(name)({payload});
  window.bubbles = [];
  window.updatePet = ({remaining = 80, taskTime = '', unavailable = false, settings = {}} = {}) => {
    const state = {
      appearance: {scale: .6}, accountKey: 'fixture',
      settings: {soundEnabled:false, pinnedBubble:true, motion:true, expressionsEnabled:true,
        dragonHairstyleId:'ponytail', dragonOutfitId:'moonlit-gala', ...settings},
      active: Boolean(taskTime), taskTime, poseSeq:0, prayer:false,
      instance: {taskState:taskTime ? 'working' : 'idle', quotaUnavailable:unavailable,
        quota:{buckets:[
          {windows:[{minutes:10080,remaining:97}]},
          {id:'codex', windows:[{minutes:300,remaining:99},{minutes:10080,remaining}]}
        ]}},
      usage: unavailable ? null : {text:'周额度 ' + remaining + '%'}
    };
    if (handlers.has('pet-state')) deliver('pet-state', state);
    return state;
  };
  window.__TAURI__ = {
    event:{listen:async (name,callback) => { handlers.set(name,callback); }},
    core:{invoke:async (name,data) => {
      if (name === 'backend' && data.method === 'pet-state') return updatePet();
      if (name === 'ready') window.size = [data.width,data.height];
      if (name === 'bubble') bubbles.push(data.model);
    }}
  };
}

// Match the Electron smoke test's 60% mouth region and contrast thresholds.
function hasTeeth() {
  const layer = document.getElementById('dragon-expression');
  if (layer.hidden || document.getElementById('character').dataset.expression !== 'grin') return false;
  const {width,height} = layer;
  const {data} = layer.getContext('2d').getImageData(Math.floor(width*.405), Math.floor(height*.71),
    Math.round(width*.168), Math.round(height*.069));
  let dark = 0, light = 0;
  for (let i = 0; i < data.length; i += 4) {
    if (data[i] < 120 && data[i+3] > 220) dark++;
    if (data[i] > 230 && data[i+2] > 238) light++;
  }
  return dark >= 20 && light >= 12;
}

async function run(browser) {
  const page = await browser.newPage({viewport:{width:156, height:139},deviceScaleFactor:1});
  const errors = [];
  page.on('pageerror',error=>errors.push(error.message));
  page.on('console',message=>{ if (message.type() === 'error') errors.push(message.text()); });
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    const file = path.resolve(root, '.' + url.pathname);
    if (url.origin !== origin || !file.startsWith(root + path.sep)) return route.abort();
    return route.fulfill({path:file});
  });
  await page.addInitScript(installBridge);
  await page.goto(origin + '/index.html');
  page.setDefaultTimeout(4500);
  await page.waitForFunction(() => window.size && document.querySelector('#portrait')?.dataset.outfit === 'moonlit-gala');
  assert.deepEqual(await page.evaluate(() => window.size), [156,139]);
  await page.evaluate(() => {
    deliver('pet-work-area',{x:-1764,y:-941,width:1920,height:1080});
    const pet = document.querySelector('#character');
    // Remember even transient grin states in the cancellation scenarios.
    window.grins = 0;
    new MutationObserver(records => {
      if (pet.dataset.expression === 'grin' || records.some(r => r.oldValue === 'grin')) grins++;
    }).observe(pet,{attributeFilter:['data-expression'],attributeOldValue:true});
  });
  const update = options => page.evaluate(opts=>{ updatePet(opts); },options);
  const tap = async (kind,expression) => {
    const model = await page.evaluate(() => {
      const count = bubbles.length;
      deliver('pet-gesture',{phase:'press',x:78,y:92});
      deliver('pet-gesture',{phase:'release',x:78,y:92});
      deliver('pet-click',false);
      if (bubbles.length !== count + 1) throw Error('Expected one bubble update per character tap');
      return bubbles.at(-1);
    });
    assert.equal(model?.kind ?? null,kind);
    if (kind === 'speech' || kind === 'usage') assert.ok(model.text.length > 1);
    if (expression) await page.waitForFunction(name =>
      document.getElementById('character').dataset.expression === name,expression);
    return model;
  };

  // Do not wait for the previous grin to finish before the next cycle starts.
  // The 5h window stays at 99%, including when the weekly value is unreadable.
  const cases = [
    [{remaining:80}, 'usage', 'happy'],
    [{remaining:10,taskTime:'已用 20 秒 · 估算中'}, 'task-time', 'happy'],
    [{remaining:9}, 'usage', 'spiral-eyes'],
    [{unavailable:true}, 'usage', 'spiral-eyes']
  ];
  for (const [options,kind,expression] of cases) {
    await update(options);
    const model = await tap(kind,expression);
    if (options.taskTime) {
      assert.equal(model.text,options.taskTime);
      await page.evaluate(() => deliver('task-runtime',{active:true,taskTime:'已用 21 秒 · 估算中',poseSeq:0}));
      assert.equal(await page.evaluate(() => bubbles.at(-1).text),'已用 21 秒 · 估算中');
    }
    await tap('speech',expression);
    await tap(null,'grin');
    await page.waitForFunction(hasTeeth);
  }
  // A late default tap expression must not overwrite the last grin.
  await page.waitForTimeout(300);
  assert.equal(await page.evaluate(hasTeeth),true);
  await page.waitForFunction(() => document.getElementById('dragon-expression').hidden &&
    !document.getElementById('character').dataset.expression);
  await page.evaluate(() => { grins = 0; });

  // Menu speech and notices replace any previous tap dialogue. Dismissing
  // them on the character must use the normal quota-based expression.
  await update({});
  await tap('usage','happy');
  await tap('speech','happy');
  await page.evaluate(() => deliver('expression','speak'));
  assert.equal(await page.evaluate(() => bubbles.at(-1).kind),'speech');
  await tap(null,'happy');
  await tap('usage','happy');
  await tap('speech','happy');
  await page.evaluate(() => deliver('notice',{text:'提醒'}));
  assert.equal(await page.evaluate(() => bubbles.at(-1).kind),'notice');
  await tap(null,'happy');

  // A timeout or ellipse click closes speech without a character poke.
  await update({settings:{pinnedBubble:false,bubbleSeconds:1}});
  await tap('usage','happy');
  await tap('speech','happy');
  await page.waitForFunction(() => bubbles.at(-1) === null);
  await update({});
  await tap('usage','happy');
  await tap('speech','happy');
  await page.evaluate(() => {
    const channel = new BroadcastChannel('dragon-pet-bubble');
    const {showId,kind,revision} = bubbles.at(-1);
    channel.postMessage({showId,kind,revision,action:'advance'});
    channel.close();
  });
  await page.waitForFunction(() => bubbles.at(-1) === null);
  assert.equal(await page.evaluate(() => grins),0);

  // Let the second tap expire as an expression, but keep the speech bubble
  // pinned. The third tap has no double- or triple-click deadline.
  await tap('usage','happy');
  await tap('speech','happy');
  await page.waitForFunction(() => !document.getElementById('character').dataset.expression);
  await tap(null,'grin');
  await page.waitForFunction(hasTeeth);
  await update({settings:{expressionsEnabled:false}});
  await page.waitForFunction(() => !document.getElementById('character').dataset.expression);
  await page.evaluate(() => { grins = 0; });
  for (const kind of ['usage','speech',null]) await tap(kind);
  await page.waitForTimeout(250);
  assert.deepEqual(await page.evaluate(() => [grins,document.getElementById('character').dataset.expression || null,
    document.getElementById('dragon-expression').hidden]),[0,null,true]);
  assert.deepEqual(errors,[]);
  console.log('60% 星月礼服单马尾连续轻点 12 次通过，四轮呲牙像素、延迟收尾、菜单、通知、超时、气泡点击和禁用表情通过');
}

(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')());
  try { await run(browser); } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
