import { locale, t, DEFAULT_BUBBLE_TEMPLATE } from './src/shared/i18n.js';
import { planLabel, quotaAvailableWindows, quotaDisplayWindows, windowLabel } from './src/shared/presentation.js';
import { apiUsageBubbleText, apiUsageEstimateDisplay, apiUsageFor, apiUsageReadingText } from './dashboard/shared/api-usage-display.js';

const tokens = new Intl.NumberFormat(locale, { notation: 'compact' });

export function bubbleFor(i, settings, today, timezone) {
  if (!i) return { text: '还没有发现 Codex 实例', usage: null };
  const planType = i.account?.type === 'apiKey' ? 'apiKey' : i.account?.planType || i.quota?.buckets[0]?.plan;
  const quotas = i.stale ? [] : (i.quota?.buckets || []).flatMap(bucket =>
    quotaAvailableWindows(bucket.windows).map(window => ({
      ...window,
      label: (i.quota.buckets.length > 1 ? bucket.name + ' · ' : '') + windowLabel(window.minutes),
      low: window.remaining <= settings.lowQuota,
    })));
  const source = apiUsageFor(i);
  const relay = apiUsageEstimateDisplay(source);
  const apiText = apiUsageBubbleText(source);
  const quota = i.quotaUnavailable ? t('dashboard.instance-quota-unavailable')
    : i.stale ? t('dashboard.quota-refresh-pending') : quotas.map(window =>
      window.label + ' ' + (window.remaining > 0 && window.remaining < 1 ? '<1' : Math.round(window.remaining)) + '%',
    ).join(' · ') || t('dashboard.no-quota-data');
  const vars = {
    name:'Codex',
    plan: !i.account && !planType && (i.quotaUnavailable || apiText) ? t('api-usage.provider') : planLabel(planType),
    quota: relay || (!quotas.length && apiText) ? apiText : quota,
    tokens: tokens.format(today || 0),
    status: t(({ working:'dashboard.working-2', complete:'dashboard.task-completed',
      error:'dashboard.task-failed' })[i.taskState] || 'dashboard.waiting-for-an-update'),
  };
  Object.assign(vars, { 实例:vars.name, 套餐:vars.plan, 额度:vars.quota, 今日用量:vars.tokens, 任务状态:vars.status });
  const standard = settings.bubbleTemplate === DEFAULT_BUBBLE_TEMPLATE;
  const template = standard ? t('bubble.default-template') : settings.bubbleTemplate;
  return {
    text: template.replace(/\{([^{}\s]+)\}/g, (placeholder, key) => Object.hasOwn(vars,key) ? vars[key] : placeholder)
      .slice(0, relay ? 1000 : 220),
    usage: standard ? {
      plan: vars.plan, quotas: quotaDisplayWindows(quotas, planType, settings.showProFiveHourQuota),
      quotaNote: relay ? (source.relay.balance ? relay.readingStatus : apiUsageReadingText(source))
        : apiText || (quotas.length ? '' : quota),
      relay, tokens: vars.tokens, timezone,
    } : null,
  };
}
