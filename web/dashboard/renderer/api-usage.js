import { t } from '../shared/i18n.js';
import { syncSelects } from './select.js';

// API 用量是账户卡片的独立设置，不会提交全局设置草稿或读取已保存的凭据原文。
export class ApiUsageEditor {
  // 装配原生对话框，限制保存和移除操作一次执行一项。
  constructor(dialog, command, notify) {
    this.dialog = dialog;
    this.command = command;
    this.notify = notify;
    this.form = dialog.querySelector('form');
    this.message = dialog.querySelector('#api-usage-message');
    this.saveButton = dialog.querySelector('#api-usage-save');
    this.removeButton = dialog.querySelector('#api-usage-remove');
    dialog.querySelector('#api-usage-close').addEventListener('click', () => dialog.close());
    dialog.addEventListener('close', () => {
      if (dialog.open) return;
      this.session = null;
      this.form.reset();
      syncSelects(this.form);
    });
    this.form.addEventListener('change', (event) => {
      const fields = this.form.elements;
      // 换来源不继承原有的认证、换算比例和单位，避免把账户默认美元误用在新 Key 上。
      if (event.target.name === 'type') {
        const saved = this.session?.editor?.config;
        const sameType = saved?.type === fields.type.value;
        fields.divisor.value = sameType ? saved.divisor ?? '' : '';
        fields.unit.value = sameType ? saved.unit ?? '' : '';
        this.showMessage('');
      }
      if (['type', 'auth'].includes(event.target.name))
        fields.secret.value = '';
      this.paint();
    });
    this.form.addEventListener('submit', (event) => {
      event.preventDefault();
      void this.save();
    });
    this.removeButton.addEventListener('click', () => void this.remove());
  }

  // 打开时绑定当次实例，异步返回不得覆盖刚关闭或重新打开的表单。
  async open(id, name) {
    const session = this.session = { id, busy: true };
    this.form.reset();
    this.form.querySelector('.api-usage-fields').scrollTop = 0;
    this.dialog.querySelector('#api-usage-instance').textContent = name;
    this.showMessage('');
    this.paint();
    if (!this.dialog.open) this.dialog.showModal();
    try {
      await this.load(session);
    } catch (error) {
      if (this.session === session) this.showMessage(error);
    } finally {
      if (this.session === session) {
        session.busy = false;
        this.paint();
      }
    }
  }

  // 首次打开和保存后查询失败都重读已持久化的公开配置，不回填密钥。
  async load(session) {
    const editor = await this.command('api-usage-editor', { id: session.id });
    if (this.session !== session) return;
    this.form.reset();
    session.editor = editor;
    for (const [field, value] of Object.entries(editor.config || {})) {
      if (this.form.elements[field] && field !== 'secret') this.form.elements[field].value = value;
    }
    this.showMessage(editor.locked ? t('api-usage.error-storage') : '');
  }

  // 显示当前来源用到的配置，并从表单提交中排除所有隐藏字段。
  paint() {
    const fields = this.form.elements;
    const type = fields.type.value;
    const auth = fields.auth.value;
    const hiddenBy = { authName: auth !== 'header' && auth !== 'query', secret: type === 'custom' && auth === 'none',
      post: fields.method.value !== 'POST', query: auth !== 'query' };
    const busy = this.session?.busy === true;
    for (const section of this.form.querySelectorAll('[data-api-group], [data-api-condition]')) {
      const wrongType = section.dataset.apiGroup && !section.dataset.apiGroup.split(' ').includes(type);
      section.hidden = !!(wrongType || hiddenBy[section.dataset.apiCondition]);
      for (const input of section.querySelectorAll('input, select, textarea')) input.disabled = busy || section.hidden;
    }
    fields.type.disabled = busy;
    fields.divisor.placeholder = t('api-usage.optional');
    fields.unit.placeholder = t(type === 'custom' ? 'api-usage.optional' : 'api-usage.points');
    this.dialog.querySelector('#api-usage-url-label').textContent = t(type === 'custom' ? 'api-usage.endpoint' : 'api-usage.base-url');
    this.dialog.querySelector('#api-usage-auth-name').textContent = t(auth === 'query' ? 'api-usage.parameter-name' : 'api-usage.header-name');
    this.dialog.querySelector('#api-usage-secret-label').textContent = t(type === 'openai' ? 'api-usage.admin-key'
      : type === 'new-api' ? 'api-usage.access-token' : type === 'custom' ? 'api-usage.credential' : 'api-usage.key');
    const editor = this.session?.editor;
    // 只有认证范围没变时才告知用户可留空，主进程还会独立校验一次。
    const saved = editor?.config;
    this.dialog.querySelector('#api-usage-saved-credential').hidden = !editor?.hasCredential || hiddenBy.secret
      || ['type', 'url', 'userId', 'method', 'auth', 'authName'].some((name) =>
        saved[name] && saved[name] !== fields[name].value.trim());
    this.removeButton.hidden = !editor?.config;
    this.saveButton.disabled = this.removeButton.disabled = !editor || busy;
    syncSelects(this.form);
  }

  // 仅用文本显示主进程返回的本地消息。
  showMessage(value, loading = false) {
    this.message.textContent = typeof value === 'string' ? value
      : (value?.message || t('api-usage.error-settings')).replace(/^Error invoking remote method 'dg:command': (?:Error: )?/, '');
    this.message.hidden = !value;
    this.message.classList.toggle('account-api-warning', !loading);
    if (value && this.dialog.open) this.message.scrollIntoView({ block: 'nearest' });
  }

  // 保存后由采集器刷新；离开对话框后不保留输入过的凭据。
  async save() {
    const session = this.session;
    if (!session?.editor || session.busy) return;
    const config = Object.fromEntries(new FormData(this.form));
    session.busy = true;
    this.showMessage(t('api-usage.loading'), true);
    this.paint();
    try {
      const source = await this.command('api-usage-save', { id: session.id, config });
      if (this.session !== session) return;
      this.form.elements.secret.value = '';
      // 网络或权限失败时停留在当前表单，让用户能立即修正，避免反复打开设置。
      if (source?.error) {
        await this.load(session);
        if (this.session === session)
          this.showMessage(t('api-usage.saved-error', { 0: t(`api-usage.error-${source.error}`) }));
        return;
      }
      this.dialog.close();
      this.notify(t(source?.reading?.partial ? 'api-usage.partial' : 'api-usage.saved'));
    } catch (error) {
      if (this.session === session) this.showMessage(error);
    } finally {
      if (this.session === session) {
        session.busy = false;
        this.paint();
      }
    }
  }

  // 移除只影响这个实例的外部用量来源。
  async remove() {
    const session = this.session;
    if (!session?.editor?.config || session.busy) return;
    session.busy = true;
    this.paint();
    try {
      await this.command('api-usage-remove', { id: session.id });
      if (this.session === session) this.dialog.close();
    } catch (error) {
      if (this.session === session) this.showMessage(error);
    } finally {
      if (this.session === session) {
        session.busy = false;
        this.paint();
      }
    }
  }
}
