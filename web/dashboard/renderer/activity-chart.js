import { locale, t } from '../shared/i18n.js';
import { compactTokens } from '../shared/presentation.js';
import { activityLevel } from '../shared/activity.js';

// 图表只插入纯文本标签，数值保留原始精度直到显示时才缩写。
function label(tag, className, text) {
  const element = document.createElement(tag);
  element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

// 两种图共用每日提示。明确记录为零的日期与无记录日期采用不同文案。
function dayHint(day) {
  return day.day + '\n' + (day.recorded ? compactTokens(day.value) + ' ' + t('ui.tokens') : t('activity.missing'));
}

// 按周一至周日排列整年，月份文字占用到下个月开始前的列数。
export function renderHeatmap(target, weeks, days, chartHint) {
  const grid = label('div', 'activity-days');
  const months = label('div', 'activity-months');
  const monthFormat = new Intl.DateTimeFormat(locale, { month: 'short', timeZone: 'UTC' });
  const max = Math.max(0, ...days.map(day => day.value));
  target.style.setProperty('--weeks', weeks.length);
  let lastMonth, monthLabel;
  for (const [index, week] of weeks.entries()) {
    const month = week.days.find(day => day.inYear)?.day.slice(5, 7);
    if (month && month !== lastMonth) {
      const column = index + 1;
      if (monthLabel) monthLabel.style.gridColumnEnd = column;
      monthLabel = label('span', '', monthFormat.format(Date.UTC(2000, Number(month) - 1)));
      monthLabel.style.gridColumn = `${column} / -1`;
      months.append(monthLabel);
      lastMonth = month;
    }
  }
  // 跨年只留对齐位，未来日期与筛选范围外的日期留空，缺报用斜纹。
  for (const day of days) {
    const cell = label('div', 'activity-cell');
    cell.dataset.day = day.day;
    cell.dataset.level = activityLevel(day.value, max);
    if (!day.inYear) cell.classList.add('unavailable');
    else if (!day.available || !day.inRange) {
      cell.classList.add('future');
      if (!day.available) chartHint(cell, t('dashboard.upcoming', { 0: day.day }));
    } else {
      if (!day.recorded) cell.classList.add('missing');
      chartHint(cell, dayHint(day));
    }
    grid.append(cell);
  }
  target.append(grid, months);
}

// 使用原生 SVG 绘制线条，刻度和交互区域保留为常规元素，窗口缩放时字体不变形。
function svgElement(tag, attributes) {
  const element = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  return element;
}

// 纵轴从零开始，向上取便于阅读的整数间隔，少量用量也能得到四个不同的刻度。
function tickStep(max) {
  const step = Math.max(1, max / 4);
  const base = 10 ** Math.floor(Math.log10(step));
  return Math.ceil(base * [1, 1.25, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find(n => n * base >= step));
}

// 一屏最多展示三十个自然日。滚动容器从右边开始，默认显示最新记录，日期仍从左到右递增。
const VISIBLE_DAYS = 30;

// 后台更新时保留正在查看的日期。停留在右端时让新的一天自动进入视野。
export function activityLineAnchor(target) {
  const viewport = target.querySelector('.activity-timeline');
  if (!viewport?.clientWidth || viewport.scrollLeft >= -1) return;
  const offset = Math.round(-viewport.scrollLeft * VISIBLE_DAYS / viewport.clientWidth);
  const points = viewport.querySelectorAll('.activity-point');
  return points[points.length - 1 - offset]?.dataset.day;
}

// 触控板与触摸屏沿用原生横向滚动，鼠标按住绘图区左右拖动，滚动条自身保留系统交互。
function bindTimelineDrag(viewport, track) {
  let origin;
  track.addEventListener('pointerdown', event => {
    if (event.button !== 0 || event.pointerType !== 'mouse' || !event.isPrimary) return;
    event.preventDefault();
    origin = { x: event.clientX, left: viewport.scrollLeft };
    track.setPointerCapture(event.pointerId);
    track.classList.add('dragging');
  });
  track.addEventListener('pointermove', event => {
    if (origin && track.hasPointerCapture(event.pointerId))
      viewport.scrollLeft = origin.left + origin.x - event.clientX;
  });
  // 松开、系统取消或拖出窗口都会释放捕获。
  track.addEventListener('lostpointercapture', () => {
    origin = null;
    track.classList.remove('dragging');
  });
}

// 横轴保留真实日距。只在有记录的日期画点，缺报位置连续连线，不补造数值。
export function renderActivityLine(target, days, chartHint, anchor) {
  const first = days.findIndex(day => day.recorded);
  if (first < 0) {
    target.append(label('p', 'empty', t('activity.no-range')));
    return;
  }
  const series = days.slice(first, days.findLastIndex(day => day.recorded) + 1);
  const step = tickStep(Math.max(...series.map(day => day.value)));
  const axis = label('div', 'activity-axis');
  const plot = label('div', 'activity-plot');
  const dates = label('div', 'activity-dates');
  const svg = svgElement('svg', { viewBox: '0 0 1000 100', preserveAspectRatio: 'none', 'aria-hidden': true });
  const gradient = svgElement('linearGradient', { id: 'activity-fill', x2: 0, y2: 1 });
  gradient.append(svgElement('stop', { offset: 0, 'stop-opacity': 0.22 }),
    svgElement('stop', { offset: 1, 'stop-opacity': 0.015 }));
  svg.append(gradient);
  for (let i = 4; i >= 0; i--) {
    axis.append(label('span', '', compactTokens(step * i)));
    const y = (4 - i) * 25;
    svg.append(svgElement('line', { x1: 0, x2: 1000, y1: y, y2: y }));
  }
  plot.append(svg);
  // 一天占一列，点落在列中间。即使某天缺报，仍可悬停查看日期和缺报状态。
  const viewport = label('div', 'activity-timeline');
  const track = label('div', 'activity-track');
  track.style.setProperty('--days', series.length);
  track.style.width = Math.max(1, series.length / VISIBLE_DAYS) * 100 + '%';
  let line = '';
  for (const [index, day] of series.entries()) {
    const hit = label('div', 'activity-point');
    hit.dataset.day = day.day;
    chartHint(hit, dayHint(day));
    plot.append(hit);
    if (!day.recorded) continue;
    const x = (index + 0.5) * 1000 / series.length;
    const y = 100 - day.value / step * 25;
    line += (line ? 'L' : 'M') + x + ' ' + y;
    hit.style.setProperty('--height', y + '%');
    hit.classList.add('recorded');
  }
  const halfDay = 500 / series.length;
  const area = line + `L${1000 - halfDay} 100L${halfDay} 100Z`;
  svg.append(svgElement('path', { d: area, fill: 'url(#activity-fill)' }),
    svgElement('path', { d: line, class: 'activity-stroke', fill: 'none' }));
  // 从最新一天向前均匀标注日期。短范围也能标出首尾，避免两侧文字被裁掉。
  const interval = Math.max(1, Math.ceil((Math.min(series.length, VISIBLE_DAYS) - 1) / 6));
  for (let index = series.length - 1; index >= 0; index -= interval) {
    if (index < interval && index !== series.length - 1) index = 0;
    const text = label('span', '', series[index].day.slice(5).replace('-', '/'));
    text.style.left = `clamp(20px, ${(index + 0.5) * 100 / series.length}%, 100% - 20px)`;
    dates.append(text);
  }
  const chart = label('div', 'activity-line');
  track.append(plot, dates);
  viewport.append(track);
  chart.append(axis, viewport);
  target.append(chart);
  if (series.length > VISIBLE_DAYS) {
    viewport.classList.add('scrollable');
    bindTimelineDrag(viewport, track);
    // 滚动到任意位置时只露出完整日期，避免窗口边缘残留半个数字。
    const labels = new IntersectionObserver(entries => {
      for (const entry of entries)
        entry.target.style.visibility = entry.intersectionRatio >= 0.99 ? 'visible' : 'hidden';
    }, { root: viewport, threshold: 0.99 });
    for (const date of dates.children) labels.observe(date);
    const index = anchor && series.findIndex(day => day.day === anchor);
    if (index >= 0) viewport.scrollLeft = -(series.length - 1 - index) * viewport.clientWidth / VISIBLE_DAYS;
  }
}
