<p align="center">
  <img src="assets/icons/icon_256.png" width="128" alt="Prism logo">
</p>

<h1 align="center">Prism</h1>

<p align="center">
  Your GitHub pull requests, ClickUp tasks, daily reminders and work summary, one click away on the Windows taskbar.
</p>

---

Prism is a tiny native Windows app that lives on your taskbar. Click its icon and a flyout panel shows the pull requests that need your attention, split into three lists:

| Tab | What it shows |
|---|---|
| **Mine** | Your open pull requests, tagged *aprovado*, *mudanças pedidas* or *conflito* |
| **Review** | Pull requests where your review was requested |
| **Threads** | Two sections: **on my PRs** (unresolved threads others left on your PRs) and **started by me** (unresolved threads you opened on other people's PRs) |

Inside each tab, PRs are grouped by organization/owner (your own repos first). Groups start collapsed; click to expand, and drag a group header to reorder — the order is saved and shared by all tabs.

### AI review (optional)

In the **Mine** and **Review** tabs, each PR has a **Revisar** button. It starts a coding agent (Claude Code or Codex) in a new tab of a Herdr space, with a prompt asking it to review that PR independently (by default, with a `pr-review` skill). Configure the agents, the Herdr space, the working folder and the prompt in **Settings › Revisão com IA**; with more than one agent, a menu lets you pick which one to use. Several reviews can run at the same time.

To review many PRs at once, click **Selecionar** in the Review tab, check the PRs (a group header checks the whole group; shortcuts select all or only the not-yet-reviewed ones, drafts excluded), pick the AI in the bottom bar and click **Revisar N**. One agent is started per PR, at most *Revisões simultâneas* at a time (default 3); the others wait in a queue (*na fila*).

Prism follows the agent's terminal and shows the last review on the card, in every tab: *em revisão*, then *revisado* or *falhou* with the local date and time. This history is kept in `%APPDATA%\Prism\reviews.json` and an entry is dropped once its PR is merged or closed.

Agents run unattended, with approvals decided automatically instead of asked: Claude Code in auto mode (`--permission-mode auto`), Codex with `--approve-for-me`.

### ClickUp tasks (optional)

The **ClickUp** system shows the open tasks assigned to you (subtasks included), grouped by stage like a sprint board. A task is hidden when its status is closed or done (e.g. *Fechado*, *Feito*) or when its stage is the one you mark as done.

Set it up in **Settings › ClickUp**: paste a personal API token (*ClickUp › Settings › Apps › API Token*), pick the workspace if you have more than one, and type the name of the dropdown custom field that holds the stage and the stage that means "done". The token is kept in the **Windows Credential Manager** (entry `Prism/ClickUp`), never in the config file. Each card shows the task id (the custom id when enabled), its parent for subtasks, and the due date (red when overdue); click it to open the task.

### Daily reminders

The **Lembretes** system keeps recurring reminders such as *Beber água, every 1h*. Create one with **+ Novo lembrete** (presets 15m–3h or a custom number of minutes). While the **Lembrar** switch is on (it is on every time Prism starts), each reminder fires on a fixed grid counted from the moment it was switched on: a Windows notification pops up and Prism's taskbar button gets a red attention dot (the number of pending reminders shows on the Home).

If you skip one, the next interval accumulates it: the card and the notification ask for *Faça 2x: Beber água*. On the card, **✓ Feito** clears everything accumulated, **Adiar** snoozes for 5m, 10m, 30m or 1h, and **Descartar** zeroes it without marking it done (**Descartar tudo** does it for every reminder). The notification has the same **Feito** / **Adiar** buttons; it stays on screen until you act, because Windows only delivers those clicks while it is on screen. Nothing fires while Prism is closed or the switch is off, and intervals missed meanwhile are not counted; what was already pending is kept in `%APPDATA%\Prism\reminders.json` until you clear it.

### Developer Hub (optional)

The **Hub** system reads a local Obsidian vault (default `%USERPROFILE%\Developer-Brain`, changed in **Settings › Hub**) and never writes to it. **Daily** shows the work summary of each day, with ‹ › between days and links to PRs and notes; **Pessoal** lists commits and PRs of personal repositories; **Saúde** shows the last run of the daily task and the notes that need care (orphans, broken links, missing from the index, stale projects). The files are written by the vault's own scheduled task; the expected layout is in `docs/SPEC-hub.md`.

Click a PR to open it in your browser. Click outside the panel and it tucks back into the taskbar; `Esc` goes back to the Home, and on the Home it hides the panel.

### Home

Prism opens on a **Home** with one card per system, so the most important things show at a glance:

| Card | What it shows |
|---|---|
| **Lembretes** | On top while something is pending, with **✓ Feito** and **Adiar** right there; otherwise one "tudo em dia · próximo às HH:MM" line at the end |
| **Hub** | The day in one sentence, how many items are pending, and a warning when a weekday's daily was not generated |
| **GitHub** | Tiles for reviews waiting for you (drafts excluded), your PRs with changes requested or conflicts, and open threads; the 3 most urgent PRs |
| **ClickUp** | Overdue, due today and due this week; a bar of tasks per stage; the 3 tasks due first |

Click a card's title (or a tile) to open that system; `‹ Início` or `Esc` brings you back. A system that is not set up shows a shortcut to its settings.

## Highlights

- **Native and light** — Rust + [egui](https://github.com/emilk/egui), no WebView. ~5 MB executable, ~1 MB resident memory while hidden.
- **Read-only and safe** — only GraphQL *queries* are sent to `api.github.com` and only `GET` requests to `api.clickup.com`; tokens are never written to files or logs; only `https://github.com/` and `https://app.clickup.com/` links are opened, plus `obsidian://open` links built by the app for notes of your vault.
- **No extra login** — reuses your [GitHub CLI](https://cli.github.com/) session (`gh auth token`), with `GITHUB_TOKEN` as a fallback.
- **You choose the repos** — pick which repositories to watch in the settings screen.
- **Windows 11 look** — translucent acrylic panel with rounded corners, PRs as cards, GitHub accent colors.

## Requirements

- Windows 10/11
- [GitHub CLI](https://cli.github.com/) logged in (`gh auth login`), or a `GITHUB_TOKEN` environment variable

## Install

Build from source (see below), then install for the current user — no admin rights needed:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -Build -Launch
```

This copies the app to `%LOCALAPPDATA%\Programs\Prism` and creates a Start Menu shortcut. Search for **Prism** in Windows Search, right-click it and choose **Pin to taskbar**.

On first launch the settings screen opens: select the repositories you want to follow and click save.

## Build from source

Prerequisites:

- [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc`)
- Visual Studio Build Tools with the **Desktop development with C++** workload

```powershell
cargo build --release   # target\release\prism.exe
cargo test
```

## Configuration

Settings are stored in `%APPDATA%\Prism\config.json`:

```json
{
  "repos": ["owner/repo"],
  "refresh_minutes": 5,
  "group_order": ["my-org", "me"],
  "review": {
    "agents": [
      { "name": "claude", "command": "claude" },
      { "name": "codex", "command": "codex.cmd" }
    ],
    "prompt": "Use a skill pr-review para revisar de forma independente o PR {url}. ...",
    "space": "skills",
    "cwd": "C:\\path\\to\\skills"
  },
  "clickup": {
    "team_id": "",
    "stage_field": "Stage",
    "done_stage": "Done",
    "stage_order": []
  },
  "source": "github"
}
```

No credentials are written to this file: the ClickUp token lives in the Windows Credential Manager.

## Project structure

```
src/
  main.rs       entry point, window options, wiring
  app.rs        UI: panel, tabs, settings screen, window behavior
  github.rs     token lookup, GraphQL queries and parsing
  worker.rs     background thread: periodic refresh
  platform.rs   Win32: single instance, panel placement, safe URL opening
  config.rs     settings persistence
  model.rs      shared types and worker messages
  review.rs     AI review: starts an agent in a Herdr space through `hc`
  clickup.rs    ClickUp: read-only REST calls, task parsing and stage filter
assets/
  prism.svg     logo source
  icons/        generated icons (app.ico, PNGs, window icon)
tools/icongen/  renders assets/prism.svg into assets/icons/
scripts/        install script
docs/           specifications (MVP, ClickUp tasks)
```

Regenerate the icons after editing the logo:

```powershell
cd tools\icongen
cargo run --release -- ..\..\assets\prism.svg ..\..\assets\icons
```

## Notes

- The UI text is currently in Brazilian Portuguese.
- See [docs/SPEC.md](docs/SPEC.md) for requirements, security notes and the roadmap.

## License

[MIT](LICENSE)
