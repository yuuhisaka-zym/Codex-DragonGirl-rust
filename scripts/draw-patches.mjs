// Applied by build-pet.mjs after the native input and motion patches.
// Use the original renderer as the source of truth for timings and layout.
export function patchDraw(path, code, replace) {
  if (path === 'src/renderer/dragon-expressions.js') {
    // Crop the intermediate layers while keeping native artwork coordinates.
    code = replace(code, `import { tintedDragonPortrait } from './dragon-portrait.js';`,
      `import { tintIris } from '../shared/dragon-iris.js';`);
    // Keep the gradient layer's original origin. Translating it alters antialiasing.
    code = replace(code, 'new OffscreenCanvas(composite.width, composite.height)',
      'new OffscreenCanvas(x + faceWidth, y + faceHeight)');
    code = replace(code, `        this.heartBase = new OffscreenCanvas(EYE_ARTWORK.width, EYE_ARTWORK.height);
        this.drawEyeRow(this.heartBase.getContext('2d'), row);`,
      `        this.heartBase = new OffscreenCanvas(FACE_LAYER.width, FACE_LAYER.height);
        const base = this.heartBase.getContext('2d');
        base.translate(-FACE_LAYER.x, -FACE_LAYER.y);
        this.drawEyeRow(base, row);`);
    code = replace(code, 'this.heartArtwork = tintedDragonPortrait(this.heartBase, tone);',
      `this.heartArtwork = this.heartBase;
        if (tone !== null) {
          const { x, y, width, height } = FACE_LAYER;
          this.heartArtwork = new OffscreenCanvas(width, height);
          const layer = this.heartArtwork.getContext('2d', { willReadFrequently: true });
          layer.drawImage(this.heartBase, 0, 0);
          // 像素读写使用局部坐标，染色保留原画的虹膜中心和取样边界。
          for (const { iris } of EYE_ARTWORK.eyes) {
            const rx = iris.rx + 23, ry = iris.ry + 22;
            const left = iris.cx - rx, top = iris.cy - ry;
            const patch = layer.getImageData(left - x, top - y, rx * 2, ry * 2);
            tintIris(patch.data, patch.width, left, top, iris, tone);
            layer.putImageData(patch, left - x, top - y);
          }
        }`);
    code = replace(code, 'context.drawImage(this.heartArtwork, 0, 0);',
      'context.drawImage(this.heartArtwork, FACE_LAYER.x, FACE_LAYER.y);');
  }
  if (path === 'src/renderer/eyes.js') {
    code = replace(code, "function prepareOpenGaze({ context, width, height, source, eye, pixels }) {",
      "function prepareOpenGaze({ context, width, height, source, eye, pixels, weights }) {");
    code = replace(code, "  const weights = new Float64Array(width * height);\n",
      "");
    code = replace(code, "  for (const { index, gazeWeight, x, y } of pixels) {",
      `  for (const pos of pixels) {
    const index = pos * 4, gazeWeight = weights[pos];
    const x = pos % width, y = Math.floor(pos / width);`);
    code = replace(code, "    weights[index / 4] = gazeWeight;\n",
      "");
    code = replace(code, "    const pixels = [];",
      `    // 眨眼和睁眼共用同一份双精度权重，不为每个有效像素保留 JS 对象。
    const weights = new Float64Array(canvas.width * canvas.height);
    const offsets = new Uint32Array(weights.length);
    let count = 0;`);
    code = replace(code, "        const offset = pixelIndex * 4;\n",
      "");
    code = replace(code, ` || tearRegion)
          pixels.push({ x, y, index: offset, gazeWeight, protection });`,
      ` || tearRegion) {
          weights[pixelIndex] = gazeWeight;
          offsets[count++] = pixelIndex;
        }`);
    code = replace(code, "    return { canvas, context, source, output, pixels, columns, eye, index, sparkles, sad, foreground, gazeWeights, fittedBlink,",
      "    return { canvas, context, source, output, pixels:offsets.subarray(0,count), weights, columns, eye, index, sparkles, sad, foreground, gazeWeights, fittedBlink,");
    code = replace(code, "      for (const { x, y, index, gazeWeight, protection } of pixels) {",
      `      for (let n = 0; n < pixels.length; n++) {
        const pos = pixels[n], index = pos * 4;
        const gazeWeight = patch.weights[pos], protection = patch.foreground?.[pos] || 0;
        const x = pos % width, y = Math.floor(pos / width);`);
    code = replace(code, "        for (const {index} of pixels) {",
      `        for (const pos of pixels) {
          const index = pos * 4;`);
    // Reuse the original open-gaze interpolation for regular outfits too.
    code = replace(code, 'if (patch.fittedBlink && !this.gazeMask && blink === 0 && amount === 0)',
      'if (!this.gazeMask && !this.gazeOnly && blink === 0 && amount === 0)');
  }
  if (path === 'src/renderer/dragon-motion.js') {
    // Initialize static margins once and bound horizontal samples by visible alpha.
    code = replace(code, '  const output = context.createImageData(width, height);',
      `  const output = context.createImageData(width, height);
  // 不动的边缘只复制一次，活动区在每次采样时写入新的透明度。
  output.data.set(source.data);`);
    for (let i = 0; i < 2; i++) code = replace(code, '  target.set(original);\n', '');
    code = replace(code, '  const end = new Uint16Array(height);',
      `  const end = new Uint16Array(height);
  const horizontal = !region.vertical && !region.pivot;
  const pad = Math.ceil(MAX_COWLICK_SHIFT * scaleX) + 1;`);
    code = replace(code, '    for (let column = 0; column < width; column += 1) {',
      `    let first = 0, last = width;
    if (horizontal) {
      // 呆毛只沿当前行取样，给实际可见像素两侧留出全程摆幅和插值边界。
      const alpha = row * width * 4 + 3;
      while (first < width && !source.data[alpha + first * 4]) first++;
      if (first === width) continue;
      while (!source.data[alpha + (last - 1) * 4]) last--;
      first = Math.max(0, first - pad);
      last = Math.min(width, last + pad);
    }
    for (let column = first; column < last; column += 1) {`);
  }
  return code;
}
