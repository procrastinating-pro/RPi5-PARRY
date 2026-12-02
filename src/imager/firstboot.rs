//! Personalizacja pierwszego uruchomienia (odpowiednik "OS customisation" z Raspberry Pi Imager
//! oraz dawnego rpi5_configurator.sh). Plan jest liczony bez uprawnień roota, a wykonuje go
//! pomocnik (helper.rs) po zapisaniu obrazu.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Write;
use std::process::{Command, Stdio};

use super::oslist::InitFormat;
use crate::config::ImagerSettings;
use crate::util;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileSpec {
    pub path: String,
    pub content: String,
    pub mode: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct FirstBootPlan {
    /// Pliki na partycji bootfs (nazwy względne).
    pub boot_files: Vec<FileSpec>,
    /// Tekst dopisywany na końcu config.txt.
    pub config_txt_append: String,
    /// Pliki w rootfs (ścieżki absolutne) – tylko dla obrazów legacy (systemd).
    pub root_files: Vec<FileSpec>,
    /// Dowiązania symboliczne w rootfs: (ścieżka, cel).
    pub root_symlinks: Vec<(String, String)>,
}

impl FirstBootPlan {
    pub fn needs_rootfs(&self) -> bool {
        !self.root_files.is_empty() || !self.root_symlinks.is_empty()
    }
}

pub const NVME_BLOCK_START: &str = "# === RPi5-PARRY: NVMe HAT+ ===";
pub const NVME_BLOCK_END: &str = "# === KONIEC RPi5-PARRY: NVMe HAT+ ===";

/// Hash SHA-512-crypt hasła (hasło przekazywane przez stdin, nie przez argumenty procesu).
fn hash_password(pass: &str) -> Result<String> {
    let mut child = Command::new("openssl")
        .args(["passwd", "-6", "-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("nie znaleziono polecenia openssl (potrzebne do zahashowania hasła)")?;
    child.stdin.take().unwrap().write_all(format!("{pass}\n").as_bytes())?;
    let out = child.wait_with_output()?;
    anyhow::ensure!(out.status.success(), "openssl passwd zakończył się błędem");
    let h = String::from_utf8(out.stdout)?.trim().to_string();
    anyhow::ensure!(h.starts_with("$6$"), "nieoczekiwany wynik openssl passwd");
    Ok(h)
}

fn new_uuid() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "6f1c2c4e-8e0b-4c39-9d0e-6a1a2b3c4d5e".into())
}

fn nm_keyfile(s: &ImagerSettings) -> String {
    let dns: Vec<String> = util::split_list(&s.dns);
    format!(
        "[connection]\nid=static-eth0\nuuid={}\ntype=ethernet\ninterface-name=eth0\nautoconnect=true\nautoconnect-priority=100\n\n\
         [ethernet]\n\n[ipv4]\nmethod=manual\naddress1={},{}\ndns={};\n\n[ipv6]\nmethod=auto\n",
        new_uuid(),
        s.ip_cidr,
        s.gateway,
        dns.join(";")
    )
}

fn read_pubkey(s: &ImagerSettings) -> Result<Option<String>> {
    if s.ssh_pubkey_path.trim().is_empty() {
        return Ok(None);
    }
    let k = std::fs::read_to_string(s.ssh_pubkey_path.trim())
        .with_context(|| format!("nie można odczytać klucza {}", s.ssh_pubkey_path))?;
    let k = k.trim().to_string();
    if !(k.starts_with("ssh-") || k.starts_with("ecdsa-") || k.starts_with("sk-")) {
        bail!("plik {} nie wygląda na klucz publiczny SSH (.pub)", s.ssh_pubkey_path);
    }
    Ok(Some(k))
}

pub fn validate(s: &ImagerSettings) -> Result<()> {
    util::validate_hostname(&s.hostname)?;
    util::validate_username(&s.username)?;
    if s.password.is_empty() {
        bail!("Hasło użytkownika nie może być puste");
    }
    if s.password != s.password2 {
        bail!("Hasła użytkownika nie są identyczne");
    }
    if s.static_ip {
        util::validate_cidr("Adres IP", &s.ip_cidr)?;
        util::validate_ipv4("Brama", &s.gateway)?;
        for d in util::split_list(&s.dns) {
            util::validate_ipv4("DNS", &d)?;
        }
    }
    if !s.timezone.is_empty() && !s.timezone.chars().all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c)) {
        bail!("Nieprawidłowa strefa czasowa '{}'", s.timezone);
    }
    if !s.ssh_password_auth && s.ssh_pubkey_path.trim().is_empty() {
        bail!("Wyłączono logowanie hasłem przez SSH, ale nie wskazano klucza publicznego");
    }
    Ok(())
}

fn config_txt_block(s: &ImagerSettings) -> String {
    let mut out = String::new();
    if s.nvme_pcie {
        out.push_str(&format!("\n{NVME_BLOCK_START}\ndtparam=pciex1\n"));
        if s.pcie_gen3 {
            out.push_str("dtparam=pciex1_gen=3\n");
        }
        out.push_str(&format!("{NVME_BLOCK_END}\n"));
    }
    if s.cooler_curve {
        out.push('\n');
        out.push_str(crate::stack::cooler::CURVE_BLOCK);
    }
    out
}

pub fn build(s: &ImagerSettings, fmt: InitFormat) -> Result<FirstBootPlan> {
    validate(s)?;
    let hash = hash_password(&s.password)?;
    let key = read_pubkey(s)?;
    let mut plan = FirstBootPlan { config_txt_append: config_txt_block(s), ..Default::default() };

    // Plik "ssh" działa we wszystkich wydaniach Raspberry Pi OS (sshswitch).
    plan.boot_files.push(FileSpec { path: "ssh".into(), content: String::new(), mode: 0o644 });

    match fmt {
        InitFormat::CloudInitRpi | InitFormat::CloudInit => {
            let mut user = json!({
                "name": s.username,
                "groups": "users,adm,dialout,audio,netdev,video,plugdev,cdrom,games,input,gpio,spi,i2c,render,sudo",
                "shell": "/bin/bash",
                "lock_passwd": false,
                "passwd": hash,
                "sudo": "ALL=(ALL) NOPASSWD:ALL",
            });
            if let Some(k) = &key {
                user["ssh_authorized_keys"] = json!([k]);
            }
            let mut ud = json!({
                "hostname": s.hostname,
                "manage_etc_hosts": true,
                "users": [user],
                "ssh_pwauth": s.ssh_password_auth,
                "runcmd": [["systemctl", "enable", "--now", "ssh"]],
            });
            if !s.timezone.is_empty() {
                ud["timezone"] = json!(s.timezone);
            }
            if !s.keyboard.is_empty() {
                ud["keyboard"] = json!({ "layout": s.keyboard });
            }
            if s.static_ip && fmt == InitFormat::CloudInitRpi {
                // Raspberry Pi OS używa NetworkManagera – zapisujemy natywny keyfile.
                ud["write_files"] = json!([{
                    "path": "/etc/NetworkManager/system-connections/static-eth0.nmconnection",
                    "permissions": "0600",
                    "owner": "root:root",
                    "content": nm_keyfile(s),
                }]);
                ud["runcmd"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(["sh", "-c", "nmcli connection reload && nmcli connection up static-eth0 || true"]));
            }
            let yaml = serde_yaml::to_string(&ud)?;
            plan.boot_files.push(FileSpec {
                path: "user-data".into(),
                content: format!("#cloud-config\n# Wygenerowano przez RPi5-PARRY\n{yaml}"),
                mode: 0o644,
            });
            plan.boot_files.push(FileSpec {
                path: "meta-data".into(),
                content: format!("instance-id: rpi5-parry-{}\nlocal-hostname: {}\n", util::random_hex(6)?, s.hostname),
                mode: 0o644,
            });
            if s.static_ip && fmt == InitFormat::CloudInit {
                let dns = util::split_list(&s.dns);
                let net = json!({
                    "network": {
                        "version": 2,
                        "ethernets": { "eth0": {
                            "dhcp4": false,
                            "addresses": [s.ip_cidr],
                            "routes": [{ "to": "default", "via": s.gateway }],
                            "nameservers": { "addresses": dns },
                            "optional": true,
                        }}
                    }
                });
                plan.boot_files.push(FileSpec {
                    path: "network-config".into(),
                    content: serde_yaml::to_string(&net)?,
                    mode: 0o644,
                });
            }
        }
        InitFormat::Systemd => {
            plan.boot_files.push(FileSpec {
                path: "userconf.txt".into(),
                content: format!("{}:{}\n", s.username, hash),
                mode: 0o644,
            });
            plan.root_files.push(FileSpec { path: "/etc/hostname".into(), content: format!("{}\n", s.hostname), mode: 0o644 });
            plan.root_files.push(FileSpec {
                path: "/etc/hosts".into(),
                content: format!(
                    "127.0.0.1\tlocalhost\n::1\t\tlocalhost ip6-localhost ip6-loopback\nff02::1\t\tip6-allnodes\nff02::2\t\tip6-allrouters\n\n127.0.1.1\t{}\n",
                    s.hostname
                ),
                mode: 0o644,
            });
            if s.static_ip {
                plan.root_files.push(FileSpec {
                    path: "/etc/NetworkManager/system-connections/static-eth0.nmconnection".into(),
                    content: nm_keyfile(s),
                    mode: 0o600,
                });
            }
            // Użytkownik powstaje dopiero przy pierwszym starcie, więc klucz trafia do
            // /etc/ssh/authorized_keys/<user>, a sshd dostaje dodatkową ścieżkę.
            let mut sshd = String::from("# RPi5-PARRY\nAuthorizedKeysFile .ssh/authorized_keys /etc/ssh/authorized_keys/%u\n");
            if !s.ssh_password_auth {
                sshd.push_str("PasswordAuthentication no\n");
            }
            plan.root_files.push(FileSpec { path: "/etc/ssh/sshd_config.d/10-rpi5-parry.conf".into(), content: sshd, mode: 0o644 });
            if let Some(k) = key {
                plan.root_files.push(FileSpec {
                    path: format!("/etc/ssh/authorized_keys/{}", s.username),
                    content: format!("{k}\n"),
                    mode: 0o644,
                });
            }
            if !s.timezone.is_empty() {
                plan.root_files.push(FileSpec { path: "/etc/timezone".into(), content: format!("{}\n", s.timezone), mode: 0o644 });
                plan.root_symlinks.push(("/etc/localtime".into(), format!("/usr/share/zoneinfo/{}", s.timezone)));
            }
        }
        InitFormat::None => bail!("Ten obraz nie obsługuje personalizacji – wyłącz ją albo wybierz Raspberry Pi OS"),
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> ImagerSettings {
        ImagerSettings {
            password: "tajne$haslo".into(),
            password2: "tajne$haslo".into(),
            ssh_pubkey_path: String::new(),
            username: "tomasz".into(),
            ..Default::default()
        }
    }

    #[test]
    fn cloudinit_rpi_plan() {
        let p = build(&settings(), InitFormat::CloudInitRpi).unwrap();
        let ud = p.boot_files.iter().find(|f| f.path == "user-data").unwrap();
        assert!(ud.content.starts_with("#cloud-config\n"));
        let v: serde_yaml::Value = serde_yaml::from_str(&ud.content).unwrap();
        assert_eq!(v["hostname"].as_str(), Some("rpi5-nvme"));
        assert!(v["users"][0]["passwd"].as_str().unwrap().starts_with("$6$"));
        assert!(v["write_files"][0]["content"].as_str().unwrap().contains("address1=192.168.1.250/24,192.168.1.1"));
        assert!(!p.needs_rootfs());
        assert!(p.config_txt_append.contains("dtparam=pciex1_gen=3"));
    }

    #[test]
    fn systemd_plan_uses_rootfs() {
        let p = build(&settings(), InitFormat::Systemd).unwrap();
        assert!(p.needs_rootfs());
        assert!(p.boot_files.iter().any(|f| f.path == "userconf.txt" && f.content.starts_with("tomasz:$6$")));
    }

    #[test]
    fn rejects_password_mismatch() {
        let mut s = settings();
        s.password2 = "inne".into();
        assert!(build(&s, InitFormat::CloudInitRpi).is_err());
    }
}
