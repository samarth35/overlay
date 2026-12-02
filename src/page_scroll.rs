//! Scroll the window under the pointer without moving focus to the overlay.

use std::thread;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{LPARAM, POINT, S_FALSE, S_OK, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationScrollPattern, ScrollAmount_LargeDecrement,
    ScrollAmount_LargeIncrement, ScrollAmount_NoAmount, UIA_ScrollPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, PostMessageW, WindowFromPoint, WHEEL_DELTA, WM_MOUSEWHEEL,
};

const ANCESTOR_LIMIT: usize = 12;
const WHEEL_NOTCHES: i32 = 6;

struct ComGuard(bool);
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn try_scroll_pattern(
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    direction: i32,
) -> bool {
    unsafe {
        let Ok(unknown) = element.GetCurrentPattern(UIA_ScrollPatternId) else {
            return false;
        };
        let Ok(pattern) = unknown.cast::<IUIAutomationScrollPattern>() else {
            return false;
        };
        let Ok(scrollable) = pattern.CurrentVerticallyScrollable() else {
            return false;
        };
        if !scrollable.as_bool() {
            return false;
        }
        let amount = if direction < 0 {
            ScrollAmount_LargeDecrement
        } else {
            ScrollAmount_LargeIncrement
        };
        pattern.Scroll(ScrollAmount_NoAmount, amount).is_ok()
    }
}

fn automation_scroll(direction: i32) -> bool {
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return false;
        }

        let automation: IUIAutomation =
            match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
                Ok(a) => a,
                Err(_) => return false,
            };

        let Ok(walker) = automation.ControlViewWalker() else {
            return false;
        };
        let Ok(mut current) = automation.ElementFromPoint(point) else {
            return false;
        };

        for _ in 0..ANCESTOR_LIMIT {
            if try_scroll_pattern(&current, direction) {
                return true;
            }
            match walker.GetParentElement(&current) {
                Ok(parent) => current = parent,
                Err(_) => break,
            }
        }
        false
    }
}

fn modifiers_released(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        unsafe {
            let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            let shift = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
            if !ctrl && !shift {
                return true;
            }
        }
        thread::sleep(Duration::from_millis(40));
    }
    false
}

fn wheel_scroll(direction: i32) -> bool {
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return false;
        }
        let target = WindowFromPoint(point);
        if target.is_invalid() {
            return false;
        }
        let delta = -direction * WHEEL_NOTCHES * (WHEEL_DELTA as i32);
        let wparam = WPARAM(((delta as i16 as u16) as usize) << 16);
        let lparam = LPARAM(
            ((((point.y as i16 as u16) as usize) << 16) | ((point.x as i16 as u16) as usize))
                as isize,
        );
        PostMessageW(target, WM_MOUSEWHEEL, wparam, lparam).is_ok()
    }
}

/// Scroll one page under the pointer. Returns `"automation"`, `"wheel"`, or `None`.
pub fn scroll_page(direction: i32) -> Option<&'static str> {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = hr == S_OK || hr == S_FALSE;
    let _com = ComGuard(should_uninit);

    if hr.is_ok() && automation_scroll(direction) {
        return Some("automation");
    }
    drop(_com);

    if !modifiers_released(Duration::from_millis(1500)) {
        return None;
    }
    if wheel_scroll(direction) {
        Some("wheel")
    } else {
        None
    }
}
