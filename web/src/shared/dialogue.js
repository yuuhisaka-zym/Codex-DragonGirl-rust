import { localizedDialogue, t } from './i18n.js';
import { GPT_NIANG_QUOTES } from './gpt-niang-quotes.js';

// 保留祷文的完整空格和标点，由气泡按当前宽度换行。
export function prayerText() {
  return t('dialogue.prayer');
}

function dialoguePool(kind, characterId) {
  const lines = localizedDialogue(characterId, kind) ?? localizedDialogue(characterId, 'chat')
    ?? localizedDialogue('dragon', kind) ?? localizedDialogue('dragon', 'chat');
  return kind === 'chat' && characterId === 'dragon'
    ? lines.concat(GPT_NIANG_QUOTES) : lines;
}

export function dialogueLine(kind, index = 0, characterId = 'dragon') {
  const lines = dialoguePool(kind, characterId);
  return lines[Math.abs(index) % lines.length];
}

// 均匀抽取，直接跳过上次的下标，避免连续重复。
export function nextChatIndex(previous, random = Math.random) {
  const size = dialoguePool('chat', 'dragon').length;
  if (size < 2) return 0;
  if (previous == null) return Math.floor(random() * size);
  const index = Math.floor(random() * (size - 1));
  return index >= previous % size ? index + 1 : index;
}
