//! Backup na dysk USB + kreator przywracania (dawny setup_backup.sh).

use anyhow::{bail, Result};

use crate::imager::devices::{self, Disk};
use crate::remote::{RemoteScript, Ssh};
use crate::task::TaskCtx;
use crate::util;

pub const BACKUP_SCRIPT: &str = include_str!("../../assets/homelab-backup.sh");

pub fn backup_dir(mount: &str) -> String {
    format!("{}/homelab-backup", mount.trim_end_matches('/'))
}

pub fn list_disks(ssh: &Ssh) -> Result<Vec<Disk>> {
    let out = ssh.run(&format!("lsblk {}", devices::LSBLK_ARGS.join(" ")), false, None)?;
    devices::parse_lsblk(&out)
}

const FORMAT: &str = r#"
[ -b "/dev/$DEV" ] || { warn "/dev/$DEV nie istnieje"; exit 1; }
ROOT_SRC=$(findmnt -no SOURCE /)
ROOT_DISK=$(lsblk -no PKNAME "$ROOT_SRC" 2>/dev/null | head -n1)
BOOT_DISK=$(lsblk -no PKNAME "$(findmnt -no SOURCE /boot/firmware 2>/dev/null || echo /dev/null)" 2>/dev/null | head -n1 || true)
if [ "$DEV" = "$ROOT_DISK" ] || [ "$DEV" = "$BOOT_DISK" ]; then
  warn "BEZPIECZEŃSTWO: /dev/$DEV to dysk systemowy – formatowanie zablokowane"; exit 1
fi
command -v parted >/dev/null || apt-get install -y parted
msg "Odmontowywanie partycji /dev/$DEV"
for p in $(lsblk -lnpo NAME "/dev/$DEV" | tail -n +2); do umount "$p" 2>/dev/null || true; done
msg "Tworzenie GPT + ext4 ($LABEL)"
parted -s "/dev/$DEV" mklabel gpt
parted -s "/dev/$DEV" mkpart primary ext4 0% 100%
udevadm settle || sleep 2
case "$DEV" in *[0-9]) PART="/dev/${DEV}p1";; *) PART="/dev/${DEV}1";; esac
mkfs.ext4 -F -L "$LABEL" "$PART"
UUID=$(blkid -s UUID -o value "$PART")
[ -n "$UUID" ] || { warn "Nie odczytano UUID $PART"; exit 1; }
install -d "$MOUNT"
awk -v m="$MOUNT" '$2 != m' /etc/fstab > /etc/fstab.parry && cat /etc/fstab.parry > /etc/fstab && rm -f /etc/fstab.parry
echo "UUID=$UUID $MOUNT ext4 defaults,noatime,nofail,x-systemd.device-timeout=10 0 2" >> /etc/fstab
systemctl daemon-reload
mount "$MOUNT"
ok "Dysk /dev/$DEV sformatowany i zamontowany w $MOUNT (UUID=$UUID)"
"#;

pub fn format_disk(ssh: &Ssh, dev_name: &str, label: &str, mount: &str, t: &TaskCtx) -> Result<()> {
    util::validate_simple_name("Urządzenie", dev_name)?;
    util::validate_simple_name("Etykieta", label)?;
    util::validate_abs_path("Punkt montowania", mount)?;
    let s = RemoteScript::new().env("DEV", dev_name).env("LABEL", label).env("MOUNT", mount).body(FORMAT).build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

const INSTALL: &str = r#"
command -v sqlite3 >/dev/null && command -v rsync >/dev/null || { export DEBIAN_FRONTEND=noninteractive; apt-get install -y sqlite3 rsync; }
mountpoint -q "$BACKUP_MOUNT" || warn "UWAGA: $BACKUP_MOUNT nie jest teraz zamontowany – backup będzie pomijany, dopóki dysk nie zostanie podłączony."
( umask 077; printf '%s' "$ENC_PASS" > /etc/homelab-backup.key )
cat > /etc/homelab-backup.conf <<EOF
BACKUP_MOUNT="$BACKUP_MOUNT"
BACKUP_DIR="$BACKUP_DIR"
NAS_DIR="$NAS_DIR"
DOCKER_DIR="$DOCKER_DIR"
RETENTION_DAYS="$RETENTION_DAYS"
EOF
chmod 600 /etc/homelab-backup.conf
echo "0 3 * * * root /usr/local/sbin/homelab-backup.sh" > /etc/cron.d/homelab-backup
chmod 644 /etc/cron.d/homelab-backup
ok "Nocny backup skonfigurowany (03:00). Log: /var/log/homelab-backup.log"
"#;

pub struct InstallParams<'a> {
    pub mount: &'a str,
    pub nas_dir: &'a str,
    pub docker_dir: &'a str,
    pub retention_days: u32,
    pub password: &'a str,
}

pub fn install(ssh: &Ssh, p: &InstallParams, t: &TaskCtx) -> Result<()> {
    util::validate_abs_path("Punkt montowania", p.mount)?;
    util::validate_abs_path("Katalog NAS", p.nas_dir)?;
    util::validate_abs_path("Katalog Dockera", p.docker_dir)?;
    if p.password.chars().count() < 12 {
        bail!("Hasło szyfrowania musi mieć co najmniej 12 znaków");
    }
    let s = RemoteScript::new()
        .env("BACKUP_MOUNT", p.mount)
        .env("BACKUP_DIR", backup_dir(p.mount))
        .env("NAS_DIR", p.nas_dir)
        .env("DOCKER_DIR", p.docker_dir)
        .env("RETENTION_DAYS", p.retention_days)
        .env("ENC_PASS", p.password)
        .file("/usr/local/sbin/homelab-backup.sh", BACKUP_SCRIPT, "700")
        .body(INSTALL)
        .build();
    ssh.run(&s, true, Some(t))?;
    t.log("Zapisz hasło szyfrowania w Vaultwardenie i na kartce – bez niego nie odtworzysz baz.");
    Ok(())
}

pub fn run_now(ssh: &Ssh, t: &TaskCtx) -> Result<()> {
    let s = RemoteScript::new()
        .body(
            "[ -x /usr/local/sbin/homelab-backup.sh ] || { warn \"Backup nie jest skonfigurowany\"; exit 1; }\n\
             START=$(wc -l < /var/log/homelab-backup.log 2>/dev/null || echo 0)\n\
             RC=0; /usr/local/sbin/homelab-backup.sh || RC=$?\n\
             tail -n +$((START+1)) /var/log/homelab-backup.log\n\
             exit $RC\n",
        )
        .build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub configured: bool,
    pub mounted: bool,
    pub mount: String,
    pub backup_dir: String,
    pub snapshots: Vec<String>,
    pub disk_usage: String,
    pub log_tail: String,
}

/// Odczyt stanu backupu. Każdy krok toleruje brak plików (brak konfiguracji, logu
/// albo katalogu migawek przed pierwszym backupem) – skrypty działają z `set -euo pipefail`.
const STATUS: &str = r#"
CONF="${PARRY_BACKUP_CONF:-/etc/homelab-backup.conf}"
if [ -f "$CONF" ]; then . "$CONF"; echo "configured=1"; else echo "configured=0"; fi
echo "mount=${BACKUP_MOUNT:-}"
echo "backup_dir=${BACKUP_DIR:-}"
if [ -n "${BACKUP_MOUNT:-}" ] && mountpoint -q "$BACKUP_MOUNT"; then
  echo "mounted=1"
  echo "usage=$(df -h --output=used,size,pcent "$BACKUP_MOUNT" 2>/dev/null | tail -n1 | xargs || true)"
  if [ -d "${BACKUP_DIR:-}/snapshots" ]; then
    find "$BACKUP_DIR/snapshots" -mindepth 1 -maxdepth 1 -type d -printf 'snap=%f\n' | sort -r || true
  fi
else
  echo "mounted=0"
fi
if [ -f /var/log/homelab-backup.log ]; then
  tail -n 8 /var/log/homelab-backup.log | sed 's/^/log=/' || true
fi
"#;

pub fn status(ssh: &Ssh) -> Result<Status> {
    let out = ssh.run(&RemoteScript::new().body(STATUS).build(), true, None)?;
    Ok(parse_status(&out))
}

fn parse_status(out: &str) -> Status {
    let mut st = Status::default();
    let mut log = Vec::new();
    for l in out.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        match k {
            "configured" => st.configured = v == "1",
            "mounted" => st.mounted = v == "1",
            "mount" => st.mount = v.into(),
            "backup_dir" => st.backup_dir = v.into(),
            "usage" => st.disk_usage = v.into(),
            "snap" => st.snapshots.push(v.into()),
            "log" => log.push(v.to_string()),
            _ => {}
        }
    }
    st.log_tail = log.join("\n");
    st
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RestoreScope {
    All,
    Services,
    Vaultwarden,
    Gitea,
    PiholeCaddy,
    NasOnly,
}

impl RestoreScope {
    pub const ALL: [RestoreScope; 6] =
        [Self::All, Self::Services, Self::Vaultwarden, Self::Gitea, Self::PiholeCaddy, Self::NasOnly];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Wszystko (usługi + pliki NAS z lustra)",
            Self::Services => "Tylko usługi (Vaultwarden, Gitea, Pi-hole, Caddy)",
            Self::Vaultwarden => "Tylko Vaultwarden",
            Self::Gitea => "Tylko Gitea (PostgreSQL + repozytoria)",
            Self::PiholeCaddy => "Tylko Pi-hole i Caddy",
            Self::NasOnly => "Tylko pliki NAS z lustra",
        }
    }
    fn code(self) -> &'static str {
        match self {
            Self::All => "1",
            Self::Services => "2",
            Self::Vaultwarden => "3",
            Self::Gitea => "4",
            Self::PiholeCaddy => "5",
            Self::NasOnly => "6",
        }
    }
}

const RESTORE: &str = r#"
. /etc/homelab-backup.conf
SNAP_PATH="$BACKUP_DIR/snapshots/$SNAP"
[ -d "$SNAP_PATH" ] || { warn "Brak migawki $SNAP"; exit 1; }
RT=$(mktemp -d /var/tmp/homelab-restore.XXXXXX)
trap 'rm -rf "$RT"' EXIT
if [ "$SCOPE" != 6 ]; then
  ENC=$(find "$SNAP_PATH" -maxdepth 1 -name '*.tar.gz.enc' | head -n1)
  [ -n "$ENC" ] || { warn "Brak archiwum w migawce"; exit 1; }
  msg "Odszyfrowywanie $(basename "$ENC")"
  if ! openssl enc -d -aes-256-cbc -pbkdf2 -iter 100000 -in "$ENC" -pass env:DEC_PASS | tar -xzf - -C "$RT"; then
    warn "Błędne hasło lub uszkodzone archiwum"; exit 1
  fi
  ok "Archiwum odszyfrowane"
fi
REMAP_UID=""; REMAP_GID=""
if grep -q '"userns-remap"' /etc/docker/daemon.json 2>/dev/null; then
  REMAP_UID=$(awk -F: '$1=="dockremap"{print $2; exit}' /etc/subuid)
  REMAP_GID=$(awk -F: '$1=="dockremap"{print $2; exit}' /etc/subgid)
fi
# Zmienia właściciela tylko plików spoza zakresu dockremap (np. utworzonych przez roota hosta).
# Pliki należące już do użytkowników w kontenerach (postgres=70, git=1000, pihole…) zostają nietknięte.
remap_chown() {
  [ -n "$REMAP_UID" ] || return 0
  local cnt
  cnt=$(awk -F: '$1=="dockremap"{print $3; exit}' /etc/subuid 2>/dev/null || true)
  find "$@" \( -uid -"$REMAP_UID" -o -uid +"$((REMAP_UID + ${cnt:-65536} - 1))" \) -exec chown -h "$REMAP_UID:$REMAP_GID" {} +
}
in_scope() { case " $1 " in *" $SCOPE "*) return 0;; *) return 1;; esac; }

if in_scope "1 2 3" && [ -d "$RT/vaultwarden" ]; then
  msg "Przywracanie Vaultwarden"
  docker stop vaultwarden >/dev/null 2>&1 || true
  install -d "$DOCKER_DIR/vaultwarden"
  rm -f "$DOCKER_DIR/vaultwarden/db.sqlite3-wal" "$DOCKER_DIR/vaultwarden/db.sqlite3-shm"
  cp -a "$RT/vaultwarden/." "$DOCKER_DIR/vaultwarden/"
  remap_chown "$DOCKER_DIR/vaultwarden"
  docker start vaultwarden >/dev/null 2>&1 || true
  ok "Vaultwarden przywrócony"
fi
if in_scope "1 2 4" && [ -d "$RT/gitea" ]; then
  msg "Przywracanie Gitea"
  docker stop gitea >/dev/null 2>&1 || true
  if [ -d "$RT/gitea/data" ]; then
    install -d "$DOCKER_DIR/gitea/data"
    cp -a "$RT/gitea/data/." "$DOCKER_DIR/gitea/data/"
    remap_chown "$DOCKER_DIR/gitea/data"
  fi
  if [ -f "$RT/gitea/gitea_postgres.sql" ] && container_running gitea-db; then
    docker exec gitea-db psql -U gitea -d postgres -c "DROP DATABASE IF EXISTS gitea;" >/dev/null
    docker exec gitea-db psql -U gitea -d postgres -c "CREATE DATABASE gitea OWNER gitea;" >/dev/null
    docker exec -i gitea-db psql -q -U gitea -d gitea < "$RT/gitea/gitea_postgres.sql" >/dev/null
  else
    warn "Kontener gitea-db nie działa – pominięto import bazy (uruchom HomeLab i powtórz)"
  fi
  # SECRET_KEY z migawki (szyfruje m.in. sekrety 2FA) – podmiana w docker-compose.yml
  NEWK=$(cat "$RT/gitea/.secret_key" 2>/dev/null || true)
  OLDK=$(cat "$DOCKER_DIR/gitea/.secret_key" 2>/dev/null || true)
  if printf '%s' "$NEWK" | grep -Eq '^[A-Za-z0-9._+=-]+$' && [ "$NEWK" != "$OLDK" ]; then
    if [ -n "$OLDK" ] && [ -f "$DOCKER_DIR/docker-compose.yml" ] && grep -qF "$OLDK" "$DOCKER_DIR/docker-compose.yml"; then
      sed -i "s|$OLDK|$NEWK|" "$DOCKER_DIR/docker-compose.yml"
    fi
    install -m 600 "$RT/gitea/.secret_key" "$DOCKER_DIR/gitea/.secret_key"
    msg "Przywrócono klucz SECRET_KEY Gitea"
  fi
  if [ -f "$DOCKER_DIR/docker-compose.yml" ]; then
    (cd "$DOCKER_DIR" && docker compose up -d gitea >/dev/null 2>&1) || docker start gitea >/dev/null 2>&1 || true
  else
    docker start gitea >/dev/null 2>&1 || true
  fi
  ok "Gitea przywrócona"
fi
if in_scope "1 2 5"; then
  if [ -d "$RT/pihole" ]; then
    msg "Przywracanie Pi-hole"
    docker stop pihole >/dev/null 2>&1 || true
    install -d "$DOCKER_DIR/pihole"
    cp -a "$RT/pihole/." "$DOCKER_DIR/pihole/"
    remap_chown "$DOCKER_DIR/pihole"
    docker start pihole >/dev/null 2>&1 || true
    ok "Pi-hole przywrócony"
  fi
  if [ -d "$RT/caddy" ]; then
    msg "Przywracanie Caddy (wraz z lokalnym CA)"
    install -d "$DOCKER_DIR/caddy"
    cp -a "$RT/caddy/." "$DOCKER_DIR/caddy/"
    docker restart caddy >/dev/null 2>&1 || true
    ok "Caddy przywrócony"
  fi
fi
if in_scope "1 6"; then
  if [ -d "$BACKUP_DIR/nas-mirror" ]; then
    msg "Przywracanie plików NAS z lustra"
    install -d "$NAS_DIR"
    rsync -a "$BACKUP_DIR/nas-mirror/" "$NAS_DIR/"
    chown -R "$OWNER:$OWNER" "$NAS_DIR"
    ok "Pliki NAS przywrócone"
  else
    warn "Brak katalogu $BACKUP_DIR/nas-mirror"
  fi
fi
ok "Przywracanie zakończone"
"#;

pub fn restore(ssh: &Ssh, snapshot: &str, scope: RestoreScope, password: &str, t: &TaskCtx) -> Result<()> {
    if !snapshot.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) || snapshot.is_empty() {
        bail!("nieprawidłowa nazwa migawki");
    }
    if scope != RestoreScope::NasOnly && password.is_empty() {
        bail!("Podaj hasło szyfrowania backupu");
    }
    let s = RemoteScript::new()
        .env("SNAP", snapshot)
        .env("SCOPE", scope.code())
        .env("DEC_PASS", password)
        .env("OWNER", &ssh.user)
        .body(RESTORE)
        .build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bash_n(s: &str) -> bool {
        std::process::Command::new("bash").args(["-n", "-c", s]).status().unwrap().success()
    }

    /// Regresja: skonfigurowany i zamontowany dysk, ale bez katalogu migawek i bez logu
    /// (stan przed pierwszym backupem) – wcześniej skrypt kończył się kodem 2.
    #[test]
    fn status_before_first_backup() {
        let dir = std::env::temp_dir().join(format!("parry-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("backup.conf");
        std::fs::write(&conf, format!("BACKUP_MOUNT=\"/\"\nBACKUP_DIR=\"{}/brak\"\n", dir.display())).unwrap();
        let script = RemoteScript::new().env("PARRY_BACKUP_CONF", conf.display()).body(STATUS).build();
        let out = std::process::Command::new("bash").args(["-c", &script]).output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "kod {:?}, stderr: {}", out.status.code(), String::from_utf8_lossy(&out.stderr));
        let st = parse_status(&String::from_utf8_lossy(&out.stdout));
        assert!(st.configured);
        assert!(st.mounted);
        assert!(st.snapshots.is_empty());
    }

    #[test]
    fn scripts_parse() {
        assert!(bash_n(BACKUP_SCRIPT));
        assert!(bash_n(&RemoteScript::new().body(RESTORE).build()));
        assert!(bash_n(&RemoteScript::new().body(FORMAT).build()));
        assert!(bash_n(&RemoteScript::new().file("/x", BACKUP_SCRIPT, "700").body(INSTALL).build()));
    }
}
