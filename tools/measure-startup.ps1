<#
.SYNOPSIS
Measures how long Launcher takes to show its first frame, and to repaint after
each keystroke.

.DESCRIPTION
Builds the release executable with the chosen renderer, then starts it
repeatedly with LAUNCHER_TIMING=1, reading the sample settings and history in
samples/. Each run waits for the first frame, then closes the window. With
-Keys, each run also types a short sequence into the window and measures each
keystroke to the end of its repaint. Keys go through SendInput while the
launcher's window is in the foreground; otherwise, as when Windows doesn't let
it take the foreground, they are posted to the window, so they never reach
another program.

The launcher appends its times to launcher-timing.log in the temporary
folder; the script clears that log first and prints the minimum, median and
95th percentile of each measure.

The window takes the foreground on every run, so don't use the computer while
this runs.

.PARAMETER Renderer
gdi (the default build) or direct2d (the build with the direct2d feature).

.PARAMETER Runs
How many times to start the launcher.

.PARAMETER Keys
Also measure keystroke-to-paint times.

.PARAMETER Screenshot
Instead of measuring, type a sample line into one window and save a PNG of the
window's contents to this path.

.EXAMPLE
pwsh tools/measure-startup.ps1 -Renderer direct2d -Runs 20 -Keys
#>
param(
    [ValidateSet('gdi', 'direct2d')]
    [string]$Renderer = 'gdi',
    [int]$Runs = 20,
    [switch]$Keys,
    [string]$Screenshot
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$targetDir = Join-Path $repo "target\measure\$Renderer"
$exe = Join-Path $targetDir 'release\launcher.exe'
$log = Join-Path ([IO.Path]::GetTempPath()) 'launcher-timing.log'
# The sample settings and history, so every run offers the same suggestions.
# The script never presses Enter, so the launcher never writes to them.
$samples = Join-Path $repo 'samples'

$features = if ($Renderer -eq 'direct2d') { @('--features', 'direct2d') } else { @() }
# Built from the repository, so Cargo reads its .cargo/config.toml, which links
# the C runtime statically.
Push-Location $repo
try {
    & cargo build --release --quiet --target-dir $targetDir @features
    if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
} finally {
    Pop-Location
}

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class LauncherProbe {
    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)]
    struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)]
    struct INPUT { public uint type; public INPUTUNION u; }
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowW(string cls, string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);

    const uint KEYEVENTF_KEYUP = 2, KEYEVENTF_UNICODE = 4;

    // Per-monitor DPI awareness, so window rectangles and screen captures are
    // in physical pixels.
    public static void BeDpiAware() { SetThreadDpiAwarenessContext(new IntPtr(-4)); }

    // The launcher's window, if process `pid` has one.
    public static IntPtr Window(int pid) {
        IntPtr hwnd = FindWindowW("Launcher", null);
        uint owner;
        if (hwnd == IntPtr.Zero) return IntPtr.Zero;
        GetWindowThreadProcessId(hwnd, out owner);
        return owner == (uint)pid ? hwnd : IntPtr.Zero;
    }

    public static bool IsForeground(IntPtr hwnd) { return hwnd != IntPtr.Zero && GetForegroundWindow() == hwnd; }

    public static void Close(IntPtr hwnd) { PostMessageW(hwnd, 0x0010, IntPtr.Zero, IntPtr.Zero); }

    static INPUT Key(ushort vk, ushort scan, uint flags) {
        INPUT input = new INPUT();
        input.type = 1;
        input.u.ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = flags };
        return input;
    }

    // Presses and releases a virtual key, if `hwnd` is in the foreground.
    public static bool Press(IntPtr hwnd, ushort vk) {
        if (!IsForeground(hwnd)) return false;
        INPUT[] inputs = { Key(vk, 0, 0), Key(vk, 0, KEYEVENTF_KEYUP) };
        return SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT))) == 2;
    }

    // Types one character, if `hwnd` is in the foreground.
    public static bool Type(IntPtr hwnd, char c) {
        if (!IsForeground(hwnd)) return false;
        INPUT[] inputs = { Key(0, c, KEYEVENTF_UNICODE), Key(0, c, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP) };
        return SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT))) == 2;
    }

    // Posts a key's press and release straight to the window's queue.
    public static void PostKey(IntPtr hwnd, ushort vk) {
        PostMessageW(hwnd, 0x0100, new IntPtr(vk), new IntPtr(1));
        PostMessageW(hwnd, 0x0101, new IntPtr(vk), new IntPtr(unchecked((int)0xC0000001)));
    }

    // Posts a character straight to the window's queue.
    public static void PostChar(IntPtr hwnd, char c) { PostMessageW(hwnd, 0x0102, new IntPtr(c), new IntPtr(1)); }

    // The window's bounds on screen.
    public static RECT Bounds(IntPtr hwnd) {
        RECT r;
        GetWindowRect(hwnd, out r);
        return r;
    }
}
'@
[LauncherProbe]::BeDpiAware()

# Keys typed in each run with -Keys: a program, two arguments and some edits.
# Strings are typed a character at a time; integers are virtual keys.
$VK_TAB = 0x09; $VK_BACK = 0x08; $VK_DOWN = 0x28
$sequence = @('rob', $VK_TAB, 'src', $VK_DOWN, $VK_TAB, 'back', $VK_TAB, 'mir', $VK_BACK, $VK_BACK)
$screenshotSequence = @('rob', $VK_TAB, 'src', $VK_DOWN, $VK_TAB, 'back', $VK_DOWN, $VK_TAB, '/m')

# Types the sequence into the window, through SendInput while the window is in
# the foreground, otherwise by posting the messages to the window, so keys never
# reach another window. Either way, each keystroke is timed from the arrival of
# its message.
$script:sent = 0
$script:posted = 0
function Send-Sequence([IntPtr]$hwnd, $items) {
    foreach ($item in $items) {
        $keys = if ($item -is [string]) { $item.ToCharArray() } else { @($item) }
        foreach ($key in $keys) {
            $isChar = $key -is [char]
            $sent = if ($isChar) { [LauncherProbe]::Type($hwnd, $key) } else { [LauncherProbe]::Press($hwnd, [uint16]$key) }
            if ($sent) {
                $script:sent++
            } else {
                if ($isChar) { [LauncherProbe]::PostChar($hwnd, $key) } else { [LauncherProbe]::PostKey($hwnd, [uint16]$key) }
                $script:posted++
            }
            # Long enough for each keystroke to be painted before the next.
            Start-Sleep -Milliseconds 40
        }
    }
}

# Saves the window's contents as a PNG. PrintWindow asks the window for its
# own pixels, so nothing else on the screen is captured, even if the window is
# covered; the rounded corners and shadow, which DWM adds, are not included.
function Save-Capture([IntPtr]$hwnd, [string]$path) {
    $r = [LauncherProbe]::Bounds($hwnd)
    $bitmap = [Drawing.Bitmap]::new($r.Right - $r.Left, $r.Bottom - $r.Top)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $hdc = $graphics.GetHdc()
        # PW_RENDERFULLCONTENT, which includes content drawn with Direct2D.
        $null = [LauncherProbe]::PrintWindow($hwnd, $hdc, 2)
        $graphics.ReleaseHdc($hdc)
        $graphics.Dispose()
        $bitmap.Save($path, [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $bitmap.Dispose()
    }
}

function Wait-Startup([int]$processId) {
    $deadline = [DateTime]::Now.AddSeconds(5)
    while ([DateTime]::Now -lt $deadline) {
        if (Test-Path $log) {
            $line = Get-Content $log | Where-Object { $_ -match "^startup pid=$processId " }
            if ($line) { return $line }
        }
        Start-Sleep -Milliseconds 10
    }
    return $null
}

function Start-Launcher {
    $env:LAUNCHER_TIMING = '1'
    $env:LAUNCHER_DATA = $samples
    try { Start-Process -FilePath $exe -PassThru } finally { Remove-Item Env:LAUNCHER_TIMING, Env:LAUNCHER_DATA }
}

function Stop-Launcher($process, [IntPtr]$hwnd) {
    if ($hwnd -ne [IntPtr]::Zero) { [LauncherProbe]::Close($hwnd) }
    if (-not $process.WaitForExit(2000)) { Stop-Process -Id $process.Id -Force }
}

if (Test-Path $log) { Remove-Item $log }

if ($Screenshot) {
    $process = Start-Launcher
    $hwnd = [IntPtr]::Zero
    try {
        $null = Wait-Startup $process.Id
        $hwnd = [LauncherProbe]::Window($process.Id)
        Send-Sequence $hwnd $screenshotSequence
        Start-Sleep -Milliseconds 300
        Save-Capture $hwnd ([IO.Path]::GetFullPath($Screenshot))
        Write-Output "Saved $Screenshot"
    } finally {
        Stop-Launcher $process $hwnd
    }
    return
}

for ($run = 1; $run -le $Runs; $run++) {
    $process = Start-Launcher
    $hwnd = [IntPtr]::Zero
    try {
        if (-not (Wait-Startup $process.Id)) { throw "Run $run showed no first frame." }
        $hwnd = [LauncherProbe]::Window($process.Id)
        if ($Keys) { Send-Sequence $hwnd $sequence }
    } finally {
        Stop-Launcher $process $hwnd
    }
    Start-Sleep -Milliseconds 100
}

function Get-Summary([string]$name, [double[]]$values) {
    if ($values.Count -eq 0) { return }
    $sorted = $values | Sort-Object
    $median = if ($sorted.Count % 2) { $sorted[($sorted.Count - 1) / 2] } else { ($sorted[$sorted.Count / 2 - 1] + $sorted[$sorted.Count / 2]) / 2 }
    $p95 = $sorted[[Math]::Ceiling(0.95 * $sorted.Count) - 1]
    [pscustomobject]@{
        Measure = $name
        Count   = $sorted.Count
        Min     = [Math]::Round($sorted[0], 2)
        Median  = [Math]::Round($median, 2)
        P95     = [Math]::Round($p95, 2)
    }
}

$lines = Get-Content $log
$phases = [ordered]@{}
foreach ($line in $lines | Where-Object { $_ -like 'startup *' }) {
    foreach ($match in [regex]::Matches($line, '(\w+)=([\d.]+)')) {
        $name = $match.Groups[1].Value
        if ($name -eq 'pid') { continue }
        if (-not $phases.Contains($name)) { $phases[$name] = [Collections.Generic.List[double]]::new() }
        $phases[$name].Add([double]$match.Groups[2].Value)
    }
}
$keyTimes = foreach ($line in $lines | Where-Object { $_ -like 'key *' }) {
    [double]([regex]::Match($line, 'ms=([\d.]+)').Groups[1].Value)
}

Write-Output "Renderer: $Renderer; runs: $Runs; milliseconds from process creation, except keystrokes."
$summary = @(foreach ($name in $phases.Keys) { Get-Summary $name $phases[$name].ToArray() })
if ($Keys) { $summary += Get-Summary 'keystroke' $keyTimes }
$summary | Format-Table -AutoSize | Out-String -Width 120 | Write-Output
if ($Keys) { Write-Output "Keystrokes sent with SendInput: $script:sent; posted to the window, which was not in the foreground: $script:posted." }
