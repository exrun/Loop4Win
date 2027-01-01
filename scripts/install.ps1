#requires -Version 7.0
<#
.SYNOPSIS
    Installs Loop4Win from the unpacked release archive (docs/07 M6-4,
    docs/09 U-20, per-user layout).

.DESCRIPTION
    Installs the program into a per-user program directory and keeps the
    configuration in the roaming data root:

        %LOCALAPPDATA%\Programs\Loop4Win\   program files (override with -InstallDir)
        ├─ Loop4Win.exe
        ├─ loop.exe
        ├─ assets\icon.ico
        ├─ README.txt, LICENSE
        └─ install.ps1, uninstall.ps1

        %APPDATA%\Loop4Win\                 data root (settings/state/logs/updates)
        ├─ settings.json                created/owned by the app
        ├─ ui-state.json                settings-window layout
        ├─ stash-state.json             stash restore state
        ├─ logs\                        daily rolling logs
        └─ updates\                     staged self-updates

    The installer copies the program files straight into the install directory
    (no `app\` subfolder), raises both the program directory and the data root
    to Medium integrity with inheritance (a Low-IL executable is denied writes
    to the settings file by Windows), creates a Start Menu shortcut, and
    optionally adds the program directory to the user PATH (-AddToPath) and
    registers the loop:// URL protocol (-RegisterProtocol). Existing loop://
    and login-autostart entries that point into a legacy Loop installation
    (%APPDATA%\Loop, %APPDATA%\Loop\app, %LOCALAPPDATA%\Programs\LoopWindows or
    %LOCALAPPDATA%\Programs\Loop) are migrated to the new executable. Running
    Loop4Win instances from the new directory and from the legacy locations are
    stopped first. Existing settings are never overwritten. No elevation is
    required.

.PARAMETER InstallDir
    Program directory. Defaults to %LOCALAPPDATA%\Programs\Loop4Win.

.PARAMETER AddToPath
    Add the program directory to the user PATH (idempotent).

.PARAMETER RegisterProtocol
    Register the loop:// URL protocol under HKCU\Software\Classes\loop.

.PARAMETER NoShortcut
    Do not create the Start Menu shortcut.

.PARAMETER StartMenuPrograms
    Start Menu "Programs" folder override (tests).

.PARAMETER Quiet
    Only print warnings and the final line.

.EXAMPLE
    pwsh -NoProfile -File install.ps1

.EXAMPLE
    pwsh -NoProfile -File install.ps1 -AddToPath -RegisterProtocol

.EXAMPLE
    pwsh -NoProfile -File install.ps1 -InstallDir C:\scratch\Loop\Programs\Loop4Win -StartMenuPrograms C:\scratch\menu
#>
[CmdletBinding()]
param(
    [string]$InstallDir = '',
    [switch]$AddToPath,
    [switch]$RegisterProtocol,
    [switch]$NoShortcut,
    [string]$StartMenuPrograms = '',
    [switch]$Quiet
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Source = $PSScriptRoot
$ShortcutName = 'Loop4Win.lnk'
$ProtocolRoot = 'HKCU:\Software\Classes\loop'
$ProtocolDescription = 'URL:Loop Protocol'
$AutostartRunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$AutostartValueName = 'Loop4Win'
$LegacyAutostartValueName = 'Loop'
$RequiredFiles = @('Loop4Win.exe', 'loop.exe')
$OptionalFiles = @('README.txt', 'LICENSE', 'install.ps1', 'uninstall.ps1')

function Write-Step {
    param([string]$Message)
    if (-not $Quiet) { Write-Host "  $Message" }
}

function Get-ProcessesInDir {
    param([string]$Directory)
    $prefix = $Directory.TrimEnd('\') + '\'
    $found = @()
    foreach ($name in @('Loop4Win', 'LoopApp', 'loop')) {
        foreach ($process in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {
            $path = $null
            try { $path = $process.Path } catch { $path = $null }
            if ($path -and $path.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
                $found += $process
            }
        }
    }
    return $found
}

function Test-PointsIntoDir {
    param([string]$Text, [string]$Directory)
    if (-not $Text -or -not $Directory) { return $false }
    $prefix = $Directory.TrimEnd('\') + '\'
    return ($Text.IndexOf($prefix, [System.StringComparison]::OrdinalIgnoreCase) -ge 0)
}

if (-not $InstallDir) {
    if (-not $env:LOCALAPPDATA) { throw 'LOCALAPPDATA is not set; pass -InstallDir explicitly.' }
    $InstallDir = Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'Loop4Win'
}
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir).TrimEnd('\')

# The data root the app itself uses (`%APPDATA%\Loop4Win`).
$DataDir = ''
if ($env:APPDATA) { $DataDir = [System.IO.Path]::GetFullPath((Join-Path $env:APPDATA 'Loop4Win')).TrimEnd('\') }

# Legacy install locations that may still host a running daemon: pre-Loop4Win
# folders %APPDATA%\Loop, %APPDATA%\Loop\app, %LOCALAPPDATA%\Programs\LoopWindows
# and %LOCALAPPDATA%\Programs\Loop.
$legacyInstallDirs = @()
if ($env:APPDATA) {
    $legacyInstallDirs += [System.IO.Path]::GetFullPath((Join-Path $env:APPDATA 'Loop')).TrimEnd('\')
    $legacyInstallDirs += [System.IO.Path]::GetFullPath((Join-Path (Join-Path $env:APPDATA 'Loop') 'app')).TrimEnd('\')
}
if ($env:LOCALAPPDATA) {
    $legacyInstallDirs += [System.IO.Path]::GetFullPath((Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'LoopWindows')).TrimEnd('\')
    $legacyInstallDirs += [System.IO.Path]::GetFullPath((Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'Loop')).TrimEnd('\')
}
$legacyInstallDirs = @($legacyInstallDirs | Where-Object { $_ -and ($_ -ne $InstallDir) } | Select-Object -Unique)

# Directories a stale loop:// command or autostart value may point into.
$legacyCommandDirs = @($legacyInstallDirs)

foreach ($file in $RequiredFiles) {
    if (-not (Test-Path -LiteralPath (Join-Path $Source $file) -PathType Leaf)) {
        throw "install.ps1 must run from the unpacked release folder; $file is missing next to it ($Source)."
    }
}

Write-Host "Installing Loop4Win into $InstallDir"

# 1. Stop a previous installation that is still running, otherwise the
# executables cannot be replaced. Also stop legacy installs so their old
# daemon does not keep answering the global Loop pipe / lock files.
$stopDirs = @()
foreach ($dir in (@($InstallDir) + @($legacyInstallDirs))) {
    if ($dir -and ($stopDirs -notcontains $dir)) { $stopDirs += $dir }
}
$running = @()
foreach ($dir in $stopDirs) {
    if (Test-Path -LiteralPath $dir -PathType Container) {
        $running += @(Get-ProcessesInDir -Directory $dir)
    }
}
if ($running.Count -gt 0) {
    foreach ($process in $running) {
        try { Stop-Process -Id $process.Id -Force -ErrorAction Stop } catch { Write-Warning "could not stop $($process.ProcessName) (pid $($process.Id)): $($_.Exception.Message)" }
    }
    $deadline = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $deadline) {
        $left = 0
        foreach ($dir in $stopDirs) {
            if (Test-Path -LiteralPath $dir -PathType Container) { $left += @(Get-ProcessesInDir -Directory $dir).Count }
        }
        if ($left -eq 0) { break }
        Start-Sleep -Milliseconds 100
    }
    Write-Step "stopped $($running.Count) running Loop process(es) from an existing installation"
}

# 2. Copy the program files into the install directory (settings.json in the
# data root is never touched).
New-Item -ItemType Directory -Force -Path $InstallDir -ErrorAction Stop | Out-Null
foreach ($file in $RequiredFiles) {
    Copy-Item -LiteralPath (Join-Path $Source $file) -Destination (Join-Path $InstallDir $file) -Force -ErrorAction Stop
    Write-Step "copied $file"
}
$sourceAssets = Join-Path $Source 'assets'
if (Test-Path -LiteralPath $sourceAssets -PathType Container) {
    $targetAssets = Join-Path $InstallDir 'assets'
    New-Item -ItemType Directory -Force -Path $targetAssets -ErrorAction Stop | Out-Null
    Copy-Item -Path (Join-Path $sourceAssets '*') -Destination $targetAssets -Recurse -Force -ErrorAction Stop
    Write-Step 'copied assets\'
}
foreach ($file in $OptionalFiles) {
    $path = Join-Path $Source $file
    if (Test-Path -LiteralPath $path -PathType Leaf) {
        Copy-Item -LiteralPath $path -Destination (Join-Path $InstallDir $file) -Force -ErrorAction Stop
    }
}

# Make sure the functional data directories exist in the data root (best effort).
if ($DataDir) {
    try {
        New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
        foreach ($sub in @('logs', 'updates')) {
            New-Item -ItemType Directory -Force -Path (Join-Path $DataDir $sub) | Out-Null
        }
        Write-Step "ensured data directories in $DataDir"
    } catch {
        Write-Warning "could not create the data directories in ${DataDir}: $($_.Exception.Message)"
    }
}

# 3. Integrity labels (docs/09 U-20): the program and the configuration must
# share the same integrity level. A Low-IL executable (inherited from sandboxed
# extraction folders) is denied writes to Medium %APPDATA%\Loop4Win by Windows, so
# both the program directory (under LocalAppData) and the data root (under
# Roaming) are raised to Medium with inheritance.
$labelTargets = @($InstallDir)
if ($DataDir -and $DataDir -ne $InstallDir) { $labelTargets += $DataDir }
foreach ($target in $labelTargets) {
    try {
        & icacls $target /setintegritylevel "(OI)(CI)M" /T /C 2>$null | Out-Null
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "could not raise the integrity label of $target ($LASTEXITCODE)"
        } else {
            Write-Step "set Medium integrity on $target (inherited)"
        }
    } catch {
        Write-Warning "could not raise the integrity label of ${target}: $($_.Exception.Message)"
    }
}

# 4. Start Menu shortcut.
$shortcutPath = ''
if (-not $NoShortcut) {
    if (-not $StartMenuPrograms) { $StartMenuPrograms = [Environment]::GetFolderPath('Programs') }
    if ($StartMenuPrograms) {
        try {
            New-Item -ItemType Directory -Force -Path $StartMenuPrograms | Out-Null
            $shortcutPath = Join-Path $StartMenuPrograms $ShortcutName
            $shell = New-Object -ComObject WScript.Shell
            $shortcut = $shell.CreateShortcut($shortcutPath)
            $shortcut.TargetPath = Join-Path $InstallDir 'Loop4Win.exe'
            $shortcut.Arguments = '--settings'
            $shortcut.WorkingDirectory = $InstallDir
            $shortcut.Description = 'Loop4Win'
            $icon = Join-Path $InstallDir 'assets\icon.ico'
            if (Test-Path -LiteralPath $icon) { $shortcut.IconLocation = $icon }
            $shortcut.Save()
            Write-Step "created the Start Menu shortcut ($shortcutPath)"
        } catch {
            Write-Warning "could not create the Start Menu shortcut: $($_.Exception.Message)"
        }
    } else {
        Write-Warning 'no Start Menu Programs folder found; skipping the shortcut'
    }
}

# 5. Optional user PATH entry (the program directory holding loop.exe). Existing
# entries pointing at legacy Loop directories are left alone.
if ($AddToPath) {
    try {
        $current = [Environment]::GetEnvironmentVariable('Path', 'User')
        $entries = @()
        if ($current) { $entries = @($current -split ';' | Where-Object { $_ -and $_.Trim() }) }
        $target = $InstallDir.TrimEnd('\')
        $already = @($entries | Where-Object { $_.Trim().TrimEnd('\') -eq $target })
        if ($already.Count -gt 0) {
            Write-Step 'the program directory is already on the user PATH'
        } else {
            $updated = (@($entries) + @($target)) -join ';'
            [Environment]::SetEnvironmentVariable('Path', $updated, 'User')
            Write-Step 'added the program directory to the user PATH (open a new terminal to use it)'
        }
    } catch {
        Write-Warning "could not update the user PATH: $($_.Exception.Message)"
    }
}

# 6. loop:// protocol registration (same values as loop_win's registry module).
# Also migrate an existing registration that still points into a legacy install.
$newExe = Join-Path $InstallDir 'Loop4Win.exe'
$protocolCommand = '"' + $newExe + '" "%1"'
if ($RegisterProtocol) {
    try {
        New-Item -Path $ProtocolRoot -Force | Out-Null
        Set-Item -LiteralPath $ProtocolRoot -Value $ProtocolDescription
        Set-ItemProperty -LiteralPath $ProtocolRoot -Name 'URL Protocol' -Value ''
        $commandKey = Join-Path $ProtocolRoot 'shell\open\command'
        New-Item -Path $commandKey -Force | Out-Null
        Set-Item -LiteralPath $commandKey -Value $protocolCommand
        Write-Step "registered loop:// -> $protocolCommand"
    } catch {
        Write-Warning "could not register the loop:// protocol: $($_.Exception.Message)"
    }
} else {
    try {
        $commandKey = Join-Path $ProtocolRoot 'shell\open\command'
        if (Test-Path -LiteralPath $commandKey) {
            $key = Get-Item -LiteralPath $commandKey -ErrorAction Stop
            $existing = [string]$key.GetValue('')
            $isLegacy = $false
            foreach ($dir in $legacyCommandDirs) {
                if (Test-PointsIntoDir -Text $existing -Directory $dir) { $isLegacy = $true; break }
            }
            if ($isLegacy -and -not (Test-PointsIntoDir -Text $existing -Directory $InstallDir)) {
                Set-Item -LiteralPath $commandKey -Value $protocolCommand -ErrorAction Stop
                Write-Step "updated loop:// from the old install to $newExe"
            }
        }
    } catch {
        Write-Warning "could not migrate the loop:// registration: $($_.Exception.Message)"
    }
}

# 7. Autostart Run value: if login autostart was pointing at a legacy install,
# move it to the new executable (the app keeps it in sync afterwards). An absent
# autostart value is never created here.
try {
    if (Test-Path -LiteralPath $AutostartRunKey) {
        $runKey = Get-Item -LiteralPath $AutostartRunKey -ErrorAction Stop
        $autostartCommand = '"' + $newExe + '" --daemon --start-hidden'
        $targetValue = ''
        foreach ($valueName in @($AutostartValueName, $LegacyAutostartValueName)) {
            $existing = [string]$runKey.GetValue($valueName)
            if (-not $existing) { continue }
            $isLegacy = $false
            foreach ($dir in $legacyCommandDirs) {
                if (Test-PointsIntoDir -Text $existing -Directory $dir) { $isLegacy = $true; break }
            }
            if ($isLegacy -and -not (Test-PointsIntoDir -Text $existing -Directory $InstallDir)) {
                $targetValue = $valueName
                if ($valueName -eq $LegacyAutostartValueName) {
                    Set-ItemProperty -LiteralPath $AutostartRunKey -Name $AutostartValueName -Value $autostartCommand -ErrorAction Stop
                    Remove-ItemProperty -LiteralPath $AutostartRunKey -Name $LegacyAutostartValueName -ErrorAction SilentlyContinue
                    Write-Step 'migrated the legacy login autostart entry to the new install'
                    $targetValue = ''
                }
            }
        }
        if ($targetValue) {
            Set-ItemProperty -LiteralPath $AutostartRunKey -Name $targetValue -Value $autostartCommand -ErrorAction Stop
            Write-Step 'updated the login autostart entry to the new install'
        }
    }
} catch {
    Write-Warning "could not migrate the autostart entry: $($_.Exception.Message)"
}

Write-Host "Loop4Win is installed in $InstallDir"
if ($DataDir) {
    Write-Host "  Config/state: $DataDir (settings.json, ui-state.json, stash-state.json)"
    Write-Host "  Logs: $DataDir\logs    Updates: $DataDir\updates"
}
if ($shortcutPath) { Write-Host "  Start Menu: $shortcutPath" }
Write-Host "  Run: `"$newExe`" --settings    CLI: `"$(Join-Path $InstallDir 'loop.exe')`" list windows"
Write-Host "  Uninstall: pwsh -NoProfile -File `"$(Join-Path $InstallDir 'uninstall.ps1')`" [-Purge]"
