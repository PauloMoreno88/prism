//! UI: flyout panel (GitHub Primer dark look), settings screen and window behavior (R5–R10).

use crate::clickup::{self, Task};
use crate::links::{Alert, Links, PrState as LinkState};
use crate::home;
use crate::config::{Config, Source};
use crate::hub;
use crate::youtube;
use crate::model::{Command, Decision, Event, PullRequest, RepoInfo, Snapshot};
use crate::platform;
use crate::reminders::{self, Reminder, Reminders};
use crate::toast;
use crate::review::{self, Agent};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Frame, Key, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, TextStyle, TextWrapMode, Ui, Vec2, ViewportCommand, pos2, text::LayoutJob, vec2,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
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
/// Drag/settle "section" id of the ClickUp list (GitHub sections are 0 and 1).
const TASKS_SI: u8 = 100;

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Mine,
    Review,
    Threads,
    /// Reviewed PRs with nothing left open: waiting for approval/merge.
    Ready,
    /// The ClickUp list (not a GitHub tab; keys its groups and animations).
    Tasks,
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
    page: Page,
    /// New ClickUp token typed by the user (never shown back), and "remove" pressed.
    token: String,
    remove_token: bool,
}

/// Inline create/edit form of the Lembretes side (R16).
struct RemForm {
    /// None = new reminder.
    editing: Option<u64>,
    action: String,
    minutes: u32,
    /// "Personalizado" chosen instead of a preset.
    custom: bool,
    /// Focus the text field on the next frame (just opened).
    focus: bool,
}

/// What a reminder card asked for.
#[derive(Debug, Clone, Copy)]
enum RemAction {
    Check(u64),
    Snooze(u64, u32),
    Discard(u64),
    Edit(u64),
    Toggle(u64),
    Delete(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Repos,
    Ai,
    ClickUp,
    Hub,
    YouTube,
}

/// Tabs of the Hub system (docs/SPEC-hub.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HubTab {
    Daily,
    Personal,
    Health,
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

    /// System shown; None = the Home (not persisted: every launch opens the Home, H1).
    view: Option<Source>,
    /// Home entrance animation start per card (`input.time`) [Lembretes, GitHub, ClickUp, Hub, YouTube];
    /// None restarts it from zero on the next frame.
    anim: [Option<f64>; 5],
    /// Some = settings screen is shown instead of the list.
    settings: Option<Settings>,
    repos: Option<Vec<RepoInfo>>,
    repos_loading: bool,
    repos_error: Option<String>,

    /// ClickUp side: last tasks, refresh state, whether a token is stored, workspaces.
    tasks: Option<clickup::Tasks>,
    /// Task ↔ PR links, rebuilt whenever either side changes (SPEC-links).
    links: Links,
    /// Current sprint cards, anyone's (SPEC-team); None until the first answer.
    sprint: Option<Result<clickup::Sprint, String>>,
    /// The team's PRs (open, merged), kept across GitHub refreshes (SPEC-team T5).
    team_prs: Option<(Vec<PullRequest>, Vec<PullRequest>)>,
    /// PR popup over a task card (L15): (task id, the button's rect).
    pr_popup: Option<(String, Rect)>,
    /// Card popup over a PR card (L18): (PR url, the button's rect).
    card_popup: Option<(String, Rect)>,
    /// Full PR data fetched for the popup (L17), by url.
    pr_details: HashMap<String, PullRequest>,
    /// ClickUp tab: None = "Meus", Some(person) = that person's sprint cards (T1).
    cu_tab: Option<String>,
    /// Tasks outside the user's list mentioned by PRs, by uppercase key (None = not found).
    others: HashMap<String, Option<Task>>,
    /// A `LookupTasks` is in flight.
    lookup_pending: bool,
    tasks_loading: bool,
    tasks_error: Option<String>,
    has_token: bool,
    teams: Option<Result<Vec<clickup::Team>, String>>,

    /// Hub side (docs/SPEC-hub.md): last read of the vault files; None until the first one.
    hub: Option<Result<hub::Hub, String>>,
    hub_loading: bool,
    hub_tx: Sender<Result<hub::Hub, String>>,
    hub_rx: Receiver<Result<hub::Hub, String>>,
    hub_tab: HubTab,
    /// YouTube side (docs/SPEC-youtube.md): last read of the bot's files; None until the first one.
    youtube: Option<Result<youtube::Youtube, String>>,
    yt_loading: bool,
    yt_tx: Sender<Result<youtube::Youtube, String>>,
    yt_rx: Receiver<Result<youtube::Youtube, String>>,
    /// `input.time` of the last read, for the 5 min reload (Y8).
    yt_loaded_at: f64,
    /// Schedule switch (Y5): last status and a command in flight.
    yt_schedule: Option<Result<youtube::Schedule, String>>,
    yt_schedule_busy: bool,
    yt_schedule_tx: Sender<Result<youtube::Schedule, String>>,
    yt_schedule_rx: Receiver<Result<youtube::Schedule, String>>,
    /// "Copiado!" feedback (Y3): (package id:field, until `input.time`).
    yt_copied: Option<(String, f64)>,
    /// Day shown in the Daily tab (index in `Hub::days`, 0 = newest).
    hub_day: usize,
    /// To wake the UI from the file-reading thread.
    ctx: egui::Context,

    /// Lembretes side (docs/SPEC-reminders.md): reminders and their state (persisted).
    reminders: Reminders,
    /// Global switch (R2): on at every start, never persisted.
    rem_on: bool,
    rem_form: Option<RemForm>,
    /// "Descartar tudo" waiting for confirmation (R9).
    rem_confirm: bool,
    /// Toast clicks, delivered from a system thread.
    toast_rx: Receiver<toast::Action>,
    toast_sink: toast::Sink,
    /// Next instant (unix s) the scheduler has work, watched by the ticker thread.
    rem_deadline: Arc<AtomicI64>,
    /// Taskbar attention mark last applied (None = apply again).
    badge: Option<bool>,
    /// The panel is being restored by a toast click: place it at the last anchor, not the cursor.
    toast_open: bool,

    /// Transient message (e.g. failure opening the browser) and its expiry (`input.time`).
    notice: Option<(String, f64)>,

    /// Expanded owner groups per (tab, section) (session only; collapsed by default).
    expanded: HashSet<(Tab, u8, String)>,
    /// Collapsed repo sub-groups per (tab, section), keyed `owner/repo` (session only; open by default).
    collapsed_repos: HashSet<(Tab, u8, String)>,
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
        let (hub_tx, hub_rx) = mpsc::channel();
        let (yt_tx, yt_rx) = mpsc::channel();
        let (yt_schedule_tx, yt_schedule_rx) = mpsc::channel();
        let has_token = platform::read_secret(clickup::CRED_TARGET).is_some();

        // Reminders start from zero at every launch (Q6), with the global switch on (R2).
        let mut rems = Reminders::load();
        rems.arm_all(unix_now());
        let (toast_tx, toast_rx) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let toast_sink: toast::Sink = Arc::new(move |a| {
            let _ = toast_tx.send(a);
            ctx.request_repaint();
        });
        let toast_err = toast::register().err();
        // Toasts left by a previous run have no live click handler.
        toast::clear_all();
        // Wakes the UI (also while hidden) when the scheduler has something due.
        let rem_deadline = Arc::new(AtomicI64::new(i64::MAX));
        {
            let (deadline, ctx) = (rem_deadline.clone(), cc.egui_ctx.clone());
            let _ = std::thread::Builder::new().name("reminders".into()).spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    if unix_now() >= deadline.load(Ordering::Relaxed) {
                        ctx.request_repaint();
                    }
                }
            });
        }

        let mut app = Self {
            config,
            cmd_tx,
            ev_rx,
            snapshot: None,
            // The worker starts with a refresh.
            loading: true,
            error: None,
            tab: Tab::Mine,
            view: None,
            anim: [None; 5],
            settings: None,
            repos: None,
            repos_loading: false,
            repos_error: None,
            has_token,
            tasks: None,
            links: Links::default(),
            sprint: None,
            team_prs: None,
            pr_popup: None,
            pr_details: HashMap::new(),
            card_popup: None,
            cu_tab: None,
            others: HashMap::new(),
            lookup_pending: false,
            // The worker starts by refreshing both sides.
            tasks_loading: has_token,
            tasks_error: None,
            teams: None,
            hub: None,
            hub_loading: false,
            hub_tx,
            hub_rx,
            hub_tab: HubTab::Daily,
            youtube: None,
            yt_loading: false,
            yt_tx,
            yt_rx,
            yt_loaded_at: 0.0,
            yt_schedule: None,
            yt_schedule_busy: false,
            yt_schedule_tx,
            yt_schedule_rx,
            yt_copied: None,
            hub_day: 0,
            ctx: cc.egui_ctx.clone(),
            reminders: rems,
            rem_on: true,
            rem_form: None,
            rem_confirm: false,
            toast_rx,
            toast_sink,
            rem_deadline,
            badge: None,
            toast_open: false,
            notice: toast_err.map(|e| (e, 8.0)),
            expanded: HashSet::new(),
            collapsed_repos: HashSet::new(),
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
        app.load_hub();
        app.load_youtube();
        app.load_schedule("status");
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

    fn refresh_tasks(&mut self) {
        if self.has_token && !self.tasks_loading {
            self.tasks_loading = true;
            self.send(Command::RefreshTasks);
        }
    }

    /// Reads the vault files off the UI thread (D6).
    fn load_hub(&mut self) {
        if self.hub_loading {
            return;
        }
        self.hub_loading = true;
        let (tx, ctx, path) = (self.hub_tx.clone(), self.ctx.clone(), self.config.hub.path());
        let started = std::thread::Builder::new().name("hub".into()).spawn(move || {
            let _ = tx.send(hub::load(&path));
            ctx.request_repaint();
        });
        if started.is_err() {
            self.hub_loading = false;
        }
    }

    /// Reads the bot's files off the UI thread (Y8).
    fn load_youtube(&mut self) {
        if self.yt_loading {
            return;
        }
        self.yt_loading = true;
        self.yt_loaded_at = self.time;
        let (tx, ctx, cfg) = (self.yt_tx.clone(), self.ctx.clone(), self.config.youtube.clone());
        let started = std::thread::Builder::new().name("youtube".into()).spawn(move || {
            let _ = tx.send(youtube::load(&cfg));
            ctx.request_repaint();
        });
        if started.is_err() {
            self.yt_loading = false;
        }
    }

    /// Runs the bot's `agendar <sub>` off the UI thread (Y5). One command at a time.
    fn load_schedule(&mut self, sub: &'static str) {
        if self.yt_schedule_busy {
            return;
        }
        self.yt_schedule_busy = true;
        let (tx, ctx, cfg) = (self.yt_schedule_tx.clone(), self.ctx.clone(), self.config.youtube.clone());
        let started = std::thread::Builder::new().name("youtube-agenda".into()).spawn(move || {
            let _ = tx.send(youtube::schedule(&cfg, sub));
            ctx.request_repaint();
        });
        if started.is_err() {
            self.yt_schedule_busy = false;
        }
    }

    fn open_settings(&mut self) {
        self.open_settings_at(Page::Repos);
    }

    fn open_settings_at(&mut self, page: Page) {
        self.settings = Some(Settings {
            draft: self.config.clone(),
            search: String::new(),
            save_error: None,
            page,
            token: String::new(),
            remove_token: false,
        });
        if self.repos.is_none() && !self.repos_loading {
            self.load_repos();
        }
        if self.has_token {
            self.teams = None;
            self.send(Command::LoadTeams);
        }
    }

    /// Opens a system, or the Home with None (H1, H4).
    fn set_view(&mut self, view: Option<Source>) {
        if self.view != view {
            self.view = view;
            self.anim = [None; 5];
            self.selecting = false;
            self.picker = None;
            self.rem_confirm = false;
        }
    }

    fn save_reminders(&mut self) {
        if let Err(e) = self.reminders.save() {
            self.notice = Some((e, self.time + 8.0));
        }
    }

    fn show_toast(&mut self, id: u64) {
        let Some(r) = self.reminders.get(id) else { return };
        if let Err(e) = toast::show(id, &reminders::toast_body(&r.action, r.pending), &self.toast_sink) {
            self.notice = Some((e, self.time + 8.0));
        }
    }

    /// Applies toast clicks and runs the scheduler; every frame, also while hidden.
    fn run_reminders(&mut self, ctx: &egui::Context) {
        let now = unix_now();
        while let Ok(a) = self.toast_rx.try_recv() {
            match a {
                toast::Action::Open => {
                    self.settings = None;
                    self.set_view(Some(Source::Reminders));
                    self.toast_open = true;
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                toast::Action::Done(id) => self.apply_rem(RemAction::Check(id)),
                toast::Action::Snooze(id, m) => self.apply_rem(RemAction::Snooze(id, m)),
            }
        }
        let before = self.reminders.next_deadline();
        let fire = self.reminders.tick(now, self.rem_on);
        for id in &fire {
            self.show_toast(*id);
        }
        let deadline = self.reminders.next_deadline();
        if !fire.is_empty() || deadline != before {
            self.save_reminders();
        }
        self.rem_deadline.store(deadline.unwrap_or(i64::MAX), Ordering::Relaxed);
        // A new tick marks the button again even if it already was.
        let want = self.reminders.pending_count() > 0;
        if let Some(h) = self.hwnd
            && (self.badge != Some(want) || !fire.is_empty())
        {
            self.badge = Some(want);
            toast::set_attention(h, want);
        }
    }

    /// Card and toast actions (R7–R11).
    fn apply_rem(&mut self, a: RemAction) {
        let now = unix_now();
        let r = &mut self.reminders;
        match a {
            RemAction::Check(id) => {
                r.check(id, now);
                toast::remove(id);
            }
            // The toast stays in the Action Center while snoozed (R8).
            RemAction::Snooze(id, m) => r.snooze(id, m, now),
            RemAction::Discard(id) => {
                r.discard(id);
                toast::remove(id);
            }
            RemAction::Edit(id) => {
                if let Some(it) = r.get(id) {
                    self.rem_form = Some(RemForm {
                        editing: Some(id),
                        action: it.action.clone(),
                        minutes: it.interval_min,
                        custom: !reminders::PRESETS_MIN.contains(&it.interval_min),
                        focus: true,
                    });
                }
                return;
            }
            RemAction::Toggle(id) => {
                if let Some(on) = r.get(id).map(|it| !it.enabled) {
                    r.set_enabled(id, on, self.rem_on, now);
                }
            }
            RemAction::Delete(id) => {
                r.remove(id);
                toast::remove(id);
                if self.rem_form.as_ref().is_some_and(|f| f.editing == Some(id)) {
                    self.rem_form = None;
                }
            }
        }
        self.save_reminders();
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
        let listed: HashSet<&str> = [
            &snap.mine,
            &snap.review_requested,
            &snap.threads_on_mine,
            &snap.threads_started,
            &snap.ready_reviewed,
        ]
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

    /// Rebuilds the task ↔ PR links from the current snapshot and tasks.
    fn relink(&mut self) {
        // The user's tasks, then the sprint's not already among them (each card once, T6).
        let mut items: Vec<Task> = self.tasks.as_ref().map_or_else(Vec::new, |t| t.items.clone());
        if let Some(Ok(sp)) = &self.sprint {
            let mine: HashSet<String> = items.iter().map(|t| t.id.clone()).collect();
            items.extend(sp.items.iter().filter(|t| !mine.contains(&t.id)).cloned());
        }
        // The snapshot plus the team's PRs, which arrive on their own (links only).
        let snap = self.snapshot.clone().map(|mut s| {
            if let Some((open, merged)) = &self.team_prs {
                s.team_open = open.clone();
                let known: HashSet<String> = s.merged.iter().map(|p| p.url.clone()).collect();
                s.merged.extend(merged.iter().filter(|p| !known.contains(&p.url)).cloned());
            }
            s
        });
        let others = self.others.values().flatten();
        self.links = Links::build(snap.as_ref(), &items, others, &self.config.clickup.merged_stages());
    }

    /// Asks the worker for tasks that PRs mention but the user's list lacks (L11): the unknown
    /// ones, or all of them again when `all` (after any refresh, to keep stages current).
    fn lookup_others(&mut self, all: bool) {
        let (Some(snap), Some(tasks)) = (&self.snapshot, &self.tasks) else { return };
        if self.lookup_pending || !self.has_token {
            return;
        }
        let keys: Vec<String> =
            crate::links::missing_keys(snap, &tasks.items).into_iter().filter(|k| all || !self.others.contains_key(k)).collect();
        if !keys.is_empty() {
            self.lookup_pending = true;
            self.send(Command::LookupTasks(keys));
        }
    }

    fn drain_events(&mut self) {
        while let Ok(y) = self.yt_rx.try_recv() {
            self.yt_loading = false;
            self.youtube = Some(y);
        }
        while let Ok(s) = self.yt_schedule_rx.try_recv() {
            self.yt_schedule_busy = false;
            self.yt_schedule = Some(s);
        }
        // Y8: the bot writes packages during the night; reread every 5 min, every 20 s while it runs (Y9).
        let every = if self.yt_live_active() { 20.0 } else { 300.0 };
        if self.time - self.yt_loaded_at > every {
            self.load_youtube();
        }
        while let Ok(h) = self.hub_rx.try_recv() {
            // Keep an older day on screen when a newer daily arrives.
            let shown = self.hub_days().get(self.hub_day).map(|d| d.date.clone()).filter(|_| self.hub_day > 0);
            self.hub_loading = false;
            self.hub = Some(h);
            self.hub_day = shown.and_then(|d| self.hub_days().iter().position(|x| x.date == d)).unwrap_or(0);
        }
        while let Ok(ev) = self.ev_rx.try_recv() {
            match ev {
                Event::Loading => self.loading = true,
                Event::Snapshot(s) => {
                    self.anim[1] = None;
                    self.check_vanished(&s);
                    self.snapshot = Some(s);
                    self.loading = false;
                    self.error = None;
                    self.relink();
                    // Stages of looked-up tasks are refreshed with every GitHub refresh too (⟳ on
                    // the GitHub side does not reload the user's tasks); one lookup in flight at a time.
                    self.lookup_others(true);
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
                Event::TasksLoading => self.tasks_loading = true,
                Event::Tasks(t) => {
                    self.anim[2] = None;
                    self.tasks = Some(t);
                    self.tasks_loading = false;
                    self.tasks_error = None;
                    self.relink();
                    self.lookup_others(true);
                }
                Event::TasksError(e) => {
                    self.tasks_loading = false;
                    self.tasks_error = Some(e);
                }
                Event::Teams(t) => self.teams = Some(t),
                Event::PrDetails(prs) => {
                    for p in prs {
                        self.pr_details.insert(p.url.clone(), p);
                    }
                }
                Event::TeamPrs(open, merged) => {
                    self.team_prs = Some((open, merged));
                    self.relink();
                }
                Event::Sprint(sp) => {
                    self.sprint = Some(sp);
                    self.relink();
                }
                Event::TaskLookup(found) => {
                    self.lookup_pending = false;
                    for (k, t) in found {
                        self.others.insert(k.to_uppercase(), t);
                    }
                    self.relink();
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
        let stale = self.tasks.as_ref().is_none_or(|t| unix_now() - t.fetched_at > 60);
        if stale || self.tasks_error.is_some() {
            self.refresh_tasks();
        }
        self.load_hub();
        self.load_youtube();
        self.load_schedule("status");
    }

    // ------------------------------------------------------------------ UI

    fn header_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            match self.view {
                None => {
                    ui.add(egui::Image::new((self.logo.id(), vec2(18.0, 18.0))));
                    ui.add_space(2.0);
                    ui.label(RichText::new("Prism").font(semibold(15.0)).color(TEXT));
                }
                Some(src) => {
                    let back = ui
                        .add(egui::Label::new(RichText::new("‹ Início").size(13.0).color(ACCENT)).sense(Sense::click()))
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if back.clicked() {
                        self.settings = None;
                        self.set_view(None);
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(source_name(src)).font(semibold(15.0)).color(TEXT));
                }
            }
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
                // Home: both fetched systems at once (H2).
                let (gh, cu, hub) = match self.view {
                    None => (true, self.has_token, true),
                    Some(Source::GitHub) => (true, false, false),
                    Some(Source::ClickUp) => (false, true, false),
                    Some(Source::Reminders) => (false, false, false),
                    Some(Source::Hub) | Some(Source::YouTube) => (false, false, true),
                };
                if !gh && !cu && !hub {
                    // Nothing to fetch.
                } else if (gh && self.loading) || (cu && self.tasks_loading) {
                    let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                    spinner(ui, rect.shrink(7.0), MUTED);
                } else if icon_button(ui, Icon::Refresh, "Atualizar").clicked() {
                    if gh {
                        self.refresh();
                    }
                    if cu {
                        self.refresh_tasks();
                    }
                    if hub {
                        self.load_hub();
                        self.load_youtube();
                        self.load_schedule("status");
                    }
                }
            });
        });

        let source = self.view;
        let (loading, fetched, failed) = match source {
            Some(Source::ClickUp) => (self.tasks_loading, self.tasks.as_ref().map(|t| t.fetched_at), self.tasks_error.is_some()),
            _ => (self.loading, self.snapshot.as_ref().map(|s| s.fetched_at), self.error.is_some()),
        };
        let status = match (loading, fetched) {
            // Each Home card shows its own update time.
            _ if source.is_none() || source == Some(Source::Hub) || source == Some(Source::YouTube) => String::new(),
            _ if source == Some(Source::Reminders) => match (self.rem_on, self.reminders.next_deadline()) {
                (false, _) => "Lembretes desligados".to_owned(),
                (true, Some(at)) => format!("Ligado · próximo às {}", hhmm(at)),
                (true, None) => "Ligado".to_owned(),
            },
            (true, _) => "Atualizando…".to_owned(),
            (false, Some(at)) => updated_label(unix_now(), at),
            (false, None) if failed => "Falha ao atualizar".to_owned(),
            _ => String::new(),
        };
        // AI reviews in progress, highlighted like Fluent's "em andamento".
        let running = self.reviews.values().filter(|r| r.running()).count();
        if !status.is_empty() || running > 0 {
            ui.add_space(-4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if !status.is_empty() {
                    ui.label(RichText::new(&status).size(12.0).color(MUTED));
                }
                if running > 0 {
                    if !status.is_empty() {
                        ui.label(RichText::new("·").size(12.0).color(MUTED));
                    }
                    let txt = if running == 1 { "1 revisão em andamento".to_owned() } else { format!("{running} revisões em andamento") };
                    ui.label(RichText::new(txt).size(12.0).color(TEAL));
                }
            });
        }

        if self.settings.is_none() && source == Some(Source::GitHub) {
            ui.add_space(4.0);
            let counts = self.snapshot.as_ref().map(|s| {
                [
                    s.mine.len(),
                    s.review_requested.len(),
                    s.threads_on_mine.len() + s.threads_started.len(),
                    s.ready_mine.len() + s.ready_reviewed.len(),
                ]
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                for (i, (tab, label)) in
                    [(Tab::Mine, "Meus"), (Tab::Review, "Revisão"), (Tab::Threads, "Apontamentos"), (Tab::Ready, "Prontos")]
                        .into_iter()
                        .enumerate()
                {
                    let count = counts.map(|c| c[i]);
                    if tab_button(ui, label, count, self.tab == tab).clicked() {
                        self.tab = tab;
                        self.selecting = false;
                        self.picker = None;
                    }
                }
            });
        } else if self.settings.is_none() && source == Some(Source::ClickUp) && self.has_token && self.sprint.is_some() {
            self.clickup_tabs_ui(ui);
        } else if self.settings.is_none() && source == Some(Source::Hub) {
            ui.add_space(4.0);
            let pending = self.hub_days().first().map(hub::Day::pending);
            let issues = self.hub.as_ref().and_then(|h| h.as_ref().ok()?.health.as_ref()).map(hub::Health::total);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                for (tab, label, n) in [(HubTab::Daily, "Daily", pending), (HubTab::Personal, "Pessoal", None), (HubTab::Health, "Saúde", issues)] {
                    if tab_button(ui, label, n.filter(|n| *n > 0), self.hub_tab == tab).clicked() {
                        self.hub_tab = tab;
                    }
                }
            });
        } else {
            ui.add_space(8.0);
        }
    }

    /// ClickUp tabs (SPEC-team T1, T7): `Meus` plus one per person of the current sprint,
    /// scrolling sideways when they do not fit.
    fn clickup_tabs_ui(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let mine = self.tasks.as_ref().map(|t| t.items.len());
        let (people, err) = match &self.sprint {
            Some(Ok(sp)) => (sp.people(), None),
            Some(Err(e)) => (Vec::new(), Some(e.clone())),
            None => (Vec::new(), None),
        };
        let mut pick: Option<Option<String>> = None;
        ScrollArea::horizontal().id_salt("clickup_tabs").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                if tab_button(ui, "Meus", mine, self.cu_tab.is_none()).clicked() {
                    pick = Some(None);
                }
                for (name, n) in &people {
                    if tab_button(ui, name, Some(*n), self.cu_tab.as_deref() == Some(name.as_str())).clicked() {
                        pick = Some(Some(name.clone()));
                    }
                }
                if let Some(e) = &err {
                    ui.label(RichText::new("sprint indisponível").size(12.0).color(DANGER)).on_hover_text(e);
                }
            });
        });
        if let Some(p) = pick {
            self.cu_tab = p;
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

        // Sections of the current tab; "Apontamentos" and "Prontos" have two (with titled headers).
        let sections: Vec<Section> = match self.tab {
            // `Tasks` is never a GitHub tab.
            Tab::Mine | Tab::Tasks => vec![Section::plain(&snap.mine)],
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
            Tab::Ready => vec![
                Section {
                    items: &snap.ready_mine,
                    header: Some(("Meus PRs", "prontos para merge")),
                    badge: None,
                },
                Section {
                    items: &snap.ready_reviewed,
                    header: Some(("De outras pessoas", "aprovar e fazer merge")),
                    badge: None,
                },
            ],
        };
        let empty_hint = match self.tab {
            Tab::Mine | Tab::Tasks => "Você não tem PRs abertos.",
            Tab::Review => "Nenhuma revisão pendente.",
            Tab::Threads => "Nenhum apontamento em aberto.",
            Tab::Ready => "Nenhum PR pronto para subir.",
        };

        let mut clicked: Option<String> = None;
        // (PR, anchor) when a card's "Revisar" button is clicked.
        let mut review_clicked: Option<(PullRequest, Pos2)> = None;
        let mut card_clicked: Option<(String, Rect)> = None;
        let mut toggled: Option<(u8, String)> = None;
        let mut repo_toggled: Option<(u8, String)> = None;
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
                    let mut groups: Vec<Group<PullRequest>> = group_by_owner(sec.items, &snap.viewer, &self.config.group_order)
                        .into_iter()
                        .map(|(owner, prs)| {
                            let label =
                                if owner.eq_ignore_ascii_case(&snap.viewer) { "Meus repositórios".to_owned() } else { owner.clone() };
                            let n_pick = prs.iter().filter(|p| !self.reviews.get(&p.url).is_some_and(|r| r.running())).count();
                            let n_on = prs.iter().filter(|p| self.selected.contains(&p.url)).count();
                            let check = sel_mode.then_some(match n_on {
                                0 => Check::Off,
                                n if n == n_pick => Check::On,
                                _ => Check::Partial,
                            });
                            Group { key: owner, label, items: prs, check }
                        })
                        .collect();
                    let cx = GroupCtx {
                        id: (tab, si),
                        held: self.drag.as_ref().filter(|d| d.0 == si).map(|d| (d.1.as_str(), d.2)),
                        settling: self.settle.as_ref().filter(|s| s.0 == si && t_now < s.2).map(|s| s.1.as_str()),
                        sel_mode,
                        released,
                        pointer,
                    };
                    let is_open = |k: &str| self.expanded.contains(&(tab, si, k.to_owned()));
                    let repo_of = |pr: &PullRequest| pr.repo.split_once('/').map_or(pr.repo.clone(), |(_, r)| r.to_owned());
                    let repo_open = |owner: &str, repo: &str| !self.collapsed_repos.contains(&(tab, si, format!("{owner}/{repo}")));
                    let ev = group_list(ui, &mut groups, &cx, &is_open, Some((&repo_of, &repo_open)), &mut |ui, pr| {
                        let rec = self.reviews.get(&pr.url);
                        let pickable = !rec.is_some_and(|r| r.running());
                        // "Revisar" in the mine and review tabs, unless a review is queued/running.
                        let button = matches!(tab, Tab::Mine | Tab::Review) && !sel_mode && pickable;
                        let check = sel_mode.then(|| match (pickable, self.selected.contains(&pr.url)) {
                            (false, _) => Check::Disabled,
                            (true, true) => Check::On,
                            (true, false) => Check::Off,
                        });
                        let pills = matches!(tab, Tab::Mine | Tab::Ready);
                        let mut extra = if pills { status_pills(pr) } else { Vec::new() };
                        extra.extend(rec.map(review_pill));
                        let tasks = self.links.tasks_of(&pr.url);
                        let cards = task_pills(tasks, true);
                        let author = !pr.author.eq_ignore_ascii_case(&snap.viewer);
                        match pr_row(ui, pr, sec.badge, now, extra, cards, button, check, author) {
                            RowAction::OpenTask(url) => clicked = Some(url),
                            RowAction::Cards(r) => card_clicked = Some((pr.url.clone(), r)),
                            RowAction::Open if sel_mode => {
                                if pickable {
                                    check_one = Some(pr.url.clone());
                                }
                            }
                            RowAction::Open => clicked = Some(pr.url.clone()),
                            RowAction::Review(r) => review_clicked = Some((pr.clone(), r.left_bottom())),
                            RowAction::None => {}
                        }
                    });
                    if let Some(k) = ev.toggled {
                        toggled = Some((si, k));
                    }
                    if let Some((owner, repo)) = ev.sub_toggled {
                        repo_toggled = Some((si, format!("{owner}/{repo}")));
                    }
                    if let Some((k, dy)) = ev.drag_start {
                        drag_start = Some((si, k, dy));
                    }
                    if let Some((order, k)) = ev.dropped {
                        dropped = Some((si, order, k));
                    }
                    // Selecting: the header (un)checks the group's selectable PRs.
                    if let Some(g) = ev.header_clicked.and_then(|k| groups.iter().find(|g| g.key == k)) {
                        let pickable: Vec<String> = g
                            .items
                            .iter()
                            .filter(|p| !self.reviews.get(&p.url).is_some_and(|r| r.running()))
                            .map(|p| p.url.clone())
                            .collect();
                        // All checked -> uncheck the group; otherwise check all of it.
                        let on = !pickable.iter().all(|u| self.selected.contains(u));
                        check_group = Some((pickable, on));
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
        if let Some((si, repo)) = repo_toggled {
            let key = (self.tab, si, repo);
            if !self.collapsed_repos.remove(&key) {
                self.collapsed_repos.insert(key);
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
        if let Some(c) = card_clicked {
            // The same button again closes it.
            self.card_popup = if self.card_popup.as_ref().is_some_and(|(u, _)| *u == c.0) { None } else { Some(c) };
        }
        let from_popup = self.cards_popup_ui(ui);
        if let Some(url) = clicked.or(from_popup)
            && let Err(e) = platform::open_url(&url)
        {
            let t = ui.input(|i| i.time);
            self.notice = Some((e, t + 5.0));
        }
    }

    /// Where a task is listed on the ClickUp side (L18): `aba: Meus · Ana`, or `fora das abas`.
    fn clickup_tabs_label(&self, t: &Task) -> String {
        let mut tabs: Vec<String> = Vec::new();
        if self.tasks.as_ref().is_some_and(|ts| ts.items.iter().any(|x| x.id == t.id)) {
            tabs.push("Meus".to_owned());
        }
        if let Some(Ok(sp)) = &self.sprint
            && let Some(card) = sp.items.iter().find(|x| x.id == t.id)
        {
            if card.assignees.is_empty() {
                tabs.push(clickup::NO_ASSIGNEE.to_owned());
            }
            tabs.extend(card.assignees.iter().cloned());
        }
        if tabs.is_empty() { "fora das abas".to_owned() } else { format!("aba: {}", tabs.join(" · ")) }
    }

    /// Card popup over a PR card (L18): the ClickUp card of every task linked to the PR, as on
    /// the ClickUp side, plus the ClickUp tabs listing it; a click opens the task (or a PR pill
    /// its PR). Esc, a click outside or the same button closes it.
    fn cards_popup_ui(&mut self, ui: &mut Ui) -> Option<String> {
        let (url, at) = self.card_popup.clone()?;
        let tasks: Vec<Task> = self.links.tasks_of(&url).iter().map(|l| l.task.clone()).collect();
        if tasks.is_empty() || self.view != Some(Source::GitHub) {
            self.card_popup = None;
            return None;
        }
        let places: Vec<String> = tasks.iter().map(|t| self.clickup_tabs_label(t)).collect();
        let width = ui.max_rect().width();
        let now = unix_now();
        let mut open: Option<String> = None;
        let area = egui::Area::new(ui.scope_id().with("cards_popup"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(pos2(ui.max_rect().left(), at.top() - 4.0))
            .constrain(true)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(0, 6))
                    .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(110) })
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ScrollArea::vertical().id_salt("cards_popup_list").max_height(320.0).show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            for (t, place) in tasks.iter().zip(&places) {
                                if let TaskAction::Open(u) = task_row(ui, t, now, &self.links, Some(place), false) {
                                    open = Some(u);
                                }
                            }
                        });
                    });
            });
        let outside = ui.input(|i| {
            i.pointer.any_pressed() && !i.pointer.interact_pos().is_some_and(|p| area.response.rect.contains(p) || at.contains(p))
        });
        if open.is_some() || outside {
            self.card_popup = None;
        }
        open
    }

    /// ClickUp side: open tasks assigned to the user, grouped by stage (C3–C12).
    fn tasks_ui(&mut self, ui: &mut Ui) {
        if !self.has_token {
            let open = centered(ui, |ui| {
                ui.label(RichText::new("ClickUp não configurado").size(14.0).color(TEXT));
                ui.label(RichText::new("Configure o token do ClickUp nas Configurações.").size(12.0).color(MUTED));
                ui.add_space(8.0);
                ui.button("Abrir configurações").clicked()
            });
            if open {
                self.open_settings_at(Page::ClickUp);
            }
            return;
        }
        let Some(tasks) = &self.tasks else {
            let retry = match &self.tasks_error {
                Some(err) if err == clickup::MSG_PICK_TEAM => {
                    let open = centered(ui, |ui| {
                        ui.label(RichText::new(err).size(13.0).color(TEXT));
                        ui.add_space(8.0);
                        ui.button("Abrir configurações").clicked()
                    });
                    if open {
                        self.open_settings_at(Page::ClickUp);
                    }
                    false
                }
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
                self.tasks_error = None;
                self.refresh_tasks();
            }
            return;
        };

        let mut retry = false;
        if let Some(err) = &self.tasks_error {
            // Stale data + discreet banner.
            Frame::new().fill(SURFACE).inner_margin(Margin::symmetric(PAD_X as i8, 6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(err).size(12.0).color(DANGER)).truncate()).on_hover_text(err);
                retry = link_button(ui, "Tentar novamente").clicked();
            });
        }

        // People tab (T2): that person's sprint cards; back to "Meus" when the person left the sprint.
        let person_items = match (&self.cu_tab, &self.sprint) {
            (Some(p), Some(Ok(sp))) if sp.people().iter().any(|(n, _)| n == p) => Some(sp.of(p)),
            _ => None,
        };
        if person_items.is_none() {
            self.cu_tab = None;
        }
        let items: &[Task] = person_items.as_deref().unwrap_or(&tasks.items);

        const SI: u8 = 0;
        let mut clicked: Option<String> = None;
        let mut popup: Option<(String, Rect)> = None;
        let mut ev = GroupEvents::default();
        let released = ui.input(|i| i.pointer.any_released());
        let pointer = ui.ctx().pointer_interact_pos();
        let t_now = ui.input(|i| i.time);
        if items.is_empty() {
            centered(ui, |ui| {
                ui.label(RichText::new("Nada por aqui").size(14.0).color(TEXT));
                ui.label(RichText::new("Nenhuma tarefa pendente.").size(12.0).color(MUTED));
            });
        } else {
            let now = unix_now();
            ScrollArea::vertical().id_salt(Tab::Tasks).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let mut groups: Vec<Group<Task>> =
                    group_by_stage(items, &tasks.stages, &self.config.clickup.stage_order)
                        .into_iter()
                        .map(|(key, items)| {
                            let label = if key.is_empty() { "Sem etapa".to_owned() } else { key.clone() };
                            Group { key, label, items, check: None }
                        })
                        .collect();
                let cx = GroupCtx {
                    id: (Tab::Tasks, SI),
                    held: self.drag.as_ref().filter(|d| d.0 == TASKS_SI).map(|d| (d.1.as_str(), d.2)),
                    settling: self.settle.as_ref().filter(|s| s.0 == TASKS_SI && t_now < s.2).map(|s| s.1.as_str()),
                    sel_mode: false,
                    released,
                    pointer,
                };
                // Stage groups start open; the set holds the collapsed ones.
                let is_open = |k: &str| !self.expanded.contains(&(Tab::Tasks, SI, k.to_owned()));
                ev = group_list(ui, &mut groups, &cx, &is_open, None, &mut |ui, t| {
                    match task_row(ui, t, now, &self.links, None, true) {
                        TaskAction::Open(url) => clicked = Some(url),
                        TaskAction::Prs(r) => popup = Some((t.id.clone(), r)),
                        TaskAction::None => {}
                    }
                });
            });
        }
        if let Some((k, dy)) = ev.drag_start {
            self.drag = Some((TASKS_SI, k, dy));
        } else if released {
            self.drag = None;
        }
        if let Some(s) = &self.settle {
            if t_now >= s.2 {
                self.settle = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_secs_f64(s.2 - t_now));
            }
        }
        if let Some((visible, key)) = ev.dropped {
            self.settle = Some((TASKS_SI, key, t_now + ANIM as f64 + 0.05));
            let order = crate::config::merge_order(&self.config.clickup.stage_order, &visible);
            if order != self.config.clickup.stage_order {
                self.config.clickup.stage_order = order;
                if let Err(e) = self.config.save() {
                    self.notice = Some((e, t_now + 5.0));
                }
            }
        }
        if let Some(k) = ev.toggled {
            let key = (Tab::Tasks, SI, k);
            if !self.expanded.remove(&key) {
                self.expanded.insert(key);
            }
        }
        if retry {
            self.tasks_error = None;
            self.refresh_tasks();
        }
        if let Some(p) = popup {
            // The same button again closes it; opening asks GitHub for the full cards (L17).
            if self.pr_popup.as_ref().is_some_and(|(id, _)| *id == p.0) {
                self.pr_popup = None;
            } else {
                let urls: Vec<String> = self.links.prs_of(&p.0).iter().map(|l| l.url.clone()).collect();
                self.send(Command::PrDetails(urls));
                self.pr_popup = Some(p);
            }
        }
        let from_popup = self.prs_popup_ui(ui);
        self.picker_ui(ui);
        if let Some(url) = clicked.or(from_popup)
            && let Err(e) = platform::open_url(&url)
        {
            self.notice = Some((e, t_now + 5.0));
        }
    }

    /// PR popup over a task card (L15): the card of every PR linked to the task, as on the
    /// GitHub side; a click opens the PR (or a task pill its task). Esc or a click outside closes.
    fn prs_popup_ui(&mut self, ui: &mut Ui) -> Option<String> {
        let (task_id, at) = self.pr_popup.clone()?;
        // Fetched full data when it has arrived (L17), else what the lists know.
        let prs: Vec<PullRequest> =
            self.links.prs_of(&task_id).iter().map(|l| self.pr_details.get(&l.url).cloned().unwrap_or_else(|| l.pr.clone())).collect();
        if prs.is_empty() || self.view != Some(Source::ClickUp) {
            self.pr_popup = None;
            return None;
        }
        let viewer = self.snapshot.as_ref().map_or("", |s| s.viewer.as_str()).to_owned();
        let tabs: Vec<String> = prs.iter().map(|p| self.snapshot.as_ref().map_or_else(String::new, |s| gh_tabs_label(s, &p.url))).collect();
        let width = ui.max_rect().width();
        let now = unix_now();
        let mut open: Option<String> = None;
        let mut review: Option<(String, Pos2)> = None;
        let area = egui::Area::new(ui.scope_id().with("prs_popup"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(pos2(ui.max_rect().left(), at.top() - 4.0))
            .constrain(true)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(0, 6))
                    .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(110) })
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ScrollArea::vertical().id_salt("prs_popup_list").max_height(320.0).show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            for (pr, tabs) in prs.iter().zip(&tabs) {
                                // Everything the GitHub card shows (L17): threads, review status,
                                // AI review, task pills and "Revisar"; plus the tab (L16) and merged.
                                let rec = self.reviews.get(&pr.url);
                                let mut pills = vec![(tabs.clone(), TEAL)];
                                if pr.merged {
                                    pills.push(("mergeado".to_owned(), ACCENT));
                                }
                                pills.extend(status_pills(pr));
                                pills.extend(rec.map(review_pill));
                                let cards = task_pills(self.links.tasks_of(&pr.url), false);
                                let author = !pr.author.eq_ignore_ascii_case(&viewer);
                                let button = !pr.merged && !rec.is_some_and(|r| r.running());
                                match pr_row(ui, pr, Some(ATTENTION), now, pills, cards, button, None, author) {
                                    RowAction::Open => open = Some(pr.url.clone()),
                                    RowAction::OpenTask(url) => open = Some(url),
                                    RowAction::Review(r) => review = Some((pr.url.clone(), r.left_bottom())),
                                    RowAction::Cards(_) | RowAction::None => {}
                                }
                            }
                        });
                    });
            });
        let outside = ui.input(|i| {
            // Geometric test, like the AI picker: items drawn on top hide `contains_pointer`.
            i.pointer.any_pressed() && !i.pointer.interact_pos().is_some_and(|p| area.response.rect.contains(p) || at.contains(p))
        });
        if let Some((url, at)) = review {
            // Same flow as the GitHub side: one AI starts at once, several open the picker.
            self.pr_popup = None;
            match self.config.review.agents.as_slice() {
                [] => self.notice = Some(("Configure uma IA em Configurações › Revisão com IA.".into(), self.time + 5.0)),
                [one] => {
                    let name = one.name.clone();
                    self.enqueue_reviews(vec![url], &name);
                }
                _ => self.picker = Some((url, at)),
            }
        } else if open.is_some() || outside {
            self.pr_popup = None;
        }
        open
    }

    fn hub_days(&self) -> &[hub::Day] {
        match &self.hub {
            Some(Ok(h)) => &h.days,
            _ => &[],
        }
    }

    /// Hub system (docs/SPEC-hub.md D2–D5).
    fn hub_ui(&mut self, ui: &mut Ui) {
        let mut open: Option<HubOpen> = None;
        let mut day = self.hub_day;
        let (mut retry, mut setup) = (false, false);
        match &self.hub {
            None => {
                centered(ui, |ui| ui.label(RichText::new("Carregando…").size(12.0).color(MUTED)));
            }
            Some(Err(e)) => centered(ui, |ui| {
                ui.set_max_width(ui.available_width() - 2.0 * PAD_X);
                ui.label(RichText::new(e).size(13.0).color(DANGER));
                ui.add_space(8.0);
                retry = ui.button("Tentar novamente").clicked();
                setup = ui.button("Configurar").clicked();
            }),
            Some(Ok(h)) => {
                ScrollArea::vertical().id_salt(("hub", self.hub_tab as u8, day)).auto_shrink([false, false]).show(ui, |ui| {
                    Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for w in &h.warnings {
                            ui.label(RichText::new(w).size(12.0).color(DANGER));
                        }
                        open = match self.hub_tab {
                            HubTab::Daily => hub_daily_ui(ui, &h.days, &mut day),
                            HubTab::Personal => hub_personal_ui(ui, h.personal.as_ref()),
                            HubTab::Health => hub_health_ui(ui, h.health.as_ref(), h.run.as_ref()),
                        };
                    });
                });
            }
        }
        self.hub_day = day;
        let opened = match open {
            Some(HubOpen::Url(u)) => platform::open_url(&u),
            Some(HubOpen::Note(n)) => platform::open_note(&self.config.hub.name(), &n),
            None => Ok(()),
        };
        if let Err(e) = opened {
            self.notice = Some((e, self.time + 5.0));
        }
        if retry {
            self.load_hub();
        }
        if setup {
            self.open_settings_at(Page::Hub);
        }
    }

    /// The bot says it is running (Y9).
    fn yt_live_active(&self) -> bool {
        matches!(&self.youtube, Some(Ok(y)) if y.live.as_ref().is_some_and(|l| l.ativo))
    }

    /// YouTube system (docs/SPEC-youtube.md Y2–Y7, Y9).
    fn youtube_ui(&mut self, ui: &mut Ui) {
        if self.yt_live_active() {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(20));
        }
        let mut act: Option<YtAction> = None;
        let (mut retry, mut setup) = (false, false);
        let now = self.time;
        let copied = self.yt_copied.as_ref().filter(|(_, until)| now < *until).map(|(k, _)| k.clone());
        let schedule = self.yt_schedule.clone();
        let busy = self.yt_schedule_busy;
        match &self.youtube {
            None => {
                centered(ui, |ui| ui.label(RichText::new("Carregando…").size(12.0).color(MUTED)));
            }
            Some(Err(e)) => centered(ui, |ui| {
                ui.set_max_width(ui.available_width() - 2.0 * PAD_X);
                ui.label(RichText::new(e).size(13.0).color(DANGER));
                ui.add_space(8.0);
                retry = ui.button("Tentar novamente").clicked();
                setup = ui.button("Configurar").clicked();
            }),
            Some(Ok(y)) => {
                ScrollArea::vertical().id_salt("youtube").auto_shrink([false, false]).show(ui, |ui| {
                    Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 6.0;
                        if let Some(a) = yt_schedule_ui(ui, schedule.as_ref(), busy) {
                            act = Some(a);
                        }
                        yt_live_ui(ui, y.live.as_ref(), unix_now());
                        if let Some(r) = &y.last_run {
                            yt_last_run_ui(ui, r, &mut act);
                        }
                        for w in &y.warnings {
                            ui.label(RichText::new(w).size(12.0).color(DANGER));
                        }
                        ui.add_space(4.0);
                        if y.ready.is_empty() {
                            ui.label(RichText::new("Nenhum vídeo pronto para subir.").size(12.5).color(MUTED));
                        }
                        for p in &y.ready {
                            if let Some(a) = yt_package_card(ui, p, copied.as_deref()) {
                                act = Some(a);
                            }
                        }
                        if !y.uploaded.is_empty() {
                            ui.add_space(4.0);
                            egui::CollapsingHeader::new(RichText::new(format!("Subidos ({})", y.uploaded.len())).size(12.5).color(MUTED))
                                .id_salt("yt-subidos")
                                .default_open(false)
                                .show(ui, |ui| {
                                    for p in &y.uploaded {
                                        let when = p.subido_em.as_deref().map(yt_time).unwrap_or_default();
                                        let meta = format!("{} · {} · subido {when}", p.canal, p.data_calendario);
                                        if mini_row(ui, &meta, &p.titulo, MUTED) {
                                            act = Some(YtAction::Reveal(p.thumbnail_path()));
                                        }
                                    }
                                });
                        }
                    });
                });
            }
        }
        if retry {
            self.load_youtube();
        }
        if setup {
            self.open_settings_at(Page::YouTube);
        }
        let Some(a) = act else { return };
        let result = match a {
            YtAction::Copy(key, text) => {
                ui.ctx().copy_text(text);
                self.yt_copied = Some((key, now + 1.5));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(1600));
                Ok(())
            }
            YtAction::Reveal(path) => youtube::reveal(&path),
            YtAction::Open(path) => youtube::open(&path),
            YtAction::Uploaded(dir, id) => {
                let at = youtube::iso_utc(unix_now());
                let calendar = self.youtube.as_ref().and_then(|y| y.as_ref().ok()?.paths.as_ref()).map(|p| p.calendar.clone());
                let r = youtube::mark_uploaded(&dir, &at).and_then(|()| match calendar {
                    Some(c) => youtube::mark_calendar(&c, &id).map_err(|e| format!("Pacote marcado, mas o calendário não: {e}")),
                    None => Ok(()),
                });
                self.load_youtube();
                r
            }
            YtAction::Schedule(on) => {
                self.load_schedule(if on { "ligar" } else { "desligar" });
                Ok(())
            }
        };
        if let Err(e) = result {
            self.notice = Some((e, self.time + 6.0));
        }
    }

    /// Home (docs/SPEC-home.md): one dashboard card per system (H4–H10).
    fn home_ui(&mut self, ui: &mut Ui) {
        let now = unix_now();
        let mut go: Option<(Source, Option<Tab>)> = None;
        let mut settings: Option<Page> = None;
        let mut open: Option<String> = None;
        let mut rem_act: Option<RemAction> = None;
        let (mut retry_gh, mut retry_cu, mut create) = (false, false, false);
        let pending: Vec<Reminder> = self.reminders.sorted().into_iter().filter(|r| r.pending > 0).cloned().collect();
        // Entrance animation: each card starts from zero, a little after the one above it.
        let t = ui.input(|i| i.time);
        let t0 = self.anim.map(|a| a.unwrap_or(t));
        self.anim = t0.map(Some);
        let mut busy = false;
        let mut ease = |card: usize, delay: f64, secs: f64| -> f32 {
            let x = (((t - t0[card] - delay) / secs) as f32).clamp(0.0, 1.0);
            busy |= x < 1.0;
            egui::emath::easing::cubic_out(x)
        };
        // Order on screen sets the stagger (Lembretes first only when pending).
        let (d_rem, d_hub, d_gh, d_cu) = if pending.is_empty() { (0.36, 0.0, 0.12, 0.24) } else { (0.0, 0.12, 0.24, 0.36) };
        let next = if self.rem_on {
            self.reminders.next_deadline().map_or("ligado".to_owned(), |t| format!("próximo às {}", hhmm(t)))
        } else {
            "desligado".to_owned()
        };

        ScrollArea::vertical().id_salt("home").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(6.0);
            // Lembretes on top only when something is pending (H7).
            if !pending.is_empty() {
                let fade = ease(0, d_rem, 0.35);
                let rows: Vec<f32> = (0..pending.len()).map(|i| ease(0, d_rem + 0.15 + 0.06 * i as f64, 0.3)).collect();
                let (hit, ()) = dash_card(ui, "Lembretes", &next, fade, |ui| {
                    for (r, f) in pending.iter().zip(rows) {
                        if let Some(a) = faded(ui, f, |ui| pending_row(ui, r)) {
                            rem_act = Some(a);
                        }
                    }
                });
                if hit {
                    go = Some((Source::Reminders, None));
                }
            }

            // Hub (SPEC-hub D1, D5).
            let day = self.hub_days().first();
            let meta = day.map_or(String::new(), |d| format!("daily de {}", hub::br_date(&d.date).get(..5).unwrap_or_default()));
            let fade = ease(3, d_hub, 0.35);
            let (hit, ()) = dash_card(ui, "Hub", &meta, fade, |ui| {
                let days = match &self.hub {
                    None => return loading_line(ui),
                    Some(Err(e)) => {
                        if setup_line(ui, "Hub não encontrado", "Configurar") {
                            settings = Some(Page::Hub);
                        }
                        ui.add(egui::Label::new(RichText::new(e).size(11.5).color(MUTED)).truncate()).on_hover_text(e);
                        return;
                    }
                    Some(Ok(h)) => &h.days,
                };
                let today = hub::local_day(now, &platform::local_datetime(now));
                if today.is_some_and(|t| hub::missing_today(days, &t)) {
                    ui.label(RichText::new("A daily de hoje ainda não foi gerada").size(12.0).color(ATTENTION));
                }
                let Some(d) = day else {
                    ui.label(RichText::new("Nenhuma daily ainda.").size(12.0).color(MUTED));
                    return;
                };
                let s = d.sentence();
                let job = elided_job(s.clone(), FontId::proportional(12.5), TEXT, ui.available_width(), 3);
                ui.label(job).on_hover_text(s);
                let (txt, col) = match d.pending() {
                    0 => ("sem pendências".to_owned(), MUTED),
                    1 => ("1 pendência".to_owned(), ATTENTION),
                    n => (format!("{n} pendências"), ATTENTION),
                };
                ui.label(RichText::new(txt).size(12.0).color(col));
            });
            if hit {
                go = Some((Source::Hub, None));
            }

            // YouTube (SPEC-youtube Y1, Y7).
            let meta = match &self.yt_schedule {
                Some(Ok(s)) if s.ligado => "02:00 ligado".to_owned(),
                Some(Ok(_)) => "02:00 desligado".to_owned(),
                _ => String::new(),
            };
            let fade = ease(4, d_hub + 0.06, 0.35);
            let (hit, ()) = dash_card(ui, "YouTube", &meta, fade, |ui| {
                let y = match &self.youtube {
                    None => return loading_line(ui),
                    Some(Err(e)) => {
                        if setup_line(ui, "Bot de vídeos não encontrado", "Configurar") {
                            settings = Some(Page::YouTube);
                        }
                        ui.add(egui::Label::new(RichText::new(e).size(11.5).color(MUTED)).truncate()).on_hover_text(e);
                        return;
                    }
                    Some(Ok(y)) => y,
                };
                let (txt, col) = match y.ready.len() {
                    0 => ("Nenhum vídeo pronto para subir".to_owned(), MUTED),
                    1 => ("1 vídeo pronto para subir".to_owned(), ACCENT),
                    n => (format!("{n} vídeos prontos para subir"), ACCENT),
                };
                ui.label(RichText::new(txt).size(12.5).color(col));
                if let Some(l) = y.live.as_ref().filter(|l| l.ativo) {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(20));
                    let (line, col) = yt_live_line(l, now);
                    ui.add(egui::Label::new(RichText::new(line).size(12.0).color(col)).truncate());
                }
                if let Some(r) = y.last_run.as_ref().filter(|r| r.failed()) {
                    let t = if r.resultado == "parcial" { "A última execução ficou parcial" } else { "A última execução falhou" };
                    ui.label(RichText::new(t).size(12.0).color(DANGER));
                }
                for p in y.ready.iter().take(3) {
                    if mini_row(ui, &format!("{} · {}", p.canal, p.data_calendario), &p.titulo, TEXT) {
                        go = Some((Source::YouTube, None));
                    }
                }
            });
            if hit {
                go = Some((Source::YouTube, None));
            }

            // GitHub (H5, H8, H9).
            let meta = self.snapshot.as_ref().map_or(String::new(), |s| updated_label(now, s.fetched_at));
            let fade = ease(1, d_gh, 0.35);
            let count = ease(1, d_gh + 0.1, 0.7);
            let rows: Vec<f32> = (0..4).map(|i| ease(1, d_gh + 0.3 + 0.07 * i as f64, 0.3)).collect();
            let (hit, ()) = dash_card(ui, "GitHub", &meta, fade, |ui| {
                if self.config.repos.is_empty() {
                    if setup_line(ui, "Nenhum repositório selecionado", "Configurar") {
                        settings = Some(Page::Repos);
                    }
                    return;
                }
                let Some(snap) = &self.snapshot else {
                    match &self.error {
                        Some(e) => retry_gh = error_line(ui, e),
                        None => loading_line(ui),
                    }
                    return;
                };
                let c = home::gh_counts(snap);
                let tiles = [
                    (c.review, "revisar", ACCENT, Tab::Review),
                    (c.changes, "mudanças", ATTENTION, Tab::Mine),
                    (c.conflicts, "conflitos", DANGER, Tab::Mine),
                    (c.threads, "threads", ATTENTION, Tab::Threads),
                ];
                if let Some(tab) = tile_row(ui, &tiles, count) {
                    go = Some((Source::GitHub, Some(tab)));
                }
                let urgent = home::urgent_prs(snap, 3);
                if urgent.is_empty() {
                    ui.label(RichText::new("Nada esperando por você.").size(12.0).color(MUTED));
                }
                for (pr, f) in urgent.into_iter().zip(rows) {
                    let review = snap.review_requested.iter().any(|p| p.url == pr.url);
                    let kind = if review { "revisar" } else if pr.conflict { "conflito" } else { "mudanças" };
                    let at = if review { pr.created_at } else { pr.updated_at };
                    let by = if pr.author.eq_ignore_ascii_case(&snap.viewer) { String::new() } else { format!(" · @{}", pr.author) };
                    let meta = format!("{kind} · {} #{}{by} · {}", pr.repo, pr.number, relative_time(now, at));
                    if faded(ui, f, |ui| mini_row(ui, &meta, &pr.title, TEXT)) {
                        open = Some(pr.url.clone());
                    }
                }
                if let Some(e) = &self.error {
                    retry_gh = error_line(ui, e);
                }
            });
            if hit {
                go = Some((Source::GitHub, None));
            }

            // ClickUp (H6, H8, H9).
            let meta = self.tasks.as_ref().filter(|_| self.has_token).map_or(String::new(), |t| updated_label(now, t.fetched_at));
            let fade = ease(2, d_cu, 0.35);
            let count = ease(2, d_cu + 0.1, 0.7);
            let grow = ease(2, d_cu + 0.2, 0.8);
            let rows: Vec<f32> = (0..4).map(|i| ease(2, d_cu + 0.35 + 0.07 * i as f64, 0.3)).collect();
            let (hit, ()) = dash_card(ui, "ClickUp", &meta, fade, |ui| {
                if !self.has_token {
                    if setup_line(ui, "ClickUp não configurado", "Configurar") {
                        settings = Some(Page::ClickUp);
                    }
                    return;
                }
                let Some(tasks) = &self.tasks else {
                    match &self.tasks_error {
                        Some(e) if e == clickup::MSG_PICK_TEAM => {
                            if setup_line(ui, e, "Configurar") {
                                settings = Some(Page::ClickUp);
                            }
                        }
                        Some(e) => retry_cu = error_line(ui, e),
                        None => loading_line(ui),
                    }
                    return;
                };
                let end = home::day_end(now, &hhmm(now));
                let c = home::due_counts(&tasks.items, now, end);
                let tiles = [
                    (c.overdue, "atrasadas", DANGER, ()),
                    (c.today, "vence hoje", ATTENTION, ()),
                    (c.week, "na semana", ACCENT, ()),
                    (self.links.alert_count(), "mover", ATTENTION, ()),
                ];
                if tile_row(ui, &tiles, count).is_some() {
                    go = Some((Source::ClickUp, None));
                }
                stage_bar(ui, &home::stage_bar(&tasks.items, &tasks.stages), grow);
                let urgent = home::urgent_tasks(&tasks.items, 3);
                if urgent.is_empty() {
                    let txt = if tasks.items.is_empty() { "Nenhuma tarefa pendente." } else { "Nenhuma tarefa com prazo." };
                    ui.label(RichText::new(txt).size(12.0).color(MUTED));
                }
                for (t, f) in urgent.into_iter().zip(rows) {
                    let due = t.due_at.unwrap_or(now);
                    let day = platform::local_datetime(due).split(' ').next().unwrap_or_default().to_owned();
                    let (label, col) = if due < now { ("atrasada", DANGER) } else { ("prazo", TEXT) };
                    if faded(ui, f, |ui| mini_row(ui, &format!("{} · {label} {day}", t.key), &t.name, col)) {
                        open = Some(t.url.clone());
                    }
                }
                if let Some(e) = &self.tasks_error {
                    retry_cu = error_line(ui, e);
                }
            });
            if hit {
                go = Some((Source::ClickUp, None));
            }

            // Lembretes with nothing pending: one line at the end (H7, H8).
            if pending.is_empty() {
                let fade = ease(0, d_rem, 0.35);
                let (hit, ()) = dash_card(ui, "Lembretes", "", fade, |ui| {
                    if self.reminders.items.is_empty() {
                        create = setup_line(ui, "Nenhum lembrete", "Criar");
                    } else {
                        ui.label(RichText::new(format!("Tudo em dia · {next}")).size(12.5).color(MUTED));
                    }
                });
                if hit {
                    go = Some((Source::Reminders, None));
                }
            }
            ui.add_space(4.0);
        });

        if busy {
            ui.ctx().request_repaint();
        }
        if let Some(a) = rem_act {
            self.apply_rem(a);
        }
        if let Some(url) = open
            && let Err(e) = platform::open_url(&url)
        {
            self.notice = Some((e, self.time + 5.0));
        }
        if retry_gh {
            self.error = None;
            self.refresh();
        }
        if retry_cu {
            self.tasks_error = None;
            self.refresh_tasks();
        }
        if let Some(page) = settings {
            self.open_settings_at(page);
        }
        if create {
            go = Some((Source::Reminders, None));
            self.rem_form = Some(RemForm { editing: None, action: String::new(), minutes: 60, custom: false, focus: true });
        }
        if let Some((src, tab)) = go {
            if let Some(t) = tab {
                self.tab = t;
            }
            self.set_view(Some(src));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(15));
    }

    /// Lembretes side (R2, R9, R14–R17): switch and actions bar, inline form, cards.
    fn reminders_ui(&mut self, ui: &mut Ui) {
        let now = unix_now();
        let pending = self.reminders.pending_count();
        Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 6)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut on = self.rem_on;
                if toggle(ui, &mut on).on_hover_text("Desligado, nenhum lembrete dispara").changed() {
                    self.rem_on = on;
                    if on {
                        self.reminders.arm_all(now);
                    } else {
                        self.reminders.disarm_all();
                    }
                }
                ui.label(RichText::new("Lembrar").size(13.0).color(if on { TEXT } else { MUTED }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.rem_form.is_none() && link_button(ui, "+ Novo lembrete").clicked() {
                        self.rem_form = Some(RemForm { editing: None, action: String::new(), minutes: 60, custom: false, focus: true });
                    }
                    if pending > 0 {
                        ui.label(RichText::new("·").color(MUTED));
                        if link_button(ui, "Descartar tudo").clicked() {
                            self.rem_confirm = true;
                        }
                    }
                });
            });
            if self.rem_confirm && pending > 0 {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let txt = if pending == 1 { "Descartar 1 pendente?".to_owned() } else { format!("Descartar {pending} pendentes?") };
                    ui.label(RichText::new(txt).size(12.5).color(ATTENTION));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if link_button(ui, "Cancelar").clicked() {
                            self.rem_confirm = false;
                        }
                        ui.label(RichText::new("·").color(MUTED));
                        if link_button(ui, "Descartar").clicked() {
                            self.rem_confirm = false;
                            for id in self.reminders.discard_all() {
                                toast::remove(id);
                            }
                            self.save_reminders();
                        }
                    });
                });
            } else {
                self.rem_confirm = false;
            }
        });
        hline_full(ui, BORDER_MUTED);

        if let Some(mut f) = self.rem_form.take() {
            let mut keep = true;
            Frame::new().fill(SURFACE).inner_margin(Margin::symmetric(PAD_X as i8, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                let title = if f.editing.is_some() { "Editar lembrete" } else { "Novo lembrete" };
                ui.label(RichText::new(title).font(semibold(13.0)).color(TEXT));
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut f.action)
                        .hint_text("Ex.: Beber água")
                        .char_limit(reminders::MAX_ACTION_CHARS)
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut f.focus) {
                    edit.request_focus();
                }
                ui.label(RichText::new("Lembrar a cada").size(12.0).color(MUTED));
                ui.horizontal_wrapped(|ui| {
                    for m in reminders::PRESETS_MIN {
                        if ui.selectable_label(!f.custom && f.minutes == m, reminders::interval_label(m)).clicked() {
                            f.minutes = m;
                            f.custom = false;
                        }
                    }
                    if ui.selectable_label(f.custom, "Personalizado").clicked() {
                        f.custom = true;
                    }
                });
                if f.custom {
                    ui.add(egui::DragValue::new(&mut f.minutes).range(1..=reminders::MAX_INTERVAL_MIN).speed(0.5).suffix(" min"));
                }
                let action = reminders::clean_action(&f.action);
                ui.add_space(2.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let save = egui::Button::new(RichText::new("Salvar").color(Color32::WHITE)).fill(BTN_PRIMARY).min_size(vec2(76.0, 26.0));
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui.add_enabled(!action.is_empty(), save).clicked() || enter) && !action.is_empty() {
                        let minutes = f.minutes.clamp(1, reminders::MAX_INTERVAL_MIN);
                        match f.editing {
                            Some(id) => self.reminders.edit(id, &action, minutes, self.rem_on, now),
                            None => {
                                self.reminders.add(&action, minutes, self.rem_on, now);
                            }
                        }
                        self.save_reminders();
                        keep = false;
                    }
                    if ui.add(egui::Button::new("Cancelar").min_size(vec2(76.0, 26.0))).clicked() {
                        keep = false;
                    }
                });
            });
            hline_full(ui, BORDER_MUTED);
            if keep {
                self.rem_form = Some(f);
            }
        }

        if self.reminders.items.is_empty() {
            if self.rem_form.is_none() {
                centered(ui, |ui| {
                    ui.label(RichText::new("Nenhum lembrete").size(14.0).color(TEXT));
                    ui.label(RichText::new("Crie o primeiro com + Novo lembrete.").size(12.0).color(MUTED));
                });
            }
            return;
        }
        let mut act: Option<RemAction> = None;
        let rem_on = self.rem_on;
        ScrollArea::vertical().id_salt("reminders").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.0);
            for r in self.reminders.sorted() {
                if let Some(a) = reminder_card(ui, r, now, rem_on) {
                    act = Some(a);
                }
            }
        });
        if let Some(a) = act {
            self.apply_rem(a);
        }
        // Keep "próximo às" and the cards fresh while visible.
        ui.ctx().request_repaint_after(Duration::from_secs(15));
    }

    /// Dropdown with the configured AIs, under the clicked "Revisar" button.
    fn picker_ui(&mut self, ui: &mut Ui) {
        let Some((url, at)) = self.picker.clone() else { return };
        // Opened from the GitHub tabs with "Revisar", or from a PR popup on the ClickUp side (L17).
        let from_github = matches!(self.tab, Tab::Mine | Tab::Review) && self.view == Some(Source::GitHub);
        if !from_github && self.view != Some(Source::ClickUp) {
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
                    for (page, text) in [(Page::Repos, "Repositórios"), (Page::Ai, "Revisão com IA"), (Page::ClickUp, "ClickUp"), (Page::Hub, "Hub"), (Page::YouTube, "YouTube")] {
                        let on = s.page == page;
                        let color = if on { TEXT } else { MUTED };
                        let r = ui.add(egui::Label::new(RichText::new(text).font(semibold(13.0)).color(color)).sense(Sense::click()));
                        if on {
                            ui.painter().hline(r.rect.x_range(), r.rect.bottom() + 3.0, Stroke::new(2.0, TAB_ACTIVE));
                        }
                        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            s.page = page;
                        }
                        ui.add_space(8.0);
                    }
                });
            });
            ui.add_space(4.0);
            hline_full(ui, BORDER_MUTED);
            match s.page {
                Page::Ai => return ai_settings_ui(ui, &mut s.draft.review),
                Page::ClickUp => {
                    let stages = self.tasks.as_ref().map_or(&[][..], |t| &t.stages[..]);
                    return clickup_settings_ui(ui, s, self.has_token, self.teams.as_ref(), stages);
                }
                Page::Hub => {
                    hub_settings_ui(ui, &mut s.draft.hub);
                    return;
                }
                Page::YouTube => {
                    youtube_settings_ui(ui, &mut s.draft.youtube);
                    return;
                }
                Page::Repos => {}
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
        self.run_reminders(ctx);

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
            // From a toast the cursor is on the toast, not on our taskbar button.
            let at = if std::mem::take(&mut self.toast_open) { None } else { platform::cursor_pos() };
            self.reposition(ctx, at);
            self.anim = [None; 5];
            self.refresh_if_stale();
        }
        // Lost focus (clicked outside): hide, keeping the taskbar button.
        if self.prev_focused == Some(true) && focused == Some(false) && minimized != Some(true) {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        // Just hidden: give memory back to the OS.
        if self.prev_minimized == Some(false) && minimized == Some(true) {
            platform::trim_memory();
            // Coming to the foreground cleared the taskbar mark: set it again if still pending.
            self.badge = None;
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
            if self.pr_popup.is_some() || self.card_popup.is_some() {
                self.pr_popup = None;
                self.card_popup = None;
            } else if self.selecting {
                self.selecting = false;
            } else if self.view.is_some() && self.settings.is_none() {
                self.set_view(None);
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
                    let c = &mut s.draft.clickup;
                    c.stage_field = c.stage_field.trim().to_owned();
                    c.done_stage = c.done_stage.trim().to_owned();
                    // Saved as the list from now on (the legacy field is never written).
                    c.merge_stages = c.merged_stages();
                    c.merge_stage.clear();
                    s.draft.hub.vault = s.draft.hub.vault.trim().to_owned();
                    let token = s.token.trim().to_owned();
                    let stored = if s.remove_token {
                        platform::delete_secret(clickup::CRED_TARGET);
                        Ok(false)
                    } else if !token.is_empty() {
                        platform::write_secret(clickup::CRED_TARGET, &token).map(|()| true)
                    } else {
                        Ok(self.has_token)
                    };
                    match stored.and_then(|has| s.draft.save().map(|()| has)) {
                        Ok(has_token) => {
                            if has_token != self.has_token || !token.is_empty() || s.draft.clickup != self.config.clickup {
                                self.tasks = None;
                                self.sprint = None;
                                self.tasks_error = None;
                            }
                            self.has_token = has_token;
                            if s.draft.hub != self.config.hub {
                                self.hub = None;
                                self.hub_day = 0;
                            }
                            self.config = s.draft.clone();
                            self.load_hub();
                            self.others.clear();
                            self.relink();
                            self.error = None;
                            self.loading = true;
                            self.tasks_loading = has_token;
                            self.send(Command::SetConfig(Box::new(s.draft)));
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
                .show(ui, |ui| match self.view {
                    None => self.home_ui(ui),
                    Some(Source::GitHub) => self.list_ui(ui),
                    Some(Source::ClickUp) => self.tasks_ui(ui),
                    Some(Source::Reminders) => self.reminders_ui(ui),
                    Some(Source::Hub) => self.hub_ui(ui),
                    Some(Source::YouTube) => self.youtube_ui(ui),
                });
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

fn source_name(s: Source) -> &'static str {
    match s {
        Source::GitHub => "GitHub",
        Source::ClickUp => "ClickUp",
        Source::Reminders => "Lembretes",
        Source::Hub => "Hub",
        Source::YouTube => "YouTube",
    }
}

/// What a click in the Hub opens.
enum HubOpen {
    Url(String),
    Note(String),
}

/// One Markdown line of the daily: text, bold and links flowing together.
fn hub_line(ui: &mut Ui, l: &hub::Line) -> Option<HubOpen> {
    let mut open = None;
    let (mark, color) = match l.kind {
        hub::Kind::Heading => {
            ui.add_space(6.0);
            let t: String = l.spans.iter().map(hub::Span::label).collect();
            ui.label(RichText::new(t).font(semibold(13.0)).color(TEXT));
            return None;
        }
        hub::Kind::Bullet => ("•", TEXT),
        hub::Kind::Task { done: false } => ("○", TEXT),
        hub::Kind::Task { done: true } => ("✓", MUTED),
        hub::Kind::Quote => ("", TEXT),
        hub::Kind::Text => ("", MUTED),
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if !mark.is_empty() {
            ui.label(RichText::new(mark).size(12.5).color(MUTED));
        }
        ui.vertical(|ui| {
            // Set before the row starts: it gives the first line the height of the others.
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                for s in &l.spans {
                    match s {
                        hub::Span::Text { text, bold } => {
                            let font = if *bold { semibold(12.5) } else { FontId::proportional(12.5) };
                            ui.label(RichText::new(text).font(font).color(color));
                        }
                        hub::Span::Url { label, url } => {
                            if link_button(ui, label).on_hover_text(url).clicked() {
                                open = Some(HubOpen::Url(url.clone()));
                            }
                        }
                        hub::Span::Note { label, target } => {
                            if link_button(ui, label).on_hover_text("Abrir no Obsidian").clicked() {
                                open = Some(HubOpen::Note(target.clone()));
                            }
                        }
                    }
                }
            });
        });
    });
    open
}

/// Daily tab (D2): one day at a time; `day` moves between days that have a daily.
fn hub_daily_ui(ui: &mut Ui, days: &[hub::Day], day: &mut usize) -> Option<HubOpen> {
    let i = (*day).min(days.len().saturating_sub(1));
    let Some(d) = days.get(i) else {
        ui.label(RichText::new("Nenhuma daily ainda. Ela é gerada de segunda a sexta às 8h.").size(12.5).color(MUTED));
        return None;
    };
    let mut open = None;
    ui.horizontal(|ui| {
        if ui.add_enabled(i + 1 < days.len(), egui::Button::new("‹")).on_hover_text("Daily anterior").clicked() {
            *day = i + 1;
        }
        ui.label(RichText::new(hub::br_date(&d.date)).font(semibold(13.0)).color(TEXT));
        if ui.add_enabled(i > 0, egui::Button::new("›")).on_hover_text("Daily seguinte").clicked() {
            *day = i - 1;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if link_button(ui, "Abrir nota").clicked() {
                open = Some(HubOpen::Note(format!("00-Hub/Daily/{}", d.date)));
            }
        });
    });
    for l in &d.lines {
        open = hub_line(ui, l).or(open);
    }
    open
}

/// `AAAA-MM-DD HH:MM` -> `DD/MM/AAAA HH:MM`.
fn hub_stamp(s: &str) -> String {
    format!("{} {}", hub::br_date(s.get(..10).unwrap_or_default()), s.get(11..).unwrap_or_default())
}

/// Pessoal tab (D3).
fn hub_personal_ui(ui: &mut Ui, p: Option<&hub::Personal>) -> Option<HubOpen> {
    let Some(p) = p else {
        ui.label(RichText::new("Nenhuma coleta ainda.").size(12.5).color(MUTED));
        return None;
    };
    let mut open = None;
    ui.label(RichText::new(format!("{} a {}", hub::br_date(&p.from), hub::br_date(&p.to))).size(12.0).color(MUTED));
    if p.repos.is_empty() {
        ui.label(RichText::new("Sem atividade nos projetos pessoais.").size(12.5).color(MUTED));
    }
    for (repo, a) in &p.repos {
        ui.add_space(6.0);
        ui.label(RichText::new(repo.split('/').next_back().unwrap_or(repo)).font(semibold(13.0)).color(TEXT));
        for (kind, prs) in [("PR", &a.prs), ("revisão", &a.reviews)] {
            for x in prs {
                if mini_row(ui, &format!("{kind} #{} · {}", x.numero, x.state()), &x.titulo, TEXT) {
                    open = Some(HubOpen::Url(x.url.clone()));
                }
            }
        }
        if !a.commits.is_empty() {
            let n = a.commits.len();
            ui.label(RichText::new(if n == 1 { "1 commit".to_owned() } else { format!("{n} commits") }).size(11.5).color(MUTED));
        }
        for c in &a.commits {
            ui.add(egui::Label::new(RichText::new(&c.assunto).size(12.5).color(TEXT)).truncate())
                .on_hover_text(format!("{} · {}", hub_stamp(&c.quando), c.assunto));
        }
    }
    open
}

/// Saúde tab (D4).
fn hub_health_ui(ui: &mut Ui, h: Option<&hub::Health>, run: Option<&hub::Run>) -> Option<HubOpen> {
    let mut open = None;
    ui.label(RichText::new("Última execução da daily").font(semibold(13.0)).color(TEXT));
    let (txt, col) = match run {
        Some(r) => (format!("{} · {}", hub_stamp(&r.at), r.text), if r.failed { DANGER } else { MUTED }),
        None => ("Ainda não rodou.".to_owned(), MUTED),
    };
    ui.label(RichText::new(txt).size(12.0).color(col));
    ui.add_space(8.0);
    let Some(h) = h else {
        ui.label(RichText::new("O vault ainda não foi verificado.").size(12.0).color(MUTED));
        return None;
    };
    ui.label(RichText::new("Notas do vault").font(semibold(13.0)).color(TEXT));
    ui.label(RichText::new(format!("Verificado em {}", hub_stamp(&h.em))).size(12.0).color(MUTED));
    for (title, items) in [
        ("Notas órfãs", &h.orfas),
        ("Links quebrados", &h.links_quebrados),
        ("Fora do índice", &h.fora_do_indice),
        ("Projetos desatualizados", &h.projetos_desatualizados),
    ] {
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(12.5).color(TEXT));
            let c = if items.is_empty() { OPEN } else { ATTENTION };
            ui.label(RichText::new(items.len().to_string()).font(semibold(12.5)).color(c));
        });
        for x in items {
            // Broken links come as `nota.md -> alvo`; the note is what can be opened.
            let note = x.split(" -> ").next().unwrap_or(x).trim_end_matches(".md");
            if link_button(ui, x).on_hover_text("Abrir no Obsidian").clicked() {
                open = Some(HubOpen::Note(note.to_owned()));
            }
        }
    }
    open
}

fn hub_settings_ui(ui: &mut Ui, c: &mut hub::HubConfig) {
    Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 10)).show(ui, |ui| {
        ui.label(RichText::new("Pasta do vault").size(13.0).color(TEXT));
        let default = hub::HubConfig::default().path().display().to_string();
        ui.add(egui::TextEdit::singleline(&mut c.vault).hint_text(default).desired_width(f32::INFINITY));
        ui.label(RichText::new("Vazio usa a pasta padrão. O Prism só lê os arquivos.").size(12.0).color(MUTED));
    });
}

/// What a click in the YouTube system asked for.
enum YtAction {
    /// (key for the "Copiado!" feedback, text)
    Copy(String, String),
    Reveal(std::path::PathBuf),
    Open(std::path::PathBuf),
    /// (package folder, package id)
    Uploaded(std::path::PathBuf, String),
    Schedule(bool),
}

fn youtube_settings_ui(ui: &mut Ui, c: &mut youtube::YoutubeConfig) {
    Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 10)).show(ui, |ui| {
        ui.label(RichText::new("Pasta do bot de vídeos").size(13.0).color(TEXT));
        let default = youtube::YoutubeConfig::default().bot_path().display().to_string();
        ui.add(egui::TextEdit::singleline(&mut c.bot).hint_text(default).desired_width(f32::INFINITY));
        ui.label(
            RichText::new("Vazio usa a pasta padrão. A pasta dos pacotes e o calendário vêm do config/canais.json do bot.")
                .size(12.0)
                .color(MUTED),
        );
    });
}

/// `há 5 min`, `há 2 h 10 min` or `agora` since an ISO time in UTC.
fn yt_ago(iso: &str, now: i64) -> String {
    let Some(at) = youtube::parse_utc(iso) else { return String::new() };
    match (now - at).max(0) / 60 {
        0 => "agora".to_owned(),
        m if m < 60 => format!("há {m} min"),
        m => format!("há {} h {} min", m / 60, m % 60),
    }
}

/// One line for the Home card (Y9): stale, waiting or doing.
fn yt_live_line(l: &youtube::Live, now: i64) -> (String, Color32) {
    if let Some(m) = l.silent_minutes(now).filter(|_| l.stale(now)) {
        return (format!("Sem sinal do bot há {m} min: pode ter parado"), DANGER);
    }
    if let Some(w) = &l.esperando {
        let until = w.ate.as_deref().map(|t| format!(" até {}", yt_time(t))).unwrap_or_default();
        return (format!("Bot esperando: {}{until}", w.texto), ATTENTION);
    }
    match &l.fazendo {
        Some(f) => (format!("Bot: {}", f.texto), TEAL),
        None => ("Bot rodando".to_owned(), TEAL),
    }
}

/// Y9: what the bot is doing or waiting for right now.
fn yt_live_ui(ui: &mut Ui, live: Option<&youtube::Live>, now: i64) {
    let Some(l) = live else { return };
    ui.add_space(4.0);
    if !l.ativo {
        let when = l.fim.as_deref().map(|t| format!(" · terminou {}", yt_time(t))).unwrap_or_default();
        ui.label(RichText::new(format!("Bot parado{when}")).size(12.0).color(MUTED));
        return;
    }
    let cmd = match l.comando.as_deref() {
        Some("rodar") => "execução da noite",
        Some("completar") => "completando imagens",
        Some("empacotar") => "montando pacotes",
        Some(other) => other,
        None => "rodando",
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("Agora").font(semibold(13.0)).color(TEXT));
        ui.label(RichText::new(cmd).size(12.5).color(TEAL));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("começou {}", yt_ago(&l.inicio, now))).size(11.5).color(MUTED));
        });
    });
    if let Some(m) = l.silent_minutes(now).filter(|_| l.stale(now)) {
        ui.label(RichText::new(format!("Sem sinal do bot há {m} min: ele pode ter parado ou travado.")).size(12.0).color(DANGER));
    }
    if let Some(w) = &l.esperando {
        let until = w.ate.as_deref().map(|t| format!(" até {}", yt_time(t))).unwrap_or_default();
        ui.label(RichText::new(format!("Esperando: {}{until} · {}", w.texto, yt_ago(&w.desde, now))).size(12.0).color(ATTENTION));
    }
    if let Some(f) = &l.fazendo {
        let (label, col) = if l.esperando.is_some() { ("Último passo", MUTED) } else { ("Fazendo", TEAL) };
        ui.add(egui::Label::new(RichText::new(format!("{label}: {} · {}", f.texto, yt_ago(&f.desde, now))).size(12.0).color(col)).wrap());
    }
    for c in &l.canais {
        let who = c.canal.clone().unwrap_or_else(|| c.lang.to_uppercase());
        let state = c.resultado.as_deref().or(c.etapa.as_deref()).unwrap_or("?");
        let col = match c.resultado.as_deref() {
            Some("ok") => OPEN,
            Some("falhou") => DANGER,
            Some(_) => ATTENTION,
            None => MUTED,
        };
        ui.label(RichText::new(format!("{who}: {state}")).size(11.5).color(col));
    }
}

/// Y5: the 02:00 switch and the next run.
fn yt_schedule_ui(ui: &mut Ui, s: Option<&Result<youtube::Schedule, String>>, busy: bool) -> Option<YtAction> {
    let mut act = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Rodar às 02:00").font(semibold(13.5)).color(TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if busy {
                let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                spinner(ui, rect, MUTED);
            } else if let Some(Ok(sch)) = s {
                let mut on = sch.ligado;
                if toggle(ui, &mut on).changed() {
                    act = Some(YtAction::Schedule(on));
                }
            }
        });
    });
    let (txt, col) = match (busy, s) {
        (true, _) => ("Atualizando o agendamento…".to_owned(), MUTED),
        (false, None) => ("Consultando o agendamento…".to_owned(), MUTED),
        (false, Some(Err(e))) => (format!("Agendamento: {e}"), DANGER),
        (false, Some(Ok(sch))) if sch.ligado => (
            sch.proxima.as_deref().map_or("Ligado".to_owned(), |p| format!("Ligado · próxima execução {}", yt_time(p))),
            OPEN,
        ),
        (false, Some(Ok(_))) => ("Desligado: o bot não roda sozinho".to_owned(), MUTED),
    };
    ui.label(RichText::new(txt).size(12.0).color(col));
    act
}

/// Y6: result of the last run, per channel, waits and the error trail.
fn yt_last_run_ui(ui: &mut Ui, r: &youtube::LastRun, act: &mut Option<YtAction>) {
    ui.add_space(4.0);
    let (label, col) = match r.resultado.as_str() {
        "ok" => ("tudo certo", OPEN),
        "parcial" => ("parcial", ATTENTION),
        "falhou" => ("falhou", DANGER),
        "adiado" => ("adiada", ATTENTION),
        other => (other, MUTED),
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("Última execução").font(semibold(13.0)).color(TEXT));
        ui.label(RichText::new(label).size(12.5).color(col));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(yt_time(&r.fim)).size(11.5).color(MUTED));
        });
    });
    for c in &r.canais {
        let res = c.resultado.as_deref().or(c.etapa.as_deref()).unwrap_or("?");
        let col = match c.resultado.as_deref() {
            Some("ok") => OPEN,
            Some("falhou") => DANGER,
            Some(_) => ATTENTION,
            None => MUTED,
        };
        let who = c.canal.clone().unwrap_or_else(|| c.lang.to_uppercase());
        let mut line = format!("{who}: {res}");
        if let Some(e) = &c.erro {
            line.push_str(&format!(" — {}", e.lines().next().unwrap_or_default()));
        }
        ui.add(egui::Label::new(RichText::new(line).size(12.0).color(col)).truncate()).on_hover_text(c.erro.clone().unwrap_or_default());
    }
    for w in &r.esperas {
        ui.label(RichText::new(format!("Esperou a franquia do Codex ({}) até {}", w.motivo, yt_time(&w.ate))).size(11.5).color(MUTED));
    }
    if r.erro.is_some() && !r.ultimas_acoes.is_empty() {
        egui::CollapsingHeader::new(RichText::new("Últimas ações antes do erro").size(12.0).color(MUTED))
            .id_salt("yt-acoes")
            .default_open(false)
            .show(ui, |ui| {
                for a in &r.ultimas_acoes {
                    let t = yt_time(&a.em);
                    ui.add(egui::Label::new(RichText::new(format!("{t}  {}", a.texto.lines().next().unwrap_or_default())).size(11.5).color(MUTED)).truncate())
                        .on_hover_text(&a.texto);
                }
                if let Some(c) = &r.captura
                    && link_button(ui, "Abrir a captura do erro").clicked()
                {
                    *act = Some(YtAction::Open(std::path::PathBuf::from(c)));
                }
            });
    }
}

/// Y2–Y4: one package with its copy buttons.
fn yt_package_card(ui: &mut Ui, p: &youtube::Package, copied: Option<&str>) -> Option<YtAction> {
    let mut act = None;
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, CARD_STROKE))
        .corner_radius(CARD_R)
        .inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 10 })
        .outer_margin(Margin::symmetric(0, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
            ui.label(RichText::new(format!("{} · {} · {}", p.canal, p.lang.to_uppercase(), p.data_calendario)).size(11.5).color(MUTED));
            ui.label(RichText::new(&p.titulo).font(semibold(13.5)).color(TEXT));
            let ready = yt_time(&p.pronto_em);
            ui.label(RichText::new(format!("{} · pronto em {ready}", p.duration())).size(11.5).color(MUTED));
            for w in &p.avisos {
                ui.label(RichText::new(w).size(11.5).color(ATTENTION));
            }
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                let mut copy = |ui: &mut Ui, field: &str, label: &str, text: &str| {
                    let key = format!("{}:{field}", p.id);
                    let shown = if copied == Some(key.as_str()) { "Copiado!" } else { label };
                    if ui.add(egui::Button::new(RichText::new(shown).size(12.0)).min_size(vec2(0.0, 24.0))).clicked() {
                        act = Some(YtAction::Copy(key, text.to_owned()));
                    }
                };
                copy(ui, "titulo", "Copiar título", &p.titulo);
                copy(ui, "descricao", "Copiar descrição", &p.descricao);
                copy(ui, "tags", "Copiar tags", &p.tags);
                copy(ui, "video", "Copiar caminho do vídeo", &p.video_path().display().to_string());
                if ui.add(egui::Button::new(RichText::new("Abrir pasta").size(12.0)).min_size(vec2(0.0, 24.0))).clicked() {
                    act = Some(YtAction::Reveal(p.thumbnail_path()));
                }
                let done = egui::Button::new(RichText::new("Já subi").size(12.0).color(Color32::WHITE)).fill(BTN_PRIMARY).min_size(vec2(0.0, 24.0));
                if ui.add(done).on_hover_text("Tira o card da lista e marca \"Publicado\" no calendário").clicked() {
                    act = Some(YtAction::Uploaded(p.dir.clone(), p.id.clone()));
                }
            });
        });
    act
}

/// Times from the bot: UTC (`…Z`) shown in local time as `dd/mm HH:MM`; others (local, with offset) as written.
fn yt_time(iso: &str) -> String {
    match youtube::parse_utc(iso) {
        Some(unix) => platform::local_datetime(unix),
        None => youtube::short_time(iso),
    }
}

/// ClickUp settings page (C10): token (write-only), workspace, stage field and done stage.
fn clickup_settings_ui(
    ui: &mut Ui,
    s: &mut Settings,
    has_token: bool,
    teams: Option<&Result<Vec<clickup::Team>, String>>,
    stages: &[String],
) {
    let field = |ui: &mut Ui, title: &str, hint: &str| {
        ui.add_space(8.0);
        ui.label(RichText::new(title).font(semibold(13.0)).color(TEXT));
        if !hint.is_empty() {
            ui.label(RichText::new(hint).size(11.5).color(MUTED));
        }
    };
    let c = &mut s.draft.clickup;
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(PAD_X as i8, 4)).show(ui, |ui| {
            field(ui, "Token", "Token pessoal, em ClickUp › Settings › Apps › API Token. Fica no Gerenciador de Credenciais do Windows.");
            if has_token && s.remove_token {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Será removido ao salvar").size(12.5).color(ATTENTION));
                    if link_button(ui, "Desfazer").clicked() {
                        s.remove_token = false;
                    }
                });
            } else {
                if has_token {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("configurado ✓").size(12.5).color(OPEN));
                        if link_button(ui, "Remover").clicked() {
                            s.remove_token = true;
                            s.token.clear();
                        }
                    });
                }
                let hint = if has_token { "colar um novo token para substituir" } else { "pk_…" };
                ui.add(egui::TextEdit::singleline(&mut s.token).password(true).hint_text(hint).desired_width(f32::INFINITY));
            }

            field(ui, "Workspace", "");
            match (has_token, teams) {
                (false, _) => {
                    ui.label(RichText::new("Salve o token para listar os workspaces.").size(12.0).color(MUTED));
                }
                (true, None) => {
                    ui.label(RichText::new("Carregando workspaces…").size(12.0).color(MUTED));
                }
                (true, Some(Err(e))) => {
                    ui.label(RichText::new(e).size(12.0).color(DANGER));
                }
                (true, Some(Ok(list))) => {
                    let current = list.iter().find(|t| t.id == c.team_id).map_or("Automático (único workspace)", |t| t.name.as_str());
                    egui::ComboBox::from_id_salt("clickup_team").selected_text(current).width(ui.available_width() - 8.0).show_ui(
                        ui,
                        |ui| {
                            ui.selectable_value(&mut c.team_id, String::new(), "Automático (único workspace)");
                            for t in list {
                                ui.selectable_value(&mut c.team_id, t.id.clone(), &t.name);
                            }
                        },
                    );
                }
            }

            field(ui, "Campo de etapa", "Nome do campo personalizado (lista suspensa) com a etapa do card. Vazio = sem etapas.");
            ui.add(egui::TextEdit::singleline(&mut c.stage_field).desired_width(f32::INFINITY));
            field(ui, "Etapa concluída", "Cards nesta etapa não aparecem. Cards fechados nunca aparecem.");
            ui.add(egui::TextEdit::singleline(&mut c.done_stage).desired_width(f32::INFINITY));
            field(
                ui,
                "Etapas de merge",
                "Opcional. Marque as etapas em que o PR do card já deve estar mergeado (o id do card no título ou branch liga os dois).",
            );
            if c.merge_stages.is_empty() && !c.merge_stage.trim().is_empty() {
                c.merge_stages = c.merged_stages();
                c.merge_stage.clear();
            }
            if stages.is_empty() {
                let txt = "As etapas aparecem aqui depois que os cards do ClickUp carregarem.";
                ui.label(RichText::new(txt).size(12.0).color(MUTED));
            }
            // Board stages, then saved ones the board no longer has (so they can be unticked).
            let missing: Vec<String> =
                c.merge_stages.iter().filter(|m| !stages.iter().any(|x| clickup::norm(x) == clickup::norm(m))).cloned().collect();
            let rows = stages.iter().map(|x| (x.clone(), x.clone())).chain(missing.into_iter().map(|m| (m.clone(), format!("{m} (não existe no quadro)"))));
            for (stage, label) in rows {
                let pos = c.merge_stages.iter().position(|m| clickup::norm(m) == clickup::norm(&stage));
                let mut on = pos.is_some();
                if ui.checkbox(&mut on, label).changed() {
                    match pos {
                        Some(i) => {
                            c.merge_stages.remove(i);
                        }
                        None => c.merge_stages.push(stage),
                    }
                }
            }
            ui.add_space(8.0);
        });
    });
}

/// One task card: dot + id (and `↳ parent`) + age, title (max 2 rows), due date pill (C7).
/// Returns true when clicked.
/// GitHub tabs listing the PR, for the PR popup (L16): `aba: Meus · Prontos`, or
/// `fora das abas` (a team PR, or merged).
fn gh_tabs_label(s: &Snapshot, url: &str) -> String {
    let has = |v: &[PullRequest]| v.iter().any(|p| p.url == url);
    let tabs: Vec<&str> = [
        ("Meus", has(&s.mine)),
        ("Revisão", has(&s.review_requested)),
        ("Apontamentos", has(&s.threads_on_mine) || has(&s.threads_started)),
        ("Prontos", has(&s.ready_mine) || has(&s.ready_reviewed)),
    ]
    .into_iter()
    .filter_map(|(t, on)| on.then_some(t))
    .collect();
    if tabs.is_empty() { "fora das abas".to_owned() } else { format!("aba: {}", tabs.join(" · ")) }
}

enum TaskAction {
    None,
    /// The task's url, or a linked PR's when its pill is clicked (L14).
    Open(String),
    /// "ver PR" clicked: its rect, to anchor the PR popup (L15).
    Prs(Rect),
}

/// Marks the "ver PR" pill among the clickable pills (it opens the popup, not a url).
const PRS_POPUP: &str = "prism:prs";

/// `place`: a leading pill naming where the card is listed (card popup, L18); `popup_btn`: show
/// the `ver PR` button (not inside a popup).
fn task_row(ui: &mut Ui, t: &Task, now: i64, links: &Links, place: Option<&str>, popup_btn: bool) -> TaskAction {
    let p = ui.painter().clone();
    let width = ui.available_width();
    let (mx, my, pad, pad_y, dot_col) = (CARD_MX, 3.0, 12.0, 10.0, 16.0);
    let inner_w = width - 2.0 * mx - 2.0 * pad;
    let small = FontId::proportional(12.0);

    let time_g = p.layout_no_wrap(relative_time(now, t.updated_at), small.clone(), MUTED);
    let meta_w = (inner_w - dot_col - time_g.size().x - 8.0).max(20.0);
    let meta = match (&t.parent, &t.parent_name) {
        (Some(_), Some(name)) => format!("{} · ↳ {name}", t.key),
        (Some(_), None) => format!("{} · ↳ subtarefa", t.key),
        _ => t.key.clone(),
    };
    let meta_g = p.layout_job(elided_job(meta, small, MUTED, meta_w, 1));
    let title_g = p.layout_job(elided_job(t.name.clone(), FontId::proportional(14.0), TEXT, inner_w - dot_col, 2));
    let due = t.due_at.map(|at| {
        let day = platform::local_datetime(at).split(' ').next().unwrap_or_default().to_owned();
        if at < now { (format!("atrasada · {day}"), DANGER) } else { (format!("prazo · {day}"), MUTED) }
    });
    // Alert first, then the linked PRs, then the due date (L3, L6).
    let alert = links.alert_of(&t.id);
    let linked = links.prs_of(&t.id);
    // "mover card" already says every PR is merged: their pills would repeat it. With a single
    // PR the alert itself opens it.
    let shown = if alert == Some(Alert::MoveCard) { &[][..] } else { linked };
    let alert_url = (alert == Some(Alert::MoveCard) && linked.len() == 1).then(|| linked[0].url.clone());
    let alert = alert.map(|a| (a.label().to_owned(), ATTENTION, alert_url));
    let mut prs: Vec<(String, Color32, Option<String>)> = shown
        .iter()
        .take(2)
        .map(|l| {
            let c = match l.state {
                LinkState::Approved => OPEN,
                LinkState::Merged => ACCENT,
                _ => MUTED,
            };
            (format!("PR #{} · {}", l.number, l.state.label()), c, Some(l.url.clone()))
        })
        .collect();
    if shown.len() > 2 {
        prs.push((format!("+{}", shown.len() - 2), MUTED, None));
    }
    // Opens the popup with every linked PR's card (L15).
    let popup = match linked.len() {
        _ if !popup_btn => None,
        0 => None,
        1 => Some(("ver PR".to_owned(), ACCENT, Some(PRS_POPUP.to_owned()))),
        n => Some((format!("ver {n} PRs"), ACCENT, Some(PRS_POPUP.to_owned()))),
    };
    let place = place.map(|p| (p.to_owned(), TEAL, None));
    let pills = place.into_iter().chain(alert).chain(prs).chain(popup).chain(due.map(|(t, c)| (t, c, None))).collect();
    let pills = layout_pills(&p, pills, inner_w - dot_col);

    let meta_h = meta_g.size().y.max(time_g.size().y);
    let pill_h = if pills.is_empty() { 0.0 } else { pills.height() + 7.0 };
    let card_h = pad_y + meta_h + 3.0 + title_g.size().y + pill_h + pad_y;
    let (rect, _) = ui.allocate_exact_size(vec2(width, card_h + 2.0 * my), Sense::hover());
    let card = rect.shrink2(vec2(mx, my));
    let resp = ui.interact(card, ui.scope_id().with(("task", t.id.as_str())), Sense::click());
    let left = card.left() + pad;
    // PR pills open the PR (L14); registered after the card, so they win the click.
    let pills_at = pos2(left + dot_col, card.top() + pad_y + meta_h + 3.0 + title_g.size().y + 7.0);
    let pr_hits: Vec<(egui::Response, String)> = pills
        .links(pills_at)
        .into_iter()
        .enumerate()
        .map(|(i, (r, url))| (ui.interact(r, resp.id.with(("pr", i)), Sense::click()), url))
        .collect();
    if !ui.is_rect_visible(rect) {
        return TaskAction::None;
    }
    let hot = resp.hovered() || pr_hits.iter().any(|(h, _)| h.hovered());
    p.rect_filled(card, CARD_R, if hot { CARD_HOVER } else { CARD });
    p.rect_stroke(card, CARD_R, Stroke::new(1.0, CARD_STROKE), StrokeKind::Inside);

    let mut y = card.top() + pad_y;
    p.circle_filled(pos2(left + 4.0, y + meta_h / 2.0), 4.0, ACCENT);
    p.galley(pos2(left + dot_col, y), meta_g, MUTED);
    p.galley(pos2(card.right() - pad - time_g.size().x, y), time_g, MUTED);
    y += meta_h + 3.0;
    let title_h = title_g.size().y;
    p.galley(pos2(left + dot_col, y), title_g, TEXT);
    y += title_h;
    if !pills.is_empty() {
        let hover = pr_hits.iter().find(|(h, _)| h.hovered()).and_then(|(h, _)| h.hover_pos());
        pills.paint(&p, pos2(left + dot_col, y + 7.0), hover);
    }
    for (h, url) in pr_hits {
        let tip = if url == PRS_POPUP { "Ver o card do PR" } else { "Abrir PR no GitHub" };
        let rect = h.rect;
        if h.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
            return if url == PRS_POPUP { TaskAction::Prs(rect) } else { TaskAction::Open(url) };
        }
    }
    if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text_at_pointer(&t.name).clicked() {
        TaskAction::Open(t.url.clone())
    } else {
        TaskAction::None
    }
}

/// Tasks grouped by stage: dragged order first, then the field's option order, then by name;
/// tasks without a stage (key "") always last (C5).
fn group_by_stage<'a>(items: &'a [Task], stages: &[String], order: &[String]) -> Vec<(String, Vec<&'a Task>)> {
    let mut groups: Vec<(String, Vec<&Task>)> = Vec::new();
    for t in items {
        let k = t.stage.clone().unwrap_or_default();
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, v)) => v.push(t),
            None => groups.push((k, vec![t])),
        }
    }
    groups.sort_by_key(|(k, _)| {
        let lc = k.to_lowercase();
        let dragged = order.iter().position(|x| *x == lc).unwrap_or(usize::MAX);
        let board = stages.iter().position(|s| s == k).unwrap_or(usize::MAX);
        (k.is_empty(), dragged, board, lc)
    });
    groups
}

/// Home card (H4): clickable title row (title, meta, ›) above `add`; returns (title clicked, R).
/// `fade` (0→1) fades the card in while it slides up into place.
fn dash_card<R>(ui: &mut Ui, title: &str, meta: &str, fade: f32, add: impl FnOnce(&mut Ui) -> R) -> (bool, R) {
    let mut hit = false;
    // Visual only: the layout stays put, so the cards below do not jump.
    let slide = egui::emath::TSTransform::from_translation(vec2(0.0, 12.0 * (1.0 - fade)));
    let inner = ui.with_visual_transform(slide, |ui| {
        ui.multiply_opacity(fade);
        Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, CARD_STROKE))
            .corner_radius(CARD_R)
            .inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 10 })
            .outer_margin(Margin::symmetric(CARD_MX as i8, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                let row = ui.horizontal(|ui| {
                    ui.label(RichText::new(title).font(semibold(14.0)).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("›").size(16.0).color(MUTED));
                        if !meta.is_empty() {
                            ui.label(RichText::new(meta).size(11.5).color(MUTED));
                        }
                    });
                });
                let resp = ui
                    .interact(row.response.rect, ui.scope_id().with(("card", title)), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(format!("Abrir {title}"));
                hit = resp.clicked();
                add(ui)
            })
            .inner
    });
    (hit, inner.inner)
}

/// Row of equal number tiles; returns the key of the one clicked.
/// `progress` (0→1) counts the numbers up from zero.
fn tile_row<K: Copy>(ui: &mut Ui, tiles: &[(usize, &str, Color32, K)], progress: f32) -> Option<K> {
    let gap = 6.0;
    let n = tiles.len() as f32;
    let w = ((ui.available_width() - gap * (n - 1.0)) / n).floor();
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for &(n, label, hot, key) in tiles {
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 54.0), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            let p = ui.painter();
            p.rect_filled(rect, 6, if resp.hovered() { white(18) } else { white(8) });
            let color = if n > 0 { hot } else { MUTED };
            let shown = (n as f32 * progress).round() as usize;
            p.text(rect.left_top() + vec2(8.0, 5.0), egui::Align2::LEFT_TOP, shown.to_string(), semibold(22.0), color);
            let g = p.layout_job(elided_job(label.to_owned(), FontId::proportional(11.0), MUTED, w - 10.0, 1));
            p.galley(pos2(rect.left() + 8.0, rect.bottom() - 6.0 - g.size().y), g, MUTED);
            if resp.clicked() {
                picked = Some(key);
            }
        }
    });
    picked
}

/// Compact item: muted meta line + one-line title; returns true when clicked.
fn mini_row(ui: &mut Ui, meta: &str, title: &str, color: Color32) -> bool {
    let w = ui.available_width();
    let p = ui.painter().clone();
    let meta_g = p.layout_job(elided_job(meta.to_owned(), FontId::proportional(11.5), MUTED, w - 12.0, 1));
    let title_g = p.layout_job(elided_job(title.to_owned(), FontId::proportional(13.0), color, w - 12.0, 1));
    let h = meta_g.size().y + title_g.size().y + 10.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(title);
    if resp.hovered() {
        p.rect_filled(rect, 6, white(10));
    }
    let y = rect.top() + 4.0;
    let mh = meta_g.size().y;
    p.galley(pos2(rect.left() + 6.0, y), meta_g, MUTED);
    p.galley(pos2(rect.left() + 6.0, y + mh + 1.0), title_g, color);
    resp.clicked()
}

/// Thin bar of tasks per stage (H6); the stage names show on hover.
/// `grow` (0→1) fills it from the left.
fn stage_bar(ui: &mut Ui, bar: &[(String, usize)], grow: f32) {
    let total: usize = bar.iter().map(|(_, n)| n).sum();
    if total == 0 {
        return;
    }
    const PALETTE: [Color32; 5] = [ACCENT, TEAL, OPEN, ATTENTION, Color32::from_rgb(0xa3, 0x71, 0xf7)];
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3, white(10));
    let mut x = rect.left();
    let mut tip = Vec::new();
    for (i, (stage, n)) in bar.iter().enumerate() {
        let w = rect.width() * grow * *n as f32 / total as f32;
        let col = if stage.is_empty() { MUTED } else { PALETTE[i % PALETTE.len()] };
        let seg = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height())).shrink2(vec2(0.5, 0.0));
        if seg.width() > 0.5 {
            p.rect_filled(seg, 3, col);
        }
        x += w;
        tip.push(format!("{}: {n}", if stage.is_empty() { "Sem etapa" } else { stage }));
    }
    resp.on_hover_text(tip.join("\n"));
}

/// Pending reminder on the Home (H7): `Nx`, action, ✓ Feito, Adiar ▾.
fn pending_row(ui: &mut Ui, r: &Reminder) -> Option<RemAction> {
    let mut act = None;
    ui.horizontal(|ui| {
        let g = ui.painter().layout_no_wrap(format!("{}x", r.pending), FontId::proportional(11.5), ATTENTION);
        let (rect, _) = ui.allocate_exact_size(g.size() + vec2(14.0, 4.0), Sense::hover());
        ui.painter().rect_filled(rect, 10, ATTENTION.gamma_multiply(0.14));
        ui.painter().galley(rect.min + vec2(7.0, 2.0), g, ATTENTION);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let done = egui::Button::new(RichText::new("✓ Feito").size(12.5).color(Color32::WHITE)).fill(BTN_PRIMARY);
            if ui.add(done).clicked() {
                act = Some(RemAction::Check(r.id));
            }
            ui.menu_button(RichText::new("Adiar ▾").size(12.5), |ui| {
                for m in reminders::SNOOZE_MIN {
                    if ui.button(reminders::interval_label(m)).clicked() {
                        act = Some(RemAction::Snooze(r.id, m));
                    }
                }
            });
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(&r.action).size(13.5).color(TEXT)).truncate());
            });
        });
    });
    act
}

/// Runs `add` faded in by `f` (0→1), sliding slightly from the left.
fn faded<R>(ui: &mut Ui, f: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let shift = egui::emath::TSTransform::from_translation(vec2(-8.0 * (1.0 - f), 0.0));
    ui.with_visual_transform(shift, |ui| {
        ui.multiply_opacity(f);
        add(ui)
    })
    .inner
}

/// "Not configured" line with an action link; returns true when the link is clicked (H8).
fn setup_line(ui: &mut Ui, text: &str, action: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).size(12.5).color(MUTED));
        ui.label(RichText::new("·").color(MUTED));
        link_button(ui, action).clicked()
    })
    .inner
}

fn loading_line(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        spinner(ui, rect, MUTED);
        ui.label(RichText::new("Carregando…").size(12.0).color(MUTED));
    });
}

/// Short error and "Tentar novamente" (H9); returns true when retry is clicked.
fn error_line(ui: &mut Ui, err: &str) -> bool {
    ui.add(egui::Label::new(RichText::new(err).size(12.0).color(DANGER)).truncate()).on_hover_text(err);
    link_button(ui, "Tentar novamente").clicked()
}

/// `HH:MM` local.
fn hhmm(unix: i64) -> String {
    platform::local_datetime(unix).split(' ').nth(1).unwrap_or_default().to_owned()
}

/// Fluent-style on/off switch.
fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(34.0, 18.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    let p = ui.painter();
    let fill = if *on { ACCENT } else { Color32::TRANSPARENT };
    p.rect_filled(rect, 9, fill);
    if !*on {
        p.rect_stroke(rect, 9, Stroke::new(1.0, MUTED), StrokeKind::Inside);
    }
    let x = egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, t);
    p.circle_filled(pos2(x, rect.center().y), 5.0, if *on { Color32::WHITE } else { MUTED });
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// One reminder card (R14): status line + menu, action name, pill + check/snooze/discard.
fn reminder_card(ui: &mut Ui, r: &Reminder, now: i64, global_on: bool) -> Option<RemAction> {
    let mut act = None;
    let status = if !r.enabled {
        "pausado".to_owned()
    } else if let Some(until) = r.snoozed_until {
        format!("adiado até {}", hhmm(until))
    } else if let (true, Some(next)) = (global_on, r.next_tick) {
        format!("a cada {} · próximo {}", reminders::interval_label(r.interval_min), hhmm(next))
    } else {
        format!("a cada {}", reminders::interval_label(r.interval_min))
    };
    let pill = if r.pending > 0 {
        Some((format!("{}x", r.pending), ATTENTION))
    } else {
        let day = |t: i64| platform::local_datetime(t).split(' ').next().unwrap_or_default().to_owned();
        r.last_done.filter(|&t| day(t) == day(now)).map(|t| (format!("feito {}", hhmm(t)), MUTED))
    };
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, CARD_STROKE))
        .corner_radius(CARD_R)
        .inner_margin(Margin { left: 12, right: 8, top: 8, bottom: 8 })
        .outer_margin(Margin::symmetric(CARD_MX as i8, 3))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            ui.horizontal(|ui| {
                let dot = if r.pending > 0 { ATTENTION } else if r.enabled && global_on { ACCENT } else { MUTED };
                let (d, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                ui.painter().circle_filled(d.center(), 4.0, dot);
                ui.add(egui::Label::new(RichText::new(status).size(12.0).color(MUTED)).truncate());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.menu_button(RichText::new("…").size(14.0).color(MUTED), |ui| {
                        if ui.button("Editar").clicked() {
                            act = Some(RemAction::Edit(r.id));
                        }
                        if ui.button(if r.enabled { "Pausar" } else { "Retomar" }).clicked() {
                            act = Some(RemAction::Toggle(r.id));
                        }
                        if ui.button(RichText::new("Excluir").color(DANGER)).clicked() {
                            act = Some(RemAction::Delete(r.id));
                        }
                    });
                });
            });
            ui.add(egui::Label::new(RichText::new(&r.action).size(14.0).color(TEXT)).wrap());
            ui.horizontal(|ui| {
                if let Some((text, c)) = pill {
                    let g = ui.painter().layout_no_wrap(text, FontId::proportional(11.5), c);
                    let (rect, _) = ui.allocate_exact_size(g.size() + vec2(14.0, 4.0), Sense::hover());
                    ui.painter().rect_filled(rect, 10, c.gamma_multiply(0.14));
                    ui.painter().galley(rect.min + vec2(7.0, 2.0), g, c);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if r.pending > 0 {
                        let done = egui::Button::new(RichText::new("✓ Feito").size(12.5).color(Color32::WHITE)).fill(BTN_PRIMARY);
                        if ui.add(done).on_hover_text("Conclui todas as vezes acumuladas").clicked() {
                            act = Some(RemAction::Check(r.id));
                        }
                        ui.menu_button(RichText::new("Adiar ▾").size(12.5), |ui| {
                            for m in reminders::SNOOZE_MIN {
                                if ui.button(reminders::interval_label(m)).clicked() {
                                    act = Some(RemAction::Snooze(r.id, m));
                                }
                            }
                        });
                        if link_button(ui, "Descartar").on_hover_text("Zera sem marcar como feito").clicked() {
                            act = Some(RemAction::Discard(r.id));
                        }
                    }
                });
            });
        });
    act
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

/// Linked task pills on a PR card (L7, L12, L13): `<key> · <stage>`, orange with
/// `card adiantado` when the task is in a merge stage while the PR is open; each opens its task.
/// `popup`: append the `ver card` button (L18; not inside a popup).
fn task_pills(tasks: &[crate::links::TaskLink], popup: bool) -> Vec<(String, Color32, Option<String>)> {
    let mut v: Vec<_> = tasks
        .iter()
        .take(2)
        .map(|t| {
            let stage = t.stage.as_deref().map_or("sem etapa", str::trim);
            match t.ahead {
                true => (format!("{} · {stage} · card adiantado", t.key), ATTENTION, Some(t.url.clone())),
                false => (format!("{} · {stage}", t.key), MUTED, Some(t.url.clone())),
            }
        })
        .collect();
    if tasks.len() > 2 {
        v.push((format!("+{}", tasks.len() - 2), MUTED, None));
    }
    match tasks.len() {
        0 => {}
        _ if !popup => {}
        1 => v.push(("ver card".to_owned(), ACCENT, Some(CARDS_POPUP.to_owned()))),
        n => v.push((format!("ver {n} cards"), ACCENT, Some(CARDS_POPUP.to_owned()))),
    }
    v
}

/// Marks the `ver card` pill on PR cards (it opens the card popup, not a url).
const CARDS_POPUP: &str = "prism:cards";

/// Card pills laid out left to right, wrapping to a new row when one does not fit.
/// Each pill may carry a url (clickable task pills on PR cards).
struct Pills(Vec<(Arc<egui::Galley>, Color32, Rect, Option<String>)>);

fn layout_pills(p: &egui::Painter, pills: Vec<(String, Color32, Option<String>)>, max_w: f32) -> Pills {
    let (gap, mut x, mut y) = (6.0, 0.0f32, 0.0f32);
    let mut out = Vec::new();
    for (text, c, url) in pills {
        let g = p.layout_no_wrap(text, FontId::proportional(11.5), c);
        let size = g.size() + vec2(14.0, 4.0);
        if x > 0.0 && x + size.x > max_w {
            (x, y) = (0.0, y + size.y + 5.0);
        }
        out.push((g, c, Rect::from_min_size(pos2(x, y), size), url));
        x += size.x + gap;
    }
    Pills(out)
}

impl Pills {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn height(&self) -> f32 {
        self.0.iter().map(|(_, _, r, _)| r.bottom()).fold(0.0, f32::max)
    }

    /// Screen rects and urls of the clickable pills, once painted at `at`.
    fn links(&self, at: Pos2) -> Vec<(Rect, String)> {
        self.0.iter().filter_map(|(_, _, r, u)| Some((r.translate(at.to_vec2()), u.clone()?))).collect()
    }

    /// Clickable pills get a thin outline, and a stronger fill and outline under `hover`.
    fn paint(self, p: &egui::Painter, at: Pos2, hover: Option<Pos2>) {
        for (g, c, r, url) in self.0 {
            let pill = r.translate(at.to_vec2());
            let on = url.is_some() && hover.is_some_and(|h| pill.contains(h));
            p.rect_filled(pill, 10, c.gamma_multiply(if on { 0.3 } else { 0.14 }));
            if url.is_some() {
                let edge = if on { c } else { c.gamma_multiply(0.35) };
                p.rect_stroke(pill, 10, Stroke::new(1.0, edge), StrokeKind::Inside);
            }
            p.galley(pill.min + vec2(7.0, 2.0), g, if on { TEXT } else { c });
        }
    }
}

/// Card meta line: `repo #n`, plus ` · @author` when `author`.
fn meta_text(repo: &str, pr: &PullRequest, author: bool) -> String {
    if author { format!("{repo} #{} · @{}", pr.number, pr.author) } else { format!("{repo} #{}", pr.number) }
}

enum RowAction {
    None,
    Open,
    /// A linked task pill was clicked: its ClickUp url.
    OpenTask(String),
    /// `ver card` clicked: its rect, to anchor the card popup (L18).
    Cards(Rect),
    /// "Revisar" clicked; the button's rect (to anchor the AI picker).
    Review(Rect),
}

/// One PR item: status dot + `repo #n` (+ ` · @author` when `author`) + age, then title (max 2 rows),
/// then pills (open threads, review status, last AI review), and optionally a "Revisar" button.
#[allow(clippy::too_many_arguments)]
fn pr_row(
    ui: &mut Ui,
    pr: &PullRequest,
    badge: Option<Color32>,
    now: i64,
    extra: Vec<(String, Color32)>,
    cards: Vec<(String, Color32, Option<String>)>,
    button: bool,
    check: Option<Check>,
    author: bool,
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
    let meta_g = p.layout_job(elided_job(meta_text(repo, pr, author), small, MUTED, meta_w, 1));
    let btn_g = button.then(|| p.layout_no_wrap("Revisar".into(), FontId::proportional(12.0), TEXT));
    let btn_size = btn_g.as_ref().map(|g| g.size() + vec2(18.0, 8.0));
    let title_w = (inner_w - dot_col - btn_size.map_or(0.0, |s| s.x + 10.0)).max(20.0);
    let title_g = p.layout_job(elided_job(pr.title.clone(), FontId::proportional(14.0), TEXT, title_w, 2));
    let pills: Vec<_> = badge
        .filter(|_| pr.open_threads > 0)
        .map(|c| (threads_label(pr.open_threads), c))
        .into_iter()
        .chain(extra)
        .map(|(t, c)| (t, c, None))
        .chain(cards)
        .collect();
    let pills = layout_pills(&p, pills, inner_w - dot_col);

    let meta_h = meta_g.size().y.max(time_g.size().y);
    let badge_h = if pills.is_empty() { 0.0 } else { pills.height() + 7.0 };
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
    // Task pills open the card (L13); also registered after the card.
    let pills_at = pos2(left + dot_col, card.top() + pad_y + meta_h + 3.0 + title_h + 7.0);
    let task_hits: Vec<(egui::Response, String)> = pills
        .links(pills_at)
        .into_iter()
        .enumerate()
        .map(|(i, (r, url))| (ui.interact(r, resp.id.with(("task", i)), Sense::click()), url))
        .collect();
    if !ui.is_rect_visible(rect) {
        return RowAction::None;
    }
    let hot = resp.hovered() || btn.as_ref().is_some_and(|(_, b)| b.hovered()) || task_hits.iter().any(|(h, _)| h.hovered());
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
        let hover = task_hits.iter().find(|(h, _)| h.hovered()).and_then(|(h, _)| h.hover_pos());
        pills.paint(&p, pos2(left + dot_col, y + 7.0), hover);
    }
    for (h, url) in task_hits {
        let tip = if url == CARDS_POPUP { "Ver o card do ClickUp" } else { "Abrir card no ClickUp" };
        let rect = h.rect;
        if h.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip).clicked() {
            if url == CARDS_POPUP {
                return RowAction::Cards(rect);
            }
            return RowAction::OpenTask(url);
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

/// A collapsible, drag-reorderable group of a list (owner of PRs, stage of tasks).
struct Group<'a, T> {
    /// Identity (owner login / stage name); also what the persisted order stores.
    key: String,
    label: String,
    items: Vec<&'a T>,
    /// Selection mode: the group's check state.
    check: Option<Check>,
}

/// Shared state for drawing one list of groups.
struct GroupCtx<'a> {
    /// Distinguishes lists for animation ids.
    id: (Tab, u8),
    /// Group being held: (key, pointer offset from its header top).
    held: Option<(&'a str, f32)>,
    /// Group gliding into its slot after a drop.
    settling: Option<&'a str>,
    sel_mode: bool,
    released: bool,
    pointer: Option<Pos2>,
}

#[derive(Default)]
struct GroupEvents {
    toggled: Option<String>,
    /// (key, pointer offset) when a header starts being dragged.
    drag_start: Option<(String, f32)>,
    /// (new visible order, dropped key) when a held group is released.
    dropped: Option<(Vec<String>, String)>,
    /// Header clicked in selection mode.
    header_clicked: Option<String>,
    /// (group key, sub key) when a sub-header is clicked.
    sub_toggled: Option<(String, String)>,
}

/// Sub-grouping of a group's items: (sub key of an item, is (group key, sub key) open).
type SubGroups<'a, T> = (&'a dyn Fn(&T) -> String, &'a dyn Fn(&str, &str) -> bool);

/// Group headers (click toggles, drag reorders with a live preview and a lifted card) and,
/// for open groups, their items drawn by `row`. With `sub` (sub key of an item, is (group, sub)
/// open), items sharing a sub key (the repo of a PR; items must come sorted by it) get a
/// collapsible sub-header before them; every sub-group shows open while selecting.
fn group_list<T>(
    ui: &mut Ui,
    groups: &mut Vec<Group<'_, T>>,
    cx: &GroupCtx,
    is_open: &dyn Fn(&str) -> bool,
    sub: Option<SubGroups<'_, T>>,
    row: &mut dyn FnMut(&mut Ui, &T),
) -> GroupEvents {
    let mut ev = GroupEvents::default();
    let single = groups.len() == 1;
    let held = cx.held.filter(|_| !single);
    // The lifted group: held under the pointer, or gliding into its slot after the drop.
    let lifted = held.map(|h| h.0).or(cx.settling.filter(|_| !single));
    // While reordering, groups show collapsed so every slot has the same height.
    let reordering = lifted.is_some();
    let groups_top = ui.cursor().top();
    let ctx = ui.ctx().clone();

    // Live preview: move the held group to the slot under the pointer.
    if let (Some((key, grab_dy)), Some(pos)) = (held, cx.pointer)
        && let Some(from) = groups.iter().position(|g| g.key == key)
    {
        let g = groups.remove(from);
        let slot = ((pos.y - grab_dy - groups_top) / HEADER_H + 0.5).floor().max(0.0) as usize;
        groups.insert(slot.min(groups.len()), g);
        ctx.set_cursor_icon(CursorIcon::Grabbing);
        if cx.released {
            ev.dropped = Some((groups.iter().map(|g| g.key.clone()).collect(), key.to_owned()));
        }
    }

    let mut ghost: Option<(Rect, &str, usize)> = None;
    for g in groups.iter() {
        // Selecting: every group open, header (un)checks the group, no dragging.
        let open = single || cx.sel_mode || is_open(&g.key);
        let sense = if single || cx.sel_mode { Sense::click() } else { Sense::click_and_drag() };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), sense);

        // Slide to the new position (relative to the content, so scrolling is not animated).
        let rel = rect.top() - groups_top;
        let id = ui.scope_id().with(("group", cx.id, g.key.as_str()));
        let shown = ctx.animate_value_with_time(id, rel, if reordering { ANIM } else { 0.0 });
        let at = rect.translate(vec2(0.0, shown - rel));

        if lifted == Some(g.key.as_str()) {
            // Empty slot where the lifted group will land.
            let s = rect.shrink2(vec2(CARD_MX, 3.0));
            ui.painter().rect_filled(s, CARD_R, ACCENT.gamma_multiply(0.06));
            ui.painter().rect_stroke(s, CARD_R, Stroke::new(1.0, ACCENT.gamma_multiply(0.35)), StrokeKind::Inside);
            ghost = Some((rect, g.label.as_str(), g.items.len()));
        } else if ui.is_rect_visible(at) {
            let hover = resp.hovered() && !reordering;
            let style = HeaderStyle {
                open: open && !reordering,
                grip: hover && !single && !cx.sel_mode,
                bg: hover.then_some(CARD),
                divider: false,
                check: g.check,
            };
            paint_group_header(ui.painter(), at, &g.label, g.items.len(), style);
        }
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        if resp.clicked() && cx.sel_mode {
            ev.header_clicked = Some(g.key.clone());
        } else if resp.clicked() && !single {
            ev.toggled = Some(g.key.clone());
        }
        if resp.drag_started() && !single && !cx.sel_mode {
            let dy = cx.pointer.map_or(HEADER_H / 2.0, |p| p.y - rect.top());
            ev.drag_start = Some((g.key.clone(), dy));
        }
        if open && !reordering {
            let mut prev: Option<String> = None;
            let mut sub_open = true;
            for (i, it) in g.items.iter().enumerate() {
                if let Some((sub, sub_is_open)) = sub {
                    let k = sub(it);
                    if prev.as_ref() != Some(&k) {
                        let n = g.items[i..].iter().take_while(|x| sub(x) == k).count();
                        sub_open = cx.sel_mode || sub_is_open(&g.key, &k);
                        if sub_header(ui, &k, n, sub_open, !cx.sel_mode) {
                            ev.sub_toggled = Some((g.key.clone(), k.clone()));
                        }
                        prev = Some(k);
                    }
                }
                if sub_open {
                    row(ui, it);
                }
            }
        }
    }

    // Lifted card on top: follows the pointer while held, then glides into its slot.
    if let Some((slot, label, count)) = ghost {
        let holding = held.is_some() && !cx.released;
        let max_y = (groups.len() as f32 - 1.0) * HEADER_H;
        let target = match (held, cx.pointer) {
            (Some((_, dy)), Some(pos)) if holding => (pos.y - dy - groups_top).clamp(0.0, max_y),
            _ => slot.top() - groups_top,
        };
        let y = ctx.animate_value_with_time(ui.scope_id().with(("ghost", cx.id)), target, if holding { 0.0 } else { ANIM });
        let lift = ctx.animate_bool_with_time(ui.scope_id().with(("lift", cx.id)), holding, 0.12);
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
    ev
}

/// Repo sub-header inside an open owner group: chevron + "repo · n", indented under the owner
/// name. Returns true when clicked (only if `clickable`).
fn sub_header(ui: &mut Ui, label: &str, count: usize, open: bool, clickable: bool) -> bool {
    let sense = if clickable { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), sense);
    let clicked = clickable && resp.on_hover_cursor(CursorIcon::PointingHand).clicked();
    if !ui.is_rect_visible(rect) {
        return clicked;
    }
    let p = ui.painter();
    if clickable && ui.rect_contains_pointer(rect) {
        p.rect_filled(rect.shrink2(vec2(CARD_MX, 1.0)), CARD_R, CARD);
    }
    let cy = rect.center().y;
    if clickable {
        let c = pos2(rect.left() + PAD_X + 24.0, cy);
        let tri = if open {
            vec![c + vec2(-3.0, -1.2), c + vec2(3.0, -1.2), c + vec2(0.0, 2.2)]
        } else {
            vec![c + vec2(-1.2, -3.0), c + vec2(2.2, 0.0), c + vec2(-1.2, 3.0)]
        };
        p.add(egui::Shape::convex_polygon(tri, MUTED, Stroke::NONE));
    }
    let x = rect.left() + PAD_X + 34.0;
    let count_g = p.layout_no_wrap(format!("· {count}"), FontId::proportional(11.5), MUTED);
    let name_w = (rect.right() - x - PAD_X - count_g.size().x - 8.0).max(20.0);
    let name_g = p.layout_job(elided_job(label.to_owned(), semibold(11.5), MUTED, name_w, 1));
    let name_w = name_g.size().x;
    p.galley(pos2(x, cy - name_g.size().y / 2.0), name_g, MUTED);
    p.galley(pos2(x + name_w + 5.0, cy - count_g.size().y / 2.0), count_g, MUTED);
    clicked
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
/// Inside each group PRs are sorted by repo (A–Z), keeping their order within a repo
/// (most recently updated first).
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
    for (_, prs) in &mut groups {
        prs.sort_by_key(|p| p.repo.to_lowercase());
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
    fn stage_groups_follow_drag_then_board_order_without_stage_last() {
        let raw = |id: &str, stage: Option<&str>| {
            let fields = stage.map(|v| {
                serde_json::json!([{ "name": "Etapa", "value": v, "type_config": { "options": [
                    { "id": "a", "name": "Dev", "orderindex": 0 },
                    { "id": "b", "name": "QA", "orderindex": 1 },
                    { "id": "c", "name": "Review", "orderindex": 2 }
                ]}}])
            });
            serde_json::json!({ "id": id, "name": id, "date_updated": "0", "custom_fields": fields })
        };
        let cfg = clickup::ClickUpConfig { stage_field: "Etapa".into(), ..Default::default() };
        let raw = [raw("1", None), raw("2", Some("c")), raw("3", Some("a")), raw("4", Some("b")), raw("5", Some("a"))];
        let tasks = clickup::build_tasks(&raw, &cfg);
        let keys = |order: &[String]| -> Vec<(String, usize)> {
            group_by_stage(&tasks.items, &tasks.stages, order).into_iter().map(|(k, v)| (k, v.len())).collect()
        };
        let k = |v: &[(&str, usize)]| v.iter().map(|(a, n)| (a.to_string(), *n)).collect::<Vec<_>>();
        assert_eq!(keys(&[]), k(&[("Dev", 2), ("QA", 1), ("Review", 1), ("", 1)]));
        // A dragged order wins, still with "Sem etapa" last.
        assert_eq!(keys(&["review".into(), "".into()]), k(&[("Review", 1), ("Dev", 2), ("QA", 1), ("", 1)]));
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
            branch: String::new(),
            merged: false,
        };
        let items = vec![pr("zeta/a", 1), pr("Me/x", 2), pr("acme/b", 3), pr("zeta/c", 4), pr("me/y", 5), pr("zeta/a", 6)];
        let g = group_by_owner(&items, "me", &[]);
        let owners: Vec<&str> = g.iter().map(|(o, _)| o.as_str()).collect();
        // GitHub logins are case-insensitive: "Me" and "me" are the same (viewer) group, first.
        assert_eq!(owners, ["Me", "acme", "zeta"]);
        let nums = |i: usize| g[i].1.iter().map(|p| p.number).collect::<Vec<_>>();
        assert_eq!(nums(0), [2, 5]);
        assert_eq!(nums(2), [1, 6, 4], "sorted by repo, order inside a repo preserved");

        // Saved (dragged) order wins; unknown owners follow the default rule.
        let g = group_by_owner(&items, "me", &["zeta".to_string()]);
        let owners: Vec<&str> = g.iter().map(|(o, _)| o.as_str()).collect();
        assert_eq!(owners, ["zeta", "Me", "acme"]);
    }

    #[test]
    fn gh_tabs_label_lists_every_tab() {
        let pr = |n: u64| PullRequest {
            repo: "o/r".into(),
            number: n,
            title: String::new(),
            url: format!("u{n}"),
            author: String::new(),
            created_at: 0,
            updated_at: 0,
            is_draft: false,
            open_threads: 0,
            decision: Default::default(),
            conflict: false,
            branch: String::new(),
            merged: false,
        };
        let s = Snapshot {
            mine: vec![pr(1)],
            ready_mine: vec![pr(1)],
            review_requested: vec![pr(2)],
            threads_started: vec![pr(3)],
            ..Snapshot::default()
        };
        assert_eq!(gh_tabs_label(&s, "u1"), "aba: Meus · Prontos");
        assert_eq!(gh_tabs_label(&s, "u2"), "aba: Revisão");
        assert_eq!(gh_tabs_label(&s, "u3"), "aba: Apontamentos");
        assert_eq!(gh_tabs_label(&s, "u9"), "fora das abas");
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
