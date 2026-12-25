export const CHARACTER_WIDTH = 260;
export const CHARACTER_RATIO = 1182 / 1330;
export const MIN_CHARACTER_SCALE = 0.5;
export const MAX_CHARACTER_SCALE = 1.5;
export const STAGE_PADDING = 32;
export const EDGE_MARGIN = 0;
export const SNAP_DISTANCE = 28;
// 标准大小的设计画布包含椭圆、透明边距和两颗小泡，渲染和原生窗口共用同一个比例。
export const BUBBLE_SIZE = Object.freeze({ width: 242, height: 204 });
// 椭圆主体外预留两颗独立思绪泡，去掉凸点后保持主体与小泡的位置不变。
export const BUBBLE_FRAME = Object.freeze({
  inset: 8, thoughtSpace: 34, width: 16, height: 42,
  thoughtWidth: 44, thoughtHeight: 22, thoughtRoot: 8,
  thoughtGap: 12, stroke: 3.5,
});

// 将数值限制在有效范围，兼容工作区比角色更小的情况。
export function clamp(value, minimum, maximum) {
  return Math.min(Math.max(value, minimum), Math.max(minimum, maximum));
}

// 按首选大小计算实际尺寸；小屏幕临时缩小，但不改写用户的首选比例。
export function characterSize(scale, workArea, ratio = CHARACTER_RATIO) {
  const preferred = CHARACTER_WIDTH * clamp(scale, MIN_CHARACTER_SCALE, MAX_CHARACTER_SCALE);
  const width = Math.max(
    32,
    Math.min(preferred, workArea.width - EDGE_MARGIN * 2, (workArea.height - EDGE_MARGIN * 2) / ratio),
  );
  return { width: Math.round(width), height: Math.round(width * ratio) };
}

// 在角色周围预留回弹空间，避免头发和耳朵在动画中撞上原生窗口边缘。
export function stageBounds(character) {
  return {
    x: Math.round(character.x - STAGE_PADDING),
    y: Math.round(character.y - STAGE_PADDING),
    width: character.width + STAGE_PADDING * 2,
    height: character.height + STAGE_PADDING * 2,
  };
}

// 限制的是可见角色，而不是气泡或透明窗口的包围盒。
export function constrainCharacter(rect, workArea, margin = EDGE_MARGIN) {
  return {
    ...rect,
    x: Math.round(clamp(rect.x, workArea.x + margin, workArea.x + workArea.width - rect.width - margin)),
    y: Math.round(
      clamp(rect.y, workArea.y + margin, workArea.y + workArea.height - rect.height - margin),
    ),
  };
}

// 松手后再吸附，四个边缘独立判断，因此角落可以同时吸附两条边。
export function snapCharacter(rect, workArea, enabled = true) {
  const result = constrainCharacter(rect, workArea);
  if (!enabled) return result;
  const left = workArea.x + EDGE_MARGIN;
  const right = workArea.x + workArea.width - result.width - EDGE_MARGIN;
  const top = workArea.y + EDGE_MARGIN;
  const bottom = workArea.y + workArea.height - result.height - EDGE_MARGIN;
  if (Math.abs(result.x - left) <= SNAP_DISTANCE) result.x = left;
  else if (Math.abs(result.x - right) <= SNAP_DISTANCE) result.x = right;
  if (Math.abs(result.y - top) <= SNAP_DISTANCE) result.y = top;
  else if (Math.abs(result.y - bottom) <= SNAP_DISTANCE) result.y = bottom;
  return result;
}

// 按边缘锚点或相对比例记录位置，避免显示器分辨率变化后跑到屏幕之外。
export function capturePlacement(rect, display, snapEnabled = true) {
  const area = display.workArea;
  return {
    displayId: String(display.id),
    horizontal: captureAxis(rect.x, rect.width, area.x, area.width, snapEnabled),
    vertical: captureAxis(rect.y, rect.height, area.y, area.height, snapEnabled),
  };
}

// 一维位置只保存用户意图，不依赖上次窗口的绝对像素大小。
function captureAxis(position, size, start, length, snapEnabled) {
  const span = Math.max(0, length - size - EDGE_MARGIN * 2);
  const offset = position - start - EDGE_MARGIN;
  const edge = !snapEnabled
    ? null
    : Math.abs(offset) < 1
      ? 'start'
      : Math.abs(offset - span) < 1
        ? 'end'
        : null;
  return { edge, ratio: span ? clamp(offset / span, 0, 1) : 0.5 };
}

// 从持久化锚点恢复到当前工作区；初次启动默认停靠右下角。
export function restorePlacement(placement, display, size) {
  const area = display.workArea;
  return constrainCharacter(
    {
      ...size,
      x: restoreAxis(placement?.horizontal, size.width, area.x, area.width),
      y: restoreAxis(placement?.vertical, size.height, area.y, area.height),
    },
    area,
  );
}

// 吸附位置保留边距，自由位置按剩余可移动范围映射。
function restoreAxis(anchor, size, start, length) {
  const span = Math.max(0, length - size - EDGE_MARGIN * 2);
  const ratio = !anchor || anchor.edge === 'end' ? 1 : anchor.edge === 'start' ? 0 : anchor.ratio;
  return start + EDGE_MARGIN + span * clamp(ratio, 0, 1);
}

// 改大小时保留底边；横向优先保留已吸附的边，自由摆放时保留中心。
export function resizeCharacter(rect, size, placement, workArea) {
  const edge = placement?.horizontal?.edge;
  const x =
    edge === 'start'
      ? rect.x
      : edge === 'end'
        ? rect.x + rect.width - size.width
        : rect.x + (rect.width - size.width) / 2;
  return constrainCharacter({ ...size, x, y: rect.y + rect.height - size.height }, workArea);
}

// 固定档按标准画布缩放。跟随角色时，50% 档仍保留 80% 字号。
export function bubbleDimensions(characterWidth = CHARACTER_WIDTH, workArea, bubbleScale = 'auto') {
  const relative = characterWidth / CHARACTER_WIDTH;
  const automatic = relative < 1 ? 0.6 + 0.4 * relative : relative;
  const preferred = [1, 1.25, 1.5].includes(bubbleScale) ? bubbleScale : automatic;
  // 小屏幕仅临时限幅，不影响用户选中的档位。
  const scale = workArea ? Math.min(preferred, Math.max(1, workArea.width - 8) / BUBBLE_SIZE.width,
    Math.max(1, workArea.height - 8) / BUBBLE_SIZE.height) : preferred;
  return {
    width: Math.max(1, Math.round(BUBBLE_SIZE.width * scale)),
    height: Math.max(1, Math.round(BUBBLE_SIZE.height * scale)),
    scale,
  };
}

// 按上方摆放的设计坐标计算椭圆与泡链。下方摆放沿画布垂直镜像，主进程与绘制端共用同一个弧线落点。
export function bubbleOutline({ width, height }, tailX) {
  const { inset, stroke, thoughtGap } = BUBBLE_FRAME;
  const centerX = width / 2, centerY = inset + (height - BUBBLE_FRAME.height) / 2;
  const radiusX = Math.max(1, (width - BUBBLE_FRAME.width - stroke) / 2);
  const radiusY = Math.max(1, (height - BUBBLE_FRAME.height - stroke) / 2);
  const span = Math.max(0, radiusX - 20);
  const anchorX = clamp(tailX, centerX - span, centerX + span);
  const arc = radiusY * Math.sqrt(Math.max(0, 1 - ((anchorX - centerX) / radiusX) ** 2));
  const tailTop = centerY + arc + stroke / 2 + thoughtGap;
  return { centerX, centerY, radiusX, radiusY, anchorX, tailTop };
}

// 小圆泡的末端指向头侧，反推泡链在椭圆上的起点；桌面边缘夹紧窗口后也要重新换算。
function bubbleTailX(character, horizontal, x, width, scale, gap) {
  const right = horizontal === 'right';
  const tip = right ? character.x + character.width + gap + 1 : character.x - gap - 1;
  const reach = (BUBBLE_FRAME.thoughtWidth - BUBBLE_FRAME.thoughtRoot) * scale;
  const margin = (BUBBLE_FRAME.inset + BUBBLE_FRAME.stroke / 2 + 20) * scale;
  const outerMargin = Math.max(margin, reach);
  return clamp(tip - x + (right ? reach : -reach), right ? outerMargin : margin, width - (right ? margin : outerMargin));
}

// 只检查与角色横向相遇的描边和泡链，椭圆空白的角落可以靠近头像。
function bubbleHeadClearance(character, x, shape, scale, horizontal, gap) {
  const center = x + shape.centerX * scale;
  const distance = Math.max(0, character.x - center, center - character.x - character.width);
  const stroke = BUBBLE_FRAME.stroke * scale / 2;
  const normalizedX = Math.max(0, distance - gap - stroke) / (shape.radiusX * scale);
  // 距离较近时，以椭圆弧在角色一侧的最低点决定所需空间，并计入描边厚度。
  let rise = 0;
  if (normalizedX < 1) {
    const arc = shape.radiusY * Math.sqrt(1 - normalizedX ** 2);
    rise = Math.max(rise, (shape.centerY + arc) * scale + stroke + gap);
  }
  // 泡链通常完全留在头侧；侧面空间太窄时才让它从上方或下方避开角色。
  const reach = (BUBBLE_FRAME.thoughtWidth - BUBBLE_FRAME.thoughtRoot) * scale;
  const anchor = x + shape.anchorX * scale;
  const tailClear = horizontal === 'left' ? anchor + reach <= character.x - gap
    : anchor - reach >= character.x + character.width + gap;
  if (!tailClear) rise = Math.max(rise, (shape.tailTop + BUBBLE_FRAME.thoughtHeight) * scale + gap);
  return rise;
}

// 优先放在头像左上侧。贴左时镜像，贴顶时翻到下方，上下都不够时使用空间较多的一侧。
export function placeBubble(character, workArea, size = bubbleDimensions(character.width, workArea)) {
  const width = Math.min(size.width, Math.max(1, workArea.width - 8));
  const height = Math.min(size.height, Math.max(1, workArea.height - 8));
  const scale = size.scale ?? 1;
  const minimumX = workArea.x + 4;
  const maximumX = workArea.x + workArea.width - width - 4;
  const minimumY = workArea.y + 4;
  const maximumY = workArea.y + workArea.height - height - 4;
  const leftRoom = character.x - minimumX;
  const rightRoom = maximumX + width - character.x - character.width;
  const gap = Math.max(4, 6 * scale);
  // 定位的是看得见的椭圆，缩放时保持气泡内侧和头像顶角之间相同的视觉比例。
  const cardWidth = width - BUBBLE_FRAME.width * scale, cardHeight = height - BUBBLE_FRAME.height * scale;
  const overlap = Math.max(0, Math.min(character.width, character.height, cardWidth, cardHeight)) * .09;
  const inset = BUBBLE_FRAME.inset * scale;
  const neededRoom = width - inset - overlap;
  let horizontal = leftRoom < neededRoom && rightRoom > leftRoom ? 'right' : 'left';
  const preferredX = horizontal === 'left' ? character.x - neededRoom : character.x + character.width - inset - overlap;
  let x = Math.round(clamp(preferredX, minimumX, maximumX));
  let tailX = bubbleTailX(character, horizontal, x, width, scale, gap);
  const shape = bubbleOutline({ width: width / scale, height: height / scale }, tailX / scale);
  const rise = Math.max(height - BUBBLE_FRAME.thoughtSpace * scale - overlap,
    bubbleHeadClearance(character, x, shape, scale, horizontal, gap));
  const above = Math.floor(character.y - rise);
  const below = Math.ceil(character.y + character.height + rise - height);
  let side = above >= minimumY ? 'above' : 'below';
  if (above < minimumY && below > maximumY) {
    // 上下都放不下时，把完整气泡移向余量较大的一侧，避免窗口夹紧后反压到头部。
    horizontal = rightRoom > leftRoom ? 'right' : 'left';
    x = Math.round(clamp(horizontal === 'left' ? character.x - width - gap : character.x + character.width + gap, minimumX, maximumX));
    tailX = bubbleTailX(character, horizontal, x, width, scale, gap);
    side = character.y - minimumY > maximumY + height - character.y - character.height ? 'above' : 'below';
  }
  const y = clamp(side === 'above' ? above : below, minimumY, maximumY);
  return { bounds: { x, y, width, height }, side, horizontal, tailX };
}

// 原生光标轮询也使用同一个矩形判定，兼容负坐标的副显示器。
export function containsPoint(rect, point) {
  return (
    point.x >= rect.x &&
    point.y >= rect.y &&
    point.x < rect.x + rect.width &&
    point.y < rect.y + rect.height
  );
}
