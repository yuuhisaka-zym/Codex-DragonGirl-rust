# 大肥龙 Rust（DragonGirl Desktop Companion）

简体中文 · [English](README_EN.md)

<p align="center">
  <img src="web/assets/characters/codex-dragon-girl.png" width="155" alt="穿着 GPT 白衣的龙娘" />
</p>

<p align="center">
  <a href="https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/tag/v1.0.3"><img alt="Release V1.0.3" src="https://img.shields.io/badge/Release-V1.0.3-8b72d9" /></a>
  <img alt="Windows 10 / 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-587bd8" />
  <img alt="Rust and Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-b07053" />
</p>

**[下载 Windows x64 安装包（V1.0.3，21.4 MiB）](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.3/DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe)** · [更新记录](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases) · [使用指南](docs/Windows.md) · [反馈问题](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/issues)

写代码的时候，龙娘可以坐在 Codex 窗口右下角。轻点一下，查看**剩余额度或任务计时**。需要你回答问题、批准操作时，她身边会出现一封星星信封。想知道今天用了多少 Token，左击托盘图标就能看到账本。

> 当前源码只检查 Rust 版更新，保留 5 套原装服饰，并新增 8 套角色和龙角开关。上方的 V1.0.3 安装包尚未包含这些改动，使用该安装包时请到 [Rust 版发布页](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/latest) 查看新版。

## V1.0.3 更新

- **在输入栏看用量。** 「系统设置 → 外观 → 显示输入栏 Tokens」默认关闭。开启后可在 Codex 输入栏旁看到本轮用量和当前对话的缓存命中率。龙娘只在本机对前台 Codex 窗口取样来定位输入栏，不保存或上传画面。连续采集失败后会暂停，[重新打开对话即可重试](docs/Windows.md#输入栏-tokens)。
- **停止任务时，龙娘会呆住。** 取消气泡和表情照常出现，不再闪白光。正常完成时仍会发光，气泡里的数字和 K、M 等缩写会留在同一行。
- **星星信封与提示音。** 同一条提问或批准请求即使同时出现在微软商店版和普通版 Codex 日志中，也只提醒一次。修复了首次加载较慢时漏播提示音的问题。

## 她能做什么

- **跟随窗口或留在桌面。** 拖动龙娘调整位置，右键可以改变大小或让她回到右下角。透明区域和右侧滚动条仍能点击。
- **看额度，查用量。** 在管理页查看各账户的剩余额度、Token 用量、缓存命中和费用估算。任务结束后，点击当前跟随账户的完成气泡，回到对应的 Codex 窗口。
- **提醒你处理待办。** 星星信封汇总多个 Codex 窗口的请求，点开就能看到对话名称、所属实例和等待时间。关闭提醒后，请回到 Codex 回答或批准。
- **调整气泡与声音。** 气泡可以跟随龙娘缩放，也可以固定为 100%、125% 或 150%。等待回答和批准的两种提示音默认关闭，可在「系统设置 → 声音」分别开启。
- **角色与换装。** 在「陪伴配置 → 角色」里选择 8 套造型，可用左侧「龙角」切换显隐。选「原装」会恢复之前的发型、服饰和瞳色，并固定显示龙角。
- **互动。** 再点一下显示额度的龙娘就能看语录，第三下收起气泡。右键「动作」可预览祈祷、爱心和蛋包饭等表情。

<p align="center">
  <img src="web/assets/characters/dragon-gear/clothes-moonlit-gala.webp" width="88" alt="星月礼服" />
  <img src="web/assets/characters/dragon-gear/clothes-pumpkin-witch.webp" width="88" alt="南瓜小魔女" />
  <img src="web/assets/characters/dragon-gear/clothes-crimson-count.webp" width="88" alt="绯月小伯爵" />
  <img src="web/assets/characters/dragon-gear/clothes-mint-ghost.webp" width="88" alt="薄荷小幽灵" />
</p>

## 下载与安装

| 系统 | 安装包 | 安装方式 |
| --- | --- | --- |
| Windows 10 / 11 x64 | [DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.3/DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe) | 双击运行，为当前用户安装 |

无需 Rust、Node.js 或编译工具。电脑缺少 WebView2 Runtime 时，安装程序会调用微软引导程序联网补装。

**第一次从 Electron 版迁移？** 在安装完成页取消勾选「打开大肥龙和管理页」，先[导入原有设置和账本](docs/Windows.md#从-electron-原版复制数据)，再启动龙娘。

**已经在用 Rust 版？** 从托盘退出旧版，再运行[最新正式版](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/latest)的安装包。升级会沿用设置和账本。从便携版换到安装版，请先把旧版的启动方式改成「手动启动」并保存。[完整升级步骤](docs/Windows.md#从旧版-rust-升级)

<details>
<summary>校验安装包 · SHA-256</summary>

此安装包未做代码签名。在下载目录打开 PowerShell，运行以下命令，将结果与下方校验值或[发布页](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/tag/v1.0.3)核对。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe'
```

```text
5ED0C52A803C9106075E567AA2C225FE4B6759EFE2BB693A276AA9CC817FC1D1
```

</details>

## 第一次使用

1. **登录 Codex。** 龙娘通过本机 Codex CLI 查询额度。首次整理本机历史日志需要一点时间。
2. **双击桌面快捷方式。** 默认跟随 Codex。看不到龙娘时，先让 Codex 窗口回到前台。想让她独立留在桌面，可右击托盘图标，在「窗口选项」中取消「跟随 Codex 窗口」。
3. **左击托盘图标。** 在「用量总览与设置」里查看账本、调整外观。关闭管理页后龙娘仍会运行。要完全退出，请在托盘菜单里选择「退出大肥龙 Rust」。

### 随 Codex 启动

在「系统设置 → 外观」里找到「界面主题」下方的「启动方式」，选好后点「保存设置」。

| 启动方式 | 何时出现 |
| --- | --- |
| 手动启动（默认） | 双击快捷方式时启动 |
| 登录电脑时启动 | 登录 Windows 后自动出现，不弹管理页 |
| 随 Codex 启动 | 打开 Codex 或 ChatGPT 桌面端后出现。单独运行命令行不会触发 |

自动启动且保持跟随时，最后一个桌面实例完全退出约 3 秒后龙娘也会退出。从托盘主动退出后，当前这批实例全部结束前，龙娘不会自动重开。想提前唤回，双击快捷方式即可。

### 普通模式与低内存模式

首次启动默认使用普通模式，开启 GPU 加速。要切换模式，在「系统设置 → 外观 → 运行模式」选择「低内存模式」，保存后点「重启挂件」。两种模式共用同一个 EXE。低内存模式会关闭 GPU 加速，CPU 占用可能增加。

### 数据与更新

| 内容 | 位置 |
| --- | --- |
| 安装目录 | `%LOCALAPPDATA%\Programs\DragonGirl-Rust` |
| 设置与账本 | `%LOCALAPPDATA%\io.github.yuuhisaka-zym.dragongirl-rust` |
| Rust 版安装包 | [GitHub Releases](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/latest) |

安装版和便携版共用数据目录，卸载后仍保留设置与账本。Electron 版单独存放数据。账本根据本机日志整理，费用估算仅供参考。想离线体验，可在程序目录双击 `Offline-Demo.cmd`。

当前源码构建的龙娘只检查 [Rust 版 GitHub Releases](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases) 的正式版。默认启动时检查，成功后每 6 小时复查。发现比本机 Rust 版本更新的正式版时，点击提醒气泡即可阅读发布说明。管理页的「更新日志」也只列出 Rust 版正式发布记录。程序不会自动下载或安装更新。

在「系统设置 → 外观」的「关联实例」下方可关闭「自动检查 Rust 版更新」。右键龙娘或托盘图标，选择「检查 Rust 版更新」即可手动检查。在「声音」中可单独关闭「Rust 版更新提示音」，也可以在「通知与免打扰」中关闭「Rust 版更新提醒」。[查看检查频率和设置说明](docs/Windows.md#rust-版更新提醒)

Rust 版单独发布，当前为 **V1.0.3**。本版使用简体中文界面，提供单龙娘和内置装扮，不含插件模块、多角色切换或自定义图片与音效导入。

## 开发与构建

[`main`](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/main) 包含完整工程。要构建与本次发布对应的版本，请检出 [`v1.0.3`](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/v1.0.3)。在安装了 Rust MSVC 工具链、C++ 生成工具、Windows SDK 和 WebView2 Runtime 的开发机上，用 PowerShell 7 运行以下命令。

```powershell
.\scripts\Build-Installer.ps1 -TestInstall
```

构建完成后，安装包位于 `dist`。详见[开发、打包、测试与发布](docs/Development.md)。

## 素材与致谢

感谢 **Hey、小怪兽** 创作 [GPT 龙娘](https://github.com/InhamiRei/Codex-DragonGirl)。本工程以 [Electron 版](https://github.com/yuuhisaka-zym/Codex-DragonGirl) 为基础，用 Rust 和 Tauri 2 实现 Windows 版，沿用龙娘立绘、装扮和界面设计。

十段可选音效中，有九段来自 MeteorNOX 的 [DeepSeek Balance Whale Widget](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget)。这些音效不适用原项目的 MIT 代码许可，权利归各自权利人。详见[素材来源说明](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/blob/5247dd6813d6e4430728f39ccc63d43cda046022/PROVENANCE.md)和[音效清单](web/src/shared/audio-library.js)。

更新提醒的[风铃声](web/assets/chimes/update.wav)取自 _natiKatz 在 Freesound 发布的 [Wind Chime Gentle.mp3](https://freesound.org/people/_natiKatz/sounds/530603/)，采用 [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)。我们将两段碰铃声放慢，滤去杂音，加入轻微混响，让尾音自然淡出。
