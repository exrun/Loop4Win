# Loop4Win (Rust-port)

**Talen:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | **Nederlands (België)** | [العربية](README.ar.md)

Een Windows-port van [MrKai77/Loop](https://github.com/MrKai77/Loop), geschreven in Rust.
Vensterbeheer op een elegante manier: houd de triggertoets ingedrukt, beweeg de muis, rangschik vensters.
**Repository:** <https://github.com/exrun/Loop4Win> · **Releases:** <https://github.com/exrun/Loop4Win/releases>

> **Herkomst / bronvermelding GPL.** Loop4Win is een onafhankelijke herimplementatie van
> [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0) voor Windows; het deelt
> geen code met het Swift-origineel. De upstream is gelicentieerd onder GPL-3.0 en deze port
> wordt eveneens vrijgegeven onder **GPL-3.0-only** (zie `LICENSE`). De overeenkomstige
> broncode van elke release is de repository waarin deze README meegaat.

## Functies

- **Radiaal menu + vensteracties** — houd de triggertoets ingedrukt (standaard `RAlt`), beweeg
  de muis in een richting of naar een opgeslagen radiale slot, laat los: helften, kwarten,
  derden, maximaliseren, centreren, grootte/cyclus, eigen vensterkaders, parkeren (stash),
  volgend/vorig scherm en meer.
- **Voorbeeldoverlay** — vlakke doorschijnende voorbeeldkaart met een effen accentrand,
  instellingen voor opvulling, hoekradius en rand, geschikt voor meerdere monitoren en
  DPI-bewust per monitor.
- **Sneltoetsen, gebaren en automatisering** — configureerbare sneltoetsen, gebaren op de
  titelbalk, cyclusmodus, `loop://`-URL-schema, automatiserings-API via een named pipe en een
  CLI (`loop.exe`).
- **Instellingen-UI** — vlak instellingenvenster met acht tabbladen in visual-refresh-stijl en
  onmiddellijk opslaan (`%APPDATA%\Loop4Win\settings.json`), het Loop-orbit-merk en
  SVG-navigatiepictogrammen, gegroepeerde kaarten, live radiale voorvertoningen en
  voorbeeldweergaven, licht/donker thema van Windows, validatie en waarschuwingen, plus een
  wizard voor de eerste start. Talen van de interface: volg Windows of kies een van de 14 talen
  in Instellingen → Over (`language`-instelling; Vereenvoudigd/Traditioneel Chinees en Engels
  volledig met de hand nagekeken; de overige tabellen komen uit macOS).
- **Configureerbare accentkleur** — `accentColorMode` volgt de accentkleur van de
  Windows-personalisatie (`system`) of gebruikt een van 7 effen aangepaste kleuren
  (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`); bepaalt de kleur van
  bedieningselementen, geselecteerde sectoren, voorbeeldrand, live voorvertoningen en het
  Loop-pictogram tijdens het draaien.
- **Vlakke overlays** — zuivere neutrale radiale ring met sectorscheidingen, geselecteerde
  sector in effen accentkleur, geometrische actiepictogrammen voor elke actie en een vlakke
  middenschijf; voorbeeldkaart met effen accentrand en vlakke vulling; geen blur, zware
  schaduwen of kleurverlopen. Schuifregelaars voor hoekradius/dikte en de modus met hoog
  contrast werken nog steeds.
- **Systeemvakpictogram, automatisch starten, vensters parkeren, vastklikken van vensters**,
  configureerbare triggervertraging, uitgesloten apps en meer — het volledige
  `settings.json`-model van de upstream-app.
- **Zelfupdate zonder verhoogde rechten** — controle op GitHub Releases (`updatesEnabled`,
  `automaticallyUpdate`, `includeDevelopmentVersions`), `sha256:`-verificatie en een gefaseerde
  zelfvervanging in `%APPDATA%\Loop4Win\updates` (geen hulpprogramma met beheerdersrechten).

## Installatie (installatie-exe of release-archief)

Download `Loop4WinSetup-<version>.exe` of `Loop4Win-<version>.zip` van de [releases-pagina](https://github.com/exrun/Loop4Win/releases) en volg een van beide:

1. Voer `Loop4WinSetup-<version>.exe` uit — GUI-installatieprogramma in één bestand. Het
   installeert in `%LOCALAPPDATA%\Programs\Loop4Win` (wordt automatisch aangemaakt; `<user>` is
   altijd het huidige account), maakt de snelkoppeling in het Startmenu en laat je de opties
   voor PATH, `loop://` en starten na installatie kiezen.
2. Pak `Loop4Win-<version>.zip` uit en voer uit:

```powershell
pwsh -NoProfile -File install.ps1                    # installeert in %LOCALAPPDATA%\Programs\Loop4Win + snelkoppeling in het Startmenu
pwsh -NoProfile -File install.ps1 -AddToPath         # zet ook %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) in de gebruikers-PATH
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # registreert ook loop://-URL's
```

Indeling na installatie:

```
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            dagelijkse loop*.log-bestanden
%APPDATA%\Loop4Win\updates\         gefaseerde zelfupdates
```

Het installatieprogramma zet beide mappenbomen op Medium-integriteit (met overerving), zodat de
applicatie haar configuratie altijd kan opslaan onder welk Windows-account dan ook; bestaande
`settings.json`-bestanden worden nooit overschreven. `Loop4Win.exe` is een
GUI-subsysteemtoepassing: bij het starten wordt **geen consolevenster** geopend. Een gewone start
start de daemon op de achtergrond (systeemvakpictogram + triggertoets); `--settings` opent het
instellingenvenster; de snelkoppeling in het Startmenu geeft `--settings` mee. Afsluiten via het
systeemvakmenu stopt de daemon op de achtergrond.

Verwijderen vanuit `%LOCALAPPDATA%\Programs\Loop4Win` (of via Geïnstalleerde apps van Windows):

```powershell
pwsh -NoProfile -File uninstall.ps1          # verwijdert programma, snelkoppeling, PATH-item, loop://, automatisch starten; behoudt %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # verwijdert ook instellingen/status/logs/updates (en de oude %LOCALAPPDATA%\Loop)
```

Upgraden vanaf eerdere builds wordt afgehandeld: het installatieprogramma stopt de oude daemon,
migreert `loop://`- en aanmeldings-autostart-items die naar oude installatielocaties wijzen
(`%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`,
`%LOCALAPPDATA%\Programs\Loop`) en behoudt bestaande instellingen. Bij de eerste start, als
`%APPDATA%\Loop4Win\settings.json` nog niet bestaat, kopieert de applicatie `settings.json`,
`ui-state.json` en `stash-state.json` uit de oude hoofdmap `%APPDATA%\Loop` zonder bestaande
bestanden te overschrijven; `%LOCALAPPDATA%\Loop\ui-state.json` wordt ook één keer gekopieerd
wanneer de nieuwe UI-status ontbreekt. De oude mappen zelf blijven onaangeroerd
(`uninstall.ps1 -Purge` verwijdert de oude lokale gegevens in `%LOCALAPPDATA%\Loop`). Rechtstreeks
`target\release\Loop4Win.exe` uitvoeren tijdens de ontwikkeling gebruikt nog steeds dezelfde
gegevenshoofdmap `%APPDATA%\Loop4Win`; stel één keer Medium-integriteit in op de project- en
target-boom (`icacls . /setintegritylevel "(OI)(CI)M"` en
`icacls target /setintegritylevel "(OI)(CI)M" /T`) als je checkout Low-integriteit van een
sandbox heeft geërfd.


## Architectuur in één regel

`loop-core` (pure logica) + `loop-win` (Win32-platformlaag) + `loop-app` (`Loop4Win.exe`: daemon/instellingen/onboarding/updater) + `loop-cli` (`loop.exe`).

## Bouwen en draaien

Vereisten: Windows 10/11 (x64), Rust stable 1.85+ (edition 2024; automatisch geïnstalleerd door `rust-toolchain.toml` via rustup), PowerShell 7 (`pwsh`) voor de installatie- en pakketscripts. De Win32-laag werkt alleen op Windows; `loop-core` blijft pure Rust.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # daemon (GUI-subsysteem, geen console)
cargo run -p loop-app -- --settings                # instellingen-UI
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` bouwt `loop-app`/`loop-cli`, zet de payload klaar onder `target/loop-setup-payload` en herbouwt `loop-setup` met `LOOP_PAYLOAD_DIR`, zodat het installatieprogramma in één bestand dezelfde binaries, scripts en documentatie insluit. Een verse clone zonder `dist/` of `target/` bouwt en test gewoon; de installer-crate valt terug op een duidelijk gemelde placeholder "payload missing" tot `package.ps1` de payload klaarzet.

## Updates

`crates/loop-app/src/updater.rs` implementeert de Windows-updater die beschreven staat in
`docs/06-automation-cli.md` §12:

- feed: GitHub Releases (`/releases/latest` voor stabiel, `/releases` voor ontwikkeling; met
  `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1` schakelt elke controle uit. De
  standaardfeeds wijzen naar `https://api.github.com/repos/exrun/Loop4Win/releases`; forks
  kunnen de feed-URL tijdens runtime overschrijven);
- instellingen: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (maken al deel uit van `settings.json`);
- verificatie: het `.zip`-asset moet een `sha256:`-digest bevatten; releases zonder worden
  overgeslagen; de download wordt daartegen gecontroleerd voordat er iets wordt uitgepakt;
- installatie: het archief wordt uitgepakt naar `%APPDATA%\Loop4Win\updates\<version>\`, de
  draaiende uitvoerbare bestanden worden opzij hernoemd (`*.old`) en de nieuwe erin verplaatst —
  geen verhoging van rechten nodig; restanten worden bij de volgende start verwijderd. HTTP
  verloopt via WinHTTP met een dunne FFI-wrapper (`WinHttpClient`), dus er is geen TLS/HTTP-crate
  nodig.

## Bekende Windows-beperkingen (UIPI)

Een Loop zonder verhoogde rechten kan vensters die als administrator draaien niet verplaatsen of
focussen. Start Loop als administrator als je verhoogde vensters wilt beheren.

De verschillen macOS → Windows (gebaren, machtigingen, gedrag van systeemvak en menubalk,
updater, …) staan in de tabel in `docs/02-architecture.md` §9 (W-01…W-31)
en in `docs/09-windows-ux-adaptation.md` (U-01…U-21).

## Configuratie

- Instellingen / status: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Logs: `%APPDATA%\Loop4Win\logs\loop*.log` (te overschrijven met `LOOP_LOG_DIR`)
- Fase voor updates: `%APPDATA%\Loop4Win\updates`
- Programmamap (standaard van het installatieprogramma): `%LOCALAPPDATA%\Programs\Loop4Win` (configuratiehoofdmap: `%APPDATA%\Loop4Win`)

## Documentatie

- `docs/00-README.md` — index, scope, ADR
- `docs/02-architecture.md` — architectuur, interfaces, platformverschillen (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, pipe-protocol, updater (§12)
- `docs/07-implementation-plan.md` — masterplan met checkboxes en parallelle batches
- `docs/08-ai-runbook.md` — uitvoeringshandleiding
- `docs/09-windows-ux-adaptation.md` — Windows-UX-aanpassing (U-01…U-21)
- `docs/release-checklist.md` — releasechecklist (M6-5)
- `docs/PUBLISHING.md` — stappen voor GitHub-publicatie, releasecontroles en clone-verificatie
- `CHANGELOG.md` — release-opmerkingen

## Licentie

GPL-3.0-only. Zie `LICENSE`. Upstream-project: `MrKai77/Loop` (GPL-3.0).
