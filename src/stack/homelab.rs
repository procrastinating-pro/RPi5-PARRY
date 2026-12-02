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

pub fn build_compose(c: &HomelabSettings, r: &Resolved, gitea_db_pass: &str) -> Result<String> {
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
remap_chown() { if [ -n "$REMAP_UID" ]; then chown -R "$REMAP_UID:$REMAP_GID" "$@"; fi; }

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
  if [ -n "$REMAP_UID" ]; then remap_chown gitea/data gitea/postgres; else chown -R "$OWNER_UID:$OWNER_GID" gitea/data; fi
fi
if [ "$CADDY" = 1 ]; then install -d caddy/data caddy/config; remap_chown caddy/data caddy/config; fi
"#;

const DEPLOY_POST: &str = r#"
chown "$OWNER_UID:$OWNER_GID" docker-compose.yml
[ "$GITEA" = 1 ] && chown "$OWNER_UID:$OWNER_GID" gitea/.db_pass || true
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
docker compose ps
ok "HomeLab działa."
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

    let mut gitea_pass = String::new();
    if c.gitea {
        let existing = ssh.run(
            &RemoteScript::new().env("DOCKER_DIR", &r.docker_dir).body("cat \"$DOCKER_DIR/gitea/.db_pass\" 2>/dev/null || true").build(),
            true,
            None,
        )?;
        gitea_pass = existing.trim().to_string();
        if gitea_pass.is_empty() {
            gitea_pass = util::random_hex(16)?;
            t.log("Wygenerowano nowe hasło bazy Gitea.");
        }
    }

    let compose = build_compose(c, &r, &gitea_pass)?;
    let mut script = RemoteScript::new()
        .env("DOCKER_DIR", &r.docker_dir)
        .env("NAS_DIR", &r.nas_dir)
        .env("OWNER", &ssh.user)
        .flag("USERNS", c.userns_remap)
        .flag("PIHOLE", c.pihole)
        .flag("TS", c.tailscale)
        .flag("VW", c.vaultwarden)
        .flag("GITEA", c.gitea)
        .flag("CADDY", c.caddy)
        .body(DEPLOY_PRE)
        .file("$DOCKER_DIR/docker-compose.yml", &compose, "600");
    if let Some(cf) = build_caddyfile(c) {
        script = script.file("$DOCKER_DIR/caddy/Caddyfile", &cf, "644");
    }
    if c.gitea {
        script = script.file("$DOCKER_DIR/gitea/.db_pass", &gitea_pass, "600");
    }
    ssh.run(&script.body(DEPLOY_POST).build(), true, Some(t))?;

    t.log("──────── Dostęp do usług ────────");
    if c.caddy {
        if c.pihole { t.log("Pi-hole:      https://pihole.home/admin"); }
        if c.vaultwarden { t.log("Vaultwarden:  https://vault.home"); }
        if c.gitea { t.log(format!("Gitea:        https://git.home (SSH: port {})", c.gitea_ssh_port)); }
        t.log("Zainstaluj certyfikat homelab-root-ca.crt na swoich urządzeniach (zakładka HomeLab → Pobierz certyfikat CA).");
    } else {
        if c.pihole { t.log(format!("Pi-hole:      http://{}:{}/admin", r.rpi_ip, c.pihole_port)); }
        if c.vaultwarden { t.log(format!("Vaultwarden:  http://{}:{}", r.rpi_ip, c.vw_port)); }
        if c.gitea { t.log(format!("Gitea:        http://{}:{}", r.rpi_ip, c.gitea_port)); }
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
        let y = build_compose(&c, &resolved(), "dbpass").unwrap();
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
        let y = build_compose(&c, &resolved(), "").unwrap();
        let v: serde_yaml::Value = serde_yaml::from_str(&y).unwrap();
        assert_eq!(v["services"]["tailscale"]["environment"]["TS_AUTHKEY"].as_str(), Some("tskey-auth-abc123"));
    }

    #[test]
    fn rejects_semicolon_in_samba_password() {
        let c = HomelabSettings { pihole_password: "x".into(), samba_password: "a;b".into(), ..Default::default() };
        assert!(validate(&c).is_err());
    }
}
