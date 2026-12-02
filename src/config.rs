//! Ustawienia aplikacji zapisywane w ~/.config/rpi5-parry/config.json (uprawnienia 0600,
//! bo plik zawiera hasła usług potrzebne przy ponownym wdrożeniu).

use serde::{Deserialize, Serialize};

/// Gitea rezerwuje nazwę „admin”, więc domyślnie bierzemy lokalnego użytkownika.
fn gitea_default_admin() -> String {
    let u = local_user();
    if u.is_empty() || u == "admin" || u == "root" { "gitadmin".into() } else { u }
}

fn local_user() -> String {
    std::env::var("USER").unwrap_or_else(|_| "pi".into())
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct AppConfig {
    pub imager: ImagerSettings,
    pub conn: ConnSettings,
    pub homelab: HomelabSettings,
    pub backup: BackupSettings,
    pub cooler: CoolerSettings,
    pub docker: DockerSettings,
    pub scanner: ScannerSettings,
}

/// Skaner sieci NETRUNNER instalowany na Pi.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct ScannerSettings {
    /// Commit albo gałąź repozytorium skanera.
    pub git_ref: String,
}

impl Default for ScannerSettings {
    fn default() -> Self {
        Self { git_ref: crate::stack::scanner::PINNED.into() }
    }
}

impl AppConfig {
    fn path() -> std::path::PathBuf {
        crate::util::config_dir().join("config.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn save_json(json: &str) -> anyhow::Result<()> {
        crate::util::write_private(&Self::path(), json.as_bytes())
    }
}

// ------------------------------------------------------------------ imager

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct ImagerSettings {
    pub device_model: String,
    pub hostname: String,
    pub username: String,
    #[serde(skip)]
    pub password: String,
    #[serde(skip)]
    pub password2: String,
    pub ssh_pubkey_path: String,
    pub ssh_password_auth: bool,
    pub static_ip: bool,
    pub ip_cidr: String,
    pub gateway: String,
    pub dns: String,
    pub timezone: String,
    pub keyboard: String,
    pub nvme_pcie: bool,
    pub pcie_gen3: bool,
    pub cooler_curve: bool,
}

impl Default for ImagerSettings {
    fn default() -> Self {
        let home = dirs::home_dir().unwrap_or_default();
        let key = ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"]
            .iter()
            .map(|k| home.join(".ssh").join(k))
            .find(|p| p.exists())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        Self {
            device_model: "pi5-64bit".into(),
            hostname: "rpi5-nvme".into(),
            username: local_user(),
            password: String::new(),
            password2: String::new(),
            ssh_pubkey_path: key,
            ssh_password_auth: true,
            static_ip: true,
            ip_cidr: "192.168.1.250/24".into(),
            gateway: "192.168.1.1".into(),
            dns: "1.1.1.1, 8.8.8.8".into(),
            timezone: "Europe/Warsaw".into(),
            keyboard: "pl".into(),
            nvme_pcie: true,
            pcie_gen3: true,
            cooler_curve: true,
        }
    }
}

// -------------------------------------------------------------- połączenie

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct ConnSettings {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identity_file: String,
}

impl Default for ConnSettings {
    fn default() -> Self {
        Self { host: "192.168.1.250".into(), port: 22, user: local_user(), identity_file: String::new() }
    }
}

// ----------------------------------------------------------------- docker

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct DockerSettings {
    pub maintenance_cron: bool,
}

impl Default for DockerSettings {
    fn default() -> Self {
        Self { maintenance_cron: true }
    }
}

// ---------------------------------------------------------------- homelab

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct HomelabSettings {
    /// Puste = wykryj automatycznie (`hostname -I` na Pi).
    pub rpi_ip: String,
    pub nas_dir: String,
    /// Puste = /home/<użytkownik>/docker/homelab
    pub docker_dir: String,
    pub timezone: String,

    pub pihole: bool,
    pub samba: bool,
    pub tailscale: bool,
    pub vaultwarden: bool,
    pub gitea: bool,
    pub caddy: bool,
    pub watchtower: bool,
    pub userns_remap: bool,

    pub pihole_port: u16,
    pub pihole_password: String,
    pub local_domains: String,

    pub samba_share: String,
    pub samba_user: String,
    pub samba_password: String,

    pub ts_authkey: String,
    /// Puste = <LAN>/24 + podsieć Dockera.
    pub ts_routes: String,

    pub vw_port: u16,
    pub vw_signups: bool,

    pub gitea_port: u16,
    pub gitea_ssh_port: u16,
    pub gitea_admin_user: String,
    pub gitea_admin_email: String,
    /// Potrzebne tylko przy pierwszym wdrożeniu (lub do zmiany hasła) – nie jest zapisywane.
    #[serde(skip)]
    pub gitea_admin_password: String,
    pub gitea_signups: bool,
}

impl Default for HomelabSettings {
    fn default() -> Self {
        Self {
            rpi_ip: String::new(),
            nas_dir: "/srv/nas/pliki".into(),
            docker_dir: String::new(),
            timezone: "Europe/Warsaw".into(),
            pihole: true,
            samba: true,
            tailscale: false,
            vaultwarden: false,
            gitea: false,
            caddy: true,
            watchtower: true,
            userns_remap: true,
            pihole_port: 8080,
            pihole_password: String::new(),
            local_domains: "pihole.home rpi.home vault.home git.home".into(),
            samba_share: "DyskNAS".into(),
            samba_user: local_user(),
            samba_password: String::new(),
            ts_authkey: String::new(),
            ts_routes: String::new(),
            vw_port: 8222,
            vw_signups: true,
            gitea_port: 3000,
            gitea_ssh_port: 2222,
            gitea_admin_user: gitea_default_admin(),
            gitea_admin_email: format!("{}@rpi.home", gitea_default_admin()),
            gitea_admin_password: String::new(),
            gitea_signups: false,
        }
    }
}

// ----------------------------------------------------------------- backup

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct BackupSettings {
    pub mount: String,
    pub retention_days: u32,
    #[serde(skip)]
    pub password: String,
    #[serde(skip)]
    pub password2: String,
    pub disk_label: String,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            mount: "/mnt/backup_usb".into(),
            retention_days: 14,
            password: String::new(),
            password2: String::new(),
            disk_label: "BACKUP_USB".into(),
        }
    }
}

// --------------------------------------------------------------- chłodzenie

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default)]
pub enum CoolerMode {
    #[default]
    CurveAndGuard,
    CurveOnly,
    Default,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct CoolerSettings {
    pub mode: CoolerMode,
}
