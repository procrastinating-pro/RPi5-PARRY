//! Deinstalacja (dawny uninstall_homelab.sh) – usuwa tylko to, co zainstalował program.

use anyhow::Result;

use crate::remote::{RemoteScript, Ssh};
use crate::task::TaskCtx;
use crate::util;

#[derive(Clone, Default)]
pub struct Options {
    pub homelab: bool,
    pub backup: bool,
    pub disable_userns: bool,
    /// Wymaga dodatkowego potwierdzenia w GUI.
    pub delete_nas: bool,
}

const SCRIPT: &str = r#"
down_stack() {  # $1 = katalog compose
  if [ -f "$1/docker-compose.yml" ]; then
    msg "Zatrzymywanie i usuwanie kontenerów z $1 (wraz z ich obrazami i wolumenami)"
    (cd "$1" && docker compose down -v --rmi all --remove-orphans) || true
  fi
  if [ -d "$1" ]; then rm -rf "$1"; ok "Usunięto $1"; fi
}

if [ "$HOMELAB" = 1 ]; then
  container_running tailscale && docker exec tailscale tailscale logout >/dev/null 2>&1 || true
  down_stack "$HOMELAB_DIR"
  for c in pihole samba-nas tailscale vaultwarden gitea gitea-db caddy watchtower; do
    docker rm -f "$c" >/dev/null 2>&1 || true
  done
  docker network rm homelab-net >/dev/null 2>&1 || true
  rm -f /etc/cron.d/pihole-gravity /etc/sysctl.d/99-tailscale.conf
  sysctl --system >/dev/null 2>&1 || true
  if [ -f /etc/systemd/resolved.conf.d/rpi5-parry-no-stub.conf ]; then
    rm -f /etc/systemd/resolved.conf.d/rpi5-parry-no-stub.conf
    ln -sf /run/systemd/resolve/stub-resolv.conf /etc/resolv.conf
    systemctl restart systemd-resolved || true
    ok "Przywrócono systemd-resolved"
  fi
fi

if [ "$BACKUP" = 1 ]; then
  rm -f /etc/cron.d/homelab-backup /usr/local/sbin/homelab-backup.sh /etc/homelab-backup.conf /etc/homelab-backup.key
  ok "Usunięto zadanie backupu (kopie na dysku USB pozostają nietknięte)"
fi

if [ "$USERNS" = 1 ] && grep -q '"userns-remap"' /etc/docker/daemon.json 2>/dev/null; then
  daemon_json_del userns-remap
  systemctl restart docker
  ok "Wyłączono userns-remap"
fi

if [ "$DELETE_NAS" = 1 ]; then
  rm -rf --one-file-system "$NAS_DIR"
  warn "Bezpowrotnie usunięto $NAS_DIR"
fi
ok "Deinstalacja zakończona"
"#;

pub fn run(ssh: &Ssh, o: &Options, homelab_dir: &str, nas_dir: &str, t: &TaskCtx) -> Result<()> {
    util::validate_abs_path("Katalog HomeLab", homelab_dir)?;
    if o.delete_nas {
        util::validate_abs_path("Katalog NAS", nas_dir)?;
    }
    let s = RemoteScript::new()
        .flag("HOMELAB", o.homelab)
        .flag("BACKUP", o.backup)
        .flag("USERNS", o.disable_userns)
        .flag("DELETE_NAS", o.delete_nas)
        .env("HOMELAB_DIR", homelab_dir)
        .env("NAS_DIR", nas_dir)
        .body(SCRIPT)
        .build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses() {
        let s = crate::remote::RemoteScript::new().body(super::SCRIPT).build();
        assert!(std::process::Command::new("bash").args(["-n", "-c", &s]).status().unwrap().success());
    }
}
