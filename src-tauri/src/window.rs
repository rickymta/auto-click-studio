//! Target windows: listing them, finding them under the pointer, and clicking into them in the
//! background by posting mouse messages, so the real pointer never moves.

use serde::Serialize;

use crate::config::{ClickType, MouseButton};
use crate::input::Point;

/// A top-level window handle, as a number the UI can hold.
pub type Hwnd = isize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub hwnd: Hwnd,
    pub title: String,
    pub process: String,
}

const WM_MOUSEMOVE: u32 = 0x0200;
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_MBUTTON: usize = 0x0010;

/// The window messages for one click, as (message, wParam). A double click follows the order
/// Windows itself produces: down, up, double-click, up.
pub fn click_messages(button: MouseButton, kind: ClickType) -> Vec<(u32, usize)> {
    let (down, up, dbl, mk) = match button {
        MouseButton::Left => (0x0201, 0x0202, 0x0203, MK_LBUTTON),
        MouseButton::Right => (0x0204, 0x0205, 0x0206, MK_RBUTTON),
        MouseButton::Middle => (0x0207, 0x0208, 0x0209, MK_MBUTTON),
    };
    let mut messages = vec![(WM_MOUSEMOVE, 0), (down, mk), (up, 0)];
    if kind == ClickType::Double {
        messages.extend([(dbl, mk), (up, 0)]);
    }
    messages
}

/// Client coordinates packed into an lParam (signed 16-bit x in the low word, y in the high word).
pub fn point_lparam(p: Point) -> isize {
    let x = (p.x as i16 as u16) as u32;
    let y = (p.y as i16 as u16) as u32;
    ((y << 16) | x) as i32 as isize
}

/// A window's client area on screen, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ClientRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub use imp::{
    client_center, client_rect, info, is_own, list_windows, post_click, root_at,
    screen_to_client,
};

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, ChildWindowFromPointEx,
        EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetClientRect,
        GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW,
        WS_EX_TOOLWINDOW, WindowFromPoint,
    };

    use super::{Hwnd, WindowInfo, click_messages, point_lparam};
    use crate::config::{ClickType, MouseButton};
    use crate::input::Point;

    fn hwnd(h: Hwnd) -> HWND {
        h as HWND
    }

    fn title(h: HWND) -> String {
        // SAFETY: `h` is a window handle; the buffer is sized from the reported length.
        unsafe {
            let len = GetWindowTextLengthW(h);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    fn class_name(h: HWND) -> String {
        let mut buf = [0u16; 256];
        // SAFETY: the buffer is writable and its length is passed.
        let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    fn pid(h: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: `pid` is writable.
        unsafe { GetWindowThreadProcessId(h, &mut pid) };
        pid
    }

    fn process_name(pid: u32) -> String {
        // SAFETY: the handle is checked and closed; the buffer length is passed in/out.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return String::new();
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
            CloseHandle(process);
            if ok == 0 {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit(['\\', '/']).next().unwrap_or_default().to_string()
        }
    }

    fn is_cloaked(h: HWND) -> bool {
        let mut cloaked = 0u32;
        // SAFETY: `cloaked` is a writable u32, the size DWMWA_CLOAKED returns.
        let hr = unsafe {
            DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED as u32,
                &mut cloaked as *mut u32 as *mut c_void,
                size_of::<u32>() as u32,
            )
        };
        hr == 0 && cloaked != 0
    }

    /// A window a person would call "a window": visible, titled, on the taskbar, not ours.
    fn is_app_window(h: HWND, own_pid: u32) -> bool {
        // SAFETY: plain queries on a handle EnumWindows gave us.
        let shown_on_taskbar = unsafe {
            IsWindowVisible(h) != 0
                && GetWindow(h, GW_OWNER).is_null()
                && (GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW) == 0
        };
        shown_on_taskbar
            && !is_cloaked(h)
            && pid(h) != own_pid
            && !matches!(class_name(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
            && !title(h).trim().is_empty()
    }

    /// Whether a window belongs to this program (main window or overlay).
    pub fn is_own(h: Hwnd) -> bool {
        pid(hwnd(h)) == std::process::id()
    }

    pub fn info(h: Hwnd) -> Option<WindowInfo> {
        // SAFETY: IsWindow accepts any value.
        if unsafe { IsWindow(hwnd(h)) } == 0 {
            return None;
        }
        Some(WindowInfo { hwnd: h, title: title(hwnd(h)), process: process_name(pid(hwnd(h))) })
    }

    unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut Vec<HWND>` passed by `list_windows` for this call only.
        let out = unsafe { &mut *(data as *mut Vec<HWND>) };
        out.push(h);
        1
    }

    /// Top-level application windows in Z order (front first), leaving out this program's own.
    pub fn list_windows() -> Vec<WindowInfo> {
        let mut handles: Vec<HWND> = Vec::new();
        // SAFETY: `collect` only runs during this call and casts `data` back to `handles`.
        unsafe { EnumWindows(Some(collect), &mut handles as *mut Vec<HWND> as LPARAM) };
        let own = std::process::id();
        handles
            .into_iter()
            .filter(|h| is_app_window(*h, own))
            .filter_map(|h| info(h as Hwnd))
            .collect()
    }

    /// The top-level window under a screen point.
    pub fn root_at(screen: Point) -> Option<Hwnd> {
        // SAFETY: plain value arguments.
        let root = unsafe { GetAncestor(WindowFromPoint(POINT { x: screen.x, y: screen.y }), GA_ROOT) };
        (!root.is_null()).then_some(root as Hwnd)
    }

    pub fn screen_to_client(h: Hwnd, screen: Point) -> Option<Point> {
        let mut p = POINT { x: screen.x, y: screen.y };
        // SAFETY: `p` is writable.
        let ok = unsafe { ScreenToClient(hwnd(h), &mut p) } != 0;
        ok.then_some(Point { x: p.x, y: p.y })
    }

    /// The middle of the window's client area.
    pub fn client_center(h: Hwnd) -> Option<Point> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: `r` is writable.
        let ok = unsafe { GetClientRect(hwnd(h), &mut r) } != 0;
        ok.then_some(Point { x: (r.right - r.left) / 2, y: (r.bottom - r.top) / 2 })
    }

    /// Where the client area is on screen, and its size.
    pub fn client_rect(h: Hwnd) -> Option<super::ClientRect> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: `r` and `origin` are writable.
        let ok = unsafe { GetClientRect(hwnd(h), &mut r) != 0 && ClientToScreen(hwnd(h), &mut origin) != 0 };
        ok.then_some(super::ClientRect {
            x: origin.x,
            y: origin.y,
            width: r.right - r.left,
            height: r.bottom - r.top,
        })
    }

    /// The deepest visible, enabled child under a client point of `root`, with the point in that
    /// child's client coordinates.
    fn target_child(root: HWND, client: Point) -> (HWND, Point) {
        let mut screen = POINT { x: client.x, y: client.y };
        // SAFETY: `screen` is writable.
        unsafe { ClientToScreen(root, &mut screen) };
        let mut current = root;
        let mut local = POINT { x: client.x, y: client.y };
        loop {
            // SAFETY: plain value arguments.
            let child = unsafe {
                ChildWindowFromPointEx(
                    current,
                    local,
                    CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
                )
            };
            if child.is_null() || child == current {
                break;
            }
            let mut p = screen;
            // SAFETY: `p` is writable.
            unsafe { ScreenToClient(child, &mut p) };
            current = child;
            local = p;
        }
        (current, Point { x: local.x, y: local.y })
    }

    pub fn post_click(
        root: Hwnd,
        client: Point,
        button: MouseButton,
        kind: ClickType,
    ) -> Result<(), String> {
        let root = hwnd(root);
        // SAFETY: plain queries; IsWindow accepts any value.
        unsafe {
            if IsWindow(root) == 0 {
                return Err("The target window was closed.".into());
            }
            if IsIconic(root) != 0 {
                return Err("The target window is minimized: restore it (it may stay behind other windows).".into());
            }
        }
        let (target, point) = target_child(root, client);
        let lparam = point_lparam(point);
        for (message, wparam) in click_messages(button, kind) {
            // SAFETY: posting plain values to a window handle.
            if unsafe { PostMessageW(target, message, wparam, lparam) } == 0 {
                return Err("Could not send the click to the target window.".into());
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Hwnd, WindowInfo};
    use crate::config::{ClickType, MouseButton};
    use crate::input::Point;

    pub fn info(_: Hwnd) -> Option<WindowInfo> {
        None
    }
    pub fn is_own(_: Hwnd) -> bool {
        false
    }
    pub fn list_windows() -> Vec<WindowInfo> {
        Vec::new()
    }
    pub fn root_at(_: Point) -> Option<Hwnd> {
        None
    }
    pub fn screen_to_client(_: Hwnd, _: Point) -> Option<Point> {
        None
    }
    pub fn client_center(_: Hwnd) -> Option<Point> {
        None
    }
    pub fn client_rect(_: Hwnd) -> Option<super::ClientRect> {
        None
    }
    pub fn post_click(_: Hwnd, _: Point, _: MouseButton, _: ClickType) -> Result<(), String> {
        Err("Background clicking is only available on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_left_click_is_move_down_up() {
        assert_eq!(
            click_messages(MouseButton::Left, ClickType::Single),
            [(0x0200, 0), (0x0201, 1), (0x0202, 0)]
        );
    }

    #[test]
    fn double_click_adds_dblclk_and_up() {
        assert_eq!(
            click_messages(MouseButton::Right, ClickType::Double),
            [(0x0200, 0), (0x0204, 2), (0x0205, 0), (0x0206, 2), (0x0205, 0)]
        );
    }

    #[test]
    fn middle_button_uses_mk_mbutton() {
        let m = click_messages(MouseButton::Middle, ClickType::Single);
        assert_eq!(m[1], (0x0207, 0x10));
    }

    /// Clicks a real window five times at its center, the way Window mode does.
    /// Run with `AUTOCLICK_TEST_HWND=<handle> cargo test -- --ignored real_window`.
    #[test]
    #[ignore = "needs a real window handle in AUTOCLICK_TEST_HWND"]
    fn real_window_receives_background_clicks() {
        let hwnd: Hwnd = std::env::var("AUTOCLICK_TEST_HWND").unwrap().parse().unwrap();
        let center = client_center(hwnd).expect("window exists");
        for _ in 0..5 {
            post_click(hwnd, center, MouseButton::Left, ClickType::Single).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }

    #[test]
    fn lparam_packs_x_low_y_high() {
        assert_eq!(point_lparam(Point { x: 10, y: 20 }), (20 << 16) | 10);
        // Negative coordinates keep their 16-bit two's complement form.
        assert_eq!(point_lparam(Point { x: -1, y: 0 }) & 0xFFFF, 0xFFFF);
    }
}
