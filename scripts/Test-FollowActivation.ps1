# Run while a single pet follows the foreground Codex window. Only the
# temporary form is activated, minimized and closed. No simulated clicks.
[CmdletBinding()]
param(
    [ValidateRange(1, 10)][int]$Cycles = 2,
    [ValidateRange(0, 180)][int]$WaitSeconds = 0
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
if (-not ('FollowActivation' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FollowActivation {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr hwnd, int cmd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr hwnd, int index);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, [Out] int[] rect);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(long xy);
    public static uint Owner(IntPtr w) {
        uint p;
        GetWindowThreadProcessId(w, out p);
        return p;
    }
    public static bool Pinned(IntPtr w) { return (GetWindowLong(w,-20) & 8) != 0; }
    public static int[] Bounds(IntPtr w) {
        var r = new int[4];
        if (!GetWindowRect(w, r)) throw new Exception("Window unavailable");
        return r;
    }
    public static IntPtr CenterHit(IntPtr w) {
        var r = Bounds(w);
        return WindowFromPoint(((long)((r[1]+r[3])/2) << 32) | (uint)((r[0]+r[2])/2));
    }
}
'@
}

function Wait-FollowSample([int]$Milliseconds) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($watch.ElapsedMilliseconds -lt $Milliseconds) {
        [Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 15
    }
}

$waiting = [Diagnostics.Stopwatch]::StartNew()
do {
    $hostWindow = [FollowActivation]::GetForegroundWindow()
    $hostName = (Get-Process -Id ([FollowActivation]::Owner($hostWindow)) -ErrorAction SilentlyContinue).ProcessName
    if ($hostName -in 'ChatGPT','Codex') { break }
    Start-Sleep -Milliseconds 250
} while ($waiting.Elapsed.TotalSeconds -lt $WaitSeconds)
if ($hostName -notin 'ChatGPT','Codex') { throw 'The foreground app must be Codex' }
$petProcess = @(Get-Process -Name 'DragonGirl-Rust','dragon-girl-rust' -ErrorAction SilentlyContinue)
$hit = [FollowActivation]::FindWindow('DragonGirlRustInput', $null)
$portrait = [FollowActivation]::GetWindow($hit, 4)
if ($petProcess.Count -ne 1 -or [FollowActivation]::Owner($portrait) -ne $petProcess[0].Id) {
    throw 'Expected exactly one running pet with an input surface'
}

function Test-FollowSample([string]$Stage, [IntPtr]$Expected, [int]$Count) {
    Wait-FollowSample 420
    if ([FollowActivation]::GetForegroundWindow() -ne $Expected) {
        throw "Foreground changed unexpectedly at $Stage. Test inconclusive."
    }
    $miss = 0
    $pinned = 0
    for ($i=0; $i -lt $Count; $i++) {
        if ([FollowActivation]::GetForegroundWindow() -ne $Expected) {
            throw "Focus lost during $Stage. Test inconclusive."
        }
        if ([FollowActivation]::CenterHit($portrait) -ne $hit) { $miss++ }
        if ([FollowActivation]::Pinned($portrait) -ne [FollowActivation]::Pinned($hostWindow)) { $pinned++ }
        Wait-FollowSample 65
    }
    "$Stage samples=$Count misses=$miss wrongTopmost=$pinned"
    if ($miss -or $pinned) { $script:failed = $true }
}

$script:failed = $false
$previousDpi = [FollowActivation]::SetThreadDpiAwarenessContext([IntPtr](-4))
$form = New-Object Windows.Forms.Form
try {
    $area = [FollowActivation]::Bounds($hostWindow)
    $pet = [FollowActivation]::Bounds($portrait)
    $form.Text = 'DragonGirl - follow test'
    $form.StartPosition = 'Manual'
    $form.Width = 280
    $form.Height = 110
    $form.Left = $area[0] + 32
    $form.Top = if ($pet[1] -gt $area[1] + 160) { $area[1] + 32 } else { $area[3] - 142 }
    $form.MaximizeBox = $false
    $badge = New-Object Windows.Forms.Label
    $badge.Dock = 'Fill'
    $badge.TextAlign = 'MiddleCenter'
    $badge.Text = 'Testing minimize and restore...'
    $form.Controls.Add($badge)
    if ([FollowActivation]::GetForegroundWindow() -ne $hostWindow) { throw 'Foreground changed' }
    $form.Show()
    for ($n=1; $n -le $Cycles; $n++) {
        $form.WindowState = 'Normal'
        $form.Activate()
        Test-FollowSample "foreground-$n" $form.Handle 5
        $form.WindowState = 'Minimized'
        Test-FollowSample "minimized-$n" $hostWindow 34
    }
} finally {
    $form.Dispose()
    [void][FollowActivation]::SetThreadDpiAwarenessContext($previousDpi)
}
if ($script:failed) { throw 'The pet was obscured or incorrectly pinned' }
"PASS: $($petProcess[0].ProductVersion) follow activation"
