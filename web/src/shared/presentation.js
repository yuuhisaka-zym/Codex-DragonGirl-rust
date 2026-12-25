import { locale, t } from './i18n.js';

const tokenFormat = new Intl.NumberFormat(locale, { notation: 'compact', maximumFractionDigits: 2 });

export function compactTokens(value) {
  return tokenFormat.format(value ?? 0);
}

// 套餐使用官方客户端原名；未知标识原样显示，避免自行翻译或猜测档位。
export function planLabel(value) {
  const labels = {
    free: 'Free',
    go: 'Go',
    plus: 'Plus',
    pro: 'Pro 200',
    prolite: 'Pro 100',
    promax: 'Pro 500',
    team: 'Team',
    business: 'Business',
    enterprise: 'Enterprise',
    edu: 'Edu',
    apiKey: 'API Key',
    unknown: t('presentation.unknown-plan'),
  };
  return Object.hasOwn(labels, value) ? labels[value] : value || t('presentation.unknown-plan');
}

// 同一额度桶的周额度耗尽时，5h 的可用量归零；仅创建展示副本，保留真实读数以便恢复。
export function quotaAvailableWindows(windows) {
  if (!windows.some((window) => window.minutes === 10080 &&
      Number.isFinite(window.remaining) && window.remaining <= 0)) return windows;
  return windows.map((window) => window.minutes === 300
    ? { ...window, remaining: 0, isBlockedByWeeklyLimit: true }
    : window);
}

// Pro 仅有周窗口时可按偏好补一条 5 小时展示行，沿用周额度进度，保留真实窗口。
export function quotaDisplayWindows(windows, planType, showProFiveHourQuota = false) {
  if (!showProFiveHourQuota || !['pro', 'prolite', 'promax'].includes(String(planType || '').toLowerCase()) ||
      windows.length !== 1 || windows[0].minutes !== 10080) return windows;
  const weekly = windows[0];
  return [{ ...weekly, id: 'unlimited-five-hour', label: t('presentation.5-hours'), minutes: 300,
    resetsAt: null, isUnlimited: true }, weekly];
}

// 只拆分已格式化用量的数量单位，保留原数字、分隔符和未知文字，不重新换算消耗。
export function tokenDisplayParts(value) {
  const text = String(value ?? '0');
  const parts = /^([+-]?\d[\d,.]*)(万亿|萬億|万|萬|亿|億|兆|조|억|만)$/.exec(text);
  return { number: parts ? parts[1] : text, unit: parts ? parts[2] : '' };
}

const compactTurnTokens = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 });

// 默认紧凑格式最大只到 T，更大的计数使用标准单位 P。
function formatTurnTokens(value) {
  return value >= 1e15 ? `${compactTurnTokens.format(value / 1e15)}P` : compactTurnTokens.format(value);
}

// 气泡和系统通知复用三个完整指标，缓存命中率以输入总量为分母。
export function completionBubble({ input, output, cached }) {
  const metrics = [
    { label: t('presentation.input'), value: formatTurnTokens(input) },
    { label: t('presentation.output'), value: formatTurnTokens(output) },
    { label: t('dashboard.cache-hit-rate'), value: input > 0 ? `${Math.round((cached / input) * 100)}%` : '—' },
  ];
  return {
    text: t('presentation.task-complete-this-turn', { 0: metrics.map(({ label, value }) => `${label} ${value}`).join(' · ') }),
    completion: { title: t('presentation.this-turn-is-complete'), metrics },
  };
}

// 自动生成的实例名称使用中文；用户自己填写的名称原样保留。
export function instanceLabel(instance, settings = {}) {
  if (settings.aliases?.[instance.home]) return instance.name;
  if (instance.name === '默认 Codex') return t('presentation.default-instance');
  if (instance.name === '当前 Codex' && instance.origin === '环境变量') return t('presentation.current-instance');
  if (/^Codex [a-f\d]+$/i.test(instance.name || '')) return instance.name.replace(/^Codex /i, t('presentation.instance'));
  if (instance.name === 'Codex 实例') return t('presentation.app-instance');
  return instance.name || t('presentation.unnamed-instance');
}

// 历史来源值保持稳定，显示时使用当前语言。
export function originLabel(origin) {
  const keys = { Cockpit: 'presentation.multi-instance-folder', 默认目录: 'origin.default',
    环境变量: 'origin.environment', 手动添加: 'origin.manual', 运行实例: 'origin.running' };
  return Object.hasOwn(keys, origin) ? t(keys[origin]) : origin;
}

// 筛选和聚合使用日志原值，未记录的模型仅在展示时翻译。
export function modelLabel(model) {
  return !model || model === '未知模型' ? t('dashboard.unknown-model') : model;
}

// 额度名称根据窗口长度生成，历史缓存中的旧语言不影响当前显示。
export function windowLabel(minutes) {
  if (minutes === 10080) return t('quota.weekly');
  if (minutes === 300) return t('presentation.5-hours');
  if (!minutes) return t('quota.window');
  if (minutes % 1440 === 0) return t('quota.days', { count: minutes / 1440 });
  if (minutes % 60 === 0) return t('quota.hours', { count: minutes / 60 });
  return t('quota.minutes', { count: minutes });
}

// 账本沿用历史来源字段，只有展示文字随语言变化。
export function usageSourceLabel(source) {
  const keys = { '主任务': 'ui.main-task', '子代理': 'ui.subagent', '自动审核': 'ui.auto-review' };
  return Object.hasOwn(keys, source) ? t(keys[source]) : source;
}
