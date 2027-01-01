# Loop4Win (port a Rust)

**Idiomas:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | **Español** | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Un port para Windows de [MrKai77/Loop](https://github.com/MrKai77/Loop) escrito en Rust.
Gestión de ventanas hecha elegante: mantén pulsada la tecla de activación, mueve el mouse y organiza las ventanas.
**Repositorio:** <https://github.com/exrun/Loop4Win> · **Versiones:** <https://github.com/exrun/Loop4Win/releases>

> **Atribución upstream / del código fuente GPL.** Loop4Win es una reimplementación
> independiente de [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0)
> para Windows; no comparte código con el original en Swift. El proyecto upstream está
> licenciado bajo GPL-3.0 y este port se publica también bajo **GPL-3.0-only** (véase
> `LICENSE`). El código fuente correspondiente de cada versión es el repositorio en el
> que se distribuye este README.

## Características

- **Menú radial + acciones de ventana** — mantén pulsada la tecla de activación (por
  defecto `RAlt`), mueve el mouse hacia una dirección o una ranura radial guardada y
  suéltala: mitades, cuartos, tercios, maximizar, centrar, tamaño/ciclo, marcos
  personalizados, stash, pantalla siguiente/anterior y mucho más.
- **Superposición de vista previa** — tarjeta de vista previa plana y translúcida con
  borde sólido en el color de acento, ajustes de relleno, radio de esquinas y borde, y
  compatible con varios monitores y con DPI por monitor.
- **Atajos de teclado, gestos y automatización** — atajos configurables, gestos en la
  barra de título, modo ciclo, esquema de URL `loop://`, API de automatización mediante
  named pipe y una CLI (`loop.exe`).
- **Interfaz de configuración** — ventana de configuración de ocho pestañas, plana y con
  un diseño visual renovado, guardado instantáneo
  (`%APPDATA%\Loop4Win\settings.json`), la marca orbital de Loop e iconos de navegación
  SVG, tarjetas agrupadas, vistas previas en vivo del menú radial y de la vista previa,
  tema claro/oscuro de Windows, validaciones y avisos, además de un asistente de
  bienvenida para el primer inicio. Idiomas de la interfaz: seguir a Windows o elegir
  uno de los 14 idiomas en Configuración → Acerca de (ajuste `language`; chino
  simplificado, chino tradicional e inglés revisados a mano por completo; las demás
  tablas proceden de macOS).
- **Color de acento configurable** — `accentColorMode` sigue el color de acento de
  personalización de Windows (`system`) o usa uno de los 7 colores sólidos
  personalizados (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`);
  controla los controles, los sectores seleccionados, el borde de la vista previa, las
  vistas previas en vivo y el icono de Loop en tiempo de ejecución.
- **Superposiciones planas** — anillo radial neutro y limpio con divisores de sector,
  sector seleccionado en color de acento sólido, glifos geométricos para cada acción y
  un disco central plano; tarjeta de vista previa con borde sólido en el color de acento
  y relleno plano; sin desenfoque, sombras pesadas ni degradados. Los deslizadores de
  radio de esquinas/grosor y el modo de alto contraste siguen funcionando.
- **Icono en la bandeja, inicio automático, stash de ventanas, ajuste de ventanas**,
  retardo de activación configurable, aplicaciones excluidas y mucho más — el modelo
  completo de `settings.json` de la aplicación upstream.
- **Autoactualización sin elevación** — comprobación de GitHub Releases
  (`updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`), verificación
  `sha256:` y autorreemplazo preparado en `%APPDATA%\Loop4Win\updates` (sin asistente
  de administrador).

## Instalación (ejecutable de instalación o archivo de la versión)

Descarga `Loop4WinSetup-<version>.exe` o `Loop4Win-<version>.zip` desde la [página de versiones](https://github.com/exrun/Loop4Win/releases) y sigue una de estas opciones:

1. Ejecuta `Loop4WinSetup-<version>.exe` — instalador GUI de un solo archivo. Se instala en
   `%LOCALAPPDATA%\Programs\Loop4Win` (se crea automáticamente; `<user>` es siempre la
   cuenta actual), crea el acceso directo en el menú Inicio y te permite elegir las
   opciones de PATH, `loop://` y ejecutar tras la instalación.
2. Descomprime `Loop4Win-<version>.zip` y ejecuta:

```powershell
pwsh -NoProfile -File install.ps1                    # instala en %LOCALAPPDATA%\Programs\Loop4Win + acceso directo en el menú Inicio
pwsh -NoProfile -File install.ps1 -AddToPath         # además añade %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) al PATH del usuario
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # además registra las URL loop://
```

Estructura tras la instalación:

```
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            archivos diarios loop*.log
%APPDATA%\Loop4Win\updates\         autoactualizaciones preparadas
```

El instalador establece ambos árboles de directorios en integridad Media (con herencia)
para que el programa siempre pueda guardar su configuración en cualquier cuenta de
Windows; los archivos `settings.json` existentes nunca se sobrescriben. `Loop4Win.exe` es
una aplicación de subsistema GUI: al iniciarla **no se abre ninguna ventana de consola**.
Un inicio normal arranca el daemon en segundo plano (icono en la bandeja + tecla de
activación); `--settings` abre la ventana de configuración; el acceso directo del menú
Inicio pasa `--settings`. La opción Salir del menú de la bandeja detiene el daemon en
segundo plano.

Desinstalación desde `%LOCALAPPDATA%\Programs\Loop4Win` (o Aplicaciones instaladas de Windows):

```powershell
pwsh -NoProfile -File uninstall.ps1          # elimina el programa, el acceso directo, la entrada de PATH, loop:// y el inicio automático; conserva %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # elimina además configuración/estado/logs/actualizaciones (y el antiguo %LOCALAPPDATA%\Loop)
```

La actualización desde compilaciones anteriores está contemplada: el instalador detiene el
daemon antiguo, migra las entradas de `loop://` y de inicio automático de sesión que
apuntan a ubicaciones de instalación heredadas (`%APPDATA%\Loop`, `%APPDATA%\Loop\app`,
`%LOCALAPPDATA%\Programs\LoopWindows`, `%LOCALAPPDATA%\Programs\Loop`) y conserva la
configuración existente. En el primer inicio, si `%APPDATA%\Loop4Win\settings.json`
todavía no existe, la aplicación copia `settings.json`, `ui-state.json` y
`stash-state.json` desde la raíz heredada `%APPDATA%\Loop` sin sobrescribir los archivos
existentes; `%LOCALAPPDATA%\Loop\ui-state.json` también se copia una vez cuando falta el
nuevo estado de la interfaz. Los directorios heredados se dejan intactos
(`uninstall.ps1 -Purge` elimina los datos locales heredados de `%LOCALAPPDATA%\Loop`).
Ejecutar `target\release\Loop4Win.exe` directamente durante el desarrollo sigue usando la
misma raíz de datos `%APPDATA%\Loop4Win`; establece una vez la integridad Media en el árbol
del proyecto/target (`icacls . /setintegritylevel "(OI)(CI)M"` y `icacls target /setintegritylevel "(OI)(CI)M" /T`)
si tu copia de trabajo heredó integridad Baja de un entorno aislado.


## Arquitectura en una línea

`loop-core` (lógica pura) + `loop-win` (capa de plataforma Win32) + `loop-app` (`Loop4Win.exe`: daemon/configuración/bienvenida/actualizador) + `loop-cli` (`loop.exe`).

## Compilar y ejecutar

Requisitos: Windows 10/11 (x64), Rust stable 1.85+ (edition 2024; instalado automáticamente por `rust-toolchain.toml` mediante rustup), PowerShell 7 (`pwsh`) para los scripts de instalación/empaquetado. La capa Win32 solo funciona en Windows; `loop-core` sigue siendo Rust puro.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # daemon (subsistema GUI, sin consola)
cargo run -p loop-app -- --settings                # interfaz de configuración
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` compila `loop-app`/`loop-cli`, prepara la carga en `target/loop-setup-payload` y vuelve a compilar `loop-setup` con `LOOP_PAYLOAD_DIR` para que el instalador de un solo archivo incluya los mismos binarios, scripts y documentos. Un clon recién hecho sin `dist/` ni `target/` compila y pasa las pruebas con normalidad; hasta que `package.ps1` prepara la carga, el crate del instalador recurre a un marcador "payload missing" que se informa claramente.

## Actualizaciones

`crates/loop-app/src/updater.rs` implementa el actualizador de Windows descrito en
`docs/06-automation-cli.md` §12:

- fuente: GitHub Releases (`/releases/latest` para estable, `/releases` para desarrollo;
  con `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1` desactiva todas las
  comprobaciones. Las fuentes predeterminadas apuntan a
  `https://api.github.com/repos/exrun/Loop4Win/releases`; los forks pueden sobrescribir
  la URL de la fuente en tiempo de ejecución);
- ajustes: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (ya forman parte de `settings.json`);
- verificación: el recurso `.zip` debe llevar un resumen `sha256:`; las versiones que no
  lo tengan se omiten; la descarga se comprueba contra ese resumen antes de extraer
  nada;
- instalación: el archivo se extrae en `%APPDATA%\Loop4Win\updates\<version>\`, los
  ejecutables en uso se renombran a un lado (`*.old`) y los nuevos se mueven a su lugar —
  sin elevación; los restos se eliminan en el siguiente inicio. HTTP se implementa con
  WinHTTP mediante un envoltorio FFI fino (`WinHttpClient`), por lo que no se necesita
  ningún crate de TLS/HTTP.

## Limitaciones conocidas de Windows (UIPI)

Un Loop sin elevación no puede mover ni enfocar ventanas que se ejecutan como
administrador. Inicia Loop como administrador si necesitas gestionar ventanas elevadas.

Las diferencias macOS → Windows (gestos, permisos, comportamiento de la bandeja/barra de
menús, actualizador, …) están registradas en la tabla de `docs/02-architecture.md` §9
(W-01…W-31) y en `docs/09-windows-ux-adaptation.md` (U-01…U-21).

## Configuración

- Configuración / estado: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Logs: `%APPDATA%\Loop4Win\logs\loop*.log` (se puede sobrescribir con `LOOP_LOG_DIR`)
- Preparación de actualizaciones: `%APPDATA%\Loop4Win\updates`
- Directorio del programa (predeterminado del instalador): `%LOCALAPPDATA%\Programs\Loop4Win` (raíz de configuración: `%APPDATA%\Loop4Win`)

## Documentación

- `docs/00-README.md` — índice, alcance, ADR
- `docs/02-architecture.md` — arquitectura, interfaces, diferencias de plataforma (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, protocolo de pipe, actualizador (§12)
- `docs/07-implementation-plan.md` — plan maestro con casillas y lotes paralelos
- `docs/08-ai-runbook.md` — manual de ejecución
- `docs/09-windows-ux-adaptation.md` — adaptación de la UX de Windows (U-01…U-21)
- `docs/release-checklist.md` — lista de verificación de versiones (M6-5)
- `docs/PUBLISHING.md` — pasos de publicación en GitHub, comprobaciones de la versión y verificación del clon
- `CHANGELOG.md` — notas de la versión

## Licencia

GPL-3.0-only. Véase `LICENSE`. Proyecto upstream: `MrKai77/Loop` (GPL-3.0).
