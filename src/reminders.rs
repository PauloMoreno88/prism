//! Daily reminders (docs/SPEC-reminders.md): model, fixed-grid scheduler and persistence.
//! Pure logic with the clock passed in (`now`, unix seconds), so it is unit-testable.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Snooze options (R8), minutes.
pub const SNOOZE_MIN: [u32; 4] = [5, 10, 30, 60];
/// Interval presets (R4), minutes.
pub const PRESETS_MIN: [u32; 5] = [15, 30, 60, 120, 180];
pub const MAX_ACTION_CHARS: usize = 60;
pub const MAX_INTERVAL_MIN: u32 = 1440;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: u64,
    pub action: String,
    pub interval_min: u32,
    /// Per-reminder switch (R3).
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Ticks reached and not yet checked or discarded (N).
    #[serde(default)]
    pub pending: u32,
    #[serde(default)]
    pub snoozed_until: Option<i64>,
    #[serde(default)]
    pub last_done: Option<i64>,
    /// Next tick of the fixed grid; None while disarmed. Never persisted: start from zero (Q6).
    #[serde(skip)]
    pub next_tick: Option<i64>,
}

fn yes() -> bool {
    true
}

impl Reminder {
    fn interval_secs(&self) -> i64 {
        i64::from(self.interval_min.clamp(1, MAX_INTERVAL_MIN)) * 60
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminders {
    pub items: Vec<Reminder>,
    #[serde(default)]
    next_id: u64,
}

impl Reminders {
    pub fn get(&self, id: u64) -> Option<&Reminder> {
        self.items.iter().find(|r| r.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Reminder> {
        self.items.iter_mut().find(|r| r.id == id)
    }

    /// Global switch on (or app start): every enabled reminder is anchored at `now` (R2, R5).
    pub fn arm_all(&mut self, now: i64) {
        for r in &mut self.items {
            r.next_tick = r.enabled.then(|| now + r.interval_secs());
        }
    }

    /// Global switch off: no ticks until armed again (R10).
    pub fn disarm_all(&mut self) {
        for r in &mut self.items {
            r.next_tick = None;
        }
    }

    /// Per-reminder switch (R3); re-anchors at `now` when it is turned on under an armed global.
    pub fn set_enabled(&mut self, id: u64, on: bool, global_on: bool, now: i64) {
        if let Some(r) = self.get_mut(id) {
            r.enabled = on;
            r.next_tick = (on && global_on).then(|| now + r.interval_secs());
        }
    }

    /// Creates a reminder (R4); returns its id.
    pub fn add(&mut self, action: &str, interval_min: u32, global_on: bool, now: i64) -> u64 {
        self.next_id = self.next_id.max(self.items.iter().map(|r| r.id).max().unwrap_or(0)) + 1;
        let mut r = Reminder {
            id: self.next_id,
            action: clean_action(action),
            interval_min: interval_min.clamp(1, MAX_INTERVAL_MIN),
            enabled: true,
            pending: 0,
            snoozed_until: None,
            last_done: None,
            next_tick: None,
        };
        r.next_tick = global_on.then(|| now + r.interval_secs());
        self.items.push(r);
        self.next_id
    }

    /// Edits a reminder; a new interval re-anchors it at `now` and keeps N (R11).
    pub fn edit(&mut self, id: u64, action: &str, interval_min: u32, global_on: bool, now: i64) {
        if let Some(r) = self.get_mut(id) {
            r.action = clean_action(action);
            let iv = interval_min.clamp(1, MAX_INTERVAL_MIN);
            if iv != r.interval_min {
                r.interval_min = iv;
                r.next_tick = (r.enabled && global_on).then(|| now + r.interval_secs());
            }
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.items.retain(|r| r.id != id);
    }

    /// ✓: clears every accumulated tick, keeps the grid (R7).
    pub fn check(&mut self, id: u64, now: i64) {
        if let Some(r) = self.get_mut(id) {
            r.pending = 0;
            r.snoozed_until = None;
            r.last_done = Some(now);
        }
    }

    /// Adiar (R8): only while something is pending.
    pub fn snooze(&mut self, id: u64, minutes: u32, now: i64) {
        if let Some(r) = self.get_mut(id).filter(|r| r.pending > 0) {
            r.snoozed_until = Some(now + i64::from(minutes) * 60);
        }
    }

    /// Descartar (R9): N = 0 without marking it done; the grid is kept.
    pub fn discard(&mut self, id: u64) {
        if let Some(r) = self.get_mut(id) {
            r.pending = 0;
            r.snoozed_until = None;
        }
    }

    /// Ids of the reminders that had something pending (their toasts must go).
    pub fn discard_all(&mut self) -> Vec<u64> {
        let ids: Vec<u64> = self.items.iter().filter(|r| r.pending > 0).map(|r| r.id).collect();
        for id in &ids {
            self.discard(*id);
        }
        ids
    }

    /// Advances the clock to `now`; returns the ids whose toast must be shown (R6, R8, R10).
    /// Ticks missed in one go (e.g. the PC slept) add a single N, and the grid jumps ahead.
    pub fn tick(&mut self, now: i64, global_on: bool) -> Vec<u64> {
        let mut fire = Vec::new();
        for r in &mut self.items {
            let armed = global_on && r.enabled;
            let mut show = false;
            if let Some(next) = r.next_tick.filter(|&t| armed && t <= now) {
                let iv = r.interval_secs();
                r.next_tick = Some(next + ((now - next) / iv + 1) * iv);
                r.pending += 1;
                r.snoozed_until = None;
                show = true;
            }
            if r.snoozed_until.is_some_and(|u| u <= now) {
                r.snoozed_until = None;
                show |= armed && r.pending > 0;
            }
            if show {
                fire.push(r.id);
            }
        }
        fire
    }

    /// Earliest instant `tick` has something to do.
    pub fn next_deadline(&self) -> Option<i64> {
        self.items.iter().flat_map(|r| [r.next_tick, r.snoozed_until]).flatten().min()
    }

    /// Reminders with N ≥ 1 (badge and header count, R1).
    pub fn pending_count(&self) -> usize {
        self.items.iter().filter(|r| r.pending > 0).count()
    }

    /// Display order (R15): pending first (larger N first), then by next tick; disarmed last.
    pub fn sorted(&self) -> Vec<&Reminder> {
        let mut v: Vec<&Reminder> = self.items.iter().collect();
        v.sort_by_key(|r| (std::cmp::Reverse(r.pending), r.next_tick.unwrap_or(i64::MAX), r.id));
        v
    }

    // ------------------------------------------------------------ persistence

    /// Missing file = empty; a corrupt file is kept as `.bak` and the list starts empty (R18).
    pub fn load_from(path: &Path) -> Self {
        let Ok(s) = std::fs::read_to_string(path) else { return Self::default() };
        match serde_json::from_str(&s) {
            Ok(r) => r,
            Err(_) => {
                let _ = std::fs::rename(path, path.with_extension("json.bak"));
                Self::default()
            }
        }
    }

    /// Atomic: written to a temp file, then renamed over the old one (R18).
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Erro ao criar pasta de dados: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)
            .and_then(|()| std::fs::rename(&tmp, path))
            .map_err(|e| format!("Erro ao salvar lembretes: {e}"))
    }

    pub fn load() -> Self {
        path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&path().ok_or("APPDATA não definido")?)
    }
}

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Prism").join("reminders.json"))
}

/// Trimmed, single line, at most `MAX_ACTION_CHARS` characters.
pub fn clean_action(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_ACTION_CHARS).collect()
}

/// Toast body (R12).
pub fn toast_body(action: &str, pending: u32) -> String {
    if pending >= 2 { format!("Faça {pending}x: {action}") } else { action.to_owned() }
}

/// "15m", "1h", "1h30m".
pub fn interval_label(min: u32) -> String {
    match (min / 60, min % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}m"),
    }
}

/// Escapes text for XML content and attributes (RS2).
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_000_000;
    const MIN: i64 = 60;

    fn one(iv: u32) -> (Reminders, u64) {
        let mut r = Reminders::default();
        let id = r.add("Beber água", iv, true, T0);
        (r, id)
    }

    #[test]
    fn ticks_accumulate_on_a_fixed_grid() {
        let (mut r, id) = one(60);
        assert!(r.tick(T0 + 59 * MIN, true).is_empty());
        assert_eq!(r.tick(T0 + 60 * MIN, true), vec![id]);
        assert_eq!(r.get(id).unwrap().pending, 1);
        // Checking does not move the grid (R5).
        r.check(id, T0 + 80 * MIN);
        assert_eq!(r.get(id).unwrap().pending, 0);
        assert_eq!(r.get(id).unwrap().last_done, Some(T0 + 80 * MIN));
        assert!(r.tick(T0 + 119 * MIN, true).is_empty());
        assert_eq!(r.tick(T0 + 120 * MIN, true), vec![id]);
        assert_eq!(r.tick(T0 + 180 * MIN, true), vec![id]);
        assert_eq!(r.get(id).unwrap().pending, 2);
        assert_eq!(toast_body("Beber água", 2), "Faça 2x: Beber água");
    }

    #[test]
    fn missed_ticks_in_one_go_add_one_and_keep_the_grid() {
        let (mut r, id) = one(60);
        assert_eq!(r.tick(T0 + 200 * MIN, true), vec![id]);
        assert_eq!(r.get(id).unwrap().pending, 1);
        assert_eq!(r.get(id).unwrap().next_tick, Some(T0 + 240 * MIN));
    }

    #[test]
    fn snooze_refires_and_a_tick_cancels_it() {
        let (mut r, id) = one(60);
        r.tick(T0 + 60 * MIN, true);
        r.snooze(id, 5, T0 + 60 * MIN);
        assert!(r.tick(T0 + 64 * MIN, true).is_empty());
        assert_eq!(r.tick(T0 + 65 * MIN, true), vec![id]);
        assert_eq!(r.get(id).unwrap().pending, 1);
        assert_eq!(r.get(id).unwrap().snoozed_until, None);

        // Snooze 1h at 100 min: the 120 min tick comes first, cancels it and asks for 2x.
        r.snooze(id, 60, T0 + 100 * MIN);
        assert_eq!(r.tick(T0 + 120 * MIN, true), vec![id]);
        assert_eq!(r.get(id).unwrap().pending, 2);
        assert_eq!(r.get(id).unwrap().snoozed_until, None);
        assert!(r.tick(T0 + 160 * MIN, true).is_empty());
    }

    #[test]
    fn snooze_needs_something_pending() {
        let (mut r, id) = one(60);
        r.snooze(id, 5, T0);
        assert_eq!(r.get(id).unwrap().snoozed_until, None);
    }

    #[test]
    fn disarmed_keeps_pending_and_drops_expired_snooze_silently() {
        let (mut r, id) = one(60);
        r.tick(T0 + 60 * MIN, true);
        r.snooze(id, 5, T0 + 60 * MIN);
        r.disarm_all();
        assert!(r.tick(T0 + 500 * MIN, false).is_empty());
        let it = r.get(id).unwrap();
        assert_eq!((it.pending, it.snoozed_until, it.next_tick), (1, None, None));
        assert_eq!(r.pending_count(), 1);
        // Arming again anchors at that moment (R5).
        r.arm_all(T0 + 500 * MIN);
        assert!(r.tick(T0 + 559 * MIN, true).is_empty());
        assert_eq!(r.tick(T0 + 560 * MIN, true), vec![id]);
        assert_eq!(r.get(id).unwrap().pending, 2);
    }

    #[test]
    fn paused_reminder_and_resume_reanchors() {
        let (mut r, id) = one(30);
        r.set_enabled(id, false, true, T0);
        assert!(r.tick(T0 + 100 * MIN, true).is_empty());
        r.set_enabled(id, true, true, T0 + 100 * MIN);
        assert_eq!(r.tick(T0 + 130 * MIN, true), vec![id]);
        // Resuming under a global off does not arm it.
        r.set_enabled(id, false, false, T0);
        r.set_enabled(id, true, false, T0);
        assert_eq!(r.get(id).unwrap().next_tick, None);
    }

    #[test]
    fn edit_reanchors_only_on_new_interval_and_keeps_pending() {
        let (mut r, id) = one(60);
        r.tick(T0 + 60 * MIN, true);
        r.edit(id, "  Beber   água ", 60, true, T0 + 70 * MIN);
        assert_eq!(r.get(id).unwrap().next_tick, Some(T0 + 120 * MIN));
        assert_eq!(r.get(id).unwrap().action, "Beber água");
        r.edit(id, "Beber água", 15, true, T0 + 70 * MIN);
        let it = r.get(id).unwrap();
        assert_eq!((it.pending, it.next_tick), (1, Some(T0 + 85 * MIN)));
    }

    #[test]
    fn discard_all_clears_and_reports() {
        let mut r = Reminders::default();
        let a = r.add("a", 10, true, T0);
        let b = r.add("b", 20, true, T0);
        r.tick(T0 + 10 * MIN, true);
        assert_eq!(r.discard_all(), vec![a]);
        assert_eq!(r.pending_count(), 0);
        assert_eq!(r.get(a).unwrap().last_done, None);
        assert_ne!(a, b);
    }

    #[test]
    fn order_pending_first_then_next_tick() {
        let mut r = Reminders::default();
        let late = r.add("late", 120, true, T0);
        let soon = r.add("soon", 30, true, T0);
        let due = r.add("due", 60, true, T0);
        r.tick(T0 + 60 * MIN, true); // soon (30) and due (60) fire
        r.check(soon, T0 + 60 * MIN);
        let ids: Vec<u64> = r.sorted().iter().map(|x| x.id).collect();
        assert_eq!(ids, vec![due, soon, late]);
    }

    #[test]
    fn next_deadline_is_the_earliest() {
        let (mut r, id) = one(60);
        assert_eq!(r.next_deadline(), Some(T0 + 60 * MIN));
        r.tick(T0 + 60 * MIN, true);
        r.snooze(id, 5, T0 + 60 * MIN);
        assert_eq!(r.next_deadline(), Some(T0 + 65 * MIN));
    }

    #[test]
    fn ids_stay_unique_after_removal() {
        let mut r = Reminders::default();
        let a = r.add("a", 10, true, T0);
        r.remove(a);
        assert_ne!(r.add("b", 10, true, T0), a);
    }

    #[test]
    fn persistence_roundtrip_and_corrupt_fallback() {
        let dir = std::env::temp_dir().join(format!("prism-rem-{}", std::process::id()));
        let path = dir.join("reminders.json");
        assert_eq!(Reminders::load_from(&path), Reminders::default());

        let (mut r, id) = one(60);
        r.tick(T0 + 60 * MIN, true);
        r.save_to(&path).unwrap();
        let back = Reminders::load_from(&path);
        let it = back.get(id).unwrap();
        // Pending survives restarts; the grid does not (start from zero).
        assert_eq!((it.pending, it.next_tick, it.action.as_str()), (1, None, "Beber água"));

        std::fs::write(&path, "not json").unwrap();
        assert_eq!(Reminders::load_from(&path), Reminders::default());
        assert!(path.with_extension("json.bak").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn text_helpers() {
        assert_eq!(xml_escape(r#"<a & "b" 'c'>"#), "&lt;a &amp; &quot;b&quot; &apos;c&apos;&gt;");
        assert_eq!(clean_action(&"x".repeat(80)).chars().count(), MAX_ACTION_CHARS);
        assert_eq!(clean_action("a\nb"), "a b");
        assert_eq!(interval_label(15), "15m");
        assert_eq!(interval_label(120), "2h");
        assert_eq!(interval_label(90), "1h30m");
        assert_eq!(toast_body("x", 1), "x");
    }
}
