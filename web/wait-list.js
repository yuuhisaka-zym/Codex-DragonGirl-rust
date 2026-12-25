import { t, locale } from './src/shared/i18n.js';
import { translateDocument } from './src/renderer/i18n-dom.js';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const badge = document.getElementById('wait-badge');
const panel = document.getElementById('inbox');
const items = document.getElementById('items');
const template = document.getElementById('entry');
const action = name => invoke('wait_panel', { action: name });
const relative = new Intl.RelativeTimeFormat(locale, { style: 'short' });
let clock;

function updateTimes() {
  clearTimeout(clock);
  if (panel.hidden || document.hidden) return;
  for (const stamp of items.querySelectorAll('time')) {
    const minutes = Math.floor((Date.now() - Date.parse(stamp.dateTime)) / 60000);
    stamp.textContent = minutes < 1 ? t('wait.now') : minutes < 60 ? relative.format(-minutes,'minute')
      : minutes < 1440 ? relative.format(-Math.floor(minutes/60),'hour') : relative.format(-Math.floor(minutes/1440),'day');
  }
  clock = setTimeout(updateTimes, 15000);
}

function makeRow(id) {
  const row = template.content.firstElementChild.cloneNode(true);
  row.dataset.id = String(id);
  row.querySelector('.dismiss').onclick = event => {
    // Stable local IDs only. Dismiss never answers the actual Codex request.
    if (event.detail <= 1) void invoke('backend', {method:'dismiss-wait', params:{id}});
  };
  return row;
}

function render(rows) {
  const previous = new Map([...items.children].map(el => [Number(el.dataset.id), el]));
  const offset = items.scrollTop;
  items.replaceChildren(...rows.map(({id,event,name,time,instance}) => {
    const row = previous.get(id) ?? makeRow(id);
    row.dataset.event = event;
    const source = row.querySelector('.instance');
    source.hidden = !instance;
    source.textContent = source.title = instance || '';
    const label = row.querySelector('strong');
    label.textContent = label.title = name;
    row.querySelector('.meta span').textContent = t(event === 'question' ? 'wait.question' : 'wait.approval');
    const stamp = row.querySelector('time');
    stamp.dateTime = new Date(time).toISOString();
    stamp.title = new Date(time).toLocaleString(locale);
    const remove = row.querySelector('.dismiss');
    remove.title = t('wait.dismiss');
    remove.setAttribute('aria-label', [remove.title,instance,name].filter(Boolean).join(' · '));
    return row;
  }));
  items.scrollTop = offset;
  updateTimes();
}

function place(node, [x,y,w,h]) {
  Object.assign(node.style, { left:x+'px', top:y+'px', width:w+'px', height:h+'px' });
}
translateDocument();
badge.onclick = () => action(panel.hidden ? 'expand' : 'close');
document.getElementById('close').onclick = () => action('close');
document.addEventListener('visibilitychange', updateTimes);
document.addEventListener('keydown', e => { if (e.key === 'Escape') void action('close'); });
await listen('wait-model', ({payload}) => {
  const {count,list,rows} = payload;
  place(badge, payload.badge);
  badge.querySelector('span').textContent = count > 99 ? '99+' : String(count);
  badge.toggleAttribute('data-wide',count > 9);
  badge.setAttribute('aria-label',t('wait.count',{count}));
  badge.setAttribute('aria-expanded',String(!!list));
  badge.hidden = false;
  panel.hidden = !list;
  if (list) place(panel,list);
  render(rows);
});
await action('ready');
