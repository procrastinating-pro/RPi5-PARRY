//! Listy blokowania Pi-hole (dawny add_pihole_blocklist.sh) – zapis do gravity.db w kontenerze.

use anyhow::{bail, Result};

use crate::remote::{RemoteScript, Ssh};
use crate::task::TaskCtx;

pub struct ListDef {
    pub url: &'static str,
    pub name: &'static str,
}

pub struct Profile {
    pub name: &'static str,
    pub description: &'static str,
    pub lists: &'static [ListDef],
}

macro_rules! hagezi {
    ($file:literal, $name:literal) => {
        ListDef { url: concat!("https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/", $file), name: $name }
    };
}

pub const PROFILES: &[Profile] = &[
    Profile {
        name: "HaGeZi Multi PRO",
        description: "Reklamy, śledzenie, telemetria, malware – zalecany kompromis",
        lists: &[hagezi!("pro.txt", "HaGeZi Multi PRO")],
    },
    Profile {
        name: "HaGeZi PRO++",
        description: "Agresywniejsza wersja PRO (sporadycznie blokuje coś potrzebnego)",
        lists: &[hagezi!("pro.plus.txt", "HaGeZi Multi PRO++")],
    },
    Profile {
        name: "HaGeZi Ultimate",
        description: "Najostrzejsza – dla zaawansowanych",
        lists: &[hagezi!("ultimate.txt", "HaGeZi Multi Ultimate")],
    },
    Profile {
        name: "HaGeZi TIF (Threat Intelligence)",
        description: "Malware, phishing, scam, C2 – polecane jako dodatek do każdego profilu",
        lists: &[hagezi!("tif.txt", "HaGeZi Threat Intelligence Feeds")],
    },
    Profile {
        name: "Klasyczny zestaw",
        description: "StevenBlack, AdGuard DNS, EasyList, EasyPrivacy, SmartTV",
        lists: &[
            ListDef { url: "https://raw.githubusercontent.com/StevenBlack/hosts/master/hosts", name: "StevenBlack Unified Hosts" },
            ListDef { url: "https://adguardteam.github.io/AdGuardSDNSFilter/Filters/filter.txt", name: "AdGuard DNS Filter" },
            ListDef { url: "https://v.firebog.net/hosts/Easylist.txt", name: "Firebog EasyList" },
            ListDef { url: "https://v.firebog.net/hosts/Easyprivacy.txt", name: "Firebog EasyPrivacy" },
            ListDef { url: "https://raw.githubusercontent.com/Perflyst/PiHoleBlocklist/master/SmartTV.txt", name: "Perflyst SmartTV" },
        ],
    },
];

fn sql_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn validate_url(u: &str) -> Result<()> {
    if !(u.starts_with("https://") || u.starts_with("http://")) || u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("Nieprawidłowy adres listy: {u}");
    }
    Ok(())
}

pub fn build_sql(entries: &[(String, String)]) -> String {
    let mut sql = String::from("BEGIN;\n");
    for (url, comment) in entries {
        sql.push_str(&format!(
            "INSERT OR IGNORE INTO adlist (address, enabled, comment) VALUES ({}, 1, {});\n",
            sql_str(url),
            sql_str(comment)
        ));
    }
    sql.push_str("COMMIT;\n");
    sql
}

const ADD_PRE: &str = r#"
container_running pihole || { warn "Kontener pihole nie działa – wdroż najpierw HomeLab z Pi-hole"; exit 1; }
DB=/etc/pihole/gravity.db
install -d -m 700 /var/backups/pihole
docker cp "pihole:$DB" "/var/backups/pihole/gravity_$(date +%Y%m%d_%H%M%S).db"
ok "Kopia gravity.db w /var/backups/pihole"
BEFORE=$(docker exec pihole pihole-FTL sqlite3 "$DB" "SELECT COUNT(*) FROM adlist;")
"#;

const ADD_POST: &str = r#"
AFTER=$(docker exec pihole pihole-FTL sqlite3 "$DB" "SELECT COUNT(*) FROM adlist;")
ok "Dodano $((AFTER-BEFORE)) nowych list (łącznie: $AFTER)"
if [ "$GRAVITY" = 1 ]; then
  msg "Aktualizacja gravity (pihole -g) – może potrwać kilka minut"
  docker exec pihole pihole -g
fi
"#;

pub fn add(ssh: &Ssh, entries: &[(String, String)], gravity: bool, t: &TaskCtx) -> Result<()> {
    if entries.is_empty() {
        bail!("Nie wybrano żadnej listy");
    }
    for (u, _) in entries {
        validate_url(u)?;
    }
    let sql = build_sql(entries);
    let delim = format!("PARRY_SQL_{}", crate::util::random_hex(6)?);
    let s = RemoteScript::new()
        .flag("GRAVITY", gravity)
        .body(ADD_PRE)
        .body(&format!("docker exec -i pihole pihole-FTL sqlite3 \"$DB\" <<'{delim}'\n{sql}{delim}\n"))
        .body(ADD_POST)
        .build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct AdList {
    pub id: i64,
    pub enabled: bool,
    pub address: String,
    pub comment: String,
}

pub fn list(ssh: &Ssh) -> Result<Vec<AdList>> {
    let out = ssh.run(
        &RemoteScript::new()
            .body("container_running pihole || exit 0\ndocker exec pihole pihole-FTL sqlite3 -separator $'\\t' /etc/pihole/gravity.db \"SELECT id, enabled, address, IFNULL(comment,'') FROM adlist ORDER BY id;\"")
            .build(),
        true,
        None,
    )?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            Some(AdList {
                id: p.next()?.parse().ok()?,
                enabled: p.next()? == "1",
                address: p.next()?.to_string(),
                comment: p.next().unwrap_or("").to_string(),
            })
        })
        .collect())
}

pub fn set_enabled(ssh: &Ssh, id: i64, enabled: bool, t: &TaskCtx) -> Result<()> {
    let s = RemoteScript::new()
        .body(&format!(
            "docker exec pihole pihole-FTL sqlite3 /etc/pihole/gravity.db \"UPDATE adlist SET enabled={} WHERE id={id};\"\nok \"Zmieniono listę #{id}. Pamiętaj o aktualizacji gravity.\"",
            if enabled { 1 } else { 0 }
        ))
        .build();
    ssh.run(&s, true, Some(t))?;
    Ok(())
}

pub fn update_gravity(ssh: &Ssh, t: &TaskCtx) -> Result<()> {
    ssh.run(&RemoteScript::new().body("docker exec pihole pihole -g").build(), true, Some(t))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_escaping() {
        let s = build_sql(&[("https://x/a'b".into(), "it's".into())]);
        assert!(s.contains("VALUES ('https://x/a''b', 1, 'it''s')"));
        assert!(validate_url("ftp://x").is_err());
        assert!(validate_url("https://x y").is_err());
    }
}
