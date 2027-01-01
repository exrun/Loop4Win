# Loop4Win（Rust 移植版）

**言語：** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | **日本語** | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Rust で書かれた [MrKai77/Loop](https://github.com/MrKai77/Loop) の Windows 移植版です。
ウィンドウ管理をエレガントに：トリガーキーを押したままマウスを動かして、ウィンドウを整列させます。
**リポジトリ：** <https://github.com/exrun/Loop4Win> · **リリース：** <https://github.com/exrun/Loop4Win/releases>

> **上流 / GPL ソースの帰属。** Loop4Win は [MrKai77/Loop](https://github.com/MrKai77/Loop)（macOS、GPL-3.0）の独立した再実装であり、Windows 向けです。Swift 版のコードは一切含みません。上流は GPL-3.0 でライセンスされ、本移植版も同様に **GPL-3.0-only** でリリースされています（`LICENSE` を参照）。各リリースに対応するソースは、この README があるリポジトリにあります。

## 機能

- **ラジアルメニュー + ウィンドウ操作** — トリガーキー（既定 `RAlt`）を押したままマウスを方向または保存済みのラジアルスロットへ移動し、離すと実行：半画面、4 分の 1、3 分の 1、最大化、中央寄せ、サイズ変更/サイクル、カスタムフレーム、スタッシュ、前/次の画面など。
- **プレビュー オーバーレイ** — 実線のアクセント枠を持つフラットで半透明なプレビューカード。余白、角丸、枠線の設定に対応し、マルチモニターとモニターごとの DPI に対応します。
- **キーバインド、ジェスチャー、自動化** — 設定可能なキーバインド、タイトルバージェスチャー、サイクルモード、`loop://` URL スキーム、名前付きパイプ自動化 API、CLI（`loop.exe`）。
- **設定 UI** — フラットなビジュアル刷新を施した 8 タブの設定ウィンドウ。即時保存（`%APPDATA%\Loop4Win\settings.json`）、Loop オービットマークと SVG ナビゲーションアイコン、グループ化カード、ラジアル/プレビューのライブプレビュー、Windows のライト/ダークテーマ、検証と警告、初回オンボーディングウィザードを備えます。UI 言語：Windows に従うか、「設定 → 概要」で 14 言語から選択できます（`language` 設定。簡体字中国語、繁体字中国語、英語は人手で完全確認済み、その他は macOS 由来のテーブル）。
- **アクセントカラーの設定** — `accentColorMode` を Windows の個人設定アクセントカラーに従わせる（`system`）か、7 色の単色カスタムカラー（`red/orange/yellow/green/cyan/blue/purple`、`customAccentColor`）から選べます。コントロール、選択セクター、プレビュー枠、ライブプレビュー、実行時の Loop アイコンに反映されます。
- **フラットなオーバーレイ** — セクター区切り線付きのニュートラルなラジアルリング、アクセントカラーの選択セクター、各アクションの幾何学グリフ、フラットな中央ディスク。プレビューカードはアクセントカラーの枠とフラット塗りつぶしで、ぼかし、強い影、グラデーションはありません。角丸/太さのスライダーと高コントラストモードは引き続き動作します。
- **トレイアイコン、自動起動、ウィンドウのスタッシュ、ウィンドウスナップ**、設定可能なトリガー遅延、除外アプリなど — 上流アプリの `settings.json` モデルを完全にサポート。
- **非管理者権限での自己更新** — GitHub Releases の確認（`updatesEnabled`、`automaticallyUpdate`、`includeDevelopmentVersions`）、`sha256:` 検証、`%APPDATA%\Loop4Win\updates` 配下での段階的な自己置換（管理者ヘルパー不要）。

## インストール（インストーラー exe またはリリースアーカイブ）

[リリースページ](https://github.com/exrun/Loop4Win/releases) から `Loop4WinSetup-<version>.exe` または `Loop4Win-<version>.zip` をダウンロードし、次のいずれかを実行します：

1. `Loop4WinSetup-<version>.exe` を実行 — 単一ファイルの GUI インストーラー。
   `%LOCALAPPDATA%\Programs\Loop4Win` にインストールし（自動作成、`<user>` は常に現在のアカウント）、
   スタートメニューのショートカットを作成します。PATH、`loop://`、インストール後の起動を選択できます。
2. `Loop4Win-<version>.zip` を展開して実行：

```powershell
pwsh -NoProfile -File install.ps1                    # %LOCALAPPDATA%\Programs\Loop4Win にインストールしスタートメニューにショートカットを作成
pwsh -NoProfile -File install.ps1 -AddToPath         # %LOCALAPPDATA%\Programs\Loop4Win（loop.exe）をユーザー PATH にも追加
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # loop:// URL も登録
```

インストール後の構成：

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            日次 loop*.log ファイル
%APPDATA%\Loop4Win\updates\         ステージング済みの自己更新
```

インストーラーは両方のディレクトリツリーを Medium 整合性レベル（継承あり）に設定するため、
どの Windows アカウントでも設定を保存できます。既存の `settings.json` が上書きされることは
ありません。`Loop4Win.exe` は GUI サブシステムのアプリケーションで、起動しても**コンソール
ウィンドウは開きません**。通常起動するとバックグラウンドでデーモン（トレイアイコン + トリガー
キー）を開始します。`--settings` は設定ウィンドウを開き、スタートメニューのショートカットは
`--settings` を渡します。トレイメニューの終了でバックグラウンド デーモンが停止します。

`%LOCALAPPDATA%\Programs\Loop4Win`（または Windows の「インストールされているアプリ」）から
アンインストール：

```powershell
pwsh -NoProfile -File uninstall.ps1          # プログラム、ショートカット、PATH 項目、loop://、自動起動を削除。%APPDATA%\Loop4Win は保持
pwsh -NoProfile -File uninstall.ps1 -Purge   # 設定/状態/ログ/更新も削除（旧 %LOCALAPPDATA%\Loop も含む）
```

旧バージョンからのアップグレードにも対応しています。インストーラーは古いデーモンを停止し、
旧インストール場所（`%APPDATA%\Loop`、`%APPDATA%\Loop\app`、`%LOCALAPPDATA%\Programs\LoopWindows`、
`%LOCALAPPDATA%\Programs\Loop`）を指す `loop://` とログイン自動起動のエントリを新しいパスへ移行し、
既存の設定を保持します。初回起動時、`%APPDATA%\Loop4Win\settings.json` がまだ存在しない場合、
アプリは旧 `%APPDATA%\Loop` ルートから `settings.json`、`ui-state.json`、`stash-state.json` を
既存ファイルを上書きせずにコピーします。新しい UI 状態が存在しない場合は
`%LOCALAPPDATA%\Loop\ui-state.json` も一度だけコピーされます。旧ディレクトリ自体はそのまま残り
ます（`uninstall.ps1 -Purge` が旧 `%LOCALAPPDATA%\Loop` のローカルデータを削除します）。開発中に
`target\release\Loop4Win.exe` を直接実行しても同じ `%APPDATA%\Loop4Win` データルートを使用します。
チェックアウトがサンドボックスから Low 整合性を継承している場合は、プロジェクト/target ツリーに
一度 Medium 整合性を設定してください（`icacls . /setintegritylevel "(OI)(CI)M"` と
`icacls target /setintegritylevel "(OI)(CI)M" /T`）。

## 一行アーキテクチャ

`loop-core`（純粋なロジック）+ `loop-win`（Win32 プラットフォーム層）+ `loop-app`（`Loop4Win.exe`：デーモン/設定/オンボーディング/アップデーター）+ `loop-cli`（`loop.exe`）。

## ビルドと実行

要件：Windows 10/11（x64）、Rust stable 1.85+（edition 2024。`rust-toolchain.toml` により rustup で自動導入）、インストール/パッケージスクリプト用の PowerShell 7（`pwsh`）。Win32 層は Windows 専用ですが、`loop-core` は純粋な Rust のままです。

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # デーモン（GUI サブシステム、コンソールなし）
cargo run -p loop-app -- --settings                # 設定 UI
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` は `loop-app`/`loop-cli` をビルドし、`target/loop-setup-payload` にペイロードを
配置して `LOOP_PAYLOAD_DIR` 付きで `loop-setup` を再ビルドするため、単一ファイル インストーラーに
同じバイナリ、スクリプト、ドキュメントが埋め込まれます。`dist/` や `target/` のない新しいクローン
でも通常どおりビルドとテストができます。`package.ps1` がペイロードを配置するまで、インストーラー
クレートは「payload missing」を明示するプレースホルダーにフォールバックします。

## 更新

`crates/loop-app/src/updater.rs` は `docs/06-automation-cli.md` §12 に記載の Windows 更新機能を実装しています：

- フィード：GitHub Releases（安定版 `/releases/latest`、開発版 `/releases`。
  `LOOP_UPDATE_FEED_URL` に対応。`LOOP_SKIP_UPDATE_CHECK=1` ですべての確認を無効化。既定のフィードは
  `https://api.github.com/repos/exrun/Loop4Win/releases`。フォークは実行時にフィード URL を上書き可能）；
- 設定：`updatesEnabled`、`automaticallyUpdate`、`includeDevelopmentVersions`
  （`settings.json` の一部）；
- 検証：`.zip` アセットに `sha256:` ダイジェストが必要。ないリリースはスキップされ、ダウンロードは
  解凍前に照合されます；
- インストール：アーカイブを `%APPDATA%\Loop4Win\updates\<version>\` に展開し、実行中の
  実行ファイルを横へリネーム（`*.old`）して新しいものを移動 — 昇格不要。残りは次回起動時に
  削除。HTTP は薄い FFI ラッパーの WinHTTP（`WinHttpClient`）を使うため、TLS/HTTP クレートは不要です。

## Windows の既知の制限（UIPI）

昇格していない Loop は、管理者として実行されているウィンドウを移動・フォーカスできません。
昇格ウィンドウを管理するには、Loop を管理者として起動してください。

macOS → Windows の差異（ジェスチャー、権限、トレイ/メニューバーの挙動、更新など）は
`docs/02-architecture.md` §9（W-01…W-31）と `docs/09-windows-ux-adaptation.md`
（U-01…U-21）の表に記載されています。

## 設定

- 設定 / 状態：`%APPDATA%\Loop4Win\settings.json`、`ui-state.json`、`stash-state.json`
- ログ：`%APPDATA%\Loop4Win\logs\loop*.log`（`LOOP_LOG_DIR` で上書き可能）
- 更新ステージング：`%APPDATA%\Loop4Win\updates`
- プログラム ディレクトリ（インストーラーの既定）：`%LOCALAPPDATA%\Programs\Loop4Win`（設定ルート：`%APPDATA%\Loop4Win`）

## ドキュメント

- `docs/00-README.md` — 索引、範囲、ADR
- `docs/02-architecture.md` — アーキテクチャ、インターフェース、プラットフォーム差異（W-01…W-31）
- `docs/06-automation-cli.md` — CLI、パイプ プロトコル、更新（§12）
- `docs/07-implementation-plan.md` — チェックボックス式マスタープランと並列バッチ
- `docs/08-ai-runbook.md` — 実行マニュアル
- `docs/09-windows-ux-adaptation.md` — Windows UX 適応（U-01…U-21）
- `docs/release-checklist.md` — リリース チェックリスト（M6-5）
- `docs/PUBLISHING.md` — GitHub 公開手順、リリース確認、クローン検証
- `CHANGELOG.md` — リリース ノート

## ライセンス

GPL-3.0-only。`LICENSE` を参照。上流プロジェクト：`MrKai77/Loop`（GPL-3.0）。

