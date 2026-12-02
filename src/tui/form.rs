//! Prosty „formularz” w terminalu: każda zakładka buduje listę elementów, a ten moduł
//! zamienia ją na linie tekstu, pilnuje zaznaczenia i przewijania.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::screens::{Act, Field, Flag};

pub const CYAN: Color = Color::Cyan;
pub const MAGENTA: Color = Color::Magenta;
pub const YELLOW: Color = Color::Yellow;
pub const GREEN: Color = Color::Green;
pub const RED: Color = Color::Red;
pub const DIM: Color = Color::DarkGray;

/// Szerokość kolumny z etykietami pól.
const LABEL_W: usize = 44;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Normal,
    Primary,
    Danger,
}

pub enum Item {
    /// Nagłówek sekcji.
    Section(String),
    /// Zwykły tekst (zawijany), bez możliwości zaznaczenia.
    Text(Line<'static>),
    /// Pole tekstowe/liczbowe – Enter otwiera edycję.
    Field { label: String, value: String, field: Field, secret: bool },
    /// Pole wyboru.
    Toggle { label: String, on: bool, flag: Flag },
    /// Opcja „jedna z wielu”.
    Radio { label: String, on: bool, act: Act },
    /// Przycisk.
    Button { label: String, act: Act, kind: Btn, enabled: bool },
    /// Wiersz listy (np. kontener) – Enter wykonuje akcję (zwykle otwiera menu).
    Row { text: Line<'static>, act: Act },
}

impl Item {
    pub fn selectable(&self) -> bool {
        !matches!(self, Item::Section(_) | Item::Text(_))
    }
}

// ------------------------------------------------------------------ konstruktory

pub fn section(s: impl Into<String>) -> Item {
    Item::Section(s.into())
}
pub fn text(s: impl Into<String>) -> Item {
    Item::Text(Line::from(s.into()))
}
pub fn styled(s: impl Into<String>, color: Color) -> Item {
    Item::Text(Line::from(Span::styled(s.into(), Style::default().fg(color))))
}
pub fn hint(s: impl Into<String>) -> Item {
    Item::Text(Line::from(Span::styled(s.into(), Style::default().fg(DIM))))
}
pub fn warn(s: impl Into<String>) -> Item {
    Item::Text(Line::from(Span::styled(format!("! {}", s.into()), Style::default().fg(YELLOW))))
}
pub fn error(s: impl Into<String>) -> Item {
    Item::Text(Line::from(Span::styled(s.into(), Style::default().fg(RED))))
}
pub fn ok(s: impl Into<String>) -> Item {
    Item::Text(Line::from(Span::styled(s.into(), Style::default().fg(GREEN))))
}
pub fn blank() -> Item {
    Item::Text(Line::default())
}
pub fn field(label: &str, value: &str, f: Field) -> Item {
    Item::Field { label: label.into(), value: value.into(), field: f, secret: false }
}
pub fn secret(label: &str, value: &str, f: Field) -> Item {
    Item::Field { label: label.into(), value: value.into(), field: f, secret: true }
}
pub fn toggle(label: impl Into<String>, on: bool, flag: Flag) -> Item {
    Item::Toggle { label: label.into(), on, flag }
}
pub fn radio(label: impl Into<String>, on: bool, act: Act) -> Item {
    Item::Radio { label: label.into(), on, act }
}
pub fn button(label: &str, act: Act) -> Item {
    Item::Button { label: label.into(), act, kind: Btn::Normal, enabled: true }
}
pub fn primary(label: &str, act: Act, enabled: bool) -> Item {
    Item::Button { label: label.into(), act, kind: Btn::Primary, enabled }
}
pub fn danger(label: &str, act: Act, enabled: bool) -> Item {
    Item::Button { label: label.into(), act, kind: Btn::Danger, enabled }
}
pub fn row(text: Line<'static>, act: Act) -> Item {
    Item::Row { text, act }
}

// ------------------------------------------------------------------ renderowanie

/// Wynik renderowania: linie oraz numer linii, w której zaczyna się zaznaczony element.
pub struct Rendered {
    pub lines: Vec<Line<'static>>,
    pub sel_line: Option<usize>,
}

/// `sel` – indeks wśród elementów, które można zaznaczyć. `focus` – czy panel ma fokus.
pub fn render(items: &[Item], sel: usize, focus: bool, width: usize) -> Rendered {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut sel_line = None;
    let mut n = 0usize;
    for (i, it) in items.iter().enumerate() {
        let is_sel = it.selectable() && n == sel;
        if it.selectable() {
            n += 1;
        }
        if is_sel {
            sel_line = Some(lines.len());
        }
        let marker = if is_sel && focus { Span::styled("▶ ", Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD)) } else { Span::raw("  ") };
        let hl = |s: Style| if is_sel && focus { s.add_modifier(Modifier::REVERSED) } else if is_sel { s.add_modifier(Modifier::UNDERLINED) } else { s };
        match it {
            Item::Section(t) => {
                if i > 0 {
                    lines.push(Line::default());
                }
                let title = format!("── {} ", t.to_uppercase());
                let fill = width.saturating_sub(title.chars().count());
                lines.push(Line::from(vec![
                    Span::styled(title, Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD)),
                    Span::styled("─".repeat(fill.min(200)), Style::default().fg(DIM)),
                ]));
            }
            Item::Text(l) => {
                for w in wrap_line(l, width.saturating_sub(2)) {
                    let mut spans = vec![Span::raw("  ")];
                    spans.extend(w.spans);
                    lines.push(Line::from(spans));
                }
            }
            Item::Field { label, value, secret, .. } => {
                let shown = if value.is_empty() {
                    Span::styled("(puste)", hl(Style::default().fg(DIM)))
                } else if *secret {
                    Span::styled("•".repeat(value.chars().count().min(24)), hl(Style::default().fg(YELLOW)))
                } else {
                    let max = width.saturating_sub(LABEL_W + 4).max(8);
                    Span::styled(ellipsize(value, max), hl(Style::default().fg(CYAN)))
                };
                lines.push(Line::from(vec![marker, Span::raw(pad(label, LABEL_W)), shown]));
            }
            Item::Toggle { label, on, .. } => {
                let b = if *on { "[x] " } else { "[ ] " };
                let c = if *on { GREEN } else { DIM };
                lines.push(Line::from(vec![marker, Span::styled(b, hl(Style::default().fg(c))), Span::styled(label.clone(), hl(Style::default()))]));
            }
            Item::Radio { label, on, .. } => {
                let b = if *on { "(•) " } else { "( ) " };
                let c = if *on { CYAN } else { DIM };
                lines.push(Line::from(vec![marker, Span::styled(b, hl(Style::default().fg(c))), Span::styled(label.clone(), hl(Style::default()))]));
            }
            Item::Button { label, kind, enabled, .. } => {
                let st = if !enabled {
                    Style::default().fg(DIM)
                } else {
                    match kind {
                        Btn::Normal => Style::default().fg(Color::White),
                        Btn::Primary => Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                        Btn::Danger => Style::default().fg(RED).add_modifier(Modifier::BOLD),
                    }
                };
                lines.push(Line::from(vec![marker, Span::styled(format!("[ {} ]", label.to_uppercase()), hl(st))]));
            }
            Item::Row { text, .. } => {
                let mut spans = vec![marker];
                spans.extend(text.spans.iter().cloned().map(|s| {
                    let st = hl(s.style);
                    Span::styled(s.content, st)
                }));
                lines.push(Line::from(spans));
            }
        }
    }
    Rendered { lines, sel_line }
}

pub fn count_selectable(items: &[Item]) -> usize {
    items.iter().filter(|i| i.selectable()).count()
}

pub fn selected(items: &[Item], sel: usize) -> Option<&Item> {
    items.iter().filter(|i| i.selectable()).nth(sel)
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n + 2 >= w {
        format!("{}  ", ellipsize(s, w.saturating_sub(2)))
    } else {
        format!("{s} {}", "·".repeat(w - n - 2)) + " "
    }
}

pub fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Zawijanie linii po słowach z zachowaniem stylów fragmentów.
pub fn wrap_line(l: &Line<'static>, width: usize) -> Vec<Line<'static>> {
    let width = width.max(10);
    let total: usize = l.spans.iter().map(|s| s.content.chars().count()).sum();
    if total <= width {
        return vec![l.clone()];
    }
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut cur: Vec<Span<'static>> = Vec::new();
    let mut cur_w = 0usize;
    for span in &l.spans {
        let style = span.style;
        // słowa razem z następującą spacją
        let mut word = String::new();
        let mut words: Vec<String> = Vec::new();
        for ch in span.content.chars() {
            word.push(ch);
            if ch == ' ' {
                words.push(std::mem::take(&mut word));
            }
        }
        if !word.is_empty() {
            words.push(word);
        }
        for w in words {
            let wl = w.chars().count();
            if cur_w + wl.min(width) > width && cur_w > 0 {
                out.push(Line::from(std::mem::take(&mut cur)));
                cur_w = 0;
            }
            if wl > width {
                // bardzo długie „słowo” (np. URL) – tniemy na kawałki
                let chars: Vec<char> = w.chars().collect();
                for chunk in chars.chunks(width) {
                    if cur_w > 0 {
                        out.push(Line::from(std::mem::take(&mut cur)));
                    }
                    cur.push(Span::styled(chunk.iter().collect::<String>(), style));
                    cur_w = chunk.len();
                }
            } else {
                cur.push(Span::styled(w, style));
                cur_w += wl;
            }
        }
    }
    if !cur.is_empty() {
        out.push(Line::from(cur));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(l: &Line) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn wrap_keeps_all_text() {
        let l = Line::from("ala ma kota a kot ma ale i jeszcze bardzo długie_słowo_bez_spacji_xxxxxxxxxxxxxxxx koniec");
        let w = wrap_line(&l, 16);
        assert!(w.iter().all(|x| plain(x).chars().count() <= 16));
        let joined: String = w.iter().map(plain).collect();
        assert_eq!(joined, plain(&l));
    }

    #[test]
    fn selection_skips_text_items() {
        let items = vec![section("A"), text("x"), button("b1", Act::ConnTest), hint("y"), button("b2", Act::ConnForget)];
        assert_eq!(count_selectable(&items), 2);
        assert!(matches!(selected(&items, 1), Some(Item::Button { act: Act::ConnForget, .. })));
        let r = render(&items, 1, true, 60);
        let line = r.sel_line.unwrap();
        assert!(plain(&r.lines[line]).contains("B2"));
    }
}
