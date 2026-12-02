#!/usr/bin/env bash
# RPi5-PARRY: nocny backup HomeLab (instalowany jako /usr/local/sbin/homelab-backup.sh)
# Konfiguracja: /etc/homelab-backup.conf, klucz: /etc/homelab-backup.key
set -euo pipefail
umask 077

CONF=/etc/homelab-backup.conf
KEY=/etc/homelab-backup.key
LOG=/var/log/homelab-backup.log
exec >>"$LOG" 2>&1
log() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] $*"; }

[ -f "$CONF" ] || { log "BŁĄD: brak $CONF"; exit 1; }
# shellcheck source=/dev/null
. "$CONF"

if ! mountpoint -q "$BACKUP_MOUNT"; then
  log "[POMINIĘTO] Dysk $BACKUP_MOUNT nie jest zamontowany"
  exit 1
fi

TS=$(date +%Y-%m-%d_%H-%M)
SNAP_DIR="$BACKUP_DIR/snapshots/$TS"
MIRROR_DIR="$BACKUP_DIR/nas-mirror"
mkdir -p "$SNAP_DIR" "$MIRROR_DIR"
chmod 700 "$BACKUP_DIR"
TMP_DIR=$(mktemp -d /var/tmp/homelab-snap.XXXXXX)
trap 'log "=== BACKUP PRZERWANY (linia $LINENO) ==="' ERR
trap 'rm -rf "$TMP_DIR"' EXIT

running() { docker ps -q -f "name=^$1\$" | grep -q .; }

log "=== START BACKUPU ==="

# 1. Lustro plików NAS + historia usuniętych/nadpisanych plików
if [ -d "$NAS_DIR" ]; then
  ARCH="$BACKUP_DIR/nas-deleted-history/$TS"
  rsync -a --delete --backup --backup-dir="$ARCH" "$NAS_DIR/" "$MIRROR_DIR/"
  rmdir "$ARCH" 2>/dev/null || true
  log "Lustro NAS: OK"
fi

# 2. Vaultwarden – spójna kopia SQLite (online backup API)
if [ -f "$DOCKER_DIR/vaultwarden/db.sqlite3" ]; then
  mkdir -p "$TMP_DIR/vaultwarden"
  sqlite3 "$DOCKER_DIR/vaultwarden/db.sqlite3" ".backup '$TMP_DIR/vaultwarden/db.sqlite3'"
  for item in rsa_key.pem rsa_key.pub.pem attachments sends config.json; do
    if [ -e "$DOCKER_DIR/vaultwarden/$item" ]; then cp -a "$DOCKER_DIR/vaultwarden/$item" "$TMP_DIR/vaultwarden/"; fi
  done
  log "Vaultwarden: OK"
fi

# 3. Gitea – zrzut PostgreSQL + repozytoria
if running gitea-db; then
  mkdir -p "$TMP_DIR/gitea"
  docker exec gitea-db pg_dump -U gitea gitea > "$TMP_DIR/gitea/gitea_postgres.sql"
  if [ -d "$DOCKER_DIR/gitea/data" ]; then cp -a "$DOCKER_DIR/gitea/data" "$TMP_DIR/gitea/"; fi
  if [ -f "$DOCKER_DIR/gitea/.db_pass" ]; then cp -a "$DOCKER_DIR/gitea/.db_pass" "$TMP_DIR/gitea/"; fi
  if [ -f "$DOCKER_DIR/gitea/.secret_key" ]; then cp -a "$DOCKER_DIR/gitea/.secret_key" "$TMP_DIR/gitea/"; fi
  log "Gitea: OK"
fi

# 4. Pi-hole, Caddy (z kluczem lokalnego CA), compose
if [ -d "$DOCKER_DIR/pihole" ]; then
  mkdir -p "$TMP_DIR/pihole"
  cp -a "$DOCKER_DIR/pihole/." "$TMP_DIR/pihole/"
fi
if [ -d "$DOCKER_DIR/caddy" ]; then
  mkdir -p "$TMP_DIR/caddy"
  cp -a "$DOCKER_DIR/caddy/." "$TMP_DIR/caddy/"
fi
if [ -f "$DOCKER_DIR/docker-compose.yml" ]; then cp -a "$DOCKER_DIR/docker-compose.yml" "$TMP_DIR/"; fi

# 5. Pakowanie i szyfrowanie AES-256 (PBKDF2)
OUT="$SNAP_DIR/homelab_services_$TS.tar.gz.enc"
tar -czf - -C "$TMP_DIR" . | openssl enc -aes-256-cbc -salt -pbkdf2 -iter 100000 -pass "file:$KEY" -out "$OUT"
chmod 600 "$OUT"

# 6. Rotacja
find "$BACKUP_DIR/snapshots" -mindepth 1 -maxdepth 1 -type d -mtime +"${RETENTION_DAYS:-14}" -exec rm -rf {} +
if [ -d "$BACKUP_DIR/nas-deleted-history" ]; then
  find "$BACKUP_DIR/nas-deleted-history" -mindepth 1 -maxdepth 1 -type d -mtime +"${RETENTION_DAYS:-14}" -exec rm -rf {} +
fi

log "=== KONIEC BACKUPU (OK: $OUT, $(du -h "$OUT" | cut -f1)) ==="
