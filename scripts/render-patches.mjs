// Adapt the pinned renderer at build time. Keep the upstream cadence,
// spring physics, watchdog and original artwork resolution.
export function patchRender(path,code,replace) {
  if (path === 'src/renderer/motion-frame.js') {
    // Independent eyes, hair and spring updates can touch the same face.
    // Run each once at the original rAF timestamp, then composite once.
    code = replace(code, '      cancelAnimationFrame(id);', '      detach(frame);');
    const original = code.slice(code.indexOf('export function requestMotionFrame(paint) {')).trimEnd();
    if (!original.includes('export function cancelMotionFrame(id) {') ||
        !original.endsWith('watchdog = null;\n  }\n}')) throw Error('Unexpected motion scheduler');
    code = replace(code, original, `let scheduled = null;
let nextId = 0;
let dispatching = false;
const commits = new Set();

// 合并同一显示帧内的重复合成。输入事件、初次显示及超时恢复仍同步生效。
export function commitMotion(paint) {
  if (dispatching) commits.add(paint);
  else paint();
}

function drawBatch(batch, time) {
  if (scheduled !== batch) return;
  scheduled = null;
  dispatching = true;
  try {
    for (const id of batch.ids) {
      const frame = pending.get(id);
      if (!frame) continue;
      try {
        frame.paint(time);
        pending.delete(id);
      } catch (error) {
        // 保留原来的超时重试，单个异常不能打断同一帧的其他回调。
        reportError(error);
      }
    }
  } finally {
    dispatching = false;
    try {
      for (const paint of commits) paint();
    } finally {
      commits.clear();
    }
  }
}

function detach(frame) {
  if (scheduled !== frame.batch || --scheduled.active) return;
  cancelAnimationFrame(scheduled.raf);
  scheduled = null;
}

export function requestMotionFrame(paint) {
  if (!scheduled) {
    const batch = { ids: [], active: 0 };
    batch.raf = requestAnimationFrame(time => drawBatch(batch,time));
    scheduled = batch;
  }
  const id = ++nextId;
  scheduled.ids.push(id);
  scheduled.active++;
  pending.set(id, { paint, due: performance.now() + STALL_MS, batch: scheduled });
  armWatchdog();
  return id;
}

export function cancelMotionFrame(id) {
  const frame = pending.get(id);
  if (!frame) return;
  pending.delete(id);
  detach(frame);
  if (!pending.size) {
    clearTimeout(watchdog);
    watchdog = null;
  }
}`);
  }
  if (path === 'src/renderer/character.js') {
    code = replace(code, 'import { requestMotionFrame, cancelMotionFrame }',
      'import { requestMotionFrame, cancelMotionFrame, commitMotion }');
    code = replace(code, 'function configureDragonMotion(nativeResolution = !dragonFaces.canvas.hidden) {',
      'function configureDragonMotion(nativeResolution = !!pendingFace || !dragonFaces.canvas.hidden) {');
    code = replace(code, 'function paintDragonFace(name, amount, elapsed, frame) {', `let pendingFace;
function compositeFace() {
  const next = pendingFace;
  pendingFace = null;
  if (next) dragonFaces.paint(portraitArtwork, dragonMotion, next.name, next.amount, next.elapsed, layout.rect);
  else dragonFaces.updateMotion(portraitArtwork, dragonMotion, layout.rect);
}

function paintDragonFace(name, amount, elapsed, frame) {`);
    code = replace(code, '    if (dragonFaces.canvas.hidden) return;', `    if (!pendingFace && dragonFaces.canvas.hidden) return;
    pendingFace = null;`);
    code = replace(code, '  dragonFaces.paint(portraitArtwork, dragonMotion, name, amount, elapsed, layout.rect);', `  pendingFace = { name, amount, elapsed };
  commitMotion(compositeFace);`);
    code = replace(code, '\n  dragonFaces.updateMotion(portraitArtwork, dragonMotion, layout.rect);',
      '\n  if (pendingFace || !dragonFaces.canvas.hidden) commitMotion(compositeFace);');
    // White clothes have their own fitted tear layer. If the fitted art
    // fails to load, prepare the general fallback before publishing the pose.
    code = replace(code, 'eyelids.decode(), hands.decode(), eyes.prepareSad()', 'eyelids.decode(), hands.decode()');
    code = replace(code, '    const raw = await loadDragonPortrait(asset, outfit);', `    const sad = outfit.id !== 'white' && !eyes.sadOriginal ? eyes.prepareSad() : null;
    const raw = await loadDragonPortrait(asset, outfit);
    if (!raw.whiteBlink && !eyes.sadOriginal) await (sad ?? eyes.prepareSad());`);
  }
  if (path === 'src/renderer/dragon-portrait.js') {
    // Keep rapid outfit switches warm. Retain only the most recently used
    // source after switching settles, without invalidating a live canvas.
    code = replace(code, 'let foreground;', `let foreground;
let trimTimer;
function trimAfterSwitch(preview) {
  if (preview) return;
  clearTimeout(trimTimer);
  if (portraits.size < 2 && !foreground) return;
  trimTimer = setTimeout(() => {
    if (loadingPortraits.size) return;
    while (portraits.size > 1) portraits.delete(portraits.keys().next().value);
    foreground = null;
  }, 8000);
}`);
    code = replace(code, '    portraits.set(key, cached);', '    portraits.set(key, cached);\n    trimAfterSwitch(preview);');
    code = replace(code, '    portraits.set(key, canvas);', '    portraits.set(key, canvas);\n    trimAfterSwitch(preview);');
  }
  return code;
}
