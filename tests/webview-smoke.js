(async () => {
  if (!window.__TAURI__ || window.__dgTest || !document.body) return;
  window.__dgTest = true;
  const {invoke} = window.__TAURI__.core;
  const label = window.__TAURI__.webviewWindow.getCurrentWebviewWindow().label;
  const until = async (fn, name) => {
    for(let i=0; i<100; i++) {
      if (fn()) return;
      await new Promise(resolve => setTimeout(resolve, 60));
    }
    throw new Error(name);
  };
  const $ = selector => document.querySelector(selector);
  // Keep each saved draft in place until the pet WebView has seen it. The
  // isolated fixture has its own WebView2 profile and no live pet listeners.
  const channel = new BroadcastChannel('dragon-smoke-prefs');
  const matches = (settings, scale, question, approval) =>
    settings.bubbleScale === scale && settings.questionSound === question &&
    settings.approvalSound === approval;
  let step = 'initial';
  try {
    if (label === 'dashboard') {
      step='menu-update-cold';
      await until(() => $('#changelog') && !$('#changelog').hidden &&
        $('#check-upstream').textContent === '重新检查' && $('#toast').textContent.includes('GitHub'),step);
      $('[data-tab="overview"]').click();
      step='overview';
      await until(() => $('#metrics .metric') && $('#accounts').textContent.includes('73%'),step);
      step='usage';
      $('[data-tab="usage"]').click();
      await until(() => $('#usage-metrics').textContent.includes('150'),step);
      step='hair';
      $('[data-tab="dragon-config"]').click();
      await until(() => $('#dragon-config-portrait[data-hairstyle="loose"]'),step);
      $('[data-slot="hair"]').click();
      document.querySelectorAll('button.dragon-gear-option')[1].click();
      await until(() => $('#dragon-config-portrait[data-hairstyle="ponytail"]'),step);
      step='moonlit-gala';
      $('[data-slot="clothes"]').click();
      const clothes = document.querySelectorAll('button.dragon-gear-option');
      if (clothes.length !== 11 || clothes[1].textContent.trim() !== '星月礼服') throw new Error('outfit list');
      clothes[1].click();
      await until(() => $('#dragon-config-portrait[data-hairstyle="ponytail"][data-outfit="moonlit-gala"]'),step);
      step='changelog';
      $('[data-tab="changelog"]').click();
      await until(() => $('#release-timeline li'),step);
      step='wait-defaults';
      $('[data-tab="settings"]').click();
      const bubble = $('#bubble-scale'), question = $('#question-sound'), approval = $('#approval-sound');
      if (bubble.value !== 'auto' || question.checked || approval.checked ||
          [...bubble.options].map(o => o.value).join() !== 'auto,1,1.25,1.5')
        throw new Error('unexpected bubble or wait defaults');
      let received;
      channel.onmessage = event => { received = event.data; };
      for (const [fixed, ask, approve] of [[1.25,true,false],[1.5,false,true],['auto',false,false]]) {
        step='save-wait-' + fixed;
        $('[data-settings-tab="sound"]').click();
        if (question.checked !== ask) question.click();
        if (approval.checked !== approve) approval.click();
        $('[data-settings-tab="bubble"]').click();
        bubble.value = String(fixed);
        bubble.dispatchEvent(new Event('input',{bubbles:true}));
        bubble.dispatchEvent(new Event('change',{bubbles:true}));
        $('#save-settings').click();
        await until(() => !$('#save-settings').disabled && $('#dirty-hint').dataset.dirty === 'false',step);
        const saved = await invoke('backend',{method:'snapshot',params:{}});
        if (!matches(saved.settings,fixed,ask,approve)) throw new Error('saved settings mismatch');
        if (fixed !== 'auto') await until(() => received === fixed,'pet did not see ' + fixed);
      }
      step='scale-save';
      $('[data-settings-tab="appearance"]').click();
      const scale = $('#character-scale');
      scale.value = '0.85';
      scale.dispatchEvent(new Event('input',{bubbles:true}));
      if ($('#scale-label').textContent !== '85%') throw new Error('scale label');
      $('#save-settings').click();
      await until(() => scale.defaultValue === '0.85' && $('#dirty-hint').dataset.dirty === 'false',step);
      const snapshot=await invoke('backend',{method:'snapshot',params:{}});
      if (snapshot.appearance?.scale !== 0.85) throw new Error('scale not applied');
      if (snapshot.settings.dragonOutfitId !== 'moonlit-gala') throw new Error('outfit not saved');
      step='render-default';
      const mode = $('#render-mode'), status = $('#render-status'), restart = $('#restart-pet');
      const runtime = await invoke('render_status');
      if (runtime.restartAllowed !== false || !['normal','low-memory'].includes(runtime.active))
        throw new Error('unsafe test restart status');
      const liveLabel = runtime.active === 'normal' ? '当前为普通模式' : '当前为低内存模式';
      await until(() => status.textContent.includes(liveLabel),step);
      if (mode.value !== 'normal' || snapshot.settings.renderMode !== 'normal')
        throw new Error('unexpected render default');
      for (const next of ['low-memory','normal']) {
        step='render-' + next;
        $('[data-select="render-mode"]').click();
        $('#render-mode-list [data-value="' + next + '"]').click();
        if (mode.value !== next || !restart.hidden || !status.textContent.includes('保存') ||
            (next !== runtime.active && !status.textContent.includes('重启挂件')))
          throw new Error('render draft state');
        $('#save-settings').click();
        await until(() => !$('#save-settings').disabled && $('#dirty-hint').dataset.dirty === 'false',step);
        const saved = await invoke('backend',{method:'snapshot',params:{}});
        if (saved.settings.renderMode !== next || mode.value !== next ||
            !status.textContent.includes(liveLabel) || restart.hidden !== (runtime.active === next) ||
            !restart.disabled || (await invoke('render_status')).active !== runtime.active)
          throw new Error('render preference or restart guard mismatch');
      }
      step='startup-default';
      const startup = $('#startup-mode'), startupHint = $('#startup-status');
      const themeRow = $('#interface-theme').closest('.setting-row');
      if (themeRow.nextElementSibling !== startup.closest('.setting-row') ||
          startup.closest('.setting-row').getBoundingClientRect().top < themeRow.getBoundingClientRect().bottom - 1)
        throw new Error('startup mode must appear directly below interface theme');
      const trigger = $('[data-select="startup-mode"]');
      const messages = {manual:'手动打开', codex:'联动已开启', login:'登录电脑'};
      const startupReady = selected => startupHint.textContent.includes(messages[selected]) &&
        startupHint.textContent.includes('演示') && startupHint.dataset.error === 'false';
      if (!snapshot.startupSupported || snapshot.settings.startupMode !== 'manual' ||
          startup.value !== 'manual' || !trigger.getClientRects().length || trigger.disabled ||
          [...startup.options].map(o => o.value).join() !== 'manual,login,codex')
        throw new Error('unexpected startup controls or default');
      await until(() => startupReady('manual'),step);
      for (const next of ['codex','login','manual']) {
        step='startup-' + next;
        const previous = startup.value;
        trigger.click();
        $('#startup-mode-list [data-value="' + next + '"]').click();
        const draft = await invoke('backend',{method:'snapshot',params:{}});
        if (draft.settings.startupMode !== previous || startup.value !== next ||
            $('#dirty-hint').dataset.dirty !== 'true' || !startupHint.textContent.includes('保存后') ||
            !restart.disabled)
          throw new Error('startup draft changed saved settings or restart guard');
        $('#save-settings').click();
        await until(() => !$('#save-settings').disabled && $('#dirty-hint').dataset.dirty === 'false' &&
          startupReady(next),step);
        const saved = await invoke('backend',{method:'snapshot',params:{}});
        if (saved.settings.startupMode !== next || saved.settings.launchAtLogin !== (next === 'login') ||
            startup.value !== next || saved.settings.renderMode !== 'normal' ||
            !status.textContent.includes(liveLabel) || restart.hidden !== (runtime.active === 'normal') ||
            !restart.disabled)
          throw new Error('startup preference or restart guard mismatch');
      }
    } else if (label === 'main') {
      step='portrait';
      await until(() => $('#portrait') && $('#portrait').width > 0,step);
      step='pet-state';
      const observed = new Set();
      function inspect(settings) {
        if (matches(settings,1.25,true,false) || matches(settings,1.5,false,true)) {
          observed.add(settings.bubbleScale);
          channel.postMessage(settings.bubbleScale);
        }
      }
      const stop = await window.__TAURI__.event.listen('pet-state', ({payload}) => inspect(payload.settings));
      const pet=await invoke('backend',{method:'pet-state',params:{}});
      if (!pet.settings) throw new Error('missing pet settings');
      inspect(pet.settings);
      const denied=await invoke('backend',{method:'snapshot'}).then(()=>false,()=>true);
      if(!denied) throw new Error('permission');
      step='wait-preferences';
      await until(() => observed.size === 2,step);
      stop();
      step='scale-portrait';
      await until(() => $('#character').style.width === '221px' && $('#character').style.height === '196px',step);
      const resized=await invoke('backend',{method:'pet-state',params:{}});
      if (!matches(resized.settings,'auto',false,false)) throw new Error('pet defaults not restored');
      if (resized.appearance?.scale !== 0.85) throw new Error('pet scale mismatch');
      if (resized.settings.dragonOutfitId !== 'moonlit-gala') throw new Error('pet outfit mismatch');
      await until(() => $('#portrait[data-outfit="moonlit-gala"]'),'pet outfit');
    } else {
      step='bubble';
      await until(() => $('#message')?.textContent.trim(),step);
    }
    await invoke('check_view',{report:{ok:true,step}});
  } catch(e) {
    await invoke('check_view',{report:{ok:false,step,reason:String(e).slice(0,180),offline:$('#dashboard-offline p')?.textContent?.slice(0,100)}});
  } finally {
    channel.close();
  }
})();
