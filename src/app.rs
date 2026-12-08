//! UI: flyout panel (GitHub Primer dark look), settings screen and window behavior (R5–R10).

use crate::config::Config;
use crate::model::{Command, Event, PullRequest, RepoInfo, Snapshot};
use crate::platform;
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Frame, Key, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, TextStyle, TextWrapMode, Ui, Vec2, ViewportCommand, pos2, text::LayoutJob, vec2,
};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

/// Logical points.
pub const PANEL_SIZE: [f32; 2] = [380.0, 560.0];

// Primer dark palette (R10).
const CANVAS: Color32 = Color32::from_rgb(0x0d, 0x11, 0x17);
const SURFACE: Color32 = Color32::from_rgb(0x16, 0x1b, 0x22);
const BORDER: Color32 = Color32::from_rgb(0x30, 0x36, 0x3d);
const BORDER_MUTED: Color32 = Color32::from_rgb(0x21, 0x26, 0x2d);
const TEXT: Color32 = Color32::from_rgb(0xe6, 0xed, 0xf3);
const MUTED: Color32 = Color32::from_rgb(0x7d, 0x85, 0x90);
const ACCENT: Color32 = Color32::from_rgb(0x44, 0x93, 0xf8);
const OPEN: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
const ATTENTION: Color32 = Color32::from_rgb(0xd2, 0x99, 0x22);
const DANGER: Color32 = Color32::from_rgb(0xf8, 0x51, 0x49);
/// Primer "underlineNav" active indicator.
const TAB_ACTIVE: Color32 = Color32::from_rgb(0xf7, 0x81, 0x66);
/// Primer primary button.
const BTN_PRIMARY: Color32 = Color32::from_rgb(0x23, 0x86, 0x36);

const SEMIBOLD: &str = "semibold";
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

struct Settings {
    draft: Config,
    search: String,
    save_error: Option<String>,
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
    ) -> Self {
        setup_style(&cc.egui_ctx);
        setup_fonts(&cc.egui_ctx);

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
            first_frame: true,
            prev_focused: None,
            prev_minimized: None,
        };
        if app.config.repos.is_empty() {
            app.open_settings();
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
        self.settings = Some(Settings { draft: self.config.clone(), search: String::new(), save_error: None });
        if self.repos.is_none() && !self.repos_loading {
            self.load_repos();
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.ev_rx.try_recv() {
            match ev {
                Event::Loading => self.loading = true,
                Event::Snapshot(s) => {
                    self.snapshot = Some(s);
                    self.loading = false;
                    self.error = None;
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

    /// Place the panel near the cursor (the taskbar icon), inside the work area.
    fn reposition(&self, ctx: &egui::Context) {
        let Some(cursor) = platform::cursor_pos() else { return };
        let Some(work) = platform::work_area_at(cursor.0, cursor.1) else { return };
        let ppp = ctx.pixels_per_point();
        if !(ppp.is_finite() && ppp > 0.0) {
            return;
        }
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
            ui.label(RichText::new("Pull requests").font(semibold(15.0)).color(TEXT));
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
        ui.label(RichText::new(status).size(12.0).color(MUTED));

        if self.settings.is_none() {
            ui.add_space(4.0);
            let counts = self.snapshot.as_ref().map(|s| {
                [s.mine.len(), s.review_requested.len(), s.with_threads.len()]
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

        let (items, show_threads, empty_hint) = match self.tab {
            Tab::Mine => (&snap.mine, false, "Você não tem PRs abertos."),
            Tab::Review => (&snap.review_requested, false, "Nenhuma revisão pendente."),
            Tab::Threads => (&snap.with_threads, true, "Nenhum apontamento em aberto."),
        };

        let mut clicked: Option<String> = None;
        if items.is_empty() {
            centered(ui, |ui| {
                ui.label(RichText::new("Nada por aqui").size(14.0).color(TEXT));
                ui.label(RichText::new(empty_hint).size(12.0).color(MUTED));
            });
        } else {
            let now = unix_now();
            ScrollArea::vertical().id_salt(self.tab).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let n = items.len();
                for (i, pr) in items.iter().enumerate() {
                    if pr_row(ui, pr, show_threads, now, i + 1 < n).clicked() {
                        clicked = Some(pr.url.clone());
                    }
                }
            });
        }

        if retry {
            self.error = None;
            self.refresh();
        }
        if let Some(url) = clicked
            && let Err(e) = platform::open_url(&url)
        {
            let t = ui.input(|i| i.time);
            self.notice = Some((e, t + 5.0));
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
            Frame::new()
                .inner_margin(Margin { left: PAD_X as i8, right: PAD_X as i8, top: 10, bottom: 6 })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Repositórios").font(semibold(13.0)).color(TEXT));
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
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();

        let (focused, minimized) = ctx.input(|i| {
            let v = i.viewport();
            (v.focused, v.minimized)
        });

        if self.first_frame {
            self.first_frame = false;
            platform::round_corners();
            self.reposition(ctx);
        }
        // Restored by clicking the taskbar button.
        if self.prev_minimized == Some(true) && minimized == Some(false) {
            self.reposition(ctx);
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
        self.prev_focused = focused;
        self.prev_minimized = minimized;
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0, CANVAS);

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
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
            egui::CentralPanel::no_frame().show(ui, |ui| self.list_ui(ui));
        }

        // Transient notice (e.g. browser failed to open).
        let now = ui.input(|i| i.time);
        if let Some((msg, until)) = &self.notice {
            if now >= *until {
                self.notice = None;
            } else {
                let p = ui.painter();
                let galley = p.layout(msg.clone(), FontId::proportional(12.0), DANGER, full.width() - 2.0 * PAD_X);
                let h = galley.size().y + 12.0;
                let r = Rect::from_min_max(pos2(full.left(), full.bottom() - h), full.right_bottom());
                p.rect_filled(r, 0, SURFACE);
                p.hline(r.x_range(), r.top(), Stroke::new(1.0, BORDER));
                p.galley(pos2(r.left() + PAD_X, r.top() + 6.0), galley, DANGER);
                ui.ctx().request_repaint_after(Duration::from_secs_f64((*until - now).max(0.1)));
            }
        }

        // 1px window border (borderless window).
        ui.painter().rect_stroke(full, 0, Stroke::new(1.0, BORDER), StrokeKind::Inside);

        // Keep "Atualizado há X min" fresh while visible.
        ui.ctx().request_repaint_after(Duration::from_secs(30));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        CANVAS.to_normalized_gamma_f32()
    }
}

// ---------------------------------------------------------------------- style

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

    v.panel_fill = CANVAS;
    v.window_fill = SURFACE;
    v.window_stroke = border;
    v.window_corner_radius = r;
    v.menu_corner_radius = r;
    v.extreme_bg_color = CANVAS;
    v.text_edit_bg_color = Some(CANVAS);
    v.faint_bg_color = SURFACE;
    v.weak_text_color = Some(MUTED);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = ATTENTION;
    v.error_fg_color = DANGER;
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x44, 0x93, 0xf8, 70);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.interact_cursor = Some(CursorIcon::PointingHand);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CANVAS;
    w.noninteractive.weak_bg_fill = CANVAS;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_MUTED);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = SURFACE;
    w.inactive.weak_bg_fill = SURFACE;
    w.inactive.bg_stroke = border;
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = BORDER_MUTED;
    w.hovered.weak_bg_fill = BORDER_MUTED;
    w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x48, 0x4f, 0x58));
    w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.corner_radius = r;

    w.active.bg_fill = BORDER;
    w.active.weak_bg_fill = BORDER;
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
        p.rect_filled(pill, 9, BORDER);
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
        let r = Rect::from_min_max(pos2(rect.left() - 2.0, rect.bottom() - 2.0), pos2(rect.right() + 2.0, rect.bottom()));
        p.rect_filled(r, 1, col);
    }
    resp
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

/// One PR item: status dot + `owner/repo #n` + age, then title (max 2 rows), optional threads badge.
fn pr_row(ui: &mut Ui, pr: &PullRequest, show_threads: bool, now: i64, separator: bool) -> egui::Response {
    let p = ui.painter().clone();
    let width = ui.available_width();
    let (pad_y, dot_col) = (10.0, 16.0);
    let text_x = PAD_X + dot_col;
    let small = FontId::proportional(12.0);

    let time_g = p.layout_no_wrap(relative_time(now, pr.updated_at), small.clone(), MUTED);
    let meta_w = (width - text_x - PAD_X - time_g.size().x - 8.0).max(20.0);
    let meta_g = p.layout_job(elided_job(format!("{} #{}", pr.repo, pr.number), small, MUTED, meta_w, 1));
    let title_w = (width - text_x - PAD_X).max(20.0);
    let title_g = p.layout_job(elided_job(pr.title.clone(), FontId::proportional(14.0), TEXT, title_w, 2));
    let badge_g = (show_threads && pr.open_threads > 0)
        .then(|| p.layout_no_wrap(threads_label(pr.open_threads), FontId::proportional(11.5), ATTENTION));

    let meta_h = meta_g.size().y.max(time_g.size().y);
    let badge_h = badge_g.as_ref().map_or(0.0, |g| g.size().y + 4.0 + 6.0);
    let h = pad_y + meta_h + 3.0 + title_g.size().y + badge_h + pad_y;

    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    if resp.hovered() {
        p.rect_filled(rect, 0, SURFACE);
    }

    let mut y = rect.top() + pad_y;
    let dot_color = if pr.is_draft { MUTED } else { OPEN };
    p.circle_filled(pos2(rect.left() + PAD_X + 4.0, y + meta_h / 2.0), 4.0, dot_color);
    p.galley(pos2(rect.left() + text_x, y), meta_g, MUTED);
    p.galley(pos2(rect.right() - PAD_X - time_g.size().x, y), time_g, MUTED);
    y += meta_h + 3.0;

    let title_h = title_g.size().y;
    p.galley(pos2(rect.left() + text_x, y), title_g, TEXT);
    y += title_h;

    if let Some(g) = badge_g {
        y += 6.0;
        let pill = Rect::from_min_size(pos2(rect.left() + text_x, y), g.size() + vec2(14.0, 4.0));
        p.rect_filled(pill, 10, Color32::from_rgba_unmultiplied(0xd2, 0x99, 0x22, 26));
        p.rect_stroke(pill, 10, Stroke::new(1.0, ATTENTION.gamma_multiply(0.6)), StrokeKind::Inside);
        p.galley(pill.min + vec2(7.0, 2.0), g, ATTENTION);
    }

    if separator {
        p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, BORDER_MUTED));
    }
    let tooltip = if pr.is_draft { format!("{} (rascunho)", pr.title) } else { pr.title.clone() };
    resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text_at_pointer(tooltip)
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
