#!/usr/bin/env node
'use strict';

// Static scan only. Never import files from the source tree or start Electron.
const fs = require('node:fs');
const path = require('node:path');
const { createHash } = require('node:crypto');
const [source, mode = '--print'] = process.argv.slice(2);
if (!source || !['--print', '--write', '--check'].includes(mode)) {
  console.error('node scripts/audit-ipc.cjs <原版目录> [--print|--write|--check]');
  process.exit(2);
}

const target = path.resolve(__dirname, '../docs/ipc-contract.md');
const hash = createHash('sha256');
function readTree(dir) {
  const root = path.join(source, 'src', dir);
  const files = fs.readdirSync(root, { recursive: true, withFileTypes: true })
    .filter(e => e.isFile() && /\.[cm]?js$/.test(e.name))
    .map(e => path.relative(root, path.join(e.parentPath, e.name)).replaceAll('\\', '/')).sort();
  return files.map(name => {
    const text = fs.readFileSync(path.join(root, name), 'utf8').replace(/\r\n/g, '\n');
    hash.update(dir + '/' + name + '\0' + text + '\0');
    return { name, text, lines: text.split('\n') };
  });
}

const main = readTree('main'), renderer = readTree('renderer');
const preload = main.find(file => file.name === 'preload.cjs');
const dashboard = main.find(file => file.name === 'dashboard.js');
if (!preload || !dashboard) throw Error('找不到 src/main/preload.cjs 或 dashboard.js');
const issues = [];
const code = s => '\x60' + s + '\x60';
const list = items => items.length ? items.map(code).join('、') : '待核查';
const lineOf = (file, index) => file.text.slice(0, index).split('\n').length;
function add(map, key, entry) {
  const values = map.get(key) || [];
  if (!values.includes(entry)) values.push(entry);
  map.set(key, values);
}

// Map public preload members. importAudioClip is a function shorthand backed
// by a MessagePort, unlike the ordinary arrow-function wrappers.
const block = preload.text.match(/exposeInMainWorld\(\s*['"]dragonGirl['"],\s*Object\.freeze\(\{([\s\S]*?)\}\)/);
if (!block) throw Error('window.dragonGirl 的暴露方式已变化，请先检查 preload.cjs');
const methods = [];
for (const raw of block[1].split('\n')) {
  const line = raw.trim();
  if (!line || line.startsWith('//')) continue;
  const inline = line.match(/^(\w+):\s*\(([^)]*)\)\s*=>\s*(?:ipcRenderer\.)?(send|invoke|subscribe)\(['"](dg:[\w-]+)['"]/);
  if (inline) {
    const [, name, args, op, channel] = inline;
    methods.push({ name, args, op, channel });
  } else if (/^importAudioClip,?$/.test(line)) {
    const port = preload.text.match(/function importAudioClip\(([^)]*)\)[\s\S]*?ipcRenderer\.postMessage\(['"](dg:[\w-]+)['"]/);
    if (!port) throw Error('音频导入协议已变化');
    methods.push({ name: 'importAudioClip', args: port[1], op: 'postMessage', channel: port[2] });
  } else {
    issues.push('未识别的 preload 成员 ' + code(line));
  }
}

// Include webContents.ipc.on: it is scoped to the transient prayer-wave view.
const routes = new Map(), consumers = new Map(), calls = new Map(), branches = new Map();
for (const file of main) {
  if (file === preload) continue;
  for (const match of file.text.matchAll(/\b(ipcMain\.(?:handle|on)|webContents\.ipc\.on|webContents\.send)\(\s*['"](dg:[\w-]+)['"]/g)) {
    const [, op, channel] = match;
    add(routes, channel, op + ' ' + file.name + ':' + lineOf(file, match.index));
  }
}
for (const file of renderer) {
  file.lines.forEach((line, i) => {
    if (line.trimStart().startsWith('//')) return;
    const where = file.name + ':' + (i + 1);
    for (const [, method] of line.matchAll(/\b(?:bridge|window\.dragonGirl)\.(\w+)/g)) add(consumers, method, where);
    for (const [, cmd] of line.matchAll(/\b(?:command|call|execute)\(\s*['"]([\w-]+)['"]\s*[,)]/g)) add(calls, cmd, where);
    // The dashboard builds export commands from a loop and chooses between
    // partial/full settings writes with a ternary. Record the literal sources.
    for (const [, cmds] of line.matchAll(/for \(const (?:format|id) of \[([^\]]+)\]/g)) {
      if (!line.includes("'#export-'") && !file.lines[i + 1]?.includes('call(id)')) continue;
      for (const [, cmd] of cmds.matchAll(/['"]([\w-]+)['"]/g)) {
        add(calls, (line.includes("'#export-'") ? 'export-' : '') + cmd, where + ' *');
      }
    }
    const settings = line.match(/call\(\w+ \? ['"]([\w-]+)['"] : ['"]([\w-]+)['"]/);
    if (settings) for (const cmd of settings.slice(1)) add(calls, cmd, where + ' *');
  });
}
dashboard.lines.forEach((line, i) => {
  const where = 'dashboard.js:' + (i + 1);
  for (const [, cmd] of line.matchAll(/\bcommand\s*===\s*['"]([\w-]+)['"]/g)) add(branches, cmd, where);
  for (const [, group] of line.matchAll(/\[([^\]]+)\]\.includes\(command\)/g)) {
    for (const [, cmd] of group.matchAll(/['"]([\w-]+)['"]/g)) add(branches, cmd, where);
  }
});
if (!methods.length || !branches.size) throw Error('接口结构已变化，审计未完成');

const expected = { invoke: ['ipcMain.handle'], send: ['ipcMain.on', 'webContents.ipc.on'],
  postMessage: ['ipcMain.on'], subscribe: ['webContents.send'] };
const labels = { invoke: '异步请求', send: '单向发送', postMessage: '消息端口', subscribe: '事件订阅' };
const mapping = [];
for (const { name, args, op, channel } of methods) {
  const endpoints = routes.get(channel) || [];
  if (!endpoints.some(s => expected[op].includes(s.split(' ')[0]))) issues.push('主进程缺少对应处理 ' + code(channel));
  if (!consumers.has(name)) issues.push('未发现直接使用 ' + code(name));
  mapping.push('| ' + [code(name + '(' + args + ')'), labels[op], code(channel), list(endpoints), list(consumers.get(name) || [])].join(' | ') + ' |');
}
for (const channel of routes.keys()) {
  if (!methods.some(method => method.channel === channel)) issues.push('主进程有通道但预加载层未映射 ' + code(channel));
}
for (const name of consumers.keys()) {
  if (!methods.some(method => method.name === name)) issues.push('渲染页使用未暴露的成员 ' + code(name));
}
for (const cmd of calls.keys()) {
  if (!branches.has(cmd)) issues.push('渲染页调用未识别命令 ' + code(cmd));
}
const commands = Array.from(branches, ([cmd, locations]) => {
  if (!calls.has(cmd)) issues.push('未发现命令入口 ' + code(cmd));
  return '| ' + [code(cmd), list(locations), list(calls.get(cmd) || [])].join(' | ') + ' |';
});
const totals = Object.keys(labels).map(op => methods.filter(m => m.op === op).length + ' 个' + labels[op]).join('、');
const report = [
  '# window.dragonGirl 接口清单',
  '',
  '从 Rust 仓库运行 ' + code('node scripts/audit-ipc.cjs ../Codex-DragonGirl --check') + ' 可比对现有清单。复核上游变化后改用 ' + code('--write') + ' 重新生成。省略选项只输出到终端。使用 Node.js 22.17+ 内建模块。',
  '',
  '扫描原版工作目录中 src/main 和 src/renderer 的 JS 源码，统一换行后计算的 SHA-256 为 ' + code(hash.digest('hex')) + '。脚本不加载原版模块，也不启动 Electron。',
  '',
  '## 预加载接口',
  '',
  '共 ' + methods.length + ' 个方法，包含 ' + totals + '。主进程位置相对 src/main，渲染页位置相对 src/renderer。后者是调用或传递函数引用的位置。',
  '',
  '| 方法 | 类型 | 通道 | 主进程注册或发送点 | 渲染页引用 |',
  '|---|---|---|---|---|',
  ...mapping,
  '',
  '## 管理窗口命令',
  '',
  '共识别 ' + commands.length + ' 个 dg:command 分支。星号表示由循环或条件表达式生成。命令名清单供差异审查，不能据此自动授予权限或恢复已删除功能。',
  '',
  '| command 参数 | 主进程分支 | 渲染页调用 |',
  '|---|---|---|',
  ...commands,
  '',
  '## 静态核对',
  '',
  ...(issues.length ? issues.map(issue => '- ' + issue) : ['已识别的固定通道和命令均找到对应端点。']),
  '',
  '脚本按当前代码中的固定调用形式匹配。动态通道、别名、跨行表达式和新增分发方式仍需人工检查。结果不证明载荷类型、权限校验、事件顺序或运行时行为相同。文件摘要变化也可能仅源于无关源码修改。',
  '',
  '## 迁移时需要保留的行为',
  '',
  '- **来源与实例隔离**。由 Rust 根据受信页面、窗口身份和绑定实例决定可用命令。管理窗口独享命令和音频导入。角色和气泡共用 bootstrap，但返回不同模型。波纹结束通知只允许当前特效窗口提交。不要转发任意通道名或相信页面自报的窗口标识。',
  '- **订阅和异步返回**。preload 中 subscribe 立即返回取消订阅函数，回调只接收业务载荷。适配异步注册时要处理注册完成前取消、重复挂载和页面销毁。invoke 要保持 Promise 成功及拒绝语义。错误文本有 Electron 前缀依赖，见 renderer/api-usage.js。',
  '- **桌宠交互**。原版角色和气泡分别发送 ready。布局、光标、拖动和命中回执适合在 Rust 和对应渲染页间传递。保留 typingId、实例及播放次序校验，避免旧气泡结束事件误触发新动画。',
  '- **管理状态**。snapshot 混合了监控结果、应用版本、桌宠外观、窗口可见性和系统主题。Rust 版由原生后端提供业务数据和窗口状态。settings 保留当前装备和跟随偏移，replace-settings 整体替换，两者需要分别测试。',
  '- **端口传输**。importAudioClip 通过 MessageChannel 按 next 请求拉取音频块，最后响应 clip 或 error。nextChunk 函数和可转移端口无法直接传入 JSON 管道。保留前端函数签名，按导入会话逐块确认并支持关闭取消。',
  '- **本机操作**。文件选择、备份、重建、系统回收站及外链需要保留原来的用户确认和参数限制。版本相关接口仅用于检查和查看发布信息，不自动下载、安装或覆盖更新。',
  '',
].join('\n');
if (mode === '--write') {
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, report);
} else if (mode === '--check') {
  if (!fs.existsSync(target) || fs.readFileSync(target, 'utf8').replace(/\r\n/g, '\n') !== report) {
    console.error('IPC 清单与当前原版源码不一致，请检查差异。');
    process.exitCode = 1;
  }
} else process.stdout.write(report);
console.error(methods.length + ' 个桥接方法，' + totals + '，' + commands.length + ' 条管理命令，待核查 ' + issues.length + ' 项。');
for (const issue of issues) console.error(issue);
if (issues.length) process.exitCode = 1;
