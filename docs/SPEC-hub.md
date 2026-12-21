# Prism — Developer Hub specification

- Status: **approved** (2026-12-21), implemented on branch `feat/hub`
- Workflow: standard-development v1.1 (lightweight spec; E2E disabled)

## Goal
Show the TEN daily summary and the state of the Developer Hub (the Obsidian vault) inside Prism.

## Scope
- A **Hub** card on the Home and a **Hub** system with three tabs: `Daily`, `Pessoal`, `Saúde`.

## Out of scope (this version)
- Editing notes or ticking pending items from Prism (read-only).
- Calling an AI or generating the daily from Prism; the scheduled task does it.
- Note search and the evolution radar.

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| Source | Read local files under the vault folder (Settings; default `%USERPROFILE%\Developer-Brain`) | No server, no new credentials |
| Personal data | Newest `.hub/daily/dados/AAAA-MM-DD.json`, key `pessoal` | Already collected, never mixed with the TEN daily |
| Vault health | `gerar.py` also writes `.hub/daily/dados/check.json` | Prism does not need to run Python |
| Home position | Right below pending reminders, above GitHub | It is the first thing to read in the day, and it is short |
| Markdown | Small renderer for what the daily uses: headings, bullets, bold, links, checkboxes | Avoids a new dependency |

## Requirements
| ID | Requirement |
|---|---|
| D1 | Home card: the daily's "Em uma frase", number of open pending items, and a warning when today's daily is missing on a weekday after 08:30. |
| D2 | `Daily`: today's section, with ‹ › to move between days that have one. Links open the browser; `[[note]]` opens Obsidian. |
| D3 | `Pessoal`: commits and PRs grouped by repository, with the period covered. |
| D4 | `Saúde`: orphan notes, broken links, notes missing from the index, stale projects, and the last run from the log. |
| D5 | Missing folder or unreadable file shows a short pt-BR message on this system only. |
| D6 | Files are read when the panel opens and on refresh, off the UI thread. |

## Acceptance criteria
| ID | Criterion |
|---|---|
| CA1 | Given a daily with 3 open items, the card shows its sentence and `3 pendências`. |
| CA2 | Given no daily today at 09:00 on a Tuesday, the card shows the warning; on Sunday it does not. |
| CA3 | ‹ skips days without a daily section. |
| CA4 | A personal repository never appears in `Daily`. |
| CA5 | With an invalid vault folder, GitHub, ClickUp and Lembretes keep working. |

## Tests
- Unit: section extraction, pending count, day navigation, missing-daily rule, JSON parsing.
- Manual: CA1–CA5.

## Evidence (2026-12-21)
| Criterion | Evidence |
|---|---|
| CA1 | `hub::tests::section_sentence_and_pending`; Home rendered with the real vault |
| CA2 | `hub::tests::missing_daily_rule`, `local_day_crosses_utc_and_year` |
| CA3 | `hub::tests::load_skips_days_without_section` |
| CA4 | `hub::tests::personal_only_and_log` (Pessoal reads only `pessoal`); `Daily` shows the vault note as is, filtered by the collector |
| CA5 | By design (separate state and thread); not exercised in the running app |
| Links | Opening the browser and Obsidian by click: not exercised yet |
