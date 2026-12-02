//! Zadania w tle (pobieranie, zapis obrazu, operacje SSH) z logiem i paskiem postępu.

use std::sync::{Arc, Mutex};
use eframe::egui;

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
    ctx: egui::Context,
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
        self.ctx.request_repaint();
    }

    pub fn progress(&self, frac: f32, label: impl Into<String>) {
        *self.progress.lock().unwrap() = Some((frac.clamp(0.0, 1.0), label.into()));
        self.ctx.request_repaint();
    }

    pub fn clear_progress(&self) {
        *self.progress.lock().unwrap() = None;
        self.ctx.request_repaint();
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
    pub fn spawn<F>(&mut self, ctx: &egui::Context, title: &str, f: F) -> bool
    where
        F: FnOnce(&TaskCtx) -> anyhow::Result<()> + Send + 'static,
    {
        if self.busy() {
            return false;
        }
        let tctx = TaskCtx {
            lines: Arc::new(Mutex::new(Vec::new())),
            progress: Arc::new(Mutex::new(None)),
            ctx: ctx.clone(),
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
            t2.ctx.request_repaint();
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
    st: Arc<Mutex<FetchState<T>>>,
}

impl<T> Default for Fetch<T> {
    fn default() -> Self {
        Self { st: Arc::new(Mutex::new(FetchState::Idle)) }
    }
}

impl<T: Send + 'static> Fetch<T> {
    pub fn start<F>(&self, ctx: &egui::Context, f: F)
    where
        F: FnOnce() -> anyhow::Result<T> + Send + 'static,
    {
        {
            let mut g = self.st.lock().unwrap();
            if matches!(*g, FetchState::Loading) {
                return;
            }
            *g = FetchState::Loading;
        }
        let st = self.st.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = match f() {
                Ok(v) => FetchState::Ready(v),
                Err(e) => FetchState::Failed(format!("{e:#}")),
            };
            *st.lock().unwrap() = r;
            ctx.request_repaint();
        });
    }

    pub fn is_loading(&self) -> bool {
        matches!(*self.st.lock().unwrap(), FetchState::Loading)
    }

    pub fn is_idle(&self) -> bool {
        matches!(*self.st.lock().unwrap(), FetchState::Idle)
    }

    pub fn with<R>(&self, f: impl FnOnce(&FetchState<T>) -> R) -> R {
        f(&self.st.lock().unwrap())
    }

    pub fn reset(&self) {
        *self.st.lock().unwrap() = FetchState::Idle;
    }
}
