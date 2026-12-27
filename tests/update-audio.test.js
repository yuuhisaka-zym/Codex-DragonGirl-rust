import assert from 'node:assert/strict';
import test from 'node:test';
import { SoundEngine } from '../web/src/renderer/audio.js';
import { AUDIO_FILES, audioUrl, eventAudioId } from '../web/src/shared/audio-library.js';

// 不连接声卡。单独推进解码、设备恢复和时钟，确保请求的先后顺序可重复。
function player({ suspended = false } = {}) {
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
      gain: { setValueAtTime() {}, setTargetAtTime() {}, cancelScheduledValues() {} },
    }),
  };
  const sound = new SoundEngine({
    createContext: () => ctx, now: () => now,
    fetchFile: async url => ({ ok: true, arrayBuffer: async () => url }),
  });
  for (const { id } of AUDIO_FILES) sound.buffers.set(id, buffer);
  sound.buffers.set('update-chime', buffer);
  const configure = prefs => sound.configure({ soundEnabled: true, ...prefs });
  configure();
  return {
    sound, configure,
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
