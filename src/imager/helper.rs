//! Uprzywilejowany pomocnik: `rpi5-parry --helper-write <zadanie.json>` uruchamiany przez pkexec.
//! Zapisuje obraz na nośnik, weryfikuje go i nakłada plan personalizacji. Komunikuje się
//! z GUI przez stdout liniami: `LOG ...`, `PROGRESS <etap> <zrobione> <razem>`, `ERROR ...`, `DONE`.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufReader, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::devices;
use super::firstboot::FirstBootPlan;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WriteJob {
    pub image_path: String,
    pub device: String,
    /// SHA-256 rozpakowanego obrazu (pole extract_sha256 z listy Imagera).
    pub expected_sha256: Option<String>,
    pub expected_size: Option<u64>,
    pub verify: bool,
    pub plan: Option<FirstBootPlan>,
}

const BLKRRPART: u64 = 0x125F;
const BLKFLSBUF: u64 = 0x1261;
const CHUNK: usize = 4 << 20;

fn out(line: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{line}");
    let _ = o.flush();
}
fn log(msg: &str) {
    out(&format!("LOG {msg}"));
}
fn progress(stage: &str, done: u64, total: u64) {
    out(&format!("PROGRESS {stage} {done} {total}"));
}

pub fn helper_main(job_path: &str) -> i32 {
    match run(job_path) {
        Ok(()) => {
            out("DONE");
            0
        }
        Err(e) => {
            out(&format!("ERROR {}", format!("{e:#}").replace('\n', " ")));
            1
        }
    }
}

fn run_cmd(cmd: &str, args: &[&str]) -> Result<()> {
    let st = Command::new(cmd).args(args).status().with_context(|| format!("nie można uruchomić {cmd}"))?;
    anyhow::ensure!(st.success(), "{cmd} {} zakończył się błędem", args.join(" "));
    Ok(())
}

/// Ponowna, niezależna od GUI weryfikacja, że cel jest bezpiecznym dyskiem.
fn check_device(dev: &str) -> Result<devices::Disk> {
    if !dev.starts_with("/dev/") || dev.contains("..") {
        bail!("nieprawidłowe urządzenie {dev}");
    }
    let o = Command::new("lsblk").args(devices::LSBLK_ARGS).arg(dev).output()?;
    anyhow::ensure!(o.status.success(), "lsblk nie rozpoznaje {dev}");
    let disks = devices::parse_lsblk(&String::from_utf8_lossy(&o.stdout))?;
    let d = disks.into_iter().next().with_context(|| format!("{dev} nie jest całym dyskiem"))?;
    if d.is_system {
        bail!("{dev} zawiera system operacyjny tego komputera – zapis zablokowany");
    }
    Ok(d)
}

struct MountGuard(PathBuf);
impl Drop for MountGuard {
    fn drop(&mut self) {
        let _ = Command::new("umount").arg(&self.0).status();
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn mount(part: &str, fstype: &str, tag: &str) -> Result<MountGuard> {
    let dir = PathBuf::from(format!("/tmp/rpi5-parry-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    run_cmd("mount", &["-t", fstype, part, dir.to_str().unwrap()])?;
    Ok(MountGuard(dir))
}

fn wait_for(path: &str) -> Result<()> {
    for _ in 0..60 {
        if Path::new(path).exists() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    bail!("partycja {path} nie pojawiła się po zapisie obrazu")
}

fn safe_boot_name(n: &str) -> bool {
    !n.is_empty() && !n.starts_with('.') && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn safe_root_path(p: &str) -> bool {
    p.starts_with('/') && p.len() > 1 && !p.split('/').any(|c| c == ".." || c == ".") && !p.contains('\0')
}

fn read_full(r: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("błąd odczytu obrazu"),
        }
    }
    Ok(n)
}

fn run(job_path: &str) -> Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        bail!("pomocnik musi działać z uprawnieniami roota");
    }
    let job: WriteJob = serde_json::from_slice(&std::fs::read(job_path)?).context("nieprawidłowe zadanie")?;
    let disk = check_device(&job.device)?;
    log(&format!("Cel: {}", disk.label()));

    if let Some(sz) = job.expected_size {
        anyhow::ensure!(disk.size >= sz, "nośnik jest za mały ({} < {})", disk.size, sz);
    }

    // 1. Odmontowanie partycji nośnika
    for mp in &disk.mountpoints {
        log(&format!("Odmontowywanie {mp}"));
        run_cmd("umount", &[mp.as_str()])?;
    }

    // 2. Źródło (xz lub surowy .img)
    let img_file = std::fs::File::open(&job.image_path).with_context(|| format!("brak pliku {}", job.image_path))?;
    let raw_len = img_file.metadata()?.len();
    let is_xz = job.image_path.ends_with(".xz");
    let total = job.expected_size.unwrap_or(if is_xz { 0 } else { raw_len });
    let mut src: Box<dyn Read> = if is_xz {
        Box::new(xz2::read::XzDecoder::new_multi_decoder(BufReader::with_capacity(1 << 20, img_file)))
    } else {
        Box::new(BufReader::with_capacity(1 << 20, img_file))
    };

    // 3. Zapis (O_EXCL: jądro odmówi, jeśli coś nadal używa urządzenia)
    let mut dev = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_EXCL)
        .open(&job.device)
        .with_context(|| format!("nie można otworzyć {} na wyłączność (czy jest zamontowany?)", job.device))?;
    let mut buf = vec![0u8; CHUNK];
    let mut hasher = Sha256::new();
    let mut written = 0u64;
    let mut last = std::time::Instant::now();
    log("Zapisywanie obrazu…");
    loop {
        let n = read_full(&mut src, &mut buf)?;
        if n == 0 {
            break;
        }
        dev.write_all(&buf[..n]).context("błąd zapisu na nośnik")?;
        hasher.update(&buf[..n]);
        written += n as u64;
        if last.elapsed().as_millis() > 250 {
            last = std::time::Instant::now();
            progress("write", written, total);
        }
    }
    progress("write", written, total.max(written));
    log("Opróżnianie buforów (sync)…");
    dev.sync_all()?;
    let written_sha = hex::encode(hasher.finalize());
    if let Some(exp) = &job.expected_sha256 {
        if &written_sha != exp {
            bail!("SHA-256 obrazu się nie zgadza – plik źródłowy jest uszkodzony (oczekiwano {exp}, jest {written_sha})");
        }
        log("SHA-256 rozpakowanego obrazu: OK");
    }

    // 4. Weryfikacja odczytem z nośnika (z pominięciem cache jądra)
    if job.verify {
        unsafe { libc::ioctl(dev.as_raw_fd(), BLKFLSBUF as _) };
        let mut rd = std::fs::File::open(&job.device)?;
        let mut h = Sha256::new();
        let mut left = written;
        let mut done = 0u64;
        log("Weryfikacja zapisu…");
        while left > 0 {
            let want = (left as usize).min(CHUNK);
            let n = read_full(&mut rd, &mut buf[..want])?;
            anyhow::ensure!(n == want, "nośnik zwrócił mniej danych niż zapisano");
            h.update(&buf[..n]);
            left -= n as u64;
            done += n as u64;
            if last.elapsed().as_millis() > 250 {
                last = std::time::Instant::now();
                progress("verify", done, written);
            }
        }
        anyhow::ensure!(hex::encode(h.finalize()) == written_sha, "weryfikacja nieudana – nośnik może być uszkodzony");
        log("Weryfikacja zapisu: OK");
    }

    // 5. Odświeżenie tablicy partycji
    let rr = unsafe { libc::ioctl(dev.as_raw_fd(), BLKRRPART as _) };
    drop(dev);
    if rr != 0 {
        let _ = Command::new("partprobe").arg(&job.device).status();
    }
    let _ = Command::new("udevadm").arg("settle").status();

    // 6. Personalizacja
    if let Some(plan) = &job.plan {
        apply_plan(&job.device, plan)?;
    }
    let _ = Command::new("sync").status();
    Ok(())
}

fn apply_plan(device: &str, plan: &FirstBootPlan) -> Result<()> {
    let boot_part = devices::partition_path(device, 1);
    wait_for(&boot_part)?;
    {
        log("Personalizacja partycji bootfs…");
        let g = mount(&boot_part, "vfat", "boot")?;
        for f in &plan.boot_files {
            anyhow::ensure!(safe_boot_name(&f.path), "niedozwolona nazwa pliku bootfs: {}", f.path);
            std::fs::write(g.0.join(&f.path), &f.content)?;
            log(&format!("  bootfs/{}", f.path));
        }
        if !plan.config_txt_append.is_empty() {
            let mut cfg = std::fs::OpenOptions::new().append(true).open(g.0.join("config.txt")).context("brak config.txt na bootfs")?;
            cfg.write_all(plan.config_txt_append.as_bytes())?;
            log("  bootfs/config.txt (dopisano NVMe/chłodzenie)");
        }
        run_cmd("sync", &[])?;
    }
    if plan.needs_rootfs() {
        let root_part = devices::partition_path(device, 2);
        wait_for(&root_part)?;
        log("Personalizacja partycji rootfs…");
        let g = mount(&root_part, "ext4", "root")?;
        for f in &plan.root_files {
            anyhow::ensure!(safe_root_path(&f.path), "niedozwolona ścieżka rootfs: {}", f.path);
            let target = g.0.join(f.path.trim_start_matches('/'));
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            // Nie podążamy za dowiązaniem – mogłoby wskazywać na plik systemu gospodarza.
            if std::fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
                std::fs::remove_file(&target)?;
            }
            std::fs::write(&target, &f.content)?;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(f.mode))?;
            std::os::unix::fs::chown(&target, Some(0), Some(0))?;
            log(&format!("  rootfs{}", f.path));
        }
        for (link, dest) in &plan.root_symlinks {
            anyhow::ensure!(safe_root_path(link), "niedozwolona ścieżka rootfs: {link}");
            let target = g.0.join(link.trim_start_matches('/'));
            let _ = std::fs::remove_file(&target);
            std::os::unix::fs::symlink(dest, &target)?;
            log(&format!("  rootfs{link} -> {dest}"));
        }
        run_cmd("sync", &[])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_guards() {
        assert!(safe_boot_name("user-data"));
        assert!(!safe_boot_name("../x"));
        assert!(!safe_boot_name("a/b"));
        assert!(safe_root_path("/etc/hostname"));
        assert!(!safe_root_path("/etc/../shadow"));
        assert!(!safe_root_path("etc/hostname"));
    }
}
