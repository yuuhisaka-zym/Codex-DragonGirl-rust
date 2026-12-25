import { DEFAULT_DASHBOARD_THEME, resolveDashboardTheme } from '../shared/dashboard-theme.js';

export const DASHBOARD_THEME_CHANGE = 'dashboard-theme-change';

// 主题只绑定管理窗口的根元素，系统外观变化时重新解析当前偏好。
export function bindDashboardTheme(subscribeSystemTheme) {
  const root = document.documentElement;
  let preference = DEFAULT_DASHBOARD_THEME;
  let systemIsDark, initialized = false;

  // 画布等非 CSS 绘制在主题切换后接收通知，可按新颜色重画。
  function paint() {
    const { id } = resolveDashboardTheme(preference, systemIsDark);
    if (root.dataset.dashboardTheme === id) return;
    root.dataset.dashboardTheme = id;
    document.dispatchEvent(new Event(DASHBOARD_THEME_CHANGE));
  }

  // 先监听再取首帧快照，避免初始化期间的系统事件被旧快照覆盖。
  const stop = subscribeSystemTheme((isDark) => {
    systemIsDark = isDark;
    if (initialized) paint();
  });
  window.addEventListener('pagehide', stop, { once: true });

  // 表单只切换偏好，原生快照仅提供尚未收到事件时的初始系统外观。
  return (value = preference, initialSystemTheme = false) => {
    preference = value;
    systemIsDark ??= initialSystemTheme;
    initialized = true;
    paint();
  };
}
