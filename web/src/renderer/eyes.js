import { requestMotionFrame, cancelMotionFrame, dragonFrameDue } from './motion-frame.js';
import { EYE_ARTWORK, eyeTrackingEnabled, eyeWarpWeight, gazeTarget, stepGaze, bodyFollowPose } from '../shared/gaze.js';
import { isDragonAsset } from '../shared/characters.js';
import { BLINK_DURATION, blinkAmount, nextBlinkDelay, blinkColumn, blinkSourceY, blinkSkinCoverage } from '../shared/blink.js';
import { dragonFaceFrame, happyFrame, isDragonFace } from '../shared/expression.js';
import { EyeSparkles } from './expression.js';
import { SAD_TEAR_X, sadFrame, sadEyeWeight, sadBodyPose } from '../shared/sad.js';
import { SadEyes, loadSadArtwork } from './sad.js';
import { tintedDragonPortrait } from './dragon-portrait.js';
import { dragonEyeTone } from '../shared/dragon-gear.js';
import { prepareWhiteBlink, whiteEyeResolution } from './white-blink.js';

// 表情画布交回待机后留一个短拍，再从同一姿态恢复跟随和呼吸。
const PREVIEW_REST_MS = 180;

// 给脸线旁的权重留一段连续过渡，避免固定和移动区域之间出现硬边。
function smoothEdge(value) {
  const t = Math.max(0, Math.min(1, value));
  return t * t * (3 - 2 * t);
}

// 每行沿原画脸线插值，保持相邻扫描行的过渡位置连续。
function faceEdgeAt(edge, y) {
  let next = 1;
  while (next < edge.length - 1 && y > edge[next][0]) next += 1;
  const [top, start] = edge[next - 1], [bottom, end] = edge[next];
  return start + (y - top) * (end - start) / (bottom - top);
}

// 独立缓存带眼睑素材的睁眼视线，静态颜色和透明度只写一次，保留原来的双精度权重。
function prepareOpenGaze({ context, width, height, source, eye, pixels, weights }) {
  const image = context.createImageData(width, height);
  const start = new Uint16Array(height).fill(width);
  const end = new Uint16Array(height);
  for (const pos of pixels) {
    const index = pos * 4, gazeWeight = weights[pos];
    const x = pos % width, y = Math.floor(pos / width);
    if (eye.fixedFaceEdge && !gazeWeight) continue;
    if (gazeWeight) {
      start[y] = Math.min(start[y], x);
      end[y] = Math.max(end[y], x + 1);
    }
    for (let channel = 0; channel < 3; channel++) image.data[index + channel] = source[index + channel];
    image.data[index + 3] = 255;
  }
  return { image, weights, start, end };
}

// 仅在每行会移动的区间做双线性采样，表情与眨眼使用独立缓冲区。
function paintOpenGaze(patch, dx, dy) {
  const { source, width, height, foreground } = patch;
  const { weights, image, start, end } = patch.openGaze ??= prepareOpenGaze(patch);
  const target = image.data;
  const stride = width * 4;
  for (let y = 0; y < height; y++) {
    for (let x = start[y], pos = y * width + x; x < end[y]; x++, pos++) {
      const w = weights[pos];
      if (w === 0) continue;
      const sx = Math.max(0, Math.min(width - 1, x - dx * w));
      const sy = Math.max(0, Math.min(height - 1, y - dy * w));
      const ix = Math.min(width - 2, Math.floor(sx)), fx = sx - ix;
      const iy = Math.min(height - 2, Math.floor(sy)), fy = sy - iy;
      const at = iy * width + ix;
      const top = at * 4, bottom = top + stride, index = pos * 4;
      const contribution = foreground ? (foreground[at] >= 0.5 ? 0 : 1 - foreground[pos]) : 1;
      for (let c = 0; c < 3; c++) {
        const value = (source[top + c] * (1 - fx) + source[top + 4 + c] * fx) * (1 - fy)
          + (source[bottom + c] * (1 - fx) + source[bottom + 4 + c] * fx) * fy;
        const original = source[index + c];
        target[index + c] = original + (value - original) * contribution;
      }
    }
  }
  patch.context.putImageData(image, 0, 0);
}

// 按角色标定绘制视线与眨眼，支持整眼联动和固定眼眶的小幅虹膜活动。
export class EyeTracker {
  // 两块小画布跟随角色共同缩放和翻转，所有输入仍由原来的透明命中图处理。
  constructor(character, onBodyPose = () => {}, options = {}) {
    this.character = character;
    this.onBodyPose = onBodyPose;
    this.artwork = options.artwork || EYE_ARTWORK;
    this.asset = options.asset;
    this.className = options.className || 'eye-layer';
    this.nativeResolution = options.nativeResolution === true;
    this.supportsExpressions = options.expressions !== false;
    this.onFace = options.onFace;
    this.onBlink = options.onBlink;
    // 独立眼皮的角色把表情画在上层，眼区画布只随瞳孔朝向变化。
    this.gazeOnly = Boolean(this.onBlink && !this.supportsExpressions);
    this.supportsBodyFollow = options.bodyFollow !== false;
    this.foregroundMask = options.foregroundMask || null;
    this.gazeMask = options.gazeMask || null;
    this.skinSample = options.skinSample || [640, 800, 20, 20];
    this.patches = [];
    this.point = null;
    this.current = { x: 0, y: 0 };
    this.target = { x: 0, y: 0 };
    this.body = { x: 0, y: 0 };
    this.frame = 0;
    this.enabled = false;
    this.blink = 0;
    this.blinkStarted = null;
    this.blinkTimer = 0;
    this.expression = { amount: 0, hop: 0 };
    this.expressionTime = 0;
    this.expressionStarted = null;
    this.expressionTimer = 0;
    this.expressionFrom = { amount: 0, hop: 0 };
    this.expressionName = null;
    this.expressionPreview = false;
    this.previewRestUntil = 0;
    this.dragonFace = false;
  }

  // ready 前准备含泪素材，加载失败时仍可使用原画、跟随、眨眼与开心效果。
  async prepareSad() {
    try {
      this.sadOriginal = await loadSadArtwork();
      return true;
    } catch {
      console.warn('伤心表情素材暂不可用');
      return false;
    }
  }

  // 内置角色在可见且素材解码完成后，按视线、眨眼和表情各自的开关启用眼区。
  configure(image, model, pose, pressed = false) {
    this.rect = model.rect;
    // 翻转只改变素材朝向，身体保留屏幕上的倾斜方向，再平滑跟随新的局部目标。
    if (this.pose && (this.pose.scaleX < 0) !== (pose.scaleX < 0)) this.body.x *= -1;
    this.pose = pose;
    const settings = model.appearance?.settings || {};
    // 其它角色的独立眨眼与拖拽交互沿用屏幕帧率。
    this.frameMode = !pressed && isDragonAsset(model.asset) ? settings.dragonFrameRate : 'native';
    const expressionsEnabled = this.supportsExpressions && settings.expressionsEnabled !== false;
    const featuresEnabled = settings.eyeTracking !== false || settings.blinkEnabled !== false || expressionsEnabled;
    const matchingAsset = this.asset ? model.asset === this.asset : isDragonAsset(model.asset);
    this.enabled = featuresEnabled && matchingAsset
      && model.visible !== false && !document.hidden && (!image.src || image.src === model.asset || image.dataset?.asset === model.asset)
      && (image.naturalWidth ?? image.width) === this.artwork.width
      && (image.naturalHeight ?? image.height) === this.artwork.height;
    if (!this.enabled) {
      this.reset();
      return;
    }
    // 拖拽或按压期间身体平滑回正，关闭动画反馈则即时回正；眼睛继续跟随。
    let redraw = false;
    this.expressionAllowed = expressionsEnabled && !pressed;
    this.expressionMotion = settings.motion !== false;
    if (!this.expressionAllowed) {
      redraw = this.expression.amount > 0;
      this.cancelExpression();
    }
    this.trackingEnabled = eyeTrackingEnabled(model.asset, settings);
    if (!this.trackingEnabled) {
      redraw ||= this.current.x !== 0 || this.current.y !== 0;
      this.current = { x: 0, y: 0 };
      this.target = { x: 0, y: 0 };
    }
    this.bodyEnabled = this.supportsBodyFollow && this.trackingEnabled && settings.motion !== false && !pressed;
    if (!this.trackingEnabled || settings.motion === false) this.body = { x: 0, y: 0 };
    this.blinkingEnabled = settings.blinkEnabled !== false && !pressed;
    if (!this.blinkingEnabled) {
      redraw ||= this.blink > 0;
      this.cancelBlink();
    }
    this.paintBody();
    // 只按实际显示密度创建眼区，放大区域后仍不在每帧处理原图全部像素。
    const resolution = this.nativeResolution ? 1
      : image.whiteBlink ? whiteEyeResolution(model.rect.width, this.artwork.width)
        : Math.min(1, Math.max(0.2, model.rect.width / this.artwork.width * window.devicePixelRatio));
    if (!this.patches.length || resolution !== this.resolution || this.patchImage !== image) {
      for (const { canvas } of this.patches) canvas.remove();
      this.resolution = resolution;
      // 瞳色改变时重取当前眼区，含泪表情也沿用所选颜色。
      this.patchImage = image;
      const tone = dragonEyeTone(settings);
      if (!image.whiteBlink && this.sadOriginal && this.sadTone !== tone) {
        this.sadTone = tone;
        this.sadArtwork = tintedDragonPortrait(this.sadOriginal, tone);
      }
      this.skin = null;
      this.patches = this.artwork.eyes.map((eye, index) => this.createPatch(image, eye, index));
      redraw = true;
    }
    if (redraw) this.paint();
    this.follow(this.point);
    this.scheduleBlink();
  }

  // 素材或显示大小改变时缓存完整眼区，权重只计算一次，轮廓以外的远处像素保持透明。
  createPatch(image, eye, index) {
    // 从原画面颊的无装饰区域采样肤色，闭眼时补齐眼皮，不需要修改或新增角色图片。
    if (!this.skin) {
      const sample = document.createElement('canvas');
      sample.width = sample.height = 1;
      const context = sample.getContext('2d', { willReadFrequently: true });
      context.drawImage(image, ...this.skinSample, 0, 0, 1, 1);
      this.skin = context.getImageData(0, 0, 1, 1).data;
    }
    const canvas = document.createElement('canvas');
    canvas.className = this.className;
    canvas.setAttribute('aria-hidden', 'true');
    canvas.width = Math.ceil(eye.width * this.resolution);
    canvas.height = Math.ceil(eye.height * this.resolution);
    canvas.style.left = `${eye.x / this.artwork.width * 100}%`;
    canvas.style.top = `${eye.y / this.artwork.height * 100}%`;
    canvas.style.width = `${eye.width / this.artwork.width * 100}%`;
    canvas.style.height = `${eye.height / this.artwork.height * 100}%`;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    context.imageSmoothingQuality = 'high';
    context.drawImage(image, eye.x, eye.y, eye.width, eye.height, 0, 0, canvas.width, canvas.height);
    const source = context.getImageData(0, 0, canvas.width, canvas.height).data;
    const fittedBlink = image.whiteBlink ? prepareWhiteBlink(image, eye, context, source) : null;
    const foreground = this.foregroundMask?.(source, canvas.width, canvas.height, eye)
      ?? (eye.fixedFaceEdge ? new Float32Array(canvas.width * canvas.height) : null);
    const output = context.createImageData(canvas.width, canvas.height);
    const gazeWeights = this.gazeMask?.(source, canvas.width, canvas.height, eye);
    const scaleX = canvas.width / eye.width, scaleY = canvas.height / eye.height;
    const columns = this.onBlink || fittedBlink ? null
      : Array.from({ length: canvas.width }, (_, x) => blinkColumn(eye.x + (x + 0.5) / scaleX, eye));
    // 眨眼和睁眼共用同一份双精度权重，不为每个有效像素保留 JS 对象。
    const weights = new Float64Array(canvas.width * canvas.height);
    const offsets = new Uint32Array(weights.length);
    let count = 0;
    for (let y = 0; y < canvas.height; y += 1) {
      const ay = eye.y + (y + 0.5) / scaleY;
      const faceX = eye.fixedFaceEdge && faceEdgeAt(eye.fixedFaceEdge, ay);
      for (let x = 0; x < canvas.width; x += 1) {
        const ax = eye.x + (x + 0.5) / scaleX;
        const weight = eyeWarpWeight(ax, ay, eye);
        const pixelIndex = y * canvas.width + x;
        // 前发和脸线直接露出原画；附近的视线位移提前减弱，避免从发丝采样到脸上。
        if (eye.fixedFaceEdge) foreground[pixelIndex] = 1 - smoothEdge((ax - faceX - 5) / 5);
        const protection = foreground?.[pixelIndex] || 0;
        const gazeWeight = gazeWeights ? (protection > 0 ? 0 : gazeWeights[pixelIndex])
          : eye.fixedFaceEdge ? weight * smoothEdge((ax - Math.max(faceX, eye.gazeMinFaceX) - 6) / 24) : weight;
        if (gazeWeights) gazeWeights[pixelIndex] = gazeWeight;
        // 独立眼皮自带完整的眨眼与表情，权重为零的位置始终露出底图。
        if (protection >= 1 || (this.gazeOnly && gazeWeight === 0)) continue;
        // 眉毛和泪珠仍在同一眼区内绘制，眼睛外的像素不跟随视线拉扯。
        const tearRegion = this.supportsExpressions && index === 1 && Math.abs(ax - SAD_TEAR_X) <= 17 && ay >= 800 && ay <= 904;
        if (weight > 0 || (this.supportsExpressions && sadEyeWeight(ax, ay, index) > 0) || tearRegion) {
          weights[pixelIndex] = gazeWeight;
          offsets[count++] = pixelIndex;
        }
      }
    }
    context.clearRect(0, 0, canvas.width, canvas.height);
    canvas.hidden = true;
    this.character.append(canvas);
    const sparkles = this.supportsExpressions ? new EyeSparkles(eye, canvas.width, canvas.height, index) : null;
    // 独立眼睑从当前眼区生成泪池，原版其他服饰才使用含泪贴图。
    const sad = fittedBlink || this.sadArtwork ? new SadEyes(eye, canvas.width, canvas.height, index, this.sadArtwork, image) : null;
    return { canvas, context, source, output, pixels:offsets.subarray(0,count), weights, columns, eye, index, sparkles, sad, foreground, gazeWeights, fittedBlink,
      width: canvas.width, height: canvas.height, scaleX, scaleY };
  }

  // 原生消息允许携带窗口外或副屏上的负坐标，不能把它们当作鼠标离开。
  follow(point) {
    this.point = point;
    if (!this.enabled) return;
    this.target = this.trackingEnabled ? gazeTarget(point, this.rect, this.pose, this.artwork) : { x: 0, y: 0 };
    const bodyTarget = this.bodyEnabled ? this.target : { x: 0, y: 0 };
    if (this.frame || (Math.hypot(this.target.x - this.current.x, this.target.y - this.current.y) < 0.002
      && Math.hypot(bodyTarget.x - this.body.x, bodyTarget.y - this.body.y) < 0.002)) return;
    this.wake();
  }

  // 只有视线、身体或眼皮有动作时请求帧，安静等待下一次眨眼时只保留一个定时器。
  wake() {
    if (this.frame || !this.enabled) return;
    clearTimeout(this.expressionTimer);
    this.expressionTimer = 0;
    this.previousTime = performance.now();
    this.frame = requestMotionFrame((time) => this.animate(time));
  }

  // 不因连续鼠标消息重新计时，鼠标不动时也会自然轻眨双眼。
  scheduleBlink() {
    if (!this.enabled || !this.blinkingEnabled || this.blinkTimer || this.blinkStarted !== null || this.expressionStarted !== null) return;
    this.blinkTimer = setTimeout(() => {
      this.blinkTimer = 0;
      if (!this.enabled || !this.blinkingEnabled) return;
      this.blinkStarted = performance.now();
      this.wake();
    }, nextBlinkDelay());
  }

  // 隐藏、拖动、换图或关闭开关时恢复睁眼，取消尚未开始或正在进行的轻眨。
  cancelBlink() {
    clearTimeout(this.blinkTimer);
    this.blinkTimer = 0;
    this.blinkStarted = null;
    if (this.blink > 0) this.onBlink?.(0);
    this.blink = 0;
  }

  // 新事件替换上一种表情，同类事件续接亮度；隐藏、拖动和未准备好的素材不积压事件。
  showExpression(name, { source } = {}) {
    const dragonFace = isDragonFace(name);
    if (!this.enabled || !this.expressionAllowed
      || (dragonFace ? !this.onFace : !['happy', 'sad'].includes(name))
      || (name === 'sad' && !this.patches[0]?.sad)) return false;
    if (this.expressionName && this.expressionName !== name) {
      this.cancelExpression();
      this.paint();
    }
    // 手动预览的轻弹从零起算，后续自动事件从当前可见姿态开始。
    this.expressionFrom = this.expressionPreview ? { ...this.expression, hop: 0 } : this.expression;
    this.expressionPreview = source === 'preview';
    this.previewRestUntil = 0;
    // 固定眼形接管正在进行的眨眼；开心与伤心仍允许当前自然眨眼完成。
    if (dragonFace) this.cancelBlink();
    else {
      clearTimeout(this.blinkTimer);
      this.blinkTimer = 0;
    }
    this.expressionTime = 0;
    this.expressionStarted = performance.now();
    this.expressionName = name;
    this.dragonFace = dragonFace;
    this.expression = this.expressionFrame();
    // 选中手动表情时先锁定身体，局部表情和眼睛继续逐帧绘制。
    if (this.expressionPreview) this.paintBody();
    this.wake();
    return true;
  }

  // 三种动态画面和白圆眼共用退出机制，原有开心、伤心沿用自己的节奏。
  expressionFrame() {
    const { expressionName, expressionTime, expressionFrom } = this;
    if (this.dragonFace) return dragonFaceFrame(expressionName, expressionTime, expressionFrom);
    return (expressionName === 'sad' ? sadFrame : happyFrame)(expressionTime, expressionFrom);
  }

  // 隐藏、换图、按压和关闭表情时立即恢复，旧完成事件不在稍后重新显示时重放。
  cancelExpression() {
    if (this.dragonFace) this.onFace?.(null, 0, 0);
    clearTimeout(this.expressionTimer);
    this.expressionTimer = 0;
    this.expressionStarted = null;
    this.expressionFrom = { amount: 0, hop: 0 };
    this.expression = { amount: 0, hop: 0 };
    this.expressionTime = 0;
    this.expressionName = null;
    this.expressionPreview = false;
    this.previewRestUntil = 0;
    this.dragonFace = false;
    if (this.supportsExpressions && this.character.dataset.expression !== undefined) delete this.character.dataset.expression;
  }

  // 传出屏幕方向的身体姿态，计算目标仍使用原来的锚点，避免身体追逐自身位移而抖动。
  paintBody(held = this.expressionPreview || performance.now() < this.previewRestUntil) {
    const flipped = this.pose.scaleX < 0;
    const pose = bodyFollowPose(this.body, this.rect, flipped);
    // 与待机交接时沿用已显示的姿态，其他时刻按当前反馈计算身体动作。
    if (this.expressionMotion && !held) {
      pose.translateY -= this.rect.height * 0.018 * this.expression.hop;
      if (this.expressionName === 'sad') {
        const sad = sadBodyPose(this.expressionTime, this.expression.amount, this.rect.height, flipped);
        pose.translateY += sad.translateY;
        pose.angle += sad.angle;
      }
    }
    this.onBodyPose(pose, flipped ? -this.body.x : this.body.x, held);
  }

  // 按角色的视线范围取样，双线性采样保持轮廓平滑，眨眼单独控制眼睑。
  paint() {
    // 独立眼皮决定何时完全盖住视线；未被盖住的瞳孔继续沿用同一个鼠标目标。
    const gazeCovered = this.onBlink?.(this.blink);
    const blink = this.onBlink ? 0 : this.blink;
    const amount = this.expression.amount;
    const preview = this.dragonFace && amount > 0;
    this.onFace?.(preview ? this.expressionName : null, amount, this.expressionTime, this.expression);
    for (const patch of this.patches) {
      const { canvas, context, output, pixels, columns, eye, width, height, scaleX, scaleY } = patch;
      // 新眼神已在原画上完成合成，视线画布在预览结束后才恢复覆盖眼部。
      canvas.hidden = gazeCovered || preview
        || (Math.hypot(this.current.x, this.current.y) < 0.002 && blink === 0 && amount === 0);
      if (canvas.hidden) continue;
      const renderer = this.expressionName === 'sad' ? patch.sad : patch.sparkles;
      const source = amount > 0 && renderer ? renderer.illuminate(patch.source, amount, this.expressionTime) : patch.source;
      // 角色的睫毛紧贴脸线和刘海。睁眼和眨眼共用静止底图，只移动眼睛与高光。
      if (patch.fittedBlink?.morph.fixedFace) {
        const { morph, frame } = patch.fittedBlink;
        const dx = this.current.x * this.artwork.travel.x * scaleX * (1 - blink);
        const dy = this.current.y * this.artwork.travel.y * scaleY * (1 - blink);
        // 含泪表情还要保留眼睑外的泪珠。
        if (!amount) frame.data.fill(0);
        morph.paint(frame.data, blink, source, !amount, dx, dy, source, this.expressionName === 'sad' ? amount : 0);
        context.putImageData(frame, 0, 0);
        continue;
      }
      if (!this.gazeMask && !this.gazeOnly && blink === 0 && amount === 0) {
        paintOpenGaze(patch, this.current.x * this.artwork.travel.x * scaleX,
          this.current.y * this.artwork.travel.y * scaleY);
        continue;
      }
      // 眼皮在上层单独播放。若瞳孔朝向未变，可直接显示上次绘好的眼区。
      if (this.gazeOnly) {
        if (patch.paintedGaze?.x === this.current.x && patch.paintedGaze.y === this.current.y) continue;
        patch.paintedGaze = this.current;
      }
      const fittedBlink = blink > 0 && patch.fittedBlink;
      const closure = fittedBlink ? 0 : blink;
      const gazeOpacity = fittedBlink ? 1 - blink : 1;
      // 带前景的眼区先清掉上一帧，固定的像素直接显示底下的原画。
      const masked = this.gazeMask || eye.fixedFaceEdge;
      if (masked && !this.gazeOnly) output.data.fill(0);
      for (let n = 0; n < pixels.length; n++) {
        const pos = pixels[n], index = pos * 4;
        const gazeWeight = patch.weights[pos], protection = patch.foreground?.[pos] || 0;
        const x = pos % width, y = Math.floor(pos / width);
        if (masked && closure === 0 && gazeWeight === 0 && amount === 0) continue;
        let sx = x, sy = y;
        let cover = 0;
        if (this.gazeMask) {
          // 先用固定坐标闭合眼皮，再只移动仍可见的虹膜，鼠标不能改变半闭眼的眼睑形状。
          if (closure > 0) {
            const originalY = eye.y + (y + 0.5) / scaleY;
            cover = blinkSkinCoverage(originalY, columns[x], closure);
            sy = (blinkSourceY(originalY, columns[x], closure) - eye.y) * scaleY - 0.5;
          }
          const sourceRow = Math.max(0, Math.min(height - 1, Math.round(sy)));
          const weight = protection > 0 ? 0 : patch.gazeWeights[sourceRow * width + x] * (1 - closure);
          sx -= this.current.x * this.artwork.travel.x * scaleX * weight;
          sy -= this.current.y * this.artwork.travel.y * scaleY * weight;
        } else {
          // 保持原有的眼部联动；贴着前发的眼睑闭合时，先把偏移收回脸内。
          const weight = eye.fixedFaceEdge ? gazeWeight * (1 - closure) : gazeWeight;
          sx = Math.max(0, Math.min(width - 1, x - this.current.x * this.artwork.travel.x * scaleX * weight * gazeOpacity));
          sy -= this.current.y * this.artwork.travel.y * scaleY * weight * gazeOpacity;
          if (closure > 0) {
            const column = Math.min(width - 2, Math.floor(sx)), mix = sx - column;
            const originalY = eye.y + (sy + 0.5) / scaleY;
            cover = blinkSkinCoverage(originalY, columns[column], closure, columns[column + 1], mix);
            sy = (blinkSourceY(originalY, columns[column], closure, columns[column + 1], mix) - eye.y) * scaleY - 0.5;
          }
        }
        sx = Math.max(0, Math.min(width - 1, sx));
        const ix = Math.min(width - 2, Math.floor(sx)), dx = sx - ix;
        sy = Math.max(0, Math.min(height - 1, sy));
        const iy = Math.min(height - 2, Math.floor(sy)), dy = sy - iy;
        const top = (iy * width + ix) * 4, bottom = top + width * 4;
        // 固定的发丝和脸线不能作为眼白或闭眼皮肤的取样来源。
        const blocked = (patch.foreground?.[iy * width + ix] || 0) >= 0.5;
        for (let channel = 0; channel < 3; channel += 1) {
          let sampled =
            (source[top + channel] * (1 - dx) + source[top + 4 + channel] * dx) * (1 - dy)
            + (source[bottom + channel] * (1 - dx) + source[bottom + 4 + channel] * dx) * dy;
          if (blocked) sampled = closure > 0 ? this.skin[channel] : patch.source[index + channel];
          const animated = sampled * (1 - cover) + this.skin[channel] * cover;
          const original = patch.source[index + channel];
          output.data[index + channel] = original + (animated - original) * (1 - protection);
        }
        output.data[index + 3] = 255;
      }
      // 先完成视线偏移，再沿当前睫毛轮廓合成闭眼帧。
      if (fittedBlink) {
        const { morph, frame, gaze } = fittedBlink;
        gaze.set(source);
        frame.data.set(output.data);
        for (const pos of pixels) {
          const index = pos * 4;
          if (!output.data[index + 3]) continue;
          gaze[index] = output.data[index];
          gaze[index + 1] = output.data[index + 1];
          gaze[index + 2] = output.data[index + 2];
        }
        morph.paint(frame.data, blink, gaze, true, this.current.x * this.artwork.travel.x * scaleX * gazeOpacity,
          this.current.y * this.artwork.travel.y * scaleY * gazeOpacity, source);
        context.putImageData(frame, 0, 0);
      } else context.putImageData(output, 0, 0);
    }
    const name = amount > 0 ? this.expressionName : undefined;
    if (!this.supportsExpressions || this.character.dataset.expression === name) return;
    if (name) this.character.dataset.expression = name;
    else delete this.character.dataset.expression;
  }

  // 眼睛先看过去，身体稍慢跟上；两者收敛后一起停止动画，身体帧不重复重绘眼区。
  animate(time) {
    // 跳过重复绘制时不修改上次时间，下一次按真实间隔推进。眨眼和表情始终逐帧播放。
    if (this.blinkStarted === null && this.expressionStarted === null && !dragonFrameDue(time, this.frameMode)) {
      this.frame = requestMotionFrame(next => this.animate(next));
      return;
    }
    const seconds = (time - this.previousTime) / 1000;
    const previous = this.current;
    const previousBlink = this.blink;
    const previousExpression = this.expression.amount;
    const previousHold = this.expression.holdUntil;
    this.current = stepGaze(this.current, this.target, seconds);
    this.previousTime = time;
    if (this.expressionStarted !== null) {
      this.expressionTime = Math.max(0, time - this.expressionStarted);
      this.expression = this.expressionFrame();
      if (this.expression.finished) {
        if (this.expressionPreview && this.expressionMotion) this.previewRestUntil = time + PREVIEW_REST_MS;
        this.expressionStarted = null;
        this.expressionName = null;
        this.expressionPreview = false;
        this.dragonFace = false;
        this.scheduleBlink();
      }
    }
    // 保留交接前的身体跟随量，闲置后从这里继续收敛到光标目标。
    const held = this.expressionPreview || time < this.previewRestUntil;
    if (!held) this.body = stepGaze(this.body, this.bodyEnabled ? this.target : { x: 0, y: 0 }, seconds, 0.18);
    if (this.blinkStarted !== null) {
      const elapsed = time - this.blinkStarted;
      this.blink = blinkAmount(elapsed);
      if (elapsed >= BLINK_DURATION) {
        this.blinkStarted = null;
        this.scheduleBlink();
      }
    }
    // 停留期间可能仍有视线变化；眼睛收敛后只保留一个唤醒下一次过渡的定时器。
    const { holdUntil } = this.expression;
    if (previous.x !== this.current.x || previous.y !== this.current.y || previousBlink !== this.blink
      || previousExpression !== this.expression.amount || previousHold !== holdUntil
      || (this.expressionStarted !== null && holdUntil === undefined)) this.paint();
    this.paintBody(held);
    if (holdUntil !== undefined && this.current.settled && (this.expressionPreview || this.body.settled)
      && this.blinkStarted === null) {
      this.frame = 0;
      this.expressionTimer = setTimeout(() => this.wake(), this.expressionStarted + holdUntil - performance.now());
      return;
    }
    this.frame = !held && this.current.settled && this.body.settled && this.blinkStarted === null && this.expressionStarted === null
      ? 0 : requestMotionFrame((next) => this.animate(next));
    // 新动作可能重置眼睛或启动自己的动画帧，等本帧画完再通知。
  }

  // 开关即时生效，清除待执行的帧和上次姿态，重新启用时从原画平滑转向鼠标。
  reset() {
    this.enabled = false;
    this.cancelExpression();
    this.cancelBlink();
    this.blinkingEnabled = false;
    cancelMotionFrame(this.frame);
    this.frame = 0;
    this.current = { x: 0, y: 0 };
    this.target = { x: 0, y: 0 };
    this.body = { x: 0, y: 0 };
    this.onBodyPose({ translateX: 0, translateY: 0, angle: 0 });
    for (const { canvas } of this.patches) canvas.hidden = true;
  }
}
