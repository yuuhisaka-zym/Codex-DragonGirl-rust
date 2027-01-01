// Playwright exercises the original Canvas modules with mock Tauri events.
const assert = require('node:assert/strict');
const path = require('node:path');
const { chromium } = require('playwright');

// A hidden WebView is kept warm for the next click. Leave this test page
// foregrounded so browser background throttling cannot hide a missed cancel.
async function checkBubbleIdle(page, prayer, usage, speech) {
  await page.emulateMedia({reducedMotion:'no-preference'});
  await page.waitForFunction(() => document.querySelector('.prayer-letter'),null,{timeout:3000});
  const idle = () => page.evaluate(() => {
    const message = document.querySelector('#message');
    return [document.body.dataset.ready, getComputedStyle(document.querySelector('#bubble')).visibility,
      document.body.hasAttribute('data-typing'), message.hasAttribute('data-pending'),
      message.childNodes.length, document.getAnimations().length];
  });
  const expected = ['false','hidden',false,false,0,0];
  await page.evaluate(() => deliver('bubble',null));
  assert.deepEqual(await idle(),expected);
  const next = {...usage,showId:prayer.showId+1,revision:prayer.revision+1};
  const transition = await page.evaluate(({next,speech}) => {
    deliver('bubble',next);
    deliver('bubble',{...speech,showId:next.showId,revision:next.revision+1});
    const started = document.querySelector('#bubble-content').getAnimations().length > 0;
    deliver('bubble',null);
    return started;
  },{next,speech});
  assert.equal(transition,true);
  // Wait past both the next typing beat and the cancelled 85 ms fade.
  await page.waitForTimeout(180);
  assert.deepEqual(await idle(),expected);
  await page.evaluate(next => deliver('bubble',{...next,showId:next.showId+1,revision:next.revision+2}),next);
  assert.match(await page.locator('#message').textContent(),/92/);
  assert.equal(await page.locator('#bubble').isVisible(),true);
}

// 固定视线和眨眼进度，在原画坐标检查旧虹膜、鬓角和上眼睑的接缝。
async function checkDoulongBlink(page) {
  await page.evaluate(async () => {
    const { EyeTracker } = await import('./src/renderer/eyes.js');
    const art = document.querySelector('#portrait');
    const ctx = new OffscreenCanvas(art.width,art.height).getContext('2d',{willReadFrequently:true});
    for (const resolution of [.34,1]) {
      const tracker = new EyeTracker(document.createElement('div'));
      tracker.resolution = resolution;
      tracker.patches = tracker.artwork.eyes.map((eye,i) => tracker.createPatch(art,eye,i));
      function draw(x,y) {
        tracker.current = {x,y};
        tracker.paint();
        ctx.drawImage(art,0,0);
        for (const {eye,canvas} of tracker.patches) ctx.drawImage(canvas,eye.x,eye.y,eye.width,eye.height);
      }
      function check(x,y,w,h,skin) {
        const rgba = ctx.getImageData(x,y,w,h).data;
        for (let i=1;i<rgba.length;i+=4) {
          if (skin ? rgba[i] < 190 : rgba[i] > 120)
            throw new Error(`豆龙眼区残线 (${x},${y}), ${resolution}, ${tracker.blink}, ${tracker.expressionName}, G=${rgba[i]}`);
        }
      }
      for (const name of [null,'happy','sad']) {
        tracker.expressionName = name;
        tracker.expression.amount = name ? .2 : 0;
        for (const t of [0,.05,.2,.3]) {
          tracker.blink = t;
          draw(1,0);
          check(392,722,6,25,true);
          check(935,750,5,8,false);
          draw(0,1);
          check(394,647,20,9,true);
        }
      }
      // 视线仍应跟随，不能靠冻结眼球隐藏残线。
      tracker.expression.amount = 0;
      tracker.blink = .2;
      draw(-1,0);
      check(393,730,3,6,false);
    }
  });
}

async function test(browser,deviceScaleFactor) {
  const errors = [];
  const root = path.resolve(__dirname,'../web');
  const context = await browser.newContext({viewport:{width:260,height:231},deviceScaleFactor});
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    const file = path.resolve(root,'.'+url.pathname);
    if (url.origin !== 'http://tauri.localhost' || !file.startsWith(root + path.sep)) {
      errors.push(url.href);
      return route.abort();
    }
    try { await route.fulfill({path:file}); }
    catch (error) { errors.push(error.message); await route.abort(); }
  });
  await context.addInitScript(() => {
    window.events = [];
    window.subscriptions = {};
    window.deliver = (name,payload) => subscriptions[name]({ payload });
    window.fixture = {
      settings:{soundEnabled:false, bubbleSeconds:10, pinnedBubble:true, dragonFrameRate:'eco'},
      instance:{taskState:'idle',quota:{buckets:[{id:'codex', windows:[{minutes:10080,remaining:92}]}]}},
      usage:{text:'本周剩余 92%',usage:{plan:'Plus',tokens:'7.5k',quotas:[{label:'周',remaining:92,low:false}],timezone:'Asia/Shanghai'}}
    };
    window.__TAURI__ = {
      event:{listen:async (name,cb) => {subscriptions[name] = cb;}},
      core:{invoke:async (name,data) => {
        events.push({name,data});
        if(name === 'backend') return structuredClone(window.fixture);
        return null;
      }},
    };
  });
  async function windowFor(name) {
    const page = await context.newPage();
    page.on('console', message => {
      if (message.type() === 'error') {errors.push(message.text()); console.error(message.text());}
    });
    page.on('pageerror', error => {errors.push(error.message); console.error(error.message);});
    await page.goto('http://tauri.localhost/'+name);
    return page;
  }
  const pet = await windowFor('index.html');
  await pet.waitForFunction(() => events.some(e => e.name==='ready'),null,{timeout:7000});
  const workArea = (x,y,width=1920,height=1080) =>
    pet.evaluate(area => deliver('pet-work-area',area),{x,y,width,height});
  await workArea(-1660,-849);
  assert.equal(await pet.evaluate(() => window.devicePixelRatio),deviceScaleFactor);
  const mask = await pet.evaluate(() => events.find(e => e.name==='ready').data);
  assert.equal(mask.width,260);
  assert.equal(mask.height,231);
  assert.match(mask.mask,/^[01]{60060}$/);
  assert.equal(mask.mask[0],'0');
  assert.equal(mask.mask[115*260+130],'1');
  assert.equal(mask.mask[223*260+251],'1');
  assert.equal(await pet.evaluate(() => {
    const canvas = document.createElement('canvas');
    canvas.width=260;canvas.height=231;
    const ctx=canvas.getContext('2d');
    ctx.imageSmoothingQuality='high';
    ctx.drawImage(document.querySelector('#portrait'),0,0,260,231);
    const data=ctx.getImageData(0,0,260,231).data;
    const {mask} = events.find(e=>e.name==='ready').data;
    return Array.from(mask).filter((v,i) => (v==='1')!==(data[i*4+3]>24)).length;
  }),0);
  await pet.evaluate(() => deliver('pet-click',true));
  await pet.waitForFunction(() => events.some(e=>e.name==='feedback_shown'));
  const delivered = () => pet.evaluate(() => events.filter(e=>e.name==='bubble').at(-1)?.data.model);
  const click = () => pet.evaluate(() => deliver('pet-click',false));
  await click();
  const usage = await delivered();
  assert.equal(usage.kind,'usage');
  await click();
  const speech = await delivered();
  assert.equal(speech.kind,'speech');
  assert.ok(speech.text.length>1);
  await click();
  assert.equal(await delivered(),null);

  // Exercise the native bubble event through the separate WebView bridge.
  const inputPage = await windowFor('bubble.html');
  await inputPage.waitForFunction(() => events.some(e=>e.name==='bubble_ready'));
  const advanceBubble = async model => {
    await inputPage.evaluate(model => {
      deliver('bubble',model);
      deliver('bubble-input',{action:'advance',showId:model.showId,kind:model.kind});
    },model);
    await pet.waitForFunction(revision => events.filter(e => e.name==='bubble').at(-1)?.data.model?.revision !== revision,
      model.revision,{timeout:3000});
  };
  await click();
  const secondUsage = await delivered();
  assert.equal(secondUsage.kind,'usage');
  await inputPage.evaluate(model => {
    deliver('bubble', model);
    deliver('bubble-input',{action:'advance',showId:model.showId-1,kind:model.kind});
  },secondUsage);
  await advanceBubble(secondUsage);
  const nextSpeech = await delivered();
  assert.equal(nextSpeech.kind,'speech');
  assert.equal(nextSpeech.showId,secondUsage.showId);
  await advanceBubble(nextSpeech);
  assert.equal(await delivered(),null);
  // Replay the two special ellipse actions through the real BroadcastChannel.
  const commands = () => pet.evaluate(() => events.filter(e=>e.name==='backend').map(e=>e.data));
  const notice = data => pet.evaluate(data=>deliver('notice',data),data);
  const cost = last => ({type:'sub2api',relay:{enabled:true,last}});
  const completed = {event:'complete',dialogueKind:'complete',home:'account-b',turnKey:'turn-a',
    focusOnClick:true,turnUsage:{input:120,cached:30,output:40},relay:cost({status:'loading'})};
  await notice(completed);
  const waiting = await delivered();
  assert.equal(waiting.completion.relay.pending,true);
  const settled = cost({status:'estimated',amount:{value:0.25,unit:'USD',scope:'key',kind:'used'}});
  const relay = (home,turnKey) => pet.evaluate(payload=>deliver('notice-relay',payload),{home,turnKey,relay:settled});
  await relay('account-a','turn-a');
  await relay('account-b','turn-b');
  assert.equal((await delivered()).revision,waiting.revision);
  await relay('account-b','turn-a');
  const paid = await delivered();
  assert.equal(paid.showId,waiting.showId);
  assert.equal(paid.completion.metrics.length,3);
  assert.match(paid.completion.relay.rows[0].value,/0\.25/);
  await inputPage.evaluate(model=>deliver('bubble',model),paid);
  await inputPage.waitForFunction(()=>document.querySelector('.relay-metrics')?.textContent.includes('0.25'));
  assert.equal(await inputPage.locator('.completion-details dt').count(),3);
  // The rendering page may still show the preceding fee revision while
  // the main WebView has already processed the settlement.
  await inputPage.evaluate(model => {
    deliver('bubble',model);
    deliver('bubble-input',{action:'advance',showId:model.showId,kind:model.kind});
  }, waiting);
  await pet.waitForFunction(() => events.filter(e => e.name==='bubble').at(-1)?.data.model === null,
    null,{timeout:3000});
  assert.deepEqual((await commands()).at(-1),{method:'focus-completed',params:{id:'account-b'}});
  await relay('account-b','turn-a');
  assert.equal(await delivered(),null);
  await notice({...completed,focusOnClick:false});
  await advanceBubble(await delivered());
  assert.equal((await commands()).filter(v=>v.method==='focus-completed').length,1);
  await notice(completed);
  const previousNotice=await delivered();
  await notice({event:'reset',postId:'1234',text:'点击查看 Tibo 原帖'});
  const reset=await delivered();
  assert.notEqual(reset.showId,previousNotice.showId);
  await inputPage.evaluate(({current,old})=>{
    deliver('bubble',current);
    deliver('bubble-input',{action:'advance',showId:old.showId,kind:old.kind});
  },{current:reset,old:previousNotice});
  await advanceBubble(reset);
  assert.deepEqual((await commands()).at(-1),{method:'open-announcement',params:{id:'1234'}});
  await notice(completed);
  await click();
  assert.equal((await commands()).filter(v=>v.method==='focus-completed').length,1);
  await click();
  assert.equal((await delivered()).kind,'usage');
  await pet.evaluate(()=>deliver('pet-state',{...fixture,settings:{...fixture.settings,speechEnabled:false}}));
  assert.equal(await delivered(),null);
  await click();
  assert.equal(await delivered(),null);
  await pet.evaluate(()=>deliver('pet-state',fixture));
  await click();
  assert.deepEqual(await pet.evaluate(async()=>{
    deliver('pet-visible',false);
    const hidden = await window.dragonGirl.bootstrap();
    deliver('notice',{event:'complete',text:'hidden'});
    deliver('pet-visible',true);
    const shown = await window.dragonGirl.bootstrap();
    return [hidden.visible, shown.visible];
  }),[false,true]);
  assert.equal(await delivered(),null);
  await pet.evaluate(()=>{
    deliver('pet-state',{...fixture,accountKey:'one'});
    deliver('pet-click',false);
    deliver('pet-state',{...fixture,accountKey:'two'});
  });
  assert.equal(await delivered(),null);
  await pet.evaluate(()=>deliver('pet-gesture',{phase:'press',x:130,y:118}));
  const gesture = () => pet.locator('#stage').getAttribute('data-gesture');
  assert.equal(await gesture(),'pressed');
  await pet.evaluate(()=>deliver('pet-dragging',true));
  assert.equal(await gesture(),'dragging');
  await pet.evaluate(()=>{
    deliver('pet-gesture',{phase:'cancel'});
    deliver('pet-dragging',false);
  });
  assert.equal(await gesture(),'idle');
  assert.equal(await delivered(),null);
  await pet.evaluate(()=>{
    deliver('pet-gesture',{phase:'press',x:130,y:118});
    deliver('pet-gesture',{phase:'release'});
  });
  assert.equal(await gesture(),'idle');
  // The bubble tab would otherwise throttle the pet's animation frames.
  await inputPage.close();
  await pet.bringToFront();
  // A state flag can change while the pet stays visually flat. Measure the
  // rendered vertical axis even when the character is mirrored or tilted.
  const pressStats=await pet.evaluate(async()=>{
    const edge=phase=>deliver('pet-gesture',{phase,x:78,y:69});
    function height() {
      const m=new DOMMatrixReadOnly(getComputedStyle(document.querySelector('#character')).transform);
      return Math.hypot(m.c,m.d);
    }
    async function measure(ms) {
      const start=performance.now();
      const samples=[];
      do { await new Promise(requestAnimationFrame); samples.push(height()); }
      while(performance.now()-start<ms);
      return {min:Math.min(...samples),end:samples.at(-1)};
    }
    const setMotion=motion=>deliver('pet-state',{...fixture,appearance:{scale:0.6},settings:{...fixture.settings,motion}});
    setMotion(false);
    edge('press');edge('release');
    const disabled=await measure(120);
    setMotion(true);
    edge('press');edge('release');
    const quick=await measure(700);
    edge('press');
    const held=await measure(900);
    edge('release');
    const released=await measure(700);
    deliver('pet-state',fixture);
    return {disabled,quick,held,released};
  });
  assert.ok(pressStats.disabled.min>0.999);
  assert.ok(pressStats.quick.min<0.97 && Math.abs(pressStats.quick.end-1)<0.002);
  assert.ok(Math.abs(pressStats.held.end-0.91)<0.002);
  assert.ok(Math.abs(pressStats.released.end-1)<0.002);
  await pet.evaluate(() => {
    deliver('pet-cursor',{x:20,y:20});
    deliver('pet-state',{...fixture,settings:{...fixture.settings,dragonHairstyleId:'double-buns',
      dragonOutfitId:'crimson-count',dragonEyeId:'custom',dragonEyeColor:'#46c984'}});
  });
  await pet.waitForFunction(() => document.querySelector('#portrait').dataset.outfit==='crimson-count'
    && events.filter(e=>e.name==='ready').length>=2);
  assert.equal(await pet.locator('#portrait').getAttribute('data-tone'),'#46c984');
  if (deviceScaleFactor === 1) {
    // Change whole characters with a custom eye colour already set. Check both
    // the real desktop hit mask and the pixels used in the configuration view.
    const equip = (id, horns, unlocked = false) => pet.evaluate(({id,horns,unlocked}) => {
      deliver('pet-state',{...fixture,settings:{...fixture.settings,dragonHairstyleId:'double-buns',
        dragonOutfitId:'crimson-count',dragonEyeId:'custom',dragonEyeColor:'#46c984',
        dragonCosId:id,dragonHornsVisible:horns,dragonDoulongUnlocked:unlocked}});
    },{id,horns,unlocked});
    const expected = (id,horns) => pet.waitForSelector('#portrait[data-cos="'+id+'"][data-horns="'+horns+'"]');
    const roles = ['gemini','claude','whale','zimi','qwen','glm','grok','minimax','doulong'];
    for (const id of roles) {
      if (id === 'doulong') {
        await equip(id,false);
        await expected('none','show');
      }
      const counts = [];
      for (const horns of [true,false]) {
        await equip(id,horns,id === 'doulong');
        await expected(id,horns?'show':'hide');
        counts.push(await pet.evaluate(async ({id,horns}) => {
          const pet = document.querySelector('#portrait');
          if (!pet.whiteBlink || !pet.whiteBlinkClean || pet.dataset.tone !== 'original')
            throw new Error(id+' eye layers');
          const {loadDragonPortrait} = await import('./dashboard/renderer/dragon-portrait.js');
          const preview = await loadDragonPortrait(pet.dataset.asset,undefined,
            {preview:true,dragonCosId:id,dragonHornsVisible:horns});
          const pixels = canvas => new Uint32Array(canvas.getContext('2d')
            .getImageData(0,0,canvas.width,canvas.height).data.buffer);
          const reference = pixels(preview);
          if (pixels(pet).some((pixel,i) => reference[i] !== pixel)) throw new Error(id+' preview mismatch');
          const {mask} = events.filter(e=>e.name==='ready').at(-1).data;
          return mask.split('1').length-1;
        },{id,horns}));
      }
      assert.ok(counts[0] > counts[1],id+' horns must change the hit mask');
    }
    await checkDoulongBlink(pet);
    await pet.evaluate(() => deliver('expression',{name:'prayer',source:'preview'}));
    await pet.waitForFunction(() => !document.querySelector('#prayer-portrait').hidden);
    assert.ok(await pet.locator('#prayer-hands').isHidden(),'豆龙捧碗时不应叠加第二双手');
    await pet.waitForFunction(() => document.querySelector('#character').dataset.expression!=='prayer');
    await equip('none',false,true);
    await expected('none','show');
    assert.equal(await pet.locator('#portrait').getAttribute('data-tone'),'#46c984');
    console.log(roles.length + ' 套角色的龙角显隐、命中区域、眼睑、预览与桌面一致性及切回原装通过');
  }
  await pet.evaluate(() => deliver('expression','heart'));
  await pet.waitForFunction(() => !document.querySelector('#dragon-expression').hidden);
  // Inspect the rendered layers once the hands are up, not the initially
  // transparent frame shared by both kinds of prayer.
  const checkPrayerLight = async coding => {
    await pet.waitForFunction(() => {
      const el = document.querySelector('#character');
      return el.dataset.expression === 'prayer' && getComputedStyle(el.querySelector('.prayer-energy')).opacity === '1';
    },null,{timeout:3000});
    const layers = await pet.evaluate(() => {
      const palm = document.querySelector('.prayer-glow');
      const streams = document.querySelector('.prayer-streams');
      return {
        hands: !document.querySelector('#prayer-hands').hidden,
        palm: palm.getBoundingClientRect().width > 0,
        gathering: palm.getAnimations().some(a => a.animationName === 'prayer-gather'),
        particles: streams.getAnimations({subtree:true}).filter(a => a.animationName === 'prayer-inward').length,
      };
    });
    assert.deepEqual(layers, {hands:true, palm:coding, gathering:coding, particles:coding ? 8 : 0});
  };
  await pet.evaluate(() => deliver('task-runtime',{active:true,poseSeq:1,prayer:false,taskTime:'进行中 · 5 秒'}));
  await checkPrayerLight(false);
  assert.equal(await delivered(),null);
  await pet.waitForFunction(() => document.querySelector('#character').dataset.expression!=='prayer');
  // Interleave full snapshots, timer ticks and temporary suppression after the short pose.
  assert.equal(await pet.evaluate(() => {
    const tick = {active:true,poseSeq:1,prayer:false,taskTime:'进行中 · 6 秒'};
    for (const quiet of [false,true,false,false]) {
      deliver('pet-state',{...fixture,...tick,quiet});
      deliver('task-runtime',tick);
    }
    return document.querySelector('#character').dataset.expression;
  }) === 'prayer',false);
  await click();
  assert.equal((await delivered()).kind,'task-time');
  await pet.evaluate(() => deliver('task-runtime',{active:true,poseSeq:1,prayer:false,taskTime:'进行中 · 7 秒'}));
  assert.equal((await delivered()).text,'进行中 · 7 秒');
  await pet.evaluate(() => deliver('task-runtime',{active:true,poseSeq:2,prayer:true,taskTime:'进行中 · 1 分钟'}));
  await checkPrayerLight(true);
  const prayer=await delivered();
  assert.equal(prayer.kind,'prayer');
  await pet.evaluate(() => deliver('pet-state',{...fixture,active:true,poseSeq:2,prayer:true,appearance:{scale:0.5}}));
  const smallPrayer = await delivered();
  assert.equal(smallPrayer.scale,0.8);
  assert.equal(smallPrayer.showId,prayer.showId);
  assert.equal(smallPrayer.typingId,prayer.typingId);
  const meal = () => pet.evaluate(() => deliver('meal',{key:'lunch',expression:'omurice',text:'干饭时间到！'}));
  await meal();
  assert.equal((await delivered()).kind,'prayer');
  assert.equal((await commands()).some(v=>v.method==='meal-shown'),false);
  await click();
  await meal();
  const lunch = await delivered();
  assert.equal(lunch.kind,'meal');
  assert.deepEqual((await commands()).at(-1),{method:'meal-shown',params:{key:'lunch'}});
  await meal();
  assert.equal((await delivered()).revision,lunch.revision);
  await click();
  // Dismissing an automatic prayer is final for that task, even across parallel work.
  await pet.evaluate(() => {
    const prayer = {active:true,poseSeq:2,prayer:true,taskTime:'进行中 · 2 分钟'};
    deliver('pet-state',{...fixture,...prayer});
    deliver('task-runtime',{...prayer,poseSeq:3,prayer:false});
    deliver('task-runtime',prayer);
    deliver('pet-state',{...fixture,...prayer});
  });
  assert.equal(await delivered(),null);
  await pet.evaluate(() => deliver('task-runtime',{active:true,poseSeq:4,prayer:true}));
  assert.equal((await delivered()).kind,'prayer');
  await pet.evaluate(() => deliver('task-runtime',{active:false,prayer:false,taskTime:null}));
  assert.equal(await delivered(),null);
  await pet.waitForFunction(() => document.querySelector('#character').dataset.expression!=='prayer');
  await pet.evaluate(() => deliver('pet-state',fixture));
  // Disabled expressions, quiet hours, account switches and out-of-order
  // runtime messages must not turn an old pose into a new prayer.
  const suppressed = await pet.evaluate(() => {
    const model = { ...fixture, accountKey:'one', active:true, taskTime:'账号一', poseSeq:5, prayer:false };
    const pose = () => document.querySelector('#character').dataset.expression === 'prayer';
    deliver('pet-state',{...model,quiet:true});
    deliver('pet-state',{...model,quiet:false});
    const afterQuiet = pose();
    const prayer = {...model,poseSeq:6,prayer:true};
    deliver('pet-state',{...prayer,settings:{...fixture.settings,expressionsEnabled:false}});
    deliver('pet-state',prayer);
    const afterDisabled = pose();
    const next = {...model,accountKey:'two',poseSeq:7,taskTime:'账号二'};
    deliver('pet-state',next);
    deliver('task-runtime',next);
    const afterSwitch = pose();
    deliver('task-runtime',{...prayer,poseSeq:8});
    return [afterQuiet,afterDisabled,afterSwitch,pose()];
  });
  assert.deepEqual(suppressed,[false,false,false,false]);
  assert.equal(await delivered(),null);
  await click();
  assert.equal((await delivered()).text,'账号二');
  await pet.evaluate(() => deliver('task-runtime',{active:true,accountKey:'two',poseSeq:8,prayer:true}));
  assert.equal((await delivered()).kind,'prayer');
  await pet.evaluate(() => deliver('pet-state',fixture));
  assert.equal(await delivered(),null);
  // A stop shares the completion sound but must interrupt an active completion glow.
  // Read the computed animation in the same tick, before either cue can expire.
  const showCue = payload => pet.evaluate(payload => {
    deliver('notice',payload);
    const animations = document.querySelector('#character').getAnimations();
    return [document.querySelector('#stage').dataset.cue,animations.some(a=>a.animationName==='complete-glow')];
  },payload);
  const finished = {event:'complete',dialogueKind:'complete',expression:'happy',
    turnUsage:{input:128734012,output:984567,cached:128734012}};
  assert.deepEqual(await showCue(finished),['complete',true]);
  assert.deepEqual(await showCue({event:'complete',dialogueKind:'cancelled',expression:'white-eyes'}),['cancelled',false]);
  await pet.waitForFunction(() => !document.querySelector('#dragon-expression').hidden,null,{timeout:3000});
  const stopped = await delivered();
  assert.equal(stopped.kind,'notice');
  assert.ok(stopped.text && !stopped.completion);
  assert.deepEqual(await showCue(finished),['complete',true]);
  await pet.waitForFunction(() => document.querySelector('#dragon-expression').hidden,null,{timeout:3000});
  const completion=await delivered();
  const compactValues = ['128.7M','984.6K','100%'];
  assert.deepEqual(completion.completion.metrics.map(metric=>metric.value),compactValues);
  await pet.evaluate(() => deliver('meal',{expression:'omurice',text:'干饭时间到！'}));
  assert.equal((await delivered()).text,'干饭时间到！');
  await pet.waitForFunction(() => !document.querySelector('#dragon-expression').hidden);
  const scaledModels = [], corners = [];
  for(const scale of [0.5,0.6,0.75,0.85,1,1.25,1.5,1]) {
    await pet.evaluate(s => deliver('pet-state',{...fixture,appearance:{scale:s}}),scale);
    await pet.waitForFunction(s => events.filter(e=>e.name==='ready').at(-1).data.width===260*s &&
      document.querySelector('#portrait').dataset.outfit==='white',scale);
    const model = await delivered();
    const bubbleScale = scale < 1 ? 0.6 + 0.4*scale : scale;
    assert.equal(model.scale,bubbleScale);
    assert.equal(model.maxWidth,Math.round(242*bubbleScale));
    assert.equal(model.maxHeight,Math.round(204*bubbleScale));
    assert.equal(await pet.locator('#character').evaluate(el => el.offsetWidth),260*scale);
    scaledModels.push(model);
    if (scale === 0.6) {
      // At the screenshot's size, the original window is 203×171 logical pixels.
      for (const [x,horizontal,dx] of [[0,'right',137],[-1764,'left',-184]]) {
        for (const [y,side,dy] of [[0,'below',99],[-941,'above',-131]]) {
          await workArea(x,y);
          const moved = await delivered();
          assert.deepEqual(moved.bounds,{x:dx,y:dy,width:203,height:171});
          assert.equal(moved.horizontal,horizontal);
          assert.equal(moved.side,side);
          assert.ok(Math.abs(moved.tailX - (horizontal==='right' ? 55.28 : 147.72)) < 0.01);
          assert.equal(moved.showId,model.showId);
          assert.equal(moved.revision,model.revision);
          corners.push(moved);
        }
      }
    }
    await workArea(260*scale-1920,Math.round(260*scale*1182/1330)-1080);
  }
  const bubble = await windowFor('bubble.html');
  await bubble.setViewportSize({width:242,height:204});
  await bubble.waitForFunction(() => events.some(e=>e.name==='bubble_ready'));
  for (const data of [usage,speech,prayer,stopped,completion]) {
    await bubble.evaluate(model=>deliver('bubble',model),data);
    await bubble.waitForFunction(k=>document.body.dataset.ready==='true' && document.body.dataset.kind===k,data.kind);
    if (data===usage) assert.ok((await bubble.locator('#message').textContent()).includes('92'));
    if (data===speech) await bubble.waitForFunction(() => document.querySelector('#message').textContent.length>1);
    if (data===prayer) await bubble.waitForFunction(() => document.querySelector('#message').textContent.length>0);
    if (data===stopped) assert.equal(await bubble.locator('#message').textContent(),stopped.text.replace(/[。！？.!?]$/,''));
  }
  assert.deepEqual(await bubble.locator('.completion-value').allTextContents(),compactValues);
  // A range exposes individual text lines even if the grid item itself stays the same size.
  const wrapped = await bubble.locator('.completion-label,.completion-value').evaluateAll(nodes=>nodes.filter(node=>{
    const range = document.createRange();
    range.selectNodeContents(node);
    const lines = [...range.getClientRects()].filter(r=>r.width);
    return !lines.length || Math.max(...lines.map(r=>r.top)) >= Math.min(...lines.map(r=>r.bottom));
  }).map(node=>node.textContent));
  assert.deepEqual(wrapped,[]);
  const {bubbleOutline, BUBBLE_SIZE} = await import('../web/src/shared/geometry.js');
  for (const model of [scaledModels[0],...corners,...scaledModels.slice(1)]) {
    const {width,height} = model.bounds;
    await bubble.setViewportSize({width,height});
    await bubble.evaluate(model=>deliver('bubble',model),model);
    const frame = await bubble.locator('#canvas').boundingBox();
    const tail = await bubble.locator('#tail').boundingBox();
    assert.ok(Math.abs(frame.width - 242 * model.scale) < 0.1);
    assert.ok(Math.abs(frame.x)<0.1 && Math.abs(frame.y)<0.1);
    assert.ok(Math.abs(frame.width-width)<=0.51 && Math.abs(frame.height-height)<=0.51);
    const shape = bubbleOutline(BUBBLE_SIZE,model.tailX/model.scale);
    const left = shape.anchorX - (model.horizontal==='right' ? 36 : 8);
    const top = model.side==='below' ? 204-shape.tailTop-22 : shape.tailTop;
    assert.ok(Math.abs(tail.x-left*model.scale)<0.1 && Math.abs(tail.y-top*model.scale)<0.1);
    assert.equal(await bubble.locator('#canvas').getAttribute('data-horizontal'),model.horizontal);
    assert.equal(await bubble.locator('#canvas').getAttribute('data-side'),model.side);
  }
  await pet.evaluate(() => {
    deliver('pet-dragging',true);
    deliver('pet-dragging',false);
    deliver('expression',{name:'prayer',source:'preview'});
  });
  assert.equal(await delivered(),null);
  await checkPrayerLight(false);
  await pet.evaluate(() => deliver('expression','prayer'));
  await checkPrayerLight(true);
  const preview = await delivered();
  await pet.evaluate(() => deliver('task-runtime',{active:false,poseSeq:0,prayer:false}));
  assert.equal((await delivered()).typingId,preview.typingId);
  await bubble.evaluate(model => {
    deliver('bubble',model);
    window.dragonGirl.prayerTyped(model.typingId);
  },preview);
  const waveCall = () => pet.evaluate(() => events.filter(e=>e.name==='prayer_wave').at(-1)?.data);
  await pet.waitForFunction(() => events.some(e=>e.name==='prayer_wave'));
  const id = preview.typingId;
  assert.deepEqual(await waveCall(),{id,cancel:false});
  assert.equal((await delivered()).typingId,id); // hands stay together until the overlay is ready
  await pet.evaluate(id => deliver('prayer-wave-state',{id,started:true}),id);
  assert.equal(await delivered(),null);
  await click();
  assert.deepEqual(await waveCall(),{id,cancel:true});
  await pet.evaluate(id => deliver('prayer-wave-state',{id,started:false}),id);
  assert.equal((await delivered()).kind,'usage'); // late completion cannot hide new speech
  await pet.evaluate(() => deliver('pet-dragging',true));
  assert.equal(await delivered(),null);
  await pet.evaluate(() => {
    deliver('pet-dragging',false);
    deliver('pet-state',{...fixture,settings:{...fixture.settings,speechEnabled:false}});
    deliver('notice',{event:'complete',text:'任务完成'});
    deliver('pet-click',false);
  });
  assert.equal(await delivered(),null);
  if (deviceScaleFactor === 1) {
    await checkBubbleIdle(bubble,preview,usage,speech);
    // Missing layers can be specific to a single outfit and hairstyle. Exercise
    // the renderer directly, serially, without playing any of the audio cues.
    const assets = await pet.evaluate(async () => {
      const {DRAGON_HAIRSTYLES, DRAGON_OUTFITS} = await import('./src/shared/dragon-gear.js');
      const desktop = await import('./src/renderer/dragon-portrait.js');
      const preview = await import('./dashboard/renderer/dragon-portrait.js');
      const gear = await import('./dashboard/shared/dragon-gear.js');
      const ids = items => items.map(item => item.id).join();
      const gala = DRAGON_OUTFITS[1];
      if (ids(gear.DRAGON_OUTFITS) !== ids(DRAGON_OUTFITS) || ids(gear.DRAGON_HAIRSTYLES) !== ids(DRAGON_HAIRSTYLES) ||
          DRAGON_OUTFITS[0].id !== 'white' || gala.id !== 'moonlit-gala' || !gala.replacesBodice || gala.replacesHairpin)
        throw new Error('Outfit or hair list mismatch');
      for (const [src,w,h] of [[gala.icon,192,192],[gala.overlay,1330,1182]]) {
        const image = new Image();
        image.src = src;
        await image.decode();
        if (image.naturalWidth !== w || image.naturalHeight !== h) throw new Error(src);
      }
      const pixels = canvas => new Uint32Array(canvas.getContext('2d')
        .getImageData(0,0,canvas.width,canvas.height).data.buffer);
      let combinations = 0;
      for (const hair of DRAGON_HAIRSTYLES) {
        for (const outfit of DRAGON_OUTFITS) {
          const asset = new URL(hair.image,location.href).href;
          const portrait = await desktop.loadDragonPortrait(asset,outfit);
          // 原装忽略角色保存的隐藏偏好，所有 20 种搭配都必须与默认渲染一致。
          const sample = await preview.loadDragonPortrait(asset,gear.dragonOutfit(outfit.id),
            {preview:true,dragonCosId:'none',dragonHornsVisible:false});
          if (!portrait.width || !portrait.height || (outfit.id==='white' && !portrait.whiteBlink) ||
              portrait.width !== sample.width || portrait.height !== sample.height)
            throw new Error(hair.id+'/'+outfit.id);
          const tone = outfit === gala ? '#9052ac' : null;
          const left = pixels(desktop.tintedDragonPortrait(portrait,tone));
          const right = pixels(preview.tintedDragonPortrait(sample,tone));
          for (let i=0; i<left.length; i++)
            if (left[i] !== right[i]) throw new Error(hair.id+'/'+outfit.id+' pixel '+i);
          combinations++;
        }
      }
      await window.__soundEngine.warm();
      return {combinations,sounds:window.__soundEngine.buffers.size};
    });
    assert.deepEqual(assets,{combinations:20,sounds:10});
    console.log('20 种发型服饰组合的桌面与管理页逐像素一致，含更新风铃的 10 个内置音效解码通过');
  }
  assert.deepEqual(errors,[]);
  console.log(deviceScaleFactor*100 + '% 缩放下，立绘、透明轮廓、点击语录、换装、瞳色、祈祷波纹、双向气泡、任务与饭点表情均通过');
  await context.close();
}

(async () => {
  const browser = await chromium.launch(require('./pet-browser.cjs')());
  try {
    for (const dpi of [1,1.25,1.5,2]) await test(browser,dpi);
  } finally { await browser.close(); }
})().catch(error=>{console.error(error);process.exitCode=1;});
