# Loop4Win (port in Rust)

**Lingue:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | **Italiano** | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Un port per Windows di [MrKai77/Loop](https://github.com/MrKai77/Loop) scritto in Rust.
Gestione delle finestre elegante: tieni premuto il tasto di attivazione, muovi il mouse e disponi le finestre.
**Repository:** <https://github.com/exrun/Loop4Win> · **Release:** <https://github.com/exrun/Loop4Win/releases>

> **Attribuzione upstream / del codice sorgente GPL.** Loop4Win è una reimplementazione
> indipendente di [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0) per
> Windows; non condivide codice con l'originale in Swift. L'upstream è distribuito con
> licenza GPL-3.0 e anche questo port è rilasciato con licenza **GPL-3.0-only** (vedi
> `LICENSE`). Il codice sorgente corrispondente di ogni release è il repository in cui è
> distribuito questo README.

## Funzionalità

- **Menu radiale + azioni sulle finestre** — tieni premuto il tasto di attivazione
  (predefinito `RAlt`), sposta il mouse verso una direzione o uno slot radiale salvato e
  rilascia: metà, quarti, terzi, massimizza, centra, ridimensiona/ciclo, riquadri
  personalizzati, stash, schermo successivo/precedente e altro ancora.
- **Overlay di anteprima** — scheda di anteprima piatta e traslucida con bordo pieno nel
  colore d'accento, impostazioni di padding, raggio degli angoli e bordo, con supporto
  multi-monitor e DPI per monitor.
- **Scorciatoie, gesti e automazione** — scorciatoie configurabili, gesti sulla barra del
  titolo, modalità ciclo, schema URL `loop://`, API di automazione tramite named pipe e una
  CLI (`loop.exe`).
- **Interfaccia di impostazioni** — finestra di impostazioni a otto schede, piatta e con
  design visivo rinnovato, salvataggio istantaneo
  (`%APPDATA%\Loop4Win\settings.json`), il marchio orbitale di Loop e icone di navigazione
  SVG, schede raggruppate, anteprime in tempo reale del menu radiale e dell'anteprima, tema
  chiaro/scuro di Windows, validazioni e avvisi, più una procedura guidata di primo avvio.
  Lingue dell'interfaccia: segui Windows oppure scegli una delle 14 lingue in Impostazioni
  → Informazioni (impostazione `language`; cinese semplificato, cinese tradizionale e
  inglese verificati interamente a mano; le altre tabelle derivano da macOS).
- **Colore d'accento configurabile** — `accentColorMode` segue il colore d'accento della
  personalizzazione di Windows (`system`) oppure usa uno dei 7 colori pieni personalizzati
  (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`); controlla i controlli,
  i settori selezionati, il bordo dell'anteprima, le anteprime in tempo reale e l'icona di
  Loop a runtime.
- **Overlay piatti** — anello radiale neutro e pulito con divisori tra i settori, settore
  selezionato in colore d'accento pieno, glifi geometrici per ogni azione e un disco
  centrale piatto; scheda di anteprima con bordo pieno nel colore d'accento e riempimento
  piatto; nessuna sfocatura, ombra pesante o gradiente. I cursori di raggio
  angoli/spessore e la modalità ad alto contrasto continuano a funzionare.
- **Icona nell'area di notifica, avvio automatico, stash delle finestre, aggancio delle
  finestre**, ritardo di attivazione configurabile, applicazioni escluse e altro ancora —
  l'intero modello `settings.json` dell'applicazione upstream.
- **Aggiornamento automatico senza elevazione** — controllo su GitHub Releases
  (`updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`), verifica
  `sha256:` e auto-sostituzione a fasi in `%APPDATA%\Loop4Win\updates` (senza helper
  amministratore).

## Installazione (eseguibile di installazione o archivio della release)

Scarica `Loop4WinSetup-<version>.exe` o `Loop4Win-<version>.zip` dalla [pagina delle release](https://github.com/exrun/Loop4Win/releases) e segui una delle opzioni:

1. Esegui `Loop4WinSetup-<version>.exe` — installer GUI in un unico file. Si installa in
   `%LOCALAPPDATA%\Programs\Loop4Win` (creato automaticamente; `<user>` è sempre l'account
   corrente), crea il collegamento nel menu Start e permette di scegliere le opzioni PATH,
   `loop://` e avvio dopo l'installazione.
2. Estrai `Loop4Win-<version>.zip` ed esegui:

```powershell
pwsh -NoProfile -File install.ps1                    # installa in %LOCALAPPDATA%\Programs\Loop4Win + collegamento nel menu Start
pwsh -NoProfile -File install.ps1 -AddToPath         # aggiunge anche %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) al PATH utente
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # registra anche gli URL loop://
```

Struttura dopo l'installazione:

```
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            file giornalieri loop*.log
%APPDATA%\Loop4Win\updates\         aggiornamenti preparati
```

L'installer imposta entrambi gli alberi di directory all'integrità Media (con
ereditarietà), così il programma può sempre salvare la propria configurazione su qualsiasi
account Windows; i file `settings.json` esistenti non vengono mai sovrascritti.
`Loop4Win.exe` è un'applicazione con sottosistema GUI: all'avvio **non si apre alcuna
finestra di console**. Un avvio normale fa partire il daemon in background (icona nell'area
di notifica + tasto di attivazione); `--settings` apre la finestra delle impostazioni; il
collegamento nel menu Start passa `--settings`. La voce Esci del menu dell'area di notifica
arresta il daemon in background.

Disinstallazione da `%LOCALAPPDATA%\Programs\Loop4Win` (o da App installate di Windows):

```powershell
pwsh -NoProfile -File uninstall.ps1          # rimuove programma, collegamento, voce PATH, loop://, avvio automatico; mantiene %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # rimuove anche impostazioni/stato/log/aggiornamenti (e il vecchio %LOCALAPPDATA%\Loop)
```

L'aggiornamento dalle build precedenti è gestito: l'installer arresta il vecchio daemon,
migra le voci `loop://` e di avvio automatico all'accesso che puntano a percorsi di
installazione legacy (`%APPDATA%\Loop`, `%APPDATA%\Loop\app`,
`%LOCALAPPDATA%\Programs\LoopWindows`, `%LOCALAPPDATA%\Programs\Loop`) e conserva le
impostazioni esistenti. Al primo avvio, se `%APPDATA%\Loop4Win\settings.json` non esiste
ancora, l'app copia `settings.json`, `ui-state.json` e `stash-state.json` dalla radice
legacy `%APPDATA%\Loop` senza sovrascrivere i file esistenti; anche
`%LOCALAPPDATA%\Loop\ui-state.json` viene copiato una volta quando il nuovo stato
dell'interfaccia è assente. Le directory legacy vengono lasciate intatte
(`uninstall.ps1 -Purge` rimuove i dati locali legacy in `%LOCALAPPDATA%\Loop`). L'esecuzione
diretta di `target\release\Loop4Win.exe` durante lo sviluppo usa comunque la stessa radice
dati `%APPDATA%\Loop4Win`; imposta una volta l'integrità Media sull'albero del
progetto/target (`icacls . /setintegritylevel "(OI)(CI)M"` e `icacls target /setintegritylevel "(OI)(CI)M" /T`)
se il tuo checkout ha ereditato l'integrità Bassa da una sandbox.


## Architettura in una riga

`loop-core` (logica pura) + `loop-win` (livello di piattaforma Win32) + `loop-app` (`Loop4Win.exe`: daemon/impostazioni/primo avvio/updater) + `loop-cli` (`loop.exe`).

## Compilazione ed esecuzione

Requisiti: Windows 10/11 (x64), Rust stable 1.85+ (edition 2024; installato automaticamente da `rust-toolchain.toml` tramite rustup), PowerShell 7 (`pwsh`) per gli script di installazione/pacchettizzazione. Il livello Win32 è solo per Windows; `loop-core` resta Rust puro.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # daemon (sottosistema GUI, senza console)
cargo run -p loop-app -- --settings                # interfaccia di impostazioni
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` compila `loop-app`/`loop-cli`, prepara il payload in `target/loop-setup-payload` e ricompila `loop-setup` con `LOOP_PAYLOAD_DIR`, così l'installer in un unico file incorpora gli stessi binari, script e documenti. Un clone appena creato senza `dist/` né `target/` si compila e supera i test normalmente; finché `package.ps1` non prepara il payload, il crate dell'installer ripiega su un segnaposto "payload missing" segnalato chiaramente.

## Aggiornamenti

`crates/loop-app/src/updater.rs` implementa l'updater di Windows descritto in
`docs/06-automation-cli.md` §12:

- feed: GitHub Releases (`/releases/latest` per stabile, `/releases` per sviluppo; con
  `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1` disabilita ogni controllo. I feed
  predefiniti puntano a `https://api.github.com/repos/exrun/Loop4Win/releases`; i fork
  possono sovrascrivere l'URL del feed a runtime);
- impostazioni: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions` (già
  parte di `settings.json`);
- verifica: l'asset `.zip` deve avere un digest `sha256:`; le release senza digest vengono
  saltate; il download viene confrontato con il digest prima di estrarre qualsiasi cosa;
- installazione: l'archivio viene estratto in `%APPDATA%\Loop4Win\updates\<version>\`, gli
  eseguibili in esecuzione vengono rinominati da parte (`*.old`) e i nuovi spostati al loro
  posto — nessuna elevazione; i file residui vengono rimossi all'avvio successivo. HTTP è
  WinHTTP tramite un sottile wrapper FFI (`WinHttpClient`), quindi non serve alcun crate
  TLS/HTTP.

## Limiti noti di Windows (UIPI)

Un Loop non elevato non può spostare o mettere a fuoco finestre in esecuzione come
amministratore. Avvia Loop come amministratore se devi gestire finestre elevate.

Le differenze macOS → Windows (gesti, autorizzazioni, comportamento di area di
notifica/barra dei menu, updater, …) sono registrate nella tabella di
`docs/02-architecture.md` §9 (W-01…W-31) e in `docs/09-windows-ux-adaptation.md`
(U-01…U-21).

## Configurazione

- Impostazioni / stato: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Log: `%APPDATA%\Loop4Win\logs\loop*.log` (override con `LOOP_LOG_DIR`)
- Preparazione aggiornamenti: `%APPDATA%\Loop4Win\updates`
- Directory del programma (predefinita dell'installer): `%LOCALAPPDATA%\Programs\Loop4Win` (radice di configurazione: `%APPDATA%\Loop4Win`)

## Documentazione

- `docs/00-README.md` — indice, ambito, ADR
- `docs/02-architecture.md` — architettura, interfacce, differenze di piattaforma (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, protocollo della pipe, updater (§12)
- `docs/07-implementation-plan.md` — piano generale con caselle di controllo e batch paralleli
- `docs/08-ai-runbook.md` — manuale di esecuzione
- `docs/09-windows-ux-adaptation.md` — adattamento UX di Windows (U-01…U-21)
- `docs/release-checklist.md` — checklist di rilascio (M6-5)
- `docs/PUBLISHING.md` — passaggi di pubblicazione su GitHub, controlli della release e verifica del clone
- `CHANGELOG.md` — note di rilascio

## Licenza

GPL-3.0-only. Vedi `LICENSE`. Progetto upstream: `MrKai77/Loop` (GPL-3.0).
