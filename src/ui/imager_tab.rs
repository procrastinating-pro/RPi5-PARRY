//! Zakładka „Nagraj system”: wybór wersji Raspberry Pi OS, nośnika i personalizacji.

use eframe::egui::{self, RichText};

use super::{widgets as w, App};
use crate::imager::devices::{self, Disk};
use crate::imager::helper::WriteJob;
use crate::imager::oslist::{self, InitFormat, OsImage};
use crate::imager::{download, firstboot};
use crate::task::{Fetch, FetchState};
use crate::util::human_bytes;

pub struct ImagerState {
    os: Fetch<Vec<OsImage>>,
    os_model: String,
    selected: Option<usize>,
    use_local: bool,
    local_path: String,
    local_format: InitFormat,
    disks: Vec<Disk>,
    disks_err: Option<String>,
    disks_loaded: bool,
    show_all: bool,
    disk: Option<String>,
    customize: bool,
    verify: bool,
}

impl Default for ImagerState {
    fn default() -> Self {
        Self {
            os: Fetch::default(),
            os_model: String::new(),
            selected: None,
            use_local: false,
            local_path: String::new(),
            local_format: InitFormat::CloudInitRpi,
            disks: Vec::new(),
            disks_err: None,
            disks_loaded: false,
            show_all: false,
            disk: None,
            customize: true,
            verify: true,
        }
    }
}

impl ImagerState {
    fn refresh_disks(&mut self) {
        match devices::list_local() {
            Ok(d) => {
                self.disks = d;
                self.disks_err = None;
            }
            Err(e) => self.disks_err = Some(format!("{e:#}")),
        }
        self.disks_loaded = true;
        if let Some(sel) = &self.disk
            && !self.disks.iter().any(|d| &d.path == sel && !d.is_system) {
                self.disk = None;
            }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    w::title(ui, "Nagraj system na kartę SD / dysk NVMe", "Lista wersji pochodzi z oficjalnego repozytorium Raspberry Pi Imager.");
    let ctx = ui.ctx().clone();

    // ---------------------------------------------------------------- 1. system
    w::section(ui, "1. System operacyjny", |ui| {
        ui.horizontal(|ui| {
            ui.label("Model:");
            let model = &mut app.cfg.imager.device_model;
            let current = oslist::DEVICE_MODELS.iter().find(|m| m.0 == model).map(|m| m.1).unwrap_or("?");
            egui::ComboBox::from_id_salt("model").selected_text(current).show_ui(ui, |ui| {
                for (k, l) in oslist::DEVICE_MODELS {
                    ui.selectable_value(model, k.to_string(), *l);
                }
            });
            if ui.button("Odśwież listę").clicked() {
                app.imager.os.reset();
            }
            ui.checkbox(&mut app.imager.use_local, "Własny plik obrazu");
        });

        if app.imager.os_model != app.cfg.imager.device_model {
            app.imager.os_model = app.cfg.imager.device_model.clone();
            app.imager.os.reset();
            app.imager.selected = None;
        }
        if app.imager.os.is_idle() && !app.imager.use_local {
            let model = app.cfg.imager.device_model.clone();
            app.imager.os.start(&ctx, move || oslist::fetch(&model));
        }

        if app.imager.use_local {
            ui.horizontal(|ui| {
                ui.label("Ścieżka (.img / .img.xz):");
                ui.add(egui::TextEdit::singleline(&mut app.imager.local_path).desired_width(420.0));
            });
            ui.horizontal(|ui| {
                ui.label("Format personalizacji:");
                egui::ComboBox::from_id_salt("localfmt").selected_text(app.imager.local_format.label()).show_ui(ui, |ui| {
                    for f in [InitFormat::CloudInitRpi, InitFormat::Systemd, InitFormat::CloudInit, InitFormat::None] {
                        ui.selectable_value(&mut app.imager.local_format, f, f.label());
                    }
                });
            });
            w::hint(ui, "Raspberry Pi OS Trixie i nowsze: cloud-init (RPi). Bookworm/Legacy: systemd (legacy).");
            return;
        }

        let selected = &mut app.imager.selected;
        app.imager.os.with(|st| match st {
            FetchState::Idle | FetchState::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Pobieranie listy systemów…");
                });
            }
            FetchState::Failed(e) => {
                ui.colored_label(w::ERR, format!("Nie udało się pobrać listy: {e}"));
            }
            FetchState::Ready(list) => {
                egui::ScrollArea::vertical().max_height(260.0).id_salt("oslist").show(ui, |ui| {
                    let mut last_cat = "";
                    for (i, img) in list.iter().enumerate() {
                        if img.category != last_cat {
                            last_cat = &img.category;
                            ui.add_space(4.0);
                            ui.label(RichText::new(&img.category).small().strong().weak());
                        }
                        let size = img.download_size.map(human_bytes).unwrap_or_default();
                        let text = format!("{}    {}  ·  {}  ·  {}", img.name, img.release_date, size, img.init_format.label());
                        let r = ui.add(egui::Button::selectable(*selected == Some(i), text));
                        let r = if img.description.is_empty() { r } else { r.on_hover_text(&img.description) };
                        if r.clicked() {
                            *selected = Some(i);
                        }
                    }
                });
            }
        });
    });
    ui.add_space(8.0);

    // ---------------------------------------------------------------- 2. nośnik
    if !app.imager.disks_loaded {
        app.imager.refresh_disks();
    }
    w::section(ui, "2. Nośnik docelowy", |ui| {
        ui.horizontal(|ui| {
            if ui.button("Odśwież").clicked() {
                app.imager.refresh_disks();
            }
            ui.checkbox(&mut app.imager.show_all, "Pokaż też dyski niewymienne");
        });
        if let Some(e) = &app.imager.disks_err {
            ui.colored_label(w::ERR, e);
        }
        let mut any = false;
        for d in &app.imager.disks {
            if d.is_system || (!app.imager.show_all && !d.looks_removable()) {
                continue;
            }
            any = true;
            let sel = app.imager.disk.as_deref() == Some(d.path.as_str());
            let mut label = d.label();
            if !d.mountpoints.is_empty() {
                label.push_str(&format!("   (zamontowany: {})", d.mountpoints.join(", ")));
            }
            if ui.radio(sel, label).clicked() {
                app.imager.disk = Some(d.path.clone());
            }
        }
        if !any {
            ui.label(RichText::new("Nie wykryto nośnika – podłącz kartę SD lub adapter NVMe-USB i kliknij Odśwież.").weak());
        }
        w::hint(ui, "Dyski z systemem tego komputera są ukryte i zablokowane do zapisu.");
    });
    ui.add_space(8.0);

    // ---------------------------------------------------------------- 3. personalizacja
    w::section(ui, "3. Personalizacja pierwszego uruchomienia", |ui| {
        ui.checkbox(&mut app.imager.customize, "Skonfiguruj system przed pierwszym startem (zalecane)");
        if !app.imager.customize {
            return;
        }
        let s = &mut app.cfg.imager;
        w::grid(ui, "custom", |ui| {
            w::text_row(ui, "Nazwa hosta", &mut s.hostname);
            w::text_row(ui, "Użytkownik", &mut s.username);
            w::password_row(ui, "Hasło", &mut s.password);
            w::password_row(ui, "Powtórz hasło", &mut s.password2);
            w::text_row(ui, "Klucz publiczny SSH (.pub)", &mut s.ssh_pubkey_path);
            ui.label("");
            ui.checkbox(&mut s.ssh_password_auth, "Zezwalaj też na logowanie hasłem przez SSH");
            ui.end_row();
            w::text_row(ui, "Strefa czasowa", &mut s.timezone);
            w::text_row(ui, "Układ klawiatury", &mut s.keyboard);
            ui.label("");
            ui.checkbox(&mut s.static_ip, "Statyczny adres IP na kablu LAN (eth0)");
            ui.end_row();
            if s.static_ip {
                w::text_row(ui, "Adres IP / maska", &mut s.ip_cidr);
                w::text_row(ui, "Brama", &mut s.gateway);
                w::text_row(ui, "Serwery DNS", &mut s.dns);
            }
            ui.label("");
            ui.checkbox(&mut s.nvme_pcie, "Obsługa NVMe HAT+ (PCIe)");
            ui.end_row();
            if s.nvme_pcie {
                ui.label("");
                ui.checkbox(&mut s.pcie_gen3, "Wymuś PCIe Gen 3 (~800 MB/s zamiast ~450 MB/s)");
                ui.end_row();
            }
            ui.label("");
            ui.checkbox(&mut s.cooler_curve, "Krzywa Active Cooler pod radiator NVMe (start od 38°C)");
            ui.end_row();
        });
        if s.ssh_pubkey_path.trim().is_empty() {
            w::warn(ui, "Bez klucza SSH zarządzanie z tej aplikacji nie zadziała (wymaga logowania kluczem). Wygeneruj klucz: ssh-keygen -t ed25519");
        }
    });
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.checkbox(&mut app.imager.verify, "Weryfikuj zapis (odczyt kontrolny)");
    });
    ui.add_space(4.0);
    let busy = app.tasks.busy();
    if ui.add_enabled(!busy, w::primary("Nagraj obraz")).clicked() {
        start_write(app);
    }
}

fn start_write(app: &mut App) {
    let st = &app.imager;
    let Some(disk) = st.disk.clone() else {
        app.ask_info("Brak nośnika", "Wybierz nośnik docelowy.");
        return;
    };
    // Źródło obrazu
    let (image, local, fmt) = if st.use_local {
        let p = st.local_path.trim().to_string();
        if !std::path::Path::new(&p).is_file() {
            app.ask_info("Brak pliku", "Wskazany plik obrazu nie istnieje.");
            return;
        }
        (None, Some(p), st.local_format)
    } else {
        let img = app.imager.os.with(|s| match (s, app.imager.selected) {
            (FetchState::Ready(l), Some(i)) => l.get(i).cloned(),
            _ => None,
        });
        let Some(img) = img else {
            app.ask_info("Brak systemu", "Wybierz system z listy.");
            return;
        };
        let f = img.init_format;
        (Some(img), None, f)
    };
    let customize = st.customize;
    if customize {
        if fmt == InitFormat::None {
            app.ask_info("Brak personalizacji", "Ten obraz nie obsługuje personalizacji. Wyłącz ją albo wybierz Raspberry Pi OS.");
            return;
        }
        if let Err(e) = firstboot::validate(&app.cfg.imager) {
            app.ask_info("Popraw ustawienia", &format!("{e:#}"));
            return;
        }
    }
    let dev_name = disk.trim_start_matches("/dev/").to_string();
    let what = image.as_ref().map(|i| i.name.clone()).or(local.clone()).unwrap_or_default();
    let text = format!("Wszystkie dane na {disk} zostaną BEZPOWROTNIE usunięte.\n\nSystem: {what}");
    app.ask("Nagrać obraz?", &text, Some(&dev_name), move |app, ctx| {
        let settings = app.cfg.imager.clone();
        let verify = app.imager.verify;
        // Po nagraniu ustawiamy połączenie na nowe Pi.
        if customize {
            app.cfg.conn.user = settings.username.clone();
            app.cfg.conn.host = if settings.static_ip {
                settings.ip_cidr.split('/').next().unwrap_or_default().to_string()
            } else {
                format!("{}.local", settings.hostname)
            };
        }
        app.cfg.imager.password.clear();
        app.cfg.imager.password2.clear();
        let host = app.cfg.conn.host.clone();
        app.spawn(ctx, "Nagrywanie systemu", move |t| {
            let (path, sha, size) = match (&image, &local) {
                (Some(img), _) => {
                    let p = download::ensure_downloaded(img, t)?;
                    (p.display().to_string(), img.extract_sha256.clone(), img.extract_size)
                }
                (None, Some(p)) => (p.clone(), None, None),
                _ => anyhow::bail!("brak obrazu"),
            };
            let plan = if customize { Some(firstboot::build(&settings, fmt)?) } else { None };
            let job = WriteJob { image_path: path, device: disk.clone(), expected_sha256: sha, expected_size: size, verify, plan };
            crate::imager::run_write_job(&job, t)?;
            t.log("────────────────────────────────────────");
            t.log("Gotowe! Możesz wyjąć nośnik i włożyć go do Raspberry Pi 5.");
            if customize {
                t.log("Pierwsze uruchomienie trwa 1–3 minuty (system sam się skonfiguruje i może się zrestartować).");
                t.log(format!("Następnie przejdź do zakładki Połączenie – adres ustawiono na {host}."));
            }
            Ok(())
        });
    });
}
