//! Lista systemów z oficjalnego repozytorium Raspberry Pi Imager.

use anyhow::{Context, Result};
use serde::Deserialize;

pub const OS_LIST_URL: &str = "https://downloads.raspberrypi.com/os_list_imagingutility_v4.json";

/// Modele obsługiwane przez filtr (klucze `devices` z listy Imagera).
pub const DEVICE_MODELS: &[(&str, &str)] = &[
    ("pi5-64bit", "Raspberry Pi 5 (64-bit)"),
    ("pi5-32bit", "Raspberry Pi 5 (32-bit)"),
    ("pi4-64bit", "Raspberry Pi 4 (64-bit)"),
    ("pi4-32bit", "Raspberry Pi 4 (32-bit)"),
    ("pi3-64bit", "Raspberry Pi 3 (64-bit)"),
];

#[derive(Deserialize)]
struct OsListRoot {
    os_list: Vec<RawEntry>,
}

#[derive(Deserialize)]
struct RawEntry {
    name: String,
    #[serde(default)]
    description: String,
    url: Option<String>,
    extract_size: Option<u64>,
    extract_sha256: Option<String>,
    image_download_size: Option<u64>,
    image_download_sha256: Option<String>,
    release_date: Option<String>,
    init_format: Option<String>,
    #[serde(default)]
    devices: Vec<String>,
    #[serde(default)]
    subitems: Vec<RawEntry>,
}

/// Sposób konfiguracji pierwszego uruchomienia obsługiwany przez dany obraz.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum InitFormat {
    /// Raspberry Pi OS Trixie+ (cloud-init z modułami RPi, NetworkManager)
    CloudInitRpi,
    /// Ubuntu Server itp. (cloud-init + netplan)
    CloudInit,
    /// Raspberry Pi OS Legacy (Bookworm): userconf.txt + pliki w rootfs
    Systemd,
    /// Brak wsparcia dla personalizacji
    None,
}

impl InitFormat {
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("cloudinit-rpi") => Self::CloudInitRpi,
            Some("cloudinit") => Self::CloudInit,
            Some("systemd") => Self::Systemd,
            _ => Self::None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::CloudInitRpi => "cloud-init (RPi)",
            Self::CloudInit => "cloud-init",
            Self::Systemd => "systemd (legacy)",
            Self::None => "brak personalizacji",
        }
    }
}

#[derive(Clone, Debug)]
pub struct OsImage {
    pub category: String,
    pub name: String,
    pub description: String,
    pub url: String,
    pub extract_size: Option<u64>,
    pub extract_sha256: Option<String>,
    pub download_size: Option<u64>,
    pub download_sha256: Option<String>,
    pub release_date: String,
    pub init_format: InitFormat,
}

impl OsImage {
    pub fn file_name(&self) -> String {
        self.url.rsplit('/').next().unwrap_or("image.img.xz").to_string()
    }
}

fn flatten(entries: Vec<RawEntry>, category: &str, model: &str, out: &mut Vec<OsImage>) {
    for e in entries {
        if !e.subitems.is_empty() {
            let cat = if category.is_empty() { e.name.clone() } else { format!("{category} › {}", e.name) };
            flatten(e.subitems, &cat, model, out);
            continue;
        }
        let Some(url) = e.url else { continue };
        if !e.devices.is_empty() && !e.devices.iter().any(|d| d == model) {
            continue;
        }
        // Obsługujemy obrazy .img oraz .img.xz (pozostałe: zip, narzędzia bootloadera – pomijamy).
        if !(url.ends_with(".img.xz") || url.ends_with(".img")) {
            continue;
        }
        // Personalizacja „systemd”/„cloudinit-rpi” zakłada układ partycji i usługi Raspberry Pi OS
        // (userconf.txt, rootfs na p2, NetworkManager) – dla obrazów firm trzecich (Armbian, DietPi…)
        // byłaby niepoprawna, więc ją wyłączamy.
        let official = url.starts_with("https://downloads.raspberrypi.com/");
        let mut init_format = InitFormat::parse(e.init_format.as_deref());
        if matches!(init_format, InitFormat::Systemd | InitFormat::CloudInitRpi) && !official {
            init_format = InitFormat::None;
        }
        out.push(OsImage {
            category: if category.is_empty() { "Raspberry Pi OS".into() } else { category.to_string() },
            name: e.name,
            description: e.description,
            url,
            extract_size: e.extract_size,
            extract_sha256: e.extract_sha256.map(|s| s.to_lowercase()),
            download_size: e.image_download_size,
            download_sha256: e.image_download_sha256.map(|s| s.to_lowercase()),
            release_date: e.release_date.unwrap_or_default(),
            init_format,
        });
    }
}

pub fn parse(json: &[u8], model: &str) -> Result<Vec<OsImage>> {
    let root: OsListRoot = serde_json::from_slice(json).context("nieprawidłowy format listy systemów")?;
    let mut out = Vec::new();
    flatten(root.os_list, "", model, &mut out);
    Ok(out)
}

pub fn fetch(model: &str) -> Result<Vec<OsImage>> {
    let client = super::download::http_client()?;
    let body = client
        .get(OS_LIST_URL)
        .send()
        .and_then(|r| r.error_for_status())
        .context("nie udało się pobrać listy systemów")?
        .bytes()?;
    parse(&body, model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_and_filters_model() {
        let json = br#"{"os_list":[
          {"name":"Raspberry Pi OS (64-bit)","url":"https://downloads.raspberrypi.com/a.img.xz","devices":["pi5-64bit"],
           "init_format":"cloudinit-rpi","extract_sha256":"AB","release_date":"2026-12-01"},
          {"name":"Other","subitems":[
             {"name":"Lite","url":"https://downloads.raspberrypi.com/b.img.xz","devices":["pi5-64bit"],"init_format":"systemd"},
             {"name":"Pi4 only","url":"https://x/c.img.xz","devices":["pi4-64bit"]}]},
          {"name":"Misc utility","url":"https://x/boot.zip","devices":["pi5-64bit"]}
        ]}"#;
        let l = parse(json, "pi5-64bit").unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].init_format, InitFormat::CloudInitRpi);
        assert_eq!(l[0].extract_sha256.as_deref(), Some("ab"));
        assert_eq!(l[1].category, "Other");
        assert_eq!(l[1].init_format, InitFormat::Systemd);
    }

    #[test]
    fn third_party_systemd_images_get_no_customisation() {
        let json = br#"{"os_list":[{"name":"Armbian","url":"https://dl.armbian.com/a.img.xz","devices":["pi5-64bit"],"init_format":"systemd"},
          {"name":"Ubuntu Server","url":"http://cdimage.ubuntu.com/u.img.xz","devices":["pi5-64bit"],"init_format":"cloudinit"}]}"#;
        let l = parse(json, "pi5-64bit").unwrap();
        assert_eq!(l[0].init_format, InitFormat::None);
        assert_eq!(l[1].init_format, InitFormat::CloudInit);
    }
}
