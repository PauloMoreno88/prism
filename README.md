<p align="center">
  <img src="assets/icons/icon_256.png" width="128" alt="Prism logo">
</p>

<h1 align="center">Prism</h1>

<p align="center">
  Your GitHub pull requests, one click away on the Windows taskbar.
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

In the **Review** tab, each PR has a **Revisar** button. It starts a coding agent (Claude Code or Codex) in a new tab of a Herdr space, with a prompt asking it to review that PR independently (by default, with a `pr-review` skill). Configure the agents, the Herdr space, the working folder and the prompt in **Settings › Revisão com IA**; with more than one agent, a menu lets you pick which one to use. Several reviews can run at the same time.

To review many PRs at once, click **Selecionar** in the Review tab, check the PRs (a group header checks the whole group; shortcuts select all or only the not-yet-reviewed ones, drafts excluded), pick the AI in the bottom bar and click **Revisar N**. One agent is started per PR, at most *Revisões simultâneas* at a time (default 3); the others wait in a queue (*na fila*).

Prism follows the agent's terminal and shows the last review on the card, in every tab: *em revisão*, then *revisado* or *falhou* with the local date and time. This history is kept in `%APPDATA%\Prism\reviews.json` and an entry is dropped once its PR is merged or closed.

Agents run without full access: Claude Code with `--permission-mode acceptEdits` and only `gh`, `git`, `bash` and `jq` allowed; Codex with `--approve-for-me`.

Click a PR to open it in your browser. Click outside the panel (or press `Esc`) and it tucks back into the taskbar.

## Highlights

- **Native and light** — Rust + [egui](https://github.com/emilk/egui), no WebView. ~5 MB executable, ~1 MB resident memory while hidden.
- **Read-only and safe** — only GraphQL *queries* are sent to `api.github.com`; the token is never stored or logged; only `https://github.com/` links are opened.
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
  }
}
```

No credentials are ever written to disk.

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
assets/
  prism.svg     logo source
  icons/        generated icons (app.ico, PNGs, window icon)
tools/icongen/  renders assets/prism.svg into assets/icons/
scripts/        install script
docs/SPEC.md    MVP specification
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
