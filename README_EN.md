# DragonGirl Rust (V1.0.3)

[简体中文](README.md) · English

<p align="center">
  <img src="web/assets/characters/codex-dragon-girl.png" width="155" alt="DragonGirl in her default white outfit" />
</p>

<p align="center">
  <a href="https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/tag/v1.0.3"><img alt="Release V1.0.3" src="https://img.shields.io/badge/Release-V1.0.3-8b72d9" /></a>
  <img alt="Windows 10 / 11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-587bd8" />
  <img alt="Rust and Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-b07053" />
</p>

DragonGirl sits in the corner of your Codex window. Click her to check your **remaining quota or task timer**. When Codex needs an answer or approval, a small envelope appears beside her. Click the tray icon to see today’s token usage.

**[Download for Windows x64 (V1.0.3, 21.4 MiB)](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.3/DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe)** · [Latest release](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/latest) · [Release history](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases) · [Report an issue](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/issues)

The app runs on **Windows 10 and 11 x64**. Its interface is in **Simplified Chinese**. This guide includes the labels you’ll see on screen.

> The current source checks only DragonGirl Rust releases and includes five outfits, eight character looks and a horn visibility switch. The V1.0.3 installer above predates these changes. If you use that installer, check the [Rust release page](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/latest) for updates.

## What’s new in V1.0.3

- **Check usage beside the Codex input box.** Turn on **系统设置 → 外观 → 显示输入栏 Tokens** (Settings → Appearance → Show composer tokens) to see this turn’s token count and the conversation’s cache hit rate. This option is off by default. DragonGirl samples the foreground Codex window locally to locate the input box. It never saves or uploads those images. If repeated capture failures pause the counter, reopen the conversation to retry.
- **Stopping a task keeps the dazed expression and bubble.** Only a normally completed task triggers the glow. The completion bubble keeps compact numbers such as 128.7M on one line.
- **One reminder per request.** DragonGirl recognizes questions and approval requests from the Microsoft Store edition of Codex and filters out duplicates across log files. The first alert now plays even when the sound takes a while to load.

## What she can do

- Drag DragonGirl to a new spot, resize her, or keep her on the desktop independently of Codex. Clicks pass through transparent areas.
- In **陪伴配置** (Companion setup), open **角色** (Character) to choose one of eight looks. Use **龙角** (Horns) to show or hide the horns for these looks. **原装** (Original) restores your hairstyle, outfit and eye color and always shows the horns.
- Compare account quotas, token counts, cache hits, and estimated API costs in the dashboard.
- Open the envelope to see pending requests across Codex windows and how long each has been waiting. Dismissing a reminder only clears it locally. Answer or approve in Codex.

<p align="center">
  <img src="web/assets/characters/dragon-gear/clothes-moonlit-gala.webp" width="88" alt="Moonlit gala dress" />
  <img src="web/assets/characters/dragon-gear/clothes-pumpkin-witch.webp" width="88" alt="Little Pumpkin Witch" />
  <img src="web/assets/characters/dragon-gear/clothes-crimson-count.webp" width="88" alt="Crimson Moon Count" />
  <img src="web/assets/characters/dragon-gear/clothes-mint-ghost.webp" width="88" alt="Little Mint Ghost" />
</p>

## Download and install

**Upgrading?** If you’re switching from a portable build with automatic startup enabled, select **手动启动** (Manual) and save in the old copy. Quit DragonGirl from the tray before installing.

Download [DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases/download/v1.0.3/DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe). The installer is unsigned. You don’t need Rust or Node.js.

<details>
<summary>Verify the installer’s SHA-256 hash</summary>

Run this command in PowerShell from the download folder and compare the result with the SHA-256 value below.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\DragonGirl-Rust-Setup-V1.0.3-x64-20261229.exe'
```

```text
5ED0C52A803C9106075E567AA2C225FE4B6759EFE2BB693A276AA9CC817FC1D1
```

</details>

Run the installer. It sets up DragonGirl for the current user in `%LOCALAPPDATA%\Programs\DragonGirl-Rust`. If WebView2 Runtime is missing, Microsoft’s installer downloads it over the internet.

**Migrating from the Electron edition?** On the final screen, uncheck **打开大肥龙和管理页** (Launch DragonGirl and the dashboard). Import your data before the first normal launch. For a fresh start, leave the box checked.

<details>
<summary>Import settings and usage history from the Electron edition</summary>

Quit both apps and back up your Electron data. If `%LOCALAPPDATA%\io.github.yuuhisaka-zym.dragongirl-rust\backend` already exists, keep your existing Rust data and skip the import.

Open PowerShell in the Rust installation folder. Replace the example path with the full path to your Electron backup.

```powershell
$base = Join-Path $env:LOCALAPPDATA 'io.github.yuuhisaka-zym.dragongirl-rust'
New-Item -ItemType Directory -Force -Path $base | Out-Null
.\import-legacy.exe --from 'D:\Electron-backup' --to (Join-Path $base 'backend')
```

Start DragonGirl after the import finishes. Reconfigure API credentials and startup preferences separately. See the [migration guide](docs/Windows.md#从-electron-原版复制数据) (Chinese).

</details>

## First use

Sign in to Codex. Use the desktop shortcut to launch DragonGirl or the Start menu shortcut to open the dashboard. If she’s hidden, bring Codex into view or right-click the tray icon and uncheck **窗口选项 → 跟随 Codex 窗口** (Window options → Follow Codex).

| Action | Result |
| --- | --- |
| Click DragonGirl | Show quota or the task timer. Click again for a quote, then once more to dismiss it. |
| Right-click DragonGirl or the tray icon | Open the menu. Choose **大小** for size or **动作** to preview expressions. |
| Left-click the tray icon | Open **用量总览与设置** (Usage and settings). Closing the dashboard leaves the companion running. |
| Choose **退出大肥龙 Rust** from the menu | Quit the app. |

In **系统设置 → 气泡** (Settings → Bubbles), let bubbles scale with DragonGirl or choose 100%, 125%, or 150%. Under **声音** (Sound), enable **等待回答提示音** for questions or **等待批准提示音** for approvals. Both sounds are off by default.

### Startup and rendering

Open **系统设置 → 外观** (Settings → Appearance). Under **启动方式** (Startup), choose an option and click **保存设置** (Save settings).

| Option | Behavior |
| --- | --- |
| 手动启动 | Start manually. This is the default. |
| 登录电脑时启动 | Start quietly when you sign in to Windows. |
| 随 Codex 启动 | Wait for the Codex or ChatGPT desktop app, then start quietly. Launching the CLI alone won’t trigger it. |

If DragonGirl started with Codex in follow mode, she exits about three seconds after the last Codex or ChatGPT desktop app quits. Opening the dashboard manually or choosing **独立桌面** (Standalone desktop) keeps her running.

Under **运行模式** (Rendering), **普通模式** enables GPU acceleration by default. **低内存模式** disables it and may trade lower memory use for more CPU time. Save, then click **重启挂件** (Restart companion) or wait until the next launch.

## User data and updates

The installed and portable Rust builds share settings and the SQLite ledger in `%LOCALAPPDATA%\io.github.yuuhisaka-zym.dragongirl-rust`. Upgrading or uninstalling preserves these files. The Electron edition uses a separate folder.

DragonGirl checks quotas through the local Codex CLI. Usage totals come from local logs, so missing history can cause them to differ from your provider’s bill. To try the app with temporary sample data, run `Offline-Demo.cmd` from the program folder.

Builds from the current source check [DragonGirl Rust releases](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases) at startup and every six hours after a successful check. If the latest stable release is newer than your installed Rust version, click the reminder bubble to read its release notes. The dashboard’s **更新日志** (Changelog) lists only stable Rust releases. DragonGirl never downloads or installs updates automatically.

Under **系统设置 → 外观** (Settings → Appearance), **自动检查 Rust 版更新** controls automatic checks. To check manually, right-click DragonGirl or the tray icon and select **检查 Rust 版更新**. Under **声音** (Sound), turn off **Rust 版更新提示音** to mute the cue, or open **通知与免打扰** (Notifications and quiet hours) and turn off **Rust 版更新提醒** to disable both the bubble and the cue.

## Development

Find the source on [`main`](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/main) or use the [`v1.0.3` tag](https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/tree/v1.0.3) for this release. See the [development guide](docs/Development.md) (Chinese) for build instructions, packaging, and tests.

## Credits

The character artwork and interface are adapted from [Codex-DragonGirl](https://github.com/InhamiRei/Codex-DragonGirl) by Hey、小怪兽.

Nine of the ten selectable sound effects come from [DeepSeek Balance Whale Widget](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget) by MeteorNOX. The project’s MIT code license excludes those sounds. Rights remain with the respective owners. See the [original provenance notice](https://github.com/MeteorNOX/DeepSeek-Balance-Whale-Widget/blob/5247dd6813d6e4430728f39ccc63d43cda046022/PROVENANCE.md) and [sound manifest](web/src/shared/audio-library.js).

The [update chime](web/assets/chimes/update.wav) uses _natiKatz’s [Wind Chime Gentle.mp3](https://freesound.org/people/_natiKatz/sounds/530603/) from Freesound, released under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). We slowed and filtered two short excerpts and added light reverb and a gentle fade.
