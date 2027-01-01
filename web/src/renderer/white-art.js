import { EYE_ARTWORK } from '../shared/gaze.js';
import { loadWhiteEyeShape } from './white-blink.js';

const root = new URL('../../assets/characters/white-art/', import.meta.url);

// 检查解码尺寸，避免图层与标定坐标错位。
export async function loadLayer(url, width = EYE_ARTWORK.width, height = EYE_ARTWORK.height) {
  const image = new Image();
  image.src = url;
  await image.decode();
  if (image.naturalWidth !== width || image.naturalHeight !== height)
    throw new Error('龙娘画稿与动作坐标不符：' + url);
  return image;
}

// 四种原装发型共用闭眼图和眼部底图。
export async function loadWhiteEyelids(hair) {
  const { width, height } = EYE_ARTWORK;
  const url = suffix => new URL(`original/loose-${suffix}.webp`, root);
  const [whiteBlink, whiteBlinkClean, whiteBlinkShape] = await Promise.all([
    loadLayer(url('blink'), width, height), loadLayer(url('clean'), width, height), loadWhiteEyeShape(hair),
  ]);
  return { whiteBlink, whiteBlinkClean, whiteBlinkShape };
}
