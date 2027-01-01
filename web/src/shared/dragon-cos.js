// 整套角色与原装的发型、瞳色、服饰分别保存。只有白名单中的资源会被载入。
const directory = 'assets/characters/roles/';
function roleArtwork(id, name) {
  return Object.freeze({
    id, name,
    image: directory + id + '.webp',
    icon: directory + id + '-icon.webp',
  });
}

// 仅列出默认开放的角色，顺序与角色栏的解锁顺序相同。
export const DRAGON_COS = Object.freeze([
  ['gemini', 'Gemini'],
  ['claude', 'Claude'],
  ['whale', '大肥鱼'],
  ['zimi', 'KIMI'],
  ['qwen', '千问'],
  ['glm', 'GLM'],
  ['grok', 'Grok'],
  ['minimax', 'MiniMax'],
].map(([id, name]) => roleArtwork(id, name)));

export const DOULONG = roleArtwork('doulong', '豆龙');

export function dragonCos(id) {
  if (id === DOULONG.id) return DOULONG;
  return DRAGON_COS.find(role => role.id === id) ?? null;
}

export function equippedDragonCos(settings) {
  const role = dragonCos(settings?.dragonCosId);
  return role === DOULONG && settings.dragonDoulongUnlocked !== true ? null : role;
}

// 原装始终保留双角，不改写其他角色共用的显隐偏好。
export function roleHornsVisible(role, preference) {
  return !role || preference !== false;
}
