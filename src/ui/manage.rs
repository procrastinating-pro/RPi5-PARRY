//! Zakładki: Połączenie, Pulpit (statystyki na żywo), Docker.

use eframe::egui::{self, RichText};
use std::time::{Duration, Instant};

use super::{widgets as w, App};
use crate::remote::stats::{self, Stats};
use crate::stack::system;
use crate::task::{Fetch, FetchState};
use crate::util::human_bytes;

pub struct ManageState {
    stats: Fetch<Stats>,
    last_poll: Option<Instant>,
    live: bool,
}

impl Default for ManageState {
    fn default() -> Self {
        Self { stats: Fetch::default(), last_poll: None, live: true }
    }
}

pub fn connection(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Połączenie z Raspberry Pi", "Zarządzanie odbywa się przez SSH z użyciem Twojego klucza (ssh-agent / ~/.ssh).");
    w::section(ui, "Dane połączenia", |ui| {
        let c = &mut app.cfg.conn;
        w::grid(ui, "conn", |ui| {
            w::text_row(ui, "Adres (IP lub nazwa)", &mut c.host);
            w::port_row(ui, "Port SSH", &mut c.port);
            w::text_row(ui, "Użytkownik", &mut c.user);
            w::text_row(ui, "Plik klucza (opcjonalnie)", &mut c.identity_file);
        });
        w::hint(ui, "Użytkownik musi mieć sudo bez hasła – tak jest domyślnie w Raspberry Pi OS i po personalizacji z tej aplikacji.");
    });
    ui.add_space(8.0);
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        if ui.button("Testuj połączenie").clicked() {
            app.spawn_remote(&ctx, "Test połączenia", system::test_connection);
        }
        if ui.button("Zapomnij klucz hosta").on_hover_text("Po ponownym nagraniu systemu Pi ma nowy klucz SSH – usuń stary z ~/.ssh/known_hosts").clicked() {
            match app.ssh() {
                Ok(ssh) => app.spawn(&ctx, "Usuwanie starego klucza hosta", move |t| {
                    t.log(ssh.forget_host_key()?);
                    Ok(())
                }),
                Err(e) => app.ask_info("Błąd", &format!("{e:#}")),
            }
        }
    });
}

pub fn dashboard(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Pulpit", "Stan Raspberry Pi odświeżany co 3 sekundy.");
    let ctx = ui.ctx().clone();
    let ssh = app.ssh();
    let st = &mut app.manage;

    ui.checkbox(&mut st.live, "Odświeżaj na żywo");
    let due = st.last_poll.is_none_or(|t| t.elapsed() > Duration::from_secs(3));
    if st.live && due && !st.stats.is_loading()
        && let Ok(ssh) = ssh {
            st.last_poll = Some(Instant::now());
            st.stats.start(&ctx, move || stats::fetch(&ssh));
        }
    if st.live {
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    let mut shown = false;
    st.stats.with(|s| match s {
        FetchState::Idle => {
            ui.label("Brak danych – sprawdź zakładkę Połączenie.");
        }
        FetchState::Loading => {
            ui.spinner();
        }
        FetchState::Failed(e) => {
            ui.colored_label(w::ERR, format!("Brak połączenia: {e}"));
        }
        FetchState::Ready(s) => {
            shown = true;
            stats_view(ui, s);
        }
    });
    let _ = shown;

    ui.add_space(10.0);
    w::section(ui, "Akcje systemowe", |ui| {
        ui.horizontal(|ui| {
            if ui.button("Aktualizuj system").clicked() {
                app.spawn_remote(&ctx, "Aktualizacja systemu", system::update_system);
            }
            if ui.button("Restart").clicked() {
                app.ask("Restart Raspberry Pi?", "Wszystkie usługi zostaną na chwilę przerwane.", None, |app, ctx| {
                    app.spawn_remote(ctx, "Restart Raspberry Pi", |ssh, t| system::power(ssh, true, t));
                });
            }
            if ui.button("Wyłącz").clicked() {
                app.ask("Wyłączyć Raspberry Pi?", "Ponowne uruchomienie będzie wymagało fizycznego dostępu (odłączenie zasilania).", None, |app, ctx| {
                    app.spawn_remote(ctx, "Wyłączanie Raspberry Pi", |ssh, t| system::power(ssh, false, t));
                });
            }
        });
    });
}

fn stats_view(ui: &mut egui::Ui, s: &Stats) {
    w::section(ui, &format!("{}  ·  {}", s.hostname, s.os), |ui| {
        let up = s.uptime_s;
        w::hint(ui, &format!("Jądro {}  ·  działa {}d {}h {}m", s.kernel, up / 86400, (up % 86400) / 3600, (up % 3600) / 60));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            temp_tile(ui, "CPU", s.cpu_temp);
            temp_tile(ui, "NVMe", s.nvme_temp);
            let fan = match (s.fan_rpm, s.fan_pwm) {
                (Some(r), Some(p)) => format!("{r} RPM · {}%", p * 100 / 255),
                (Some(r), None) => format!("{r} RPM"),
                _ => "—".into(),
            };
            tile(ui, "Wentylator", fan, None);
            tile(ui, "Obciążenie", format!("{:.2}", s.load1), None);
            let thr = stats::throttled_text(&s.throttled);
            let color = if thr == "OK" { w::OK } else { w::WARN };
            tile(ui, "Zasilanie", thr, Some(color));
        });
        ui.add_space(8.0);
        w::grid(ui, "meters", |ui| {
            w::meter(ui, "CPU", s.cpu_pct / 100.0, format!("{:.0}%", s.cpu_pct));
            let used = s.mem_total_kb.saturating_sub(s.mem_avail_kb);
            let frac = if s.mem_total_kb > 0 { used as f32 / s.mem_total_kb as f32 } else { 0.0 };
            w::meter(ui, "RAM", frac, format!("{} / {}", human_bytes(used * 1024), human_bytes(s.mem_total_kb * 1024)));
            if s.root_total > 0 {
                w::meter(ui, "Dysk systemowy", s.root_used as f32 / s.root_total as f32, format!("{} / {}", human_bytes(s.root_used), human_bytes(s.root_total)));
            }
            if s.nas_total > 0 && s.nas_total != s.root_total {
                w::meter(ui, "NAS (/srv/nas)", s.nas_used as f32 / s.nas_total as f32, format!("{} / {}", human_bytes(s.nas_used), human_bytes(s.nas_total)));
            }
        });
        ui.add_space(6.0);
        match &s.docker {
            Some(v) => ui.label(format!("Docker {v}  ·  kontenery: {} działa / {} łącznie", s.containers_running, s.containers_total)),
            None => ui.label(RichText::new("Docker nie jest zainstalowany").weak()),
        };
        if !s.backup_last.is_empty() {
            ui.label(format!("Ostatni backup: {}", s.backup_last));
        }
    });
}

fn tile(ui: &mut egui::Ui, label: &str, value: String, color: Option<egui::Color32>) {
    use super::theme;
    let color = color.unwrap_or(theme::CYAN);
    let r = egui::Frame::new()
        .fill(theme::INPUT)
        .stroke(egui::Stroke::new(1.0, theme::alpha(color, 120)))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(120.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(label.to_uppercase()).small().color(theme::DIM));
                ui.label(RichText::new(value).monospace().size(19.0).strong().color(color));
            });
        });
    theme::hud_corners(ui.painter(), r.response.rect, color, 6.0);
}

fn temp_tile(ui: &mut egui::Ui, label: &str, t: Option<f32>) {
    match t {
        Some(v) => tile(ui, label, format!("{v:.1}°C"), Some(w::temp_color(v))),
        None => tile(ui, label, "—".into(), None),
    }
}

pub fn docker(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Docker i automatyczne utrzymanie", "Instaluje Docker Engine + Compose v2 z oficjalnego repozytorium oraz narzędzia potrzebne do backupu.");
    let ctx = ui.ctx().clone();
    w::section(ui, "Instalacja", |ui| {
        ui.checkbox(&mut app.cfg.docker.maintenance_cron, "Codzienne automatyczne aktualizacje systemu o 05:00");
        w::hint(ui, "Harmonogram nocny: 03:00 backup → 03:30 listy Pi-hole → 04:00 Watchtower → 05:00 aktualizacja systemu.");
        w::hint(ui, "Konfiguracja /etc/docker/daemon.json jest scalana, a nie nadpisywana (userns-remap zostaje zachowany).");
        ui.add_space(6.0);
        let maint = app.cfg.docker.maintenance_cron;
        if ui.add_enabled(!app.tasks.busy(), w::primary("Zainstaluj Dockera")).clicked() {
            app.spawn_remote(&ctx, "Instalacja Dockera", move |ssh, t| system::install_docker(ssh, maint, t));
        }
    });
}
