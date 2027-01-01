# Loop4Win (port w Rust)

**Języki:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | **Polski** | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Windowsowy port [MrKai77/Loop](https://github.com/MrKai77/Loop) napisany w Rust.
Zarządzanie oknami z klasą: przytrzymaj klawisz wyzwalacza, poruszaj myszą, ułóż okna.
**Repozytorium:** <https://github.com/exrun/Loop4Win> · **Wydania:** <https://github.com/exrun/Loop4Win/releases>

> **Atrybucja upstream / kod źródłowy GPL.** Loop4Win jest niezależną reimplementacją
> [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0) dla Windows; nie współdzieli
> kodu z oryginałem napisanym w Swift. Upstream jest udostępniany na licencji GPL-3.0, a ten port
> również jest wydawany na licencji **GPL-3.0-only** (zobacz `LICENSE`). Odpowiedni kod źródłowy
> każdego wydania znajduje się w repozytorium, w którym publikowany jest ten README.

## Funkcje

- **Menu radialne + akcje okien** — przytrzymaj klawisz wyzwalacza (domyślnie `RAlt`), poruszaj myszą
  w danym kierunku lub do zapisanego slotu radialnego i puść: połówki, ćwiartki, tercje,
  maksymalizacja, wyśrodkowanie, zmiana rozmiaru/przełączanie, własne ramki, schowek (stash),
  poprzedni/następny ekran i wiele więcej.
- **Nakładka podglądu** — płaska, półprzezroczysta karta podglądu z jednolitym obramowaniem w kolorze
  akcentu, ustawieniami wypełnienia (padding), promienia zaokrąglenia i obramowania, obsługująca
  wiele monitorów i DPI na monitor.
- **Skróty klawiszowe, gesty i automatyzacja** — konfigurowalne skróty klawiszowe, gesty na pasku
  tytułu, tryb cyklu, schemat URL `loop://`, API automatyzacji przez nazwany potok (named pipe) oraz
  CLI (`loop.exe`).
- **Interfejs ustawień** — płaskie, odświeżone wizualnie okno ustawień z ośmioma kartami i
  natychmiastowym zapisem (`%APPDATA%\Loop4Win\settings.json`), znak orbity Loop i ikony nawigacji
  SVG, pogrupowane karty, podglądy na żywo menu radialnego i podglądu, jasny/ciemny motyw Windows,
  walidacja i ostrzeżenia oraz kreator pierwszego uruchomienia. Języki interfejsu: zgodnie z Windows
  lub jeden z 14 języków w Ustawienia → Informacje (ustawienie `language`; chiński
  uproszczony/tradycyjny i angielski w pełni sprawdzone ręcznie; pozostałe tabele pochodzą z macOS).
- **Konfigurowalny kolor akcentu** — `accentColorMode` podąża za kolorem akcentu personalizacji
  Windows (`system`) albo używa jednego z 7 jednolitych kolorów niestandardowych
  (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`); steruje kontrolkami,
  zaznaczonymi sektorami, obramowaniem podglądu, podglądami na żywo i ikoną Loop w czasie działania.
- **Płaskie nakładki** — czysty, neutralny pierścień radialny z separatorami segmentów, zaznaczony
  sektor w jednolitym kolorze akcentu, geometryczne glify akcji dla każdej akcji i płaski dysk
  centralny; karta podglądu z jednolitym obramowaniem w kolorze akcentu i płaskim wypełnieniem; bez
  rozmycia, ciężkich cieni ani gradientów. Suwaki promienia zaokrąglenia i grubości oraz tryb
  wysokiego kontrastu nadal działają.
- **Ikona w zasobniku, autostart, schowek okien (stash), przyciąganie okien**, konfigurowalne
  opóźnienie wyzwalacza, wykluczone aplikacje i więcej — pełny model `settings.json` aplikacji
  upstream.
- **Samodzielna aktualizacja bez podniesienia uprawnień** — sprawdzanie GitHub Releases
  (`updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`), weryfikacja `sha256:` i
  stopniowe samozastępowanie w `%APPDATA%\Loop4Win\updates` (bez pomocnika administratora).

## Instalacja (instalator exe lub archiwum wydania)

Pobierz `Loop4WinSetup-<version>.exe` lub `Loop4Win-<version>.zip` ze [strony wydań](https://github.com/exrun/Loop4Win/releases) i wykonaj jedną z opcji:

1. Uruchom `Loop4WinSetup-<version>.exe` — jednoplikowy instalator GUI. Instaluje do
   `%LOCALAPPDATA%\Programs\Loop4Win` (tworzony automatycznie; `<user>` to zawsze bieżące konto),
   tworzy skrót w menu Start i pozwala wybrać opcje PATH, `loop://` oraz uruchomienia po instalacji.
2. Rozpakuj `Loop4Win-<version>.zip` i uruchom:

```powershell
pwsh -NoProfile -File install.ps1                    # instaluje do %LOCALAPPDATA%\Programs\Loop4Win + skrót w menu Start
pwsh -NoProfile -File install.ps1 -AddToPath         # dodaje też %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) do PATH użytkownika
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # rejestruje także adresy URL loop://
```

Układ po instalacji:

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            dzienne pliki loop*.log
%APPDATA%\Loop4Win\updates\         przygotowane samoaktualizacje
```

Instalator ustawia oba drzewa katalogów na poziom integralności Medium (z dziedziczeniem), dzięki
czemu program może zawsze zapisać konfigurację na dowolnym koncie Windows; istniejące pliki
`settings.json` nigdy nie są nadpisywane. `Loop4Win.exe` to aplikacja podsystemu GUI: jej
uruchomienie **nie otwiera okna konsoli**. Zwykłe uruchomienie startuje demona w tle (ikona w
zasobniku + klawisz wyzwalacza); `--settings` otwiera okno ustawień; skrót w menu Start przekazuje
`--settings`. Zakończenie z menu zasobnika zatrzymuje demona działającego w tle.

Odinstalowanie z `%LOCALAPPDATA%\Programs\Loop4Win` (lub z okna Windows „Zainstalowane aplikacje”):

```powershell
pwsh -NoProfile -File uninstall.ps1          # usuwa program, skrót, wpis PATH, loop://, autostart; zachowuje %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # usuwa także ustawienia/stan/logi/aktualizacje (oraz starszy %LOCALAPPDATA%\Loop)
```

Aktualizacja ze starszych kompilacji jest obsługiwana: instalator zatrzymuje starego demona, migruje
wpisy `loop://` i autostartu przy logowaniu wskazujące na starsze lokalizacje instalacji
(`%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`,
`%LOCALAPPDATA%\Programs\Loop`) i zachowuje istniejące ustawienia. Przy pierwszym uruchomieniu, jeśli
`%APPDATA%\Loop4Win\settings.json` jeszcze nie istnieje, aplikacja kopiuje `settings.json`,
`ui-state.json` i `stash-state.json` ze starszego katalogu głównego `%APPDATA%\Loop` bez nadpisywania
istniejących plików; `%LOCALAPPDATA%\Loop\ui-state.json` jest również kopiowany jednorazowo, gdy
brakuje nowego stanu UI. Same starsze katalogi pozostają nietknięte
(`uninstall.ps1 -Purge` usuwa starsze dane lokalne `%LOCALAPPDATA%\Loop`). Uruchamianie
`target\release\Loop4Win.exe` bezpośrednio podczas developmentu nadal korzysta z tego samego katalogu
danych `%APPDATA%\Loop4Win`; ustaw raz poziom integralności Medium w drzewie projektu/target
(`icacls . /setintegritylevel "(OI)(CI)M"` i `icacls target /setintegritylevel "(OI)(CI)M" /T`), jeśli
Twój checkout odziedziczył niski poziom integralności (Low) po piaskownicy.


## Architektura w jednym zdaniu

`loop-core` (czysta logika) + `loop-win` (warstwa platformy Win32) + `loop-app` (`Loop4Win.exe`: demon/ustawienia/onboarding/aktualizator) + `loop-cli` (`loop.exe`).

## Budowanie i uruchamianie

Wymagania: Windows 10/11 (x64), Rust stable 1.85+ (edition 2024; instalowany automatycznie przez `rust-toolchain.toml` za pomocą rustup), PowerShell 7 (`pwsh`) do skryptów instalacyjnych/pakujących. Warstwa Win32 działa tylko na Windows; `loop-core` pozostaje czystym Rustem.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # demon (podsystem GUI, bez konsoli)
cargo run -p loop-app -- --settings                # interfejs ustawień
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` buduje `loop-app`/`loop-cli`, przygotowuje payload w `target/loop-setup-payload` i przebudowuje `loop-setup` z `LOOP_PAYLOAD_DIR`, dzięki czemu jednoplikowy instalator zawiera te same pliki binarne, skrypty i dokumentację. Świeży klon bez `dist/` i `target/` buduje się i testuje normalnie; do momentu przygotowania payloadu przez `package.ps1` crate instalatora używa czytelnie zgłaszanego placeholdera „payload missing”.

## Aktualizacje

`crates/loop-app/src/updater.rs` implementuje aktualizator dla Windows opisany w
`docs/06-automation-cli.md` §12:

- źródło: GitHub Releases (`/releases/latest` dla wersji stabilnych, `/releases` dla rozwojowych;
  ze wsparciem `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1` wyłącza wszystkie sprawdzenia.
  Domyślne źródła wskazują na `https://api.github.com/repos/exrun/Loop4Win/releases`; forki mogą
  nadpisać URL źródła w czasie działania;
- ustawienia: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (już część `settings.json`);
- weryfikacja: zasób `.zip` musi zawierać skrót `sha256:`; wydania bez niego są pomijane;
  pobrany plik jest sprawdzany względem tego skrótu przed jakimkolwiek rozpakowaniem;
- instalacja: archiwum jest rozpakowywane do `%APPDATA%\Loop4Win\updates\<version>\`,
  działające pliki wykonywalne są przemianowywane (`*.old`), a nowe przenoszone na ich miejsce — bez
  podniesienia uprawnień; pozostałości są usuwane przy następnym starcie. HTTP realizuje WinHTTP
  przez cienką warstwę FFI (`WinHttpClient`), więc żaden crate TLS/HTTP nie jest potrzebny.

## Znane ograniczenia Windows (UIPI)

Loop uruchomiony bez podniesienia uprawnień nie może przenosić ani fokusować okien uruchomionych jako
administrator. Jeśli musisz zarządzać podniesionymi oknami, uruchom Loop jako administrator.

Różnice macOS → Windows (gesty, uprawnienia, zachowanie zasobnika i paska menu, aktualizator, …) są
zapisane w tabeli w `docs/02-architecture.md` §9 (W-01…W-31) oraz w
`docs/09-windows-ux-adaptation.md` (U-01…U-21).

## Konfiguracja

- Ustawienia / stan: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Logi: `%APPDATA%\Loop4Win\logs\loop*.log` (można nadpisać przez `LOOP_LOG_DIR`)
- Przygotowanie aktualizacji: `%APPDATA%\Loop4Win\updates`
- Katalog programu (domyślny instalatora): `%LOCALAPPDATA%\Programs\Loop4Win` (katalog główny konfiguracji: `%APPDATA%\Loop4Win`)

## Dokumentacja

- `docs/00-README.md` — indeks, zakres, ADR
- `docs/02-architecture.md` — architektura, interfejsy, różnice platformowe (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, protokół potoku, aktualizator (§12)
- `docs/07-implementation-plan.md` — główny plan z checkboxami i partie równoległe
- `docs/08-ai-runbook.md` — podręcznik wykonywania
- `docs/09-windows-ux-adaptation.md` — adaptacja UX dla Windows (U-01…U-21)
- `docs/release-checklist.md` — lista kontrolna wydania (M6-5)
- `docs/PUBLISHING.md` — kroki publikacji na GitHub, kontrole wydań i weryfikacja klonu
- `CHANGELOG.md` — informacje o wydaniach

## Licencja

GPL-3.0-only. Zobacz `LICENSE`. Projekt upstream: `MrKai77/Loop` (GPL-3.0).
