import { t } from '../shared/i18n.js';
import { AUDIO_FILES, audioUrl, isCustomAudioId } from '../shared/audio-library.js';
import { AudioEditor } from './audio-editor.js';

// 音效库使用固定的本地界面控件。
const $ = (id) => document.getElementById(id);

// 操作按钮保留完整的无障碍名称，列表中重复的「试听」也能区分。
function clipButton(label, clip, callback) {
  const button = document.createElement('button');
  button.type = 'button';
  button.textContent = label;
  button.setAttribute('aria-label', label + ' ' + clip.label);
  if (label === t('dashboard.preview')) button.setAttribute('aria-pressed', 'false');
  button.onclick = () => void callback(button).catch(() => {});
  return button;
}

// 音效库独立保存片段，事件表单只订阅可选音效的变化。
export class SoundLibraryView {
  // 文件输入放在偏好表单外，打开、试听和取消裁剪都不会弄脏设置草稿。
  constructor({ call, importClip, toast, engine, settings, change }) {
    this.call = call;
    this.toast = toast;
    this.engine = engine;
    this.settings = settings;
    this.change = change;
    this.files = AUDIO_FILES;
    this.revision = 0;
    const catalog = $('sound-catalog');
    catalog.ontoggle = () => this.renderCatalog();
    this.editor = new AudioEditor({
      engine, settings,
      save: importClip,
      saved: (clip) => {
        catalog.open = true;
        void this.refresh().catch(() => {});
        $('sound-library-list').scrollTop = 0;
        this.toast(t('sound-library.saved-to-the-sound-library', { 0: clip.label }));
      },
    });
    $('import-audio').onclick = () => $('audio-source-file').click();
    $('audio-source-file').onchange = () => {
      const input = $('audio-source-file'), file = input.files[0];
      input.value = '';
      if (!file) return;
      if (!file.size || file.size > 64 * 1024 * 1024) {
        this.toast(t('sound-library.choose-a-non-empty-audio-file-no'));
        return;
      }
      this.stopPreview();
      void this.editor.open(file.name.replace(/\.[^.]+$/, '') || t('sound-library.audio-clip'), () => file.arrayBuffer());
    };
    $('audio-rename-cancel').onclick = () => $('audio-rename').close();
    $('audio-new-name').oninput = () => $('audio-new-name').setCustomValidity('');
    $('audio-rename').querySelector('form').onsubmit = (event) => {
      event.preventDefault();
      void this.saveName().catch(() => {});
    };
  }

  // 以磁盘为准刷新一次。首次载入和导入并发时，较慢的旧读数不会覆盖新记录。
  async refresh() {
    const revision = ++this.revision;
    try {
      const clips = await this.call('list-audio-clips');
      if (this.revision === revision) this.files = [...clips, ...AUDIO_FILES];
    } finally {
      if (this.revision === revision) {
        $('sound-library-count').textContent = t('sound-library.built-in-imported', { 0: AUDIO_FILES.length, 1: this.files.length - AUDIO_FILES.length });
        this.renderCatalog();
        this.change();
      }
    }
  }

  // 展开时才生成音效行，收起时释放按钮与关联的回调。
  renderCatalog() {
    const list = $('sound-library-list');
    const files = $('sound-catalog').open ? this.files : null;
    if (this.displayedFiles === files) return;
    if (this.previewSession && list.contains(this.previewSession.button)) this.stopPreview();
    this.displayedFiles = files;
    list.replaceChildren(...(files || []).map((clip) => this.row(clip)));
  }

  // 内置原声只提供试听，只有用户导入的片段才显示裁剪、重命名和移除。
  row(clip) {
    const row = document.createElement('li'), info = document.createElement('div');
    const name = document.createElement('strong'), detail = document.createElement('small');
    const custom = isCustomAudioId(clip.id);
    name.textContent = name.title = clip.label;
    detail.textContent = custom ? (clip.available === false ? t('sound-library.audio-file-missing') :
      t('sound-library.imported') + (clip.duration ? t('sound-library.sec', { 0: clip.duration.toFixed(3) }) : '')) : t('ui.built-in-sounds');
    info.append(name, detail);
    const actions = document.createElement('div');
    actions.className = 'sound-library-actions';
    const preview = clipButton(t('dashboard.preview'), clip, (button) => this.preview(button, 'library', clip.id));
    preview.disabled = clip.available === false;
    actions.append(preview);
    if (custom) {
      const trim = clipButton(t('sound-library.trim'), clip, async () => {
        this.stopPreview();
        await this.editor.open(clip.label + t('sound-library.clip'), async (signal) => {
          const result = await fetch(audioUrl(clip.id), { signal });
          if (!result.ok) throw new Error(t('sound-library.couldn-t-read-the-audio-file'));
          return result.arrayBuffer();
        });
      });
      // 录音文件缺失时仍能整理或移除这条记录。
      trim.disabled = clip.available === false;
      actions.append(trim, clipButton(t('sound-library.rename'), clip, async () => {
        this.renaming = clip.id;
        $('audio-new-name').setCustomValidity('');
        $('audio-new-name').value = clip.label;
        $('audio-rename').showModal();
        $('audio-new-name').select();
      }), clipButton(t('dashboard.remove'), clip, async () => {
        if (Object.values(this.settings().eventSounds).includes(clip.id)) {
          this.toast(t('sound-library.this-sound-is-assigned-to-an-event'));
          return;
        }
        if (await this.call('remove-audio-clip', clip.id)) {
          this.stopPreview();
          await this.refresh();
          this.toast(t('sound-library.clip-moved-to-the-system-trash'));
        }
      }));
    }
    row.dataset.clipId = clip.id;
    row.append(info, actions);
    return row;
  }

  // 事件表和音效库共用试听通道，解码尚未完成时也能取消，迟到的结束事件不会重置新按钮。
  async preview(button, event, id) {
    const togglingOff = this.previewSession?.button === button;
    this.stopPreview();
    if (togglingOff) return;
    const settings = this.settings();
    if (!settings.volume) { this.toast(t('sound-library.master-volume-is-muted')); return; }
    const session = { button };
    this.previewSession = session;
    button.textContent = t('sound-library.stop');
    button.setAttribute('aria-pressed', 'true');
    let voice;
    try {
      void this.engine.configure(settings);
      voice = await this.engine.play(event, true, id);
    } catch {
      if (this.previewSession === session) {
        this.stopPreview();
        this.toast(t('sound-library.couldn-t-preview-the-sound-check-the'));
      }
      return;
    }
    if (this.previewSession !== session) return;
    if (!voice) {
      this.stopPreview();
      if (this.engine.lastError) this.toast(this.engine.lastError);
      return;
    }
    // 设备被回收时也重置试听按钮；旧节点的回调不能关闭新一轮试听。
    voice.onFinish = (error) => {
      if (this.previewSession !== session) return;
      this.stopPreview();
      if (error) this.toast(error);
    };
  }

  // 离开声音页或替换试听控件前收回播放，避免长录音失去停止入口。
  stopPreview() {
    if (!this.previewSession) return;
    const { button } = this.previewSession;
    this.previewSession = null;
    button.textContent = t('dashboard.preview');
    button.setAttribute('aria-pressed', 'false');
    this.engine.stop();
  }

  // 重命名完成后更新选项文本，引用此片段的事件继续持有原编号。
  async saveName() {
    const dialog = $('audio-rename'), label = $('audio-new-name').value.trim();
    const id = this.renaming, submit = dialog.querySelector('[type=submit]');
    if (!label) {
      $('audio-new-name').setCustomValidity(t('sound-library.enter-a-sound-name'));
      $('audio-new-name').reportValidity();
      return;
    }
    if (submit.disabled) return;
    submit.disabled = true;
    try {
      await this.call('rename-audio-clip', { id, label });
      dialog.close();
      await this.refresh();
    } finally {
      submit.disabled = false;
    }
  }
}
