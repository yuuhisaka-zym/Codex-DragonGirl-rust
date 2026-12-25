// Management WebView only. Preserve the original preload methods used by
// dashboard.js. Rust verifies the invoking window and restricts native actions.
import { AUDIO_FILES, audioUrl } from './shared/audio-library.js';
import { syncSelects } from './renderer/select.js';

const {core, event} = window.__TAURI__;
const theme = matchMedia('(prefers-color-scheme: dark)');
const external = new Set(['reset-source', 'reset-post', 'open-release-history', 'update-release']);
const channels = new Map(['snapshot', 'reset', 'version'].map(name => [name, new Set()]));
const subscribe = name => listener => {
  const target = channels.get(name);
  target.add(listener);
  return () => target.delete(listener);
};
let lastMode, initialized = false, viewingResets = false;

// The tray and settings form both edit the display mode. When the user changes
// it in the tray, an unrelated save must not roll it back from an old form.
function rememberMode(snapshot) {
  const mode = snapshot?.settings?.mode;
  if (!mode || mode === lastMode) return;
  const field = document.getElementById('display-mode');
  if (lastMode && field.value === lastMode) {
    field.value = mode;
    syncSelects(field.parentElement);
  }
  lastMode = mode;
}

function updateLabel(state) {
  if (state?.status === 'checking') return '正在检查…';
  if (state?.error || state?.status === 'error') return '重新检查';
  return state?.status === 'current' ? '已是最新版本' : '检查上游版本';
}

function notify(name, payload) {
  if (name === 'snapshot') rememberMode(payload);
  // Menu, scheduled and dialog checks share the same status and badge.
  if (name === 'version') check.textContent = updateLabel(payload);
  for (const subscriber of channels.get(name)) subscriber(payload);
}

function fail(error) {
  const message = error?.message || String(error || '无法加载管理页');
  let panel = document.getElementById('dashboard-offline');
  if (!panel) {
    panel = document.createElement('section');
    panel.id = 'dashboard-offline';
    panel.setAttribute('role', 'alert');
    const heading = document.createElement('h1');
    heading.textContent = '未连接到大肥龙后端';
    const button = document.createElement('button');
    button.textContent = '重新连接';
    button.onclick = () => location.reload();
    panel.append(heading, document.createElement('p'), button);
    document.body.append(panel);
  }
  panel.querySelector('p').textContent = message;
}

async function audioStatus() {
  // Only verify the packaged clips, never contact an external audio server.
  const states = await Promise.all(AUDIO_FILES.map(async file => {
    try {
      const response = await fetch(audioUrl(file.id));
      return response.ok && (await response.arrayBuffer()).byteLength === file.bytes;
    } catch { return false; }
  }));
  const installed = states.filter(Boolean).length;
  return {complete:installed === states.length, installed, total:states.length, bundled:true};
}

async function command(name, value) {
  try {
    if (name === 'list-audio-clips') return [];
    if (name === 'audio-status') return await audioStatus();
    if (name === 'reset-view') {
      viewingResets = value === true;
      value = viewingResets && !document.hidden;
    }
    const result = await core.invoke('backend', name === 'snapshot'
      ? {method:'snapshot', params:{}}
      : {method:'command', params:{command:name, value:value ?? null}});
    if (external.has(name)) {
      if (typeof result !== 'string' || !result.startsWith('https://'))
        throw new Error('没有可打开的发布或公告链接');
      return await core.invoke('desktop', {action:'open-url', value:result});
    }
    if (name === 'snapshot') {
      if (!result?.settings || !Array.isArray(result.instances))
        throw new Error('后端尚未准备好，请稍后重新连接。');
      initialized = true;
      rememberMode(result);
      const version = document.getElementById('app-version');
      version.dataset.shell = result.shellVersion;
      version.title = 'Rust ' + result.shellVersion + ' · 上游基线 ' + result.appVersion;
      return {...result, dashboardVisible:!document.hidden, systemDarkMode:theme.matches};
    }
    if ((name === 'update-status' || name === 'update-check') && result?.status) notify('version', result);
    return result;
  } catch (error) {
    const failure = error instanceof Error ? error : new Error(String(error));
    if (name === 'snapshot' && !initialized) fail(failure);
    throw failure;
  }
}

window.dragonGirl = Object.freeze({
  command,
  renderStatus: () => core.invoke('render_status'),
  restartPet: () => core.invoke('restart_pet'),
  onMonitor:subscribe('snapshot'),
  onAppUpdate:subscribe('version'),
  onResetTracker:subscribe('reset'),
  onDashboardVisibility(listener) {
    const changed = () => {
      listener(!document.hidden);
      if (viewingResets) void command('reset-view', true).catch(() => {});
    };
    document.addEventListener('visibilitychange',changed);
    return () => document.removeEventListener('visibilitychange',changed);
  },
  onDashboardSystemTheme(listener) {
    const changed = () => listener(theme.matches);
    theme.addEventListener('change',changed);
    return () => theme.removeEventListener('change',changed);
  },
  onAudioReady:() => () => {},
  importAudioClip:async () => { throw new Error('当前版本仅支持内置音效'); },
});

const check = document.getElementById('check-upstream');
check.addEventListener('click', async () => {
  check.disabled = true;
  check.textContent = '正在检查…';
  try {
    const status = await command('update-check');
    if (status?.error) throw new Error(status.error);
    if (status?.release) document.getElementById('app-update-button').click();
  } catch (error) {
    check.textContent = '重新检查';
    const toast = document.getElementById('toast');
    toast.textContent = error.message;
    toast.hidden = false;
    setTimeout(() => { if (toast.textContent === error.message) toast.hidden = true; },5000);
  } finally {
    check.disabled = false;
  }
});

try {
  // Register all listeners before querying the initial snapshot. The original
  // renderer expects subscribe() to return a synchronous unsubscribe function.
  const stop = await Promise.all([...channels.keys()].map(name =>
    event.listen(name, ({payload}) => notify(name,payload))));
  stop.push(await event.listen('backend-error', ({payload}) => fail(payload)));
  window.addEventListener('pagehide', () => {
    if (viewingResets) void command('reset-view', false).catch(() => {});
    for (const unsubscribe of stop) void unsubscribe();
  }, {once:true});
  await import('./renderer/dashboard.js');
  // The command reply and the ready event can race on a cold launch.
  // Rust consumes the request once. Reuse the same button and release dialog.
  async function checkFromMenu() {
    if (await core.invoke('backend', {method:'take-menu-update'}) !== true) return;
    check.click();
    document.querySelector('.main-nav [data-tab="changelog"]').click();
  }
  stop.push(await event.listen('menu-update-check', () => checkFromMenu().catch(fail)));
  await checkFromMenu();
} catch (error) {
  fail(error);
}
