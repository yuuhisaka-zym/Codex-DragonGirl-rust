//! A two-level popup using the same HMENU tree as the native fallback.
//! Only the temporary menu can receive focus. Neither the pet HWND nor its
//! transparent hit surface has its styles changed.
use super::paint::Surface;
use crate::geometry::Screen;
use windows::{
    core::{w, Error, Result, BOOL, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::ClientToScreen,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

pub(super) struct Row {
    pub(super) text: String,
    pub(super) top: i32,
    pub(super) bottom: i32,
    pub(super) enabled: bool,
    pub(super) separator: bool,
    pub(super) checked: bool,
    pub(super) radio: bool,
    pub(super) child: Option<HMENU>,
    command: u32,
}

pub(super) struct Panel {
    pub(super) rows: Vec<Row>,
    pub(super) origin: [i32; 2],
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) pad: i32,
    pub(super) dpi: u32,
    pub(super) submenu: bool,
}

fn scale(n: i32, dpi: u32) -> i32 {
    (n * dpi as i32 + 48) / 96
}

impl Panel {
    pub(super) fn px(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }
    pub(super) fn extent(&self) -> [i32; 2] {
        [self.width + 2 * self.pad, self.height + 2 * self.pad]
    }
    pub(super) fn read(menu: HMENU, dpi: u32, submenu: bool) -> Result<Self> {
        let count = unsafe { GetMenuItemCount(Some(menu)) };
        if count <= 0 {
            return Err(Error::from_thread());
        }
        let mut rows = Vec::new();
        let mut y = 12;
        for index in 0..count as u32 {
            let mut text = [0u16; 128];
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING,
                dwTypeData: PWSTR(text.as_mut_ptr()),
                cch: text.len() as u32,
                ..Default::default()
            };
            unsafe {
                GetMenuItemInfoW(menu, index, true, &mut info)?;
            }
            let separator = info.fType.contains(MFT_SEPARATOR);
            let top = scale(y, dpi);
            y += if separator { 17 } else { 28 };
            let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
            rows.push(Row {
                text: String::from_utf16_lossy(&text[..len]).replace("&&", "&"),
                top,
                bottom: scale(y, dpi),
                enabled: !separator && info.fState.0 & MFS_DISABLED.0 == 0,
                separator,
                checked: info.fState.contains(MFS_CHECKED),
                radio: info.fType.contains(MFT_RADIOCHECK),
                child: (!info.hSubMenu.is_invalid()).then_some(info.hSubMenu),
                command: info.wID,
            });
        }
        Ok(Self {
            rows,
            origin: [0; 2],
            width: scale(if submenu { 168 } else { 243 }, dpi),
            height: scale(y + 12, dpi),
            pad: scale(16, dpi),
            dpi,
            submenu,
        })
    }

    fn place(&mut self, screen: &Screen, [x, y]: [i32; 2], tray: bool) {
        let [_, t, r, b] = screen.area;
        let left = if x + self.width > r {
            x - self.width
        } else {
            x
        };
        let above = tray || (y + self.height > b && y - self.height >= t);
        let top = if above { y - self.height } else { y };
        self.origin = screen.fit([left, top], [self.width, self.height]);
    }

    fn beside(&mut self, screen: &Screen, parent: &Panel, index: usize) {
        let [x, y] = parent.origin;
        let gap = self.px(3);
        let right = x + parent.width + gap;
        let left = if right + self.width <= screen.area[2] {
            right
        } else {
            x - self.width - gap
        };
        self.origin = screen.fit(
            [left, y + parent.rows[index].top - self.px(12)],
            [self.width, self.height],
        );
    }

    fn contains(&self, [x, y]: [i32; 2]) -> bool {
        let dx = x - self.origin[0];
        let dy = y - self.origin[1];
        if !(0..self.width).contains(&dx) || !(0..self.height).contains(&dy) {
            return false;
        }
        let radius = self.px(14);
        let cx = dx.clamp(radius, self.width - radius);
        let cy = dy.clamp(radius, self.height - radius);
        (dx - cx).pow(2) + (dy - cy).pow(2) <= radius.pow(2)
    }
    fn hit(&self, point: [i32; 2]) -> Option<usize> {
        if !self.contains(point) {
            return None;
        }
        let y = point[1] - self.origin[1];
        self.rows
            .iter()
            .position(|r| r.enabled && (r.top..r.bottom).contains(&y))
    }
    fn step(&self, current: Option<usize>, back: bool) -> Option<usize> {
        let n = self.rows.len();
        let from = current.unwrap_or(if back { 0 } else { n - 1 });
        (1..=n)
            .map(|i| (from + if back { n - i } else { i }) % n)
            .find(|&i| self.rows[i].enabled)
    }
}

const DISMISS: u32 = WM_APP + 61;
const HOVER: usize = 83;

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE | WM_CANCELMODE | WM_KILLFOCUS | WM_CAPTURECHANGED | WM_DISPLAYCHANGE => {
            let _ = PostMessageW(Some(hwnd), DISMISS, WPARAM(0), LPARAM(0));
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}

struct Window {
    hwnd: HWND,
    panel: Panel,
    surface: Surface,
    hot: Option<usize>,
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
impl Window {
    fn show(panel: Panel, parent: Option<HWND>) -> Result<Self> {
        let mut surface = Surface::new(&panel)?;
        surface.render(&panel, None);
        let hwnd = unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(proc),
                lpszClassName: w!("DragonGirlRustMenu"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_thread());
            }
            let extra = if parent.is_some() {
                WS_EX_NOACTIVATE
            } else {
                WINDOW_EX_STYLE::default()
            };
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | extra,
                class.lpszClassName,
                w!("大肥龙菜单"),
                WS_POPUP,
                panel.origin[0],
                panel.origin[1],
                1,
                1,
                parent,
                None,
                Some(instance),
                None,
            )?
        };
        let window = Self {
            hwnd,
            panel,
            surface,
            hot: None,
        };
        window.surface.present(hwnd, &window.panel)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(window)
    }

    fn highlight(&mut self, item: Option<usize>) -> Result<()> {
        if self.hot != item {
            self.hot = item;
            self.surface.render(&self.panel, item);
            self.surface.present(self.hwnd, &self.panel)?;
        }
        Ok(())
    }
    fn navigate(&mut self, key: VIRTUAL_KEY) -> Result<()> {
        let from = if matches!(key, VK_HOME | VK_END) {
            None
        } else {
            self.hot
        };
        self.highlight(self.panel.step(from, matches!(key, VK_UP | VK_END)))
    }
}

struct Session {
    // Drop the child first, before destroying its owner.
    child: Option<Window>,
    root: Window,
    screen: Screen,
    expanded: Option<usize>,
    previous: HWND,
    testing: bool,
    pressed: Option<(HWND, usize)>,
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let hwnd = self.root.hwnd;
            let _ = KillTimer(Some(hwnd), HOVER);
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            if !self.testing && GetForegroundWindow() == hwnd && !self.previous.is_invalid() {
                let _ = SetForegroundWindow(self.previous);
            }
        }
    }
}

impl Session {
    fn collapse(&mut self) {
        self.expanded = None;
        self.child = None;
    }
    fn expand(&mut self, keyboard: bool) -> Result<()> {
        self.cancel_hover();
        let Some(index) = self.root.hot else {
            self.collapse();
            return Ok(());
        };
        if self.expanded != Some(index) {
            self.collapse();
            let Some(menu) = self.root.panel.rows[index].child else {
                return Ok(());
            };
            let mut panel = Panel::read(menu, self.screen.dpi, true)?;
            panel.beside(&self.screen, &self.root.panel, index);
            self.child = Some(Window::show(panel, Some(self.root.hwnd))?);
            self.expanded = Some(index);
        }
        if keyboard {
            if let Some(child) = self.child.as_mut() {
                child.navigate(VK_HOME)?;
            }
        }
        Ok(())
    }

    fn cancel_hover(&self) {
        unsafe {
            let _ = KillTimer(Some(self.root.hwnd), HOVER);
        }
    }
    fn hover(&mut self, p: [i32; 2]) -> Result<()> {
        if let Some(child) = self.child.as_mut() {
            if child.panel.contains(p) {
                self.cancel_hover();
                self.root.highlight(self.expanded)?;
                let child = self.child.as_mut().unwrap();
                return child.highlight(child.panel.hit(p));
            }
            child.highlight(None)?;
        }
        if !self.root.panel.contains(p) && self.child.is_some() {
            // Keep the bridge to a child open while traversing the shadow.
            return Ok(());
        }
        let hit = self.root.panel.hit(p);
        if hit == self.root.hot {
            return Ok(());
        }
        self.root.highlight(hit)?;
        self.cancel_hover();
        if self.child.is_some() || hit.is_some_and(|i| self.root.panel.rows[i].child.is_some()) {
            let wait = if self.child.is_some() { 250 } else { 150 };
            if unsafe { SetTimer(Some(self.root.hwnd), HOVER, wait, None) } == 0 {
                self.expand(false)?;
            }
        }
        Ok(())
    }

    fn keyboard(&mut self, key: VIRTUAL_KEY) -> Result<Option<u32>> {
        self.cancel_hover();
        match key {
            VK_ESCAPE | VK_LEFT if self.child.is_some() => {
                self.root.highlight(self.expanded)?;
                self.collapse();
            }
            VK_ESCAPE | VK_MENU | VK_TAB => return Ok(Some(0)),
            VK_UP | VK_DOWN | VK_HOME | VK_END => self
                .child
                .as_mut()
                .unwrap_or(&mut self.root)
                .navigate(key)?,
            VK_RIGHT if self.child.is_none() => self.expand(true)?,
            VK_RETURN | VK_SPACE => {
                let current = self.child.as_ref().unwrap_or(&self.root);
                if let Some(i) = current.hot {
                    let row = &current.panel.rows[i];
                    if row.child.is_some() {
                        self.expand(true)?;
                    } else {
                        return Ok(Some(row.command));
                    }
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn pointer(&mut self, msg: u32, p: [i32; 2]) -> Result<Option<u32>> {
        self.hover(p)?;
        if msg == WM_MOUSEMOVE {
            return Ok(None);
        }
        let window = self
            .child
            .as_ref()
            .filter(|w| w.panel.contains(p))
            .unwrap_or(&self.root);
        let hit = window.panel.hit(p).map(|i| (window.hwnd, i));
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
            if !window.panel.contains(p) {
                return Ok(Some(0));
            }
            self.pressed = hit;
        } else if let Some((_, i)) = hit.filter(|_| self.pressed.take() == hit) {
            let row = &window.panel.rows[i];
            if row.child.is_none() {
                return Ok(Some(row.command));
            }
            self.expand(false)?;
        } else {
            self.pressed = None;
        }
        Ok(None)
    }

    fn run(&mut self) -> Result<u32> {
        let root = self.root.hwnd;
        let mut last = crate::native::cursor();
        if !self.testing {
            unsafe {
                let _ = SetForegroundWindow(root);
                let _ = SetFocus(Some(root));
                // A background window can get limited capture but miss
                // outside clicks and Escape. Let Windows track the menu then.
                if GetForegroundWindow() != root || GetFocus() != root {
                    return Err(Error::from_thread());
                }
                let _ = SetCapture(root);
                if GetCapture() != root {
                    return Err(Error::from_thread());
                }
            }
        }
        loop {
            let mut msg = MSG::default();
            match unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 {
                -1 => return Err(Error::from_thread()),
                0 => {
                    unsafe {
                        PostQuitMessage(msg.wParam.0 as i32);
                    }
                    return Ok(0);
                }
                _ => {}
            }
            if msg.hwnd == root || self.child.as_ref().is_some_and(|w| w.hwnd == msg.hwnd) {
                match msg.message {
                    DISMISS | WM_CLOSE | WM_CANCELMODE => return Ok(0),
                    WM_TIMER if msg.wParam.0 == HOVER => {
                        self.expand(false)?;
                        continue;
                    }
                    WM_KEYDOWN | WM_SYSKEYDOWN => {
                        if let Some(id) = self.keyboard(VIRTUAL_KEY(msg.wParam.0 as u16))? {
                            return Ok(id);
                        }
                        continue;
                    }
                    WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP
                    | WM_RBUTTONUP => {
                        let mut p = POINT {
                            x: msg.lParam.0 as i16 as i32,
                            y: (msg.lParam.0 >> 16) as i16 as i32,
                        };
                        if !unsafe { ClientToScreen(msg.hwnd, &mut p) }.as_bool() {
                            continue;
                        }
                        let point = [p.x, p.y];
                        if last.replace(point) == Some(point) && msg.message == WM_MOUSEMOVE {
                            continue;
                        }
                        if let Some(id) = self.pointer(msg.message, point)? {
                            return Ok(id);
                        }
                        continue;
                    }
                    WM_MBUTTONDOWN | WM_XBUTTONDOWN => return Ok(0),
                    _ => {}
                }
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

fn native_accessibility() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let mut reader = BOOL::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::addr_of_mut!(contrast).cast()),
            Default::default(),
        );
        let _ = SystemParametersInfoW(
            SPI_GETSCREENREADER,
            0,
            Some(std::ptr::addr_of_mut!(reader).cast()),
            Default::default(),
        );
    }
    reader.as_bool() || contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
}

pub(super) fn track(menu: HMENU, point: [i32; 2], tray: bool, testing: bool) -> Option<u32> {
    if !testing && native_accessibility() {
        return None;
    }
    let screen = Screen::near(point)?;
    let mut panel = Panel::read(menu, screen.dpi, false).ok()?;
    let [l, t, r, b] = screen.area;
    // Let Windows scroll its standard menu if even the panel cannot fit.
    if panel.height > b - t || panel.width + panel.px(172) > r - l {
        return None;
    }
    panel.place(&screen, point, tray);
    let previous = unsafe { GetForegroundWindow() };
    let root = Window::show(panel, None).ok()?;
    let mut session = Session {
        root,
        child: None,
        screen,
        previous,
        testing,
        expanded: None,
        pressed: None,
    };
    session.run().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::Controls;

    #[test]
    fn panel_metrics_and_disabled_rows_match_the_command_tree() {
        let controls = Controls {
            scale: 0.6,
            title: "A & B".into(),
            ..Default::default()
        };
        let menu = controls.build(true, false, true, false).unwrap();
        let panel = Panel::read(menu.0, 96, false).unwrap();
        assert_eq!(panel.extent(), [275, 426]);
        assert_eq!(panel.rows[0].text, "A & B · 大肥龙 Rust");
        assert_eq!(panel.hit([40, 26]), None);
        assert_eq!(panel.hit([50, 54]), Some(1));
        assert_eq!(panel.hit([40, 104]), None);
        assert_eq!(panel.step(Some(2), false), Some(4));
        assert_eq!(panel.step(None, true), Some(13));
        assert_eq!(panel.step(Some(13), true), Some(12));
        assert_eq!(panel.hit([50, 340]), Some(12));
        assert_eq!(panel.rows[12].command, crate::menu::CHECK_RUST_RELEASE);
        assert_eq!(panel.step(Some(13), false), Some(1));
        let sizes = Panel::read(panel.rows[8].child.unwrap(), 96, true).unwrap();
        assert!(sizes.rows[1].checked && sizes.rows[1].radio);
        assert!(!sizes.rows[0].checked);
    }

    #[test]
    fn both_levels_fit_negative_monitors_at_each_dpi() {
        let menu = Controls::default().build(true, true, true, false).unwrap();
        for dpi in [96, 120, 144, 192] {
            let s = Screen {
                area: [-1920, -180, 0, 860],
                dpi,
            };
            for at in [[-1, 859], [-1919, -179]] {
                let mut panel = Panel::read(menu.0, dpi, false).unwrap();
                panel.place(&s, at, true);
                let mut sub = Panel::read(panel.rows[7].child.unwrap(), dpi, true).unwrap();
                sub.beside(&s, &panel, 7);
                for p in [&panel, &sub] {
                    let [x, y] = p.origin;
                    assert!(x >= -1920 && x + p.width <= 0 && y >= -180 && y + p.height <= 860);
                    assert_eq!(p.hit([x + p.px(25), y + p.px(54)]), Some(1));
                    assert!(!p.contains([x, y]));
                }
            }
        }
    }
}
