import { locale, releaseTranslation, t } from '../shared/i18n.js';
import { compareVersions, STABLE_VERSION } from '../shared/releases.js';
import { RELEASE_DATES } from '../shared/release-dates.js';
import { renderReleaseNotes } from './release-notes.js';

const bundledDates = new Map(RELEASE_DATES);

// 时间轴使用独立日期栏，正文与发布链接都保持可用键盘访问。
export class ChangelogView {
  // 保存时间轴容器并绑定发布记录入口。
  constructor(root, current, command) {
    this.current = current;
    this.command = command;
    this.remote = [];
    this.list = root.querySelector('#release-timeline');
    document.querySelector('#changelog-github').onclick = () => this.visit();
  }

  // 打开时直接显示本地历史，仅在后台发布数据有变化时重绘。
  async open() {
    if (!this.list.childElementCount) this.render();
    if (this.loading) return;
    this.loading = true;
    try {
      const releases = await this.command('release-history');
      // 已有译文和日期相同的版本沿用安装包中的记录。
      const entries = releases.filter(({ version, published, tag, draft, prerelease }) =>
        !draft && !prerelease && typeof tag === 'string' && STABLE_VERSION.test(tag) &&
        tag.replace(/^v/, '') === version && typeof published === 'string' && Number.isFinite(Date.parse(published)) &&
        (bundledDates.get(version) !== published || tag !== `v${version}` || !releaseTranslation(version)));
      if (JSON.stringify(entries) !== JSON.stringify(this.remote)) {
        this.remote = entries;
        this.render();
      }
    } catch {
      // 加载失败仍可浏览随安装包提供的版本。
    } finally {
      this.loading = false;
    }
  }

  // 未公开的本机版本没有发布日期，发布后由 GitHub 的真实日期替换。
  entries() {
    const versions = new Map(RELEASE_DATES.map(([version, published]) => [
      version, { version, published, tag: `v${version}` },
    ]));
    for (const release of this.remote) versions.set(release.version, release);
    if (releaseTranslation(this.current) && !versions.has(this.current))
      versions.set(this.current, { version: this.current, preview: true });
    return Array.from(versions.values()).sort((a, b) => compareVersions(b.version, a.version));
  }

  // 安装版与历史版都使用同一个列表布局，当前版本沿用应用内置龙娘原画。
  render() {
    const calendar = new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric' });
    const year = new Intl.DateTimeFormat(locale, { year: 'numeric' });
    const list = this.list;
    const focusTag = list.contains(document.activeElement) ? document.activeElement.dataset.releaseTag : null;
    list.replaceChildren(...this.entries().map((release) => {
      const item = document.querySelector('#release-card').content.firstElementChild.cloneNode(true);
      const current = this.current === release.version;
      item.classList.toggle('release-current', current);
      const date = item.querySelector('.release-date');
      if (release.published) {
        const timestamp = new Date(release.published);
        date.dateTime = release.published;
        date.querySelector('strong').textContent = calendar.format(timestamp);
        date.querySelector('small').textContent = year.format(timestamp);
      } else {
        const preview = document.createElement('span');
        preview.className = 'release-date';
        preview.textContent = t('changelog.preview');
        date.replaceWith(preview);
      }
      item.querySelector('.release-version').textContent = `v${release.version}`;
      const badge = item.querySelector('.release-status');
      badge.hidden = !current;
      badge.textContent = t('changelog.current');
      const artwork = item.querySelector('.release-art');
      if (current) artwork.hidden = false;
      else artwork.remove();
      const [title, ...changes] = releaseTranslation(release.version) || [];
      const notes = item.querySelector('.release-notes');
      item.querySelector('h2').textContent = title || release.title?.replace(/^v?\d+\.\d+\.\d+\s*([·:–—-]\s*)?/, '') || `v${release.version}`;
      renderReleaseNotes(notes, changes.length ? changes.map((change) => `- ${change}`).join('\n') : release.notes || '');
      notes.hidden = !notes.childElementCount;
      const link = item.querySelector('.release-link');
      link.hidden = !release.tag;
      if (release.tag) {
        const label = `${t('changelog.details')} v${release.version}`;
        link.dataset.releaseTag = release.tag;
        link.title = label;
        link.setAttribute('aria-label', label);
        link.onclick = () => this.visit(release.tag);
      }
      return item;
    }));
    // 刷新条目后恢复发布链接的键盘焦点。
    if (focusTag) Array.from(list.querySelectorAll('[data-release-tag]'))
      .find((link) => link.dataset.releaseTag === focusTag)?.focus({ preventScroll: true });
  }

  // 只传递版本标签，所有外部发布地址由主进程生成。
  visit(tag) {
    void this.command('open-release-history', tag).catch(() => {});
  }
}
