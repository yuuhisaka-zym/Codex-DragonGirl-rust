// Optional Playwright test, no Electron, web connection or real account data.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');
const root = path.resolve(__dirname,'..');
const web = path.join(root,'web');
const config = JSON.parse(fs.readFileSync(path.join(root,'tauri.conf.json'),'utf8'));
const defaults = require('../src/default-settings.json');
const current = config.version;
const origin = 'http://tauri.localhost';
const importedHome = '/example/imported-profile';
const available = {status:'available', current, error:'',
  release:{version:'2.0.0',notes:'- 离线测试',published:'2026-01-01T00:00:00Z'}};

// Only the IPC boundary is mocked. Load the real dashboard, styles, audio and
// portrait assets from web/ and observe the values the form actually submits.
function installFixture({settings, importedHome, current, available}) {
  const listeners = new Map();
  const saved = sessionStorage.getItem('fixture-settings');
  if (saved) settings = JSON.parse(saved);
  const usage = {total:150, input:100, output:50, cached:10, reasoning:0, requests:1,
    coverage:1, pricedTokens:150, cost:0.001, daily:{}, models:{}, threads:[], unpriced:[]};
  const sample = window.sample = {
    settings, appVersion:current, systemZone:'UTC', nativeDesktop:true, startupSupported:true,
    appearance:{scale:1}, today:{...usage, homes:{demo:150}}, summary:usage,
    instances:[{id:'demo', name:'示例', home:'/example/demo', origin:'manual',
      quota:{capturedAt:Date.now(), buckets:[{plan:'plus', windows:[{minutes:300, remaining:73}]}]}}],
  };
  window.calls = [];
  window.installRequests = [];
  window.gearRequests = [];
  window.menuPending = 'cached';
  window.cachedUpdate = available;
  window.deliver = (channel,payload) => listeners.get(channel)?.({payload:structuredClone(payload)});
  window.__TAURI__ = {
    event:{listen:async(name,cb) => {
      listeners.set(name,cb);
      return () => listeners.delete(name);
    }},
    core:{invoke:async(channel,args = {}) => {
      const {method,params} = args;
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
        case 'rust_update_progress': return JSON.parse(sessionStorage.getItem('fixture-update')) || {phase:'idle'};
        case 'install_rust_update':
          window.installRequests.push(args);
          if (window.installError) throw window.installError;
          return;
        case 'take-menu-update': {
          const pending = window.menuPending;
          window.menuPending = null;
          return pending;
        }
        case 'dragon-equipment': {
          window.gearRequests.push(value);
          if (window.delayNextGear) {
            window.delayNextGear = false;
            await new Promise(resolve => { window.resumeGear = resolve; });
          }
          const field = {hair:'dragonHairstyleId', clothes:'dragonOutfitId',
            cos:'dragonCosId', horns:'dragonHornsVisible'}[value.slotId];
          if (!field) break;
          if (value.unlockDoulong === true) sample.settings.dragonDoulongUnlocked = true;
          sample.settings[field] = value.slotId === 'horns' ? value.itemId === 'show' : value.itemId;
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
  await page.addInitScript(installFixture, {settings:defaults, importedHome, current, available});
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
    assert.equal(await page.locator('#update-status').innerText(),'模拟网络错误');
    await page.locator('#update-close').click();
    assert.equal(await page.locator('#changelog').isVisible(),false);
    assert.deepEqual(await remoteCalls(),[]);
    assert.equal(await page.locator('#app-version').innerText(),'Rust v' + current);
    assert.match(await page.locator('#accounts').innerText(), /73%/);
    await tab('usage');
    await page.waitForSelector('#export-json:enabled',{state:'attached'});
    assert.match(await page.locator('#usage-metrics').innerText(),/150/);
    await tab('dragon-config');
    await page.waitForSelector('#dragon-config-portrait[data-hairstyle="loose"]');
    await page.locator('[data-slot="hair"]').click();
    assert.deepEqual(await page.locator('button.dragon-gear-option').evaluateAll(tiles =>
      tiles.map(tile => tile.dataset.item)), ['loose','ponytail','twin-tails','double-buns']);
    await page.locator('button.dragon-gear-option').nth(1).click();
    await page.waitForSelector('#dragon-config-portrait[data-hairstyle="ponytail"]');
    assert.equal(await page.locator('#dragon-config-portrait').getAttribute('data-outfit'),'white');
    await page.locator('[data-slot="clothes"]').click();
    const outfits = page.locator('button.dragon-gear-option');
    assert.deepEqual(await outfits.allTextContents(),['GPT白衣','星月礼服','南瓜小魔女','绯月小伯爵','薄荷小幽灵']);
    await outfits.nth(2).click();
    await page.waitForSelector('#dragon-config-portrait[data-outfit="pumpkin-witch"]');
    await outfits.nth(1).click();
    await page.waitForSelector('#dragon-config-portrait[data-hairstyle="ponytail"][data-outfit="moonlit-gala"]');
    await checkWardrobeColors(page);
    assert.deepEqual(await page.locator('#dragon-equipment-left .dragon-slot').allTextContents(),
      ['龙角','角色','瞳孔']);
    const slot = id => page.locator('.dragon-slot[data-slot="'+id+'"]').click();
    const item = id => page.locator('.dragon-gear-option[data-item="'+id+'"]');
    const preview = (cos, horns) => page.waitForSelector('#dragon-config-portrait[data-cos="'+cos+'"][data-horns="'+horns+'"]');
    const topPixels = () => page.locator('#dragon-config-portrait').evaluate(canvas => {
      const pixels = canvas.getContext('2d').getImageData(0,0,canvas.width,480).data;
      let count = 0;
      for (let i=3;i<pixels.length;i+=4) if (pixels[i] > 128) count++;
      return count;
    });
    await slot('cos');
    const roles = ['none','gemini','claude','whale','zimi','qwen','glm','grok','minimax'];
    const roleIds = () => outfits.evaluateAll(tiles => tiles.map(tile => tile.dataset.item));
    const unlockRequests = () => page.evaluate(() => window.gearRequests.filter(request => request.unlockDoulong));
    assert.equal(defaults.dragonDoulongUnlocked,false);
    assert.deepEqual(await roleIds(),roles);
    assert.equal(await item('none').innerText(),'原装');
    assert.equal(await item('zimi').innerText(),'KIMI');
    assert.equal(await item('grok').innerText(),'Grok');
    // Trying every costume in the wrong order must leave the secret role hidden.
    const clothes = page.locator('[data-slot="clothes"]');
    for (const role of ['claude','gemini',...roles.slice(3)]) {
      await item(role).click();
      await preview(role,'show');
      assert.equal(await clothes.isDisabled(),true);
      assert.equal(await clothes.textContent(),'固定服饰');
      await clothes.evaluate(button => button.click());
      assert.equal(await item(role).getAttribute('aria-pressed'),'true');
    }
    assert.deepEqual(await roleIds(),roles);
    // Both selecting the original and leaving the role picker break the sequence.
    for (const interrupt of ['none','horns']) {
      await item('gemini').click();
      await item('claude').click();
      if (interrupt === 'none') await item('none').click();
      else {
        await slot('horns');
        await slot('cos');
      }
      for (const role of roles.slice(3)) await item(role).click();
      await preview('minimax','show');
      assert.deepEqual(await roleIds(),roles);
    }
    // Start with Gemini already selected and keep the first save in flight
    // while the user clicks the other cards, including the final MiniMax.
    await item('gemini').click();
    await preview('gemini','show');
    await slot('horns');
    await slot('cos');
    assert.equal(await item('gemini').getAttribute('aria-pressed'),'true');
    await page.evaluate(() => { window.delayNextGear = true; });
    await item('gemini').click();
    await item('claude').click();
    await page.waitForFunction(() => !!window.resumeGear);
    for (const role of roles.slice(3,-1)) await item(role).click();
    assert.deepEqual(await unlockRequests(),[]);
    assert.deepEqual(await roleIds(),roles);
    await item('minimax').click();
    await page.evaluate(() => window.resumeGear());
    await preview('minimax','show');
    assert.deepEqual(await unlockRequests(),[
      {characterId:'dragon',slotId:'cos',itemId:'minimax',unlockDoulong:true},
    ]);
    assert.equal(await page.locator('#toast').textContent(),'隐藏角色「豆龙」已解锁！');
    assert.deepEqual(await roleIds(),[...roles,'doulong']);
    assert.equal(await item('doulong').innerText(),'豆龙');
    assert.ok(await item('doulong').evaluate(tile => {
      const box = tile.getBoundingClientRect(), row = tile.parentElement.getBoundingClientRect();
      return box.left >= row.left - 1 && box.right <= row.right + 1;
    }), '新解锁的角色应完整显示在角色栏中');
    assert.equal(await item('minimax').getAttribute('aria-pressed'),'true');
    await item('minimax').press('Home');
    await item('none').press('ArrowRight');
    await page.keyboard.press('Enter');
    await preview('gemini','show');
    const withHorns = await topPixels();
    await slot('horns');
    await item('hide').click();
    await preview('gemini','hide');
    assert.ok(await topPixels() < withHorns, '隐藏龙角后，预览顶部的非透明像素应减少');
    await slot('hair');
    assert.equal(await page.locator('.dragon-restore').innerText(),'切回原装');
    await page.locator('.dragon-restore').click();
    await preview('none','show');
    const horns = page.locator('[data-slot="horns"]');
    assert.equal(await horns.isDisabled(),true);
    await horns.evaluate(button => button.click());
    assert.equal(await item('hide').count(),0);
    assert.equal(await page.locator('[data-slot="clothes"]').isEnabled(),true);
    assert.equal(await item('ponytail').getAttribute('aria-pressed'),'true');
    assert.equal(await page.locator('#dragon-config-portrait').getAttribute('data-outfit'),'moonlit-gala');
    await slot('cos');
    await item('glm').click();
    await preview('glm','hide');
    assert.equal(await horns.isEnabled(),true);
    await slot('horns');
    await item('show').click();
    await preview('glm','show');
    await tab('reset-tracker');
    await page.waitForSelector('#reset-tracker:not([hidden])');
    await tab('changelog');
    await page.waitForSelector('#release-timeline li');
    assert.equal(await page.locator('.release-current .release-version').textContent(),'v' + current);
    assert.deepEqual(await page.locator('#release-timeline .release-version').allTextContents(),
      ['v1.0.4','v1.0.3','v1.0.2','v1.0.1','v1.0.0']);
    // A failed cached check keeps its retry label when reopening the tab.
    assert.equal(await page.locator('#check-rust-release').textContent(),'重新检查');
    await page.locator('#check-rust-release').click();
    await page.waitForSelector('#check-rust-release:enabled');
    assert.equal(await page.locator('#check-rust-release').textContent(),'重新检查');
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
    // A new release must never silently discard an unsaved draft.
    await requestUpdate('cached',available);
    await page.waitForSelector('#app-update-dialog[open]');
    assert.equal(await page.locator('#update-primary').isDisabled(),true);
    assert.match(await page.locator('#update-status').innerText(),/先保存/);
    await page.locator('#update-later').click();
    assert.equal(await composer.isChecked(),true);
    assert.deepEqual(await page.evaluate(() => window.installRequests),[]);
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
    assert.equal(submitted.settings.dragonCosId,'glm');
    assert.equal(submitted.settings.dragonDoulongUnlocked,true);
    assert.equal(submitted.settings.dragonHornsVisible,true);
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
    await page.waitForFunction(() => document.getElementById('check-rust-release').textContent === '已是最新版本');
    assert.equal(await checks(),before+1);
    const publishVersion = state => page.evaluate(update => window.deliver('version',update), state);
    const checkButton = page.locator('#check-rust-release');
    await publishVersion({status:'checking', current, release:null, error:''});
    assert.equal(await checkButton.textContent(),'正在检查…');
    await publishVersion(available);
    assert.equal(await checkButton.textContent(),'检查 Rust 版更新');
    assert.equal(await page.locator('#app-update-button').isVisible(),true);
    assert.equal(await page.locator('#app-update-dialog').isVisible(),false);
    await publishVersion({...available, error:'模拟网络错误'});
    assert.equal(await checkButton.textContent(),'重新检查');
    assert.equal(await checks(),before+1);
    await requestUpdate('check',available);
    await page.waitForSelector('#app-update-dialog[open]');
    assert.equal(await page.locator('#update-next').innerText(),'v2.0.0');
    assert.equal(await page.locator('#update-current').innerText(),'当前 v' + current);
    assert.match(await page.locator('#update-heading').innerText(),/Rust/);
    assert.match(await page.locator('#update-message').innerText(),/Rust.*正式版/);
    assert.equal(await checks(),before+2);
    const install = page.locator('#update-primary'), progress = page.locator('#update-progress');
    assert.equal(await install.innerText(),'一键更新');
    assert.match(await page.locator('#update-message').innerText(),/下载.*校验.*退出.*安装.*重启.*个人设置/);
    assert.equal(await page.locator('#update-release').isEnabled(),true);
    await page.evaluate(() => { window.installError = '便携版请手动安装'; });
    await install.click();
    assert.match(await page.locator('#update-status').innerText(),/便携版/);
    await page.evaluate(() => { window.installError = ''; });
    await install.evaluate(button => { button.click(); button.click(); });
    assert.equal(await install.isDisabled(),true);
    assert.deepEqual(await page.evaluate(() => window.installRequests),[{version:'2.0.0'},{version:'2.0.0'}]);
    const emitProgress = details => page.evaluate(data =>
      window.deliver('rust-update-progress',{version:'2.0.0',message:'',...data}),details);
    const halfway = {version:'2.0.0',phase:'downloading',received:1048576,total:2097152};
    await emitProgress(halfway);
    assert.equal(await progress.isVisible(),true);
    assert.match(await page.locator('#update-status').innerText(),/50%.*1.0.*2.0 MiB/);
    await page.keyboard.press('Escape');
    await publishVersion({...available,release:{...available.release,version:'2.1.0'}});
    assert.equal(await page.locator('#update-next').innerText(),'v2.0.0');
    assert.equal(await page.locator('#update-later').isDisabled(),true);
    await publishVersion(available);
    await emitProgress({phase:'verifying'});
    assert.match(await install.innerText(),/校验/);
    await emitProgress({phase:'error',message:'校验失败，挂件继续运行。'});
    assert.equal(await progress.isVisible(),false);
    assert.match(await page.locator('#update-status').innerText(),/校验失败/);
    assert.equal(await install.innerText(),'重试更新');
    await install.click();
    assert.equal(await page.evaluate(() => window.installRequests.length),3);
    // Reopen the dashboard with only the settings that the mock backend saved.
    await page.evaluate(() => sessionStorage.setItem('fixture-settings',JSON.stringify(window.sample.settings)));
    await page.evaluate(state => sessionStorage.setItem('fixture-update',JSON.stringify(state)),halfway);
    await page.reload();
    await page.waitForSelector('#update-progress:visible');
    assert.equal(await install.isDisabled(),true);
    assert.deepEqual(await page.evaluate(() => window.installRequests),[]);
    await emitProgress({phase:'installing'});
    assert.match(await install.innerText(),/重启/);
    await emitProgress({phase:'error',message:'启动安装程序失败。'});
    await page.locator('#update-close').click();
    await tab('dragon-config');
    await preview('glm','show');
    await slot('cos');
    assert.deepEqual(await roleIds(),[...roles,'doulong']);
    await item('doulong').click();
    await preview('doulong','show');
    assert.equal(await item('doulong').getAttribute('aria-pressed'),'true');
    assert.equal(await clothes.isDisabled(),true);
    assert.equal(await clothes.textContent(),'固定服饰');
    const doulongWithHorns = await topPixels();
    await slot('horns');
    await item('hide').click();
    await preview('doulong','hide');
    assert.ok(await topPixels() < doulongWithHorns, '隐藏豆龙龙角后，预览顶部的非透明像素应减少');
    await item('show').click();
    await preview('doulong','show');
    assert.equal(await topPixels(),doulongWithHorns);
    assert.deepEqual(await unlockRequests(),[]);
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
