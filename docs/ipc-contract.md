# window.dragonGirl 接口清单

从 Rust 仓库运行 `node scripts/audit-ipc.cjs ../Codex-DragonGirl --check` 可比对现有清单。复核上游变化后改用 `--write` 重新生成。省略选项只输出到终端。使用 Node.js 22.17+ 内建模块。

扫描原版工作目录中 src/main 和 src/renderer 的 JS 源码，统一换行后计算的 SHA-256 为 `b8fe7699ac9ce87b885c666b712c49437b3dfe49c1b13d41268534ed24a50c58`。脚本不加载原版模块，也不启动 Electron。

## 预加载接口

共 32 个方法，包含 2 个异步请求、13 个单向发送、1 个消息端口、16 个事件订阅。主进程位置相对 src/main，渲染页位置相对 src/renderer。后者是调用或传递函数引用的位置。

| 方法 | 类型 | 通道 | 主进程注册或发送点 | 渲染页引用 |
|---|---|---|---|---|
| `command(command, value)` | 异步请求 | `dg:command` | `ipcMain.handle dashboard.js:122` | `dashboard.js:70`、`dashboard.js:1312`、`dashboard.js:1313`、`dashboard.js:1318` |
| `importAudioClip(label, nextChunk)` | 消息端口 | `dg:import-audio` | `ipcMain.on dashboard.js:141` | `dashboard.js:1322` |
| `onMonitor(listener)` | 事件订阅 | `dg:monitor` | `webContents.send dashboard.js:148` | `dashboard.js:1341` |
| `onDashboardVisibility(listener)` | 事件订阅 | `dg:dashboard-visibility` | `webContents.send dashboard.js:263` | `dashboard.js:1292` |
| `onDashboardSystemTheme(listener)` | 事件订阅 | `dg:dashboard-system-theme` | `webContents.send dashboard.js:284` | `dashboard.js:25` |
| `onAppUpdate(listener)` | 事件订阅 | `dg:update-state` | `webContents.send dashboard.js:684` | `app-updates.js:39` |
| `onResetTracker(listener)` | 事件订阅 | `dg:reset-tracker` | `webContents.send dashboard.js:87` | `dashboard.js:1320` |
| `onSound(listener)` | 事件订阅 | `dg:sound` | `webContents.send companion.js:1300` | `character.js:574` |
| `onExpression(listener)` | 事件订阅 | `dg:expression` | `webContents.send companion.js:1295` | `character.js:579` |
| `onAudioReady(listener)` | 事件订阅 | `dg:audio-ready` | `webContents.send dashboard.js:845` | `character.js:581`、`dashboard.js:1343` |
| `bootstrap()` | 异步请求 | `dg:bootstrap` | `ipcMain.handle companion.js:277` | `bubble.js:384`、`character.js:567` |
| `ready()` | 单向发送 | `dg:ready` | `ipcMain.on companion.js:284` | `bubble.js:407`、`character.js:638` |
| `interactive(enabled)` | 单向发送 | `dg:interactive` | `ipcMain.on companion.js:300` | `bubble.js:374`、`character.js:96` |
| `beginGesture(point)` | 单向发送 | `dg:gesture-start` | `ipcMain.on companion.js:304` | `character.js:500` |
| `moveGesture(point)` | 单向发送 | `dg:gesture-move` | `ipcMain.on companion.js:311` | `character.js:507` |
| `endGesture(point)` | 单向发送 | `dg:gesture-end` | `ipcMain.on companion.js:315` | `character.js:523` |
| `cancelGesture()` | 单向发送 | `dg:gesture-cancel` | `ipcMain.on companion.js:319` | `character.js:522` |
| `menu(point)` | 单向发送 | `dg:menu` | `ipcMain.on companion.js:320` | `character.js:622` |
| `closeBubble()` | 单向发送 | `dg:close-bubble` | `ipcMain.on companion.js:324` | `bubble.js:404` |
| `advanceBubble()` | 单向发送 | `dg:advance-bubble` | `ipcMain.on companion.js:328` | `bubble.js:267` |
| `prayerTyped(typingId)` | 单向发送 | `dg:prayer-typed` | `ipcMain.on companion.js:330` | `bubble.js:220` |
| `onPrayerWave(listener)` | 事件订阅 | `dg:prayer-wave` | `webContents.send prayer-wave.js:33` | `prayer-wave.js:119` |
| `prayerWaveFinished()` | 单向发送 | `dg:prayer-wave-finished` | `webContents.ipc.on prayer-wave.js:63` | `prayer-wave.js:101` |
| `measureBubble(measurement)` | 单向发送 | `dg:bubble-measured` | `ipcMain.on companion.js:331` | `bubble.js:180` |
| `assetError()` | 单向发送 | `dg:asset-error` | `ipcMain.on companion.js:334` | `character.js:382`、`character.js:644` |
| `onCursor(listener)` | 事件订阅 | `dg:cursor` | `webContents.send companion.js:922` | `bubble.js:387`、`character.js:585` |
| `onPoke(listener)` | 事件订阅 | `dg:poke` | `webContents.send companion.js:480` | `character.js:587` |
| `onInputState(listener)` | 事件订阅 | `dg:input-state` | `webContents.send companion.js:882`、`webContents.send companion.js:890` | `bubble.js:388`、`character.js:591` |
| `onLayout(listener)` | 事件订阅 | `dg:layout` | `webContents.send companion.js:406` | `character.js:584` |
| `onDragging(listener)` | 事件订阅 | `dg:dragging` | `webContents.send companion.js:448`、`webContents.send companion.js:483` | `character.js:594` |
| `onCancelled(listener)` | 事件订阅 | `dg:cancelled` | `webContents.send companion.js:495` | `character.js:607` |
| `onBubble(listener)` | 事件订阅 | `dg:bubble` | `webContents.send companion.js:667`、`webContents.send companion.js:840` | `bubble.js:383` |

## 管理窗口命令

共识别 41 个 dg:command 分支。星号表示由循环或条件表达式生成。命令名清单供差异审查，不能据此自动授予权限或恢复已删除功能。

| command 参数 | 主进程分支 | 渲染页调用 |
|---|---|---|
| `release-history` | `dashboard.js:704` | `changelog.js:25` |
| `open-release-history` | `dashboard.js:705` | `changelog.js:103` |
| `reset-view` | `dashboard.js:707` | `reset-tracker.js:55` |
| `reset-refresh` | `dashboard.js:711` | `reset-tracker.js:28` |
| `reset-reminders` | `dashboard.js:712` | `reset-tracker.js:75` |
| `reset-source` | `dashboard.js:713` | `reset-tracker.js:31` |
| `reset-post` | `dashboard.js:714` | `reset-tracker.js:328` |
| `update-status` | `dashboard.js:719` | `app-updates.js:61` |
| `update-check` | `dashboard.js:720` | `app-updates.js:69` |
| `update-release` | `dashboard.js:721` | `app-updates.js:68` |
| `api-usage-editor` | `dashboard.js:723`、`dashboard.js:728` | `api-usage.js:66` |
| `api-usage-save` | `dashboard.js:723` | `api-usage.js:125` |
| `api-usage-remove` | `dashboard.js:723`、`dashboard.js:729` | `api-usage.js:154` |
| `default-settings` | `dashboard.js:735` | `dashboard.js:1477` |
| `startup-status` | `dashboard.js:736` | `dashboard.js:1091` |
| `normalize-settings` | `dashboard.js:737` | `dashboard.js:1543` |
| `select-character` | `dashboard.js:739` | `dashboard.js:1327` |
| `dragon-equipment` | `dashboard.js:743` | `dashboard.js:1334` |
| `snapshot` | `dashboard.js:745` | `dashboard.js:799`、`dashboard.js:1193`、`dashboard.js:1300` |
| `refresh` | `dashboard.js:753` | `dashboard.js:798` |
| `account-activity` | `dashboard.js:755` | `account-activity.js:92` |
| `report` | `dashboard.js:756` | `dashboard.js:891` |
| `focus` | `dashboard.js:757` | `dashboard.js:573` |
| `permission` | `dashboard.js:761` | `dashboard.js:1484` |
| `settings` | `dashboard.js:765` | `dashboard.js:1464 *` |
| `replace-settings` | `dashboard.js:765`、`dashboard.js:767` | `dashboard.js:1464 *` |
| `appearance` | `dashboard.js:783` | `dashboard.js:1465` |
| `add-home` | `dashboard.js:807` | `dashboard.js:1185` |
| `import-character` | `dashboard.js:822` | `dashboard.js:1501` |
| `list-audio-clips` | `dashboard.js:824` | `sound-library.js:66` |
| `rename-audio-clip` | `dashboard.js:825` | `sound-library.js:193` |
| `remove-audio-clip` | `dashboard.js:826` | `sound-library.js:123` |
| `audio-status` | `dashboard.js:827` | `dashboard.js:1180` |
| `install-audio` | `dashboard.js:830` | `dashboard.js:1491` |
| `export-json` | `dashboard.js:850` | `dashboard.js:1391 *` |
| `export-csv` | `dashboard.js:850` | `dashboard.js:1391 *` |
| `export-settings` | `dashboard.js:852` | `dashboard.js:1538 *` |
| `import-settings` | `dashboard.js:858` | `dashboard.js:1541` |
| `rebuild` | `dashboard.js:868` | `dashboard.js:1538 *` |
| `backup` | `dashboard.js:880` | `dashboard.js:1538 *` |
| `diagnostics` | `dashboard.js:885` | `dashboard.js:1538 *` |

## 静态核对

已识别的固定通道和命令均找到对应端点。

脚本按当前代码中的固定调用形式匹配。动态通道、别名、跨行表达式和新增分发方式仍需人工检查。结果不证明载荷类型、权限校验、事件顺序或运行时行为相同。文件摘要变化也可能仅源于无关源码修改。

## 迁移时需要保留的行为

- **来源与实例隔离**。由 Rust 根据受信页面、窗口身份和绑定实例决定可用命令。管理窗口独享命令和音频导入。角色和气泡共用 bootstrap，但返回不同模型。波纹结束通知只允许当前特效窗口提交。不要转发任意通道名或相信页面自报的窗口标识。
- **订阅和异步返回**。preload 中 subscribe 立即返回取消订阅函数，回调只接收业务载荷。适配异步注册时要处理注册完成前取消、重复挂载和页面销毁。invoke 要保持 Promise 成功及拒绝语义。错误文本有 Electron 前缀依赖，见 renderer/api-usage.js。
- **桌宠交互**。原版角色和气泡分别发送 ready。布局、光标、拖动和命中回执适合在 Rust 和对应渲染页间传递。保留 typingId、实例及播放次序校验，避免旧气泡结束事件误触发新动画。
- **管理状态**。snapshot 混合了监控结果、应用版本、桌宠外观、窗口可见性和系统主题。Rust 版由原生后端提供业务数据和窗口状态。settings 保留当前装备和跟随偏移，replace-settings 整体替换，两者需要分别测试。
- **端口传输**。importAudioClip 通过 MessageChannel 按 next 请求拉取音频块，最后响应 clip 或 error。nextChunk 函数和可转移端口无法直接传入 JSON 管道。保留前端函数签名，按导入会话逐块确认并支持关闭取消。
- **本机操作**。文件选择、备份、重建、系统回收站及外链需要保留原来的用户确认和参数限制。版本相关接口仅用于检查和查看发布信息，不自动下载、安装或覆盖更新。
