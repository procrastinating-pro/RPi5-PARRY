//! Docker (dawny install_docker.sh) i operacje systemowe na Pi.

use anyhow::Result;

use crate::remote::{RemoteScript, Ssh};
use crate::task::TaskCtx;

const INSTALL_DOCKER: &str = r#"
export DEBIAN_FRONTEND=noninteractive
msg "Aktualizacja systemu i zależności"
apt-get update -y
apt-get full-upgrade -y -o Dpkg::Options::="--force-confdef" -o Dpkg::Options::="--force-confold"
apt-get install -y ca-certificates curl python3 sqlite3 rsync parted
apt-get autoremove -y

if command -v docker >/dev/null 2>&1; then
  ok "Docker już zainstalowany: $(docker --version)"
else
  msg "Dodawanie repozytorium Docker"
  install -m 0755 -d /etc/apt/keyrings
  curl -fsSL https://download.docker.com/linux/debian/gpg -o /etc/apt/keyrings/docker.asc
  chmod a+r /etc/apt/keyrings/docker.asc
  echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/debian $(. /etc/os-release && echo "$VERSION_CODENAME") stable" \
    > /etc/apt/sources.list.d/docker.list
  apt-get update -y
  msg "Instalacja Docker Engine + Compose v2"
  apt-get install -y docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
fi

msg "Rotacja logów kontenerów (scalanie /etc/docker/daemon.json)"
daemon_json_merge '{"log-driver": "json-file", "log-opts": {"max-size": "10m", "max-file": "3"}}'
systemctl enable docker
systemctl restart docker

if id -nG "$OWNER" | grep -qw docker; then
  ok "Użytkownik $OWNER należy do grupy docker"
else
  usermod -aG docker "$OWNER"
  ok "Dodano $OWNER do grupy docker (zadziała po ponownym zalogowaniu)"
fi

systemctl enable --now fstrim.timer
if [ "$MAINT" = 1 ]; then
  # 05:00 – po backupie (03:00), gravity Pi-hole (03:30) i Watchtowerze (04:00)
  cat > /etc/cron.d/auto-system-maintenance <<'EOF'
SHELL=/bin/bash
PATH=/usr/local/sbin:/usr/local/bin:/sbin:/bin:/usr/sbin:/usr/bin
0 5 * * * root (echo "=== AUTO-UPDATE START: $(date) ===" && DEBIAN_FRONTEND=noninteractive apt-get update -y && DEBIAN_FRONTEND=noninteractive apt-get full-upgrade -y -o Dpkg::Options::="--force-confdef" -o Dpkg::Options::="--force-confold" && apt-get autoremove -y && apt-get autoclean -y && docker image prune -f && echo "=== AUTO-UPDATE KONIEC: $(date) ===") >> /var/log/auto-update.log 2>&1
EOF
  chmod 644 /etc/cron.d/auto-system-maintenance
  ok "Automatyczne aktualizacje: codziennie 05:00 (/var/log/auto-update.log)"
else
  rm -f /etc/cron.d/auto-system-maintenance
fi
docker --version
docker compose version
"#;

pub fn install_docker(ssh: &Ssh, maintenance: bool, t: &TaskCtx) -> Result<()> {
    let s = RemoteScript::new().env("OWNER", &ssh.user).flag("MAINT", maintenance).body(INSTALL_DOCKER).build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

pub fn update_system(ssh: &Ssh, t: &TaskCtx) -> Result<()> {
    let s = RemoteScript::new()
        .body(
            "export DEBIAN_FRONTEND=noninteractive\napt-get update -y\napt-get full-upgrade -y -o Dpkg::Options::=\"--force-confdef\" -o Dpkg::Options::=\"--force-confold\"\napt-get autoremove -y\n[ -f /var/run/reboot-required ] && warn \"Wymagany restart\" || ok \"Restart nie jest wymagany\"\n",
        )
        .build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

pub fn power(ssh: &Ssh, reboot: bool, t: &TaskCtx) -> Result<()> {
    let cmd = if reboot { "systemctl reboot" } else { "systemctl poweroff" };
    // Połączenie zostanie zerwane – to oczekiwane.
    let s = RemoteScript::new().body(&format!("(sleep 1; {cmd}) >/dev/null 2>&1 &\nok \"Polecenie wysłane\"\n")).build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

pub fn test_connection(ssh: &Ssh, t: &TaskCtx) -> Result<()> {
    let out = ssh.run("echo \"Połączono z $(hostname) jako $(whoami)\"; . /etc/os-release; echo \"System: $PRETTY_NAME, jądro $(uname -r)\"", false, None)?;
    t.log(out.trim());
    ssh.run("true", true, None)?;
    t.log("sudo bez hasła: OK");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn scripts_parse() {
        let s = crate::remote::RemoteScript::new().env("OWNER", "t").flag("MAINT", true).body(super::INSTALL_DOCKER).build();
        let st = std::process::Command::new("bash").args(["-n", "-c", &s]).status().unwrap();
        assert!(st.success());
    }
}
