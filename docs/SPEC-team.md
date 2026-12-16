# Prism — Team sprint view specification

- Status: **approved** (2026-12-14), implemented on branch `feat/links`
- Date: 2026-12-14
- Workflow: standard-development v1.1 (lightweight spec; E2E disabled)
- Code revision: _filled in at implementation_

## Goal
Show, in the ClickUp module, every card of the **current sprint** (anyone's), one tab per person,
and link them to their pull requests whoever wrote them, so a card whose PR was merged but that
was never moved stands out (SPEC-links L4/L5).

## Scope
- Find the current sprint list(s) and list their cards, any assignee.
- Tabs: `Meus` (today's list, unchanged) plus one tab per assignee of the sprint cards.
- Link the team's cards to PRs of any author in the organizations of the selected repositories.
- Home: due-date tiles stay personal; the `mover` tile counts the team's alerts.

## Out of scope (this version)
- Past or future sprints; choosing a sprint by hand.
- Any write action on ClickUp or GitHub.
- Sprint folders where the user has never had a card (see Technical decisions).

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| What a sprint is | A ClickUp Sprint list (e.g. `Sprint 29 (1/12/26 - 14/12/26)`) that cards are added to besides their home list ("tasks in multiple lists", `locations`) | How the workspace is organized today |
| Finding the current sprint | From the `locations` of the user's own open tasks (the same request as `Meus`), take the lists' folders (`GET /list/{id}`), list each folder's lists (`GET /folder/{id}/list`) and keep the one whose `start_date`–`due_date` contains now. Folder ids found are remembered for the session | No ids to configure; works across spaces (e.g. REG and AG) as long as the user had a card in that sprint folder |
| Sprint cards | `GET /list/{sprint}/task?include_timl=true&subtasks=true&include_closed=false&page=N` until `last_page` | Includes cards whose home list is elsewhere |
| Which cards | Cards with a value in the stage field ("Etapas Sprint"), not in the done stage, not closed (same rules as C3/C4) | User's rule: "todo card com Etapa Sprint na sprint atual" |
| People tabs | One tab per assignee (username), sorted by name, with the card count; a card with two assignees is in both tabs; cards with no assignee go to `Sem responsável`. Inside a tab, grouped by stage like `Meus` | User's request |
| PRs of the team | Two paged searches (100 per page, up to 1000 each) in a separate request made **after** the GitHub tabs are sent: `is:pr is:open <owners>` and `is:pr is:merged merged:>=<today-30d> <owners>`, `sort:updated-desc`, where `<owners>` = `user:<owner>` for each owner of the selected repositories (works for users and orgs); light fields only (no `reviewDecision`, which makes a page ~6x slower), filtered by the selected repos (R4), kept by the UI across GitHub refreshes | Links cards to PRs nobody on this machine authored or reviewed; ~600 merged PRs a month in the org take ~8 s, so the tabs never wait for them |
| Links | SPEC-links rules applied to every sprint card: PR pills, `mover card` / `PR ainda aberto` alerts, PR-side pills | Same behaviour for everybody |

## Requirements
| ID | Requirement |
|---|---|
| T1 | The ClickUp module shows tabs: `Meus` (unchanged, C3–C7) and one per assignee of the current sprint's cards, `<nome> N`. |
| T2 | A person's tab lists that person's current-sprint cards that have a stage, minus done stage and closed cards, grouped by stage (C5 order, groups collapsible/reorderable as today). |
| T3 | Cards in people tabs look like `Meus` cards, with PR pills and alerts (SPEC-links L3–L6). |
| T4 | The current sprint is found as described above; when none is found, the people tabs are hidden and `Meus` works as today. |
| T5 | GitHub: open PRs and PRs merged in the last 30 days, any author, in the owners of the selected repositories, feed the links (not the GitHub tabs). A team PR the user never authored or reviewed shows `aberto`, never `aprovado` (no review decision fetched). |
| T6 | Home ClickUp card: `atrasadas` / `vence hoje` / `na semana` stay personal; `mover` counts the alerts of every sprint card (mine and the team's, each card once). |
| T7 | The tabs row scrolls sideways when the names do not fit. |
| T8 | ClickUp and GitHub stay read-only (CS3, S1); errors in the team fetch never hide `Meus`. |

## Acceptance criteria
| ID | Criterion |
|---|---|
| CA1 | Given Sprint 29 runs today and has cards of Ana and Bruno, then tabs `Meus`, `Ana N`, `Bruno M` appear and each lists only that person's cards with a stage. |
| CA2 | Given a sprint card by Ana in `Code Review` whose PR (by Ana) was merged yesterday, then her card shows `PR mergeado · mover card` and the Home `mover` counts it. |
| CA3 | Given a card in the done stage or without a stage, then it is not listed in any people tab. |
| CA4 | Given no current sprint is found, then only `Meus` is shown. |
| CA5 | Given the team fetch fails, then `Meus` still shows the user's cards and an error line appears in the people tabs only. |

## Deviations from the approved draft
- Team PRs: paged (the org merges ~600 PRs a month, far above the 100 of the draft), fetched after the
  GitHub tabs in a separate event, without `reviewDecision`; `user:` instead of `org:` so personal
  accounts work too.
- Sprint discovery uses the user's open tasks only (no extra `include_closed` request).

## Tests
- Unit: current sprint selection by dates (inclusive, ms strings, missing dates), sprint card filter
  (stage required, done stage, closed), grouping by assignee (two assignees, none), org list from
  selected repos, Home `mover` counting each card once.
- Manual: CA1–CA5 against the real workspace.
- E2E: disabled (workflow default).
