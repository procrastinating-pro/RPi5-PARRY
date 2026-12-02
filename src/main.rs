//! RPi5-PARRY – nagrywanie Raspberry Pi OS i zarządzanie domowym serwerem na Raspberry Pi 5.

mod config;
mod imager;
mod remote;
mod stack;
mod task;
mod terminal;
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
            println!("rpi5-parry – uruchom bez argumentów, aby otworzyć okno aplikacji.\n  --list-os [model]   lista obrazów (domyślnie pi5-64bit)\n  --list-disks        wykryte dyski i ich status");
        }
        _ => {
            if let Err(e) = ui::run() {
                eprintln!("Błąd interfejsu: {e}");
                std::process::exit(1);
            }
        }
    }
}
