# 大肥龙 Rust（DragonGirl Desktop Companion）

简体中文 · [English](README_EN.md)

<p align="center">
  <img src="web/assets/characters/codex-dragon-girl.png" width="155" alt="穿着 GPT 白衣的龙娘" />
</p>

<p align="center">
  <a href="https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/tag/v1.0.1"><img alt="Release V1.0.1" src="https://img.shields.io/badge/Release-V1.0.1-8b72d9" /></a>
  <img alt="Windows 10 / 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-587bd8" />
  <img alt="Rust and Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-b07053" />
</p>

**[下载 Windows x64 安装包（V1.0.1，21.2 MiB）](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.1/DragonGirl-Rust-Setup-V1.0.1-x64-20261227.exe)** · [更新记录](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases) · [使用指南](docs/Windows.md) · [反馈问题](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/issues)

写代码的时候，龙娘可以坐在 Codex 窗口右下角。轻点一下，查看**剩余额度或任务计时**。需要你回答问题、批准操作时，她身边会出现一封星星信封。想知道今天用了多少 Token，左击托盘图标就能看到账本。

## V1.0.1 更新

- **星星信封不再漏掉前台提问。** 在本机 Codex 主对话里，即使没有弹出桌面通知，龙娘也能识别已受理的异步提问。同一张提问卡只计一次，回答后自动清除提醒。
- **未回答时少响一声。** 如果龙娘已经发出等待回答提示音，这轮任务结束时问题仍未回答，就只显示完成气泡和表情。回答后正常完成的任务和其他对话仍按设置播放完成音。

想只听大肥龙的提示音？在 Codex 的「设置 → 通知」里把「通知提示音」设为「无」，再到大肥龙的「系统设置 → 声音」开启所需提示音。安装程序不会改动 Codex 的通知设置。

## 她能做什么

- **跟随窗口或留在桌面。** 拖动龙娘调整位置，右键可以改变大小或让她回到右下角。透明区域和右侧滚动条仍能点击。
- **看额度，查用量。** 在管理页查看各账户的剩余额度、Token 用量、缓存命中和费用估算。任务结束后，点击当前跟随账户的完成气泡，回到对应的 Codex 窗口。
- **提醒你处理待办。** 星星信封汇总多个 Codex 窗口的请求，点开就能看到对话名称、所属实例和等待时间。关闭提醒后，请回到 Codex 回答或批准。
- **调整气泡与声音。** 气泡可以跟随龙娘缩放，也可以固定为 100%、125% 或 150%。等待回答和批准的两种提示音默认关闭，可在「系统设置 → 声音」分别开启。
- **换装与互动。** 在「陪伴配置」里搭配 6 种发型、11 套服饰和瞳色。再点一下显示额度的龙娘就能看语录，第三下收起气泡。右键「动作」可预览祈祷、爱心和蛋包饭等表情。

<p align="center">
  <img src="web/assets/characters/dragon-gear/clothes-moonlit-gala.webp" width="88" alt="星月礼服" />
  <img src="web/assets/characters/dragon-gear/clothes-milk-lamb.webp" width="88" alt="小羊装扮" />
  <img src="web/assets/characters/dragon-gear/clothes-gingerbread-baker.webp" width="88" alt="姜饼装扮" />
  <img src="web/assets/characters/dragon-gear/clothes-plump-fish.webp" width="88" alt="小鱼装扮" />
</p>

## 下载与安装

| 系统 | 安装包 | 安装方式 |
| --- | --- | --- |
| Windows 10 / 11 x64 | [DragonGirl-Rust-Setup-V1.0.1-x64-20261227.exe](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.1/DragonGirl-Rust-Setup-V1.0.1-x64-20261227.exe) | 双击运行，为当前用户安装 |

无需 Rust、Node.js 或编译工具。电脑缺少 WebView2 Runtime 时，安装程序会调用微软引导程序联网补装。

**第一次从 Electron 版迁移？** 在安装完成页取消勾选「打开大肥龙和管理页」，先[导入原有设置和账本](docs/Windows.md#从-electron-原版复制数据)，再启动龙娘。

**已经在用 Rust 版？** 从托盘退出旧版，再运行[最新正式版](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/latest)的安装包。升级会沿用设置和账本。从便携版换到安装版，请先把旧版的启动方式改成「手动启动」并保存。[完整升级步骤](docs/Windows.md#从旧版-rust-升级)

<details>
<summary>校验安装包 · SHA-256</summary>

此安装包未做代码签名。在下载目录打开 PowerShell，运行以下命令，将结果与下方校验值或[发布页](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/tag/v1.0.1)核对。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\DragonGirl-Rust-Setup-V1.0.1-x64-20261227.exe'
```

```text
09A5826356D8F4F846C27F7BCAD2FC21059BCF2A168EC465293DF2CD0211FBE0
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

菜单里的「检查上游更新」显示原项目的发布说明，上游基线为 `1.10.5`。Rust 版单独发布，当前为 **V1.0.1**。本版使用简体中文界面，提供单龙娘和内置装扮，不含插件模块、多角色切换或自定义图片与音效导入。

## 开发与构建

[`main`](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/main) 包含完整工程。要构建与本次发布对应的版本，请检出 [`v1.0.1`](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/v1.0.1)。在安装了 Rust MSVC 工具链、C++ 生成工具、Windows SDK 和 WebView2 Runtime 的开发机上，用 PowerShell 7 运行以下命令。

```powershell
.\scripts\Build-Installer.ps1 -TestInstall
```

构建完成后，安装包位于 `dist`。详见[开发、打包、测试与发布](docs/Development.md)。

## 素材与致谢

感谢 **Hey、小怪兽** 创作 [GPT 龙娘](https://github.com/InhamiRei/Codex-DragonGirl)。本工程以 [Electron 版](https://github.com/yuuhisaka-zym/Codex-DragonGirl) 为基础，用 Rust 和 Tauri 2 实现 Windows 版，沿用龙娘立绘、装扮和界面设计。

九段内置音效来自 MeteorNOX 的 [DeepSeek Balance Whale Widget](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget)。音效不适用原项目的 MIT 代码许可，权利归各自权利人。详见[素材来源说明](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/blob/5247dd6813d6e4430728f39ccc63d43cda046022/PROVENANCE.md)和[音效清单](web/src/shared/audio-library.js)。
