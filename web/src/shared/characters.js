import { localizedFields } from './i18n.js';
import { DRAGON_HAIRSTYLES, dragonHairstyle } from './dragon-gear.js';

const ORIGIN = new URL('../../', import.meta.url).href;

// 内置角色以稳定编号区分；自定义图片仍独立保存，不覆盖任何内置原画。
export const CHARACTERS = Object.freeze([
  {
    id: 'dragon', name: 'ui.dragongirl', image: dragonHairstyle().image, avatar: 'assets/characters/avatars/dragon.webp',
  },
].map((character) => Object.freeze(localizedFields(character, 'name'))));
export const DEFAULT_CHARACTER_ASSET = ORIGIN + CHARACTERS[0].image;
// 内置发型沿用原画坐标，共用眼区和表情。
const DRAGON_ASSETS = new Set(DRAGON_HAIRSTYLES.map(({ image }) => ORIGIN + image));
// 无效或旧版角色编号回退到龙娘，导入配置不能引入任意文件路径。
export function characterById(id) {
  return CHARACTERS.find((character) => character.id === id) || CHARACTERS[0];
}

// 只有内置龙娘的立绘使用标定的眼区和表情。
export function isDragonAsset(asset) {
  return DRAGON_ASSETS.has(asset);
}

// 导入图片不会借用内置角色的动画。
export function characterByAsset(asset = DEFAULT_CHARACTER_ASSET) {
  return isDragonAsset(asset) ? CHARACTERS[0] : null;
}
