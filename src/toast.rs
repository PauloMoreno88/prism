//! Reminder toasts (one per reminder, `tag` = its id) and the taskbar attention mark
//! (docs/SPEC-reminders.md R6–R13, RS2–RS4). Everything fails soft: errors are returned as
//! short pt-BR strings and never block the rest of the app.

use crate::reminders::{SNOOZE_MIN, xml_escape};
use std::sync::Arc;

/// AppUserModelID registered under HKCU only for toasts; the process AUMID is left alone (Q18).
pub const APP_ID: &str = "Prism";

/// What the user clicked on a toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Toast body: open the panel on the Lembretes side.
    Open,
    Done(u64),
    /// Reminder id, minutes.
    Snooze(u64, u32),
}

/// Receives toast clicks, on a system thread (only while the toast is on screen, see the spike).
pub type Sink = Arc<dyn Fn(Action) + Send + Sync>;

/// `arguments` of the clicked element, plus the snooze selection (minutes as text).
pub fn parse_action(args: &str, snooze: Option<&str>) -> Option<Action> {
    let id = |s: &str| s.parse::<u64>().ok();
    match args.split_once(':') {
        None if args == "open" => Some(Action::Open),
        Some(("done", n)) => id(n).map(Action::Done),
        Some(("snooze", n)) => {
            let min = snooze.and_then(|m| m.parse().ok()).filter(|m| SNOOZE_MIN.contains(m)).unwrap_or(SNOOZE_MIN[0]);
            id(n).map(|id| Action::Snooze(id, min))
        }
        _ => None,
    }
}

/// Toast XML with escaped text (RS2). `reminder` keeps it on screen until the user acts,
/// which is where its buttons work for an unpackaged app.
pub fn toast_xml(id: u64, body: &str) -> String {
    let options: String = SNOOZE_MIN
        .iter()
        .map(|m| {
            let label = if *m >= 60 { format!("{} h", m / 60) } else { format!("{m} min") };
            format!(r#"<selection id="{m}" content="{label}"/>"#)
        })
        .collect();
    format!(
        r#"<toast scenario="reminder" launch="open" activationType="foreground"><visual><binding template="ToastGeneric"><text>Prism · Lembrete</text><text>{body}</text></binding></visual><actions><input id="snooze" type="selection" defaultInput="{first}">{options}</input><action content="Feito" arguments="done:{id}" activationType="foreground"/><action content="Adiar" arguments="snooze:{id}" activationType="foreground" hint-inputId="snooze"/></actions></toast>"#,
        body = xml_escape(body),
        first = SNOOZE_MIN[0],
    )
}

#[cfg(windows)]
pub use imp::*;

#[cfg(windows)]
mod imp {
    use super::{APP_ID, Sink, parse_action, toast_xml};
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::{IPropertyValue, TypedEventHandler};
    use windows::UI::Notifications::{
        ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::Win32::UI::WindowsAndMessaging::{FLASHW_STOP, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx};
    use windows::core::{HSTRING, IInspectable, Interface};

    const GROUP: &str = "reminders";

    /// Shown toasts, kept alive so their `Activated` handler stays registered.
    fn shown() -> &'static Mutex<HashMap<u64, ToastNotification>> {
        static SHOWN: OnceLock<Mutex<HashMap<u64, ToastNotification>>> = OnceLock::new();
        SHOWN.get_or_init(Default::default)
    }

    /// Registers the toast identity (name and icon) under HKCU (RS3).
    pub fn register() -> Result<(), String> {
        const FAIL: &str = "Não foi possível ativar as notificações do Windows.";
        let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
        let set = |name: &str, value: &str| {
            let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: `key`/`name` are valid NUL-terminated strings; `data` is a live buffer of the given size.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &key,
                    &HSTRING::from(name),
                    REG_SZ.0,
                    Some(data.as_ptr().cast()),
                    (data.len() * 2) as u32,
                )
            }
            .ok()
            .map_err(|_| FAIL.to_owned())
        };
        set("DisplayName", "Prism")?;
        // Best effort: the toast icon, from the bundled logo.
        if let Some(dir) = std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join("Prism")) {
            let icon = dir.join("icon.png");
            if std::fs::create_dir_all(&dir).is_ok()
                && std::fs::write(&icon, include_bytes!("../assets/icons/icon_256.png")).is_ok()
            {
                let _ = set("IconUri", &icon.to_string_lossy());
            }
        }
        Ok(())
    }

    /// Shows (or replaces) the toast of reminder `id` (R6, R12, R13).
    pub fn show(id: u64, body: &str, sink: &Sink) -> Result<(), String> {
        let run = || -> windows::core::Result<()> {
            let doc = XmlDocument::new()?;
            doc.LoadXml(&HSTRING::from(toast_xml(id, body)))?;
            let toast = ToastNotification::CreateToastNotification(&doc)?;
            toast.SetTag(&HSTRING::from(id.to_string()))?;
            toast.SetGroup(&HSTRING::from(GROUP))?;
            let sink = sink.clone();
            toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, args| {
                if let Some(a) = args.as_ref().and_then(|a| a.cast::<ToastActivatedEventArgs>().ok()) {
                    let arguments = a.Arguments().map(|h| h.to_string_lossy()).unwrap_or_default();
                    let snooze = a
                        .UserInput()
                        .ok()
                        .and_then(|v| v.Lookup(&HSTRING::from("snooze")).ok())
                        .and_then(|i| i.cast::<IPropertyValue>().ok())
                        .and_then(|p| p.GetString().ok())
                        .map(|h| h.to_string_lossy());
                    if let Some(action) = parse_action(&arguments, snooze.as_deref()) {
                        sink(action);
                    }
                }
                Ok(())
            }))?;
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)?;
            if let Ok(mut m) = shown().lock() {
                m.insert(id, toast);
            }
            Ok(())
        };
        run().map_err(|_| "Não foi possível mostrar a notificação.".to_owned())
    }

    /// Removes the toast of reminder `id` from the screen and the Action Center.
    pub fn remove(id: u64) {
        if let Ok(mut m) = shown().lock() {
            m.remove(&id);
        }
        if let Ok(h) = ToastNotificationManager::History() {
            let _ = h.RemoveGroupedTagWithId(&HSTRING::from(id.to_string()), &HSTRING::from(GROUP), &HSTRING::from(APP_ID));
        }
    }

    /// Removes every Prism toast (at start: toasts from a previous run have no live handler).
    pub fn clear_all() {
        if let Ok(mut m) = shown().lock() {
            m.clear();
        }
        if let Ok(h) = ToastNotificationManager::History() {
            let _ = h.ClearWithId(&HSTRING::from(APP_ID));
        }
    }

    /// Taskbar attention mark while something is pending (R1, Q8). `ITaskbarList3` overlays fail
    /// on current Windows 11 builds (E_FAIL, even with stock icons), so the button is flashed:
    /// Windows 11 shows it as a red dot on the icon until the window comes to the foreground.
    pub fn set_attention(hwnd: isize, on: bool) {
        let fi = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd: HWND(hwnd as *mut _),
            dwFlags: if on { FLASHW_TRAY | FLASHW_TIMERNOFG } else { FLASHW_STOP },
            uCount: 0,
            dwTimeout: 0,
        };
        // SAFETY: `fi` is a fully initialized FLASHWINFO for our own window.
        unsafe {
            let _ = FlashWindowEx(&fi);
        }
    }
}

#[cfg(not(windows))]
mod imp_stub {
    use super::Sink;
    pub fn register() -> Result<(), String> {
        Err("não suportado neste sistema".into())
    }
    pub fn show(_: u64, _: &str, _: &Sink) -> Result<(), String> {
        Ok(())
    }
    pub fn remove(_: u64) {}
    pub fn clear_all() {}
    pub fn set_attention(_: isize, _: bool) {}
}
#[cfg(not(windows))]
pub use imp_stub::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_toast_clicks() {
        assert_eq!(parse_action("open", None), Some(Action::Open));
        assert_eq!(parse_action("done:7", None), Some(Action::Done(7)));
        assert_eq!(parse_action("snooze:7", Some("30")), Some(Action::Snooze(7, 30)));
        // Unknown minutes fall back to the first option.
        assert_eq!(parse_action("snooze:7", Some("999")), Some(Action::Snooze(7, 5)));
        assert_eq!(parse_action("snooze:x", Some("5")), None);
        assert_eq!(parse_action("rm:1", None), None);
    }

    #[test]
    fn toast_xml_escapes_and_parses_back() {
        let xml = toast_xml(3, r#"Faça 2x: <água> & "chá""#);
        assert!(xml.contains("Faça 2x: &lt;água&gt; &amp; &quot;chá&quot;"));
        assert!(xml.contains(r#"arguments="done:3""#));
        assert!(xml.contains(r#"<selection id="60" content="1 h"/>"#));
        assert!(!xml.contains("<água>"));
    }

}
