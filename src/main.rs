//! RPi5-PARRY – nagrywanie Raspberry Pi OS i zarządzanie domowym serwerem na Raspberry Pi 5.

mod config;
mod imager;
mod remote;
mod stack;
mod task;
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
mod terminal;
mod tui;
#[cfg(feature = "gui")]
mod ui;
mod util;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--helper-write") => {
            let Some(job) = args.get(2) else {
                eprintln!("użycie: rpi5-parry --helper-write <zadanie.json>");
                std::process::exit(2);
            };
            std::process::exit(imager::helper::helper_main(job));
        }
        Some("--list-os") => {
            let model = args.get(2).map(String::as_str).unwrap_or("pi5-64bit");
            match imager::oslist::fetch(model) {
                Ok(list) => {
                    for i in list {
                        println!("{:<55} {:<11} {:<18} {}", i.name, i.release_date, i.init_format.label(), i.url);
                    }
                }
                Err(e) => {
                    eprintln!("{e:#}");
                    std::process::exit(1);
                }
            }
        }
        Some("--list-disks") => match imager::devices::list_local() {
            Ok(d) => {
                for d in d {
                    let flag = if d.is_system { "SYSTEM (zablokowany)" } else if d.looks_removable() { "wymienny" } else { "" };
                    println!("{}  {}", d.label(), flag);
                }
            }
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        },
        Some("--version") => {
            println!("rpi5-parry {}", env!("CARGO_PKG_VERSION"));
        }
        Some("--help") | Some("-h") => {
            println!(
                "rpi5-parry – uruchom bez argumentów, aby otworzyć okno aplikacji\n\
                 (bez ekranu graficznego, np. w WSL lub przez SSH, startuje interfejs tekstowy).\n  \
                 --tui               interfejs tekstowy w terminalu\n  \
                 --gui               okno graficzne\n  \
                 --list-os [model]   lista obrazów (domyślnie pi5-64bit)\n  \
                 --list-disks        wykryte dyski i ich status"
            );
        }
        Some("--tui") => run_tui(),
        #[cfg(feature = "gui")]
        Some("--gui") => run_gui(),
        #[cfg(not(feature = "gui"))]
        Some("--gui") => {
            eprintln!("Ta wersja jest zbudowana bez okna graficznego (--no-default-features). Użyj --tui.");
            std::process::exit(2);
        }
        Some(other) if other.starts_with('-') => {
            eprintln!("Nieznana opcja: {other} (zobacz --help)");
            std::process::exit(2);
        }
        _ => {
            #[cfg(feature = "gui")]
            if has_display() {
                run_gui();
                return;
            }
            run_tui();
        }
    }
}

fn run_tui() {
    if let Err(e) = tui::run() {
        eprintln!("Błąd interfejsu tekstowego: {e:#}");
        std::process::exit(1);
    }
}

#[cfg(feature = "gui")]
fn run_gui() {
    if let Err(e) = ui::run() {
        eprintln!("Błąd interfejsu: {e}");
        eprintln!("Spróbuj interfejsu tekstowego: rpi5-parry --tui");
        std::process::exit(1);
    }
}

/// Czy jest dostępny ekran graficzny (X11 / Wayland, w WSL także WSLg).
#[cfg(feature = "gui")]
fn has_display() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty()))
}
