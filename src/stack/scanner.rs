//! NETRUNNER async-scanner (TUI) na Raspberry Pi: kompilacja ze źródeł, status,
//! uruchamianie w terminalu przez `ssh -t` oraz deinstalacja.
//! Projekt: https://github.com/procrastinating-pro/netrunner-async-scanner (MIT).

use anyhow::{bail, Result};

use crate::remote::{RemoteScript, Ssh};
use crate::task::TaskCtx;

pub const REPO: &str = "https://github.com/procrastinating-pro/netrunner-async-scanner.git";
pub const REPO_WEB: &str = "https://github.com/procrastinating-pro/netrunner-async-scanner";
/// Przypięta wersja (domyślna – zawsze ten sam kod). Wpisanie gałęzi, np. `main`, instaluje najnowszy kod.
pub const PINNED: &str = "47064ebc74b378fa26d684c859a0415d4c3fb122";
/// Minimalna wersja Rusta wymagana przez TUI skanera.
const MIN_RUST: &str = "1.87.0";

/// Commit (7–40 znaków hex) albo nazwa gałęzi / tagu.
pub fn validate_ref(r: &str) -> Result<()> {
    let ok = !r.is_empty()
        && r.len() <= 100
        && !r.starts_with('-')
        && !r.contains("..")
        && r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
    if !ok {
        bail!("Nieprawidłowa wersja skanera '{r}' – podaj commit albo nazwę gałęzi (np. main)");
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub installed: bool,
    pub commit: String,
    pub rustc: String,
    pub reports: u32,
}

const STATUS: &str = r#"
export PATH="$HOME/.cargo/bin:$PATH"
if [ -x "$HOME/.local/bin/async-scanner" ]; then echo "installed=1"; else echo "installed=0"; fi
echo "commit=$(cat "$HOME/.local/share/rpi5-parry/scanner.commit" 2>/dev/null || true)"
echo "rustc=$(rustc --version 2>/dev/null | awk '{print $2}' || true)"
if [ -d "$HOME/netrunner/reports" ]; then
  echo "reports=$(find "$HOME/netrunner/reports" -maxdepth 1 -name '*.json' | wc -l)"
fi
"#;

pub fn status(ssh: &Ssh) -> Result<Status> {
    let out = ssh.run(&RemoteScript::new().body(STATUS).build(), false, None)?;
    Ok(parse_status(&out))
}

fn parse_status(out: &str) -> Status {
    let mut s = Status::default();
    for l in out.lines() {
        match l.split_once('=') {
            Some(("installed", v)) => s.installed = v.trim() == "1",
            Some(("commit", v)) => s.commit = v.trim().to_string(),
            Some(("rustc", v)) => s.rustc = v.trim().to_string(),
            Some(("reports", v)) => s.reports = v.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    s
}

/// Pakiety systemowe (root): narzędzia sieciowe używane przez skaner + kompilator.
const PACKAGES: &str = r#"
export DEBIAN_FRONTEND=noninteractive
msg "Instalacja pakietów: kompilator, git, iproute2, ping, avahi-utils"
apt-get update -qq
apt-get install -y -qq --no-install-recommends build-essential pkg-config git curl ca-certificates \
  iproute2 iputils-ping avahi-utils
ok "Pakiety gotowe"
"#;

/// Kompilacja jako zwykły użytkownik (bez roota): rustup → git → cargo install do ~/.local.
const BUILD: &str = r#"
export PATH="$HOME/.cargo/bin:$PATH"
have=$(rustc --version 2>/dev/null | awk '{print $2}' || true)
if [ -z "$have" ] || [ "$(printf '%s\n%s\n' "$MIN_RUST" "$have" | sort -V | head -n1)" != "$MIN_RUST" ]; then
  if command -v rustup >/dev/null 2>&1; then
    msg "Aktualizacja Rusta (jest ${have:-brak}, wymagany $MIN_RUST+)"
    rustup update stable
    rustup default stable
  else
    msg "Instalacja Rusta przez rustup (profil minimal, tylko dla użytkownika $USER)"
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path
  fi
fi
ok "Rust: $(rustc --version)"

SRC="$HOME/.local/src/netrunner-async-scanner"
mkdir -p "$HOME/.local/src" "$HOME/.local/share/rpi5-parry" "$HOME/netrunner"
if [ -d "$SRC/.git" ]; then
  git -C "$SRC" remote set-url origin "$REPO"
else
  msg "Pobieranie źródeł: $REPO"
  git clone --quiet "$REPO" "$SRC"
fi
git -C "$SRC" fetch --quiet origin "$REF"
git -C "$SRC" checkout --quiet --detach FETCH_HEAD
COMMIT=$(git -C "$SRC" rev-parse HEAD)
ok "Wersja źródeł: $COMMIT"

msg "Kompilacja async-scanner (tylko TUI, bez GUI) – na Raspberry Pi 5 trwa to zwykle 5–15 minut"
cargo install --path "$SRC" --locked --no-default-features --bin async-scanner --root "$HOME/.local" --force
echo "$COMMIT" > "$HOME/.local/share/rpi5-parry/scanner.commit"
ok "Zainstalowano: $HOME/.local/bin/async-scanner"
"#;

pub fn install(ssh: &Ssh, git_ref: &str, t: &TaskCtx) -> Result<()> {
    validate_ref(git_ref)?;
    ssh.run(&RemoteScript::new().body(PACKAGES).build(), true, Some(t))?;
    let script = RemoteScript::new()
        .env("REPO", REPO)
        .env("REF", git_ref)
        .env("MIN_RUST", MIN_RUST)
        .body(BUILD)
        .build();
    ssh.run(&script, false, Some(t))?;
    t.log("Uruchom skaner przyciskiem „Otwórz skaner w terminalu”. Raporty: ~/netrunner/reports na Pi.");
    Ok(())
}

const UNINSTALL: &str = r#"
export PATH="$HOME/.cargo/bin:$PATH"
if command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.local/bin/async-scanner" ]; then
  cargo uninstall --root "$HOME/.local" async-scanner || rm -f "$HOME/.local/bin/async-scanner"
else
  rm -f "$HOME/.local/bin/async-scanner"
fi
rm -rf "$HOME/.local/src/netrunner-async-scanner"
rm -f "$HOME/.local/share/rpi5-parry/scanner.commit"
if [ "$DELETE_REPORTS" = 1 ]; then rm -rf "$HOME/netrunner"; ok "Usunięto raporty (~/netrunner)"; fi
ok "Skaner odinstalowany (Rust w ~/.cargo pozostaje: usuniesz go przez 'rustup self uninstall')"
"#;

pub fn uninstall(ssh: &Ssh, delete_reports: bool, t: &TaskCtx) -> Result<()> {
    let script = RemoteScript::new().flag("DELETE_REPORTS", delete_reports).body(UNINSTALL).build();
    ssh.run(&script, false, Some(t))?;
    Ok(())
}

/// Polecenie uruchamiane na Pi w sesji `ssh -t` (raporty trafiają do ~/netrunner/reports).
pub const REMOTE_LAUNCH: &str = "mkdir -p ~/netrunner && cd ~/netrunner && { ulimit -n 65535 2>/dev/null || true; } && exec ~/.local/bin/async-scanner";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs() {
        validate_ref(PINNED).unwrap();
        validate_ref("main").unwrap();
        validate_ref("v0.3.1").unwrap();
        for bad in ["", "-x", "a b", "a;b", "$(x)", "../x", "a..b"] {
            assert!(validate_ref(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn status_parse() {
        let s = parse_status("installed=1\ncommit=abc\nrustc=1.90.0\nreports=3\n");
        assert!(s.installed);
        assert_eq!((s.commit.as_str(), s.rustc.as_str(), s.reports), ("abc", "1.90.0", 3));
    }

    #[test]
    fn scripts_parse() {
        for body in [STATUS, PACKAGES, BUILD, UNINSTALL] {
            let script = RemoteScript::new().env("REPO", REPO).env("REF", "main").env("MIN_RUST", MIN_RUST).flag("DELETE_REPORTS", false).body(body).build();
            let st = std::process::Command::new("bash").args(["-n", "-c", &script]).status().unwrap();
            assert!(st.success());
        }
    }

    /// Status działa lokalnie (brak skanera → installed=0, bez błędu przy set -euo pipefail).
    #[test]
    fn status_runs_without_scanner() {
        let tmp = std::env::temp_dir().join(format!("parry-scan-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let out = std::process::Command::new("bash")
            .args(["-c", &RemoteScript::new().body(STATUS).build()])
            .env("HOME", &tmp)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(!parse_status(&String::from_utf8_lossy(&out.stdout)).installed);
    }
}
