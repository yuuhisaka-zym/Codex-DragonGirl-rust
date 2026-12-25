import { t } from '../shared/i18n.js';

// 只把跟随意图保存在设置中，计算、显示和导出使用本轮实际生效的时区。
export const SYSTEM_TIMEZONE = 'system';

// 系统时区可能因旅行或用户修改而变化，不复用上一次检测用的格式器。
export function systemTimeZone() {
  return new Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
}

// 同一轮统计允许主进程传入同一个时区快照，避免工作线程的默认时区滞后。
export function resolveTimeZone(preference, systemZone) {
  return preference && preference !== SYSTEM_TIMEZONE ? preference : systemZone || systemTimeZone();
}

// 接受运行时支持的旧别名和固定偏移，不允许对象、数组或未知名称进入设置。
export function normalizeTimeZone(value) {
  if (typeof value !== 'string' || !value || value.length > 80 || value === SYSTEM_TIMEZONE) return SYSTEM_TIMEZONE;
  try {
    new Intl.DateTimeFormat('en', { timeZone: value });
    return value;
  } catch {
    return SYSTEM_TIMEZONE;
  }
}

// 每种展示格式只缓存当前时区的 ICU 实例，切换时区时重新创建，日期和倒计时仍每次计算。
export function formatterForZone(locale, options) {
  let zone, formatter;
  return (preference) => {
    const timezone = resolveTimeZone(preference);
    if (!formatter || timezone !== zone) {
      formatter = new Intl.DateTimeFormat(locale, { ...options, timeZone: timezone });
      zone = timezone;
    }
    return formatter;
  };
}

const calendar = { year: 'numeric', month: '2-digit', day: '2-digit' };
const clockFields = { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' };
const calendarDate = formatterForZone('en-CA', calendar);
const resetDateTime = formatterForZone('en-CA', { ...calendar, ...clockFields });

// 日期边界按所选时区换算，避免北京时间午夜被 UTC 日期拆开。
export function dayKey(timestamp = Date.now(), timezone = SYSTEM_TIMEZONE) {
  return calendarDate(timezone).format(timestamp);
}
// 找到进入目标日期的第一秒。当地零点可能因夏令时不存在、出现两次，或整天被跳过。
export function midnight(day, timezone = SYSTEM_TIMEZONE) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(day)) throw new Error(t('time.invalid-date-format'));
  const utc = Date.parse(day + 'T00:00:00Z');
  if (!Number.isFinite(utc) || new Date(utc).toISOString().slice(0, 10) !== day)
    throw new Error(t('time.invalid-date-format'));
  const fmt = calendarDate(timezone);
  let lo = utc / 1000 - 86400, hi = utc / 1000 + 86400;
  while (lo < hi) {
    const middle = Math.floor((lo + hi) / 2);
    if (fmt.format(middle * 1000) < day) lo = middle + 1;
    else hi = middle;
  }
  return lo * 1000;
}
// 区间终点使用下一个自然日，覆盖跨夏令时的 23 或 25 小时日。
export function nextDay(day) {
  const date = new Date(day + 'T12:00:00Z');
  date.setUTCDate(date.getUTCDate() + 1);
  return date.toISOString().slice(0, 10);
}

// 重置时间沿用统计时区；跨日以月.日显示日期，未知或已到期时不推测下个周期。
export function quotaResetTime(timestamp, preference = SYSTEM_TIMEZONE, now = Date.now()) {
  if (!Number.isFinite(timestamp) || timestamp <= 0)
    return { text: t('time.reset-time-unknown'), title: t('time.the-service-did-not-provide-a-reset') };
  const timezone = resolveTimeZone(preference);
  const parts = Object.fromEntries(resetDateTime(timezone).formatToParts(timestamp).map((part) => [part.type, part.value]));
  const clock = `${parts.hour}:${parts.minute}`;
  const title = t('time.resets-at-on', { 0: parts.year, 1: parts.month, 2: parts.day, 3: clock, 4: timezone });
  if (timestamp <= now) return { text: t('time.reset-pending'), title: t('time.waiting-for-the-next-quota-reading', { 0: title }) };
  const date = dayKey(timestamp, timezone) === dayKey(now, timezone) ? '' : `${parts.month}.${parts.day} `;
  return { text: t('time.resets-at', { 0: date, 1: clock }), title };
}
