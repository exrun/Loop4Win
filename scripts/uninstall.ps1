#requires -Version 7.0
<#
.SYNOPSIS
    Uninstalls Loop4Win (docs/07 M6-4, docs/09 U-20, per-user layout).

.DESCRIPTION
    Stops Loop4Win.exe / loop.exe running from the install directory, removes the
    Start Menu shortcut, the install directory, its user PATH entry, and the
    loop:// protocol registration / login autostart Run value (only when they
    point into the install directory).

    Installation layout:
        %LOCALAPPDATA%\Programs\Loop4Win\   program files (removed by uninstall)
        %APPDATA%\Loop4Win\                 settings.json, ui-state.json,
                                        stash-state.json, logs\, updates\
                                        (kept unless -Purge is passed)
        %LOCALAPPDATA%\Loop\               legacy pre-U-20 local data, kept unless
                                        -Purge is passed

    Registry and PATH problems are reported as warnings with exit code 0, so a
    limited sandbox does not make the uninstall fail halfway.

.PARAMETER InstallDir
    Program directory. Defaults to %LOCALAPPDATA%\Programs\Loop4Win (falls back to the
    legacy %APPDATA%\Loop\app when LOCALAPPDATA is not set).

.PARAMETER DataDir
    Data root holding settings, state, logs and updates. Defaults to %APPDATA%\Loop4Win.

.PARAMETER LocalDataDir
    Legacy pre-U-20 local data directory. Defaults to %LOCALAPPDATA%\Loop4Win; only
    removed by -Purge.

.PARAMETER StartMenuPrograms
    Start Menu "Programs" folder override (tests).

.PARAMETER Purge
    Also remove DataDir and LocalDataDir (settings, state, logs, staged updates).

.PARAMETER KeepPath
    Leave the user PATH untouched.

.PARAMETER Quiet
    Only print warnings and the final line.

.EXAMPLE
    pwsh -NoProfile -File uninstall.ps1

.EXAMPLE
    pwsh -NoProfile -File uninstall.ps1 -Purge

.EXAMPLE
    pwsh -NoProfile -File uninstall.ps1 -InstallDir C:\scratch\Loop\Programs\Loop4Win -DataDir C:\scratch\appdata\Loop -Purge
#>
[CmdletBinding()]
param(
    [string]$InstallDir = '',
    [string]$DataDir = '',
    [string]$LocalDataDir = '',
    [string]$StartMenuPrograms = '',
    [switch]$Purge,
    [switch]$KeepPath,
    [switch]$Quiet
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ShortcutName = 'Loop4Win.lnk'
$LegacyShortcutName = 'Loop Windows.lnk'
$ProtocolRoot = 'HKCU:\Software\Classes\loop'
$AutostartRunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$AutostartValueName = 'Loop4Win'
$LegacyAutostartValueName = 'Loop'
$UninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Loop4Win'
$ProgramItems = @('Loop4Win.exe', 'loop.exe', 'assets', 'README.txt', 'LICENSE', 'install.ps1', 'uninstall.ps1')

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

$dataRootDefault = ''
if ($env:APPDATA) { $dataRootDefault = [System.IO.Path]::GetFullPath((Join-Path $env:APPDATA 'Loop4Win')).TrimEnd('\') }
if (-not $InstallDir) {
    if ($env:LOCALAPPDATA) {
        $InstallDir = Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'Loop4Win'
    } elseif ($dataRootDefault) {
        $InstallDir = Join-Path $dataRootDefault 'app'
    } else {
        throw 'neither LOCALAPPDATA nor APPDATA is set; pass -InstallDir explicitly.'
    }
}
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
if (-not $DataDir) {
    if ($dataRootDefault) { $DataDir = $dataRootDefault }
}
if ($DataDir) { $DataDir = [System.IO.Path]::GetFullPath($DataDir).TrimEnd('\') }
if (-not $LocalDataDir) {
    if ($env:LOCALAPPDATA) { $LocalDataDir = [System.IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'Loop')).TrimEnd('\') }
$LegacyRoamingDataDir = ''
if ($env:APPDATA) { $LegacyRoamingDataDir = [System.IO.Path]::GetFullPath((Join-Path $env:APPDATA 'Loop')).TrimEnd('\') }
}
if ($LocalDataDir) { $LocalDataDir = [System.IO.Path]::GetFullPath($LocalDataDir).TrimEnd('\') }
$CoLocated = ($DataDir -and $InstallDir.Equals($DataDir, [System.StringComparison]::OrdinalIgnoreCase))

Write-Host "Uninstalling Loop4Win from $InstallDir"

# 1. Stop the processes that run from this installation.
$stopped = 0
foreach ($process in @(Get-ProcessesInDir -Directory $InstallDir)) {
    try {
        Stop-Process -Id $process.Id -Force -ErrorAction Stop
        $stopped++
    } catch {
        Write-Warning "could not stop $($process.ProcessName) (pid $($process.Id)): $($_.Exception.Message)"
    }
}
if ($stopped -gt 0) {
    $deadline = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $deadline) {
        if (@(Get-ProcessesInDir -Directory $InstallDir).Count -eq 0) { break }
        Start-Sleep -Milliseconds 100
    }
    Write-Step "stopped $stopped process(es) running from the install directory"
}

# 2. Start Menu shortcut.
if (-not $StartMenuPrograms) { $StartMenuPrograms = [Environment]::GetFolderPath('Programs') }
if ($StartMenuPrograms) {
    foreach ($shortcutName in @($ShortcutName, $LegacyShortcutName)) {
        $shortcut = Join-Path $StartMenuPrograms $shortcutName
        if (Test-Path -LiteralPath $shortcut) {
            try {
                Remove-Item -LiteralPath $shortcut -Force -ErrorAction Stop
                Write-Step "removed the Start Menu shortcut ($shortcut)"
            } catch {
                Write-Warning "could not remove the Start Menu shortcut: $($_.Exception.Message)"
            }
        }
    }
}

# 3. User PATH entry (only the install directory itself is removed).
if (-not $KeepPath) {
    try {
        $current = [Environment]::GetEnvironmentVariable('Path', 'User')
        if ($current) {
            $entries = @($current -split ';' | Where-Object { $_ -and $_.Trim() })
            $target = $InstallDir.TrimEnd('\')
            $kept = @($entries | Where-Object { $_.Trim().TrimEnd('\') -ne $target })
            if ($kept.Count -ne $entries.Count) {
                [Environment]::SetEnvironmentVariable('Path', ($kept -join ';'), 'User')
                Write-Step 'removed the program directory from the user PATH'
            }
        }
    } catch {
        Write-Warning "could not update the user PATH: $($_.Exception.Message)"
    }
}

# 4. loop:// protocol registration, only when it points into this installation.
try {
    if (Test-Path -LiteralPath $ProtocolRoot) {
        $command = ''
        $commandKey = Join-Path $ProtocolRoot 'shell\open\command'
        if (Test-Path -LiteralPath $commandKey) {
            $key = Get-Item -LiteralPath $commandKey -ErrorAction Stop
            $command = [string]$key.GetValue('')
        }
        if (Test-PointsIntoDir -Text $command -Directory $InstallDir) {
            Remove-Item -LiteralPath $ProtocolRoot -Recurse -Force -ErrorAction Stop
            Write-Step 'removed the loop:// protocol registration'
        } elseif ($command) {
            Write-Step 'kept loop:// (it points to another installation)'
        }
    }
} catch {
    Write-Warning "could not remove the loop:// registration: $($_.Exception.Message)"
}

# 4b. Login autostart Run value, only when it points into this installation.
try {
    if (Test-Path -LiteralPath $AutostartRunKey) {
        $runKey = Get-Item -LiteralPath $AutostartRunKey -ErrorAction Stop
        foreach ($valueName in @($AutostartValueName, $LegacyAutostartValueName)) {
            $runValue = [string]$runKey.GetValue($valueName)
            if (Test-PointsIntoDir -Text $runValue -Directory $InstallDir) {
                Remove-ItemProperty -LiteralPath $AutostartRunKey -Name $valueName -ErrorAction Stop
                Write-Step 'removed the login autostart entry'
            }
        }
    }
} catch {
    Write-Warning "could not remove the login autostart entry: $($_.Exception.Message)"
}

# 4c. Installed-apps entry (written by Loop4WinSetup.exe), only when it belongs to
# this installation.
try {
    if (Test-Path -LiteralPath $UninstallKey) {
        $entry = Get-Item -LiteralPath $UninstallKey -ErrorAction Stop
        $location = [string]$entry.GetValue('InstallLocation')
        $uninstallString = [string]$entry.GetValue('UninstallString')
        $matchesInstall = ($location -and $location.TrimEnd('\').Equals($InstallDir, [System.StringComparison]::OrdinalIgnoreCase)) -or
            (Test-PointsIntoDir -Text $uninstallString -Directory $InstallDir) -or
            ($uninstallString -and $uninstallString.IndexOf($InstallDir, [System.StringComparison]::OrdinalIgnoreCase) -ge 0)
        if ($matchesInstall) {
            Remove-Item -LiteralPath $UninstallKey -Recurse -Force -ErrorAction Stop
            Write-Step 'removed the Installed apps uninstall entry'
        }
    }
} catch {
    Write-Warning "could not remove the Installed apps uninstall entry: $($_.Exception.Message)"
}

# 5. Program directory. The default layout keeps program files in
# %LOCALAPPDATA%\Programs\Loop4Win, separate from the %APPDATA%\Loop4Win data root. If a
# user explicitly installed straight into the data root, only the program items
# are removed unless -Purge is given.
if (Test-Path -LiteralPath $InstallDir) {
    try {
        if ($CoLocated -and -not $Purge) {
            foreach ($item in $ProgramItems) {
                $path = Join-Path $InstallDir $item
                if (Test-Path -LiteralPath $path) {
                    Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue
                }
            }
            Write-Step "removed the program files from $InstallDir (settings and logs kept)"
        } else {
            Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction Stop
            Write-Step "removed $InstallDir"
        }
    } catch {
        Write-Warning "could not remove $InstallDir completely: $($_.Exception.Message)"
    }
}
if (Test-Path -LiteralPath $InstallDir) {
    if (-not ($CoLocated -and -not $Purge)) {
        $remaining = @(Get-ChildItem -LiteralPath $InstallDir -Recurse -Force -ErrorAction SilentlyContinue)
        Write-Warning "$($remaining.Count) item(s) remain in $InstallDir (is Loop4Win.exe still running?)"
    }
}

# 6. Settings, state, logs, updates.
$keptData = @()
if ($Purge) {
    $purgeDirs = @()
    foreach ($directory in @($DataDir, $LocalDataDir, $LegacyRoamingDataDir)) {
        if (-not $directory) { continue }
        if ($directory.Equals($InstallDir, [System.StringComparison]::OrdinalIgnoreCase)) { continue }
        if ($purgeDirs -contains $directory) { continue }
        $purgeDirs += $directory
    }
    foreach ($directory in $purgeDirs) {
        if (Test-Path -LiteralPath $directory) {
            try {
                Remove-Item -LiteralPath $directory -Recurse -Force -ErrorAction Stop
                Write-Step "removed ${directory}"
            } catch {
                Write-Warning "could not remove ${directory}: $($_.Exception.Message)"
            }
        }
    }
} else {
    if ($DataDir -and (Test-Path -LiteralPath $DataDir)) {
        Write-Step "kept $DataDir (settings, state, logs, updates; use -Purge to remove them)"
        $keptData += $DataDir
    }
    if ($LocalDataDir -and -not $LocalDataDir.Equals($DataDir, [System.StringComparison]::OrdinalIgnoreCase) -and (Test-Path -LiteralPath $LocalDataDir)) {
        Write-Step "kept legacy pre-U-20 data in $LocalDataDir (-Purge removes it)"
        $keptData += $LocalDataDir
    }
}

# 7. Summary.
$leftover = @(Get-ProcessesInDir -Directory $InstallDir)
if ($leftover.Count -gt 0) {
    Write-Warning "$($leftover.Count) Loop process(es) from $InstallDir are still running"
} else {
    Write-Step 'no Loop processes from the install directory remain'
}
Write-Host 'Loop4Win was uninstalled.'
foreach ($directory in $keptData) {
    Write-Host "  Kept data: $directory (re-run with -Purge to remove it)"
}
