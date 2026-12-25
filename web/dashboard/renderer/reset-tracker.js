import { locale, t } from '../shared/i18n.js';
import { dayKey, formatterForZone } from '../shared/time.js';

const dayMs = 86_400_000;

// 公告与译文都作为纯文本写入，外部内容不会变成网页标记。
function node(tag, className, text) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

// 标签沿用站点的常规重置与备用重置分类。
function kindLabel(kind) { return t(kind === 'banked' ? 'resets.banked' : 'resets.regular'); }

export class ResetTrackerView {
  // 入口和通栏内容分开，刷新在页头，通知开关在系统设置。
  constructor(root, command, timezone, reminders) {
    this.root = root;
    this.command = command;
    this.timezone = timezone;
    this.snapshot = { records: [], reminders };
    this.refresh = document.querySelector('#reset-refresh');
    this.sync = document.querySelector('#reset-sync');
    this.reminders = document.querySelector('#reset-reminders');
    this.dayPicker = this.control('day-picker');
    this.refresh.onclick = () => void this.command('reset-refresh').catch(() => {});
    this.reminders.checked = !!reminders;
    this.reminders.onchange = () => void this.saveReminders();
    this.control('source').onclick = () => void this.command('reset-source').catch(() => {});
    this.control('last-link').onclick = () => this.openPost(this.snapshot.latest?.id);
    this.control('scheduled-link').onclick = () => this.openPost(this.snapshot.scheduled?.id);
    // 原生 Popover 支持 Escape 和外部点击，关闭时同步日历格的展开状态。
    this.dayPicker.onbeforetoggle = (event) => {
      if (event.newState !== 'closed') return;
      this.pickerAnchor?.setAttribute('aria-expanded', 'false');
      this.pickerAnchor = null;
    };
    // 日历滚动、页面滚动或窗口缩放后，收起已偏离触发格的选择框。
    this.control('calendar-scroll').addEventListener('scroll', () => this.closeDayPicker());
    this.root.closest('.content-scroll').addEventListener('scroll', () => this.closeDayPicker());
    window.addEventListener('resize', () => this.closeDayPicker());
  }

  // 内容操作限制在重置页，页头和设置控件单独绑定。
  control(id) { return this.root.querySelector(`#reset-${id}`); }

  // 切页只改变后台检查范围，日历和公告的阅读状态保留。
  setActive(active) {
    if (this.active === active) return;
    this.active = active;
    if (active) this.render();
    else this.closeDayPicker();
    void this.command('reset-view', active).catch(() => {});
  }

  // 时区只决定时间的展示和日历归属，统计仍来自来源站。
  setTimezone(timezone) {
    if (timezone === this.timezone) return;
    this.timezone = timezone;
    if (this.active) this.render();
  }

  // 即使重置页关闭，也让设置中的提醒开关反映主进程的已保存状态。
  receive(snapshot) {
    this.snapshot = snapshot;
    if (!this.reminders.disabled) this.reminders.checked = !!snapshot.reminders;
    if (this.active) this.render();
  }

  // 这一项即时保存，失败时恢复最后一次已保存的开关状态。
  async saveReminders() {
    this.reminders.disabled = true;
    try { await this.command('reset-reminders', this.reminders.checked); }
    catch {
      // 通用 IPC 错误处理已经提示原因，开关下方恢复为已保存状态。
    }
    finally {
      this.reminders.checked = !!this.snapshot.reminders;
      this.reminders.disabled = false;
    }
  }

  // 复用同一语言和时区的时间格式器，切换偏好时再生成。
  format(at, style = 'dateTime') {
    if (this.formatLocale !== locale) {
      this.formatLocale = locale;
      this.formatters = {
        dateTime: formatterForZone(locale, { dateStyle: 'medium', timeStyle: 'short' }),
        latest: formatterForZone(locale, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }),
        clock: formatterForZone(locale, { hour: '2-digit', minute: '2-digit' }),
      };
    }
    return this.formatters[style](this.timezone).format(at);
  }

  // 显示来源站的相对时间与统计原值，字段缺失时留空标记。
  render() {
    const { records, recordsRevision, latest, scheduled, summary, syncedAt, loading, error, retryAt } = this.snapshot;
    const sync = this.sync;
    this.refresh.disabled = !!loading || !!retryAt;
    this.refresh.setAttribute('aria-busy', String(!!loading));
    sync.dataset.error = String(!!(error || retryAt) && !loading);
    sync.textContent = loading ? t('resets.loading')
      : retryAt ? t('resets.rate-limited', { 0: this.format(retryAt) })
      : error ? t(error === 'summary' ? 'resets.summary-unavailable' : 'resets.unavailable')
      : syncedAt ? t('resets.synced', { 0: this.format(syncedAt) }) : t('resets.waiting');
    this.control('last-relative').textContent = summary?.relative ?? '—';
    for (const key of ['count', 'average', 'longest']) this.control(key).textContent = summary?.[key] ?? '—';
    this.renderLatest(latest, scheduled);
    this.control('empty').hidden = !!records.length || !!loading || !!error || !syncedAt;

    // 只在数据或展示偏好变化时重绘公告，日期换日单独更新日历。
    const contentKey = `${locale}/${this.timezone}/${recordsRevision}`;
    if (contentKey !== this.contentKey) {
      this.contentKey = contentKey;
      this.renderAnnouncements(records);
      this.renderedDay = null;
    }
    const today = dayKey(Date.now(), this.timezone);
    if (today !== this.renderedDay) {
      this.renderedDay = today;
      this.renderCalendar(records, today);
    }
  }

  // 上一次重置的真实发布时间与未来预告独立呈现。
  renderLatest(latest, scheduled) {
    const time = this.control('last-time'), badge = this.control('last-kind'), link = this.control('last-link');
    badge.hidden = !latest;
    link.hidden = !latest?.url;
    time.textContent = latest ? this.format(latest.at, 'latest') : '—';
    time.dateTime = latest ? new Date(latest.at).toISOString() : '';
    if (latest) this.labelKind(badge, latest.kind);
    this.control('scheduled').hidden = !scheduled;
    if (!scheduled) return;
    this.control('scheduled-link').hidden = !scheduled.url;
    const planned = scheduled.plannedAt;
    this.control('scheduled-time').textContent = planned === null ? t('resets.time-pending')
      : t(planned <= Date.now() ? 'resets.waiting-for-confirmation' : 'resets.planned-for', { 0: this.format(planned) });
    this.renderText(scheduled, this.control('scheduled-text'), this.control('scheduled-original'));
  }

  // 所有月份横向排在同一条时间轴，周从周一对齐。
  renderCalendar(records, today) {
    this.closeDayPicker();
    const calendar = this.control('heatmap');
    calendar.hidden = !records.length;
    this.control('timezone').textContent = this.timezone;
    if (!records.length) return;

    const byDay = new Map();
    for (const record of records) {
      const key = dayKey(record.at, this.timezone);
      if (!byDay.has(key)) byDay.set(key, []);
      byDay.get(key).push(record);
    }
    const firstMonth = `${[...byDay.keys()].sort()[0].slice(0, 7)}-01`;
    const first = new Date(`${firstMonth}T00:00:00Z`);
    const start = first.getTime() - ((first.getUTCDay() + 6) % 7) * dayMs;
    const end = Date.parse(`${today}T00:00:00Z`);
    if (start > end) {
      calendar.hidden = true;
      return;
    }
    const weekday = new Intl.DateTimeFormat(locale, { weekday: 'short', timeZone: 'UTC' });
    const month = new Intl.DateTimeFormat(locale, { month: 'short', timeZone: 'UTC' });
    const monthYear = new Intl.DateTimeFormat(locale, { month: 'short', year: '2-digit', timeZone: 'UTC' });
    const fullDate = new Intl.DateTimeFormat(locale, { dateStyle: 'long', timeZone: 'UTC' });
    const grid = this.control('days'), months = this.control('months'), scroll = this.control('calendar-scroll');
    const focusDay = grid.contains(document.activeElement) ? document.activeElement.dataset.resetDay : null;
    // 滚动容器从右端起算，窗口变窄时优先保留最近日期，内部日期仍从左往右排列。
    const oldScroll = scroll.scrollLeft;
    const weeks = [], labels = [];
    let labelYear;
    for (let week = start; week <= end; week += 7 * dayMs) {
      const column = node('div', 'reset-week');
      // 月标签占该月第一个自然日所在的周列，首月和跨年处显示年份。
      for (let offset = 0; offset < 7; offset++) {
        const date = new Date(week + offset * dayMs), key = date.toISOString().slice(0, 10);
        if (key < firstMonth || key > today) {
          const outside = node('span', 'reset-day');
          outside.dataset.outside = 'true';
          column.append(outside);
          continue;
        }
        if (date.getUTCDate() === 1) {
          const year = date.getUTCFullYear();
          const label = node('span', null, (year === labelYear ? month : monthYear).format(date));
          label.style.gridColumn = String(weeks.length + 1);
          labels.push(label);
          labelYear = year;
        }
        // 只有带记录的日期需要格式化悬停说明和无障碍文本。
        const records = byDay.get(key);
        column.append(records ? this.calendarCell(key, fullDate.format(date), records) : node('span', 'reset-day'));
      }
      weeks.push(column);
    }
    calendar.style.setProperty('--reset-weeks', String(weeks.length));
    // 用首周周一到周日生成当前语言的七个标签，与日历行一一对齐。
    this.control('weekdays').replaceChildren(...Array.from({ length: 7 }, (_, index) =>
      node('span', null, weekday.format(start + index * dayMs))));
    months.replaceChildren(...labels);
    grid.replaceChildren(...weeks);
    scroll.scrollLeft = oldScroll;
    if (focusDay) grid.querySelector(`[data-reset-day="${focusDay}"]`)?.focus({ preventScroll: true });
  }

  // 单类型仍直接打开该日最新带链接的原帖，同日两种重置则让用户分别选帖。
  calendarCell(day, dateLabel, records) {
    const original = records.find((record) => record.url);
    const cell = node(original ? 'button' : 'span', 'reset-day');
    const kinds = [...new Set(records.map((record) => record.kind))];
    const mixed = kinds.length > 1;
    cell.dataset.kind = mixed ? 'both' : kinds[0];
    cell.title = `${dateLabel} · ${kinds.map(kindLabel).join(' / ')}`;
    if (original) {
      cell.type = 'button';
      cell.dataset.resetDay = day;
      if (mixed) {
        cell.setAttribute('aria-label', `${dateLabel} · ${t('resets.both')}`);
        cell.setAttribute('aria-haspopup', 'dialog');
        cell.setAttribute('aria-controls', this.dayPicker.id);
        cell.setAttribute('aria-expanded', 'false');
        cell.onclick = () => this.showDayPicker(cell, dateLabel, records);
      } else {
        cell.setAttribute('aria-label', `${cell.title} · ${t('resets.original')}`);
        cell.onclick = () => this.openPost(original.id);
      }
    }
    return cell;
  }

  // 列出这一天的全部记录，缺少来源链接的条目保留文字但禁用跳转。
  showDayPicker(anchor, dateLabel, records) {
    const alreadyOpen = this.dayPicker.matches(':popover-open') && this.pickerAnchor === anchor;
    this.closeDayPicker();
    if (alreadyOpen) return;
    this.control('picker-date').textContent = dateLabel;
    const posts = this.control('picker-posts');
    posts.replaceChildren(...records.map((record) => {
      const button = node('button', 'reset-picker-post');
      button.type = 'button';
      button.disabled = !record.url;
      if (button.disabled) button.title = t('resets.no-original-link');
      const swatch = node('i', 'reset-swatch');
      swatch.dataset.kind = record.kind;
      swatch.setAttribute('aria-hidden', 'true');
      const time = node('time', 'reset-picker-time', this.format(record.at, 'clock'));
      time.dateTime = new Date(record.at).toISOString();
      button.append(swatch, node('span', null, kindLabel(record.kind)), time);
      button.onclick = () => {
        this.closeDayPicker();
        this.openPost(record.id);
      };
      return button;
    }));
    this.pickerAnchor = anchor;
    anchor.setAttribute('aria-expanded', 'true');
    this.dayPicker.showPopover({ source: anchor });
    // 将选择框放在色格附近，窗口边缘自动向内收，避免挡住原帖选项。
    const cell = anchor.getBoundingClientRect(), popup = this.dayPicker.getBoundingClientRect();
    const top = cell.bottom + popup.height + 6 <= window.innerHeight - 10 ? cell.bottom + 6 : cell.top - popup.height - 6;
    const left = Math.min(cell.left, window.innerWidth - popup.width - 10);
    this.dayPicker.style.top = `${Math.max(10, top)}px`;
    this.dayPicker.style.left = `${Math.max(10, left)}px`;
    posts.querySelector('button:not(:disabled)')?.focus({ preventScroll: true });
  }

  // 切页和重绘前关闭弹层，避免留在已销毁的日历格上。
  closeDayPicker() {
    if (this.dayPicker.matches(':popover-open')) this.dayPicker.hidePopover();
  }

  // 每条公告是一张卡片，不分页，不随日历点击重排或缩减。
  renderAnnouncements(records) {
    const list = this.control('announcements');
    const focus = list.contains(document.activeElement) ? document.activeElement.dataset.resetFocus : null;
    list.replaceChildren(...records.map((record) => this.announcementCard(record)));
    if (focus) list.querySelector(`[data-reset-focus="${focus}"]`)?.focus({ preventScroll: true });
  }

  // 正文先展示来源站译文，英文原文紧接在下方直接可读。
  announcementCard(record) {
    const card = node('li', 'reset-record');
    const heading = node('div', 'reset-record-head'), meta = node('div', 'reset-record-meta');
    const time = node('time', null, this.format(record.at)), badge = node('span', 'reset-kind');
    time.dateTime = new Date(record.at).toISOString();
    this.labelKind(badge, record.kind);
    meta.append(time, badge);
    if (record.observed) meta.append(node('span', 'reset-observed', t('resets.observed')));
    heading.append(meta);
    if (record.url) {
      const button = node('button', 'reset-post-button', t('resets.original'));
      button.type = 'button';
      button.dataset.resetFocus = `post-${record.id}`;
      button.onclick = () => this.openPost(record.id);
      heading.append(button);
    }
    const message = node('p', 'reset-message'), original = node('div', 'reset-original');
    original.append(node('span', 'reset-original-label', t('resets.english-original')), node('p', 'reset-original-text'));
    this.renderText(record, message, original);
    card.append(heading, message, original);
    return card;
  }

  // 缺少本地化文本时明确标记，英文原文始终使用来源实际给出的内容。
  renderText(record, message, original) {
    const display = record.translation;
    message.textContent = display || t('resets.translation-missing');
    message.lang = locale;
    message.classList.toggle('reset-missing', !display);
    original.hidden = !record.text;
    const originalText = original.querySelector('.reset-original-text');
    originalText.lang = 'en';
    originalText.textContent = record.text;
  }

  // 同一分类在日历图例、最新记录和公告卡片中保持一致。
  labelKind(badge, kind) {
    badge.textContent = kindLabel(kind);
    badge.dataset.kind = kind;
  }

  // 只提交记录编号，打开的是主进程核对过的 X 地址。
  openPost(id) { void this.command('reset-post', id).catch(() => {}); }
}
