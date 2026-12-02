//! Odczyt statystyk Pi (temperatury, obciążenie, pamięć, dyski, wentylator, kontenery).

use anyhow::Result;
use std::collections::HashMap;

use super::Ssh;

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub uptime_s: u64,
    pub cpu_pct: f32,
    pub cpu_temp: Option<f32>,
    pub nvme_temp: Option<f32>,
    pub load1: f32,
    pub mem_total_kb: u64,
    pub mem_avail_kb: u64,
    pub root_total: u64,
    pub root_used: u64,
    pub nas_total: u64,
    pub nas_used: u64,
    pub fan_rpm: Option<u32>,
    pub fan_pwm: Option<u32>,
    pub throttled: String,
    pub docker: Option<String>,
    pub containers_running: u32,
    pub containers_total: u32,
    pub backup_last: String,
    /// Liczniki do wykresów (przyrost między odczytami = przepustowość).
    pub net_if: String,
    pub net_rx: Option<u64>,
    pub net_tx: Option<u64>,
    pub disk_rd: Option<u64>,
    pub disk_wr: Option<u64>,
    /// Chwila odczytu (lokalnie) – pozwala odróżnić nowe próbki od starych.
    pub at: Option<std::time::Instant>,
}

const SCRIPT: &str = r#"
read -r _ a b c d e f g h _ < /proc/stat; t1=$((a+b+c+d+e+f+g+h)); i1=$((d+e))
sleep 0.5
read -r _ a b c d e f g h _ < /proc/stat; t2=$((a+b+c+d+e+f+g+h)); i2=$((d+e))
dt=$((t2-t1)); [ "$dt" -gt 0 ] || dt=1
echo "cpu_pct=$(( (1000*(dt-(i2-i1))/dt) ))"
echo "hostname=$(hostname)"
echo "os=$(. /etc/os-release 2>/dev/null; echo "$PRETTY_NAME")"
echo "kernel=$(uname -r)"
echo "uptime=$(cut -d. -f1 /proc/uptime)"
echo "cpu_temp=$(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null)"
for n in /sys/class/hwmon/hwmon*/name; do
  if grep -qi '^nvme' "$n" 2>/dev/null; then echo "nvme_temp=$(cat "$(dirname "$n")/temp1_input" 2>/dev/null)"; break; fi
done
echo "load1=$(cut -d' ' -f1 /proc/loadavg)"
awk '/^MemTotal/{print "mem_total="$2} /^MemAvailable/{print "mem_avail="$2}' /proc/meminfo
df -B1 --output=size,used / | awk 'NR==2{print "root_total="$1; print "root_used="$2}'
if [ -d /srv/nas ]; then df -B1 --output=size,used /srv/nas | awk 'NR==2{print "nas_total="$1; print "nas_used="$2}'; fi
echo "fan_rpm=$(cat /sys/devices/platform/cooling_fan/hwmon/*/fan1_input 2>/dev/null | head -n1)"
echo "fan_pwm=$(cat /sys/devices/platform/cooling_fan/hwmon/*/pwm1 2>/dev/null | head -n1)"
echo "throttled=$(vcgencmd get_throttled 2>/dev/null | cut -d= -f2)"
if command -v docker >/dev/null 2>&1; then
  echo "docker=$(docker --version 2>/dev/null | cut -d, -f1 | sed 's/Docker version //')"
  if docker ps -q >/dev/null 2>&1 || sudo -n docker ps -q >/dev/null 2>&1; then
    D="docker"; docker ps -q >/dev/null 2>&1 || D="sudo -n docker"
    echo "c_run=$($D ps -q | wc -l)"
    echo "c_all=$($D ps -aq | wc -l)"
  fi
fi
IF=$(ip -o route get 1.1.1.1 2>/dev/null | sed -n 's/.* dev \([^ ]*\).*/\1/p' | head -n1)
if [ -n "$IF" ] && [ -r "/sys/class/net/$IF/statistics/rx_bytes" ]; then
  echo "net_if=$IF"
  echo "net_rx=$(cat "/sys/class/net/$IF/statistics/rx_bytes")"
  echo "net_tx=$(cat "/sys/class/net/$IF/statistics/tx_bytes")"
fi
RD=$(lsblk -no PKNAME "$(findmnt -no SOURCE / 2>/dev/null)" 2>/dev/null | head -n1)
# sektory (512 B) jako surowy tekst – mawk wypisałby duże liczby w notacji wykładniczej
if [ -n "$RD" ]; then awk -v d="$RD" '$3==d{print "disk_rd_sect="$6; print "disk_wr_sect="$10; exit}' /proc/diskstats; fi
echo "backup_last=$(grep -h 'KONIEC BACKUPU\|BACKUP PRZERWANY\|POMINIĘTO' /var/log/homelab-backup.log 2>/dev/null | tail -n1)"
"#;

pub fn fetch(ssh: &Ssh) -> Result<Stats> {
    let out = ssh.run(SCRIPT, false, None)?;
    let kv: HashMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).collect();
    let num = |k: &str| kv.get(k).and_then(|v| v.trim().parse::<f64>().ok());
    let int = |k: &str| kv.get(k).and_then(|v| v.trim().parse::<u64>().ok());
    let s = |k: &str| kv.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
    Ok(Stats {
        hostname: s("hostname"),
        os: s("os"),
        kernel: s("kernel"),
        uptime_s: num("uptime").unwrap_or(0.0) as u64,
        cpu_pct: num("cpu_pct").unwrap_or(0.0) as f32 / 10.0,
        cpu_temp: num("cpu_temp").map(|v| v as f32 / 1000.0),
        nvme_temp: num("nvme_temp").map(|v| v as f32 / 1000.0),
        load1: num("load1").unwrap_or(0.0) as f32,
        mem_total_kb: num("mem_total").unwrap_or(0.0) as u64,
        mem_avail_kb: num("mem_avail").unwrap_or(0.0) as u64,
        root_total: num("root_total").unwrap_or(0.0) as u64,
        root_used: num("root_used").unwrap_or(0.0) as u64,
        nas_total: num("nas_total").unwrap_or(0.0) as u64,
        nas_used: num("nas_used").unwrap_or(0.0) as u64,
        fan_rpm: num("fan_rpm").map(|v| v as u32),
        fan_pwm: num("fan_pwm").map(|v| v as u32),
        throttled: s("throttled"),
        docker: kv.get("docker").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
        containers_running: num("c_run").unwrap_or(0.0) as u32,
        containers_total: num("c_all").unwrap_or(0.0) as u32,
        backup_last: s("backup_last"),
        net_if: s("net_if"),
        net_rx: int("net_rx"),
        net_tx: int("net_tx"),
        disk_rd: int("disk_rd_sect").map(|v| v * 512),
        disk_wr: int("disk_wr_sect").map(|v| v * 512),
        at: Some(std::time::Instant::now()),
    })
}

/// Rozszyfrowanie flag `vcgencmd get_throttled`.
pub fn throttled_text(hex: &str) -> String {
    let v = u32::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap_or(0);
    if hex.is_empty() {
        return "brak danych".into();
    }
    if v == 0 {
        return "OK".into();
    }
    let mut parts = Vec::new();
    if v & 0x1 != 0 { parts.push("ZA NISKIE NAPIĘCIE teraz"); }
    if v & 0x4 != 0 { parts.push("dławienie CPU teraz"); }
    if v & 0x8 != 0 { parts.push("limit temperatury teraz"); }
    if v & 0x10000 != 0 { parts.push("było za niskie napięcie"); }
    if v & 0x40000 != 0 { parts.push("było dławienie"); }
    if v & 0x80000 != 0 { parts.push("był limit temperatury"); }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn throttled() {
        assert_eq!(super::throttled_text("0x0"), "OK");
        assert!(super::throttled_text("0x50000").contains("było za niskie"));
    }
}

#[cfg(test)]
mod local_tests {
    /// Skrypt statystyk działa też na zwykłym Linuksie – sprawdzamy, że wypisuje klucze.
    #[test]
    fn stats_script_runs_locally() {
        let out = std::process::Command::new("bash").args(["-c", super::SCRIPT]).output().unwrap();
        let s = String::from_utf8_lossy(&out.stdout);
        assert!(s.contains("cpu_pct="), "{s}");
        assert!(s.contains("mem_total="), "{s}");
        assert!(s.contains("root_total="), "{s}");
    }
}
