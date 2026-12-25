# Replay the same motions in an isolated --sample process. Do not change the
# user's system pointer, foreground window, real WebView2 profile or settings.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable, [switch]$Idle)
$ErrorActionPreference='Stop'
$exe = (Resolve-Path -LiteralPath $Executable).Path
$dir = Join-Path (Split-Path -Parent $PSScriptRoot) ('target\animation-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
$priorDir = $env:DRAGON_RUST_TEST_DIR
$priorProfile = $env:WEBVIEW2_USER_DATA_FOLDER
try {
    $env:DRAGON_RUST_TEST_DIR = $dir
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $dir 'profile'
    $options = if ($Idle) { '--sample' } else { '--sample --animate' }
    $p = Start-Process -FilePath $exe -WindowStyle Hidden -WorkingDirectory $dir -ArgumentList $options -PassThru
} finally {
    $env:WEBVIEW2_USER_DATA_FOLDER = $priorProfile
    $env:DRAGON_RUST_TEST_DIR = $priorDir
}
Write-Host "PID $($p.Id) $dir"
Start-Sleep -Seconds 7
$perf = & (Join-Path $PSScriptRoot 'Measure-Pet.ps1') -RootPid $p.Id -Samples 36 -IntervalSeconds 1 -Summary -Breakdown
$perf | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $dir 'perf.json') -Encoding UTF8
if (!$p.WaitForExit(25000) -or $p.ExitCode -ne 0) { throw "Sample did not exit normally. See $dir" }
if (!$Idle) {
    $record = Get-Content -Raw -LiteralPath (Join-Path $dir 'animation.json') | ConvertFrom-Json
    if (!$record.ok) { throw "Invalid animation sample. See $dir" }
    Write-Host ($record | ConvertTo-Json -Depth 4 -Compress)
}
$perf
