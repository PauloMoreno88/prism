# Prism — Daily reminders specification

- Status: **approved** (2026-12-13), implemented on branch `feat/reminders`
- Date: 2026-12-13
- Workflow: standard-development v1.1 (lightweight spec; Grill Me required by the user; E2E disabled)
- Code revision: _filled in at implementation_

## Goal
Turn Prism into a hub of small tools: add a third side, **Lembretes**, with recurring daily
reminders ("Beber água, a cada 1h"). When an interval comes due, Prism shows a Windows toast and a
badge on its taskbar button until the user checks the reminder off, snoozes it, or discards it.
Missed intervals add up ("Faça 2x: Beber água").

## Scope
- A third segment in the header switch: `GitHub N · ClickUp M · Lembretes P`.
- Reminder list with inline create/edit, check, snooze, discard, pause, delete.
- A global on/off switch (on whenever the app starts) and a per-reminder on/off.
- Native Windows toasts (one per reminder, replaced in place) and a taskbar overlay badge.
- Persistence of reminders and their state in `%APPDATA%\Prism\reminders.json`.

## Out of scope (this version)
- Days of the week, time windows, schedules anchored to clock times.
- Reminders while Prism is closed or the PC is off (no background service, no scheduled task).
- Quantities ("300 ml × 2"): only the multiplier `Nx` is shown.
- COM toast activator (toast buttons working with Prism closed).
- History/statistics of completed reminders.

## Glossary
- **Armed**: the global switch is on **and** the reminder's own switch is on.
- **Anchor**: the instant a reminder became armed (app start with global on, global switched on,
  reminder switched on, or reminder interval edited).
- **Tick**: `anchor + k × interval`, k ≥ 1 (fixed grid).
- **Pending count (N)**: ticks reached and not yet checked or discarded.

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| Scheduling | Fixed grid from the anchor; evaluated on the UI side from a 1 s repaint timer when the Lembretes data has an armed reminder (`request_repaint_after`) | No new thread; timing precision of seconds is enough |
| Start from zero | On app start the anchor is "now"; ticks missed while Prism was closed, or while disarmed, never count | User decision (Q6/c): no punishment for turning the PC on |
| Toast | WinRT `ToastNotificationManager::CreateToastNotifierWithId("Prism")`, XML template with `tag = reminder id`, `group = "reminders"`, default sound | `tag` lets a new tick replace the old toast and lets check/discard remove it from the Action Center (`ToastNotificationHistory::Remove`) |
| App identity | Register `HKCU\Software\Classes\AppUserModelId\Prism` (`DisplayName`, `IconUri`) at startup; **do not** set the process AUMID | Keeps the current taskbar pin and grouping untouched (Q18/a) |
| Toast buttons | `Feito` and `Adiar` (selection input 5m/10m/30m/1h) handled through the toast `Activated` event in the running process; body click opens the panel on Lembretes | Prism is running whenever reminders fire. **Spike first**: if activation from the Action Center does not reach the process, drop the buttons, keep click-to-open, and record the deviation |
| Badge | `FlashWindowEx(FLASHW_TRAY \| FLASHW_TIMERNOFG)` while any reminder has N ≥ 1, `FLASHW_STOP` at zero; set again on every tick and whenever the panel hides. Windows 11 renders it as a red dot on the taskbar icon | `ITaskbarList3::SetOverlayIcon` fails on this Windows build (see Badge finding) |
| Dependency | `windows` crate (features `UI_Notifications`, `Data_Xml_Dom`, `Foundation`, `Foundation_Collections`, `Win32_UI_WindowsAndMessaging`, `Win32_System_Registry`) | WinRT toasts are not reachable from `windows-sys` |
| Storage | `reminders.json`: definitions + state (`pending`, `snoozed_until`, `last_done`, `enabled`); the global switch is **not** persisted (always on at start) | Q3: pending survives restarts until checked/discarded |
| Module | New `src/reminders.rs` (pure model + scheduler, unit-testable with an injected clock) and `src/toast.rs` (toast, badge, AUMID registration) | Keeps `platform.rs` focused; toast/badge share the `windows` crate |

## Requirements
| ID | Requirement |
|---|---|
| R1 | The header switch gains a third segment `Lembretes P` (P = reminders with N ≥ 1); the chosen side keeps being remembered (`Source::Reminders`). |
| R2 | The Lembretes side has a global switch at the top, **on every time the app starts**. Off = no ticks, no new toasts. |
| R3 | Each reminder has its own on/off (via `⋯ › Pausar/Retomar`). A paused reminder keeps its pending count and shows `pausado`. |
| R4 | A reminder is: action name (required, ≤ 60 chars) and interval in minutes (presets 15m, 30m, 1h, 2h, 3h or custom 1–1440). |
| R5 | When a reminder becomes armed, its anchor is "now"; ticks fall on `anchor + k × interval`. Checking does not move the grid. |
| R6 | Each tick: N += 1, any snooze is cancelled, a toast is shown (replacing that reminder's previous toast), the badge is updated. |
| R7 | **Check (✓)**: N = 0, snooze cleared, `last_done = now`, its toast removed, badge updated. One check clears all accumulated ticks. |
| R8 | **Adiar ▾** (only when N ≥ 1): 5m, 10m, 30m, 1h. N, the badge and the toast in the Action Center are kept; at the end of the snooze, if still armed and N ≥ 1, the toast pops up again (replacing the previous one) with the current N. A tick arriving first cancels the snooze (R6). |
| R9 | **Descartar** on a card (when N ≥ 1) and **Descartar tudo** in the header (with confirmation): N = 0, snooze cleared, toasts removed, badge updated; the grid is kept. `last_done` is not changed. |
| R10 | While disarmed (global off or reminder paused): no ticks, no toasts; pending counts and badge stay; a snooze that expires meanwhile is dropped silently (the reminder stays pending). |
| R11 | Editing a reminder's interval re-anchors it at "now" and keeps N. Deleting a reminder removes its toast and updates the badge. |
| R12 | Toast text: title `Prism · Lembrete`; body `<ação>` when N = 1, `Faça Nx: <ação>` when N ≥ 2. Clicking the toast opens the panel on the Lembretes side. |
| R13 | Toast buttons `Feito` (= R7) and `Adiar` with a 5m/10m/30m/1h selection (= R8), subject to the activation spike (see Technical decisions). |
| R14 | Card: line 1 muted — `a cada 1h · próximo 11:47` / `adiado até 10:35` / `pausado`; line 2 the action name; pill `Nx` in ATTENTION when N ≥ 1, else `feito 10:12` muted (if done today) or none; actions ✓, Adiar ▾, Descartar, ⋯ (Editar, Pausar/Retomar, Excluir). |
| R15 | Order: N ≥ 1 first (larger N first), then by next tick time; no groups. |
| R16 | "+ Novo lembrete" opens an inline form (action, interval preset/custom) at the top of the list; the same form edits an existing reminder. |
| R17 | Empty state: "Nenhum lembrete. Crie o primeiro com + Novo lembrete." |
| R18 | Reminders and state persist in `%APPDATA%\Prism\reminders.json`, written atomically on every change; a corrupt file is renamed to `reminders.json.bak` and the list starts empty. |

## Security / robustness requirements
| ID | Requirement |
|---|---|
| RS1 | No network access; no secrets involved. |
| RS2 | Toast XML is built with escaped user text (the action name is never concatenated raw into XML). |
| RS3 | The registry write touches only `HKCU\Software\Classes\AppUserModelId\Prism`; failure to register disables toasts (badge and list keep working) and shows a short pt-BR notice. |
| RS4 | Toast or badge failures never crash or block the GitHub/ClickUp sides. |

## Acceptance criteria
| ID | Criterion |
|---|---|
| CA1 | Given "Beber água" every 1 min created at T, then at T+1min a toast "Beber água" appears, the card shows `1x` and the taskbar badge shows `1`. |
| CA2 | Given CA1 not checked, at T+2min the toast is replaced by "Faça 2x: Beber água" (only one toast for it in the Action Center) and the card shows `2x`. |
| CA3 | Given N = 2, when ✓ is clicked, then the card shows `feito HH:MM`, the toast disappears from the Action Center and the badge clears (if no other pending). |
| CA4 | Given N = 1 and Adiar 5m, then the badge and the toast in the Action Center stay, and the toast pops up again after 5 min with N = 1, unless a tick arrives first, in which case it returns as `2x`. |
| CA5 | Given the global switch off, then no toast appears past several intervals, pending/badge remain; switching it on re-anchors every reminder at that moment. |
| CA6 | Given pending reminders, after restarting Prism the pending counts are restored, the switch is on, and no ticks missed while closed are added. |
| CA7 | Given Descartar tudo confirmed, then every N = 0, all reminder toasts are removed and the badge clears. |
| CA8 | Given an action name with `<`, `&` or quotes, then the toast shows it literally. |
| CA9 | The GitHub and ClickUp sides behave exactly as before. |

## Tests
- Unit (`reminders.rs`, injected clock): tick computation and accumulation, snooze vs tick
  precedence, check/discard semantics, re-anchoring on enable/edit, disarmed behaviour with expiring
  snooze, ordering, badge count, JSON round-trip and corrupt-file fallback, XML escaping.
- Manual: CA1–CA9 on the real machine; spike for toast `Activated` from popup and Action Center.
- E2E: disabled (workflow default).

## Spike result (2026-12-13)
Toast `Activated` reaches the running process when a button is clicked **on the on-screen popup**
(`args=snooze, snooze=60`), but **not** from the Action Center (no COM activator). Hence:
- Toasts use `scenario="reminder"`: they stay on screen until the user acts, which is where the
  buttons work. A new tick replaces the toast (same `tag`), so at most one per reminder.
- A toast clicked from the Action Center does nothing; the list in the app remains the source of truth.

## Badge finding (2026-12-13)
On Windows 11 26H2 (build 26300) `ITaskbarList3::HrInit` returns `E_NOTIMPL` and `SetOverlayIcon`
returns `E_FAIL` for any icon (ours, a stock `IDI_WARNING`, or `NULL`), even on a fresh window after
`TaskbarButtonCreated`, while `SetProgressState` works. Changing the window icon (`WM_SETICON`) does
not change a pinned button either. `FlashWindowEx` does work and is shown as a red dot on the icon,
so the badge uses it. It carries no number: the count stays in the `Lembretes P` segment.

## Deviations from the approved draft
- R1/Q8: the taskbar badge is a red attention dot without a number (Badge finding above); it
  clears when the panel comes to the foreground and returns when the panel hides if still pending.
- R12: clicking the toast body opens the panel only from the on-screen popup (spike above).
- R13: buttons kept, effective only on the on-screen popup (spike above).
- Startup: toasts left by a previous run are cleared (their click handler died with that process);
  pending counts and the badge are restored from `reminders.json`.
- Ticks missed in one go (PC asleep with Prism running) add a single `N` and the grid jumps ahead,
  instead of one toast per missed tick.
- Module split: `src/toast.rs` instead of `src/platform.rs` (see Technical decisions).

## Next phases
- Time windows / days of the week per reminder.
- Quantity per tick ("300 ml" → "600 ml").
- COM activator so toast buttons work with Prism closed; optional autostart with Windows.
