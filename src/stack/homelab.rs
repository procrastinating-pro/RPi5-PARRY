//! HomeLab & NAS (dawny setup_homelab.sh): Pi-hole, Samba, Tailscale, Vaultwarden,
//! Gitea + PostgreSQL, Caddy (lokalny HTTPS), Watchtower, opcjonalny userns-remap.

use anyhow::{bail, Result};

use super::compose::{Compose, DependsOn, Healthcheck, Ipam, IpamConfig, Network, Service};
use crate::config::HomelabSettings;
use crate::remote::{probe_facts, RemoteScript, Ssh};
use crate::task::TaskCtx;
use crate::util;

pub const NET_NAME: &str = "homelab-net";
pub const SUBNET: &str = "172.28.0.0/24";
pub const PIHOLE_IP: &str = "172.28.0.10";
pub const CADDY_IP: &str = "172.28.0.20";
pub const TS_IP: &str = "172.28.0.30";

/// Wartości wyliczone na podstawie ustawień i faktów z Pi.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub docker_dir: String,
    pub nas_dir: String,
    pub rpi_ip: String,
    pub ts_routes: String,
    pub hostname: String,
    pub uid: u32,
    pub gid: u32,
}

pub fn default_docker_dir(user: &str) -> String {
    format!("/home/{user}/docker/homelab")
}

pub fn validate(c: &HomelabSettings) -> Result<()> {
    util::validate_abs_path("Katalog NAS", &c.nas_dir)?;
    if !c.docker_dir.is_empty() {
        util::validate_abs_path("Katalog Dockera", &c.docker_dir)?;
    }
    if !c.rpi_ip.is_empty() {
        util::validate_ipv4("IP Raspberry Pi", &c.rpi_ip)?;
    }
    if c.pihole {
        if c.pihole_password.is_empty() {
            bail!("Podaj hasło do panelu Pi-hole");
        }
        for d in util::split_list(&c.local_domains) {
            util::validate_simple_name("Domena lokalna", &d)?;
        }
    }
    if c.samba {
        util::validate_simple_name("Nazwa udziału Samba", &c.samba_share)?;
        util::validate_username(&c.samba_user)?;
        if c.samba_password.is_empty() {
            bail!("Podaj hasło do udziału Samba");
        }
        if c.samba_password.contains(';') {
            bail!("Hasło Samby nie może zawierać znaku ';' (ograniczenie obrazu dperson/samba)");
        }
    }
    if c.gitea {
        validate_gitea_admin(c)?;
    }
    if c.tailscale && !c.ts_authkey.trim().starts_with("tskey-") {
        bail!("Klucz Tailscale powinien zaczynać się od 'tskey-'");
    }
    for p in [c.pihole_port, c.vw_port, c.gitea_port, c.gitea_ssh_port] {
        if p == 0 {
            bail!("Port nie może być 0");
        }
    }
    Ok(())
}

/// Nazwy zarezerwowane przez Gitea (nie można ich użyć jako loginu).
const GITEA_RESERVED: &[&str] = &[
    "admin", "api", "assets", "attachments", "avatar", "avatars", "captcha", "commits", "debug", "error",
    "explore", "favicon.ico", "ghost", "issues", "login", "manifest.json", "metrics", "milestones", "new",
    "notifications", "org", "pulls", "raw", "repo", "repo-avatars", "robots.txt", "search", "serviceworker.js",
    "ssh_info", "swagger.v1.json", "user", "v2", "gitea-actions",
];

fn validate_gitea_admin(c: &HomelabSettings) -> Result<()> {
    let u = c.gitea_admin_user.trim();
    util::validate_username(u).map_err(|_| anyhow::anyhow!("Login administratora Gitea '{u}' jest nieprawidłowy (małe litery, cyfry, '_', '-')"))?;
    if GITEA_RESERVED.contains(&u) {
        bail!("Login '{u}' jest zarezerwowany w Gitea – wybierz inny");
    }
    let e = c.gitea_admin_email.trim();
    let valid_email = e.split_once('@').is_some_and(|(a, d)| {
        !a.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
    }) && e.chars().all(|ch| ch.is_ascii_alphanumeric() || "@._+-".contains(ch));
    if !valid_email {
        bail!("Podaj poprawny e-mail administratora Gitea (np. ja@rpi.home)");
    }
    if !c.gitea_admin_password.is_empty() && c.gitea_admin_password.chars().count() < 8 {
        bail!("Hasło administratora Gitea musi mieć co najmniej 8 znaków");
    }
    Ok(())
}

/// Sekrety Gitea przechowywane na Pi (generowane przy pierwszym wdrożeniu).
#[derive(Default, Clone)]
pub struct GiteaSecrets {
    pub db_pass: String,
    /// SECRET_KEY – bez niego Gitea użyłaby publicznie znanej wartości domyślnej.
    pub secret_key: String,
}

impl GiteaSecrets {
    pub fn placeholder() -> Self {
        Self { db_pass: "<generowane>".into(), secret_key: "<generowane>".into() }
    }
}

pub fn build_compose(c: &HomelabSettings, r: &Resolved, gitea: &GiteaSecrets) -> Result<String> {
    let gitea_db_pass = gitea.db_pass.as_str();
    let mut comp = Compose::default();
    let tz = c.timezone.as_str();

    if c.pihole {
        let hosts: Vec<String> = util::split_list(&c.local_domains).iter().map(|d| format!("{} {d}", r.rpi_ip)).collect();
        let mut s = Service::new("pihole", "pihole/pihole:latest")
            .port("53:53/tcp")
            .port("53:53/udp")
            .env("TZ", tz)
            .env("FTLCONF_webserver_api_password", &c.pihole_password)
            .env("FTLCONF_dns_listeningMode", "all")
            .env("FTLCONF_dns_hosts", hosts.join(";"))
            .volume("./pihole/etc-pihole:/etc/pihole")
            .volume("./pihole/etc-dnsmasq.d:/etc/dnsmasq.d")
            .cap("NET_ADMIN")
            .net(NET_NAME, Some(PIHOLE_IP));
        if !c.caddy {
            s = s.port(format!("{}:80/tcp", c.pihole_port));
        }
        comp.add("pihole", s);
    }

    if c.samba {
        let user_spec = format!("{};{}", c.samba_user, c.samba_password);
        let share_spec = format!("{};/mount;yes;no;no;{}", c.samba_share, c.samba_user);
        comp.add(
            "samba",
            Service::new("samba-nas", "dperson/samba:latest")
                .host_userns()
                .port("139:139/tcp")
                .port("445:445/tcp")
                .env("TZ", tz)
                .env("USERID", r.uid.to_string())
                .env("GROUPID", r.gid.to_string())
                .volume(format!("{}:/mount", r.nas_dir))
                .cmd(&["-u", &user_spec, "-s", &share_spec, "-p"])
                .net(NET_NAME, None),
        );
    }

    if c.tailscale {
        let mut s = Service::new("tailscale", "tailscale/tailscale:latest")
            .host_userns()
            .env("TZ", tz)
            .env("TS_AUTHKEY", c.ts_authkey.trim())
            .env("TS_STATE_DIR", "/var/lib/tailscale")
            .env("TS_USERSPACE", "true")
            .env("TS_ROUTES", &r.ts_routes)
            .env("TS_EXTRA_ARGS", "--accept-dns=false")
            .volume("./tailscale/state:/var/lib/tailscale")
            .cap("NET_ADMIN")
            .net(NET_NAME, Some(TS_IP));
        s.hostname = Some(r.hostname.clone());
        comp.add("tailscale", s);
    }

    if c.vaultwarden {
        let mut s = Service::new("vaultwarden", "vaultwarden/server:latest")
            .env("TZ", tz)
            .env("SIGNUPS_ALLOWED", if c.vw_signups { "true" } else { "false" })
            .volume("./vaultwarden:/data")
            .net(NET_NAME, None);
        if c.caddy {
            s = s.env("DOMAIN", "https://vault.home");
        } else {
            s = s.port(format!("{}:80", c.vw_port));
        }
        comp.add("vaultwarden", s);
    }

    if c.gitea {
        let mut db = Service::new("gitea-db", "postgres:16-alpine")
            .env("TZ", tz)
            .env("POSTGRES_USER", "gitea")
            .env("POSTGRES_PASSWORD", gitea_db_pass)
            .env("POSTGRES_DB", "gitea")
            .volume("./gitea/postgres:/var/lib/postgresql/data")
            .net(NET_NAME, None);
        db.healthcheck = Some(Healthcheck {
            test: vec!["CMD-SHELL".into(), "pg_isready -U gitea -d gitea".into()],
            interval: "10s".into(),
            timeout: "5s".into(),
            retries: 5,
        });
        comp.add("gitea-db", db);

        let (domain, root_url) = if c.caddy {
            ("git.home".to_string(), "https://git.home/".to_string())
        } else {
            (r.rpi_ip.clone(), format!("http://{}:{}/", r.rpi_ip, c.gitea_port))
        };
        let mut g = Service::new("gitea", "gitea/gitea:latest")
            .env("TZ", tz)
            .env("USER_UID", "1000")
            .env("USER_GID", "1000")
            .env("GITEA__database__DB_TYPE", "postgres")
            .env("GITEA__database__HOST", "gitea-db:5432")
            .env("GITEA__database__NAME", "gitea")
            .env("GITEA__database__USER", "gitea")
            .env("GITEA__database__PASSWD", gitea_db_pass)
            .env("GITEA__server__DOMAIN", &domain)
            .env("GITEA__server__SSH_DOMAIN", &domain)
            .env("GITEA__server__ROOT_URL", &root_url)
            .env("GITEA__server__SSH_PORT", c.gitea_ssh_port.to_string())
            // konfiguracja z aplikacji zamiast kreatora instalacji w przeglądarce
            .env("GITEA__security__INSTALL_LOCK", "true")
            .env("GITEA__security__SECRET_KEY", &gitea.secret_key)
            .env("GITEA__service__DISABLE_REGISTRATION", (!c.gitea_signups).to_string())
            .port(format!("{}:22", c.gitea_ssh_port))
            .volume("./gitea/data:/data")
            .volume("/etc/timezone:/etc/timezone:ro")
            .volume("/etc/localtime:/etc/localtime:ro")
            .net(NET_NAME, None);
        if !c.caddy {
            g = g.port(format!("{}:3000", c.gitea_port));
        }
        g.depends_on.insert("gitea-db".into(), DependsOn { condition: "service_healthy".into() });
        comp.add("gitea", g);
    }

    if c.caddy {
        comp.add(
            "caddy",
            Service::new("caddy", "caddy:alpine")
                .port("80:80")
                .port("443:443")
                .volume("./caddy/Caddyfile:/etc/caddy/Caddyfile:ro")
                .volume("./caddy/data:/data")
                .volume("./caddy/config:/config")
                .net(NET_NAME, Some(CADDY_IP)),
        );
    }

    if c.watchtower {
        comp.add(
            "watchtower",
            Service::new("watchtower", "containrrr/watchtower:latest")
                .host_userns()
                .env("TZ", tz)
                .env("DOCKER_API_VERSION", "1.44")
                .env("WATCHTOWER_CLEANUP", "true")
                .env("WATCHTOWER_INCLUDE_STOPPED", "true")
                .env("WATCHTOWER_SCHEDULE", "0 0 4 * * *")
                .volume("/var/run/docker.sock:/var/run/docker.sock")
                .net(NET_NAME, None),
        );
    }

    if comp.services.is_empty() {
        bail!("Nie wybrano żadnej usługi");
    }
    comp.networks.insert(
        NET_NAME.into(),
        Network {
            name: NET_NAME.into(),
            driver: "bridge".into(),
            ipam: Ipam { config: vec![IpamConfig { subnet: SUBNET.into() }] },
        },
    );
    comp.to_yaml()
}

pub fn build_caddyfile(c: &HomelabSettings) -> Option<String> {
    if !c.caddy {
        return None;
    }
    let mut s = String::from("# Wygenerowano przez RPi5-PARRY\n");
    let mut site = |host: &str, upstream: &str| {
        s.push_str(&format!("{host} {{\n    tls internal\n    reverse_proxy {upstream}\n}}\n\n"));
    };
    if c.pihole {
        site("pihole.home", "pihole:80");
    }
    if c.vaultwarden {
        site("vault.home", "vaultwarden:80");
    }
    if c.gitea {
        site("git.home", "gitea:3000");
    }
    Some(s)
}

const DEPLOY_PRE: &str = r#"
command -v docker >/dev/null || { warn "Docker nie jest zainstalowany – najpierw użyj zakładki Docker."; exit 1; }
OWNER_UID=$(id -u "$OWNER"); OWNER_GID=$(id -g "$OWNER")
msg "Przygotowanie katalogów"
install -d -m 775 -o "$OWNER_UID" -g "$OWNER_GID" "$NAS_DIR"
install -d -o "$OWNER_UID" -g "$OWNER_GID" "$DOCKER_DIR"
cd "$DOCKER_DIR"

REMAP_UID=""; REMAP_GID=""
if [ "$USERNS" = 1 ]; then
  if ! grep -q '"userns-remap"' /etc/docker/daemon.json 2>/dev/null; then
    msg "Włączanie Docker userns-remap (restart demona)"
    [ -f docker-compose.yml ] && docker compose down || true
    daemon_json_merge '{"userns-remap": "default"}'
    systemctl restart docker
  fi
  for i in $(seq 1 30); do docker info >/dev/null 2>&1 && break; sleep 1; done
  REMAP_UID=$(awk -F: '$1=="dockremap"{print $2; exit}' /etc/subuid)
  REMAP_GID=$(awk -F: '$1=="dockremap"{print $2; exit}' /etc/subgid)
  [ -n "$REMAP_UID" ] || { warn "Brak zakresu dockremap w /etc/subuid (journalctl -u docker)"; exit 1; }
  ok "userns-remap aktywny (dockremap $REMAP_UID:$REMAP_GID)"
elif grep -q '"userns-remap"' /etc/docker/daemon.json 2>/dev/null; then
  msg "Wyłączanie userns-remap (restart demona)"
  [ -f docker-compose.yml ] && docker compose down || true
  daemon_json_del userns-remap
  systemctl restart docker
  for i in $(seq 1 30); do docker info >/dev/null 2>&1 && break; sleep 1; done
fi
# Zmienia właściciela tylko plików spoza zakresu dockremap (np. utworzonych przez roota hosta).
# Pliki należące już do użytkowników w kontenerach (postgres=70, git=1000, pihole…) zostają nietknięte.
remap_chown() {
  [ -n "$REMAP_UID" ] || return 0
  local cnt
  cnt=$(awk -F: '$1=="dockremap"{print $3; exit}' /etc/subuid 2>/dev/null || true)
  find "$@" \( -uid -"$REMAP_UID" -o -uid +"$((REMAP_UID + ${cnt:-65536} - 1))" \) -exec chown -h "$REMAP_UID:$REMAP_GID" {} +
}

if [ "$PIHOLE" = 1 ]; then
  install -d pihole/etc-pihole pihole/etc-dnsmasq.d
  remap_chown pihole
  if systemctl is-active --quiet systemd-resolved; then
    msg "Zwalnianie portu 53 (systemd-resolved bez DNSStubListener)"
    install -d /etc/systemd/resolved.conf.d
    printf '[Resolve]\nDNSStubListener=no\n' > /etc/systemd/resolved.conf.d/rpi5-parry-no-stub.conf
    ln -sf /run/systemd/resolve/resolv.conf /etc/resolv.conf
    systemctl restart systemd-resolved
  fi
  echo "30 3 * * * root docker exec pihole pihole -g >/dev/null 2>&1" > /etc/cron.d/pihole-gravity
  chmod 644 /etc/cron.d/pihole-gravity
else
  rm -f /etc/cron.d/pihole-gravity
fi

if [ "$TS" = 1 ]; then
  install -d tailscale/state
  if [ -d /proc/sys/net/ipv6 ]; then
    printf 'net.ipv4.ip_forward = 1\nnet.ipv6.conf.all.forwarding = 1\n' > /etc/sysctl.d/99-tailscale.conf
  else
    printf 'net.ipv4.ip_forward = 1\n' > /etc/sysctl.d/99-tailscale.conf
  fi
  sysctl -p /etc/sysctl.d/99-tailscale.conf >/dev/null 2>&1 || true
fi
if [ "$VW" = 1 ]; then install -d vaultwarden; remap_chown vaultwarden; fi
if [ "$GITEA" = 1 ]; then
  install -d gitea/data gitea/postgres
  if [ -n "$REMAP_UID" ]; then remap_chown gitea/data; else chown -R "$OWNER_UID:$OWNER_GID" gitea/data; fi
  # PostgreSQL (obraz alpine) działa jako uid/gid 70 – jego pliki muszą do niego należeć.
  # Naprawa po starszych wersjach programu, które zmieniały właściciela na roota kontenera.
  PG_UID=$(( ${REMAP_UID:-0} + 70 )); PG_GID=$(( ${REMAP_GID:-0} + 70 ))
  if [ -f gitea/postgres/PG_VERSION ]; then
    if [ "$(stat -c %u gitea/postgres/PG_VERSION)" != "$PG_UID" ]; then
      msg "Naprawa uprawnień plików PostgreSQL (uid $PG_UID)"
      chown -R "$PG_UID:$PG_GID" gitea/postgres
    fi
  elif [ -n "$REMAP_UID" ]; then
    chown "$REMAP_UID:$REMAP_GID" gitea/postgres
  fi
fi
if [ "$CADDY" = 1 ]; then install -d caddy/data caddy/config; remap_chown caddy/data caddy/config; fi
"#;

const DEPLOY_POST: &str = r#"
chown "$OWNER_UID:$OWNER_GID" docker-compose.yml
[ "$GITEA" = 1 ] && chown "$OWNER_UID:$OWNER_GID" gitea/.db_pass gitea/.secret_key || true
msg "Pobieranie obrazów i uruchamianie kontenerów"
docker compose pull
docker compose up -d --remove-orphans

if [ "$CADDY" = 1 ]; then
  msg "Eksport certyfikatu Root CA z Caddy"
  for i in $(seq 1 20); do
    if docker exec caddy test -f /data/caddy/pki/authorities/local/root.crt 2>/dev/null; then
      docker cp caddy:/data/caddy/pki/authorities/local/root.crt caddy/homelab-root-ca.crt
      chown "$OWNER_UID:$OWNER_GID" caddy/homelab-root-ca.crt
      cp caddy/homelab-root-ca.crt "$NAS_DIR/homelab-root-ca.crt" 2>/dev/null || true
      ok "Certyfikat CA: $DOCKER_DIR/caddy/homelab-root-ca.crt (kopia w $NAS_DIR)"
      break
    fi
    sleep 1
  done
fi
if [ "$GITEA" = 1 ]; then
GITEA_ADMIN
fi
docker compose ps
ok "HomeLab działa."
"#;

fn deploy_post() -> String {
    DEPLOY_POST.replace("GITEA_ADMIN\n", GITEA_ADMIN_SCRIPT.trim_start_matches('\n'))
}

/// Odczyt istniejących sekretów Gitea. SECRET_KEY bierzemy też z app.ini, jeśli Gitea
/// była wcześniej skonfigurowana kreatorem w przeglądarce (zmiana klucza unieważniłaby 2FA).
const GITEA_READ_SECRETS: &str = r#"
echo "db=$(cat "$DOCKER_DIR/gitea/.db_pass" 2>/dev/null || true)"
K=$(cat "$DOCKER_DIR/gitea/.secret_key" 2>/dev/null || true)
INI="$DOCKER_DIR/gitea/data/gitea/conf/app.ini"
if [ -z "$K" ] && [ -f "$INI" ]; then
  K=$(sed -n 's/^[[:space:]]*SECRET_KEY[[:space:]]*=[[:space:]]*//p' "$INI" | head -n1 | tr -d '\r`"' || true)
fi
echo "key=$K"
"#;

fn parse_gitea_secrets(out: &str) -> GiteaSecrets {
    let mut g = GiteaSecrets::default();
    for l in out.lines() {
        match l.split_once('=') {
            Some(("db", v)) => g.db_pass = v.trim().to_string(),
            Some(("key", v)) => g.secret_key = v.trim().to_string(),
            _ => {}
        }
    }
    // akceptujemy tylko bezpieczne znaki (wartości trafiają do docker-compose.yml)
    let safe = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+/=".contains(c));
    if !safe(&g.db_pass) { g.db_pass.clear(); }
    if !safe(&g.secret_key) { g.secret_key.clear(); }
    g
}

/// Utworzenie konta administratora Gitea (lub zmiana hasła, jeśli konto istnieje).
/// Hasło trafia do kontenera przez zmienną środowiskową, nie w linii poleceń docker.
const GITEA_ADMIN_SCRIPT: &str = r#"
  msg "Gitea: oczekiwanie na uruchomienie"
  USERS=""; LAST_ERR=""
  for i in $(seq 1 60); do
    if USERS=$(docker exec -u git gitea gitea admin user list 2>&1); then break; fi
    LAST_ERR=$(printf '%s\n' "$USERS" | tail -n 3)
    USERS=""
    sleep 2
  done
  if [ -z "$USERS" ]; then
    warn "Gitea nie odpowiada – konto administratora nie zostało utworzone."
    [ -n "$LAST_ERR" ] && warn "Ostatni błąd: $LAST_ERR"
    warn "Końcówka logu Gitea:"
    docker logs --tail 15 gitea 2>&1 | sed 's/^/    /' >&2 || true
    exit 1
  fi
  if printf '%s\n' "$USERS" | awk -v u="$GITEA_ADMIN_USER" 'NR>1 && tolower($2)==tolower(u){f=1} END{exit !f}'; then
    if [ -n "$GITEA_ADMIN_PASS" ]; then
      docker exec -u git -e GITEA_ADMIN_PASS gitea sh -c \
        'gitea admin user change-password --username "$1" --password "$GITEA_ADMIN_PASS" --must-change-password=false' _ "$GITEA_ADMIN_USER"
      ok "Gitea: zmieniono hasło administratora $GITEA_ADMIN_USER"
    else
      ok "Gitea: administrator $GITEA_ADMIN_USER już istnieje"
    fi
  elif [ -n "$GITEA_ADMIN_PASS" ]; then
    docker exec -u git -e GITEA_ADMIN_PASS gitea sh -c \
      'gitea admin user create --admin --username "$1" --email "$2" --password "$GITEA_ADMIN_PASS" --must-change-password=false' _ "$GITEA_ADMIN_USER" "$GITEA_ADMIN_EMAIL"
    ok "Gitea: utworzono administratora $GITEA_ADMIN_USER"
  else
    warn "Gitea: brak konta $GITEA_ADMIN_USER – wpisz hasło administratora w zakładce HomeLab i wdróż ponownie"
    exit 1
  fi
"#;

/// Pełne wdrożenie: wykrycie faktów → hasło bazy Gitea → generowanie → wysłanie → uruchomienie.
pub fn deploy(c: &HomelabSettings, ssh: &Ssh, t: &TaskCtx) -> Result<Resolved> {
    validate(c)?;
    t.log("Odczyt informacji o Raspberry Pi…");
    let f = probe_facts(ssh)?;
    let rpi_ip = if c.rpi_ip.is_empty() { f.ip.clone() } else { c.rpi_ip.clone() };
    util::validate_ipv4("IP Raspberry Pi (wykryte)", &rpi_ip)?;
    let docker_dir = if c.docker_dir.is_empty() { default_docker_dir(&ssh.user) } else { c.docker_dir.clone() };
    let ts_routes = if c.ts_routes.trim().is_empty() {
        format!("{}.0/24,{SUBNET}", rpi_ip.rsplit_once('.').map(|x| x.0).unwrap_or("192.168.1"))
    } else {
        c.ts_routes.trim().to_string()
    };
    let r = Resolved {
        docker_dir,
        nas_dir: c.nas_dir.clone(),
        rpi_ip,
        ts_routes,
        hostname: f.hostname.clone(),
        uid: f.uid,
        gid: f.gid,
    };
    t.log(format!("IP: {}, katalog: {}", r.rpi_ip, r.docker_dir));

    let mut gitea = GiteaSecrets::default();
    if c.gitea {
        let out = ssh.run(&RemoteScript::new().env("DOCKER_DIR", &r.docker_dir).body(GITEA_READ_SECRETS).build(), true, None)?;
        gitea = parse_gitea_secrets(&out);
        if gitea.db_pass.is_empty() {
            gitea.db_pass = util::random_hex(16)?;
            t.log("Wygenerowano nowe hasło bazy Gitea.");
        }
        if gitea.secret_key.is_empty() {
            gitea.secret_key = util::random_hex(32)?;
            t.log("Wygenerowano nowy klucz SECRET_KEY Gitea.");
        }
    }

    let compose = build_compose(c, &r, &gitea)?;
    let mut script = RemoteScript::new()
        .env("DOCKER_DIR", &r.docker_dir)
        .env("NAS_DIR", &r.nas_dir)
        .env("OWNER", &ssh.user)
        .flag("USERNS", c.userns_remap)
        .flag("PIHOLE", c.pihole)
        .flag("TS", c.tailscale)
        .flag("VW", c.vaultwarden)
        .flag("GITEA", c.gitea)
        .env("GITEA_ADMIN_USER", c.gitea_admin_user.trim())
        .env("GITEA_ADMIN_EMAIL", c.gitea_admin_email.trim())
        .env("GITEA_ADMIN_PASS", &c.gitea_admin_password)
        .flag("CADDY", c.caddy)
        .body(DEPLOY_PRE)
        .file("$DOCKER_DIR/docker-compose.yml", &compose, "600");
    if let Some(cf) = build_caddyfile(c) {
        script = script.file("$DOCKER_DIR/caddy/Caddyfile", &cf, "644");
    }
    if c.gitea {
        script = script
            .file("$DOCKER_DIR/gitea/.db_pass", &gitea.db_pass, "600")
            .file("$DOCKER_DIR/gitea/.secret_key", &gitea.secret_key, "600");
    }
    ssh.run(&script.body(&deploy_post()).build(), true, Some(t))?;

    t.log("──────── Dostęp do usług ────────");
    if c.caddy {
        if c.pihole { t.log("Pi-hole:      https://pihole.home/admin"); }
        if c.vaultwarden { t.log("Vaultwarden:  https://vault.home"); }
        if c.gitea { t.log(format!("Gitea:        https://git.home (login: {}, SSH: port {})", c.gitea_admin_user.trim(), c.gitea_ssh_port)); }
        t.log("Zainstaluj certyfikat homelab-root-ca.crt na swoich urządzeniach (zakładka HomeLab → Pobierz certyfikat CA).");
    } else {
        if c.pihole { t.log(format!("Pi-hole:      http://{}:{}/admin", r.rpi_ip, c.pihole_port)); }
        if c.vaultwarden { t.log(format!("Vaultwarden:  http://{}:{}", r.rpi_ip, c.vw_port)); }
        if c.gitea { t.log(format!("Gitea:        http://{}:{} (login: {})", r.rpi_ip, c.gitea_port, c.gitea_admin_user.trim())); }
    }
    if c.samba { t.log(format!("Samba:        smb://{}/{}  (Windows: \\\\{}\\{})", r.rpi_ip, c.samba_share, r.rpi_ip, c.samba_share)); }
    if c.tailscale {
        t.log(format!("Tailscale:    zatwierdź trasy {} w panelu i ustaw DNS → {PIHOLE_IP} + Override DNS servers", r.ts_routes));
    }
    if c.vaultwarden && c.vw_signups {
        t.log("UWAGA: rejestracja w Vaultwarden jest otwarta – po założeniu konta wyłącz ją i wdróż ponownie.");
    }
    Ok(r)
}

/// Pobranie certyfikatu CA Caddy na ten komputer (zwraca treść PEM).
pub fn fetch_root_ca(c: &HomelabSettings, ssh: &Ssh) -> Result<String> {
    let dir = if c.docker_dir.is_empty() { default_docker_dir(&ssh.user) } else { c.docker_dir.clone() };
    let pem = ssh.run(&RemoteScript::new().env("DOCKER_DIR", dir).body("cat \"$DOCKER_DIR/caddy/homelab-root-ca.crt\"").build(), true, None)?;
    anyhow::ensure!(pem.contains("BEGIN CERTIFICATE"), "certyfikat jeszcze nie istnieje – wdroż HomeLab z Caddy");
    Ok(pem)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved() -> Resolved {
        Resolved {
            docker_dir: "/home/t/docker/homelab".into(),
            nas_dir: "/srv/nas/pliki".into(),
            rpi_ip: "192.168.1.250".into(),
            ts_routes: "192.168.1.0/24,172.28.0.0/24".into(),
            hostname: "rpi5".into(),
            uid: 1000,
            gid: 1000,
        }
    }

    #[test]
    fn compose_escapes_secrets_and_closes_ports_behind_caddy() {
        let c = HomelabSettings {
            pihole_password: "p'a$s\"s".into(),
            samba_password: "x$y".into(),
            samba_user: "tomasz".into(),
            vaultwarden: true,
            gitea: true,
            ..Default::default()
        };
        validate(&c).unwrap();
        let y = build_compose(&c, &resolved(), &GiteaSecrets { db_pass: "dbpass".into(), secret_key: "k3y".into() }).unwrap();
        let v: serde_yaml::Value = serde_yaml::from_str(&y).unwrap();
        assert_eq!(v["services"]["pihole"]["environment"]["FTLCONF_webserver_api_password"].as_str(), Some("p'a$$s\"s"));
        assert_eq!(v["services"]["samba"]["command"][1].as_str(), Some("tomasz;x$$y"));
        // za Caddy panel Pi-hole nie jest wystawiony na LAN
        let ports: Vec<_> = v["services"]["pihole"]["ports"].as_sequence().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
        assert_eq!(ports, vec!["53:53/tcp", "53:53/udp"]);
        assert_eq!(v["services"]["pihole"]["networks"]["homelab-net"]["ipv4_address"].as_str(), Some(PIHOLE_IP));
        assert_eq!(v["services"]["gitea"]["depends_on"]["gitea-db"]["condition"].as_str(), Some("service_healthy"));
        assert_eq!(v["networks"]["homelab-net"]["ipam"]["config"][0]["subnet"].as_str(), Some(SUBNET));
        let cf = build_caddyfile(&c).unwrap();
        assert!(cf.contains("vault.home {") && cf.contains("reverse_proxy gitea:3000"));
    }

    #[test]
    fn pasted_tailscale_key_is_trimmed() {
        let c = HomelabSettings {
            pihole_password: "x".into(),
            samba_password: "y".into(),
            tailscale: true,
            ts_authkey: "  tskey-auth-abc123\n".into(),
            ..Default::default()
        };
        validate(&c).unwrap();
        let y = build_compose(&c, &resolved(), &GiteaSecrets::default()).unwrap();
        let v: serde_yaml::Value = serde_yaml::from_str(&y).unwrap();
        assert_eq!(v["services"]["tailscale"]["environment"]["TS_AUTHKEY"].as_str(), Some("tskey-auth-abc123"));
    }

    /// remap_chown nie może ruszać plików, które już należą do zakresu dockremap.
    #[test]
    fn remap_chown_only_touches_files_outside_range() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("parry-remap-{}", std::process::id()));
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("f"), "x").unwrap();
        let log = dir.join("chown.log");
        let fake = dir.join("bin");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(fake.join("chown"), "#!/bin/bash\necho \"$*\" >> \"$FAKE_LOG\"\n").unwrap();
        std::fs::set_permissions(fake.join("chown"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = DEPLOY_PRE.find("remap_chown() {").unwrap();
        let end = start + DEPLOY_PRE[start..].find("\n}\n").unwrap() + 3;
        let func = &DEPLOY_PRE[start..end];
        let my_uid = unsafe { libc::getuid() };
        let path = format!("{}:{}", fake.display(), std::env::var("PATH").unwrap_or_default());
        let run = |remap_uid: u32| {
            let _ = std::fs::remove_file(&log);
            let script = format!("set -euo pipefail\nREMAP_UID={remap_uid}; REMAP_GID={remap_uid}\n{func}remap_chown '{}'\n", data.display());
            let ok = std::process::Command::new("bash").args(["-c", &script]).env("PATH", &path).env("FAKE_LOG", &log).status().unwrap().success();
            assert!(ok);
            std::fs::read_to_string(&log).unwrap_or_default()
        };
        // pliki należące do zakresu [REMAP_UID, REMAP_UID+65535] – bez zmian
        assert!(run(my_uid.saturating_sub(10)).is_empty());
        // pliki spoza zakresu – zmiana właściciela
        assert!(run(my_uid + 1).contains("/data/f"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn gitea_cfg() -> HomelabSettings {
        HomelabSettings {
            pihole_password: "x".into(),
            samba_password: "y".into(),
            gitea: true,
            gitea_admin_user: "tomasz".into(),
            gitea_admin_email: "tomasz@rpi.home".into(),
            ..Default::default()
        }
    }

    #[test]
    fn gitea_skips_web_installer() {
        let c = gitea_cfg();
        validate(&c).unwrap();
        let y = build_compose(&c, &resolved(), &GiteaSecrets { db_pass: "db".into(), secret_key: "k3y".into() }).unwrap();
        let v: serde_yaml::Value = serde_yaml::from_str(&y).unwrap();
        let env = &v["services"]["gitea"]["environment"];
        assert_eq!(env["GITEA__security__INSTALL_LOCK"].as_str(), Some("true"));
        assert_eq!(env["GITEA__security__SECRET_KEY"].as_str(), Some("k3y"));
        assert_eq!(env["GITEA__service__DISABLE_REGISTRATION"].as_str(), Some("true"));
    }

    #[test]
    fn gitea_admin_validation() {
        let mut c = gitea_cfg();
        c.gitea_admin_user = "admin".into();
        assert!(validate(&c).is_err(), "admin jest zarezerwowany w Gitea");
        let mut c = gitea_cfg();
        c.gitea_admin_email = "zly-email".into();
        assert!(validate(&c).is_err());
        let mut c = gitea_cfg();
        c.gitea_admin_password = "krotkie".into();
        assert!(validate(&c).is_err());
        c.gitea_admin_password = "dlugie-haslo".into();
        validate(&c).unwrap();
    }

    #[test]
    fn gitea_secrets_parse_and_reject_unsafe() {
        let g = parse_gitea_secrets("db=abc123\nkey=XyZ09\n");
        assert_eq!((g.db_pass.as_str(), g.secret_key.as_str()), ("abc123", "XyZ09"));
        let g = parse_gitea_secrets("db=\nkey=a b$c\n");
        assert!(g.db_pass.is_empty() && g.secret_key.is_empty());
    }

    #[test]
    fn deploy_post_contains_admin_step_and_parses() {
        let post = deploy_post();
        assert!(post.contains("gitea admin user create") && !post.contains("\nGITEA_ADMIN\n"));
        let script = RemoteScript::new().body(&post).build();
        let st = std::process::Command::new("bash").args(["-n", "-c", &script]).status().unwrap();
        assert!(st.success());
    }

    /// Uruchomienie skryptu konta administratora na atrapie `docker`.
    fn run_admin_script(user: &str, pass: &str) -> (bool, String) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("parry-gitea-{}-{user}-{}", std::process::id(), pass.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("calls.log");
        let fake = dir.join("docker");
        std::fs::write(
            &fake,
            "#!/bin/bash\necho \"$*\" >> \"$FAKE_LOG\"\ncase \"$*\" in\n  *'admin user list'*) printf 'ID   Username   Email   IsActive   IsAdmin\\n1    Tomasz     t@x     true       true\\n' ;;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = RemoteScript::new()
            .env("GITEA_ADMIN_USER", user)
            .env("GITEA_ADMIN_EMAIL", "a@rpi.home")
            .env("GITEA_ADMIN_PASS", pass)
            .body("msg() { echo \"$*\"; }\nok() { echo \"$*\"; }\nwarn() { echo \"$*\" >&2; }\n")
            .body(GITEA_ADMIN_SCRIPT)
            .build();
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap_or_default());
        let st = std::process::Command::new("bash")
            .args(["-c", &script])
            .env("PATH", path)
            .env("FAKE_LOG", &log)
            .output()
            .unwrap();
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        (st.status.success(), calls)
    }

    #[test]
    fn gitea_admin_script_branches() {
        // istniejące konto (wielkość liter bez znaczenia), bez hasła → nic nie zmienia
        let (ok, calls) = run_admin_script("tomasz", "");
        assert!(ok);
        assert!(!calls.contains("create") && !calls.contains("change-password"));
        // istniejące konto + hasło → zmiana hasła
        let (ok, calls) = run_admin_script("tomasz", "tajne-haslo-123");
        assert!(ok && calls.contains("change-password"));
        assert!(!calls.contains("tajne-haslo-123"), "hasło nie może być w argumentach docker");
        // nowe konto + hasło → utworzenie
        let (ok, calls) = run_admin_script("nowy", "tajne-haslo-123");
        assert!(ok && calls.contains("admin user create") && calls.contains("nowy"));
        assert!(!calls.contains("tajne-haslo-123"));
        // nowe konto bez hasła → błąd z instrukcją
        let (ok, _) = run_admin_script("nowy", "");
        assert!(!ok);
    }

    #[test]
    fn rejects_semicolon_in_samba_password() {
        let c = HomelabSettings { pihole_password: "x".into(), samba_password: "a;b".into(), ..Default::default() };
        assert!(validate(&c).is_err());
    }
}
