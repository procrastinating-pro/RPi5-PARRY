//! Zakładka Backup: przygotowanie dysku USB, harmonogram, migawki i przywracanie.

use eframe::egui::{self, RichText};

use super::{widgets as w, App};
use crate::imager::devices::Disk;
use crate::stack::backup::{self, InstallParams, RestoreScope, Status};
use crate::stack::homelab;
use crate::task::{Fetch, FetchState};

pub struct BackupState {
    status: Fetch<Status>,
    disks: Fetch<Vec<Disk>>,
    disk_sel: Option<String>,
    snap_sel: Option<String>,
    scope: RestoreScope,
    restore_pass: String,
}

impl Default for BackupState {
    fn default() -> Self {
        Self {
            status: Fetch::default(),
            disks: Fetch::default(),
            disk_sel: None,
            snap_sel: None,
            scope: RestoreScope::Services,
            restore_pass: String::new(),
        }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    w::title(
        ui,
        "Backup na dysk USB",
        "Co noc o 03:00: lustro plików NAS (z historią usuniętych plików) oraz zaszyfrowane AES-256 migawki baz usług.",
    );
    let ctx = ui.ctx().clone();
    let ssh = app.ssh().ok();

    if app.backup.status.is_idle()
        && let Some(s) = ssh.clone() {
            app.backup.status.start(&ctx, move || backup::status(&s));
        }

    // ------------------------------------------------------------- stan
    w::section(ui, "Stan", |ui| {
        if ui.small_button("Odśwież").clicked() {
            app.backup.status.reset();
        }
        app.backup.status.with(|s| match s {
            FetchState::Idle | FetchState::Loading => {
                ui.spinner();
            }
            FetchState::Failed(e) => {
                ui.colored_label(w::ERR, e);
            }
            FetchState::Ready(st) => {
                if !st.configured {
                    ui.label("Backup nie jest jeszcze skonfigurowany.");
                    return;
                }
                if st.mounted {
                    ui.colored_label(w::OK, format!("Dysk {} zamontowany · zajętość {}", st.mount, st.disk_usage));
                } else {
                    ui.colored_label(w::ERR, format!("Dysk {} NIE jest zamontowany – backup jest pomijany!", st.mount));
                }
                ui.label(format!("Migawek: {}", st.snapshots.len()));
                if !st.log_tail.is_empty() {
                    ui.label(RichText::new(&st.log_tail).monospace().small());
                }
            }
        });
    });
    ui.add_space(8.0);

    // ------------------------------------------------------------- dysk
    w::section(ui, "Przygotowanie dysku USB (formatowanie ext4 + wpis w /etc/fstab)", |ui| {
        if ui.button("Wyszukaj dyski na Pi").clicked()
            && let Some(s) = ssh.clone() {
                app.backup.disks.start(&ctx, move || backup::list_disks(&s));
            }
        let sel = &mut app.backup.disk_sel;
        app.backup.disks.with(|s| match s {
            FetchState::Idle => {}
            FetchState::Loading => {
                ui.spinner();
            }
            FetchState::Failed(e) => {
                ui.colored_label(w::ERR, e);
            }
            FetchState::Ready(disks) => {
                let mut any = false;
                for d in disks.iter().filter(|d| !d.is_system) {
                    any = true;
                    if ui.radio(sel.as_deref() == Some(d.name.as_str()), d.label()).clicked() {
                        *sel = Some(d.name.clone());
                    }
                }
                if !any {
                    ui.label("Nie znaleziono dysków poza systemowym – podłącz dysk USB.");
                }
            }
        });
        w::grid(ui, "bk-disk", |ui| {
            w::text_row(ui, "Etykieta", &mut app.cfg.backup.disk_label);
            w::text_row(ui, "Punkt montowania", &mut app.cfg.backup.mount);
        });
        let can = app.backup.disk_sel.is_some() && !app.tasks.busy();
        if ui.add_enabled(can, w::danger("Sformatuj wybrany dysk")).clicked() {
            let dev = app.backup.disk_sel.clone().unwrap_or_default();
            let label = app.cfg.backup.disk_label.clone();
            let mount = app.cfg.backup.mount.clone();
            app.ask(
                "Sformatować dysk?",
                &format!("Wszystkie dane na /dev/{dev} na Raspberry Pi zostaną BEZPOWROTNIE usunięte."),
                Some("FORMATUJ"),
                move |app, ctx| {
                    app.backup.status.reset();
                    app.spawn_remote(ctx, "Formatowanie dysku backupu", move |ssh, t| backup::format_disk(ssh, &dev, &label, &mount, t));
                },
            );
        }
    });
    ui.add_space(8.0);

    // ------------------------------------------------------------- konfiguracja
    w::section(ui, "Harmonogram i szyfrowanie", |ui| {
        let b = &mut app.cfg.backup;
        w::grid(ui, "bk-cfg", |ui| {
            ui.label("Retencja migawek (dni)");
            ui.add(egui::DragValue::new(&mut b.retention_days).range(1..=365));
            ui.end_row();
            w::password_row(ui, "Hasło szyfrowania (min. 12 znaków)", &mut b.password);
            w::password_row(ui, "Powtórz hasło", &mut b.password2);
        });
        w::hint(ui, &format!(
            "Kopiowane katalogi: NAS {} oraz konfiguracja HomeLab (ustawienia z zakładki HomeLab).",
            app.cfg.homelab.nas_dir
        ));
        w::hint(ui, "Uwaga: to kopia na dysku obok serwera. Dla pełnej reguły 3-2-1 trzymaj dodatkowo kopię poza domem.");
        ui.horizontal(|ui| {
            if ui.add_enabled(!app.tasks.busy(), w::primary("Zapisz konfigurację")).clicked() {
                let b = app.cfg.backup.clone();
                if b.password != b.password2 {
                    app.ask_info("Hasła się różnią", "Wpisz dwa razy to samo hasło szyfrowania.");
                } else {
                    let user = app.cfg.conn.user.clone();
                    let nas = app.cfg.homelab.nas_dir.clone();
                    let docker_dir = if app.cfg.homelab.docker_dir.is_empty() {
                        homelab::default_docker_dir(&user)
                    } else {
                        app.cfg.homelab.docker_dir.clone()
                    };
                    app.cfg.backup.password.clear();
                    app.cfg.backup.password2.clear();
                    app.backup.status.reset();
                    app.spawn_remote(&ctx, "Konfiguracja backupu", move |ssh, t| {
                        backup::install(
                            ssh,
                            &InstallParams { mount: &b.mount, nas_dir: &nas, docker_dir: &docker_dir, retention_days: b.retention_days, password: &b.password },
                            t,
                        )
                    });
                }
            }
            if ui.add_enabled(!app.tasks.busy(), egui::Button::new("Uruchom backup teraz")).clicked() {
                app.backup.status.reset();
                app.spawn_remote(&ctx, "Backup", backup::run_now);
            }
        });
    });
    ui.add_space(8.0);

    // ------------------------------------------------------------- restore
    w::section(ui, "Przywracanie", |ui| {
        let snaps: Vec<String> = app.backup.status.with(|s| match s {
            FetchState::Ready(st) => st.snapshots.clone(),
            _ => Vec::new(),
        });
        if snaps.is_empty() {
            ui.label(RichText::new("Brak migawek do przywrócenia.").weak());
            return;
        }
        egui::ComboBox::from_label("Migawka")
            .selected_text(app.backup.snap_sel.clone().unwrap_or_else(|| "wybierz…".into()))
            .show_ui(ui, |ui| {
                for s in &snaps {
                    ui.selectable_value(&mut app.backup.snap_sel, Some(s.clone()), s);
                }
            });
        egui::ComboBox::from_label("Zakres").selected_text(app.backup.scope.label()).show_ui(ui, |ui| {
            for sc in RestoreScope::ALL {
                ui.selectable_value(&mut app.backup.scope, sc, sc.label());
            }
        });
        if app.backup.scope != RestoreScope::NasOnly {
            ui.horizontal(|ui| {
                ui.label("Hasło szyfrowania:");
                ui.add(egui::TextEdit::singleline(&mut app.backup.restore_pass).password(true));
            });
        }
        let can = app.backup.snap_sel.is_some() && !app.tasks.busy();
        if ui.add_enabled(can, w::danger("Przywróć")).clicked() {
            let snap = app.backup.snap_sel.clone().unwrap_or_default();
            let scope = app.backup.scope;
            let pass = std::mem::take(&mut app.backup.restore_pass);
            app.ask(
                "Przywrócić dane?",
                &format!("Migawka {snap}\nZakres: {}\n\nObecne dane wybranych usług zostaną nadpisane.", scope.label()),
                Some("TAK"),
                move |app, ctx| {
                    app.spawn_remote(ctx, "Przywracanie z backupu", move |ssh, t| backup::restore(ssh, &snap, scope, &pass, t));
                },
            );
        }
    });
}
