#requires -Version 7.0
<#
.SYNOPSIS
    End-to-end smoke test for Loop4Win (docs/07 task M4-7).

.DESCRIPTION
    Starts an isolated Loop4Win.exe daemon (temp APPDATA + LOOP_LOG_DIR), opens
    Notepad, drives it through the public CLI (`loop run <action> --window-id`),
    verifies the real window frame with P/Invoke (GetWindowRect +
    DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)) against the monitor work
    area, and checks the CLI error/exit-code paths (64 usage, 69 unavailable,
    unknown window id).

    The script never touches the real %APPDATA%\Loop4Win or the registry: every
    Loop4Win.exe / loop.exe child gets its own temp sandbox via environment
    variables. It prints PASS/FAIL per check and exits 0 only when every check
    passed.

.PARAMETER RepoRoot
    Workspace root. Defaults to the parent directory of this script.

.PARAMETER BinDir
    Directory holding Loop4Win.exe and loop.exe. Defaults to
    "<RepoRoot>\target\debug". If the executables are missing there and
    -SkipBuild is not set, `cargo build -p loop-app -p loop-cli` is run from
    RepoRoot. Point -BinDir at a copy outside the repository when the target
    directory is restricted (e.g. scratch copies on sandboxed machines).

.PARAMETER KeepOpen
    Leave the Notepad window and the temp sandbox directory in place for
    inspection. The daemon is still stopped by the `--no-launch` exit-69 check.

.PARAMETER SkipBuild
    Never run cargo; fail immediately when the binaries are missing.

.PARAMETER TimeoutMs
    Per-CLI-invocation timeout in milliseconds (default 15000).

.EXAMPLE
    pwsh -NoProfile -File scripts/smoke.ps1

.EXAMPLE
    pwsh -NoProfile -File scripts/smoke.ps1 -BinDir C:\scratch\loopbin -KeepOpen
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = '',
    [string]$BinDir = '',
    [switch]$KeepOpen,
    [switch]$SkipBuild,
    [int]$TimeoutMs = 15000
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# ---------------------------------------------------------------------------
# Native helpers (P/Invoke)
# ---------------------------------------------------------------------------

$nativeSource = @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class LoopSmokeNative
{
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    public struct MONITORINFO
    {
        public int cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X; public int Y; }

    public delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);

    [DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetWindowTextW(IntPtr hwnd, StringBuilder text, int maxCount);
    [DllImport("user32.dll")]
    private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")]
    private static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(IntPtr hwnd, int attribute, out RECT rect, int size);
    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromPoint(POINT point, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool GetMonitorInfoW(IntPtr monitor, ref MONITORINFO info);
    [DllImport("user32.dll")]
    private static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")]
    private static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);

    private const int DWMWA_EXTENDED_FRAME_BOUNDS = 9;
    private const uint WM_CLOSE = 0x0010;
    private const uint MONITOR_DEFAULTTONEAREST = 2;
    private const uint MONITOR_DEFAULTTOPRIMARY = 1;

    public static IntPtr SetThreadDpiAware()
    {
        try { return SetThreadDpiAwarenessContext(new IntPtr(-4)); }
        catch { return IntPtr.Zero; }
    }

    public static void RestoreThreadDpiAware(IntPtr previous)
    {
        if (previous != IntPtr.Zero)
        {
            try { SetThreadDpiAwarenessContext(previous); }
            catch { }
        }
    }

    // window = GetWindowRect, visible = DWMWA_EXTENDED_FRAME_BOUNDS (fallback: window).
    public static bool GetFrames(IntPtr hwnd, out RECT window, out RECT visible, out bool dwmOk)
    {
        if (!GetWindowRect(hwnd, out window))
        {
            window = new RECT();
            visible = new RECT();
            dwmOk = false;
            return false;
        }
        int hr = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, out visible, Marshal.SizeOf(typeof(RECT)));
        dwmOk = hr == 0;
        if (!dwmOk) visible = window;
        return true;
    }

    // Maps a loop window id to its HWND: same title and same DWM visible frame.
    public static IntPtr FindWindowByTitleAndFrame(string title, int x, int y, int width, int height, int tolerance)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr hwnd, IntPtr lParam)
        {
            if (!IsWindowVisible(hwnd)) return true;
            StringBuilder text = new StringBuilder(1024);
            GetWindowTextW(hwnd, text, text.Capacity);
            if (text.ToString() != title) return true;
            RECT window, visible;
            bool dwmOk;
            if (!GetFrames(hwnd, out window, out visible, out dwmOk)) return true;
            int vw = visible.Right - visible.Left;
            int vh = visible.Bottom - visible.Top;
            if (Math.Abs(visible.Left - x) <= tolerance && Math.Abs(visible.Top - y) <= tolerance &&
                Math.Abs(vw - width) <= tolerance && Math.Abs(vh - height) <= tolerance)
            {
                found = hwnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool TryGetMonitor(IntPtr hwnd, out RECT monitor, out RECT work)
    {
        monitor = new RECT();
        work = new RECT();
        IntPtr handle = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if (handle == IntPtr.Zero) return false;
        MONITORINFO info = new MONITORINFO();
        info.cbSize = Marshal.SizeOf(typeof(MONITORINFO));
        if (!GetMonitorInfoW(handle, ref info)) return false;
        monitor = info.rcMonitor;
        work = info.rcWork;
        return true;
    }

    public static bool TryGetPrimaryMonitor(out RECT monitor, out RECT work)
    {
        monitor = new RECT();
        work = new RECT();
        POINT origin;
        origin.X = 0;
        origin.Y = 0;
        IntPtr handle = MonitorFromPoint(origin, MONITOR_DEFAULTTOPRIMARY);
        if (handle == IntPtr.Zero) return false;
        MONITORINFO info = new MONITORINFO();
        info.cbSize = Marshal.SizeOf(typeof(MONITORINFO));
        if (!GetMonitorInfoW(handle, ref info)) return false;
        monitor = info.rcMonitor;
        work = info.rcWork;
        return true;
    }

    public static bool IsWindowZoomed(IntPtr hwnd)
    {
        return IsZoomed(hwnd);
    }

    public static bool PostClose(IntPtr hwnd)
    {
        return PostMessageW(hwnd, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
    }
}
'@

if (-not ('LoopSmokeNative' -as [type])) {
    Add-Type -TypeDefinition $nativeSource -Language CSharp
}
$script:PreviousDpiContext = [LoopSmokeNative]::SetThreadDpiAware()

# ---------------------------------------------------------------------------
# Paths and shared state
# ---------------------------------------------------------------------------

if ([string]::IsNullOrWhiteSpace($RepoRoot)) {
    $RepoRoot = Split-Path -Parent $PSScriptRoot
}
$RepoRoot = [System.IO.Path]::GetFullPath($RepoRoot)
if ([string]::IsNullOrWhiteSpace($BinDir)) {
    $targetRoot = if ($env:CARGO_TARGET_DIR) { [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) } else { Join-Path $RepoRoot 'target' }
    $BinDir = Join-Path $targetRoot 'debug'
}
$BinDir = [System.IO.Path]::GetFullPath($BinDir)

$script:CliExe = Join-Path $BinDir 'loop.exe'
$appExe = Join-Path $BinDir 'Loop4Win.exe'
$script:BinDir = $BinDir
$script:CliTimeoutMs = $TimeoutMs
$script:ChildEnv = @{}
$script:WindowHandle = [IntPtr]::Zero
$script:WorkArea = $null
$script:FrameCheckCount = 0
$script:ResultList = [System.Collections.Generic.List[object]]::new()
$script:ActionRuns = 0
$script:ActionRunFailures = 0
$script:DistinctActions = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)

# ---------------------------------------------------------------------------
# Generic helpers
# ---------------------------------------------------------------------------

function Add-Check {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][bool]$Ok,
        [string]$Detail = ''
    )
    $status = if ($Ok) { 'PASS' } else { 'FAIL' }
    $line = "[$status] $Name"
    if ($Detail) { $line = "$line :: $Detail" }
    Write-Host $line
    $script:ResultList.Add([pscustomobject]@{ Name = $Name; Ok = $Ok; Detail = $Detail })
}

function Get-PropertyValue {
    param($Object, [string]$Name)
    if ($null -eq $Object) { return $null }
    $property = $Object.PSObject.Properties[$Name]
    if ($null -eq $property) { return $null }
    return $property.Value
}

function ConvertFrom-LoopJson {
    param([string]$Text)
    if ([string]::IsNullOrWhiteSpace($Text)) { return $null }
    $trimmed = $Text.Trim()
    if (-not ($trimmed.StartsWith('{') -or $trimmed.StartsWith('['))) { return $null }
    try {
        return ($trimmed | ConvertFrom-Json -ErrorAction Stop)
    } catch {
        return $null
    }
}

function Test-LoopSuccess {
    param($Json)
    return ((Get-PropertyValue $Json 'success') -eq $true)
}

function Format-Frame {
    param($Frame)
    if ($null -eq $Frame) { return 'n/a' }
    return ('{0},{1} {2}x{3}' -f (Get-PropertyValue $Frame 'X'), (Get-PropertyValue $Frame 'Y'), (Get-PropertyValue $Frame 'Width'), (Get-PropertyValue $Frame 'Height'))
}

function ConvertTo-FrameObject {
    param($Frame)
    return [pscustomobject]@{
        X      = [double](Get-PropertyValue $Frame 'x')
        Y      = [double](Get-PropertyValue $Frame 'y')
        Width  = [double](Get-PropertyValue $Frame 'width')
        Height = [double](Get-PropertyValue $Frame 'height')
    }
}

function ConvertTo-RectObject {
    param($Rect)
    return [pscustomobject]@{
        X      = [double]$Rect.Left
        Y      = [double]$Rect.Top
        Width  = [double]($Rect.Right - $Rect.Left)
        Height = [double]($Rect.Bottom - $Rect.Top)
    }
}

function New-FrameExpectation {
    param([double]$X, [double]$Y, [double]$Width, [double]$Height)
    return [pscustomobject]@{ X = $X; Y = $Y; Width = $Width; Height = $Height }
}

function Test-FrameNear {
    param($Actual, $Expected, [double]$Tolerance = 10.0)
    $dx = [Math]::Abs([double]$Actual.X - [double]$Expected.X)
    $dy = [Math]::Abs([double]$Actual.Y - [double]$Expected.Y)
    $dw = [Math]::Abs([double]$Actual.Width - [double]$Expected.Width)
    $dh = [Math]::Abs([double]$Actual.Height - [double]$Expected.Height)
    return ($dx -le $Tolerance -and $dy -le $Tolerance -and $dw -le $Tolerance -and $dh -le $Tolerance)
}

# ---------------------------------------------------------------------------
# Process helpers (all CLI calls go through System.Diagnostics.Process with a
# hard timeout; no native-command invocation, so nothing can hang the script)
# ---------------------------------------------------------------------------

function Invoke-Process {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string]$Arguments = '',
        [string]$WorkingDirectory = '',
        [hashtable]$Environment = @{},
        [int]$TimeoutMs = 15000
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    $psi.Arguments = $Arguments
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    if ($WorkingDirectory) { $psi.WorkingDirectory = $WorkingDirectory }
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    foreach ($key in @($Environment.Keys)) {
        $psi.Environment[[string]$key] = [string]$Environment[$key]
    }

    $result = [pscustomobject]@{
        FilePath   = $FilePath
        Arguments  = $Arguments
        ExitCode   = -1
        StdOut     = ''
        StdErr     = ''
        TimedOut   = $false
        StartError = ''
    }

    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $psi
    try {
        [void]$process.Start()
    } catch {
        $result.StartError = $_.Exception.Message
        return $result
    }

    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    $exited = $process.WaitForExit($TimeoutMs)
    if (-not $exited) {
        $result.TimedOut = $true
        try { $process.Kill($true) } catch { }
        try { [void]$process.WaitForExit(3000) } catch { }
        try { $result.StdOut = $stdoutTask.GetAwaiter().GetResult() } catch { }
        try { $result.StdErr = $stderrTask.GetAwaiter().GetResult() } catch { }
        $result.ExitCode = -1
        $process.Dispose()
        return $result
    }

    $result.StdOut = $stdoutTask.GetAwaiter().GetResult()
    $result.StdErr = $stderrTask.GetAwaiter().GetResult()
    $process.WaitForExit()
    $result.ExitCode = $process.ExitCode
    $process.Dispose()
    return $result
}

function Invoke-Loop {
    param(
        [Parameter(Mandatory = $true)][string]$Arguments,
        [int]$TimeoutMs = 0
    )
    if ($TimeoutMs -le 0) { $TimeoutMs = $script:CliTimeoutMs }
    $result = Invoke-Process -FilePath $script:CliExe -Arguments $Arguments -WorkingDirectory $script:BinDir -Environment $script:ChildEnv -TimeoutMs $TimeoutMs
    $parsed = ConvertFrom-LoopJson -Text $result.StdOut
    $result | Add-Member -NotePropertyName 'Json' -NotePropertyValue $parsed
    return $result
}

function Start-DaemonProcess {
    param(
        [Parameter(Mandatory = $true)][string]$ExePath,
        [hashtable]$Environment = @{}
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $ExePath
    $psi.Arguments = '--daemon --start-hidden'
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.WorkingDirectory = Split-Path -Parent $ExePath
    foreach ($key in @($Environment.Keys)) {
        $psi.Environment[[string]$key] = [string]$Environment[$key]
    }
    return [System.Diagnostics.Process]::Start($psi)
}

# ---------------------------------------------------------------------------
# Window frame helpers (P/Invoke)
# ---------------------------------------------------------------------------

function Get-WindowFrames {
    param([IntPtr]$Handle)
    $windowRect = [LoopSmokeNative+RECT]::new()
    $visibleRect = [LoopSmokeNative+RECT]::new()
    $dwmOk = $false
    $ok = [LoopSmokeNative]::GetFrames($Handle, [ref]$windowRect, [ref]$visibleRect, [ref]$dwmOk)
    if (-not $ok) { return $null }
    return [pscustomobject]@{
        Window  = [pscustomobject]@{
            X      = [double]$windowRect.Left
            Y      = [double]$windowRect.Top
            Width  = [double]($windowRect.Right - $windowRect.Left)
            Height = [double]($windowRect.Bottom - $windowRect.Top)
        }
        Visible = [pscustomobject]@{
            X      = [double]$visibleRect.Left
            Y      = [double]$visibleRect.Top
            Width  = [double]($visibleRect.Right - $visibleRect.Left)
            Height = [double]($visibleRect.Bottom - $visibleRect.Top)
        }
        DwmOk   = $dwmOk
    }
}

function Test-FrameExpectation {
    param(
        [Parameter(Mandatory = $true)][string]$Label,
        [Parameter(Mandatory = $true)]$Expect,
        [double]$Tolerance = 10.0
    )
    $script:FrameCheckCount++
    if ($script:WindowHandle -eq [IntPtr]::Zero) {
        Add-Check "frame:$Label" $false 'window handle not resolved (id -> HWND mapping failed)'
        return
    }
    $frames = Get-WindowFrames -Handle $script:WindowHandle
    if ($null -eq $frames) {
        Add-Check "frame:$Label" $false 'GetWindowRect/DwmGetWindowAttribute failed'
        return
    }
    $visible = $frames.Visible
    $windowRect = $frames.Window
    $dx = [Math]::Abs($visible.X - [double]$Expect.X)
    $dy = [Math]::Abs($visible.Y - [double]$Expect.Y)
    $dw = [Math]::Abs($visible.Width - [double]$Expect.Width)
    $dh = [Math]::Abs($visible.Height - [double]$Expect.Height)
    $near = ($dx -le $Tolerance -and $dy -le $Tolerance -and $dw -le $Tolerance -and $dh -le $Tolerance)
    $dwmAndWindowOk = $frames.DwmOk -and ($windowRect.Width -ge $visible.Width) -and ($windowRect.Height -ge $visible.Height)
    $ok = $near -and $dwmAndWindowOk
    $detail = 'visible={0} expected={1} delta=({2},{3},{4},{5}) tol={6} windowRect={7} dwm={8}' -f `
        (Format-Frame $visible), (Format-Frame $Expect), [Math]::Round($dx, 1), [Math]::Round($dy, 1), `
        [Math]::Round($dw, 1), [Math]::Round($dh, 1), $Tolerance, (Format-Frame $windowRect), $frames.DwmOk
    Add-Check "frame:$Label" $ok $detail
}

function Test-MaximizedCheck {
    param(
        [Parameter(Mandatory = $true)][string]$Label,
        [double]$Tolerance = 16.0
    )
    $script:FrameCheckCount++
    if ($script:WindowHandle -eq [IntPtr]::Zero) {
        Add-Check "frame:$Label" $false 'window handle not resolved (id -> HWND mapping failed)'
        return
    }
    $frames = Get-WindowFrames -Handle $script:WindowHandle
    if ($null -eq $frames) {
        Add-Check "frame:$Label" $false 'GetWindowRect/DwmGetWindowAttribute failed'
        return
    }
    $work = $script:WorkArea
    if ($null -eq $work) {
        Add-Check "frame:$Label" $false 'work area not resolved'
        return
    }
    $visible = $frames.Visible
    $zoomed = [LoopSmokeNative]::IsWindowZoomed($script:WindowHandle)
    # A native maximized window covers the work area; DWM reports it extending a
    # few pixels beyond the work area edges to hide the resize border.
    $covers = ($visible.X -le ($work.X + $Tolerance)) -and
        ($visible.Y -le ($work.Y + $Tolerance)) -and
        (($visible.X + $visible.Width) -ge ($work.X + $work.Width - $Tolerance)) -and
        (($visible.Y + $visible.Height) -ge ($work.Y + $work.Height - $Tolerance))
    $sized = ([Math]::Abs($visible.Width - $work.Width) -le $Tolerance) -and
        ([Math]::Abs($visible.Height - $work.Height) -le $Tolerance)
    $ok = $zoomed -and $covers -and $sized -and $frames.DwmOk
    $detail = 'visible={0} work={1} zoomed={2} tol={3}' -f (Format-Frame $visible), (Format-Frame $work), $zoomed, $Tolerance
    Add-Check "frame:$Label" $ok $detail
}

# ---------------------------------------------------------------------------
# Loop-specific helpers
# ---------------------------------------------------------------------------

function Get-NotepadWindowIds {
    param($Json)
    $result = Get-PropertyValue $Json 'result'
    $windows = Get-PropertyValue $result 'windows'
    if ($null -ne $windows) {
        foreach ($window in @($windows)) {
            $appName = [string](Get-PropertyValue $window 'appName')
            $title = [string](Get-PropertyValue $window 'title')
            if ($appName -match 'Notepad' -or $title -match 'Notepad') {
                Write-Output ([int64](Get-PropertyValue $window 'id'))
            }
        }
    }
}

function Get-RegistrySnapshot {
    $runValue = $null
    $urlClass = $null
    try {
        $runKey = Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -ErrorAction SilentlyContinue
        if ($null -ne $runKey) { $runValue = Get-PropertyValue $runKey 'Loop4Win'; if (-not $runValue) { $runValue = Get-PropertyValue $runKey 'Loop' } }
    } catch {
        $runValue = $null
    }
    try {
        $urlClass = Test-Path -LiteralPath 'HKCU:\Software\Classes\loop'
    } catch {
        $urlClass = $null
    }
    return [pscustomobject]@{ RunLoop = $runValue; UrlClassLoop = $urlClass }
}

function Get-ConfigSnapshot {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($Path)) { return 'absent' }
    if (-not (Test-Path -LiteralPath $Path)) { return 'absent' }
    $item = Get-Item -LiteralPath $Path
    return ('length={0};mtimeUtc={1:O}' -f $item.Length, $item.LastWriteTimeUtc)
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

Write-Host '== Loop smoke test (docs/07 M4-7) =='
Write-Host "RepoRoot : $RepoRoot"
Write-Host "BinDir   : $BinDir"

$abort = $false
if (-not (Test-Path -LiteralPath $appExe) -or -not (Test-Path -LiteralPath $script:CliExe)) {
    if ($SkipBuild) {
        Add-Check 'binaries present' $false "Loop4Win.exe/loop.exe missing in $BinDir (-SkipBuild)"
        $abort = $true
    } else {
        Write-Host 'binaries missing -> cargo build -p loop-app -p loop-cli'
        $build = Invoke-Process -FilePath 'cargo' -Arguments 'build -p loop-app -p loop-cli' -WorkingDirectory $RepoRoot -TimeoutMs 600000
        $buildDetail = if ($build.StartError) {
            "start failed: $($build.StartError)"
        } elseif ($build.TimedOut) {
            'timed out after 600000 ms'
        } else {
            "exit=$($build.ExitCode)"
        }
        $buildOk = ($build.ExitCode -eq 0) -and (-not $build.TimedOut) -and (-not $build.StartError)
        Add-Check 'cargo build -p loop-app -p loop-cli' $buildOk $buildDetail
        if (-not $buildOk) {
            Write-Host ($build.StdOut -split "`r?`n" | Where-Object { $_ } | Select-Object -Last 10 | Out-String).Trim()
            Write-Host ($build.StdErr -split "`r?`n" | Where-Object { $_ } | Select-Object -Last 15 | Out-String).Trim()
            $abort = $true
        } elseif (-not (Test-Path -LiteralPath $appExe) -or -not (Test-Path -LiteralPath $script:CliExe)) {
            Add-Check 'binaries present after build' $false "still missing in $BinDir"
            $abort = $true
        }
    }
} else {
    Add-Check 'binaries present' $true "$appExe, $($script:CliExe)"
}

$tempRoot = $null
$logDir = ''
$appDataDir = ''
$daemonProcess = $null
$notepadLauncher = $null
$notepadPidsBefore = @()
$notepadId = 0
$notepadWindow = $null
$ready = $false
$realConfigFile = ''
$configBefore = 'absent'
$registryBefore = $null

if (-not $abort) {
    $tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('loop-smoke-' + [guid]::NewGuid().ToString('N'))
    $logDir = Join-Path $tempRoot 'logs'
    $appDataDir = Join-Path $tempRoot 'appdata'
    New-Item -ItemType Directory -Force -Path $logDir, $appDataDir | Out-Null
    $script:ChildEnv = @{ 'LOOP_LOG_DIR' = $logDir; 'APPDATA' = $appDataDir }

    $realAppData = [Environment]::GetEnvironmentVariable('APPDATA')
    if (-not [string]::IsNullOrWhiteSpace($realAppData)) {
        $realConfigFile = Join-Path (Join-Path $realAppData 'Loop4Win') 'settings.json'
    }
    $configBefore = Get-ConfigSnapshot -Path $realConfigFile
    $registryBefore = Get-RegistrySnapshot

    try {
        Write-Host ''
        Write-Host '== daemon =='
        Write-Host "sandbox : $tempRoot"
        try {
            $daemonProcess = Start-DaemonProcess -ExePath $appExe -Environment $script:ChildEnv
        } catch {
            Add-Check 'daemon process started' $false $_.Exception.Message
            $daemonProcess = $null
        }

        $probe = $null
        $readyDetail = ''
        if ($null -ne $daemonProcess) {
            $deadline = [DateTime]::UtcNow.AddSeconds(10)
            while ([DateTime]::UtcNow -lt $deadline) {
                $probe = Invoke-Loop -Arguments 'list screens --no-launch --json' -TimeoutMs 3000
                if ($probe.ExitCode -eq 0 -and (Test-LoopSuccess $probe.Json)) {
                    $ready = $true
                    break
                }
                if ($daemonProcess.HasExited) {
                    $readyDetail = "daemon exited early (exit=$($daemonProcess.ExitCode))"
                    break
                }
                Start-Sleep -Milliseconds 250
            }
            if (-not $ready -and -not $readyDetail) {
                $lastExit = if ($null -ne $probe) { $probe.ExitCode } else { 'n/a' }
                $readyDetail = "pipe did not answer within 10 s (last exit=$lastExit)"
            }
        }
        Add-Check 'daemon ready (pipe answers list screens --no-launch --json)' $ready $readyDetail

        if ($ready) {
            try {
                # ---------- config isolation ----------
                $sandboxSettings = Join-Path $appDataDir 'Loop\settings.json'
                Add-Check 'sandbox APPDATA receives settings.json' (Test-Path -LiteralPath $sandboxSettings) $sandboxSettings

                # ---------- list screens ----------
                Write-Host ''
                Write-Host '== list screens / actions / keybinds / windows =='
                $screens = Invoke-Loop -Arguments 'list screens --no-launch --json'
                Add-Check 'list screens exit 0 + success' (($screens.ExitCode -eq 0) -and (Test-LoopSuccess $screens.Json)) "exit=$($screens.ExitCode)"

                $screensResult = Get-PropertyValue $screens.Json 'result'
                $screensRaw = Get-PropertyValue $screensResult 'screens'
                $screenList = @()
                if ($null -ne $screensRaw) { $screenList = @($screensRaw) }
                Add-Check 'list screens returns >= 1 screen' ($screenList.Count -ge 1) "count=$($screenList.Count)"

                $mainScreen = $null
                foreach ($screen in $screenList) {
                    if ((Get-PropertyValue $screen 'isMain') -eq $true) { $mainScreen = $screen; break }
                }
                $mainScreenFrame = ConvertTo-FrameObject (Get-PropertyValue $mainScreen 'frame')
                Add-Check 'list screens contains a main screen with a valid frame' (($null -ne $mainScreen) -and ($mainScreenFrame.Width -gt 0) -and ($mainScreenFrame.Height -gt 0)) ("frame=" + (Format-Frame $mainScreenFrame))

                $primaryMonitorRect = [LoopSmokeNative+RECT]::new()
                $primaryWorkRect = [LoopSmokeNative+RECT]::new()
                $primaryOk = [LoopSmokeNative]::TryGetPrimaryMonitor([ref]$primaryMonitorRect, [ref]$primaryWorkRect)
                if ($primaryOk) {
                    $primaryMonitor = ConvertTo-RectObject $primaryMonitorRect
                    $primaryWork = ConvertTo-RectObject $primaryWorkRect
                    $primaryNear = Test-FrameNear -Actual $mainScreenFrame -Expected $primaryMonitor -Tolerance 2.0
                    Add-Check 'list screens main frame matches P/Invoke primary monitor' (($null -ne $mainScreen) -and $primaryNear) ("cli=" + (Format-Frame $mainScreenFrame) + " monitor=" + (Format-Frame $primaryMonitor) + " work=" + (Format-Frame $primaryWork))
                } else {
                    Add-Check 'primary monitor query (P/Invoke)' $false 'TryGetPrimaryMonitor failed'
                }

                # ---------- list actions ----------
                $actions = Invoke-Loop -Arguments 'list actions --no-launch --json'
                Add-Check 'list actions exit 0 + success' (($actions.ExitCode -eq 0) -and (Test-LoopSuccess $actions.Json)) "exit=$($actions.ExitCode)"
                $actionsResult = Get-PropertyValue $actions.Json 'result'
                $actionsRaw = Get-PropertyValue $actionsResult 'actions'
                $actionList = @()
                if ($null -ne $actionsRaw) { $actionList = @($actionsRaw) }
                $actionKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
                foreach ($actionEntry in $actionList) {
                    $key = [string](Get-PropertyValue $actionEntry 'key')
                    if ($key) { [void]$actionKeys.Add($key) }
                }
                Add-Check 'list actions has >= 100 actions' ($actionKeys.Count -ge 100) "count=$($actionKeys.Count)"

                # ---------- list keybinds ----------
                $keybinds = Invoke-Loop -Arguments 'list keybinds --no-launch --json'
                Add-Check 'list keybinds exit 0 + success' (($keybinds.ExitCode -eq 0) -and (Test-LoopSuccess $keybinds.Json)) "exit=$($keybinds.ExitCode)"
                $keybindsResult = Get-PropertyValue $keybinds.Json 'result'
                $bindingsRaw = Get-PropertyValue $keybindsResult 'bindings'
                $bindingList = @()
                if ($null -ne $bindingsRaw) { $bindingList = @($bindingsRaw) }
                $hasMaximizeKeybind = $false
                foreach ($binding in $bindingList) {
                    if ([string](Get-PropertyValue $binding 'target') -eq 'keybind:maximize') { $hasMaximizeKeybind = $true; break }
                }
                Add-Check 'list keybinds includes keybind:maximize' $hasMaximizeKeybind "count=$($bindingList.Count)"

                # ---------- windows before Notepad ----------
                $windowsBefore = Invoke-Loop -Arguments 'list windows --no-launch --json'
                Add-Check 'list windows exit 0 + success' (($windowsBefore.ExitCode -eq 0) -and (Test-LoopSuccess $windowsBefore.Json)) "exit=$($windowsBefore.ExitCode)"
                $preNotepadIds = @(Get-NotepadWindowIds -Json $windowsBefore.Json)

                # ---------- start Notepad ----------
                Write-Host ''
                Write-Host '== notepad =='
                $notepadPidsBefore = @(Get-Process -Name 'notepad' -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
                try {
                    $notepadLauncher = Start-Process -FilePath 'notepad.exe' -PassThru
                } catch {
                    $notepadLauncher = $null
                    Write-Host "notepad start failed: $($_.Exception.Message)"
                }
                $deadline = [DateTime]::UtcNow.AddSeconds(10)
                while ([DateTime]::UtcNow -lt $deadline -and $null -eq $notepadWindow) {
                    $windowsNow = Invoke-Loop -Arguments 'list windows --no-launch --json'
                    if ($windowsNow.ExitCode -eq 0 -and (Test-LoopSuccess $windowsNow.Json)) {
                        $windowsResult = Get-PropertyValue $windowsNow.Json 'result'
                        $windowsRaw = Get-PropertyValue $windowsResult 'windows'
                        if ($null -ne $windowsRaw) {
                            foreach ($window in @($windowsRaw)) {
                                $windowId = [int64](Get-PropertyValue $window 'id')
                                $appName = [string](Get-PropertyValue $window 'appName')
                                $title = [string](Get-PropertyValue $window 'title')
                                if (-not ($appName -match 'Notepad' -or $title -match 'Notepad')) { continue }
                                if ($preNotepadIds -contains $windowId) { continue }
                                $candidateFrame = ConvertTo-FrameObject (Get-PropertyValue $window 'frame')
                                if ($candidateFrame.Width -le 0 -or $candidateFrame.Height -le 0) { continue }
                                if ($null -eq $notepadWindow -or $windowId -gt $notepadId) {
                                    $notepadWindow = $window
                                    $notepadId = $windowId
                                }
                            }
                        }
                    }
                    if ($null -eq $notepadWindow) { Start-Sleep -Milliseconds 250 }
                }
                if ($null -ne $notepadWindow) {
                    $notepadTitle = [string](Get-PropertyValue $notepadWindow 'title')
                    $notepadFrame = ConvertTo-FrameObject (Get-PropertyValue $notepadWindow 'frame')
                    Add-Check 'notepad window listed by loop list windows' $true "id=$notepadId title='$notepadTitle' frame=$(Format-Frame $notepadFrame)"
                } else {
                    $notepadTitle = ''
                    $notepadFrame = $null
                    Add-Check 'notepad window listed by loop list windows' $false 'no new Notepad window appeared within 10 s'
                }

                if ($null -ne $notepadWindow) {
                    # ---------- map loop window id -> HWND via title + DWM frame ----------
                    $mapped = [IntPtr]::Zero
                    $mapDeadline = [DateTime]::UtcNow.AddSeconds(3)
                    while ([DateTime]::UtcNow -lt $mapDeadline -and $mapped -eq [IntPtr]::Zero) {
                        $mapped = [LoopSmokeNative]::FindWindowByTitleAndFrame($notepadTitle, [int]$notepadFrame.X, [int]$notepadFrame.Y, [int]$notepadFrame.Width, [int]$notepadFrame.Height, 2)
                        if ($mapped -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 150 }
                    }
                    $script:WindowHandle = $mapped
                    Add-Check 'window id mapped to HWND (title + DWM visible frame)' ($mapped -ne [IntPtr]::Zero) "hwnd=$mapped"

                    # ---------- expected work area from P/Invoke ----------
                    $monitorRect = [LoopSmokeNative+RECT]::new()
                    $workRect = [LoopSmokeNative+RECT]::new()
                    $monitorOk = $false
                    if ($mapped -ne [IntPtr]::Zero) {
                        $monitorOk = [LoopSmokeNative]::TryGetMonitor($mapped, [ref]$monitorRect, [ref]$workRect)
                    }
                    $work = $null
                    if ($monitorOk) {
                        $monitor = ConvertTo-RectObject $monitorRect
                        $work = ConvertTo-RectObject $workRect
                        $script:WorkArea = $work
                        Add-Check 'monitor work area resolved (P/Invoke)' $true ("monitor=" + (Format-Frame $monitor) + " work=" + (Format-Frame $work))
                    } else {
                        Add-Check 'monitor work area resolved (P/Invoke)' $false 'TryGetMonitor failed'
                    }

                    # ---------- initial frame (P/Invoke) + CLI frame consistency ----------
                    Start-Sleep -Milliseconds 200
                    $initialFrame = $null
                    if ($mapped -ne [IntPtr]::Zero) {
                        $frames = Get-WindowFrames -Handle $mapped
                        if ($null -ne $frames) {
                            $initialFrame = $frames.Visible
                            Add-Check 'CLI window frame matches DWM visible frame' (Test-FrameNear -Actual $frames.Visible -Expected $notepadFrame -Tolerance 2.0) ("cli=$(Format-Frame $notepadFrame) dwm=$(Format-Frame $frames.Visible) windowRect=$(Format-Frame $frames.Window)")
                            $deltaOk = $frames.DwmOk -and ($frames.Window.Width -ge $frames.Visible.Width) -and ($frames.Window.Height -ge $frames.Visible.Height)
                            Add-Check 'GetWindowRect covers DWMWA_EXTENDED_FRAME_BOUNDS' $deltaOk ("windowRect=$(Format-Frame $frames.Window) dwm=$(Format-Frame $frames.Visible) dwmOk=$($frames.DwmOk)")
                        } else {
                            Add-Check 'CLI window frame matches DWM visible frame' $false 'GetFrames failed'
                            Add-Check 'GetWindowRect covers DWMWA_EXTENDED_FRAME_BOUNDS' $false 'GetFrames failed'
                        }
                    } else {
                        Add-Check 'CLI window frame matches DWM visible frame' $false 'window handle not resolved'
                        Add-Check 'GetWindowRect covers DWMWA_EXTENDED_FRAME_BOUNDS' $false 'window handle not resolved'
                    }

                    # ---------- action plan ----------
                    if ($null -eq $work) {
                        $work = New-FrameExpectation 0 0 0 0
                    }
                    $wx = [double]$work.X
                    $wy = [double]$work.Y
                    $ww = [double]$work.Width
                    $wh = [double]$work.Height
                    $halfW = $ww / 2.0
                    $halfH = $wh / 2.0
                    $thirdW = $ww / 3.0
                    $thirdH = $wh / 3.0
                    $twoThirdW = $ww * 2.0 / 3.0
                    $twoThirdH = $wh * 2.0 / 3.0
                    $almostW = $ww * 0.9
                    $almostH = $wh * 0.9
                    $centerThirdX = $wx + ($ww - $thirdW) / 2.0

                    $eLeftHalf = New-FrameExpectation $wx $wy $halfW $wh
                    $eRightHalf = New-FrameExpectation ($wx + $halfW) $wy $halfW $wh
                    $eTopHalf = New-FrameExpectation $wx $wy $ww $halfH
                    $eBottomHalf = New-FrameExpectation $wx ($wy + $halfH) $ww $halfH
                    $eTopLeftQuarter = New-FrameExpectation $wx $wy $halfW $halfH
                    $eTopRightQuarter = New-FrameExpectation ($wx + $halfW) $wy $halfW $halfH
                    $eBottomLeftQuarter = New-FrameExpectation $wx ($wy + $halfH) $halfW $halfH
                    $eBottomRightQuarter = New-FrameExpectation ($wx + $halfW) ($wy + $halfH) $halfW $halfH
                    $eLeftThird = New-FrameExpectation $wx $wy $thirdW $wh
                    $eRightThird = New-FrameExpectation ($wx + $twoThirdW) $wy $thirdW $wh
                    $eCenter = New-FrameExpectation $centerThirdX $wy $thirdW $wh
                    $eTopThird = New-FrameExpectation $wx $wy $ww $thirdH
                    $eBottomThird = New-FrameExpectation $wx ($wy + $twoThirdH) $ww $thirdH
                    $eAlmostMaximize = New-FrameExpectation ($wx + $ww * 0.05) ($wy + $wh * 0.05) $almostW $almostH
                    $eMaximizeWidth = New-FrameExpectation $wx $wy $ww $halfH
                    $eMaximizeHeight = New-FrameExpectation $wx $wy $halfW $wh
                    $eLeftTwoThirds = New-FrameExpectation $wx $wy $twoThirdW $wh
                    $eRightTwoThirds = New-FrameExpectation ($wx + $thirdW) $wy $twoThirdW $wh

                    # Deterministic action sequence. Every entry is one
                    # `loop run <action> --window-id <id> --json` call; entries
                    # with an Expect object are additionally verified with
                    # GetWindowRect + DwmGetWindowAttribute.
                    $plan = @(
                        @{ Action = 'left-half';           Check = 'frame'; Expect = $eLeftHalf }
                        @{ Action = 'right-half';          Check = 'frame'; Expect = $eRightHalf }
                        @{ Action = 'top-half';            Check = 'frame'; Expect = $eTopHalf }
                        @{ Action = 'bottom-half';         Check = 'frame'; Expect = $eBottomHalf }
                        @{ Action = 'top-left-quarter';    Check = 'frame'; Expect = $eTopLeftQuarter }
                        @{ Action = 'top-right-quarter';   Check = 'frame'; Expect = $eTopRightQuarter }
                        @{ Action = 'bottom-left-quarter'; Check = 'frame'; Expect = $eBottomLeftQuarter }
                        @{ Action = 'bottom-right-quarter'; Check = 'frame'; Expect = $eBottomRightQuarter }
                        @{ Action = 'left-third';          Check = 'frame'; Expect = $eLeftThird }
                        @{ Action = 'right-third';         Check = 'frame'; Expect = $eRightThird }
                        @{ Action = 'center';              Check = 'frame'; Expect = $eCenter }
                        @{ Action = 'top-third';           Check = 'frame'; Expect = $eTopThird }
                        @{ Action = 'bottom-third';        Check = 'frame'; Expect = $eBottomThird }
                        @{ Action = 'almost-maximize';     Check = 'frame'; Expect = $eAlmostMaximize }
                        @{ Action = 'maximize';            Check = 'maximized'; Expect = $null }
                        @{ Action = 'initial-frame';       Check = 'frame'; Expect = $initialFrame }
                        @{ Action = 'top-left-quarter';    Check = 'none'; Expect = $null }
                        @{ Action = 'maximize-width';      Check = 'frame'; Expect = $eMaximizeWidth }
                        @{ Action = 'bottom-left-quarter'; Check = 'none'; Expect = $null }
                        @{ Action = 'maximize-height';     Check = 'frame'; Expect = $eMaximizeHeight }
                        @{ Action = 'fill-available-space'; Check = 'none'; Expect = $null }
                        @{ Action = 'left-two-thirds';     Check = 'frame'; Expect = $eLeftTwoThirds }
                        @{ Action = 'right-two-thirds';    Check = 'frame'; Expect = $eRightTwoThirds }
                        @{ Action = 'larger';              Check = 'none'; Expect = $null }
                        @{ Action = 'smaller';             Check = 'none'; Expect = $null }
                        @{ Action = 'scale-up';            Check = 'none'; Expect = $null }
                        @{ Action = 'scale-down';          Check = 'none'; Expect = $null }
                        @{ Action = 'grow-left';           Check = 'none'; Expect = $null }
                        @{ Action = 'grow-right';          Check = 'none'; Expect = $null }
                        @{ Action = 'grow-top';            Check = 'none'; Expect = $null }
                        @{ Action = 'grow-bottom';         Check = 'none'; Expect = $null }
                        @{ Action = 'shrink-left';         Check = 'none'; Expect = $null }
                        @{ Action = 'shrink-right';        Check = 'none'; Expect = $null }
                        @{ Action = 'shrink-top';          Check = 'none'; Expect = $null }
                        @{ Action = 'shrink-bottom';       Check = 'none'; Expect = $null }
                        @{ Action = 'move-up';             Check = 'none'; Expect = $null }
                        @{ Action = 'move-down';           Check = 'none'; Expect = $null }
                        @{ Action = 'move-left';           Check = 'none'; Expect = $null }
                        @{ Action = 'move-right';          Check = 'none'; Expect = $null }
                        @{ Action = 'undo';                Check = 'none'; Expect = $null }
                        @{ Action = 'initial-frame';       Check = 'frame'; Expect = $initialFrame }
                    )

                    Write-Host ''
                    Write-Host '== actions =='
                    foreach ($entry in $plan) {
                        $actionName = [string]$entry.Action
                        $script:ActionRuns++
                        if (-not $actionKeys.Contains($actionName)) {
                            $script:ActionRunFailures++
                            Add-Check "run $actionName" $false 'action key missing from loop list actions'
                            continue
                        }
                        $run = Invoke-Loop -Arguments ("run {0} --window-id {1} --json" -f $actionName, $notepadId)
                        $runOk = ($run.ExitCode -eq 0) -and (Test-LoopSuccess $run.Json) -and (-not $run.TimedOut) -and (-not $run.StartError)
                        $runDetail = ''
                        if ($runOk) {
                            [void]$script:DistinctActions.Add($actionName)
                            $runResult = Get-PropertyValue $run.Json 'result'
                            $runAction = Get-PropertyValue $runResult 'action'
                            $runWindow = Get-PropertyValue $runResult 'window'
                            $runFrameRaw = Get-PropertyValue $runWindow 'frame'
                            $runFrame = if ($null -ne $runFrameRaw) { ConvertTo-FrameObject $runFrameRaw } else { $null }
                            $runDetail = 'exit=0 action={0} frame={1}' -f ([string](Get-PropertyValue $runAction 'key')), (Format-Frame $runFrame)
                        } else {
                            $script:ActionRunFailures++
                            $runError = Get-PropertyValue $run.Json 'error'
                            $errorCode = [string](Get-PropertyValue $runError 'code')
                            $errorMessage = [string](Get-PropertyValue $runError 'message')
                            if ($run.StartError) {
                                $runDetail = "start error: $($run.StartError)"
                            } elseif ($run.TimedOut) {
                                $runDetail = "timed out after $TimeoutMs ms"
                            } elseif ($run.Json) {
                                $runDetail = "exit=$($run.ExitCode) error=${errorCode}: ${errorMessage}"
                            } else {
                                $runDetail = "exit=$($run.ExitCode) stderr=$($run.StdErr.Trim())"
                            }
                        }
                        Add-Check "run $actionName" $runOk $runDetail

                        if ($null -ne $entry.Expect -and $entry.Expect -is [pscustomobject]) {
                            Test-FrameExpectation -Label $actionName -Expect $entry.Expect
                        } elseif ($entry.Check -eq 'maximized') {
                            Test-MaximizedCheck -Label $actionName
                        }
                    }

                    Add-Check 'distinct actions executed >= 20' ($script:DistinctActions.Count -ge 20) "distinct=$($script:DistinctActions.Count) runs=$($script:ActionRuns) failures=$($script:ActionRunFailures)"
                    Add-Check 'frame assertions executed >= 8' ($script:FrameCheckCount -ge 8) "frameChecks=$($script:FrameCheckCount)"

                    # ---------- keybind target ----------
                    Write-Host ''
                    Write-Host '== keybind + error paths =='
                    $keybindRun = Invoke-Loop -Arguments ("run keybind:maximize --window-id {0} --json" -f $notepadId)
                    $keybindResult = Get-PropertyValue $keybindRun.Json 'result'
                    $keybindAction = Get-PropertyValue $keybindResult 'action'
                    $keybindOk = ($keybindRun.ExitCode -eq 0) -and (Test-LoopSuccess $keybindRun.Json) -and ([string](Get-PropertyValue $keybindAction 'key') -eq 'maximize')
                    Add-Check 'run keybind:maximize --window-id <id> --json' $keybindOk ("exit=$($keybindRun.ExitCode) action=" + [string](Get-PropertyValue $keybindAction 'key'))
                    if ($mapped -ne [IntPtr]::Zero) {
                        $zoomed = [LoopSmokeNative]::IsWindowZoomed($mapped)
                        Add-Check 'keybind:maximize maximizes the window (IsZoomed)' $zoomed "zoomed=$zoomed"
                    }
                    [void](Invoke-Loop -Arguments ("run initial-frame --window-id {0} --json" -f $notepadId))
                }

                # ---------- CLI error paths (daemon still running) ----------
                if ($null -eq $notepadWindow) {
                    Write-Host ''
                    Write-Host '== error paths =='
                }
                $invalid = Invoke-Loop -Arguments 'list bogus --json'
                Add-Check 'invalid list command exits 64' ($invalid.ExitCode -eq 64) "exit=$($invalid.ExitCode)"

                $mutual = Invoke-Loop -Arguments ("run maximize --window-id {0} --bundle-id some.app --json" -f $notepadId)
                Add-Check '--window-id + --bundle-id exits 64' ($mutual.ExitCode -eq 64) "exit=$($mutual.ExitCode)"

                $unknownId = 987654321
                $unknown = Invoke-Loop -Arguments ("run maximize --window-id {0} --json" -f $unknownId)
                $unknownError = Get-PropertyValue $unknown.Json 'error'
                $unknownOk = ($unknown.ExitCode -ne 0) -and ((Get-PropertyValue $unknown.Json 'success') -eq $false) -and ($null -ne $unknownError)
                Add-Check 'unknown window id fails with error JSON + non-zero exit' $unknownOk ("exit=$($unknown.ExitCode) code=" + [string](Get-PropertyValue $unknownError 'code') + " message=" + [string](Get-PropertyValue $unknownError 'message'))

                # ---------- stop daemon, then --no-launch must exit 69 ----------
                Write-Host ''
                Write-Host '== stop daemon + --no-launch =='
                $stopOk = $false
                if ($null -ne $daemonProcess) {
                    if (-not $daemonProcess.HasExited) {
                        try {
                            Stop-Process -Id $daemonProcess.Id -Force -ErrorAction Stop
                            [void]$daemonProcess.WaitForExit(5000)
                        } catch {
                        }
                    }
                    $stopOk = $daemonProcess.HasExited
                }
                Add-Check 'daemon stopped' $stopOk ("pid=" + $(if ($null -ne $daemonProcess) { $daemonProcess.Id } else { 'none' }) + " exited=" + $(if ($null -ne $daemonProcess) { $daemonProcess.HasExited } else { 'n/a' }))

                $noLaunch = $null
                $deadline = [DateTime]::UtcNow.AddSeconds(5)
                while ([DateTime]::UtcNow -lt $deadline) {
                    $noLaunch = Invoke-Loop -Arguments 'list screens --no-launch --json' -TimeoutMs 5000
                    if ($noLaunch.ExitCode -eq 69) { break }
                    Start-Sleep -Milliseconds 200
                }
                $noLaunchError = if ($null -ne $noLaunch) { Get-PropertyValue $noLaunch.Json 'error' } else { $null }
                $noLaunchOk = ($null -ne $noLaunch) -and ($noLaunch.ExitCode -eq 69) -and ((Get-PropertyValue $noLaunch.Json 'success') -eq $false)
                Add-Check '--no-launch with daemon stopped exits 69' $noLaunchOk ("exit=" + $(if ($null -ne $noLaunch) { $noLaunch.ExitCode } else { 'n/a' }) + " code=" + [string](Get-PropertyValue $noLaunchError 'code'))
            } catch {
                Add-Check 'unexpected error during functional checks' $false $_.Exception.Message
            }
        }
    } finally {
        if ($KeepOpen) {
            Write-Host ''
            Write-Host 'KeepOpen: leaving Notepad and the sandbox in place (daemon was stopped by the --no-launch check)'
            Write-Host "  sandbox : $tempRoot"
            Write-Host "  logs    : $logDir"
            Write-Host "  notepad window id=$notepadId hwnd=$($script:WindowHandle)"
        } else {
            # close Notepad (only what this run opened: WM_CLOSE on our hwnd, then
            # kill notepad processes that did not exist before the run)
            if ($script:WindowHandle -ne [IntPtr]::Zero) {
                try { [void][LoopSmokeNative]::PostClose($script:WindowHandle) } catch { }
            }
            Start-Sleep -Milliseconds 700
            $newNotepad = @(Get-Process -Name 'notepad' -ErrorAction SilentlyContinue | Where-Object { $notepadPidsBefore -notcontains $_.Id })
            foreach ($notepadProcess in $newNotepad) {
                try { Stop-Process -Id $notepadProcess.Id -Force -ErrorAction Stop } catch { }
            }
            if ($null -ne $notepadLauncher -and -not $notepadLauncher.HasExited) {
                try { Stop-Process -Id $notepadLauncher.Id -Force -ErrorAction Stop } catch { }
            }
            # stop the daemon if it is still running
            if ($null -ne $daemonProcess -and -not $daemonProcess.HasExited) {
                try { Stop-Process -Id $daemonProcess.Id -Force -ErrorAction Stop } catch { }
                try { [void]$daemonProcess.WaitForExit(5000) } catch { }
            }
            # remove the temp sandbox
            if ($tempRoot -and (Test-Path -LiteralPath $tempRoot)) {
                Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
            }
        }
    }

    # ---------- residue checks ----------
    Write-Host ''
    Write-Host '== residue =='
    $configAfter = Get-ConfigSnapshot -Path $realConfigFile
    Add-Check 'real %APPDATA%\Loop4Win\settings.json untouched' ($configBefore -eq $configAfter) "before=$configBefore after=$configAfter path=$realConfigFile"
    $registryAfter = Get-RegistrySnapshot
    $registryBeforeText = ($registryBefore | ConvertTo-Json -Compress)
    $registryAfterText = ($registryAfter | ConvertTo-Json -Compress)
    Add-Check 'registry untouched (autostart / loop:// class)' ($registryBeforeText -eq $registryAfterText) "before=$registryBeforeText after=$registryAfterText"
    if ($KeepOpen) {
        Write-Host "[INFO] sandbox kept: $tempRoot"
    } else {
        Add-Check 'sandbox directory removed' (-not (Test-Path -LiteralPath $tempRoot)) $tempRoot
    }
}

if ($null -ne $script:PreviousDpiContext) {
    [LoopSmokeNative]::RestoreThreadDpiAware($script:PreviousDpiContext)
}

Write-Host ''
Write-Host '==== Loop smoke summary ===='
$failedChecks = @($script:ResultList | Where-Object { -not $_.Ok })
$passedChecks = $script:ResultList.Count - $failedChecks.Count
Write-Host ("checks={0} passed={1} failed={2}" -f $script:ResultList.Count, $passedChecks, $failedChecks.Count)
Write-Host ("actions: distinct={0} runs={1} failures={2}" -f $script:DistinctActions.Count, $script:ActionRuns, $script:ActionRunFailures)
Write-Host ("frame checks: {0}" -f $script:FrameCheckCount)
foreach ($failure in $failedChecks) {
    Write-Host ("FAILED: {0} :: {1}" -f $failure.Name, $failure.Detail)
}
if ($failedChecks.Count -gt 0 -or $script:ResultList.Count -eq 0) {
    exit 1
}
exit 0
