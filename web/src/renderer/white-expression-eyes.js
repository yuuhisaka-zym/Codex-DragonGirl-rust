import { EYE_ARTWORK } from '../shared/gaze.js';
import { createPrayerBlink, pixel, whiteEyeResolution } from './white-blink.js';

const TAU = 2 * Math.PI;
// 按进度在两个坐标间插值。
const mix = (a, b, t) => a + (b - a) * t;
// 将采样值限定在有效区间。
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
// 使眼形切换时平滑起停。
const ease = t => t * t * (3 - 2 * t);
const area = 224;
const middle = area / 2;

// 创建便于频繁取色的离屏画布。
function surface(width, height) {
  return new OffscreenCanvas(width, height).getContext('2d', { willReadFrequently: true });
}

// 仅读取所需的局部像素。
function readCrop(image, x, y, w, h) {
  const ctx = surface(w, h);
  ctx.drawImage(image, x, y, w, h, 0, 0, w, h);
  return ctx.getImageData(0, 0, w, h);
}

// 按底图透明度覆盖虹膜两侧的投影，避免留下圆形接缝。
function cleanEye(art, rect) {
  const ctx = surface(rect.width, rect.height);
  ctx.drawImage(art.whiteBlinkClean, rect.x, rect.y, rect.width, rect.height, 0, 0, rect.width, rect.height);
  // 只在虹膜下方保护粉色腮红针脚，避免自选瞳色干扰。
  const y = rect.iris.cy + rect.iris.ry - rect.y;
  const cheek = readCrop(art, rect.x, rect.y + y, rect.width, rect.height - y).data;
  const strip = ctx.getImageData(0, y, rect.width, rect.height - y);
  for (let i = 0; i < cheek.length; i += 4) {
    const alpha = strip.data[i + 3];
    if (!alpha || alpha >= 250 || cheek[i] <= 180) continue;
    const pink = cheek[i] - Math.max(cheek[i + 1], cheek[i + 2]);
    const fringe = clamp((250 - alpha) / 30, 0, 1);
    strip.data[i + 3] *= 1 - fringe * ease(clamp((pink - 30) / 14, 0, 1));
  }
  ctx.putImageData(strip, 0, y);
  return ctx.canvas;
}

// 沿当前发型的闭眼睫毛提取一条保留纤维方向的纹理。
function eyelashBrush(image, columns) {
  const strip = surface(96, 24);
  const xmin = columns[0][0], xmax = columns.at(-1)[0];
  let i = 0;
  for (let u = 0; u < strip.canvas.width; u++) {
    const x = mix(xmin, xmax, .19 + .62 * u / (strip.canvas.width - 1));
    while (i < columns.length - 2 && columns[i + 1][0] < x) i++;
    const a = columns[i], b = columns[i+1], t = (x - a[0]) / (b[0] - a[0]);
    const top = mix(a[1], b[1], t), bottom = mix(a[2], b[2], t);
    strip.drawImage(image, Math.round(x), top, 1, Math.max(1, bottom-top+1), u, 0, 1, 24);
  }
  return strip.getImageData(0, 0, 96, 24);
}

// 按曲线上最近的点计算笔画的纵横纹理坐标。
function materialStroke(points, radius, brush) {
  const ctx = surface(area, area);
  const pixels = ctx.createImageData(area, area);
  const best = new Float32Array(area * area).fill(Infinity);
  let arc = 0;
  for (let s = 1; s < points.length; s++) {
    const [x0, y0] = points[s-1], [x1, y1] = points[s];
    const dx = x1-x0, dy = y1-y0, length = Math.hypot(dx, dy);
    if (!length) continue;
    const r = radius + 1;
    for (let y= Math.max(0, Math.floor(Math.min(y0,y1)-r)); y<=Math.min(area-1, Math.ceil(Math.max(y0,y1)+r)); y++) {
      for (let x=Math.max(0, Math.floor(Math.min(x0,x1)-r)); x<=Math.min(area-1, Math.ceil(Math.max(x0,x1)+r)); x++) {
        const px = x+.5-x0, py = y+.5-y0;
        const along = clamp((px*dx + py*dy) / (length*length), 0, 1);
        const distance = Math.hypot(px-along*dx, py-along*dy);
        const index = y*area+x;
        if (distance >= best[index] || distance > r) continue;
        best[index] = distance;
        const across = (py*dx-px*dy)/length;
        // 首尾镜像衔接，避免重复笔触出现接缝。
        const u = Math.round(arc + along*length) % (2*(brush.width-1));
        const v = Math.round(clamp(.5+across/(2*radius),0,1)*(brush.height-1));
        const sample = 4*(v*brush.width + Math.min(u,2*(brush.width-1)-u));
        const out = 4*index;
        pixels.data[out] = brush.data[sample];
        pixels.data[out+1] = brush.data[sample+1];
        pixels.data[out+2] = brush.data[sample+2];
        pixels.data[out+3] = 255*clamp(radius+.5-distance,0,1);
      }
    }
    arc += length;
  }
  ctx.putImageData(pixels,0,0);
  return ctx.canvas;
}

// 将参数曲线等分取样并居中。
function curve(steps, sample) {
  return Array.from({length:steps+1}, (_, i) => {
    const [x,y] = sample(i/steps);
    return [middle+x,middle+y];
  });
}

// 沿用面部纹理绘制眼白与爱心，保留原有虹膜和高光。
function materialFill(context, clip, material, iris = null) {
  const rgba = material.data;
  const pixels = context.createImageData(area,area);
  for (let i=0;i<rgba.length;i+=4) {
    let shade = .21*rgba[i]+.72*rgba[i+1]+.07*rgba[i+2]-226;
    if (iris) {
      // 只提取局部明暗，避免将瞳色和高光重复画到爱心上。
      const x = (i / 4) % area, y = Math.floor(i / 4 / area);
      if (x > 5 && x < area-6 && y > 5 && y < area-6) {
        const green = iris.data;
        const mean = (green[i+1-20]+green[i+1+20]+green[i+1-area*20]+green[i+1+area*20])/4;
        shade += clamp(green[i+1]-mean,-25,25)*.85;
      }
    }
    const height = Math.floor(i/4/area)/area;
    pixels.data[i]   = (iris?248:249) + shade*(iris?.70:.62);
    pixels.data[i+1] = (iris?205-42*height:246) + shade*(iris?.92:.65);
    pixels.data[i+2] = (iris?225-24*height:251) + shade*(iris?.86:.60);
    pixels.data[i+3] = 255;
  }
  context.putImageData(pixels,0,0);
  context.globalCompositeOperation = 'destination-in';
  context.fill(clip);
  context.globalCompositeOperation = 'source-over';
}

// 使用截取的睫毛纹理生成当前眼神。
function symbolFor(name, eye) {
  const {right, brush, skin} = eye;
  if (name === 'spiral-eyes') {
    const radius = right ? 80 : 75;
    return materialStroke(curve(174,t=>{
      const r = mix(2,radius,t), a = t*TAU*2.37;
      return [r*Math.cos(a),r*Math.sin(a)];
    }),right?7.6:7.1,brush);
  }
  if (name === 'omurice') {
    // 两条笔画在挤眼的同一圆角汇合。
    const mirror=right?-1:1;
    return materialStroke(curve(70,t=>{
      const u=t<.5?t*2:(1-t)*2;
      return [mirror*(-64+126*u), t<.5?(-53+53*u-.9*4*u*(1-u)):(50-50*u-5*4*u*(1-u))];
    }),right?12:11.5,brush);
  }
  const ctx = surface(area,area);
  if (name === 'heart') {
    const p = new Path2D();
    p.moveTo(112,90);
    p.bezierCurveTo(90,66,62,87,79,111);
    p.bezierCurveTo(89,126,104,135,112,142);
    p.bezierCurveTo(121,135,136,125,146,108);
    p.bezierCurveTo(158,84,132,68,112,90);
    materialFill(ctx,p,skin,eye.iris);
    return ctx.canvas;
  }
  const rx=right?72:66, ry=right?74:68;
  const disk=new Path2D();
  disk.ellipse(middle,middle,rx,ry,0,0,TAU);
  materialFill(ctx,disk,skin);
  ctx.drawImage(materialStroke(curve(144,t=>[rx*Math.cos(t*TAU),ry*Math.sin(t*TAU)]),7.8,brush),0,0);
  return ctx.canvas;
}

// 逐列记录可见像素的上下界，供眼形过渡时插值。
function columnsOf(pixels, minAlpha = 3) {
  const {width,height,data}=pixels;
  const top=new Int16Array(width).fill(height), bottom=new Int16Array(width).fill(-1);
  let left=width,right=-1;
  for(let y=0;y<height;y++) for(let x=0;x<width;x++) {
    const i = 4 * (y * width + x), alpha = data[i + 3];
    // 使用预乘颜色插值，防止透明边缘变黑。
    if (alpha < 255) {
      for (let c = 0; c < 3; c++) data[i + c] *= alpha / 255;
    }
    if (alpha < minAlpha) continue;
    top[x]=Math.min(top[x],y); bottom[x]=y;
    left=Math.min(left,x); right=Math.max(right,x);
  }
  return {pixels,top,bottom,left,right};
}

// 只提取睫毛和抗锯齿边缘，刘海与面颊沿用静止底图。
function closedInk(art,eye,closed) {
  const pixels=readCrop(art.whiteBlink,eye.x,eye.y,eye.width,eye.height);
  const skin=readCrop(art.whiteBlinkClean,eye.x,eye.y,eye.width,eye.height);
  const first=closed[0][0], last=closed.at(-1)[0];
  let j=0;
  for(let x=0;x<eye.width;x++){
    const ax=x+eye.x;
    while(j<closed.length-2&&closed[j+1][0]<ax)j++;
    const a=closed[j],b=closed[j+1],t=clamp((ax-a[0])/(b[0]-a[0]),0,1);
    const top=mix(a[1],b[1],t)-eye.y,bottom=mix(a[2],b[2],t)-eye.y;
    for(let y=0;y<eye.height;y++){
      const i=4*(y*eye.width+x);
      // 保留卡纸和羊毛睫毛周围的柔和阴影。
      const distance = Math.max(first - ax, ax - last, top - y, y - bottom);
      if (distance >= 12) { pixels.data[i+3] = 0; continue; }
      const diff=Math.max(Math.abs(pixels.data[i]-skin.data[i]),
        Math.abs(pixels.data[i+1]-skin.data[i+1]),Math.abs(pixels.data[i+2]-skin.data[i+2]));
      const alpha=Math.min(1,diff/20);
      if(alpha>0&&alpha<1) for(let c=0;c<3;c++)pixels.data[i+c]=skin.data[i+c]+(pixels.data[i+c]-skin.data[i+c])/alpha;
      pixels.data[i+3] *= alpha * (1 - ease(clamp((distance - 2) / 10, 0, 1)));
    }
  }
  // 用不透明部分确定轮廓，排除投影。
  return columnsOf(pixels, 192);
}

// 逐列把闭眼睫毛过渡到目标眼形，防止原虹膜透出。
function openSymbol(ctx, closed, target, t, eye) {
  const { width, height } = eye;
  const frame = ctx.createImageData(width, height);
  const left = mix(closed.left, target.left, t), right = mix(closed.right, target.right, t);
  // 通过相邻列插值确定非整数位置的上下缘。
  const edge = (values, x) => mix(values[Math.floor(x)], values[Math.ceil(x)], x - Math.floor(x));
  for (let x = Math.ceil(left); x <= right; x++) {
    const u = (x - left) / Math.max(1, right - left);
    const ax = mix(closed.left, closed.right, u), bx = mix(target.left, target.right, u);
    const at = edge(closed.top, ax), ab = edge(closed.bottom, ax);
    const bt = edge(target.top, bx), bb = edge(target.bottom, bx);
    if (ab < at || bb < bt) continue;
    const top = mix(at, bt, t), bottom = mix(ab, bb, t);
    // 过渡期间保持轮廓外投影的自然宽度。
    for (let y = Math.floor(top) - 12; y <= Math.ceil(bottom) + 12; y++) {
      const offset = y - clamp(y, top, bottom);
      const v = clamp((y - top) / Math.max(1, bottom - top), 0, 1);
      const ay = mix(at, ab, v) + offset, by = mix(bt, bb, v) + offset;
      const i = 4 * (y * width + x);
      const alpha = mix(pixel(closed.pixels.data, ax, ay, width, height, 3),
        pixel(target.pixels.data, bx, by, width, height, 3), t);
      if (alpha < .5) continue;
      frame.data[i + 3] = alpha;
      for (let c = 0; c < 3; c++) {
        const from = pixel(closed.pixels.data, ax, ay, width, height, c);
        const to = pixel(target.pixels.data, bx, by, width, height, c);
        frame.data[i + c] = mix(from, to, t) * 255 / alpha;
      }
    }
  }
  ctx.putImageData(frame, 0, 0);
}

// 每张白衣立绘独立缓存材质、眼形与动作。
export class WhiteExpressionEyes {
  // 分别提取左右眼的虹膜、皮肤和睫毛。
  constructor(art) {
    this.art=art;
    this.eyes=EYE_ARTWORK.eyes.map((rect,index)=>{
      const {closed}=art.whiteBlinkShape[index];
      const right=Boolean(index);
      const x=right?833:487,y=right?752:735;
      const skinCtx=surface(area,area);
      skinCtx.drawImage(art,x-middle,y-middle,area,area,0,0,area,area);
      skinCtx.drawImage(art.whiteBlinkClean,x-middle,y-middle,area,area,0,0,area,area);
      return {rect,right,x,y,
        iris:readCrop(art,x-middle,y-middle,area,area),
        clean:cleanEye(art,rect),skin:skinCtx.getImageData(0,0,area,area),brush:eyelashBrush(art.whiteBlink,closed),
        closed:closedInk(art,rect,closed),symbols:new Map(),ctx:surface(rect.width,rect.height)};
    });
  }

  // 爱心叠在当前瞳孔上，其他眼形从闭眼姿态展开。
  draw(context,name,amount,time,displayWidth) {
    if(amount<=0)return;
    if(name!=='heart'&&amount<=.42){
      const scale=whiteEyeResolution(displayWidth,EYE_ARTWORK.width);
      if(!this.blink||this.scale!==scale){
        this.scale=scale;
        this.blink=createPrayerBlink(this.art,EYE_ARTWORK.eyes,scale);
      }
      this.blink(context,ease(amount/.42));
      return;
    }
    if(name!=='heart'){
      for(const {rect,clean} of this.eyes) context.drawImage(clean,rect.x,rect.y);
    }
    for(const eye of this.eyes){
      const {ctx,rect,x,y,right}=eye;
      if(!eye.symbols.has(name))eye.symbols.set(name,symbolFor(name,eye));
      const stamp=eye.symbols.get(name);
      ctx.clearRect(0,0,rect.width,rect.height);
      ctx.save();
      ctx.translate(x-rect.x,y-rect.y);
      if(name==='heart'){
        const phase=time/920*TAU-(right?.09:0);
        ctx.translate(0,5+2*Math.sin(phase));
        ctx.rotate((right?.07:-.07)+.025*Math.sin(phase));
        const s=(right?1:.93)*(1+.053*Math.sin(phase));
        ctx.scale(s,s);
        ctx.globalAlpha=amount;
      }else if(name==='spiral-eyes')ctx.rotate(time/1410*TAU-.3+(right?.28:0));
      else if(name==='omurice')ctx.rotate(right?.10:-.07);
      ctx.drawImage(stamp,-middle,-middle);
      ctx.restore();
      if(name!=='heart'&&amount<1){
        const target=columnsOf(ctx.getImageData(0,0,rect.width,rect.height));
        openSymbol(ctx,eye.closed,target,ease((amount-.42)/.58),rect);
      }
      context.drawImage(ctx.canvas,rect.x,rect.y);
    }
  }
}
