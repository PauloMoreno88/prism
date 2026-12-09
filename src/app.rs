//! UI: flyout panel (GitHub Primer dark look), settings screen and window behavior (R5–R10).

use crate::config::Config;
use crate::model::{Command, Decision, Event, PullRequest, RepoInfo, Snapshot};
use crate::platform;
use crate::review::{self, Agent};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Frame, Key, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, TextStyle, TextWrapMode, Ui, Vec2, ViewportCommand, pos2, text::LayoutJob, vec2,
};
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

/// Logical points.
pub const PANEL_SIZE: [f32; 2] = [380.0, 560.0];

// Dark palette: Windows 11 (Fluent) surfaces on a rounded panel, GitHub accents.
/// White at `a`/255 opacity (premultiplied), for layers over the translucent window.
const fn white(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}
/// Panel background: vertical gradient, and its 1px outline (measured on the reference design).
const PANEL_TOP: Color32 = Color32::from_rgb(52, 54, 59);
const PANEL_BOTTOM: Color32 = Color32::from_rgb(33, 34, 39);
const PANEL_EDGE: Color32 = white(22);
/// Opacity of the panel tint over the acrylic blur (the first translucent version used 60%).
const PANEL_ALPHA: u8 = 165;
/// Panel corner radius: the same as Windows 11's rounded window corners (8 px).
const PANEL_R: u8 = 8;
/// Opaque layer for popups, bars and the lifted group.
const SURFACE: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x34);
const CARD: Color32 = white(12);
const CARD_HOVER: Color32 = white(22);
const CARD_STROKE: Color32 = white(30);
const BORDER: Color32 = white(34);
const BORDER_MUTED: Color32 = white(16);
const TEXT: Color32 = Color32::from_rgb(0xf0, 0xf2, 0xf5);
const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa1, 0xab);
/// Header status (Fluent "in progress" teal).
const TEAL: Color32 = Color32::from_rgb(0x4c, 0xc2, 0xa8);
/// Card radius and horizontal inset in the list.
const CARD_R: u8 = 8;
const CARD_MX: f32 = 10.0;
const ACCENT: Color32 = Color32::from_rgb(0x44, 0x93, 0xf8);
const OPEN: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
const ATTENTION: Color32 = Color32::from_rgb(0xd2, 0x99, 0x22);
const DANGER: Color32 = Color32::from_rgb(0xf8, 0x51, 0x49);
/// Active tab indicator.
const TAB_ACTIVE: Color32 = ACCENT;
/// Primer primary button.
const BTN_PRIMARY: Color32 = Color32::from_rgb(0x23, 0x86, 0x36);

const SEMIBOLD: &str = "semibold";
/// Group header height and reorder animation duration (s).
const HEADER_H: f32 = 34.0;
const ANIM: f32 = 0.16;
const PAD_X: f32 = 14.0;

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Mine,
    Review,
    Threads,
}

/// A block of PRs inside a tab.
struct Section<'a> {
    items: &'a [PullRequest],
    /// (title, hint) shown above the owner groups.
    header: Option<(&'static str, &'static str)>,
    /// Threads badge color; None hides the badge.
    badge: Option<Color32>,
}

impl<'a> Section<'a> {
    fn plain(items: &'a [PullRequest]) -> Self {
        Self { items, header: None, badge: None }
    }
}

struct Settings {
    draft: Config,
    search: String,
    save_error: Option<String>,
    /// false = repositories, true = "Revisão com IA".
    ai_page: bool,
}

enum SettingsAction {
    None,
    Cancel,
    Save,
    ReloadRepos,
}

pub struct GhApp {
    config: Config,
    cmd_tx: Sender<Command>,
    ev_rx: Receiver<Event>,

    snapshot: Option<Snapshot>,
    loading: bool,
    error: Option<String>,
    tab: Tab,

    /// Some = settings screen is shown instead of the list.
    settings: Option<Settings>,
    repos: Option<Vec<RepoInfo>>,
    repos_loading: bool,
    repos_error: Option<String>,

    /// Transient message (e.g. failure opening the browser) and its expiry (`input.time`).
    notice: Option<(String, f64)>,

    /// Expanded owner groups per (tab, section) (session only; collapsed by default).
    expanded: HashSet<(Tab, u8, String)>,
    /// Owner group being held: (section, owner, pointer offset from the header top).
    drag: Option<(u8, String, f32)>,
    /// Group settling into its slot after a drop: (section, owner, until `input.time`).
    settle: Option<(u8, String, f64)>,

    /// Last AI review per PR url (persisted; forgotten when the PR is merged/closed).
    reviews: review::Log,
    /// AI picker open for (PR url, anchor point).
    picker: Option<(String, Pos2)>,
    review_tx: Sender<(String, ReviewMsg)>,
    review_rx: Receiver<(String, ReviewMsg)>,
    /// Queued reviews (PR urls), oldest first.
    queue: VecDeque<String>,
    /// Batch selection mode of the review tab, and the PR urls checked.
    selecting: bool,
    selected: HashSet<String>,
    /// Agent picked in the batch action bar.
    batch_agent: String,
    /// `input.time` of the current frame (for notice expiry outside UI code).
    time: f64,

    /// Our native window (Win32 HWND), once known.
    hwnd: Option<isize>,
    /// Prism logo shown in the header.
    logo: egui::TextureHandle,

    /// Where the panel was last opened from (cursor on the taskbar button), physical px.
    anchor: Option<(i32, i32)>,
    /// Scale the panel was placed at; a change (window moved to another DPI) re-places it.
    placed_ppp: f32,

    first_frame: bool,
    prev_focused: Option<bool>,
    prev_minimized: Option<bool>,
}

impl GhApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        cmd_tx: Sender<Command>,
        ev_rx: Receiver<Event>,
        anchor: Option<(i32, i32)>,
    ) -> Self {
        setup_style(&cc.egui_ctx);
        setup_fonts(&cc.egui_ctx);

        let (review_tx, review_rx) = mpsc::channel();
        let mut app = Self {
            config,
            cmd_tx,
            ev_rx,
            snapshot: None,
            // The worker starts with a refresh.
            loading: true,
            error: None,
            tab: Tab::Mine,
            settings: None,
            repos: None,
            repos_loading: false,
            repos_error: None,
            notice: None,
            expanded: HashSet::new(),
            drag: None,
            settle: None,
            reviews: review::load_log(),
            picker: None,
            review_tx,
            review_rx,
            queue: VecDeque::new(),
            selecting: false,
            selected: HashSet::new(),
            batch_agent: String::new(),
            time: 0.0,
            hwnd: None,
            logo: cc.egui_ctx.load_texture(
                "logo",
                egui::ColorImage::from_rgba_unmultiplied([64, 64], include_bytes!("../assets/icons/icon_64.rgba")),
                egui::TextureOptions::LINEAR,
            ),
            anchor,
            placed_ppp: 0.0,
            first_frame: true,
            prev_focused: None,
            prev_minimized: None,
        };
        if app.config.repos.is_empty() {
            app.open_settings();
        }
        // Resume what was pending when the app closed: the queue, and watching running reviews.
        let now = unix_now();
        let mut queued: Vec<(i64, String)> =
            app.reviews.iter().filter(|(_, r)| r.running() && r.queued).map(|(u, r)| (r.started_at, u.clone())).collect();
        queued.sort();
        app.queue = queued.into_iter().map(|(_, u)| u).collect();
        let running: Vec<(String, String)> =
            app.reviews.iter().filter(|(_, r)| r.active()).map(|(u, r)| (u.clone(), r.terminal.clone())).collect();
        for (url, terminal) in running {
            if terminal.is_empty() {
                app.finish_review(&url, review::Progress::Failed(now));
            } else {
                app.spawn_watch(&cc.egui_ctx, url, terminal);
            }
        }
        app
    }

    fn send(&self, cmd: Command) {
        let _ = self.cmd_tx.send(cmd);
    }

    fn refresh(&mut self) {
        if !self.loading {
            self.loading = true;
            self.send(Command::Refresh);
        }
    }

    fn load_repos(&mut self) {
        self.repos_loading = true;
        self.repos_error = None;
        self.send(Command::LoadRepos);
    }

    fn open_settings(&mut self) {
        self.settings = Some(Settings { draft: self.config.clone(), search: String::new(), save_error: None, ai_page: false });
        if self.repos.is_none() && !self.repos_loading {
            self.load_repos();
        }
    }

    /// Queues AI reviews of these PRs; `pump` starts them as slots free up.
    fn enqueue_reviews(&mut self, urls: Vec<String>, agent: &str) {
        let now = unix_now();
        for url in urls {
            let record = review::Record {
                agent: agent.to_owned(),
                terminal: String::new(),
                started_at: now,
                finished_at: None,
                failed: false,
                queued: true,
            };
            self.reviews.insert(url.clone(), record);
            self.queue.push_back(url);
        }
        self.save_reviews();
        if self.config.review.last_agent != agent {
            self.config.review.last_agent = agent.to_owned();
            if let Err(e) = self.config.save() {
                self.notice = Some((e, self.time + 8.0));
            }
        }
    }

    /// Starts queued reviews while fewer than `max_parallel` are active.
    fn pump(&mut self, ctx: &egui::Context) {
        let max = self.config.review.max_parallel.max(1) as usize;
        let mut changed = false;
        while self.reviews.values().filter(|r| r.active()).count() < max {
            let Some(url) = self.queue.pop_front() else { break };
            let Some(rec) = self.reviews.get_mut(&url).filter(|r| r.running() && r.queued) else { continue };
            rec.queued = false;
            let name = rec.agent.clone();
            changed = true;
            let agent = self.config.review.agents.iter().find(|a| a.name == name).cloned();
            match (agent, review::pr_from_url(&url)) {
                (Some(agent), Some(pr)) => self.start_review(ctx, pr, agent),
                _ => {
                    self.finish_review(&url, review::Progress::Failed(unix_now()));
                    self.notice = Some((format!("IA '{name}' não está mais configurada."), self.time + 8.0));
                }
            }
        }
        if changed {
            self.save_reviews();
        }
    }

    /// Starts the AI review off the UI thread, then watches it.
    fn start_review(&self, ctx: &egui::Context, pr: PullRequest, agent: Agent) {
        let (cfg, tx, ctx) = (self.config.review.clone(), self.review_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let started = review::launch(&cfg, &agent, &pr);
            let terminal = started.as_ref().ok().cloned();
            let _ = tx.send((pr.url.clone(), ReviewMsg::Started(started)));
            ctx.request_repaint();
            if let Some(p) = terminal.and_then(|t| review::watch(&t)) {
                let _ = tx.send((pr.url, ReviewMsg::Finished(p)));
                ctx.request_repaint();
            }
        });
    }

    fn spawn_watch(&self, ctx: &egui::Context, url: String, terminal: String) {
        let (tx, ctx) = (self.review_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(p) = review::watch(&terminal) {
                let _ = tx.send((url, ReviewMsg::Finished(p)));
                ctx.request_repaint();
            }
        });
    }

    fn finish_review(&mut self, url: &str, p: review::Progress) {
        let Some(r) = self.reviews.get_mut(url) else { return };
        match p {
            review::Progress::Running => return,
            review::Progress::Done(at) => r.finished_at = Some(at),
            review::Progress::Failed(at) => {
                r.finished_at = Some(at);
                r.failed = true;
            }
        }
        self.save_reviews();
    }

    fn save_reviews(&mut self) {
        if let Err(e) = review::save_log(&self.reviews) {
            self.notice = Some((e, self.time + 8.0));
        }
    }

    fn drain_reviews(&mut self, now: f64) {
        while let Ok((url, msg)) = self.review_rx.try_recv() {
            match msg {
                ReviewMsg::Started(Ok(terminal)) => {
                    if let Some(r) = self.reviews.get_mut(&url) {
                        r.terminal = terminal;
                        self.save_reviews();
                    }
                }
                ReviewMsg::Started(Err(e)) => {
                    self.finish_review(&url, review::Progress::Failed(unix_now()));
                    self.notice = Some((e, now + 8.0));
                }
                ReviewMsg::Finished(p) => self.finish_review(&url, p),
            }
        }
    }

    /// After a refresh: ask GitHub about reviewed PRs no longer listed, to forget merged/closed ones.
    fn check_vanished(&self, snap: &Snapshot) {
        let listed: HashSet<&str> = [&snap.mine, &snap.review_requested, &snap.threads_on_mine, &snap.threads_started]
            .into_iter()
            .flatten()
            .map(|p| p.url.as_str())
            .collect();
        let vanished: Vec<String> = self
            .reviews
            .iter()
            .filter(|(u, r)| !r.running() && !listed.contains(u.as_str()))
            .map(|(u, _)| u.clone())
            .collect();
        if !vanished.is_empty() {
            self.send(Command::CheckClosed(vanished));
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.ev_rx.try_recv() {
            match ev {
                Event::Loading => self.loading = true,
                Event::Snapshot(s) => {
                    self.check_vanished(&s);
                    self.snapshot = Some(s);
                    self.loading = false;
                    self.error = None;
                }
                Event::Closed(urls) => {
                    if !urls.is_empty() {
                        for u in &urls {
                            self.reviews.remove(u);
                        }
                        self.save_reviews();
                    }
                }
                Event::Repos(r) => {
                    self.repos = Some(r);
                    self.repos_loading = false;
                    self.repos_error = None;
                }
                Event::Error(e) => {
                    // A refresh always announces itself with `Loading`; LoadRepos does not.
                    if !self.loading && self.repos_loading {
                        self.repos_loading = false;
                        self.repos_error = Some(e);
                    } else {
                        self.loading = false;
                        self.error = Some(e);
                    }
                }
            }
        }
    }

    /// Place the panel near `anchor` (the taskbar button that opened it), inside the work area.
    fn reposition(&mut self, ctx: &egui::Context, anchor: Option<(i32, i32)>) {
        if anchor.is_some() {
            self.anchor = anchor;
        }
        let Some(cursor) = self.anchor.or_else(platform::cursor_pos) else { return };
        let ppp = ctx.pixels_per_point();
        if !(ppp.is_finite() && ppp > 0.0) {
            return;
        }
        self.placed_ppp = ppp;
        if self.hwnd.is_some_and(|h| platform::place_window(h, cursor)) {
            return;
        }
        let Some(work) = platform::work_area_at(cursor.0, cursor.1) else { return };
        let size = ((PANEL_SIZE[0] * ppp).round() as i32, (PANEL_SIZE[1] * ppp).round() as i32);
        let (x, y) = platform::panel_position(cursor, work, size);
        // egui-winit multiplies OuterPosition by pixels_per_point -> send logical points.
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(x as f32 / ppp, y as f32 / ppp)));
    }

    fn refresh_if_stale(&mut self) {
        let stale = self.snapshot.as_ref().is_none_or(|s| unix_now() - s.fetched_at > 60);
        if stale || self.error.is_some() {
            self.refresh();
        }
    }

    // ------------------------------------------------------------------ UI

    fn header_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((self.logo.id(), vec2(18.0, 18.0))));
            ui.add_space(2.0);
            ui.label(RichText::new("Pull requests").font(semibold(16.0)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icon_button(ui, Icon::Close, "Sair").clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
                if icon_button(ui, Icon::Gear, "Configurações").clicked() {
                    if self.settings.is_some() {
                        self.settings = None;
                    } else {
                        self.open_settings();
                    }
                }
                if self.loading {
                    let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                    spinner(ui, rect.shrink(7.0), MUTED);
                } else if icon_button(ui, Icon::Refresh, "Atualizar").clicked() {
                    self.refresh();
                }
            });
        });

        let status = if self.loading {
            "Atualizando…".to_owned()
        } else if let Some(s) = &self.snapshot {
            updated_label(unix_now(), s.fetched_at)
        } else if self.error.is_some() {
            "Falha ao atualizar".to_owned()
        } else {
            String::new()
        };
        ui.add_space(-4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(status).size(12.0).color(MUTED));
            // AI reviews in progress, highlighted like Fluent's "em andamento".
            let running = self.reviews.values().filter(|r| r.running()).count();
            if running > 0 {
                ui.label(RichText::new("·").size(12.0).color(MUTED));
                let txt = if running == 1 { "1 revisão em andamento".to_owned() } else { format!("{running} revisões em andamento") };
                ui.label(RichText::new(txt).size(12.0).color(TEAL));
            }
        });

        if self.settings.is_none() {
            ui.add_space(4.0);
            let counts = self.snapshot.as_ref().map(|s| {
                [s.mine.len(), s.review_requested.len(), s.threads_on_mine.len() + s.threads_started.len()]
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                for (i, (tab, label)) in
                    [(Tab::Mine, "Meus"), (Tab::Review, "Revisão"), (Tab::Threads, "Apontamentos")]
                        .into_iter()
                        .enumerate()
                {
                    let count = counts.map(|c| c[i]);
                    if tab_button(ui, label, count, self.tab == tab).clicked() {
                        self.tab = tab;
                        self.selecting = false;
                    }
                }
            });
        } else {
            ui.add_space(8.0);
        }
    }

    fn list_ui(&mut self, ui: &mut Ui) {
        if self.config.repos.is_empty() {
            let open = centered(ui, |ui| {
                ui.label(RichText::new("Nenhum repositório selecionado").size(14.0).color(TEXT));
                ui.label(RichText::new("Selecione os repositórios a monitorar.").size(12.0).color(MUTED));
                ui.add_space(8.0);
                ui.button("Abrir configurações").clicked()
            });
            if open {
                self.open_settings();
            }
            return;
        }

        let Some(snap) = &self.snapshot else {
            let retry = match &self.error {
                Some(err) => error_state(ui, err),
                None => {
                    centered(ui, |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                        spinner(ui, rect, MUTED);
                        ui.label(RichText::new("Carregando…").size(12.0).color(MUTED));
                    });
                    false
                }
            };
            if retry {
                self.error = None;
                self.refresh();
            }
            return;
        };

        let mut retry = false;
        if let Some(err) = &self.error {
            // Stale data + discreet banner.
            Frame::new()
                .fill(SURFACE)
                .inner_margin(Margin::symmetric(PAD_X as i8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(err).size(12.0).color(DANGER)).truncate())
                            .on_hover_text(err);
                    });
                    retry = link_button(ui, "Tentar novamente").clicked();
                });
        }

        // Batch selection (review tab): toolbar on top, action bar at the bottom.
        let sel_mode = self.selecting && self.tab == Tab::Review;
        let mut batch_go = false;
        if self.tab == Tab::Review && !snap.review_requested.is_empty() {
            let selectable = |p: &&PullRequest| !self.reviews.get(&p.url).is_some_and(|r| r.running());
            let mut pick: Option<Vec<String>> = None;
            Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 6)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if sel_mode {
                        let ready = snap.review_requested.iter().filter(selectable).filter(|p| !p.is_draft);
                        if link_button(ui, "Todos").on_hover_text("Todos, exceto rascunhos").clicked() {
                            pick = Some(ready.clone().map(|p| p.url.clone()).collect());
                        }
                        ui.label(RichText::new("·").color(MUTED));
                        if link_button(ui, "Não revisados").on_hover_text("Sem revisão concluída, exceto rascunhos").clicked() {
                            let never = |p: &&PullRequest| self.reviews.get(&p.url).is_none_or(|r| r.failed);
                            pick = Some(ready.filter(never).map(|p| p.url.clone()).collect());
                        }
                        ui.label(RichText::new("·").color(MUTED));
                        if link_button(ui, "Nenhum").clicked() {
                            pick = Some(Vec::new());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if link_button(ui, "Cancelar").clicked() {
                                self.selecting = false;
                            }
                        });
                    } else {
                        ui.label(RichText::new("Revisar vários de uma vez").size(12.0).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if link_button(ui, "Selecionar").clicked() {
                                self.selecting = true;
                                self.selected.clear();
                                let agents = &self.config.review.agents;
                                if !agents.iter().any(|a| a.name == self.batch_agent) {
                                    let last = &self.config.review.last_agent;
                                    self.batch_agent = agents
                                        .iter()
                                        .find(|a| &a.name == last)
                                        .or(agents.first())
                                        .map(|a| a.name.clone())
                                        .unwrap_or_default();
                                }
                            }
                        });
                    }
                });
            });
            hline_full(ui, BORDER_MUTED);
            if let Some(urls) = pick {
                self.selected = urls.into_iter().collect();
            }
            // Drop checks of PRs that started meanwhile or left the list.
            let listed: HashSet<&str> = snap.review_requested.iter().filter(selectable).map(|p| p.url.as_str()).collect();
            self.selected.retain(|u| listed.contains(u.as_str()));

            if sel_mode && !self.selected.is_empty() {
                let n = self.selected.len();
                egui::Panel::bottom("batch_bar")
                    .frame(
                        Frame::new()
                            .fill(SURFACE)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(12, 8))
                            .outer_margin(Margin::same(8)),
                    )
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let txt = if n == 1 { "1 selecionado".to_owned() } else { format!("{n} selecionados") };
                            ui.label(RichText::new(txt).size(12.5).color(TEXT));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let go = egui::Button::new(RichText::new(format!("Revisar {n}")).color(Color32::WHITE))
                                    .fill(BTN_PRIMARY)
                                    .min_size(vec2(84.0, 26.0));
                                let can = !self.batch_agent.is_empty();
                                if ui.add_enabled(can, go).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    batch_go = true;
                                }
                                egui::ComboBox::from_id_salt("batch_agent")
                                    .selected_text(if can { self.batch_agent.as_str() } else { "sem IA" })
                                    .width(110.0)
                                    .show_ui(ui, |ui| {
                                        for a in &self.config.review.agents {
                                            ui.selectable_value(&mut self.batch_agent, a.name.clone(), &a.name);
                                        }
                                    });
                            });
                        });
                    });
            }
        }

        // Sections of the current tab; only "Apontamentos" has two (with titled headers).
        let sections: Vec<Section> = match self.tab {
            Tab::Mine => vec![Section::plain(&snap.mine)],
            Tab::Review => vec![Section::plain(&snap.review_requested)],
            Tab::Threads => vec![
                Section {
                    items: &snap.threads_on_mine,
                    header: Some(("Nos meus PRs", "aguardando você")),
                    badge: Some(ATTENTION),
                },
                Section {
                    items: &snap.threads_started,
                    header: Some(("Que eu fiz", "aguardando o autor")),
                    badge: Some(ACCENT),
                },
            ],
        };
        let empty_hint = match self.tab {
            Tab::Mine => "Você não tem PRs abertos.",
            Tab::Review => "Nenhuma revisão pendente.",
            Tab::Threads => "Nenhum apontamento em aberto.",
        };

        let mut clicked: Option<String> = None;
        // (PR, anchor) when a card's "Revisar" button is clicked.
        let mut review_clicked: Option<(PullRequest, Pos2)> = None;
        let mut toggled: Option<(u8, String)> = None;
        // Selection mode: one PR checked/unchecked, or a whole group (its selectable PRs).
        let mut check_one: Option<String> = None;
        let mut check_group: Option<(Vec<String>, bool)> = None;
        let mut drag_start: Option<(u8, String, f32)> = None;
        // (section, new visible order, dropped owner) when a held group is released.
        let mut dropped: Option<(u8, Vec<String>, String)> = None;
        let released = ui.input(|i| i.pointer.any_released());
        let pointer = ui.ctx().pointer_interact_pos();
        let t_now = ui.input(|i| i.time);
        if sections.iter().all(|s| s.items.is_empty()) {
            centered(ui, |ui| {
                ui.label(RichText::new("Nada por aqui").size(14.0).color(TEXT));
                ui.label(RichText::new(empty_hint).size(12.0).color(MUTED));
            });
        } else {
            let now = unix_now();
            let tab = self.tab;
            ScrollArea::vertical().id_salt(tab).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for (si, sec) in sections.iter().enumerate() {
                    if sec.items.is_empty() {
                        continue;
                    }
                    if let (Some((title, hint)), Some(color)) = (sec.header, sec.badge) {
                        section_header(ui, title, hint, sec.items.len(), color);
                    }
                    let si = si as u8;
                    let mut groups = group_by_owner(sec.items, &snap.viewer, &self.config.group_order);
                    let single = groups.len() == 1;
                    let held = self.drag.as_ref().filter(|d| d.0 == si && !single);
                    let settling = self.settle.as_ref().filter(|s| s.0 == si && t_now < s.2 && !single);
                    // The lifted group: held under the pointer, or gliding into its slot after the drop.
                    let lifted = held.map(|d| d.1.as_str()).or(settling.map(|s| s.1.as_str()));
                    // While reordering, groups show collapsed so every slot has the same height.
                    let reordering = lifted.is_some();
                    let groups_top = ui.cursor().top();
                    let ctx = ui.ctx().clone();

                    // Live preview: move the held group to the slot under the pointer.
                    if let (Some((_, owner, grab_dy)), Some(pos)) = (held, pointer)
                        && let Some(from) = groups.iter().position(|(o, _)| o == owner)
                    {
                        let g = groups.remove(from);
                        let slot = ((pos.y - grab_dy - groups_top) / HEADER_H + 0.5).floor().max(0.0) as usize;
                        groups.insert(slot.min(groups.len()), g);
                        ctx.set_cursor_icon(CursorIcon::Grabbing);
                        if released {
                            dropped = Some((si, groups.iter().map(|(o, _)| o.clone()).collect(), owner.clone()));
                        }
                    }

                    let mut ghost: Option<(Rect, &str, usize)> = None;
                    for (owner, prs) in &groups {
                        let label =
                            if owner.eq_ignore_ascii_case(&snap.viewer) { "Meus repositórios" } else { owner.as_str() };
                        // Selecting: every group open, header (un)checks the group, no dragging.
                        let open = single || sel_mode || self.expanded.contains(&(tab, si, owner.clone()));
                        let sense = if single || sel_mode { Sense::click() } else { Sense::click_and_drag() };
                        let pickable: Vec<&str> = prs
                            .iter()
                            .filter(|p| !self.reviews.get(&p.url).is_some_and(|r| r.running()))
                            .map(|p| p.url.as_str())
                            .collect();
                        let n_on = pickable.iter().filter(|u| self.selected.contains(**u)).count();
                        let check = sel_mode.then_some(match n_on {
                            0 => Check::Off,
                            n if n == pickable.len() => Check::On,
                            _ => Check::Partial,
                        });
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), sense);

                        // Slide to the new position (relative to the content, so scrolling is not animated).
                        let rel = rect.top() - groups_top;
                        let id = ui.scope_id().with(("group", tab, si, owner.as_str()));
                        let shown = ctx.animate_value_with_time(id, rel, if reordering { ANIM } else { 0.0 });
                        let at = rect.translate(vec2(0.0, shown - rel));

                        if lifted == Some(owner.as_str()) {
                            // Empty slot where the lifted group will land.
                            let s = rect.shrink2(vec2(CARD_MX, 3.0));
                            ui.painter().rect_filled(s, CARD_R, ACCENT.gamma_multiply(0.06));
                            ui.painter().rect_stroke(s, CARD_R, Stroke::new(1.0, ACCENT.gamma_multiply(0.35)), StrokeKind::Inside);
                            ghost = Some((rect, label, prs.len()));
                        } else if ui.is_rect_visible(at) {
                            let hover = resp.hovered() && !reordering;
                            let style = HeaderStyle {
                                open: open && !reordering,
                                grip: hover && !single && !sel_mode,
                                bg: hover.then_some(CARD),
                                divider: false,
                                check,
                            };
                            paint_group_header(ui.painter(), at, label, prs.len(), style);
                        }
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        if resp.clicked() && sel_mode {
                            // All checked -> uncheck the group; otherwise check all of it.
                            let on = n_on < pickable.len();
                            check_group = Some((pickable.iter().map(|u| u.to_string()).collect(), on));
                        } else if resp.clicked() && !single {
                            toggled = Some((si, owner.clone()));
                        }
                        if resp.drag_started() && !single && !sel_mode {
                            let dy = pointer.map_or(HEADER_H / 2.0, |p| p.y - rect.top());
                            drag_start = Some((si, owner.clone(), dy));
                        }
                        if open && !reordering {
                            for pr in prs {
                                let rec = self.reviews.get(&pr.url);
                                let pickable = !rec.is_some_and(|r| r.running());
                                // "Revisar" in the review tab, unless a review is queued/running.
                                let button = tab == Tab::Review && !sel_mode && pickable;
                                let check = sel_mode.then(|| match (pickable, self.selected.contains(&pr.url)) {
                                    (false, _) => Check::Disabled,
                                    (true, true) => Check::On,
                                    (true, false) => Check::Off,
                                });
                                let mut extra = if tab == Tab::Mine { status_pills(pr) } else { Vec::new() };
                                extra.extend(rec.map(review_pill));
                                match pr_row(ui, pr, sec.badge, now, extra, button, check) {
                                    RowAction::Open if sel_mode => {
                                        if pickable {
                                            check_one = Some(pr.url.clone());
                                        }
                                    }
                                    RowAction::Open => clicked = Some(pr.url.clone()),
                                    RowAction::Review(r) => review_clicked = Some(((*pr).clone(), r.left_bottom())),
                                    RowAction::None => {}
                                }
                            }
                        }
                    }

                    // Lifted card on top: follows the pointer while held, then glides into its slot.
                    if let Some((slot, label, count)) = ghost {
                        let holding = held.is_some() && !released;
                        let max_y = (groups.len() as f32 - 1.0) * HEADER_H;
                        let target = match (held, pointer) {
                            (Some((_, _, dy)), Some(pos)) if holding => (pos.y - dy - groups_top).clamp(0.0, max_y),
                            _ => slot.top() - groups_top,
                        };
                        let y = ctx.animate_value_with_time(ui.scope_id().with(("ghost", tab, si)), target, if holding { 0.0 } else { ANIM });
                        let lift = ctx.animate_bool_with_time(ui.scope_id().with(("lift", tab, si)), holding, 0.12);
                        let card = Rect::from_min_size(pos2(slot.left(), groups_top + y), slot.size())
                            .shrink2(vec2(CARD_MX - 4.0 * lift, 1.0));
                        let p = ui.painter();
                        let shadow = egui::Shadow {
                            offset: [0, (2.0 + 4.0 * lift) as i8],
                            blur: (6.0 + 14.0 * lift) as u8,
                            spread: 0,
                            color: Color32::from_black_alpha((70.0 + 90.0 * lift) as u8),
                        };
                        p.add(shadow.as_shape(card, CARD_R));
                        p.rect_filled(card, CARD_R, SURFACE);
                        p.rect_stroke(card, CARD_R, Stroke::new(1.0, ACCENT.gamma_multiply(0.35 + 0.5 * lift)), StrokeKind::Inside);
                        let style = HeaderStyle { open: false, grip: true, bg: None, divider: false, check: None };
                        paint_group_header(p, card, label, count, style);
                    }
                }
            });
        }
        if drag_start.is_some() {
            self.drag = drag_start;
        } else if released {
            self.drag = None;
        }
        match &self.settle {
            Some(s) if t_now >= s.2 => self.settle = None,
            // One more frame when the glide ends, to restore expanded groups.
            Some(s) => ui.ctx().request_repaint_after(Duration::from_secs_f64(s.2 - t_now)),
            None => {}
        }
        if let Some((si, visible, owner)) = dropped {
            self.settle = Some((si, owner, t_now + ANIM as f64 + 0.05));
            let order = crate::config::merge_order(&self.config.group_order, &visible);
            if order != self.config.group_order {
                self.config.group_order = order;
                if let Err(e) = self.config.save() {
                    self.notice = Some((e, ui.input(|i| i.time) + 5.0));
                }
            }
        }
        if let Some((si, owner)) = toggled {
            let key = (self.tab, si, owner);
            if !self.expanded.remove(&key) {
                self.expanded.insert(key);
            }
        }

        if let Some(url) = check_one
            && !self.selected.remove(&url)
        {
            self.selected.insert(url);
        }
        if let Some((urls, on)) = check_group {
            for u in urls {
                if on {
                    self.selected.insert(u);
                } else {
                    self.selected.remove(&u);
                }
            }
        }
        if batch_go {
            // In list order.
            let urls: Vec<String> = self
                .snapshot
                .iter()
                .flat_map(|s| &s.review_requested)
                .filter(|p| self.selected.contains(&p.url))
                .map(|p| p.url.clone())
                .collect();
            let agent = self.batch_agent.clone();
            self.selecting = false;
            self.selected.clear();
            self.enqueue_reviews(urls, &agent);
        }

        if retry {
            self.error = None;
            self.refresh();
        }
        if let Some((pr, at)) = review_clicked {
            match self.config.review.agents.as_slice() {
                [] => self.notice = Some(("Configure uma IA em Configurações › Revisão com IA.".into(), t_now + 5.0)),
                [one] => {
                    let name = one.name.clone();
                    self.enqueue_reviews(vec![pr.url], &name);
                }
                _ => self.picker = Some((pr.url, at)),
            }
        }
        self.picker_ui(ui);
        if let Some(url) = clicked
            && let Err(e) = platform::open_url(&url)
        {
            let t = ui.input(|i| i.time);
            self.notice = Some((e, t + 5.0));
        }
    }

    /// Dropdown with the configured AIs, under the clicked "Revisar" button.
    fn picker_ui(&mut self, ui: &mut Ui) {
        let Some((url, at)) = self.picker.clone() else { return };
        if self.tab != Tab::Review {
            self.picker = None;
            return;
        }
        let mut chosen: Option<Agent> = None;
        let area = egui::Area::new(ui.scope_id().with("review_picker"))
            .order(egui::Order::Foreground)
            .fixed_pos(at + vec2(0.0, 4.0))
            .constrain(true)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(6)
                    .inner_margin(Margin::same(4))
                    .show(ui, |ui| {
                        ui.set_min_width(150.0);
                        ui.label(RichText::new("Revisar com").size(11.5).color(MUTED));
                        for agent in &self.config.review.agents {
                            let item = egui::Button::new(RichText::new(&agent.name).size(13.0).color(TEXT))
                                .frame(false)
                                .min_size(vec2(ui.available_width(), 24.0));
                            if ui.add(item).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                chosen = Some(agent.clone());
                            }
                        }
                    });
            });
        if let Some(agent) = chosen {
            self.picker = None;
            self.enqueue_reviews(vec![url], &agent.name);
        } else if ui.input(|i| {
            // Geometric test: `contains_pointer` is false over the items drawn on top of the area.
            i.pointer.any_pressed() && !i.pointer.interact_pos().is_some_and(|p| area.response.rect.contains(p))
        }) {
            self.picker = None;
        }
    }

    fn settings_ui(&mut self, ui: &mut Ui, s: &mut Settings) -> SettingsAction {
        let mut action = SettingsAction::None;

        let footer = egui::Panel::bottom("settings_footer")
            .frame(Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 10)))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Atualizar a cada").size(13.0).color(TEXT));
                    ui.add(
                        egui::DragValue::new(&mut s.draft.refresh_minutes)
                            .range(1..=60)
                            .speed(0.2)
                            .suffix(" min"),
                    );
                });
                if let Some(err) = &s.save_error {
                    ui.label(RichText::new(err).size(12.0).color(DANGER));
                }
                ui.add_space(4.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let save = egui::Button::new(RichText::new("Salvar").color(Color32::WHITE))
                        .fill(BTN_PRIMARY)
                        .min_size(vec2(76.0, 28.0));
                    if ui.add(save).clicked() {
                        action = SettingsAction::Save;
                    }
                    if ui.add(egui::Button::new("Cancelar").min_size(vec2(76.0, 28.0))).clicked() {
                        action = SettingsAction::Cancel;
                    }
                });
            });
        let y = footer.response.rect.top();
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, BORDER_MUTED));

        egui::CentralPanel::no_frame().show(ui, |ui| {
            // Page switch: repositories | AI review.
            Frame::new().inner_margin(Margin { left: PAD_X as i8, right: PAD_X as i8, top: 8, bottom: 0 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (ai, text) in [(false, "Repositórios"), (true, "Revisão com IA")] {
                        let on = s.ai_page == ai;
                        let color = if on { TEXT } else { MUTED };
                        let r = ui.add(egui::Label::new(RichText::new(text).font(semibold(13.0)).color(color)).sense(Sense::click()));
                        if on {
                            ui.painter().hline(r.rect.x_range(), r.rect.bottom() + 3.0, Stroke::new(2.0, TAB_ACTIVE));
                        }
                        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            s.ai_page = ai;
                        }
                        ui.add_space(8.0);
                    }
                });
            });
            ui.add_space(4.0);
            hline_full(ui, BORDER_MUTED);
            if s.ai_page {
                ai_settings_ui(ui, &mut s.draft.review);
                return;
            }
            Frame::new()
                .inner_margin(Margin { left: PAD_X as i8, right: PAD_X as i8, top: 10, bottom: 6 })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let n = s.draft.repos.len();
                            let txt = if n == 1 { "1 selecionado".to_owned() } else { format!("{n} selecionados") };
                            ui.label(RichText::new(txt).size(12.0).color(MUTED));
                        });
                    });
                    ui.add_space(2.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut s.search)
                            .hint_text("Buscar repositório…")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        if link_button(ui, "Selecionar todos visíveis").clicked()
                            && let Some(repos) = &self.repos
                        {
                            for r in filter_repos(repos, &s.search) {
                                s.draft.repos.insert(r.name_with_owner.clone());
                            }
                        }
                        ui.label(RichText::new("·").color(MUTED));
                        if link_button(ui, "Limpar").clicked() {
                            s.draft.repos.clear();
                        }
                    });
                });
            hline_full(ui, BORDER_MUTED);

            if self.repos_loading {
                centered(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                    spinner(ui, rect, MUTED);
                    ui.label(RichText::new("Carregando repositórios…").size(12.0).color(MUTED));
                });
            } else if let Some(err) = &self.repos_error {
                if error_state(ui, err) {
                    action = SettingsAction::ReloadRepos;
                }
            } else if let Some(repos) = &self.repos {
                let visible = filter_repos(repos, &s.search);
                if visible.is_empty() {
                    centered(ui, |ui| {
                        ui.label(RichText::new("Nenhum repositório encontrado").size(13.0).color(MUTED));
                    });
                } else {
                    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 6)).show(ui, |ui| {
                            ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
                            for r in visible {
                                ui.horizontal(|ui| {
                                    let name = &r.name_with_owner;
                                    let mut on = s.draft.repos.contains(name);
                                    if r.is_private {
                                        // Reserve the label first so a long name truncates before it.
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(RichText::new("privado").size(11.0).color(MUTED));
                                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                                repo_checkbox(ui, &mut on, name);
                                            });
                                        });
                                    } else {
                                        repo_checkbox(ui, &mut on, name);
                                    }
                                    if on != s.draft.repos.contains(name) {
                                        if on {
                                            s.draft.repos.insert(name.clone());
                                        } else {
                                            s.draft.repos.remove(name);
                                        }
                                    }
                                });
                            }
                        });
                    });
                }
            }
        });

        action
    }
}

impl eframe::App for GhApp {
    /// Runs every frame, and also while minimized when the worker calls `request_repaint`.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.drain_events();
        self.time = ctx.input(|i| i.time);
        self.drain_reviews(self.time);
        self.pump(ctx);

        let (focused, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (v.focused, v.minimized)
        });

        if self.first_frame {
            self.first_frame = false;
            // The exact window (searching by title also finds a hidden helper window).
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle()
                && let RawWindowHandle::Win32(w) = h.as_raw()
            {
                self.hwnd = Some(w.hwnd.get());
                platform::style_window(w.hwnd.get());
                platform::enable_acrylic(w.hwnd.get());
            }
            // Cursor captured at launch: by now the mouse may have left the taskbar.
            self.reposition(ctx, None);
        } else if minimized != Some(true) && ctx.pixels_per_point() != self.placed_ppp {
            // Landing on a monitor with another scale resizes/moves the window: place it again.
            self.reposition(ctx, None);
        }
        // Restored by clicking the taskbar button.
        if self.prev_minimized == Some(true) && minimized == Some(false) {
            self.reposition(ctx, platform::cursor_pos());
            self.refresh_if_stale();
        }
        // Lost focus (clicked outside): hide, keeping the taskbar button.
        if self.prev_focused == Some(true) && focused == Some(false) && minimized != Some(true) {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        // Just hidden: give memory back to the OS.
        if self.prev_minimized == Some(false) && minimized == Some(true) {
            platform::trim_memory();
        }
        if let Some(h) = self.hwnd
            && minimized != Some(true)
        {
            platform::strip_caption(h);
        }
        self.prev_focused = focused;
        self.prev_minimized = minimized;
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let full = ui.max_rect();
        paint_panel(ui.painter(), full);

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.selecting {
                self.selecting = false;
            } else {
                ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            }
        }

        let header = egui::Panel::top("header")
            .frame(Frame::new().inner_margin(Margin { left: PAD_X as i8, right: 8, top: 8, bottom: 0 }))
            .show_separator_line(false)
            .show(ui, |ui| self.header_ui(ui));
        ui.painter().hline(full.x_range(), header.response.rect.bottom(), Stroke::new(1.0, BORDER_MUTED));

        if let Some(mut s) = self.settings.take() {
            match self.settings_ui(ui, &mut s) {
                SettingsAction::None => self.settings = Some(s),
                SettingsAction::Cancel => {}
                SettingsAction::ReloadRepos => {
                    self.load_repos();
                    self.settings = Some(s);
                }
                SettingsAction::Save => {
                    s.draft.refresh_minutes = s.draft.refresh_minutes.clamp(1, 60);
                    let r = &mut s.draft.review;
                    for a in &mut r.agents {
                        a.name = a.name.trim().to_owned();
                        a.command = a.command.trim().to_owned();
                    }
                    r.agents.retain(|a| !a.name.is_empty() && !a.command.is_empty());
                    match s.draft.save() {
                        Ok(()) => {
                            self.config = s.draft.clone();
                            self.error = None;
                            self.loading = true;
                            self.send(Command::SetConfig(s.draft));
                        }
                        Err(e) => {
                            s.save_error = Some(e);
                            self.settings = Some(s);
                        }
                    }
                }
            }
        } else {
            // Bottom margin keeps the list clear of the panel's rounded corners.
            egui::CentralPanel::no_frame()
                .frame(Frame::new().inner_margin(Margin { left: 0, right: 0, top: 0, bottom: 6 }))
                .show(ui, |ui| self.list_ui(ui));
        }

        // Transient notice (e.g. browser failed to open).
        let now = ui.input(|i| i.time);
        if let Some((msg, until)) = &self.notice {
            if now >= *until {
                self.notice = None;
            } else {
                let p = ui.painter();
                // Floating toast inside the rounded panel.
                let galley = p.layout(msg.clone(), FontId::proportional(12.0), DANGER, full.width() - 2.0 * PAD_X - 24.0);
                let h = galley.size().y + 16.0;
                let r = Rect::from_min_max(pos2(full.left() + 10.0, full.bottom() - 10.0 - h), full.right_bottom() - vec2(10.0, 10.0));
                p.rect_filled(r, 10, SURFACE);
                p.rect_stroke(r, 10, Stroke::new(1.0, DANGER.gamma_multiply(0.5)), StrokeKind::Inside);
                p.galley(pos2(r.left() + 12.0, r.top() + 8.0), galley, DANGER);
                ui.ctx().request_repaint_after(Duration::from_secs_f64((*until - now).max(0.1)));
            }
        }


        // Panel outline, on top of everything.
        ui.painter().rect_stroke(full, PANEL_R, Stroke::new(1.0, PANEL_EDGE), StrokeKind::Inside);

        // Keep "Atualizado há X min" fresh while visible.
        ui.ctx().request_repaint_after(Duration::from_secs(30));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparent: only the rounded panel painted in `ui` is visible.
        [0.0; 4]
    }
}

// ---------------------------------------------------------------------- style

/// Rounded panel filled with the top-to-bottom gradient (a triangle fan with vertex colors).
fn paint_panel(p: &egui::Painter, rect: Rect) {
    use egui::epaint::{Mesh, RoundedRect, tessellator::path::rounded_rectangle};
    let color_at = |y: f32| {
        let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        let (a, b) = (PANEL_TOP, PANEL_BOTTOM);
        // Translucent: the acrylic blur (platform::enable_acrylic) shows through.
        Color32::from_rgba_unmultiplied(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()), PANEL_ALPHA)
    };
    let mut outline = Vec::new();
    rounded_rectangle(&mut outline, RoundedRect::new(rect, PANEL_R as f32));
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), color_at(rect.center().y));
    for &q in &outline {
        mesh.colored_vertex(q, color_at(q.y));
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(mesh);
}

fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.visuals = visuals();
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, semibold(15.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 4.0);
        style.spacing.interact_size.y = 24.0;
    });
}

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    let r = CornerRadius::same(6);
    let border = Stroke::new(1.0, BORDER);

    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = SURFACE;
    v.window_stroke = border;
    v.window_corner_radius = r;
    v.menu_corner_radius = r;
    v.extreme_bg_color = CARD;
    v.text_edit_bg_color = Some(CARD);
    v.faint_bg_color = SURFACE;
    v.weak_text_color = Some(MUTED);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = ATTENTION;
    v.error_fg_color = DANGER;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x44, 0x93, 0xf8, 70);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.interact_cursor = Some(CursorIcon::PointingHand);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = Color32::TRANSPARENT;
    w.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_MUTED);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = CARD;
    w.inactive.weak_bg_fill = CARD;
    w.inactive.bg_stroke = Stroke::new(1.0, CARD_STROKE);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = CARD_HOVER;
    w.hovered.weak_bg_fill = CARD_HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, BORDER);
    w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.corner_radius = r;

    w.active.bg_fill = BORDER;
    w.active.weak_bg_fill = BORDER;
    // Text fields: accent border when focused (Fluent).
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.0, TEXT);
    w.active.corner_radius = r;

    w.open = w.active;
    v
}

/// Segoe UI from the system (not embedded); silently keeps the default font if missing.
fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let mut load = |key: &str, file: &str| -> bool {
        match std::fs::read(dir.join(file)) {
            Ok(bytes) => {
                fonts.font_data.insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
                true
            }
            Err(_) => false,
        }
    };
    let has_regular = load("segoeui", "segoeui.ttf");
    let has_semibold = load("seguisb", "seguisb.ttf");

    let mut prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if has_regular {
        prop.insert(0, "segoeui".to_owned());
    }
    let mut semi = prop.clone();
    if has_semibold {
        semi.insert(0, "seguisb".to_owned());
    }
    fonts.families.insert(FontFamily::Proportional, prop);
    // Always defined, so `semibold()` never refers to a missing family.
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), semi);
    ctx.set_fonts(fonts);
}

// -------------------------------------------------------------------- widgets

#[derive(Clone, Copy)]
enum Icon {
    Refresh,
    Gear,
    Close,
}

/// Small square icon button drawn with the painter (no icon font needed).
fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let resp = resp.on_hover_text(tooltip).on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let color = if resp.hovered() {
        p.rect_filled(rect, 6, SURFACE);
        TEXT
    } else {
        MUTED
    };
    let c = rect.center();
    let s = Stroke::new(1.5, color);
    match icon {
        Icon::Close => {
            let d = 4.5;
            p.line_segment([c + vec2(-d, -d), c + vec2(d, d)], s);
            p.line_segment([c + vec2(d, -d), c + vec2(-d, d)], s);
        }
        Icon::Refresh => {
            let r = 5.5;
            let (a0, a1) = (-1.2_f32, -1.2 + 1.6 * std::f32::consts::PI);
            let pts: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let a = a0 + (a1 - a0) * i as f32 / 20.0;
                    c + r * vec2(a.cos(), a.sin())
                })
                .collect();
            let end = *pts.last().unwrap_or(&c);
            p.line(pts, s);
            // Arrow head pointing along the arc direction.
            let t = vec2(-a1.sin(), a1.cos());
            let n = vec2(a1.cos(), a1.sin());
            p.line_segment([end, end - t * 3.0 + n * 2.5], s);
            p.line_segment([end, end - t * 3.0 - n * 2.5], s);
        }
        Icon::Gear => {
            p.circle_stroke(c, 4.0, s);
            p.circle_filled(c, 1.4, color);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 4.0, c + d * 6.3], Stroke::new(2.0, color));
            }
        }
    }
    resp
}

/// GitHub-style underline tab with a counter pill.
fn tab_button(ui: &mut Ui, label: &str, count: Option<usize>, selected: bool) -> egui::Response {
    let p = ui.painter().clone();
    let font = if selected { semibold(13.0) } else { FontId::proportional(13.0) };
    let text_g = p.layout_no_wrap(label.to_owned(), font, if selected { TEXT } else { MUTED });
    let count_g = count.map(|n| p.layout_no_wrap(n.to_string(), FontId::proportional(11.5), TEXT));
    let pill_w = count_g.as_ref().map(|g| (g.size().x + 12.0).max(20.0));
    let w = text_g.size().x + pill_w.map_or(0.0, |pw| pw + 6.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let ty = rect.center().y - text_g.size().y / 2.0 - 1.0;
    let text_w = text_g.size().x;
    p.galley(pos2(rect.left(), ty), text_g, TEXT);
    if let (Some(g), Some(pw)) = (count_g, pill_w) {
        let pill = Rect::from_center_size(
            pos2(rect.left() + text_w + 6.0 + pw / 2.0, rect.center().y - 1.0),
            vec2(pw, 18.0),
        );
        p.rect_filled(pill, 9, if selected { ACCENT.gamma_multiply(0.3) } else { CARD_HOVER });
        p.galley(pill.center() - g.size() / 2.0, g, TEXT);
    }
    let underline = if selected {
        Some(TAB_ACTIVE)
    } else if resp.hovered() {
        Some(BORDER)
    } else {
        None
    };
    if let Some(col) = underline {
        let r = Rect::from_min_max(pos2(rect.left() + 2.0, rect.bottom() - 3.0), pos2(rect.right() - 2.0, rect.bottom()));
        p.rect_filled(r, 2, col);
    }
    resp
}

/// Settings page "Revisão com IA": agents, Herdr space, working folder and prompt.
fn ai_settings_ui(ui: &mut Ui, r: &mut review::ReviewConfig) {
    let field = |ui: &mut Ui, title: &str, hint: &str| {
        ui.add_space(8.0);
        ui.label(RichText::new(title).font(semibold(13.0)).color(TEXT));
        if !hint.is_empty() {
            ui.label(RichText::new(hint).size(11.5).color(MUTED));
        }
    };
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 4)).show(ui, |ui| {
            field(ui, "IAs", "Nome e comando que inicia a IA (Claude Code ou Codex).");
            let mut remove = None;
            for (i, a) in r.agents.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut a.name).hint_text("nome").desired_width(96.0));
                    let w = ui.available_width() - 34.0;
                    ui.add(egui::TextEdit::singleline(&mut a.command).hint_text("comando").desired_width(w));
                    if icon_button(ui, Icon::Close, "Remover").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                r.agents.remove(i);
            }
            if link_button(ui, "+ Adicionar IA").clicked() {
                r.agents.push(Agent { name: String::new(), command: String::new() });
            }

            field(ui, "Revisões simultâneas", "As demais esperam na fila.");
            ui.add(egui::DragValue::new(&mut r.max_parallel).range(1..=10).speed(0.1));

            field(ui, "Space do Herdr", "Nome do space onde as revisões abrem (precisa estar aberto).");
            ui.add(egui::TextEdit::singleline(&mut r.space).desired_width(f32::INFINITY));
            field(ui, "Pasta de trabalho", "Onde a IA inicia; a skill de revisão precisa estar disponível nela.");
            ui.add(egui::TextEdit::singleline(&mut r.cwd).hint_text(r"C:\caminho\da\pasta").desired_width(f32::INFINITY));
            field(ui, "Prompt", "Use {url}, {repo} e {number}.");
            ui.add(egui::TextEdit::multiline(&mut r.prompt).desired_rows(5).desired_width(f32::INFINITY));
            if link_button(ui, "Restaurar prompt padrão").clicked() {
                r.prompt = review::DEFAULT_PROMPT.into();
            }
            ui.add_space(8.0);
        });
    });
}

fn link_button(ui: &mut Ui, text: &str) -> egui::Response {
    let resp = ui.add(
        egui::Label::new(RichText::new(text).size(12.0).color(ACCENT)).sense(Sense::click()),
    );
    if resp.hovered() {
        let r = resp.rect;
        ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, ACCENT));
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

fn repo_checkbox(ui: &mut Ui, on: &mut bool, name: &str) {
    ui.add(egui::Checkbox::new(on, RichText::new(name).size(13.0).color(TEXT)));
}

/// Review thread -> UI.
enum ReviewMsg {
    /// Terminal address, or why it could not start.
    Started(Result<String, String>),
    Finished(review::Progress),
}

/// Pill for the last AI review: running, reviewed or failed, with local date/time.
fn review_pill(r: &review::Record) -> (String, Color32) {
    match r.finished_at {
        None if r.queued => (format!("na fila · {}", r.agent), MUTED),
        None => (format!("em revisão · {}", r.agent), ACCENT),
        Some(at) if r.failed => (format!("falhou · {}", platform::local_datetime(at)), DANGER),
        Some(at) => (format!("revisado · {}", platform::local_datetime(at)), OPEN),
    }
}

/// Where the user's own PR stands: review decision and merge conflict.
fn status_pills(pr: &PullRequest) -> Vec<(String, Color32)> {
    let decision = match pr.decision {
        Decision::Approved => Some(("aprovado", OPEN)),
        Decision::ChangesRequested => Some(("mudanças pedidas", DANGER)),
        Decision::Pending => None,
    };
    let conflict = pr.conflict.then_some(("conflito", ATTENTION));
    decision.into_iter().chain(conflict).map(|(t, c)| (t.to_owned(), c)).collect()
}

enum RowAction {
    None,
    Open,
    /// "Revisar" clicked; the button's rect (to anchor the AI picker).
    Review(Rect),
}

/// One PR item: status dot + `owner/repo #n` + age, then title (max 2 rows), then pills
/// (open threads, review status, last AI review), and optionally a "Revisar" button.
fn pr_row(
    ui: &mut Ui,
    pr: &PullRequest,
    badge: Option<Color32>,
    now: i64,
    extra: Vec<(String, Color32)>,
    button: bool,
    check: Option<Check>,
) -> RowAction {
    let p = ui.painter().clone();
    let width = ui.available_width();
    // Card inset in the list, then padding inside the card.
    let (mx, my, pad, pad_y, dot_col) = (CARD_MX, 3.0, 12.0, 10.0, 16.0);
    let inner_w = width - 2.0 * mx - 2.0 * pad;
    let small = FontId::proportional(12.0);

    let time_g = p.layout_no_wrap(relative_time(now, pr.updated_at), small.clone(), MUTED);
    let meta_w = (inner_w - dot_col - time_g.size().x - 8.0).max(20.0);
    // The owner is shown by the group header; keep only the repo name here.
    let repo = pr.repo.split_once('/').map_or(pr.repo.as_str(), |(_, r)| r);
    let meta_g = p.layout_job(elided_job(format!("{repo} #{}", pr.number), small, MUTED, meta_w, 1));
    let btn_g = button.then(|| p.layout_no_wrap("Revisar".into(), FontId::proportional(12.0), TEXT));
    let btn_size = btn_g.as_ref().map(|g| g.size() + vec2(18.0, 8.0));
    let title_w = (inner_w - dot_col - btn_size.map_or(0.0, |s| s.x + 10.0)).max(20.0);
    let title_g = p.layout_job(elided_job(pr.title.clone(), FontId::proportional(14.0), TEXT, title_w, 2));
    let pills: Vec<_> = badge
        .filter(|_| pr.open_threads > 0)
        .map(|c| (threads_label(pr.open_threads), c))
        .into_iter()
        .chain(extra)
        .map(|(text, c)| (p.layout_no_wrap(text, FontId::proportional(11.5), c), c))
        .collect();

    let meta_h = meta_g.size().y.max(time_g.size().y);
    let badge_h = pills.first().map_or(0.0, |(g, _)| g.size().y + 4.0 + 7.0);
    let title_h = title_g.size().y.max(btn_size.map_or(0.0, |s| s.y));
    let card_h = pad_y + meta_h + 3.0 + title_h + badge_h + pad_y;

    let (rect, _) = ui.allocate_exact_size(vec2(width, card_h + 2.0 * my), Sense::hover());
    let card = rect.shrink2(vec2(mx, my));
    let resp = ui.interact(card, ui.scope_id().with(("card", pr.url.as_str())), Sense::click());
    let left = card.left() + pad;
    // Registered after the card, so it wins the click when the pointer is on it.
    let btn = btn_size.map(|s| {
        let r = Rect::from_min_size(pos2(card.right() - pad - s.x, card.top() + pad_y + meta_h + 3.0), s);
        (r, ui.interact(r, resp.id.with("review"), Sense::click()))
    });
    if !ui.is_rect_visible(rect) {
        return RowAction::None;
    }
    let hot = resp.hovered() || btn.as_ref().is_some_and(|(_, b)| b.hovered());
    let selected = check == Some(Check::On);
    p.rect_filled(card, CARD_R, if hot { CARD_HOVER } else { CARD });
    let edge = if selected { ACCENT.gamma_multiply(0.7) } else { CARD_STROKE };
    p.rect_stroke(card, CARD_R, Stroke::new(1.0, edge), StrokeKind::Inside);
    if let (Some((r, b)), Some(g)) = (&btn, btn_g) {
        let on = b.hovered();
        p.rect_filled(*r, 6, if on { ACCENT.gamma_multiply(0.25) } else { CARD });
        p.rect_stroke(*r, 6, Stroke::new(1.0, if on { ACCENT } else { CARD_STROKE }), StrokeKind::Inside);
        p.galley(r.center() - g.size() / 2.0, g, TEXT);
    }

    let mut y = card.top() + pad_y;
    let dot = pos2(left + 4.0, y + meta_h / 2.0);
    match check {
        Some(c) => paint_check(&p, dot, c),
        None => {
            p.circle_filled(dot, 4.0, if pr.is_draft { MUTED } else { OPEN });
        }
    }
    p.galley(pos2(left + dot_col, y), meta_g, MUTED);
    p.galley(pos2(card.right() - pad - time_g.size().x, y), time_g, MUTED);
    y += meta_h + 3.0;

    p.galley(pos2(left + dot_col, y), title_g, TEXT);
    y += title_h;

    if !pills.is_empty() {
        y += 7.0;
        let mut x = left + dot_col;
        for (g, c) in pills {
            let pill = Rect::from_min_size(pos2(x, y), g.size() + vec2(14.0, 4.0));
            p.rect_filled(pill, 10, c.gamma_multiply(0.14));
            p.galley(pill.min + vec2(7.0, 2.0), g, c);
            x = pill.right() + 6.0;
        }
    }

    if let Some((r, b)) = btn
        && b.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Revisar com IA").clicked()
    {
        return RowAction::Review(r);
    }
    let tooltip = if pr.is_draft { format!("{} (rascunho)", pr.title) } else { pr.title.clone() };
    if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text_at_pointer(tooltip).clicked() {
        RowAction::Open
    } else {
        RowAction::None
    }
}

/// Section title inside a tab (Fluent style): colored dot + "Title · n" + hint.
fn section_header(ui: &mut Ui, title: &str, hint: &str, count: usize, color: Color32) {
    let p = ui.painter().clone();
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let x = rect.left() + PAD_X;
    let cy = rect.center().y + 2.0;
    p.circle_filled(pos2(x + 3.0, cy), 3.5, color);
    let title_g = p.layout_no_wrap(format!("{title} · {count}"), semibold(12.5), TEXT);
    let title_w = title_g.size().x;
    p.galley(pos2(x + 12.0, cy - title_g.size().y / 2.0), title_g, TEXT);
    let hint_g = p.layout_no_wrap(hint.to_owned(), FontId::proportional(11.5), MUTED);
    p.galley(pos2(x + 12.0 + title_w + 8.0, cy - hint_g.size().y / 2.0), hint_g, MUTED);
}

struct HeaderStyle {
    open: bool,
    /// Show the drag grip.
    grip: bool,
    bg: Option<Color32>,
    /// Bottom divider line (off for the floating card).
    divider: bool,
    /// Selection mode: group checkbox instead of the chevron.
    check: Option<Check>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Off,
    Partial,
    On,
    /// Not selectable (review queued or running).
    Disabled,
}

/// 14 px round check (Fluent style) centered on `c`.
fn paint_check(p: &egui::Painter, c: Pos2, state: Check) {
    let r = 7.0;
    match state {
        Check::On | Check::Partial => {
            p.circle_filled(c, r, ACCENT);
            let s = Stroke::new(1.6, Color32::WHITE);
            if state == Check::On {
                p.line_segment([c + vec2(-3.2, 0.2), c + vec2(-1.0, 2.6)], s);
                p.line_segment([c + vec2(-1.0, 2.6), c + vec2(3.4, -2.4)], s);
            } else {
                p.line_segment([c + vec2(-3.0, 0.0), c + vec2(3.0, 0.0)], s);
            }
        }
        Check::Off => {
            p.circle_stroke(c, r - 0.5, Stroke::new(1.3, MUTED));
        }
        Check::Disabled => {
            p.circle_filled(c, r, CARD);
            p.circle_stroke(c, r - 0.5, Stroke::new(1.0, CARD_STROKE));
        }
    }
}

/// Paints a collapsible owner header (chevron + "name · n") into `rect`.
fn paint_group_header(p: &egui::Painter, rect: Rect, label: &str, count: usize, style: HeaderStyle) {
    let HeaderStyle { open, grip, bg, divider, check } = style;
    let width = rect.width();
    if let Some(bg) = bg {
        p.rect_filled(rect.shrink2(vec2(CARD_MX, 2.0)), CARD_R, bg);
    }
    // Grip (2×3 dots): hints that the group can be dragged.
    if grip {
        let gx = rect.right() - PAD_X - 2.0;
        for row in -1..=1 {
            for col in 0..2 {
                let c = pos2(gx - col as f32 * 4.0, rect.center().y + row as f32 * 4.0);
                p.circle_filled(c, 1.1, MUTED);
            }
        }
    }
    let c = pos2(rect.left() + PAD_X + 6.0, rect.center().y);
    if let Some(state) = check {
        paint_check(p, c, state);
    } else {
        let tri = if open {
            vec![c + vec2(-3.5, -1.5), c + vec2(3.5, -1.5), c + vec2(0.0, 2.5)]
        } else {
            vec![c + vec2(-1.5, -3.5), c + vec2(2.5, 0.0), c + vec2(-1.5, 3.5)]
        };
        p.add(egui::Shape::convex_polygon(tri, MUTED, Stroke::NONE));
    }

    let x = rect.left() + PAD_X + 18.0;
    let count_g = p.layout_no_wrap(format!("· {count}"), FontId::proportional(12.0), MUTED);
    let name_w = (width - (x - rect.left()) - PAD_X - count_g.size().x - 24.0).max(20.0);
    let name_g = p.layout_job(elided_job(label.to_owned(), semibold(12.5), TEXT, name_w, 1));
    let name_w = name_g.size().x;
    p.galley(pos2(x, rect.center().y - name_g.size().y / 2.0), name_g, TEXT);
    p.galley(pos2(x + name_w + 5.0, rect.center().y - count_g.size().y / 2.0), count_g, MUTED);
    if divider {
        p.hline(rect.shrink2(vec2(PAD_X, 0.0)).x_range(), rect.bottom() - 0.5, Stroke::new(1.0, BORDER_MUTED));
    }
}

/// Groups PRs by repo owner. Owners in `order` (user-dragged, lowercase) come first in
/// that order; the rest follow with the viewer's own repos first, then A–Z.
/// Order inside each group is preserved (most recently updated first).
fn group_by_owner<'a>(
    items: &'a [PullRequest],
    viewer: &str,
    order: &[String],
) -> Vec<(String, Vec<&'a PullRequest>)> {
    let mut groups: Vec<(String, Vec<&PullRequest>)> = Vec::new();
    for pr in items {
        let owner = pr.repo.split_once('/').map_or(pr.repo.as_str(), |(o, _)| o);
        match groups.iter_mut().find(|(o, _)| o.eq_ignore_ascii_case(owner)) {
            Some((_, v)) => v.push(pr),
            None => groups.push((owner.to_owned(), vec![pr])),
        }
    }
    groups.sort_by_key(|(o, _)| {
        let lc = o.to_lowercase();
        let pos = order.iter().position(|x| *x == lc).unwrap_or(usize::MAX);
        (pos, !o.eq_ignore_ascii_case(viewer), lc)
    });
    groups
}

fn elided_job(text: String, font: FontId, color: Color32, max_width: f32, max_rows: usize) -> LayoutJob {
    let mut job = LayoutJob::simple(text, font, color, max_width);
    job.wrap.max_rows = max_rows;
    job.wrap.break_anywhere = max_rows == 1;
    job.wrap.overflow_character = Some('…');
    job
}

/// Thin spinner (the built-in one uses a 3px stroke).
fn spinner(ui: &Ui, rect: Rect, color: Color32) {
    ui.ctx().request_repaint();
    let t = ui.input(|i| i.time);
    let r = rect.width().min(rect.height()) / 2.0 - 1.0;
    let start = t * std::f64::consts::TAU;
    let end = start + 4.0;
    let pts: Vec<Pos2> = (0..=24)
        .map(|i| {
            let a = (start + (end - start) * i as f64 / 24.0) as f32;
            rect.center() + r * vec2(a.cos(), a.sin())
        })
        .collect();
    ui.painter().line(pts, Stroke::new(1.5, color));
}

/// Vertically/horizontally centered block in the remaining space.
fn centered<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let top = (ui.available_height() * 0.3).max(16.0);
    ui.vertical_centered(|ui| {
        ui.add_space(top);
        add(ui)
    })
    .inner
}

/// Error state (R9); returns true when "Tentar novamente" is clicked.
fn error_state(ui: &mut Ui, err: &str) -> bool {
    centered(ui, |ui| {
        ui.set_max_width(ui.available_width() - 2.0 * PAD_X);
        ui.label(RichText::new(err).size(13.0).color(DANGER));
        ui.add_space(8.0);
        ui.button("Tentar novamente").clicked()
    })
}

fn hline_full(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, color));
}

// ------------------------------------------------------------- pure helpers

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Compact age: "agora", "5m", "3h", "2d", "4sem", "3mês", "2a".
fn relative_time(now: i64, then: i64) -> String {
    let s = now - then;
    if s < 60 {
        return "agora".into();
    }
    let (m, h, d) = (s / 60, s / 3600, s / 86_400);
    match () {
        _ if m < 60 => format!("{m}m"),
        _ if h < 24 => format!("{h}h"),
        _ if d < 7 => format!("{d}d"),
        _ if d < 30 => format!("{}sem", d / 7),
        _ if d < 365 => format!("{}mês", d / 30),
        _ => format!("{}a", d / 365),
    }
}

/// Header status line.
fn updated_label(now: i64, fetched_at: i64) -> String {
    let m = (now - fetched_at).max(0) / 60;
    match m {
        0 => "Atualizado agora".into(),
        1..=59 => format!("Atualizado há {m} min"),
        _ => format!("Atualizado há {} h", m / 60),
    }
}

fn threads_label(n: u32) -> String {
    if n == 1 { "1 thread".into() } else { format!("{n} threads") }
}

/// Case-insensitive substring filter over "owner/name".
fn filter_repos<'a>(repos: &'a [RepoInfo], query: &str) -> Vec<&'a RepoInfo> {
    let q = query.trim().to_lowercase();
    repos
        .iter()
        .filter(|r| q.is_empty() || r.name_with_owner.to_lowercase().contains(&q))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_time_buckets() {
        let now = 1_000_000_000;
        assert_eq!(relative_time(now, now), "agora");
        assert_eq!(relative_time(now, now + 30), "agora"); // clock skew
        assert_eq!(relative_time(now, now - 59), "agora");
        assert_eq!(relative_time(now, now - 60), "1m");
        assert_eq!(relative_time(now, now - 5 * 60), "5m");
        assert_eq!(relative_time(now, now - 3 * 3600), "3h");
        assert_eq!(relative_time(now, now - 2 * 86_400), "2d");
        assert_eq!(relative_time(now, now - 28 * 86_400), "4sem");
        assert_eq!(relative_time(now, now - 90 * 86_400), "3mês");
        assert_eq!(relative_time(now, now - 800 * 86_400), "2a");
    }

    #[test]
    fn updated_label_text() {
        assert_eq!(updated_label(100, 100), "Atualizado agora");
        assert_eq!(updated_label(100, 200), "Atualizado agora");
        assert_eq!(updated_label(1000, 1000 - 5 * 60), "Atualizado há 5 min");
        assert_eq!(updated_label(10_000, 10_000 - 2 * 3600), "Atualizado há 2 h");
    }

    #[test]
    fn threads_plural() {
        assert_eq!(threads_label(1), "1 thread");
        assert_eq!(threads_label(3), "3 threads");
    }

    #[test]
    fn groups_viewer_first_then_owners_alphabetically() {
        let pr = |repo: &str, n: u64| PullRequest {
            repo: repo.into(),
            number: n,
            title: String::new(),
            url: String::new(),
            author: String::new(),
            created_at: 0,
            updated_at: 0,
            is_draft: false,
            open_threads: 0,
            decision: Default::default(),
            conflict: false,
        };
        let items = vec![pr("zeta/a", 1), pr("Me/x", 2), pr("acme/b", 3), pr("zeta/c", 4), pr("me/y", 5)];
        let g = group_by_owner(&items, "me", &[]);
        let owners: Vec<&str> = g.iter().map(|(o, _)| o.as_str()).collect();
        // GitHub logins are case-insensitive: "Me" and "me" are the same (viewer) group, first.
        assert_eq!(owners, ["Me", "acme", "zeta"]);
        let nums = |i: usize| g[i].1.iter().map(|p| p.number).collect::<Vec<_>>();
        assert_eq!(nums(0), [2, 5]);
        assert_eq!(nums(2), [1, 4], "order inside a group is preserved");

        // Saved (dragged) order wins; unknown owners follow the default rule.
        let g = group_by_owner(&items, "me", &["zeta".to_string()]);
        let owners: Vec<&str> = g.iter().map(|(o, _)| o.as_str()).collect();
        assert_eq!(owners, ["zeta", "Me", "acme"]);
    }

    #[test]
    fn filter_repos_case_insensitive() {
        let repos = vec![
            RepoInfo { name_with_owner: "Octo/Hello".into(), is_private: false },
            RepoInfo { name_with_owner: "acme/widget".into(), is_private: true },
        ];
        let names = |q: &str| filter_repos(&repos, q).iter().map(|r| r.name_with_owner.clone()).collect::<Vec<_>>();
        assert_eq!(names(""), vec!["Octo/Hello", "acme/widget"]);
        assert_eq!(names("  hello "), vec!["Octo/Hello"]);
        assert_eq!(names("ACME"), vec!["acme/widget"]);
        assert!(names("zzz").is_empty());
    }
}
