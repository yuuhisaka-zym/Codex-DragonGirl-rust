import { BUBBLE_SIZE } from './src/shared/geometry.js';

const {invoke} = window.__TAURI__.core;
const channel = new BroadcastChannel('dragon-pet-bubble');
let listener;
let model;
let received = false;
const noop = () => {};
function normalize(value) {
  const revision = value?.revision || 0;
  const scale = value?.scale || 1;
  return {...value, text:value?.text || '', kind:value?.kind || 'speech', showId:value?.showId || 0,
    side:['below','bottom'].includes(value?.side) ? 'below' : 'above',
    horizontal:value?.horizontal ?? 'left', tailX:value?.tailX ?? BUBBLE_SIZE.width * scale / 2, scale,
    maxWidth:value?.maxWidth ?? BUBBLE_SIZE.width, maxHeight:value?.maxHeight ?? BUBBLE_SIZE.height,
    revision, measuredRevision:revision };
}
function signal(action) {
  if (model) channel.postMessage({action, revision:model.revision, showId:model.showId, kind:model.kind, typingId:model.typingId});
}

await window.__TAURI__.event.listen('bubble-input',({payload}) => {
  if (!model || payload.showId !== model.showId || payload.kind !== model.kind) return;
  if (payload.action === 'advance') signal('advance');
  if (payload.action === 'scroll') {
    const pane = document.getElementById('bubble-content');
    pane.scrollTop -= payload.delta * 48 / 120;
  }
});

await window.__TAURI__.event.listen('bubble',({payload}) => {
  received = true;
  model = payload;
  listener?.(model ? normalize(model) : null);
  document.getElementById('canvas').style.visibility = model ? '' : 'hidden';
});
window.dragonGirl = Object.freeze({
  ready:noop, interactive:noop, onCursor:noop, onInputState:noop, measureBubble:noop,
  onBubble(callback) { listener = callback; },
  bootstrap:async () => {
    const initial = await invoke('bubble_ready');
    if (!received) model = initial;
    document.getElementById('canvas').style.visibility = model ? '' : 'hidden';
    return model ? normalize(model) : null;
  },
  advanceBubble:() => signal('advance'), closeBubble:() => signal('close'),
  prayerTyped:id => { if (id === model?.typingId) signal('prayer-typed'); }
});
await import('./src/renderer/bubble.js');
