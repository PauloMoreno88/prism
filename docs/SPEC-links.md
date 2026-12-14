# Prism — Task ↔ PR links specification

- Status: **approved** (2026-12-14), implemented on branch `feat/links`
- Date: 2026-12-14
- Workflow: standard-development v1.1 (lightweight spec; E2E disabled)
- Code revision: _filled in at implementation_

## Goal
Connect each ClickUp task to its GitHub pull requests, so a glance shows whether a task's PR was
already merged and whether the task's stage kept up with it (and the other way round), instead of
checking both systems by hand.

## Scope
- Link a task to a PR when the task id appears in the PR title or branch name.
- PRs considered: every PR the GitHub side already lists (Meus, Revisão, Apontamentos, Prontos),
  plus PRs **merged in the last 30 days** that the user authored or reviewed.
- Task card: one pill per linked PR with its state, and an alert when stage and PR disagree.
- PR card: a pill with the linked task id and its stage, also for tasks outside the user's list (looked up by id).
- Home: the ClickUp card counts the tasks with an alert.
- Settings: an optional "merge stage" for the stage check.

## Out of scope (this version)
- Any write action (moving the task, commenting on the PR).
- Links declared elsewhere (task description, PR body, ClickUp's own GitHub integration).
- PRs by other people that the user never authored or reviewed.
- Alerts (L4/L5) for tasks outside the user's list: they only get the PR-side pill.
- PRs closed without merge (they simply stop counting).

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| Matching | Task key (`custom_id`, e.g. `AB-123`; else the raw task id) found in the PR title or `headRefName`, case-insensitive, as a whole token: the characters around it must not be letters or digits (`AB-123` does not match `AB-1234`; `feat/AB-123-login` and `[AB-123]` do). A raw id also matches inside `CU-<id>`. | No configuration; it is how branches and titles are already written |
| Merged PRs | Two more searches in the existing GraphQL request: `is:pr is:merged author:@me merged:>=<today-30d>` and `is:pr is:merged reviewed-by:@me -author:@me merged:>=<today-30d>`, 50 each, filtered by the selected repos (R4) | One request per refresh, as today |
| Branch | `headRefName` added to the `Pr` fragment | Needed for matching |
| Where links are computed | A pure function on the UI side over the snapshot and the tasks (new `links.rs`) | Both sides refresh independently; no worker coupling; easy to test |
| Stage order | The board order of the stage field (`Tasks.stages`) | Same order the groups already use |
| Org-specific names | The merge stage is a local setting with an empty default | Public repo must not carry organization details |

## Requirements
| ID | Requirement |
|---|---|
| L1 | A task is linked to every considered PR whose title or branch contains its key as a whole token (rules above). A PR may link to several tasks and a task to several PRs. |
| L2 | PR state for a link: `mergeado` (merged), `aprovado` (open, approved), `aberto` (open, any other decision), `draft` (open draft). |
| L3 | Task card: below the title, one pill per linked PR `PR #<n> · <state>` (muted; `aprovado` green; `mergeado` accent), at most 2, then `+N`. |
| L4 | Alert `PR mergeado · mover card` (ATTENTION) on a task whose linked PRs are **all** merged and whose stage is before the merge stage (or any stage when no merge stage is set). |
| L5 | Alert `PR ainda aberto` (ATTENTION) on a task at or after the merge stage with at least one linked open PR. Only when a merge stage is set. |
| L6 | Alerts come first among the task pills; the due-date pill (C7) is kept after them. With `PR mergeado · mover card` the PR pills are omitted (they would repeat it). Pills wrap to a new row when they do not fit. |
| L7 | PR card (GitHub side): one pill `<key> · <stage>` (muted) per linked visible task, at most 2, then `+N`. |
| L8 | Home ClickUp card (H6) gains a tile `mover` = tasks with an L4 or L5 alert (ATTENTION when > 0); it opens the ClickUp system. |
| L9 | Settings, ClickUp section: "Etapa de merge", a dropdown of the board's stages plus "Nenhuma" (free text only while the stages are unknown); a saved value missing from the board shows `(não existe no quadro)`. Matched trimmed, case-insensitive. |
| L11 | PRs mentioning `<PREFIX>-<digits>` (prefixes taken from the user's own custom ids) for a task not in the user's list: the task is fetched with `GET /task/{id}?custom_task_ids=true&team_id=…` (any assignee, closed and done included; at most 20 per refresh; ids restricted to letters, digits and `-`), cached for the session, re-fetched after each tasks refresh, and shown on the PR card as in L7. |
| L10 | Without a ClickUp token or without GitHub repos selected, nothing changes on either side. |

## Security requirements
| ID | Requirement |
|---|---|
| LS1 | GitHub stays read-only (queries only, S1); ClickUp stays `GET` only (CS3). |
| LS2 | The merge stage lives only in the local `config.json`, never in the repository. |

## Acceptance criteria
| ID | Criterion |
|---|---|
| CA1 | Given task `AB-12` and an open PR on branch `feat/AB-12-login`, then the task shows `PR #<n> · aberto` and the PR shows `AB-12 · <stage>`. |
| CA2 | Given task `AB-12` and a PR titled `AB-123 …`, then there is no link. |
| CA3 | Given a task whose only PR was merged 3 days ago and whose stage is before the merge stage, then the task shows `PR mergeado · mover card` and the Home tile `mover` counts it. |
| CA4 | Given merge stage `Homologação`, a task in `Homologação` and its PR still open, then the task shows `PR ainda aberto`. |
| CA5 | Given a task with one merged and one open PR before the merge stage, then no L4 alert. |
| CA6 | Given no merge stage set, then L5 never appears and L4 applies to every visible stage. |
| CA7 | A PR merged more than 30 days ago is not considered. |

## Deviations from the approved draft
- L6/L9/L11 added after the first manual test (2026-12-14): repeated pills under the move alert, a typo in the free-text merge stage silently disabling it, and PRs whose task is not assigned to the user showing no pill.

## Tests
- Unit (`links.rs`): token matching (boundaries, case, `CU-` prefix, title vs branch), PR state,
  L4/L5 rules with and without a merge stage, several PRs per task, Home `mover` count.
- Unit (`github.rs`): merged searches parsed and filtered by repo; `headRefName` parsed.
- Manual: CA1–CA7 against the real workspace.
- E2E: disabled (workflow default).
