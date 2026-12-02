//! Zakładki interfejsu tekstowego: budowanie elementów formularza i obsługa akcji.
//! Logika (SSH, skrypty, walidacja) pochodzi z tych samych modułów co w GUI.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::form::{self as f, Item, CYAN, DIM, GREEN, MAGENTA, RED, YELLOW};
use super::{App, External, Tab};
use crate::config::{CoolerMode, ImagerSettings};
use crate::imager::devices::{self, Disk};
use crate::imager::oslist::{self, InitFormat, OsImage};
use crate::remote::stats::{self, Stats};
use crate::stack::backup::{self, InstallParams, RestoreScope};
use crate::stack::blocklist::{self, AdList};
use crate::stack::containers::{self, Action, Container};
use crate::stack::{cooler, homelab, scanner, system, uninstall};
use crate::task::{Fetch, FetchState};
use crate::util::human_bytes;

/// Odświeżanie pulpitu (rzadziej niż w GUI – połączenie przez WSL/VPN bywa wolniejsze).
const POLL: Duration = Duration::from_millis(1000);
/// Liczba próbek historii na pulpicie (przy 1 s ≈ 4 minuty).
const HIST: usize = 240;

// ======================================================================= identyfikatory

#[derive(Clone, PartialEq)]
pub enum Act {
    // nagrywanie
    ImgModelMenu,
    ImgModel(usize),
    ImgRefreshOs,
    ImgOs(usize),
    ImgFmtMenu,
    ImgFmt(InitFormat),
    ImgRefreshDisks,
    ImgDisk(String),
    ImgWrite,
    // połączenie
    ConnTest,
    ConnForget,
    // pulpit
    SysUpdate,
    SysReboot,
    SysPoweroff,
    // docker
    DockerInstall,
    // homelab
    HlPreview,
    HlHidePreview,
    HlDeploy,
    HlFetchCa,
    // pi-hole
    BlAdd,
    BlShow,
    BlGravity,
    BlToggle(i64, bool),
    // backup
    BkRefresh,
    BkFindDisks,
    BkDisk(String),
    BkFormat,
    BkSave,
    BkRunNow,
    BkSnapMenu,
    BkSnap(String),
    BkScopeMenu,
    BkScope(RestoreScope),
    BkRestore,
    // chłodzenie
    CoolMode(CoolerMode),
    CoolApply,
    CoolDiag,
    // kontenery
    CtRefresh,
    CtMenu(String, bool),
    Ct(String, ContainerAct),
    // skaner
    ScRefresh,
    ScOpen,
    ScPinned,
    ScMain,
    ScInstall,
    ScUninstall,
    // deinstalacja
    UnRun,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ContainerAct {
    Start,
    Stop,
    Restart,
    Logs,
}

impl ContainerAct {
    fn to_action(self) -> Action {
        match self {
            Self::Start => Action::Start,
            Self::Stop => Action::Stop,
            Self::Restart => Action::Restart,
            Self::Logs => Action::Logs,
        }
    }
}

/// Pola edytowane w okienku tekstowym.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    ConnHost,
    ConnPort,
    ConnUser,
    ConnIdentity,
    ImgLocalPath,
    ImgHostname,
    ImgUser,
    ImgPassword,
    ImgPassword2,
    ImgPubKey,
    ImgTz,
    ImgKeyboard,
    ImgIp,
    ImgGateway,
    ImgDns,
    HlNasDir,
    HlDockerDir,
    HlRpiIp,
    HlTz,
    HlPiholePw,
    HlDomains,
    HlPiholePort,
    HlSambaShare,
    HlSambaUser,
    HlSambaPw,
    HlTsKey,
    HlTsRoutes,
    HlVwPort,
    HlGiteaPort,
    HlGiteaSsh,
    HlGiteaUser,
    HlGiteaEmail,
    HlGiteaPw,
    BlCustom,
    BkLabel,
    BkMount,
    BkRetention,
    BkPw,
    BkPw2,
    BkRestorePw,
    ScRef,
}

/// Pola wyboru (tak/nie).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flag {
    ImgUseLocal,
    ImgShowAll,
    ImgCustomize,
    ImgVerify,
    ImgSshPw,
    ImgStaticIp,
    ImgNvme,
    ImgGen3,
    ImgCooler,
    DashLive,
    DockerMaint,
    HlPihole,
    HlSamba,
    HlTailscale,
    HlVw,
    HlGitea,
    HlCaddy,
    HlWatchtower,
    HlUserns,
    HlVwSignups,
    HlGiteaSignups,
    BlProfile(usize),
    BlGravity,
    ScDelReports,
    UnHomelab,
    UnBackup,
    UnUserns,
    UnDeleteNas,
}

// ======================================================================= stan zakładek

pub struct ImgState {
    os: Fetch<Vec<OsImage>>,
    os_model: String,
    selected: Option<usize>,
    use_local: bool,
    local_path: String,
    local_format: InitFormat,
    disks: Vec<Disk>,
    disks_err: Option<String>,
    disks_loaded: bool,
    show_all: bool,
    disk: Option<String>,
    customize: bool,
    verify: bool,
}

impl Default for ImgState {
    fn default() -> Self {
        Self {
            os: Fetch::default(),
            os_model: String::new(),
            selected: None,
            use_local: false,
            local_path: String::new(),
            local_format: InitFormat::CloudInitRpi,
            disks: Vec::new(),
            disks_err: None,
            disks_loaded: false,
            show_all: false,
            disk: None,
            customize: true,
            verify: true,
        }
    }
}

impl ImgState {
    fn refresh_disks(&mut self) {
        match devices::list_local() {
            Ok(d) => {
                self.disks = d;
                self.disks_err = None;
            }
            Err(e) => self.disks_err = Some(format!("{e:#}")),
        }
        self.disks_loaded = true;
        if let Some(sel) = &self.disk
            && !self.disks.iter().any(|d| &d.path == sel && !d.is_system)
        {
            self.disk = None;
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Sample {
    cpu: f32,
    ram: f32,
    cpu_t: Option<f32>,
    nvme_t: Option<f32>,
    rx: Option<f32>,
    tx: Option<f32>,
    rd: Option<f32>,
    wr: Option<f32>,
}

pub struct DashState {
    stats: Fetch<Stats>,
    last_poll: Option<Instant>,
    live: bool,
    hist: VecDeque<Sample>,
    last: Option<Stats>,
}

impl Default for DashState {
    fn default() -> Self {
        Self { stats: Fetch::default(), last_poll: None, live: true, hist: VecDeque::new(), last: None }
    }
}

impl DashState {
    fn push(&mut self, s: &Stats) {
        if self.last.as_ref().is_some_and(|l| l.at == s.at) {
            return;
        }
        let rate = |cur: Option<u64>, prev: Option<u64>| -> Option<f32> {
            let (p, l) = (self.last.as_ref()?, prev?);
            let dt = s.at?.checked_duration_since(p.at?)?.as_secs_f32();
            let c = cur?;
            (dt > 0.05).then(|| c.saturating_sub(l) as f32 / dt)
        };
        let ram = if s.mem_total_kb > 0 { 100.0 * s.mem_total_kb.saturating_sub(s.mem_avail_kb) as f32 / s.mem_total_kb as f32 } else { 0.0 };
        let sample = Sample {
            cpu: s.cpu_pct,
            ram,
            cpu_t: s.cpu_temp,
            nvme_t: s.nvme_temp,
            rx: rate(s.net_rx, self.last.as_ref().and_then(|l| l.net_rx)),
            tx: rate(s.net_tx, self.last.as_ref().and_then(|l| l.net_tx)),
            rd: rate(s.disk_rd, self.last.as_ref().and_then(|l| l.disk_rd)),
            wr: rate(s.disk_wr, self.last.as_ref().and_then(|l| l.disk_wr)),
        };
        self.hist.push_back(sample);
        while self.hist.len() > HIST {
            self.hist.pop_front();
        }
        self.last = Some(s.clone());
    }
}

pub struct SvcState {
    preview: Option<String>,
    preview_err: Option<String>,
    bl_selected: Vec<bool>,
    bl_custom: String,
    bl_gravity: bool,
    adlists: Fetch<Vec<AdList>>,
}

impl Default for SvcState {
    fn default() -> Self {
        Self {
            preview: None,
            preview_err: None,
            bl_selected: blocklist::PROFILES.iter().enumerate().map(|(i, _)| i == 0 || i == 3).collect(),
            bl_custom: String::new(),
            bl_gravity: true,
            adlists: Fetch::default(),
        }
    }
}

pub struct BkState {
    status: Fetch<backup::Status>,
    disks: Fetch<Vec<Disk>>,
    disk_sel: Option<String>,
    snap_sel: Option<String>,
    scope: RestoreScope,
    restore_pass: String,
}

impl Default for BkState {
    fn default() -> Self {
        Self {
            status: Fetch::default(),
            disks: Fetch::default(),
            disk_sel: None,
            snap_sel: None,
            scope: RestoreScope::Services,
            restore_pass: String::new(),
        }
    }
}

#[derive(Default)]
pub struct ToolsState {
    containers: Fetch<Vec<Container>>,
    un: uninstall::Options,
    scan: Fetch<scanner::Status>,
    scan_delete_reports: bool,
}

#[derive(Default)]
pub struct Screens {
    pub img: ImgState,
    pub dash: DashState,
    pub svc: SvcState,
    pub bk: BkState,
    pub tools: ToolsState,
}

// ======================================================================= pola i flagi

pub fn field_label(f: Field) -> &'static str {
    use Field::*;
    match f {
        ConnHost => "Adres Raspberry Pi (IP lub nazwa)",
        ConnPort => "Port SSH",
        ConnUser => "Użytkownik",
        ConnIdentity => "Plik klucza (opcjonalnie)",
        ImgLocalPath => "Ścieżka obrazu (.img / .img.xz)",
        ImgHostname => "Nazwa hosta",
        ImgUser => "Użytkownik",
        ImgPassword => "Hasło",
        ImgPassword2 => "Powtórz hasło",
        ImgPubKey => "Klucz publiczny SSH (.pub)",
        ImgTz => "Strefa czasowa",
        ImgKeyboard => "Układ klawiatury",
        ImgIp => "Adres IP / maska",
        ImgGateway => "Brama",
        ImgDns => "Serwery DNS",
        HlNasDir => "Katalog plików NAS",
        HlDockerDir => "Katalog konfiguracji (puste = domyślny)",
        HlRpiIp => "IP Raspberry Pi (puste = wykryj)",
        HlTz => "Strefa czasowa",
        HlPiholePw => "Hasło panelu Pi-hole",
        HlDomains => "Lokalne domeny",
        HlPiholePort => "Port panelu WWW",
        HlSambaShare => "Nazwa udziału",
        HlSambaUser => "Login",
        HlSambaPw => "Hasło",
        HlTsKey => "Auth Key (tskey-auth-…)",
        HlTsRoutes => "Rozgłaszane podsieci (puste = LAN + Docker)",
        HlVwPort => "Port WWW",
        HlGiteaPort => "Port WWW",
        HlGiteaSsh => "Port SSH",
        HlGiteaUser => "Login administratora",
        HlGiteaEmail => "E-mail administratora",
        HlGiteaPw => "Hasło administratora",
        BlCustom => "Własne listy (URL-e oddzielone spacją)",
        BkLabel => "Etykieta dysku",
        BkMount => "Punkt montowania",
        BkRetention => "Retencja migawek (dni)",
        BkPw => "Hasło szyfrowania (min. 12 znaków)",
        BkPw2 => "Powtórz hasło",
        BkRestorePw => "Hasło szyfrowania",
        ScRef => "Wersja (commit lub gałąź)",
    }
}

pub fn field_secret(f: Field) -> bool {
    use Field::*;
    matches!(f, ImgPassword | ImgPassword2 | HlPiholePw | HlSambaPw | HlTsKey | HlGiteaPw | BkPw | BkPw2 | BkRestorePw)
}

fn str_mut(app: &mut App, f: Field) -> Option<&mut String> {
    use Field::*;
    let c = &mut app.cfg;
    let s = &mut app.scr;
    Some(match f {
        ConnHost => &mut c.conn.host,
        ConnUser => &mut c.conn.user,
        ConnIdentity => &mut c.conn.identity_file,
        ImgLocalPath => &mut s.img.local_path,
        ImgHostname => &mut c.imager.hostname,
        ImgUser => &mut c.imager.username,
        ImgPassword => &mut c.imager.password,
        ImgPassword2 => &mut c.imager.password2,
        ImgPubKey => &mut c.imager.ssh_pubkey_path,
        ImgTz => &mut c.imager.timezone,
        ImgKeyboard => &mut c.imager.keyboard,
        ImgIp => &mut c.imager.ip_cidr,
        ImgGateway => &mut c.imager.gateway,
        ImgDns => &mut c.imager.dns,
        HlNasDir => &mut c.homelab.nas_dir,
        HlDockerDir => &mut c.homelab.docker_dir,
        HlRpiIp => &mut c.homelab.rpi_ip,
        HlTz => &mut c.homelab.timezone,
        HlPiholePw => &mut c.homelab.pihole_password,
        HlDomains => &mut c.homelab.local_domains,
        HlSambaShare => &mut c.homelab.samba_share,
        HlSambaUser => &mut c.homelab.samba_user,
        HlSambaPw => &mut c.homelab.samba_password,
        HlTsKey => &mut c.homelab.ts_authkey,
        HlTsRoutes => &mut c.homelab.ts_routes,
        HlGiteaUser => &mut c.homelab.gitea_admin_user,
        HlGiteaEmail => &mut c.homelab.gitea_admin_email,
        HlGiteaPw => &mut c.homelab.gitea_admin_password,
        BlCustom => &mut s.svc.bl_custom,
        BkLabel => &mut c.backup.disk_label,
        BkMount => &mut c.backup.mount,
        BkPw => &mut c.backup.password,
        BkPw2 => &mut c.backup.password2,
        BkRestorePw => &mut s.bk.restore_pass,
        ScRef => &mut c.scanner.git_ref,
        ConnPort | HlPiholePort | HlVwPort | HlGiteaPort | HlGiteaSsh | BkRetention => return None,
    })
}

fn port_mut(app: &mut App, f: Field) -> Option<&mut u16> {
    let h = &mut app.cfg.homelab;
    Some(match f {
        Field::ConnPort => &mut app.cfg.conn.port,
        Field::HlPiholePort => &mut h.pihole_port,
        Field::HlVwPort => &mut h.vw_port,
        Field::HlGiteaPort => &mut h.gitea_port,
        Field::HlGiteaSsh => &mut h.gitea_ssh_port,
        _ => return None,
    })
}

pub fn field_get(app: &mut App, f: Field) -> String {
    if f == Field::BkRetention {
        return app.cfg.backup.retention_days.to_string();
    }
    if let Some(p) = port_mut(app, f) {
        return p.to_string();
    }
    str_mut(app, f).map(|s| s.clone()).unwrap_or_default()
}

/// Zapisuje wartość pola; błąd = komunikat dla użytkownika (wartość nie jest zmieniana).
pub fn field_set(app: &mut App, f: Field, v: String) -> Result<(), String> {
    if f == Field::BkRetention {
        let n: u32 = v.trim().parse().map_err(|_| "Podaj liczbę dni (1–365).".to_string())?;
        if !(1..=365).contains(&n) {
            return Err("Retencja musi mieścić się w zakresie 1–365 dni.".into());
        }
        app.cfg.backup.retention_days = n;
        return Ok(());
    }
    if let Some(p) = port_mut(app, f) {
        let n: u16 = v.trim().parse().map_err(|_| "Podaj numer portu (1–65535).".to_string())?;
        if n == 0 {
            return Err("Port 0 jest nieprawidłowy.".into());
        }
        *p = n;
        return Ok(());
    }
    if let Some(s) = str_mut(app, f) {
        // hasła zostawiamy dokładnie jak wpisane, resztę przycinamy
        *s = if field_secret(f) { v } else { v.trim().to_string() };
    }
    Ok(())
}

pub fn flag_mut(app: &mut App, fl: Flag) -> &mut bool {
    use Flag::*;
    let c = &mut app.cfg;
    let s = &mut app.scr;
    match fl {
        ImgUseLocal => &mut s.img.use_local,
        ImgShowAll => &mut s.img.show_all,
        ImgCustomize => &mut s.img.customize,
        ImgVerify => &mut s.img.verify,
        ImgSshPw => &mut c.imager.ssh_password_auth,
        ImgStaticIp => &mut c.imager.static_ip,
        ImgNvme => &mut c.imager.nvme_pcie,
        ImgGen3 => &mut c.imager.pcie_gen3,
        ImgCooler => &mut c.imager.cooler_curve,
        DashLive => &mut s.dash.live,
        DockerMaint => &mut c.docker.maintenance_cron,
        HlPihole => &mut c.homelab.pihole,
        HlSamba => &mut c.homelab.samba,
        HlTailscale => &mut c.homelab.tailscale,
        HlVw => &mut c.homelab.vaultwarden,
        HlGitea => &mut c.homelab.gitea,
        HlCaddy => &mut c.homelab.caddy,
        HlWatchtower => &mut c.homelab.watchtower,
        HlUserns => &mut c.homelab.userns_remap,
        HlVwSignups => &mut c.homelab.vw_signups,
        HlGiteaSignups => &mut c.homelab.gitea_signups,
        BlProfile(i) => &mut s.svc.bl_selected[i],
        BlGravity => &mut s.svc.bl_gravity,
        ScDelReports => &mut s.tools.scan_delete_reports,
        UnHomelab => &mut s.tools.un.homelab,
        UnBackup => &mut s.tools.un.backup,
        UnUserns => &mut s.tools.un.disable_userns,
        UnDeleteNas => &mut s.tools.un.delete_nas,
    }
}

// ======================================================================= odświeżanie w tle

/// Wywoływane w każdej pętli: uruchamia pobieranie danych dla bieżącej zakładki.
pub fn tick(app: &mut App) {
    let n = app.notify.clone();
    let busy = app.tasks.busy();
    match app.tab {
        Tab::Imager => {
            let st = &mut app.scr.img;
            if st.os_model != app.cfg.imager.device_model {
                st.os_model = app.cfg.imager.device_model.clone();
                st.os.reset();
                st.selected = None;
            }
            if st.os.is_idle() && !st.use_local {
                let model = app.cfg.imager.device_model.clone();
                st.os.start(&n, move || oslist::fetch(&model));
            }
            if !st.disks_loaded {
                st.refresh_disks();
            }
        }
        Tab::Dashboard => {
            let ssh = app.ssh().ok();
            let d = &mut app.scr.dash;
            let due = d.last_poll.is_none_or(|t| t.elapsed() >= POLL);
            if d.live && due && !d.stats.is_loading()
                && let Some(ssh) = ssh
            {
                d.last_poll = Some(Instant::now());
                d.stats.start(&n, move || stats::fetch(&ssh));
            }
            let s = d.stats.with(|s| if let FetchState::Ready(s) = s { Some(s.clone()) } else { None });
            if let Some(s) = s {
                d.push(&s);
            }
        }
        Tab::Backup => {
            if app.scr.bk.status.is_idle() && !busy
                && let Ok(s) = app.ssh()
            {
                app.scr.bk.status.start(&n, move || backup::status(&s));
            }
        }
        Tab::Containers => {
            if app.scr.tools.containers.is_idle() && !busy
                && let Ok(s) = app.ssh()
            {
                app.scr.tools.containers.start(&n, move || containers::list(&s));
            }
        }
        Tab::Scanner => {
            if app.scr.tools.scan.is_idle() && !busy
                && let Ok(s) = app.ssh()
            {
                app.scr.tools.scan.start(&n, move || scanner::status(&s));
            }
        }
        _ => {}
    }
}

// ======================================================================= budowanie zakładek

pub fn items(app: &App, width: usize) -> Vec<Item> {
    match app.tab {
        Tab::Imager => imager(app),
        Tab::Connection => connection(app),
        Tab::Dashboard => dashboard(app, width),
        Tab::Docker => docker(app),
        Tab::Homelab => homelab_items(app),
        Tab::Pihole => pihole(app),
        Tab::Backup => backup_items(app),
        Tab::Cooler => cooler_items(app),
        Tab::Containers => containers_items(app),
        Tab::Scanner => scanner_items(app),
        Tab::Uninstall => uninstall_items(app),
    }
}

fn spinner() -> &'static str {
    const F: [&str; 4] = ["|", "/", "-", "\\"];
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    F[(ms / 150 % 4) as usize]
}

fn loading(what: &str) -> Item {
    f::styled(format!("{} {what}…", spinner()), CYAN)
}

/// Wiersz „Etykieta ···· wartość ▾” otwierający menu wyboru.
fn picker(label: &str, value: &str, act: Act) -> Item {
    let pad = 44usize.saturating_sub(label.chars().count() + 2);
    f::row(
        Line::from(vec![
            Span::raw(format!("{label} {} ", "·".repeat(pad))),
            Span::styled(format!("{value} ▾"), Style::default().fg(CYAN)),
        ]),
        act,
    )
}

fn no_conn(app: &App) -> Option<Item> {
    app.ssh().err().map(|e| f::error(format!("Brak połączenia: {e:#}")))
}

// ----------------------------------------------------------------------- nagrywanie

fn imager(app: &App) -> Vec<Item> {
    let st = &app.scr.img;
    let busy = app.tasks.busy();
    let mut v = vec![
        f::hint("Lista wersji pochodzi z oficjalnego repozytorium Raspberry Pi Imager."),
        f::section("1. System operacyjny"),
    ];
    let model = oslist::DEVICE_MODELS.iter().find(|m| m.0 == app.cfg.imager.device_model).map(|m| m.1).unwrap_or("?");
    v.push(picker("Model", model, Act::ImgModelMenu));
    v.push(f::toggle("Własny plik obrazu", st.use_local, Flag::ImgUseLocal));
    if st.use_local {
        v.push(f::field(field_label(Field::ImgLocalPath), &st.local_path, Field::ImgLocalPath));
        v.push(picker("Format personalizacji", st.local_format.label(), Act::ImgFmtMenu));
        v.push(f::hint("Raspberry Pi OS Trixie i nowsze: cloud-init (RPi). Bookworm/Legacy: systemd (legacy)."));
    } else {
        v.push(f::button("Odśwież listę", Act::ImgRefreshOs));
        st.os.with(|s| match s {
            FetchState::Idle | FetchState::Loading => v.push(loading("Pobieranie listy systemów")),
            FetchState::Failed(e) => v.push(f::error(format!("Nie udało się pobrać listy: {e}"))),
            FetchState::Ready(list) => {
                let mut last_cat = "";
                for (i, img) in list.iter().enumerate() {
                    if img.category != last_cat {
                        last_cat = &img.category;
                        v.push(f::styled(format!("  {}", img.category), MAGENTA));
                    }
                    let size = img.download_size.map(human_bytes).unwrap_or_default();
                    let sel = st.selected == Some(i);
                    v.push(f::radio(format!("{}   {} · {} · {}", img.name, img.release_date, size, img.init_format.label()), sel, Act::ImgOs(i)));
                    if sel && !img.description.is_empty() {
                        v.push(f::hint(format!("      {}", img.description)));
                    }
                }
            }
        });
    }

    v.push(f::section("2. Nośnik docelowy"));
    if app.wsl {
        v.push(f::warn("WSL: czytnik kart / adapter USB trzeba najpierw przekazać do Linuksa. W PowerShellu (jako administrator): winget install usbipd, potem usbipd list, usbipd bind --busid <ID> i usbipd attach --wsl --busid <ID>. Następnie wybierz Odśwież."));
    }
    v.push(f::button("Odśwież", Act::ImgRefreshDisks));
    v.push(f::toggle("Pokaż też dyski niewymienne", st.show_all, Flag::ImgShowAll));
    if let Some(e) = &st.disks_err {
        v.push(f::error(e.clone()));
    }
    let mut any = false;
    for d in &st.disks {
        if d.is_system || (!st.show_all && !d.looks_removable()) {
            continue;
        }
        any = true;
        let mut label = d.label();
        if !d.mountpoints.is_empty() {
            label.push_str(&format!("   (zamontowany: {})", d.mountpoints.join(", ")));
        }
        v.push(f::radio(label, st.disk.as_deref() == Some(d.path.as_str()), Act::ImgDisk(d.path.clone())));
    }
    if !any {
        v.push(f::hint("Nie wykryto nośnika – podłącz kartę SD lub adapter NVMe-USB i wybierz Odśwież."));
    }
    v.push(f::hint("Dyski z systemem tego komputera są ukryte i zablokowane do zapisu."));

    v.push(f::section("3. Personalizacja pierwszego uruchomienia"));
    v.push(f::toggle("Skonfiguruj system przed pierwszym startem (zalecane)", st.customize, Flag::ImgCustomize));
    if st.customize {
        let s = &app.cfg.imager;
        use Field::*;
        for (fl, val) in [(ImgHostname, &s.hostname), (ImgUser, &s.username), (ImgPassword, &s.password), (ImgPassword2, &s.password2), (ImgPubKey, &s.ssh_pubkey_path)] {
            v.push(field_item(fl, val));
        }
        v.push(f::toggle("Zezwalaj też na logowanie hasłem przez SSH", s.ssh_password_auth, Flag::ImgSshPw));
        v.push(field_item(ImgTz, &s.timezone));
        v.push(field_item(ImgKeyboard, &s.keyboard));
        v.push(f::toggle("Statyczny adres IP na kablu LAN (eth0)", s.static_ip, Flag::ImgStaticIp));
        if s.static_ip {
            v.push(field_item(ImgIp, &s.ip_cidr));
            v.push(field_item(ImgGateway, &s.gateway));
            v.push(field_item(ImgDns, &s.dns));
        }
        v.push(f::toggle("Obsługa NVMe HAT+ (PCIe)", s.nvme_pcie, Flag::ImgNvme));
        if s.nvme_pcie {
            v.push(f::toggle("Wymuś PCIe Gen 3 (~800 MB/s zamiast ~450 MB/s)", s.pcie_gen3, Flag::ImgGen3));
        }
        v.push(f::toggle("Krzywa Active Cooler pod radiator NVMe (start od 38°C)", s.cooler_curve, Flag::ImgCooler));
        if s.ssh_pubkey_path.trim().is_empty() {
            v.push(f::warn("Bez klucza SSH zarządzanie z tej aplikacji nie zadziała (wymaga logowania kluczem). Wygeneruj klucz: ssh-keygen -t ed25519"));
        }
    }

    v.push(f::section("Zapis"));
    v.push(f::toggle("Weryfikuj zapis (odczyt kontrolny)", st.verify, Flag::ImgVerify));
    v.push(f::hint("Zapis wymaga uprawnień administratora – program zapyta o hasło sudo w terminalu."));
    v.push(f::primary("Nagraj obraz", Act::ImgWrite, !busy));
    v
}

fn field_item(fl: Field, val: &str) -> Item {
    if field_secret(fl) { f::secret(field_label(fl), val, fl) } else { f::field(field_label(fl), val, fl) }
}

/// Wszystko, czego potrzebuje zadanie nagrywania (zbierane przed pytaniem o sudo).
pub struct WritePlan {
    image: Option<OsImage>,
    local: Option<String>,
    fmt: InitFormat,
    customize: bool,
    settings: ImagerSettings,
    verify: bool,
    disk: String,
}

fn start_write(app: &mut App) {
    let st = &app.scr.img;
    let Some(disk) = st.disk.clone() else {
        app.info("Brak nośnika", "Wybierz nośnik docelowy.");
        return;
    };
    let (image, local, fmt) = if st.use_local {
        let p = st.local_path.trim().to_string();
        if !std::path::Path::new(&p).is_file() {
            app.info("Brak pliku", "Wskazany plik obrazu nie istnieje.");
            return;
        }
        (None, Some(p), st.local_format)
    } else {
        let img = st.os.with(|s| match (s, st.selected) {
            (FetchState::Ready(l), Some(i)) => l.get(i).cloned(),
            _ => None,
        });
        let Some(img) = img else {
            app.info("Brak systemu", "Wybierz system z listy.");
            return;
        };
        let f = img.init_format;
        (Some(img), None, f)
    };
    let customize = st.customize;
    let verify = st.verify;
    if customize {
        if fmt == InitFormat::None {
            app.info("Brak personalizacji", "Ten obraz nie obsługuje personalizacji. Wyłącz ją albo wybierz Raspberry Pi OS.");
            return;
        }
        if let Err(e) = crate::imager::firstboot::validate(&app.cfg.imager) {
            app.info("Popraw ustawienia", &format!("{e:#}"));
            return;
        }
    }
    if !crate::imager::is_root() && !crate::imager::has_command("sudo") {
        app.info("Brak sudo", "Do zapisu na nośnik potrzebne jest sudo albo uruchomienie programu jako root.");
        return;
    }
    let dev_name = disk.trim_start_matches("/dev/").to_string();
    let what = image.as_ref().map(|i| i.name.clone()).or(local.clone()).unwrap_or_default();
    let text = format!("Wszystkie dane na {disk} zostaną BEZPOWROTNIE usunięte.\n\nSystem: {what}");
    app.ask("Nagrać obraz?", &text, Some(&dev_name), move |app| {
        let settings = app.cfg.imager.clone();
        app.cfg.imager.password.clear();
        app.cfg.imager.password2.clear();
        app.external = Some(External::Write(Box::new(WritePlan { image, local, fmt, customize, settings, verify, disk })));
    });
}

/// Start zadania nagrywania – wywoływane po udanym `sudo -v`.
pub fn spawn_write(app: &mut App, plan: WritePlan) {
    let WritePlan { image, local, fmt, customize, settings, verify, disk } = plan;
    if customize {
        app.cfg.conn.user = settings.username.clone();
        app.cfg.conn.host = if settings.static_ip {
            settings.ip_cidr.split('/').next().unwrap_or_default().to_string()
        } else {
            format!("{}.local", settings.hostname)
        };
    }
    let host = app.cfg.conn.host.clone();
    app.spawn("Nagrywanie systemu", move |t| {
        // sudo pamięta hasło ok. 15 minut – pobieranie obrazu może trwać dłużej
        let keep = SudoKeepAlive::start();
        let (path, sha, size) = match (&image, &local) {
            (Some(img), _) => {
                let p = crate::imager::download::ensure_downloaded(img, t)?;
                (p.display().to_string(), img.extract_sha256.clone(), img.extract_size)
            }
            (None, Some(p)) => (p.clone(), None, None),
            _ => anyhow::bail!("brak obrazu"),
        };
        let plan = if customize { Some(crate::imager::firstboot::build(&settings, fmt)?) } else { None };
        let job = crate::imager::helper::WriteJob { image_path: path, device: disk.clone(), expected_sha256: sha, expected_size: size, verify, plan };
        crate::imager::run_write_job_as(&job, t, crate::imager::Elevation::SudoCached)?;
        drop(keep);
        t.log("────────────────────────────────────────");
        t.log("Gotowe! Możesz wyjąć nośnik i włożyć go do Raspberry Pi 5.");
        if customize {
            t.log("Pierwsze uruchomienie trwa 1–3 minuty (system sam się skonfiguruje i może się zrestartować).");
            t.log(format!("Następnie przejdź do zakładki Połączenie – adres ustawiono na {host}."));
        }
        Ok(())
    });
}

/// Co minutę odświeża zapamiętane hasło sudo, dopóki trwa zadanie.
struct SudoKeepAlive(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl SudoKeepAlive {
    fn start() -> Self {
        use std::sync::atomic::Ordering;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        if !crate::imager::is_root() {
            let s = stop.clone();
            std::thread::spawn(move || {
                while !s.load(Ordering::Relaxed) {
                    let _ = std::process::Command::new("sudo")
                        .args(["-n", "-v"])
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                    for _ in 0..60 {
                        if s.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            });
        }
        Self(stop)
    }
}

impl Drop for SudoKeepAlive {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

// ----------------------------------------------------------------------- połączenie

fn connection(app: &App) -> Vec<Item> {
    let c = &app.cfg.conn;
    vec![
        f::hint("Zarządzanie odbywa się przez SSH z użyciem Twojego klucza (ssh-agent / ~/.ssh)."),
        f::section("Dane połączenia"),
        field_item(Field::ConnHost, &c.host),
        field_item(Field::ConnPort, &c.port.to_string()),
        field_item(Field::ConnUser, &c.user),
        field_item(Field::ConnIdentity, &c.identity_file),
        f::hint("Użytkownik musi mieć sudo bez hasła – tak jest domyślnie w Raspberry Pi OS i po personalizacji z tej aplikacji."),
        f::section("Akcje"),
        f::primary("Testuj połączenie", Act::ConnTest, true),
        f::button("Zapomnij klucz hosta", Act::ConnForget),
        f::hint("Po ponownym nagraniu systemu Pi ma nowy klucz SSH – usuń stary z ~/.ssh/known_hosts."),
    ]
}

// ----------------------------------------------------------------------- pulpit

fn temp_color(t: f32) -> ratatui::style::Color {
    if t >= 75.0 {
        RED
    } else if t >= 60.0 {
        YELLOW
    } else {
        GREEN
    }
}

fn bar(frac: f32, width: usize) -> String {
    let frac = frac.clamp(0.0, 1.0);
    let full = (frac * width as f32).round() as usize;
    format!("{}{}", "█".repeat(full), "░".repeat(width - full))
}

fn meter(label: &str, frac: f32, text: String, width: usize) -> Item {
    let bw = width.saturating_sub(18 + 26).clamp(10, 50);
    let color = if frac >= 0.9 { RED } else if frac >= 0.75 { YELLOW } else { CYAN };
    Item::Text(Line::from(vec![
        Span::raw(format!("{label:<16}")),
        Span::styled(bar(frac, bw), Style::default().fg(color)),
        Span::raw(format!("  {text}")),
    ]))
}

/// Wykres z bloczków ▁▂▃▄▅▆▇█ dla ostatnich `width` wartości.
fn spark(vals: &[Option<f32>], width: usize, lo: f32, hi: f32) -> String {
    const B: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let start = vals.len().saturating_sub(width);
    let mut s: String = " ".repeat(width.saturating_sub(vals.len() - start));
    for v in &vals[start..] {
        s.push(match v {
            Some(x) => {
                let fr = ((x - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
                B[((fr * 7.0).round() as usize).min(7)]
            }
            None => ' ',
        });
    }
    s
}

fn spark_row(label: &str, vals: Vec<Option<f32>>, lo: f32, hi: f32, color: ratatui::style::Color, fmt: &dyn Fn(f32) -> String, width: usize) -> Item {
    let w = width.saturating_sub(16 + 14).clamp(10, HIST);
    let last = vals.iter().rev().find_map(|v| *v).map(fmt).unwrap_or_else(|| "—".into());
    Item::Text(Line::from(vec![
        Span::raw(format!("{label:<16}")),
        Span::styled(spark(&vals, w, lo, hi), Style::default().fg(color)),
        Span::styled(format!("  {last}"), Style::default().add_modifier(Modifier::BOLD)),
    ]))
}

fn dashboard(app: &App, width: usize) -> Vec<Item> {
    let d = &app.scr.dash;
    let mut v = vec![f::hint(format!("Stan Raspberry Pi odświeżany co {} s.", POLL.as_secs_f32()))];
    v.push(f::toggle("Odświeżaj na żywo", d.live, Flag::DashLive));
    if let Some(e) = no_conn(app) {
        v.push(e);
    }
    d.stats.with(|s| match s {
        FetchState::Idle => v.push(f::hint("Brak danych.")),
        FetchState::Loading => v.push(loading("Łączenie z Pi")),
        FetchState::Failed(e) => v.push(f::error(format!("Brak połączenia: {e}"))),
        FetchState::Ready(s) => {
            v.push(f::section(format!("{}  ·  {}", s.hostname, s.os)));
            let up = s.uptime_s;
            v.push(f::hint(format!("Jądro {}  ·  działa {}d {}h {}m", s.kernel, up / 86400, (up % 86400) / 3600, (up % 3600) / 60)));
            let temp = |l: &str, t: Option<f32>| -> Vec<Span<'static>> {
                match t {
                    Some(x) => vec![Span::raw(format!("{l} ")), Span::styled(format!("{x:.1}°C"), Style::default().fg(temp_color(x)).add_modifier(Modifier::BOLD))],
                    None => vec![Span::raw(format!("{l} —"))],
                }
            };
            let sep = || Span::styled("  │  ", Style::default().fg(DIM));
            let fan = match (s.fan_rpm, s.fan_pwm) {
                (Some(r), Some(p)) => format!("{r} RPM · {}%", p * 100 / 255),
                (Some(r), None) => format!("{r} RPM"),
                _ => "—".into(),
            };
            let thr = stats::throttled_text(&s.throttled);
            let thr_c = if thr == "OK" { GREEN } else { YELLOW };
            let mut spans = temp("CPU", s.cpu_temp);
            spans.push(sep());
            spans.extend(temp("NVMe", s.nvme_temp));
            spans.extend([sep(), Span::raw(format!("Wentylator {fan}")), sep(), Span::raw(format!("Load {:.2}", s.load1)), sep(), Span::raw("Zasilanie "), Span::styled(thr, Style::default().fg(thr_c))]);
            v.push(Item::Text(Line::from(spans)));
            v.push(f::blank());
            v.push(meter("CPU", s.cpu_pct / 100.0, format!("{:.0}%", s.cpu_pct), width));
            let used = s.mem_total_kb.saturating_sub(s.mem_avail_kb);
            let frac = if s.mem_total_kb > 0 { used as f32 / s.mem_total_kb as f32 } else { 0.0 };
            v.push(meter("RAM", frac, format!("{} / {}", human_bytes(used * 1024), human_bytes(s.mem_total_kb * 1024)), width));
            if s.root_total > 0 {
                v.push(meter("Dysk systemowy", s.root_used as f32 / s.root_total as f32, format!("{} / {}", human_bytes(s.root_used), human_bytes(s.root_total)), width));
            }
            if s.nas_total > 0 && s.nas_total != s.root_total {
                v.push(meter("NAS", s.nas_used as f32 / s.nas_total as f32, format!("{} / {}", human_bytes(s.nas_used), human_bytes(s.nas_total)), width));
            }
            v.push(f::blank());
            match &s.docker {
                Some(ver) => v.push(f::text(format!("Docker {ver}  ·  kontenery: {} działa / {} łącznie", s.containers_running, s.containers_total))),
                None => v.push(f::hint("Docker nie jest zainstalowany")),
            }
            if !s.backup_last.is_empty() {
                v.push(f::text(format!("Ostatni backup: {}", s.backup_last)));
            }
        }
    });
    if !d.hist.is_empty() {
        let mins = (d.hist.len() as f32 * POLL.as_secs_f32() / 60.0).ceil();
        v.push(f::section(format!("Telemetria (ostatnie ~{mins:.0} min)")));
        let pct = |x: f32| format!("{x:.0}%");
        let deg = |x: f32| format!("{x:.0}°C");
        let bps = |x: f32| format!("{}/s", human_bytes(x.max(0.0) as u64));
        let h: Vec<Sample> = d.hist.iter().copied().collect();
        v.push(spark_row("CPU", h.iter().map(|s| Some(s.cpu)).collect(), 0.0, 100.0, CYAN, &pct, width));
        v.push(spark_row("RAM", h.iter().map(|s| Some(s.ram)).collect(), 0.0, 100.0, MAGENTA, &pct, width));
        v.push(spark_row("Temp. CPU", h.iter().map(|s| s.cpu_t).collect(), 20.0, 90.0, YELLOW, &deg, width));
        if h.iter().any(|s| s.nvme_t.is_some()) {
            v.push(spark_row("Temp. NVMe", h.iter().map(|s| s.nvme_t).collect(), 20.0, 90.0, MAGENTA, &deg, width));
        }
        let net_max = h.iter().flat_map(|s| [s.rx, s.tx]).flatten().fold(10.0 * 1024.0, f32::max);
        let nif = d.last.as_ref().map(|s| s.net_if.as_str()).filter(|s| !s.is_empty()).unwrap_or("sieć");
        v.push(spark_row(&format!("{nif} ↓"), h.iter().map(|s| s.rx).collect(), 0.0, net_max, GREEN, &bps, width));
        v.push(spark_row(&format!("{nif} ↑"), h.iter().map(|s| s.tx).collect(), 0.0, net_max, MAGENTA, &bps, width));
        let io_max = h.iter().flat_map(|s| [s.rd, s.wr]).flatten().fold(64.0 * 1024.0, f32::max);
        v.push(spark_row("Dysk odczyt", h.iter().map(|s| s.rd).collect(), 0.0, io_max, CYAN, &bps, width));
        v.push(spark_row("Dysk zapis", h.iter().map(|s| s.wr).collect(), 0.0, io_max, YELLOW, &bps, width));
    }
    v.push(f::section("Akcje systemowe"));
    v.push(f::button("Aktualizuj system", Act::SysUpdate));
    v.push(f::button("Restart", Act::SysReboot));
    v.push(f::danger("Wyłącz", Act::SysPoweroff, true));
    v
}

// ----------------------------------------------------------------------- docker

fn docker(app: &App) -> Vec<Item> {
    vec![
        f::hint("Instaluje Docker Engine + Compose v2 z oficjalnego repozytorium oraz narzędzia potrzebne do backupu."),
        f::section("Instalacja"),
        f::toggle("Codzienne automatyczne aktualizacje systemu o 05:00", app.cfg.docker.maintenance_cron, Flag::DockerMaint),
        f::hint("Harmonogram nocny: 03:00 backup → 03:30 listy Pi-hole → 04:00 Watchtower → 05:00 aktualizacja systemu."),
        f::hint("Konfiguracja /etc/docker/daemon.json jest scalana, a nie nadpisywana (userns-remap zostaje zachowany)."),
        f::primary("Zainstaluj Dockera", Act::DockerInstall, !app.tasks.busy()),
    ]
}

// ----------------------------------------------------------------------- homelab

fn homelab_items(app: &App) -> Vec<Item> {
    let c = &app.cfg.homelab;
    use Field::*;
    let mut v = vec![
        f::hint("Generuje docker-compose.yml i konfigurację hosta na Pi, a następnie uruchamia usługi."),
        f::section("Usługi"),
        f::toggle("Pi-hole – blokada reklam + lokalny DNS", c.pihole, Flag::HlPihole),
        f::toggle("Samba – udział sieciowy SMB", c.samba, Flag::HlSamba),
        f::toggle("Tailscale – VPN (subnet router, DNS przez Pi-hole)", c.tailscale, Flag::HlTailscale),
        f::toggle("Vaultwarden – menedżer haseł", c.vaultwarden, Flag::HlVw),
        f::toggle("Gitea + PostgreSQL – serwer Git", c.gitea, Flag::HlGitea),
        f::toggle("Caddy – HTTPS dla *.home, zamknięte porty WWW", c.caddy, Flag::HlCaddy),
        f::toggle("Watchtower – aktualizacje kontenerów o 04:00", c.watchtower, Flag::HlWatchtower),
        f::toggle("Docker userns-remap – izolacja UID/GID", c.userns_remap, Flag::HlUserns),
        f::section("Ścieżki i sieć"),
        field_item(HlNasDir, &c.nas_dir),
        field_item(HlDockerDir, &c.docker_dir),
        field_item(HlRpiIp, &c.rpi_ip),
        field_item(HlTz, &c.timezone),
    ];
    if c.pihole {
        v.push(f::section("Pi-hole"));
        v.push(field_item(HlPiholePw, &c.pihole_password));
        v.push(field_item(HlDomains, &c.local_domains));
        if c.caddy {
            v.push(f::hint("Panel: https://pihole.home/admin (port LAN zamknięty)."));
        } else {
            v.push(field_item(HlPiholePort, &c.pihole_port.to_string()));
        }
    }
    if c.samba {
        v.push(f::section("Samba"));
        v.push(field_item(HlSambaShare, &c.samba_share));
        v.push(field_item(HlSambaUser, &c.samba_user));
        v.push(field_item(HlSambaPw, &c.samba_password));
    }
    if c.tailscale {
        v.push(f::section("Tailscale"));
        v.push(field_item(HlTsKey, &c.ts_authkey));
        v.push(field_item(HlTsRoutes, &c.ts_routes));
        v.push(f::hint("Klucz wygenerujesz na https://login.tailscale.com/admin/settings/keys"));
        v.push(f::hint(format!("Po wdrożeniu: zatwierdź trasy, wyłącz Key Expiry i ustaw DNS → {} + Override DNS servers.", homelab::PIHOLE_IP)));
    }
    if c.vaultwarden {
        v.push(f::section("Vaultwarden"));
        v.push(f::toggle("Zezwalaj na rejestrację nowych kont", c.vw_signups, Flag::HlVwSignups));
        if c.vw_signups {
            v.push(f::warn("Po założeniu własnego konta wyłącz rejestrację i wdróż ponownie."));
        }
        if !c.caddy {
            v.push(field_item(HlVwPort, &c.vw_port.to_string()));
            v.push(f::warn("Bez HTTPS (Caddy) przeglądarki nie pozwolą na pełne korzystanie z sejfu."));
        }
    }
    if c.gitea {
        v.push(f::section("Gitea"));
        if !c.caddy {
            v.push(field_item(HlGiteaPort, &c.gitea_port.to_string()));
        }
        v.push(field_item(HlGiteaSsh, &c.gitea_ssh_port.to_string()));
        v.push(field_item(HlGiteaUser, &c.gitea_admin_user));
        v.push(field_item(HlGiteaEmail, &c.gitea_admin_email));
        v.push(field_item(HlGiteaPw, &c.gitea_admin_password));
        v.push(f::toggle("Zezwalaj na rejestrację nowych kont", c.gitea_signups, Flag::HlGiteaSignups));
        v.push(f::hint("Hasło administratora: wymagane przy pierwszym wdrożeniu; wpisane później zmienia hasło. Nie jest zapisywane."));
        v.push(f::hint("Hasło bazy PostgreSQL i klucz SECRET_KEY są generowane automatycznie i przechowywane na Pi."));
    }
    v.push(f::section("Wdrożenie"));
    v.push(f::primary("Wdróż na Pi", Act::HlDeploy, !app.tasks.busy()));
    if app.scr.svc.preview.is_some() {
        v.push(f::button("Ukryj podgląd docker-compose.yml", Act::HlHidePreview));
    } else {
        v.push(f::button("Podgląd docker-compose.yml", Act::HlPreview));
    }
    if c.caddy {
        v.push(f::button("Pobierz certyfikat CA", Act::HlFetchCa));
        v.push(f::hint("Zapisuje ~/homelab-root-ca.crt – zainstaluj go na telefonie/laptopie (instrukcja w README)."));
    }
    if let Some(e) = &app.scr.svc.preview_err {
        v.push(f::error(e.clone()));
    }
    if let Some(y) = &app.scr.svc.preview {
        v.push(f::section("docker-compose.yml"));
        for l in y.lines() {
            v.push(f::styled(l.to_string(), CYAN));
        }
    }
    v
}

// ----------------------------------------------------------------------- pi-hole

fn pihole(app: &App) -> Vec<Item> {
    let st = &app.scr.svc;
    let busy = app.tasks.busy();
    let mut v = vec![
        f::hint("Dodaje listy do gravity.db w kontenerze pihole (przed zmianą tworzona jest kopia bazy)."),
        f::section("Zestawy list"),
    ];
    for (i, p) in blocklist::PROFILES.iter().enumerate() {
        v.push(f::toggle(p.name, st.bl_selected[i], Flag::BlProfile(i)));
        v.push(f::hint(format!("      {}", p.description)));
    }
    v.push(field_item(Field::BlCustom, &st.bl_custom));
    v.push(f::toggle("Od razu zaktualizuj gravity (pihole -g)", st.bl_gravity, Flag::BlGravity));
    v.push(f::section("Akcje"));
    v.push(f::primary("Dodaj wybrane listy", Act::BlAdd, !busy));
    v.push(f::button("Pokaż aktualne listy", Act::BlShow));
    v.push(f::button("Aktualizuj gravity", Act::BlGravity));
    st.adlists.with(|s| match s {
        FetchState::Idle => {}
        FetchState::Loading => v.push(loading("Pobieranie list")),
        FetchState::Failed(e) => v.push(f::error(e.clone())),
        FetchState::Ready(lists) => {
            v.push(f::section(format!("Listy w Pi-hole ({}) – Enter włącza/wyłącza", lists.len())));
            if lists.is_empty() {
                v.push(f::hint("Brak list."));
            }
            for l in lists {
                let (mark, c) = if l.enabled { ("[x] ", GREEN) } else { ("[ ] ", DIM) };
                let mut spans = vec![Span::styled(mark, Style::default().fg(c)), Span::raw(l.address.clone())];
                if !l.comment.is_empty() {
                    spans.push(Span::styled(format!("  {}", l.comment), Style::default().fg(DIM)));
                }
                v.push(f::row(Line::from(spans), Act::BlToggle(l.id, !l.enabled)));
            }
        }
    });
    v
}

// ----------------------------------------------------------------------- backup

fn backup_items(app: &App) -> Vec<Item> {
    let st = &app.scr.bk;
    let busy = app.tasks.busy();
    let mut v = vec![
        f::hint("Co noc o 03:00: lustro plików NAS (z historią usuniętych plików) oraz zaszyfrowane AES-256 migawki baz usług."),
        f::section("Stan"),
    ];
    if let Some(e) = no_conn(app) {
        v.push(e);
    }
    let mut snaps: Vec<String> = Vec::new();
    st.status.with(|s| match s {
        FetchState::Idle => {}
        FetchState::Loading => v.push(loading("Sprawdzanie")),
        FetchState::Failed(e) => v.push(f::error(e.clone())),
        FetchState::Ready(b) => {
            snaps = b.snapshots.clone();
            if !b.configured {
                v.push(f::text("Backup nie jest jeszcze skonfigurowany."));
                return;
            }
            if b.mounted {
                v.push(f::ok(format!("Dysk {} zamontowany · zajętość {}", b.mount, b.disk_usage)));
            } else {
                v.push(f::error(format!("Dysk {} NIE jest zamontowany – backup jest pomijany!", b.mount)));
            }
            v.push(f::text(format!("Migawek: {}", b.snapshots.len())));
            for l in b.log_tail.lines() {
                v.push(f::hint(l.to_string()));
            }
        }
    });
    v.push(f::button("Odśwież", Act::BkRefresh));

    v.push(f::section("Przygotowanie dysku USB (ext4 + wpis w /etc/fstab)"));
    v.push(f::button("Wyszukaj dyski na Pi", Act::BkFindDisks));
    st.disks.with(|s| match s {
        FetchState::Idle => {}
        FetchState::Loading => v.push(loading("Wyszukiwanie")),
        FetchState::Failed(e) => v.push(f::error(e.clone())),
        FetchState::Ready(disks) => {
            let mut any = false;
            for d in disks.iter().filter(|d| !d.is_system) {
                any = true;
                v.push(f::radio(d.label(), st.disk_sel.as_deref() == Some(d.name.as_str()), Act::BkDisk(d.name.clone())));
            }
            if !any {
                v.push(f::hint("Nie znaleziono dysków poza systemowym – podłącz dysk USB."));
            }
        }
    });
    v.push(field_item(Field::BkLabel, &app.cfg.backup.disk_label));
    v.push(field_item(Field::BkMount, &app.cfg.backup.mount));
    v.push(f::danger("Sformatuj wybrany dysk", Act::BkFormat, st.disk_sel.is_some() && !busy));

    v.push(f::section("Harmonogram i szyfrowanie"));
    v.push(field_item(Field::BkRetention, &app.cfg.backup.retention_days.to_string()));
    v.push(field_item(Field::BkPw, &app.cfg.backup.password));
    v.push(field_item(Field::BkPw2, &app.cfg.backup.password2));
    v.push(f::hint(format!("Kopiowane katalogi: NAS {} oraz konfiguracja HomeLab (ustawienia z zakładki HomeLab).", app.cfg.homelab.nas_dir)));
    v.push(f::hint("Uwaga: to kopia na dysku obok serwera. Dla pełnej reguły 3-2-1 trzymaj dodatkowo kopię poza domem."));
    v.push(f::primary("Zapisz konfigurację", Act::BkSave, !busy));
    v.push(f::button("Uruchom backup teraz", Act::BkRunNow));

    v.push(f::section("Przywracanie"));
    if snaps.is_empty() {
        v.push(f::hint("Brak migawek do przywrócenia."));
        return v;
    }
    v.push(picker("Migawka", st.snap_sel.as_deref().unwrap_or("wybierz…"), Act::BkSnapMenu));
    v.push(picker("Zakres", st.scope.label(), Act::BkScopeMenu));
    if st.scope != RestoreScope::NasOnly {
        v.push(field_item(Field::BkRestorePw, &st.restore_pass));
    }
    v.push(f::danger("Przywróć", Act::BkRestore, st.snap_sel.is_some() && !busy));
    v
}

// ----------------------------------------------------------------------- chłodzenie

fn cooler_items(app: &App) -> Vec<Item> {
    let m = app.cfg.cooler.mode;
    let busy = app.tasks.busy();
    vec![
        f::hint("Krzywa wentylatora w config.txt i opcjonalny strażnik temperatury dysku NVMe."),
        f::section("Tryb"),
        f::radio("Krzywa NVMe + strażnik temperatury NVMe (zalecane z HAT+ i radiatorem)", m == CoolerMode::CurveAndGuard, Act::CoolMode(CoolerMode::CurveAndGuard)),
        f::radio("Tylko krzywa w config.txt (bez usługi w tle)", m == CoolerMode::CurveOnly, Act::CoolMode(CoolerMode::CurveOnly)),
        f::radio("Domyślne sterowanie Raspberry Pi", m == CoolerMode::Default, Act::CoolMode(CoolerMode::Default)),
        f::hint("Strażnik podbija obroty, gdy dysk NVMe jest gorący przy chłodnym CPU (np. przy dużych zapisach przez Sambę)."),
        f::section("Akcje"),
        f::primary("Zastosuj", Act::CoolApply, !busy),
        f::button("Diagnostyka wentylatora", Act::CoolDiag),
    ]
}

// ----------------------------------------------------------------------- kontenery

fn containers_items(app: &App) -> Vec<Item> {
    let mut v = vec![f::hint("Wszystkie kontenery Dockera na Raspberry Pi. Enter na kontenerze: start / stop / restart / logi."), f::button("Odśwież", Act::CtRefresh)];
    if let Some(e) = no_conn(app) {
        v.push(e);
    }
    app.scr.tools.containers.with(|s| match s {
        FetchState::Idle => {}
        FetchState::Loading => v.push(loading("Pobieranie listy")),
        FetchState::Failed(e) => v.push(f::error(e.clone())),
        FetchState::Ready(list) => {
            v.push(f::section(format!("Kontenery ({})", list.len())));
            if list.is_empty() {
                v.push(f::hint("Brak kontenerów."));
            }
            let nw = list.iter().map(|c| c.name.chars().count()).max().unwrap_or(10).min(28);
            for c in list {
                let running = c.state == "running";
                let col = if running { GREEN } else { YELLOW };
                let mut spans = vec![
                    Span::styled(format!("{:<nw$}  ", f::ellipsize(&c.name, nw)), Style::default().add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{:<24}  ", f::ellipsize(&c.status, 24)), Style::default().fg(col)),
                    Span::styled(f::ellipsize(&c.image, 40), Style::default().fg(DIM)),
                ];
                if !c.ports.is_empty() {
                    spans.push(Span::styled(format!("  {}", f::ellipsize(&c.ports, 50)), Style::default().fg(CYAN)));
                }
                v.push(f::row(Line::from(spans), Act::CtMenu(c.name.clone(), running)));
            }
        }
    });
    v
}

// ----------------------------------------------------------------------- skaner

fn scanner_items(app: &App) -> Vec<Item> {
    let busy = app.tasks.busy();
    let mut v = vec![
        f::hint("Asynchroniczny skaner LAN (TUI) działający na Raspberry Pi – urządzenia, porty, producenci, ostrzeżenia."),
        f::hint(format!("Kod źródłowy: {} (MIT)", scanner::REPO_WEB)),
        f::warn("Skanuj wyłącznie sieci, które są Twoje lub na których masz zgodę właściciela."),
        f::section("Stan na Pi"),
    ];
    if let Some(e) = no_conn(app) {
        v.push(e);
    }
    let mut installed = false;
    app.scr.tools.scan.with(|s| match s {
        FetchState::Idle => {}
        FetchState::Loading => v.push(loading("Sprawdzanie")),
        FetchState::Failed(e) => v.push(f::error(format!("Brak połączenia: {e}"))),
        FetchState::Ready(s) => {
            installed = s.installed;
            if s.installed {
                v.push(f::ok("zainstalowany"));
            } else {
                v.push(f::styled("niezainstalowany", YELLOW));
            }
            let short = if s.commit.len() > 12 { &s.commit[..12] } else { s.commit.as_str() };
            v.push(f::text(format!("Wersja: {}", if short.is_empty() { "—" } else { short })));
            v.push(f::text(format!("Rust na Pi: {}", if s.rustc.is_empty() { "—" } else { &s.rustc })));
            v.push(f::text(format!("Raporty: {}", s.reports)));
        }
    });
    v.push(f::button("Odśwież", Act::ScRefresh));

    v.push(f::section("Uruchomienie"));
    v.push(f::primary("Otwórz skaner (w tym terminalu)", Act::ScOpen, installed));
    v.push(f::hint("Skaner przejmie terminal przez ssh -t; po wyjściu (klawisz q) wrócisz tutaj."));
    if !installed {
        v.push(f::hint("Najpierw zainstaluj skaner na Pi (sekcja poniżej)."));
    }

    v.push(f::section("Instalacja / aktualizacja"));
    v.push(field_item(Field::ScRef, &app.cfg.scanner.git_ref));
    v.push(f::button("Przypięta wersja", Act::ScPinned));
    v.push(f::button("Najnowsza (main)", Act::ScMain));
    v.push(f::hint("Kompilacja ze źródeł na Pi (Rust instalowany przez rustup dla Twojego użytkownika). Pierwsza instalacja trwa zwykle 5–15 minut."));
    if app.cfg.scanner.git_ref.trim() != scanner::PINNED {
        v.push(f::warn("To nie jest przypięty commit – zostanie pobrany i skompilowany bieżący kod z repozytorium (może się zmienić bez ostrzeżenia)."));
    }
    v.push(f::primary(if installed { "Zaktualizuj na Pi" } else { "Zainstaluj na Pi" }, Act::ScInstall, !busy));

    v.push(f::section("Deinstalacja"));
    v.push(f::toggle("Usuń też raporty i ewidencję urządzeń (~/netrunner)", app.scr.tools.scan_delete_reports, Flag::ScDelReports));
    v.push(f::danger("Odinstaluj skaner", Act::ScUninstall, !busy && installed));
    v
}

// ----------------------------------------------------------------------- deinstalacja

fn hl_dir(app: &App) -> String {
    if app.cfg.homelab.docker_dir.is_empty() { homelab::default_docker_dir(&app.cfg.conn.user) } else { app.cfg.homelab.docker_dir.clone() }
}

fn uninstall_items(app: &App) -> Vec<Item> {
    let o = &app.scr.tools.un;
    let nas = &app.cfg.homelab.nas_dir;
    let any = o.homelab || o.backup || o.disable_userns || o.delete_nas;
    vec![
        f::hint("Usuwa wyłącznie elementy zainstalowane przez RPi5-PARRY."),
        f::section("Co usunąć"),
        f::toggle(format!("HomeLab – kontenery, obrazy, sieć, cron, sysctl oraz {}", hl_dir(app)), o.homelab, Flag::UnHomelab),
        f::toggle("Zadanie backupu (kopie na dysku USB pozostają)", o.backup, Flag::UnBackup),
        f::toggle("Wyłącz Docker userns-remap", o.disable_userns, Flag::UnUserns),
        f::toggle(format!("USUŃ PLIKI NAS ({nas})"), o.delete_nas, Flag::UnDeleteNas),
        f::hint("Pozostałe obrazy i wolumeny Dockera (spoza tych stosów) nie są usuwane."),
        f::danger("Odinstaluj", Act::UnRun, any && !app.tasks.busy()),
    ]
}

// ======================================================================= akcje

pub fn act(app: &mut App, a: Act) {
    let n = app.notify.clone();
    match a {
        // ------------------------------------------------------------ nagrywanie
        Act::ImgModelMenu => {
            let items = oslist::DEVICE_MODELS.iter().enumerate().map(|(i, m)| (m.1.to_string(), Act::ImgModel(i))).collect();
            app.menu("Model Raspberry Pi", items);
        }
        Act::ImgModel(i) => {
            if let Some(m) = oslist::DEVICE_MODELS.get(i) {
                app.cfg.imager.device_model = m.0.to_string();
            }
        }
        Act::ImgRefreshOs => {
            app.scr.img.os.reset();
            app.scr.img.selected = None;
        }
        Act::ImgOs(i) => app.scr.img.selected = Some(i),
        Act::ImgFmtMenu => {
            let items = [InitFormat::CloudInitRpi, InitFormat::Systemd, InitFormat::CloudInit, InitFormat::None]
                .into_iter()
                .map(|x| (x.label().to_string(), Act::ImgFmt(x)))
                .collect();
            app.menu("Format personalizacji", items);
        }
        Act::ImgFmt(x) => app.scr.img.local_format = x,
        Act::ImgRefreshDisks => app.scr.img.refresh_disks(),
        Act::ImgDisk(p) => app.scr.img.disk = Some(p),
        Act::ImgWrite => start_write(app),

        // ------------------------------------------------------------ połączenie
        Act::ConnTest => app.spawn_remote("Test połączenia", system::test_connection),
        Act::ConnForget => match app.ssh() {
            Ok(ssh) => app.spawn("Usuwanie starego klucza hosta", move |t| {
                t.log(ssh.forget_host_key()?);
                Ok(())
            }),
            Err(e) => app.info("Błąd", &format!("{e:#}")),
        },

        // ------------------------------------------------------------ pulpit
        Act::SysUpdate => app.spawn_remote("Aktualizacja systemu", system::update_system),
        Act::SysReboot => app.ask("Restart Raspberry Pi?", "Wszystkie usługi zostaną na chwilę przerwane.", None, |app| {
            app.spawn_remote("Restart Raspberry Pi", |ssh, t| system::power(ssh, true, t));
        }),
        Act::SysPoweroff => app.ask(
            "Wyłączyć Raspberry Pi?",
            "Ponowne uruchomienie będzie wymagało fizycznego dostępu (odłączenie zasilania).",
            None,
            |app| app.spawn_remote("Wyłączanie Raspberry Pi", |ssh, t| system::power(ssh, false, t)),
        ),

        // ------------------------------------------------------------ docker
        Act::DockerInstall => {
            let maint = app.cfg.docker.maintenance_cron;
            app.spawn_remote("Instalacja Dockera", move |ssh, t| system::install_docker(ssh, maint, t));
        }

        // ------------------------------------------------------------ homelab
        Act::HlPreview => {
            let c = &app.cfg.homelab;
            let r = homelab::Resolved {
                docker_dir: String::new(),
                nas_dir: c.nas_dir.clone(),
                rpi_ip: if c.rpi_ip.is_empty() { "<IP-PI>".into() } else { c.rpi_ip.clone() },
                ts_routes: if c.ts_routes.is_empty() { "<LAN>/24,172.28.0.0/24".into() } else { c.ts_routes.clone() },
                hostname: "<hostname>".into(),
                uid: 1000,
                gid: 1000,
            };
            match homelab::validate(c).and_then(|_| homelab::build_compose(c, &r, &homelab::GiteaSecrets::placeholder())) {
                Ok(y) => {
                    app.scr.svc.preview = Some(y);
                    app.scr.svc.preview_err = None;
                }
                Err(e) => {
                    app.scr.svc.preview = None;
                    app.scr.svc.preview_err = Some(format!("{e:#}"));
                }
            }
        }
        Act::HlHidePreview => app.scr.svc.preview = None,
        Act::HlDeploy => match homelab::validate(&app.cfg.homelab) {
            Err(e) => app.info("Popraw ustawienia", &format!("{e:#}")),
            Ok(()) => {
                let mut text = String::from("Kontenery zostaną (re)konfigurowane i uruchomione ponownie.");
                if app.cfg.homelab.userns_remap {
                    text.push_str("\n\nWłączenie/wyłączenie userns-remap restartuje demona Dockera – kontenery spoza HomeLab też się zatrzymają na chwilę.");
                }
                app.ask("Wdrożyć HomeLab?", &text, None, |app| {
                    let cfg = app.cfg.homelab.clone();
                    app.spawn_remote("Wdrażanie HomeLab", move |ssh, t| homelab::deploy(&cfg, ssh, t).map(|_| ()));
                });
            }
        },
        Act::HlFetchCa => {
            let cfg = app.cfg.homelab.clone();
            app.spawn_remote("Pobieranie certyfikatu CA", move |ssh, t| {
                let pem = homelab::fetch_root_ca(&cfg, ssh)?;
                let path = dirs::home_dir().unwrap_or_default().join("homelab-root-ca.crt");
                std::fs::write(&path, pem)?;
                t.log(format!("Zapisano: {}", path.display()));
                if crate::tui::is_wsl() {
                    t.log("WSL: plik jest też dostępny z Windows pod \\\\wsl$\\<dystrybucja>\\home\\<użytkownik>\\ – albo skopiuj go: cp ~/homelab-root-ca.crt /mnt/c/Users/<użytkownik>/Desktop/");
                }
                Ok(())
            });
        }

        // ------------------------------------------------------------ pi-hole
        Act::BlAdd => {
            let st = &app.scr.svc;
            let mut entries: Vec<(String, String)> = Vec::new();
            for (i, p) in blocklist::PROFILES.iter().enumerate() {
                if st.bl_selected[i] {
                    entries.extend(p.lists.iter().map(|l| (l.url.to_string(), l.name.to_string())));
                }
            }
            for u in st.bl_custom.split_whitespace() {
                entries.push((u.to_string(), "Własna lista".into()));
            }
            if entries.is_empty() {
                app.info("Nic nie wybrano", "Zaznacz zestaw list albo wpisz własny adres.");
                return;
            }
            let gravity = st.bl_gravity;
            app.scr.svc.adlists.reset();
            app.spawn_remote("Dodawanie list Pi-hole", move |ssh, t| blocklist::add(ssh, &entries, gravity, t));
        }
        Act::BlShow => match app.ssh() {
            Ok(ssh) => {
                app.scr.svc.adlists.reset();
                app.scr.svc.adlists.start(&n, move || blocklist::list(&ssh));
            }
            Err(e) => app.info("Brak połączenia", &format!("{e:#}")),
        },
        Act::BlGravity => app.spawn_remote("Aktualizacja gravity Pi-hole", blocklist::update_gravity),
        Act::BlToggle(id, en) => {
            app.scr.svc.adlists.reset();
            app.spawn_remote("Zmiana listy Pi-hole", move |ssh, t| blocklist::set_enabled(ssh, id, en, t));
        }

        // ------------------------------------------------------------ backup
        Act::BkRefresh => app.scr.bk.status.reset(),
        Act::BkFindDisks => match app.ssh() {
            Ok(s) => {
                app.scr.bk.disks.reset();
                app.scr.bk.disks.start(&n, move || backup::list_disks(&s));
            }
            Err(e) => app.info("Brak połączenia", &format!("{e:#}")),
        },
        Act::BkDisk(d) => app.scr.bk.disk_sel = Some(d),
        Act::BkFormat => {
            let Some(dev) = app.scr.bk.disk_sel.clone() else { return };
            let label = app.cfg.backup.disk_label.clone();
            let mount = app.cfg.backup.mount.clone();
            app.ask(
                "Sformatować dysk?",
                &format!("Wszystkie dane na /dev/{dev} na Raspberry Pi zostaną BEZPOWROTNIE usunięte."),
                Some("FORMATUJ"),
                move |app| {
                    app.scr.bk.status.reset();
                    app.spawn_remote("Formatowanie dysku backupu", move |ssh, t| backup::format_disk(ssh, &dev, &label, &mount, t));
                },
            );
        }
        Act::BkSave => {
            let b = app.cfg.backup.clone();
            if b.password != b.password2 {
                app.info("Hasła się różnią", "Wpisz dwa razy to samo hasło szyfrowania.");
                return;
            }
            let nas = app.cfg.homelab.nas_dir.clone();
            let docker_dir = hl_dir(app);
            app.cfg.backup.password.clear();
            app.cfg.backup.password2.clear();
            app.scr.bk.status.reset();
            app.spawn_remote("Konfiguracja backupu", move |ssh, t| {
                backup::install(ssh, &InstallParams { mount: &b.mount, nas_dir: &nas, docker_dir: &docker_dir, retention_days: b.retention_days, password: &b.password }, t)
            });
        }
        Act::BkRunNow => {
            app.scr.bk.status.reset();
            app.spawn_remote("Backup", backup::run_now);
        }
        Act::BkSnapMenu => {
            let snaps = app.scr.bk.status.with(|s| if let FetchState::Ready(b) = s { b.snapshots.clone() } else { Vec::new() });
            let items = snaps.into_iter().map(|s| (s.clone(), Act::BkSnap(s))).collect();
            app.menu("Migawka", items);
        }
        Act::BkSnap(s) => app.scr.bk.snap_sel = Some(s),
        Act::BkScopeMenu => {
            let items = RestoreScope::ALL.iter().map(|s| (s.label().to_string(), Act::BkScope(*s))).collect();
            app.menu("Zakres przywracania", items);
        }
        Act::BkScope(s) => app.scr.bk.scope = s,
        Act::BkRestore => {
            let Some(snap) = app.scr.bk.snap_sel.clone() else { return };
            let scope = app.scr.bk.scope;
            let pass = std::mem::take(&mut app.scr.bk.restore_pass);
            app.ask(
                "Przywrócić dane?",
                &format!("Migawka {snap}\nZakres: {}\n\nObecne dane wybranych usług zostaną nadpisane.", scope.label()),
                Some("TAK"),
                move |app| app.spawn_remote("Przywracanie z backupu", move |ssh, t| backup::restore(ssh, &snap, scope, &pass, t)),
            );
        }

        // ------------------------------------------------------------ chłodzenie
        Act::CoolMode(m) => app.cfg.cooler.mode = m,
        Act::CoolApply => {
            let mode = app.cfg.cooler.mode;
            app.spawn_remote("Konfiguracja chłodzenia", move |ssh, t| cooler::apply(ssh, mode, t));
        }
        Act::CoolDiag => app.spawn_remote("Diagnostyka wentylatora", cooler::diagnose),

        // ------------------------------------------------------------ kontenery
        Act::CtRefresh => app.scr.tools.containers.reset(),
        Act::CtMenu(name, running) => {
            let mut items = Vec::new();
            if running {
                items.push(("Zatrzymaj".to_string(), Act::Ct(name.clone(), ContainerAct::Stop)));
                items.push(("Restart".to_string(), Act::Ct(name.clone(), ContainerAct::Restart)));
            } else {
                items.push(("Uruchom".to_string(), Act::Ct(name.clone(), ContainerAct::Start)));
            }
            items.push(("Logi (ostatnie 300 linii)".to_string(), Act::Ct(name.clone(), ContainerAct::Logs)));
            app.menu(&format!("Kontener: {name}"), items);
        }
        Act::Ct(name, a) => {
            let title = match a {
                ContainerAct::Logs => format!("Logi: {name}"),
                ContainerAct::Start => format!("Uruchamianie: {name}"),
                ContainerAct::Stop => format!("Zatrzymywanie: {name}"),
                ContainerAct::Restart => format!("Restart: {name}"),
            };
            if a != ContainerAct::Logs {
                app.scr.tools.containers.reset();
            }
            let action = a.to_action();
            app.spawn_remote(&title, move |ssh, t| containers::action(ssh, &name, action, t));
            if a == ContainerAct::Logs {
                app.log_zoom = true;
            }
        }

        // ------------------------------------------------------------ skaner
        Act::ScRefresh => app.scr.tools.scan.reset(),
        Act::ScOpen => match app.ssh() {
            Ok(s) => app.external = Some(External::Interactive(s.interactive_argv(scanner::REMOTE_LAUNCH))),
            Err(e) => app.info("Brak połączenia", &format!("{e:#}")),
        },
        Act::ScPinned => app.cfg.scanner.git_ref = scanner::PINNED.into(),
        Act::ScMain => app.cfg.scanner.git_ref = "main".into(),
        Act::ScInstall => {
            let r = app.cfg.scanner.git_ref.trim().to_string();
            match scanner::validate_ref(&r) {
                Ok(()) => {
                    app.scr.tools.scan.reset();
                    app.spawn_remote("Instalacja skanera NETRUNNER", move |ssh, t| scanner::install(ssh, &r, t));
                }
                Err(e) => app.info("Nieprawidłowa wersja", &format!("{e:#}")),
            }
        }
        Act::ScUninstall => {
            let del = app.scr.tools.scan_delete_reports;
            app.ask("Odinstalować skaner?", "Zostanie usunięty program i jego źródła na Pi.", None, move |app| {
                app.scr.tools.scan.reset();
                app.spawn_remote("Deinstalacja skanera", move |ssh, t| scanner::uninstall(ssh, del, t));
            });
        }

        // ------------------------------------------------------------ deinstalacja
        Act::UnRun => {
            let opts = app.scr.tools.un.clone();
            let nas = app.cfg.homelab.nas_dir.clone();
            let dir = hl_dir(app);
            let (require, extra) = if opts.delete_nas {
                ("USUN_DANE", format!("\n\nPliki w {nas} zostaną BEZPOWROTNIE usunięte!"))
            } else {
                ("TAK", String::new())
            };
            app.ask("Odinstalować?", &format!("Wybrane składniki zostaną usunięte z Raspberry Pi.{extra}"), Some(require), move |app| {
                app.scr.tools.containers.reset();
                app.spawn_remote("Deinstalacja", move |ssh, t| uninstall::run(ssh, &opts, &dir, &nas, t));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spark_scales_and_pads() {
        let s = spark(&[Some(0.0), Some(50.0), Some(100.0), None], 6, 0.0, 100.0);
        assert_eq!(s.chars().count(), 6);
        assert!(s.ends_with("▁▅█ "));
    }

    #[test]
    fn bar_width_is_exact() {
        assert_eq!(bar(0.5, 10).chars().count(), 10);
        assert_eq!(bar(2.0, 4), "████");
    }
}
