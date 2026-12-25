import { locale, t } from '../shared/i18n.js';

// 静态文案和可访问性属性共用声明式绑定，保留图标、控件和焦点。
export function translateDocument() {
  document.documentElement.lang = locale;
  for (const element of document.querySelectorAll('[data-i18n]'))
    element.textContent = t(element.dataset.i18n);
  for (const attribute of ['aria-label', 'placeholder', 'title', 'alt'])
    for (const element of document.querySelectorAll(`[data-i18n-${attribute}]`))
      element.setAttribute(attribute, t(element.getAttribute(`data-i18n-${attribute}`)));
}
