//! Neonowe wykresy telemetrii (historia próbek z pulpitu).

use eframe::egui::{self, epaint::Mesh, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use std::collections::VecDeque;
use std::time::Instant;

use super::theme::{self, alpha, CYAN, DIM, INPUT, MAGENTA, TEXT};
use crate::remote::stats::Stats;

/// Odstęp między odczytami pulpitu (ms).
pub const POLL_MS: u64 = 500;
/// Liczba próbek w historii (co ~0,5 s → ok. 6 minut).
pub const CAP: usize = 720;

#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub cpu: Option<f32>,
    pub ram: Option<f32>,
    pub cpu_temp: Option<f32>,
    pub nvme_temp: Option<f32>,
    pub fan: Option<f32>,
    pub rx: Option<f32>,
    pub tx: Option<f32>,
    pub rd: Option<f32>,
    pub wr: Option<f32>,
}

struct Counters {
    at: Instant,
    rx: Option<u64>,
    tx: Option<u64>,
    rd: Option<u64>,
    wr: Option<u64>,
}

#[derive(Default)]
pub struct History {
    pub samples: VecDeque<Sample>,
    /// Łączna liczba próbek – przesuwa siatkę razem z danymi.
    pub total: u64,
    prev: Option<Counters>,
    last_at: Option<Instant>,
}

/// Przyrost licznika na sekundę (None przy resecie licznika lub braku danych).
fn rate(prev: Option<u64>, cur: Option<u64>, dt: f32) -> Option<f32> {
    match (prev, cur) {
        (Some(p), Some(c)) if c >= p && dt > 0.0 => Some((c - p) as f32 / dt),
        _ => None,
    }
}

impl History {
    /// Dodaje próbkę, jeśli to nowy odczyt (to samo `at` jest pomijane).
    pub fn push(&mut self, s: &Stats) {
        let Some(at) = s.at else { return };
        if self.last_at == Some(at) {
            return;
        }
        self.last_at = Some(at);
        let cur = Counters { at, rx: s.net_rx, tx: s.net_tx, rd: s.disk_rd, wr: s.disk_wr };
        let mut smp = Sample {
            cpu: Some(s.cpu_pct.clamp(0.0, 100.0)),
            ram: (s.mem_total_kb > 0)
                .then(|| s.mem_total_kb.saturating_sub(s.mem_avail_kb) as f32 * 100.0 / s.mem_total_kb as f32),
            cpu_temp: s.cpu_temp,
            nvme_temp: s.nvme_temp,
            fan: s.fan_pwm.map(|p| p as f32 * 100.0 / 255.0),
            ..Default::default()
        };
        if let Some(p) = &self.prev {
            let dt = cur.at.duration_since(p.at).as_secs_f32();
            smp.rx = rate(p.rx, cur.rx, dt);
            smp.tx = rate(p.tx, cur.tx, dt);
            smp.rd = rate(p.rd, cur.rd, dt);
            smp.wr = rate(p.wr, cur.wr, dt);
        }
        self.prev = Some(cur);
        self.samples.push_back(smp);
        self.total += 1;
        while self.samples.len() > CAP {
            self.samples.pop_front();
        }
    }

    pub fn series(&self, f: impl Fn(&Sample) -> Option<f32>) -> Vec<Option<f32>> {
        self.samples.iter().map(f).collect()
    }
}

pub struct Series {
    pub name: &'static str,
    pub color: Color32,
    pub values: Vec<Option<f32>>,
}

pub enum Scale {
    /// Stały zakres osi Y.
    Fixed(f32, f32),
    /// Od zera do okrągłej wartości (w jednostkach 1024: KiB/s, MiB/s) powyżej maksimum.
    AutoBytes { min_max: f32 },
}

pub struct Chart<'a> {
    pub title: &'a str,
    pub series: Vec<Series>,
    pub scale: Scale,
    pub fmt: &'a dyn Fn(f32) -> String,
    /// Linie progowe (wartość, kolor, opis).
    pub thresholds: Vec<(f32, Color32, &'a str)>,
    pub total: u64,
}

/// „Ładna” górna granica osi: 1, 2, 2.5, 5 × 10^n.
fn nice_ceil(v: f32) -> f32 {
    if v <= 0.0 {
        return 1.0;
    }
    let p = 10f32.powf(v.log10().floor());
    for m in [1.0, 2.0, 2.5, 5.0, 10.0] {
        if m * p >= v {
            return m * p;
        }
    }
    10.0 * p
}

/// Okrągła górna granica w jednostkach 1024 – podziałki 1/4 dają np. 0, 4, 8, 12, 16 KiB/s.
fn nice_ceil_bytes(v: f32) -> f32 {
    let mut unit = 1.0f32;
    while v / unit >= 1024.0 {
        unit *= 1024.0;
    }
    let x = v / unit;
    for m in [4.0, 8.0, 16.0, 20.0, 40.0, 80.0, 100.0, 200.0, 400.0, 800.0, 1024.0] {
        if m >= x {
            return m * unit;
        }
    }
    1024.0 * unit
}

fn y_range(c: &Chart) -> (f32, f32) {
    match c.scale {
        Scale::Fixed(a, b) => {
            // zakres rozszerza się, gdy dane go przekraczają (np. temperatura > 90°C)
            let max = c.series.iter().flat_map(|s| s.values.iter().flatten()).fold(b, |m, v| m.max(*v));
            (a, if max > b { nice_ceil(max) } else { b })
        }
        Scale::AutoBytes { min_max } => {
            let max = c.series.iter().flat_map(|s| s.values.iter().flatten()).fold(0.0f32, |m, v| m.max(*v));
            (0.0, nice_ceil_bytes((max * 1.15).max(min_max)))
        }
    }
}

pub fn show(ui: &mut egui::Ui, c: &Chart, height: f32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    let p = ui.painter_at(rect.expand(2.0));
    let mono = |s: f32| FontId::monospace(s);

    p.rect_filled(rect, 0.0, INPUT);
    p.rect_stroke(rect, 0.0, Stroke::new(1.0, alpha(CYAN, 55)), egui::StrokeKind::Inside);

    // nagłówek: tytuł + legenda z bieżącymi wartościami
    p.text(rect.left_top() + Vec2::new(10.0, 7.0), Align2::LEFT_TOP, format!("// {}", c.title.to_uppercase()), mono(11.5), MAGENTA);
    let mut x = rect.right() - 10.0;
    for s in c.series.iter().rev() {
        let cur = s.values.iter().rev().flatten().next().map(|v| (c.fmt)(*v)).unwrap_or_else(|| "—".into());
        let g = p.layout_no_wrap(format!("{} {}", s.name, cur), mono(11.0), s.color);
        x -= g.size().x;
        let pos = Pos2::new(x, rect.top() + 7.0);
        p.galley(pos, g, s.color);
        x -= 14.0;
        p.rect_filled(Rect::from_center_size(Pos2::new(x + 6.0, rect.top() + 14.0), Vec2::splat(7.0)), 0.0, s.color);
        x -= 10.0;
    }

    let (y0, y1) = y_range(c);
    let ticks: Vec<f32> = (0..=4).map(|k| y0 + (y1 - y0) * k as f32 / 4.0).collect();
    // miejsce na opisy osi Y dopasowane do najdłuższego opisu
    let label_w = ticks
        .iter()
        .map(|v| p.layout_no_wrap((c.fmt)(*v), mono(9.5), DIM).size().x)
        .fold(0.0, f32::max);
    let plot = Rect::from_min_max(rect.left_top() + Vec2::new(10.0, 28.0), rect.right_bottom() - Vec2::new(label_w + 14.0, 18.0));
    let to_y = |v: f32| plot.bottom() - ((v - y0) / (y1 - y0)).clamp(0.0, 1.0) * plot.height();
    let step_x = plot.width() / (CAP - 1) as f32;
    let n = c.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    // próbki dosunięte do prawej krawędzi – wykres „przewija się” w lewo
    let to_x = |i: usize| plot.right() - (n - 1 - i) as f32 * step_x;

    // siatka: poziome linie z opisami osi Y
    for (k, v) in ticks.iter().copied().enumerate() {
        let y = to_y(v);
        p.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], Stroke::new(1.0, alpha(CYAN, if k == 0 { 60 } else { 18 })));
        p.text(Pos2::new(plot.right() + 6.0, y), Align2::LEFT_CENTER, (c.fmt)(v), mono(9.5), DIM);
    }
    // pionowe linie co 30 s, przesuwane razem z danymi
    let every = 30_000 / POLL_MS;
    let shift = (c.total % every) as f32;
    let mut gx = plot.right() - shift * step_x;
    while gx >= plot.left() {
        p.line_segment([Pos2::new(gx, plot.top()), Pos2::new(gx, plot.bottom())], Stroke::new(1.0, alpha(CYAN, 12)));
        gx -= every as f32 * step_x;
    }
    let span_min = (CAP as f32 * POLL_MS as f32 / 60_000.0).round();
    p.text(Pos2::new(plot.left(), plot.bottom() + 3.0), Align2::LEFT_TOP, format!("-{span_min:.0} MIN"), mono(9.0), DIM);
    p.text(Pos2::new(plot.right(), plot.bottom() + 3.0), Align2::RIGHT_TOP, "TERAZ", mono(9.0), DIM);

    // progi (linia przerywana)
    for (v, col, label) in &c.thresholds {
        if *v <= y0 || *v >= y1 {
            continue;
        }
        let y = to_y(*v);
        p.extend(Shape::dashed_line(&[Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], Stroke::new(1.0, alpha(*col, 150)), 5.0, 4.0));
        p.text(Pos2::new(plot.left() + 4.0, y - 2.0), Align2::LEFT_BOTTOM, *label, mono(9.0), alpha(*col, 200));
    }

    if n == 0 || c.series.iter().all(|s| s.values.iter().all(Option::is_none)) {
        let t = if n < 2 { "ZBIERANIE DANYCH…" } else { "BRAK SYGNAŁU" };
        p.text(plot.center() + Vec2::new(2.0, 1.0), Align2::CENTER_CENTER, t, mono(13.0), alpha(MAGENTA, 160));
        p.text(plot.center(), Align2::CENTER_CENTER, t, mono(13.0), alpha(CYAN, 200));
    }

    for s in &c.series {
        // ciągłe odcinki (przerwy tam, gdzie brak danych)
        let mut runs: Vec<Vec<Pos2>> = vec![Vec::new()];
        for (i, v) in s.values.iter().enumerate() {
            match v {
                Some(v) => runs.last_mut().unwrap().push(Pos2::new(to_x(i), to_y(*v))),
                None => {
                    if !runs.last().unwrap().is_empty() {
                        runs.push(Vec::new());
                    }
                }
            }
        }
        for pts in runs.iter().filter(|r| !r.is_empty()) {
            if pts.len() >= 2 {
                // wypełnienie z gradientem w dół
                // jeden pas trójkątów ze wspólnymi wierzchołkami – bez szwów między odcinkami
                let mut mesh = Mesh::default();
                let top = alpha(s.color, 70);
                let bottom = alpha(s.color, 0);
                for pt in pts {
                    mesh.colored_vertex(*pt, top);
                    mesh.colored_vertex(Pos2::new(pt.x, plot.bottom()), bottom);
                }
                for k in 0..(pts.len() as u32 - 1) {
                    let (a, b, c, d) = (2 * k, 2 * k + 1, 2 * k + 2, 2 * k + 3);
                    mesh.add_triangle(a, b, d);
                    mesh.add_triangle(a, d, c);
                }
                p.add(Shape::mesh(mesh));
                // neonowa poświata: kilka warstw linii
                p.add(Shape::line(pts.clone(), Stroke::new(7.0, alpha(s.color, 22))));
                p.add(Shape::line(pts.clone(), Stroke::new(3.5, alpha(s.color, 60))));
                p.add(Shape::line(pts.clone(), Stroke::new(1.6, s.color)));
            }
        }
        // znacznik ostatniego punktu
        if let Some(last) = runs.iter().rev().find_map(|r| r.last()).copied()
            && (last.x - plot.right()).abs() < 1.0
        {
            p.circle_filled(last, 7.0, alpha(s.color, 40));
            p.circle_filled(last, 3.0, s.color);
        }
    }

    // celownik po najechaniu myszą
    // (pozycja kursora bez wymogu „bycia na wierzchu” – obszar przewijania też reaguje na mysz)
    let hover = if ui.rect_contains_pointer(rect) { ui.ctx().pointer_hover_pos() } else { None };
    if let Some(h) = hover
        && plot.expand(4.0).contains(h)
        && n > 0
    {
        let back = ((plot.right() - h.x) / step_x).round() as usize;
        if back < n {
            let i = n - 1 - back;
            let x = to_x(i);
            p.line_segment([Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())], Stroke::new(1.0, alpha(TEXT, 120)));
            let secs = (back as u64 * POLL_MS / 1000) as usize;
            let mut lines = vec![(if secs == 0 { "TERAZ".to_string() } else { format!("-{}:{:02}", secs / 60, secs % 60) }, DIM)];
            for s in &c.series {
                if let Some(v) = s.values.get(i).copied().flatten() {
                    p.circle_filled(Pos2::new(x, to_y(v)), 3.5, s.color);
                    lines.push((format!("{} {}", s.name, (c.fmt)(v)), s.color));
                }
            }
            let galleys: Vec<_> = lines.into_iter().map(|(t, col)| p.layout_no_wrap(t, mono(10.5), col)).collect();
            let bw = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 14.0;
            let bh = galleys.iter().map(|g| g.size().y).sum::<f32>() + 10.0;
            let bx = if x + 10.0 + bw > plot.right() { x - 10.0 - bw } else { x + 10.0 };
            let br = Rect::from_min_size(Pos2::new(bx, plot.top() + 4.0), Vec2::new(bw, bh));
            p.rect_filled(br, 0.0, alpha(theme::PANEL, 235));
            p.rect_stroke(br, 0.0, Stroke::new(1.0, alpha(CYAN, 120)), egui::StrokeKind::Inside);
            let mut y = br.top() + 5.0;
            for g in galleys {
                let h = g.size().y;
                p.galley(Pos2::new(br.left() + 7.0, y), g, TEXT);
                y += h;
            }
        }
    }

    theme::hud_corners(&p, rect, alpha(CYAN, 200), 8.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_ceil_values() {
        assert_eq!(nice_ceil(0.0), 1.0);
        assert_eq!(nice_ceil(7.0), 10.0);
        assert_eq!(nice_ceil(1800.0), 2000.0);
        assert_eq!(nice_ceil(230_000.0), 250_000.0);
        assert_eq!(nice_ceil_bytes(15.0 * 1024.0), 16.0 * 1024.0);
        assert_eq!(nice_ceil_bytes(3.0 * 1024.0 * 1024.0), 4.0 * 1024.0 * 1024.0);
        assert_eq!(nice_ceil_bytes(900.0), 1024.0);
    }

    #[test]
    fn history_computes_rates_and_skips_duplicates() {
        let t0 = Instant::now();
        let mut h = History::default();
        let s0 = Stats { at: Some(t0), net_rx: Some(1000), disk_wr: Some(0), mem_total_kb: 100, mem_avail_kb: 25, ..Default::default() };
        h.push(&s0);
        h.push(&s0); // ten sam odczyt – pomijany
        assert_eq!(h.samples.len(), 1);
        assert_eq!(h.samples[0].ram, Some(75.0));
        assert!(h.samples[0].rx.is_none());
        let s1 = Stats { at: Some(t0 + std::time::Duration::from_secs(2)), net_rx: Some(3000), disk_wr: Some(4096), ..Default::default() };
        h.push(&s1);
        assert_eq!(h.samples[1].rx, Some(1000.0));
        assert_eq!(h.samples[1].wr, Some(2048.0));
        // reset licznika (np. restart interfejsu) – brak wartości zamiast ujemnej
        let s2 = Stats { at: Some(t0 + std::time::Duration::from_secs(4)), net_rx: Some(10), ..Default::default() };
        h.push(&s2);
        assert!(h.samples[2].rx.is_none());
        for i in 0..CAP + 5 {
            h.push(&Stats { at: Some(t0 + std::time::Duration::from_secs(10 + i as u64)), ..Default::default() });
        }
        assert_eq!(h.samples.len(), CAP);
    }
}
