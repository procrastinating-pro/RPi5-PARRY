//! Chłodzenie Active Cooler + strażnik temperatury NVMe (dawne setup_cooler.sh / diagnose_and_fix_fan.sh).

use anyhow::Result;

use crate::config::CoolerMode;
use crate::remote::{RemoteScript, Ssh};
use crate::task::TaskCtx;

/// Krzywa wentylatora: start od 38°C na ~28% mocy, aby przedmuchiwać radiator NVMe.
pub const CURVE_BLOCK: &str = "# === KONFIGURACJA ACTIVE COOLER ===
dtparam=cooling_fan=on
dtparam=fan_temp0=38000,fan_temp0_hyst=3000,fan_temp0_speed=72
dtparam=fan_temp1=48000,fan_temp1_hyst=4000,fan_temp1_speed=115
dtparam=fan_temp2=58000,fan_temp2_hyst=4000,fan_temp2_speed=175
dtparam=fan_temp3=68000,fan_temp3_hyst=5000,fan_temp3_speed=255
# === KONIEC ACTIVE COOLER ===
";

/// Strażnik czyta temperaturę NVMe z hwmon (bez zależności od nvme-cli).
const GUARD: &str = r#"#!/bin/bash
# RPi5-PARRY: strażnik temperatury radiatora NVMe dla Raspberry Pi 5
COOL=/sys/class/thermal/cooling_device0/cur_state
nvme_temp() {
  for n in /sys/class/hwmon/hwmon*/name; do
    if grep -qi '^nvme' "$n" 2>/dev/null; then
      echo $(( $(cat "$(dirname "$n")/temp1_input") / 1000 )); return
    fi
  done
  echo 0
}
while true; do
  if [ -w "$COOL" ]; then
    N=$(nvme_temp)
    C=$(( $(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null || echo 0) / 1000 ))
    if   [ "$N" -ge 62 ] || [ "$C" -ge 68 ]; then echo 4 > "$COOL"
    elif [ "$N" -ge 56 ] || [ "$C" -ge 58 ]; then echo 3 > "$COOL"
    elif [ "$N" -ge 50 ] || [ "$C" -ge 48 ]; then echo 2 > "$COOL"
    elif [ "$N" -ge 42 ] || [ "$C" -ge 38 ]; then echo 1 > "$COOL"
    fi
  fi
  sleep 10
done
"#;

const UNIT: &str = "[Unit]
Description=RPi5-PARRY NVMe Thermal Fan Guard
After=multi-user.target

[Service]
Type=simple
ExecStart=/usr/local/sbin/nvme-fan-guard.sh
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
";

const APPLY_PRE: &str = r#"
if [ -f /boot/firmware/config.txt ]; then CFG=/boot/firmware/config.txt
elif [ -f /boot/config.txt ]; then CFG=/boot/config.txt
else warn "Nie znaleziono config.txt"; exit 1; fi
cp "$CFG" "$CFG.bak-parry"
sed -i '/# === KONFIGURACJA ACTIVE COOLER ===/,/# === KONIEC ACTIVE COOLER ===/d' "$CFG"
sed -i '/^dtparam=cooling_fan/d; /^dtparam=fan_temp/d' "$CFG"
if [ "$CURVE" = 1 ]; then
  printf '\n%s' "$CURVE_BLOCK" >> "$CFG"
  ok "Zapisano krzywą wentylatora w $CFG (kopia: $CFG.bak-parry)"
else
  ok "Przywrócono domyślne sterowanie wentylatorem w $CFG"
fi
"#;

const APPLY_POST: &str = r#"
if [ "$GUARD" = 1 ]; then
  systemctl daemon-reload
  systemctl enable nvme-fan-guard.service
  systemctl restart nvme-fan-guard.service
  ok "Usługa nvme-fan-guard aktywna"
else
  systemctl disable --now nvme-fan-guard.service 2>/dev/null || true
  rm -f /etc/systemd/system/nvme-fan-guard.service /usr/local/sbin/nvme-fan-guard.sh
  systemctl daemon-reload
fi
warn "Zmiany w config.txt zadziałają po restarcie Raspberry Pi."
"#;

pub fn apply(ssh: &Ssh, mode: CoolerMode, t: &TaskCtx) -> Result<()> {
    let curve = mode != CoolerMode::Default;
    let guard = mode == CoolerMode::CurveAndGuard;
    let mut s = RemoteScript::new()
        .flag("CURVE", curve)
        .flag("GUARD", guard)
        .env("CURVE_BLOCK", CURVE_BLOCK)
        .body(APPLY_PRE);
    if guard {
        s = s
            .file("/usr/local/sbin/nvme-fan-guard.sh", GUARD, "755")
            .file("/etc/systemd/system/nvme-fan-guard.service", UNIT, "644");
    }
    ssh.run(&s.body(APPLY_POST).build(), true, Some(t))?;
    Ok(())
}

/// Diagnostyka wentylatora (tylko odczyt).
pub fn diagnose(ssh: &Ssh, t: &TaskCtx) -> Result<()> {
    let s = r#"
for f in /boot/firmware/config.txt /boot/config.txt; do
  [ -f "$f" ] && { echo "== $f"; grep -nE 'fan|cooling|pciex1' "$f" | grep -v '^[0-9]*:#' || echo "(brak wpisów)"; }
done
echo "== Wentylator"
echo "RPM: $(cat /sys/devices/platform/cooling_fan/hwmon/*/fan1_input 2>/dev/null || echo brak)"
echo "PWM: $(cat /sys/devices/platform/cooling_fan/hwmon/*/pwm1 2>/dev/null || echo brak)"
echo "Stan chłodzenia: $(cat /sys/class/thermal/cooling_device0/cur_state 2>/dev/null)/$(cat /sys/class/thermal/cooling_device0/max_state 2>/dev/null)"
echo "CPU: $(( $(cat /sys/class/thermal/thermal_zone0/temp) / 1000 ))°C"
echo "nvme-fan-guard: $(systemctl is-active nvme-fan-guard.service 2>/dev/null || true)"
echo "Throttling: $(vcgencmd get_throttled 2>/dev/null || echo brak vcgencmd)"
"#;
    ssh.run(s, false, Some(t))?;
    Ok(())
}
