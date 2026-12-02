//! Okno aplikacji: nawigacja, panel logu zadań, okna potwierdzeń.

mod backup_tab;
mod charts;
mod demo;
mod imager_tab;
mod manage;
mod services;
mod theme;
mod tools;
mod widgets;

use eframe::egui;
use std::time::{Duration, Instant};

use crate::config::AppConfig;
use crate::remote::Ssh;
use crate::task::{TaskCtx, TaskRunner, TaskState};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Imager,
    Connection,
    Dashboard,
    Docker,
    Homelab,
    Pihole,
    Backup,
    Cooler,
    Containers,
    Scanner,
    Uninstall,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Imager => "Nagraj system",
            Tab::Connection => "Połączenie",
            Tab::Dashboard => "Pulpit",
            Tab::Docker => "Docker",
            Tab::Homelab => "HomeLab & NAS",
            Tab::Pihole => "Listy Pi-hole",
            Tab::Backup => "Backup",
            Tab::Cooler => "Chłodzenie",
            Tab::Containers => "Kontenery",
            Tab::Scanner => "Skaner sieci",
            Tab::Uninstall => "Deinstalacja",
        }
    }
}

const SECTIONS: &[(&str, &[Tab])] = &[
    ("PRZYGOTOWANIE", &[Tab::Imager, Tab::Connection]),
    ("RASPBERRY PI", &[Tab::Dashboard, Tab::Docker, Tab::Homelab, Tab::Pihole, Tab::Backup]),
    ("NARZĘDZIA", &[Tab::Cooler, Tab::Containers, Tab::Scanner, Tab::Uninstall]),
];

type ConfirmAction = Box<dyn FnOnce(&mut App, &egui::Context)>;

struct Confirm {
    title: String,
    text: String,
    require: Option<String>,
    input: String,
    action: Option<ConfirmAction>,
}

pub struct App {
    pub cfg: AppConfig,
    last_saved: String,
    last_save_check: Instant,
    pub tab: Tab,
    pub tasks: TaskRunner,
    confirm: Option<Confirm>,
    pub imager: imager_tab::ImagerState,
    pub manage: manage::ManageState,
    pub services: services::ServicesState,
    pub backup: backup_tab::BackupState,
    pub tools: tools::ToolsState,
    demo: Option<demo::Demo>,
}

pub fn run() -> eframe::Result {
    let size = if std::env::var_os("RPI5_PARRY_SCREENSHOTS").is_some() { [1280.0, 1040.0] } else { [1180.0, 820.0] };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RPi5-PARRY")
            .with_inner_size(size)
            .with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RPi5-PARRY",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx);
            let mut app = App::new();
            if app.demo.is_some() {
                demo::setup(&mut app, &cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
}

impl App {
    fn new() -> Self {
        let demo = demo::Demo::from_env();
        let cfg = if demo.is_some() { demo::config() } else { AppConfig::load() };
        let last_saved = cfg.to_json();
        Self {
            cfg,
            last_saved,
            last_save_check: Instant::now(),
            tab: Tab::Imager,
            tasks: TaskRunner::default(),
            confirm: None,
            imager: Default::default(),
            manage: Default::default(),
            services: Default::default(),
            backup: Default::default(),
            tools: Default::default(),
            demo,
        }
    }

    pub fn ssh(&self) -> anyhow::Result<Ssh> {
        if self.demo.is_some() {
            anyhow::bail!("tryb zrzutów ekranu – bez połączenia z Pi");
        }
        Ssh::from_settings(&self.cfg.conn)
    }

    /// Zadanie z logiem w dolnym panelu.
    pub fn spawn<F>(&mut self, ctx: &egui::Context, title: &str, f: F)
    where
        F: FnOnce(&TaskCtx) -> anyhow::Result<()> + Send + 'static,
    {
        self.save_now();
        if !self.tasks.spawn(ctx, title, f) {
            self.ask_info("Trwa inne zadanie", "Poczekaj, aż bieżące zadanie się zakończy.");
        }
    }

    /// Zadanie wykonywane na Pi przez SSH.
    pub fn spawn_remote<F>(&mut self, ctx: &egui::Context, title: &str, f: F)
    where
        F: FnOnce(&Ssh, &TaskCtx) -> anyhow::Result<()> + Send + 'static,
    {
        match self.ssh() {
            Ok(ssh) => self.spawn(ctx, title, move |t| {
                t.log(format!("Połączenie: {}@{}:{}", ssh.user, ssh.host, ssh.port));
                f(&ssh, t)
            }),
            Err(e) => self.ask_info("Brak połączenia", &format!("{e:#}")),
        }
    }

    pub fn ask<F>(&mut self, title: &str, text: &str, require: Option<&str>, action: F)
    where
        F: FnOnce(&mut App, &egui::Context) + 'static,
    {
        self.confirm = Some(Confirm {
            title: title.into(),
            text: text.into(),
            require: require.map(str::to_string),
            input: String::new(),
            action: Some(Box::new(action)),
        });
    }

    pub fn ask_info(&mut self, title: &str, text: &str) {
        self.confirm = Some(Confirm { title: title.into(), text: text.into(), require: None, input: String::new(), action: None });
    }

    fn save_now(&mut self) {
        if self.demo.is_some() {
            return;
        }
        let j = self.cfg.to_json();
        if j != self.last_saved && AppConfig::save_json(&j).is_ok() {
            self.last_saved = j;
        }
    }

    fn nav(&mut self, ui: &mut egui::Ui) {
        use egui::RichText;
        ui.add_space(12.0);
        theme::glitch_text(ui, "RPI5::PARRY", 22.0, theme::CYAN);
        ui.label(RichText::new("NETRUNNER CONSOLE // HOMELAB").small().color(theme::MAGENTA));
        ui.add_space(4.0);
        let mut n = 0;
        for (section, tabs) in SECTIONS {
            ui.add_space(12.0);
            ui.label(RichText::new(format!("[ {section} ]")).small().strong().color(theme::DIM));
            ui.add_space(2.0);
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                for t in *tabs {
                    n += 1;
                    let sel = self.tab == *t;
                    let color = if sel { egui::Color32::WHITE } else { theme::TEXT };
                    let text = RichText::new(format!("{n:02}  {}", t.label().to_uppercase())).monospace().size(13.0).color(color);
                    let r = ui.add(egui::Button::selectable(sel, text).min_size(egui::vec2(0.0, 28.0)));
                    if sel {
                        let rect = r.rect;
                        ui.painter().rect_filled(
                            egui::Rect::from_min_max(rect.left_top(), egui::pos2(rect.left() + 3.0, rect.bottom())),
                            0.0,
                            theme::CYAN,
                        );
                    }
                    if r.clicked() {
                        self.tab = *t;
                    }
                }
            });
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("BUILD v{}", env!("CARGO_PKG_VERSION"))).small().color(theme::DIM));
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        use egui::RichText;
        ui.horizontal(|ui| {
            ui.label(RichText::new("SYS://RPI5-PARRY").monospace().color(theme::MAGENTA).strong());
            ui.label(RichText::new("|").color(theme::DIM));
            let c = &self.cfg.conn;
            ui.label(RichText::new(format!("LINK {}@{}:{}", c.user, c.host, c.port)).monospace().color(theme::CYAN));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (txt, color) = match self.tasks.current.as_ref().map(|t| t.state()) {
                    Some(TaskState::Running) => ("[ RUNNING ]", theme::YELLOW),
                    Some(TaskState::Failed(_)) => ("[ FAULT ]", theme::RED),
                    Some(TaskState::Ok) => ("[ DONE ]", theme::GREEN),
                    None => ("[ IDLE ]", theme::DIM),
                };
                ui.label(RichText::new(txt).monospace().strong().color(color));
                // pulsująca „dioda”
                let t = ui.input(|i| i.time);
                let pulse = ((t * 2.0).sin() * 0.5 + 0.5) as f32;
                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 0.0, theme::alpha(color, (90.0 + 165.0 * pulse) as u8));
            });
        });
        ui.ctx().request_repaint_after(Duration::from_millis(120));
    }

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        use egui::RichText;
        ui.add_space(4.0);
        let Some(task) = &self.tasks.current else {
            ui.label(RichText::new("> terminal gotowy_").monospace().color(theme::GREEN));
            return;
        };
        let state = task.state();
        let lines = task.lines();
        ui.horizontal(|ui| {
            match &state {
                TaskState::Running => {
                    ui.spinner();
                }
                TaskState::Ok => {
                    ui.label(RichText::new("[ OK ]").monospace().strong().color(theme::GREEN));
                }
                TaskState::Failed(_) => {
                    ui.label(RichText::new("[ BŁĄD ]").monospace().strong().color(theme::RED));
                }
            }
            ui.label(RichText::new(task.title.to_uppercase()).monospace().strong().color(theme::CYAN));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("KOPIUJ LOG").clicked() {
                    ui.ctx().copy_text(lines.join("\n"));
                }
            });
        });
        if let Some((frac, label)) = task.progress() {
            ui.add(
                egui::ProgressBar::new(frac)
                    .text(RichText::new(label).monospace().color(egui::Color32::WHITE))
                    .fill(theme::alpha(theme::MAGENTA, 190))
                    .corner_radius(0)
                    .show_percentage()
                    .animate(true),
            );
        }
        if let TaskState::Failed(msg) = &state {
            ui.colored_label(theme::RED, msg);
        }
        egui::Frame::new().fill(theme::INPUT).stroke(egui::Stroke::new(1.0, theme::alpha(theme::GREEN, 60))).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            let row_h = 15.0;
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show_rows(ui, row_h, lines.len(), |ui, range| {
                for l in &lines[range] {
                    let t = l.trim_start();
                    let color = if t.starts_with("!!") || t.starts_with("[!]") || t.contains("BŁĄD") {
                        if t.starts_with("[!]") { theme::YELLOW } else { theme::RED }
                    } else if t.starts_with("[+]") || t.starts_with("==") || t.contains(": OK") {
                        theme::GREEN
                    } else if t.starts_with(">>") || t.starts_with("[*]") || t.starts_with("──") {
                        theme::CYAN
                    } else {
                        theme::alpha(theme::GREEN, 200)
                    };
                    ui.label(RichText::new(l).monospace().size(12.0).color(color));
                }
            });
        });
    }

    fn confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(c) = &mut self.confirm else { return };
        let mut close = false;
        let mut run = false;
        egui::Modal::new(egui::Id::unique("rpi5-parry-confirm")).show(ctx, |ui| {
            ui.set_max_width(480.0);
            theme::glitch_text(ui, &c.title.to_uppercase(), 18.0, theme::MAGENTA);
            ui.add_space(6.0);
            ui.label(&c.text);
            if let Some(req) = &c.require {
                ui.add_space(6.0);
                ui.label(format!("Aby potwierdzić, wpisz: {req}"));
                ui.add(egui::TextEdit::singleline(&mut c.input).text_color(theme::YELLOW));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if c.action.is_some() {
                    let allowed = c.require.as_ref().is_none_or(|r| r == &c.input);
                    if ui.add_enabled(allowed, widgets::primary("Wykonaj")).clicked() {
                        run = true;
                    }
                    if ui.button("Anuluj").clicked() {
                        close = true;
                    }
                } else if ui.button("OK").clicked() {
                    close = true;
                }
            });
        });
        if run {
            if let Some(mut c) = self.confirm.take()
                && let Some(a) = c.action.take() {
                    a(self, ctx);
                }
        } else if close {
            self.confirm = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        let edge = egui::Stroke::new(1.0, theme::alpha(theme::CYAN, 90));
        egui::Panel::top("status")
            .exact_size(30.0)
            .frame(egui::Frame::new().fill(theme::PANEL).stroke(edge).inner_margin(egui::Margin::symmetric(10, 5)))
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(230.0)
            .frame(egui::Frame::new().fill(theme::PANEL).stroke(edge).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(ui, |ui| self.nav(ui));
        egui::Panel::bottom("log")
            .resizable(true)
            .default_size(if self.demo.is_some() { 120.0 } else { 220.0 })
            .min_size(90.0)
            .frame(egui::Frame::new().fill(theme::PANEL).stroke(edge).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(ui, |ui| self.log_panel(ui));
        egui::CentralPanel::default_margins().frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::same(16))).show(ui, |ui| {
            theme::grid_background(ui.painter(), ui.max_rect());
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(980.0));
                match self.tab {
                    Tab::Imager => imager_tab::show(self, ui),
                    Tab::Connection => manage::connection(self, ui),
                    Tab::Dashboard => manage::dashboard(self, ui),
                    Tab::Docker => manage::docker(self, ui),
                    Tab::Homelab => services::homelab(self, ui),
                    Tab::Pihole => services::pihole(self, ui),
                    Tab::Backup => backup_tab::show(self, ui),
                    Tab::Cooler => tools::cooler(self, ui),
                    Tab::Containers => tools::containers(self, ui),
                    Tab::Scanner => tools::scanner(self, ui),
                    Tab::Uninstall => tools::uninstall(self, ui),
                }
            });
        });
        self.confirm_modal(&ctx);
        theme::scanlines(&ctx);
        if self.demo.is_some() {
            demo::step(self, &ctx);
        }

        if self.last_save_check.elapsed() > Duration::from_secs(2) {
            self.last_save_check = Instant::now();
            self.save_now();
        }
    }
}
