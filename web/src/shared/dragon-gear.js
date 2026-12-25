import { localizedFields } from './i18n.js';
export const DEFAULT_DRAGON_EYE_COLOR = '#a78ade';
const DRAGON_GEAR_DIR = 'assets/characters/dragon-gear/';
const OUTFIT_DIR = DRAGON_GEAR_DIR + 'outfits/';
const EYE_ICON = DRAGON_GEAR_DIR + 'eye-purple.webp';
const DRAGON_PORTRAIT = 'assets/characters/codex-dragon-girl';
export const DRAGON_FOREGROUND = DRAGON_PORTRAIT + '-foreground.png';
export const DRAGON_PRAYER_EYES = DRAGON_PORTRAIT + '-prayer-eyes.webp';
// 齐刘海的短鬓在这一行以下露出不同的衣料，其余部位各款发型共用。
export const DRAGON_OUTFIT_HEM_Y = 920;
// 替换白结和流苏时，耳侧底图保留所选发型原本的耳朵和后发。
export const DRAGON_TEMPLE_RECT = Object.freeze([1008, 459, 225, 491]);
// 包头帽收起双角和呆毛，绵羊帽和鱼头套只收起中央呆毛。
export const DRAGON_CROWN_MASK = OUTFIT_DIR + 'crown-cut.webp';
export const DRAGON_CROWN_HEIGHT = 520;
export const DRAGON_COWLICK_RECT = Object.freeze([569, 0, 321, 235]);
// 合身的外衣从肩膀透出当前后发，使用与长短鬓发对应的干净肩颈底图。
export const DRAGON_BODICE_RECT = Object.freeze([380, 965, 602, 217]);

// 散发使用已验收的原生合成图，避免不同渲染后端缩放后发时改变固定部件像素。
export const DRAGON_HAIRSTYLES = Object.freeze([
  { id: 'loose', name: 'dragon-gear.loose-hair', image: DRAGON_PORTRAIT + '.png', artwork: DRAGON_PORTRAIT + '-loose.png', layered: false },
  { id: 'ponytail', name: 'dragon-gear.ponytail', mirrorRear: true },
  { id: 'twin-tails', name: 'dragon-gear.twin-tails' },
  { id: 'side-braid', name: 'dragon-gear.side-braid' },
  { id: 'double-buns', name: 'dragon-gear.double-buns' },
  { id: 'straight-bangs', name: 'dragon-gear.straight-bangs', layered: false, shortForelock: true },
].map(({
  id, name, image = DRAGON_PORTRAIT + '-' + id + '.png', artwork = image,
  layered = true, mirrorRear = false, shortForelock = false,
}) => Object.freeze(localizedFields({
  id,
  name,
  icon: DRAGON_GEAR_DIR + 'hair-' + id + '.webp',
  image,
  artwork,
  layered,
  mirrorRear,
  shortForelock,
  temple: OUTFIT_DIR + 'temple-' + (layered ? 'shared' : id) + '.webp',
  bodice: OUTFIT_DIR + 'bodice-' + (layered ? 'shared' : id) + '.webp',
}, 'name'))));

// 每套衣帽使用原画坐标的透明图层，保留所选发型和瞳色。
const seasonalOutfits = [
  { id: 'moonlit-gala', name: 'dragon-gear.moonlit-gala', replacesBodice: true },
  { id: 'pumpkin-witch', name: 'dragon-gear.little-pumpkin-witch', replacesHairpin: true },
  { id: 'crimson-count', name: 'dragon-gear.crimson-moon-count', replacesHairpin: true },
  { id: 'mint-ghost', name: 'dragon-gear.little-mint-ghost' },
  { id: 'pine-plaid', name: 'dragon-gear.pine-green-plaid', replacesHairpin: true, replacesBodice: true, hat: 'closed-cap' },
  { id: 'midnight-duffle', name: 'dragon-gear.midnight-duffle', replacesHairpin: true, replacesBodice: true, hat: 'closed-cap' },
  { id: 'gingerbread-baker', name: 'dragon-gear.gingerbread-bakery', replacesHairpin: true, replacesBodice: true },
  { id: 'milk-lamb', name: 'dragon-gear.creamy-lamb', replacesHairpin: true, replacesBodice: true, hat: 'sheep-hat' },
  { id: 'berry-lamb', name: 'dragon-gear.red-jacket-lamb', replacesHairpin: true, replacesBodice: true, hat: 'sheep-hat' },
  { id: 'plump-fish', name: 'dragon-gear.plump-fish', replacesHairpin: true, replacesBodice: true, hat: 'fish-hood' },
].map((outfit) => ({
  ...outfit,
  icon: DRAGON_GEAR_DIR + 'clothes-' + outfit.id + '.webp',
  overlay: OUTFIT_DIR + outfit.id + '.webp',
  shortHem: OUTFIT_DIR + outfit.id + '-short.webp',
}));
export const DRAGON_OUTFITS = Object.freeze([
  { id: 'white', name: 'dragon-gear.gpt-white-outfit', icon: DRAGON_GEAR_DIR + 'clothes.webp' },
  ...seasonalOutfits,
].map((outfit) => Object.freeze(localizedFields(outfit, 'name'))));

export const DRAGON_GEAR = Object.freeze([
  { id: 'horns', label: 'companion-config.horns', choices: [
    { id: 'show', name: 'dragon-gear.gpt-dragon-horns', icon: DRAGON_GEAR_DIR + 'horns.webp' },
  ] },
  { id: 'eyes', label: 'companion-config.eyes', setting: 'dragonEyeId', choices: [
    { id: 'purple', name: 'dragon-gear.gpt-purple-eyes', icon: EYE_ICON },
    { id: 'custom', name: 'dragon-gear.custom-eye-color', icon: EYE_ICON },
  ] },
  { id: 'hair', label: 'companion-config.hairstyle', setting: 'dragonHairstyleId', choices: DRAGON_HAIRSTYLES },
  { id: 'clothes', label: 'companion-config.outfit', setting: 'dragonOutfitId', choices: DRAGON_OUTFITS },
].map((slot) => Object.isFrozen(slot) ? slot : Object.freeze(localizedFields({
  ...slot,
  choices: Object.freeze(slot.choices.map((choice) => Object.isFrozen(choice)
    ? choice : Object.freeze(localizedFields(choice, 'name')))),
}, 'label'))));

// 缺少设置或导入无效编号时使用原版散发。
export function dragonHairstyle(id) {
  return DRAGON_HAIRSTYLES.find((style) => style.id === id) ?? DRAGON_HAIRSTYLES[0];
}

// 旧设置或无法识别的服饰编号回退到原画白衣。
export function dragonOutfit(id) {
  return DRAGON_OUTFITS.find((outfit) => outfit.id === id) ?? DRAGON_OUTFITS[0];
}

// 调色板只接受六位十六进制 RGB，保存与导入使用相同规则。
export function parseDragonEyeColor(value) {
  return typeof value === 'string' && /^#[0-9a-f]{6}$/i.test(value) ? value.toLowerCase() : null;
}

// 自选色以实际 RGB 为基准，GPT紫瞳直接使用原画。
export function dragonEyeTone(settings = {}) {
  return settings.dragonEyeId === 'custom' ? parseDragonEyeColor(settings.dragonEyeColor) : null;
}
