//! Wykrywanie dysków (lokalnie i na Pi) na podstawie `lsblk -J`.

use anyhow::{Context, Result};
use serde_json::Value;

pub const LSBLK_ARGS: &[&str] = &["-J", "-b", "-o", "NAME,PATH,SIZE,TYPE,TRAN,RM,HOTPLUG,MODEL,MOUNTPOINTS"];

/// Punkty montowania, których obecność oznacza dysk systemowy.
const SYSTEM_MOUNTS: &[&str] = &["/", "/boot", "/boot/efi", "/boot/firmware", "/home", "/usr", "/var", "[SWAP]"];

#[derive(Clone, Debug)]
pub struct Disk {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub tran: String,
    pub model: String,
    pub removable: bool,
    /// Wszystkie punkty montowania dysku i jego partycji.
    pub mountpoints: Vec<String>,
    pub is_system: bool,
}

impl Disk {
    pub fn label(&self) -> String {
        let tran = if self.tran.is_empty() { "?".into() } else { self.tran.to_uppercase() };
        let model = if self.model.is_empty() { "(bez nazwy)" } else { self.model.as_str() };
        format!("{}  –  {}  [{}]  {}", self.path, crate::util::human_bytes(self.size), tran, model)
    }

    /// Czy dysk wygląda na nośnik wymienny (karta SD / pendrive / adapter NVMe-USB).
    pub fn looks_removable(&self) -> bool {
        self.removable || matches!(self.tran.as_str(), "usb" | "mmc" | "sdio")
    }
}

fn as_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "1" || s == "true",
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        _ => false,
    }
}

fn as_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn as_str(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn collect_mounts(dev: &Value, out: &mut Vec<String>) {
    for key in ["mountpoints", "mountpoint"] {
        match dev.get(key) {
            Some(Value::Array(a)) => out.extend(a.iter().filter_map(|m| m.as_str().map(str::to_string))),
            Some(Value::String(s)) => out.push(s.clone()),
            _ => {}
        }
    }
    if let Some(Value::Array(ch)) = dev.get("children") {
        for c in ch {
            collect_mounts(c, out);
        }
    }
}

/// Parsuje wynik `lsblk -J ...` i zwraca dyski (bez loop/zram/rom).
pub fn parse_lsblk(json: &str) -> Result<Vec<Disk>> {
    let v: Value = serde_json::from_str(json).context("nieprawidłowy JSON z lsblk")?;
    let mut out = Vec::new();
    for d in v.get("blockdevices").and_then(Value::as_array).into_iter().flatten() {
        if as_str(d.get("type")) != "disk" {
            continue;
        }
        let name = as_str(d.get("name"));
        if name.starts_with("zram") || name.starts_with("loop") || name.starts_with("ram") {
            continue;
        }
        let size = as_u64(d.get("size"));
        if size == 0 {
            continue;
        }
        let mut mounts = Vec::new();
        collect_mounts(d, &mut mounts);
        let is_system = mounts.iter().any(|m| SYSTEM_MOUNTS.contains(&m.as_str()));
        let path = {
            let p = as_str(d.get("path"));
            if p.is_empty() { format!("/dev/{name}") } else { p }
        };
        out.push(Disk {
            name,
            path,
            size,
            tran: as_str(d.get("tran")),
            model: as_str(d.get("model")),
            removable: as_bool(d.get("rm")) || as_bool(d.get("hotplug")),
            mountpoints: mounts,
            is_system,
        });
    }
    Ok(out)
}

pub fn list_local() -> Result<Vec<Disk>> {
    let out = std::process::Command::new("lsblk")
        .args(LSBLK_ARGS)
        .output()
        .context("nie można uruchomić lsblk")?;
    anyhow::ensure!(out.status.success(), "lsblk zakończył się błędem");
    parse_lsblk(&String::from_utf8_lossy(&out.stdout))
}

/// Ścieżka n-tej partycji (mmcblk0 → mmcblk0p1, sda → sda1, nvme0n1 → nvme0n1p1).
pub fn partition_path(disk: &str, n: u32) -> String {
    if disk.chars().last().is_some_and(|c| c.is_ascii_digit()) {
        format!("{disk}p{n}")
    } else {
        format!("{disk}{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_system_disk_and_removable() {
        let j = r#"{"blockdevices":[
          {"name":"nvme0n1","path":"/dev/nvme0n1","size":512110190592,"type":"disk","tran":"nvme","rm":false,"hotplug":false,"model":"Samsung","mountpoints":[null],
           "children":[{"name":"nvme0n1p2","type":"part","mountpoints":["/"]}]},
          {"name":"sdb","path":"/dev/sdb","size":"63864569856","type":"disk","tran":"usb","rm":"1","hotplug":"1","model":"SD Reader","mountpoints":[null],
           "children":[{"name":"sdb1","type":"part","mountpoints":["/media/u/bootfs"]}]},
          {"name":"zram0","size":100,"type":"disk"},
          {"name":"loop0","size":100,"type":"loop"}
        ]}"#;
        let d = parse_lsblk(j).unwrap();
        assert_eq!(d.len(), 2);
        assert!(d[0].is_system);
        assert!(!d[1].is_system);
        assert!(d[1].looks_removable());
        assert_eq!(d[1].size, 63864569856);
        assert_eq!(d[1].mountpoints, vec!["/media/u/bootfs".to_string()]);
    }

    #[test]
    fn partition_names() {
        assert_eq!(partition_path("/dev/sda", 1), "/dev/sda1");
        assert_eq!(partition_path("/dev/mmcblk0", 2), "/dev/mmcblk0p2");
        assert_eq!(partition_path("/dev/nvme0n1", 1), "/dev/nvme0n1p1");
    }
}
