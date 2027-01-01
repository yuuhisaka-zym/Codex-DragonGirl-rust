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
  // Resolve each WebView's own preview/notification URL and decode without playing.
  async function probeChime(settings) {
    const {audioUrl,eventAudioId} = label === 'dashboard'
      ? await import('./shared/audio-library.js')
      : await import('./src/shared/audio-library.js');
    const id = eventAudioId('update',settings);
    if (id !== 'update-chime') throw new Error('wrong update clip');
    const clip = await fetch(audioUrl(id));
    if (!clip.ok) throw new Error('missing update chime');
    const source = clip.headers.get('x-dg-chime') === 'local' ? 'local' : 'bundled';
    const context = new OfflineAudioContext(1,44100,44100);
    const sound = await context.decodeAudioData(await clip.arrayBuffer());
    const {duration,numberOfChannels:channels} = sound;
    if (source === 'bundled' && (Math.abs(duration - 1.8) > 0.01 || channels !== 1))
      throw new Error('invalid bundled chime');
    for (let i=0; i<channels; i++) {
      if (!sound.getChannelData(i).some(v => v > 0.1)) throw new Error('silent update chime channel');
    }
    return {source,duration,channels};
  }
  let chime;
  let step = 'initial';
  try {
    if (label === 'dashboard') {
      step='menu-update-cold';
      await until(() => $('#changelog') && !$('#changelog').hidden &&
        $('#check-rust-release').textContent === '重新检查' && $('#toast').textContent.includes('GitHub'),step);
      const version = (await invoke('backend',{method:'snapshot',params:{}})).appVersion;
      if ($('#app-version').textContent !== 'Rust v' + version ||
          $('.release-current .release-version')?.textContent !== 'v' + version)
        throw new Error('Rust version or offline release history mismatch');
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
      if (document.querySelectorAll('button.dragon-gear-option').length !== 4) throw new Error('hair list');
      document.querySelectorAll('button.dragon-gear-option')[1].click();
      await until(() => $('#dragon-config-portrait[data-hairstyle="ponytail"]'),step);
      step='moonlit-gala';
      $('[data-slot="clothes"]').click();
      const clothes = document.querySelectorAll('button.dragon-gear-option');
      if (clothes.length !== 5 || clothes[1].textContent.trim() !== '星月礼服') throw new Error('outfit list');
      clothes[1].click();
      await until(() => $('#dragon-config-portrait[data-hairstyle="ponytail"][data-outfit="moonlit-gala"]'),step);
      step='role-and-horns';
      if (!$('[data-slot="horns"]').disabled) throw new Error('original horns must be fixed');
      $('[data-slot="cos"]').click();
      if (document.querySelectorAll('button.dragon-gear-option').length !== 9) throw new Error('role list');
      if ($('.dragon-gear-option[data-item="zimi"]').textContent !== 'KIMI' ||
          $('.dragon-gear-option[data-item="grok"]').textContent !== 'Grok') throw new Error('role labels');
      const roleTile = id => $('.dragon-gear-option[data-item="' + id + '"]');
      for (const id of ['gemini','claude','whale','zimi','qwen','glm','grok','minimax']) {
        if (roleTile('doulong')) throw new Error('hidden role revealed early');
        roleTile(id).click();
        await until(() => $('#dragon-config-portrait[data-cos="' + id + '"][data-horns="show"]'),step + '-' + id);
      }
      await until(() => roleTile('doulong')?.textContent.trim() === '豆龙', 'hidden role unlock');
      roleTile('doulong').click();
      await until(() => $('#dragon-config-portrait[data-cos="doulong"][data-horns="show"]'),step);
      if (!$('[data-slot="clothes"]').disabled) throw new Error('unlocked role outfit');
      $('[data-slot="horns"]').click();
      $('.dragon-gear-option[data-item="hide"]').click();
      await until(() => $('#dragon-config-portrait[data-cos="doulong"][data-horns="hide"]'),step);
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
      step='startup-update-reminder';
      $('[data-settings-tab="appearance"]').click();
      const reminder = $('#startup-update-reminder');
      const linkedRow = $('#selected-home').closest('.setting-row');
      await until(() => reminder && reminder.getClientRects().length,step);
      if (!reminder.checked ||
          linkedRow.nextElementSibling !== reminder.closest('.setting-row') ||
          reminder.labels[0].textContent !== '自动检查 Rust 版更新' || !$('#startup-update-hint').textContent)
        throw new Error('missing startup update control or incorrect position');
      reminder.click();
      if ($('#dirty-hint').dataset.dirty !== 'true') throw new Error('update setting did not mark draft dirty');
      $('#cancel-settings').click();
      await until(() => reminder.checked && $('#dirty-hint').dataset.dirty === 'false','update setting cancel failed');
      for (const enabled of [false,true]) {
        reminder.click();
        $('#save-settings').click();
        await until(() => !$('#save-settings').disabled && $('#dirty-hint').dataset.dirty === 'false',step);
        const saved = await invoke('backend',{method:'snapshot',params:{}});
        if (reminder.checked !== enabled || saved.settings.startupUpdateReminder !== enabled)
          throw new Error('startup update preference did not persist');
      }
      step='update-audio';
      $('[data-settings-tab="sound"]').click();
      const sound = $('#update-sound'), notify = $('#update-notifications');
      if (sound.labels[0].textContent !== 'Rust 版更新提示音' ||
          notify.labels[0].textContent !== 'Rust 版更新提醒') throw new Error('wrong release controls');
      await until(() => $('#event-audio-update') && $('#sound-library-count').textContent.includes('10 段'),step);
      for (const [toggle, prior] of [[sound,approval],[notify,$('#reset-reminders')]]) {
        if (!toggle.checked || !toggle.getClientRects().length ||
            prior.closest('.setting-row').nextElementSibling !== toggle.closest('.setting-row'))
          throw new Error('wrong update alert default or position');
      }
      const catalog = $('#sound-catalog');
      catalog.open = true;
      await until(() => $('#sound-library-list').children.length === 10,'sound catalog');
      await until(() => $('#audio-library-status')?.textContent.includes('10 段均可离线播放'),'offline sound library');
      const preview = $('#sound-library-list button[aria-label="试听 更新提示"]');
      if (!preview || preview.disabled || $('#event-audio-update').value !== 'update-chime' ||
          $('#event-audio-update').options.length !== 10 ||
          $('#event-audio-update').closest('.sound-row').querySelector('output').textContent !== '100%')
        throw new Error('wrong update audio defaults or missing preview');
      chime = await probeChime({eventSounds:{update:$('#event-audio-update').value}});
      catalog.open = false;
      const master = Number($('#sound-volume').value);
      for (const [alerts, audio, clip, level] of [
        [false,true,'ya2',0.45], [true,false,'exp_orb',0], [true,true,'update-chime',1],
      ]) {
        if (notify.checked !== alerts) notify.click();
        if (sound.checked !== audio) sound.click();
        const selection = $('#event-audio-update');
        selection.value = clip;
        selection.dispatchEvent(new Event('change',{bubbles:true}));
        const slider = selection.closest('.sound-row').querySelector('input[type="range"]');
        slider.value = String(level);
        slider.dispatchEvent(new Event('input',{bubbles:true}));
        $('#save-settings').click();
        await until(() => !$('#save-settings').disabled && $('#dirty-hint').dataset.dirty === 'false',step);
        const {settings} = await invoke('backend',{method:'snapshot',params:{}});
        if (!settings.startupUpdateReminder || settings.updateNotifications !== alerts ||
            settings.updateSound !== audio || settings.eventSounds.update !== clip ||
            settings.eventVolumes.update !== level || settings.volume !== master ||
            $('#event-audio-update').value !== clip)
          throw new Error('update sound or reminder preferences did not persist');
      }
      $('[data-settings-tab="appearance"]').click();
      step='scale-save';
      const scale = $('#character-scale');
      scale.value = '0.85';
      scale.dispatchEvent(new Event('input',{bubbles:true}));
      if ($('#scale-label').textContent !== '85%') throw new Error('scale label');
      $('#save-settings').click();
      await until(() => scale.defaultValue === '0.85' && $('#dirty-hint').dataset.dirty === 'false',step);
      const snapshot=await invoke('backend',{method:'snapshot',params:{}});
      if (snapshot.appearance?.scale !== 0.85) throw new Error('scale not applied');
      if (snapshot.settings.dragonOutfitId !== 'moonlit-gala') throw new Error('outfit not saved');
      if (snapshot.settings.dragonCosId !== 'doulong' || snapshot.settings.dragonDoulongUnlocked !== true ||
          snapshot.settings.dragonHornsVisible !== false)
        throw new Error('character settings not saved');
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
      await until(() => $('#portrait[data-cos="doulong"][data-horns="hide"]')?.whiteBlink,'pet role');
      step='update-chime';
      chime = await probeChime(resized.settings);
      const loaded = await window.__soundEngine.load('update-chime');
      if (Math.abs(loaded.duration - chime.duration) > 0.01 || loaded.numberOfChannels !== chime.channels)
        throw new Error('pet player and update chime response differ');
    } else {
      step='bubble';
      await until(() => $('#message')?.textContent.trim(),step);
    }
    await invoke('check_view',{report:{ok:true,step,chime}});
  } catch(e) {
    await invoke('check_view',{report:{ok:false,step,reason:String(e).slice(0,180),offline:$('#dashboard-offline p')?.textContent?.slice(0,100)}});
  } finally {
    channel.close();
  }
})();
