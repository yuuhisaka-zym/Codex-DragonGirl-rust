import { WHITE_EYE_SHAPES } from './white-eye-shapes.js';
import { lidPose } from './white-sad.js';

// 采样范围限定在图层内。
const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
// 按相邻像素的距离插值。
const mix = (a, b, t) => a + (b - a) * t;
// 对单个通道做双线性取样。
export function pixel(data, x, y, width, height, c) {
  x = clamp(x, 0, width - 1);
  y = clamp(y, 0, height - 1);
  const ix = Math.min(width - 2, Math.floor(x)), iy = Math.min(height - 2, Math.floor(y));
  const offset = (iy * width + ix) * 4 + c, below = offset + width * 4;
  return mix(mix(data[offset], data[offset + 4], x - ix),
    mix(data[below], data[below + 4], x - ix), y - iy);
}
// 把原画睫毛轮廓和两端尖角映射到当前眼区。
function contour(points, eye, width, height) {
  const sx = width / eye.width, sy = height / eye.height;
  return points.map(([x, ...ys]) => [(x - eye.x) * sx - .5, ...ys.map(y => (y - eye.y) * sy - .5)]);
}
// 在轮廓中二分查找横坐标并插值。
function at(points, x) {
  if (x <= points[0][0]) return points[0];
  let a = 0, b = points.length - 1;
  if (x >= points[b][0]) return points[b];
  while (a + 1 < b) {
    const middle = (a + b) >> 1;
    if (points[middle][0] < x) a = middle;
    else b = middle;
  }
  const f = (x - points[a][0]) / (points[b][0] - points[a][0]);
  return points[a].map((v, i) => mix(v, points[b][i], f));
}
// 按到轮廓最近边缘的距离羽化。
function cover(x, y, x0, x1, top, bottom, feather) {
  return clamp(.5 + Math.min(x - x0, x1 - x, y - top, bottom - y) / feather, 0, 1);
}

// 缩小时保留睫毛细节，放大时以原画分辨率为上限。
export function whiteEyeResolution(displayWidth, artworkWidth) {
  return Math.min(1, Math.max(.34, 2 * displayWidth * window.devicePixelRatio / artworkWidth));
}

export function loadWhiteEyeShape(hair) {
  const shapes = WHITE_EYE_SHAPES;
  const eyes = shapes?.[hair] ?? shapes.loose;
  if (eyes?.length !== 2 || eyes.some(eye => !eye.open?.length || !eye.closed?.length)) {
    throw new Error(`白衣眼睑缺少对应的轮廓：${hair}`);
  }
  return eyes;
}

// 预取睁眼、闭眼和眼部底图，供每帧复用。
export function prepareWhiteBlink(image, eye, context, open, prayer = false) {
  const { width, height } = context.canvas;
  // 只读取当前眼睛对应的区域。
  function readLayer(layer) {
    context.clearRect(0, 0, width, height);
    context.drawImage(layer, eye.x, eye.y, eye.width, eye.height, 0, 0, width, height);
    return context.getImageData(0, 0, width, height).data;
  }
  const closed = readLayer(image.whiteBlink);
  const cleanPatch = readLayer(image.whiteBlinkClean);
  const morph = createWhiteBlink(open, closed, width, height, eye,
    { shape: image.whiteBlinkShape[eye.fixedFaceEdge ? 0 : 1], cleanPatch, prayer });
  return { morph, frame: context.createImageData(width, height), gaze: open.slice() };
}

// 先按原画尺寸合成，避免各图层分别缩放时丢失睫毛和下巴细线。
export function createPrayerPortrait(image, canvas, eyes) {
  const blink = {};
  let render = prayerTransition(image, canvas, eyes, blink);
  return fraction => {
    render ??= prayerTransition(image, canvas, eyes, blink);
    render(fraction);
    if (fraction >= 1) render = undefined;
  };
}

function prayerTransition(image, canvas, eyes, blink) {
  const { width, height } = canvas;
  const surface = new OffscreenCanvas(image.width, image.height);
  const layer = surface.getContext('2d', { willReadFrequently: true });
  const display = canvas.getContext('2d', { willReadFrequently: true });
  // 每轮缩小一半，让细线在小尺寸下仍保持连续。
  const passes = [display];
  for (let factor = 2; width * factor <= image.width; factor *= 2) {
    const target = new OffscreenCanvas(width * factor, height * factor);
    passes.unshift(target.getContext('2d', { willReadFrequently: true }));
  }
  for (const context of passes) {
    context.globalCompositeOperation = 'copy';
    context.imageSmoothingQuality = passes.length === 1 ? 'high' : 'low';
  }
  // 缓存原画中的两块眼区。每帧由同一份原画采样，避免在已有透明边缘上叠画。
  let patches;
  return fraction => {
    const closed = fraction >= 1;
    const partial = patches && !closed && passes.length > 1;
    if (closed) {
      layer.clearRect(0, 0, image.width, image.height);
      layer.drawImage(image.whiteBlink, 0, 0);
      layer.globalCompositeOperation = 'destination-over';
      layer.drawImage(image, 0, 0);
      layer.globalCompositeOperation = 'source-over';
    } else {
      if (!patches) {
        // 原生画布可能由 GPU 管理，整幅只传入一次，之后从软件画布取眼区。
        layer.drawImage(image, 0, 0);
        patches = eyes.map(({ x, y, width, height }) => {
          const canvas = new OffscreenCanvas(width, height);
          canvas.getContext('2d', { willReadFrequently: true }).drawImage(surface, -x, -y);
          return { x, y, canvas };
        });
        blink.draw ??= createPrayerBlink(image, eyes, Math.min(1, Math.max(.5, 3 * width / image.width)), surface);
      }
      blink.draw(layer, fraction);
      layer.globalCompositeOperation = 'destination-over';
      for (const patch of patches) layer.drawImage(patch.canvas, patch.x, patch.y);
      layer.globalCompositeOperation = 'source-over';
    }
    let source = surface;
    for (const context of passes) {
      const target = context.canvas;
      if (partial) {
        // 保留整幅采样坐标。每层向外多留四像素，覆盖滤镜边缘。
        context.save();
        context.beginPath();
        const sx = target.width / image.width, sy = target.height / image.height;
        for (const { x, y, width, height } of eyes) {
          context.rect(Math.floor(x * sx) - 4, Math.floor(y * sy) - 4,
            Math.ceil(width * sx) + 9, Math.ceil(height * sy) + 9);
        }
        context.clip();
      }
      context.drawImage(source, 0, 0, target.width, target.height);
      if (partial) context.restore();
      source = target;
    }
    if (closed) {
      // 合掌停留期间只需最终画面。过渡缓存按需重建。
      surface.width = 0;
      for (const { canvas } of patches ?? []) canvas.width = 0;
      for (const context of passes) if (context !== display) context.canvas.width = 0;
    }
  };
}

// 闭眼过程中只更新两块眼区。
export function createPrayerBlink(image, eyes, scale, base = image) {
  const patches = eyes.map(eye => {
    const canvas = new OffscreenCanvas(Math.ceil(eye.width * scale), Math.ceil(eye.height * scale));
    const ctx = canvas.getContext('2d', {willReadFrequently: true});
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(base, eye.x, eye.y, eye.width, eye.height, 0, 0, canvas.width, canvas.height);
    const open = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    const { morph, frame } = prepareWhiteBlink(image, eye, ctx, open, true);
    return { eye, ctx, morph, frame };
  });
  // 按闭合进度将两只眼睛合成到原位置。
  return function paint(context, fraction) {
    for (const { eye, ctx, morph, frame } of patches) {
      morph.paint(frame.data, fraction);
      ctx.putImageData(frame, 0, 0);
      context.clearRect(eye.x, eye.y, eye.width, eye.height);
      context.drawImage(ctx.canvas, eye.x, eye.y, eye.width, eye.height);
    }
  };
}

// 预计算睁眼与闭眼的边界，选择自然眨眼或祈祷过渡。
export function createWhiteBlink(open, patch, width, height, eye, { shape, cleanPatch, prayer = false }) {
  const opened = contour(shape.open, eye, width, height);
  const shut = contour(shape.closed, eye, width, height);
  const o0 = opened[0][0], o1 = opened.at(-1)[0], c0 = shut[0][0], c1 = shut.at(-1)[0];
  const sy = height / eye.height;
  const closed = open.slice(), clean = open.slice();
  const first = new Int32Array(width).fill(height), last = new Int32Array(width).fill(-1);
  for (let i = 0; i < patch.length; i += 4) {
    const a = patch[i + 3] / 255;
    if (!a) continue;
    const x = (i / 4) % width, y = Math.floor(i / (4 * width));
    first[x] = Math.min(first[x], y); last[x] = y;
    const cleanAlpha = cleanPatch[i + 3] / 255;
    for (let c = 0; c < 3; c++) {
      closed[i + c] = mix(open[i + c], patch[i + c], a);
      clean[i + c] = mix(open[i + c], cleanPatch[i + c], cleanAlpha);
    }
    closed[i + 3] = mix(open[i + 3], 255, a);
  }
  const edge = Math.max(.85, sy * 2.2), collar = Math.max(1.75, sy * 7);
  const fixedFace = shape.fixedFace === true;
  const separateIris = opened[0].length > 4;
  if (prayer) return createPrayerMorph({ open, closed, clean, patch, width, height, opened, shut, first, last, edge, separateIris });
  return {
    fixedFace,
    // 沿上下眼睑插值，保留实际视线与瞳色。
    paint(output, t, gaze = open, preserveOutside = false, dx = 0, dy = 0, eyeTexture = open, sadAmount = 0) {
      if (!preserveOutside) output.set(gaze);
      const x0 = mix(o0, c0, t) + dx, x1 = mix(o1, c1, t) + dx;
      // 两端使用原画，中段才渐入重采样，避免高光抖动。
      const shift = fixedFace ? Math.hypot(dx, dy) / edge : 0;
      // 精确标定的角色只在起止约两像素内过渡，避免新旧睫毛同时可见。
      const fromOpen = clamp(Math.max(t / (separateIris ? .02 : .10), shift), 0, 1);
      const intoClosed = clamp(separateIris ? (t - .98) / .02 : (t - .91) / .09, 0, 1);
      const irisOpacity = separateIris ? clamp((.93 - t) / .12, 0, 1) : 1;
      for (let x = 0; x < width; x++) {
        if (last[x] < first[x] && !(fixedFace && x >= x0 - edge && x <= x1 + edge)) continue;
        const original = fixedFace ? null : at(opened, x - dx);
        const u = clamp((x - x0) / (x1 - x0), 0, 1);
        const ox = mix(o0, o1, u), cx = mix(c0, c1, u);
        let [, ot, ob, ib, it] = at(opened, ox);
        const [, ct, cb] = at(shut, cx);
        // 含泪纹理已变形，沿用同一列的上下眼睑位移，避免裁掉眼角。
        if (separateIris && sadAmount) {
          const ax = eye.x + (ox + .5) * eye.width / width;
          const pose = lidPose(shape.open, ax, eye.fixedFaceEdge ? 0 : 1);
          const upper = pose.upperShift * sy * sadAmount, lower = pose.lowerShift * sy * sadAmount;
          it += mix(upper, lower, (it - ob) / Math.max(.01, ib - ob));
          ot += upper;
          ob += upper;
          ib += lower;
        }
        // 虹膜可能伸到睫毛尖之外，这几列没有足够的墨色可用来混合闭眼睫毛。
        const openCoverage = fixedFace ? clamp((ob - ot) / (2 * edge), 0, 1) : 1;
        const lashCoverage = separateIris ? mix(1, openCoverage, irisOpacity) : openCoverage;
        const top = mix(ot, ct, t) + dy, lid = mix(ob, cb, t) + dy, bottom = mix(ib, cb, t) + dy;
        // 睫毛两端可能越出原始眼区。脸线不动，补足视线偏移后新覆盖的范围。
        const start = fixedFace ? Math.min(first[x], Math.floor(top - edge)) : first[x];
        const end = fixedFace ? Math.max(last[x], Math.ceil(bottom + edge)) : last[x];
        for (let y = start; y <= end; y++) {
          const i = 4 * (y * width + x);
          const visible = cover(x, y, x0, x1, top, bottom, edge);
          if (!patch[i + 3] && !(fixedFace && visible)) continue;
          if (t >= 1 || fromOpen === 0) {
            const endpoint = t >= 1 ? closed : gaze;
            for (let c = 0; c < 4; c++) output[i + c] = endpoint[i + c];
            continue;
          }
          // 用固定面部底图清除旧眼形，再绘制新轮廓，避免刘海随眼睛移动。
          const background = fixedFace ? 1 : Math.max(t, cover(x - dx, y - dy, o0 - collar, o1 + collar,
            original[1] - collar, original[3] + collar, edge));
          const lash = y <= lid || ib - ob < .5;
          const frac = lash ? clamp((y - top) / Math.max(.01, lid - top), 0, 1)
            : clamp((y - lid) / Math.max(.01, bottom - lid), 0, 1);
          const oy = lash ? mix(ot, ob, frac) : mix(ob, ib, frac);
          // 睫毛与虹膜间隙可能露出发梢。只搬运虹膜的像素，保留间隙下的静止底图。
          const coverage = lash ? lashCoverage : separateIris ? irisOpacity * clamp(1 + (oy - it) / edge, 0, 1) : 1;
          for (let c = 0; c < 3; c++) {
            const skin = mix(gaze[i + c], clean[i + c], background);
            let painted = skin;
            if (visible) {
              let texture = pixel(eyeTexture, ox, oy, width, height, c);
              if (lash) texture = mix(texture, pixel(closed, cx, mix(ct, cb, frac), width, height, c), t);
              painted = mix(skin, texture, visible * coverage);
            }
            output[i + c] = mix(mix(gaze[i + c], painted, fromOpen), closed[i + c], intoClosed);
          }
          output[i + 3] = mix(gaze[i + 3], closed[i + 3], t);
        }
      }
    },
  };
}

// 用两侧斜率排除刘海投影造成的轮廓凸起，保留睫毛尖端。
function movingLash(columns) {
  return columns.map((point, index) => {
    const radius = Math.min(6, index, columns.length - 1 - index);
    if (radius < 2) return point;
    // 取邻近列估算值的中位数，抵消局部阴影干扰。
    const smooth = axis => {
      const estimates = [point[axis]];
      for (let offset = 1; offset <= radius; offset++) {
        const left = columns[index - offset], right = columns[index + offset];
        estimates.push(mix(left[axis], right[axis], (point[0] - left[0]) / (right[0] - left[0])));
      }
      estimates.sort((a, b) => a - b);
      return estimates[Math.floor(estimates.length / 2)];
    };
    return [point[0], smooth(1), smooth(2), point[3]];
  });
}

// 祈祷的慢闭眼保留虹膜的纹理坐标。移动的是睫毛和虹膜下缘，
// 遮挡区域露出当前发型的脸部底图，避免将浅色皮肤边带着一起移动。
function createPrayerMorph({ open, closed, clean, patch, width, height, opened, shut, first, last, edge, separateIris }) {
  // 用睫毛与皮肤的亮度差提取描边。
  function inkLayer(art) {
    const ink = new Uint8ClampedArray(art.length);
    for (let i = 0; i < art.length; i += 4) {
      const light = (art[i] + 2 * art[i + 1] + art[i + 2]) / 4;
      const background = (clean[i] + 2 * clean[i + 1] + clean[i + 2]) / 4;
      const alpha = clamp(Math.max((195 - light) / 38, (background - light - 5) / 42), 0, 1);
      for (let c = 0; c < 3; c++) ink[i + c] = art[i + c] * alpha;
      ink[i + 3] = alpha * 255;
    }
    return ink;
  }
  const openInk = inkLayer(open), closedInk = inkLayer(closed);
  const moving = movingLash(opened);
  const irisColumns = opened.filter(([, , lid, bottom]) => bottom - lid > 4 * edge);
  const irisLeft = irisColumns[0]?.[0] ?? opened[0][0];
  const irisRight = irisColumns.at(-1)?.[0] ?? opened.at(-1)[0];
  const o0 = opened[0][0], o1 = opened.at(-1)[0];
  const c0 = shut[0][0], c1 = shut.at(-1)[0];
  // 平滑过渡睫毛边缘的透明度。
  const smooth = n => { const s = clamp(n, 0, 1); return s * s * (3 - 2 * s); };
  return {
    // 闭眼时只遮挡虹膜，保留仍可见部分的纹理。
    paint(output, fraction) {
      const t = clamp(fraction, 0, 1);
      const x0 = mix(o0, c0, t), x1 = mix(o1, c1, t);
      const transition = separateIris ? .02 : .10;
      const enter = smooth(t / transition), finish = smooth((t - (1 - transition)) / transition);
      // 慢闭眼的睫尾会扫过原有贴图以外的位置，每帧清掉上一帧扩展的区域。
      if (separateIris) output.fill(0);
      const irisVisibility = 1 - smooth((t - .70) / .22);
      const left = Math.max(irisLeft, x0), right = Math.min(irisRight, x1);
      const roundness = edge * (3 + 16 * t);
      for (let x = 0; x < width; x++) {
        if (first[x] > last[x] && !(separateIris && x >= x0 - edge && x <= x1 + edge)) continue;
        const u = clamp((x - x0) / (x1 - x0), 0, 1);
        const ox = mix(o0, o1, u), cx = mix(c0, c1, u);
        const [, ot, ob] = at(moving, ox), [, ct, cb] = at(shut, cx);
        const [, , originalLid, originalBottom, originalIrisTop = originalLid] = at(opened, x);
        const inset = Math.min((ob - ot) * .22, 2.3 * edge);
        const top = mix(ot, ct, t), lid = mix(ob, cb, t);
        // 虹膜露出的区域在眼角渐窄，避免出现深色台阶。
        const side = clamp(Math.min(x - left, right - x) / roundness, 0, 1);
        const taper = Math.sqrt(side * (2 - side));
        const bottom = Math.min(originalBottom, mix(lid, mix(originalBottom, cb, t), taper));
        const irisTop = Math.max(lid, originalIrisTop);
        const visibleIris = bottom > irisTop && originalBottom - originalLid >= edge;
        const start = separateIris ? Math.min(first[x], Math.floor(top - edge)) : first[x];
        const end = separateIris ? Math.max(last[x], Math.ceil(Math.max(lid, bottom) + edge)) : last[x];
        for (let y = start; y <= end; y++) {
          const i = 4 * (y * width + x);
          if (!patch[i + 3] && !separateIris) continue;
          // 睫毛末端下方没有虹膜，经过相应像素列时保持底色。
          const iris = visibleIris ? irisVisibility * cover(x, y, left, right, irisTop, bottom, edge) : 0;
          const lash = cover(x, y, x0, x1, top, lid, edge);
          if (!patch[i + 3] && !lash && !iris) continue;
          const v = clamp((y - top) / Math.max(.01, lid - top), 0, 1);
          const oy = mix(ot + inset, ob - inset, v), cy = mix(ct, cb, v);
          const lashAlpha = lash ? mix(pixel(openInk, ox, oy, width, height, 3),
            pixel(closedInk, cx, cy, width, height, 3), t) / 255 : 0;
          const rim = iris * smooth(1 - (bottom - y) / (edge * 3.4));
          for (let c = 0; c < 3; c++) {
            let color = mix(clean[i + c], open[i + c], iris);
            if (rim) color = mix(color, pixel(open, x, y + originalBottom - bottom, width, height, c), rim);
            if (lash > 0) {
              const startInk = pixel(openInk, ox, oy, width, height, c);
              const endInk = pixel(closedInk, cx, cy, width, height, c);
              color = color * (1 - lash * lashAlpha) + lash * mix(startInk, endInk, t);
            }
            output[i + c] = mix(mix(open[i + c], color, enter), closed[i + c], finish);
          }
          output[i + 3] = mix(open[i + 3], closed[i + 3], t);
        }
      }
    },
  };
}
