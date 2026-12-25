export const SYSTEM_DASHBOARD_THEME = 'system';
export const DEFAULT_DASHBOARD_THEME = 'light';

// 每个主题记录设置标签和首帧窗口底色，完整配色由管理窗口样式表提供。
export const DASHBOARD_THEMES = Object.freeze([
  Object.freeze({ id: 'light', label: 'theme.light', background: '#f6f7f9' }),
  Object.freeze({ id: 'dark', label: 'theme.dark', background: '#171620' }),
]);
const themesById = new Map(DASHBOARD_THEMES.map((theme) => [theme.id, theme]));

// 旧配置或不可识别的导入值使用原有浅色外观。
export function normalizeDashboardTheme(value) {
  return value === SYSTEM_DASHBOARD_THEME || themesById.has(value) ? value : DEFAULT_DASHBOARD_THEME;
}

// 跟随系统是一种偏好，渲染窗口时解析成实际配色。
export function resolveDashboardTheme(value, systemIsDark) {
  const preference = normalizeDashboardTheme(value);
  const id = preference === SYSTEM_DASHBOARD_THEME ? (systemIsDark ? 'dark' : 'light') : preference;
  return themesById.get(id);
}
