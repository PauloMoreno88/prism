//! Win32 integration: single instance, cursor/monitor geometry, panel placement, safe URL opening.

pub const WINDOW_TITLE: &str = "Prism";

/// Margin (physical px) kept between the panel and the work-area edges.
const MARGIN: i32 = 8;
/// Gap between the taskbar and the panel (physical px).
const TASKBAR_GAP: i32 = 20;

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

/// Prepares our borderless, transparent window for the panel the app paints itself:
/// dark mode, Windows 11 rounded corners and no DWM border. No-op if unsupported.
pub fn style_window(hwnd: isize) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
        };
        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        // SAFETY: `hwnd` is our own window, given by eframe; attributes are plain i32 values.
        unsafe {
            let set = |attr: i32, value: i32| {
                DwmSetWindowAttribute(
                    hwnd,
                    attr as u32,
                    &value as *const _ as *const core::ffi::c_void,
                    std::mem::size_of_val(&value) as u32,
                );
            };
            // Windows 11 rounds the window (8 px), clipping the acrylic blur with it; the app
            // paints its panel with the same radius. No DWM border: the panel has its own.
            set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
            set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
            set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE as i32);
        }
    }
    #[cfg(not(windows))]
    let _ = hwnd;
}

/// Removes `WS_CAPTION` when present: with it, Windows draws a 1px line on top of the
/// frameless window. winit adds it back on minimize/restore, so call this every frame
/// (one `GetWindowLongPtrW` when there is nothing to do).
pub fn strip_caption(hwnd: isize) {
    #[cfg(windows)]
    // SAFETY: `hwnd` is our own window, given by eframe.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SetWindowLongPtrW, SetWindowPos, WS_CAPTION,
        };
        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let caption = WS_CAPTION as isize;
        if style & caption != 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style & !caption);
            let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags);
            // The frame change can drop the composition settings: apply them again.
            enable_acrylic(hwnd as isize);
        }
    }
    #[cfg(not(windows))]
    let _ = hwnd;
}

/// Moves our window next to `cursor` (see [`panel_position`]), in physical pixels and using
/// the window's real size, so a DPI change while it moves cannot skew the result.
/// Returns false when it could not (no geometry); the caller may fall back to egui.
pub fn place_window(hwnd: isize, cursor: (i32, i32)) -> bool {
    #[cfg(windows)]
    // SAFETY: `hwnd` is our own window, given by eframe; `r` is a writable RECT.
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
        };
        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        let Some(work) = work_area_at(cursor.0, cursor.1) else { return false };
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(hwnd, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top {
            return false;
        }
        let (x, y) = panel_position(cursor, work, (r.right - r.left, r.bottom - r.top));
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, cursor);
        false
    }
}

/// Acrylic blur behind the window through `SetWindowCompositionAttribute` (accent policy).
/// Unlike the DWM system backdrop, it needs no window frame, so it works on our caption-less
/// window; Windows 11's corner rounding clips it. The app paints its own tint on top.
pub fn enable_acrylic(hwnd: isize) {
    #[cfg(windows)]
    // SAFETY: undocumented but stable user32 export, looked up at runtime (skipped if absent);
    // both structs are `repr(C)` and outlive the call.
    unsafe {
        use windows_sys::Win32::Graphics::Dwm::{DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow};
        use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

        #[repr(C)]
        struct AccentPolicy {
            state: u32,
            flags: u32,
            /// Tint, 0xAABBGGRR. Alpha must not be 0 or the blur is not drawn.
            gradient: u32,
            animation: u32,
        }
        #[repr(C)]
        struct CompositionData {
            attribute: u32,
            data: *mut core::ffi::c_void,
            size: usize,
        }
        type SetWca = unsafe extern "system" fn(windows_sys::Win32::Foundation::HWND, *mut CompositionData) -> i32;
        const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
        const WCA_ACCENT_POLICY: u32 = 19;

        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        // Per-pixel alpha of our (GL) surface, as winit sets up for transparent windows.
        let empty = CreateRectRgn(0, 0, -1, -1);
        let bb = DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION, fEnable: 1, hRgnBlur: empty, fTransitionOnMaximized: 0 };
        DwmEnableBlurBehindWindow(hwnd, &bb);
        DeleteObject(empty);

        let user32 = GetModuleHandleW(wide("user32.dll").as_ptr());
        let Some(f) = GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr().cast()) else { return };
        let set: SetWca = std::mem::transmute(f);
        let mut policy = AccentPolicy { state: ACCENT_ENABLE_ACRYLICBLURBEHIND, flags: 2, gradient: 0x0128_2a2f, animation: 0 };
        let mut data = CompositionData {
            attribute: WCA_ACCENT_POLICY,
            data: (&mut policy as *mut AccentPolicy).cast(),
            size: std::mem::size_of::<AccentPolicy>(),
        };
        set(hwnd, &mut data);
    }
    #[cfg(not(windows))]
    let _ = hwnd;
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

/// `dd/mm HH:MM` in the local time zone (UTC when the conversion is unavailable).
pub fn local_datetime(unix: i64) -> String {
    #[cfg(windows)]
    // SAFETY: plain value structs passed by pointer to stack locals.
    unsafe {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
        // FILETIME: 100 ns intervals since 1601-01-01.
        let ticks = (unix + 11_644_473_600) as u64 * 10_000_000;
        let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        if FileTimeToSystemTime(&ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
        {
            return format!("{:02}/{:02} {:02}:{:02}", local.wDay, local.wMonth, local.wHour, local.wMinute);
        }
    }
    let (secs, days) = (unix.rem_euclid(86_400), unix.div_euclid(86_400));
    let (_, m, d) = civil_from_days(days);
    format!("{d:02}/{m:02} {:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// Days since 1970-01-01 -> (year, month, day) (Howard Hinnant's algorithm).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Clamp that never panics: if the range is empty (panel larger than area), pins to `lo`.
fn clamp_or_lo(v: i32, lo: i32, hi: i32) -> i32 {
    if hi < lo { lo } else { v.clamp(lo, hi) }
}

/// Top-left for a panel of `size` (physical px) near `cursor`, clamped inside `work`.
///
/// The cursor is usually on the taskbar (outside the work area), which tells us where
/// the taskbar is:
/// - below `work.bottom` → bottom edge at `work.bottom - 20`, centered horizontally on cursor;
/// - above `work.top` → top edge at `work.top + 20`, centered horizontally on cursor;
/// - left of `work.left` → left edge at `work.left + 20`, centered vertically on cursor;
/// - right of `work.right` → right edge at `work.right - 20`, centered vertically on cursor;
/// - inside the work area (e.g. launched by shortcut) → same as bottom.
///
/// The result is always clamped inside `work` with an 8 px margin.
pub fn panel_position(cursor: (i32, i32), work: Rect, size: (i32, i32)) -> (i32, i32) {
    let (cx, cy) = cursor;
    let (w, h) = size;

    let (x, y) = if cy >= work.bottom {
        (cx - w / 2, work.bottom - TASKBAR_GAP - h)
    } else if cy < work.top {
        (cx - w / 2, work.top + TASKBAR_GAP)
    } else if cx < work.left {
        (work.left + TASKBAR_GAP, cy - h / 2)
    } else if cx >= work.right {
        (work.right - TASKBAR_GAP - w, cy - h / 2)
    } else {
        (cx - w / 2, work.bottom - TASKBAR_GAP - h)
    };

    (
        clamp_or_lo(x, work.left + MARGIN, work.right - MARGIN - w),
        clamp_or_lo(y, work.top + MARGIN, work.bottom - MARGIN - h),
    )
}

/// Secret from the Windows Credential Manager (generic credential `target`), as UTF-8.
pub fn read_secret(target: &str) -> Option<String> {
    #[cfg(windows)]
    // SAFETY: `t` is a NUL-terminated UTF-16 string; on success `cred` points to a CREDENTIALW
    // whose blob is `CredentialBlobSize` bytes, copied before `CredFree`.
    unsafe {
        use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW};
        let t = wide(target);
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        if CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 || cred.is_null() {
            return None;
        }
        let c = &*cred;
        let bytes = if c.CredentialBlob.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
        };
        CredFree(cred as *const _);
        String::from_utf8(bytes).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        None
    }
}

/// Stores a secret in the Windows Credential Manager (only this Windows user can read it).
pub fn write_secret(target: &str, secret: &str) -> Result<(), String> {
    #[cfg(windows)]
    // SAFETY: every pointer refers to live buffers that outlive the call.
    unsafe {
        use windows_sys::Win32::Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
        };
        let mut t = wide(target);
        let mut user = wide("Prism");
        let mut blob = secret.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: t.as_mut_ptr(),
            UserName: user.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        if CredWriteW(&cred, 0) != 0 { Ok(()) } else { Err("Não foi possível salvar o token no Windows.".into()) }
    }
    #[cfg(not(windows))]
    {
        let _ = (target, secret);
        Err("não suportado neste sistema".into())
    }
}

/// Removes a secret from the Windows Credential Manager (missing is fine).
pub fn delete_secret(target: &str) {
    #[cfg(windows)]
    // SAFETY: `t` is a NUL-terminated UTF-16 string.
    unsafe {
        use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
        let t = wide(target);
        CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0);
    }
    #[cfg(not(windows))]
    let _ = target;
}

/// S4/CS4: only https://github.com/... and https://app.clickup.com/...
pub fn is_allowed_url(url: &str) -> bool {
    (url.starts_with("https://github.com/") || url.starts_with("https://app.clickup.com/"))
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>'))
}

/// Opens in the default browser if allowed.
pub fn open_url(url: &str) -> Result<(), String> {
    if !is_allowed_url(url) {
        return Err("URL bloqueada".to_string());
    }
    shell_open(url)
}

/// Opens a vault note in Obsidian; the names are percent-encoded, so only this link shape gets out.
pub fn open_note(vault: &str, target: &str) -> Result<(), String> {
    shell_open(&crate::hub::note_url(vault, target))
}

fn shell_open(url: &str) -> Result<(), String> {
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
            Err(format!("falha ao abrir o link (código {})", res as isize))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err("não suportado neste sistema".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        // 2024-02-29 (leap day) and 2026-12-08.
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(20_795), (2026, 12, 8));
        assert_eq!(local_datetime(0).len(), "dd/mm HH:MM".len());
    }

    const SIZE: (i32, i32) = (380, 560);
    // 1920x1080 monitor with a 48 px taskbar at the bottom.
    const WORK_BOTTOM_BAR: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1032 };

    #[test]
    fn taskbar_bottom_centers_on_cursor_above_bar() {
        let p = panel_position((1000, 1050), WORK_BOTTOM_BAR, SIZE);
        assert_eq!(p, (1000 - 190, 1032 - 20 - 560));
    }

    #[test]
    fn taskbar_top() {
        let work = Rect { left: 0, top: 48, right: 1920, bottom: 1080 };
        let p = panel_position((700, 20), work, SIZE);
        assert_eq!(p, (700 - 190, 48 + 20));
    }

    #[test]
    fn taskbar_left() {
        let work = Rect { left: 64, top: 0, right: 1920, bottom: 1080 };
        let p = panel_position((30, 500), work, SIZE);
        assert_eq!(p, (64 + 20, 500 - 280));
    }

    #[test]
    fn taskbar_right() {
        let work = Rect { left: 0, top: 0, right: 1856, bottom: 1080 };
        let p = panel_position((1890, 500), work, SIZE);
        assert_eq!(p, (1856 - 20 - 380, 500 - 280));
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
        assert_eq!(p, (960 - 190, 1032 - 20 - 560));
    }

    #[test]
    fn negative_coordinate_monitor() {
        // Secondary monitor to the left of / above the primary.
        let work = Rect { left: -1920, top: -1080, right: 0, bottom: -48 };
        assert_eq!(panel_position((-1000, -30), work, SIZE), (-1000 - 190, -48 - 20 - 560));
        assert_eq!(panel_position((-1915, -30), work, SIZE), (-1920 + 8, -48 - 20 - 560));
        assert_eq!(panel_position((-2, -30), work, SIZE), (-8 - 380, -48 - 20 - 560));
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
    fn clickup_task_urls_allowed() {
        assert!(is_allowed_url("https://app.clickup.com/t/86abc"));
        assert!(!is_allowed_url("https://app.clickup.com.evil.io/t/1"));
        assert!(!is_allowed_url("https://clickup.com/t/1"));
        assert!(!is_allowed_url("https://app.clickup.com/t/1 x"));
    }

    #[test]
    fn open_url_rejects_blocked() {
        assert_eq!(open_url("http://example.com"), Err("URL bloqueada".to_string()));
    }
}
