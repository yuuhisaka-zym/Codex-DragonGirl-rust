import { locale, releaseTranslation, t } from '../shared/i18n.js';
import { renderReleaseNotes } from './release-notes.js';
// 从管理窗口取出更新控件，页面中的每个 ID 只对应一个元素。
const $ = (id) => document.getElementById(id);

export function bindAppUpdates(bridge, call, appVersion) {
  const dialog = $('app-update-dialog'), button = $('app-update-button'), primary = $('update-primary');
  const badge = $('app-update-badge'), bar = $('update-progress'), status = $('update-status');
  const close = $('update-close'), later = $('update-later'), manual = $('update-release');
  const dirty = $('dirty-hint'), save = $('save-settings');
  let state = {}, progress, installing, renderedNotes, renderedDate, renderedVersion;

  function renderDialog() {
    const release = installing || state.release;
    if (!dialog.open || !release) return;
    $('update-heading').textContent = t('ui.new-version-available');
    $('update-current').textContent = t('app-updates.current-v', { 0: appVersion });
    $('update-next').textContent = `v${release.version}`;
    if (renderedNotes !== release.notes || renderedVersion !== release.version) {
      const [, ...changes] = releaseTranslation(release.version) || [];
      const notes = changes.length ? changes.map((change) => `- ${change}`).join('\n') : release.notes;
      renderReleaseNotes($('update-notes'), notes, t('app-updates.see-the-github-release-page-for-details'));
      $('update-notes').scrollTop = 0;
      renderedNotes = release.notes;
      renderedVersion = release.version;
    }
    if (renderedDate !== release.published) {
      const date = new Date(release.published);
      $('update-date').textContent = Number.isNaN(date.getTime()) ? ''
        : date.toLocaleDateString(locale, { year: 'numeric', month: 'short', day: 'numeric' });
      renderedDate = release.published;
    }
    const busy = Boolean(installing);
    const failed = progress?.phase === 'error' && progress.version === release.version;
    const checking = state.status === 'checking';
    const blocked = save.disabled ? t('app-updates.saving')
      : dirty.dataset.dirty === 'true' ? t('app-updates.save-first') : '';
    const error = failed ? progress.message || t('app-updates.failed') : state.error;
    const action = busy ? progress.phase : checking ? 'checking' : failed ? 'retry' : 'install';
    primary.textContent = t('app-updates.' + action);
    primary.disabled = busy || checking || Boolean(blocked);
    primary.setAttribute('aria-busy', String(busy));
    close.disabled = later.disabled = manual.disabled = busy;
    $('update-message').textContent = t('app-updates.install-hint');
    bar.hidden = progress?.phase !== 'downloading' || !progress.total;
    if (!bar.hidden) {
      bar.max = progress.total;
      bar.value = progress.received;
      const mib = bytes => (bytes / 1048576).toFixed(1);
      status.textContent = `${Math.floor(bar.position * 100)}% · ${mib(bar.value)} / ${mib(bar.max)} MiB`;
    } else {
      status.textContent = busy ? progress.message : blocked || error || '';
    }
    status.hidden = !status.textContent;
    status.dataset.error = String(!busy && Boolean(blocked || error));
  }

  bridge.onAppUpdate((next) => {
    state = next;
    if (installing && installing.version === state.release?.version) installing = state.release;
    renderUpdate();
  });

  function renderUpdate() {
    const release = installing || state.release;
    // 只有主进程确认更高的正式版本才显示入口。版本已追平或发布撤回时，同时收起旧弹窗。
    button.hidden = !release;
    if (!release) {
      badge.textContent = '';
      if (dialog.open) dialog.close();
      return;
    }
    button.title = t('app-updates.view-the-v-update', { 0: release.version });
    button.setAttribute('aria-label', button.title);
    badge.textContent = t(installing ? 'app-updates.updating' : 'app-updates.update-available');
    renderDialog();
  }
  // 下载中固定用户选中的版本，定时检查结果不能替换它。重新打开管理页时恢复进度。
  function receiveProgress(next) {
    progress = next;
    if (['preparing','downloading','verifying','installing'].includes(next.phase)) {
      if (installing?.version !== next.version) installing = state.release?.version === next.version
        ? state.release : {version:next.version, notes:''};
      if (!dialog.open) dialog.showModal();
    } else {
      installing = null;
    }
    renderUpdate();
  }
  bridge.onRustUpdateProgress(receiveProgress);
  // 事件可能比初始查询先到，过期的 idle 不能解锁按钮。
  bridge.rustUpdateProgress().then(initial => {
    if (!progress) receiveProgress(initial);
  }).catch(() => {});
  const observer = new MutationObserver(renderDialog);
  observer.observe(dirty,{attributeFilter:['data-dirty']});
  observer.observe(save,{attributeFilter:['disabled']});
  // 命令错误由管理页的公共提示展示，后台状态由主进程单独推送。
  const execute = (command) => { void call(command).catch(() => {}); };
  execute('update-status');
  button.addEventListener('click', () => {
    if (!state.release && !installing) return;
    if (!dialog.open) dialog.showModal();
    renderDialog();
  });
  // 更新时维持模态，防止下载期间产生未保存的新草稿。
  dialog.addEventListener('cancel', event => { if (installing) event.preventDefault(); });
  for (const dismiss of [close, later]) dismiss.addEventListener('click', () => dialog.close());
  manual.addEventListener('click', () => execute('update-release'));
  primary.addEventListener('click', async () => {
    renderDialog();
    if (!dialog.open || !state.release || primary.disabled) return;
    const version = state.release.version;
    const pending = {version, phase:'preparing', message:''};
    receiveProgress(pending);
    try {
      await bridge.installRustUpdate(version);
    } catch (error) {
      if (progress === pending) receiveProgress({version, phase:'error', message:error?.message || String(error)});
    }
  });
}
