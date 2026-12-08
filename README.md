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
| **Mine** | Your open pull requests |
| **Review** | Pull requests where your review was requested |
| **Threads** | Two sections: **on my PRs** (unresolved threads others left on your PRs) and **started by me** (unresolved threads you opened on other people's PRs) |

Inside each tab, PRs are grouped by organization/owner (your own repos first). Groups start collapsed; click to expand, and drag a group header to reorder — the order is saved and shared by all tabs.

Click a PR to open it in your browser. Click outside the panel (or press `Esc`) and it tucks back into the taskbar.

## Highlights

- **Native and light** — Rust + [egui](https://github.com/emilk/egui), no WebView. ~5 MB executable, ~1 MB resident memory while hidden.
- **Read-only and safe** — only GraphQL *queries* are sent to `api.github.com`; the token is never stored or logged; only `https://github.com/` links are opened.
- **No extra login** — reuses your [GitHub CLI](https://cli.github.com/) session (`gh auth token`), with `GITHUB_TOKEN` as a fallback.
- **You choose the repos** — pick which repositories to watch in the settings screen.
- **GitHub look** — minimal dark UI based on the Primer dark palette.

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
  "group_order": ["my-org", "me"]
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
