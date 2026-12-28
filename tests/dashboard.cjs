// Optional Playwright test, no Electron, web connection or real account data.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');
const root = path.resolve(__dirname,'..');
const web = path.join(root,'web');
const config = JSON.parse(fs.readFileSync(path.join(root,'tauri.conf.json'),'utf8'));
const defaults = require('../src/default-settings.json');
const current = '1.10.7';
const origin = 'http://tauri.localhost';
const importedHome = '/example/imported-profile';
const available = {status:'available', current, error:'',
  release:{version:'2.0.0',notes:'- 离线测试',published:'2026-01-01T00:00:00Z'}};

// Only the IPC boundary is mocked. Load the real dashboard, styles, audio and
// portrait assets from web/ and observe the values the form actually submits.
function installFixture({settings, shellVersion, importedHome, current, available}) {
  const listeners = new Map();
  const usage = {total:150, input:100, output:50, cached:10, reasoning:0, requests:1,
    coverage:1, pricedTokens:150, cost:0.001, daily:{}, models:{}, threads:[], unpriced:[]};
  const sample = window.sample = {
    settings, shellVersion, appVersion:current, systemZone:'UTC', nativeDesktop:true, startupSupported:true,
    appearance:{scale:1}, today:{...usage, homes:{demo:150}}, summary:usage,
    instances:[{id:'demo', name:'示例', home:'/example/demo', origin:'manual',
      quota:{capturedAt:Date.now(), buckets:[{plan:'plus', windows:[{minutes:300, remaining:73}]}]}}],
  };
  window.calls = [];
  window.menuPending = 'cached';
  window.cachedUpdate = available;
  window.deliver = (channel,payload) => listeners.get(channel)?.({payload:structuredClone(payload)});
  window.__TAURI__ = {
    event:{listen:async(name,cb) => {
      listeners.set(name,cb);
      return () => listeners.delete(name);
    }},
    core:{invoke:async(channel,{method,params} = {}) => {
      const key = channel === 'backend' ? (method === 'command' ? params.command : method) : channel;
      window.calls.push(key);
      const value = structuredClone(params?.value);
      switch (key) {
        case 'snapshot': return structuredClone(sample);
        case 'render_status': return {active:'normal', restartAllowed:true};
        case 'startup-status': return {supported:true, message:'演示 · ' + sample.settings.startupMode};
        case 'report': return structuredClone(usage);
        case 'reset-view': return;
        case 'release-history': return [];
        case 'update-status': return window.cachedUpdate || {status:'current', current};
        case 'update-check': return window.updateFixture || {status:'error', current, error:'离线测试'};
        case 'take-menu-update': {
          const pending = window.menuPending;
          window.menuPending = null;
          return pending;
        }
        case 'dragon-equipment': {
          const field = {hair:'dragonHairstyleId', clothes:'dragonOutfitId'}[value.slotId];
          if (!field) break;
          sample.settings[field] = value.itemId;
          return structuredClone(sample.settings);
        }
        case 'import-settings': return {...structuredClone(sample.settings),
          selectedHome:importedHome, manualHomes:[importedHome]};
        case 'normalize-settings': return value;
        case 'settings':
        case 'replace-settings':
          sample.settings = value;
          return structuredClone(value);
        case 'appearance':
          Object.assign(sample.appearance, value);
          return structuredClone(sample.appearance);
      }
      console.error('Unexpected dashboard IPC: ' + key);
      throw new Error('Unexpected dashboard IPC: ' + key);
    }},
  };
}

// Low-memory WebView2 can quantize some composited tiles to RGBA4444 even
// though the CSS color is correct. Check the actual pixels in the blank gutter.
async function checkWardrobeColors(page) {
  const html = page.locator('html');
  const original = await html.getAttribute('data-dashboard-theme');
  const setTheme = theme => html.evaluate((el,theme) => { el.dataset.dashboardTheme = theme; },theme);
  try {
    for (const [theme,color] of [['light','#f6f7f9'],['dark','#171620']]) {
      await setTheme(theme);
      const png = await page.screenshot({animations:'disabled',scale:'css'});
      const pixels = await page.evaluate(async data => {
        const image = new Image();
        image.src = 'data:image/png;base64,' + data;
        await image.decode();
        const {x,y,height} = document.querySelector('.content-scroll').getBoundingClientRect();
        const canvas = document.createElement('canvas');
        canvas.width = 1;
        canvas.height = Math.floor(height);
        const ctx = canvas.getContext('2d',{willReadFrequently:true});
        ctx.drawImage(image,-Math.round(x+16),-Math.round(y));
        return [32,Math.floor(height/2),canvas.height-32].map(row => {
          const [r,g,b] = ctx.getImageData(0,row,1,1).data;
          return '#' + [r,g,b].map(n => n.toString(16).padStart(2,'0')).join('');
        });
      }, png.toString('base64'));
      assert.deepEqual(pixels,[color,color,color],theme+' wardrobe background');
    }
  } finally {
    await setTheme(original);
  }
}

async function run(browser) {
  const page = await browser.newPage({viewport:{width:1150,height:820}});
  const errors = [];
  page.setDefaultTimeout(6500);
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', m => { if(m.type() === 'error') errors.push(m.text()); });
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    const file = path.resolve(web,'.'+url.pathname);
    if (url.origin !== origin || !file.startsWith(web+path.sep) || !fs.existsSync(file)) {
      errors.push('Unexpected resource ' + url.href);
      return route.abort();
    }
    return route.fulfill({path:file,headers:{'Content-Security-Policy':config.app.security.csp}});
  });
  await page.addInitScript(installFixture, {settings:defaults, shellVersion:config.version, importedHome, current, available});
  const pushScale = scale => page.evaluate(scale => {
    window.sample.appearance.scale = scale;
    window.deliver('snapshot',window.sample);
  },scale);
  const tab = name => page.locator('[data-tab="'+name+'"]').click();
  const settings = name => page.locator('[data-settings-tab="'+name+'"]').click();
  // Simulate two wakeups for a single request to an already-open dashboard.
  const requestUpdate = (action, fixture) => page.evaluate(({action, fixture}) => {
    if (action === 'cached') window.cachedUpdate = fixture;
    else window.updateFixture = fixture;
    window.menuPending = action;
    window.deliver('menu-update-check');
    window.deliver('menu-update-check');
  }, {action, fixture});
  const remoteCalls = () => page.evaluate(() => window.calls.filter(key =>
    ['update-check','release-history','open-release-history','update-release'].includes(key)));
  try {
    await page.goto(origin+'/dashboard/index.html');
    await page.waitForSelector('#metrics .metric');
    // A bubble click before the renderer was ready should open the cached
    // version, even while offline. Keep the current dashboard tab unchanged.
    await page.waitForSelector('#app-update-dialog[open]');
    assert.equal(await page.locator('#update-next').innerText(),'v2.0.0');
    await page.locator('#update-close').click();
    await requestUpdate('cached',null);
    await page.waitForFunction(() => document.getElementById('toast').textContent.includes('暂无可查看的版本详情'));
    assert.equal(await page.locator('#app-update-dialog').isVisible(),false);
    await requestUpdate('cached',{...available, error:'模拟网络错误'});
    await page.waitForSelector('#app-update-dialog[open]');
    assert.equal(await page.locator('#update-message').innerText(),'模拟网络错误');
    await page.locator('#update-close').click();
    assert.equal(await page.locator('#changelog').isVisible(),false);
    assert.deepEqual(await remoteCalls(),[]);
    assert.equal(await page.locator('#app-version').getAttribute('data-shell'),config.version);
    assert.equal(await page.locator('#app-version').getAttribute('title'),'Rust ' + config.version + ' · 上游基线 ' + current);
    assert.match(await page.locator('#accounts').innerText(), /73%/);
    await tab('usage');
    await page.waitForSelector('#export-json:enabled',{state:'attached'});
    assert.match(await page.locator('#usage-metrics').innerText(),/150/);
    await tab('dragon-config');
    await page.waitForSelector('#dragon-config-portrait[data-hairstyle="loose"]');
    await page.locator('[data-slot="hair"]').click();
    await page.locator('button.dragon-gear-option').nth(1).click();
    await page.waitForSelector('#dragon-config-portrait[data-hairstyle="ponytail"]');
    assert.equal(await page.locator('#dragon-config-portrait').getAttribute('data-outfit'),'white');
    await page.locator('[data-slot="clothes"]').click();
    const outfits = page.locator('button.dragon-gear-option');
    assert.equal(await outfits.count(),11);
    assert.equal(await outfits.nth(1).textContent(),'星月礼服');
    await outfits.nth(2).click();
    await page.waitForSelector('#dragon-config-portrait[data-outfit="pumpkin-witch"]');
    await outfits.nth(1).click();
    await page.waitForSelector('#dragon-config-portrait[data-hairstyle="ponytail"][data-outfit="moonlit-gala"]');
    await checkWardrobeColors(page);
    await tab('reset-tracker');
    await page.waitForSelector('#reset-tracker:not([hidden])');
    await tab('changelog');
    await page.waitForSelector('#release-timeline li');
    await page.locator('#check-upstream').click();
    await page.waitForSelector('#check-upstream:enabled');
    assert.equal(await page.locator('#check-upstream').textContent(),'重新检查');
    await tab('settings');
    const mode = defaults.mode === 'follow' ? 'desktop' : 'follow';
    await page.evaluate(mode => {
      window.sample.settings.mode = mode;
      window.deliver('snapshot',window.sample);
    },mode);
    await page.waitForFunction(mode => document.getElementById('display-mode').value === mode,mode);
    await settings('sound');
    await page.waitForSelector('#sound-rows .sound-row');
    await page.waitForFunction(() => document.querySelector('#audio-library-status').textContent.includes('10 段均可离线播放'));
    for (const row of ['bubble','statistics','instances','data','appearance']) await settings(row);
    const composer = page.locator('#show-composer-usage');
    assert.equal(await composer.isChecked(),false);
    await composer.click();
    const slider = page.locator('#character-scale');
    const label = page.locator('#scale-label');
    await slider.press('End');
    assert.equal(await label.innerText(),'150%');
    assert.equal(await page.evaluate(() => window.calls.includes('appearance')),false);
    await page.locator('#character-motion').click();
    await page.locator('#save-settings').click();
    await page.waitForFunction(() => window.calls.includes('settings') && document.querySelector('#dirty-hint').dataset.dirty === 'false');
    const submitted = await page.evaluate(() => window.sample);
    assert.equal(submitted.settings.dragonHairstyleId,'ponytail');
    assert.equal(submitted.settings.dragonOutfitId,'moonlit-gala');
    assert.equal(submitted.settings.mode,mode);
    assert.equal(submitted.settings.showComposerUsage,true);
    await page.evaluate(() => window.deliver('snapshot',{...window.sample,composerStatus:'paused'}));
    await page.waitForSelector('#composer-status:visible');
    assert.match(await page.locator('#composer-status').innerText(),/重新打开对话/);
    await page.evaluate(() => window.deliver('snapshot',{...window.sample,composerStatus:'ready'}));
    await page.waitForSelector('#composer-status',{state:'hidden'});
    assert.equal(submitted.settings.motion,!defaults.motion);
    assert.equal(submitted.appearance.scale,1.5);
    await pushScale(0.5);
    await page.waitForFunction(() => document.getElementById('scale-label').textContent === '50%');
    assert.equal(await slider.inputValue(),'0.5');
    await slider.press('ArrowRight');
    assert.equal(await label.innerText(),'55%');
    await pushScale(1.25);
    await page.waitForFunction(() => document.getElementById('character-scale').defaultValue === '1.25');
    assert.equal(await slider.inputValue(),'0.55');
    await page.locator('#cancel-settings').click();
    assert.equal(await label.innerText(),'125%');
    assert.equal(await page.locator('#import-character').isVisible(),false);
    assert.equal(await page.locator('#multiple-pets').isVisible(),false);
    // A saved GPU change can wait for a restart. A second unsaved draft must
    // block that action until the user discards or saves their edits.
    const choose = async (id, value) => {
      await page.locator('[data-select="'+id+'"]').click();
      await page.locator('#'+id+'-list [data-value="'+value+'"]').click();
    };
    await choose('render-mode','low-memory');
    await page.locator('#save-settings').click();
    await page.waitForSelector('#restart-pet:enabled');
    await choose('startup-mode','codex');
    assert.equal(await page.locator('#restart-pet').isDisabled(),true);
    assert.match(await page.locator('#startup-status').innerText(),/保存后/);
    await page.locator('#cancel-settings').click();
    await page.waitForSelector('#restart-pet:enabled');
    assert.equal(await page.locator('#startup-mode').inputValue(),'manual');
    assert.equal(await page.locator('#render-mode').inputValue(),'low-memory');
    assert.equal(await page.locator('#display-mode').inputValue(),mode);
    await choose('render-mode','normal');
    await page.locator('#save-settings').click();
    await page.waitForFunction(() => document.querySelector('#dirty-hint').dataset.dirty === 'false');
    assert.equal(await page.locator('#restart-pet').isVisible(),false);
    // The imported folder isn't discoverable before Save. The explicit
    // automatic option must still override a pinned profile in the draft.
    for (const automatic of [false, true]) {
      await settings('data');
      await page.locator('#import-settings').click();
      await page.waitForFunction(home => document.getElementById('selected-home').value === home
        && document.getElementById('dirty-hint').dataset.dirty === 'true', importedHome);
      await settings('appearance');
      if (automatic) {
        await page.locator('[data-select="selected-home"]').click();
        await page.locator('#selected-home-option-0').click();
      }
      await page.locator('#save-settings').click();
      await page.waitForFunction(() => document.getElementById('dirty-hint').dataset.dirty === 'false');
      assert.equal(await page.evaluate(() => window.sample.settings.selectedHome), automatic ? '' : importedHome);
    }
    const checks = () => page.evaluate(() => window.calls.filter(key => key === 'update-check').length);
    const before = await checks();
    await requestUpdate('check',{status:'current', current, release:null, error:''});
    await page.waitForSelector('#changelog:not([hidden])');
    await page.waitForFunction(() => document.getElementById('check-upstream').textContent === '已是最新版本');
    assert.equal(await checks(),before+1);
    const publishVersion = state => page.evaluate(update => window.deliver('version',update), state);
    const checkButton = page.locator('#check-upstream');
    await publishVersion({status:'checking', current, release:null, error:''});
    assert.equal(await checkButton.textContent(),'正在检查…');
    await publishVersion(available);
    assert.equal(await checkButton.textContent(),'检查上游版本');
    assert.equal(await page.locator('#app-update-button').isVisible(),true);
    assert.equal(await page.locator('#app-update-dialog').isVisible(),false);
    await publishVersion({...available, error:'模拟网络错误'});
    assert.equal(await checkButton.textContent(),'重新检查');
    assert.equal(await checks(),before+1);
    await requestUpdate('check',available);
    await page.waitForSelector('#app-update-dialog[open]');
    assert.equal(await page.locator('#update-next').innerText(),'v2.0.0');
    assert.equal(await checks(),before+2);
    await page.locator('#update-close').click();
    await page.evaluate(() => window.deliver('backend-error','隔离测试断开'));
    assert.match(await page.locator('#dashboard-offline').innerText(),/隔离测试断开/);
    assert.deepEqual(errors,[]);
  } catch(error) {
    console.error(errors,await page.locator('#toast').textContent(),await page.evaluate(() => window.calls));
    throw error;
  } finally {
    await page.close();
  }
  console.log('管理窗口检查通过，账户额度、账本、换装、浅色与深色背景像素、重置公告、版本、设置与本地音效资源正常。');
}
(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')());
  try { await run(browser); } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode=1; });
