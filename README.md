# RPi5-PARRY

**Jedna aplikacja z interfejsem graficznym** (Rust + egui, motyw cyberpunk) do postawienia domowego serwera na **Raspberry Pi 5 z NVMe HAT+**. Prowadzi przez całą drogę: od nagrania wybranej wersji Raspberry Pi OS na kartę lub dysk, przez instalację Dockera i usług **HomeLab & NAS**, po codzienne zarządzanie.

- **Nagrywanie systemu.** Aktualna lista obrazów pochodzi z oficjalnego repozytorium Raspberry Pi Imager: Trixie, Legacy Bookworm, Lite, Full, Ubuntu… Program sprawdza zapis (SHA-256 i odczyt kontrolny) i konfiguruje pierwsze uruchomienie: użytkownik, klucz SSH, statyczny IP, PCIe Gen 3, krzywa wentylatora.
- **Usługi HomeLab:** Pi-hole, Samba, Tailscale, Vaultwarden, Gitea + PostgreSQL, Caddy (lokalny HTTPS), Watchtower, izolacja Docker `userns-remap`.
- **Utrzymanie:**
  - pulpit z temperaturami CPU i NVMe, obciążeniem i stanem zasilania
  - listy blokowania Pi-hole (HaGeZi)
  - szyfrowany backup na dysk USB z przywracaniem
  - chłodzenie Active Cooler
  - zarządzanie kontenerami i deinstalacja
  - skaner sieci [NETRUNNER async-scanner](https://github.com/procrastinating-pro/netrunner-async-scanner) (TUI) instalowany na Pi i uruchamiany w terminalu przez SSH

Aplikacja działa na komputerze z Linuksem i zarządza Raspberry Pi przez SSH. Na Pi nie trzeba niczego uruchamiać ręcznie. Oprócz okna ma też **interfejs tekstowy (TUI)** z tymi samymi funkcjami: działa w zwykłym terminalu, przez SSH i w **WSL na Windowsie** (zobacz [Interfejs tekstowy (TUI) i Windows/WSL](#interfejs-tekstowy-tui-i-windowswsl)).

![Pulpit RPi5-PARRY: temperatury, obciążenie i wykresy telemetrii Raspberry Pi 5](docs/screenshots/03-pulpit.png)

## Zrzuty ekranu

| Nagrywanie systemu | HomeLab & NAS |
|---|---|
| ![Nagraj system](docs/screenshots/01-nagraj-system.png) | ![HomeLab & NAS](docs/screenshots/05-homelab.png) |
| **Listy Pi-hole** | **Backup** |
| ![Listy Pi-hole](docs/screenshots/06-pihole.png) | ![Backup](docs/screenshots/07-backup.png) |
| **Chłodzenie** | **Deinstalacja** |
| ![Chłodzenie](docs/screenshots/08-chlodzenie.png) | ![Deinstalacja](docs/screenshots/11-deinstalacja.png) |

## Szybki start

**Wymagania na komputerze:** Linux, [Rust](https://rustup.rs) (do zbudowania), `ssh`, `openssl`, `lsblk`, `mount` oraz polkit (`pkexec`) do zapisu na nośnik.

```bash
git clone https://github.com/procrastinating-pro/RPi5-PARRY.git
cd RPi5-PARRY
cargo build --release
./target/release/rpi5-parry
```

Dodatkowe polecenia w terminalu:

```bash
./target/release/rpi5-parry --list-os pi5-64bit   # dostępne obrazy systemu
./target/release/rpi5-parry --list-disks          # wykryte dyski (systemowe są zablokowane)
```

Bez ekranu graficznego (brak `DISPLAY`/`WAYLAND_DISPLAY`) program sam uruchamia interfejs tekstowy. Wymusisz go flagą `--tui`, a okno flagą `--gui`.

Klucz SSH jest wymagany, bo zarządzanie odbywa się wyłącznie kluczem. Jeśli go nie masz, wygeneruj go przed pierwszym nagraniem:

```bash
ssh-keygen -t ed25519
```

## Interfejs tekstowy (TUI) i Windows/WSL

```bash
./target/release/rpi5-parry --tui
```

TUI ma te same zakładki i akcje co okno i korzysta z tego samego pliku ustawień (`~/.config/rpi5-parry/config.json`). Obsługujesz go wyłącznie klawiaturą:

| Klawisz | Działanie |
|---|---|
| `Tab` | przełączanie między menu a treścią zakładki |
| `↑` `↓` (`j` `k`) | wybór zakładki lub elementu; w menu `1`–`9`, `0` skacze do zakładki |
| `Enter` / `Spacja` | edycja pola, zaznaczenie, wykonanie przycisku, menu wyboru (np. akcje kontenera) |
| `Esc` / `←` | powrót do menu, zamknięcie okienka |
| `PgUp` `PgDn` `End` | przewijanie logu zadania; `L` pokazuje log na całym ekranie |
| `S` | zapis logu do `~/.cache/rpi5-parry/ostatnie-zadanie.log` |
| `?` | pomoc; `Q` lub `Ctrl+C` zamyka program |

Różnice względem okna:

- **Skaner sieci** otwiera się w tym samym terminalu (`ssh -t`). Po wyjściu ze skanera klawiszem `q` wracasz do TUI.
- **Nagrywanie obrazu** prosi o hasło `sudo` w terminalu, a nie w oknie polkit. Przez cały czas trwania zadania hasło jest odświeżane, więc długie pobieranie obrazu go nie unieważni.

### Awaryjnie: tylko Windows

Gdy pod ręką jest tylko komputer z Windowsem, Pi obsłużysz z WSL (Windows 10 2004+ lub Windows 11).

1. W PowerShellu jako administrator: `wsl --install -d Ubuntu`, potem restart i założenie użytkownika w Ubuntu.
2. W Ubuntu (WSL):

   ```bash
   sudo apt update && sudo apt install -y build-essential git openssh-client openssl util-linux
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # instalacja Rusta
   source ~/.cargo/env
   git clone https://github.com/procrastinating-pro/RPi5-PARRY.git && cd RPi5-PARRY
   cargo build --release --no-default-features    # sam TUI: szybciej, bez bibliotek okienkowych
   ./target/release/rpi5-parry
   ```

3. **Klucz SSH.** Jeśli masz kopię starego klucza (np. z pendrive’a albo menedżera haseł), skopiuj ją do `~/.ssh/` w WSL i ustaw uprawnienia: `chmod 600 ~/.ssh/id_ed25519`. Klucz z Windowsa znajdziesz w `/mnt/c/Users/<użytkownik>/.ssh/`. Jeśli kopii nie masz, wygeneruj nowy klucz (`ssh-keygen -t ed25519`) i dopisz `~/.ssh/id_ed25519.pub` do `~/.ssh/authorized_keys` na Pi. Możesz to zrobić hasłem, jeśli przy nagrywaniu zostawiono logowanie hasłem: `ssh-copy-id <użytkownik>@<IP-Pi>`. Inna droga: włóż kartę lub dysk Pi do czytnika i dopisz klucz ręcznie.
4. W zakładce **Połączenie** wpisz adres Pi i kliknij **Testuj połączenie**. WSL korzysta z sieci Windowsa, więc Pi w LAN jest osiągalne bez dodatkowej konfiguracji.

**Nagrywanie karty z WSL** wymaga przekazania czytnika USB do Linuksa przez [usbipd-win](https://github.com/dorssel/usbipd-win). W PowerShellu jako administrator: `winget install usbipd`, potem `usbipd list` i `usbipd bind --busid <ID>`, na końcu `usbipd attach --wsl --busid <ID>`. Następnie w zakładce **Nagraj system** wybierz **Odśwież**. Wbudowane czytniki kart w laptopach (PCIe/SDIO) zwykle nie dadzą się przekazać. Wtedy nagraj kartę oficjalnym Raspberry Pi Imagerem dla Windows, a resztę zrób z WSL.

Na Windows 11 z WSLg działa też okno graficzne: zbuduj program bez `--no-default-features` i uruchom go z `--gui`.

## Krok po kroku

| # | Zakładka | Co robisz |
|---|---|---|
| 01 | **Nagraj system** | Wybierz model i wersję systemu, nośnik (karta SD lub NVMe w adapterze USB) i ustawienia pierwszego uruchomienia, potem kliknij **Nagraj obraz**. Zapis wymaga potwierdzenia nazwą urządzenia i hasłem administratora (polkit). |
| 02 | **Połączenie** | Adres i użytkownik ustawią się po nagraniu. Włóż nośnik do Pi, odczekaj 1–3 minuty i kliknij **Testuj połączenie**. Po ponownym nagraniu systemu użyj **Zapomnij klucz hosta**. |
| 03 | **Pulpit** | Na żywo: temperatury CPU i NVMe, wentylator, RAM, dyski, dławienie i niedobory zasilania. Stąd zaktualizujesz, zrestartujesz i wyłączysz Pi. |
| 04 | **Docker** | Instaluje Docker Engine + Compose v2, rotację logów, `fstrim` i opcjonalne nocne aktualizacje systemu. |
| 05 | **HomeLab & NAS** | Wybierz usługi, podaj hasła, kliknij **Wdróż na Pi**. **Podgląd docker-compose.yml** pokazuje, co zostanie wygenerowane. |
| 06 | **Listy Pi-hole** | Dodaje zestawy HaGeZi (Multi PRO, PRO++, Ultimate, TIF) lub własne listy. Pozwala włączać i wyłączać listy już dodane. |
| 07 | **Backup** | Formatuje dysk USB (ext4 + `/etc/fstab` z `nofail`), ustawia nocny backup i hasło szyfrowania, uruchamia backup ręcznie i przywraca wybraną migawkę. |
| 08 | **Chłodzenie** | Krzywa Active Cooler pod radiator NVMe, opcjonalny strażnik temperatury NVMe, diagnostyka wentylatora. |
| 09 | **Kontenery** | Stan wszystkich kontenerów, start / stop / restart, ostatnie 300 linii logów. |
| 10 | **Skaner sieci** | Kompiluje i instaluje na Pi skaner NETRUNNER (urządzenia w LAN, porty, producenci, ostrzeżenia, ewidencja, porównania skanów). **Otwórz skaner w terminalu** uruchamia jego TUI przez `ssh -t`. Domyślnie instalowany jest przypięty commit (zawsze ten sam kod); wpisanie `main` instaluje najnowszą wersję. Raporty zostają na Pi w `~/netrunner/reports`. |
| 11 | **Deinstalacja** | Usuwa tylko to, co zainstalował program. Pliki NAS są usuwane wyłącznie po wpisaniu `USUN_DANE`. |

## Po wdrożeniu HomeLab

### Lokalny HTTPS (Caddy): jednorazowa instalacja certyfikatu CA

Caddy wystawia certyfikaty dla domen `.home` z lokalnego urzędu certyfikacji (`tls internal`). W zakładce **HomeLab & NAS** kliknij **Pobierz certyfikat CA**. Plik `~/homelab-root-ca.crt` trafi na Twój komputer, a jego kopia jest też na udziale Samba. Dodaj go raz do zaufanych na każdym urządzeniu:

- **Ubuntu / Debian:** `sudo cp homelab-root-ca.crt /usr/local/share/ca-certificates/ && sudo update-ca-certificates`. W Chrome i Firefox dodatkowo: Ustawienia → Certyfikaty → Urzędy certyfikacji → Importuj.
- **Windows:** dwuklik na pliku → *Zainstaluj certyfikat* → *Komputer lokalny* → **Zaufane główne urzędy certyfikacji**.
- **Android:** *Ustawienia → Zabezpieczenia → Szyfrowanie i dane logowania → Zainstaluj certyfikat → Certyfikat CA*.
- **iOS:** zainstaluj profil w *Ustawienia → Ogólne → VPN i zarządzanie urządzeniami*, potem włącz pełne zaufanie w *Ogólne → To urządzenie → Ustawienia zaufania certyfikatom*.

### DNS na routerze

Aby Pi-hole i domeny `.home` działały na wszystkich urządzeniach w domu, w ustawieniach **LAN / DHCP** routera:

1. Jako **Primary DNS** wpisz IP Raspberry Pi (domyślnie `192.168.1.250`).
2. **Secondary DNS** zostaw puste. Jeśli router wymaga wartości, wpisz ponownie IP Pi albo nieużywany adres z podsieci. Nie wpisuj `1.1.1.1` ani `8.8.8.8`, bo wtedy część zapytań ominie Pi-hole.
3. Odnów połączenie na urządzeniach.

Lokalne domeny (domyślnie `pihole.home rpi.home vault.home git.home`) zmienisz w zakładce **HomeLab & NAS** w polu *Lokalne domeny*, a potem wdróż ponownie. Używaj końcówek `.home`, `.lan` lub `.internal`, a nie `.local`, która jest zarezerwowana dla mDNS.

### Tailscale (dostęp spoza domu i Pi-hole na LTE/5G)

Klucz *Auth Key* wygenerujesz w [panelu Tailscale](https://login.tailscale.com/admin/settings/keys). Po wdrożeniu, w panelu **login.tailscale.com/admin**:

1. **Machines** → menu `...` przy Raspberry Pi → **Edit route settings** → zatwierdź `192.168.1.0/24` i `172.28.0.0/24`. W tym samym menu kliknij **Disable key expiry**.
2. **DNS** → **Add nameserver → Custom** → `172.28.0.10` (Pi-hole w sieci Dockera) → włącz **Override DNS servers**.
3. Na telefonie zainstaluj aplikację Tailscale i wyłącz *Prywatny DNS* w Androidzie. Potem sprawdź na danych komórkowych `https://pihole.home/admin`.

Dzięki temu na LTE/5G wszystkie zapytania DNS przechodzą przez Pi-hole, a pozostały ruch idzie bezpośrednio przez sieć komórkową. Na routerze nie trzeba otwierać żadnych portów.

## Dostęp do usług

Przy domyślnym IP `192.168.1.250` i włączonym Caddy (porty WWW w LAN są wtedy zamknięte):

| Usługa | Adres | Uwagi |
|---|---|---|
| **Pi-hole** | `https://pihole.home/admin` | DNS na porcie 53, w Tailscale `172.28.0.10` |
| **Vaultwarden** | `https://vault.home` | Po założeniu konta wyłącz rejestrację w aplikacji i wdróż ponownie |
| **Gitea** | `https://git.home`, SSH port `2222` | Konfiguracja i konto administratora z zakładki HomeLab (bez kreatora instalacji) |
| **Samba** | `smb://rpi.home/DyskNAS`, Windows: `\\rpi.home\DyskNAS` | Login i hasło z zakładki HomeLab |
| **Tailscale** | — | Stan: `docker exec tailscale tailscale status` |

Bez Caddy panele są dostępne pod `http://<IP>:<port>` (porty ustawiasz w aplikacji).

## Harmonogram nocny na Pi

| Godzina | Zadanie | Log |
|---|---|---|
| 03:00 | Backup na dysk USB | `/var/log/homelab-backup.log` |
| 03:30 | Aktualizacja list Pi-hole (`pihole -g`) | — |
| 04:00 | Watchtower: aktualizacja kontenerów | `docker logs watchtower` |
| 05:00 | Aktualizacja systemu (opcjonalnie) | `/var/log/auto-update.log` |

## Backup

- **Lustro plików NAS.** `rsync` kopiuje 1:1 do `<dysk>/homelab-backup/nas-mirror`. Usunięte i nadpisane pliki trafiają do `nas-deleted-history/<data>/` na wybraną liczbę dni (domyślnie 14).
- **Migawki usług, szyfrowane AES-256.** Zawierają spójną kopię bazy Vaultwarden, `pg_dump` bazy Gitei z repozytoriami, Pi-hole, Caddy (z kluczem lokalnego CA) i `docker-compose.yml`.
- **Odłączony dysk.** Jeśli dysk USB jest odłączony, backup jest pomijany (z wpisem w logu), żeby nie zapełnić dysku systemowego.
- **Przywracanie.** Odbywa się w aplikacji: wszystko, tylko usługi, pojedyncza usługa albo same pliki NAS. Pliki NAS nie wymagają hasła.
- **Kopia poza domem.** To kopia na dysku obok serwera. Dla pełnej reguły 3-2-1 trzymaj dodatkowo kopię poza domem.

Ręcznie na Pi: `sudo /usr/local/sbin/homelab-backup.sh && tail -n 20 /var/log/homelab-backup.log`.

## Jak to działa (bezpieczeństwo aplikacji)

- **Zapis obrazu z uprawnieniami roota.** Aplikacja działa jako zwykły użytkownik. Do zapisu ta sama binarka uruchamia się przez `pkexec` w trybie pomocnika. Pomocnik ponownie sprawdza, czy cel nie jest dyskiem systemowym, i otwiera urządzenie na wyłączność (`O_EXCL`).
- **Personalizacja pierwszego uruchomienia.**
  - Raspberry Pi OS Trixie+ (cloud-init) dostaje `user-data`/`meta-data` z plikiem NetworkManagera.
  - Legacy Bookworm dostaje `userconf.txt` i pliki w rootfs.
  - Obrazy firm trzecich (Armbian, DietPi…) nagrywane są bez personalizacji.
- **SSH.** Używany jest systemowy klient `ssh` (klucze, agent, `~/.ssh/config`) ze współdzielonym połączeniem. Skrypty trafiają na Pi przez stdin, więc hasła nie pojawiają się w liście procesów. Na Pi wymagane jest sudo bez hasła, które jest domyślne w Raspberry Pi OS.
- **docker-compose.yml** powstaje z typowanego modelu: hasła ze znakami `$`, `'`, `"` trafiają do kontenerów dosłownie. Konfiguracja `/etc/docker/daemon.json` jest scalana, a nie nadpisywana.
- **Ustawienia** zapisywane są w `~/.config/rpi5-parry/config.json` z uprawnieniami `0600`. Plik zawiera hasła usług potrzebne przy ponownym wdrożeniu. Hasła użytkownika Pi i backupu nie są zapisywane.

## O ile spada ryzyko udanego ataku?

Względem standardowej sieci domowej (router z przekierowanymi portami i DNS operatora):

| Wektor ataku | Spadek ryzyka | Co go blokuje |
|---|---|---|
| **Botnety i skanery z internetu (WAN → LAN)** | **~99,9%** | **Tailscale:** 0 otwartych portów na routerze, serwer niewidoczny dla skanerów (Shodan). |
| **Malware, phishing i serwery C2** | **~70–95%** | **Pi-hole (HaGeZi + TIF) + DNS w Tailscale:** blokada złośliwych domen w domowym Wi-Fi i na LTE/5G. |
| **Fałszywe Wi-Fi / Evil Portal** | **~99%** | **Vaultwarden + własne LTE/5G:** menedżer haseł nie uzupełni hasła na podstawionej domenie. |
| **Podsłuch haseł w sieci lokalnej (MITM)** | **~95–99%** | **Caddy (`tls internal`):** szyfrowany dostęp do paneli `*.home`, zamknięte porty HTTP w LAN. |
| **Znane luki w aplikacjach (CVE)** | **~80–90%** | **Watchtower (04:00) + aktualizacje systemu (05:00):** okno podatności skrócone do maks. 24 h. |
| **Ransomware / przypadkowe skasowanie plików** | **Wysoka ochrona** | **Nocny backup:** lustro NAS z historią usuniętych plików i szyfrowane migawki baz. |
| **Eskalacja uprawnień z kontenera** | **Wysoka izolacja** | **Docker `userns-remap` + sieć `bridge`:** kontenery nie działają jako prawdziwy `root` hosta. |

## Szacowane oszczędności (ROI)

Zestaw ogranicza stałe opłaty za subskrypcje o ok. **620–970 PLN rocznie** w domu. W mikrofirmie (3–10 stanowisk) zastępuje komercyjne DNS Security / VPN / chmurę warte **1 500–5 500+ PLN rocznie**.

| Usługa w domu | Komercyjny odpowiednik | Zestaw na RPi 5 | Roczna oszczędność |
|---|---|---|---|
| **Chmura na pliki i zdjęcia (2 TB)** | Google One / iCloud+ (~47–50 PLN/mies.) | **Samba NAS** (0 PLN) | **560–600 PLN** |
| **Menedżer haseł** | Bitwarden Premium / 1Password (~50–240 PLN/rok) | **Vaultwarden** (0 PLN) | **50–240 PLN** |
| **Ochrona DNS i zdalny dostęp** | NextDNS Pro / AdGuard / płatny VPN (~80–200 PLN/rok) | **Pi-hole + Tailscale** (darmowy do 100 urządzeń) | **80–200 PLN** |
| **Energia elektryczna (24/7)** | 0 PLN (w chmurze) | **RPi 5** (~6–7 W ≈ 60 kWh/rok) | **−70 PLN** *(koszt)* |
| **RAZEM** | **~690–1 040 PLN / rok** | **~70 PLN / rok** | **~620–970 PLN / rok** |

- **Zwrot sprzętu** (RPi 5, M.2 HAT+, NVMe 1–2 TB, Active Cooler, zasilacz 27 W ≈ **1 350–1 600 PLN**): **1,5–2 lata**.
- **Dodatkowa oszczędność na prądzie.** Jeśli RPi 5 zastępuje starszy serwer lub PC x86 działający 24/7 (~50 W), oszczędzasz dodatkowo ok. **430 PLN rocznie**.
- **W mikrofirmie** pojedynczy skuteczny phishing zakończony ransomware na udziałach sieciowych to zwykle **15 000–50 000+ PLN strat**. Koszt sprzętu zwraca się przy zablokowaniu **jednego** incydentu.

## Sprzęt

- **Płyta:** Raspberry Pi 5
- **Adapter PCIe:** Raspberry Pi M.2 HAT+
- **Dysk systemowy i NAS:** Raspberry Pi SSD (NVMe PCIe Gen 3) z radiatorami
- **Dysk backupowy (opcjonalnie):** zewnętrzny SSD/HDD USB 3.0, formatowany przez aplikację
- **Chłodzenie:** Raspberry Pi Active Cooler, sterowany krzywą pod radiator NVMe i strażnikiem temperatury dysku
- **Zasilanie:** oficjalny zasilacz Raspberry Pi 27 W USB-C PD (5,1 V / 5 A)
- **Obudowa:** podwyższona obudowa drukowana w 3D (`rpi5_nvme_case.scad`, OpenSCAD), z miejscem na M.2 HAT+, wysokie radiatory NVMe, nakładką z logo (*Badge*) i nóżkami z TPU

### Opcjonalnie: Radxa Penta SATA HAT zamiast M.2 HAT+

Do złącza PCIe można podłączyć **Radxa Penta SATA HAT**. Aplikacja działa bez zmian: wystarczy wskazać punkt montowania macierzy jako *Katalog plików NAS* w zakładce HomeLab.

- **Do 5 dysków SATA** (4× SATA + 1× eSATA): archiwum wideo, kopie wszystkich komputerów, własna chmura.
- **RAID 1 / 5 / 10** (`mdadm`, Btrfs lub ZFS): awaria jednego dysku nie zatrzymuje usług.
- **Migawki tylko do odczytu** (Btrfs/ZFS) jako dodatkowa ochrona przed ransomware na udziale Samba.
- **Wspólne zasilanie 12 V DC** dla Pi i dysków.
- **Pamiętaj:**
  - system startuje wtedy z microSD albo SSD na USB 3.0
  - strażnik temperatury NVMe nie jest potrzebny, wybierz w zakładce Chłodzenie *Tylko krzywa* lub *Domyślne*
  - potrzebna jest inna obudowa niż `rpi5_nvme_case.scad`

## Zawartość repozytorium

| Ścieżka | Opis |
|---|---|
| **`src/`** | Kod aplikacji (Rust): `imager/` (nagrywanie), `remote/` (SSH), `stack/` (usługi na Pi), `ui/` (okno, egui), `tui/` (interfejs tekstowy, ratatui). |
| **`docs/screenshots/`** | Zrzuty ekranu interfejsu do README. |
| **`assets/homelab-backup.sh`** | Skrypt backupu instalowany przez aplikację na Pi. |
| **`Cargo.toml`**, **`Cargo.lock`** | Definicja projektu i zależności. |
| **`rpi5_nvme_case.scad`** | Parametryczny model 3D obudowy (OpenSCAD). Tryb wydruku ustawiasz zmienną `render_mode` (`all`, `both`, `bottom`, `top`, `badge`, `feet`, `assembled`). |
| **`flipper_rpi_monitor/`** | Podgląd statystyk Pi na **Flipper Zero** przez Bluetooth LE (opis niżej). |
| **`LICENSE.md`** | Licencja MIT. |

### Flipper Zero: monitor Raspberry Pi

Flipper wyświetla CPU, temperatury CPU i NVMe, RAM, zajętość dysku, obciążenie i czas pracy Pi.

- **`flipper/`:** aplikacja FAP (`rpi_monitor.c`, `application.fam`). Zbuduj ją za pomocą [ufbt](https://github.com/flipperdevices/flipperzero-ufbt) i uruchom na Flipperze.
- **`rpi/rpi_ble_sender.py`:** nadajnik na Pi (Python 3.10+, `bleak`, `psutil`). Uruchom go z `--scan`, aby znaleźć Flippera, a potem z `--address <MAC>`.
- **`rpi/install_service.py`:** to skrypt **Bash** (mimo rozszerzenia), który instaluje nadajnik jako usługę systemd: `bash install_service.py <MAC> <ścieżka_do_rpi_ble_sender.py>`. Domyślnie oczekuje środowiska Pythona w `~/rpisender/venv`. Sprawdź tę ścieżkę przed uruchomieniem.

## Diagnostyka na Pi

Większość informacji jest dostępna w zakładkach **Pulpit**, **Kontenery** i **Chłodzenie → Diagnostyka wentylatora**. Przydatne polecenia na Pi:

```bash
tail -n 50 /var/log/auto-update.log            # nocna aktualizacja systemu
tail -n 30 /var/log/apt/history.log            # zaktualizowane pakiety
docker logs watchtower                          # aktualizacje kontenerów
docker inspect --format='{{.Name}} -> {{.Created}}' $(docker ps -aq)
vcgencmd get_throttled                          # 0x0 = brak problemów z zasilaniem/temperaturą
```

## Rozwój

```bash
cargo test     # generatory compose / cloud-init, parsery, składnia skryptów bash, renderowanie TUI
cargo clippy
cargo build --no-default-features   # wariant bez okna (sam TUI)
```

Zrzuty ekranu do README tworzy tryb demonstracyjny: przykładowe dane, bez łączenia z Pi i bez zapisu Twojej konfiguracji. Aplikacja sama przechodzi przez zakładki, zapisuje pliki PPM i się zamyka:

```bash
RPI5_PARRY_SCREENSHOTS=/tmp/shots ./target/release/rpi5-parry
for f in /tmp/shots/*.ppm; do convert "$f" "docs/screenshots/$(basename "${f%.ppm}").png"; done
```

## Licencja

MIT – zobacz [LICENSE.md](LICENSE.md).
