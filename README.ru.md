# Loop4Win (порт на Rust)

**Языки:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | **Русский** | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Порт [MrKai77/Loop](https://github.com/MrKai77/Loop) для Windows, написанный на Rust.
Управление окнами, ставшее элегантным: зажмите клавишу-триггер, двигайте мышь, расставляйте окна.
**Репозиторий:** <https://github.com/exrun/Loop4Win> · **Релизы:** <https://github.com/exrun/Loop4Win/releases>

> **Атрибуция исходного кода / GPL.** Loop4Win — независимая переработка
> [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0) для Windows;
> он не содержит кода из Swift-оригинала. Апстрим распространяется под лицензией
> GPL-3.0, и этот порт также выпускается под **GPL-3.0-only** (см. `LICENSE`).
> Соответствующий исходный код каждого релиза — это репозиторий, в котором
> находится этот README.

## Возможности

- **Радиальное меню + действия с окнами** — зажмите клавишу-триггер (по умолчанию `RAlt`),
  ведите мышь по направлению или к сохранённому радиальному слоту и отпустите: половины,
  четверти, трети, максимизация, центрирование, размер/цикл, собственные рамки окон,
  «карман» (stash), следующий/предыдущий экран и многое другое.
- **Оверлей предпросмотра** — плоская полупрозрачная карточка предпросмотра со сплошной
  рамкой акцентного цвета; настраиваются отступы, радиус скругления и толщина рамки;
  поддержка нескольких мониторов и DPI отдельно для каждого монитора.
- **Горячие клавиши, жесты и автоматизация** — настраиваемые горячие клавиши, жесты на
  заголовке окна, режим цикла, схема URL `loop://`, API автоматизации через именованный
  канал и CLI (`loop.exe`).
- **Интерфейс настроек** — плоское окно настроек в стиле visual refresh с восемью вкладками
  и мгновенным сохранением (`%APPDATA%\Loop4Win\settings.json`), знак орбиты Loop и
  SVG-иконки навигации, сгруппированные карточки, живые превью радиального меню и
  предпросмотра, светлая/тёмная тема Windows, проверки и предупреждения, а также мастер
  первоначальной настройки при первом запуске. Языки интерфейса: как в Windows или один из
  14 языков в разделе «Настройки → О программе» (параметр `language`; упрощённый и
  традиционный китайский и английский полностью вычитаны вручную, остальные таблицы
  перенесены из macOS).
- **Настраиваемый акцентный цвет** — `accentColorMode` следует акцентному цвету
  персонализации Windows (`system`) или использует один из 7 сплошных пользовательских
  цветов (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`); он определяет
  цвета элементов управления, выбранных секторов, рамки предпросмотра, живых превью и
  значка Loop во время работы.
- **Плоские оверлеи** — чистое нейтральное радиальное кольцо с разделителями секторов,
  выбранный сектор со сплошной акцентной заливкой, геометрические глифы для каждого действия
  и плоский центральный диск; карточка предпросмотра со сплошной акцентной рамкой и плоской
  заливкой; никакого размытия, тяжёлых теней или градиентов. Ползунки радиуса скругления и
  толщины, а также режим высокой контрастности по-прежнему работают.
- **Значок в трее, автозапуск, «карман» для окон, привязка окон**, настраиваемая задержка
  триггера, исключённые приложения и другое — полная модель `settings.json` оригинального
  приложения.
- **Самообновление без прав администратора** — проверка GitHub Releases (`updatesEnabled`,
  `automaticallyUpdate`, `includeDevelopmentVersions`), проверка `sha256:` и поэтапная
  самозамена в `%APPDATA%\Loop4Win\updates` (без вспомогательного компонента с правами
  администратора).

## Установка (exe-установщик или архив релиза)

Скачайте `Loop4WinSetup-<version>.exe` или `Loop4Win-<version>.zip` со [страницы релизов](https://github.com/exrun/Loop4Win/releases) и выберите один из вариантов:

1. Запустите `Loop4WinSetup-<version>.exe` — однофайловый GUI-установщик. Он устанавливает
   программу в `%LOCALAPPDATA%\Programs\Loop4Win` (создаётся автоматически; `<user>` — всегда
   текущая учётная запись), создаёт ярлык в меню «Пуск» и позволяет выбрать параметры
   PATH, `loop://` и запуска после установки.
2. Распакуйте `Loop4Win-<version>.zip` и выполните:

```powershell
pwsh -NoProfile -File install.ps1                    # устанавливает в %LOCALAPPDATA%\Programs\Loop4Win + ярлык в меню «Пуск»
pwsh -NoProfile -File install.ps1 -AddToPath         # также добавляет %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) в пользовательский PATH
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # также регистрирует URL loop://
```

Расположение после установки:

```
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            ежедневные файлы loop*.log
%APPDATA%\Loop4Win\updates\         поэтапные самообновления
```

Установщик задаёт обоим деревьям каталогов средний уровень целостности (Medium, с
наследованием), чтобы программа могла всегда сохранять конфигурацию в любой учётной записи
Windows; существующие файлы `settings.json` никогда не перезаписываются. `Loop4Win.exe` —
приложение GUI-подсистемы: при запуске **окно консоли не открывается**. Обычный запуск
стартует демон в фоне (значок в трее + клавиша-триггер); `--settings` открывает окно
настроек; ярлык в меню «Пуск» передаёт `--settings`. Команда выхода в меню трея
останавливает фоновый демон.

Удаление из `%LOCALAPPDATA%\Programs\Loop4Win` (или через «Установленные приложения» Windows):

```powershell
pwsh -NoProfile -File uninstall.ps1          # удаляет программу, ярлык, запись в PATH, loop://, автозапуск; сохраняет %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # также удаляет настройки/состояние/логи/обновления (и устаревший %LOCALAPPDATA%\Loop)
```

Обновление с более ранних сборок поддерживается: установщик останавливает старый демон,
переносит записи `loop://` и автозапуска при входе, указывающие на прежние места установки
(`%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`,
`%LOCALAPPDATA%\Programs\Loop`), и сохраняет существующие настройки. При первом запуске, если
`%APPDATA%\Loop4Win\settings.json` ещё не существует, приложение копирует `settings.json`,
`ui-state.json` и `stash-state.json` из прежнего корня `%APPDATA%\Loop`, не перезаписывая
существующие файлы; `%LOCALAPPDATA%\Loop\ui-state.json` также копируется один раз, если новое
состояние UI отсутствует. Сами старые каталоги остаются нетронутыми
(`uninstall.ps1 -Purge` удаляет локальные данные старого `%LOCALAPPDATA%\Loop`). Запуск
`target\release\Loop4Win.exe` напрямую во время разработки по-прежнему использует тот же
корень данных `%APPDATA%\Loop4Win`; один раз задайте средний уровень целостности для дерева
проекта/target (`icacls . /setintegritylevel "(OI)(CI)M"` и
`icacls target /setintegritylevel "(OI)(CI)M" /T`), если ваша рабочая копия унаследовала
низкий уровень целостности (Low) из песочницы.


## Архитектура в одну строку

`loop-core` (чистая логика) + `loop-win` (платформенный слой Win32) + `loop-app` (`Loop4Win.exe`: демон/настройки/первый запуск/обновление) + `loop-cli` (`loop.exe`).

## Сборка и запуск

Требования: Windows 10/11 (x64), Rust stable 1.85+ (edition 2024; устанавливается автоматически посредством `rust-toolchain.toml` через rustup), PowerShell 7 (`pwsh`) для скриптов установки и упаковки. Слой Win32 работает только в Windows; `loop-core` остаётся чистым Rust.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # демон (GUI-подсистема, без консоли)
cargo run -p loop-app -- --settings                # интерфейс настроек
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` собирает `loop-app`/`loop-cli`, размещает полезную нагрузку в `target/loop-setup-payload` и пересобирает `loop-setup` с `LOOP_PAYLOAD_DIR`, чтобы однофайловый установщик встраивал те же бинарники, скрипты и документацию. Свежая копия без `dist/` и `target/` собирается и тестируется обычным образом; crate установщика откатывается к явно сообщаемой заглушке «payload missing», пока `package.ps1` не разместит полезную нагрузку.

## Обновления

`crates/loop-app/src/updater.rs` реализует Windows-обновление, описанное в
`docs/06-automation-cli.md` §12:

- источник: GitHub Releases (`/releases/latest` для стабильных, `/releases` для
  разрабатываемых версий; поддерживается `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1`
  отключает все проверки. Источники по умолчанию указывают на
  `https://api.github.com/repos/exrun/Loop4Win/releases`; форки могут переопределить URL
  источника во время выполнения);
- параметры: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (уже входят в `settings.json`);
- проверка: актив `.zip` должен содержать дайджест `sha256:`; релизы без него
  пропускаются; загрузка проверяется по нему до извлечения чего-либо;
- установка: архив извлекается в `%APPDATA%\Loop4Win\updates\<version>\`, запущенные
  исполняемые файлы переименовываются в сторону (`*.old`), а новые перемещаются на их
  место — без повышения прав; остатки удаляются при следующем запуске. HTTP реализован через
  WinHTTP с тонкой FFI-обёрткой (`WinHttpClient`), поэтому crate для TLS/HTTP не требуется.

## Известные ограничения Windows (UIPI)

Loop без повышенных прав не может перемещать или активировать окна, запущенные от имени
администратора. Запустите Loop от имени администратора, если нужно управлять такими окнами.

Различия macOS → Windows (жесты, разрешения, поведение трея/строки меню, обновление, …)
перечислены в таблице в `docs/02-architecture.md` §9 (W-01…W-31)
и в `docs/09-windows-ux-adaptation.md` (U-01…U-21).

## Конфигурация

- Настройки / состояние: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Логи: `%APPDATA%\Loop4Win\logs\loop*.log` (переопределяется `LOOP_LOG_DIR`)
- Размещение обновлений: `%APPDATA%\Loop4Win\updates`
- Каталог программы (по умолчанию у установщика): `%LOCALAPPDATA%\Programs\Loop4Win` (корень конфигурации: `%APPDATA%\Loop4Win`)

## Документация

- `docs/00-README.md` — указатель, охват, ADR
- `docs/02-architecture.md` — архитектура, интерфейсы, различия платформ (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, протокол канала, обновление (§12)
- `docs/07-implementation-plan.md` — генеральный план с чекбоксами и параллельные пакеты
- `docs/08-ai-runbook.md` — руководство по выполнению
- `docs/09-windows-ux-adaptation.md` — адаптация UX для Windows (U-01…U-21)
- `docs/release-checklist.md` — чек-лист релиза (M6-5)
- `docs/PUBLISHING.md` — шаги публикации в GitHub, проверки релиза и проверка клона
- `CHANGELOG.md` — примечания к релизам

## Лицензия

GPL-3.0-only. См. `LICENSE`. Исходный проект: `MrKai77/Loop` (GPL-3.0).
