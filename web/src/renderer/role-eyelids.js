import { WHITE_EYE_SHAPES } from './white-eye-shapes.js';
import { ROLE_OPEN_EYES } from './role-eye-shapes.js';
import { paintRoleFace } from './role-fringes.js';

// 把闭眼睫毛居中到各自虹膜，并让外眼角和两鬓留出间隙。
const closedOffsets = {
  gemini:  [[ 6,  0], [-12,  0]],
  claude:  [[12,  1], [ -6,  0]],
  whale:   [[ 3, -1], [-14,  0]],
  zimi:    [[ 9,  0], [-11, -2]],
  qwen:    [[13,  1], [ -5,  0]],
  glm:     [[ 5,  0], [-12,  1]],
  grok:    [[ 3,  0], [-17,  1]],
  minimax: [[ 7, -3], [-15, -5]],
  doulong: [[ 5,  3], [-20,  0]],
};

// 豆龙的虹膜比原版更宽，露额的两侧也没有刘海。逐列标定睫毛上下缘和虹膜下缘。
const doulongOpen = [
  [
    [351,682,686,686], [354,676,692,692], [358,672,695,695], [362,669,697,697], [370,666,696,696],
    [384,660,690,690], [390,658,688,688], [392,658,687,739], [395,657,686,755],
    [400,655,684,769], [406,653,682,780],
    [418,650,679,793], [430,647,675,802], [446,643,671,810], [462,640,668,815],
    [478,638,666,816], [494,637,664,815], [510,636,664,811], [526,636,664,803],
    [542,637,664,791], [554,638,664,777], [562,641,663,763], [566,643,661,753],
    [570,647,657,738], [571,649,655,733],
  ],
  [
    [712,664,664,750], [716,664,664,771], [719,662,666,782], [722,657,670,788], [726,654,674,796],
    [734,651,676,808], [746,651,678,822], [758,651,678,831], [774,652,680,840],
    [790,654,682,845], [806,656,685,847], [822,659,689,847], [838,663,693,845],
    [854,667,698,839], [870,672,703,831], [886,678,708,818], [898,683,714,802],
    [906,686,717,787], [910,688,718,775], [915,690,721,759], [916,691,722,722],
    [938,701,733,733], [954,710,741,741], [962,715,740,740], [968,721,736,736], [971,727,731,731],
  ],
];

function shiftedContour(points, dx, dy) {
  return points.map(([x, ...ys]) => [x + dx, ...ys.map(y => y + dy)]);
}

function strokeLash(ctx, columns) {
  ctx.fillStyle = '#070c21';
  ctx.beginPath();
  for (const [x, top] of columns) ctx.lineTo(x, top);
  for (let i = columns.length - 1; i >= 0; i--) ctx.lineTo(columns[i][0], columns[i][2]);
  ctx.closePath();
  ctx.fill();
}

// 仅补回睫毛遮住的外侧脸线和鬓发，避开眉毛与腮红。
function paintDoulongLids(ctx, right, sample) {
  const temple = right ? 'M904 659 C922 689 938 704 938 753' : 'M382 647 C367 663 382 672 376 706 Q372 724 372 740';
  const cheek = right
    ? 'H931 C912 893 686 892 699 735 L704 636 Q776 624 904 659 Z'
    : 'H382 Q385 770 391 784 C425 842 530 851 568 789 Q604 726 587 618 Q464 606 382 647 Z';
  const hair = right ? 'Q1001 767 983 700 Q940 702 904 659 Z' : 'Q337 710 348 670 L382 647 Z';
  ctx.save();
  ctx.fillStyle = sample(622, 767);
  ctx.fill(new Path2D(temple + cheek));
  ctx.fillStyle = right ? sample(974, 755) : sample(355, 708);
  ctx.fill(new Path2D(temple + hair));
  if (right) {
    ctx.fillStyle = sample(950, 692);
    ctx.fill(new Path2D('M936 681 C934 703 947 718 948 757 H958 Q966 716 968 681 Z'));
  }
  ctx.strokeStyle = right ? sample(937, 758, true) : sample(372, 722, true);
  ctx.lineWidth = 9;
  ctx.lineCap = 'round';
  ctx.stroke(new Path2D(temple));
  ctx.restore();
}

export function roleEyelids(art, roleId) {
  const whiteBlinkClean = new OffscreenCanvas(art.naturalWidth, art.naturalHeight);
  const whiteBlink = new OffscreenCanvas(art.naturalWidth, art.naturalHeight);
  const clean = whiteBlinkClean.getContext('2d');
  const blink = whiteBlink.getContext('2d');
  // 一次读取眼区，所有取色都在内存中完成。管理窗口的静态预览不创建这些图层。
  const swatch = new OffscreenCanvas(690, 254).getContext('2d', { willReadFrequently: true });
  swatch.drawImage(art, -330, -590);
  const pixels = swatch.getImageData(0, 0, 690, 254).data;
  const sample = (x, y, outline = false) => {
    let i = ((y - 590) * 690 + x - 330) * 4;
    if (outline) {
      const end = i + 14 * 4;
      for (let j = i - 14 * 4; j <= end; j += 4)
        if (pixels[j + 1] < pixels[i + 1]) i = j;
    }
    return 'rgb(' + pixels[i] + ',' + pixels[i + 1] + ',' + pixels[i + 2] + ')';
  };
  const doulong = roleId === 'doulong';
  const shapes = doulong ? doulongOpen : ROLE_OPEN_EYES[roleId];
  const whiteBlinkShape = closedOffsets[roleId].map(([dx, dy], index) => {
    if (doulong) paintDoulongLids(clean, index, sample);
    else paintRoleFace(clean, roleId, index, sample);
    return {
      fixedFace: true,
      open: shapes[index],
      closed: shiftedContour(WHITE_EYE_SHAPES.loose[index].closed, dx, dy),
    };
  });
  blink.drawImage(whiteBlinkClean, 0, 0);
  for (const { closed } of whiteBlinkShape) strokeLash(blink, closed);
  return { whiteBlink, whiteBlinkClean, whiteBlinkShape };
}
