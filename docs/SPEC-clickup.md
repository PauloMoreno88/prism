# Prism — ClickUp tasks specification

- Status: **approved** (2026-12-09), implemented
- Date: 2026-12-09
- Workflow: standard-development v1.1 (lightweight spec; E2E disabled)
- Code revision: _filled in at implementation_

## Goal
Show, next to the GitHub pull requests, the ClickUp tasks assigned to the user that are not
finished yet, in the same flyout and visual language, so one glance covers code and tasks.

## Scope
- A `GitHub | ClickUp` switch in the header; each side keeps its own content.
- ClickUp side: one list of open tasks assigned to the user, grouped by stage.
- "Not finished" = task status not of type closed or done (e.g. *Fechado*, *Feito*) **and** its stage field is not the configured "done" stage.
- Settings: ClickUp token, workspace, stage field name and done stage.
- Background refresh of both sides on the existing interval.

## Out of scope (this version)
- Linking tasks and PRs (e.g. `AG-123` in a PR title/branch) — see `SPEC-links.md`.
- Any write action on ClickUp (change status, comment, assign).
- Per-space/list filtering, more than one workspace at a time, OAuth.
- Tabs on the ClickUp side.

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| API | ClickUp REST v2 `https://api.clickup.com/api/v2`, `ureq` on the existing worker | No new dependencies |
| Auth | Personal token (`pk_…`), header `Authorization: <token>` | ClickUp has no CLI like `gh`; simplest supported method |
| Token storage | Windows Credential Manager (`CredWriteW`/`CredReadW`/`CredDeleteW`, target `Prism/ClickUp`) | Never in `config.json`, never in the repo; protected by the user's Windows account |
| Query | `GET /team/{team}/task?assignees[]={me}&subtasks=true&include_closed=false&page=N` until `last_page` | One paged call covers all lists; closed tasks excluded server-side |
| Stage filter | Client-side, by the custom field **name** from settings; a task is hidden when its selected option name equals the done stage (case-insensitive, trimmed) | No field/option ids to configure; renaming options keeps working |
| Fallback | If no stage field is configured, or a task does not have it, only the closed-status rule applies | Works for any ClickUp setup |
| Grouping | By stage, in the dropdown's own option order; "Sem etapa" last; groups collapsible and reorderable like owners today | Reads like the sprint board |
| Org-specific names | Stage field name and done stage are settings with empty defaults; the user's values live only in the local config | Public repo must not carry organization details |

## Requirements
| ID | Requirement |
|---|---|
| C1 | Header shows a segmented switch `GitHub N · ClickUp M` replacing the "Pull requests" title (N = your PRs + review requests, M = listed tasks); the chosen side is remembered across restarts. |
| C2 | GitHub side is unchanged (tabs Meus / Revisão / Apontamentos, AI review, batch). |
| C3 | ClickUp side lists open tasks assigned to the user (`include_closed=false`), subtasks included. |
| C4 | Tasks whose stage field (by configured name) equals the configured done stage are excluded. |
| C5 | Tasks are grouped by stage, in dropdown option order; tasks without the field/value go to "Sem etapa", last. Within a group: most recently updated first. |
| C6 | Groups are collapsible (open by default) and drag-reorderable; the order persists (`clickup.stage_order`), the collapsed state lasts for the session, like the GitHub owner groups. |
| C7 | Card: line 1 = task id (`custom_id` if enabled, else `#id`) + relative update time; line 2 = name (max 2 rows); pill = due date (red when overdue; the stage is already the group, so no stage pill); subtasks show `↳ <parent name>` in muted text. Click opens the task URL in the browser. |
| C8 | Parent names are resolved from the same result set when possible, otherwise via `GET /task/{parent}`, cached for the session, at most 20 lookups per refresh. |
| C9 | Both sides refresh in the background on the configured interval; the ⟳ button refreshes the visible side. ClickUp is fetched only when a token is configured. |
| C10 | Settings get a "ClickUp" section: token field (write-only, shows "configurado ✓" and a "Remover" action), workspace dropdown (auto-selected when there is only one), stage field name, done stage. |
| C11 | Without a token, the ClickUp side shows "Configure o token do ClickUp nas Configurações" with a button that opens Settings. |
| C12 | ClickUp errors (invalid token, no connection, rate limit) appear only on the ClickUp side and never block GitHub. |

## Security requirements
| ID | Requirement |
|---|---|
| CS1 | The token is stored only in Windows Credential Manager; never written to `config.json`, logs, or error messages. |
| CS2 | The token is sent only to `https://api.clickup.com` over TLS. |
| CS3 | Read-only: only `GET` requests. |
| CS4 | Opening a task URL goes through the existing safe `open_url`, whose allowlist gains `https://app.clickup.com/`. |
| CS5 | Error messages shown to the user are fixed pt-BR strings; API bodies are never displayed verbatim beyond a short sanitized message. |

## Acceptance criteria
| ID | Criterion |
|---|---|
| CA1 | Given a token and assigned tasks, when the ClickUp side is opened, then every open assigned task not in the done stage is listed, grouped by stage in option order. |
| CA2 | Given a task whose stage is the done stage (any letter case), then it is not listed. |
| CA3 | Given a task whose status is closed or done (e.g. *Feito*), then it is not listed, even with no stage field configured. |
| CA4 | Given a task without the stage value, then it is listed under "Sem etapa", the last group. |
| CA5 | Given a subtask, then it shows `↳ <parent name>`. |
| CA6 | Given a due date in the past, then the due pill is red. |
| CA7 | Given an invalid token, then the ClickUp side shows the token error and the GitHub side still works. |
| CA8 | Given no token, then the empty state with the Settings button is shown and no ClickUp request is made. |
| CA9 | After restarting the app, the last chosen side and the group order are restored. |
| CA10 | `config.json` and the repository never contain the token or organization-specific names. |

## Tests
- Unit: task parsing (custom_id fallback, dates in ms strings, null due date, subtasks), stage filter
  (case/trim, missing field, value as option index or option id), grouping/order, paging
  (`last_page`), error mapping never containing the token, URL allowlist for ClickUp.
- Manual: CA1–CA9 against the real workspace; memory check against the current build.
- E2E: disabled (workflow default).

## Deviations from the approved draft
- C6/CA9: collapsed groups are not persisted, matching the existing GitHub groups (only the order is).
- C7: no stage pill, since each card already sits under its stage group.

## Next phases
- ~~Link tasks ↔ PRs by task id in PR title/branch~~ — done, `SPEC-links.md`.
- Filter by space/list; per-stage notifications.
