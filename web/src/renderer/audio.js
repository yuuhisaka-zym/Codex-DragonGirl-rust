import { t } from '../shared/i18n.js';
import {
  AUDIO_FILES, AUDIO_GROUPS, audioUrl, eventAudioId, isCustomAudioId, RELEASE_LEAD_SECONDS,
} from '../shared/audio-library.js';

// 内置清单固定，布局更新时复用编号数组。
const originalIds = AUDIO_FILES.map((file) => file.id);
const DEVICE_TIMEOUT = 2000;
const SHORT_SOUND_WINDOW_MS = 250;
export const AUDIO_LOAD_TIMEOUT = 12000;
const IDLE_MS = 15000;
const CLOCK_CHECK_MS = 1000;
const CLOCK_STALL_MS = 6000;
const ENDED_GRACE_SECONDS = 2;

// 读盘、解码和设备操作都可超时或随上下文一起取消，底层晚到的结果由调用方丢弃。
export function audioDeadline(lifetime, milliseconds, operation) {
  if (lifetime.aborted) return Promise.reject(lifetime.reason);
  const deadline = new AbortController();
  const signal = AbortSignal.any([lifetime, deadline.signal]);
  let onAbort;
  const interrupted = new Promise((_, reject) => {
    onAbort = () => reject(signal.reason);
    signal.addEventListener('abort', onAbort, { once: true });
  });
  const timer = setTimeout(() => deadline.abort(new DOMException('音频操作超时', 'TimeoutError')), milliseconds);
  let pending;
  try { pending = operation(signal); } catch (error) { pending = Promise.reject(error); }
  return Promise.race([pending, interrupted]).finally(() => {
    clearTimeout(timer);
    signal.removeEventListener('abort', onAbort);
  });
}

// 原声和试听共用播放与设备恢复路径，保留录音的速度与音量包络。
export class SoundEngine {
  // 音频设备和时钟可替换，便于验证排期、取消和系统设备恢复。
  constructor({
    createContext = () => new AudioContext({ latencyHint: 'interactive' }),
    fetchFile = (url, options) => fetch(url, options),
    now = () => performance.now(),
  } = {}) {
    this.createContext = createContext;
    this.fetchFile = fetchFile;
    this.now = now;
    this.settings = {};
    this.buffers = new Map();
    this.pending = new Map();
    this.warmIds = originalIds;
    this.active = new Set();
    this.generation = 0;
    this.noticeRequest = null;
    this.played = 0;
    this.interaction = null;
    this.lastError = null;
  }

  // 更换事件分配时撤销旧排期，只常驻缓存仍被事件引用的自定义片段。
  configure(settings) {
    const signature = JSON.stringify([settings.soundTheme, settings.eventSounds]);
    if (this.signature !== signature) {
      if (this.signature !== undefined) this.stop();
      this.signature = signature;
      this.warming = null;
      this.warmRetryAt = 0;
      // 按下和松开需要即时反馈；长提醒按需解码。
      this.clickClips = new Set(['press', 'release'].map((event) => eventAudioId(event, settings)).filter(isCustomAudioId));
      this.warmIds = [...originalIds, ...this.clickClips];
      for (const id of this.buffers.keys())
        if (isCustomAudioId(id) && !this.clickClips.has(id)) this.buffers.delete(id);
    }
    this.settings = settings;
    if (!settings.soundEnabled || settings.volume === 0) {
      this.stop();
      if (this.clickClips.size) this.warming = null;
      for (const id of this.buffers.keys()) if (isCustomAudioId(id)) this.buffers.delete(id);
      return Promise.resolve(false);
    }
    // 解码未完成时关闭单项提醒，即使随后重新开启也不能补播旧请求。
    const pending = this.noticeRequest?.event;
    if (pending && (this.volume(pending) === 0 ||
        (pending === 'question' && settings.questionSound === false) ||
        (pending === 'approval' && settings.approvalSound === false))) this.noticeRequest = null;
    // 只取消自动风铃，避免关掉更新音时打断任务提醒或用户主动试听。
    if (!this.canPlayUpdate()) {
      if (this.noticeRequest?.event === 'update') this.noticeRequest = null;
      for (const voice of this.active)
        if (voice.channel === 'notice' && voice.event === 'update') this.stopChannel('notice', voice.id);
    }
    for (const voice of this.active) {
      const now = voice.device.ctx.currentTime;
      const volume = this.volume(voice.event) * voice.scale;
      voice.gain.gain.setTargetAtTime(volume, now, 0.008);
    }
    return this.warm();
  }

  // 缓存和在途解码各自去重。每次解码只属于获取数据时的设备，失效后不得写回缓存。
  load(id, device) {
    if (this.buffers.has(id)) return Promise.resolve(this.buffers.get(id));
    if (this.pending.has(id)) return this.pending.get(id);
    const url = audioUrl(id);
    if (!url) return Promise.reject(new Error(t('audio.audio-file-is-outside-the-sound-library')));
    try { device ??= this.audioDevice(); } catch (error) { return Promise.reject(error); }
    const loading = this.decode(url, device).then((buffer) => {
      if (this.device !== device) throw device.lifetime.signal.reason;
      if (isCustomAudioId(id)) {
        if (!this.settings.soundEnabled || this.settings.volume === 0) return buffer;
        if (!this.clickClips?.has(id)) {
          if (!Object.values(this.settings.eventSounds || {}).includes(id)) return buffer;
          // 提醒只复用最近一次解码的自定义声音，播放节点自行持有其缓冲。
          for (const cached of this.buffers.keys())
            if (isCustomAudioId(cached) && !this.clickClips?.has(cached)) this.buffers.delete(cached);
        }
      }
      this.buffers.set(id, buffer);
      return buffer;
    }).finally(() => {
      if (this.pending.get(id) === loading) this.pending.delete(id);
    });
    this.pending.set(id, loading);
    return loading;
  }

  // 先取完整文件再解码，超时后即使网络或解码线程继续运行，也无法安排声音。
  async decode(url, device) {
    let decoding = false;
    try {
      return await audioDeadline(device.lifetime.signal, AUDIO_LOAD_TIMEOUT, async (signal) => {
        const response = await this.fetchFile(url, { signal });
        if (!response.ok) throw new Error(t('audio.local-audio-file-is-missing'));
        const bytes = await response.arrayBuffer();
        signal.throwIfAborted();
        decoding = true;
        const buffer = await device.ctx.decodeAudioData(bytes);
        if (!Number.isFinite(buffer.duration) || buffer.duration <= 0)
          throw new Error(t('audio.invalid-audio-clip-duration'));
        return buffer;
      });
    } catch (error) {
      // 空闲解码器卡住时由下次操作重建。仍有活跃声音时保留它们的设备。
      if (decoding && error.name === 'TimeoutError' && !this.active.size) this.retireDevice(device, true);
      throw error;
    }
  }

  // 内置音效和点击片段提前解码，预热失败后给布局更新留出重试间隔。
  warm() {
    if (this.warming) return this.warming;
    if (this.now() < this.warmRetryAt) return Promise.resolve(false);
    const missing = this.warmIds.filter((id) => !this.buffers.has(id));
    if (!missing.length) return this.warming = Promise.resolve(true);
    const warming = Promise.allSettled(missing.map((id) => this.load(id))).then((results) => {
      const ready = results.every((result) => result.status === 'fulfilled');
      if (!ready && this.warming === warming) {
        this.warming = null;
        this.warmRetryAt = this.now() + CLOCK_STALL_MS;
        this.lastError = t('audio.some-sounds-are-unavailable-check-the-local');
      }
      return ready && this.warming === warming;
    });
    this.warming = warming;
    return warming;
  }

  // 手动修复直接废弃旧设备、预热任务和缓存，按原有事件分配重新读盘。
  recheckLibrary() {
    this.generation++;
    this.noticeRequest = null;
    this.interaction = null;
    this.retireDevice(this.device);
    this.buffers.clear();
    this.warming = null;
    this.warmRetryAt = 0;
    this.lastError = null;
    return this.warm();
  }

  // 一个播放世代只持有一个设备；反复点击也会检查同一设备累计的停滞时间。
  audioDevice() {
    const current = this.device;
    if (current && (['closed', 'interrupted'].includes(current.ctx.state)
      || (current.ctx.state === 'running' && !current.suspending && !current.resuming && this.clockStalled(current))))
      this.retireDevice(current, true);
    if (this.device) return this.device;
    const device = this.device = {
      ctx: this.createContext(), lifetime: new AbortController(), voices: new Set(), waiting: 0,
    };
    this.resetClock(device);
    this.armIdle(device);
    return device;
  }

  // 新创建设备或正常恢复后，从实际音频时钟重新开始累计进度。
  resetClock(device) {
    device.lastAudioTime = device.ctx.currentTime;
    device.lastProgressAt = this.now();
  }

  // 跨越不同试听和点击保留时钟进度，避免每次取消节点时重新计算故障期限。
  clockStalled(device) {
    if (device.ctx.startRendering) return false;
    const now = this.now();
    if (device.ctx.currentTime > device.lastAudioTime || now < device.lastProgressAt) this.resetClock(device);
    return now - device.lastProgressAt >= CLOCK_STALL_MS;
  }

  // 立刻隔离卡住的上下文。关闭承诺可能也受驱动影响，后续操作无需等待它。
  retireDevice(device, failed = false) {
    if (!device || this.device !== device) return;
    this.device = null;
    this.pending.clear();
    this.warming = null;
    clearTimeout(device.idle);
    clearTimeout(device.watch);
    device.lifetime.abort();
    const error = failed ? t('audio.playback-device-unavailable') : null;
    if (error) {
      this.lastError = error;
      this.warmRetryAt = this.now() + CLOCK_STALL_MS;
    }
    for (const voice of device.voices) {
      try { voice.node.stop(); } catch { /* 节点可能已经播放完毕。 */ }
      this.finishVoice(voice, error);
    }
    try {
      if (device.ctx.state !== 'closed') void device.ctx.close?.()?.catch(() => {});
    } catch { /* 设备已从播放器移除。 */ }
  }

  // 只有设备已空闲且没有等待读盘、排期或恢复的播放请求时，才允许挂起。
  armIdle(device) {
    if (this.device !== device) return;
    clearTimeout(device.idle);
    if (device.ctx.startRendering || device.waiting || this.active.size || device.suspending || device.resuming) return;
    device.idle = setTimeout(() => {
      if (this.device !== device || device.waiting || this.active.size || device.resuming || device.ctx.state !== 'running') return;
      device.suspending = audioDeadline(device.lifetime.signal, DEVICE_TIMEOUT, async () => {
        await device.ctx.suspend();
        if (device.ctx.state !== 'suspended') throw new Error('音频设备未挂起');
      }).catch(() => this.retireDevice(device, true)).finally(() => { device.suspending = null; });
    }, IDLE_MS);
    device.idle.unref?.();
  }

  // 同一设备只恢复一次。若它正在挂起，先等待挂起结果，且两项操作各有截止时间。
  resumeDevice(device) {
    if (device.resuming) return device.resuming;
    const { ctx, lifetime } = device;
    device.resuming = (async () => {
      if (device.suspending) await device.suspending;
      lifetime.signal.throwIfAborted();
      if (ctx.state === 'suspended') await audioDeadline(lifetime.signal, DEVICE_TIMEOUT, () => ctx.resume());
      if (ctx.state !== 'running') throw new Error('音频设备未恢复');
      this.resetClock(device);
      return true;
    })().catch(() => {
      this.retireDevice(device, true);
      return false;
    }).finally(() => { device.resuming = null; });
    return device.resuming;
  }

  // 用音频时钟判断持续播放和排期结束，长录音只要时钟正常前进就不会被清除。
  watchPlayback(device) {
    if (device.ctx.startRendering || device.watch) return;
    // 先检查进度再检查超时，主线程节流后醒来时不会误判仍在播放的长片段。
    const check = () => {
      device.watch = null;
      if (this.device !== device || !this.active.size) return;
      const audioTime = device.ctx.currentTime;
      if (['closed', 'interrupted'].includes(device.ctx.state) || this.clockStalled(device)) {
        this.retireDevice(device, true);
        return;
      }
      // 有声卡时钟但丢失 ended 事件时，只回收已播完的节点。
      for (const voice of this.active)
        if (audioTime > voice.endsAt + ENDED_GRACE_SECONDS) this.finishVoice(voice);
      if (this.active.size) schedule();
    };
    // 只有活跃节点才需要检查，空闲上下文不维持定时轮询。
    const schedule = () => {
      device.watch = setTimeout(check, CLOCK_CHECK_MS);
      device.watch.unref?.();
    };
    schedule();
  }

  // 保留用户的总音量和事件音量，录音内的强弱变化不再被渐弱包络覆盖。
  volume(event) {
    return (
      Math.max(0, Math.min(1, this.settings.volume ?? 0.35)) *
      Math.max(0, Math.min(1, this.settings.eventVolumes?.[event] ?? 1))
    );
  }

  canPlayUpdate() {
    const s = this.settings;
    return s.soundEnabled && s.speechEnabled !== false && s.updateSound !== false && s.updateNotifications !== false &&
      s.startupUpdateReminder !== false && this.volume('update') > 0;
  }

  // 缓冲和设备都已就绪时同步起播；任何等待结束后再次验证手势或试听是否还有效。
  preparePlayback(valid, getBuffer, start) {
    let device;
    const failed = () => {
      if (valid() && (!device || this.device === device))
        this.lastError = t('audio.couldn-t-play-sound-check-the-local');
      return false;
    };
    try {
      if (!valid()) return Promise.resolve(false);
      device = this.audioDevice();
      device.waiting++;
      clearTimeout(device.idle);
      // 排期前必须确认恢复成功，且旧上下文或已取消的请求不能在这里补播。
      const schedule = (buffer) => {
        if (!buffer || this.device !== device || !valid()) return false;
        const play = () => {
          if (this.device !== device || !valid()) return false;
          try { return start(buffer, device); } catch {
            this.retireDevice(device, true);
            return false;
          }
        };
        // 离线渲染器可在 startRendering 前排期，真实设备必须已处于运行状态。
        if (device.ctx.startRendering || (device.ctx.state === 'running' && !device.suspending && !device.resuming)) return play();
        return this.resumeDevice(device).then((running) => running && play());
      };
      const buffer = getBuffer(device);
      const playing = typeof buffer?.then === 'function' ? buffer.then(schedule) : schedule(buffer);
      return Promise.resolve(playing).catch(failed).finally(() => {
        device.waiting--;
        this.armIdle(device);
      });
    } catch {
      if (device) { device.waiting--; this.armIdle(device); }
      return Promise.resolve(failed());
    }
  }

  // 仅按压、松开和自动更新音使用短时限，任务提醒按解码超时和请求有效性判断。
  readyBuffer(id, requestedAt, valid, start) {
    if (!id) return Promise.resolve(false);
    return this.preparePlayback(valid, (device) => this.buffers.get(id) ?? this.load(id, device).then((buffer) =>
      requestedAt !== null && !isCustomAudioId(id) && this.now() - requestedAt > SHORT_SOUND_WINDOW_MS ? null : buffer), start);
  }

  // 新的按压锁定本次手势的两个选择，只有原来配套的短音保留提前衔接。
  beginPress() {
    this.cancelInteraction();
    const session = {
      generation: this.generation,
      press: eventAudioId('press', this.settings),
      release: eventAudioId('release', this.settings),
      requestedAt: this.now(),
      released: false,
      releaseScheduled: false,
      ready: false,
    };
    this.interaction = session;
    session.paired = AUDIO_GROUPS.some((group) => group.press === session.press && group.release === session.release);
    const valid = () =>
      this.interaction === session &&
      (session.paired || !session.released) &&
      this.generation === session.generation &&
      !!this.settings.soundEnabled;
    return this.readyBuffer(session.press, session.requestedAt, valid, (buffer, device) => {
      session.ready = true;
      if (this.volume('press') > 0)
        session.voice = this.startBuffer(device, session.press, buffer, 'press', device.ctx.currentTime, 'interaction');
      if (session.released) void this.scheduleRelease(session);
      return true;
    }).then((played) => {
      // 按下素材缺失仍可独立播放松开音；设备恢复失败的手势整轮结束。
      if (!played && this.interaction === session) {
        if (!this.device) this.interaction = null;
        else {
          session.ready = true;
          if (session.released) void this.scheduleRelease(session);
        }
      }
      return played;
    });
  }

  // 原声配对沿音频时间轴衔接；自选组合在实际松开时播放，旧设备的排期不沿用。
  scheduleRelease(session) {
    if ((session.paired && !session.ready) || session.releaseScheduled || this.interaction !== session)
      return Promise.resolve(false);
    session.releaseScheduled = true;
    if (this.volume('release') === 0) return Promise.resolve(false);
    const valid = () => this.interaction === session && this.generation === session.generation && !!this.settings.soundEnabled;
    return this.readyBuffer(session.release, this.now(), valid, (buffer, device) => {
      const now = device.ctx.currentTime;
      const lead = session.paired && session.voice?.device === device ? session.voice.endsAt - RELEASE_LEAD_SECONDS : now;
      return this.startBuffer(device, session.release, buffer, 'release', Math.max(now, lead), 'interaction');
    });
  }

  // 点击交互、提示和试听使用独立通道，拖动不会打断正在播放的任务提示。
  play(event, preview = false, id = eventAudioId(event, this.settings)) {
    if (!this.settings.soundEnabled && !preview) return Promise.resolve(false);
    if (!id) return Promise.resolve(false);
    if (!preview && event === 'press') return this.beginPress();
    if (!preview && event === 'release') {
      if (!this.interaction || this.interaction.released) return Promise.resolve(false);
      this.interaction.released = true;
      return this.scheduleRelease(this.interaction);
    }
    if (this.volume(event) === 0) return Promise.resolve(false);
    const channel = preview ? 'preview' : 'notice';
    const update = !preview && event === 'update';
    // 风铃不排队，也不抢占尚在解码、恢复设备或正在播放的任务音。
    if (update && (!this.canPlayUpdate() || this.noticeRequest ||
        [...this.active].some(voice => voice.channel === 'notice'))) return Promise.resolve(false);
    this.stopChannel(channel);
    const generation = this.generation, requestedAt = update ? this.now() : null;
    const key = channel + 'Request', request = this[key] = { event };
    return this.readyBuffer(id, requestedAt,
      () => generation === this.generation && this[key] === request &&
        (!update || (this.canPlayUpdate() && this.now() - requestedAt <= SHORT_SOUND_WINDOW_MS)),
      (buffer, device) => this.startBuffer(device, id, buffer, event, device.ctx.currentTime, channel))
      .finally(() => {
        // 老请求晚到时不能清除新请求；已起播的声音由 active 跟踪。
        if (this[key] === request) this[key] = null;
      });
  }

  // 裁剪器使用同一个试听设备，只排期所选采样区间。
  previewSelection(buffer, offset, duration) {
    if (this.volume('library') === 0) return Promise.resolve(false);
    this.stopChannel('preview');
    const generation = this.generation, request = this.previewRequest = { event: 'library' };
    return this.preparePlayback(() => generation === this.generation && this.previewRequest === request, () => buffer,
      (clip, device) => this.startBuffer(device, null, clip, 'library', device.ctx.currentTime, 'preview', 1, offset, duration));
  }

  // 原录音按正常速率播放，仅裁剪器的试听使用指定选区，其余事件播放完整长度。
  startBuffer(device, id, buffer, event, startsAt, channel, scale = 1, offset = 0, duration = buffer.duration) {
    const { ctx } = device;
    const node = ctx.createBufferSource(), gain = ctx.createGain();
    const voice = { device, scale, id, node, gain, event, channel, startsAt, endsAt: startsAt + duration };
    device.voices.add(voice);
    node.buffer = buffer;
    gain.gain.setValueAtTime(this.volume(event) * scale, startsAt);
    node.connect(gain);
    gain.connect(ctx.destination);
    this.active.add(voice);
    node.onended = () => this.finishVoice(voice);
    node.start(startsAt, offset, duration);
    this.watchPlayback(device);
    this.lastError = null;
    this.played++;
    return voice;
  }

  // 自然结束、取消和设备回收共用清理。迟到的回调只关联原节点和试听按钮。
  finishVoice(voice, error = null) {
    const { device, node, gain } = voice;
    if (!device.voices.delete(voice)) return;
    clearTimeout(voice.cleanup);
    node.onended = null;
    node.disconnect();
    gain.disconnect();
    this.active.delete(voice);
    if (this.device === device && !this.active.size) {
      clearTimeout(device.watch);
      device.watch = null;
      this.armIdle(device);
    }
    voice.onFinish?.(error);
  }

  // 取消时短淡出避免爆音，尚未到时间的声音也停止；回收不依赖浏览器派送 ended。
  stopChannel(channel, id) {
    const device = this.device;
    if (!device) return;
    for (const voice of this.active) {
      if (voice.channel !== channel || (id !== undefined && voice.id !== id)) continue;
      this.active.delete(voice);
      try {
        const now = device.ctx.currentTime;
        voice.gain.gain.cancelScheduledValues(now);
        voice.gain.gain.setTargetAtTime(0, now, 0.003);
        voice.node.stop(now + 0.008);
      } catch { /* 挂起的设备仍由下方定时清理节点。 */ }
      voice.cleanup = setTimeout(() => this.finishVoice(voice), 32);
      voice.cleanup.unref?.();
    }
    if (!this.active.size) {
      clearTimeout(device.watch);
      device.watch = null;
      this.armIdle(device);
    }
  }

  // 只取消当前手势的排期，任务结束音与试听不受拖动干扰。
  cancelInteraction() {
    this.interaction = null;
    this.stopChannel('interaction');
  }

  // 静音、切换音效或退出时废弃全部异步请求和已排期节点。
  stop() {
    this.generation++;
    this.noticeRequest = null;
    this.interaction = null;
    for (const channel of ['interaction', 'notice', 'preview']) this.stopChannel(channel);
  }
}
