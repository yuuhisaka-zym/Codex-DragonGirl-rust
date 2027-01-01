# 大肥龙 Rust 开发与构建

[返回首页](../README.md) · [安装、使用及数据迁移](Windows.md)

源码和打包脚本均在 `main`。要查看与 V1.0.4 安装包对应的版本，请检出 [v1.0.4](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/v1.0.4)。下文命令均在工程根目录运行。

## 快速开始

打开 PowerShell 7。需要 Windows 10 / 11 x64、Rust MSVC 工具链、MSVC C++ 生成工具、Windows SDK 和 WebView2 Runtime。程序使用 Rust、Tauri 2 和 WebView2。前端资源已备齐，构建主程序和便携包无需 Node.js、npm、前端服务器或上游仓库。

```powershell
cargo build --locked --release --bin dragon-girl-rust
.\target\release\dragon-girl-rust.exe --demo
```

## 制作 Windows 安装包

在 PowerShell 7 中运行以下脚本，生成 `dist/DragonGirl-Rust-Setup-V1.0.4-x64-YYYYMMDD.exe`。首次构建会下载并校验 NSIS 3.13 和微软签名的 WebView2 引导程序，缓存位于 `target/installer-tools`。可用 `-ToolsDir` 指定已有工具缓存，或用 `-Proxy` 指定下载代理。

```powershell
.\scripts\Build-Installer.ps1
```

追加 `-TestInstall` 可在生成正式包之前，用独立的安装目录、快捷方式和临时注册表项验证安装、升级、取消和卸载。测试电脑需已有 WebView2。打包脚本会映射本机用户、工具链和工程目录。若主程序或迁移工具仍含当前用户的目录路径，脚本会停止打包。只有两个 EXE 都已按同样方式构建并通过校验时才使用 `-SkipBuild`。

## 制作和验证便携版

程序嵌入桌宠和管理页资源。以下脚本创建便携目录与 ZIP，并核验内置素材。已构建主程序和 import-legacy 时可加 `-SkipBuild`。

```powershell
.\scripts\Package-Windows.ps1
$zip = Get-ChildItem dist -File -Filter '*.zip' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
.\scripts\Test-Package.ps1 -Archive $zip.FullName -CheckIdle -CheckWave -Cycles 24 -RequireHost -Measure
```

打包验证会解压到 `target` 的新目录，限制子进程 PATH，启动离线集成测试和窗口测试。没有可见的 Codex 窗口时，去掉 `-RequireHost` 和 `-CheckWave`，跳过跟随定位、遮挡和祈祷波纹验收。`-CheckIdle` 检查 31 秒后的窗口回收并记录独立测试实例的渲染进程。`-Cycles` 可附加 1 至 100 轮气泡、菜单销毁与重建。`-Measure` 追加约一分钟的进程树采样。它们会短暂显示新版，避免同时运行多个测试。

## 代码及上游同步

- `src/backend.rs` 直接处理管理页与桌宠请求。`src/accounts`、`src/ledger`、`src/tasks.rs`、`src/api_usage`、`src/remote` 和 `src/settings.rs` 实现原生逻辑。后台线程分别处理账号、账本、API 来源和日志。账号读取按需短暂启动本机原生 Codex CLI。
- `src/*.rs` 管理 Win32 窗口、贴边跟随、透明命中、文件选择、凭据保护和按窗口区分的命令权限。悬浮窗不激活，管理页可正常获得焦点。气泡按需创建，隐藏闲置 30 秒后释放。
- `showComposerUsage` 默认关闭。开启时，`src/composer_usage.rs` 只读解析当前本地对话，`src/ledger/conversation.rs` 在内存中计算本轮用量和对话缓存命中率。用量来自日志。窗口取样只用于定位输入栏。
- `src/composer.rs` 在后台管理采集和重试。`src/composer/sampler.rs` 通过同一 EXE 的独立子进程调用 `PrintWindow`，在本机分析前台 Codex 窗口底部的布局。管道只返回窗口尺寸和定位结果，画面不落盘、不上传。连续失败后暂停，重新打开对话可重试。
- `src/desktop_waits.rs` 合并普通版和微软商店版 Codex 的通知日志，按请求去重。中断和正常完成沿用同一音效事件 `complete`。前端按 `dialogueKind` 区分视觉反馈，`cancelled` 播放「呆住」表情，只有 `complete` 触发完成亮光。
- `web/` 存放随程序嵌入的 WebView2 页面、脚本和素材。打包脚本读取 `web/src/shared/audio-library.js`，校验原有九段音效的来源与哈希，并单独校验第十段音效 `web/assets/chimes/update.wav` 的 SHA-256。更新提醒默认使用这段风铃。随包的 `ASSETS.md` 会列出它的来源、CC0 1.0 声明和剪辑说明。
- 自 V1.0.4 起，自动检查、手动检查及更新日志只使用 [yuuhisaka-zym/Codex-DragonGirl-rust 的正式 Release](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases)。检查时将最新正式版标签与编译时的 `env!("CARGO_PKG_VERSION")` 比较，忽略草稿和预发布版。
- 只有管理页的「一键更新」能启动 `src/updater.rs`。它会重新获取最新正式版，要求恰有一个与版本匹配的 `DragonGirl-Rust-Setup-V<版本号>-x64-YYYYMMDD.exe`，并验证 GitHub 的 `assets[].digest` 和字节数。缺少 SHA-256 时仅允许手动下载。校验依赖 GitHub 发布源，不能代替发布者数字签名。
- 后续安装包需保留 `scripts/OneClick.nsh` 的握手协议。安装程序先解压、获取更新锁并发出 ready。挂件完成待写设置后发出 go，安装程序等待原进程退出再提交。使用 `-TestInstall` 验证隔离安装、错误版本拒绝、等待退出、回滚及安装后的挂件和管理页重启。使用 `Test-Package.ps1 -Archive <ZIP路径> -CheckLocalChime` 验证独立用户音频。
- `startupUpdateReminder`、`updateNotifications` 和 `updateSound` 分别控制 Rust 版自动检查、提醒和提示音，默认开启。会话内按版本去重，免打扰时只保留最新结果。集成测试通过离线版本数据验证补报、点击气泡打开缓存说明和同版本去重。「Rust 版更新」的事件键为 `update`。

以下可选工具使用 Node.js 读取单独的上游源码目录，检查原版接口及界面资源。仓库不再保存原版后端副本。接口清单基于 1.10.4，当前界面含后续移植和 Rust 版专用设置。对照新版上游时会有差异，请逐项核对，直接重新生成会覆盖本地界面改动。

```powershell
node scripts/audit-ipc.cjs ../Codex-DragonGirl --check
node scripts/build-dashboard.mjs ../Codex-DragonGirl --check
node scripts/build-pet.mjs ../Codex-DragonGirl --check
```

## 回归测试

```powershell
cargo fmt --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release
cargo run --locked --release --bin check-backend
cargo build --locked --release --bin dragon-girl-rust
.\scripts\Test-Window.ps1 -RequireHost
.\scripts\Test-Transparency.ps1 -Executable .\target\release\dragon-girl-rust.exe
.\scripts\Test-Transparency.ps1 -Executable .\target\release\dragon-girl-rust.exe -Software
```

可选的 `-CheckWave` 需要可见的 Codex 窗口。测试使用独立数据，会显示一次完整的 8 秒祈祷波纹，并检查第二次播放能否中断和回收。

要复测切换窗口时龙娘消失的问题，保留一个跟随 Codex 的 Rust 挂件，运行 `.\scripts\Test-FollowActivation.ps1 -WaitSeconds 30`，再切回 Codex。脚本会打开一个临时窗口，反复最小化和恢复，检查挂件中心的点击目标及置顶状态。

原生后端测试直接使用 Cargo。默认探针在临时目录验证合成账号额度、日志入库和 SQLite 备份恢复。追加 `-- --copy <Rust 数据目录下的 backend> --verify-scan` 可在临时副本上再执行两轮真实日志扫描。可选的 `cargo test --release --locked --lib benchmark_incremental_scan -- --ignored --nocapture` 使用模拟数据复测增量扫描。

以下两个可选测试需要本机数据。前者查询当前 Codex 账号的实时额度，后者读取近期任务记录。

```powershell
cargo test --release --locked --test native_account -- --ignored --nocapture
cargo test --release --locked --bin dragon-girl-rust current_history -- --ignored --nocapture
```

### 可选的前端测试

`node --test "tests/*.test.js"` 直接测试 `web/` 内的界面模块，覆盖气泡、角色、表情、动画调度、账本筛选和用量显示。可用 Node.js 24 运行，无需安装 npm 包。

以下浏览器测试另需 Playwright 和 Chromium。可用 `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH` 指定已有浏览器。管理页测试读取 `src/default-settings.json`，在浏览器内模拟 Tauri 消息。真实的 Rust 与 WebView2 交互由 `Test-Package.ps1` 验证。

```powershell
node tests/frontend.cjs
node tests/dashboard.cjs
node tests/tap-cycle.cjs
node tests/prayer-wave.cjs
node tests/frame-pacing.cjs
```

`node tests/frontend.cjs` 在 100%、125%、150%、200% 四档缩放下检查正常完成、手动停止、再次完成时的表情和亮光，并测量气泡内数值与中文标签的实际换行情况。`node --test tests/update-audio.test.js` 可单独检查慢解码、播放优先级和静音。

`node tests/draw-animation.cjs ../Codex-DragonGirl` 和 `node tests/render-efficiency.cjs ../Codex-DragonGirl` 还需要单独的上游渲染模块，用于逐像素对照。

## 窗口诊断与测量

托盘启用「记录窗口诊断」，复现后关闭。在 `%LOCALAPPDATA%\io.github.yuuhisaka-zym.dragongirl-rust` 查看 `window.jsonl`。周期日志默认关闭，约 2 MB 时轮换。只记录窗口状态、坐标和句柄。测试分别写入 `probe.jsonl`、`sample.jsonl` 和 `integration.json`。

| 日志 | 含义 |
|---|---|
| `follow=true` 且 `host=null` | 宿主不可见、最小化、禁用或识别失败 |
| `bounds` 和 `inputBounds` 不同 | 先确认窗口和输入区是否同步 |
| `centerInRegion=true` 且 `centerWindow` 不等于 `input` | 对照前台、遮挡窗口和层级 |
| `guard>0` | 为右侧滚动条保留的物理像素数 |
| `centerWindow=input` 但无反馈 | 排查拖动判定和前端事件 |

按应用根进程 PID 运行 `.\scripts\Measure-Pet.ps1 -RootPid 1234 -Samples 15 -IntervalSeconds 2 -Summary`。CPU 用全机逻辑处理器归一化。内存分别统计专用工作集和专用提交。保留 `-Summary` 并加 `-Breakdown` 可按主进程、渲染进程、GPU 等角色查看明细，去掉 `-Summary` 可导出逐次数据。短时采样可能漏计已退出的短进程。

## 发版检查

1. 核对 `Cargo.toml`、`Cargo.lock`、`tauri.conf.json` 和 Windows 文件属性中的版本。更新首页、英文说明和 [Windows 指南](Windows.md)。后者会作为安装目录里的 `README.md` 随包分发。
2. 运行回归检查和 `.\scripts\Build-Installer.ps1 -TestInstall`。确认文件名包含本地构建日期，记录最终安装包的大小和 SHA-256。若重新打包，重新计算校验值。
3. 将经过验证的工程提交到 `main`，用带注释的 `v<版本号>` 标签标记正式提交。将 Windows 安装包上传到 GitHub Release 草稿，核对附件名称、大小和 GitHub 返回的 `digest` 与本地 SHA-256 一致后再发布正式版。
4. 核实最新正式版、标签、首页直达链接和安装包一致。从公开直链回下载安装包，核对 SHA-256。校验清单与测试日志保留在本地，发布说明中列出安装包的校验值。

## 历史工程记录

以下记录描述各次测试时的工程状态。当前功能和使用方式见 [Windows 指南](Windows.md)。

[WebView2 渲染优化与实测](webview-performance-20261225.md) · [后台与桌面优化记录](optimization-20261225.md) · [此前验收记录及限制](validation.md) · [Electron 依赖审查](electron-audit.md) · [原版 IPC 接口清单](ipc-contract.md)
