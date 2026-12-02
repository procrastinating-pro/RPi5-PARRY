//! Drobne narzędzia współdzielone przez moduły.

use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::PathBuf;

/// Bezpieczne cytowanie wartości dla powłoki POSIX (zawsze w apostrofach).
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Docker Compose interpoluje `$VAR` także w wartościach w apostrofach – `$$` to dosłowny `$`.
pub fn compose_escape(s: &str) -> String {
    s.replace('$', "$$")
}

/// Losowy ciąg hex (n bajtów entropii) z /dev/urandom.
pub fn random_hex(n_bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; n_bytes];
    std::fs::File::open("/dev/urandom")
        .context("brak /dev/urandom")?
        .read_exact(&mut buf)?;
    Ok(hex::encode(buf))
}

pub fn human_bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

pub fn cache_dir() -> PathBuf {
    let d = dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("rpi5-parry");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn config_dir() -> PathBuf {
    let d = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("rpi5-parry");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Zapis pliku z uprawnieniami 0600 (sekrety, zadania dla pomocnika).
pub fn write_private(path: &std::path::Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("nie można zapisać {}", path.display()))?;
    f.write_all(data)?;
    Ok(())
}

// ---------------------------------------------------------------- walidacja

/// Ścieżka absolutna bez znaków, które psują compose/fstab/skrypty.
pub fn validate_abs_path(what: &str, p: &str) -> Result<()> {
    if !p.starts_with('/') {
        bail!("{what}: ścieżka musi być absolutna (zaczynać się od /)");
    }
    if p == "/" || p.split('/').any(|c| c == "..") {
        bail!("{what}: niedozwolona ścieżka '{p}'");
    }
    if !p.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+@".contains(c)) {
        bail!("{what}: ścieżka może zawierać tylko litery, cyfry oraz / . _ - + @");
    }
    Ok(())
}

pub fn validate_hostname(h: &str) -> Result<()> {
    let ok = !h.is_empty()
        && h.len() <= 63
        && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !h.starts_with('-')
        && !h.ends_with('-');
    if !ok {
        bail!("Nazwa hosta '{h}' jest nieprawidłowa (litery, cyfry, '-', max 63 znaki)");
    }
    Ok(())
}

pub fn validate_username(u: &str) -> Result<()> {
    let mut chars = u.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_');
    let rest_ok = u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !first_ok || !rest_ok || u.len() > 32 || u == "root" {
        bail!("Nazwa użytkownika '{u}' jest nieprawidłowa (małe litery, cyfry, '_', '-')");
    }
    Ok(())
}

/// Nazwa kontenera / domeny – tylko bezpieczne znaki.
pub fn validate_simple_name(what: &str, s: &str) -> Result<()> {
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        bail!("{what}: '{s}' zawiera niedozwolone znaki");
    }
    Ok(())
}

pub fn validate_ipv4(what: &str, s: &str) -> Result<()> {
    s.parse::<std::net::Ipv4Addr>()
        .map(|_| ())
        .map_err(|_| anyhow::anyhow!("{what}: '{s}' nie jest adresem IPv4"))
}

/// Adres w formacie CIDR, np. 192.168.1.250/24.
pub fn validate_cidr(what: &str, s: &str) -> Result<()> {
    let (ip, mask) = s
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("{what}: podaj adres z maską, np. 192.168.1.250/24"))?;
    validate_ipv4(what, ip)?;
    match mask.parse::<u8>() {
        Ok(m) if m <= 32 => Ok(()),
        _ => bail!("{what}: nieprawidłowa maska '{mask}'"),
    }
}

pub fn split_list(s: &str) -> Vec<String> {
    s.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
        assert_eq!(compose_escape("p$ss$$"), "p$$ss$$$$");
    }

    #[test]
    fn paths() {
        assert!(validate_abs_path("x", "/srv/nas/pliki").is_ok());
        assert!(validate_abs_path("x", "srv").is_err());
        assert!(validate_abs_path("x", "/a/../b").is_err());
        assert!(validate_abs_path("x", "/a:b").is_err());
        assert!(validate_abs_path("x", "/").is_err());
    }

    #[test]
    fn cidr() {
        assert!(validate_cidr("ip", "192.168.1.250/24").is_ok());
        assert!(validate_cidr("ip", "192.168.1.250").is_err());
        assert!(validate_cidr("ip", "192.168.1.250/33").is_err());
    }
}
