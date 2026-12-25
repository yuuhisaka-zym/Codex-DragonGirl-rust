import { locale, t } from '../shared/i18n.js';
import { translateDocument } from './i18n-dom.js';
import { BUBBLE_SIZE } from '../shared/geometry.js';
import { drawBubbleOutline, hitBubbleOutline } from './bubble-outline.js';
import { quotaResetTime } from '../shared/time.js';
import { tokenDisplayParts } from '../shared/presentation.js';

const bridge = window.dragonGirl;
const canvas = document.getElementById('canvas');
const bubble = document.getElementById('bubble');
const contentPane = document.getElementById('bubble-content');
const outline = document.getElementById('outline');
const outlinePath = document.getElementById('outline-path');
const message = document.getElementById('message');
const plan = document.getElementById('plan');
const quotaTitle = document.getElementById('quota-title');
const tail = document.getElementById('tail');
const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
// 二十秒包含气泡开场和最后一个字的渐显。标点用稍长的节拍，空格快速带过。
const PRAYER_PLAYBACK_MS = 20_000;
const PRAYER_START_MS = 100;
const PRAYER_END_MS = 400;
const PRAYER_BEATS = { '，': 1.28, '、': 1.28, '；': 1.28, '：': 1.28, '。': 1.65, '！': 1.65, '？': 1.65, '\n': 1.55, ' ': 0.5 };
let lastInteractive = null;
let lastCursor = null;
let renderedRevision = -1;
let renderedShowId = -1;
let animatedShowId = -1;
let prayerTyping = null;
let speechTransition = null;

// 所有动态内容都通过文本节点写入，账户名称与自定义模板不能注入 HTML。
function element(tag, className, text) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

// 用量沿用紫色漫画气泡；每个窗口保留真实重置时间，十格电量横向表示剩余额度。
function renderUsage(usage) {
  plan.textContent = usage.plan;
  plan.hidden = false;
  quotaTitle.hidden = true;
  const content = element('div', 'usage');
  content.dataset.multiple = String(usage.quotas.length > 1);
  for (const quota of usage.quotas) {
    const row = element('div', 'quota');
    row.dataset.low = String(quota.low);
    const heading = element('div', 'quota-heading');
    const remaining = quota.remaining > 0 && quota.remaining < 1 ? '<1' : Math.round(quota.remaining);
    // Pro 的补位行明确标注无限制，百分比与电量条的来源通过悬停和辅助功能说明。
    const reset = quota.isUnlimited
      ? { text: t('bubble.unlimited'), title: t('bubble.the-5-hour-window-has-no-separate') }
      : quotaResetTime(quota.resetsAt, usage.timezone);
    // 周限制影响可用量，保留真实 5h 重置时间，并在悬停与辅助说明中解释原因。
    const blockedNote = quota.isBlockedByWeeklyLimit ? t('dashboard.weekly-quota-is-exhausted-the-5-hour') : '';
    if (blockedNote) row.title = `${blockedNote} · ${reset.title}`;
    else if (quota.isUnlimited) row.title = reset.title;
    const resetTime = element('span', 'quota-reset', reset.text);
    resetTime.title = reset.title;
    heading.append(element('span', 'quota-label', quota.label), resetTime);
    const meter = element('div', 'quota-meter');
    const battery = element('div', 'quota-battery');
    battery.setAttribute('role', 'meter');
    battery.setAttribute('aria-label', quota.isUnlimited ? t('bubble.5-hour-progress-based-on-the-weekly') : t('bubble.remaining-quota-for', { 0: quota.label }));
    battery.setAttribute('aria-valuemin', '0');
    battery.setAttribute('aria-valuemax', '100');
    battery.setAttribute('aria-valuenow', String(quota.remaining));
    battery.setAttribute('aria-valuetext', blockedNote
      ? t('bubble.0-left', { 0: blockedNote, 1: reset.title })
      : quota.isUnlimited ? t('bubble.unlimited-5-hour-window-weekly-quota-remaining', { 0: remaining }) : t('bubble.left', { 0: remaining, 1: reset.title }));
    // 每格保留实际填充比例，低于 10% 仍可分辨，零额度不点亮任何格子。
    for (let index = 0; index < 10; index += 1) {
      const segment = element('span', 'battery-segment');
      segment.style.setProperty('--fill', `${Math.max(0, Math.min(1, quota.remaining / 10 - index)) * 100}%`);
      segment.setAttribute('aria-hidden', 'true');
      battery.append(segment);
    }
    const value = element('span', 'quota-value', remaining);
    value.append(element('span', 'quota-unit', '%'));
    meter.append(battery, value);
    row.append(heading, meter);
    content.append(row);
  }
  if (usage.relay) content.append(renderRelayEstimate(usage.relay));
  if (usage.quotaNote) content.append(element('p', 'quota-note', usage.quotaNote));
  const footer = element('div', 'usage-footer');
  const today = element('div', 'today');
  // 今日用量整行居中，文字与数字使用同一小字号自然连排，数字仅通过颜色区分。
  const tokens = tokenDisplayParts(usage.tokens);
  today.append(
    element('span', 'metric-label', t('ui.today')),
    document.createTextNode(' '),
    element('span', 'metric-value', tokens.number),
    document.createTextNode(tokens.unit ? '' : ' '),
    element('span', 'metric-unit', tokens.unit ? `${tokens.unit} ${t('ui.tokens')}` : t('ui.tokens')),
  );
  today.setAttribute('aria-label', t('bubble.used-tokens-today', { 0: usage.tokens }));
  footer.append(today);
  content.append(footer);
  message.replaceChildren(content);
}

// 只去掉整段台词最后一个句末标点，保留句中的停顿和换行。
function withoutFinalPunctuation(text) {
  return text.endsWith('...') ? text : text.replace(/[。！？.!?]$/, '');
}

// 中转站估算单独成组，数值与单位可换行，并沿用气泡已有的滚动区域。
function renderRelayEstimate({ rows, note }) {
  const group = element('div', 'relay-estimate');
  const details = element('dl', 'relay-metrics');
  for (const { name, value } of rows) {
    const row = element('div', '');
    row.append(element('dt', '', name), element('dd', '', value));
    details.append(row);
  }
  group.append(details, element('p', 'quota-note', note));
  return group;
}

// Tokens 与中转站费用各用自己的指标组，保留原来的输入、输出和缓存命中率。
function renderCompletion({ title, metrics, relay }) {
  const details = element('dl', 'completion-details');
  details.setAttribute('aria-label', t('bubble.usage-for-this-turn'));
  for (const { label, value } of metrics) {
    const metric = element('div', 'completion-metric');
    metric.append(element('dt', 'completion-label', label), element('dd', 'completion-value', value));
    details.append(metric);
  }
  message.replaceChildren(element('div', 'completion-title', withoutFinalPunctuation(title)));
  // 中转站完成提醒优先显示三个金额指标，其余本轮用量继续向下阅读。
  if (relay) message.append(renderRelayEstimate(relay));
  if (metrics.length) message.append(details);
}

// 判断文字是否处于固定椭圆内部，只调整内容容器，不再根据文字改写气泡尺寸。
function contentFitsEllipse() {
  const rect = bubble.getBoundingClientRect();
  const inset = 5 * rect.width / bubble.offsetWidth;
  const radiusX = Math.max(1, rect.width / 2 - inset);
  const radiusY = Math.max(1, rect.height / 2 - inset);
  const walker = document.createTreeWalker(contentPane, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    if (!walker.currentNode.textContent.trim()) continue;
    const range = document.createRange();
    range.selectNodeContents(walker.currentNode);
    for (const line of range.getClientRects()) {
      if (!line.width || !line.height) continue;
      for (const x of [line.left, line.right]) {
        for (const y of [line.top, line.bottom])
          if (((x - rect.x - rect.width / 2) / radiusX) ** 2 +
              ((y - rect.y - rect.height / 2) / radiusY) ** 2 > 1) return false;
      }
    }
  }
  return true;
}

// 固定外框内优先完整排版，放不下的内容进入居中的安全滚动区域，保留全部文字。
function measure(model, scrollTop = 0) {
  document.body.dataset.compact = 'false';
  contentPane.scrollTop = 0;
  // 通知先利用椭圆中央的宽度保留整句，文字碰到弧线或需要滚动时恢复较窄的内容区。
  const layout = document.body.dataset.layout;
  if ((layout === 'usage' || (layout === 'text' && model.kind === 'notice')) &&
      (contentPane.scrollHeight > contentPane.clientHeight + 1 || !contentFitsEllipse()))
    document.body.dataset.compact = 'true';
  const scrollable = contentPane.scrollHeight > contentPane.clientHeight + 1;
  // 测量在未滚动的坐标中进行，结束后恢复已有阅读位置，不让后台刷新把长内容推回顶部。
  contentPane.scrollTop = Math.min(scrollTop, Math.max(0, contentPane.scrollHeight - contentPane.clientHeight));
  const label = model.kind === 'usage'
    ? t('bubble.click-the-companion-or-bubble-for-a')
    : model.kind === 'prayer' ? t('bubble.click-to-dismiss-the-prayer-scroll-to')
    : t('ui.click-to-dismiss');
  bubble.setAttribute('aria-label', scrollable && model.kind !== 'prayer'
    ? t('bubble.scroll-to-read-more', { 0: label })
    : label);
  bridge.measureBubble({
    revision: model.revision,
    width: model.maxWidth,
    height: model.maxHeight,
  });
}

// 收起或更换内容时取消动画帧和预留字宽，旧祷文不能再写入新的气泡。
function stopPrayerTyping() {
  if (!prayerTyping) return;
  cancelAnimationFrame(prayerTyping.frame);
  prayerTyping = null;
  delete document.body.dataset.typing;
  delete message.dataset.pending;
  message.setAttribute('aria-live', 'polite');
}

// 新行出现后缓缓滚到末尾。对比上次写入的坐标，用户开始回看时让出滚动控制。
function followPrayerEnd(typing, now, scrollTop, atEnd) {
  const following = atEnd || scrollTop === typing.followedTop;
  const remaining = following ? contentPane.scrollHeight - contentPane.clientHeight - scrollTop : 0;
  if (remaining <= 0) {
    typing.followedTop = null;
    return;
  }
  // 按帧间隔减速，最后至少滚动一像素，避免取整后停在终点前。
  const fraction = reducedMotion.matches ? 1 : 1 - Math.exp((typing.frameTime - now) / 45);
  contentPane.scrollTop = scrollTop + Math.max(1, remaining * fraction);
  typing.followedTop = contentPane.scrollTop;
}

// 按绘制帧逐字显现并平滑跟随；轻微迟到可补偿，长时间挂起后也只补一个字。
function typePrayerFrame(now) {
  const typing = prayerTyping;
  if (!typing) return;
  const reveal = now >= typing.nextAt;
  if (reveal && typing.next === typing.letters.length) {
    // 最后的渐显和停留结束后才通知主进程，让气泡跟着震荡波收起。
    delete document.body.dataset.typing;
    message.setAttribute('aria-live', 'polite');
    bridge.prayerTyped(typing.id);
    return;
  }
  if (reveal || typing.followedTop !== null) {
    const scrollTop = contentPane.scrollTop;
    const atEnd = contentPane.scrollHeight - contentPane.clientHeight - scrollTop <= 2;
    if (reveal) {
      const { letter, pending } = typing.letters[typing.next++];
      message.append(element('span', 'prayer-letter', letter));
      message.dataset.pending = pending;
      typing.nextAt = typing.next === typing.letters.length
        ? now + PRAYER_END_MS
        : Math.max(typing.nextAt, now - 16) + typing.beatMs * (PRAYER_BEATS[letter] ?? 1);
    }
    followPrayerEnd(typing, now, scrollTop, atEnd);
  }
  typing.frameTime = now;
  typing.frame = requestAnimationFrame(typePrayerFrame);
}

// 在气泡完成排版后开打，正文用纯文本写入，逐字变化不打扰屏幕阅读器。
function startPrayerTyping(model) {
  const prayerWords = new Intl.Segmenter(locale, { granularity: 'word' });
  const prayerGraphemes = new Intl.Segmenter(locale, { granularity: 'grapheme' });
  // 按字素播放，给同一单词和不能开行的标点预留字宽，避免半个单词打到一半才换行。
  const letters = Array.from(prayerWords.segment(model.text)).flatMap(({ segment: word, index }) => {
    const punctuation = model.text.slice(index + word.length).match(/^[，。！？、；：]+/)?.[0] ?? '';
    return Array.from(prayerGraphemes.segment(word), ({ segment: letter, index: offset }) => ({
      letter,
      pending: word.slice(offset + letter.length) + punctuation,
    }));
  });
  // 按节拍分配正文时长。短句也沿用接近默认祷文的语速。
  const beats = letters.slice(0, -1).reduce((sum, { letter }) => sum + (PRAYER_BEATS[letter] ?? 1), 0);
  const beatMs = Math.min(60, (PRAYER_PLAYBACK_MS - PRAYER_START_MS - PRAYER_END_MS) / Math.max(1, beats));
  message.setAttribute('aria-live', 'off');
  message.replaceChildren();
  document.body.dataset.typing = 'true';
  const now = performance.now();
  prayerTyping = {
    id: model.typingId, letters, beatMs, next: 0, nextAt: now + PRAYER_START_MS, frameTime: now, followedTop: null,
    frame: requestAnimationFrame(typePrayerFrame),
  };
}

// 文字和椭圆轮廓共用交互入口，用量切换为一条语录，再点收起。
function advanceFromContent() {
  bridge.advanceBubble();
}

// 原生滚动条隐藏后保留方向键和翻页阅读，长内容仍完整存在于滚动容器中。
function scrollFromKeyboard(event) {
  if (contentPane.scrollHeight <= contentPane.clientHeight + 1) return false;
  const steps = { ArrowDown: 24, ArrowUp: -24, PageDown: contentPane.clientHeight, PageUp: -contentPane.clientHeight };
  if (Object.hasOwn(steps, event.key)) contentPane.scrollTop += steps[event.key];
  else if (event.key === 'Home') contentPane.scrollTop = 0;
  else if (event.key === 'End') contentPane.scrollTop = contentPane.scrollHeight;
  else return false;
  event.preventDefault();
  return true;
}

// 在同一个气泡内切换语录时，先淡出旧内容，再淡入新句子，期间保留椭圆和泡链。
function updateBubble(model) {
  // The Rust bubble stays alive briefly after native dismissal. Stop the
  // typing loop and the speech transition before they can repopulate it.
  if (!model) {
    stopPrayerTyping();
    speechTransition = null;
    for (const animation of canvas.getAnimations({ subtree: true })) animation.cancel();
    message.replaceChildren();
    document.body.dataset.ready = 'false';
    return;
  }
  const showId = model.showId ?? 0;
  // 旧布局不能覆盖已经排队的新台词，淡出期间只保留最新的同一轮内容。
  if (model.revision < (speechTransition?.model.revision ?? renderedRevision) || showId < renderedShowId) return;
  const changingToSpeech = showId === renderedShowId && document.body.dataset.ready === 'true'
    && document.body.dataset.kind === 'usage' && model.kind === 'speech' && !reducedMotion.matches;
  if (!changingToSpeech) {
    speechTransition?.animation.cancel();
    speechTransition = null;
    render(model);
    return;
  }
  if (speechTransition) {
    speechTransition.model = model;
    return;
  }
  const animation = contentPane.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 85, easing: 'ease-in', fill: 'forwards' });
  const transition = { model, animation };
  speechTransition = transition;
  animation.onfinish = () => {
    if (speechTransition !== transition) return;
    speechTransition = null;
    animation.cancel();
    render(transition.model);
    if (!reducedMotion.matches)
      contentPane.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 150, easing: 'ease-out', fill: 'backwards' });
  };
}

// 内容版本只负责排版，显示轮次独立控制整颗气泡的入场动画。
function render(model) {
  const showId = model.showId ?? 0;
  const opening = showId !== renderedShowId;
  const keepVisible = !opening && document.body.dataset.ready === 'true';
  const sameTyping = prayerTyping !== null && prayerTyping.id === model.typingId;
  const noticeId = String(model.noticeId ?? '');
  // 调整大小时保留同一条语录的阅读位置，换新语录才回到开头。
  const keepScroll = !opening && document.body.dataset.kind === model.kind &&
    (model.kind === 'usage' || (model.kind === 'speech' && message.textContent === withoutFinalPunctuation(model.text))
      || (noticeId && document.body.dataset.noticeId === noticeId)
      || (model.kind === 'prayer' && (sameTyping || model.typingId == null)));
  const scrollTop = keepScroll ? contentPane.scrollTop : 0;
  if (!sameTyping) stopPrayerTyping();
  if (opening) {
    renderedShowId = showId;
    // 只有新一轮打开才结束旧动画，后台更新不能打断正在进行的淡入或把透明度跳回零。
    for (const node of [outline, bubble, tail, contentPane])
      for (const animation of node.getAnimations()) animation.cancel();
  } else if (document.body.dataset.kind === 'speech' && model.kind !== 'speech') {
    // 新通知覆盖语录时立即恢复内容的正常透明度。
    for (const animation of contentPane.getAnimations()) animation.cancel();
  }
  document.body.dataset.side = model.side;
  document.body.dataset.horizontal = model.horizontal || 'left';
  document.body.dataset.kind = model.kind;
  document.body.dataset.noticeId = noticeId;
  document.body.dataset.layout = model.usage ? 'usage' : model.completion ? 'completion' : 'text';
  document.body.dataset.multiple = String((model.usage?.quotas.length || 0) > 1);
  if (renderedRevision !== model.revision || !keepVisible) {
    renderedRevision = model.revision;
    if (!keepVisible) document.body.dataset.ready = 'false';
    document.documentElement.style.setProperty('--bubble-scale', String(model.scale));
    plan.hidden = true;
    if (model.usage) renderUsage(model.usage);
    else if (model.completion) renderCompletion(model.completion);
    else if (!sameTyping) {
      // 角色语录和普通通知在写入气泡时处理句尾，测量回传沿用原始内容版本。
      const text = model.kind === 'task-time' ? model.text.replace(' · ', '\n') : model.typingId == null ? model.text : '';
      message.textContent = model.kind === 'speech' || model.kind === 'notice' ? withoutFinalPunctuation(text) : text;
    }
    measure(model, scrollTop);
  }
  drawBubbleOutline(canvas, outlinePath, tail, model);
  const measured = model.measuredRevision === model.revision;
  const ready = keepVisible || measured;
  document.body.dataset.ready = String(ready);
  // 原生坐标可能先于排版回执到达；椭圆就绪或方向改变后用原地鼠标再做一次真实路径命中。
  if (ready && lastCursor) routeCursor(lastCursor, !keepVisible);
  if (ready && model.typingId != null && !sameTyping) startPrayerTyping(model);
  if (!measured || animatedShowId === showId) return;
  animatedShowId = showId;
  if (showId === 0 || reducedMotion.matches) return;
  for (const node of [outline, bubble, tail])
    node.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 160, easing: 'ease-out' });
}

// 直接按完整椭圆命中，移除凸点后的空白与两颗独立小泡都继续穿透。
function routeCursor(point, refresh = false) {
  lastCursor = point;
  const enabled = document.body.dataset.ready === 'true' && hitBubbleOutline(outlinePath, point);
  if (enabled === lastInteractive && !refresh) return;
  lastInteractive = enabled;
  bridge.interactive(enabled);
}

// 等字体可用后再测量首屏，避免初始化阶段的替代字体把气泡撑大。
async function start() {
  await document.fonts.ready;
  // 设计画布大小固定，切换语录、额度或角色比例时只更新实际缩放值。
  document.documentElement.style.setProperty('--max-width', `${BUBBLE_SIZE.width}px`);
  document.documentElement.style.setProperty('--max-height', `${BUBBLE_SIZE.height}px`);
  bridge.onBubble(updateBubble);
  const model = await bridge.bootstrap();
  translateDocument();
  updateBubble(model);
  bridge.onCursor(point => routeCursor(point, point.refresh === true));
  bridge.onInputState((enabled) => {
    lastInteractive = enabled;
  });
  window.addEventListener('pointermove', (event) => routeCursor({ x: event.clientX, y: event.clientY }));
  window.addEventListener('pointerleave', () => routeCursor({ x: -1, y: -1 }));
  window.addEventListener('pagehide', stopPrayerTyping);
  bubble.addEventListener('click', advanceFromContent);
  outline.addEventListener('click', advanceFromContent);
  bubble.addEventListener('keydown', (event) => {
    if (scrollFromKeyboard(event)) return;
    // 键盘激活与鼠标点击行为一致，Esc 单独保留收起操作。
    if (['Enter', ' '].includes(event.key)) {
      event.preventDefault();
      advanceFromContent();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      bridge.closeBubble();
    }
  });
  bridge.ready();
}

// 初始化异常时保持窗口透明、不可交互，并留下明确的诊断信息。
start().catch((error) => console.error('气泡初始化失败：', error));
