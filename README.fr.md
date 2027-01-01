# Loop4Win (port Rust)

**Langues :** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | **Français** | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Un portage Windows de [MrKai77/Loop](https://github.com/MrKai77/Loop) écrit en Rust.
La gestion de fenêtres, en toute élégance : maintenez la touche de déclenchement, déplacez la souris, disposez les fenêtres.
**Dépôt :** <https://github.com/exrun/Loop4Win> · **Versions :** <https://github.com/exrun/Loop4Win/releases>

> **Attribution amont / sources GPL.** Loop4Win est une réimplémentation indépendante de [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0) pour Windows ; il ne partage aucun code avec l'original Swift. L'amont est sous licence GPL-3.0 et ce portage est également publié sous **GPL-3.0-only** (voir `LICENSE`). Le code source correspondant à chaque version se trouve dans le dépôt qui contient ce README.

## Fonctionnalités

- **Menu radial + actions de fenêtre** — maintenez la touche de déclenchement (par défaut `RAlt`), déplacez la souris vers une direction ou un emplacement radial enregistré, relâchez : demi-écrans, quarts, tiers, agrandir, centrer, dimensionner/cycler, cadres personnalisés, mise de côté, écran précédent/suivant, etc.
- **Superposition de prévisualisation** — carte de prévisualisation plate et semi-transparente avec bordure d'accent unie, marges internes, rayon d'angle et réglages de bordure, compatible multi-écrans et DPI par écran.
- **Raccourcis, gestes et automatisation** — raccourcis configurables, gestes sur la barre de titre, mode cycle, schéma d'URL `loop://`, API d'automatisation par pipe nommé et CLI (`loop.exe`).
- **Interface de réglages** — fenêtre de réglages plate à huit onglets et enregistrement instantané (`%APPDATA%\Loop4Win\settings.json`), marque d'orbite Loop et icônes de navigation SVG, cartes groupées, aperçus en direct du menu radial et de la prévisualisation, thème clair/sombre Windows, validation et avertissements, plus un assistant de premier démarrage. Langues de l'interface : suivre Windows ou choisir l'une des 14 langues dans Réglages → À propos (réglage `language` ; chinois simplifié/traditionnel et anglais entièrement vérifiés à la main, les autres tables proviennent de macOS).
- **Couleur d'accent configurable** — `accentColorMode` suit la couleur d'accent de personnalisation Windows (`system`) ou utilise l'une des 7 couleurs unies personnalisées (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`) ; elle s'applique aux contrôles, secteurs sélectionnés, bordure de prévisualisation, aperçus en direct et icône Loop à l'exécution.
- **Superpositions plates** — anneau radial neutre avec séparateurs de secteurs, secteur sélectionné en couleur d'accent unie, glyphes géométriques pour chaque action et disque central plat ; carte de prévisualisation avec bordure d'accent unie et remplissage plat ; sans flou, ombres lourdes ni dégradés. Les curseurs de rayon d'angle/épaisseur et le mode contraste élevé fonctionnent toujours.
- **Icône de zone de notification, démarrage automatique, mise de côté des fenêtres, accrochage des fenêtres**, délai de déclenchement configurable, applications exclues et plus — le modèle `settings.json` complet de l'application amont.
- **Mise à jour automatique sans élévation** — vérification des versions GitHub (`updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`), vérification `sha256:` et remplacement automatique par étapes sous `%APPDATA%\Loop4Win\updates` (sans assistant administrateur).

## Installation (installateur exe ou archive de version)

Téléchargez `Loop4WinSetup-<version>.exe` ou `Loop4Win-<version>.zip` depuis la [page des versions](https://github.com/exrun/Loop4Win/releases) puis suivez l'une des options :

1. Exécutez `Loop4WinSetup-<version>.exe` — installateur graphique monofichier. Il installe dans
   `%LOCALAPPDATA%\Programs\Loop4Win` (créé automatiquement ; `<user>` est toujours le compte courant),
   crée un raccourci dans le menu Démarrer et propose les options PATH, `loop://` et lancement après installation.
2. Décompressez `Loop4Win-<version>.zip` et exécutez :

```powershell
pwsh -NoProfile -File install.ps1                    # installe dans %LOCALAPPDATA%\Programs\Loop4Win + raccourci menu Démarrer
pwsh -NoProfile -File install.ps1 -AddToPath         # ajoute aussi %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) au PATH utilisateur
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # enregistre aussi les URL loop://
```

Disposition après installation :

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            fichiers loop*.log quotidiens
%APPDATA%\Loop4Win\updates\         mises à jour automatiques en attente
```

L'installateur place les deux arborescences au niveau d'intégrité Medium (avec héritage) afin que le programme
puisse toujours enregistrer sa configuration sur n'importe quel compte Windows ; les fichiers `settings.json`
existants ne sont jamais écrasés. `Loop4Win.exe` est une application de sous-système GUI : son lancement
**n'ouvre aucune fenêtre de console**. Un lancement simple démarre le démon en arrière-plan (icône de zone de
notification + touche de déclenchement) ; `--settings` ouvre la fenêtre de réglages ; le raccourci du menu Démarrer
passe `--settings`. Quitter depuis le menu de la zone de notification arrête le démon en arrière-plan.

Désinstallation depuis `%LOCALAPPDATA%\Programs\Loop4Win` (ou Applications installées de Windows) :

```powershell
pwsh -NoProfile -File uninstall.ps1          # supprime programme, raccourci, entrée PATH, loop://, démarrage auto ; conserve %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # supprime aussi réglages/état/journaux/mises à jour (et l'ancien %LOCALAPPDATA%\Loop)
```

La mise à niveau depuis les anciennes versions est prise en charge : l'installateur arrête l'ancien démon, migre
les entrées `loop://` et de démarrage automatique qui pointent vers les anciens emplacements d'installation
(`%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`,
`%LOCALAPPDATA%\Programs\Loop`), et conserve les réglages existants. Au premier lancement, si
`%APPDATA%\Loop4Win\settings.json` n'existe pas encore, l'application copie `settings.json`, `ui-state.json` et
`stash-state.json` depuis l'ancienne racine `%APPDATA%\Loop` sans écraser les fichiers existants ;
`%LOCALAPPDATA%\Loop\ui-state.json` est également copié une fois si le nouvel état d'interface est absent. Les
anciens répertoires restent intacts (`uninstall.ps1 -Purge` supprime les anciennes données locales
`%LOCALAPPDATA%\Loop`). L'exécution directe de `target\release\Loop4Win.exe` pendant le développement utilise la
même racine de données `%APPDATA%\Loop4Win` ; définissez une fois l'intégrité Medium sur l'arborescence du projet/target
(`icacls . /setintegritylevel "(OI)(CI)M"` et `icacls target /setintegritylevel "(OI)(CI)M" /T`) si votre copie de
travail a hérité d'une intégrité Low depuis une sandbox.

## Architecture en une ligne

`loop-core` (logique pure) + `loop-win` (couche plateforme Win32) + `loop-app` (`Loop4Win.exe` : démon/réglages/premier démarrage/mises à jour) + `loop-cli` (`loop.exe`).

## Compiler et exécuter

Prérequis : Windows 10/11 (x64), Rust stable 1.85+ (édition 2024 ; `rust-toolchain.toml` l'installe automatiquement via rustup), PowerShell 7 (`pwsh`) pour les scripts d'installation/empaquetage. La couche Win32 est réservée à Windows ; `loop-core` reste du Rust pur.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # démon (sous-système GUI, sans console)
cargo run -p loop-app -- --settings                # interface de réglages
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` compile `loop-app`/`loop-cli`, prépare la charge utile dans `target/loop-setup-payload` et
recompile `loop-setup` avec `LOOP_PAYLOAD_DIR` pour que l'installateur monofichier intègre les mêmes binaires,
scripts et documents. Un clone neuf sans `dist/` ni `target/` compile et passe les tests normalement ; tant que
`package.ps1` n'a pas préparé la charge utile, la crate de l'installateur se rabat sur un espace réservé signalant
clairement « payload missing ».

## Mises à jour

`crates/loop-app/src/updater.rs` implémente le programme de mise à jour Windows décrit dans `docs/06-automation-cli.md` §12 :

- flux : GitHub Releases (`/releases/latest` pour stable, `/releases` pour le développement ; avec
  `LOOP_UPDATE_FEED_URL` ; `LOOP_SKIP_UPDATE_CHECK=1` désactive toutes les vérifications. Les flux par défaut
  pointent vers `https://api.github.com/repos/exrun/Loop4Win/releases` ; les forks peuvent remplacer l'URL du flux
  à l'exécution) ;
- réglages : `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (déjà présents dans `settings.json`) ;
- vérification : l'actif `.zip` doit porter un condensat `sha256:` ; les versions sans condensat sont ignorées ;
  le téléchargement est vérifié par rapport à celui-ci avant toute extraction ;
- installation : l'archive est extraite dans `%APPDATA%\Loop4Win\updates\<version>\`, les exécutables en cours
  sont renommés à côté (`*.old`) et les nouveaux déplacés — sans élévation ; les restes sont supprimés au prochain
  démarrage. HTTP passe par WinHTTP via un léger wrapper FFI (`WinHttpClient`), donc aucune crate TLS/HTTP n'est requise.

## Limites Windows connues (UIPI)

Un Loop non élevé ne peut pas déplacer ni focaliser les fenêtres exécutées en tant qu'administrateur.
Lancez Loop en tant qu'administrateur si vous devez gérer des fenêtres élevées.

Les différences macOS → Windows (gestes, autorisations, comportement de la zone de notification/barre de menus,
mises à jour, etc.) sont consignées dans les tableaux de `docs/02-architecture.md` §9 (W-01…W-31) et
`docs/09-windows-ux-adaptation.md` (U-01…U-21).

## Configuration

- Réglages / état : `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Journaux : `%APPDATA%\Loop4Win\logs\loop*.log` (`LOOP_LOG_DIR` pour le remplacer)
- Dépôt des mises à jour : `%APPDATA%\Loop4Win\updates`
- Répertoire du programme (par défaut de l'installateur) : `%LOCALAPPDATA%\Programs\Loop4Win` (racine de configuration : `%APPDATA%\Loop4Win`)

## Documentation

- `docs/00-README.md` — index, périmètre, ADR
- `docs/02-architecture.md` — architecture, interfaces, différences de plateforme (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, protocole de pipe, programme de mise à jour (§12)
- `docs/07-implementation-plan.md` — plan directeur à cases et lots parallèles
- `docs/08-ai-runbook.md` — manuel d'exécution
- `docs/09-windows-ux-adaptation.md` — adaptation UX Windows (U-01…U-21)
- `docs/release-checklist.md` — liste de contrôle de publication (M6-5)
- `docs/PUBLISHING.md` — étapes de publication GitHub, contrôles de version et vérification par clonage
- `CHANGELOG.md` — notes de version

## Licence

GPL-3.0-only. Voir `LICENSE`. Projet amont : `MrKai77/Loop` (GPL-3.0).

