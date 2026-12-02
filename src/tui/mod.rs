//! Interfejs tekstowy (ratatui) – ta sama funkcjonalność co okno graficzne, do użycia
//! w terminalu: przez SSH, na serwerze bez ekranu albo w WSL na Windowsie.
//!
//! Klawisze: Tab – przełączanie menu/zawartość, ↑↓ – wybór, Enter/Spacja – akcja,
//! PgUp/PgDn – przewijanie logu, L – log na cały ekran, S – zapis logu, Q – wyjście.

mod form;
mod screens;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::crossterm::ExecutableCommand;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use std::time::{Duration, Instant};

use crate::config::AppConfig;
use crate::remote::Ssh;
use crate::task::{Notify, TaskCtx, TaskRunner, TaskState};
use form::{Item, CYAN, DIM, GREEN, MAGENTA, RED, YELLOW};
use screens::{Act, Field, Screens};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Imager,
    Connection,
    Dashboard,
    Docker,
    Homelab,
    Pihole,
    Backup,
    Cooler,
    Containers,
    Scanner,
    Uninstall,
}

const TABS: [Tab; 11] = [
    Tab::Imager,
    Tab::Connection,
    Tab::Dashboard,
    Tab::Docker,
    Tab::Homelab,
    Tab::Pihole,
    Tab::Backup,
    Tab::Cooler,
    Tab::Containers,
    Tab::Scanner,
    Tab::Uninstall,
];

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Imager => "Nagraj system",
            Tab::Connection => "Połączenie",
            Tab::Dashboard => "Pulpit",
            Tab::Docker => "Docker",
            Tab::Homelab => "HomeLab & NAS",
            Tab::Pihole => "Listy Pi-hole",
            Tab::Backup => "Backup",
            Tab::Cooler => "Chłodzenie",
            Tab::Containers => "Kontenery",
            Tab::Scanner => "Skaner sieci",
            Tab::Uninstall => "Deinstalacja",
        }
    }
    fn index(self) -> usize {
        TABS.iter().position(|t| *t == self).unwrap_or(0)
    }
    fn section(self) -> Option<&'static str> {
        match self {
            Tab::Imager => Some("PRZYGOTOWANIE"),
            Tab::Dashboard => Some("RASPBERRY PI"),
            Tab::Cooler => Some("NARZĘDZIA"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Nav,
    Content,
}

type ConfirmAction = Box<dyn FnOnce(&mut App)>;

enum Modal {
    Confirm { title: String, text: String, require: Option<String>, input: String, action: Option<ConfirmAction> },
    Edit { field: Field, buf: String, cursor: usize, error: Option<String> },
    Menu { title: String, items: Vec<(String, Act)>, sel: usize },
    Help,
}

/// Operacje, które potrzebują terminala na wyłączność (TUI jest na chwilę zawieszany).
pub enum External {
    /// Program interaktywny (np. skaner przez `ssh -t`).
    Interactive(Vec<String>),
    /// Nagrywanie obrazu: najpierw `sudo -v` w terminalu, potem zadanie w tle.
    Write(Box<screens::WritePlan>),
}

pub struct App {
    cfg: AppConfig,
    last_saved: String,
    last_save_check: Instant,
    tab: Tab,
    focus: Focus,
    sel: [usize; TABS.len()],
    scroll: [usize; TABS.len()],
    tasks: TaskRunner,
    notify: Notify,
    modal: Option<Modal>,
    external: Option<External>,
    /// Przewinięcie logu w liniach od dołu (0 = śledź koniec).
    log_scroll: usize,
    log_zoom: bool,
    flash: Option<(String, Instant)>,
    quit: bool,
    wsl: bool,
    /// Zapis ustawień na dysk (wyłączany w testach).
    persist: bool,
    scr: Screens,
}

pub fn is_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease").is_ok_and(|s| s.to_lowercase().contains("microsoft"))
}

pub fn run() -> Result<()> {
    let mut app = App::new();
    let mut terminal = ratatui::init();
    let res = app.event_loop(&mut terminal);
    ratatui::restore();
    app.save_now();
    res
}

impl App {
    fn new() -> Self {
        let cfg = AppConfig::load();
        let last_saved = cfg.to_json();
        Self {
            cfg,
            last_saved,
            last_save_check: Instant::now(),
            tab: Tab::Connection,
            focus: Focus::Nav,
            sel: [0; TABS.len()],
            scroll: [0; TABS.len()],
            tasks: TaskRunner::default(),
            notify: Notify::none(),
            modal: None,
            external: None,
            log_scroll: 0,
            log_zoom: false,
            flash: None,
            quit: false,
            wsl: is_wsl(),
            persist: true,
            scr: Screens::default(),
        }
    }

    // ------------------------------------------------------------------ API dla zakładek

    fn ssh(&self) -> Result<Ssh> {
        Ssh::from_settings(&self.cfg.conn)
    }

    fn spawn<F>(&mut self, title: &str, f: F)
    where
        F: FnOnce(&TaskCtx) -> Result<()> + Send + 'static,
    {
        self.save_now();
        if self.tasks.spawn(self.notify.clone(), title, f) {
            self.log_scroll = 0;
        } else {
            self.info("Trwa inne zadanie", "Poczekaj, aż bieżące zadanie się zakończy.");
        }
    }

    fn spawn_remote<F>(&mut self, title: &str, f: F)
    where
        F: FnOnce(&Ssh, &TaskCtx) -> Result<()> + Send + 'static,
    {
        match self.ssh() {
            Ok(ssh) => self.spawn(title, move |t| {
                t.log(format!("Połączenie: {}@{}:{}", ssh.user, ssh.host, ssh.port));
                f(&ssh, t)
            }),
            Err(e) => self.info("Brak połączenia", &format!("{e:#}")),
        }
    }

    fn ask<F>(&mut self, title: &str, text: &str, require: Option<&str>, action: F)
    where
        F: FnOnce(&mut App) + 'static,
    {
        self.modal = Some(Modal::Confirm {
            title: title.into(),
            text: text.into(),
            require: require.map(str::to_string),
            input: String::new(),
            action: Some(Box::new(action)),
        });
    }

    fn info(&mut self, title: &str, text: &str) {
        self.modal = Some(Modal::Confirm { title: title.into(), text: text.into(), require: None, input: String::new(), action: None });
    }

    fn menu(&mut self, title: &str, items: Vec<(String, Act)>) {
        if items.is_empty() {
            self.flash("Brak pozycji do wyboru");
            return;
        }
        self.modal = Some(Modal::Menu { title: title.into(), items, sel: 0 });
    }

    fn flash(&mut self, s: impl Into<String>) {
        self.flash = Some((s.into(), Instant::now()));
    }

    fn save_now(&mut self) {
        if !self.persist {
            return;
        }
        let j = self.cfg.to_json();
        if j != self.last_saved && AppConfig::save_json(&j).is_ok() {
            self.last_saved = j;
        }
    }

    // ------------------------------------------------------------------ pętla

    fn event_loop(&mut self, term: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            screens::tick(self);
            term.draw(|f| self.draw(f))?;
            if event::poll(Duration::from_millis(100))? {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k),
                    Event::Paste(s) => self.on_paste(&s),
                    _ => {}
                }
            }
            if let Some(ext) = self.external.take() {
                self.run_external(term, ext)?;
            }
            if self.last_save_check.elapsed() > Duration::from_secs(2) {
                self.last_save_check = Instant::now();
                self.save_now();
            }
        }
        Ok(())
    }

    /// Zawiesza TUI, oddaje terminal programowi, po czym wraca.
    fn suspend<T>(term: &mut DefaultTerminal, f: impl FnOnce() -> T) -> Result<T> {
        disable_raw_mode()?;
        std::io::stdout().execute(LeaveAlternateScreen)?;
        let r = f();
        std::io::stdout().execute(EnterAlternateScreen)?;
        enable_raw_mode()?;
        term.clear()?;
        Ok(r)
    }

    fn run_external(&mut self, term: &mut DefaultTerminal, ext: External) -> Result<()> {
        use std::process::Command;
        match ext {
            External::Interactive(argv) => {
                let line = crate::terminal::shell_line(&argv);
                let r = Self::suspend(term, || {
                    println!("\n>> {line}\n");
                    Command::new(&argv[0]).args(&argv[1..]).status()
                })?;
                match r {
                    Ok(s) if s.success() => self.flash("Powrót z programu"),
                    Ok(s) => self.info("Program zakończył się błędem", &format!("{line}\n\nKod wyjścia: {:?}", s.code())),
                    Err(e) => self.info("Nie można uruchomić", &format!("{line}\n\n{e}")),
                }
            }
            External::Write(plan) => {
                if crate::imager::is_root() {
                    screens::spawn_write(self, *plan);
                    return Ok(());
                }
                let r = Self::suspend(term, || {
                    println!("\nZapis na nośnik wymaga uprawnień administratora.");
                    println!("Podaj hasło sudo dla tego komputera (Ctrl+C anuluje):\n");
                    Command::new("sudo").args(["-v", "-p", "[sudo] hasło dla %u: "]).status()
                })?;
                match r {
                    Ok(s) if s.success() => screens::spawn_write(self, *plan),
                    Ok(_) => self.info("Anulowano", "Nie uzyskano uprawnień sudo – obraz nie został nagrany."),
                    Err(e) => self.info("Brak sudo", &format!("Nie można uruchomić sudo: {e}")),
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ klawiatura

    fn on_paste(&mut self, s: &str) {
        match &mut self.modal {
            Some(Modal::Edit { buf, cursor, .. }) => {
                let clean: String = s.chars().filter(|c| !c.is_control()).collect();
                let byte = char_to_byte(buf, *cursor);
                buf.insert_str(byte, &clean);
                *cursor += clean.chars().count();
            }
            Some(Modal::Confirm { require: Some(_), input, .. }) => input.push_str(s.trim()),
            _ => {}
        }
    }

    fn on_key(&mut self, k: KeyEvent) {
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            if self.modal.is_some() {
                self.modal = None;
            } else {
                self.quit = true;
            }
            return;
        }
        if self.modal.is_some() {
            self.on_modal_key(k);
            return;
        }
        if self.log_zoom {
            match k.code {
                KeyCode::Char('l') | KeyCode::Char('L') | KeyCode::Esc | KeyCode::Char('q') => self.log_zoom = false,
                _ => self.on_log_key(k),
            }
            return;
        }
        match k.code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.quit = true,
            KeyCode::Char('?') | KeyCode::F(1) => self.modal = Some(Modal::Help),
            KeyCode::Char('l') | KeyCode::Char('L') => self.log_zoom = true,
            KeyCode::Char('s') | KeyCode::Char('S') => self.save_log(),
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = if self.focus == Focus::Nav { Focus::Content } else { Focus::Nav };
            }
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::End => self.on_log_key(k),
            _ => match self.focus {
                Focus::Nav => self.on_nav_key(k),
                Focus::Content => self.on_content_key(k),
            },
        }
    }

    fn on_log_key(&mut self, k: KeyEvent) {
        let n = self.tasks.current.as_ref().map(|t| t.lines().len()).unwrap_or(0);
        match k.code {
            KeyCode::PageUp => self.log_scroll = (self.log_scroll + 10).min(n.saturating_sub(1)),
            KeyCode::PageDown => self.log_scroll = self.log_scroll.saturating_sub(10),
            KeyCode::Up => self.log_scroll = (self.log_scroll + 1).min(n.saturating_sub(1)),
            KeyCode::Down => self.log_scroll = self.log_scroll.saturating_sub(1),
            KeyCode::End => self.log_scroll = 0,
            KeyCode::Home => self.log_scroll = n.saturating_sub(1),
            KeyCode::Char('s') | KeyCode::Char('S') => self.save_log(),
            _ => {}
        }
    }

    fn set_tab(&mut self, i: usize) {
        if let Some(t) = TABS.get(i) {
            self.tab = *t;
        }
    }

    fn on_nav_key(&mut self, k: KeyEvent) {
        let i = self.tab.index();
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.set_tab((i + TABS.len() - 1) % TABS.len()),
            KeyCode::Down | KeyCode::Char('j') => self.set_tab((i + 1) % TABS.len()),
            KeyCode::Home => self.set_tab(0),
            KeyCode::End => self.set_tab(TABS.len() - 1),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char(' ') | KeyCode::Char('l') => self.focus = Focus::Content,
            KeyCode::Char(c) if c.is_ascii_digit() => {
                // 1–9, 0 = 10
                let n = c.to_digit(10).unwrap_or(0) as usize;
                self.set_tab(if n == 0 { 9 } else { n - 1 });
            }
            _ => {}
        }
    }

    fn on_content_key(&mut self, k: KeyEvent) {
        let items = screens::items(self, 100);
        let count = form::count_selectable(&items);
        let ti = self.tab.index();
        if count == 0 {
            if matches!(k.code, KeyCode::Esc | KeyCode::Left | KeyCode::Backspace) {
                self.focus = Focus::Nav;
            }
            return;
        }
        let sel = self.sel[ti].min(count - 1);
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.sel[ti] = sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.sel[ti] = (sel + 1).min(count - 1),
            KeyCode::Home => self.sel[ti] = 0,
            KeyCode::End => self.sel[ti] = count - 1,
            KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => self.focus = Focus::Nav,
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right => {
                let it = form::selected(&items, sel);
                match it {
                    Some(Item::Field { field, .. }) => {
                        let f = *field;
                        drop(items);
                        let buf = screens::field_get(self, f);
                        let cursor = buf.chars().count();
                        self.modal = Some(Modal::Edit { field: f, buf, cursor, error: None });
                    }
                    Some(Item::Toggle { flag, .. }) => {
                        let fl = *flag;
                        drop(items);
                        let b = screens::flag_mut(self, fl);
                        *b = !*b;
                    }
                    Some(Item::Radio { act, .. }) | Some(Item::Row { act, .. }) => {
                        let a = act.clone();
                        drop(items);
                        screens::act(self, a);
                    }
                    Some(Item::Button { act, enabled, .. }) => {
                        let (a, en) = (act.clone(), *enabled);
                        drop(items);
                        if en {
                            screens::act(self, a);
                        } else if self.tasks.busy() {
                            self.flash("Niedostępne – trwa inne zadanie");
                        } else {
                            self.flash("Niedostępne – uzupełnij wymagane pola/wybór");
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn on_modal_key(&mut self, k: KeyEvent) {
        let Some(modal) = self.modal.take() else { return };
        match modal {
            Modal::Help => {}
            Modal::Menu { title, items, mut sel } => match k.code {
                KeyCode::Esc | KeyCode::Char('q') => {}
                KeyCode::Up | KeyCode::Char('k') => {
                    sel = sel.saturating_sub(1);
                    self.modal = Some(Modal::Menu { title, items, sel });
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    sel = (sel + 1).min(items.len().saturating_sub(1));
                    self.modal = Some(Modal::Menu { title, items, sel });
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some((_, a)) = items.into_iter().nth(sel) {
                        screens::act(self, a);
                    }
                }
                _ => self.modal = Some(Modal::Menu { title, items, sel }),
            },
            Modal::Confirm { title, text, require, mut input, action } => {
                let Some(action) = action else {
                    // okno informacyjne – dowolny z klawiszy zamyka
                    if !matches!(k.code, KeyCode::Enter | KeyCode::Esc | KeyCode::Char(' ') | KeyCode::Char('q')) {
                        self.modal = Some(Modal::Confirm { title, text, require, input, action: None });
                    }
                    return;
                };
                match (k.code, &require) {
                    (KeyCode::Esc, _) => {}
                    (KeyCode::Enter, None) | (KeyCode::Char('t') | KeyCode::Char('T') | KeyCode::Char('y'), None) => action(self),
                    (KeyCode::Char('n') | KeyCode::Char('N'), None) => {}
                    (KeyCode::Enter, Some(r)) if *r == input => action(self),
                    (KeyCode::Backspace, Some(_)) => {
                        input.pop();
                        self.modal = Some(Modal::Confirm { title, text, require, input, action: Some(action) });
                    }
                    (KeyCode::Char(c), Some(_)) => {
                        input.push(c);
                        self.modal = Some(Modal::Confirm { title, text, require, input, action: Some(action) });
                    }
                    _ => self.modal = Some(Modal::Confirm { title, text, require, input, action: Some(action) }),
                }
            }
            Modal::Edit { field, mut buf, mut cursor, error } => {
                let len = buf.chars().count();
                match k.code {
                    KeyCode::Esc => return,
                    KeyCode::Enter => {
                        match screens::field_set(self, field, buf.clone()) {
                            Ok(()) => self.save_now(),
                            Err(e) => self.modal = Some(Modal::Edit { field, buf, cursor, error: Some(e) }),
                        }
                        return;
                    }
                    KeyCode::Left => cursor = cursor.saturating_sub(1),
                    KeyCode::Right => cursor = (cursor + 1).min(len),
                    KeyCode::Home => cursor = 0,
                    KeyCode::End => cursor = len,
                    KeyCode::Backspace if cursor > 0 => {
                        let b = char_to_byte(&buf, cursor - 1);
                        buf.remove(b);
                        cursor -= 1;
                    }
                    KeyCode::Delete if cursor < len => {
                        let b = char_to_byte(&buf, cursor);
                        buf.remove(b);
                    }
                    KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                        buf.clear();
                        cursor = 0;
                    }
                    KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
                        let b = char_to_byte(&buf, cursor);
                        buf.insert(b, c);
                        cursor += 1;
                    }
                    _ => {}
                }
                self.modal = Some(Modal::Edit { field, buf, cursor, error });
            }
        }
    }

    fn save_log(&mut self) {
        let Some(t) = &self.tasks.current else {
            self.flash("Brak logu do zapisania");
            return;
        };
        let path = crate::util::cache_dir().join("ostatnie-zadanie.log");
        let mut body = t.lines().join("\n");
        body.push('\n');
        match crate::util::write_private(&path, body.as_bytes()) {
            Ok(()) => self.flash(format!("Log zapisany: {}", path.display())),
            Err(e) => self.flash(format!("Nie udało się zapisać logu: {e:#}")),
        }
    }

    // ------------------------------------------------------------------ rysowanie

    fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(5), Constraint::Length(1)])
            .split(area);
        self.draw_header(f, rows[0]);
        self.draw_footer(f, rows[2]);

        if self.log_zoom {
            self.draw_log(f, rows[1]);
        } else {
            let log_h = if self.tasks.current.is_some() { (rows[1].height / 3).clamp(6, 16) } else { 4 };
            let mid = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(5), Constraint::Length(log_h)])
                .split(rows[1]);
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(26), Constraint::Min(30)])
                .split(mid[0]);
            self.draw_nav(f, cols[0]);
            self.draw_content(f, cols[1]);
            self.draw_log(f, mid[1]);
        }

        match &self.modal {
            Some(Modal::Confirm { title, text, require, input, action }) => draw_confirm(f, title, text, require.as_deref(), input, action.is_some()),
            Some(Modal::Edit { field, buf, cursor, error }) => draw_edit(f, *field, buf, *cursor, error.as_deref()),
            Some(Modal::Menu { title, items, sel }) => draw_menu(f, title, items, *sel),
            Some(Modal::Help) => draw_help(f),
            None => {}
        }
    }

    fn draw_header(&self, f: &mut Frame, r: Rect) {
        let c = &self.cfg.conn;
        let (st, col) = match self.tasks.current.as_ref().map(|t| t.state()) {
            Some(TaskState::Running) => ("[ RUNNING ]", YELLOW),
            Some(TaskState::Failed(_)) => ("[ FAULT ]", RED),
            Some(TaskState::Ok) => ("[ DONE ]", GREEN),
            None => ("[ IDLE ]", DIM),
        };
        let left = Line::from(vec![
            Span::styled(" RPI5::PARRY ", Style::default().fg(Color::Black).bg(CYAN).add_modifier(Modifier::BOLD)),
            Span::styled(" NETRUNNER CONSOLE ", Style::default().fg(MAGENTA)),
            Span::styled("│ ", Style::default().fg(DIM)),
            Span::styled(format!("LINK {}@{}:{}", c.user, c.host, c.port), Style::default().fg(CYAN)),
            Span::styled(if self.wsl { "  · WSL" } else { "" }, Style::default().fg(DIM)),
        ]);
        f.render_widget(Paragraph::new(left), r);
        let w = st.chars().count() as u16 + 1;
        if r.width > w {
            let rr = Rect { x: r.x + r.width - w, width: w, ..r };
            f.render_widget(Paragraph::new(Span::styled(st, Style::default().fg(col).add_modifier(Modifier::BOLD))), rr);
        }
    }

    fn draw_footer(&self, f: &mut Frame, r: Rect) {
        if let Some((msg, at)) = &self.flash
            && at.elapsed() < Duration::from_secs(4)
        {
            f.render_widget(Paragraph::new(Span::styled(format!(" {msg}"), Style::default().fg(YELLOW))), r);
            return;
        }
        let keys: &[(&str, &str)] = if self.log_zoom {
            &[("↑↓/PgUp/PgDn", "przewiń"), ("End", "koniec"), ("S", "zapisz log"), ("L/Esc", "wróć")]
        } else {
            &[("Tab", "menu/treść"), ("↑↓", "wybór"), ("Enter", "akcja"), ("PgUp/PgDn", "log"), ("L", "log"), ("S", "zapisz log"), ("?", "pomoc"), ("Q", "wyjście")]
        };
        let mut spans = vec![Span::raw(" ")];
        for (k, d) in keys {
            spans.push(Span::styled(*k, Style::default().fg(Color::Black).bg(DIM)));
            spans.push(Span::styled(format!(" {d}  "), Style::default().fg(DIM)));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), r);
    }

    fn draw_nav(&self, f: &mut Frame, r: Rect) {
        let focus = self.focus == Focus::Nav;
        let mut items: Vec<ListItem> = Vec::new();
        let mut sel_row = 0;
        for (i, t) in TABS.iter().enumerate() {
            if let Some(s) = t.section() {
                if i > 0 {
                    items.push(ListItem::new(""));
                }
                items.push(ListItem::new(Span::styled(format!("[ {s} ]"), Style::default().fg(DIM).add_modifier(Modifier::BOLD))));
            }
            if *t == self.tab {
                sel_row = items.len();
            }
            items.push(ListItem::new(Line::from(vec![
                Span::styled(format!(" {:02} ", i + 1), Style::default().fg(DIM)),
                Span::raw(t.label().to_uppercase()),
            ])));
        }
        let hl = if focus { Style::default().fg(Color::Black).bg(CYAN).add_modifier(Modifier::BOLD) } else { Style::default().fg(CYAN).add_modifier(Modifier::BOLD) };
        let list = List::new(items).block(block("MENU", focus)).highlight_style(hl);
        let mut st = ListState::default().with_selected(Some(sel_row));
        f.render_stateful_widget(list, r, &mut st);
    }

    fn draw_content(&mut self, f: &mut Frame, r: Rect) {
        let focus = self.focus == Focus::Content;
        let inner_w = r.width.saturating_sub(2) as usize;
        let items = screens::items(self, inner_w);
        let ti = self.tab.index();
        let count = form::count_selectable(&items);
        if count > 0 && self.sel[ti] >= count {
            self.sel[ti] = count - 1;
        }
        let rendered = form::render(&items, self.sel[ti], focus, inner_w);
        let h = r.height.saturating_sub(2) as usize;
        // przewijanie tak, by zaznaczony element był widoczny (z małym marginesem)
        let mut top = self.scroll[ti];
        if let Some(l) = rendered.sel_line {
            if l < top + 1 {
                top = l.saturating_sub(1);
            } else if l + 2 > top + h {
                top = (l + 2).saturating_sub(h);
            }
            // pokaż nagłówek sekcji nad pierwszym elementem
            if self.sel[ti] == 0 {
                top = 0;
            }
        }
        top = top.min(rendered.lines.len().saturating_sub(h));
        self.scroll[ti] = top;
        let title = format!("{:02} {}", ti + 1, self.tab.label().to_uppercase());
        let more = if rendered.lines.len() > top + h { " ▼" } else { "" };
        let p = Paragraph::new(rendered.lines).scroll((top as u16, 0)).block(block(&format!("{title}{more}"), focus));
        f.render_widget(p, r);
    }

    fn draw_log(&self, f: &mut Frame, r: Rect) {
        let Some(task) = &self.tasks.current else {
            let p = Paragraph::new(vec![
                Line::from(Span::styled("> terminal gotowy_", Style::default().fg(GREEN))),
                Line::from(Span::styled("  Tab → treść zakładki, Enter → akcja. Pomoc: ?", Style::default().fg(DIM))),
            ])
            .block(block("LOG", false));
            f.render_widget(p, r);
            return;
        };
        let state = task.state();
        let (badge, col) = match &state {
            TaskState::Running => (format!("{} ", running_glyph()), YELLOW),
            TaskState::Ok => ("[ OK ] ".into(), GREEN),
            TaskState::Failed(_) => ("[ BŁĄD ] ".into(), RED),
        };
        let scrolled = if self.log_scroll > 0 { format!(" · ↑{}", self.log_scroll) } else { String::new() };
        let title = Line::from(vec![
            Span::raw(" "),
            Span::styled(badge, Style::default().fg(col).add_modifier(Modifier::BOLD)),
            Span::styled(task.title.to_uppercase(), Style::default().fg(CYAN).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{scrolled} "), Style::default().fg(DIM)),
        ]);
        let b = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(DIM)).title(title);
        let inner = b.inner(r);
        f.render_widget(b, r);

        let mut area = inner;
        if let Some((frac, label)) = task.progress()
            && area.height > 2
        {
            let g = Gauge::default()
                .gauge_style(Style::default().fg(MAGENTA).bg(Color::Black))
                .ratio(frac.clamp(0.0, 1.0) as f64)
                .label(format!("{label}  {:.0}%", frac * 100.0));
            f.render_widget(g, Rect { height: 1, ..area });
            area = Rect { y: area.y + 1, height: area.height - 1, ..area };
        }
        if let TaskState::Failed(msg) = &state
            && area.height > 2
        {
            f.render_widget(Paragraph::new(Span::styled(form::ellipsize(msg, area.width as usize), Style::default().fg(RED))), Rect { height: 1, ..area });
            area = Rect { y: area.y + 1, height: area.height - 1, ..area };
        }
        let lines = task.lines();
        let h = area.height as usize;
        let end = lines.len().saturating_sub(self.log_scroll.min(lines.len()));
        let start = end.saturating_sub(h);
        let out: Vec<Line> = lines[start..end]
            .iter()
            .map(|l| {
                let t = l.trim_start();
                let c = if t.starts_with("[!]") {
                    YELLOW
                } else if t.starts_with("!!") || t.contains("BŁĄD") {
                    RED
                } else if t.starts_with("[+]") || t.starts_with("==") || t.contains(": OK") {
                    GREEN
                } else if t.starts_with(">>") || t.starts_with("[*]") || t.starts_with("──") {
                    CYAN
                } else {
                    Color::Gray
                };
                Line::from(Span::styled(l.clone(), Style::default().fg(c)))
            })
            .collect();
        f.render_widget(Paragraph::new(out), area);
    }
}

fn running_glyph() -> &'static str {
    const F: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    F[(ms / 100 % 8) as usize]
}

fn char_to_byte(s: &str, idx: usize) -> usize {
    s.char_indices().nth(idx).map(|(b, _)| b).unwrap_or(s.len())
}

fn block(title: &str, focus: bool) -> Block<'static> {
    let (bc, tc) = if focus { (CYAN, CYAN) } else { (DIM, Color::Gray) };
    Block::default()
        .borders(Borders::ALL)
        .border_type(if focus { BorderType::Thick } else { BorderType::Rounded })
        .border_style(Style::default().fg(bc))
        .title(Span::styled(format!(" {title} "), Style::default().fg(tc).add_modifier(Modifier::BOLD)))
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2)).max(10);
    let h = h.min(area.height.saturating_sub(2)).max(3);
    Rect { x: area.x + (area.width.saturating_sub(w)) / 2, y: area.y + (area.height.saturating_sub(h)) / 2, width: w, height: h }
}

fn modal_block(title: &str, color: Color) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(color))
        .title(Span::styled(format!(" {} ", title.to_uppercase()), Style::default().fg(color).add_modifier(Modifier::BOLD)))
}

fn wrapped_height(text: &str, width: u16) -> u16 {
    let w = width.max(1) as usize;
    text.lines().map(|l| (l.chars().count().max(1)).div_ceil(w) as u16).sum()
}

fn draw_confirm(f: &mut Frame, title: &str, text: &str, require: Option<&str>, input: &str, has_action: bool) {
    let w = 70u16;
    let body_h = wrapped_height(text, w - 4);
    let extra = if require.is_some() { 3 } else { 0 };
    let r = centered(f.area(), w, body_h + extra + 5);
    f.render_widget(Clear, r);
    let color = if require.is_some() { RED } else if has_action { MAGENTA } else { CYAN };
    let b = modal_block(title, color);
    let inner = b.inner(r);
    f.render_widget(b, r);
    let mut lines: Vec<Line> = text.lines().map(|l| Line::from(l.to_string())).collect();
    lines.push(Line::default());
    if let Some(req) = require {
        lines.push(Line::from(vec![Span::raw("Aby potwierdzić, wpisz: "), Span::styled(req.to_string(), Style::default().fg(YELLOW).add_modifier(Modifier::BOLD))]));
        let ok = input == req;
        lines.push(Line::from(vec![
            Span::raw("> "),
            Span::styled(input.to_string(), Style::default().fg(if ok { GREEN } else { YELLOW })),
            Span::styled("█", Style::default().fg(DIM)),
        ]));
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(if ok { "Enter – wykonaj · Esc – anuluj" } else { "Esc – anuluj" }, Style::default().fg(DIM))));
    } else if has_action {
        lines.push(Line::from(vec![
            Span::styled("[Enter/T] ", Style::default().fg(GREEN).add_modifier(Modifier::BOLD)),
            Span::raw("wykonaj    "),
            Span::styled("[Esc/N] ", Style::default().fg(RED).add_modifier(Modifier::BOLD)),
            Span::raw("anuluj"),
        ]));
    } else {
        lines.push(Line::from(Span::styled("[Enter] OK", Style::default().fg(DIM))));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_edit(f: &mut Frame, field: Field, buf: &str, cursor: usize, error: Option<&str>) {
    let secret = screens::field_secret(field);
    let r = centered(f.area(), 74, if error.is_some() { 8 } else { 7 });
    f.render_widget(Clear, r);
    let b = modal_block(screens::field_label(field), CYAN);
    let inner = b.inner(r);
    f.render_widget(b, r);
    let shown: String = if secret { "•".repeat(buf.chars().count()) } else { buf.to_string() };
    // przewinięcie poziome, by kursor był widoczny
    let w = inner.width.saturating_sub(3) as usize;
    let off = cursor.saturating_sub(w);
    let visible: String = shown.chars().skip(off).take(w).collect();
    let mut lines = vec![
        Line::from(vec![Span::styled("> ", Style::default().fg(MAGENTA)), Span::styled(visible, Style::default().fg(Color::White).add_modifier(Modifier::BOLD))]),
        Line::default(),
    ];
    if let Some(e) = error {
        lines.push(Line::from(Span::styled(e.to_string(), Style::default().fg(RED))));
    }
    lines.push(Line::from(Span::styled("Enter – zapisz · Esc – anuluj · Ctrl+U – wyczyść", Style::default().fg(DIM))));
    f.render_widget(Paragraph::new(lines), inner);
    f.set_cursor_position((inner.x + 2 + (cursor - off) as u16, inner.y));
}

fn draw_menu(f: &mut Frame, title: &str, items: &[(String, Act)], sel: usize) {
    let w = items.iter().map(|i| i.0.chars().count()).max().unwrap_or(10).max(title.chars().count() + 4) as u16 + 8;
    let r = centered(f.area(), w, items.len() as u16 + 4);
    f.render_widget(Clear, r);
    let list = List::new(items.iter().map(|(l, _)| ListItem::new(format!(" {l} "))).collect::<Vec<_>>())
        .block(modal_block(title, MAGENTA).title_bottom(Span::styled(" Enter – wybierz · Esc – anuluj ", Style::default().fg(DIM))))
        .highlight_style(Style::default().fg(Color::Black).bg(CYAN).add_modifier(Modifier::BOLD))
        .highlight_symbol("▶");
    let mut st = ListState::default().with_selected(Some(sel));
    f.render_stateful_widget(list, r, &mut st);
}

fn draw_help(f: &mut Frame) {
    let rows: &[(&str, &str)] = &[
        ("Tab", "przełącz między menu a treścią zakładki"),
        ("↑ ↓  (j k)", "wybór zakładki / elementu"),
        ("1–9, 0", "skok do zakładki (w menu)"),
        ("Enter / Spacja", "edytuj pole, zaznacz, wykonaj przycisk"),
        ("Esc / ←", "powrót do menu, zamknięcie okienka"),
        ("PgUp / PgDn / End", "przewijanie logu zadania"),
        ("L", "log na cały ekran"),
        ("S", "zapisz log do ~/.cache/rpi5-parry/ostatnie-zadanie.log"),
        ("Q / Ctrl+C", "wyjście (ustawienia zapisują się same)"),
    ];
    let mut lines: Vec<Line> = rows
        .iter()
        .map(|(k, d)| Line::from(vec![Span::styled(format!("{k:<20}"), Style::default().fg(CYAN).add_modifier(Modifier::BOLD)), Span::raw(*d)]))
        .collect();
    lines.push(Line::default());
    lines.push(Line::from(Span::styled("Ustawienia: ~/.config/rpi5-parry/config.json (wspólne z wersją okienkową).", Style::default().fg(DIM))));
    lines.push(Line::from(Span::styled("Zarządzanie Pi wymaga klucza SSH: ssh-keygen -t ed25519", Style::default().fg(DIM))));
    let r = centered(f.area(), 84, lines.len() as u16 + 3);
    f.render_widget(Clear, r);
    f.render_widget(Paragraph::new(lines).block(modal_block("Pomoc – klawisze", CYAN).title_bottom(Span::styled(" dowolny klawisz zamyka ", Style::default().fg(DIM)))), r);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| app.draw(f)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect()
    }

    fn test_app() -> App {
        let mut app = App::new();
        app.persist = false;
        app.cfg = AppConfig::default();
        app
    }

    #[test]
    fn all_tabs_render_without_panic_on_any_size() {
        let mut app = test_app();
        for (w, h) in [(130, 42), (80, 24), (40, 12), (12, 5)] {
            for t in TABS {
                app.tab = t;
                app.focus = Focus::Content;
                let s = screen(&mut app, w, h);
                if std::env::var_os("PARRY_TUI_DUMP").is_some() && w == 130 {
                    println!("{s}");
                }
            }
        }
    }

    #[test]
    fn modals_render() {
        let mut app = test_app();
        app.ask("Nagrać obraz?", "Wszystkie dane na /dev/sdb zostaną usunięte.\n\nSystem: X", Some("sdb"), |_| {});
        let s = screen(&mut app, 100, 30);
        assert!(s.contains("NAGRAĆ OBRAZ?") && s.contains("sdb"));
        app.modal = Some(Modal::Edit { field: Field::ConnHost, buf: "192.168.1.250".into(), cursor: 3, error: None });
        assert!(screen(&mut app, 100, 30).contains("192.168.1.250"));
        app.modal = Some(Modal::Edit { field: Field::BkPw, buf: "tajne".into(), cursor: 5, error: None });
        let s = screen(&mut app, 100, 30);
        assert!(!s.contains("tajne") && s.contains("•••••"));
        app.modal = Some(Modal::Help);
        if std::env::var_os("PARRY_TUI_DUMP").is_some() {
            println!("{}", screen(&mut app, 100, 30));
        }
    }

    #[test]
    fn editing_and_toggling_via_keys() {
        let mut app = test_app();
        let key = |c: KeyCode| KeyEvent::new(c, KeyModifiers::NONE);
        app.tab = Tab::Connection;
        app.focus = Focus::Content;
        // pierwszy element zakładki Połączenie = adres
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.modal, Some(Modal::Edit { field: Field::ConnHost, .. })));
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        for c in "10.0.0.7".chars() {
            app.on_key(key(KeyCode::Char(c)));
        }
        app.on_key(key(KeyCode::Enter));
        assert!(app.modal.is_none());
        assert_eq!(app.cfg.conn.host, "10.0.0.7");
        // port: wartość nieliczbowa jest odrzucana
        app.on_key(key(KeyCode::Down));
        app.on_key(key(KeyCode::Enter));
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.on_key(key(KeyCode::Char('x')));
        app.on_key(key(KeyCode::Enter));
        assert!(matches!(app.modal, Some(Modal::Edit { error: Some(_), .. })));
        app.on_key(key(KeyCode::Esc));
        assert_eq!(app.cfg.conn.port, 22);
        // przełącznik w zakładce Docker
        app.tab = Tab::Docker;
        let before = app.cfg.docker.maintenance_cron;
        app.on_key(key(KeyCode::Enter));
        assert_eq!(app.cfg.docker.maintenance_cron, !before);
    }
}
