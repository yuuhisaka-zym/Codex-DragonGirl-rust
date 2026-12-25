// 只合计已确认身份的订阅账户。共用额度的目录保留一个入口，优先使用连接正常的实例。
export function activityAccounts(instances) {
  const accounts = new Map();
  for (const item of instances) {
    if (!item.identity || item.account?.type === 'apiKey' || item.quota?.gatewayUsage || item.quotaUnavailable) continue;
    const group = accounts.get(item.identity);
    if (!group) accounts.set(item.identity, { identity: item.identity, item, ids: [item.id] });
    else {
      group.ids.push(item.id);
      if (group.item.error && !item.error) group.item = item;
    }
  }
  return [...accounts.values()];
}

// 官方只提供账户日用量。细分到实例、模型或项目后必须使用已按条件筛选的本机数据。
export function localActivityOnly(filter) {
  return ['home', 'model', 'project', 'tier', 'source', 'thread'].some(key => filter[key]);
}

// 每个账户只统计一次，官方图表直接使用服务返回的日期和数值。
export function officialActivity(accounts, { fromDay, toDay } = {}) {
  const daily = {}, covered = new Set();
  let latest = '', cached = false;
  for (const account of accounts) {
    if (!account.daily || covered.has(account.identity)) continue;
    covered.add(account.identity);
    for (const [day, value] of Object.entries(account.daily)) {
      if (fromDay && day < fromDay || toDay && day > toDay) continue;
      daily[day] = (daily[day] || 0) + value;
      if (day > latest) latest = day;
      if (account.error) cached = true;
    }
  }
  const total = Object.values(daily).reduce((sum, value) => sum + value, 0);
  if (!Number.isSafeInteger(total)) return { daily: {}, total: null, latest: '', error: 'diagnostic.query' };
  return { daily, total: latest ? total : null, latest, cached };
}

// 日历只用 UTC 计算日期格位置，实际每日汇总已经由账本按用户时区归属。
export function activityCalendar(daily, year, today, { fromDay, toDay } = {}) {
  const first = new Date(Date.UTC(year, 0, 1));
  const start = new Date(first);
  start.setUTCDate(start.getUTCDate() - (start.getUTCDay() + 6) % 7);
  const end = `${year}-12-31`;
  const weeks = [];
  let cumulative = 0;
  // 补齐首尾周用于对齐周一到周日，跨年和未来的格子不参与统计。
  while (start.toISOString().slice(0, 10) <= end) {
    const days = [];
    for (let i = 0; i < 7; i++) {
      const day = start.toISOString().slice(0, 10);
      const inYear = start.getUTCFullYear() === year;
      const available = inYear && day <= today;
      const inRange = (!fromDay || day >= fromDay) && (!toDay || day <= toDay);
      const recorded = available && inRange && Object.hasOwn(daily, day);
      const value = recorded ? Math.max(0, Number(daily[day]) || 0) : 0;
      days.push({ day, value, inYear, available, inRange, recorded });
      start.setUTCDate(start.getUTCDate() + 1);
    }
    const valid = days.filter((day) => day.available);
    const value = valid.reduce((sum, day) => sum + day.value, 0);
    cumulative += value;
    weeks.push({ days, value, cumulative, from: valid[0]?.day, to: valid.at(-1)?.day });
  }
  return weeks;
}

// 四档相对强度保留真实零值，避免有用量的日期与无记录日期混淆。
export function activityLevel(value, max) {
  if (value <= 0 || max <= 0) return 0;
  return Math.max(1, Math.min(4, Math.ceil(Math.sqrt(value / max) * 4)));
}
