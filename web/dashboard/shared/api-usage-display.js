import { locale, t } from './i18n.js';
import { windowLabel } from './presentation.js';

const currencies = new Set(Intl.supportedValuesOf('currency'));
const formats = new Map();

// 显式配置的查询来源优先，未配置时可直接展示 Codex 网关公开的月度用量。
export function apiUsageFor(instance) {
  if (instance.apiUsage) return instance.apiUsage;
  if (!instance.quota?.gatewayUsage) return null;
  return { type: 'gateway', reading: instance.quota.gatewayUsage, stale: instance.stale };
}

// 官方 API 按组织或选定项目标注，网关和中转站各自保留实际计量范围。
export function apiUsageLabel(source) {
  if (source.type === 'openai') return t(source.scoped ? 'api-usage.openai-project' : 'api-usage.openai-organization');
  return t(`api-usage.source-${source.type}`);
}

// 金额保留币种本身的小数位数。极小的非零费用改用有效数字，避免显示成零。
function formatValue(value, unit) {
  const currency = currencies.has(unit?.toUpperCase()) ? unit.toUpperCase() : '';
  const tiny = value !== 0 && Math.abs(value) < 0.000001;
  const key = `${locale}/${currency}/${tiny}`;
  if (!formats.has(key)) {
    formats.set(key, new Intl.NumberFormat(locale, {
      ...(currency ? { style: 'currency', currency, currencyDisplay: 'code' } : {}),
      ...(tiny ? { notation: 'scientific', maximumSignificantDigits: 4 } : { maximumFractionDigits: 6 }),
    }));
  }
  const suffix = unit === 'points' ? t('api-usage.points') : unit;
  return formats.get(key).format(value) + (!currency && suffix ? ` ${suffix}` : '');
}

// Key 限额和账户钱包都可能显示已用值，用来源标识避免误读。
export function apiMetricLabel({ kind, value, unit, window, scope, basis }) {
  const period = window === 'today' ? t(basis === 'actual-cost' ? 'api-usage.provider-today' : 'ui.today') : window === '1m' ? t('api-usage.monthly')
    : window === '1d' ? t('api-usage.daily') : window === '7d' ? t('api-usage.weekly')
    : window === '5h' ? windowLabel(300) : window === 'subscription' ? t('api-usage.subscription-window') : '';
  const name = [scope && t(`api-usage.scope-${scope}`), period,
    t(`api-usage.metric-${kind === 'unlimited' ? 'limit' : kind}`)].filter(Boolean).join(' · ');
  return { name, value: kind === 'unlimited' ? t('bubble.unlimited') : formatValue(value, unit) };
}

// 差值保留原计量范围，余额单独标注账户或 Key。未取得读数和真实的零值分别显示。
export function apiUsageEstimateDisplay(source, currentTurn = false) {
  const relay = source?.relay;
  if (!relay?.enabled) return null;
  const { today, last, balance } = relay;
  const unknown = t('api-usage.estimate-unknown');
  // 自定义口径没有单位时仅显示服务商的原始数值。
  const amountRow = (key, amount, fallback) => ({
    name: [t(key), amount?.scope && t(`api-usage.scope-${amount.scope}`)].filter(Boolean).join(' · '),
    value: amount ? formatValue(amount.value, amount.unit) : fallback,
  });
  const lastStatus = last?.status === 'loading' ? t('api-usage.loading')
    : last?.status === 'unavailable' ? t('api-usage.estimate-no-reading') : unknown;
  // 站点明确提供的今日实扣优先展示，并提示其日期口径；过期读数仍可查看本机今日估算。
  const providerToday = !source.error && !source.stale && source.reading?.metrics.find(
    (item) => item.kind === 'cost' && item.window === 'today' && item.basis === 'actual-cost');
  const observedToday = providerToday ? null : today;
  const rows = [
    amountRow(currentTurn ? 'api-usage.estimate-turn' : 'api-usage.estimate-last', last?.amount, lastStatus),
    providerToday ? amountRow('api-usage.provider-today-cost', providerToday, unknown)
      : amountRow('api-usage.estimate-today', observedToday, unknown),
    balance ? apiMetricLabel(balance) : { name: t('api-usage.estimate-available'), value: unknown },
  ];
  const methods = [...new Set([last?.amount?.kind, observedToday?.kind].filter(Boolean))];
  const cached = balance && (source.error || source.stale || !source.reading);
  const unscoped = [last?.amount, observedToday].some((amount) => amount && !amount.scope);
  const readingStatus = source.error ? t(`api-usage.error-${source.error}`) : '';
  const note = [...methods.map((kind) => t(`api-usage.estimate-from-${kind}`)),
    unscoped && t('api-usage.estimate-scope-unspecified'), t('api-usage.estimate-shared'),
    cached && t('api-usage.cached')].filter(Boolean).join(' · ');
  return { rows, note, readingStatus, ...(providerToday ? { providerToday: true } : {}),
    ...(last?.status === 'loading' ? { pending: true } : {}) };
}

// 对原始额度读数保留窗口、原单位和来源账期，供气泡在无差值时继续展示。
export function apiUsageReadingText(source) {
  if (!source) return '';
  const items = source.reading?.metrics;
  // Key 本身没有上限时，账户余额仍可能耗尽，优先把余额和 Key 限制一起放进气泡。
  const balance = items?.find((item) => item.kind === 'balance' && item.scope === 'account');
  const summary = balance ? [items[0], balance].filter((item, index, all) => all.indexOf(item) === index) : items?.slice(0, 2);
  const values = summary?.map((item) => {
    const label = apiMetricLabel(item);
    return `${label.name} ${label.value}`;
  }).join(' · ');
  if (values) return [source.reading.period ? t('api-usage.period', { 0: source.reading.period })
    : source.type === 'gateway' ? t('api-usage.monthly') : '', values,
    source.error || source.stale ? t('api-usage.cached') : ''].filter(Boolean).join(' · ');
  if (source.error) return t(`api-usage.error-${source.error}`);
  return t(source.loading ? 'api-usage.loading' : 'api-usage.pending');
}

// 自定义模板的额度占位符也能展示差值和读取状态，原有报表保持自己的摘要。
export function apiUsageBubbleText(source) {
  const estimate = apiUsageEstimateDisplay(source);
  if (!estimate) return apiUsageReadingText(source);
  return [...estimate.rows.map(({ name, value }) => `${name} ${value}`), estimate.note, estimate.readingStatus]
    .filter(Boolean).join(' · ');
}
