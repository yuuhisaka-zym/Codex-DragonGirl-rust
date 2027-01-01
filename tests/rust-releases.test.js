import assert from 'node:assert/strict';
import test from 'node:test';
import { ChangelogView } from '../web/dashboard/renderer/changelog.js';
import { defaultCatalog, releaseTranslation } from '../web/dashboard/shared/i18n.js';
import { RELEASE_DATES } from '../web/dashboard/shared/release-dates.js';
import { RELEASE_API, RELEASES_URL, releaseUrl, compareVersions } from '../web/dashboard/shared/releases.js';

test('版本记录与发布链接只指向 Rust 仓库，拒绝非正式标签', () => {
  const repo = 'yuuhisaka-zym/Codex-DragonGirl-rust';
  const page = `https://github.com/${repo}/releases`;
  assert.equal(RELEASES_URL, page);
  assert.equal(RELEASE_API, `https://api.github.com/repos/${repo}/releases`);
  for (const tag of ['1.0.3', 'v1.0.3']) assert.equal(releaseUrl(tag), page + '/tag/' + tag);
  for (const tag of ['v1.0.3-preview', 'v1.0.3/other', 'v1.0.3?x', 'https://example.org', null])
    assert.equal(releaseUrl(tag), page);
  assert.ok(compareVersions('v1.0.10', '1.0.9') > 0);
  assert.equal(compareVersions('1.0.3', 'v1.0.3'), 0);
});

test('离线时间线只提供 Rust 正式版记录，日期与说明成对出现', () => {
  const versions = RELEASE_DATES.map(([version]) => version);
  assert.deepEqual(Object.keys(defaultCatalog.releases), versions);
  assert.deepEqual(versions.slice(-4), ['1.0.3', '1.0.2', '1.0.1', '1.0.0']);
  for (const [version, published] of RELEASE_DATES) {
    assert.ok(Number.isFinite(Date.parse(published)));
    assert.ok(releaseTranslation(version).length > 1);
  }
});

test('更新日志合并更新的正式版，断网时保留离线和已取得的记录', async () => {
  const view = Object.create(ChangelogView.prototype);
  const [version, published] = RELEASE_DATES[0];
  const bundled = { version, published, tag: 'v' + version };
  const next = { version: '42.1.0', tag: 'v42.1.0', published: '2027-01-02T08:00:00Z' };
  Object.assign(view, {
    current: version, list: { childElementCount: 0 }, remote: [], render() { this.visible = this.entries(); },
    async command() {
      return [bundled, next, { ...next, tag: 'v42.1.1' },
        { ...next, version: '42.1.2', tag: 'v42.1.2', draft: true },
        { ...next, version: '42.1.3', tag: 'v42.1.3', prerelease: true },
        { ...next, version: '42.1.4-beta', tag: 'v42.1.4-beta' },
        { ...next, version: '42.1.5', tag: 'v42.1.5', published: 'invalid' }];
    },
  });
  await view.open();
  assert.deepEqual(view.remote, [next]);
  assert.deepEqual(view.visible.slice(0, 2), [next, bundled]);
  assert.equal(view.visible.length, RELEASE_DATES.length + 1);
  view.command = async () => { throw new Error('offline'); };
  await view.open();
  assert.deepEqual(view.entries(), view.visible);
});
