import { t } from '../shared/i18n.js';
import { clipFrames, encodeClipChunks } from '../shared/audio-clip.js';
import { DASHBOARD_THEME_CHANGE } from './dashboard-theme.js';
import { AUDIO_LOAD_TIMEOUT, audioDeadline } from './audio.js';

// 通过固定编号取得裁剪器控件。
const $ = (id) => document.getElementById(id);
// 将指针位置与选区边界约束在音频的时间范围内。
const clamp = (value, min, max) => Math.max(min, Math.min(max, value));

// 每三个逻辑像素显示一根两像素宽的柱，按该列覆盖的时间统计各声道的能量和峰值。
function waveformBars(buffer, width, height) {
  const pitch = 3, barWidth = 2, count = Math.ceil(width / pitch);
  const channels = Array.from({ length: buffer.numberOfChannels }, (_, index) => buffer.getChannelData(index));
  const peaks = new Float32Array(count), levels = new Float32Array(count);
  for (let i = 0; i < count; i++) {
    const first = Math.floor(i * pitch / width * buffer.length);
    const end = Math.min(buffer.length, Math.max(first + 1, Math.floor((i + 1) * pitch / width * buffer.length)));
    let peak = 0, sumSquares = 0;
    for (const samples of channels) {
      for (let frame = first; frame < end; frame++) {
        const value = samples[frame];
        peak = Math.max(peak, Math.abs(value));
        sumSquares += value * value;
      }
    }
    peaks[i] = peak;
    levels[i] = Math.min(peak, Math.sqrt(2 * sumSquares / ((end - first) * channels.length)));
  }
  // 持续声音按有效幅度显示，孤立的点击保留实际峰值，避免整段音乐因峰值接近显得齐平。
  let maximum = 0;
  for (let i = 0; i < count; i++) {
    const surrounding = Math.max(peaks[i - 1] || 0, peaks[i + 1] || 0, levels[i]);
    if (peaks[i] > 2 * surrounding) levels[i] = peaks[i];
    maximum = Math.max(maximum, levels[i]);
  }
  // 整段录音共用同一显示比例，柱体围绕中线对称，并为静音保留一个像素的标记。
  const path = new Path2D(), scale = (height - 24) / (maximum || 1);
  for (let i = 0; i < count; i++) {
    const x = i * pitch, barHeight = Math.max(1, levels[i] * scale);
    path.rect(x, (height - barHeight) / 2, Math.min(barWidth, width - x), barHeight);
  }
  return path;
}

// 按固定采样率解码以保持跨设备一致；环绕声按 Web Audio 的扬声器布局混合成立体声。
async function decodeSource(bytes) {
  const decoded = await new OfflineAudioContext(2, 1, 48000).decodeAudioData(bytes);
  if (decoded.numberOfChannels <= 2) return decoded;
  const mixer = new OfflineAudioContext(2, decoded.length, decoded.sampleRate);
  const source = mixer.createBufferSource();
  source.buffer = decoded;
  source.connect(mixer.destination);
  source.start();
  return mixer.startRendering();
}

// 波形、精确时间输入、试听与最终写盘共享同一份选区。
export class AudioEditor {
  // 对话框只绑定一次事件，试听沿用管理窗口的共享播放器。
  constructor({ save, saved, engine, settings }) {
    this.save = save;
    this.saved = saved;
    this.engine = engine;
    this.settings = settings;
    this.dialog = $('audio-editor');
    this.wave = $('audio-wave');
    this.canvas = this.wave.querySelector('canvas');
    this.handles = [...this.wave.querySelectorAll('[data-edge]')];
    this.selection = this.wave.querySelector('.wave-selection');
    this.playhead = this.wave.querySelector('.wave-playhead');
    this.ticks = [...this.dialog.querySelectorAll('.wave-ruler span')];
    this.token = 0;
    for (const id of ['audio-cancel', 'audio-editor-close']) $(id).onclick = () => this.dialog.close();
    this.dialog.addEventListener('cancel', (event) => { if (this.saving) event.preventDefault(); });
    this.dialog.addEventListener('close', () => { if (!this.dialog.open) this.release(); });
    $('audio-preview').onclick = () => void this.preview().catch(() => {
      this.stopPreview();
      this.message(t('audio-editor.audio-device-unavailable'), true);
    });
    $('audio-save').onclick = () => void this.commit();
    $('audio-clip-name').oninput = () => this.validate();
    for (const edge of ['start', 'end']) $('audio-' + edge).oninput = () => this.readTimes();
    this.wave.onpointerdown = (event) => this.beginDrag(event);
    this.wave.onpointermove = (event) => this.dragTo(event);
    this.wave.onpointerup = (event) => this.endDrag(event);
    this.wave.onpointercancel = (event) => this.endDrag(event);
    for (const handle of this.handles) handle.onkeydown = (event) => this.moveHandle(event, handle.dataset.edge);
    new ResizeObserver(() => {
      if (this.drag) this.drag.rect = this.wave.getBoundingClientRect();
      if (this.buffer) this.draw();
    }).observe(this.wave);
    this.readPalette();
    // 主题改变时更新缓存，已打开的波形立即重画。
    document.addEventListener(DASHBOARD_THEME_CHANGE, () => {
      this.readPalette();
      this.draw();
    });
  }

  // 每个主题只解析一次画布颜色，拖动、精确裁剪和缩放都直接复用。
  readPalette() {
    const palette = getComputedStyle(this.wave);
    this.waveInk = palette.getPropertyValue('--wave-ink').trim();
    this.selectionInk = palette.getPropertyValue('--accent').trim();
  }

  // 先显示载入状态，取消后迟到的解码结果不会写进下一次编辑。
  async open(label, read) {
    const token = ++this.token;
    this.reading?.abort();
    const reading = this.reading = new AbortController();
    this.buffer = this.bars = null;
    this.invalidTimes = false;
    this.saving = false;
    $('audio-clip-name').value = label.slice(0, 80);
    $('audio-start').value = $('audio-end').value = '';
    this.wave.dataset.ready = 'false';
    for (const tick of this.ticks) tick.textContent = '';
    this.dialog.showModal();
    this.validate();
    this.message(t('audio-editor.reading-audio'));
    try {
      // 本地读盘和离线裁剪解码也有期限，关闭对话框会取消当前等待。
      const buffer = await audioDeadline(reading.signal, AUDIO_LOAD_TIMEOUT, async (signal) => {
        const bytes = await read(signal);
        signal.throwIfAborted();
        return decodeSource(bytes);
      });
      if (token !== this.token || !this.dialog.open) return;
      if (!buffer.length) throw new Error();
      this.buffer = buffer;
      // 打开文件或再次裁剪时默认选中整段，波形始终覆盖原录音的完整时长。
      this.start = 0;
      this.end = buffer.duration;
      // 刻度和滑块范围随文件而定，拖动选区时只更新实际边界。
      this.ticks.forEach((tick, i) => { tick.textContent = (buffer.duration * i / 2).toFixed(3) + ' s'; });
      for (const handle of this.handles) handle.setAttribute('aria-valuemax', buffer.duration.toFixed(3));
      this.wave.dataset.ready = 'true';
      this.sync();
      $('audio-clip-name').focus();
      $('audio-clip-name').select();
    } catch {
      if (token === this.token) this.message(t('audio-editor.couldn-t-decode-this-file-choose-a'), true);
    } finally {
      if (this.reading === reading) this.reading = null;
    }
  }

  // 编辑器关闭时撤销试听、异步结果和大缓冲，即使用户在解码途中取消也可重新导入。
  release() {
    this.token++;
    this.reading?.abort();
    cancelAnimationFrame(this.dragPaint);
    this.dragPaint = null;
    this.stopPreview();
    this.buffer = this.bars = this.drag = null;
  }

  // 波形右上角同时承载选区时长和操作反馈，错误使用醒目的颜色。
  message(text, error = false) {
    const status = $('audio-selection-length');
    status.textContent = text;
    status.dataset.error = String(error);
  }

  // 只要选区包含有效采样就可试听，填好名称后即可保存整段或片段。
  validate() {
    const duration = this.buffer ? clipFrames(this.buffer, this.start, this.end).duration : 0;
    const invalid = this.invalidTimes || duration <= 0;
    $('audio-preview').disabled = !this.buffer || this.saving || invalid;
    $('audio-save').disabled = $('audio-preview').disabled || !$('audio-clip-name').value.trim();
    for (const id of ['audio-start', 'audio-end', 'audio-clip-name'])
      $(id).disabled = !this.buffer || this.saving;
    for (const id of ['audio-editor-close', 'audio-cancel']) $(id).disabled = this.saving;
    if (!this.buffer) return;
    if (invalid) this.message(t('audio-editor.choose-a-valid-start-and-end-within'), true);
    else this.message(this.saving ? t('audio-editor.saving-clip') : t('audio-editor.selection-sec', { 0: duration.toFixed(3) }));
  }

  // 用实际采样帧保留文件末尾，输入栏以毫秒显示且可用键盘微调。
  sync(writeTimes = true) {
    this.stopPreview();
    this.invalidTimes = false;
    if (writeTimes) {
      $('audio-start').value = this.start.toFixed(3);
      $('audio-end').value = this.end.toFixed(3);
    }
    this.validate();
    this.draw();
  }

  // 输入未完成时保留文本和上一份有效波形，修正后再启用试听与保存。
  readTimes() {
    this.stopPreview();
    const start = $('audio-start').valueAsNumber, end = $('audio-end').valueAsNumber;
    if (!(start >= 0 && start < end && end <= this.buffer.duration + 0.0005)) {
      this.invalidTimes = true;
      this.validate();
      return;
    }
    this.start = start;
    this.end = Math.min(end, this.buffer.duration);
    this.sync(false);
  }

  // 波形按画布的物理像素绘制，选区和刻度使用相同的全曲时间比例。
  draw() {
    const width = this.wave.clientWidth, height = this.wave.clientHeight;
    if (!width || !height || !this.buffer) return;
    const handleWidth = this.handles[0].offsetWidth;
    const dpr = window.devicePixelRatio;
    const pixelWidth = Math.round(width * dpr), pixelHeight = Math.round(height * dpr);
    if (this.canvas.width !== pixelWidth || this.canvas.height !== pixelHeight) {
      this.canvas.width = pixelWidth;
      this.canvas.height = pixelHeight;
    }
    const ctx = this.canvas.getContext('2d');
    const duration = this.buffer.duration;
    if (!this.bars || this.barWidth !== width || this.barHeight !== height) {
      this.bars = waveformBars(this.buffer, width, height);
      this.barWidth = width;
      this.barHeight = height;
    }
    ctx.setTransform(pixelWidth / width, 0, 0, pixelHeight / height, 0, 0);
    ctx.clearRect(0, 0, width, height);
    // 拖动只更新颜色，选区边界经过同一根柱时仍能精确地分出灰色与紫色。
    const ink = ctx.createLinearGradient(0, 0, width, 0);
    ink.addColorStop(this.start / duration, this.waveInk);
    ink.addColorStop(this.start / duration, this.selectionInk);
    ink.addColorStop(this.end / duration, this.selectionInk);
    ink.addColorStop(this.end / duration, this.waveInk);
    ctx.fillStyle = ink;
    ctx.fill(this.bars);
    const position = (time) => 100 * time / duration;
    const left = position(this.start), right = position(this.end);
    this.selection.style.left = left + '%';
    this.selection.style.width = (right - left) + '%';
    // 整首歌中的短选区可能窄于一个把手，此时上下错开，两个边界都可以点到。
    const handleX = (percent) => clamp(width * percent / 100, handleWidth / 2, width - handleWidth / 2);
    this.wave.classList.toggle('stacked-handles', handleX(right) - handleX(left) < handleWidth);
    for (const handle of this.handles) {
      const time = this[handle.dataset.edge], pos = position(time);
      handle.style.left = handleX(pos) + 'px';
      handle.setAttribute('aria-valuenow', time.toFixed(3));
      handle.setAttribute('aria-valuetext', time.toFixed(3) + t('audio-editor.sec'));
    }
  }

  // 波形左右边缘分别对应原音频起点和终点。
  timeAt(event, rect) {
    return clamp((event.clientX - rect.left) / rect.width, 0, 1) * this.buffer.duration;
  }

  // 拖动空白或波形重选区间，拖动两端的把手只移动对应边界。
  beginDrag(event) {
    if (event.button !== 0 || !this.buffer || this.saving || this.drag) return;
    this.stopPreview();
    const rect = this.wave.getBoundingClientRect(), edge = event.target.dataset.edge, anchor = this.timeAt(event, rect);
    this.drag = { id: event.pointerId, rect, edge, anchor, downX: event.clientX, moved: false, offset: edge ? this[edge] - anchor : 0 };
    this.wave.setPointerCapture(event.pointerId);
  }

  // 捕获本次指针，离开波形仍可向两端拖到原录音边界。
  dragTo(event) {
    if (!this.drag || this.drag.id !== event.pointerId) return;
    const time = this.timeAt(event, this.drag.rect);
    this.drag.moved = true;
    if (this.drag.edge) {
      // 从按住的位置连续移动边界，拖到波形两端时精确对齐文件的首尾。
      const atBoundary = time === 0 || time === this.buffer.duration;
      this.setEdge(this.drag.edge, atBoundary ? time : time + this.drag.offset);
    } else {
      this.start = Math.min(time, this.drag.anchor);
      this.end = Math.max(time, this.drag.anchor);
    }
    // 保留每个指针事件的准确边界，同一显示帧只进行一次画布与表单绘制。
    this.dragPaint ??= requestAnimationFrame(() => { this.dragPaint = null; this.sync(); });
  }

  // 指针释放后结束手势，保留最后一次明确选取的区间。
  endDrag(event) {
    if (this.drag?.id !== event.pointerId) return;
    if (event.type === 'pointerup' && (this.drag.moved || event.clientX !== this.drag.downX)) this.dragTo(event);
    if (this.dragPaint != null) {
      cancelAnimationFrame(this.dragPaint);
      this.dragPaint = null;
      this.sync();
    }
    this.drag = null;
  }

  // 单个把手不可越过另一端，最小可选区间为一个采样帧。
  setEdge(edge, time) {
    const step = 1 / this.buffer.sampleRate;
    if (edge === 'start') this.start = clamp(time, 0, Math.max(0, this.end - step));
    else this.end = clamp(time, Math.min(this.buffer.duration, this.start + step), this.buffer.duration);
  }

  // 方向键以毫秒移动，按住 Shift 可一次移动十分之一秒。
  moveHandle(event, edge) {
    if (!this.buffer || this.saving || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const delta = (event.shiftKey ? 0.1 : 0.001) * (event.key === 'ArrowLeft' ? -1 : 1);
    const time = event.key === 'Home' ? 0 : event.key === 'End' ? this.buffer.duration : this[edge] + delta;
    this.setEdge(edge, time);
    this.sync();
  }

  // 试听只播放将要保存的采样范围，使用总音量并实时标出播放位置。
  async preview() {
    if (this.previewSession) { this.stopPreview(); return; }
    const settings = this.settings();
    if (!settings.volume) {
      this.message(t('sound-library.master-volume-is-muted'), true);
      return;
    }
    const { first, duration } = clipFrames(this.buffer, this.start, this.end);
    const offset = first / this.buffer.sampleRate;
    const session = this.previewSession = {};
    $('audio-preview').textContent = t('audio-editor.stop-preview');
    void this.engine.configure(settings);
    const voice = await this.engine.previewSelection(this.buffer, offset, duration);
    if (this.previewSession !== session) return;
    if (!voice) {
      this.stopPreview();
      this.message(this.engine.lastError || t('audio-editor.audio-device-unavailable'), true);
      return;
    }
    voice.onFinish = (error) => {
      if (this.previewSession !== session) return;
      this.stopPreview();
      if (error) this.message(error, true);
    };
    // 用音频时钟把当前采样位置映射到整段录音的波形上。
    const tick = () => {
      const fraction = (offset + voice.device.ctx.currentTime - voice.startsAt) / this.buffer.duration;
      this.playhead.hidden = fraction < 0 || fraction > 1;
      this.playhead.style.left = 100 * fraction + '%';
      this.animation = requestAnimationFrame(tick);
    };
    tick();
  }

  // 取消、重新选择和保存均立即停止旧试听。
  stopPreview() {
    if (!this.previewSession) return;
    cancelAnimationFrame(this.animation);
    this.previewSession = null;
    this.engine.stop();
    this.playhead.hidden = true;
    $('audio-preview').textContent = t('ui.preview-selection');
  }

  // 保存失败保留波形和选区供重试，成功后只刷新音效库。
  async commit() {
    if ($('audio-save').disabled || this.saving) return;
    this.stopPreview();
    this.saving = true;
    this.validate();
    try {
      const chunks = encodeClipChunks(this.buffer, this.start, this.end);
      const clip = await this.save($('audio-clip-name').value.trim(), () => chunks.next().value ?? null);
      this.dialog.close();
      this.saved(clip);
    } catch (error) {
      this.saving = false;
      this.validate();
      this.message(error.message || t('audio-editor.couldn-t-save-the-clip-try-again'), true);
    }
  }
}
