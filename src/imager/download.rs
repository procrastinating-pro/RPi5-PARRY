//! Pobieranie obrazu do pamięci podręcznej (~/.cache/rpi5-parry/images).

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;

use super::oslist::OsImage;
use crate::task::TaskCtx;

pub fn http_client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent(concat!("rpi5-parry/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(20))
        .timeout(None)
        .build()?)
}

fn sha256_file(path: &std::path::Path, t: &TaskCtx) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let total = f.metadata()?.len().max(1);
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        done += n as u64;
        t.progress(done as f32 / total as f32, "Weryfikacja pobranego pliku (SHA-256)");
    }
    Ok(hex::encode(h.finalize()))
}

/// Zwraca ścieżkę do pobranego obrazu (korzysta z cache, jeśli plik jest kompletny).
pub fn ensure_downloaded(img: &OsImage, t: &TaskCtx) -> Result<PathBuf> {
    let dir = crate::util::cache_dir().join("images");
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(img.file_name());

    if target.exists() {
        let len = target.metadata()?.len();
        let size_ok = img.download_size.is_none_or(|s| s == len);
        let sha_ok = match &img.download_sha256 {
            Some(exp) if size_ok => &sha256_file(&target, t)? == exp,
            _ => size_ok,
        };
        if size_ok && sha_ok {
            t.log(format!("Używam obrazu z pamięci podręcznej: {}", target.display()));
            return Ok(target);
        }
        t.log("Plik w cache jest niekompletny lub uszkodzony – pobieram ponownie.");
        std::fs::remove_file(&target)?;
    }

    t.log(format!("Pobieranie: {}", img.url));
    let part = target.with_extension("part");
    let mut resp = http_client()?
        .get(&img.url)
        .send()
        .and_then(|r| r.error_for_status())
        .context("błąd pobierania obrazu")?;
    let total = resp.content_length().or(img.download_size).unwrap_or(0);
    let mut out = std::fs::File::create(&part)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    let mut last = std::time::Instant::now();
    loop {
        let n = resp.read(&mut buf).context("przerwane pobieranie")?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        h.update(&buf[..n]);
        done += n as u64;
        if last.elapsed().as_millis() > 200 {
            last = std::time::Instant::now();
            let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
            t.progress(
                frac,
                format!(
                    "Pobieranie {} / {}",
                    crate::util::human_bytes(done),
                    crate::util::human_bytes(total)
                ),
            );
        }
    }
    out.sync_all()?;
    drop(out);

    if total > 0 && done != total {
        bail!("pobrano {done} z {total} bajtów – połączenie zostało przerwane");
    }
    if let Some(exp) = &img.download_sha256 {
        let got = hex::encode(h.finalize());
        if &got != exp {
            let _ = std::fs::remove_file(&part);
            bail!("suma SHA-256 pobranego pliku się nie zgadza (oczekiwano {exp}, jest {got})");
        }
        t.log("Suma SHA-256 pobranego pliku: OK");
    }
    std::fs::rename(&part, &target)?;
    t.log(format!("Zapisano: {}", target.display()));
    Ok(target)
}
