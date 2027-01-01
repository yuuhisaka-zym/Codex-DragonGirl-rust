// 更新检查和更新日志共用项目地址及正式版本规则。
const RELEASE_REPOSITORY = 'yuuhisaka-zym/Codex-DragonGirl-rust';
export const RELEASES_URL = `https://github.com/${RELEASE_REPOSITORY}/releases`;
export const RELEASE_API = `https://api.github.com/repos/${RELEASE_REPOSITORY}/releases`;
export const STABLE_VERSION = /^v?(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})$/;

// 版本地址由固定项目和校验过的标签组成。
export function releaseUrl(tag) {
  return typeof tag === 'string' && STABLE_VERSION.test(tag) ? `${RELEASES_URL}/tag/${tag}` : RELEASES_URL;
}

// 逐段比较正式版编号，供更新检查与时间轴使用。
export function compareVersions(left, right) {
  const a = STABLE_VERSION.exec(left), b = STABLE_VERSION.exec(right);
  if (!a || !b) return 0;
  for (let index = 1; index <= 3; index++) {
    const difference = Number(a[index]) - Number(b[index]);
    if (difference) return difference;
  }
  return 0;
}
