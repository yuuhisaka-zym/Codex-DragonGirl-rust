import { locale, releaseTranslation, t } from '../shared/i18n.js';
import { renderReleaseNotes } from './release-notes.js';
// 从管理窗口取出更新控件，页面中的每个 ID 只对应一个元素。
const $ = (id) => document.getElementById(id);

export function bindAppUpdates(bridge, call) {
  const dialog = $('app-update-dialog'), button = $('app-update-button'), primary = $('update-primary');
  const badge = $('app-update-badge');
  let state, renderedNotes, renderedDate, renderedVersion;

  function renderDialog() {
    if (!dialog.open || !state?.release) return;
    const { status, current, release, error } = state;
    $('update-heading').textContent = t('ui.new-version-available');
    $('update-current').textContent = t('app-updates.current-v', { 0: current });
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
    const message = t('app-updates.notice-only');
    $('update-message').textContent = error || message;
    $('update-message').hidden = !error && !message;
    $('update-message').dataset.error = String(Boolean(error));
    primary.disabled = status === 'checking';
    primary.textContent = t(primary.disabled ? 'app-updates.checking' : 'app-updates.check-again');
  }

  bridge.onAppUpdate((next) => {
    state = next;
    renderUpdate();
  });

  function renderUpdate() {
    if (!state) return;
    const { release } = state;
    // 只有主进程确认更高的正式版本才显示入口。版本已追平或发布撤回时，同时收起旧弹窗。
    button.hidden = !release;
    if (!release) {
      badge.textContent = '';
      if (dialog.open) dialog.close();
      return;
    }
    button.title = t('app-updates.view-the-v-update', { 0: release.version });
    button.setAttribute('aria-label', button.title);
    badge.textContent = t('app-updates.update-available');
    renderDialog();
  }
  // 命令错误由管理页的公共提示展示，后台状态由主进程单独推送。
  const execute = (command) => { void call(command).catch(() => {}); };
  execute('update-status');
  button.addEventListener('click', () => {
    if (!state?.release) return;
    if (!dialog.open) dialog.showModal();
    renderDialog();
  });
  $('update-close').addEventListener('click', () => dialog.close());
  $('update-release').addEventListener('click', () => execute('update-release'));
  primary.addEventListener('click', () => execute('update-check'));
}
