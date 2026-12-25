import { midnight, nextDay } from './time.js';

// 保留日历日期和快捷选项，在每次请求时才按当前统计时区换算。
export function rangeDays(range, today) {
  if (range === 'all') return { fromDay: '', toDay: '' };
  const start = new Date(today + 'T12:00:00Z');
  if (range === 'month') start.setUTCDate(1);
  else if (range !== 'today') start.setUTCDate(start.getUTCDate() - Number(range) + 1);
  return { fromDay: start.toISOString().slice(0, 10), toDay: today };
}

// 快捷日期每次滚动，手选日期保持不变。查询结束时间取次日零点，不包含该时刻。
export function ledgerQuery(filter, timezone, today) {
  const { range, fromDay, toDay, ...query } = filter;
  const days = range ? rangeDays(range, today) : { fromDay, toDay };
  if (days.fromDay) query.from = midnight(days.fromDay, timezone);
  if (days.toDay) query.to = midnight(nextDay(days.toDay), timezone);
  return query;
}

// 日志可能来自不同系统，保留根目录和原始路径用于搜索、提示和筛选。
export function projectName(project) {
  if (/^[A-Za-z]:[\\/]$/.test(project)) return project;
  return project?.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || project || '';
}

// 同名项目需要显示完整路径，唯一的项目只显示末级目录。
export function projectOptions(projects) {
  const paths = projects.filter(Boolean);
  const names = paths.map(projectName);
  const counts = new Map();
  for (const name of names) counts.set(name, (counts.get(name) || 0) + 1);
  return paths.map((project, i) => [project, counts.get(names[i]) > 1 ? project : names[i]]);
}
