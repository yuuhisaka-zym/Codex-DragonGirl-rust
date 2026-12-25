import { BUBBLE_FRAME, BUBBLE_SIZE, bubbleOutline } from '../shared/geometry.js';

export function drawBubbleOutline(frame, path, tail, model) {
  const shape = bubbleOutline(BUBBLE_SIZE, model.tailX / model.scale);
  const { centerX, radiusX, radiusY, anchorX, tailTop } = shape;
  const below = model.side === 'below';
  const rightSide = model.horizontal === 'right';
  const centerY = below ? BUBBLE_SIZE.height - shape.centerY : shape.centerY;
  frame.dataset.side = model.side;
  frame.dataset.horizontal = model.horizontal || 'left';
  path.setAttribute('d', [
    `M ${centerX} ${centerY - radiusY}`,
    `A ${radiusX} ${radiusY} 0 0 1 ${centerX + radiusX} ${centerY}`,
    `A ${radiusX} ${radiusY} 0 0 1 ${centerX} ${centerY + radiusY}`,
    `A ${radiusX} ${radiusY} 0 0 1 ${centerX - radiusX} ${centerY}`,
    `A ${radiusX} ${radiusY} 0 0 1 ${centerX} ${centerY - radiusY} Z`,
  ].join(' '));
  const tailLeft = rightSide ? anchorX + BUBBLE_FRAME.thoughtRoot - BUBBLE_FRAME.thoughtWidth : anchorX - BUBBLE_FRAME.thoughtRoot;
  tail.style.left = `${tailLeft}px`;
  tail.style.top = `${below ? BUBBLE_SIZE.height - tailTop - BUBBLE_FRAME.thoughtHeight : tailTop}px`;
}

// 鼠标命中根据实际缩放后的椭圆笔画和填充范围计算，透明角落及小泡继续穿透。
export function hitBubbleOutline(path, point) {
  const matrix = path.getScreenCTM();
  if (!matrix) return false;
  const local = new DOMPoint(point.x, point.y).matrixTransform(matrix.inverse());
  return path.isPointInFill(local) || path.isPointInStroke(local);
}
