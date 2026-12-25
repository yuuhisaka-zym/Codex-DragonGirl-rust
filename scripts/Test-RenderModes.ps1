# Verify the installed-style executable with test profiles only. No real
# account, settings, task logs or browser data are opened by these probes.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $Executable).Path
$root = Join-Path (Split-Path $PSScriptRoot -Parent) ('target\render modes ' + [guid]::NewGuid().ToString('N'))
$previousDir = $env:DRAGON_RUST_TEST_DIR
$previousWeb = $env:WEBVIEW2_USER_DATA_FOLDER
$previousArgs = $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
$previous = $null
$index = 0
try {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $null
    foreach ($expected in 'default','low-memory','normal') {
        $index++
        $dir = Join-Path $root "$index"
        $backend = New-Item -ItemType Directory -Path "$dir\backend" -Force
        if ($expected -ne 'default') {
            @{renderMode=$expected} | ConvertTo-Json | Set-Content -LiteralPath "$backend\settings.json" -Encoding ASCII
        }
        $env:DRAGON_RUST_TEST_DIR = $dir
        $env:WEBVIEW2_USER_DATA_FOLDER = "$dir\profile"
        $arguments = @('--self-test')
        if ($previous) {
            $arguments = @('--restart-after', $previous.Id, '--self-test')
        }
        $pet = Start-Process -FilePath $exe -WorkingDirectory $dir -ArgumentList $arguments -WindowStyle Hidden -PassThru
        if ($previous) {
            if (!$previous.WaitForExit(14000) -or $previous.ExitCode -ne 0) { throw "Previous probe failed" }
        }
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 160
            $browser = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($pet.Id) AND Name='msedgewebview2.exe'" -Property CommandLine,CreationDate | Select-Object -First 1
        } while (!$browser -and !$pet.HasExited -and $timer.ElapsedMilliseconds -lt 8000)
        if (!$browser) { throw "WebView2 missing in $expected mode" }
        $software = $browser.CommandLine -match '--disable-gpu(?:\s|$)'
        if ($software -ne ($expected -eq 'low-memory')) { throw "Incorrect GPU flag for $expected" }
        if ($browser.CommandLine -notmatch '--disable-rgba-4444-textures' -or $browser.CommandLine -notmatch '--enable-low-end-device-mode') {
            throw "Lost baseline renderer options in $expected"
        }
        if ($previous -and $browser.CreationDate -lt $previous.ExitTime.AddMilliseconds(-100)) {
            throw 'Browser created before prior instance exited'
        }
        "PASS $expected (disable-gpu=$software)"
        $previous = $pet
    }
    if (!$previous.WaitForExit(14000) -or $previous.ExitCode -ne 0) { throw 'Final probe failed' }
} finally {
    $env:DRAGON_RUST_TEST_DIR = $previousDir
    $env:WEBVIEW2_USER_DATA_FOLDER = $previousWeb
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $previousArgs
}
