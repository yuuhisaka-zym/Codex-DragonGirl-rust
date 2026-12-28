// Re-create the bundled pet UI from a local checkout. No install, download,
// Electron invocation, or write access to the original checkout is required.
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, posix, resolve } from 'node:path';
import { patchDraw } from './draw-patches.mjs';
import { patchPrayer } from './prayer-patches.mjs';
import { patchRender } from './render-patches.mjs';
const root = resolve(import.meta.dirname, '..');
const source = resolve(process.argv.slice(2).find(arg => arg !== '--check') || resolve(root, '../Codex-DragonGirl'));
const check = process.argv.includes('--check');
const text = path => readFileSync(resolve(source, path), 'utf8').replaceAll('\r\n','\n');
const files = new Map();

function copyDir(folder, pattern) {
  for (const name of readdirSync(resolve(source, folder), {recursive:true})) {
    const path = folder + '/' + name.replaceAll('\\','/');
    if (pattern.test(path)) files.set(path, readFileSync(resolve(source,path)));
  }
}
copyDir('assets/characters', /^assets\/characters\/(?:codex-dragon-girl[\w-]*\.png|codex-dragon-girl-prayer-eyes\.webp|avatars\/dragon\.webp|dragon-gear\/[\w/-]+\.webp|white-art\/original\/[\w-]+\.webp)$/);
copyDir('assets/audio', /\/[0-9a-f]{32}\.(?:mp3|wav)$/);
let locale = text('locales/zh-CN.json');
function addLocaleBefore(key, messages) {
  const next = `    "${key}":`;
  locale = replace(locale, next, messages + '\n' + next);
}
addLocaleBefore('ui.companion-per-instance', `    "ui.startup-update-reminder": "自动检查原版更新",
    "ui.startup-update-hint": "启动时检查原版的最新正式版本，运行期间定时检查。恢复运行或重新联网后，会补报错过的更新。",`);
addLocaleBefore('ui.sound-library', `    "ui.update-sound": "原版更新提示音",
    "ui.update-sound-hint": "原版更新气泡出现时播放提示音。免打扰期间发现的更新，等免打扰结束后再提醒。",`);
addLocaleBefore('ui.subagent-completion-alerts', `    "ui.update-notifications": "原版更新提醒",
    "ui.update-notifications-hint": "发现新版本时弹出气泡，点击可查看更新日志。关闭后不再弹出气泡或播放提示音，自动检查和手动检查仍可使用。",`);
addLocaleBefore('dashboard.quota-alert', `    "dashboard.original-update": "原版更新",`);
addLocaleBefore('audio-library.rubber-duck', `    "audio-library.update-alert": "更新提示",`);
locale = replace(locale, '可设为 2–60 秒，独立于用量统计。', '可设为 2–60 秒，不影响用量统计或原版更新的检查频率。');
locale = replace(locale, '"dashboard.all-nine-built-in-sounds-are-ready": "九段原声音效已就绪"',
  '"dashboard.built-in-sounds-ready": "内置音效已就绪"');
JSON.parse(locale);
files.set('locales/zh-CN.js','export default ' + locale.trimEnd() + ';\n');

function replace(code,before,after) {
  if (!code.includes(before)) throw new Error('Upstream mapping changed: ' + before);
  return code.replace(before,after);
}

// Resolve only the small ESM dependency graph of the pet, bubble and wave windows.
const modules = new Set(['src/renderer/character.js','src/renderer/bubble.js','src/renderer/prayer-wave.js',
  'src/shared/dialogue.js','src/shared/expression.js','src/shared/api-usage-display.js']);
for (const path of modules) {
  if (!/^src\/(?:renderer|shared)\/[\w-]+\.js$/.test(path)) throw new Error('Unexpected module ' + path);
  let code = patchRender(path, text(path), replace);
  // The Win32 input surface has already hit-tested the opaque pixels. Route its
  // down/up edges through the original spring and audio lifecycle, without DOM capture.
  if (path === 'src/renderer/character.js') {
    code = replace(code, '  bridge.onSound((event) => {\n    stage.dataset.cue = event;\n    setTimeout(() => delete stage.dataset.cue, 900);',
      '  let cueTimer;\n  bridge.onSound((event, cue = event) => {\n    clearTimeout(cueTimer);\n    stage.dataset.cue = cue;\n    cueTimer = setTimeout(() => delete stage.dataset.cue, 900);');
    // The Win32 input region already owns hit testing. Its scaled mask is
    // prepared in pet.js, so skip the second native-resolution readback.
    code = replace(code, 'const bridge = window.dragonGirl;', `const bridge = window.dragonGirl;
const nativeInput = typeof bridge.onNativeGesture === 'function';`);
    code = replace(code, 'if (!layout || !point) return false;', 'if (nativeInput || !layout || !point) return false;');
    code = replace(code, 'function updateInteractive() {', 'function updateInteractive() {\n  if (nativeInput) return;');
    code = replace(code, 'const nextMask = !mask || raw !== decodedPortrait ? buildAlphaMask(raw) : mask;',
      'const nextMask = !nativeInput && (!mask || raw !== decodedPortrait) ? buildAlphaMask(raw) : mask;');

    // Only the non-white prayer animation needs these two full-size canvases.
    code = replace(code, 'let prayerRow;', 'let prayerRow, prayerVariant;');
    code = replace(code, 'preparePrayerFrames(Number(Boolean(style.shortForelock)), tone);',
      'prayerVariant = {row:Number(Boolean(style.shortForelock)), tone};');
    code = replace(code, "    prayerHalf.toggleAttribute('hidden',", `    if (progress >= .12) preparePrayerFrames(prayerVariant.row, prayerVariant.tone);
    prayerHalf.toggleAttribute('hidden',`);
    code = replace(code, '  prayerHands.hidden = true;', `  prayerHands.hidden = true;
  // The next prayer reconstructs both layers from the active outfit.
  prayerPortrait.width = prayerHalf.width = 0;`);
    code = replace(code, '  expressionRequest += 1;\n  activePointer = event.pointerId;\n  stage.setPointerCapture(event.pointerId);',
      '  stage.setPointerCapture(event.pointerId);\n  pressCharacter(event);\n}\n\nfunction pressCharacter(event) {\n  expressionRequest += 1;\n  activePointer = event.pointerId;');
    code = replace(code, '  bridge.onCancelled(', `  bridge.onNativeGesture?.(({phase,x,y}) => {
    if (phase === 'press' && activePointer === null) {
      pressCharacter({pointerId:0,clientX:x,clientY:y,screenX:0,screenY:0});
      // WebView2 can deliver both edges before its next animation frame.
      // Give the same spring a short head start. Release keeps its velocity.
      if (layout.visible !== false && !document.hidden && layout.appearance?.settings?.motion !== false)
        paintPose(spring.step(0.05));
    } else if (phase !== 'press') finishPointer(null,phase !== 'release',false);
  });
  bridge.onCancelled(`);
  }
  if (path === 'src/renderer/dragon-motion.js') {
    // Keep the original interpolation and weights. Precompute active row
    // spans once to skip static margins and avoid per-pixel division.
    code = replace(code, '  const weights = new Float32Array(width * height);', `  const weights = new Float32Array(width * height);
  const start = new Uint16Array(height).fill(width);
  const end = new Uint16Array(height);`);
    code = replace(code, '      weights[row * width + column] = weight', `      if (weight) {
        if (start[row] === width) start[row] = column;
        end[row] = column + 1;
      }
      weights[row * width + column] = weight`);
    code = replace(code, '  return { x, y, width, height, source, output, weights, pivot, aspect,',
      '  return { x, y, width, height, source, output, weights, start, end, pivot, aspect,');
    code = replace(code, '    const coordinate = patch.vertical ? Math.floor(index / width) : index % width;',
      '    const coordinate = patch.vertical ? line : column;');
    code = replace(code, '    const column = index % width, line = Math.floor(index / width);\n', '');
    code = replace(code, 'function turnLock({ width, height, source, output, weights, pivot, aspect }, angle) {',
      'function turnLock({ width, height, source, output, weights, start, end, pivot, aspect }, angle) {');
    code = replace(code, '  const { x, y, width, height, source, output, weights } = patch;',
      '  const { x, y, width, height, source, output, weights, start, end } = patch;');
    for (let i = 0; i < 2; i++) {
      code = replace(code, '  for (let index = 0; index < weights.length; index += 1) {',
        `  for (let line = 0; line < height; line++)
    for (let column = start[line], index = line * width + column; column < end[line]; column++, index++) {`);
    }
  }
  if (path === 'src/renderer/dragon-expressions.js') {
    // Keep the sprite atlas for the next gesture. The compositing surfaces
    // belong only to this animation and may also retain a previous outfit.
    code = replace(code, '  reset() {\n    this.canvas.hidden = true;', `  reset() {
    this.canvas.hidden = true;
    if (!this.composite || this.releaseTimer) return;
    this.releaseTimer = setTimeout(() => {
      this.releaseTimer = 0;
      if (!this.canvas.hidden) return;
      for (const layer of new Set([this.composite, this.eyeCanvas, this.heartBase, this.heartArtwork])) {
        if (layer) layer.width = 0;
      }
      this.composite = this.compositeContext = this.eyeCanvas = this.eyeContext = undefined;
      this.heartBase = this.heartTone = this.heartArtwork = this.whiteEyes = this.image = undefined;
      this.canvas.width = 0;
    }, 3000);`);
  }
  if (path === 'src/renderer/bubble.js') {
    code = replace(code, 'function updateBubble(model) {', `function updateBubble(model) {
  // The Rust bubble stays alive briefly after native dismissal. Stop the
  // typing loop and the speech transition before they can repopulate it.
  if (!model) {
    stopPrayerTyping();
    speechTransition = null;
    for (const animation of canvas.getAnimations({ subtree: true })) animation.cancel();
    message.replaceChildren();
    document.body.dataset.ready = 'false';
    return;
  }`);
    // A warm WebView may receive its previous model again after hiding.
    code = replace(code, 'if (renderedRevision !== model.revision) {',
      'if (renderedRevision !== model.revision || !keepVisible) {');
  }
  code = patchDraw(path, code, replace);
  code = patchPrayer(path, code, replace);
  if (path === 'src/shared/i18n.js') code = replace(code, "'../../locales/zh-CN.json' with { type: 'json' }", "'../../locales/zh-CN.js'");
  if (path === 'src/shared/characters.js') code = replace(code,"'dragon://app/'","new URL('../../', import.meta.url).href");
  if (path === 'src/shared/sad.js') code = replace(code,"'dragon://app/assets/characters/codex-dragon-girl-sad.png'",
    "new URL('../../assets/characters/codex-dragon-girl-sad.png', import.meta.url).href");
  if (path === 'src/shared/audio-library.js') {
    code = replace(code, '仅记录原项目现有的两组按压音效与九段音频，不包含额外合成音。',
      '前九段来自原项目，更新提示使用单独收录的音频。');
    const endFiles = "].map((file) => localizedFields(file, 'label')));";
    code = replace(code, endFiles, `  {
    id: 'update-chime',
    label: 'audio-library.update-alert',
    sourceFile: 'Wind Chime Gentle.mp3',
    sourceUrl: 'https://freesound.org/people/_natiKatz/sounds/530603/',
    bytes: 158804,
    sha256: 'ccdd117507dde03053e84d0544afa35149d73b1e332491e7396ac9fa6ad050fa',
    localFile: 'update.wav',
  },
` + endFiles);
    code = replace(code, "  quota: 'exp_orb',", "  update: 'update-chime',\n  quota: 'exp_orb',");
    code = replace(code, 'dragon://app/user-assets/', '/assets/audio/');
    code = replace(code, 'dragon://app/sound-library/', '/assets/sound-library/');
    code = replace(code, 'export function audioUrl(id) {',
      "export function audioUrl(id) {\n  if (id === 'update-chime') return '/assets/chimes/update.wav';");
  }
  for (const [,specifier] of code.matchAll(/^\s*(?:import|export)\s+(?:[^;'"]*?\s+from\s+)?['"]([^'"]+)['"]/gm)) {
    if (specifier === '../../locales/zh-CN.js') continue;
    modules.add(posix.join(posix.dirname(path),specifier));
  }
  files.set(path,code);
}

for (const view of ['character','bubble']) {
  const html = text('src/renderer/'+view+'.html')
    .replace(/\s*<meta\s+http-equiv="Content-Security-Policy"[^>]*>/,'') // Tauri's application CSP
    .replaceAll('href="bubble','href="src/renderer/bubble')
    .replaceAll('href="character','href="src/renderer/character')
    .replace('</head>','  <link rel="stylesheet" href="pet.css">\n  </head>');
  files.set(view === 'character' ? 'index.html' : 'bubble.html',
    replace(html,'src="'+view+'.js"', 'src="'+(view === 'character' ? 'pet' : 'pet-bubble')+'.js"'));
}
// A fresh overlay owns the upstream canvas and animation clock for each prayer.
const wavePage = 'src/renderer/prayer-wave.html';
files.set(wavePage, replace(text(wavePage), 'src="prayer-wave.js"', 'src="../../wave.js"'));
for (const name of ['character','bubble','bubble-outline','prayer-wave']) {
  const path = 'src/renderer/' + name + '.css';
  files.set(path,text(path));
}
for (const [path,value] of files) {
  const dest = resolve(root,'web',path);
  if (existsSync(dest) && readFileSync(dest).equals(Buffer.from(value))) continue;
  if (check) { console.error('Different:',path); process.exitCode = 1; continue; }
  mkdirSync(dirname(dest),{recursive:true});
  writeFileSync(dest,value);
}
console.log(files.size + ' bundled pet files (' + modules.size + ' modules)');
