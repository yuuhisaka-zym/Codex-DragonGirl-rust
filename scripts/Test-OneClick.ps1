# Exercise the installer handshake with a disposable process and test-only NSIS
# build. No real pet, installer, login entry or profile participates in this test.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Setup,
    [Parameter(Mandatory)][string]$Payload,
    [Parameter(Mandatory)][string]$TestRoot,
    [Parameter(Mandatory)][string]$TestId
)
$ErrorActionPreference = 'Stop'
if ($TestId -cnotmatch '\A[0-9a-f]{32}\z') { throw 'Invalid installer test ID' }
$target = Join-Path (Split-Path -Parent $PSScriptRoot) 'target'
$root = Join-Path $target "installer-test-$TestId"
$app = Join-Path $root 'app'
$marker = Join-Path $app "user-$TestId.txt"
$restart = Join-Path $root 'restarted.txt'
$lock = Join-Path $root 'update.lock'
$readme = Join-Path $app 'README.md'
$uninstaller = Join-Path $app 'Uninstall.exe'
$baseKey = 'HKCU:\Software\DragonGirlRustInstallerTests'
$hadBase = Test-Path -LiteralPath $baseKey
$testKey = "$baseKey\$TestId"
$entry = "$testKey\Uninstall"
$version = (Get-Item -LiteralPath "$Payload\DragonGirl-Rust.exe").VersionInfo.ProductVersion
if ($TestRoot -ne $root -or $Setup -ne (Join-Path $root 'TestSetup.exe') -or
    $version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a matching isolated setup and payload' }

function Assert-LocalItem([string]$Path, [bool]$Directory = $false) {
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected file type or link at $Path"
    }
}
function Assert-UserFile {
    Assert-LocalItem $marker
    if ([IO.File]::ReadAllText($marker) -cne $TestId) { throw 'User file changed' }
}
# Test-Installer.ps1 leaves exactly one unrelated file behind after uninstall.
Assert-LocalItem $target $true
Assert-LocalItem $root $true
Assert-LocalItem $app $true
Assert-UserFile
if (@(Get-ChildItem -LiteralPath $app -Force).Count -ne 1) { throw 'Expected an uninstalled fixture' }
foreach ($path in @($testKey, $restart, $lock, "$root\Desktop.lnk", "$root\StartMenu.lnk")) {
    if (Test-Path -LiteralPath $path) { throw "Test path already in use: $path" }
}

function Start-TestSetup([string[]]$Arguments) {
    Assert-LocalItem $Setup
    $info = (Get-Item -LiteralPath $Setup).VersionInfo
    if ($info.InternalName -cne "DragonGirlInstallerTest-$TestId" -or $info.ProductVersion -ne $version) {
        throw 'Not the isolated test installer for this version'
    }
    Start-Process -FilePath $Setup -ArgumentList $Arguments -WorkingDirectory $root -WindowStyle Hidden -PassThru
}
function Wait-TestSetup([Diagnostics.Process]$Process) {
    if (!$Process.WaitForExit(60000)) { throw "Setup timed out, PID $($Process.Id)" }
    if ($Process.ExitCode -ne 0) { throw "Setup failed with code $($Process.ExitCode)" }
}
function Assert-PreviousVersion {
    if ($pet.HasExited -or (Test-Path -LiteralPath $restart) -or
        (Get-ItemProperty -LiteralPath $entry).DisplayVersion -ne '0.0.0' -or
        [IO.File]::ReadAllText($readme) -cne 'Previous test version') {
        throw 'The installer changed the old version before the pet exited'
    }
    Assert-UserFile
}
function Assert-UpdateLock {
    try {
        $file = [IO.File]::Open($lock, 'Open', 'ReadWrite', 'None')
        $file.Dispose()
        throw 'Update lock was not held exclusively'
    } catch {
        # Only a sharing violation proves another process owns this path.
        $failure = $_.Exception.GetBaseException()
        if ($failure -isnot [IO.IOException] -or ($failure.HResult -band 65535) -ne 32) { throw }
    }
}

function Test-Handshake([string]$Case) {
    $token = [guid]::NewGuid().ToString('N')
    $sent = if ($Case -eq 'wrong-token') { [guid]::NewGuid().ToString('N') } else { $token }
    $expected = if ($Case -eq 'wrong-version') { '0.0.0' } else { $version }
    $prefix = "Local\DragonGirlRust.Update.$($pet.Id).$token.$expected"
    $ready = [Threading.EventWaitHandle]::new($false, 'ManualReset', "$prefix.ready")
    $go = [Threading.EventWaitHandle]::new($false, 'ManualReset', "$prefix.go")
    try {
        $installer = Start-TestSetup @('/S', "/DGUPDATE=$($pet.Id)", "/DGTOKEN=$sent")
        if ($Case -ne 'valid') {
            if (!$installer.WaitForExit(15000) -or $installer.ExitCode -eq 0 -or $ready.WaitOne(0)) {
                throw "Invalid handshake accepted or not rejected promptly ($Case)"
            }
            Assert-PreviousVersion
            return
        }
        if (!$ready.WaitOne(15000) -or $installer.HasExited) { throw 'Installer did not signal readiness' }
        Assert-PreviousVersion
        Assert-UpdateLock
        [void]$go.Set()
        if ($installer.WaitForExit(400)) { throw 'Installer did not wait for the old process' }
        Assert-PreviousVersion
        Assert-UpdateLock
        [void]$stop.Set()
        if (!$pet.WaitForExit(10000) -or $pet.ExitCode -ne 0) { throw 'Fixture pet did not exit cleanly' }
        Wait-TestSetup $installer
    } finally {
        $go.Dispose()
        $ready.Dispose()
    }
}

Wait-TestSetup (Start-TestSetup @('/S'))
Assert-LocalItem $readme
Set-ItemProperty -LiteralPath $entry -Name DisplayVersion -Value '0.0.0'
[IO.File]::WriteAllText($readme, 'Previous test version')
$stopName = "Local\DragonGirlRust.Test.Stop.$TestId"
$stop = [Threading.EventWaitHandle]::new($false, 'ManualReset', $stopName)
$pet = $null
$previousProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$previousFixture = $env:DRAGON_RUST_TEST_DIR
$fixture = Join-Path $root 'restart-test'
try {
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $fixture 'WebView2'
    $env:DRAGON_RUST_TEST_DIR = $fixture
    # This child waits only on our private event and has a finite lifetime if
    # the test harness crashes. Never signal a process looked up by name.
    $shell = if ($PSVersionTable.PSEdition -eq 'Core') { "$PSHOME\pwsh.exe" } else { "$PSHOME\powershell.exe" }
    $command = "if (![Threading.EventWaitHandle]::OpenExisting('$stopName').WaitOne(120000)) { exit 9 }"
    $pet = Start-Process -FilePath $shell -WindowStyle Hidden -WorkingDirectory $root -PassThru -ArgumentList @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-Command', $command
    )
    Test-Handshake 'wrong-token'
    Test-Handshake 'wrong-version'
    Test-Handshake 'valid'
} finally {
    $env:WEBVIEW2_USER_DATA_FOLDER = $previousProfile
    $env:DRAGON_RUST_TEST_DIR = $previousFixture
    [void]$stop.Set()
    if ($pet) { [void]$pet.WaitForExit(10000) }
    $stop.Dispose()
}

Assert-LocalItem $restart
$report = Get-Content -LiteralPath "$fixture\integration.json" -Raw -Encoding UTF8 | ConvertFrom-Json
if (!$report.ok -or !$report.views.main.ok -or !$report.views.dashboard.ok) {
    throw 'Updated pet and dashboard did not restart successfully'
}
Assert-UserFile
if ((Get-ItemProperty -LiteralPath $entry).DisplayVersion -ne $version) { throw 'Version did not advance' }
foreach ($file in @('DragonGirl-Rust.exe','import-legacy.exe','README.md','ASSETS.md','Offline-Demo.cmd')) {
    Assert-LocalItem "$app\$file"
    if ((Get-FileHash -LiteralPath "$app\$file").Hash -ne (Get-FileHash -LiteralPath "$Payload\$file").Hash) {
        throw "Updated file mismatch: $file"
    }
}
if (Test-Path -LiteralPath $lock) {
    [IO.File]::Open($lock, 'Open', 'ReadWrite', 'None').Dispose()
}
Assert-LocalItem $uninstaller
$cleanup = Start-Process -FilePath $uninstaller -ArgumentList '/S' -WorkingDirectory $root -WindowStyle Hidden -PassThru
Wait-TestSetup $cleanup
$timer = [Diagnostics.Stopwatch]::StartNew()
while ((Test-Path -LiteralPath $entry) -or (Test-Path -LiteralPath $uninstaller)) {
    if ($timer.ElapsedMilliseconds -gt 30000) { throw 'Test uninstall incomplete' }
    Start-Sleep -Milliseconds 200
}
Assert-UserFile
foreach ($path in @($testKey, $baseKey)) {
    if (($path -eq $baseKey -and $hadBase) -or !(Test-Path -LiteralPath $path)) { continue }
    $key = Get-Item -LiteralPath $path
    try { $empty = !$key.ValueCount -and !$key.SubKeyCount } finally { $key.Close() }
    if ($empty) { [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKey($path.Substring('HKCU:\'.Length), $false) }
}
"One-click update handshake, token and version rejection, exit, install and restart passed for v$version"
