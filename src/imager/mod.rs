//! Nagrywanie obrazu: lista systemów → pobranie → zapis przez pomocnika (pkexec) → personalizacja.

pub mod devices;
pub mod download;
pub mod firstboot;
pub mod helper;
pub mod oslist;

use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use crate::task::TaskCtx;
use helper::WriteJob;

fn which(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
        .unwrap_or(false)
}

/// Uruchamia pomocnika z uprawnieniami roota i przekazuje jego postęp do zadania.
pub fn run_write_job(job: &WriteJob, t: &TaskCtx) -> Result<()> {
    let job_path = crate::util::cache_dir().join(format!("write-job-{}.json", crate::util::random_hex(6)?));
    crate::util::write_private(&job_path, serde_json::to_string(job)?.as_bytes())?;
    let exe = std::env::current_exe().context("nie można ustalić ścieżki programu")?;

    let mut cmd = if unsafe { libc::geteuid() } == 0 {
        Command::new(&exe)
    } else if which("pkexec") {
        let mut c = Command::new("pkexec");
        c.arg(&exe);
        c
    } else {
        let _ = std::fs::remove_file(&job_path);
        bail!("brak pkexec (polkit) – uruchom program przez sudo, aby nagrać obraz");
    };
    cmd.arg("--helper-write").arg(&job_path).stdout(Stdio::piped()).stderr(Stdio::piped());
    t.log("Proszę o uprawnienia administratora (okno polkit)…");
    let mut child = cmd.spawn().context("nie można uruchomić pomocnika")?;

    let stderr = child.stderr.take().unwrap();
    let t_err = t.clone();
    let err_thread = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            t_err.log(format!("[helper] {line}"));
        }
    });

    let mut error: Option<String> = None;
    let mut done = false;
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if let Some(msg) = line.strip_prefix("LOG ") {
            t.log(msg);
        } else if let Some(p) = line.strip_prefix("PROGRESS ") {
            let mut it = p.split_whitespace();
            let stage = it.next().unwrap_or("");
            let d: u64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let tot: u64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let label = match stage {
                "write" => "Zapis",
                "verify" => "Weryfikacja",
                _ => stage,
            };
            let frac = if tot > 0 { d as f32 / tot as f32 } else { 0.0 };
            t.progress(
                frac,
                format!("{label}: {} / {}", crate::util::human_bytes(d), crate::util::human_bytes(tot)),
            );
        } else if let Some(e) = line.strip_prefix("ERROR ") {
            error = Some(e.to_string());
        } else if line == "DONE" {
            done = true;
        } else {
            t.log(line);
        }
    }
    let status = child.wait()?;
    let _ = err_thread.join();
    let _ = std::fs::remove_file(&job_path);

    if let Some(e) = error {
        bail!("{e}");
    }
    if !status.success() || !done {
        // pkexec zwraca 126/127, gdy użytkownik anuluje uwierzytelnienie.
        bail!("pomocnik zakończył się bez powodzenia (kod {:?}) – anulowano uwierzytelnienie?", status.code());
    }
    Ok(())
}
