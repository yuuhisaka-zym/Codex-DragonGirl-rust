# 大肥龙 Rust（DragonGirl Desktop Companion）

简体中文 · [English](README_EN.md)

<p align="center">
  <img src="web/assets/characters/codex-dragon-girl.png" width="155" alt="穿着 GPT 白衣的龙娘" />
</p>

<p align="center">
  <a href="https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/tag/v1.0.4"><img alt="Release V1.0.4" src="https://img.shields.io/badge/Release-V1.0.4-8b72d9" /></a>
  <img alt="Windows 10 / 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-587bd8" />
  <img alt="Rust and Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-b07053" />
</p>

**[下载 Windows x64 安装包（V1.0.4，21.1 MiB）](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.4/DragonGirl-Rust-Setup-V1.0.4-x64-20270101.exe)** · [更新记录](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases) · [使用指南](docs/Windows.md) · [反馈问题](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/issues)

写代码的时候，龙娘可以坐在 Codex 窗口右下角。轻点一下，查看**剩余额度或任务计时**。需要你回答问题、批准操作时，她身边会出现一封星星信封。想知道今天用了多少 Token，左击托盘图标就能看到账本。

> **还在用 V1.0.3 或更早版本？** 请先从托盘退出旧版，手动安装一次 V1.0.4。以后有新正式版时，就能在挂件里一键升级。便携版仍需手动更新。

## V1.0.4 更新

- **一键更新。** 点击「叮~叮！有新版本哟！」气泡阅读发布说明。保存管理页里的修改后，点击「一键更新」。挂件会自动下载并校验安装包，等安装程序准备好再退出。安装完成后，龙娘和管理页会重新打开。
- **保留个人设置。** 新版本首次启动会备份已有配置，沿用你的装扮、解锁进度、音量和免打扰时段。[个人更新提示音](docs/Windows.md#从旧版-rust-升级)可以独立保存在用户目录。
- **8 套角色造型。** 在「陪伴配置 → 角色」中选择 Gemini、Claude、大肥鱼、KIMI、千问、GLM、Grok 或 MiniMax。另有一位隐藏角色等你发现。
- **眨眼和祈祷动画。** 修复闭眼时的残线和刘海遮挡。普通祈祷只做合掌动作，「祈祷式编程」保留手心紫光和粒子效果。

<p align="center">
  <img src="web/assets/characters/roles/gemini-icon.webp" width="74" alt="Gemini" title="Gemini" />
  <img src="web/assets/characters/roles/claude-icon.webp" width="74" alt="Claude" title="Claude" />
  <img src="web/assets/characters/roles/whale-icon.webp" width="74" alt="大肥鱼" title="大肥鱼" />
  <img src="web/assets/characters/roles/zimi-icon.webp" width="74" alt="KIMI" title="KIMI" />
  <img src="web/assets/characters/roles/qwen-icon.webp" width="74" alt="千问" title="千问" />
  <img src="web/assets/characters/roles/glm-icon.webp" width="74" alt="GLM" title="GLM" />
  <img src="web/assets/characters/roles/grok-icon.webp" width="74" alt="Grok" title="Grok" />
  <img src="web/assets/characters/roles/minimax-icon.webp" width="74" alt="MiniMax" title="MiniMax" />
</p>

## 她能做什么

- **跟随窗口或留在桌面。** 拖动龙娘调整位置，右键可以改变大小或让她回到右下角。透明区域和右侧滚动条仍能点击。
- **看额度，查用量。** 在管理页查看各账户的剩余额度、Token 用量、缓存命中和费用估算。任务结束后，点击当前跟随账户的完成气泡，回到对应的 Codex 窗口。
- **在输入栏看用量。** 开启「系统设置 → 外观 → 显示输入栏 Tokens」后，可查看本轮用量和当前对话的缓存命中率。[了解窗口取样和隐私](docs/Windows.md#输入栏-tokens)
- **提醒你处理待办。** 星星信封汇总多个 Codex 窗口的请求，点开就能看到对话名称、所属实例和等待时间。关闭提醒后，请回到 Codex 回答或批准。
- **调整气泡与声音。** 气泡可以跟随龙娘缩放，也可以固定为 100%、125% 或 150%。等待回答和批准的两种提示音默认关闭，可在「系统设置 → 声音」分别开启。
- **角色与换装。** 新角色各有固定服饰，可用「龙角」切换显隐。选「原装」会恢复之前的搭配，并固定显示龙角。原装支持 4 种发型、5 套服饰和自选瞳色。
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
| Windows 10 / 11 x64 | [DragonGirl-Rust-Setup-V1.0.4-x64-20270101.exe](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.4/DragonGirl-Rust-Setup-V1.0.4-x64-20270101.exe) | 双击运行，为当前用户安装 |

无需 Rust、Node.js 或编译工具。电脑缺少 WebView2 Runtime 时，安装程序会调用微软引导程序联网补装。

**第一次从 Electron 版迁移？** 在安装完成页取消勾选「打开大肥龙和管理页」，先[导入原有设置和账本](docs/Windows.md#从-electron-原版复制数据)，再启动龙娘。

**手动升级 Rust 版。** 从托盘退出旧版，再运行[最新正式版](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/latest)的安装包。升级会沿用设置和账本。从便携版换到安装版，请先把旧版的启动方式改成「手动启动」并保存。[完整升级步骤](docs/Windows.md#从旧版-rust-升级)

<details>
<summary>校验安装包 · SHA-256</summary>

此安装包未做代码签名。在下载目录打开 PowerShell，运行以下命令，将结果与下方校验值或[发布页](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/tag/v1.0.4)核对。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\DragonGirl-Rust-Setup-V1.0.4-x64-20270101.exe'
```

```text
C0EB8BA225C38FCD4B2760C0C89A3AB11618E567FB31C00B0FDE5F81DE04B9C7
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

从 V1.0.4 起，龙娘只检查 [Rust 版 GitHub Releases](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases) 的正式版。默认启动时检查，成功后每 6 小时复查。点击提醒气泡即可阅读发布说明。

自动检查只获取版本信息和发布说明。点「一键更新」后才会下载安装包，并核对文件大小和 GitHub 提供的 SHA-256。下载中断、版本变化或校验失败时，当前挂件继续运行。可稍后重试或按[升级步骤](docs/Windows.md#从旧版-rust-升级)手动安装。

在「系统设置 → 外观」的「关联实例」下方可关闭「自动检查 Rust 版更新」。右键龙娘或托盘图标，选择「检查 Rust 版更新」即可手动检查。在「声音」中可单独关闭「Rust 版更新提示音」，也可以在「通知与免打扰」中关闭「Rust 版更新提醒」。[查看检查频率和设置说明](docs/Windows.md#rust-版更新提醒)

Rust 版单独发布，使用简体中文界面。桌面上一次显示一位角色，支持切换内置造型，未引入 Electron 插件模块。

## 开发与构建

[`main`](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/main) 包含完整工程。要构建与本次发布对应的版本，请检出 [`v1.0.4`](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/v1.0.4)。在安装了 Rust MSVC 工具链、C++ 生成工具、Windows SDK 和 WebView2 Runtime 的开发机上，用 PowerShell 7 运行以下命令。

```powershell
.\scripts\Build-Installer.ps1 -TestInstall
```

构建完成后，安装包位于 `dist`。详见[开发、打包、测试与发布](docs/Development.md)。

## 素材与致谢

感谢 **Hey、小怪兽** 创作 [GPT 龙娘](https://github.com/InhamiRei/Codex-DragonGirl)。本工程以 [Electron 版](https://github.com/yuuhisaka-zym/Codex-DragonGirl) 为基础，用 Rust 和 Tauri 2 实现 Windows 版，沿用龙娘立绘、装扮和界面设计。

十段可选音效中，有九段来自 MeteorNOX 的 [DeepSeek Balance Whale Widget](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget)。这些音效不适用原项目的 MIT 代码许可，权利归各自权利人。详见[素材来源说明](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/blob/5247dd6813d6e4430728f39ccc63d43cda046022/PROVENANCE.md)和[音效清单](web/src/shared/audio-library.js)。

更新提醒的[风铃声](web/assets/chimes/update.wav)取自 _natiKatz 在 Freesound 发布的 [Wind Chime Gentle.mp3](https://freesound.org/people/_natiKatz/sounds/530603/)，采用 [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)。我们将两段碰铃声放慢，滤去杂音，加入轻微混响，让尾音自然淡出。
