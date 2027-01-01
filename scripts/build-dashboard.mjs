// Rebuild only the WebView2 management page from an explicitly selected
// Electron checkout. The checkout is read-only, no source code is executed.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { localWardrobeFile } from './wardrobe.mjs';

const root = path.resolve(import.meta.dirname,'..');
const original = path.resolve(process.argv[2] || path.join(root,'../Codex-DragonGirl'));
const target = path.join(root,'web/dashboard');
const check = process.argv.includes('--check');
const modulePaths = new Set(['renderer/dashboard.js']);
// The release backend, history and update dialog belong to this distribution.
const localModules = new Set(['shared/releases.js','shared/release-dates.js',
  'renderer/changelog.js','renderer/app-updates.js','renderer/release-notes.js']);
const read = file => readFileSync(path.join(original,'src',file),'utf8').replaceAll('\r\n','\n');
function emit(file, data) {
  if (localWardrobeFile(file)) return;
  const dest = path.join(target,file);
  if (check) {
    if (readFileSync(dest,'utf8').replaceAll('\r\n','\n') !== data)
      throw new Error('管理页文件与指定源码不符 ' + file);
  } else {
    mkdirSync(path.dirname(dest), {recursive:true});
    writeFileSync(dest,data);
  }
}
function substitute(data, before, after) {
  if (!data.includes(before)) throw new Error('原版结构已变更，请重新核对 ' + before);
  return data.replace(before,after);
}

// The renderer/shared directories keep their original relative imports.
// At this depth ../../assets points to the pet's existing artwork.
let html = read('renderer/dashboard.html');
html = html.replace(/href="([\w-]+\.css)"/g, (_, file) => {
  emit('renderer/'+file, read('renderer/'+file));
  return 'href="renderer/'+file+'"';
});
html = substitute(html,'</head>', '<link rel="stylesheet" href="platform.css" />\n  </head>');
html = substitute(html,'src="dashboard.js"', 'src="bridge.js"');
html = substitute(html,'<p data-i18n="ui.resize-the-companion-and-keep-the-bubble"></p>',
  '<p>保存后调整角色和气泡大小。右键龙娘也可立即切换大小。</p>');
html = substitute(html,'<button id="changelog-github"', '<button type="button" id="check-rust-release">检查 Rust 版更新</button>\n          <button id="changelog-github"');
function addUpdateSwitch(after, id, name, hint = id + '-hint') {
  const anchor = html.indexOf(`id="${after}"`);
  const close = '\n                  </div>';
  const end = html.indexOf(close, anchor);
  if (anchor === -1 || end === -1) throw new Error('找不到设置行 ' + after);
  const row = `                  <div class="setting-row">
                    <div class="setting-copy">
                      <label for="${id}" data-i18n="ui.${id}"></label>
                      <p id="${hint}" data-i18n="ui.${hint}"></p>
                    </div>
                    <div class="setting-control">
                      <input id="${id}" name="${name}" type="checkbox" class="switch"
                        role="switch" aria-describedby="${hint}" />
                    </div>
                  </div>`;
  html = html.slice(0, end + close.length) + '\n' + row + html.slice(end + close.length);
}
addUpdateSwitch('selected-home', 'startup-update-reminder', 'startupUpdateReminder', 'startup-update-hint');
addUpdateSwitch('approval-sound', 'update-sound', 'updateSound');
addUpdateSwitch('reset-reminders', 'update-notifications', 'updateNotifications');
emit('index.html',html);

for (const filename of modulePaths) {
  if (localModules.has(filename)) continue;
  if (!/^(renderer|shared)\/[\w-]+\.js$/.test(filename))
    throw new Error('拒绝打包管理页以外的文件 ' + filename);
  let data = read(filename);
  for (const [, dependency] of data.matchAll(/^\s*(?:import|export)\s+(?:[^;'"]*?\s+from\s+)?['"]([^'"]+)['"]/gm)) {
    if (dependency === '../../locales/zh-CN.json') continue;
    if (!dependency.startsWith('.')) throw new Error('管理页包含非本地引用 ' + dependency);
    modulePaths.add(path.posix.join(path.posix.dirname(filename), dependency));
  }
  if (filename === 'renderer/dashboard.js') {
    data = substitute(data, "  $('#app-version').textContent = `v${state.appVersion}`;",
      "  $('#app-version').textContent = `Rust v${state.appVersion}`;");
    data = substitute(data, "  quota: 'dashboard.quota-alert',",
      "  update: 'dashboard.rust-update',\n  quota: 'dashboard.quota-alert',");
    data = substitute(data, 'dashboard.all-nine-built-in-sounds-are-ready', 'dashboard.built-in-sounds-ready');
    // The Rust bridge routes queued menu checks after the page binds its controls.
    data = substitute(data, '\nstart().catch(', '\nawait start().catch(');
    data = substitute(data, `  updateSelect(
    '#selected-home',
    visible.map((i) => [i.home, instanceLabel(i, state.settings)]),`, `  // 导入的新目录要在保存后才会被发现，先让绑定目标在草稿里可选。
  const choices = visible.map((i) => [i.home, instanceLabel(i, state.settings)]);
  const pending = draft.selectedHome;
  if (pending && draft.manualHomes.includes(pending) && !draft.hiddenHomes.includes(pending)
      && !choices.some(([home]) => home === pending))
    choices.push([pending, draft.aliases[pending] || pending]);
  updateSelect(
    '#selected-home',
    choices,`);
    // The tray and the pet menu can change size while settings stays open.
    // Use the new baseline for Cancel and Save without replacing an edited draft.
    const receive = 'function receive(next, refreshInstances = false) {';
    data = substitute(data, receive, receive + `
  if (next.appearance) {
    if (draft && next.appearance.scale !== appearance?.scale) {
      const slider = $('#character-scale');
      if (slider.value === slider.defaultValue) slider.value = next.appearance.scale;
      slider.defaultValue = next.appearance.scale;
      updateRange(slider);
    }
    appearance = next.appearance;
  }`);
  }
  if (filename === 'shared/i18n.js')
    data = substitute(data, "import chinese from '../../locales/zh-CN.json' with { type: 'json' };", "import chinese from '../../locales/zh-CN.js';");
  if (filename === 'renderer/companion-config.js' || filename === 'shared/characters.js')
    data = substitute(data, "'dragon://app/'", "new URL('../../', import.meta.url).href");
  if (filename === 'shared/audio-library.js') {
    data = `// 管理页和挂件共用内置音效清单。管理页只允许试听打包的音效。
import { audioUrl as assetUrl, isCustomAudioId } from '../../src/shared/audio-library.js';
export * from '../../src/shared/audio-library.js';

export function audioUrl(id) {
  return isCustomAudioId(id) ? null : assetUrl(id);
}
`;
  }
  emit(filename,data);
}
console.log((check ? '已核对' : '已生成') + '管理界面，包含 ' + modulePaths.size + ' 个前端模块。');
