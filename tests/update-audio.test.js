import assert from 'node:assert/strict';
import test from 'node:test';
import { SoundEngine } from '../web/src/renderer/audio.js';
import { SoundEngine as DashboardEngine } from '../web/dashboard/renderer/audio.js';
import { AUDIO_FILES, audioUrl, eventAudioId } from '../web/src/shared/audio-library.js';

// 不连接声卡。单独推进解码、设备恢复和时钟，确保请求的先后顺序可重复。
function player({ suspended = false, cold = false, Engine = SoundEngine } = {}) {
  let now = 0;
  const resume = Promise.withResolvers();
  const decodes = new Map();
  const buffer = { duration: 1 };
  const ctx = {
    state: suspended ? 'suspended' : 'running', currentTime: 0,
    async resume() { await resume.promise; this.state = 'running'; },
    decodeAudioData: url => decodes.get(url) ?? buffer,
    createBufferSource: () => ({
      connect() {}, disconnect() {}, start() {}, stop() { this.stopped = true; },
    }),
    createGain: () => ({
      connect() {}, disconnect() {},
      gain: { setValueAtTime(value) { this.initial = value; }, setTargetAtTime() {}, cancelScheduledValues() {} },
    }),
  };
  const sound = new Engine({
    createContext: () => ctx, now: () => now,
    fetchFile: async url => ({ ok: true, arrayBuffer: async () => url }),
  });
  const configure = prefs => sound.configure({ soundEnabled: true, ...prefs });
  if (!cold) {
    for (const { id } of AUDIO_FILES) sound.buffers.set(id, buffer);
    configure();
  }
  return {
    sound, configure,
    advance(ms) { now += ms; },
    resume(ms = 0) { now += ms; resume.resolve(); },
    defer(event) {
      const id = eventAudioId(event, sound.settings);
      const gate = Promise.withResolvers();
      sound.buffers.delete(id);
      decodes.set(audioUrl(id), gate.promise);
      return () => gate.resolve(buffer);
    },
  };
}

test('首次预热尚未结束，等待读盘的提示音和管理页试听均能正常起播', async () => {
  for (const Engine of [SoundEngine, DashboardEngine]) {
    const { sound, defer, configure, advance } = player({ cold: true, Engine });
    const finish = defer('complete');
    const warming = configure();
    const notice = sound.play('complete');
    const preview = sound.play('complete', true);
    advance(450);
    assert.equal(sound.played, 0);
    finish();
    assert.equal(await warming, true);
    assert.equal((await notice).channel, 'notice');
    assert.equal((await preview).channel, 'preview');
    assert.equal(sound.played, 2);
  }
});

test('任务及等待提醒首次解码超过 250ms，仍按起播时的总音量和事件音量各播放一次', async () => {
  for (const event of ['complete', 'error', 'question', 'approval', 'quota']) {
    const { sound, defer, configure, advance } = player();
    const finish = defer(event);
    const pending = sound.play(event);
    advance(450);
    await configure({ volume: 0.5, eventVolumes: { [event]: 0.4 } });
    assert.equal(await sound.play('update'), false);
    finish();
    const voice = await pending;
    assert.equal(voice.event, event);
    assert.equal(voice.gain.gain.initial, 0.2);
    assert.equal(sound.played, 1);
  }
});

test('慢解码期间撤销、静音或更换请求，恢复设置后也不补播旧提醒', async () => {
  for (const [event, prefs] of [
    ['complete', { soundEnabled: false }], ['quota', { volume: 0 }], ['error', { eventVolumes: { error: 0 } }],
    ['question', { questionSound: false }], ['approval', { approvalSound: false }],
    ['question', { eventSounds: { question: 'ya2' } }],
  ]) {
    const { sound, defer, configure, advance } = player();
    const enabled = { questionSound: true, approvalSound: true };
    await configure(enabled);
    const finish = defer(event);
    const pending = sound.play(event);
    advance(450);
    // 切换素材会触发预热，不等待本次模拟的解码完成。
    const off = configure({ ...enabled, ...prefs });
    const on = configure(enabled);
    finish();
    assert.equal(await pending, false);
    await Promise.all([off, on]);
    assert.equal(sound.played, 0);
  }
  const { sound, defer, advance } = player();
  const finish = defer('error');
  const stale = sound.play('error');
  advance(450);
  const live = await sound.play('complete');
  finish();
  assert.equal(await stale, false);
  assert.ok(sound.active.has(live));
  assert.equal(sound.played, 1);
});

test('慢解码后仍丢弃过期的按压、松开和自动更新音', async () => {
  for (const event of ['press', 'release', 'update']) {
    const { sound, defer, advance } = player();
    if (event === 'release') await sound.play('press');
    const finish = defer(event);
    const pending = sound.play(event);
    advance(450);
    finish();
    assert.equal(await pending, false);
    assert.equal(sound.played, event === 'release' ? 1 : 0);
  }
});

test('任务、提问和审批提示正在播放时，风铃直接跳过，不排队也不停音', async () => {
  const { sound } = player();
  for (const event of ['complete', 'question', 'approval']) {
    const voice = await sound.play(event);
    assert.equal(await sound.play('update'), false);
    assert.ok(sound.active.has(voice));
    assert.ok(!voice.node.stopped);
    voice.node.onended();
  }
  assert.equal(sound.played, 3);
  assert.ok(await sound.play('update'));
});

test('任务解码期间拒绝风铃，旧请求晚到不会清除新请求', async () => {
  const { sound, defer } = player();
  const finishUpdate = defer('update'), finishQuestion = defer('question');
  const update = sound.play('update');
  const question = sound.play('question');
  finishUpdate();
  assert.equal(await update, false);
  assert.equal(await sound.play('update'), false);
  finishQuestion();
  assert.equal((await question).event, 'question');
  assert.equal(sound.played, 1);
});

test('设备恢复中优先保留等待音，后到的等待音也可抢占风铃', async () => {
  for (const first of ['approval', 'update']) {
    const { sound, resume } = player({ suspended: true });
    const a = sound.play(first);
    const b = sound.play(first === 'update' ? 'approval' : 'update');
    resume();
    const [update, approval] = await Promise.all(first === 'update' ? [a, b] : [b, a]);
    assert.equal(update, false);
    assert.equal(approval.event, 'approval');
    assert.equal(sound.played, 1);
  }
});

test('正在播放的风铃可被任务抢占，试听和点击仍使用自己的通道', async () => {
  const { sound } = player();
  const preview = await sound.play('update', true);
  await sound.play('press');
  const update = await sound.play('update');
  const task = await sound.play('complete');
  assert.ok(update.node.stopped);
  assert.ok(sound.active.has(preview));
  assert.ok(sound.active.has(task));
  assert.deepEqual([...sound.active].map(v => v.channel), ['preview', 'interaction', 'notice']);
});

test('解码或恢复时关掉提示再打开，过期风铃不能补响', async () => {
  for (const prefs of [
    { soundEnabled: false }, { speechEnabled: false }, { volume: 0 }, { eventVolumes: { update: 0 } },
    { updateSound: false }, { startupUpdateReminder: false }, { updateNotifications: false },
  ]) {
    for (const suspended of [false, true]) {
      const { sound, configure, resume, defer } = player({ suspended });
      const finish = suspended ? resume : defer('update');
      const update = sound.play('update');
      await configure(prefs);
      assert.equal(await sound.play('update'), false);
      await configure();
      finish();
      assert.equal(await update, false);
      assert.equal(sound.played, 0);
      assert.ok(await sound.play('update'));
    }
  }
});

test('只关闭更新音时中止自动风铃，保留试听和任务音', async () => {
  const { sound, configure } = player();
  const preview = await sound.play('update', true);
  const automatic = await sound.play('update');
  await configure({ updateSound: false });
  assert.ok(automatic.node.stopped);
  assert.ok(sound.active.has(preview));
  const task = await sound.play('question');
  await configure({ updateNotifications: false });
  assert.ok(sound.active.has(task));
  assert.ok(await sound.play('update', true));
  assert.ok(sound.active.has(task));
});

test('缓存命中但设备恢复超过 250ms 时，只丢弃过期的自动风铃', async () => {
  for (const [event, preview] of [['update', false], ['update', true], ['approval', false]]) {
    const { sound, resume } = player({ suspended: true });
    const playing = sound.play(event, preview);
    resume(251);
    assert.equal(Boolean(await playing), preview || event !== 'update');
  }
});
