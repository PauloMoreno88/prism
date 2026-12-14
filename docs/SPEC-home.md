# Prism — Home specification

- Status: **approved** (2026-12-13), implemented on branch `feat/home`
- Date: 2026-12-13
- Workflow: standard-development v1.1 (lightweight spec; E2E disabled)
- Code revision: _filled in at implementation_

## Goal
Prism now gathers three systems (GitHub, ClickUp, Lembretes). Add a **Home** screen that shows one
dashboard card per system with what matters most at a glance, and becomes the way into each system.

## Scope
- A Home screen, shown when Prism starts, with one card per system: key numbers, a short list of
  the most urgent items, and quick actions for reminders.
- Navigation: a card opens its system; inside a system the header shows `‹ Início` and the system
  name. The `GitHub · ClickUp · Lembretes` switch is removed, and its counters live only on the cards.
- Unconfigured systems still get a compact card with a shortcut to Settings.

## Out of scope (this version)
- Charts other than the ClickUp stage bar; history/trends.
- Reordering, hiding or resizing cards.
- New API calls: the Home only reads data the app already fetches.

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| Screen state | `view: Option<Source>` in the app (None = Home), not persisted; every launch opens the Home | Q1/b: the Home is the landing screen. `Config.source` is dropped (old files still load: unknown fields are ignored) |
| Metrics | Pure functions over `Snapshot`, `Tasks` and `Reminders` (new `src/home.rs`), unit-tested with a fixed `now` | Same split as the other features: logic testable, UI thin |
| Layout | Fixed order: Lembretes (only when something is pending), GitHub, ClickUp, then the Lembretes "tudo em dia" line at the end | Q4/a: predictable |
| Visual | Cards in the existing style (CARD fill, CARD_STROKE, radius 8); big numbers as clickable tiles; lists reuse the muted meta line + title of the current cards | Q6: numbers and short lists read at a glance in 380 px |
| "Today" / "week" | Local calendar day via `platform::local_datetime`; week = the next 7 days from now | No new time-zone code |

## Requirements
| ID | Requirement |
|---|---|
| H1 | Prism opens on the Home. Hiding and reopening the panel keeps the current screen; a reminder toast click still opens the Lembretes system directly. |
| H2 | The header no longer has the system switch. On the Home it shows the logo, `Prism`, the status line, and ⟳ (refreshes GitHub and ClickUp), ⚙ and ✕. Inside a system it shows `‹ Início` + the system name, then the controls it has today. |
| H3 | `Esc` inside a system goes back to the Home (after closing the batch selection, as today); `Esc` on the Home hides the panel. |
| H4 | Clicking a card's title area opens that system. |
| H5 | **GitHub card**: four tiles — `revisar` (review requests that are not drafts), `mudanças` (my PRs with changes requested), `conflitos` (my PRs with a conflict), `apontamentos` (unresolved threads on my PRs + started by me). A tile opens the system on its tab (Revisão, Meus, Meus, Apontamentos). Below, up to 3 PRs: review requests oldest first, then my PRs with changes requested or conflict, oldest update first; a click opens the PR in the browser. |
| H6 | **ClickUp card**: three tiles — `atrasadas` (due before now; red when > 0), `vence hoje` (due later today), `na semana` (due in the next 7 days, after today). A thin bar shows tasks per stage in board order (no-stage last, muted), with the stage names on hover. Below, up to 3 tasks with a due date, earliest first (overdue ones in red); a click opens the task. Tiles open the ClickUp system. |
| H7 | **Lembretes card**: every reminder with N ≥ 1, each with `Nx`, its action, `✓ Feito` and `Adiar ▾` (same behaviour as in the system, R7/R8). Header: `próximo às HH:MM` or `desligado`. With nothing pending the card becomes one line `Lembretes · tudo em dia · próximo às HH:MM`, placed last. |
| H8 | Unconfigured systems: GitHub without repositories → `Nenhum repositório selecionado · Configurar`; ClickUp without a token → `ClickUp não configurado · Configurar`; no reminders → `Nenhum lembrete · Criar`. Configurar opens the matching Settings page; Criar opens the Lembretes system with the new-reminder form. |
| H9 | Loading/error per card: a spinner line while the first fetch runs; on error the card shows the existing short pt-BR message with `Tentar novamente`, and the last data when there is some. One system failing never blocks the others. |
| H10 | The Home scrolls when it does not fit; counts update live after every refresh and reminder change. |

## Acceptance criteria
| ID | Criterion |
|---|---|
| CA1 | Starting Prism shows the Home; the system switch is gone. |
| CA2 | Given 2 review requests (1 draft), 1 own PR with changes requested and 1 with conflict, the GitHub tiles read 1 / 1 / 1 and the list shows the non-draft request first. |
| CA3 | Clicking `revisar` opens GitHub on the Revisão tab; `‹ Início` and `Esc` return to the Home. |
| CA4 | Given one task due yesterday, one due later today and one in 3 days, the ClickUp tiles read 1 / 1 / 1, `atrasadas` is red, and the overdue task is listed first in red. |
| CA5 | Given a pending reminder, it shows at the top of the Home with `2x`; `✓ Feito` on the Home clears it, its toast and the taskbar mark, and the card collapses to the "tudo em dia" line at the end. |
| CA6 | Without a ClickUp token, the ClickUp card offers `Configurar`, which opens Settings › ClickUp. |
| CA7 | A GitHub error shows on the GitHub card only; ClickUp and Lembretes keep working. |
| CA8 | Memory stays in the current range (hidden ≈ 1–2 MB private, open ≈ 2–3 MB). |

## Tests
- Unit (`home.rs`): GitHub tile counts (drafts excluded, threads summed), urgent PR selection and
  order, ClickUp buckets around midnight and the 7-day edge, stage bar order with no-stage last,
  urgent task order, reminder card mode (pending list vs "tudo em dia").
- Manual: CA1–CA8.
- E2E: disabled (workflow default).

## Deviations from the approved draft
- H5: the threads tile reads `threads` (not `apontamentos`), which fits the 4-tile row at 380 px; it
  still opens the Apontamentos tab.
- H2: on the Home the header has no status line; each card shows its own `Atualizado há …`
  (the line still appears when AI reviews are running).
