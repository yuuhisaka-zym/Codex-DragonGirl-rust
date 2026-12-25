// Rebuild only the WebView2 management page from an explicitly selected
// Electron checkout. The checkout is read-only, no source code is executed.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';

const root = path.resolve(import.meta.dirname,'..');
const original = path.resolve(process.argv[2] || path.join(root,'../Codex-DragonGirl'));
const target = path.join(root,'web/dashboard');
const check = process.argv.includes('--check');
const modulePaths = new Set(['renderer/dashboard.js']);
const read = file => readFileSync(path.join(original,'src',file),'utf8').replaceAll('\r\n','\n');
function emit(file, data) {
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
html = substitute(html,'<button id="changelog-github"', '<button type="button" id="check-upstream">检查上游版本</button>\n          <button id="changelog-github"');
emit('index.html',html);

for (const filename of modulePaths) {
  if (!/^(renderer|shared)\/[\w-]+\.js$/.test(filename))
    throw new Error('拒绝打包管理页以外的文件 ' + filename);
  let data = read(filename);
  for (const [, dependency] of data.matchAll(/^\s*(?:import|export)\s+(?:[^;'"]*?\s+from\s+)?['"]([^'"]+)['"]/gm)) {
    if (dependency === '../../locales/zh-CN.json') continue;
    if (!dependency.startsWith('.')) throw new Error('管理页包含非本地引用 ' + dependency);
    modulePaths.add(path.posix.join(path.posix.dirname(filename), dependency));
  }
  if (filename === 'renderer/dashboard.js') {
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
    data = data.replace(/if \(isCustomAudioId\(id\)\) return .*?;/, 'if (isCustomAudioId(id)) return null;');
    data = substitute(data, 'dragon://app/user-assets/', '/assets/audio/');
  }
  emit(filename,data);
}
console.log((check ? '已核对' : '已生成') + '管理界面，包含 ' + modulePaths.size + ' 个前端模块。');
