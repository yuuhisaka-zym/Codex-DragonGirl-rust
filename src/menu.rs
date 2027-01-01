//! The painted popup and the native fallback share one command tree.
//! Neither modal message loop may hold a borrow of Desktop.
mod paint;
mod popup;
use crate::{native, views, Desktop};
use serde_json::{json, Value};
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, Emitter,
};
use windows::{
    core::{w, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::*,
    },
};

pub const TRAY_MENU: u32 = WM_APP + 31;
const DASHBOARD: u32 = 1;
const REFRESH: u32 = 2;
const PRAY: u32 = 3;
const SHOW: u32 = 4;
const CHAT: u32 = 5;
const RESET: u32 = 6;
const FOLLOW: u32 = 7;
const TOP: u32 = 8;
const DIAGNOSTICS: u32 = 9;
const QUIT: u32 = 10;
pub(crate) const CHECK_RUST_RELEASE: u32 = 11;
const PREVIEW: u32 = 20;
pub const SIZE: u32 = 40;
const ACTIONS: [(&str, &str); 7] = [
    ("发光", "happy"),
    ("哭泣", "sad"),
    ("祈祷", "prayer"),
    ("爱心", "heart"),
    ("呆住", "white-eyes"),
    ("晕晕", "spiral-eyes"),
    ("蛋包饭", "omurice"),
];
pub const SIZES: [(&str, u32); 6] = [
    ("迷你 · 50%", 50),
    ("轻巧 · 60%", 60),
    ("小巧 · 75%", 75),
    ("标准 · 100%", 100),
    ("稍大 · 125%", 125),
    ("大号 · 150%", 150),
];

pub struct Controls {
    pub tracking: bool,
    title: String,
    pub scale: f64,
    expressions: bool,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            tracking: false,
            title: "龙娘".into(),
            scale: 1.,
            expressions: true,
        }
    }
}

impl Controls {
    pub fn new(app: &App) -> tauri::Result<Self> {
        TrayIconBuilder::with_id("pet")
            .icon(
                app.default_window_icon()
                    .expect("missing bundled icon")
                    .clone(),
            )
            .tooltip("大肥龙 · Rust · 左键打开设置，右键打开菜单")
            .show_menu_on_left_click(false)
            .on_tray_icon_event(|tray, event| {
                let TrayIconEvent::Click {
                    position,
                    button,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                else {
                    return;
                };
                let app = tray.app_handle();
                match button {
                    MouseButton::Left => views::dashboard(app, false),
                    MouseButton::Right => {
                        let _ = app.run_on_main_thread(move || {
                            native::edit(|d| {
                                post_tray(
                                    d.input.hwnd,
                                    [position.x.round() as i32, position.y.round() as i32],
                                );
                            })
                        });
                    }
                    _ => {}
                }
            })
            .build(app)?;
        Ok(Self::default())
    }

    pub fn update(&mut self, state: &Value) {
        self.title = state["title"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("龙娘")
            .chars()
            .filter(|c| !c.is_control())
            .take(36)
            .collect();
        self.scale = state["scale"].as_f64().unwrap_or(1.).clamp(0.5, 1.5);
        self.expressions = state["expressions"].as_bool().unwrap_or(true);
    }

    fn build(&self, visible: bool, follow: bool, top: bool, diagnostics: bool) -> Result<Popup> {
        let menu = Popup::new()?;
        menu.item(
            0,
            &format!("{} · 大肥龙 Rust", self.title.replace('&', "&&")),
            MF_GRAYED,
        )?;
        menu.item(DASHBOARD, "用量总览与设置…", MF_STRING)?;
        menu.item(REFRESH, "刷新全部账户", MF_STRING)?;
        menu.divider()?;
        menu.item(PRAY, "祈祷式编程", MF_STRING)?;
        menu.item(
            SHOW,
            if visible {
                "暂时收起"
            } else {
                "叫出龙娘"
            },
            MF_STRING,
        )?;
        menu.item(CHAT, "说句话", MF_STRING)?;
        let actions = Popup::new()?;
        for (i, (label, _)) in ACTIONS.iter().enumerate() {
            actions.item(PREVIEW + i as u32, label, MF_STRING)?;
        }
        menu.submenu("动作", actions, self.expressions)?;
        let sizes = Popup::new()?;
        for (i, (label, _)) in SIZES.iter().enumerate() {
            sizes.item(SIZE + i as u32, label, MF_STRING)?;
        }
        if let Some(i) = SIZES
            .iter()
            .position(|(_, pct)| (self.scale * 100. - *pct as f64).abs() < 0.001)
        {
            unsafe {
                CheckMenuRadioItem(
                    sizes.0,
                    SIZE,
                    SIZE + SIZES.len() as u32 - 1,
                    SIZE + i as u32,
                    MF_BYCOMMAND.0,
                )?;
            }
        }
        menu.submenu("大小", sizes, true)?;
        menu.item(RESET, "回到右下角", MF_STRING)?;
        let options = Popup::new()?;
        let checked = |on| if on { MF_CHECKED } else { MF_UNCHECKED };
        options.item(FOLLOW, "跟随 Codex 窗口", checked(follow))?;
        options.item(
            TOP,
            "桌面模式置顶",
            if follow { MF_GRAYED } else { checked(top) },
        )?;
        options.divider()?;
        options.item(DIAGNOSTICS, "记录窗口诊断", checked(diagnostics))?;
        menu.submenu("窗口选项", options, true)?;
        menu.divider()?;
        menu.item(
            CHECK_RUST_RELEASE,
            concat!("检查 Rust 版更新 · v", env!("CARGO_PKG_VERSION")),
            MF_STRING,
        )?;
        menu.item(QUIT, "退出大肥龙 Rust", MF_STRING)?;
        Ok(menu)
    }
}

struct Popup(HMENU);

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

impl Popup {
    fn new() -> Result<Self> {
        unsafe { CreatePopupMenu().map(Self) }
    }
    fn divider(&self) -> Result<()> {
        unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, PCWSTR::null()) }
    }
    fn item(&self, id: u32, label: &str, flags: MENU_ITEM_FLAGS) -> Result<()> {
        unsafe { AppendMenuW(self.0, flags, id as usize, &HSTRING::from(label)) }
    }
    fn submenu(&self, title: &str, child: Popup, enabled: bool) -> Result<()> {
        let flags = if enabled {
            MF_POPUP
        } else {
            MF_POPUP | MF_GRAYED
        };
        unsafe {
            AppendMenuW(self.0, flags, child.0 .0 as usize, &HSTRING::from(title))?;
        }
        // DestroyMenu on the parent owns all attached submenus.
        std::mem::forget(child);
        Ok(())
    }

    fn track(&self, [x, y]: [i32; 2], tray: bool, testing: bool) -> Result<u32> {
        unsafe {
            // A hidden, temporary owner lets Windows dismiss on outside clicks.
            // The pet and its input surface keep WS_EX_NOACTIVATE throughout.
            let owner = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                x,
                y,
                1,
                1,
                None,
                None,
                None,
                None,
            )?;
            let previous = GetForegroundWindow();
            if !testing {
                let _ = SetForegroundWindow(owner);
            }
            let flags = TPM_NONOTIFY
                | TPM_RETURNCMD
                | TPM_RIGHTBUTTON
                | TPM_WORKAREA
                | if tray { TPM_BOTTOMALIGN } else { TPM_TOPALIGN };
            let selected = TrackPopupMenu(self.0, flags, x, y, None, owner, None).0 as u32;
            let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            if GetForegroundWindow() == owner && !previous.is_invalid() {
                let _ = SetForegroundWindow(previous);
            }
            let _ = DestroyWindow(owner);
            Ok(selected)
        }
    }
}

pub fn post_tray(input: HWND, [x, y]: [i32; 2]) {
    unsafe {
        let _ = PostMessageW(
            Some(input),
            TRAY_MENU,
            WPARAM(x as usize),
            LPARAM(y as isize),
        );
    }
}

pub fn popup(point: [i32; 2], tray: bool) {
    let mut request = None;
    native::edit(|d| {
        if d.controls.tracking || (!tray && !native::visible(d.input.hwnd)) {
            return;
        }
        d.cancel();
        let Ok(menu) = d
            .controls
            .build(d.visible, d.prefs.follow, d.prefs.top, d.log.enabled)
        else {
            d.log.error("无法创建右键菜单");
            return;
        };
        let Some(test) = crate::integration::observe_menu(d, menu.0, tray) else {
            return;
        };
        d.controls.tracking = true;
        request = Some((menu, test));
    });
    let Some((menu, test)) = request else { return };
    let command =
        popup::track(menu.0, point, tray, test).map_or_else(|| menu.track(point, tray, test), Ok);
    native::edit(|d| {
        if test {
            crate::integration::finish_menu(d.input.hwnd, command.as_ref().ok().copied());
        }
        d.controls.tracking = false;
        match command {
            Ok(id) if !test => d.select_menu(id),
            Err(_) => d.log.error("无法打开右键菜单"),
            _ => {}
        }
        d.refresh();
    });
}

impl Desktop {
    fn send_menu_command(&self, command: &'static str, value: Value) {
        let service = self.service.clone();
        let app = self.app.clone();
        std::thread::spawn(move || {
            if let Err(error) = service.call("command", json!({"command":command,"value":value})) {
                let _ = app.emit_to("main", "notice", json!({"text":error}));
            }
        });
    }

    fn choose_size(&self, index: usize) {
        if let Some((_, pct)) = SIZES.get(index) {
            self.send_menu_command("appearance", json!({"scale":*pct as f64 / 100.}));
        }
    }

    pub fn select_menu(&mut self, id: u32) {
        match id {
            DASHBOARD => views::dashboard(&self.app, false),
            REFRESH => self.send_menu_command("refresh", Value::Null),
            SHOW => self.action("show"),
            RESET => self.action("reset"),
            FOLLOW => self.action("follow"),
            TOP => self.action("top"),
            DIAGNOSTICS => self.action("diagnostics"),
            CHECK_RUST_RELEASE => views::check_rust_release(&self.app),
            QUIT => match self.service.pause_for_quit() {
                Ok(()) => self.app.exit(0),
                Err(error) => unsafe {
                    MessageBoxW(
                        None,
                        &HSTRING::from(format!("保存联动暂停状态失败。{error}")),
                        w!("大肥龙 Rust"),
                        MB_OK | MB_ICONERROR,
                    );
                },
            },
            PRAY | CHAT => {
                if !self.visible {
                    self.action("show")
                }
                let _ = self.app.emit_to(
                    "main",
                    "expression",
                    if id == PRAY { "prayer" } else { "speak" },
                );
            }
            n if (PREVIEW..PREVIEW + ACTIONS.len() as u32).contains(&n)
                && self.controls.expressions =>
            {
                if !self.visible {
                    self.action("show")
                }
                let name = ACTIONS[(n - PREVIEW) as usize].1;
                let _ = self.app.emit_to(
                    "main",
                    "expression",
                    json!({"name":name,"source":"preview"}),
                );
            }
            n if (SIZE..SIZE + SIZES.len() as u32).contains(&n) => {
                self.choose_size((n - SIZE) as usize)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_native_menus_have_original_groups_and_exact_size_selection() {
        let mut controls = Controls::default();
        for percent in [50, 60, 75, 85, 100, 125, 150] {
            controls.update(&json!({"scale":percent as f64 /100.0,"expressions":false}));
            let menu = controls.build(false, true, true, false).unwrap();
            unsafe {
                assert_eq!(GetMenuItemCount(Some(menu.0)), 14);
                let actions = GetSubMenu(menu.0, 7);
                assert_eq!(GetMenuItemCount(Some(actions)), 7);
                assert_ne!(GetMenuState(menu.0, 7, MF_BYPOSITION) & MF_GRAYED.0, 0);
                let sizes = GetSubMenu(menu.0, 8);
                assert_eq!(GetMenuItemCount(Some(sizes)), 6);
                for (n, (_, value)) in SIZES.iter().enumerate() {
                    let flags = GetMenuState(sizes, n as u32, MF_BYPOSITION);
                    assert_eq!(flags & MF_CHECKED.0 != 0, *value == percent);
                }
                let mut label = [0u16; 64];
                let len = GetMenuStringW(menu.0, SHOW, Some(&mut label), MF_BYCOMMAND);
                assert_eq!(String::from_utf16_lossy(&label[..len as usize]), "叫出龙娘");
                assert_eq!(GetMenuItemID(menu.0, 12), CHECK_RUST_RELEASE);
                let len =
                    GetMenuStringW(menu.0, CHECK_RUST_RELEASE, Some(&mut label), MF_BYCOMMAND);
                assert_eq!(
                    String::from_utf16_lossy(&label[..len as usize]),
                    format!("检查 Rust 版更新 · v{}", env!("CARGO_PKG_VERSION"))
                );
                assert_eq!(GetMenuState(menu.0, 12, MF_BYPOSITION) & MF_GRAYED.0, 0);
            }
        }
    }
}
