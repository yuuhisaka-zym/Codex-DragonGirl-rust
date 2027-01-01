import { apiUsageEstimateDisplay, apiUsageLabel } from './src/shared/api-usage-display.js';
import { bubbleFor } from './pet-usage.js';
import { dragonHairstyle } from './src/shared/dragon-gear.js';
import { dialogueLine, nextChatIndex, prayerText } from './src/shared/dialogue.js';
import { tapExpression } from './src/shared/expression.js';
import { completionBubble } from './src/shared/presentation.js';
import { BUBBLE_FRAME, BUBBLE_SIZE, bubbleDimensions, characterSize, placeBubble } from './src/shared/geometry.js';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const listeners = new Map();
const subscribe = name => cb => {
  listeners.set(name, cb);
  return () => listeners.delete(name);
};
const publish = (name, ...args) => listeners.get(name)?.(...args);
const noop = () => {};
const counts = new Map([['chat', nextChatIndex()]]);
const channel = new BroadcastChannel('dragon-pet-bubble');
let waveId = null;
let state = {};
let initialized = false;
let visible = true;
let dragging = false;
let lastMeal;
const shownUpdates = new Set();
let activeNotice;
const invokeAction = (method,params) => invoke('backend',{method,params})
  .catch(error => console.warn('桌面操作未完成',error));
let facingLeft = false;
let praying = false;
let lastPoseSeq = 0;
let autoPrayerTypingId;
let bubble = null;
let workArea;
let timer;
let revision = 0;
let showId = 0;
let previousLayout;
let lastMask;
let lastShape;
const settings = () => state.settings ?? {};
const dimensions = () => characterSize(state.appearance?.scale || 1, { width:1024, height:1024 });

function layout() {
  const options = settings();
  const asset = new URL(dragonHairstyle(options.dragonHairstyleId).image, location.href).href;
  const flipped = !!options.flip !== (options.autoFlip !== false && facingLeft);
  return { asset, visible, praying, flipped, rect:{x:0, y:0, ...dimensions()},
    appearance:{ asset, status:state.instance?.taskState || 'idle', settings:options } };
}

function refreshLayout() {
  if (!initialized) return;
  const model = layout();
  const key = JSON.stringify(model);
  if (key === previousLayout) return;
  previousLayout = key;
  publish('layout', model);
  // The native input window tracks the static silhouette, not every blink.
  const { width, height } = model.rect;
  const shape = [width,height,model.flipped].join('/');
  if (lastShape !== shape) updateMask();
  lastShape = shape;
}

function updateMask() {
  if (!initialized) return;
  const image = document.getElementById('portrait');
  if (!image) return;
  const { flipped, rect:{ width,height } } = layout();
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d', {willReadFrequently:true});
  if (flipped) ctx.setTransform(-1,0,0,1,width,0);
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(image,0,0,width,height);
  const { data } = ctx.getImageData(0,0,width,height);
  const bits = new Uint8Array(width*height);
  for(let i=0;i<bits.length;i++) bits[i] = data[4*i+3] > 24 ? 1 : 0;
  const mask = bits.join('');
  if (lastMask === mask) return;
  lastMask = mask;
  invoke('ready',{width,height,mask}).catch(error => {
    lastMask = null;
    console.error('同步立绘轮廓失败',error);
  });
}

function say(kind) {
  const index = counts.get(kind) ?? 0;
  counts.set(kind,kind === 'chat' ? nextChatIndex(index) : index + 1);
  return dialogueLine(kind,index);
}

// Rust supplies the display work area relative to the pet. Keep the same logical
// coordinates, scale, and thought-bubble anchor as the original desktop app.
function positionBubble() {
  if (bubble) {
    if (!workArea) return;
    const character = {x:0,y:0,...dimensions()};
    const size = bubbleDimensions(character.width,workArea,settings().bubbleScale);
    const {bounds,side,horizontal,tailX} = placeBubble(character,workArea,size);
    if (bubble.bounds?.x === bounds.x && bubble.bounds.y === bounds.y &&
        bubble.side === side && bubble.horizontal === horizontal && bubble.tailX === tailX &&
        bubble.scale === size.scale && bubble.maxWidth === size.width && bubble.maxHeight === size.height) return;
    // A side change only redraws the outline. Resizing remeasures the text
    // without restarting the opening animation or the prayer typing session.
    if (bubble.bounds && bubble.scale !== size.scale) bubble.revision = ++revision;
    // Use the same design frame as the SVG. Only the oval accepts input.
    const {inset, width, height} = BUBBLE_FRAME;
    const top = side === 'below' ? height - inset : inset;
    const hit = [inset, top, BUBBLE_SIZE.width - width + inset, top + BUBBLE_SIZE.height - height]
      .map(n => n * size.scale);
    bubble = {...bubble, bounds, hit, side, horizontal, tailX,
      maxWidth:size.width, maxHeight:size.height, scale:size.scale};
  }
  invoke('bubble',{model:bubble}).catch(error => console.error('气泡显示失败',error));
}

// Opening a new bubble can interrupt loading or playback. Late replies
// from the previous window must never close the new dialogue.
function cancelWave() {
  if (waveId === null) return;
  const id = waveId;
  waveId = null;
  void invoke('prayer_wave',{id,cancel:true}).catch(error=>console.warn('波纹取消失败',error));
}

function waveState({id,started}) {
  if (waveId !== id) return;
  if (!started) waveId = null;
  // Release the hands and the completed prayer together on the first frame,
  // or immediately when there is no eligible Codex window.
  if (bubble?.typingId === id) hide(true);
  if (!started) showPendingUpdate();
}

function setBubble(model) {
  if (model) cancelWave();
  bubble = model;
  const next = model?.kind === 'prayer';
  if (next !== praying) {
    praying = next;
    refreshLayout();
  }
  positionBubble();
}

function hide(keepWave = false) {
  if (!keepWave) cancelWave();
  clearTimeout(timer);
  activeNotice = null;
  if (bubble) setBubble(null);
  // A hide can be part of a state change. Wait until the new state is applied.
  if (state.updateVersion && !shownUpdates.has(state.updateVersion)) queueMicrotask(showPendingUpdate);
}

function show(content,kind,refresh = false) {
  if (!content || !visible || dragging) return;
  if (kind !== 'notice') activeNotice = null;
  const data = typeof content === 'string' ? {text:content} : content;
  // Distinct notifications must not share a pressed ellipse. Fee and timer
  // updates keep their identity, even when delivered between down and up.
  if (!bubble || (kind === bubble.kind && !refresh && !data.showId)) showId++;
  revision++;
  setBubble({...data, kind, text:data.text ?? '', revision, showId,
    typingId:kind === 'prayer' ? revision : null});
  if (refresh) return;
  clearTimeout(timer);
  if (kind !== 'prayer' && !settings().pinnedBubble) {
    const seconds = Math.max(settings().bubbleSeconds || 10, data.completion?.relay?.pending ? 33 : 0);
    timer = setTimeout(hide,seconds*1000);
  }
}

function advance() {
  if (!visible || dragging) return;
  if (settings().speechEnabled === false && !praying) return hide();
  if (bubble?.kind === 'usage' || bubble?.kind === 'task-time') {
    // 标记跟随本轮语录。重新定位保留标记，菜单语录或通知替换时自然清除。
    show({text:say('chat'),tapDialogue:true},'speech');
  } else if (bubble) hide();
  else if (state.taskTime) show(state.taskTime,'task-time');
  // 没有用量数据时，原版也将备用文本作为第一步用量气泡显示。
  else show(state.usage || say('chat'),'usage');
}

function runtime(payload, switched = false) {
  // A timer dispatch can race the snapshot selecting a different account.
  if (payload.accountKey && payload.accountKey !== state.accountKey) return;
  const prior = state.taskTime;
  const {active,taskTime,prayer,poseSeq} = payload;
  Object.assign(state,{active,taskTime,prayer,poseSeq});
  if (!initialized) return;
  if (bubble?.kind === 'task-time' && state.taskTime !== prior) {
    if (state.taskTime) show(state.taskTime,'task-time',true);
    else hide();
  }
  // A regular task gets a short pose. Only a coding-prayer winner reads the
  // whole text. Ending a task must not dismiss a manually requested prayer.
  const eligible = active && !state.quiet && settings().expressionsEnabled !== false;
  if (autoPrayerTypingId != null && (!prayer || !eligible || poseSeq !== lastPoseSeq)) {
    if ((praying && bubble.typingId === autoPrayerTypingId) || waveId === autoPrayerTypingId) hide();
    autoPrayerTypingId = undefined;
  }
  // Returning to an older parallel task must not replay an already seen pose.
  if (!(poseSeq > lastPoseSeq)) return;
  // Consume suppressed poses too. A preferences change is not a new task.
  lastPoseSeq = poseSeq;
  if (!eligible || switched || praying || waveId !== null || !visible || dragging) return;
  if (!prayer) publish('expression','prayer');
  else if (settings().speechEnabled !== false) {
    show(prayerText(),'prayer');
    autoPrayerTypingId = bubble.typingId;
  }
}

function receive(payload) {
  if (!payload) return;
  if (payload.usage === undefined) payload.usage = bubbleFor(payload.instance, payload.settings, payload.todayTokens, payload.timezone);
  const switched = !!state.accountKey && payload.accountKey !== state.accountKey;
  if (payload.accountKey !== state.accountKey && (bubble || waveId !== null)) hide();
  const previousUsage = state.usage;
  const previousScale = state.appearance?.scale;
  const previousBubbleScale = settings().bubbleScale;
  const prior = state.taskTime;
  state = {...payload,taskTime:initialized ? prior : payload.taskTime};
  refreshLayout();
  if (!initialized) return;
  if (settings().speechEnabled === false && bubble && !praying) hide();
  if (activeNotice?.event === 'update' && !allowsUpdate()) hide();
  if (waveId !== null && (settings().motion === false || settings().expressionsEnabled === false)) hide();
  if (bubble?.kind === 'usage' && payload.usage && JSON.stringify(previousUsage) !== JSON.stringify(payload.usage))
    show(payload.usage,'usage',true);
  runtime(payload,switched);
  if (bubble && (previousScale !== state.appearance?.scale || previousBubbleScale !== settings().bubbleScale))
    positionBubble();
  showPendingUpdate();
}

function handleClick(test) {
  if (test) {
    publish('poke');
    requestAnimationFrame(() => invoke('feedback_shown'));
    return;
  }
  if (!visible || dragging) return;
  // 只有轻点角色收起本轮语录才呲牙，直接点击气泡或超时关闭都不触发表情。
  const grin = bubble?.kind === 'speech' && bubble.tapDialogue;
  advance();
  publish('poke');
  if (settings().expressionsEnabled !== false)
    publish('expression',grin ? 'grin' : tapExpression(state.instance));
}

function allowsUpdate() {
  const s = settings();
  return !state.quiet && s.speechEnabled !== false &&
    s.startupUpdateReminder !== false && s.updateNotifications !== false;
}

// A release may arrive before the portrait loads, during a prayer, or while
// a higher priority bubble is visible. Acknowledge only the version displayed.
function showPendingUpdate() {
  const version = state.updateVersion;
  if (!version || shownUpdates.has(version) || !initialized || !workArea ||
      !visible || dragging || bubble || praying || waveId !== null || !allowsUpdate()) return;
  if (!notify({event:'update', text:'叮~叮！有新版本哟！'})) return;
  shownUpdates.add(version);
  void invokeAction('update-shown',{version});
}

function notify(message,kind='notice') {
  if (!message || !visible || dragging) return false;
  if (message.event && message.event !== 'reset' &&
      (message.event !== 'update' || (settings().updateSound !== false && settings().soundEnabled)))
    // A stopped task keeps the completion sound but has its own visual cue.
    publish('sound',message.event,message.dialogueKind);
  if (praying || waveId !== null) return false;
  const content = message.turnUsage ? completionBubble(message.turnUsage)
    : message.dialogueKind ? say(message.dialogueKind) : message.text;
  const speak = content && settings().speechEnabled !== false;
  const animate = message.expression && settings().expressionsEnabled !== false;
  if (speak) {
    activeNotice = kind === 'notice' ? message : null;
    show(withCost(content,message.relay),kind);
  }
  if (animate) publish('expression',message.expression);
  return Boolean(speak || animate);
}

function withCost(content,source) {
  const relay = apiUsageEstimateDisplay(source,true);
  if (!relay) return content;
  const text = typeof content === 'string' ? content : content.text;
  const note = [apiUsageLabel(source),relay.note,relay.readingStatus].filter(Boolean).join(' · ');
  return {text,completion:{title:text,metrics:[],...content.completion,relay:{...relay,note}}};
}

function updateCost(update) {
  if (bubble?.kind !== 'notice' || !update?.turnKey || activeNotice?.turnKey !== update.turnKey ||
      activeNotice.home !== update.home) return;
  const next = withCost(bubble,update.relay);
  const settled = bubble.completion?.relay?.pending && !next.completion?.relay?.pending;
  if (next !== bubble) show({...next,showId:bubble.showId},'notice',!settled);
}

// Only clicking the actual ellipse invokes its action. Clicking the character
// while a notification is displayed still just dismisses it.
function clickBubble() {
  const notice = activeNotice;
  if (bubble?.kind === 'notice' && notice) {
    if (notice.event === 'reset' && notice.postId)
      void invokeAction('open-announcement',{id:notice.postId});
    else if (notice.event === 'update')
      void invokeAction('open-rust-release');
    else if (notice.dialogueKind === 'complete' && notice.home && notice.focusOnClick)
      void invokeAction('focus-completed',{id:notice.home});
  }
  advance();
}

function meal(message) {
  if (!message || !initialized || state.quiet || !visible || dragging || praying || waveId !== null) return;
  if ((!message.key || message.key !== lastMeal) && !notify(message,'meal')) return;
  if (message.key) {
    lastMeal = message.key;
    void invokeAction('meal-shown',{key:message.key});
  }
}

// The original renderer owns canvas composition, eyelids, facial motion, gaze
// and spring animation. Rust owns activation, hit testing and dragging.
window.dragonGirl = Object.freeze({
  bootstrap:async () => layout(),
  onLayout:subscribe('layout'), onCursor:subscribe('cursor'), onPoke:subscribe('poke'),
  onExpression:subscribe('expression'), onSound:subscribe('sound'), onAudioReady:subscribe('audio'),
  onNativeGesture:subscribe('gesture'), onInputState:subscribe('input'), onDragging:subscribe('drag'), onCancelled:subscribe('cancel'),
  interactive:noop, beginGesture:noop, moveGesture:noop, endGesture:noop, cancelGesture:noop, menu:noop,
  ready() {
    initialized = true;
    new MutationObserver(updateMask).observe(document.getElementById('portrait-slot'),{childList:true});
    refreshLayout();
    runtime(state);
    showPendingUpdate();
  },
  assetError() { console.error('龙娘素材初始化失败'); }
});

channel.onmessage = ({data}) => {
  if (!bubble || data.showId !== bubble.showId || data.kind !== bubble.kind) return;
  // A task timer or a settled fee can change revision while the click is in
  // flight. A new notice or a different kind has its own input identity.
  if (data.action === 'advance') return clickBubble();
  if (data.action === 'prayer-typed' && praying && data.typingId === bubble.typingId) {
    if (waveId !== null) return;
    if (settings().motion === false || settings().expressionsEnabled === false) return hide();
    const id = waveId = bubble.typingId;
    void invoke('prayer_wave',{id,cancel:false}).catch(() => waveState({id,started:false}));
    return;
  }
  if (data.revision !== bubble.revision) return;
  if (data.action === 'close') hide();
};

const handlers = {
  'pet-state':receive,
  'prayer-wave-state':waveState,
  'pet-work-area':area => {
    workArea = area;
    if (bubble) positionBubble();
    else showPendingUpdate();
  },
  'pet-click':handleClick,
  'pet-cursor':point => {
    if (typeof point?.facingLeft === 'boolean' && facingLeft !== point.facingLeft) {
      facingLeft = point.facingLeft;
      refreshLayout();
    }
    publish('cursor',point);
  },
  'task-runtime':runtime,
  'pet-visible':active => {
    visible = active;
    if (!visible) {
      hide();
      publish('cancel');
    }
    refreshLayout();
    showPendingUpdate();
  },
  'pet-gesture':value => publish('gesture',value),
  'pet-dragging':active => {
    dragging = active;
    if (active) hide();
    else showPendingUpdate();
    publish('drag',active);
  },
  'notice-relay':updateCost,
  'wait-sound':event => {
    if ((event === 'question' || event === 'approval') && settings().soundEnabled && settings()[event+'Sound'])
      publish('sound',event);
  },
  notice:notify, meal,
  reset:value => { if(value?.text) notify(value); },
  expression:value => {
    const name = value?.name ?? value;
    if (name === 'prayer' && value?.source !== 'preview') show(prayerText(),'prayer');
    else if (name === 'speak') show(say('chat'),'speech');
    else publish('expression',value);
  }
};
await Promise.all(Object.entries(handlers).map(([name,cb]) => listen(name,({payload}) => cb(payload))));
const received = state;
invoke('backend',{method:'pet-state',params:{}}).then(snapshot => {
  if (state === received) receive(snapshot);
}).catch(error => console.warn('使用初始立绘等待后端',error));
await import('./src/renderer/character.js');
