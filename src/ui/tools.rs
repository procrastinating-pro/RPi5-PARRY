//! Zakładki: Chłodzenie, Kontenery, Deinstalacja.

use eframe::egui::{self, RichText};

use super::{widgets as w, App};
use crate::config::CoolerMode;
use crate::stack::containers::{self, Action, Container};
use crate::stack::{cooler, homelab, uninstall};
use crate::task::{Fetch, FetchState};

#[derive(Default)]
pub struct ToolsState {
    containers: Fetch<Vec<Container>>,
    un: uninstall::Options,
}

pub fn cooler(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Chłodzenie Active Cooler + NVMe", "Krzywa wentylatora w config.txt i opcjonalny strażnik temperatury dysku NVMe.");
    let ctx = ui.ctx().clone();
    w::section(ui, "Tryb", |ui| {
        let m = &mut app.cfg.cooler.mode;
        ui.radio_value(m, CoolerMode::CurveAndGuard, "Krzywa NVMe + strażnik temperatury NVMe (zalecane z HAT+ i radiatorem)");
        ui.radio_value(m, CoolerMode::CurveOnly, "Tylko krzywa w config.txt (bez usługi w tle)");
        ui.radio_value(m, CoolerMode::Default, "Domyślne sterowanie Raspberry Pi");
        ui.add_space(4.0);
        ui.label(RichText::new(cooler::CURVE_BLOCK).monospace().small());
        w::hint(ui, "Strażnik podbija obroty, gdy dysk NVMe jest gorący przy chłodnym CPU (np. przy dużych zapisach przez Sambę).");
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.add_enabled(!app.tasks.busy(), w::primary("Zastosuj")).clicked() {
            let mode = app.cfg.cooler.mode;
            app.spawn_remote(&ctx, "Konfiguracja chłodzenia", move |ssh, t| cooler::apply(ssh, mode, t));
        }
        if ui.add_enabled(!app.tasks.busy(), egui::Button::new("Diagnostyka wentylatora")).clicked() {
            app.spawn_remote(&ctx, "Diagnostyka wentylatora", cooler::diagnose);
        }
    });
}

pub fn containers(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Kontenery", "Wszystkie kontenery Dockera na Raspberry Pi.");
    let ctx = ui.ctx().clone();
    if app.tools.containers.is_idle()
        && let Ok(ssh) = app.ssh() {
            app.tools.containers.start(&ctx, move || containers::list(&ssh));
        }
    if ui.button("Odśwież").clicked() {
        app.tools.containers.reset();
    }
    ui.add_space(6.0);
    let mut act: Option<(String, Action)> = None;
    app.tools.containers.with(|s| match s {
        FetchState::Idle | FetchState::Loading => {
            ui.spinner();
        }
        FetchState::Failed(e) => {
            ui.colored_label(w::ERR, e);
        }
        FetchState::Ready(list) => {
            if list.is_empty() {
                ui.label("Brak kontenerów (lub Docker nie jest zainstalowany).");
            }
            egui::Grid::new("containers").striped(true).num_columns(5).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.strong("Nazwa");
                ui.strong("Stan");
                ui.strong("Obraz");
                ui.strong("Porty");
                ui.strong("");
                ui.end_row();
                for c in list {
                    ui.label(RichText::new(&c.name).strong());
                    let color = if c.state == "running" { w::OK } else { w::WARN };
                    ui.colored_label(color, &c.status);
                    ui.label(RichText::new(&c.image).small());
                    ui.label(RichText::new(c.ports.replace(", ", "\n")).small());
                    ui.horizontal(|ui| {
                        if c.state == "running" {
                            if ui.small_button("Stop").on_hover_text("Zatrzymaj").clicked() {
                                act = Some((c.name.clone(), Action::Stop));
                            }
                            if ui.small_button("Restart").on_hover_text("Restart").clicked() {
                                act = Some((c.name.clone(), Action::Restart));
                            }
                        } else if ui.small_button("Start").on_hover_text("Uruchom").clicked() {
                            act = Some((c.name.clone(), Action::Start));
                        }
                        if ui.small_button("Logi").on_hover_text("Logi (ostatnie 300 linii)").clicked() {
                            act = Some((c.name.clone(), Action::Logs));
                        }
                    });
                    ui.end_row();
                }
            });
        }
    });
    if let Some((name, a)) = act {
        let title = match a {
            Action::Logs => format!("Logi: {name}"),
            Action::Start => format!("Uruchamianie: {name}"),
            Action::Stop => format!("Zatrzymywanie: {name}"),
            Action::Restart => format!("Restart: {name}"),
        };
        if !matches!(a, Action::Logs) {
            app.tools.containers.reset();
        }
        app.spawn_remote(&ctx, &title, move |ssh, t| containers::action(ssh, &name, a, t));
    }
}

pub fn uninstall(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Deinstalacja", "Usuwa wyłącznie elementy zainstalowane przez RPi5-PARRY.");
    let user = app.cfg.conn.user.clone();
    let hl_dir = if app.cfg.homelab.docker_dir.is_empty() { homelab::default_docker_dir(&user) } else { app.cfg.homelab.docker_dir.clone() };
    let nas = app.cfg.homelab.nas_dir.clone();
    let o = &mut app.tools.un;
    w::section(ui, "Co usunąć", |ui| {
        ui.checkbox(&mut o.homelab, format!("HomeLab – kontenery, obrazy, sieć, cron, sysctl oraz {hl_dir}"));
        ui.checkbox(&mut o.backup, "Zadanie backupu (kopie na dysku USB pozostają)");
        ui.checkbox(&mut o.disable_userns, "Wyłącz Docker userns-remap");
        ui.add_space(6.0);
        ui.checkbox(&mut o.delete_nas, RichText::new(format!("USUŃ PLIKI NAS ({nas})")).color(w::ERR));
        w::hint(ui, "Pozostałe obrazy i wolumeny Dockera (spoza tych stosów) nie są usuwane.");
    });
    ui.add_space(8.0);
    let any = o.homelab || o.backup || o.disable_userns || o.delete_nas;
    if ui.add_enabled(any && !app.tasks.busy(), w::danger("Odinstaluj")).clicked() {
        let opts = app.tools.un.clone();
        let (require, extra) = if opts.delete_nas {
            ("USUN_DANE", format!("\n\nPliki w {nas} zostaną BEZPOWROTNIE usunięte!"))
        } else {
            ("TAK", String::new())
        };
        app.ask("Odinstalować?", &format!("Wybrane składniki zostaną usunięte z Raspberry Pi.{extra}"), Some(require), move |app, ctx| {
            app.tools.containers.reset();
            app.spawn_remote(ctx, "Deinstalacja", move |ssh, t| uninstall::run(ssh, &opts, &hl_dir, &nas, t));
        });
    }
}
