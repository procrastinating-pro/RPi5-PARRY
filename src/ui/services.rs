//! Zakładki: HomeLab & NAS, Listy Pi-hole.

use eframe::egui::{self, RichText};

use super::{widgets as w, App};
use crate::stack::blocklist::{self, AdList};
use crate::stack::homelab;
use crate::task::{Fetch, FetchState};

#[derive(Default)]
pub struct ServicesState {
    preview: Option<String>,
    preview_err: Option<String>,
    bl_selected: Vec<bool>,
    bl_custom: String,
    bl_gravity: bool,
    adlists: Fetch<Vec<AdList>>,
}

pub fn homelab(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "HomeLab & NAS", "Generuje docker-compose.yml i konfigurację hosta na Pi, a następnie uruchamia usługi.");
    let ctx = ui.ctx().clone();
    let c = &mut app.cfg.homelab;

    w::section(ui, "Usługi", |ui| {
        ui.columns(2, |cols| {
            cols[0].checkbox(&mut c.pihole, "Pi-hole – blokada reklam + lokalny DNS");
            cols[0].checkbox(&mut c.samba, "Samba – udział sieciowy SMB");
            cols[0].checkbox(&mut c.tailscale, "Tailscale – VPN (subnet router, DNS przez Pi-hole)");
            cols[0].checkbox(&mut c.vaultwarden, "Vaultwarden – menedżer haseł");
            cols[1].checkbox(&mut c.gitea, "Gitea + PostgreSQL – serwer Git");
            cols[1].checkbox(&mut c.caddy, "Caddy – HTTPS dla *.home, zamknięte porty WWW");
            cols[1].checkbox(&mut c.watchtower, "Watchtower – aktualizacje kontenerów o 04:00");
            cols[1].checkbox(&mut c.userns_remap, "Docker userns-remap – izolacja UID/GID");
        });
    });
    ui.add_space(8.0);

    w::section(ui, "Ścieżki i sieć", |ui| {
        w::grid(ui, "hl-paths", |ui| {
            w::text_row(ui, "Katalog plików NAS", &mut c.nas_dir);
            w::text_row(ui, "Katalog konfiguracji (puste = domyślny)", &mut c.docker_dir);
            w::text_row(ui, "IP Raspberry Pi (puste = wykryj)", &mut c.rpi_ip);
            w::text_row(ui, "Strefa czasowa", &mut c.timezone);
        });
    });
    ui.add_space(8.0);

    if c.pihole {
        w::section(ui, "Pi-hole", |ui| {
            w::grid(ui, "hl-pihole", |ui| {
                w::password_row(ui, "Hasło panelu", &mut c.pihole_password);
                w::text_row(ui, "Lokalne domeny", &mut c.local_domains);
                if !c.caddy {
                    w::port_row(ui, "Port panelu WWW", &mut c.pihole_port);
                }
            });
            if c.caddy {
                w::hint(ui, "Panel: https://pihole.home/admin (port LAN zamknięty).");
            }
        });
        ui.add_space(8.0);
    }
    if c.samba {
        w::section(ui, "Samba", |ui| {
            w::grid(ui, "hl-samba", |ui| {
                w::text_row(ui, "Nazwa udziału", &mut c.samba_share);
                w::text_row(ui, "Login", &mut c.samba_user);
                w::password_row(ui, "Hasło", &mut c.samba_password);
            });
        });
        ui.add_space(8.0);
    }
    if c.tailscale {
        w::section(ui, "Tailscale", |ui| {
            w::grid(ui, "hl-ts", |ui| {
                w::password_row(ui, "Auth Key (tskey-auth-…)", &mut c.ts_authkey);
                w::text_row(ui, "Rozgłaszane podsieci (puste = LAN + Docker)", &mut c.ts_routes);
            });
            ui.hyperlink_to("Wygeneruj klucz w panelu Tailscale", "https://login.tailscale.com/admin/settings/keys");
            w::hint(ui, &format!("Po wdrożeniu: zatwierdź trasy, wyłącz Key Expiry i ustaw DNS → {} + Override DNS servers.", homelab::PIHOLE_IP));
        });
        ui.add_space(8.0);
    }
    if c.vaultwarden {
        w::section(ui, "Vaultwarden", |ui| {
            ui.checkbox(&mut c.vw_signups, "Zezwalaj na rejestrację nowych kont");
            if c.vw_signups {
                w::warn(ui, "Po założeniu własnego konta wyłącz rejestrację i wdróż ponownie.");
            }
            if !c.caddy {
                w::grid(ui, "hl-vw", |ui| w::port_row(ui, "Port WWW", &mut c.vw_port));
                w::warn(ui, "Bez HTTPS (Caddy) przeglądarki nie pozwolą na pełne korzystanie z sejfu.");
            }
        });
        ui.add_space(8.0);
    }
    if c.gitea {
        w::section(ui, "Gitea", |ui| {
            w::grid(ui, "hl-gitea", |ui| {
                if !c.caddy {
                    w::port_row(ui, "Port WWW", &mut c.gitea_port);
                }
                w::port_row(ui, "Port SSH", &mut c.gitea_ssh_port);
                w::text_row(ui, "Login administratora", &mut c.gitea_admin_user);
                w::text_row(ui, "E-mail administratora", &mut c.gitea_admin_email);
                w::password_row(ui, "Hasło administratora", &mut c.gitea_admin_password);
            });
            ui.checkbox(&mut c.gitea_signups, "Zezwalaj na rejestrację nowych kont");
            w::hint(ui, "Gitea startuje od razu skonfigurowana – bez kreatora instalacji w przeglądarce.");
            w::hint(ui, "Hasło administratora: wymagane przy pierwszym wdrożeniu; wpisane później zmienia hasło. Nie jest zapisywane.");
            w::hint(ui, "Hasło bazy PostgreSQL i klucz SECRET_KEY są generowane automatycznie i przechowywane na Pi.");
        });
        ui.add_space(8.0);
    }

    ui.horizontal(|ui| {
        if ui.button("Podgląd docker-compose.yml").clicked() {
            let r = homelab::Resolved {
                docker_dir: String::new(),
                nas_dir: app.cfg.homelab.nas_dir.clone(),
                rpi_ip: if app.cfg.homelab.rpi_ip.is_empty() { "<IP-PI>".into() } else { app.cfg.homelab.rpi_ip.clone() },
                ts_routes: if app.cfg.homelab.ts_routes.is_empty() { "<LAN>/24,172.28.0.0/24".into() } else { app.cfg.homelab.ts_routes.clone() },
                hostname: "<hostname>".into(),
                uid: 1000,
                gid: 1000,
            };
            match homelab::validate(&app.cfg.homelab).and_then(|_| homelab::build_compose(&app.cfg.homelab, &r, &homelab::GiteaSecrets::placeholder())) {
                Ok(y) => {
                    app.services.preview = Some(y);
                    app.services.preview_err = None;
                }
                Err(e) => app.services.preview_err = Some(format!("{e:#}")),
            }
        }
        if ui.add_enabled(!app.tasks.busy(), w::primary("Wdróż na Pi")).clicked() {
            match homelab::validate(&app.cfg.homelab) {
                Err(e) => app.ask_info("Popraw ustawienia", &format!("{e:#}")),
                Ok(()) => {
                    let mut text = String::from("Kontenery zostaną (re)konfigurowane i uruchomione ponownie.");
                    if app.cfg.homelab.userns_remap {
                        text.push_str("\n\nWłączenie/wyłączenie userns-remap restartuje demona Dockera – kontenery spoza HomeLab też się zatrzymają na chwilę.");
                    }
                    app.ask("Wdrożyć HomeLab?", &text, None, |app, ctx| {
                        let cfg = app.cfg.homelab.clone();
                        app.spawn_remote(ctx, "Wdrażanie HomeLab", move |ssh, t| homelab::deploy(&cfg, ssh, t).map(|_| ()));
                    });
                }
            }
        }
        if app.cfg.homelab.caddy && ui.button("Pobierz certyfikat CA").on_hover_text("Zapisuje homelab-root-ca.crt w katalogu domowym – zainstaluj go na telefonie/laptopie").clicked() {
            let cfg = app.cfg.homelab.clone();
            app.spawn_remote(&ctx, "Pobieranie certyfikatu CA", move |ssh, t| {
                let pem = homelab::fetch_root_ca(&cfg, ssh)?;
                let path = dirs::home_dir().unwrap_or_default().join("homelab-root-ca.crt");
                std::fs::write(&path, pem)?;
                t.log(format!("Zapisano: {}", path.display()));
                Ok(())
            });
        }
    });
    if let Some(e) = &app.services.preview_err {
        ui.colored_label(w::ERR, e);
    }
    if let Some(y) = &app.services.preview {
        ui.add_space(6.0);
        let mut text = y.as_str();
        ui.add(egui::TextEdit::multiline(&mut text).code_editor().desired_width(f32::INFINITY).desired_rows(20));
    }
}

pub fn pihole(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Listy blokowania Pi-hole", "Dodaje listy do gravity.db w kontenerze pihole (przed zmianą tworzona jest kopia bazy).");
    let ctx = ui.ctx().clone();
    let st = &mut app.services;
    if st.bl_selected.len() != blocklist::PROFILES.len() {
        st.bl_selected = blocklist::PROFILES.iter().enumerate().map(|(i, _)| i == 0 || i == 3).collect();
        st.bl_gravity = true;
    }
    w::section(ui, "Zestawy list", |ui| {
        for (i, p) in blocklist::PROFILES.iter().enumerate() {
            ui.checkbox(&mut st.bl_selected[i], RichText::new(p.name).strong());
            ui.label(RichText::new(format!("      {}", p.description)).small().weak());
        }
        ui.add_space(6.0);
        ui.label("Własne adresy list (oddzielone spacją lub nową linią):");
        ui.add(egui::TextEdit::multiline(&mut st.bl_custom).desired_rows(2).desired_width(f32::INFINITY));
        ui.checkbox(&mut st.bl_gravity, "Od razu zaktualizuj gravity (pihole -g)");
    });
    ui.add_space(8.0);

    let mut entries: Vec<(String, String)> = Vec::new();
    for (i, p) in blocklist::PROFILES.iter().enumerate() {
        if st.bl_selected[i] {
            entries.extend(p.lists.iter().map(|l| (l.url.to_string(), l.name.to_string())));
        }
    }
    for u in st.bl_custom.split_whitespace() {
        entries.push((u.to_string(), "Własna lista".into()));
    }
    let gravity = st.bl_gravity;
    ui.horizontal(|ui| {
        if ui.add_enabled(!app.tasks.busy(), w::primary("Dodaj wybrane listy")).clicked() {
            app.services.adlists.reset();
            app.spawn_remote(&ctx, "Dodawanie list Pi-hole", move |ssh, t| blocklist::add(ssh, &entries, gravity, t));
        }
        if ui.button("Pokaż aktualne listy").clicked()
            && let Ok(ssh) = app.ssh() {
                app.services.adlists.start(&ctx, move || blocklist::list(&ssh));
            }
        if ui.add_enabled(!app.tasks.busy(), egui::Button::new("Aktualizuj gravity")).clicked() {
            app.spawn_remote(&ctx, "Aktualizacja gravity Pi-hole", blocklist::update_gravity);
        }
    });
    ui.add_space(6.0);

    let mut toggle: Option<(i64, bool)> = None;
    app.services.adlists.with(|s| match s {
        FetchState::Idle => {}
        FetchState::Loading => {
            ui.spinner();
        }
        FetchState::Failed(e) => {
            ui.colored_label(w::ERR, e);
        }
        FetchState::Ready(lists) => {
            w::section(ui, &format!("Listy w Pi-hole ({})", lists.len()), |ui| {
                if lists.is_empty() {
                    ui.label("Brak list (albo kontener pihole nie działa).");
                }
                egui::Grid::new("adlists").striped(true).num_columns(3).show(ui, |ui| {
                    for l in lists {
                        let mut en = l.enabled;
                        if ui.checkbox(&mut en, "").changed() {
                            toggle = Some((l.id, en));
                        }
                        ui.label(&l.comment);
                        ui.label(RichText::new(&l.address).small().monospace());
                        ui.end_row();
                    }
                });
            });
        }
    });
    if let Some((id, en)) = toggle {
        app.services.adlists.reset();
        app.spawn_remote(&ctx, "Zmiana listy Pi-hole", move |ssh, t| blocklist::set_enabled(ssh, id, en, t));
    }
}
