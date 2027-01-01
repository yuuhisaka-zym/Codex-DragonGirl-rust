// 从当前发型的眼睑轮廓插值得到虹膜与睫毛边界。
function openAt(points, x) {
  let lo = 0, hi = points.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (points[mid][0] <= x) lo = mid;
    else hi = mid;
  }
  const a = points[lo], b = points[hi];
  const t = Math.max(0, Math.min(1, (x - a[0]) / (b[0] - a[0])));
  return a.slice(1).map((v, k) => v + (b[k + 1] - v) * t);
}

// 眼角下垂时同步抬起下眼睑，使泪水跟随眼形。
export function lidPose(points, x, index) {
  const [top, lash, bottom] = openAt(points, x);
  const extent = points.at(-1)[0] - points[0][0];
  const u = (x - points[0][0]) / extent;
  // 固定与刘海重叠的睫毛两端，仅让中段弯曲。
  const taper = Math.sin(Math.PI * Math.max(0, Math.min(1, u))) ** 1.35;
  const upperShift = taper * (30 * (index === 0 ? 1 - u : u) - 7);
  const inside = Math.max(0, Math.min(1, (bottom - lash) / 46));
  const lowerShift = upperShift + inside * (-15 * taper - upperShift);
  return { top, lash, bottom, upperShift, lowerShift };
}

// 把泪珠落点移向脸颊内侧，避开长鬓角。
export function whiteTearX(eye) {
  return eye.iris.cx + eye.iris.rx * .60;
}

// 白衣含泪表情共用当前发型的眼形和纹理。
export class WhiteSadPose {
  // 按显示比例预计算眼区各列的位移与泪池深度。
  constructor(context, portrait, eye, index) {
    this.eye = eye;
    this.index = index;
    const { width, height } = context.canvas;
    const sx = width / eye.width, sy = height / eye.height;
    this.width = width;
    this.columns = [];
    const points = portrait.whiteBlinkShape[index].open;
    for (let x = 0; x < width; x++) {
      const ax = eye.x + (x + .5) / sx;
      if (ax < points[0][0] || ax > points.at(-1)[0]) continue;
      const { top, lash, bottom, upperShift, lowerShift } = lidPose(points, ax, index);
      // 将原画高度转换为局部画布行坐标。
      const row = y => (y - eye.y) * sy - .5;
      this.columns.push({ x, top: row(top), lash: row(lash), bottom: row(bottom),
        start: Math.max(0, row(top - 17)), end: Math.min(height - 1, row(bottom + 20)),
        upper: upperShift * sy, lower: lowerShift * sy });
    }
    const { cx, rx } = eye.iris;
    this.water = Array.from({ length: 37 }, (_, i) => {
      const phase = i / 36, x = cx + rx * (1.77 * phase - .88);
      const { bottom, lash, lowerShift } = lidPose(points, x, index);
      const depth = Math.min(32, Math.max(0, (bottom - lash) * .32)) * Math.sin(Math.PI * phase) ** .62;
      return { x, y: bottom - 4, lowerShift, depth, phase };
    });
  }

  // 保持边缘与眼角不动，仅在当前立绘中重采样。
  deform(original, output, amount) {
    if (!amount) return;
    const { width } = this;
    for (const { x, top, lash, bottom, start, end, upper, lower } of this.columns) {
      const a = upper * amount, b = lower * amount;
      for (let y = Math.ceil(start); y < end; y++) {
        const dst = 4 * (y * width + x);
        let sourceY;
        if (y < top + a) sourceY = start + (y - start) * (top - start) / (top + a - start);
        else if (y <= lash + a) sourceY = y - a;
        else if (y < bottom + b) sourceY = lash + (y - lash - a) * (bottom - lash) / (bottom + b - lash - a);
        else sourceY = end - (end - y) * (end - bottom) / (end - bottom - b);
        const iy = Math.floor(sourceY);
        const p = 4 * (iy * width + x), q = p + 4 * width, f = sourceY - iy;
        for (let k = 0; k < 3; k++) {
          output[dst + k] = original[p + k] * (1 - f) + original[q + k] * f;
        }
      }
    }
  }

  // 沿变化的下眼睑绘制泪池和水面反光。
  paintWater(ctx, amount, elapsed) {
    const points = this.water;
    // 下沿跟随眼睑移动。
    const edge = p => p.y + p.lowerShift * amount;
    // 水面按蓄泪深度轻微起伏。
    const surface = p => edge(p) - p.depth * amount * (.94 + .06 * Math.sin(elapsed / 315 + 8 * p.phase));
    const rim = new Path2D();
    rim.moveTo(points[0].x, surface(points[0]));
    for (const p of points.slice(1)) rim.lineTo(p.x, surface(p));
    const pool = new Path2D(rim);
    for (let i = points.length - 1; i >= 0; i--) pool.lineTo(points[i].x, edge(points[i]));
    pool.closePath();
    ctx.globalAlpha = amount;
    const fill = ctx.createLinearGradient(0, surface(points[18]) - 1, 0, edge(points[18]));
    fill.addColorStop(0, 'rgba(239,245,255,.74)');
    fill.addColorStop(.26, 'rgba(200,217,244,.49)');
    fill.addColorStop(1, 'rgba(169,191,221,.52)');
    ctx.fillStyle = fill;
    ctx.fill(pool);
    ctx.strokeStyle = 'rgba(250,249,255,.84)';
    ctx.lineWidth = 3;
    ctx.lineJoin = 'round';
    ctx.stroke(rim);
    const i = Math.round(18 + 8 * Math.sin(elapsed / 540 + this.index));
    ctx.fillStyle = 'rgba(255,255,255,.85)';
    ctx.beginPath();
    ctx.ellipse(points[i].x, surface(points[i]) + 3, 8, 2,
      Math.atan2(surface(points[i + 1]) - surface(points[i - 1]), points[i + 1].x - points[i - 1].x), 0, 2 * Math.PI);
    ctx.fill();
    ctx.globalAlpha = 1;
  }
}
