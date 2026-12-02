//! Zdalne zarządzanie Raspberry Pi przez SSH (systemowy klient `ssh`, klucze i agent użytkownika).

pub mod stats;

use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use crate::config::ConnSettings;
use crate::task::TaskCtx;
use crate::util::sh_quote;

#[derive(Clone, Debug)]
pub struct Ssh {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identity: String,
}

impl Ssh {
    pub fn from_settings(c: &ConnSettings) -> Result<Self> {
        let host = c.host.trim();
        if host.is_empty() || host.starts_with('-') || host.chars().any(char::is_whitespace) {
            bail!("Podaj poprawny adres Raspberry Pi w zakładce Połączenie");
        }
        crate::util::validate_username(c.user.trim())?;
        Ok(Self { host: host.into(), port: c.port, user: c.user.trim().into(), identity: c.identity_file.trim().into() })
    }

    fn command(&self) -> Command {
        let ctl = crate::util::cache_dir().join("ssh-%C");
        let mut c = Command::new("ssh");
        c.args([
            "-o", "BatchMode=yes",
            "-o", "ConnectTimeout=10",
            "-o", "StrictHostKeyChecking=accept-new",
            "-o", "ServerAliveInterval=15",
            "-o", "ControlMaster=auto",
            "-o", "ControlPersist=120",
        ]);
        c.arg("-o").arg(format!("ControlPath={}", ctl.display()));
        c.arg("-p").arg(self.port.to_string());
        if !self.identity.is_empty() {
            c.arg("-i").arg(&self.identity);
        }
        c.arg(format!("{}@{}", self.user, self.host));
        c
    }

    /// Wykonuje skrypt bash na Pi (przez stdin, więc sekrety nie trafiają do listy procesów).
    /// `root` = przez `sudo -n`. Każda linia wyjścia trafia do logu zadania (jeśli podany).
    pub fn run(&self, script: &str, root: bool, t: Option<&TaskCtx>) -> Result<String> {
        let remote_cmd = if root { "sudo -n bash -s" } else { "bash -s" };
        let mut child = self
            .command()
            .arg(remote_cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("nie można uruchomić klienta ssh")?;
        let mut stdin = child.stdin.take().unwrap();
        let script_owned = script.to_string();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(script_owned.as_bytes());
        });

        let stderr = child.stderr.take().unwrap();
        let t_err = t.cloned();
        let err_thread = std::thread::spawn(move || {
            let mut tail: Vec<String> = Vec::new();
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Some(t) = &t_err {
                    t.log(format!("  {line}"));
                }
                tail.push(line);
                if tail.len() > 20 {
                    tail.remove(0);
                }
            }
            tail
        });

        let mut stdout_all = String::new();
        for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            if let Some(t) = t {
                t.log(format!("  {line}"));
            }
            stdout_all.push_str(&line);
            stdout_all.push('\n');
        }
        let status = child.wait()?;
        let _ = writer.join();
        let tail = err_thread.join().unwrap_or_default();
        if !status.success() {
            let joined = tail.join(" | ");
            if joined.contains("sudo: a password is required") || joined.contains("sudo: a terminal is required") {
                bail!("użytkownik {} nie ma sudo bez hasła na Pi (wymagane do zarządzania)", self.user);
            }
            if joined.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                bail!("klucz hosta się zmienił (np. po ponownym nagraniu systemu) – użyj przycisku „Zapomnij klucz hosta” w zakładce Połączenie");
            }
            if joined.contains("Permission denied") {
                bail!("odmowa dostępu SSH – sprawdź użytkownika i klucz (logowanie odbywa się wyłącznie kluczem)");
            }
            let code = status.code().map_or_else(|| "przerwane sygnałem".to_string(), |c| format!("kod {c}"));
            if joined.trim().is_empty() {
                bail!("polecenie zdalne zakończyło się błędem ({code}) bez komunikatu");
            }
            bail!("polecenie zdalne zakończyło się błędem ({code}): {joined}");
        }
        Ok(stdout_all)
    }

    /// Argumenty `ssh -t` dla sesji interaktywnej w terminalu (bez BatchMode – terminal
    /// może zapytać o hasło klucza; bez współdzielonego połączenia, żeby nie blokować zadań).
    pub fn interactive_argv(&self, remote_cmd: &str) -> Vec<String> {
        let mut v: Vec<String> = ["ssh", "-t", "-o", "ConnectTimeout=10", "-o", "StrictHostKeyChecking=accept-new", "-o", "ServerAliveInterval=15"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        v.extend(["-p".to_string(), self.port.to_string()]);
        if !self.identity.is_empty() {
            v.extend(["-i".to_string(), self.identity.clone()]);
        }
        v.push(format!("{}@{}", self.user, self.host));
        v.push(remote_cmd.to_string());
        v
    }

    pub fn forget_host_key(&self) -> Result<String> {
        let target = if self.port == 22 { self.host.clone() } else { format!("[{}]:{}", self.host, self.port) };
        let o = Command::new("ssh-keygen").args(["-R", &target]).output()?;
        Ok(String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
    }
}

/// Budowniczy skryptu: zmienne środowiskowe (bezpiecznie cytowane) + pliki + treść.
/// Całość jest ujęta w `{ ...; } </dev/null`, aby polecenia czytające stdin nie
/// „zjadły” dalszej części skryptu przekazywanego do `bash -s`.
pub struct RemoteScript {
    env: Vec<(String, String)>,
    body: Vec<String>,
}

impl Default for RemoteScript {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteScript {
    pub fn new() -> Self {
        Self { env: Vec::new(), body: vec![COMMON_FUNCS.to_string()] }
    }

    pub fn env(mut self, k: &str, v: impl ToString) -> Self {
        debug_assert!(k.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
        self.env.push((k.into(), v.to_string()));
        self
    }

    pub fn flag(self, k: &str, v: bool) -> Self {
        self.env(k, if v { "1" } else { "0" })
    }

    /// Zapis pliku. `path_expr` to wyrażenie powłoki (np. "$DOCKER_DIR/docker-compose.yml") –
    /// musi pochodzić z kodu programu, wartości użytkownika przekazuj przez env().
    pub fn file(mut self, path_expr: &str, content: &str, mode: &str) -> Self {
        let delim = format!("PARRY_EOF_{}", crate::util::random_hex(8).unwrap_or_else(|_| "X1".into()));
        let mut c = content.to_string();
        if !c.ends_with('\n') {
            c.push('\n');
        }
        self.body.push(format!(
            "install -d \"$(dirname \"{path_expr}\")\"\ncat > \"{path_expr}\" <<'{delim}'\n{c}{delim}\nchmod {mode} \"{path_expr}\"\n"
        ));
        self
    }

    pub fn body(mut self, s: &str) -> Self {
        self.body.push(s.to_string());
        self
    }

    pub fn build(&self) -> String {
        let mut s = String::from("set -euo pipefail\n");
        for (k, v) in &self.env {
            s.push_str(&format!("export {k}={}\n", sh_quote(v)));
        }
        s.push_str("{\n");
        for b in &self.body {
            s.push_str(b);
            if !b.ends_with('\n') {
                s.push('\n');
            }
        }
        s.push_str("} </dev/null\n");
        s
    }
}

/// Funkcje pomocnicze dostępne w każdym skrypcie.
const COMMON_FUNCS: &str = r#"
msg()  { echo "[*] $*"; }
ok()   { echo "[+] $*"; }
warn() { echo "[!] $*" >&2; }
# Scalanie /etc/docker/daemon.json zamiast nadpisywania (zachowuje userns-remap, log-opts itd.)
daemon_json_merge() {
python3 - "$1" <<'PYEOF'
import json, os, sys
p = "/etc/docker/daemon.json"
try:
    with open(p) as f: d = json.load(f)
except Exception:
    d = {}
d.update(json.loads(sys.argv[1]))
os.makedirs("/etc/docker", exist_ok=True)
with open(p, "w") as f:
    json.dump(d, f, indent=2); f.write("\n")
PYEOF
}
daemon_json_del() {
python3 - "$1" <<'PYEOF'
import json, sys
p = "/etc/docker/daemon.json"
try:
    with open(p) as f: d = json.load(f)
except Exception:
    sys.exit(0)
d.pop(sys.argv[1], None)
with open(p, "w") as f:
    json.dump(d, f, indent=2); f.write("\n")
PYEOF
}
container_running() { docker ps -q -f "name=^$1\$" | grep -q .; }
"#;

/// Fakty o Pi potrzebne do wygenerowania konfiguracji.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub ip: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    pub hostname: String,
}

pub fn probe_facts(ssh: &Ssh) -> Result<Facts> {
    let out = ssh.run(
        "echo \"ip=$(hostname -I 2>/dev/null | awk '{print $1}')\"\necho \"uid=$(id -u)\"\necho \"gid=$(id -g)\"\necho \"home=$HOME\"\necho \"hostname=$(hostname)\"\n",
        false,
        None,
    )?;
    let mut f = Facts::default();
    for l in out.lines() {
        if let Some((k, v)) = l.split_once('=') {
            match k {
                "ip" => f.ip = v.trim().into(),
                "uid" => f.uid = v.trim().parse().unwrap_or(1000),
                "gid" => f.gid = v.trim().parse().unwrap_or(1000),
                "home" => f.home = v.trim().into(),
                "hostname" => f.hostname = v.trim().into(),
                _ => {}
            }
        }
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_builder_quotes_and_wraps() {
        let s = RemoteScript::new().env("PASS", "a'b$c").file("$DIR/x", "line", "600").body("echo hi").build();
        assert!(s.contains("export PASS='a'\\''b$c'"));
        assert!(s.trim_end().ends_with("} </dev/null"));
        assert!(s.contains("chmod 600 \"$DIR/x\""));
        // test składni w bash -n
        let st = Command::new("bash").arg("-n").stdin(Stdio::piped()).spawn().and_then(|mut c| {
            c.stdin.take().unwrap().write_all(s.as_bytes())?;
            c.wait()
        });
        assert!(st.unwrap().success());
    }
}
