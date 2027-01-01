# Loop4Win (Rust-Portierung)

**Sprachen:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | **Deutsch** | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Eine Windows-Portierung von [MrKai77/Loop](https://github.com/MrKai77/Loop), geschrieben in Rust.
Fensterverwaltung, elegant gemacht: Trigger-Taste halten, Maus bewegen, Fenster anordnen.
**Repository:** <https://github.com/exrun/Loop4Win> · **Releases:** <https://github.com/exrun/Loop4Win/releases>

> **Upstream- / GPL-Quellenangabe.** Loop4Win ist eine unabhängige Neuimplementierung von [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0) für Windows und enthält keinen Code des Swift-Originals. Der Upstream steht unter GPL-3.0; dieser Port wird ebenfalls unter **GPL-3.0-only** veröffentlicht (siehe `LICENSE`). Der zugehörige Quellcode jeder Version liegt im Repository, das dieses README enthält.

## Funktionen

- **Radialmenü + Fensteraktionen** — Trigger-Taste halten (standardmäßig `RAlt`), die Maus in eine Richtung oder einen gespeicherten Radial-Slot bewegen, loslassen: halbe Bildschirme, Viertel, Drittel, maximieren, zentrieren, Größe/Zyklus, benutzerdefinierte Rahmen, Stash, vorheriger/nächster Bildschirm und mehr.
- **Vorschau-Overlay** — flache, halbtransparente Vorschaukarte mit durchgezogenem Akzentrahmen, Innenabständen, Eckenradius- und Rahmeneinstellungen, Multimonitor- und DPI-Unterstützung pro Monitor.
- **Tastenkürzel, Gesten und Automatisierung** — konfigurierbare Tastenkürzel, Titelleisten-Gesten, Zyklusmodus, `loop://`-URL-Schema, Automatisierungs-API über benannte Pipes und eine CLI (`loop.exe`).
- **Einstellungs-UI** — flaches Einstellungsfenster mit acht Registerkarten und sofortigem Speichern (`%APPDATA%\Loop4Win\settings.json`), Loop-Orbit-Marke und SVG-Navigationssymbole, gruppierte Karten, Live-Vorschauen für Radialmenü/Overlay, helles/dunkles Windows-Design, Validierung und Warnungen sowie ein Einrichtungsassistent beim ersten Start. Oberflächensprachen: Windows folgen oder eine von 14 Sprachen unter Einstellungen → Info wählen (`language`-Einstellung; Vereinfachtes/Traditionelles Chinesisch und Englisch vollständig von Hand geprüft, die übrigen Tabellen stammen von macOS).
- **Konfigurierbare Akzentfarbe** — `accentColorMode` folgt der Windows-Personalisierungsfarbe (`system`) oder nutzt eine von 7 einfarbigen benutzerdefinierten Farben (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`); wirkt auf Steuerelemente, ausgewählte Sektoren, Vorschaurahmen, Live-Vorschauen und das Loop-Symbol zur Laufzeit.
- **Flache Overlays** — klarer neutraler Radialring mit Sektorteilern, ausgewähltem Sektor in voller Akzentfarbe, geometrischen Aktionssymbolen und flacher Mittelscheibe; Vorschaukarte mit durchgezogenem Akzentrahmen und flacher Füllung; kein Weichzeichnen, keine schweren Schatten, keine Verläufe. Schieberegler für Eckenradius/Stärke und der Hochkontrastmodus funktionieren weiterhin.
- **Infobereichssymbol, Autostart, Fenster-Stash, Fenster-Andocken**, konfigurierbare Trigger-Verzögerung, ausgeschlossene Apps und mehr — das vollständige `settings.json`-Modell des Upstream-Programms.
- **Selbstaktualisierung ohne Administratorrechte** — GitHub-Releases-Prüfung (`updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`), `sha256:`-Prüfung und gestaffelter Selbstersatz unter `%APPDATA%\Loop4Win\updates` (kein Administratorhelfer).

## Installation (Installer-EXE oder Release-Archiv)

Laden Sie `Loop4WinSetup-<version>.exe` oder `Loop4Win-<version>.zip` von der [Releases-Seite](https://github.com/exrun/Loop4Win/releases) herunter und wählen Sie einen Weg:

1. `Loop4WinSetup-<version>.exe` ausführen — GUI-Installer als einzelne Datei. Er installiert in
   `%LOCALAPPDATA%\Programs\Loop4Win` (wird automatisch erstellt; `<user>` ist immer das aktuelle Konto),
   legt eine Startmenü-Verknüpfung an und bietet Optionen für PATH, `loop://` und Start nach der Installation.
2. `Loop4Win-<version>.zip` entpacken und ausführen:

```powershell
pwsh -NoProfile -File install.ps1                    # installiert nach %LOCALAPPDATA%\Programs\Loop4Win + Startmenü-Verknüpfung
pwsh -NoProfile -File install.ps1 -AddToPath         # fügt %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) außerdem zum Benutzer-PATH hinzu
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # registriert zusätzlich loop://-URLs
```

Aufbau nach der Installation:

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            tägliche loop*.log-Dateien
%APPDATA%\Loop4Win\updates\         zwischengelagerte Selbstaktualisierungen
```

Der Installer setzt beide Verzeichnisbäume auf Medium-Integrität (mit Vererbung), damit das Programm unter
jedem Windows-Konto seine Konfiguration speichern kann; vorhandene `settings.json`-Dateien werden nie
überschrieben. `Loop4Win.exe` ist eine GUI-Subsystem-Anwendung: Beim Start erscheint **kein Konsolenfenster**.
Ein normaler Start beginnt den Daemon im Hintergrund (Infobereichssymbol + Trigger-Taste); `--settings` öffnet
das Einstellungsfenster, und die Startmenü-Verknüpfung übergibt `--settings`. Beenden im Infobereichsmenü
stoppt den Hintergrund-Daemon.

Deinstallation aus `%LOCALAPPDATA%\Programs\Loop4Win` (oder Windows „Installierte Apps“):

```powershell
pwsh -NoProfile -File uninstall.ps1          # entfernt Programm, Verknüpfung, PATH-Eintrag, loop://, Autostart; behält %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # entfernt zusätzlich Einstellungen/Status/Logs/Updates (und altes %LOCALAPPDATA%\Loop)
```

Upgrades von älteren Versionen werden unterstützt: Der Installer stoppt den alten Daemon, migriert `loop://`-
und Anmelde-Autostart-Einträge, die auf alte Installationsorte zeigen (`%APPDATA%\Loop`, `%APPDATA%\Loop\app`,
`%LOCALAPPDATA%\Programs\LoopWindows`, `%LOCALAPPDATA%\Programs\Loop`), und bewahrt vorhandene Einstellungen.
Beim ersten Start kopiert die App, falls `%APPDATA%\Loop4Win\settings.json` noch nicht existiert, `settings.json`,
`ui-state.json` und `stash-state.json` aus dem alten `%APPDATA%\Loop`-Stamm, ohne vorhandene Dateien zu
überschreiben; `%LOCALAPPDATA%\Loop\ui-state.json` wird ebenfalls einmalig kopiert, wenn der neue UI-Status fehlt.
Die alten Verzeichnisse selbst bleiben unangetastet (`uninstall.ps1 -Purge` entfernt die alten lokalen Daten unter
`%LOCALAPPDATA%\Loop`). Der direkte Start von `target\release\Loop4Win.exe` während der Entwicklung nutzt
denselben Datenstamm `%APPDATA%\Loop4Win`; setzen Sie die Medium-Integrität einmal für das Projekt-/target-Verzeichnis
(`icacls . /setintegritylevel "(OI)(CI)M"` und `icacls target /setintegritylevel "(OI)(CI)M" /T`), falls Ihr
Checkout Low-Integrität aus einer Sandbox geerbt hat.

## Architektur in einer Zeile

`loop-core` (reine Logik) + `loop-win` (Win32-Plattformschicht) + `loop-app` (`Loop4Win.exe`: Daemon/Einstellungen/Onboarding/Updater) + `loop-cli` (`loop.exe`).

## Bauen und ausführen

Voraussetzungen: Windows 10/11 (x64), Rust stable 1.85+ (Edition 2024; `rust-toolchain.toml` installiert es automatisch über rustup), PowerShell 7 (`pwsh`) für die Installations-/Paketierungsskripte. Die Win32-Schicht läuft nur unter Windows; `loop-core` bleibt reines Rust.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # Daemon (GUI-Subsystem, keine Konsole)
cargo run -p loop-app -- --settings                # Einstellungs-UI
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` baut `loop-app`/`loop-cli`, legt die Nutzlast unter `target/loop-setup-payload` ab und baut
`loop-setup` mit `LOOP_PAYLOAD_DIR` neu, sodass der Single-File-Installer dieselben Binärdateien, Skripte und
Dokumente einbettet. Ein frischer Klon ohne `dist/` oder `target/` baut und testet normal; bis `package.ps1` die
Nutzlast bereitstellt, fällt das Installer-Crate auf einen klar gemeldeten „payload missing“-Platzhalter zurück.

## Updates

`crates/loop-app/src/updater.rs` implementiert den in `docs/06-automation-cli.md` §12 beschriebenen Windows-Updater:

- Feed: GitHub Releases (`/releases/latest` für stabil, `/releases` für Entwicklung; mit
  `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1` deaktiviert alle Prüfungen. Die Standard-Feeds zeigen auf
  `https://api.github.com/repos/exrun/Loop4Win/releases`; Forks können die Feed-URL zur Laufzeit überschreiben);
- Einstellungen: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (bereits Teil von `settings.json`);
- Prüfung: Das `.zip`-Asset muss einen `sha256:`-Digest tragen; Releases ohne ihn werden übersprungen; der
  Download wird vor dem Entpacken dagegen geprüft;
- Installation: Das Archiv wird nach `%APPDATA%\Loop4Win\updates\<version>\` entpackt, laufende Programme werden
  zur Seite umbenannt (`*.old`) und die neuen Dateien hineingeschoben — ohne Rechteerhöhung; Reste werden beim
  nächsten Start entfernt. HTTP läuft über WinHTTP in einem dünnen FFI-Wrapper (`WinHttpClient`), daher ist kein
  TLS/HTTP-Crate nötig.

## Bekannte Windows-Grenzen (UIPI)

Ein nicht erhöhtes Loop kann keine Fenster bewegen oder fokussieren, die als Administrator laufen.
Starten Sie Loop als Administrator, wenn Sie erhöhte Fenster verwalten müssen.

Die Unterschiede macOS → Windows (Gesten, Berechtigungen, Infobereich/Menüleiste, Updater usw.) sind in den
Tabellen in `docs/02-architecture.md` §9 (W-01…W-31) und `docs/09-windows-ux-adaptation.md` (U-01…U-21)
dokumentiert.

## Konfiguration

- Einstellungen / Status: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Logs: `%APPDATA%\Loop4Win\logs\loop*.log` (`LOOP_LOG_DIR` überschreibt)
- Update-Ablage: `%APPDATA%\Loop4Win\updates`
- Programmverzeichnis (Installer-Standard): `%LOCALAPPDATA%\Programs\Loop4Win` (Konfigurationsstamm: `%APPDATA%\Loop4Win`)

## Dokumentation

- `docs/00-README.md` — Index, Umfang, ADR
- `docs/02-architecture.md` — Architektur, Schnittstellen, Plattformunterschiede (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, Pipe-Protokoll, Updater (§12)
- `docs/07-implementation-plan.md` — Masterplan mit Checkboxen und parallele Arbeitspakete
- `docs/08-ai-runbook.md` — Ausführungshandbuch
- `docs/09-windows-ux-adaptation.md` — Windows-UX-Anpassung (U-01…U-21)
- `docs/release-checklist.md` — Release-Checkliste (M6-5)
- `docs/PUBLISHING.md` — GitHub-Veröffentlichungsschritte, Release-Prüfungen und Klonprüfung
- `CHANGELOG.md` — Versionshinweise

## Lizenz

GPL-3.0-only. Siehe `LICENSE`. Upstream-Projekt: `MrKai77/Loop` (GPL-3.0).

