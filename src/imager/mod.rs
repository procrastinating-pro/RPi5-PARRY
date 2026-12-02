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

/// Jak pomocnik dostaje uprawnienia roota.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Elevation {
    /// Okno polkit (GUI).
    Pkexec,
    /// `sudo -n` – hasło zostało już podane w terminalu (`sudo -v`), używane przez TUI.
    SudoCached,
}

pub fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

pub fn has_command(cmd: &str) -> bool {
    which(cmd)
}

/// Uruchamia pomocnika z uprawnieniami roota (polkit) i przekazuje jego postęp do zadania.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn run_write_job(job: &WriteJob, t: &TaskCtx) -> Result<()> {
    run_write_job_as(job, t, Elevation::Pkexec)
}

pub fn run_write_job_as(job: &WriteJob, t: &TaskCtx, how: Elevation) -> Result<()> {
    let job_path = crate::util::cache_dir().join(format!("write-job-{}.json", crate::util::random_hex(6)?));
    crate::util::write_private(&job_path, serde_json::to_string(job)?.as_bytes())?;
    let exe = std::env::current_exe().context("nie można ustalić ścieżki programu")?;

    let mut cmd = if is_root() {
        Command::new(&exe)
    } else if how == Elevation::SudoCached && which("sudo") {
        t.log("Uprawnienia administratora: sudo");
        let mut c = Command::new("sudo");
        c.arg("-n").arg(&exe);
        c
    } else if which("pkexec") {
        t.log("Proszę o uprawnienia administratora (okno polkit)…");
        let mut c = Command::new("pkexec");
        c.arg(&exe);
        c
    } else {
        let _ = std::fs::remove_file(&job_path);
        bail!("brak pkexec (polkit) i sudo – uruchom program jako root, aby nagrać obraz");
    };
    cmd.arg("--helper-write").arg(&job_path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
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
        // pkexec zwraca 126/127, gdy użytkownik anuluje uwierzytelnienie; sudo -n bez
        // zapamiętanego hasła kończy się kodem 1.
        bail!("pomocnik zakończył się bez powodzenia (kod {:?}) – anulowano uwierzytelnienie?", status.code());
    }
    Ok(())
}
