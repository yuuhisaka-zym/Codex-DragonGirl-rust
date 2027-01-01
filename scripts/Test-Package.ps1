# Run against a freshly extracted portable archive, from a separate working
# directory and with no system Node.js on the child process's PATH.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Archive,
    [switch]$RequireHost,
    [switch]$CheckIdle,
    [switch]$CheckWave,
    [switch]$CheckLocalChime,
    [ValidateRange(0,100)][int]$Cycles = 0,
    [switch]$Measure
)
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $Archive).Path
$root = Split-Path $PSScriptRoot -Parent
$test = Join-Path $root ('target\portable test ' + [guid]::NewGuid().ToString('N'))
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory($source, $test)
$bin = Join-Path $test ([IO.Path]::GetFileNameWithoutExtension($source))
$files = Get-ChildItem -LiteralPath $bin -Recurse -File
$exe = Join-Path $bin 'DragonGirl-Rust.exe'
if ((Split-Path -Leaf $bin) -match '-v(\d+\.\d+\.\d+)-' -and
    (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -ne $Matches[1]) {
    throw 'The package name and embedded Rust version differ.'
}
$expected = @('DragonGirl-Rust.exe','import-legacy.exe','README.md','ASSETS.md','Offline-Demo.cmd')
foreach ($name in $expected) {
    if (!(Test-Path -LiteralPath (Join-Path $bin $name) -PathType Leaf)) { throw "Missing $name" }
}
if ($files.Count -ne $expected.Count -or (Get-ChildItem -LiteralPath $bin -Directory -Force)) {
    throw 'Unexpected portable package contents, check for runtimes or user data'
}
$credits = Get-Content -Raw -Encoding UTF8 -LiteralPath "$bin\ASSETS.md"
if ([regex]::Matches($credits, '(?m)^\| \[.+\| [a-f0-9]{64} \|\r?$').Count -ne 9) {
    throw 'Missing selectable sound credits'
}
$chimeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath "$root\web\assets\chimes\update.wav").Hash.ToLowerInvariant()
if (!$credits.Contains('https://freesound.org/people/_natiKatz/sounds/530603/') -or
    !$credits.Contains('https://creativecommons.org/publicdomain/zero/1.0/') -or
    !$credits.Contains('`web/assets/chimes/update.wav` SHA-256: `' + $chimeHash + '`')) {
    throw 'Missing or incorrect update chime credits'
}
$bytes = ($files | Measure-Object -Property Length -Sum).Sum
"Extracted $($files.Count) files ($([Math]::Round($bytes/1MB,2)) MiB)"

# A quarter second of stereo PCM16 is distinct from the packaged mono chime.
# Write only inside this run's isolated profile, before either WebView starts.
function New-LocalChimeFixture {
    $folder = New-Item -ItemType Directory -Path (Join-Path $test 'sounds')
    $file = Join-Path $folder.FullName 'update.wav'
    $rate = 44100
    $frames = [int]($rate / 4)
    $payload = $frames * 4
    $writer = [IO.BinaryWriter]::new([IO.File]::Open($file, [IO.FileMode]::CreateNew))
    try {
        $writer.Write([Text.Encoding]::ASCII.GetBytes('RIFF'))
        $writer.Write([int](36 + $payload))
        $writer.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
        $writer.Write([int]16)
        $writer.Write([int16]1)
        $writer.Write([int16]2)
        $writer.Write([int]$rate)
        $writer.Write([int]($rate * 4))
        $writer.Write([int16]4)
        $writer.Write([int16]16)
        $writer.Write([Text.Encoding]::ASCII.GetBytes('data'))
        $writer.Write([int]$payload)
        for ($i = 0; $i -lt $frames; $i++) {
            $phase = 2 * [Math]::PI * $i / $rate
            $writer.Write([int16](8192 * [Math]::Sin(440 * $phase)))
            $writer.Write([int16](8192 * [Math]::Sin(660 * $phase)))
        }
    } finally { $writer.Dispose() }
}

# Track renderers belonging only to this fixture, including the browser process
# in between. Count processes, not just the HWND that hosts the bubble.
function Get-FixtureRenderers([int]$RootId) {
    $rows = @(Get-CimInstance -ClassName Win32_Process -Filter "Name='msedgewebview2.exe'" -Property ProcessId,ParentProcessId,CommandLine)
    $tree = [System.Collections.Generic.HashSet[int]]::new()
    [void]$tree.Add($RootId)
    do {
        $oldCount = $tree.Count
        foreach ($row in $rows) {
            if ($tree.Contains([int]$row.ParentProcessId)) { [void]$tree.Add([int]$row.ProcessId) }
        }
    } while ($oldCount -lt $tree.Count)
    foreach ($row in $rows) {
        if ($tree.Contains([int]$row.ProcessId) -and $row.CommandLine -match '--type=renderer\b') {
            [int]$row.ProcessId
        }
    }
}

function Watch-Fixture([Diagnostics.Process]$Process, [string]$ReportPath, [int]$TimeoutMs) {
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    $snapshots = [ordered]@{}
    $samples = [System.Collections.Generic.List[int]]::new()
    while (!$Process.WaitForExit(400)) {
        if ($elapsed.ElapsedMilliseconds -gt $TimeoutMs) { throw "Integration timeout PID $($Process.Id)" }
        $Process.Refresh()
        if (!$Process.HasExited) { $samples.Add($Process.HandleCount) }
        if (!$CheckIdle -or !(Test-Path -LiteralPath $ReportPath)) { continue }
        try { $stage = (Get-Content -LiteralPath $ReportPath -Raw -Encoding UTF8 | ConvertFrom-Json).stage }
        catch { continue }
        if ($stage -in 'bubble-hidden','bubble-released' -and !$snapshots.Contains($stage)) {
            Start-Sleep -Milliseconds 1250
            $snapshots[$stage] = @(Get-FixtureRenderers $Process.Id)
        }
    }
    $metrics = [ordered]@{ renderers=$snapshots; handles=@($samples); rootPid=$Process.Id }
    $metrics | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $test 'lifecycle.json') -Encoding UTF8
    if ($CheckIdle -and $snapshots.Count -eq 2) {
        $before = $snapshots['bubble-hidden']
        $after = $snapshots['bubble-released']
        $gone = @($before | Where-Object {$_ -notin $after})
        "Fixture renderer count $($before.Count) -> $($after.Count), exited PIDs $($gone -join ', ')"
        if (!$after.Count -or !$gone.Count) { Write-Warning 'No separate renderer exit confirmed. WebView2 can reuse processes.' }
    }
    if ($samples.Count) { "Fixture handle samples $($samples.Count), peak $(($samples | Measure-Object -Maximum).Maximum)" }
}

$prior = $env:Path
$oldProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$oldTestDir = $env:DRAGON_RUST_TEST_DIR
try {
    # Isolate the browser storage and BroadcastChannel from running pets.
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $test 'WebView2'
    $env:DRAGON_RUST_TEST_DIR = $test
    if ($CheckLocalChime) { New-LocalChimeFixture }
    $env:Path = "$env:SystemRoot\System32;$env:SystemRoot"
    & "$bin\import-legacy.exe" --help
    if ($LASTEXITCODE -ne 0) { throw 'Offline import tool failed to start' }
    $report = Join-Path $test 'integration.json'
    $start = Get-Date
    $arguments = @('--integration-test')
    $timeout = 35000
    if ($CheckIdle) {
        $arguments += '--idle-test'
        $timeout = 85000
    }
    if ($CheckWave) {
        $arguments += '--wave-test'
        $timeout += 25000
    }
    if ($Cycles) {
        $arguments += "--cycles=$Cycles"
        $timeout += 9000 * $Cycles
    }
    $p = Start-Process -FilePath $exe -WindowStyle Hidden -WorkingDirectory $test -ArgumentList $arguments -PassThru
    Watch-Fixture $p $report $timeout
    $result = Get-Content -LiteralPath $report -Encoding UTF8 -Raw
    $result
    $parsed = ConvertFrom-Json $result
    if ($Cycles -and (!$parsed.stress.ok -or $parsed.stress.cycles -ne $Cycles)) { throw 'Lifecycle stress failed' }
    if ($CheckIdle -and !$parsed.idle.ok) { throw 'Bubble idle recovery failed' }
    if ($CheckWave -and !$parsed.wave.ok) { throw "Prayer wave failed at $($parsed.wave.step)" }
    if ($p.ExitCode -ne 0 -or !$parsed.ok -or $parsed.nativeBackend -ne $true -or (Get-Item -LiteralPath $report).LastWriteTime -lt $start) {
        throw "Integration test failed, exit $($p.ExitCode)"
    }
    $expectedChime = if ($CheckLocalChime) {
        @{ source = 'local'; duration = 0.25; channels = 2 }
    } else {
        @{ source = 'bundled'; duration = 1.8; channels = 1 }
    }
    foreach ($view in 'main', 'dashboard') {
        $chime = $parsed.views.$view.chime
        if ($chime.source -cne $expectedChime.source -or $chime.channels -ne $expectedChime.channels -or
            [Math]::Abs([double]$chime.duration - $expectedChime.duration) -gt 0.01) {
            throw "Expected $($expectedChime.source) update chime in $view, got $($chime | ConvertTo-Json -Compress)"
        }
    }
    Start-Sleep -Seconds 2
    & "$PSScriptRoot\Test-Window.ps1" -Executable $exe -RequireHost:$RequireHost
    if ($Measure) {
        Start-Sleep -Seconds 2
        $p = Start-Process -FilePath $exe -WindowStyle Hidden -WorkingDirectory $test -ArgumentList '--sample' -PassThru
        Start-Sleep -Seconds 6
        $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($p.Id)"
        if ($children | Where-Object Name -Match '^(node|electron)\.exe$') { throw 'Unexpected external JS backend' }
        $children | Select-Object ProcessId, Name, ExecutablePath | Format-List
        & "$PSScriptRoot\Measure-Pet.ps1" -RootPid $p.Id -Summary | Format-List
        if (!$p.WaitForExit(30000) -or $p.ExitCode -ne 0) { throw 'Sample failed' }
        Start-Sleep -Seconds 4
        foreach ($child in $children) {
            $left = Get-Process -Id $child.ProcessId -ErrorAction SilentlyContinue
            if ($left -and $left.StartTime -le $p.ExitTime) { throw "Child PID $($child.ProcessId) did not exit" }
        }
    }
    "Portable package OK. Test directory: $test"
} finally {
    $env:Path = $prior
    $env:WEBVIEW2_USER_DATA_FOLDER = $oldProfile
    $env:DRAGON_RUST_TEST_DIR = $oldTestDir
}
