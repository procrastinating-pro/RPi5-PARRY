//! Zakładki: Chłodzenie, Kontenery, Deinstalacja.

use eframe::egui::{self, RichText};

use super::{widgets as w, App};
use crate::config::CoolerMode;
use crate::stack::containers::{self, Action, Container};
use crate::stack::{cooler, homelab, scanner, uninstall};
use crate::task::{Fetch, FetchState};

#[derive(Default)]
pub struct ToolsState {
    containers: Fetch<Vec<Container>>,
    un: uninstall::Options,
    scan: Fetch<scanner::Status>,
    scan_delete_reports: bool,
    scan_launch: Option<Result<String, String>>,
}

pub fn scanner(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Skaner sieci NETRUNNER", "Asynchroniczny skaner LAN (TUI) działający na Raspberry Pi – urządzenia, porty, producenci, ostrzeżenia.");
    let ctx = ui.ctx().clone();
    let ssh = app.ssh();
    let busy = app.tasks.busy();

    w::section(ui, "O skanerze", |ui| {
        ui.label("Raspberry Pi działa 24/7 w Twojej sieci, więc jest dobrym miejscem na skaner: wykrywa urządzenia w LAN, skanuje porty TCP, rozpoznaje producentów (MAC/OUI) i usługi, ostrzega przed ryzykownymi usługami, prowadzi ewidencję i porównuje skany w czasie.");
        ui.hyperlink_to("Kod źródłowy: netrunner-async-scanner (MIT)", scanner::REPO_WEB);
        w::warn(ui, "Skanuj wyłącznie sieci, które są Twoje lub na których masz zgodę właściciela.");
    });
    ui.add_space(8.0);

    // stan odświeżany po zakończeniu zadania (instalacja/deinstalacja resetują go)
    if app.tools.scan.is_idle()
        && !busy
        && let Some(s) = ssh.as_ref().ok().cloned()
    {
        app.tools.scan.start(&ctx, move || scanner::status(&s));
    }
    let mut installed = false;
    w::section(ui, "Stan na Pi", |ui| {
        app.tools.scan.with(|st| match st {
            FetchState::Idle | FetchState::Loading => {
                ui.spinner();
            }
            FetchState::Failed(e) => {
                ui.colored_label(w::ERR, format!("Brak połączenia: {e}"));
            }
            FetchState::Ready(s) => {
                installed = s.installed;
                w::grid(ui, "scan-status", |ui| {
                    ui.label("Skaner");
                    if s.installed {
                        ui.colored_label(w::OK, "zainstalowany");
                    } else {
                        ui.colored_label(w::WARN, "niezainstalowany");
                    }
                    ui.end_row();
                    ui.label("Wersja (commit)");
                    let short = if s.commit.len() > 12 { &s.commit[..12] } else { s.commit.as_str() };
                    ui.label(RichText::new(if short.is_empty() { "—" } else { short }).monospace());
                    ui.end_row();
                    ui.label("Rust na Pi");
                    ui.label(if s.rustc.is_empty() { "brak" } else { s.rustc.as_str() });
                    ui.end_row();
                    ui.label("Raporty skanów");
                    ui.label(format!("{}  (~/netrunner/reports)", s.reports));
                    ui.end_row();
                });
            }
        });
        if ui.add_enabled(!app.tools.scan.is_loading(), egui::Button::new("Odśwież")).clicked() {
            app.tools.scan.reset();
        }
    });
    ui.add_space(8.0);

    w::section(ui, "Uruchomienie", |ui| {
        match &ssh {
            Ok(s) => {
                let argv = s.interactive_argv(scanner::REMOTE_LAUNCH);
                ui.horizontal(|ui| {
                    if ui.add_enabled(installed, w::primary("Otwórz skaner w terminalu")).clicked() {
                        app.tools.scan_launch = Some(crate::terminal::open(&argv).map_err(|e| format!("{e:#}")));
                    }
                    if ui.button("Kopiuj polecenie").clicked() {
                        ui.ctx().copy_text(crate::terminal::shell_line(&argv));
                    }
                });
                match &app.tools.scan_launch {
                    Some(Ok(t)) => w::hint(ui, &format!("Otwarto w: {t}. Wyjście ze skanera: klawisz q.")),
                    Some(Err(e)) => w::warn(ui, e),
                    None => {}
                }
                ui.add_space(4.0);
                ui.label(RichText::new(crate::terminal::shell_line(&argv)).monospace().small().color(super::theme::DIM));
                if !installed {
                    w::hint(ui, "Najpierw zainstaluj skaner na Pi (sekcja poniżej).");
                }
            }
            Err(e) => w::warn(ui, &format!("{e:#}")),
        }
    });
    ui.add_space(8.0);

    w::section(ui, "Instalacja / aktualizacja", |ui| {
        w::grid(ui, "scan-ref", |ui| {
            w::text_row(ui, "Wersja (commit lub gałąź)", &mut app.cfg.scanner.git_ref);
        });
        ui.horizontal(|ui| {
            if ui.small_button("Przypięta wersja").clicked() {
                app.cfg.scanner.git_ref = scanner::PINNED.into();
            }
            if ui.small_button("Najnowsza (main)").clicked() {
                app.cfg.scanner.git_ref = "main".into();
            }
        });
        w::hint(ui, "Kompilacja ze źródeł na Pi (Rust instalowany przez rustup dla Twojego użytkownika). Pierwsza instalacja trwa zwykle 5–15 minut.");
        if app.cfg.scanner.git_ref.trim() != scanner::PINNED {
            w::warn(ui, "To nie jest przypięty commit – zostanie pobrany i skompilowany bieżący kod z repozytorium (może się zmienić bez ostrzeżenia).");
        }
        ui.add_space(4.0);
        if ui.add_enabled(!busy, w::primary(if installed { "Zaktualizuj na Pi" } else { "Zainstaluj na Pi" })).clicked() {
            let r = app.cfg.scanner.git_ref.trim().to_string();
            match scanner::validate_ref(&r) {
                Ok(()) => {
                    app.tools.scan.reset();
                    app.spawn_remote(&ctx, "Instalacja skanera NETRUNNER", move |ssh, t| scanner::install(ssh, &r, t));
                }
                Err(e) => app.ask_info("Nieprawidłowa wersja", &format!("{e:#}")),
            }
        }
    });
    ui.add_space(8.0);

    w::section(ui, "Deinstalacja", |ui| {
        ui.checkbox(&mut app.tools.scan_delete_reports, "Usuń też raporty i ewidencję urządzeń (~/netrunner)");
        if ui.add_enabled(!busy && installed, w::danger("Odinstaluj skaner")).clicked() {
            let del = app.tools.scan_delete_reports;
            app.ask("Odinstalować skaner?", "Zostanie usunięty program i jego źródła na Pi.", None, move |app, ctx| {
                app.tools.scan.reset();
                app.spawn_remote(ctx, "Deinstalacja skanera", move |ssh, t| scanner::uninstall(ssh, del, t));
            });
        }
    });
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
