//! Win32 helpers for global hotkeys, monitor geometry, DPI awareness, capture stealth, and click-through floating windows.

use crate::screen_ocr::CaptureRegion;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use windows::core::{w, Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, VK_DOWN, VK_F10, VK_F2, VK_F3, VK_F8, VK_F9, VK_LBUTTON, VK_LEFT,
    VK_MBUTTON, VK_OEM_4, VK_OEM_6, VK_RBUTTON, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowRect, IsIconic,
    IsWindowVisible, PostMessageW, RegisterClassW, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, GWL_EXSTYLE, HWND_MESSAGE, HWND_TOPMOST, MSG,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_MINIMIZE, SW_RESTORE, WDA_EXCLUDEFROMCAPTURE,
    WDA_NONE, WINDOW_EX_STYLE, WM_APP, WM_HOTKEY, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

pub const TOTAL_HOTKEYS: usize = 12;
const WM_QUIT_SERVICE: u32 = WM_APP + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyCommand {
    TogglePanel,
    ScrollUp,
    ScrollDown,
    ForceAnswer,
    ToggleSetup,
    Left,
    Up,
    Right,
    Down,
    ToggleListen,
    PrevTurn,
    NextTurn,
}

const HOTKEY_SPECS: &[(i32, HotkeyCommand, u16)] = &[
    (1, HotkeyCommand::TogglePanel, VK_SPACE.0),
    (2, HotkeyCommand::ScrollUp, VK_F2.0),
    (3, HotkeyCommand::ScrollDown, VK_F3.0),
    (4, HotkeyCommand::ForceAnswer, VK_F8.0),
    (5, HotkeyCommand::Left, VK_LEFT.0),
    (6, HotkeyCommand::Up, VK_UP.0),
    (7, HotkeyCommand::Right, VK_RIGHT.0),
    (8, HotkeyCommand::Down, VK_DOWN.0),
    (9, HotkeyCommand::ToggleListen, VK_F10.0),
    (10, HotkeyCommand::PrevTurn, VK_OEM_4.0),
    (11, HotkeyCommand::NextTurn, VK_OEM_6.0),
    (12, HotkeyCommand::ToggleSetup, VK_F9.0),
];

pub fn set_per_monitor_dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn hwnd_from_gpui_window(window: &gpui::Window) -> Option<isize> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

#[inline]
pub fn to_hwnd(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

#[inline]
pub fn to_hmonitor(raw: isize) -> HMONITOR {
    HMONITOR(raw as *mut c_void)
}

pub struct HotkeyService {
    pub registered_count: usize,
    hwnd_raw: isize,
    thread: Option<JoinHandle<()>>,
}

impl HotkeyService {
    pub fn start(sender: async_channel::Sender<HotkeyCommand>) -> Self {
        let (init_tx, init_rx) = mpsc::sync_channel::<(usize, isize)>(1);

        let handle = thread::spawn(move || unsafe {
            let hmodule = GetModuleHandleW(None).unwrap_or_default();
            let hinstance = HINSTANCE(hmodule.0);
            let class_name = w!("VoiceOverlayHotkeyWindow");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(hotkey_wndproc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("VoiceOverlayHotkeys"),
                Default::default(),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                hinstance,
                None,
            )
            .unwrap_or_default();

            let modifiers: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
            let mut registered_ids = Vec::with_capacity(HOTKEY_SPECS.len());

            if !hwnd.is_invalid() {
                for &(id, _cmd, vk) in HOTKEY_SPECS {
                    if RegisterHotKey(hwnd, id, modifiers, vk as u32).is_ok() {
                        registered_ids.push(id);
                    }
                }
            }

            let _ = init_tx.send((registered_ids.len(), hwnd.0 as isize));

            if !hwnd.is_invalid() {
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_HOTKEY {
                        let id = msg.wParam.0 as i32;
                        if let Some(&(_, cmd, _)) = HOTKEY_SPECS.iter().find(|spec| spec.0 == id) {
                            let _ = sender.send_blocking(cmd);
                        }
                    } else if msg.message == WM_QUIT_SERVICE {
                        break;
                    } else {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                for id in registered_ids {
                    let _ = UnregisterHotKey(hwnd, id);
                }
                let _ = DestroyWindow(hwnd);
            }
        });

        let (registered_count, hwnd_raw) = init_rx.recv().unwrap_or((0, 0));
        Self {
            registered_count,
            hwnd_raw,
            thread: Some(handle),
        }
    }

    pub fn shutdown(&mut self) {
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(to_hwnd(self.hwnd_raw), WM_QUIT_SERVICE, WPARAM(0), LPARAM(0));
            }
            self.hwnd_raw = 0;
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for HotkeyService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

unsafe extern "system" fn hotkey_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl MonitorRect {
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
}

pub fn monitor_rect(monitor_raw: isize, work: bool) -> Result<MonitorRect, String> {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(to_hmonitor(monitor_raw), &mut info).as_bool() {
            return Err("Could not query monitor info.".to_string());
        }
        let r = if work { info.rcWork } else { info.rcMonitor };
        Ok(MonitorRect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    }
}

pub fn monitor_from_window(hwnd_raw: isize) -> isize {
    unsafe { MonitorFromWindow(to_hwnd(hwnd_raw), MONITOR_DEFAULTTONEAREST).0 as isize }
}

pub fn monitor_from_cursor() -> isize {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST).0 as isize
    }
}

pub fn active_monitor() -> isize {
    active_monitor_for_region(None)
}

pub fn active_monitor_for_region(region: Option<CaptureRegion>) -> isize {
    unsafe {
        if let Some(r) = region {
            let rect = RECT {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            };
            let mon = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
            if !mon.is_invalid() {
                return mon.0 as isize;
            }
        }
        let fg = GetForegroundWindow();
        if !fg.is_invalid() {
            return MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST).0 as isize;
        }
        monitor_from_cursor()
    }
}

pub fn get_foreground_window() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

pub fn get_cursor_pos() -> (i32, i32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        (pt.x, pt.y)
    }
}

pub fn pointer_held() -> bool {
    unsafe {
        [VK_LBUTTON.0, VK_RBUTTON.0, VK_MBUTTON.0]
            .into_iter()
            .any(|vk| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0)
    }
}

pub fn is_window_visible(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe { IsWindowVisible(to_hwnd(hwnd_raw)).as_bool() }
}

pub fn window_rect(hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
    if hwnd_raw == 0 {
        return None;
    }
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(to_hwnd(hwnd_raw), &mut rect).is_ok() {
            Some((rect.left, rect.top, rect.right, rect.bottom))
        } else {
            None
        }
    }
}

pub fn show_topmost_fullscreen(hwnd_raw: isize, bounds: MonitorRect) -> Result<(), String> {
    if hwnd_raw == 0 {
        return Err("Window handle not ready.".to_string());
    }
    unsafe {
        SetWindowPos(
            to_hwnd(hwnd_raw),
            HWND_TOPMOST,
            bounds.left,
            bounds.top,
            bounds.width(),
            bounds.height(),
            SWP_SHOWWINDOW,
        )
        .map_err(|e| format!("SetWindowPos failed: {e}"))?;
    }
    Ok(())
}

fn desktop_dir() -> Option<PathBuf> {
    unsafe {
        if let Ok(pwstr) = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) {
            let s = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0 as *const c_void));
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }
    }
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Desktop"))
}

/// Create or update a Desktop `.lnk` shortcut pointing to the running executable.
pub fn ensure_desktop_shortcut(shortcut_name: &str) {
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let Some(desktop) = desktop_dir() else {
        return;
    };
    if !desktop.exists() {
        return;
    }
    let lnk_path = desktop.join(format!("{shortcut_name}.lnk"));

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();

        let _ = (|| -> windows::core::Result<()> {
            let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let exe_str = exe_path.to_string_lossy().to_string();
            shell_link.SetPath(&HSTRING::from(exe_str))?;
            if let Some(parent) = exe_path.parent() {
                let work_str = parent.to_string_lossy().to_string();
                let _ = shell_link.SetWorkingDirectory(&HSTRING::from(work_str));
            }
            let _ = shell_link.SetDescription(w!("Interview & Assessment Overlay"));
            let persist: IPersistFile = shell_link.cast()?;
            let lnk_str = lnk_path.to_string_lossy().to_string();
            persist.Save(&HSTRING::from(lnk_str), true)?;
            Ok(())
        })();

        let _ = PWSTR::null();
        if should_uninit {
            CoUninitialize();
        }
    }
}

/// Configure a GPUI popup window to be click-through, non-activating, rounded, and hidden from taskbar/Alt+Tab.
pub fn configure_click_through_overlay(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        let hwnd = to_hwnd(hwnd_raw);
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_style = style
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TRANSPARENT.0 as isize)
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_LAYERED.0 as isize);
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);

        let corner_pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const _ as *const c_void,
            std::mem::size_of_val(&corner_pref) as u32,
        );

        // DWMWA_COLOR_NONE (0xFFFFFFFE) suppresses the extra gray/white Win11 outer popup border
        let no_border: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &no_border as *const _ as *const c_void,
            std::mem::size_of_val(&no_border) as u32,
        );
    }
}

/// Exclude or include a window from screen capture / screen sharing (Zoom, Meet, Teams).
pub fn set_capture_stealth(hwnd_raw: isize, enabled: bool) {
    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        let affinity = if enabled {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        let _ = SetWindowDisplayAffinity(to_hwnd(hwnd_raw), affinity);
    }
}

pub fn compute_floating_window_rect(
    hwnd_raw: isize,
    monitor_raw: isize,
    anchor: Option<(i32, i32)>,
    logical_size: (i32, i32),
) -> Result<(i32, i32, i32, i32), String> {
    if hwnd_raw == 0 {
        return Err("Floating window handle not ready.".to_string());
    }
    let work = monitor_rect(monitor_raw, true)?;
    let hwnd = to_hwnd(hwnd_raw);
    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d == 0 { 96 } else { d as i32 }
    };
    let width = ((logical_size.0 * dpi + 48) / 96).max(1);
    let height = ((logical_size.1 * dpi + 48) / 96).max(1);

    let default_x = work.left + ((work.right - work.left - width) / 2).max(0);
    let default_y = work.top + 24;
    let (raw_x, raw_y) = anchor.unwrap_or((default_x, default_y));

    let min_x = if work.right - work.left > width + 24 {
        work.left + 12
    } else {
        work.left
    };
    let max_x = (work.right - width - 12).max(work.left);
    let min_y = if work.bottom - work.top > height + 24 {
        work.top + 12
    } else {
        work.top
    };
    let max_y = (work.bottom - height - 12).max(work.top);

    let x = raw_x.clamp(min_x.min(max_x), max_x);
    let y = raw_y.clamp(min_y.min(max_y), max_y);

    Ok((x, y, width, height))
}

pub fn apply_floating_window_rect(
    hwnd_raw: isize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    if hwnd_raw == 0 {
        return Err("Floating window handle not ready.".to_string());
    }
    let hwnd = to_hwnd(hwnd_raw);
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .map_err(|e| format!("SetWindowPos failed: {e}"))?;
    }
    Ok(())
}

#[allow(dead_code)]
pub fn show_floating_window(
    hwnd_raw: isize,
    monitor_raw: isize,
    anchor: Option<(i32, i32)>,
    logical_size: (i32, i32),
) -> Result<(i32, i32), String> {
    let (x, y, width, height) =
        compute_floating_window_rect(hwnd_raw, monitor_raw, anchor, logical_size)?;
    apply_floating_window_rect(hwnd_raw, x, y, width, height)?;
    Ok((x, y))
}

pub fn hide_window(hwnd_raw: isize) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = ShowWindow(to_hwnd(hwnd_raw), SW_HIDE);
        }
    }
}

pub fn minimize_window(hwnd_raw: isize) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = ShowWindow(to_hwnd(hwnd_raw), SW_MINIMIZE);
        }
    }
}

pub fn restore_window(hwnd_raw: isize) {
    if hwnd_raw != 0 {
        unsafe {
            let _ = ShowWindow(to_hwnd(hwnd_raw), SW_RESTORE);
        }
    }
}

pub fn is_window_minimized(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe { IsIconic(to_hwnd(hwnd_raw)).as_bool() }
}
