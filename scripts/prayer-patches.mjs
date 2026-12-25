// Applied only to the rendered pet. Keep the upstream eyelid geometry and
// sampling passes so the desktop and dashboard can share the same artwork.
export function patchPrayer(path, code, replace) {
  if (path !== 'src/renderer/white-blink.js') return code;
  code = replace(code, 'export function createPrayerPortrait(image, canvas, eyes) {',
    `export function createPrayerPortrait(image, canvas, eyes) {
  const blink = {};
  let render = prayerTransition(image, canvas, eyes, blink);
  return fraction => {
    render ??= prayerTransition(image, canvas, eyes, blink);
    render(fraction);
    if (fraction >= 1) render = undefined;
  };
}

function prayerTransition(image, canvas, eyes, blink) {`);
  code = replace(code, `  let drawBlink;
  // 完全闭眼时直接使用闭眼图，过渡中才计算眼睑。
  return fraction => {
    layer.clearRect(0, 0, surface.width, surface.height);
    if (fraction >= 1) layer.drawImage(image.whiteBlink, 0, 0);
    else {
      drawBlink ??= createPrayerBlink(image, eyes, Math.min(1, Math.max(.5, 3 * width / image.width)));
      drawBlink(layer, fraction);
    }
    layer.globalCompositeOperation = 'destination-over';
    layer.drawImage(image, 0, 0);
    layer.globalCompositeOperation = 'source-over';
    let source = surface;
    for (const context of passes) {
      context.drawImage(source, 0, 0, context.canvas.width, context.canvas.height);
      source = context.canvas;
    }
  };`,
    `  // 缓存原画中的两块眼区。每帧由同一份原画采样，避免在已有透明边缘上叠画。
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
  };`);
  code = replace(code, 'export function createPrayerBlink(image, eyes, scale) {',
    'export function createPrayerBlink(image, eyes, scale, base = image) {');
  code = replace(code, '    ctx.drawImage(image, eye.x, eye.y, eye.width, eye.height, 0, 0, canvas.width, canvas.height);',
    '    ctx.drawImage(base, eye.x, eye.y, eye.width, eye.height, 0, 0, canvas.width, canvas.height);');
  return code;
}
