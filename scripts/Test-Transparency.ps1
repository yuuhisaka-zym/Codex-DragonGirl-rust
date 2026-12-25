# Verify desktop composition separately from hit testing. The only screen
# samples are four pixels on our own black/white reference tiles. No screenshots.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable, [switch]$Software)
$ErrorActionPreference = 'Stop'
if (!('DragonTileCheck' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Threading;
using System.Runtime.InteropServices;

public static class DragonTileCheck {
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowEx(uint ex,string cls,string name,uint style,int l,int t,int w,int h,IntPtr parent,IntPtr menu,IntPtr instance,IntPtr data);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr hwnd);
    [DllImport("user32.dll",EntryPoint="GetWindowLongPtrW")] static extern IntPtr GetWindowLongPtr(IntPtr window, int index);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr prev, int x,int y,int w,int h,uint flags);
    [DllImport("user32.dll")] static extern bool UpdateWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc,int x,int y);
    [DllImport("gdi32.dll")] static extern bool PatBlt(IntPtr dc,int x,int y,int w,int h,uint op);
    [DllImport("gdi32.dll")] static extern bool GdiFlush();
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hwnd,uint cmd);
    [DllImport("dwmapi.dll")] static extern int DwmFlush();

    public static bool Check(long window, uint process, int x, int y) {
        var pet = new IntPtr(window);
        uint owner;
        GetWindowThreadProcessId(pet,out owner);
        if (process != owner) throw new Exception("Wrong test window");
        if ((GetWindowLongPtr(pet,-20).ToInt64() & 8) == 0)
            throw new Exception("The test pet did not enter its topmost interval");
        var dpi = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            foreach(uint style in new uint[]{6,4}) {
                var tile = CreateWindowEx(0x08000088,"Static","",0x80000000|style,x-8,y-8,24,24,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
                if (tile == IntPtr.Zero) throw new Exception("Tile creation failed");
                try {
                    if (!SetWindowPos(tile,pet,x-8,y-8,24,24,0x0050)) throw new Exception("Cannot place tile");
                    UpdateWindow(tile);
                    IntPtr drawing = GetDC(tile);
                    try {
                        if (!PatBlt(drawing,0,0,24,24,style == 6 ? 0x00ff0062u : 0x00000042u)) throw new Exception("Tile draw failed");
                        GdiFlush();
                    } finally { ReleaseDC(tile,drawing); }
                    DwmFlush();
                    Thread.Sleep(85);
                    var dc = GetDC(IntPtr.Zero);
                    try {
                        uint expected = style == 6 ? 0xffffffu : 0u;
                        uint reference = GetPixel(dc,x-3,y-3);
                        uint inside = GetPixel(dc,x+2,y+2);
                        if (reference != expected) throw new Exception("Reference tile unavailable or covered. style="+style+" visible="+(reference!=uint.MaxValue)+" z="+(GetWindow(tile,3)==pet)+" insideMatch="+(inside==reference));
                        if (inside != reference) return false;
                    } finally { ReleaseDC(IntPtr.Zero,dc); }
                } finally { DestroyWindow(tile); }
            }
            return true;
        } finally { SetThreadDpiAwarenessContext(dpi); }
    }
}
'@
}
$prior = $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
$priorProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$priorDir = $env:DRAGON_RUST_TEST_DIR
# WebViews with different browser arguments cannot reliably share an
# environment. Never reuse a live pet's profile or read a stale probe log.
$testDir = Join-Path (Split-Path -Parent $PSScriptRoot) ('target\tile-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $testDir | Out-Null
try {
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $testDir 'profile'
    $env:DRAGON_RUST_TEST_DIR = $testDir
    if ($Software) { $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--disable-gpu' }
    $log = Join-Path $testDir 'probe.jsonl'
    $start = Get-Date
    $p = Start-Process -FilePath (Resolve-Path $Executable).Path -ArgumentList '--self-test' -PassThru -WindowStyle Hidden
    $pass = $false
    try {
        while (!$p.HasExited -and ((Get-Date) - $start).TotalSeconds -lt 12) {
            Start-Sleep -Milliseconds 40
            if (!(Test-Path -LiteralPath $log) -or (Get-Item -LiteralPath $log).LastWriteTime -lt $start) {continue}
            $row = Get-Content -LiteralPath $log -Tail 1 -Encoding UTF8 | ConvertFrom-Json
            # The probe logs stage 9 immediately before it turns topmost on.
            # Measure during that interval, before stage 10 turns it off.
            if ($row.stage -eq 9) {
                Start-Sleep -Milliseconds 45
                $pass = [DragonTileCheck]::Check($row.pet,$p.Id,$row.bounds[0],$row.bounds[1])
                break
            }
        }
    } finally {
        if (!$p.WaitForExit(15000)) {throw 'Window test timed out'}
    }
    if (!$pass -or $p.ExitCode) { throw "Desktop transparency test failed. Software=$Software" }
    "PASS: transparent over white and black tiles. Software=$Software"
} finally {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $prior
    $env:WEBVIEW2_USER_DATA_FOLDER = $priorProfile
    $env:DRAGON_RUST_TEST_DIR = $priorDir
}
