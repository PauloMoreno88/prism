# Prism — MVP specification

- Status: **approved**, MVP implemented
- Date: 2026-12-08

## Goal
A lightweight, secure native Windows app **pinned to the taskbar** like any other app. Clicking its icon opens a flyout panel listing the GitHub pull requests that need your attention.

## Scope
- Panel with 3 sections: My open PRs · Review requested · With open threads.
- Settings screen to choose which repositories are monitored.
- Periodic background refresh.

## Out of scope (MVP)
- Write actions on GitHub (approve, comment, resolve threads).
- Own OAuth flow / multiple accounts.
- Toast notifications and taskbar badge (see "Next phases").
- Installer/MSIX, auto-update, macOS/Linux.

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| Language/UI | Rust + `eframe`/egui (glow renderer) | Native, no WebView, small footprint |
| HTTP | `ureq` + `rustls` (ring provider) on a worker thread | No async runtime, few dependencies, no heavy C build |
| API | GitHub GraphQL `https://api.github.com/graphql` | One request covers PRs and review threads |
| Auth | Token read from `gh auth token` at runtime (fallback: `GITHUB_TOKEN`) | Fastest setup; the app stores nothing |
| Config | `%APPDATA%\Prism\config.json` (selected repos, refresh interval) | Simple, no secrets |
| Repo filter | Global search + local filtering by selected repos | GitHub search queries are limited to 256 chars |

### Taskbar behavior
- Regular process with its own taskbar button → the user pins it ("Pin to taskbar").
- Single instance: launching again only brings the existing panel to front.
- Borderless window (~380×560). On **restore** it positions itself above the cursor/taskbar icon, inside the work area.
- On **focus loss** or `Esc` → minimizes (the button stays on the taskbar). Clicking the icon again restores it.
- "Quit" button in the panel exits the process.

## Requirements
| ID | Requirement |
|---|---|
| R1 | List open PRs authored by the user (`is:pr is:open author:@me`). |
| R2 | List open PRs with review requested from the user (`is:pr is:open review-requested:@me`). |
| R3a | "Open threads": the user's PRs with ≥1 unresolved review thread. |
| R3b | "Open threads": other people's PRs with ≥1 unresolved thread **started by the user**. |
| R4 | Every list is filtered by the repositories selected in the settings. |
| R5 | Settings list accessible repos (owner, collaborator, org member) with search and checkboxes; saved to `config.json`. |
| R6 | Each item shows `owner/repo`, `#number`, `@author` (omitted on the user's own PRs), title, time since update and open thread count (when applicable). Clicking opens the PR in the browser. |
| R6a | Inside each owner group, PRs are sub-grouped by repository (A–Z), each repo with a collapsible sub-header `repo · n` (open by default, state kept for the session, all open while selecting); PRs keep their order (most recently updated first) within a repo. |
| R7 | Automatic refresh every N minutes (default 5) and a "Refresh" button. |
| R8 | Taskbar behavior described above (pinnable, single instance, minimizes on focus loss). |
| R9 | Clear states: loading, empty, error (e.g. `gh` not logged in, offline, rate limit). |
| R10 | Minimal dark UI in GitHub style (Primer dark palette: `#0d1117`, `#161b22`, `#30363d`, `#e6edf3`, `#7d8590`, `#4493f8`, `#3fb950`, `#d29922`, `#f85149`); system Segoe UI font. |
| R11a | "Prontos": the user's non-draft PRs with ≥1 review by someone else and no unresolved thread (also listed in "Meus"). |
| R11b | "Prontos": other people's non-draft PRs the user reviewed (`reviewed-by:@me`) with no unresolved thread, by anyone. |
| R11c | "Prontos": other people's non-draft PRs with review requested from the user (directly or via a team) that someone other than the author already reviewed, with no unresolved thread. They stay in "Revisão" too. Section title: "De outras pessoas". |
| R11e | For R11a and R11c, "reviewed" also counts a bot's review summary comment (`<!-- pr-review-summary -->`, e.g. Claude's GitHub review, among the last 5 comments) whose `"reviewed_head"` is the PR's current head commit: such bots review through a plain comment and threads, never a formal review. |
| R11d | Other people's open PRs whose latest review by the user is an approval go to "Prontos" › "De outras pessoas" (open threads and drafts included) and leave "Revisão" and "Apontamentos › Que eu fiz" (and so the Home counts). |

## Security requirements
| ID | Requirement |
|---|---|
| S1 | Read-only: the app only sends GraphQL queries (no mutations). |
| S2 | The token is never written to disk, logs or error messages. |
| S3 | Network access only to `api.github.com` over HTTPS (`rustls`). |
| S4 | Only URLs starting with `https://github.com/` are opened in the browser. |
| S5 | `Cargo.lock` is versioned; `cargo audit` reports no known vulnerabilities. |

> Accepted MVP risk: the `gh` token has the `repo` scope (write access). Mitigated by S1/S2; to be replaced by a read-only fine-grained PAT or OAuth Device Flow in a later phase.

## Acceptance criteria
- **AC1 (R1–R3)**: with repos selected, the 3 sections match what GitHub shows on the web for the same repos.
- **AC2 (R4–R5)**: unselecting a repo and saving removes its PRs on the next refresh; settings persist across restarts.
- **AC3 (R6, S4)**: clicking an item opens the correct PR in the default browser.
- **AC4 (R8)**: pinned exe; clicking opens the panel near the icon; clicking outside minimizes; a second click reopens; a second launch does not create a new window.
- **AC5 (R9)**: with `gh` logged out, the panel shows an error suggesting `gh auth login`.
- **AC6 (performance)**: release build < 10 MB; idle RAM (minimized, working set) < 40 MB.
  - Measured 2026-12-08: exe ~5.3 MB; minimized ~1 MB working set (trimmed on minimize); visible ~8 MB working set; ~80 MB private commit, mostly paged out (NVIDIA OpenGL driver on a machine where the discrete GPU drives the display). DX12/wgpu was tested at ~430 MB (loads both GPU drivers) and discarded.
- **AC7 (S1–S5)**: code review confirms no mutations, no token logging and no other hosts; `cargo audit` is clean.

## Tests
- Unit: GraphQL JSON parsing (fixtures), open-thread rules (R3a/R3b), repo filter (R4), URL validation (S4), config load/save, panel placement, relative time.
- Manual: AC1, AC4, AC5, AC6.

## Next phases
1. Counter badge on the taskbar icon (`ITaskbarList3::SetOverlayIcon`).
2. Toast notifications for new review requests / new threads.
3. Start with Windows.
4. Fine-grained PAT or OAuth Device Flow + Windows Credential Manager.

## Build prerequisites
- Rust (`rustup`, toolchain `stable-x86_64-pc-windows-msvc`).
- Visual Studio Build Tools 2022 with the "Desktop development with C++" workload.
