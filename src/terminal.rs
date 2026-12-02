//! Otwieranie polecenia w lokalnym emulatorze terminala (dla programów TUI, np. skanera).

use anyhow::{bail, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Emulatory terminala i sposób przekazania polecenia (argumenty przed argv polecenia).
const TERMINALS: &[(&str, &[&str])] = &[
    ("x-terminal-emulator", &["-e"]),
    ("ptyxis", &["--"]),
    ("gnome-terminal", &["--"]),
    ("kgx", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("mate-terminal", &["-x"]),
    ("tilix", &["-e"]),
    ("alacritty", &["-e"]),
    ("kitty", &[]),
    ("foot", &[]),
    ("wezterm", &["start", "--"]),
    ("xterm", &["-e"]),
];

fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return p.is_file().then_some(p);
    }
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|d| PathBuf::from(d).join(name))
        .find(|p| p.is_file())
}

/// Pełna linia polecenia emulatora dla podanego argv (pierwszy dostępny terminal).
/// `$TERMINAL` ma pierwszeństwo (z przełącznikiem `-e`).
pub fn command_for(argv: &[String]) -> Option<(String, Vec<String>)> {
    let env_term = std::env::var("TERMINAL").ok().filter(|t| !t.trim().is_empty());
    let candidates: Vec<(String, Vec<&str>)> = env_term
        .into_iter()
        .map(|t| (t, vec!["-e"]))
        .chain(TERMINALS.iter().map(|(n, a)| (n.to_string(), a.to_vec())))
        .collect();
    for (name, pre) in candidates {
        if let Some(path) = which(&name) {
            let mut args: Vec<String> = pre.iter().map(|s| s.to_string()).collect();
            args.extend(argv.iter().cloned());
            return Some((path.display().to_string(), args));
        }
    }
    None
}

/// Uruchamia polecenie w nowym oknie terminala. Zwraca nazwę użytego terminala.
pub fn open(argv: &[String]) -> Result<String> {
    let Some((prog, args)) = command_for(argv) else {
        bail!("Nie znaleziono emulatora terminala (np. gnome-terminal, konsole, xterm). Ustaw zmienną TERMINAL albo skopiuj polecenie i uruchom je ręcznie.");
    };
    let mut child = Command::new(&prog)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow::anyhow!("nie można uruchomić {prog}: {e}"))?;
    // zbieramy proces po zamknięciu okna (bez procesów-zombie)
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(prog)
}

/// Polecenie do skopiowania i uruchomienia ręcznie (argumenty bezpiecznie zacytowane).
pub fn shell_line(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@=~,+".contains(c)) {
                a.clone()
            } else {
                crate::util::sh_quote(a)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_line_quotes_remote_command() {
        let l = shell_line(&["ssh".into(), "-t".into(), "pi@10.0.0.2".into(), "cd ~/x && exec y".into()]);
        assert_eq!(l, "ssh -t pi@10.0.0.2 'cd ~/x && exec y'");
    }

    #[test]
    fn env_terminal_takes_precedence() {
        // /bin/sh istnieje zawsze – traktujemy go jak „terminal” z $TERMINAL
        // SAFETY: test jednowątkowy względem tej zmiennej; inne testy jej nie czytają.
        unsafe { std::env::set_var("TERMINAL", "/bin/sh") };
        let (prog, args) = command_for(&["echo".into(), "x".into()]).unwrap();
        unsafe { std::env::remove_var("TERMINAL") };
        assert_eq!(prog, "/bin/sh");
        assert_eq!(args, vec!["-e", "echo", "x"]);
    }
}
