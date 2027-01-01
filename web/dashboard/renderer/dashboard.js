import { DEFAULT_BUBBLE_TEMPLATE, diagnosticText, locale, t } from '../shared/i18n.js';
import { translateDocument } from './i18n-dom.js';
import { ChangelogView } from './changelog.js';
import { ResetTrackerView } from './reset-tracker.js';
import { eventAudioId } from '../shared/audio-library.js';
import { SoundLibraryView } from './sound-library.js';
import { enhanceSelects, syncSelects, closeSelects, destroySelects } from './select.js';
import { compactTokens as compact, planLabel, instanceLabel, modelLabel, originLabel, quotaAvailableWindows, usageSourceLabel, windowLabel } from '../shared/presentation.js';
import { SoundEngine } from './audio.js';
import { dayKey, midnight, formatterForZone, resolveTimeZone, SYSTEM_TIMEZONE } from '../shared/time.js';
import { ledgerQuery, projectName, projectOptions, rangeDays } from '../shared/ledger-filter.js';
import { activityCalendar } from '../shared/activity.js';
import { activityLineAnchor, renderActivityLine, renderHeatmap } from './activity-chart.js';
import { AccountActivityView } from './account-activity.js';
import { COMPANION_SWITCHES, DEFAULT_STATE } from '../shared/state.js';
import { PRICE_DATE } from '../shared/pricing.js';
import { CompanionConfigView } from './companion-config.js';
import { bindAppUpdates } from './app-updates.js';
import { DASHBOARD_THEMES, SYSTEM_DASHBOARD_THEME } from '../shared/dashboard-theme.js';
import { bindDashboardTheme } from './dashboard-theme.js';
import { ApiUsageEditor } from './api-usage.js';
import { apiMetricLabel, apiUsageEstimateDisplay, apiUsageFor, apiUsageLabel } from '../shared/api-usage-display.js';
const bridge = window.dragonGirl,
  sound = new SoundEngine();
const applyDashboardTheme = bindDashboardTheme(bridge.onDashboardSystemTheme);
let state,
  draft,
  appearance,
  activeTab = 'overview',
  activeSettingsTab = 'appearance',
  report,
  filter = {},
  toastTimer,
  replaceSettings = false,
  reportLoading = false,
  reportRequest = 0,
  failedReportScope,
  threadPage = 1,
  activityMode = 'heatmap',
  activityYear,
  activityScope,
  refreshing = false,
  tooltipTarget;
const THREAD_PAGE_SIZE = 20;
const accountCards = new Map();
let companionConfig, soundLibrary, changelog, resetTracker, apiUsageEditor;
let dashboardVisible, activityView;
let audioRepair;
let renderStatus;
let startupRequest = 0, startupTimer;
let indexedReport, threadChildren;
const $ = (selector) => document.querySelector(selector);
const names = {
  press: 'dashboard.press',
  release: 'dashboard.release',
  complete: 'dashboard.task-completed',
  error: 'dashboard.task-failed',
  question: 'dashboard.waiting-for-reply',
  approval: 'dashboard.waiting-for-approval',
  update: 'dashboard.rust-update',
  quota: 'dashboard.quota-alert',
};
// 所有用户或日志文本以 textContent 创建，避免注入 HTML。
function node(tag, className, text) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = String(text);
  return element;
}
// 所有 IPC 错误都显示为可见反馈，操作失败不假装保存成功。
async function call(command, value) {
  try {
    return await bridge.command(command, value);
  } catch (error) {
    toast(error.message.replace(/^Error invoking remote method [^:]+: Error: /, ''));
    throw error;
  }
}
// 轻量提示不会阻塞其他账号的数据更新。
function toast(message) {
  $('#toast').textContent = message;
  $('#toast').hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => ($('#toast').hidden = true), 5000);
}
// 复用各处既定的数字精度与日期格式，后台刷新时直接格式化最新数值。
const moneyPrecision = { minimumFractionDigits: 2, maximumFractionDigits: 2 };
const resetFields = { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' };
let standardMoney, compactMoney, resetClock, creditExpiry, activityDate, readingClock, readingDate;

// 自动模式跟随主进程检测到的系统时区，设置表单保留原始偏好。
function reportingZone(preference = state.settings.timezone) {
  return resolveTimeZone(preference, state.systemZone);
}

// 首次进入设置再加载全部时区，五个常用选项保留本地化名称和靠前位置。
function fillTimeZones(preference) {
  const select = $('#timezone');
  if (!select.dataset.loaded) {
    const pinned = new Set([...select.options].map(option => option.value));
    // 部分 ICU 版本仍以旧地名枚举时区，两种英文拼写都能搜索到同一项。
    const aliases = new Map([
      ['Asia/Calcutta', 'Asia/Kolkata'], ['Asia/Katmandu', 'Asia/Kathmandu'],
      ['Europe/Kiev', 'Europe/Kyiv'], ['Asia/Rangoon', 'Asia/Yangon'],
    ]);
    const zones = Intl.supportedValuesOf('timeZone').filter(zone => !pinned.has(zone));
    select.append(...zones.map(zone => new Option(
      aliases.has(zone) ? `${aliases.get(zone)} (${zone.split('/').pop()})` : zone.replaceAll('_', ' '), zone,
    )));
    select.dataset.loaded = 'true';
  }
  // 旧版保存的合法别名可能不在本机的标准列表里，不能静默切回自动模式。
  if (![...select.options].some(option => option.value === preference)) select.add(new Option(preference, preference));
  updateSystemZone();
}

// 更新自动项的实际时区，不改动尚未提交的选择。
function updateSystemZone() {
  const option = $('#timezone').options[0];
  // 搜索具体城市时优先选中固定项，不会误选当前恰好相同的自动项。
  option.dataset.searchText = t('ui.system-time-zone', { zone: '' });
  option.textContent = t('ui.system-time-zone', { zone: reportingZone(SYSTEM_TIMEZONE) });
}

function applyFormats() {
  standardMoney = new Intl.NumberFormat(locale, moneyPrecision);
  compactMoney = new Intl.NumberFormat(locale, { ...moneyPrecision, notation: 'compact' });
  resetClock = formatterForZone(locale, resetFields);
  const clock = { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' };
  readingClock = formatterForZone(locale, clock);
  readingDate = formatterForZone(locale, { ...clock, year: 'numeric', month: 'short', day: 'numeric' });
  creditExpiry = formatterForZone(locale, { ...resetFields, year: 'numeric' });
  activityDate = formatterForZone(locale, { year: 'numeric', month: 'numeric', day: 'numeric' });
}

// 金额明确保留未知状态，人民币只按用户设置的参考汇率换算。
function money(value) {
  if (value === null || value === undefined) return t('dashboard.unpriced');
  const cny = state.settings.currency === 'CNY';
  const amount = value * (cny ? state.settings.exchangeRate : 1);
  const format = Math.abs(amount) >= 10000 ? compactMoney : standardMoney;
  return `${format.format(amount)} ${cny ? t('ui.cny') : t('ui.usd')}`;
}
// 覆盖率以 Tokens 为分母，空账本与尚未读完的账本分别提示。
function pricingCoverage(data) {
  if (!data) return t('dashboard.reading-local-records');
  if (!data.total) return t('dashboard.no-usage-in-this-period');
  const coverage = Math.round(data.coverage * 100);
  // 有用量缺失或仅覆盖极小一部分时，避免百分比四舍五入成 100% 或 0%。
  const displayed = coverage === 100 && data.pricedTokens < data.total ? '>99'
    : coverage === 0 && data.pricedTokens > 0 ? '<1' : coverage;
  return t('dashboard.pricing-coverage', { 0: displayed });
}
// 绝对日期和倒计时同时展示，不把计时器结束当作后台已恢复额度。
function resetText(time) {
  if (!time) return t('dashboard.reset-time-unavailable');
  const remaining = time - Date.now(),
    localTime = resetClock(reportingZone()).format(time),
    absolute = localTime.replace('/', '.');
  if (remaining <= 0) return t('dashboard.waiting-for-reset-confirmation', { 0: absolute });
  const minutes = Math.ceil(remaining / 60000),
    days = Math.floor(minutes / 1440),
    hours = Math.floor((minutes % 1440) / 60);
  return t('dashboard.in-h-m', { 0: days ? days + t('dashboard.d') : '', 1: hours, 2: minutes % 60, 3: absolute });
}
// 重置卡提示只展示服务返回的可用数量与到期信息，缺失明细不推测为永久有效。
function resetCreditText(credits, stale) {
  const lines = [t('dashboard.reset-credits-available', { 0: credits.count })];
  if (stale) lines.push(t('dashboard.last-reading-expired-refresh-pending'));
  if (credits.count === 0) lines.push(t('dashboard.no-reset-credits-available'));
  else if (!credits.details?.length) lines.push(t('dashboard.no-expiry-details-from-the-service'));
  else {
    const format = creditExpiry(reportingZone());
    for (const [index, credit] of credits.details.entries()) {
      const expiry = !credit.expiryKnown
        ? t('dashboard.expiry-unknown')
        : credit.expiresAt === null
          ? t('dashboard.no-expiry')
          : t('dashboard.expires', { 0: format.format(credit.expiresAt), 1: credit.expiresAt <= Date.now() ? t('dashboard.refresh-pending') : '' });
      lines.push(t('dashboard.credit', { 0: index + 1, 1: expiry }));
    }
    if (credits.details.length < credits.count) lines.push(t('dashboard.no-expiry-details-for-the-remaining-credits'));
  }
  return lines.join('\n');
}
const pageTitles = {
  overview: ['ui.account-overview', 'ui.view-quota-and-usage-for-each-instance'],
  usage: ['ui.usage-ledger', 'activity.subtitle'],
  'dragon-config': ['ui.companion-setup', 'dashboard.dragon-appearance'],
  'reset-tracker': ['resets.title', 'resets.subtitle'],
  changelog: ['changelog.title'],
  settings: ['ui.system-settings', 'dashboard.manage-appearance-sounds-and-statistics'],
};

function renderPageHeader() {
  const [title, subtitle] = pageTitles[activeTab];
  $('#title').textContent = t(title);
  $('#subtitle').hidden = !subtitle;
  $('#subtitle-copy').textContent = subtitle ? t(subtitle) : '';
  $('#toggle-filter').hidden = activeTab !== 'usage';
  $('#activity-scope').hidden = activeTab !== 'usage';
  $('#connection').hidden = activeTab === 'usage';
  const history = activeTab === 'changelog';
  const hideUsageStatus = history || activeTab === 'dragon-config' || activeTab === 'reset-tracker';
  $('.header-actions').hidden = hideUsageStatus;
  $('.page-footer').hidden = hideUsageStatus;
  $('#changelog-actions').hidden = !history;
  $('#reset-actions').hidden = activeTab !== 'reset-tracker';
  $('#index-state').hidden = hideUsageStatus || !$('#index-state').textContent;
}

// 账户选择跟随整个账本，官方查询只在用户查看官方图表时启动。
function syncLedgerActivity() {
  activityView?.sync(state, filter, activeTab === 'usage' && dashboardVisible && $('#activity-source').value === 'official');
}

// 路由只切换本地内容区，设置草稿不因切页丢失。
function switchTab(tab) {
  if (!Object.hasOwn(pageTitles, tab)) return;
  if (tab !== 'settings') soundLibrary?.stopPreview();
  if (activeTab === 'dragon-config' && tab !== activeTab) companionConfig.showSlot(null);
  closeSelects();
  activeTab = tab;
  hideChartTooltip();
  $('#content-scroll').scrollTop = 0;
  for (const section of document.querySelectorAll('.view')) section.hidden = section.id !== tab;
  for (const button of document.querySelectorAll('.main-nav button')) {
    const selected = button.dataset.tab === tab;
    button.classList.toggle('selected', selected);
    if (selected) button.setAttribute('aria-current', 'page');
    else button.removeAttribute('aria-current');
  }
  $('#settings-save-bar').hidden = tab !== 'settings';
  renderPageHeader();
  syncLedgerActivity();
  if (tab === 'overview') renderOverview();
  if (tab === 'usage') {
    if (report?.revision === reportKey() && failedReportScope === undefined) renderActivity();
    else void loadReport();
  }
  if (tab === 'dragon-config') companionConfig.open(state.settings);
  resetTracker?.setActive(tab === 'reset-tracker');
  if (tab === 'changelog') void changelog.open();
  if (tab === 'settings') {
    if (!draft) fillSettings(state.settings);
    switchSettingsTab(activeSettingsTab);
  }
}

// 设置分类使用固定行布局，同一份草稿在分类之间保留。
function switchSettingsTab(tab) {
  closeSelects();
  if (tab !== 'sound') soundLibrary.stopPreview();
  activeSettingsTab = tab;
  for (const pane of document.querySelectorAll('[data-settings-pane]'))
    pane.hidden = pane.dataset.settingsPane !== tab;
  for (const button of document.querySelectorAll('[data-settings-tab]')) {
    const selected = button.dataset.settingsTab === tab;
    button.classList.toggle('selected', selected);
    if (selected) button.setAttribute('aria-current', 'page');
    else button.removeAttribute('aria-current');
  }
  $('#content-scroll').scrollTop = 0;
  // 进入声音页后再读取本机库及原声状态，其他分类无需构建七组音效选项。
  if (tab === 'sound') {
    void soundLibrary.refresh().catch(() => {});
    void refreshAudioStatus();
  }
}

// 所有修改通过同一入口标记，底部保存栏准确反映草稿状态。
function markDirty() {
  $('#dirty-hint').textContent = t('dashboard.unsaved-changes');
  $('#dirty-hint').dataset.dirty = 'true';
  syncRenderMode();
}

// WebView2 的 GPU 选项在进程启动时确定，保存的偏好、表单草稿和当前状态可能不同。
function syncRenderMode() {
  if (!renderStatus) return;
  const { active, restartAllowed } = renderStatus;
  const saved = state.settings.renderMode;
  const selected = $('#render-mode').value;
  const restart = $('#restart-pet');
  const dirty = $('#dirty-hint').dataset.dirty === 'true';
  restart.hidden = active === saved || selected !== saved;
  restart.disabled = restart.hidden || !restartAllowed || dirty || $('#save-settings').disabled;
  let hint = active === 'low-memory' ? '当前为低内存模式。' : '当前为普通模式。';
  if (selected !== saved) {
    hint += selected === active ? '保存即可沿用当前模式。' : '保存并重启挂件后切换模式。';
  } else if (active !== saved) {
    if (!restartAllowed) hint += '偏好已保存，演示和测试期间无法重启。';
    else if (dirty) hint += '请先保存或放弃其他修改，再重启挂件。';
    else hint += '偏好已保存，重启挂件后生效。';
  }
  $('#render-status').textContent = hint;
}

// 滑块、数值和填充条同步更新，保持各行同一视觉基线。
function updateRange(input) {
  const min = Number(input.min) || 0,
    max = Number(input.max) || 1;
  input.style.setProperty(
    '--range-progress',
    `${Math.max(0, Math.min(100, ((Number(input.value) - min) / (max - min)) * 100))}%`,
  );
  if (input.name === 'scale')
    $('#scale-label').textContent = `${Math.round(Number(input.value) * 100)}%`;
  if (input.name === 'volume')
    $('#volume-label').textContent = `${Math.round(Number(input.value) * 100)}%`;
}
// 指标卡复用同一数据结构，空值不会被格式化成费用零。
function metrics(target, items) {
  const signature = JSON.stringify(items);
  if (target.dataset.metrics === signature) return;
  target.dataset.metrics = signature;
  target.replaceChildren(
    ...items.map(([label, value, note]) => {
      const card = node('article', 'metric');
      card.append(
        node('div', 'metric-label', label),
        node('div', 'metric-value', value),
        node('div', 'metric-note', note),
      );
      return card;
    }),
  );
}
// 简洁柱图提供每日用量提示，可在无图形库的离线安装包中使用。
function chart(target, daily, limit = 30) {
  const entries = Object.entries(daily || {})
      .sort(([a], [b]) => a.localeCompare(b))
      .slice(-limit),
    max = Math.max(1, ...entries.map(([, v]) => v));
  const signature = JSON.stringify(entries);
  if (target.dataset.chart === signature) return;
  target.dataset.chart = signature;
  target.replaceChildren();
  if (!entries.length) {
    target.append(node('p', 'empty', t('dashboard.no-local-usage-records')));
    return;
  }
  for (const [day, value] of entries) {
    const column = node('div', 'chart-col'),
      bar = node('div', 'chart-bar');
    bar.style.height = `${Math.max(2, (value / max) * 105)}px`;
    chartHint(bar, `${day}\n${compact(value)} ${t('ui.tokens')}`);
    column.append(bar, node('span', 'chart-label', entries.length > 15 ? day.slice(8) : day.slice(5)));
    target.append(column);
  }
}
// 账户与图表共用即时提示，键盘聚焦也能查看，不依赖系统 title 延迟。
function chartHint(element, text, key) {
  element.tabIndex = 0;
  element.dataset.tooltip = text;
  if (key) element.dataset.tooltipKey = key;
  element.setAttribute('aria-label', text.replaceAll('\n', ' · '));
  // 鼠标和键盘都结束查看时才收起，旧节点的离开事件不能关闭新的提示。
  const hide = (event) => {
    const otherState = event.type === 'blur' ? ':hover' : ':focus-visible';
    if (tooltipTarget === element && !element.matches(otherState)) hideChartTooltip();
  };
  element.addEventListener('pointerenter', () => showTooltip(element));
  // 滚动或调整窗口后继续移动鼠标，也能重新显示当前元素的提示。
  element.addEventListener('pointermove', () => {
    if (tooltipTarget !== element) showTooltip(element);
  });
  element.addEventListener('focus', () => showTooltip(element));
  element.addEventListener('pointerleave', hide);
  element.addEventListener('blur', hide);
}
// 固定提示避开视口边界，并将无障碍描述绑定到当前悬停或聚焦的元素。
function showTooltip(element, rect = element.getBoundingClientRect()) {
  const tooltip = $('#chart-tooltip');
  // 同一徽标随列表移动时只更新位置，明细变化时才更新无障碍描述的内容。
  if (tooltipTarget !== element) {
    tooltipTarget?.removeAttribute('aria-describedby');
    tooltipTarget = element;
    element.setAttribute('aria-describedby', tooltip.id);
  }
  if (tooltip.textContent !== element.dataset.tooltip) tooltip.textContent = element.dataset.tooltip;
  tooltip.hidden = false;
  // 滚动时复用已测的徽标位置，先读完提示尺寸再写坐标，避免左右定位之间再次触发布局。
  const width = tooltip.offsetWidth, height = tooltip.offsetHeight;
  const top = rect.top > height + 16 ? rect.top - height - 8 : rect.bottom + 8;
  tooltip.style.left = `${Math.max(8, Math.min(window.innerWidth - width - 8, rect.x + (rect.width - width) / 2))}px`;
  tooltip.style.top = `${Math.max(8, Math.min(window.innerHeight - height - 8, top))}px`;
}
// 收起详情时同时解除触发元素的无障碍关联。
function hideChartTooltip() {
  $('#chart-tooltip').hidden = true;
  tooltipTarget?.removeAttribute('aria-describedby');
  tooltipTarget = null;
}
// 布局变化后，仍在悬停或聚焦的可见重置卡继续显示详情，离开可视区时收起。
function syncAccountTooltip(badge) {
  if (badge?.matches('.reset-credits:is(:hover, :focus)')) {
    const rect = badge.getBoundingClientRect();
    const clip = $('#content-scroll').getBoundingClientRect();
    if (rect.bottom > clip.top && rect.top < clip.bottom &&
        rect.right > clip.left && rect.left < clip.right) {
      showTooltip(badge, rect);
      return;
    }
  }
  hideChartTooltip();
}
// 累计卡固定使用本机账本，热力图和折线图使用用户明确选中的来源。
function renderActivity() {
  const target = $('#usage-chart');
  if (target.contains(tooltipTarget)) hideChartTooltip();
  const zone = reportingZone();
  const today = dayKey(Date.now(), zone);
  const bounds = filter.range ? rangeDays(filter.range, today) : filter;
  const { scope } = ledgerSelection(zone, today);
  // 查询期间仅保留当前范围的本机记录，旧账户或旧日期的合计不能出现在新范围。
  const data = report?.scope === scope ? report : null;
  const official = $('#activity-source').value === 'official';
  const view = official ? activityView.display(bounds, scope) : { daily: data?.daily || {}, total: data?.total, latest: '' };
  const summary = $('#activity-summary');
  renderLedgerMetrics(data, failedReportScope === scope);
  // 模型、会话和费率明细必须与当前筛选范围一致，等新报告返回再显示。
  $('#model-distribution').hidden = !data;
  $('.records-panel').hidden = !data;
  $('#pricing-details').hidden = !data?.unpriced.length;
  summary.title = view.title || '';
  // 首次读取尚未完成时，活动图也不显示一个临时的零用量汇总。
  if (view.total == null) {
    target.replaceChildren();
    summary.textContent = view.note || '';
    $('.activity-legend').hidden = true;
    return;
  }
  const dates = Object.keys(view.daily);
  const years = [...new Set(dates.map(day => day.slice(0, 4)))].sort().reverse();
  if (!years.length) years.push((bounds.fromDay || bounds.toDay || today).slice(0, 4));
  // 本机与官方可能跨年且返回顺序不同。自动选择始终跟随最新年份，只有手动选择才固定。
  const year = years.includes(String(activityYear)) ? activityYear : Number(years[0]);
  const select = $('#activity-year');
  select.replaceChildren(...years.map(year => new Option(t('dashboard.label', { 0: year }), year)));
  select.value = String(year);
  syncSelects(select.parentElement);
  // 以服务返回的日期为准，跨时区时不截掉官方最新一天。
  const lastDay = view.latest > today ? view.latest : today;
  const weeks = activityCalendar(view.daily, year, lastDay, bounds);
  const days = weeks.flatMap(week => week.days);
  // 同一筛选的后台刷新保持历史阅读位置，换年、换账户或主动筛选时回到最新日期。
  const chartScope = JSON.stringify([year, activityView.account, filter, official]);
  const anchor = chartScope === activityScope ? activityLineAnchor(target) : undefined;
  activityScope = chartScope;
  target.replaceChildren();
  target.dataset.mode = activityMode;
  if (activityMode === 'heatmap') renderHeatmap(target, weeks, days, chartHint);
  else renderActivityLine(target, days, chartHint, anchor);
  const yearly = t('dashboard.tokens-active-days', {
    0: year, 1: compact(weeks.at(-1).cumulative), 2: days.filter(day => day.value > 0).length,
  });
  summary.textContent = [yearly, view.note].filter(Boolean).join(' · ');
  $('.activity-legend').hidden = activityMode !== 'heatmap';
}
// 保留原报表及更新时间，额外展示可独立恢复的中转站观测和本轮估算状态。
function apiUsageCard(source) {
  const reading = source.reading;
  const block = node('section', 'account-api-summary');
  const label = [apiUsageLabel(source), reading?.period ? t('api-usage.period', { 0: reading.period }) : ''].filter(Boolean).join(' · ');
  block.append(node('h3', '', label));
  const estimate = apiUsageEstimateDisplay(source);
  if (estimate) {
    const values = node('dl', 'account-api-metrics');
    for (const { name, value } of estimate.rows) {
      const row = node('div', '');
      row.append(node('dt', '', name), node('dd', '', value));
      values.append(row);
    }
    block.append(values, node('p', 'hint', estimate.note));
  }
  if (reading) {
    const values = node('dl', 'account-api-metrics');
    for (const item of reading.metrics) {
      if (estimate && source.relay.balance?.kind === item.kind && source.relay.balance?.scope === item.scope && !item.window) continue;
      if (estimate?.providerToday && item.kind === 'cost' && item.window === 'today' && item.basis === 'actual-cost') continue;
      const metric = apiMetricLabel(item);
      const row = node('div', '');
      row.append(node('dt', '', metric.name), node('dd', '', item.kind === 'tokens' ? compact(item.value) : metric.value));
      values.append(row);
    }
    // 查询时间与重置时间跟随账本时区，缓存额外写明日期，报表月份仍由来源决定。
    const time = (source.error || source.stale ? readingDate : readingClock)(reportingZone()).format(reading.capturedAt);
    const updated = t('dashboard.updated-at', { 0: time });
    const details = [source.error || source.stale ? t('api-usage.cached') : '', updated,
      reading.resetsAt ? resetText(reading.resetsAt) : ''].filter(Boolean);
    if (values.childElementCount) block.append(values);
    block.append(node('p', 'hint', details.join(' · ')));
    if (reading.reached) block.append(node('p', 'hint account-api-warning', t('api-usage.reached')));
    if (reading.partial) block.append(node('p', 'hint account-api-warning', t('api-usage.partial')));
  }
  if (source.error) block.append(node('p', 'hint account-api-warning', t(`api-usage.error-${source.error}`)));
  else if (source.loading || !reading) block.append(node('p', 'hint', t(source.loading ? 'api-usage.loading' : 'api-usage.pending')));
  return block;
}

// 每个实例单独显示实时性和错误，共用账户时标明共享而不合计百分比。
function accountCard(instance) {
  const card = node('article', 'account'),
    header = node('div', 'account-head'),
    badges = node('div', 'account-badges'),
    plan = instance.account?.planType || instance.quota?.buckets[0]?.plan || null;
  // 重置卡与套餐并排放在卡片右上角，详情只在悬停或键盘聚焦时展开。
  const credits = instance.quota?.resetCredits;
  if (credits) {
    const badge = node('span', 'reset-credits', t('dashboard.reset-credits', { 0: credits.count }));
    chartHint(badge, resetCreditText(credits, instance.stale), instance.id);
    badges.append(badge);
  }
  const api = apiUsageFor(instance);
  const provider = !instance.account && !plan && (instance.quotaUnavailable || api);
  badges.append(node('span', 'plan', provider ? t('api-usage.provider') : planLabel(instance.account?.type === 'apiKey' ? 'apiKey' : plan)));
  header.append(
    node('div', 'account-name', instanceLabel(instance, state.settings)),
    badges,
  );
  // 今日用量按当前实例统计，放到运行信息旁，避免在额度下方重复占用一整行。
  const meta = node('div', 'account-meta');
  meta.append(
    node(
      'span',
      instance.running ? 'online' : '',
      instance.running ? t('dashboard.running-processes', { 0: instance.pids.length }) : t('dashboard.stopped'),
    ),
    node('span', '', `· ${originLabel(instance.origin)}`),
    node(
      'span',
      'account-usage',
      state.today
        ? t('dashboard.tokens-today', { 0: compact(state.today.homes[instance.id]) })
        : t('dashboard.calculating-today-s-usage'),
    ),
  );
  card.append(header, meta);
  const duplicate = state.instances.find(
    (i) => i.id !== instance.id && instance.identity && i.identity === instance.identity,
  );
  if (duplicate)
    card.append(
      node(
        'div',
        'account-note',
        t('dashboard.shares-account-quota-with-local-usage-is', { 0: instanceLabel(duplicate, state.settings) }),
      ),
    );
  if (instance.quota?.buckets.length) {
    for (const bucket of instance.quota.buckets) {
      if (instance.quota.buckets.length > 1) card.append(node('span', 'muted', bucket.name));
      for (const window of quotaAvailableWindows(bucket.windows)) {
        const row = node(
            'div',
            `quota-row ${instance.stale ? 'stale' : ''} ${window.remaining <= 20 ? 'critical' : window.remaining <= 50 ? 'warning' : ''}`,
          ),
          top = node('div', 'quota-top'),
          track = node('div', 'track'),
          fill = node('div', 'fill');
        if (window.isBlockedByWeeklyLimit) row.title = t('dashboard.weekly-quota-is-exhausted-the-5-hour');
        top.append(
          node('span', '', windowLabel(window.minutes)),
          node(
            'span',
            'quota-value',
            t('dashboard.left', { 0: window.remaining > 0 && window.remaining < 1 ? t('dashboard.less-than-1') : window.remaining.toFixed(0) }),
          ),
        );
        fill.style.width = `${window.remaining}%`;
        track.append(fill);
        row.append(top, track, node('div', 'quota-reset', resetText(window.resetsAt)));
        card.append(row);
      }
    }
    if (instance.quota.allowed === false)
      card.append(node('div', 'account-note error-note', t('dashboard.the-service-reports-that-standard-quota-is')));
  } else if (!api) {
    // 额度接口未开放时使用普通说明，连接错误另由实际诊断展示。
    const note = instance.quotaUnavailable ? t('api-usage.configure-hint')
      : instance.loading ? t('dashboard.fetching-official-quota') : t('dashboard.no-quota-data-yet');
    card.append(node('div', 'account-note', note));
  }
  if (api) card.append(apiUsageCard(api));
  // 尚无订阅读数时，已配置的独立 API 来源有自己的连接状态。保留实际的 CLI 错误和过期提示。
  if (instance.error || (instance.stale && !instance.quotaUnavailable && (instance.quota || !api)))
    card.append(
      node(
        'div',
        'account-note error-note',
        diagnosticText(instance.error) || (instance.quota ? t('dashboard.last-reading-expired-refresh-pending') : t('dashboard.disconnected')),
      ),
    );
  const foot = node('div', 'account-footer'), actions = node('div', 'account-actions'),
    focus = node('button', '', instance.running ? t('dashboard.find-window') : t('dashboard.view-ledger'));
  focus.dataset.accountAction = 'focus';
  focus.addEventListener('click', () => {
    if (instance.running) void call('focus', instance.id);
    else {
      resetFilters(instance.id);
      switchTab('usage');
    }
  });
  const quotaStatus = instance.quota
    ? t('dashboard.updated-at', { 0: readingClock(reportingZone()).format(instance.quota.capturedAt) })
    : instance.quotaUnavailable || api ? '' : t('dashboard.waiting-to-connect');
  actions.append(focus);
  // 使用环境变量或站点自行认证时，Codex 可能没有账号对象，这些实例也能从总览直接配置。
  if (instance.account?.type === 'apiKey' || instance.quotaUnavailable || instance.apiUsage) {
    const configure = node('button', '', t('api-usage.configure'));
    configure.dataset.accountAction = 'api-usage';
    configure.addEventListener('click', () => void apiUsageEditor.open(instance.id, instanceLabel(instance, state.settings)));
    actions.append(configure);
  }
  foot.append(
    node(
      'span',
      '',
      instance.loading
        ? t('dashboard.refreshing')
        : `${instance.taskState === 'working' ? t('dashboard.working') : ''}${quotaStatus}`,
    ),
    actions,
  );
  card.append(foot);
  return card;
}
// 更新读数时保留重置卡的真实节点，原生指针与键盘焦点不会随正文替换而丢失。
function updateAccountCard(current, next) {
  const header = current.firstElementChild, nextHeader = next.firstElementChild;
  const badge = header.querySelector('.reset-credits'), nextBadge = nextHeader.querySelector('.reset-credits');
  const focused = current.querySelector('[data-account-action]:focus')?.dataset.accountAction;
  if (badge && nextBadge) {
    for (const selector of ['.account-name', '.plan', '.reset-credits']) {
      const before = header.querySelector(selector), after = nextHeader.querySelector(selector);
      if (before.textContent !== after.textContent) before.textContent = after.textContent;
    }
    badge.dataset.tooltip = nextBadge.dataset.tooltip;
    badge.setAttribute('aria-label', nextBadge.getAttribute('aria-label'));
    for (const child of [...current.children].slice(1)) child.remove();
    current.append(...[...next.children].slice(1));
  } else current.replaceChildren(...next.children);
  if (focused) current.querySelector(`[data-account-action="${focused}"]`)?.focus({ preventScroll: true });
}
// 按账号复用未变化的卡片；窗口移动不重建 DOM，保留悬停、焦点和进度条动画。
function renderAccounts(instances) {
  const target = $('#accounts');
  const peers = instances.map((i) => [i.id, i.identity, instanceLabel(i, state.settings)]);
  const hintKey = tooltipTarget?.dataset.tooltipKey;
  const hintFocused = hintKey && document.activeElement === tooltipTarget;
  for (const [id, entry] of accountCards) if (!instances.some((i) => i.id === id)) {
    entry.card.remove();
    accountCards.delete(id);
  }
  if (instances.length) target.querySelector('.empty')?.remove();
  for (const [index, instance] of instances.entries()) {
    // 倒计时和重置卡到期可独立变化，不能被数据复用冻结。
    const clocks = (instance.quota?.buckets || []).flatMap((b) => b.windows.map((w) =>
      w.resetsAt ? Math.max(0, Math.ceil((w.resetsAt - Date.now()) / 60000)) : null));
    const expired = instance.quota?.resetCredits?.details?.map((c) => !!c.expiresAt && c.expiresAt <= Date.now());
    const key = JSON.stringify([instance, peers, state.today?.homes[instance.id], !!state.today,
      reportingZone(), clocks, expired]);
    let entry = accountCards.get(instance.id);
    if (entry?.key !== key) {
      const card = accountCard(instance);
      if (entry) updateAccountCard(entry.card, card);
      entry = { key, card: entry?.card || card };
      accountCards.set(instance.id, entry);
    }
    if (target.children[index] !== entry.card) target.insertBefore(entry.card, target.children[index] || null);
  }
  if (!instances.length && !target.children.length)
    target.append(node('div', 'panel empty', t('dashboard.no-data-folders-found-add-one-manually')));
  // 刷新后按实例找回徽标，以当前悬停和焦点决定详情是否继续显示。
  if (hintKey) {
    const badge = accountCards.get(hintKey)?.card.querySelector('.reset-credits');
    if (hintFocused && badge && document.activeElement !== badge) badge.focus({ preventScroll: true });
    syncAccountTooltip(badge);
  }
}
// 概览仅按索引已完成的实际数据展示，并持续报告首次扫描进度。
function renderOverview() {
  const instances = state.instances || [],
    today = state.today;
  $('#instance-count').textContent = instances.length;
  metrics($('#metrics'), [
    [
      t('dashboard.local-usage-today'),
      today ? compact(today.total) : '—',
      today ? t('dashboard.indexed-records-tokens') : t('dashboard.reading-local-records'),
    ],
    [
      t('dashboard.running-instances'),
      `${instances.filter((i) => i.running).length} / ${instances.length}`,
      t('dashboard.discovered-automatically-separate-folders'),
    ],
    [
      t('dashboard.cache-hit-rate'),
      today?.input ? `${Math.round((today.cached / today.input) * 100)}%` : '—',
      t('dashboard.cache-reads-total-input'),
    ],
    [t('dashboard.est-api-cost-today'), today?.total ? money(today.cost) : '—', pricingCoverage(today)],
  ]);
  renderAccounts(instances);
  chart($('#overview-chart'), state.summary?.daily, 14);
}

// 侧栏连接数与索引状态跨页可见，独立于总览的图表和卡片更新。
function renderMonitorStatus() {
  const instances = state.instances || [];
  $('#connection').textContent = t('dashboard.instances-online', {
    0: instances.filter((i) => i.running).length, 1: instances.length,
  });
  $('#updated').textContent = state.indexedAt
    ? t('dashboard.index-updated-at', { 0: new Date(state.indexedAt).toLocaleTimeString(locale) })
    : t('dashboard.preparing-usage-statistics');
  const progress = state.progress || {};
  $('#index-state').textContent =
    state.indexError ||
    (progress.building && !progress.complete && progress.total
      ? t('dashboard.indexing-local-records-account-quotas-are-available', { 0: progress.done, 1: progress.total })
      : progress.errors?.length
        ? t('dashboard.unreadable-logs-export-diagnostics-for-details', { 0: progress.errors.length })
        : '');
  $('#index-state').hidden = ['dragon-config', 'reset-tracker', 'changelog'].includes(activeTab) || !$('#index-state').textContent;
}
// 选择列表更新时保留用户的筛选，不把前台实例变化当作筛选切换。
function updateSelect(selector, values, first) {
  const select = $(selector),
    previous = select.value;
  const next = [['', first], ...values];
  const current = [...select.options].map((o) => [o.value, o.label]);
  if (JSON.stringify(current) !== JSON.stringify(next)) {
    select.replaceChildren(...next.map(([value, label]) => new Option(label, value)));
    select.value = next.some(([value]) => value === previous) ? previous : '';
  }
  syncSelects(select.parentElement);
}
// 换装即时保存，避免之后提交系统设置时把旧搭配写回去。
function syncCharacterDraft(previous, current) {
  if (!draft || replaceSettings || !previous || !current) return;
  for (const key of ['characterAsset', 'dragonHairstyleId', 'dragonOutfitId', 'dragonEyeId',
    'dragonEyeColor', 'dragonCosId', 'dragonHornsVisible']) {
    if (draft[key] === previous[key]) draft[key] = current[key];
  }
}

// 桌面后台推送同步已保存的角色，表单中正在编辑的设置继续保留。
function receive(next, refreshInstances = false) {
  if (next.appearance) {
    if (draft && next.appearance.scale !== appearance?.scale) {
      const slider = $('#character-scale');
      if (slider.value === slider.defaultValue) slider.value = next.appearance.scale;
      slider.defaultValue = next.appearance.scale;
      updateRange(slider);
    }
    appearance = next.appearance;
  }
  const previousSettings = state?.settings;
  syncCharacterDraft(previousSettings, next.settings);
  const instancesChanged = draft && next.instances && (state.instances.length !== next.instances.length
    || next.instances.some((item, i) => item.id !== state.instances[i].id || item.name !== state.instances[i].name));
  const systemChanged = next.systemZone && next.systemZone !== state.systemZone;
  state = { ...state, ...next };
  const composerStatus = $('#composer-status');
  const status = state.settings?.showComposerUsage && state.composerStatus;
  composerStatus.hidden = !['paused', 'unavailable', 'waiting-space', 'waiting-data'].includes(status);
  composerStatus.textContent = composerStatus.hidden ? '' : t('ui.composer-status-' + status);
  if (systemChanged) updateSystemZone();
  if (draft && (refreshInstances || instancesChanged)) renderInstanceSettings();
  renderMonitorStatus();
  if (activeTab === 'overview') renderOverview();
  renderRefresh();
  syncLedgerActivity();
  if (activeTab === 'dragon-config') companionConfig.update(state.settings);
  resetTracker?.setTimezone(reportingZone());
  updateSelect(
    '#filter-home',
    state.instances.map((i) => [i.id, instanceLabel(i, state.settings)]),
    t('ui.all-instances'),
  );
  updateSelect(
    '#filter-project',
    projectOptions(state.projects || []),
    t('ui.all-projects'),
  );
  updateSelect(
    '#filter-model',
    Object.keys(state.summary?.models || {})
      .sort()
      .map((m) => [m, modelLabel(m)]),
    t('ui.all-models'),
  );
  if (activeTab === 'usage' && !reportLoading && reportKey() !== report?.revision) void loadReport();
}
// 数据版本与显示偏好共同决定账本是否需要更新，空闲索引不重建热力图。
function reportKey(today = dayKey(Date.now(), reportingZone())) {
  return JSON.stringify([state.dataRevision ?? state.indexedAt, reportingZone(), filter, activityView?.account,
    state.settings.currency, state.settings.exchangeRate, state.settings.prices,
    today]);
}
// 筛选面板只是草稿；按钮标记仅由已经提交的条件决定。
function updateFilterButton() {
  const count = Object.values(filter).filter((value) => value !== '' && value !== undefined).length;
  $('#filter-button-label').textContent = count ? t('dashboard.filters-active') : t('ui.filters');
  $('#toggle-filter').classList.toggle('active', count > 0);
}
// 刷新结果区分失败、退避与成功；数值未变化时仍显示本次读取时间。
function refreshText(result) {
  if (result.running) {
    const accounts = result.accountsPending ? t('dashboard.refreshing-accounts', { 0: result.success + result.failed, 1: result.total }) : t('dashboard.account-lookup-complete');
    return `${accounts} · ${result.indexPending ? t('dashboard.updating-local-ledger') : t('dashboard.local-ledger-read-complete')}`;
  }
  if (!result.finishedAt) return '';
  const status = t('dashboard.accounts-refreshed', { 0: readingClock(reportingZone()).format(result.finishedAt),
    1: result.success, 2: result.failed ? t('dashboard.failed', { 0: result.failed }) : '',
    3: result.skipped ? t('dashboard.rate-limited', { 0: result.skipped }) : '',
    4: result.indexError || (result.scanErrors ? t('dashboard.ledger-updated-unreadable-logs', { 0: result.scanErrors }) : t('dashboard.local-ledger-updated')) });
  return result.apiIssues ? [t('api-usage.refresh-issues', { 0: result.apiIssues }), status].join(' · ') : status;
}
// 手动刷新期间禁用重复请求，菜单发起的同一轮刷新也同步到界面。
function renderRefresh() {
  const result = state.refreshState;
  const busy = refreshing || result?.running;
  $('#refresh').disabled = !!busy;
  $('#refresh').setAttribute('aria-busy', String(!!busy));
  $('#refresh-label').textContent = busy ? t('dashboard.refreshing') : t('ui.refresh-accounts');
  $('#refresh-status').hidden = !result;
  $('#refresh-status').textContent = result ? refreshText(result) : '';
  $('#refresh-status').title = $('#refresh-status').textContent;
}
// 按钮等待后台真实完成，再查询当前已应用条件，保留用户尚未提交的筛选草稿。
async function refreshAccounts() {
  if (refreshing) return;
  refreshing = true;
  renderRefresh();
  try {
    const result = await call('refresh');
    receive(await call('snapshot'));
    state.refreshState = result;
    if (activeTab === 'usage') {
      activityView.update(true);
      await loadReport();
    }
    toast(refreshText(result));
  } finally {
    refreshing = false;
    renderRefresh();
  }
}
// 切到离线实例时移除其它筛选、搜索与分页，保留目标目录。
function resetFilters(home = '') {
  for (const field of document.querySelectorAll('#filter-panel select, #filter-panel input')) field.value = '';
  $('#filter-home').value = home;
  $('#thread-search').value = '';
  syncSelects($('#filter-panel'));
  for (const button of document.querySelectorAll('[data-range]'))
    button.classList.toggle('selected', button.dataset.range === 'all');
  filter = home ? { home } : {};
  activityView.account = '';
  activityView.home = undefined;
  threadPage = 1;
  activityYear = undefined;
  updateFilterButton();
}

// 主动换账户时解除已应用的实例限制，保留日期、模型等筛选及未提交的草稿。
function switchLedgerAccount() {
  if (filter.home) {
    if ($('#filter-home').value === filter.home) {
      $('#filter-home').value = '';
      syncSelects($('#filter-panel'));
    }
    delete filter.home;
    updateFilterButton();
  }
  threadPage = 1;
  activityYear = undefined;
  void loadReport();
}

// 快捷范围使用本轮查询的同一天，避免跨午夜时起止日期错位。
function showRange(range, today) {
  const { fromDay, toDay } = rangeDays(range, today);
  $('#filter-from').value = fromDay;
  $('#filter-to').value = toDay;
}

// 表单与已应用的筛选分开；后台刷新不能提交用户尚在编辑的条件。
function currentFilter() {
  const range = $('[data-range].selected')?.dataset.range;
  return {
    home: $('#filter-home').value,
    model: $('#filter-model').value,
    source: $('#filter-source').value,
    project: $('#filter-project').value,
    tier: $('#filter-tier').value,
    range: range === 'all' ? undefined : range,
    fromDay: $('#filter-from').value,
    toDay: $('#filter-to').value,
  };
}

// 界面缓存与账本请求使用同一份账户、日期和细分条件，时区变化也创建新的统计范围。
function ledgerSelection(zone, today) {
  const query = ledgerQuery(filter, zone, today);
  if (activityView.account) query.account = activityView.account;
  return { query, scope: JSON.stringify([zone, query]) };
}

// 查询只在必要时执行，失败后保留上次完整结果。
async function loadReport() {
  if (!state) return;
  syncLedgerActivity();
  const request = ++reportRequest;
  const zone = reportingZone();
  const today = dayKey(Date.now(), zone);
  // 只同步当前选中的快捷范围，不覆盖正在手填的日期。
  const range = $('[data-range].selected')?.dataset.range;
  if (range) showRange(range, today);
  const indexedAt = state.indexedAt;
  const revision = reportKey(today);
  const { query, scope } = ledgerSelection(zone, today);
  let loaded = false;
  reportLoading = true;
  failedReportScope = undefined;
  $('#apply-filter').disabled = true;
  $('#export-csv').disabled = $('#export-json').disabled = true;
  if (activeTab === 'usage') renderActivity();
  try {
    const next = await call('report', query);
    if (request !== reportRequest) return;
    // 先核对日期和版本，再更新报告缓存与界面，避免重试期间露出上一范围明细。
    const staleDay = zone !== reportingZone() || today !== dayKey(Date.now(), zone);
    if (staleDay || (activeTab === 'usage' && reportKey(today) !== revision)) {
      if (activeTab === 'usage') void loadReport();
      return;
    }
    if (filter.range && report?.today !== today) activityYear = Number(today.slice(0, 4));
    report = { ...next, indexedAt, revision, scope, filter: query, today };
    loaded = true;
  } catch {
    if (request === reportRequest) failedReportScope = scope;
  } finally {
    if (request === reportRequest) {
      reportLoading = false;
      $('#apply-filter').disabled = false;
      $('#export-csv').disabled = $('#export-json').disabled = !loaded;
      if (loaded) renderReport();
      else if (activeTab === 'usage') renderActivity();
    }
  }
}
// 子树合计只计算显式父子关系，并通过 visited 防止损坏关系形成循环。
function subtree(thread, children) {
  const visited = new Set(), pending = [thread];
  let total = 0;
  // 显式栈同时覆盖很深的派生链与循环关系，避免会话多时耗尽调用栈。
  while (pending.length) {
    const current = pending.pop(), id = `${current.home}:${current.thread}`;
    if (visited.has(id)) continue;
    visited.add(id);
    total += current.tokens;
    for (const child of children.get(id) || []) pending.push(child);
  }
  return total;
}
// 总量、输入、输出、缓存、推理和估价均使用同一次本机账本查询。
function renderLedgerMetrics(data, failed) {
  const dash = '—';
  const note = failed ? t('monitor.couldn-t-refresh-the-local-ledger')
    : data ? t('activity.local') : t('dashboard.reading-local-records');
  metrics($('#usage-metrics'), [
    [t('activity.tokens'), data ? compact(data.total) : dash, note],
    [t('dashboard.input-tokens'), data ? compact(data.input) : dash,
      data ? t('activity.output', { output: compact(data.output) }) : dash],
    [t('dashboard.cache-hit-rate'), data?.input ? Math.round(data.cached / data.input * 100) + '%' : dash,
      data ? t('activity.details', { cached: compact(data.cached), reasoning: compact(data.reasoning) }) : dash],
    [t('dashboard.estimated-api-cost'), data?.total ? money(data.cost) : dash, data ? pricingCoverage(data) : dash],
  ]);
  const cards = $('#usage-metrics').children;
  for (const card of cards) card.title = t('activity.local');
  if (data) cards[1].title += ' · ' + t('dashboard.requests-incremental-records', { 0: data.requests.toLocaleString(locale) });
}

// 账本模型分布和会话明细来自同一次本机查询。
function renderReport() {
  if (!report) return;
  renderPricingDetails();
  renderActivity();
  const models = $('#model-bars');
  models.replaceChildren();
  for (const [model, count] of Object.entries(report.models)
    .sort((a, b) => b[1] - a[1])
    .slice(0, 8)) {
    const row = node('div', 'model-row'),
      labels = node('div'),
      track = node('div', 'track'),
      fill = node('div', 'fill');
    labels.append(node('span', '', modelLabel(model)), node('span', '', compact(count)));
    fill.style.width = `${(count / Math.max(report.total, 1)) * 100}%`;
    track.append(fill);
    row.append(labels, track);
    models.append(row);
  }
  renderThreads();
}
// 缺价明细沿用账本筛选和紧凑用量格式，保留完整模型名和用量日期。
function renderPricingDetails() {
  const descriptions = {
    'auto-review': t('dashboard.no-api-price-for-auto-review'),
    'missing-model': t('dashboard.model-missing-from-the-log'),
    'missing-price': t('dashboard.no-model-price'),
    'price-period': t('dashboard.no-price-for-this-date'),
    'tier-price': t('dashboard.no-price-for-this-speed-tier'),
  };
  const rows = document.createDocumentFragment();
  for (const entry of report.unpriced) {
    const row = node('tr');
    const model = node('td', '', modelLabel(entry.model));
    model.title = model.textContent;
    row.append(
      model,
      node('td', '', descriptions[entry.reason]),
      node('td', 'numeric', compact(entry.tokens)),
      node('td', '', entry.firstDay === entry.lastDay ? entry.firstDay : t('dashboard.to', { 0: entry.firstDay, 1: entry.lastDay })),
    );
    rows.append(row);
  }
  $('#pricing-rows').replaceChildren(rows);
}
// 搜索只展示项目名与会话标识，账本从不存储提示词或模型回答。
function renderThreads() {
  // 每份报告建立一次父子索引，分页和搜索不再为每个子节点扫描完整会话列表。
  if (indexedReport !== report) {
    threadChildren = new Map();
    for (const thread of report.threads) {
      const key = `${thread.home}:${thread.parent}`;
      if (!threadChildren.has(key)) threadChildren.set(key, []);
      threadChildren.get(key).push(thread);
    }
    indexedReport = report;
  }
  const search = $('#thread-search').value.toLowerCase(),
    threads = report.threads.filter((t) => `${t.project} ${t.thread}`.toLowerCase().includes(search));
  const body = $('#thread-rows');
  body.replaceChildren();
  const pages = Math.max(1, Math.ceil(threads.length / THREAD_PAGE_SIZE));
  threadPage = Math.max(1, Math.min(threadPage, pages));
  const start = (threadPage - 1) * THREAD_PAGE_SIZE;
  for (const thread of threads.slice(start, start + THREAD_PAGE_SIZE)) {
    const row = node('tr'),
      name = node('td', '', `${thread.parent ? '↳ ' : ''}${projectName(thread.project) || t('dashboard.unknown-project')}`);
    name.title = thread.project;
    name.append(node('small', 'thread-sub', thread.thread.slice(0, 18)));
    // 同一会话可能同时有已估算与未估算的请求，金额只代表已覆盖部分。
    const cost = node('td', '', thread.pricedTokens ? thread.cost.toFixed(4) : t('dashboard.unpriced'));
    if (thread.pricedTokens > 0 && thread.pricedTokens < thread.tokens)
      cost.append(node('small', 'thread-sub', t('dashboard.partial-estimate')));
    row.append(
      name,
      node(
        'td',
        '',
        instanceLabel(
          state.instances.find((i) => i.id === thread.home) || { name: t('dashboard.historical-instance') },
          state.settings,
        ),
      ),
      node('td', '', usageSourceLabel(thread.source)),
      node('td', '', compact(thread.tokens)),
      node('td', '', compact(subtree(thread, threadChildren))),
      cost,
      node('td', '', activityDate(reportingZone()).format(thread.lastAt)),
    );
    body.append(row);
  }
  if (!threads.length) {
    const row = node('tr');
    const empty = node('td', 'empty', t('dashboard.no-matching-sessions'));
    empty.colSpan = 7;
    row.append(empty);
    body.append(row);
  }
  $('#row-count').textContent =
    t('dashboard.sessions-per-page', { 0: threads.length, 1: THREAD_PAGE_SIZE, 2: threads.length ? t('dashboard.showing', { 0: start + 1, 1: Math.min(start + THREAD_PAGE_SIZE, threads.length) }) : '' });
  $('#thread-page').textContent = `${threadPage} / ${pages}`;
  $('#threads-prev').disabled = threadPage <= 1;
  $('#threads-next').disabled = threadPage >= pages;
}
// 表单草稿与已保存设置分离，试听不会提前保存。
function fillSettings(settings) {
  draft = structuredClone(settings);
  fillTimeZones(draft.timezone);
  // 恢复、导入和默认值均由主进程规范化，再从草稿更新主题预览。
  applyDashboardTheme(draft.dashboardTheme);
  replaceSettings = false;
  const form = $('#settings-form');
  for (const [key, value] of Object.entries(draft)) {
    const field = form.elements.namedItem(key);
    if (!field) continue;
    if (field.type === 'checkbox') field.checked = value;
    else if (key === 'bubbleTemplate' && value === DEFAULT_BUBBLE_TEMPLATE)
      field.value = t('bubble.default-template');
    else if (typeof value !== 'object') field.value = value;
  }
  renderInstanceSettings();
  form.elements.selectedHome.value = draft.selectedHome;
  form.elements.scale.value = appearance?.scale || 1;
  // 以控件填入的值为草稿基线，保存别的设置时不会把旧的桌宠外观写回。
  form.elements.scale.defaultValue = form.elements.scale.value;
  for (const key of COMPANION_SWITCHES) {
    const field = form.elements[key];
    field.checked = appearance?.[key] ?? DEFAULT_STATE[key];
    field.defaultChecked = field.checked;
  }
  $('#scale-label').textContent = `${Math.round(form.elements.scale.value * 100)}%`;
  $('#permission-status').textContent = state.screenPermission
    ? t('dashboard.window-information-access-granted')
    : t('dashboard.check-window-permissions-if-following-fails-usage');
  if (activeTab === 'settings' && activeSettingsTab === 'sound') renderSoundSettings();
  if (state.startupSupported) void refreshStartupStatus();
  renderPrices();
  syncSelects(form);
  for (const range of form.querySelectorAll('input[type=range]')) updateRange(range);
  $('#dirty-hint').textContent = t('ui.changes-take-effect-when-saved');
  $('#dirty-hint').dataset.dirty = 'false';
  syncRenderMode();
}
// 只查询已保存的启动方式。切换草稿、取消或保存后，旧查询和轮询都不能覆盖新提示。
async function refreshStartupStatus() {
  const request = ++startupRequest;
  clearTimeout(startupTimer);
  const hint = $('#startup-status');
  const mode = $('#startup-mode');
  if (mode.value !== state.settings.startupMode) {
    hint.dataset.error = 'false';
    hint.textContent = '保存后切换为“' + mode.selectedOptions[0].label + '”。';
    return;
  }
  try {
    const status = await bridge.command('startup-status');
    if (request !== startupRequest) return;
    hint.dataset.error = String(!!status.error);
    hint.textContent = status.message;
    if (status.pending) startupTimer = setTimeout(refreshStartupStatus, 2000);
  } catch (error) {
    if (request !== startupRequest) return;
    hint.dataset.error = 'true';
    hint.textContent = '无法读取启动状态。' + (error?.message || String(error));
  }
}
// 读取控件只修改草稿，不变更后台采集器。
function readDraft() {
  const form = $('#settings-form');
  for (const key of Object.keys(draft)) {
    const field = form.elements.namedItem(key);
    if (!field) continue;
    if (field.type === 'checkbox') draft[key] = field.checked;
    else if (field.type === 'number' || field.type === 'range') draft[key] = Number(field.value);
    else if (key === 'bubbleTemplate' && field.value === t('bubble.default-template'))
      draft[key] = DEFAULT_BUBBLE_TEMPLATE;
    else draft[key] = field.value;
  }
  // 解锁进度只跟随本机保存结果，旧草稿、导入和恢复默认值都不能更改它。
  draft.dragonDoulongUnlocked = state.settings.dragonDoulongUnlocked === true;
  return draft;
}
// 所有事件分别选择库中的任意音效，暂时缺失的片段也保留其原编号。
function renderSoundSettings() {
  const box = $('#sound-rows');
  if (soundLibrary.previewSession && box.contains(soundLibrary.previewSession.button)) soundLibrary.stopPreview();
  const files = soundLibrary.files, ids = new Set(files.map((file) => file.id));
  destroySelects(box);
  box.replaceChildren();
  for (const [key, labelKey] of Object.entries(names)) {
    const label = t(labelKey);
    const row = node('div', 'sound-row'),
      slider = node('input'),
      value = node('output', 'sound-value');
    slider.type = 'range';
    slider.min = '0';
    slider.max = '1';
    slider.step = '.05';
    slider.value = draft.eventVolumes[key];
    slider.setAttribute('aria-label', t('dashboard.volume', { 0: label }));
    value.textContent = `${Math.round(Number(slider.value) * 100)}%`;
    slider.oninput = () => {
      draft.eventVolumes[key] = Number(slider.value);
      value.textContent = `${Math.round(Number(slider.value) * 100)}%`;
    };
    updateRange(slider);
    const selection = node('select'), selectedId = eventAudioId(key, draft);
    selection.id = `event-audio-${key}`;
    selection.setAttribute('aria-label', t('dashboard.sound', { 0: label }));
    for (const file of files) {
      const option = new Option(file.label, file.id);
      option.disabled = file.available === false;
      selection.add(option);
    }
    if (!ids.has(selectedId))
      selection.add(new Option(t('dashboard.imported-clip-missing'), selectedId));
    selection.value = selectedId;
    selection.onchange = () => {
      draft.eventSounds[key] = selection.value;
      markDirty();
    };
    const preview = node('button', '', t('dashboard.preview'));
    preview.type = 'button';
    preview.setAttribute('aria-label', t('dashboard.preview-sound', { 0: label }));
    preview.setAttribute('aria-pressed', 'false');
    preview.onclick = () => void soundLibrary.preview(preview, key);
    row.append(node('span', '', label), selection, slider, value, preview);
    box.append(row);
  }
  enhanceSelects(box);
}

// 检查结果同时用于首次进入和离线修复完成后的界面反馈。
function showAudioStatus(status) {
  $('#audio-library-status').textContent = status.complete
    ? t('dashboard.all-clips-are-available-offline', { 0: status.bundled ? t('dashboard.built-in-sounds-included') : t('dashboard.local-built-in-sounds-ready'), 1: status.total })
    : t('dashboard.clips-ready-repair-to-restore-the-missing', { 0: status.installed, 1: status.total });
}

// 推送和按钮确认共用一次设备重建，试听结束后重新检查原声解码是否可用。
function receiveAudioRepair(status) {
  if (status?.repairId && audioRepair?.id >= status.repairId) return audioRepair.ready;
  soundLibrary.stopPreview();
  soundLibrary.editor.stopPreview();
  const ready = sound.recheckLibrary();
  audioRepair = { id: status?.repairId, ready };
  if (status) showAudioStatus(status);
  return ready;
}

// 首次或重新打开声音页时核对磁盘上的原声。
async function refreshAudioStatus() {
  try {
    showAudioStatus(await call('audio-status'));
  } catch { $('#audio-library-status').textContent = t('dashboard.couldn-t-read-the-built-in-sound'); }
}
// 别名和显示隐藏仅属于龙娘，不改变 Cockpit 的实例注册表。
async function addHome() {
  const home = await call('add-home');
  if (!home) return;
  if (draft) {
    // 仅合并本次添加，保留尚未保存的别名、其他隐藏选择和表单输入。
    draft.manualHomes = [...new Set([...draft.manualHomes, home])];
    draft.hiddenHomes = draft.hiddenHomes.filter(h => h !== home);
  }
  // 推送限频，主动取得已保存的快照，避免立即取消表单时又恢复旧的隐藏列表。
  receive(await call('snapshot'), true);
}

// 只刷新实例名单和别名，保留其它设置项的表单输入。
function renderInstanceSettings() {
  const visible = state.instances.filter(i => !draft.hiddenHomes.includes(i.home));
  // 导入的新目录要在保存后才会被发现，先让绑定目标在草稿里可选。
  const choices = visible.map((i) => [i.home, instanceLabel(i, state.settings)]);
  const pending = draft.selectedHome;
  if (pending && draft.manualHomes.includes(pending) && !draft.hiddenHomes.includes(pending)
      && !choices.some(([home]) => home === pending))
    choices.push([pending, draft.aliases[pending] || pending]);
  updateSelect(
    '#selected-home',
    choices,
    state.nativeDesktop ? t('ui.follow-the-active-instance') : t('dashboard.select-instance-automatically'),
  );
  // 统一管理入口也覆盖尚未识别登录方式的实例，避免根据账户状态限制手动配置。
  $('#settings-api-instance').disabled = visible.length === 0;
  updateSelect('#settings-api-instance', visible.map((i) => [i.id, instanceLabel(i, state.settings)]), t('select.select-an-option'));
  $('#settings-api-configure').disabled = !$('#settings-api-instance').value;
  const box = $('#instance-settings');
  box.replaceChildren();
  for (const i of visible) {
    const row = node('div', 'instance-setting'),
      label = node('div', '', instanceLabel(i, state.settings)),
      input = node('input'),
      hide = node('button', '', t('dashboard.hide'));
    label.append(node('small', '', i.home));
    input.value = draft.aliases[i.home] || '';
    input.placeholder = t('dashboard.custom-alias');
    input.setAttribute('aria-label', t('dashboard.alias-for', { 0: instanceLabel(i, state.settings) }));
    input.oninput = () => {
      draft.aliases[i.home] = input.value;
      markDirty();
    };
    hide.type = 'button';
    hide.onclick = () => {
      draft.hiddenHomes = [...new Set([...draft.hiddenHomes, i.home])];
      renderInstanceSettings();
      markDirty();
    };
    row.append(label, input, hide);
    box.append(row);
  }
  if (draft.hiddenHomes.length) {
    const reset = node('button', '', t('dashboard.restore-hidden-instances'));
    reset.type = 'button';
    reset.onclick = () => {
      draft.hiddenHomes = [];
      renderInstanceSettings();
      markDirty();
      toast(t('dashboard.hidden-instances-will-appear-after-saving'));
    };
    // 恢复操作与标题里的「添加目录」共用偏好设置的操作列。
    const actions = node('div', 'setting-control');
    actions.append(reset);
    box.append(actions);
  }
}
// 价格只按明确填写的模型匹配，不将未知内部模型猜成其他公开模型。
function renderPrices() {
  const box = $('#price-list');
  box.replaceChildren();
  for (const [model, p] of Object.entries(draft.prices)) {
    const row = node('div', 'price-item'),
      remove = node('button', '', t('dashboard.remove'));
    remove.type = 'button';
    remove.onclick = () => {
      delete draft.prices[model];
      markDirty();
      renderPrices();
    };
    // 价格列表的操作与上方提交按钮从同一列开始。
    const actions = node('div', 'setting-control');
    actions.append(remove);
    row.append(
      node('span', '', t('dashboard.input-cache-output', { 0: model, 1: p.input, 2: p.cached, 3: p.output })),
      actions,
    );
    box.append(row);
  }
}
// 为普通按钮安装统一错误边界，避免 Promise 失败形成未处理异常。
function action(id, callback) {
  $(id).addEventListener('click', () =>
    Promise.resolve()
      .then(callback)
      .catch(() => {}),
  );
}
function initializeLabels() {
  applyFormats();
  translateDocument();
  updateSystemZone();
  $('#price-date').textContent = t('dashboard.built-in-rates-verified-on', { 0: PRICE_DATE });
  if (state.startupSupported && !state.nativeDesktop)
    $('#startup-description').textContent = t('dashboard.after-login-dragongirl-waits-for-codex-cli');
  renderPageHeader();
  syncSelects();
}

// 初始化事件只注册一次，后续实时推送不重建导航监听。
async function start() {
  // 先订阅再取快照，初始化期间发生的显示或隐藏事件优先。
  const stopVisibility = bridge.onDashboardVisibility(visible => {
    dashboardVisible = visible;
    syncLedgerActivity();
  });
  // 管理窗口关闭或重载时解除可见性订阅。
  window.addEventListener('pagehide', () => {
    stopVisibility();
    startupRequest++;
    clearTimeout(startupTimer);
  }, { once: true });
  state = await call('snapshot');
  bridge.renderStatus().then(status => {
    renderStatus = status;
    syncRenderMode();
  }).catch(() => {
    $('#render-status').textContent = '无法读取当前模式。保存后请手动重启挂件。';
  });
  applyDashboardTheme(state.settings.dashboardTheme, state.systemDarkMode);
  dashboardVisible ??= state.dashboardVisible;
  const themeOptions = [{ id: SYSTEM_DASHBOARD_THEME, label: 'theme.system' }, ...DASHBOARD_THEMES];
  $('#interface-theme').replaceChildren(...themeOptions.map(({ id, label }) => {
    const option = new Option('', id);
    option.dataset.i18n = label;
    return option;
  }));
  $('#interface-theme').value = state.settings.dashboardTheme;
  initializeLabels();
  enhanceSelects();
  activityView = new AccountActivityView(bridge.command, renderActivity, switchLedgerAccount);
  apiUsageEditor = new ApiUsageEditor($('#api-usage-dialog'), bridge.command, toast);
  // 仅展示当前系统可执行的窗口跟随和启动选项。
  for (const row of document.querySelectorAll('[data-native-desktop]')) row.hidden = !state.nativeDesktop;
  $('#startup-setting').hidden = !state.startupSupported;
  $('#app-version').textContent = `Rust v${state.appVersion}`;
  changelog = new ChangelogView($('#changelog'), state.appVersion, bridge.command);
  resetTracker = new ResetTrackerView($('#reset-tracker'), call, reportingZone(), state.resetReminders);
  bridge.onResetTracker((snapshot) => resetTracker.receive(snapshot));
  bindAppUpdates(bridge, call, state.appVersion);
  soundLibrary = new SoundLibraryView({ call, importClip: bridge.importAudioClip, toast, engine: sound, settings: readDraft,
    change: () => { if (draft && activeTab === 'settings' && activeSettingsTab === 'sound') renderSoundSettings(); } });
  companionConfig = new CompanionConfigView($('#dragon-config'), {
    // 角色切换只同步偏好草稿中未修改的角色字段。
    selectCharacter: async (id) => {
      const settings = await call('select-character', id);
      syncCharacterDraft(state.settings, settings);
      state.settings = settings;
      return settings;
    },
    // 换装独立保存，偏好页里还没提交的表单草稿不随之重置。
    saveGear: async (selection) => {
      const settings = await call('dragon-equipment', selection);
      syncCharacterDraft(state.settings, settings);
      state.settings = settings;
      return settings;
    },
    toast,
  });
  appearance = state.appearance;
  receive(state);
  bridge.onMonitor(receive);
  // 修复会结束当前试听并重建设备，设置草稿保持当前内容。
  bridge.onAudioReady(receiveAudioRepair);
  for (const b of document.querySelectorAll('.main-nav button'))
    b.addEventListener('click', () => switchTab(b.dataset.tab));
  for (const button of document.querySelectorAll('[data-settings-tab]'))
    button.addEventListener('click', () => switchSettingsTab(button.dataset.settingsTab));
  for (const button of document.querySelectorAll('[data-insert]'))
    button.addEventListener('click', () => {
      const field = $('#bubble-template');
      const position = field.selectionStart;
      const key = button.dataset.insert;
      field.setRangeText(`{${key}}`, position, field.selectionEnd, 'end');
      field.focus();
      markDirty();
    });
  action('#refresh', refreshAccounts);
  action('#add-home', addHome);
  action('#settings-add-home', addHome);
  $('#settings-api-instance').addEventListener('change', (event) => {
    $('#settings-api-configure').disabled = !event.target.value;
  });
  action('#settings-api-configure', () => {
    const instance = state.instances.find(({ id }) => id === $('#settings-api-instance').value);
    if (instance) return apiUsageEditor.open(instance.id, instanceLabel(instance, state.settings));
  });
  action('#goto-usage', () => switchTab('usage'));
  action('#toggle-filter', () => {
    const panel = $('#filter-panel');
    panel.hidden = !panel.hidden;
    $('#toggle-filter').setAttribute('aria-expanded', String(!panel.hidden));
    closeSelects();
  });
  action('#apply-filter', async () => {
    const next = currentFilter();
    if (next.fromDay && next.toDay && next.fromDay > next.toDay) {
      toast(t('dashboard.the-start-date-must-be-on-or'));
      return;
    }
    filter = next;
    threadPage = 1;
    activityYear = Number(($('#filter-from').value || $('#filter-to').value).slice(0, 4)) || undefined;
    updateFilterButton();
    await loadReport();
  });
  action('#clear-filter', async () => {
    resetFilters();
    await loadReport();
  });
  // 点击时重新核对查询范围，覆盖后台推送之前跨过零点的间隙。
  for (const format of ['csv', 'json']) action('#export-' + format, async () => {
    if (reportLoading) return;
    if (report?.revision !== reportKey()) await loadReport();
    if (!reportLoading && report?.revision === reportKey() && !$('#export-' + format).disabled)
      await call('export-' + format, report.filter);
  });
  $('#thread-search').addEventListener('input', () => {
    threadPage = 1;
    if (report) renderThreads();
  });
  for (const [id, delta] of [['#threads-prev', -1], ['#threads-next', 1]])
    action(id, () => {
      threadPage += delta;
      renderThreads();
      $('.records-panel').scrollIntoView({ block: 'start' });
    });
  // 切换图表来源只改变图表，页头累计仍从本机账本读取。
  $('#activity-source').addEventListener('change', () => {
    syncLedgerActivity();
    renderActivity();
  });
  $('#activity-year').addEventListener('change', () => {
    activityYear = Number($('#activity-year').value);
    renderActivity();
  });
  for (const button of document.querySelectorAll('[data-activity-mode]'))
    button.addEventListener('click', () => {
      activityMode = button.dataset.activityMode;
      for (const mode of document.querySelectorAll('[data-activity-mode]')) {
        mode.classList.toggle('selected', mode === button);
        mode.setAttribute('aria-pressed', String(mode === button));
      }
      renderActivity();
    });
  // 滚动和缩放只重新定位已打开的重置卡详情，手动收起的提示不会被重新打开。
  const syncVisibleTooltip = () => {
    if (tooltipTarget) syncAccountTooltip(tooltipTarget);
  };
  document.addEventListener('scroll', syncVisibleTooltip, true);
  window.addEventListener('resize', syncVisibleTooltip);
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') hideChartTooltip();
  });
  for (const b of document.querySelectorAll('[data-range]'))
    b.onclick = () => {
      showRange(b.dataset.range, dayKey(Date.now(), reportingZone()));
      for (const button of document.querySelectorAll('[data-range]'))
        button.classList.toggle('selected', button === b);
    };
  for (const date of [$('#filter-from'), $('#filter-to')])
    date.addEventListener('input', () => {
      for (const button of document.querySelectorAll('[data-range]')) button.classList.remove('selected');
    });
  $('#settings-form').addEventListener('input', (event) => {
    // API 实例选择仅用来打开独立配置弹窗，不属于系统设置草稿。
    if (event.target.id === 'settings-api-instance') return;
    markDirty();
    if (event.target.name === 'startupMode') void refreshStartupStatus();
    // 即时预览主题，仍由现有表单保存来持久化偏好。
    if (event.target.name === 'dashboardTheme') applyDashboardTheme(event.target.value);
    if (event.target.type === 'range') updateRange(event.target);
  });
  $('#settings-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    $('#save-settings').disabled = true;
    try {
      // 只提交表单里真正修改的桌宠字段，避免改主题时重新摆放桌宠。
      const { elements } = event.currentTarget;
      const { scale } = elements;
      const changes = {};
      if (scale.value !== scale.defaultValue) changes.scale = scale.valueAsNumber;
      for (const key of COMPANION_SWITCHES) {
        if (elements[key].checked !== elements[key].defaultChecked) changes[key] = elements[key].checked;
      }
      const settings = await call(replaceSettings ? 'replace-settings' : 'settings', readDraft());
      if (Object.keys(changes).length) appearance = await call('appearance', changes);
      state.settings = settings;
      resetTracker?.setTimezone(reportingZone());
      fillSettings(settings);
      toast(t('dashboard.settings-saved'));
    } catch {
    } finally {
      $('#save-settings').disabled = false;
      syncRenderMode();
    }
  });
  action('#restart-pet', async () => {
    syncRenderMode();
    if ($('#restart-pet').disabled) return;
    $('#settings').inert = $('#settings-save-bar').inert = true;
    $('#restart-pet').disabled = true;
    $('#render-status').textContent = '正在重启挂件…';
    try {
      await bridge.restartPet();
    } catch (error) {
      $('#settings').inert = $('#settings-save-bar').inert = false;
      syncRenderMode();
      toast('无法重启挂件，请退出后重新打开。' + (error?.message || String(error)));
    }
  });
  action('#cancel-settings', () => fillSettings(state.settings));
  action('#reset-settings', async () => {
    fillSettings(await call('default-settings'));
    // 只恢复草稿，取消时仍能取回已保存的桌宠开关。
    for (const key of COMPANION_SWITCHES) $('#settings-form').elements[key].checked = DEFAULT_STATE[key];
    replaceSettings = true;
    markDirty();
    $('#dirty-hint').textContent = t('dashboard.defaults-restored-in-the-draft-save-to');
  });
  action('#permission', () => call('permission'));
  // 修复优先使用内置原声，缺少可用副本时才需要下载，并显示实际失败原因。
  action('#install-audio', async () => {
    const button = $('#install-audio');
    button.disabled = true;
    button.textContent = t('dashboard.repairing-and-verifying');
    try {
      if (await receiveAudioRepair(await call('install-audio'))) toast(t('dashboard.built-in-sounds-ready'));
      else toast(sound.lastError || t('dashboard.couldn-t-repair-sounds-try-again'));
    } catch (error) {
      toast(error.message || t('dashboard.couldn-t-repair-sounds-try-again'));
    } finally {
      button.disabled = false;
      button.textContent = t('ui.repair-built-in-sounds');
    }
  });
  action('#import-character', async () => {
    const name = await call('import-character');
    if (name) {
      draft.characterAsset = name;
      markDirty();
      toast(t('dashboard.companion-image-imported-save-to-apply'));
    }
  });
  action('#reset-character', () => {
    draft.characterAsset = '';
    markDirty();
    toast(t('dashboard.save-to-restore-dragon'));
  });
  action('#save-price', () => {
    const model = $('#price-model').value.trim(),
      values = ['input', 'cached', 'output'].map((k) => $('#price-' + k).value);
    if (!model || values.some((v) => v === '' || !Number.isFinite(Number(v)) || Number(v) < 0)) {
      toast(t('dashboard.enter-a-model-name-and-three-valid'));
      return;
    }
    // 计算属性作为自有字段保存，模型名不能触发 __proto__ 的特殊赋值行为。
    draft.prices = { ...draft.prices, [model]: {
      input: Number(values[0]),
      cached: Number(values[1]),
      output: Number(values[2]),
      fast: Math.max(0, Number($('#price-fast').value || 1)),
      flex: Math.max(0, Number($('#price-flex').value || 1)),
      cacheWrite:
        $('#price-write').value === ''
          ? Number(values[0])
          : Math.max(0, Number($('#price-write').value)),
      effective: $('#price-effective').value
        ? new Date(midnight($('#price-effective').value, reportingZone($('#timezone').value))).toISOString()
        : '',
    } };
    markDirty();
    renderPrices();
  });
  for (const id of ['export-settings', 'backup', 'rebuild', 'diagnostics'])
    action('#' + id, () => call(id));
  action('#import-settings', async () => {
    const imported = await call('import-settings');
    if (imported) {
      const clean = await call('normalize-settings', imported);
      fillSettings(clean);
      replaceSettings = true;
      markDirty();
      toast(t('dashboard.settings-loaded-into-the-draft-review-and'));
    }
  });
}
// 初始化失败时也打开页面的主题遮罩，让错误提示可见。
await start().catch((error) => {
  applyDashboardTheme();
  toast(t('dashboard.couldn-t-initialize-the-interface') + error.message);
});
