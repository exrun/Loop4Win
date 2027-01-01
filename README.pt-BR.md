# Loop4Win (porte em Rust)

**Idiomas:** [English](README.md) | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | **Português (Brasil)** | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

Uma versão para Windows do [MrKai77/Loop](https://github.com/MrKai77/Loop) escrita em Rust.
Gerenciamento de janelas com elegância: segure a tecla de gatilho, mova o mouse, organize as janelas.
**Repositório:** <https://github.com/exrun/Loop4Win> · **Releases:** <https://github.com/exrun/Loop4Win/releases>

> **Atribuição upstream / código-fonte GPL.** O Loop4Win é uma reimplementação independente do
> [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0) para Windows; não compartilha
> nenhum código com o original em Swift. O upstream é licenciado sob GPL-3.0 e este porte também é
> distribuído sob **GPL-3.0-only** (veja `LICENSE`). O código-fonte correspondente de cada release é
> o repositório no qual este README é publicado.

## Recursos

- **Menu radial + ações de janela** — segure a tecla de gatilho (padrão `RAlt`), mova o mouse em
  direção a uma direção ou a um slot radial salvo e solte: metades, quartos, terços, maximizar,
  centralizar, redimensionar/alternar, quadros personalizados, guardar (stash), tela
  anterior/próxima e mais.
- **Sobreposição de pré-visualização** — cartão de pré-visualização plano e translúcido com borda de
  destaque sólida, configurações de preenchimento (padding), raio de canto e borda, com suporte a
  vários monitores e DPI por monitor.
- **Atalhos de teclado, gestos e automação** — atalhos configuráveis, gestos na barra de título,
  modo de ciclo, esquema de URL `loop://`, API de automação por pipe nomeado e uma CLI (`loop.exe`).
- **Interface de configurações** — janela de configurações plana, com renovação visual e oito abas,
  com salvamento instantâneo (`%APPDATA%\Loop4Win\settings.json`), a marca de órbita do Loop e
  ícones de navegação SVG, cartões agrupados, pré-visualizações ao vivo do menu radial e da
  pré-visualização, tema claro/escuro do Windows, validação e avisos, além de um assistente de
  integração na primeira execução. Idiomas da interface: seguir o Windows ou escolher um dos 14
  idiomas em Configurações → Sobre (ajuste `language`; chinês simplificado/tradicional e inglês
  totalmente revisados à mão; as demais tabelas derivam do macOS).
- **Cor de destaque configurável** — `accentColorMode` segue a cor de destaque de personalização do
  Windows (`system`) ou usa uma das 7 cores sólidas personalizadas
  (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`); controla controles, setores
  selecionados, borda da pré-visualização, pré-visualizações ao vivo e o ícone do Loop em tempo de
  execução.
- **Sobreposições planas** — anel radial neutro e limpo com divisórias de segmento, setor selecionado
  em destaque sólido, glifos geométricos de ação para cada ação e um disco central plano; cartão de
  pré-visualização com borda de destaque sólida e preenchimento plano; sem desfoque, sombras
  pesadas ou gradientes. Os controles deslizantes de raio de canto/espessura e o modo de alto
  contraste continuam funcionando.
- **Ícone de bandeja, inicialização automática, stash de janelas, encaixe de janelas**, atraso de
  gatilho configurável, aplicativos excluídos e mais — o modelo completo de `settings.json` do
  aplicativo upstream.
- **Atualização automática sem elevação** — verificação em GitHub Releases (`updatesEnabled`,
  `automaticallyUpdate`, `includeDevelopmentVersions`), verificação `sha256:` e autorreposição por
  etapas em `%APPDATA%\Loop4Win\updates` (sem auxiliar de administrador).

## Instalação (exe do instalador ou arquivo de release)

Baixe `Loop4WinSetup-<version>.exe` ou `Loop4Win-<version>.zip` na [página de releases](https://github.com/exrun/Loop4Win/releases) e siga uma das opções:

1. Execute `Loop4WinSetup-<version>.exe` — instalador gráfico de arquivo único. Instala em
   `%LOCALAPPDATA%\Programs\Loop4Win` (criado automaticamente; `<user>` é sempre a conta atual),
   cria o atalho no Menu Iniciar e permite escolher as opções de PATH, `loop://` e de iniciar após a
   instalação.
2. Descompacte `Loop4Win-<version>.zip` e execute:

```powershell
pwsh -NoProfile -File install.ps1                    # instala em %LOCALAPPDATA%\Programs\Loop4Win + atalho no Menu Iniciar
pwsh -NoProfile -File install.ps1 -AddToPath         # também coloca %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) no PATH do usuário
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # também registra URLs loop://
```

Estrutura após a instalação:

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            arquivos loop*.log diários
%APPDATA%\Loop4Win\updates\         autoatualizações preparadas
```

O instalador define as duas árvores para integridade Medium (com herança) para que o programa possa
sempre salvar sua configuração em qualquer conta do Windows; arquivos `settings.json` existentes
nunca são sobrescritos. `Loop4Win.exe` é um aplicativo de subsistema GUI: executá-lo **não abre
nenhuma janela de console**. Uma execução simples inicia o daemon em segundo plano (ícone de bandeja
+ tecla de gatilho); `--settings` abre a janela de configurações; o atalho do Menu Iniciar passa
`--settings`. Sair pelo menu da bandeja interrompe o daemon em segundo plano.

Desinstalar de `%LOCALAPPDATA%\Programs\Loop4Win` (ou de Aplicativos instalados do Windows):

```powershell
pwsh -NoProfile -File uninstall.ps1          # remove programa, atalho, entrada no PATH, loop://, autostart; mantém %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # também remove configurações/estado/logs/atualizações (e o legado %LOCALAPPDATA%\Loop)
```

A atualização a partir de builds anteriores é tratada: o instalador interrompe o daemon antigo, migra
`loop://` e entradas de autostart de logon que apontam para locais de instalação legados
(`%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`,
`%LOCALAPPDATA%\Programs\Loop`) e preserva as configurações existentes. Na primeira execução, se
`%APPDATA%\Loop4Win\settings.json` ainda não existir, o aplicativo copia `settings.json`,
`ui-state.json` e `stash-state.json` da raiz legada `%APPDATA%\Loop` sem sobrescrever arquivos
existentes; `%LOCALAPPDATA%\Loop\ui-state.json` também é copiado uma vez quando o novo estado da UI
está ausente. Os próprios diretórios legados permanecem intactos
(`uninstall.ps1 -Purge` remove os dados locais legados de `%LOCALAPPDATA%\Loop`). Executar
`target\release\Loop4Win.exe` diretamente durante o desenvolvimento ainda usa a mesma raiz de dados
`%APPDATA%\Loop4Win`; defina a integridade Medium uma vez na árvore do projeto/target
(`icacls . /setintegritylevel "(OI)(CI)M"` e `icacls target /setintegritylevel "(OI)(CI)M" /T`) se
o seu checkout herdou integridade Low de uma sandbox.


## Arquitetura em uma linha

`loop-core` (lógica pura) + `loop-win` (camada de plataforma Win32) + `loop-app` (`Loop4Win.exe`: daemon/configurações/onboarding/atualizador) + `loop-cli` (`loop.exe`).

## Compilar e executar

Requisitos: Windows 10/11 (x64), Rust estável 1.85+ (edição 2024; instalado automaticamente pelo `rust-toolchain.toml` via rustup), PowerShell 7 (`pwsh`) para os scripts de instalação/pacote. A camada Win32 é exclusiva do Windows; `loop-core` continua em Rust puro.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # daemon (subsistema GUI, sem console)
cargo run -p loop-app -- --settings                # interface de configurações
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` compila `loop-app`/`loop-cli`, prepara o payload em `target/loop-setup-payload` e recompila `loop-setup` com `LOOP_PAYLOAD_DIR`, para que o instalador de arquivo único embuta os mesmos binários, scripts e documentos. Um clone novo sem `dist/` ou `target/` compila e testa normalmente; o crate do instalador recorre a um placeholder de "payload missing" claramente relatado até que `package.ps1` prepare o payload.

## Atualizações

`crates/loop-app/src/updater.rs` implementa o atualizador do Windows descrito em
`docs/06-automation-cli.md` §12:

- feed: GitHub Releases (`/releases/latest` para estável, `/releases` para desenvolvimento;
  com `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1` desativa todas as verificações. Os feeds
  padrão apontam para `https://api.github.com/repos/exrun/Loop4Win/releases`; forks podem
  substituir a URL do feed em tempo de execução;
- configurações: `updatesEnabled`, `automaticallyUpdate`, `includeDevelopmentVersions`
  (já fazem parte de `settings.json`);
- verificação: o ativo `.zip` deve conter um digest `sha256:`; releases sem ele
  são ignoradas; o download é verificado de acordo com ele antes de qualquer extração;
- instalação: o arquivo é extraído em `%APPDATA%\Loop4Win\updates\<version>\`,
  os executáveis em execução são renomeados (`*.old`) e os novos são movidos para o lugar — sem
  elevação; os restos são removidos na próxima inicialização. O HTTP usa WinHTTP por meio de um fino
  wrapper FFI (`WinHttpClient`), de modo que nenhum crate de TLS/HTTP é necessário.

## Limitações conhecidas do Windows (UIPI)

Um Loop sem elevação não pode mover ou focar janelas executadas como administrador.
Inicie o Loop como administrador se precisar gerenciar janelas elevadas.

As diferenças macOS → Windows (gestos, permissões, comportamento de bandeja/barra de menus,
atualizador, …) estão registradas na tabela em `docs/02-architecture.md` §9 (W-01…W-31)
e em `docs/09-windows-ux-adaptation.md` (U-01…U-21).

## Configuração

- Configurações / estado: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Logs: `%APPDATA%\Loop4Win\logs\loop*.log` (substituível por `LOOP_LOG_DIR`)
- Preparação de atualizações: `%APPDATA%\Loop4Win\updates`
- Diretório do programa (padrão do instalador): `%LOCALAPPDATA%\Programs\Loop4Win` (raiz de configuração: `%APPDATA%\Loop4Win`)

## Documentação

- `docs/00-README.md` — índice, escopo, ADR
- `docs/02-architecture.md` — arquitetura, interfaces, diferenças de plataforma (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, protocolo de pipe, atualizador (§12)
- `docs/07-implementation-plan.md` — plano mestre em checkboxes e lotes paralelos
- `docs/08-ai-runbook.md` — manual de execução
- `docs/09-windows-ux-adaptation.md` — adaptação da UX para Windows (U-01…U-21)
- `docs/release-checklist.md` — checklist de release (M6-5)
- `docs/PUBLISHING.md` — passos de publicação no GitHub, verificações de release e verificação de clone
- `CHANGELOG.md` — notas de release

## Licença

GPL-3.0-only. Veja `LICENSE`. Projeto upstream: `MrKai77/Loop` (GPL-3.0).
