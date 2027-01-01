# Loop4Win (Rust 포팅)

**언어:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | **한국어** | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Rust로 작성된 [MrKai77/Loop](https://github.com/MrKai77/Loop)의 Windows 포팅입니다.
우아한 창 관리: 트리거 키를 누른 채 마우스를 움직여 창을 배치하세요.
**저장소:** <https://github.com/exrun/Loop4Win> · **릴리스:** <https://github.com/exrun/Loop4Win/releases>

> **업스트림 / GPL 소스 저작자 표시.** Loop4Win은 [MrKai77/Loop](https://github.com/MrKai77/Loop)(macOS, GPL-3.0)의 독립적인 Windows 재구현이며 Swift 원본 코드를 포함하지 않습니다. 업스트림은 GPL-3.0으로 라이선스되며, 이 포트 또한 **GPL-3.0-only**로 배포됩니다(`LICENSE` 참조). 모든 릴리스의 해당 소스는 이 README가 포함된 저장소에 있습니다.

## 기능

- **방사형 메뉴 + 창 작업** — 트리거 키(기본값 `RAlt`)를 누른 채 마우스를 방향 또는 저장된 방사형 슬롯으로 움직인 뒤 놓으면: 반 화면, 1/4, 1/3, 최대화, 가운데 정렬, 크기 조절/순환, 사용자 지정 프레임, 보관(stash), 이전/다음 화면 등.
- **미리 보기 오버레이** — 실선 강조색 테두리의 플랫하고 반투명한 미리 보기 카드. 패딩, 모서리 둥글기, 테두리 설정을 지원하며 멀티 모니터 및 모니터별 DPI를 인식합니다.
- **키 바인딩, 제스처 및 자동화** — 구성 가능한 키 바인딩, 제목 표시줄 제스처, 순환 모드, `loop://` URL 스킴, 명명된 파이프 자동화 API, CLI(`loop.exe`).
- **설정 UI** — 플랫 비주얼 리프레시가 적용된 8개 탭 설정 창. 즉시 저장(`%APPDATA%\Loop4Win\settings.json`), Loop 궤도 마크와 SVG 탐색 아이콘, 그룹화 카드, 방사형/미리 보기의 실시간 미리 보기, Windows 라이트/다크 테마, 유효성 검사 및 경고, 최초 실행 온보딩 마법사를 제공합니다. 인터페이스 언어: Windows를 따르거나 설정 → 정보에서 14개 언어 중 하나를 선택합니다(`language` 설정, 간체/번체 중국어와 영어는 완전 수동 검수됨, 나머지는 macOS 파생 표).
- **강조색 설정** — `accentColorMode`가 Windows 개인 설정 강조색을 따르거나(`system`) 7가지 단색 사용자 지정 색(`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`) 중 하나를 사용합니다. 컨트롤, 선택 섹터, 미리 보기 테두리, 실시간 미리 보기, 런타임 Loop 아이콘에 반영됩니다.
- **플랫 오버레이** — 섹터 구분선이 있는 중립적인 방사형 링, 강조색 선택 섹터, 각 작업의 기하학적 글리프, 플랫 중앙 원판. 미리 보기 카드는 강조색 테두리와 플랫 채우기를 사용하며 흐림, 무거운 그림자, 그라데이션은 없습니다. 모서리 둥글기/두께 슬라이더와 고대비 모드는 계속 작동합니다.
- **트레이 아이콘, 자동 시작, 창 보관, 창 스냅**, 구성 가능한 트리거 지연, 제외 앱 등 — 업스트림 앱의 전체 `settings.json` 모델 지원.
- **비관리자 자체 업데이트** — GitHub Releases 확인(`updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`), `sha256:` 검증, `%APPDATA%\Loop4Win\updates` 아래 단계적 자체 교체(관리자 도우미 불필요).

## 설치 (설치 프로그램 exe 또는 릴리스 압축 파일)

[릴리스 페이지](https://github.com/exrun/Loop4Win/releases)에서 `Loop4WinSetup-<version>.exe` 또는 `Loop4Win-<version>.zip`을 다운로드한 뒤 다음 중 하나를 수행하세요.

1. `Loop4WinSetup-<version>.exe` 실행 — 단일 파일 GUI 설치 프로그램.
   `%LOCALAPPDATA%\Programs\Loop4Win`에 설치하며(자동 생성, `<user>`는 항상 현재 계정),
   시작 메뉴 바로 가기를 만들고 PATH, `loop://`, 설치 후 실행 옵션을 선택할 수 있습니다.
2. `Loop4Win-<version>.zip`의 압축을 풀고 실행:

```powershell
pwsh -NoProfile -File install.ps1                    # %LOCALAPPDATA%\Programs\Loop4Win에 설치하고 시작 메뉴 바로 가기 생성
pwsh -NoProfile -File install.ps1 -AddToPath         # %LOCALAPPDATA%\Programs\Loop4Win(loop.exe)을 사용자 PATH에도 추가
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # loop:// URL도 등록
```

설치 후 구조:

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            일별 loop*.log 파일
%APPDATA%\Loop4Win\updates\         대기 중인 자체 업데이트
```

설치 프로그램은 두 디렉터리 트리를 Medium 무결성 수준(상속 포함)으로 설정하므로 모든 Windows 계정에서
프로그램이 설정을 저장할 수 있습니다. 기존 `settings.json`은 절대 덮어쓰지 않습니다. `Loop4Win.exe`는
GUI 하위 시스템 앱이므로 실행해도 **콘솔 창이 열리지 않습니다**. 일반 실행은 백그라운드에서 데몬을
시작하며(트레이 아이콘 + 트리거 키), `--settings`는 설정 창을 열고 시작 메뉴 바로 가기는 `--settings`를
전달합니다. 트레이 메뉴에서 종료하면 백그라운드 데몬이 중지됩니다.

`%LOCALAPPDATA%\Programs\Loop4Win`(또는 Windows 설치된 앱)에서 제거:

```powershell
pwsh -NoProfile -File uninstall.ps1          # 프로그램, 바로 가기, PATH 항목, loop://, 자동 시작 제거; %APPDATA%\Loop4Win 유지
pwsh -NoProfile -File uninstall.ps1 -Purge   # 설정/상태/로그/업데이트도 제거(이전 %LOCALAPPDATA%\Loop 포함)
```

이전 버전에서의 업그레이드를 지원합니다. 설치 프로그램은 이전 데몬을 중지하고, 이전 설치 위치
(`%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`,
`%LOCALAPPDATA%\Programs\Loop`)를 가리키는 `loop://` 및 로그인 자동 시작 항목을 새 경로로 마이그레이션하며
기존 설정을 보존합니다. 최초 실행 시 `%APPDATA%\Loop4Win\settings.json`이 아직 없으면 앱은 이전
`%APPDATA%\Loop` 루트에서 `settings.json`, `ui-state.json`, `stash-state.json`을 기존 파일을 덮어쓰지 않고
복사합니다. 새 UI 상태가 없을 때는 `%LOCALAPPDATA%\Loop\ui-state.json`도 한 번 복사됩니다. 이전
디렉터리 자체는 그대로 유지됩니다(`uninstall.ps1 -Purge`가 이전 `%LOCALAPPDATA%\Loop` 로컬 데이터를 제거).
개발 중 `target\release\Loop4Win.exe`를 직접 실행해도 같은 `%APPDATA%\Loop4Win` 데이터 루트를 사용합니다.
체크아웃이 샌드박스에서 Low 무결성을 상속했다면 프로젝트/target 트리에 Medium 무결성을 한 번
설정하세요(`icacls . /setintegritylevel "(OI)(CI)M"` 및 `icacls target /setintegritylevel "(OI)(CI)M" /T`).

## 한 줄 아키텍처

`loop-core`(순수 로직) + `loop-win`(Win32 플랫폼 계층) + `loop-app`(`Loop4Win.exe`: 데몬/설정/온보딩/업데이트) + `loop-cli`(`loop.exe`).

## 빌드 및 실행

요구 사항: Windows 10/11(x64), Rust stable 1.85+(edition 2024, `rust-toolchain.toml`이 rustup을 통해 자동 설치), 설치/패키징 스크립트용 PowerShell 7(`pwsh`). Win32 계층은 Windows 전용이며 `loop-core`는 순수 Rust로 유지됩니다.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # 데몬(GUI 하위 시스템, 콘솔 없음)
cargo run -p loop-app -- --settings                # 설정 UI
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1`은 `loop-app`/`loop-cli`를 빌드하고 `target/loop-setup-payload`에 페이로드를 준비한 뒤
`LOOP_PAYLOAD_DIR`로 `loop-setup`을 다시 빌드하여 단일 파일 설치 프로그램이 동일한 바이너리, 스크립트,
문서를 포함하도록 합니다. `dist/` 또는 `target/`이 없는 새 클론도 정상적으로 빌드 및 테스트됩니다.
`package.ps1`이 페이로드를 준비하기 전에는 설치 프로그램 크레이트가 "payload missing"을 명확히 보고하는
자리 표시자로 대체됩니다.

## 업데이트

`crates/loop-app/src/updater.rs`는 `docs/06-automation-cli.md` §12에 설명된 Windows 업데이트 기능을 구현합니다.

- 피드: GitHub Releases(안정 채널 `/releases/latest`, 개발 채널 `/releases`; `LOOP_UPDATE_FEED_URL` 지원,
  `LOOP_SKIP_UPDATE_CHECK=1`은 모든 확인 비활성화. 기본 피드는
  `https://api.github.com/repos/exrun/Loop4Win/releases`; 포크는 런타임에 피드 URL을 재정의 가능);
- 설정: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (`settings.json`에 이미 포함);
- 검증: `.zip` 자산에 `sha256:` 다이제스트가 있어야 하며, 없는 릴리스는 건너뜁니다. 다운로드는 압축을
  풀기 전에 해당 다이제스트와 비교합니다.
- 설치: 아카이브를 `%APPDATA%\Loop4Win\updates\<version>\`에 풀고 실행 중인 실행 파일을 옆으로 이름을
  바꾼 뒤(`*.old`) 새 파일을 이동합니다 — 권한 상승 불필요. 남은 파일은 다음 시작 시 정리됩니다.
  HTTP는 얇은 FFI 래퍼인 WinHTTP(`WinHttpClient`)를 사용하므로 TLS/HTTP 크레이트가 필요 없습니다.

## Windows 알려진 제한(UIPI)

권한 상승하지 않은 Loop는 관리자 권한으로 실행 중인 창을 이동하거나 포커스할 수 없습니다.
권한 상승된 창을 관리해야 한다면 Loop를 관리자 권한으로 시작하세요.

macOS → Windows 차이(제스처, 권한, 트레이/메뉴 막대 동작, 업데이터 등)는
`docs/02-architecture.md` §9(W-01…W-31)와 `docs/09-windows-ux-adaptation.md`(U-01…U-21) 표에
정리되어 있습니다.

## 구성

- 설정 / 상태: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- 로그: `%APPDATA%\Loop4Win\logs\loop*.log`(`LOOP_LOG_DIR`로 재정의)
- 업데이트 대기: `%APPDATA%\Loop4Win\updates`
- 프로그램 디렉터리(설치 프로그램 기본값): `%LOCALAPPDATA%\Programs\Loop4Win`(구성 루트: `%APPDATA%\Loop4Win`)

## 문서

- `docs/00-README.md` — 색인, 범위, ADR
- `docs/02-architecture.md` — 아키텍처, 인터페이스, 플랫폼 차이(W-01…W-31)
- `docs/06-automation-cli.md` — CLI, 파이프 프로토콜, 업데이터(§12)
- `docs/07-implementation-plan.md` — 체크박스 마스터 계획 및 병렬 배치
- `docs/08-ai-runbook.md` — 실행 매뉴얼
- `docs/09-windows-ux-adaptation.md` — Windows UX 적응(U-01…U-21)
- `docs/release-checklist.md` — 릴리스 체크리스트(M6-5)
- `docs/PUBLISHING.md` — GitHub 게시 단계, 릴리스 확인, 클론 검증
- `CHANGELOG.md` — 릴리스 노트

## 라이선스

GPL-3.0-only. `LICENSE` 참조. 업스트림 프로젝트: `MrKai77/Loop`(GPL-3.0).

