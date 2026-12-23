# Prism — YouTube system specification

- Status: **implemented** on branch `feat/youtube` (2026-12-22), version 0.2; approved by the user on 2026-12-22 ("aprovo tudo")
- Workflow: complex-development v1.1 (formal spec; unit tests required; E2E disabled). It ships together with the bot spec in `bot-videos/docs/specs/bot-videos.md`.
- Request: user, 2026-12-21 (Claude Code conversation in `bot-videos`).

## Goal
Make each video the night bot finished easy to upload by hand: one card per video with copy buttons. Also let the user switch the 02:00 schedule on and off, and see what the bot did last time.

## Scope
- A **YouTube** card on the Home and a **YouTube** system (`Source::YouTube`, `Page::YouTube`).
- Package cards, the schedule switch, and the last-run summary with the error trail.

## Out of scope (this version)
- Uploading to YouTube, or any YouTube API or browser call (user decision after the ToS risk review).
- Starting a run now, editing packages, or regenerating thumbnails from Prism.

## Technical decisions
| Topic | Decision | Rationale |
|---|---|---|
| Source | Read local files written by the bot: package folders under `Settings → YouTube → packages folder` (default `%USERPROFILE%\Documents\Vellum\Pacotes`) and `<bot folder>\estado\ultima-execucao.json` (default `…\Projetos\bot-videos`) | Same model as the Hub system: no server, no credentials |
| Writes | Only `subido`/`subidoEm` in `pacote.json` (atomic temp + rename), and the calendar state file (below) | The bot owns everything else |
| Schedule | Run `node <bot folder>\bot.mjs agendar ligar\|desligar\|status` off the UI thread, and parse its one-line JSON | Task Scheduler logic lives in one place, the bot |
| Clipboard | egui `ctx.copy_text` | No new dependency |
| Open folder | `explorer.exe /select,"<thumbnail>"` through the existing `ShellExecuteW` helper | Opens the folder with the thumbnail selected |
| Calendar mark | "✓ Já subi" also writes `Calendario-YouTube.estado.js` next to the calendar (`window.ESTADO_BOT = {"1-es": {"pub": true}}`), which the calendar page merges with its localStorage | The calendar keeps its localStorage and still shows what was uploaded; needs a one-line change in the calendar HTML (bot spec, Decisions) |

## Requirements
| ID | Requirement |
|---|---|
| Y1 | Home card: `N vídeos prontos para subir`, plus a red line when the last run ended `falhou` or `parcial`. |
| Y2 | Package card (newest first by `prontoEm`, only `subido: false`): channel, `lang`, calendar date, title, duration, ready time and warnings. |
| Y3 | Buttons per card: `Copiar título`, `Copiar descrição`, `Copiar tags`, `Copiar caminho do vídeo`, `Abrir pasta`, `✓ Já subi`. A copy shows `Copiado!` for 1.5 s (the panel font has no "✓" glyph). |
| Y4 | `Já subi` sets `subido: true` and `subidoEm` in `pacote.json`, writes the calendar mark, and moves the card to a collapsed `Subidos` list (last 20). |
| Y5 | Top of the system: a `Rodar às 02:00` switch showing the state from `agendar status`, and the next run time. |
| Y6 | Last run: start, end, result, one line per channel (result, stage, warnings), waits for the Codex quota. On error: the message, the last 20 actions and a link that opens the screenshot. |
| Y7 | A missing folder, unreadable JSON or a missing `node` shows a short pt-BR message in this system only. |
| Y8 | Files are read when the system opens, on refresh and every 5 min (every 20 s while the bot runs, Y9), off the UI thread. |
| Y9 | Live status from the bot's `estado/agora.json` (user request, 2026-12-23): an `Agora` block at the top of the system (what the bot is doing, what it is waiting for and until when, each channel's stage) and one line on the Home card. No heartbeat for 3 min while running → `Sem sinal do bot há N min`. A stopped bot shows `Bot parado · terminou …`. |

## Acceptance criteria
| ID | Criterion |
|---|---|
| CA1 | With 3 packages (`subido: false`) and 1 uploaded, the Home shows `3 vídeos prontos para subir` and the system shows 3 cards. |
| CA2 | `Copiar descrição` puts the exact `descricao` (chapters and emojis included) on the clipboard. |
| CA3 | After `✓ Já subi`, `pacote.json` has `subido: true`, the card leaves the list, and `Calendario-YouTube.estado.js` has the package `id` with `pub: true`. A restart keeps it that way. |
| CA4 | Switch on → `agendar status` reports `ligado`; switch off → `desligado`. A command failure reverts the switch and shows the error. |
| CA5 | Given `ultima-execucao.json` with `resultado: "falhou"`, the system shows the error and the last actions, and the Home shows the red line. |
| CA6 | With an invalid packages folder, GitHub, ClickUp, Lembretes and Hub keep working. |
| CA7 | Given `agora.json` with `ativo: true` and `esperando: render no Vellum: Frances, Ingles`, the Home shows `Bot esperando: render no Vellum: Frances, Ingles`; with no heartbeat for 3 min it shows `Sem sinal do bot`. A half-written file is skipped, not a warning. |

## Tests
- Unit: package parsing and validation, sorting and filtering, `subido` atomic write, calendar state merge (keeps other keys), last-run parsing, `agendar status` output parsing.
- Manual: CA1–CA6 with fixture packages, then with the first real package.

## Deviations (v0.2)
- **No thumbnail preview in the card (Y2):** Prism has no JPG/PNG decoder, and adding one is a new dependency. `Abrir pasta` opens Explorer with the thumbnail selected instead.
- **Order:** newest `prontoEm` first, not calendar date: `dataCalendario` ("Qui 24/12") has no year.
- **Paths:** the packages folder and the calendar come from the bot's own `config/canais.json`; Settings › YouTube only holds the bot folder.

## Evidence (2026-12-22)
`cargo build` without warnings, `cargo clippy` clean, `cargo test`: 100 passed (93 existing + 7 new in `youtube::tests`).

| Criterion | Evidence |
|---|---|
| CA1 | `youtube::tests::ca1_ready_and_uploaded`; running app with the 3 real packages: Home shows `3 vídeos prontos para subir` and the system shows 3 cards |
| CA2 | Running app: `Copiar título` and `Copiar descrição` put the exact text on the clipboard (descrição: 755 chars, 14 chapter lines, emojis kept); button shows `Copiado!` |
| CA3 | `youtube::tests::ca3_mark_uploaded_keeps_fields_and_marks_calendar`, `calendar_state_created_when_missing`. `Já subi` was **not** clicked in the running app (it would mark the user's real calendar) |
| CA4 | `youtube::tests::schedule_output`; running app reads `agendar status` (Home: `02:00 desligado`). The switch was **not** toggled in the running app (it creates the real 02:00 task) |
| CA5 | `youtube::tests::ca5_last_run_failed`; running app shows `Última execução · tudo certo` from the real `ultima-execucao.json` |
| CA6 | `youtube::tests::ca6_missing_bot_is_an_error_for_this_system_only` (separate state and thread, as the Hub) |
| Abrir pasta | Running app: Explorer opens the package folder with `thumbnail` selected (needed `raw_arg` for `/select,"path"` and backslashes in the bot paths) |
| CA7 | `youtube::tests::y9_live_status`; running app with a test `agora.json`: Home shows `Bot esperando: render no Vellum: Frances, Ingles` (the `Agora` block of the system view was not captured on screen: the panel hides when it loses focus during scripted clicks) |
| Independent review | **Pending** (complex-development requires it before merge) |
