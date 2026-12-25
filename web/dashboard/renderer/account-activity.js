import { defaultText, diagnosticText, t } from '../shared/i18n.js';
import { activityAccounts, localActivityOnly, officialActivity } from '../shared/activity.js';
import { instanceLabel, planLabel } from '../shared/presentation.js';
import { syncSelects } from './select.js';

const $ = selector => document.querySelector(selector);
const CACHE_MS = 5 * 60 * 1000;

// 仅在当前账本窗口内复用已确认身份的日用量，关闭窗口后不留第二份持久账本。
export class AccountActivityView {
  // 页头的选择作用于整个账本。图表切换只改变显示方式，不额外发起官方查询。
  constructor(command, render, selectAccount) {
    this.command = command;
    this.render = render;
    this.accounts = [];
    this.cache = new Map();
    this.running = 0;
    this.select = $('#activity-account');
    this.select.addEventListener('change', () => {
      this.account = this.select.value;
      this.home = '';
      selectAccount();
    });
  }

  // 目录增删、切换登录及用户筛选同步到同一份选择列表；后台切换前台窗口不抢选。
  sync(state, filter, active) {
    this.active = active;
    const home = filter.home || '';
    this.filtered = localActivityOnly(filter);
    const groups = activityAccounts(state.instances);
    const cache = new Map();
    const options = [['', t('activity.all')]];
    for (const { item, identity, ids } of groups) {
      const name = instanceLabel(item, state.settings);
      const plan = item.account?.planType;
      const label = [name, ids.length > 1 ? t('activity.shared', { count: ids.length }) : plan && planLabel(plan)];
      options.push([identity, label.filter(Boolean).join(' · ')]);
      const previous = this.cache.get(identity);
      cache.set(identity, previous?.id === item.id ? previous : { id: item.id, identity });
    }
    this.cache = cache;
    const matched = groups.find(group => group.ids.includes(home));
    if (home !== this.home || (home && this.account !== matched?.identity)) {
      this.home = home;
      this.account = matched?.identity || '';
    }
    if (!cache.has(this.account)) this.account = '';
    // 筛选到 API Key 或未登录目录时，不展示其他账户的合计。仍可用页头切回全部账户。
    this.localOnly = !!home && !matched;
    if (this.localOnly) options.push(['local', t('activity.local')]);
    const value = this.localOnly ? 'local' : this.account;
    const signature = JSON.stringify(options);
    if (this.options !== signature || value !== this.select.value) {
      this.options = signature;
      this.select.replaceChildren(...options.map(([value, text]) => new Option(text, value)));
      this.select.value = value;
      this.select.disabled = !groups.length;
      syncSelects(this.select.parentElement);
    }
    this.update();
  }

  // 切换图表和日期复用已验证的账户数据。仅本机支持的筛选不触发额外请求。
  update(force = false) {
    const records = this.filtered ? [] : this.account ? [this.cache.get(this.account)] : [...this.cache.values()];
    const changed = records.length !== this.accounts.length || records.some((entry, i) => this.accounts[i] !== entry);
    this.accounts = records;
    if (!this.active) return;
    if (force) for (const record of records) if (!record.pending) record.attemptedAt = 0;
    if (this.pump() || changed || force) this.render();
  }

  // 多开时同时最多启动两次只读查询。每份应答回来后再按当前选择补查，不拉取已经移除的目录。
  pump() {
    let started = false;
    for (const entry of this.accounts) {
      if (!this.active || this.running >= 2) break;
      if (entry.pending || (entry.attemptedAt && Date.now() - entry.attemptedAt < CACHE_MS)) continue;
      started = true;
      void this.fetch(entry);
    }
    return started;
  }

  // 结果绑定请求时的账户对象，退登、切换和超时不能把旧结果拼入新的合计。
  async fetch(entry) {
    this.running++;
    entry.pending = true;
    entry.attemptedAt = Date.now();
    try {
      const result = await this.command('account-activity', { id: entry.id, identity: entry.identity });
      entry.error = result.error;
      // 短时网络故障沿用已核验的日记录。登录失效、账户变动或接口不可用时立即丢弃。
      if (!result.error) entry.daily = result.daily;
      else if (['activity.changed', 'activity.unavailable', defaultText('diagnostic.login'),
        defaultText('diagnostic.unsupported')].includes(result.error)) entry.daily = null;
    } catch {
      entry.error = 'diagnostic.query';
    } finally {
      this.running--;
      entry.pending = false;
      const started = this.pump();
      if (this.active && (started || this.accounts.includes(entry))) this.render();
    }
  }

  // 独立的官方图表等待当前范围内的账户全部返回，保留真实零值与缺报日期。
  display(bounds, scope) {
    const empty = { daily: {}, total: null, latest: '', title: '' };
    if (this.filtered) return { ...empty, note: t('activity.official-filters') };
    if (!this.accounts.length) return { ...empty, note: t('activity.unavailable') };
    const key = JSON.stringify([scope, this.accounts.map(({ identity }) => identity).sort()]);
    const pending = this.accounts.filter(entry => entry.pending || !entry.attemptedAt).length;
    if (pending) {
      // 只在同一筛选范围保留上一次完整图表，已经返回的单个账户先不计入页面。
      const previous = this.displayed?.key === key ? this.displayed.view : empty;
      return { ...previous, note: t('activity.progress', { count: this.accounts.length - pending, size: this.accounts.length }) };
    }
    const result = officialActivity(this.accounts, bounds);
    const { latest, cached } = result;
    const error = result.error || this.accounts.find(entry => entry.error)?.error;
    // 局部故障时标明覆盖范围，短时离线仍可查看同账户的上次官方应答。
    const notes = [];
    if (latest) notes.push(t('activity.latest', { day: latest.slice(5).replace('-', '/') }));
    if (cached) notes.push(t('activity.cached'));
    if (latest && this.accounts.some(entry => entry.error && !entry.daily)) notes.push(t('activity.incomplete'));
    const note = notes.join(' · ') || t('activity.missing');
    const title = [t('activity.official-note'), error && diagnosticText(t(error))].filter(Boolean).join('\n');
    const view = { ...result, note, title };
    this.displayed = { key, view };
    return view;
  }
}
