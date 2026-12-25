# Run after cargo build --release. Uses the prototype's own window messages.
[CmdletBinding()]
param(
    [string]$Executable = (Join-Path $PSScriptRoot '..\target\release\dragon-girl-rust.exe'),
    [switch]$RequireHost
)
$ErrorActionPreference = 'Stop'
function Assert-PetWindow([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}

function Get-PetCorner($Row) {
    $work = $Row.workArea
    $frame = if ($Row.follow) { $Row.host[1] } else { $work }
    foreach ($axis in 0, 1) {
        $size = $Row.bounds[$axis + 2] - $Row.bounds[$axis]
        $start = [long]$work[$axis]
        $end = [Math]::Max($start, [long]$work[$axis + 2] - $size)
        $anchor = [Math]::Max([long]$frame[$axis], [long]$frame[$axis + 2] - $size)
        [Math]::Max($start, [Math]::Min($end, $anchor))
    }
}

$oldProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$oldDir = $env:DRAGON_RUST_TEST_DIR
try {
    if (!$oldDir) {
        $env:DRAGON_RUST_TEST_DIR = Join-Path (Split-Path -Parent $PSScriptRoot) ('target\window-'+[guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $env:DRAGON_RUST_TEST_DIR | Out-Null
    }
    if (!$oldProfile -or !$oldDir) {
        $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $env:DRAGON_RUST_TEST_DIR 'profile'
    }
    $log = Join-Path $env:DRAGON_RUST_TEST_DIR 'probe.jsonl'
    $process = Start-Process -FilePath (Resolve-Path $Executable).Path -ArgumentList '--self-test' -PassThru -WindowStyle Hidden
} finally {
    $env:WEBVIEW2_USER_DATA_FOLDER = $oldProfile
    $env:DRAGON_RUST_TEST_DIR = $oldDir
}
if (!$process.WaitForExit(25000)) { throw "Self-test timeout, PID $($process.Id)" }
Assert-PetWindow ($process.ExitCode -eq 0) "Exit $($process.ExitCode), see $log"
$rows = @(Get-Content -LiteralPath $log -Encoding UTF8 | ForEach-Object { $_ | ConvertFrom-Json })
Assert-PetWindow ($rows.Count -eq 14) "Incomplete report: $log"
$rows | Format-Table stage, ms, dpi, visible, interactive, follow, guard, edgeInRegion, edgeWindow, feedbackCount, centerWindow, input, cover, foreground
for ($i = 0; $i -lt $rows.Count; $i++) {
    $row = $rows[$i]
    Assert-PetWindow ($row.stage -eq $i) "Unexpected stage $i"
    Assert-PetWindow ($row.foreground -notin @($row.input, $row.pet)) "Focus stolen at $i"
    Assert-PetWindow ($row.follow -eq ($i -in 0,6,7,8,12,13)) "Wrong mode at $i"
    if ($row.follow -and !$row.host) {
        Assert-PetWindow (!$RequireHost -and !$row.visible -and !$row.interactive) "No host or suppression failed at $i"
        Write-Warning "No Codex host at $i. Follow placement and occlusion not tested."
        continue
    }
    if ($i -eq 2) {
        Assert-PetWindow (!$row.visible -and !$row.interactive) 'Hide failed'
        continue
    }
    Assert-PetWindow ($row.visible -and $row.interactive) "Pet unavailable at $i"
    Assert-PetWindow ($row.centerInRegion -and !$row.cornerInRegion) "Bad mask at $i"
    Assert-PetWindow ($row.cornerWindow -notin @($row.input, $row.pet)) "Opaque corner at $i"
    Assert-PetWindow ((8 -band $row.styles[0]) -eq (8 -band $row.styles[1])) "Z-order mismatch at $i"
    Assert-PetWindow (($row.bounds -join ',') -eq ($row.inputBounds -join ',')) "Geometry mismatch at $i"
    if ($i -eq 7) {
        Assert-PetWindow ($row.cover -and $row.centerWindow -eq $row.cover) "Occlusion failed at $i"
    } elseif (!$row.follow -and !(8 -band $row.styles[0]) -and $row.centerWindow -ne $row.input) {
        Assert-PetWindow ($row.centerWindow -and $row.centerWindow -ne $row.pet) "Unexpected desktop hit at $i"
        Write-Warning "The non-topmost pet is behind another window at $i."
    } elseif ($row.follow -and $row.host[0] -ne $row.foreground -and $row.centerWindow -ne $row.input) {
        Write-Warning "Host is in the background at $i. Another app may cover the pet."
    } else {
        Assert-PetWindow ($row.centerWindow -eq $row.input) "Center miss at $i"
    }

    Assert-PetWindow ($row.workArea.Count -eq 4) "Missing work area at $i"
    $x, $y = Get-PetCorner $row
    if ($i -in 5,9,10,11,12) {
        $dx = [Math]::Floor((-60 * $row.dpi + 48) / 96)
        $dy = [Math]::Floor((-50 * $row.dpi + 48) / 96)
        Assert-PetWindow ($row.bounds[0] -eq ($x + $dx) -and $row.bounds[1] -eq ($y + $dy)) "Drag or position restore failed at $i"
        Assert-PetWindow ($row.guard -eq 0) "Unexpected scrollbar guard after drag at $i"
        Assert-PetWindow ($row.edgeInRegion -and ($row.centerWindow -ne $row.input -or $row.edgeWindow -eq $row.input)) "Hair did not regain interaction after drag at $i"
    } else {
        Assert-PetWindow ($row.bounds[0] -eq $x -and $row.bounds[1] -eq $y) "Not flush with lower right corner at $i"
        Assert-PetWindow ($row.guard -gt 0 -and $row.edgeInRegion -eq $false) "Scrollbar guard missing at $i"
        Assert-PetWindow ($null -ne $row.edgeWindow -and $row.edgeWindow -notin @($row.input, $row.pet)) "Scrollbar blocked at $i"
    }
    Assert-PetWindow ($row.feedbackCount -eq [int]($i -ge 4)) "Click feedback missing or drag generated a click at $i"
}
Assert-PetWindow (!(8 -band $rows[9].styles[0]) -and (8 -band $rows[10].styles[0]) -and !(8 -band $rows[11].styles[0])) 'Topmost toggle failed'
"PASS: $log"
