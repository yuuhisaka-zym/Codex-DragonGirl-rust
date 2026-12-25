// GitHub 发布说明只呈现文本段落、标题和列表，不加载 HTML、图片或第三方链接。
export function renderReleaseNotes(target, text = '', empty = '') {
  const content = document.createDocumentFragment();
  let list;
  for (const line of (text.trim() || empty).split(/\r?\n/)) {
    const clean = line.trim().replace(/!?\[([^\]]*)\]\([^)]+\)/g, '$1').replace(/\*\*|\x60/g, '');
    if (!clean) {
      list = null;
      continue;
    }
    const bullet = /^[-*]\s+/.test(clean);
    if (bullet && !list) {
      list = document.createElement('ul');
      content.append(list);
    }
    if (!bullet) list = null;
    const element = document.createElement(bullet ? 'li' : /^#{1,6}\s/.test(clean) ? 'h4' : 'p');
    element.textContent = clean.replace(/^(?:#{1,6}|[-*])\s+/, '');
    (list || content).append(element);
  }
  target.replaceChildren(content);
}
