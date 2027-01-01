import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';
import { SoundEngine } from '../web/src/renderer/audio.js';
import { audioUrl, eventAudioId } from '../web/src/shared/audio-library.js';

const area = { x: -1660, y: -849, width: 1920, height: 1080 };
const settings = { pinnedBubble: true, speechEnabled: true, soundEnabled: true };
const update = { updateVersion: '2.0.8', usage: null, settings };

// Run the real pet bridge, replacing only the canvas renderer and native windows.
async function startPet(t, initial) {
  const renderer = new URL('../web/src/renderer/character.js', import.meta.url).href;
  const hooks = registerHooks({
    load(url, context, next) {
      return url === renderer ? { format: 'module', source: 'export {};', shortCircuit: true } : next(url, context);
    },
  });
  t.after(() => hooks.deregister());
  const handlers = new Map();
  const bubbles = [], sounds = [], actions = [], versions = [];
  let channel;
  const globals = {
    location: new URL('http://tauri.localhost/index.html'),
    document: { getElementById: () => null },
    MutationObserver: class { observe() {} },
    BroadcastChannel: class { constructor() { channel = this; } },
    window: { __TAURI__: {
      event: { listen: async (name, handler) => handlers.set(name, handler) },
      core: { invoke: async (name, data) => {
        if (name === 'bubble' && data.model) bubbles.push(data.model);
        if (name === 'backend' && data.method === 'pet-state') return initial;
        if (name === 'backend' && data.method === 'update-shown') versions.push(data.params.version);
        if (name === 'backend') actions.push(data.method);
      } },
    } },
  };
  for (const [key, value] of Object.entries(globals)) {
    const previous = Object.getOwnPropertyDescriptor(globalThis, key);
    t.after(() => previous ? Object.defineProperty(globalThis, key, previous) : delete globalThis[key]);
    globalThis[key] = value;
  }
  await import(`../web/pet.js?${encodeURIComponent(t.name)}`);
  window.dragonGirl.onSound(event => sounds.push(audioUrl(eventAudioId(event, settings))));
  return {
    bubbles, sounds, actions, versions, ready: window.dragonGirl.ready,
    send: (name, payload) => handlers.get(name)({ payload }),
    click: model => channel.onmessage({ data: { ...model, action: 'advance' } }),
  };
}

test('取消保留原有任务提示音和气泡，但与正常完成使用不同的表情提示', async t => {
  const {send, ready, bubbles} = await startPet(t, {settings});
  const cues = [];
  window.dragonGirl.onSound((event, cue) => cues.push([event, cue]));
  ready();
  send('pet-work-area', area);
  send('notice', {event:'complete',dialogueKind:'cancelled',expression:'white-eyes'});
  assert.ok(bubbles[0]?.text);
  send('notice', {event:'complete',dialogueKind:'complete',expression:'happy'});
  assert.deepEqual(cues, [['complete','cancelled'],['complete','complete']]);
});

test('启动更新等待角色和工作区就绪，只提醒一次，点击气泡查看 Rust 版更新', async t => {
  const { send, ready, bubbles, sounds, actions, click } = await startPet(t, update);
  ready();
  assert.deepEqual([bubbles, sounds, actions], [[], [], []]);
  send('pet-work-area', area);
  assert.equal(bubbles[0]?.text, '叮~叮！有新版本哟！');
  assert.deepEqual(actions, ['update-shown']);
  send('pet-state', update);
  click(bubbles[0]);
  send('pet-state', update);
  assert.equal(bubbles.length, 1);
  assert.deepEqual(sounds, ['/assets/chimes/update.wav']);
  assert.deepEqual(actions, ['update-shown', 'open-rust-release']);
});

test('没有更新、免打扰、气泡关闭或挂件隐藏时不弹出启动更新', async t => {
  const { send, ready, bubbles, sounds, actions } = await startPet(t);
  send('pet-work-area', area);
  ready();
  send('pet-state', { ...update, updateVersion: null });
  for (const key of ['startupUpdateReminder','updateNotifications'])
    send('pet-state', { ...update, settings: {...settings,[key]:false} });
  send('pet-state', { ...update, quiet: true });
  send('pet-state', { ...update, settings: { ...settings, speechEnabled: false } });
  send('pet-visible', false);
  send('pet-state', update);
  assert.deepEqual([bubbles, sounds, actions], [[], [], []]);
  send('pet-visible', true);
  assert.equal(bubbles.length, 1);
  assert.deepEqual(sounds, ['/assets/chimes/update.wav']);
  assert.deepEqual(actions, ['update-shown']);
});

test('已有气泡关闭后再显示更新，静音时不打开音频设备', async t => {
  const muted = { ...settings, soundEnabled: false };
  const { send, ready, bubbles, actions, click } = await startPet(t);
  const createContext = t.mock.fn();
  const sound = new SoundEngine({ createContext });
  await sound.configure(muted);
  const play = t.mock.fn(event => sound.play(event));
  window.dragonGirl.onSound(play);
  send('pet-work-area', area);
  ready();
  send('notice', { text: '已有提醒' });
  send('pet-state', { ...update, settings: muted });
  assert.deepEqual(actions, []);
  assert.deepEqual(bubbles.map(b => b.text), ['已有提醒']);
  click(bubbles[0]);
  await Promise.resolve();
  assert.deepEqual(bubbles.map(b => b.text), ['已有提醒', '叮~叮！有新版本哟！']);
  assert.deepEqual(actions, ['update-shown']);
  assert.equal(play.mock.callCount(), 0);
  assert.equal(createContext.mock.callCount(), 0);
});

test('版本去重，免打扰和拖动结束后只补最新一条，关闭更新音不影响气泡', async t => {
  const { send, ready, bubbles, sounds, versions, click } = await startPet(t);
  ready();
  send('pet-work-area', area);
  send('pet-state', update);
  click(bubbles[0]);
  send('pet-state', update);
  send('pet-dragging', true);
  send('pet-state', {...update, updateVersion:'2.0.9', quiet:true});
  const latest = {...update, updateVersion:'2.1.0', settings:{...settings,updateSound:false}};
  send('pet-state', {...latest, quiet:true});
  send('pet-dragging', false);
  assert.deepEqual(versions, ['2.0.8']);
  send('pet-state', latest);
  assert.deepEqual(versions, ['2.0.8','2.1.0']);
  assert.equal(bubbles.length, 2);
  assert.deepEqual(sounds, ['/assets/chimes/update.wav']);
  send('notice', {text:'优先任务'});
  assert.equal(bubbles.at(-1).text, '优先任务');
  click(bubbles.at(-1));
  await Promise.resolve();
  assert.equal(bubbles.length, 3);
});
