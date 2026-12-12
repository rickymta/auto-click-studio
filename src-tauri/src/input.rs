//! Mouse input through the operating system.

use serde::{Deserialize, Serialize};

use crate::config::{ClickType, MouseButton};
use crate::window::Hwnd;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// A recorded Smart Click point: where it is on screen, and where it is inside the top-level
/// window that was under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    pub screen: Point,
    pub hwnd: Hwnd,
    pub client: Point,
}

/// What the click loop needs from the system; tests replace it with a recorder.
pub trait InputBackend {
    /// Screen mode: move the real pointer.
    fn move_to(&mut self, point: Point);
    /// Screen mode: press the real button where the pointer is.
    fn click(&mut self, button: MouseButton, kind: ClickType);
    /// Window mode: click a point of a window without touching the pointer.
    fn post_click(
        &mut self,
        hwnd: Hwnd,
        client: Point,
        button: MouseButton,
        kind: ClickType,
    ) -> Result<(), String>;
}

/// The real mouse.
pub struct SystemInput;

impl InputBackend for SystemInput {
    fn move_to(&mut self, point: Point) {
        imp::set_cursor_pos(point);
    }

    fn click(&mut self, button: MouseButton, kind: ClickType) {
        imp::send_click(button, kind);
    }

    fn post_click(
        &mut self,
        hwnd: Hwnd,
        client: Point,
        button: MouseButton,
        kind: ClickType,
    ) -> Result<(), String> {
        crate::window::post_click(hwnd, client, button, kind)
    }
}

pub fn cursor_pos() -> Option<Point> {
    imp::cursor_pos()
}

/// Asks for a 1 ms system timer while alive, so short intervals are kept close to what was set
/// (the Windows default tick is about 15.6 ms).
pub struct HighResTimer(());

impl HighResTimer {
    pub fn new() -> Self {
        imp::begin_timer_period();
        Self(())
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        imp::end_timer_period();
    }
}

#[cfg(windows)]
mod imp {
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
        MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, SendInput,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    use super::Point;
    use crate::config::{ClickType, MouseButton};

    pub fn cursor_pos() -> Option<Point> {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: `p` is a valid, writable POINT.
        let ok = unsafe { GetCursorPos(&mut p) } != 0;
        ok.then_some(Point { x: p.x, y: p.y })
    }

    pub fn set_cursor_pos(point: Point) {
        // SAFETY: plain value arguments.
        unsafe { SetCursorPos(point.x, point.y) };
    }

    fn mouse_input(flags: u32) -> INPUT {
        // SAFETY: INPUT is a plain C struct/union; all-zero is a valid value.
        let mut input: INPUT = unsafe { zeroed() };
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dwFlags = flags;
        input
    }

    pub fn send_click(button: MouseButton, kind: ClickType) {
        let (down, up) = match button {
            MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        };
        let presses = match kind {
            ClickType::Single => 1,
            ClickType::Double => 2,
        };
        let inputs: Vec<INPUT> =
            (0..presses).flat_map(|_| [mouse_input(down), mouse_input(up)]).collect();
        // SAFETY: `inputs` holds `inputs.len()` initialized INPUT values.
        unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    }

    pub fn begin_timer_period() {
        // SAFETY: plain value argument; paired with `end_timer_period`.
        unsafe { timeBeginPeriod(1) };
    }

    pub fn end_timer_period() {
        // SAFETY: plain value argument.
        unsafe { timeEndPeriod(1) };
    }
}

#[cfg(not(windows))]
mod imp {
    //! Mouse control is implemented for Windows only; elsewhere the app runs but does not click.
    use super::Point;
    use crate::config::{ClickType, MouseButton};

    pub fn cursor_pos() -> Option<Point> {
        None
    }
    pub fn set_cursor_pos(_: Point) {}
    pub fn send_click(_: MouseButton, _: ClickType) {}
    pub fn begin_timer_period() {}
    pub fn end_timer_period() {}
}
