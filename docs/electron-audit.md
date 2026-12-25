# Electron 依赖审查

审查对象为 Windows x64 定制版 `Codex-DragonGirl` 1.10.4，提交 `a2a5cb58cc0d75e9e7f5a76a92969f0836bc092d`。下文相对路径均以该版本的原仓库根目录为准。本报告依据源码静态检查，不涉及读取真实账号、运行原版或验证旧凭据。

## 结论

可从 `src/main/monitor.js` 的 `Monitor` 启动独立 Node.js 采集进程。沿字面量导入和两个 Worker 入口追踪，共涉及 27 个 JS 文件（14 个 core、10 个 shared、1 个 main、2 个 workers）和 `locales/zh-CN.json`。这条依赖链只用到 Node.js 内建模块与项目文件。应保留相对目录、ESM 包作用域和 Worker 入口，避免改写业务模块。

原版 `src/` 下共 100 个 JS/CJS 文件，直接引用 Electron 的 5 个全部位于 `src/main/`。另外 95 个文件中包括浏览器端代码、需要宿主对象的适配器和桌面功能，不能用文件数推算迁移完成度。

## 直接依赖与拆分位置

| 文件 | 需要替换或重新接线的行为 | 可保留的内容 |
|---|---|---|
| `main.js` | 顶层即调用 `app.setName`、单例锁和协议注册。`whenReady` 负责桌面初始化、网络和密钥服务，`before-quit` 负责顺序清理。独立入口避免导入此文件。 | 参照初始化顺序，在 Node 入口组装设置、Monitor、公告和版本检查。Rust 负责应用身份、单例、目录、窗口和退出。 |
| `companion.js` | `Companion.createWindow`、`registerIpc`、`setInteractive` 及托盘、全局快捷键、显示器与电源事件需要桌面外壳。 | 保留 `companionAppearance` 的素材选择规则、角色行为和 shared 几何计算。兼容层处理 `dragon://app` 资源地址。 |
| `dashboard.js` | `Dashboard.open`、`codexWindowFrame`、`importCharacter`、`notifyReset`、`removeAudioClip` 依赖窗口、DPI、文件对话框、图像处理、系统通知或回收站。 | 构造函数内的 `TaskRuntime`、`MealReminder`、任务事件订阅，以及 `command`、`bubbleFor`、`saveFollowOffset` 的业务分支需要逐项保留。只运行 Monitor 不会自动启用这些功能。 |
| `preload.cjs` | `contextBridge`、`ipcRenderer`、消息端口与订阅清理。 | 保持 `window.dragonGirl` 的参数、返回值及取消订阅语义。音频导入有分块确认和中断处理，不能简化成一次字符串请求。 |
| `prayer-wave.js` | `PrayerWave.play` 创建临时透明窗口，验证主文档来源，处理宿主消失、超时和销毁。 | 复用 `src/renderer/prayer-wave.*` 与 `src/shared/prayer-wave.js`。Rust 管理窗口和坐标。 |

## 间接依赖和容易遗漏的行为

1. **采集与退出。** `Monitor.start()` 加载设置及快照，创建 `usage-worker.js` 并发现实例。`startTaskWorker()` 需要至少一个已发现的实例，空目录启动成功无法证明任务监控工作正常。`src/core/ledger.js` 使用内建 `node:sqlite` 的 `DatabaseSync`。原 `package.json` 声明 Node.js ≥24、`type: module`，没有生产 npm 依赖。独立运行时需支持 Worker、SQLite 和 JSON 导入属性。退出时等待 `Monitor.stop()` 写回并停止线程，该方法给账本 Worker 最多 4 秒正常关闭，外壳的强制终止期限应留出额外时间。
2. **数据隔离。** 测试使用全新目录、`testMode: true` 和临时 `DRAGONGIRL_FIXTURE_HOME`，避免把真实设置中的 `manualHomes`、Cockpit 登记目录或真实进程传给 `discoverHomes`。原主入口使用的 `DRAGONGIRL_DATA_DIR` 不会自动成为独立 Monitor 的构造参数。显式传入测试目录并隔离账号读取器。`testMode` 会跳过原生桥和常规在线刷新，主动调用刷新、登录等功能仍需独立控制。
3. **额度和网络。** `src/core/rpc.js` 的 `locateCodex`、`verifyWindowsCli` 和 `queryAccount` 使用外部 Codex CLI 的 `app-server --stdio`。其中检查 `app.asar` 用于排除 GUI 程序，属于 CLI 识别逻辑，应保留。`src/core/platform.js` 的 `accountEnvironment` 限制传给 CLI 的环境。与 Electron `net.fetch` 有关的 `ApiUsageSources`、`AppUpdates`、`ReleaseHistory`、`ResetTracker` 可继续通过参数注入请求实现，另测代理、证书、取消和超时。更新范围限于版本与日志，不接入下载安装脚本。
4. **密钥服务。** `main.js` 中的 `sealApiSource`、`unsealApiSource` 使用 Electron `safeStorage`。`src/core/api-usage-sources.js` 接受 `seal`、`unseal`、`fetch` 注入。旧密文可读性需要单独验证。未验证前保留原件，禁用相关写入，禁止将明文凭据交给 WebView 或写入日志。
5. **原生窗口归属。** `Monitor.startNative()` 以 `--owner process.pid` 启动 `native/bin/dragongirl-native.exe`，`focusCompletedHost()` 也传入进程号。`native/DragonBridge.cs` 的 `OwnedHandles`、`StackWindows`、`FocusFromBubble` 会检查窗口所属进程。Rust 创建的窗口属于 Rust PID。建议由 Rust 统一操作窗口，按需要为采集端提供实例和宿主快照。沿用 C# 桥时保留句柄归属检查，避免两套窗口排序逻辑并行。
6. **启动和恢复。** `src/main/startup.js` 的 `StartupController` 接受 Electron 风格的 `app`，使用 `isPackaged`、`getVersion`、`setLoginItemSettings`、`quit`。其注册和心跳使用 `process.execPath`、`process.pid`。拆分后必须显式传入 Rust 主程序身份，避免注册成 `node.exe`。同时检查 `src/core/startup-registration.js` 和 `native/DragonStartup.cs` 的登录项名称，原型不注册系统启动项。`src/main/window-recovery.js` 的 `recoverWindowRenderer` 依赖 `webContents` 崩溃事件和 `loadURL`，改在 WebView 生命周期实现。

## 页面、资源与打包

- `src/renderer/{character,bubble,dashboard,prayer-wave}.js` 依赖 `window.dragonGirl`。桥接应在页面模块执行前就绪，并按窗口角色限制可用命令，保留 `Companion.accepts` 和 Dashboard 主文档校验的效果。
- `src/main/resources.js` 的 `resolveResourcePath` 只允许 `src/renderer/`、`src/shared/`、`assets/characters/` 和 `locales/zh-CN.json`。另有 `main.js` 的 `protocol.handle` 解析严格命名的 `user-assets`、`sound-library`，设置 MIME、内容安全策略和用户素材禁缓存。外壳按相同范围提供资源，避免公开整个仓库、Node 源码、数据库或任意文件读取。
- `src/shared/{characters,sad,audio-library}.js`、`src/renderer/companion-config.js` 和 `bubble.html` 含硬编码的 `dragon://app` 地址或策略。其他素材通过 `new URL(..., import.meta.url)` 获取。优先保持目录布局，通过构建时的映射统一处理绝对地址和 CSP。验证换装、祈祷、眼部动画、音效、JSON 模块加载和非法路径拒绝。
- `scripts/build-native.mjs` 既编译 C# 助手，也用 Electron 头文件和 node-gyp 构建 `dragongirl-mouse.node`。`native/DragonMouseActivation.cc` 的 `KeepMouseActivationInactive` 需要角色窗口句柄。该功能已由原型 Win32 输入窗口承担，无需把这个插件加载到独立 Node 进程。
- `scripts/launch.mjs` 启动 Electron。`scripts/package-windows.mjs` 复制 Electron 运行时、重命名 EXE 并调用 electron-builder。`scripts/release-payload.mjs` 预期 `resources/app` 布局、原生插件和原始包元数据。可沿用素材完整性检查。新包单独列出 Rust 程序、固定版本的 Node 运行时、ESM 包元数据、Worker、简体中文语言包、前端和必要素材，校验离开源码目录且系统 PATH 中没有 Node 仍可启动。

## 回归和复核

- 优先从 `tests/monitor.test.js`、`ledger-filters.test.js`、`task-runtime.test.js`、`task-notices.test.js`、`resources.test.js` 选取隔离用例。先检查用例的临时目录、网络及进程行为，再在新仓库运行。
- `tests/companion-placement.test.js`、`window-stacking.test.js`、`dashboard-instances.test.js` 使用 `registerHooks` 替换 Electron，能参考其行为断言。原版通过这些模拟测试不能证明 Rust 窗口有效。28 个受版本控制的 `scripts/*.mjs` 含 `_electron`，其中 `desktop-smoke.mjs`、`windows-smoke.mjs` 使用 Playwright 启动 Electron。将桌面断言迁到 Rust 窗口测试，保留前端和后端独立用例。
- 原版与新仓库分别保存上游基线、原样文件清单和平台适配代码。更新上游时先比较依赖变化与接口差异，再重跑隔离用例。不要把已删除模块或原发布更新流程带回新版。

以下只读命令可在原仓库复核入口和引用。模块数量按源码文件计算，Worker 通过 `new URL` 引用的入口也纳入采集依赖，动态拼接的原生插件另列。

```powershell
git rev-parse HEAD
git ls-files 'src/**/*.js' 'src/**/*.cjs' | Measure-Object
git grep -n -E "from 'electron'|require\('electron'\)" a2a5cb5 -- src
git grep -n -E 'dragon://|window\.dragonGirl|webContents|process\.execPath|new Worker|node:sqlite|dragongirl-mouse' a2a5cb5 -- src
git grep -l '_electron' a2a5cb5 -- 'scripts/*.mjs' | Measure-Object
```
