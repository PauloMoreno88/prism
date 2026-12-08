//! Win32 integration: single instance, cursor/monitor geometry, panel placement, safe URL opening.

pub const WINDOW_TITLE: &str = "Prism";

/// Margin (physical px) kept between the panel and the work-area edges.
const MARGIN: i32 = 8;

/// Physical-pixel rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Keep the returned guard alive for the process lifetime.
/// Returns None if another instance is running (after restoring/focusing its window).
pub fn ensure_single_instance() -> Option<InstanceGuard> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow,
        };

        let name = wide("Local\\Prism-single-instance");
        // SAFETY: `name` is a valid NUL-terminated UTF-16 string that outlives the call.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        // Must be read immediately after CreateMutexW.
        let last_error = unsafe { GetLastError() };

        if last_error == ERROR_ALREADY_EXISTS {
            if !handle.is_null() {
                // SAFETY: handle was returned by CreateMutexW and is closed once.
                unsafe { CloseHandle(handle) };
            }
            let title = wide(WINDOW_TITLE);
            // SAFETY: valid NUL-terminated title; null class name is allowed.
            let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
            if !hwnd.is_null() {
                // SAFETY: hwnd is a window handle returned by FindWindowW.
                unsafe {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
            }
            return None;
        }

        // If the mutex could not be created at all, run anyway (fail open: no guard).
        Some(InstanceGuard { handle })
    }
    #[cfg(not(windows))]
    {
        Some(InstanceGuard {})
    }
}

pub struct InstanceGuard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: handle came from CreateMutexW and is owned exclusively by this guard.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
        }
    }
}

/// Cursor position, physical pixels.
pub fn cursor_pos() -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: pt is a valid, writable POINT.
        if unsafe { GetCursorPos(&mut pt) } != 0 {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Work area (screen minus taskbar) of the monitor containing the point.
pub fn work_area_at(x: i32, y: i32) -> Option<Rect> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
        };

        // SAFETY: plain value call.
        let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_null() {
            return None;
        }
        let empty = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: empty,
            rcWork: empty,
            dwFlags: 0,
        };
        // SAFETY: monitor is valid; info is writable with cbSize set.
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return None;
        }
        let r = info.rcWork;
        Some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y);
        None
    }
}

/// Windows 11 rounded corners on our (borderless) window. No-op if unsupported.
pub fn round_corners() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

        let title = wide(WINDOW_TITLE);
        // SAFETY: valid NUL-terminated title; we only touch a window owned by this process.
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if hwnd.is_null() {
                return;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != GetCurrentProcessId() {
                return;
            }
            let pref = DWMWCP_ROUND;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &pref as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }
}

/// Release resident memory while hidden (pages come back on demand when shown).
pub fn trim_memory() {
    #[cfg(windows)]
    // SAFETY: pseudo-handle of the current process; (-1, -1) means "trim".
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Clamp that never panics: if the range is empty (panel larger than area), pins to `lo`.
fn clamp_or_lo(v: i32, lo: i32, hi: i32) -> i32 {
    if hi < lo { lo } else { v.clamp(lo, hi) }
}

/// Top-left for a panel of `size` (physical px) near `cursor`, clamped inside `work`.
///
/// The cursor is usually on the taskbar (outside the work area), which tells us where
/// the taskbar is:
/// - below `work.bottom` → bottom edge at `work.bottom - 8`, centered horizontally on cursor;
/// - above `work.top` → top edge at `work.top + 8`, centered horizontally on cursor;
/// - left of `work.left` → left edge at `work.left + 8`, centered vertically on cursor;
/// - right of `work.right` → right edge at `work.right - 8`, centered vertically on cursor;
/// - inside the work area (e.g. launched by shortcut) → same as bottom.
///
/// The result is always clamped inside `work` with an 8 px margin.
pub fn panel_position(cursor: (i32, i32), work: Rect, size: (i32, i32)) -> (i32, i32) {
    let (cx, cy) = cursor;
    let (w, h) = size;

    let (x, y) = if cy >= work.bottom {
        (cx - w / 2, work.bottom - MARGIN - h)
    } else if cy < work.top {
        (cx - w / 2, work.top + MARGIN)
    } else if cx < work.left {
        (work.left + MARGIN, cy - h / 2)
    } else if cx >= work.right {
        (work.right - MARGIN - w, cy - h / 2)
    } else {
        (cx - w / 2, work.bottom - MARGIN - h)
    };

    (
        clamp_or_lo(x, work.left + MARGIN, work.right - MARGIN - w),
        clamp_or_lo(y, work.top + MARGIN, work.bottom - MARGIN - h),
    )
}

/// S4: only https://github.com/...
pub fn is_allowed_url(url: &str) -> bool {
    url.starts_with("https://github.com/")
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>'))
}

/// Opens in the default browser if allowed.
pub fn open_url(url: &str) -> Result<(), String> {
    if !is_allowed_url(url) {
        return Err("URL bloqueada".to_string());
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let op = wide("open");
        let file = wide(url);
        // SAFETY: all string pointers are valid NUL-terminated UTF-16; nulls are allowed.
        let res = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if res as isize > 32 {
            Ok(())
        } else {
            Err(format!("falha ao abrir o navegador (código {})", res as isize))
        }
    }
    #[cfg(not(windows))]
    {
        Err("não suportado neste sistema".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (i32, i32) = (380, 560);
    // 1920x1080 monitor with a 48 px taskbar at the bottom.
    const WORK_BOTTOM_BAR: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1032 };

    #[test]
    fn taskbar_bottom_centers_on_cursor_above_bar() {
        let p = panel_position((1000, 1050), WORK_BOTTOM_BAR, SIZE);
        assert_eq!(p, (1000 - 190, 1032 - 8 - 560));
    }

    #[test]
    fn taskbar_top() {
        let work = Rect { left: 0, top: 48, right: 1920, bottom: 1080 };
        let p = panel_position((700, 20), work, SIZE);
        assert_eq!(p, (700 - 190, 48 + 8));
    }

    #[test]
    fn taskbar_left() {
        let work = Rect { left: 64, top: 0, right: 1920, bottom: 1080 };
        let p = panel_position((30, 500), work, SIZE);
        assert_eq!(p, (64 + 8, 500 - 280));
    }

    #[test]
    fn taskbar_right() {
        let work = Rect { left: 0, top: 0, right: 1856, bottom: 1080 };
        let p = panel_position((1890, 500), work, SIZE);
        assert_eq!(p, (1856 - 8 - 380, 500 - 280));
    }

    #[test]
    fn clamps_at_left_and_right_edges() {
        assert_eq!(panel_position((5, 1050), WORK_BOTTOM_BAR, SIZE).0, 8);
        assert_eq!(panel_position((1915, 1050), WORK_BOTTOM_BAR, SIZE).0, 1920 - 8 - 380);
    }

    #[test]
    fn side_taskbar_clamps_vertically() {
        let work = Rect { left: 64, top: 0, right: 1920, bottom: 1080 };
        assert_eq!(panel_position((30, 10), work, SIZE).1, 8);
        assert_eq!(panel_position((30, 1075), work, SIZE).1, 1080 - 8 - 560);
    }

    #[test]
    fn cursor_inside_work_area_uses_bottom_rule() {
        let p = panel_position((960, 400), WORK_BOTTOM_BAR, SIZE);
        assert_eq!(p, (960 - 190, 1032 - 8 - 560));
    }

    #[test]
    fn negative_coordinate_monitor() {
        // Secondary monitor to the left of / above the primary.
        let work = Rect { left: -1920, top: -1080, right: 0, bottom: -48 };
        assert_eq!(panel_position((-1000, -30), work, SIZE), (-1000 - 190, -48 - 8 - 560));
        assert_eq!(panel_position((-1915, -30), work, SIZE), (-1920 + 8, -48 - 8 - 560));
        assert_eq!(panel_position((-2, -30), work, SIZE), (-8 - 380, -48 - 8 - 560));
    }

    #[test]
    fn panel_larger_than_work_area_pins_to_top_left() {
        let work = Rect { left: 0, top: 0, right: 300, bottom: 400 };
        assert_eq!(panel_position((150, 420), work, SIZE), (8, 8));
    }

    #[test]
    fn allowed_urls() {
        assert!(is_allowed_url("https://github.com/owner/repo/pull/42"));
        assert!(is_allowed_url("https://github.com/owner/repo/pull/42#discussion_r1"));
        assert!(is_allowed_url("https://github.com/"));
    }

    #[test]
    fn blocked_urls() {
        for url in [
            "",
            "http://github.com/owner/repo",
            "https://github.com",
            "https://github.com.evil.com/owner/repo",
            "https://evil.com/https://github.com/",
            "javascript:alert(1)//https://github.com/",
            "HTTPS://GITHUB.COM/owner/repo",
            " https://github.com/owner/repo",
            "https://github.com/owner/repo pull",
            "https://github.com/owner/repo\t",
            "https://github.com/owner/repo\n",
            "https://github.com/owner/\"repo",
            "https://github.com/owner/'repo",
            "https://github.com/owner/\u{0}repo",
        ] {
            assert!(!is_allowed_url(url), "should block: {url:?}");
        }
    }

    #[test]
    fn open_url_rejects_blocked() {
        assert_eq!(open_url("http://example.com"), Err("URL bloqueada".to_string()));
    }
}
