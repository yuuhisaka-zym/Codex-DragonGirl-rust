import chinese from '../../locales/zh-CN.js';
export { chinese as defaultCatalog };

export const locale = 'zh-CN';
export const DEFAULT_BUBBLE_TEMPLATE = chinese.messages['bubble.default-template'];

// 命名占位符支持不同语序，参数始终作为文本交给界面。
export function t(key, values) {
  const message = Object.hasOwn(chinese.messages, key) ? chinese.messages[key] : key;
  if (!values) return message;
  return message.replace(/\{(\w+)\}/g, (placeholder, name) =>
    Object.hasOwn(values, name) ? String(values[name]) : placeholder);
}

export function defaultText(key) {
  return chinese.messages[key];
}

export function diagnosticText(text) { return text; }

// 历史版本的译文与界面词条一起随安装包分发。
export function releaseTranslation(version) {
  return chinese.releases[version];
}

// 素材和测试保留稳定编号，展示名称在读取时使用当前语言。
export function localizedFields(definition, ...fields) {
  for (const field of fields.length ? fields : Object.keys(definition)) {
    const key = definition[field];
    Object.defineProperty(definition, field, { enumerable: true, configurable: false, get: () => t(key) });
  }
  return definition;
}

export function localizedDialogue(character, kind) {
  return chinese.dialogues[character]?.[kind];
}
