#requires -Version 7.0
<#
.SYNOPSIS
    Builds the Loop4Win release archive dist/Loop4Win-<version>.zip and
    the single-file installer dist/Loop4WinSetup-<version>.exe (docs/07 M6-4, docs/09 U-20/U-21).

.DESCRIPTION
    Runs `cargo build --profile <Profile> -p loop-app -p loop-cli` (unless
    -SkipBuild), stages Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
    LICENSE, install.ps1 and uninstall.ps1 in a temporary directory and writes
    dist/Loop4Win-<version>.zip with forward-slash entry names so
    Expand-Archive, Explorer and the built-in updater all read it. It then stages
    the same payload under target\loop-setup-payload, builds `loop-setup` with
    LOOP_PAYLOAD_DIR set (so the payload is embedded in Loop4WinSetup.exe) and copies
    target\<Profile>\Loop4WinSetup.exe to dist/Loop4WinSetup-<version>.exe. Prints the
    SHA-256 of both artifacts.

.PARAMETER RepoRoot
    Workspace root. Defaults to the parent directory of this script.

.PARAMETER Version
    Release version. Defaults to [workspace.package] version in Cargo.toml.

.PARAMETER Profile
    Cargo profile to package: release (default) or debug (fast local checks).

.PARAMETER OutputDir
    Directory for the zip. Defaults to <RepoRoot>\dist.

.PARAMETER SkipBuild
    Do not run cargo; the executables must already be in target\<Profile>.

.EXAMPLE
    pwsh -NoProfile -File scripts/package.ps1

.EXAMPLE
    pwsh -NoProfile -File scripts/package.ps1 -Profile debug -OutputDir C:\scratch\dist
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = '',
    [string]$Version = '',
    [ValidateSet('release', 'debug')]
    [string]$Profile = 'release',
    [string]$OutputDir = '',
    [switch]$SkipBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $RepoRoot) { $RepoRoot = Split-Path -Parent $PSScriptRoot }
$RepoRoot = [System.IO.Path]::GetFullPath($RepoRoot)

function Get-WorkspaceVersion {
    param([string]$CargoToml)
    $lines = Get-Content -LiteralPath $CargoToml
    $inPackage = $false
    foreach ($line in $lines) {
        $trimmed = $line.Trim()
        if ($trimmed -match '^\[(.+)\]$') {
            $inPackage = ($Matches[1] -eq 'workspace.package')
            continue
        }
        if ($inPackage -and $trimmed -match '^version\s*=\s*"([^"]+)"') { return $Matches[1] }
    }
    throw "no [workspace.package] version found in $CargoToml"
}

function Assert-NoVcRuntimeDependency {
    # Release binaries must link the MSVC C runtime statically (.cargo/config.toml
    # sets -C target-feature=+crt-static) so a clean Windows 10/11 install does
    # not need VCRUNTIME140.dll / MSVCP140.dll from the VC++ Redistributable.
    param([string]$Path)
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    $text = [System.Text.Encoding]::GetEncoding(28591).GetString($bytes)
    foreach ($needle in @('vcruntime140', 'msvcp140')) {
        if ($text.IndexOf($needle, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw "$Path still references $needle; link the C runtime statically (-C target-feature=+crt-static, see .cargo/config.toml)"
        }
    }
}


if (-not $Version) { $Version = Get-WorkspaceVersion -CargoToml (Join-Path $RepoRoot 'Cargo.toml') }

$targetRoot = if ($env:CARGO_TARGET_DIR) { [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) } else { Join-Path $RepoRoot 'target' }
$binDir = Join-Path $targetRoot $Profile
$appExe = Join-Path $binDir 'Loop4Win.exe'
$cliExe = Join-Path $binDir 'loop.exe'

if (-not $SkipBuild) {
    Write-Host "Building loop-app and loop-cli ($Profile)..."
    Push-Location $RepoRoot
    try {
        & cargo build --profile $Profile -p loop-app -p loop-cli
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

foreach ($exe in @($appExe, $cliExe)) {
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        throw "missing $exe (run without -SkipBuild, or build the $Profile profile first)"
    }
}
foreach ($exe in @($appExe, $cliExe)) {
    Assert-NoVcRuntimeDependency -Path $exe
}

if (-not $OutputDir) { $OutputDir = Join-Path $RepoRoot 'dist' }
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = [System.IO.Path]::GetFullPath($OutputDir)
$zipPath = Join-Path $OutputDir "Loop4Win-$Version.zip"
if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }

$staging = Join-Path ([System.IO.Path]::GetTempPath()) ('loop-package-' + [Guid]::NewGuid().ToString('N'))
$stage = Join-Path $staging 'Loop4Win'
try {
    New-Item -ItemType Directory -Force -Path (Join-Path $stage 'assets') | Out-Null
    Copy-Item -LiteralPath $appExe -Destination (Join-Path $stage 'Loop4Win.exe') -Force
    Copy-Item -LiteralPath $cliExe -Destination (Join-Path $stage 'loop.exe') -Force
    $assets = Join-Path $RepoRoot 'assets'
    if (Test-Path -LiteralPath $assets -PathType Container) {
        Copy-Item -Path (Join-Path $assets '*') -Destination (Join-Path $stage 'assets') -Recurse -Force
    }
    $license = Join-Path $RepoRoot 'LICENSE'
    if (Test-Path -LiteralPath $license -PathType Leaf) {
        Copy-Item -LiteralPath $license -Destination (Join-Path $stage 'LICENSE') -Force
    }
    foreach ($script in @('install.ps1', 'uninstall.ps1')) {
        $source = Join-Path $RepoRoot "scripts\$script"
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "missing scripts\$script" }
        Copy-Item -LiteralPath $source -Destination (Join-Path $stage $script) -Force
    }

    # README.txt: install guide followed by the repository README.
    $headerLines = @(
        "Loop4Win $Version",
        '=========================',
        '',
        'Install (no administrator rights required):',
        '',
        '    pwsh -NoProfile -File install.ps1                    # installs into %LOCALAPPDATA%\Programs\Loop4Win',
        '    pwsh -NoProfile -File install.ps1 -AddToPath         # also adds %LOCALAPPDATA%\Programs\Loop4Win to the user PATH',
        '    pwsh -NoProfile -File install.ps1 -RegisterProtocol  # also registers loop:// URLs',
        '    Loop4WinSetup-<version>.exe                              # single-file GUI installer (same location)',
        '',
        'Layout after install (per-user; <user> is the current Windows account):',
        '',
        '    %LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\, docs, install/uninstall.ps1',
        '    %APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json',
        '    %APPDATA%\Loop4Win\logs\            daily logs',
        '    %APPDATA%\Loop4Win\updates\         staged self-updates',
        '',
        'Both trees are set to Medium integrity at install time by install.ps1 / Loop4WinSetup.exe.',
        'Loop4Win.exe is a GUI-subsystem app: launching it opens no console window and stays in',
        'the background (tray); --settings opens settings, tray Quit exits the daemon.',
        '',
        'Uninstall (from %LOCALAPPDATA%\Programs\Loop4Win):',
        '',
        '    pwsh -NoProfile -File uninstall.ps1          # keeps %APPDATA%\Loop4Win settings/state/logs',
        '    pwsh -NoProfile -File uninstall.ps1 -Purge   # also removes %APPDATA%\Loop4Win and legacy local data',
        '',
        'Contents: Loop4Win.exe, loop.exe, assets\icon.ico, LICENSE (GPL-3.0-only),',
        'install.ps1, uninstall.ps1.',
        '',
        'Loop4Win is an independent Windows re-implementation of MrKai77/Loop',
        '(https://github.com/MrKai77/Loop, macOS, GPL-3.0). Licensed under GPL-3.0-only.',
        '',
        '-------------------------------------------------------------------------------',
        '',
        ''
    )
    $readme = Join-Path $RepoRoot 'README.md'
    $readmeText = ''
    if (Test-Path -LiteralPath $readme -PathType Leaf) {
        $readmeText = Get-Content -LiteralPath $readme -Raw
        if ($null -eq $readmeText) { $readmeText = '' }
    }
    $header = ($headerLines -join [Environment]::NewLine)
    Set-Content -LiteralPath (Join-Path $stage 'README.txt') -Value ($header + $readmeText) -Encoding utf8NoBOM

    # Zip with forward-slash entry names, sorted by path.
    Add-Type -AssemblyName System.IO.Compression
    $files = @(Get-ChildItem -LiteralPath $stage -Recurse -File | Sort-Object FullName)
    $stream = [System.IO.File]::Open($zipPath, [System.IO.FileMode]::Create, [System.IO.FileAccess]::ReadWrite)
    try {
        $archive = [System.IO.Compression.ZipArchive]::new($stream, [System.IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($file in $files) {
                $relative = $file.FullName.Substring($stage.Length + 1).Replace('\', '/')
                [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                    $archive,
                    $file.FullName,
                    $relative,
                    [System.IO.Compression.CompressionLevel]::Optimal
                )
            }
        } finally {
            $archive.Dispose()
        }
    } finally {
        $stream.Dispose()
    }

    # Clear any Low integrity label inherited from a sandboxed workspace so the
    # archive and its folder are Medium integrity; otherwise Loop4Win.exe can
    # run at Low IL and Windows denies writes to %APPDATA%\Loop4Win (os error 5).
    $zipDir = Split-Path -Parent $zipPath
    if ($zipDir -and (Test-Path -LiteralPath $zipDir)) {
        & icacls $zipDir /setintegritylevel "(OI)(CI)M" 2>$null | Out-Null
    }
    if (Test-Path -LiteralPath $zipPath) {
        & icacls $zipPath /setintegritylevel M 2>$null | Out-Null
    }

    # Build the single-file GUI installer with the same payload embedded.
    $payloadDir = Join-Path $targetRoot 'loop-setup-payload'
    if (Test-Path -LiteralPath $payloadDir) { Remove-Item -LiteralPath $payloadDir -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $payloadDir | Out-Null
    Copy-Item -Path (Join-Path $stage '*') -Destination $payloadDir -Recurse -Force
    Write-Host "Building loop-setup ($Profile) with embedded payload..."
    Push-Location $RepoRoot
    try {
        $env:LOOP_PAYLOAD_DIR = $payloadDir
        & cargo build --profile $Profile -p loop-setup
        if ($LASTEXITCODE -ne 0) { throw "cargo build -p loop-setup failed with exit code $LASTEXITCODE" }
    } finally {
        Remove-Item Env:LOOP_PAYLOAD_DIR -ErrorAction SilentlyContinue
        Pop-Location
    }
    $setupBuilt = Join-Path $binDir 'Loop4WinSetup.exe'
    if (-not (Test-Path -LiteralPath $setupBuilt -PathType Leaf)) {
        throw "missing $setupBuilt after building loop-setup"
    }
    $setupOut = Join-Path $OutputDir "Loop4WinSetup-$Version.exe"
    Copy-Item -LiteralPath $setupBuilt -Destination $setupOut -Force
    if (Test-Path -LiteralPath $setupOut) {
        & icacls $setupOut /setintegritylevel M 2>$null | Out-Null
    }
    Assert-NoVcRuntimeDependency -Path $setupOut


    $setupHash = (Get-FileHash -LiteralPath $setupOut -Algorithm SHA256).Hash.ToLowerInvariant()
    $setupSize = (Get-Item -LiteralPath $setupOut).Length

    $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $size = (Get-Item -LiteralPath $zipPath).Length
    Write-Host "Packaged $zipPath ($size bytes)"
    Write-Host "SHA-256: $hash"
    Write-Host "Installer $setupOut ($setupSize bytes)"
    Write-Host "Installer SHA-256: $setupHash"
    foreach ($file in $files) {
        Write-Host ('  ' + $file.FullName.Substring($stage.Length + 1).Replace('\', '/'))
    }
    Write-Output $zipPath
    Write-Output $setupOut
} finally {
    if (Test-Path -LiteralPath $staging) {
        Remove-Item -LiteralPath $staging -Recurse -Force -ErrorAction SilentlyContinue
    }
}
