//! Zadania w tle (pobieranie, zapis obrazu, operacje SSH) z logiem i paskiem postępu.

use std::sync::{Arc, Mutex};

/// Powiadomienie interfejsu, że trzeba odświeżyć widok (GUI: `request_repaint`, TUI: kanał).
#[derive(Clone)]
pub struct Notify(Arc<dyn Fn() + Send + Sync>);

impl Notify {
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }
    pub fn none() -> Self {
        Self::new(|| {})
    }
    fn ping(&self) {
        (self.0)()
    }
}

/// Wszystko, z czego da się zrobić [`Notify`] – w GUI po prostu `&egui::Context`.
pub trait IntoNotify {
    fn into_notify(self) -> Notify;
}

impl IntoNotify for Notify {
    fn into_notify(self) -> Notify {
        self
    }
}

impl IntoNotify for &Notify {
    fn into_notify(self) -> Notify {
        self.clone()
    }
}

#[cfg(feature = "gui")]
impl IntoNotify for &eframe::egui::Context {
    fn into_notify(self) -> Notify {
        let c = self.clone();
        Notify::new(move || c.request_repaint())
    }
}

const MAX_LINES: usize = 5000;

#[derive(Clone, PartialEq)]
pub enum TaskState {
    Running,
    Ok,
    Failed(String),
}

#[derive(Clone)]
pub struct TaskCtx {
    lines: Arc<Mutex<Vec<String>>>,
    progress: Arc<Mutex<Option<(f32, String)>>>,
    notify: Notify,
}

impl TaskCtx {
    pub fn log(&self, s: impl Into<String>) {
        let s = s.into();
        let mut l = self.lines.lock().unwrap();
        for line in s.lines() {
            l.push(line.to_string());
        }
        if l.len() > MAX_LINES {
            let n = l.len() - MAX_LINES;
            l.drain(..n);
        }
        drop(l);
        self.notify.ping();
    }

    pub fn progress(&self, frac: f32, label: impl Into<String>) {
        *self.progress.lock().unwrap() = Some((frac.clamp(0.0, 1.0), label.into()));
        self.notify.ping();
    }

    pub fn clear_progress(&self) {
        *self.progress.lock().unwrap() = None;
        self.notify.ping();
    }
}

pub struct Task {
    pub title: String,
    pub tctx: TaskCtx,
    pub state: Arc<Mutex<TaskState>>,
}

impl Task {
    pub fn lines(&self) -> Vec<String> {
        self.tctx.lines.lock().unwrap().clone()
    }
    pub fn progress(&self) -> Option<(f32, String)> {
        self.tctx.progress.lock().unwrap().clone()
    }
    pub fn state(&self) -> TaskState {
        self.state.lock().unwrap().clone()
    }
}

#[derive(Default)]
pub struct TaskRunner {
    pub current: Option<Task>,
}

impl TaskRunner {
    pub fn busy(&self) -> bool {
        self.current.as_ref().is_some_and(|t| t.state() == TaskState::Running)
    }

    /// Uruchamia zadanie w osobnym wątku. Zwraca false, jeśli inne zadanie jeszcze trwa.
    pub fn spawn<F>(&mut self, notify: impl IntoNotify, title: &str, f: F) -> bool
    where
        F: FnOnce(&TaskCtx) -> anyhow::Result<()> + Send + 'static,
    {
        if self.busy() {
            return false;
        }
        let tctx = TaskCtx {
            lines: Arc::new(Mutex::new(Vec::new())),
            progress: Arc::new(Mutex::new(None)),
            notify: notify.into_notify(),
        };
        let state = Arc::new(Mutex::new(TaskState::Running));
        let (t2, s2) = (tctx.clone(), state.clone());
        let title_owned = title.to_string();
        std::thread::spawn(move || {
            t2.log(format!(">> {title_owned}"));
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&t2)));
            let final_state = match res {
                Ok(Ok(())) => {
                    t2.log("== Zakończono pomyślnie.");
                    TaskState::Ok
                }
                Ok(Err(e)) => {
                    let msg = format!("{e:#}");
                    t2.log(format!("!! BŁĄD: {msg}"));
                    TaskState::Failed(msg)
                }
                Err(_) => {
                    t2.log("!! BŁĄD: zadanie przerwane (panic)");
                    TaskState::Failed("panic".into())
                }
            };
            t2.clear_progress();
            *s2.lock().unwrap() = final_state;
            t2.notify.ping();
        });
        self.current = Some(Task { title: title.to_string(), tctx, state });
        true
    }
}

/// Asynchroniczne pobranie danych do wyświetlenia (niezależne od głównego zadania z logiem).
pub enum FetchState<T> {
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

pub struct Fetch<T> {
    st: Arc<Mutex<FetchInner<T>>>,
}

struct FetchInner<T> {
    state: FetchState<T>,
    /// Trwa odświeżanie danych, które są już wyświetlane (stan pozostaje `Ready`).
    refreshing: bool,
}

impl<T> Default for Fetch<T> {
    fn default() -> Self {
        Self { st: Arc::new(Mutex::new(FetchInner { state: FetchState::Idle, refreshing: false })) }
    }
}

impl<T: Send + 'static> Fetch<T> {
    /// Pobiera dane w tle. Jeśli są już dane, pozostają widoczne do czasu nadejścia nowych
    /// (brak migania przy cyklicznym odświeżaniu).
    pub fn start<F>(&self, notify: impl IntoNotify, f: F)
    where
        F: FnOnce() -> anyhow::Result<T> + Send + 'static,
    {
        {
            let mut g = self.st.lock().unwrap();
            if g.refreshing || matches!(g.state, FetchState::Loading) {
                return;
            }
            if matches!(g.state, FetchState::Ready(_)) {
                g.refreshing = true;
            } else {
                g.state = FetchState::Loading;
            }
        }
        let st = self.st.clone();
        let notify = notify.into_notify();
        std::thread::spawn(move || {
            let r = match f() {
                Ok(v) => FetchState::Ready(v),
                Err(e) => FetchState::Failed(format!("{e:#}")),
            };
            let mut g = st.lock().unwrap();
            g.state = r;
            g.refreshing = false;
            drop(g);
            notify.ping();
        });
    }

    /// Ustawia gotowe dane bez pobierania (tryb zrzutów ekranu).
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub fn set_ready(&self, v: T) {
        let mut g = self.st.lock().unwrap();
        g.state = FetchState::Ready(v);
        g.refreshing = false;
    }

    pub fn is_loading(&self) -> bool {
        let g = self.st.lock().unwrap();
        g.refreshing || matches!(g.state, FetchState::Loading)
    }

    pub fn is_idle(&self) -> bool {
        matches!(self.st.lock().unwrap().state, FetchState::Idle)
    }

    pub fn with<R>(&self, f: impl FnOnce(&FetchState<T>) -> R) -> R {
        f(&self.st.lock().unwrap().state)
    }

    /// Czyści dane – następne pobranie pokaże wskaźnik ładowania.
    pub fn reset(&self) {
        let mut g = self.st.lock().unwrap();
        g.state = FetchState::Idle;
        g.refreshing = false;
    }
}

#[cfg(test)]
mod fetch_tests {
    use super::*;

    fn wait(f: &Fetch<u32>) {
        for _ in 0..200 {
            if !f.is_loading() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("pobieranie nie zakończyło się");
    }

    #[test]
    fn refresh_keeps_previous_data_visible() {
        let ctx = Notify::none();
        let f: Fetch<u32> = Fetch::default();
        f.start(&ctx, || Ok(1));
        wait(&f);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        f.start(&ctx, move || {
            rx.recv().ok();
            Ok(2)
        });
        // w trakcie odświeżania nadal widać poprzednią wartość, nie „Loading”
        assert!(f.is_loading());
        assert!(f.with(|s| matches!(s, FetchState::Ready(1))));
        tx.send(()).unwrap();
        wait(&f);
        assert!(f.with(|s| matches!(s, FetchState::Ready(2))));
    }
}
