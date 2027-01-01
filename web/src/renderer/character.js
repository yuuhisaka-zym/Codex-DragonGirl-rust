import { requestMotionFrame, cancelMotionFrame, commitMotion } from './motion-frame.js';
import { t } from '../shared/i18n.js';
import { translateDocument } from './i18n-dom.js';
import { SoundEngine } from './audio.js';
import { PressSpring } from '../shared/spring.js';
import { imagePoint, opaqueAt } from '../shared/hit-test.js';
import { EyeTracker } from './eyes.js';
import { DragonMotion } from './dragon-motion.js';
import { DragonFaces } from './dragon-expressions.js';
import { FlipMotion } from '../shared/facing.js';
import { characterByAsset, isDragonAsset } from '../shared/characters.js';
import { EYE_ARTWORK } from '../shared/gaze.js';
import { isDragonFace } from '../shared/expression.js';
import { DRAGON_PRAYER_EYES, dragonEyeTone, dragonOutfit } from '../shared/dragon-gear.js';
import { loadDragonPortrait, tintedDragonPortrait, tintDragonEyes } from './dragon-portrait.js';
import { DOULONG, equippedDragonCos, roleHornsVisible } from '../shared/dragon-cos.js';
import { createPrayerPortrait } from './white-blink.js';

// 将短过渡计入原来的祈祷时长，中间停留在定稿姿势。
const PRAYER_DURATION = 2400;
const PRAYER_ENTER = 360;
const PRAYER_EXIT = 320;
// 原装发型共用图集首行的闭眼与半闭眼两帧。
const PRAYER_EYE_AREA = [319, 602, 718, 273];
const bridge = window.dragonGirl;
const nativeInput = typeof bridge.onNativeGesture === 'function';
const stage = document.getElementById('stage');
const character = document.getElementById('character');
const portraitSlot = document.getElementById('portrait-slot');
const prayerPortrait = document.getElementById('prayer-portrait');
const prayerHalf = document.getElementById('prayer-half');
const prayerHands = document.getElementById('prayer-hands');
const dragonMotion = new DragonMotion(document.getElementById('dragon-motion'), paintCharacter);
const faceCanvas = document.getElementById('dragon-expression');
const dragonFaces = new DragonFaces(faceCanvas);
const eyes = new EyeTracker(character, paintBodyPose, { onFace: paintDragonFace });
const spring = new PressSpring();
const flip = new FlipMotion();
const sound = new SoundEngine();
window.__soundEngine = sound;
let layout;
let assetLoading;
// 用序号识别仍在解码的预览，后续表情或手势可以作废它。
let expressionRequest = 0;
let preparingFace = null;
let decodedPortrait;
let portraitArtwork;
let paintedAsset;
let paintedKey;
let mask;
let activePointer = null;
let animation = 0;
let previousTime = 0;
let pose = spring.pose();
let bodyPose = { translateX: 0, translateY: 0, angle: 0 };
let renderedPose = pose;
let lastCursor = null;
let lastInteractive = null;
let prayerReady = false;
let prayerEyes;
let prayerVariant;
let actionsInitialized = false;
let originalActions;
let prayerTone;
let fittedPrayer;
let prayerProgress = null;
let prayerFrame = 0;
let prayerTimer = 0;

// 从原图读取一次透明度，不按白色抠图，因此白发、衣服和眼睛高光都能正常响应。
function buildAlphaMask(image) {
  // 在独立画布取样，避免读取显示画布切换其渲染路径，影响半透明描边。
  const canvas = document.createElement('canvas');
  canvas.width = image.naturalWidth ?? image.width;
  canvas.height = image.naturalHeight ?? image.height;
  const context = canvas.getContext('2d', { willReadFrequently: true });
  context.drawImage(image, 0, 0);
  const rgba = context.getImageData(0, 0, canvas.width, canvas.height).data;
  const alpha = new Uint8Array(canvas.width * canvas.height);
  for (let index = 0; index < alpha.length; index += 1) alpha[index] = rgba[index * 4 + 3];
  if (!alpha.some((value) => value > 24) || !alpha.some((value) => value === 0))
    throw new Error(t('character.image-must-contain-visible-pixels-and-a'));
  return { width: canvas.width, height: canvas.height, alpha };
}

// 先还原角色整体姿态，再读取局部动画或原画的透明度，发梢和耳尖的点击范围跟随轮廓。
function isCharacterHit(point) {
  if (nativeInput || !layout || !point) return false;
  const imageLocation = imagePoint(point, layout.rect, renderedPose);
  return dragonMotion.hit(imageLocation) ?? opaqueAt(mask, imageLocation);
}

// 只更新命中而不重新计算视线目标，身体每帧移动不会形成鼠标追逐的反馈循环。
function updateInteractive() {
  if (nativeInput) return;
  const enabled = layout?.visible !== false && (activePointer !== null || isCharacterHit(lastCursor));
  if (enabled === lastInteractive) return;
  lastInteractive = enabled;
  bridge.interactive(enabled);
}

// 只有真实鼠标消息改变目标，原生输入状态仍只在命中变化时切换。
function routeCursor(point) {
  lastCursor = point;
  if (point) {
    eyes.follow(point);
  }
  updateInteractive();
}

// 预先解码祈祷动作所需的双手和眼睑。
async function loadOriginalActions() {
  const eyelids = new Image();
  eyelids.src = new URL('../../' + DRAGON_PRAYER_EYES, import.meta.url).href;
  const hands = new Image();
  hands.src = new URL('../../assets/characters/codex-dragon-girl-prayer-hands.png', import.meta.url).href;
  const decoded = await Promise.allSettled([eyelids.decode(), hands.decode()]);
  const ready = decoded.every(({ status }) => status === 'fulfilled')
    && eyelids.naturalWidth === PRAYER_EYE_AREA[2] * 2 && eyelids.naturalHeight === PRAYER_EYE_AREA[3] * 2
    && hands.naturalWidth === EYE_ARTWORK.width && hands.naturalHeight === EYE_ARTWORK.height;
  if (!ready) console.warn('无法加载祈祷表情素材');
  return { eyelids, hands, ready };
}

// 只在已解码的内置龙娘可见时播放，按压、换图或关闭动态表情都会结束预览。
function canPray() {
  return prayerReady && isDragonAsset(layout?.asset) && paintedAsset === layout.asset
    && layout.visible !== false && !document.hidden && activePointer === null
    && layout.appearance?.settings?.expressionsEnabled !== false;
}

// 集中取消待机计时和过渡帧，连选时直接接上当前动作进度。
function clearPrayerTiming() {
  clearTimeout(prayerTimer);
  cancelMotionFrame(prayerFrame);
  prayerTimer = prayerFrame = 0;
}

// 清除图层和动作，恢复原画、视线和后续表情的控制权。
function stopPrayer() {
  if (prayerProgress === null) return;
  clearPrayerTiming();
  prayerProgress = null;
  fittedPrayer = undefined;
  prayerPortrait.hidden = true;
  prayerHalf.hidden = true;
  prayerHands.hidden = true;
  character.removeAttribute('data-coding-prayer');
  // The next prayer reconstructs both layers from the active outfit.
  prayerPortrait.width = prayerHalf.width = 0;
  delete character.dataset.expression;
}

// 白衣先合成立绘，再按屏幕实际像素缩小。合掌停留时只更新手部与光效。
function paintPrayer(progress) {
  prayerProgress = progress;
  // 豆龙原画已有捧碗的双手，祈祷时保留捧碗姿势和闭眼动作。
  prayerHands.hidden = portraitArtwork?.dataset.cos === DOULONG.id;
  const closed = progress >= 0.42;
  // 光随抬手出现，放手时一起淡出，合掌期间由样式驱动光束。
  character.style.setProperty('--prayer-energy-opacity', String(progress));
  if (portraitArtwork?.whiteBlink) {
    const closure = Math.min(1, progress / .42);
    const width = Math.max(1, Math.round(layout.rect.width * window.devicePixelRatio));
    const height = Math.max(1, Math.round(layout.rect.height * window.devicePixelRatio));
    if (closure > 0) {
      if (fittedPrayer?.image !== portraitArtwork || prayerPortrait.width !== width || prayerPortrait.height !== height) {
        prayerPortrait.width = width;
        prayerPortrait.height = height;
        prayerPortrait.dataset.composite = '';
        fittedPrayer = { image: portraitArtwork, paint: createPrayerPortrait(portraitArtwork, prayerPortrait, EYE_ARTWORK.eyes) };
        prayerTone = undefined;
      }
      if (closure !== fittedPrayer.fraction) fittedPrayer.paint(closure);
      fittedPrayer.fraction = closure;
    }
    prayerHalf.hidden = true;
    prayerPortrait.hidden = closure === 0;
  } else {
    if (progress >= .12) preparePrayerFrames(prayerVariant);
    prayerHalf.toggleAttribute('hidden', progress < 0.12 || closed);
    prayerPortrait.toggleAttribute('hidden', !closed);
  }
  const lift = Math.max(0, (progress - 0.12) / 0.88);
  prayerHands.style.setProperty('--prayer-hands-offset', `${19 * (1 - lift)}%`);
}

// 只在抬手和放手时请求动画帧，合掌停留期间只保留一次计时。
function transitionPrayer(target) {
  clearPrayerTiming();
  // 短合掌可中途转入祷文，放手时则沿用本次光效直到淡出。
  if (target === 1) character.toggleAttribute('data-coding-prayer', !!layout.praying);
  const from = prayerProgress;
  const started = performance.now();
  const duration = (target === 1 ? PRAYER_ENTER : PRAYER_EXIT) * Math.abs(target - from);
  // 按经过时间插值，途中关闭动画反馈时直接落到目标姿势。
  function step(time) {
    if (!canPray()) {
      stopPrayer();
      configureEyes();
      return;
    }
    const animated = layout.appearance?.settings?.motion !== false;
    const amount = animated && duration > 0 ? Math.max(0, (time - started) / duration) : 1;
    if (amount < 1) {
      const eased = amount * amount * (3 - 2 * amount);
      paintPrayer(from + (target - from) * eased);
      prayerFrame = requestMotionFrame(step);
    } else if (target === 1) {
      paintPrayer(1);
      prayerFrame = 0;
      // 表情预览按原时长结束；祈祷式编程由气泡打完或收起时解除合掌。
      if (!layout.praying) {
        const hold = animated ? PRAYER_DURATION - PRAYER_ENTER - PRAYER_EXIT : PRAYER_DURATION;
        prayerTimer = setTimeout(() => transitionPrayer(0), hold);
      }
    } else {
      stopPrayer();
      configureEyes();
    }
  }
  step(started);
}

// 接管祈祷眼区，连续触发时从当前姿势进入，结束后恢复自然眨眼。
function showPrayer() {
  if (!canPray()) return;
  if (prayerProgress === null) {
    // 合掌时冻结待机局部动作，由独立的手部和眼睑接管。
    prayerProgress = 0;
    dragonMotion.reset();
    eyes.reset();
    character.dataset.expression = 'prayer';
  }
  transitionPrayer(1);
}

// 拖动、祈祷和换图时收起局部动作，呼吸与发梢由动画反馈开关控制。
function configureDragonMotion(nativeResolution = !!pendingFace || !dragonFaces.canvas.hidden) {
  const dragging = activePointer !== null && stage.dataset.gesture === 'dragging';
  const blocked = paintedAsset !== layout.asset || prayerProgress !== null || dragging;
  dragonMotion.configure(portraitArtwork, layout, blocked, activePointer !== null, nativeResolution);
}

// 眼神和收耳在同一帧合成，结束或切换表情时交回待机姿态。
let pendingFace;
function compositeFace() {
  const next = pendingFace;
  pendingFace = null;
  if (next) dragonFaces.paint(portraitArtwork, dragonMotion, next.name, next.amount, next.elapsed, layout.rect);
  else dragonFaces.updateMotion(portraitArtwork, dragonMotion, layout.rect);
}

function paintDragonFace(name, amount, elapsed, frame) {
  if (!name || amount <= 0) {
    if (!pendingFace && dragonFaces.canvas.hidden) return;
    pendingFace = null;
    dragonMotion.setHeartTuck(0);
    dragonFaces.reset();
    configureDragonMotion();
    return;
  }
  if (dragonFaces.canvas.hidden) configureDragonMotion(true);
  dragonMotion.setHeartTuck(frame.tuck ?? 0);
  pendingFace = { name, amount, elapsed };
  commitMotion(compositeFace);
}

function gesturePose() {
  const scaleY = pose.scaleY;
  return { ...pose, scaleX: pose.scaleX * flip.value, scaleY, translateY: 0 };
}

// 目标依据固定锚点和按压姿态计算，身体跟随的微小位移不反过来改变目标方向。
function configureEyes() {
  if (!layout || !decodedPortrait) return;
  if (prayerProgress !== null) {
    if (canPray()) return;
    stopPrayer();
  }
  // 换回龙娘原画或重新允许动态表情时，仍在打字才补上合掌姿势。
  if (layout.praying && canPray()) {
    showPrayer();
    return;
  }
  configureDragonMotion();
  const pressed = activePointer !== null;
  const gazePose = gesturePose();
  // 解码完成以前保留上一张立绘，等新画面提交后再让眼区动作接管。
  if (paintedAsset === layout.asset) eyes.configure(portraitArtwork, layout, gazePose, pressed);
  else eyes.reset();
}

// 原画地址决定发型，服饰决定轮廓，瞳色决定虹膜。启动和热切换使用同一个绘制标识。
function portraitRequest(model) {
  const settings = model.appearance?.settings;
  const outfit = isDragonAsset(model.asset) ? dragonOutfit(settings?.dragonOutfitId) : null;
  const role = outfit && equippedDragonCos(settings);
  const tone = outfit && !role ? dragonEyeTone(settings) : null;
  const dragonCosId = role?.id ?? 'none';
  const dragonHornsVisible = roleHornsVisible(role, settings?.dragonHornsVisible);
  const key = [model.asset, outfit?.id, tone, dragonCosId, dragonHornsVisible].join('|');
  return { outfit, tone, dragonCosId, dragonHornsVisible, key };
}

async function preparePortrait(asset, { outfit, dragonCosId, dragonHornsVisible }) {
  if (outfit) {
    originalActions ??= loadOriginalActions();
    const sad = dragonCosId === 'none' && outfit.id !== 'white' && !eyes.sadOriginal ? eyes.prepareSad() : null;
    const raw = await loadDragonPortrait(asset, outfit, { dragonCosId, dragonHornsVisible });
    if (!raw.whiteBlink && !eyes.sadOriginal) await (sad ?? eyes.prepareSad());
    return { raw, actions: await originalActions };
  }
  const raw = new Image();
  raw.src = asset;
  await raw.decode();
  return { raw };
}

// 新衣的透明轮廓用于鼠标命中，视线与表情继续从对应角色的原画取样。
function displayPortrait({ raw, actions }, model, { key, outfit, tone, dragonCosId, dragonHornsVisible }) {
  const { asset } = model;
  const outfitId = outfit?.id;
  const nextMask = !nativeInput && (!mask || raw !== decodedPortrait) ? buildAlphaMask(raw) : mask;
  const image = tintedDragonPortrait(raw, tone);
  image.id = 'portrait';
  image.dataset.asset = asset;
  if (outfitId) image.dataset.outfit = outfitId;
  if (outfit) {
    if (!actionsInitialized) initializeDragonActions(actions);
    image.dataset.cos = dragonCosId;
    image.dataset.horns = dragonHornsVisible ? 'show' : 'hide';
    image.dataset.tone = tone ?? 'original';
    image.setAttribute('aria-hidden', 'true');
  } else {
    const definition = characterByAsset(asset);
    image.alt = definition ? t('character.desktop-companion', { 0: definition.name }) : t('character.custom-desktop-companion');
    image.draggable = false;
  }
  portraitSlot.replaceChildren(image);
  decodedPortrait = raw;
  portraitArtwork = image;
  paintedAsset = asset;
  if (outfit && prayerReady && !image.whiteBlink) {
    fittedPrayer = undefined;
    prayerVariant = tone;
  }
  paintedKey = key;
  mask = nextMask;
  if (prayerProgress !== null) paintPrayer(prayerProgress);
}

function initializeDragonActions(assets) {
  expressionRequest++;
  stopPrayer();
  eyes.reset();
  dragonFaces.reset();
  prayerEyes = assets.eyelids;
  const { hands } = assets;
  hands.alt = '';
  hands.draggable = false;
  prayerHands.replaceChildren(hands);
  prayerReady = assets.ready;
  prayerTone = undefined;
  actionsInitialized = true;
}

// 仅复制两只眼睛附近的不透明像素，让当前刘海、帽饰、领口自然露出。
function paintPrayerEyes(canvas, column, tone) {
  const context = canvas.getContext('2d', { willReadFrequently: true });
  const [, , width, height] = PRAYER_EYE_AREA;
  context.clearRect(...PRAYER_EYE_AREA);
  context.drawImage(prayerEyes, column * width, 0, width, height, ...PRAYER_EYE_AREA);
  tintDragonEyes(context, tone);
}

// 初始化两帧，只调瞳色时重画仍露出虹膜的半闭帧。
function preparePrayerFrames(tone) {
  if (prayerPortrait.hasAttribute('data-composite') || prayerPortrait.width !== EYE_ARTWORK.width) {
    delete prayerPortrait.dataset.composite;
    for (const canvas of [prayerPortrait, prayerHalf]) {
      canvas.width = EYE_ARTWORK.width;
      canvas.height = EYE_ARTWORK.height;
    }
    prayerTone = undefined;
  }
  if (prayerTone === undefined) paintPrayerEyes(prayerPortrait, 0, null);
  if (prayerTone !== tone) paintPrayerEyes(prayerHalf, 1, tone);
  prayerTone = tone;
}

// 只提交最后一次解码请求，在调色和读取命中图以前丢弃过期结果。
async function loadPortrait(model, request) {
  assetLoading = request;
  try {
    const picture = await preparePortrait(model.asset, request);
    if (assetLoading !== request) return;
    // 角色刚切换时，手动预览可能先于动作素材到达。只接续本次请求里最后一次有效预览。
    const pending = request.expression;
    const resume = pending && pending.sequence === expressionRequest;
    displayPortrait(picture, model, request);
    configureEyes();
    paintCharacter();
    routeCursor(lastCursor);
    if (resume) void showExpression(pending.message);
  } catch {
    if (assetLoading === request) bridge.assetError();
  } finally {
    if (assetLoading === request) assetLoading = null;
  }
}

// 布局变化不重建元素或手势监听，拖动中的指针捕获不会因此失效。
function applyLayout(model) {
  const wasPraying = !!layout?.praying;
  // 桌宠按应用内的各项开关播放动作，系统的减少动态效果偏好只影响界面过渡。
  const motion = model.appearance?.settings?.motion !== false;
  const immediate = !layout || model.visible === false || document.hidden || model.asset !== layout.asset || !motion;
  // 隐藏、换角色和祈祷都会作废还在解码的预览，恢复后不重播旧请求。
  if (model.asset !== layout?.asset || model.visible === false || document.hidden || model.praying
    || model.appearance?.settings?.expressionsEnabled === false) expressionRequest += 1;
  layout = model;
  if (model.visible === false || document.hidden) finishPointer(null, true);
  const request = portraitRequest(model);
  // 同步控制合掌光束和任务完成时的光晕动画。
  character.toggleAttribute('data-motion', motion);
  // 正在预览时开启祷文会延长停留，打完则从当前动作进度放下双手。
  if (prayerProgress !== null && wasPraying !== !!model.praying && canPray())
    transitionPrayer(model.praying ? 1 : 0);
  flip.setFlipped(model.flipped ?? !!model.appearance?.settings?.flip, immediate);
  if (model.appearance?.settings) sound.configure(model.appearance.settings);
  stage.dataset.status = model.appearance?.status || 'idle';
  const definition = characterByAsset(model.asset);
  stage.setAttribute('aria-label', t('character.drag-to-move-click-to-talk-or', { 0: definition?.name || t('character.desktop-companion-2') }));
  if (paintedKey === request.key) assetLoading = null;
  else if (assetLoading?.key !== request.key) void loadPortrait(model, request);
  paintPose(pose);
  character.style.left = `${model.rect.x}px`;
  character.style.top = `${model.rect.y}px`;
  character.style.width = `${model.rect.width}px`;
  character.style.height = `${model.rect.height}px`;
  if (prayerProgress !== null && portraitArtwork?.whiteBlink) paintPrayer(prayerProgress);
  routeCursor(lastCursor);
  if (!flip.settled || (animation && immediate)) wakeSpring();
}

// 呼吸让整张原画轻轻起伏，头脸和脖子的比例保持不变；命中与绘制共用这个姿态。
function paintCharacter() {
  if (!layout) return;
  if (pendingFace || !dragonFaces.canvas.hidden) commitMotion(compositeFace);
  // 身体轻摆、脸部图层与透明点击区域共用同一变换。
  renderedPose = gesturePose();
  renderedPose.translateX = bodyPose.translateX;
  renderedPose.translateY = bodyPose.translateY - layout.rect.height * dragonMotion.breath;
  renderedPose.angle = pose.angle + bodyPose.angle;
  const flipping = String(!flip.settled);
  if (character.dataset.flipping !== flipping) character.dataset.flipping = flipping;
  character.style.transform = `translate(${renderedPose.translateX}px, ${renderedPose.translateY}px) rotate(${renderedPose.angle}deg) scale(${renderedPose.scaleX}, ${renderedPose.scaleY})`;
  updateInteractive();
}

// 把身体方向传给耳朵和头发作延迟跟随，镜像只改变头发的原画方向。
function paintBodyPose(next, direction = 0, held = false) {
  dragonMotion.setBreathPaused(held);
  dragonMotion.follow(direction, flip.value < 0);
  // 表情暂停身体且姿态未变时，不重复写入变换或检查鼠标命中。
  if (next.translateX === bodyPose.translateX && next.translateY === bodyPose.translateY && next.angle === bodyPose.angle) return;
  bodyPose = next;
  paintCharacter();
}

// 按压弹簧更新后重新校准视线，但身体动画自身不触发这一步。
function paintPose(next) {
  pose = next;
  configureEyes();
  paintCharacter();
}

// 动画静止后停止 requestAnimationFrame，桌宠闲置时不维持空转的动画循环。
function animate(time) {
  const seconds = Math.max(0, (time - previousTime) / 1000);
  flip.step(seconds);
  const next = spring.step(seconds);
  previousTime = time;
  paintPose(next);
  animation = next.settled && flip.settled ? 0 : requestMotionFrame(animate);
}

// 连点沿用弹簧当前速度，隐藏或关闭动画反馈时清除按压和回弹。
function wakeSpring() {
  if (layout?.visible === false || document.hidden || layout?.appearance?.settings?.motion === false) {
    cancelMotionFrame(animation);
    animation = 0;
    flip.finish();
    spring.reset();
    paintPose(spring.pose());
    return;
  }
  if (animation) return;
  previousTime = performance.now();
  animation = requestMotionFrame(animate);
}

// 使用屏幕坐标发送位移，原生窗口移动不会改变手势的起点。
function screenPoint(event) {
  return { x: event.screenX, y: event.screenY };
}

// 仅左键按到实际可见像素才开始手势，透明处的点击留给底下的应用。
function beginPointer(event) {
  if (
    event.button !== 0 ||
    activePointer !== null ||
    !isCharacterHit({ x: event.clientX, y: event.clientY })
  )
    return;
  event.preventDefault();
  stage.setPointerCapture(event.pointerId);
  pressCharacter(event);
}

function pressCharacter(event) {
  expressionRequest += 1;
  activePointer = event.pointerId;
  stage.dataset.gesture = 'pressed';
  spring.press(((event.clientX - layout.rect.x) / layout.rect.width) * 2 - 1);
  wakeSpring();
  void sound.play('press');
  bridge.beginGesture(screenPoint(event));
  routeCursor({ x: event.clientX, y: event.clientY });
}

// 捕获期间即使鼠标移出角色，也继续发送移动直到松手或取消。
function movePointer(event) {
  routeCursor({ x: event.clientX, y: event.clientY });
  if (activePointer === event.pointerId) bridge.moveGesture(screenPoint(event));
}

// 释放捕获前先清除活动标记，避免 lostpointercapture 把正常松手误判为取消。
function finishPointer(event, cancelled, notify = true) {
  if (activePointer === null || (event && event.pointerId !== activePointer)) return;
  const pointer = activePointer;
  activePointer = null;
  if (stage.hasPointerCapture(pointer)) stage.releasePointerCapture(pointer);
  if (cancelled || stage.dataset.gesture === 'dragging') sound.cancelInteraction();
  else void sound.play('release');
  stage.dataset.gesture = 'idle';
  spring.release();
  wakeSpring();
  if (notify) {
    if (cancelled) bridge.cancelGesture();
    else bridge.endGesture(screenPoint(event));
  }
  routeCursor(lastCursor);
}

// 局部表情只对可见的内置龙娘开放，解码前后都检查当前角色和手势。
function canPreviewDragonFace() {
  return isDragonAsset(layout?.asset) && paintedAsset === layout.asset
    && layout.visible !== false && !document.hidden && !layout.praying && activePointer === null
    && layout.appearance?.settings?.expressionsEnabled !== false;
}

// 短表情可互相接替；读祷文时保留合掌，后台任务不能打断。
async function showExpression(message) {
  const request = ++expressionRequest;
  if (layout.praying) return;
  // 切换角色或服装期间不在旧立绘上播放新动作。后续换装会自然丢弃过期请求。
  if (assetLoading && assetLoading.key !== paintedKey) {
    assetLoading.expression = { message, sequence: request };
    return;
  }
  const name = typeof message === 'string' ? message : message?.name;
  if (name === 'prayer') {
    showPrayer();
    return;
  }
  if (isDragonFace(name)) {
    if (!canPreviewDragonFace()) return;
    if (!dragonFaces.canPlay(name)) {
      preparingFace = request;
      try {
        if (!(await dragonFaces.prepare(name)) || request !== expressionRequest || !canPreviewDragonFace()) return;
      } finally {
        if (preparingFace === request) preparingFace = null;
      }
    }
  } else if (name !== 'happy' && name !== 'sad') return;
  stopPrayer();
  configureEyes();
  eyes.showExpression(name, { source: message?.source });
}

// 命中图先于窗口 ready 信号建立，启动时也不会短暂拦截透明区域。
async function start() {
  const model = await bridge.bootstrap();
  translateDocument();
  const request = portraitRequest(model);
  const picture = await preparePortrait(model.asset, request);
  displayPortrait(picture, model, request);
  applyLayout(model);
  stage.dataset.gesture = 'idle';
  let cueTimer;
  bridge.onSound((event, cue = event) => {
    clearTimeout(cueTimer);
    stage.dataset.cue = cue;
    cueTimer = setTimeout(() => delete stage.dataset.cue, 900);
    void sound.play(event);
  });
  bridge.onExpression(showExpression);
  // 手动修复后立即重新读取原声，不依赖其他布局或设置变化才能恢复播放。
  bridge.onAudioReady(() => {
    void sound.recheckLibrary();
  });
  bridge.onLayout(applyLayout);
  bridge.onCursor(routeCursor);
  // 主进程确认是轻戳后才让耳尖和发梢回弹，拖拽不会误触。
  bridge.onPoke(() => {
    configureDragonMotion();
    dragonMotion.poke();
  });
  bridge.onInputState((enabled) => {
    lastInteractive = enabled;
  });
  bridge.onDragging((dragging) => {
    // 快速松手或切换宿主后，主进程发来的拖动通知可能晚于本地的释放。
    if (activePointer === null) {
      stage.dataset.gesture = 'idle';
      return;
    }
    if (dragging) {
      sound.cancelInteraction();
      stage.dataset.gesture = 'dragging';
      spring.release();
      wakeSpring();
    }
  });
  bridge.onNativeGesture?.(({phase,x,y}) => {
    if (phase === 'press' && activePointer === null) {
      pressCharacter({pointerId:0,clientX:x,clientY:y,screenX:0,screenY:0});
      // WebView2 can deliver both edges before its next animation frame.
      // Give the same spring a short head start. Release keeps its velocity.
      if (layout.visible !== false && !document.hidden && layout.appearance?.settings?.motion !== false)
        paintPose(spring.step(0.05));
    } else if (phase !== 'press') finishPointer(null,phase !== 'release',false);
  });
  bridge.onCancelled(() => finishPointer(null, true, false));
  stage.addEventListener('pointerdown', beginPointer);
  stage.addEventListener('pointermove', movePointer);
  stage.addEventListener('pointerup', (event) => finishPointer(event, false));
  stage.addEventListener('pointercancel', (event) => finishPointer(event, true));
  stage.addEventListener('lostpointercapture', (event) => finishPointer(event, true));
  stage.addEventListener('pointerleave', () => {
    // 离开只释放点击命中，视线继续等待全局鼠标坐标，不误看向窗口左上角。
    if (activePointer === null) routeCursor(null);
  });
  stage.addEventListener('contextmenu', (event) => {
    event.preventDefault();
    // 右键菜单使用本次事件的屏幕坐标，不依赖透明窗口缓存的旧鼠标位置。
    if (isCharacterHit({ x: event.clientX, y: event.clientY })) {
      configureEyes();
      bridge.menu(screenPoint(event));
    }
  });
  window.addEventListener('blur', () => finishPointer(null, true));
  // 窗口隐藏时同步结束翻转，重新显示不从一半继续播放。
  document.addEventListener('visibilitychange', () => applyLayout(layout));
  window.addEventListener('pagehide', () => {
    expressionRequest += 1;
    cancelMotionFrame(animation);
    animation = 0;
    flip.finish();
    stopPrayer();
    dragonFaces.reset();
    dragonMotion.reset();
    eyes.reset();
  });
  bridge.ready();
}

// 命中图失败时隐藏挂件并报告错误，禁止退化成一块吞掉鼠标的白色矩形。
start().catch((error) => {
  console.error('龙娘素材初始化失败：', error);
  bridge.assetError();
});
