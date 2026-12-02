//! Tryb zrzutów ekranu do README: `RPI5_PARRY_SCREENSHOTS=<katalog> rpi5-parry`.
//! Używa domyślnych ustawień (nie czyta ani nie zapisuje konfiguracji), wstawia przykładowe
//! dane pulpitu, kolejno otwiera zakładki i zapisuje każdą jako `NN-nazwa.ppm`.

use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{App, Tab};
use crate::config::AppConfig;

const SHOTS: &[(Tab, &str, f32)] = &[
    (Tab::Imager, "01-nagraj-system", 6.0),
    (Tab::Connection, "02-polaczenie", 1.0),
    (Tab::Dashboard, "03-pulpit", 1.5),
    (Tab::Docker, "04-docker", 1.0),
    (Tab::Homelab, "05-homelab", 1.0),
    (Tab::Pihole, "06-pihole", 1.0),
    (Tab::Backup, "07-backup", 1.0),
    (Tab::Cooler, "08-chlodzenie", 1.0),
    (Tab::Containers, "09-kontenery", 1.0),
    (Tab::Scanner, "10-skaner", 1.0),
    (Tab::Uninstall, "11-deinstalacja", 1.0),
];

pub struct Demo {
    dir: PathBuf,
    idx: usize,
    since: Instant,
    pending: Option<Arc<Mutex<bool>>>,
}

impl Demo {
    pub fn from_env() -> Option<Self> {
        let dir = PathBuf::from(std::env::var_os("RPI5_PARRY_SCREENSHOTS")?);
        std::fs::create_dir_all(&dir).ok()?;
        Some(Self { dir, idx: 0, since: Instant::now(), pending: None })
    }
}

/// Domyślne ustawienia bez danych tego komputera (nazwa użytkownika, katalog domowy).
pub fn config() -> AppConfig {
    let mut json = AppConfig::default().to_json();
    if let Some(home) = dirs::home_dir() {
        json = json.replace(&*home.to_string_lossy(), "/home/pi");
    }
    if let Ok(user) = std::env::var("USER") {
        json = json.replace(&format!("\"{user}\""), "\"pi\"");
    }
    let mut cfg: AppConfig = serde_json::from_str(&json).unwrap_or_default();
    let h = &mut cfg.homelab;
    (h.tailscale, h.vaultwarden, h.gitea) = (true, true, true);
    cfg
}

/// Przygotowanie aplikacji: przykładowe dane i log zadania.
pub fn setup(app: &mut App, ctx: &egui::Context) {
    app.manage.demo_fill();
    app.tasks.spawn(ctx, "Wdrażanie HomeLab na Pi", |t| {
        for l in [
            "Połączenie: pi@192.168.1.250:22",
            "[*] Generowanie docker-compose.yml",
            "[+] /etc/docker/daemon.json: userns-remap = default",
            "[*] docker compose pull",
            "[+] pihole: OK",
            "[+] samba: OK",
            "[+] tailscale: OK",
            "[+] vaultwarden: OK",
            "[+] gitea + postgres: OK",
            "[+] caddy (tls internal): OK",
            "[+] watchtower: OK",
            "[*] Nocny backup 03:00, listy Pi-hole 03:30, Watchtower 04:00",
        ] {
            t.log(l);
        }
        Ok(())
    });
}

/// Wywoływane co klatkę: przełącza zakładki i robi zrzuty.
pub fn step(app: &mut App, ctx: &egui::Context) {
    ctx.request_repaint_after(Duration::from_millis(50));
    let Some(d) = app.demo.as_mut() else { return };
    if let Some(done) = &d.pending {
        if *done.lock().unwrap() {
            d.pending = None;
            d.idx += 1;
            d.since = Instant::now();
            match SHOTS.get(d.idx) {
                Some((tab, _, _)) => app.tab = *tab,
                None => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
        return;
    }
    let Some((tab, name, wait)) = SHOTS.get(d.idx) else { return };
    if app.tab != *tab {
        app.tab = *tab;
        d.since = Instant::now();
        return;
    }
    if d.since.elapsed() < Duration::from_secs_f32(*wait) {
        return;
    }
    let done = Arc::new(Mutex::new(false));
    d.pending = Some(done.clone());
    let path = d.dir.join(format!("{name}.ppm"));
    let ctx2 = ctx.clone();
    ctx.request_screenshot(move |img| {
        let [w, h] = img.resolution();
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for p in img.pixels() {
            out.extend_from_slice(&[p.r(), p.g(), p.b()]);
        }
        if let Err(e) = std::fs::write(&path, out) {
            eprintln!("{}: {e}", path.display());
        } else {
            eprintln!("zapisano {}", path.display());
        }
        *done.lock().unwrap() = true;
        ctx2.request_repaint();
    });
}
