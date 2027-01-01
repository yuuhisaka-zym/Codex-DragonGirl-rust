# Only run the dedicated NSIS test build. Its shortcuts and registry entries
# must all be redirected at compile time, including those in the uninstaller.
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
if ($TestRoot -ne $root -or $Setup -ne (Join-Path $root 'TestSetup.exe')) {
    throw 'Only the matching isolated TestSetup.exe may be tested'
}

function Assert-LocalItem([string]$Path, [bool]$Directory = $false) {
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected file type or link at $Path"
    }
}
Assert-LocalItem $target $true
Assert-LocalItem $root $true
$app = Join-Path $root 'app'
$exe = Join-Path $app 'DragonGirl-Rust.exe'
$uninstaller = Join-Path $app 'Uninstall.exe'
$links = @("$root\Desktop.lnk", "$root\StartMenu.lnk")
$marker = Join-Path $app "user-$TestId.txt"
$baseKey = 'HKCU:\Software\DragonGirlRustInstallerTests'
$testKey = "$baseKey\$TestId"
$entry = "$testKey\Uninstall"
$run = "$testKey\Run"
$name = 'Codex DragonGirl Rust Startup'
$login = '"' + $exe + '" --dg-startup=login'
$watch = '"' + $exe + '" --watch-codex'
$other = '"' + $root + '\other\DragonGirl-Rust.exe" --dg-startup=login'
$hadBase = Test-Path -LiteralPath $baseKey
foreach ($path in ($links + $testKey)) {
    if (Test-Path -LiteralPath $path) { throw "Test path already in use: $path" }
}
if (Test-Path -LiteralPath $app) {
    Assert-LocalItem $app $true
    foreach ($item in Get-ChildItem -LiteralPath $app -Force) {
        if ($item.FullName -ne $marker) { throw 'Use a fresh installer test directory' }
        Assert-LocalItem $marker
        if ([IO.File]::ReadAllText($marker) -cne $TestId) { throw 'Unexpected user file' }
    }
}
$files = @('DragonGirl-Rust.exe','import-legacy.exe','README.md','ASSETS.md','Offline-Demo.cmd')
$hashes = @{}
foreach ($file in $files) {
    $hashes[$file] = (Get-FileHash -LiteralPath (Join-Path $Payload $file) -Algorithm SHA256).Hash
}
$version = (Get-Item -LiteralPath (Join-Path $Payload 'DragonGirl-Rust.exe')).VersionInfo.ProductVersion
if (!$version) { throw 'Payload is missing ProductVersion' }
$shell = New-Object -ComObject WScript.Shell

function Invoke-TestSetup([string]$Path, [int]$ExpectedExit = 0) {
    Assert-LocalItem $Path
    if ($Path -eq $Setup -and (Get-Item -LiteralPath $Setup).VersionInfo.InternalName -cne "DragonGirlInstallerTest-$TestId") {
        throw 'Refusing to run an installer without the matching test build marker'
    }
    $proc = Start-Process -FilePath $Path -ArgumentList '/S' -WorkingDirectory $root -WindowStyle Hidden -PassThru
    if (!$proc.WaitForExit(60000)) { throw "Setup timed out, PID $($proc.Id)" }
    if ($proc.ExitCode -ne $ExpectedExit) { throw "Setup exit $($proc.ExitCode), expected $ExpectedExit" }
}
function Get-TestStartup {
    if (Test-Path -LiteralPath $run) {
        $key = Get-Item -LiteralPath $run
        try { $key.GetValue($name) } finally { $key.Close() }
    }
}
function Set-TestStartup([string]$Value) {
    if (!(Test-Path -LiteralPath $run)) { New-Item -Path $run | Out-Null }
    New-ItemProperty -LiteralPath $run -Name $name -Value $Value -PropertyType String -Force | Out-Null
}
function Assert-UserFile {
    Assert-LocalItem $marker
    if ([IO.File]::ReadAllText($marker) -cne $TestId) { throw 'User file changed' }
    if (Get-ChildItem -LiteralPath $app -Directory -Force) { throw 'Temporary install folder left behind' }
}
function Install-TestPackage {
    Invoke-TestSetup $Setup
    Assert-LocalItem $app $true
    Assert-LocalItem $uninstaller
    foreach ($file in $files) {
        $path = Join-Path $app $file
        Assert-LocalItem $path
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $hashes[$file]) {
            throw "Installed file mismatch: $file"
        }
    }
    foreach ($link in $links) {
        Assert-LocalItem $link
        $shortcut = $shell.CreateShortcut($link)
        $arguments = if ($link -eq $links[1]) { '--dashboard' } else { '' }
        if ($shortcut.TargetPath -ne $exe -or [string]$shortcut.Arguments -cne $arguments) {
            throw "Incorrect shortcut: $link"
        }
    }
    $registration = Get-ItemProperty -LiteralPath $entry
    if ($registration.DisplayVersion -ne $version -or $registration.InstallLocation -ne $app -or
        $registration.UninstallString -ne ('"' + $uninstaller + '"') -or
        $registration.QuietUninstallString -ne ('"' + $uninstaller + '" /S')) {
        throw 'Incorrect uninstall registration'
    }
}
function Uninstall-TestPackage {
    Invoke-TestSetup $uninstaller
    # The NSIS launcher exits before its temporary copy has finished.
    $removed = $links + $entry + $uninstaller + @($files | ForEach-Object { Join-Path $app $_ })
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 200
        $remaining = @($removed | Where-Object { Test-Path -LiteralPath $_ })
        if ($timer.ElapsedMilliseconds -gt 30000) { throw "Uninstall incomplete: $remaining" }
    } while ($remaining.Count)
    Assert-UserFile
}
function Remove-EmptyTestKey([string]$Path) {
    if (!(Test-Path -LiteralPath $Path)) { return }
    $key = Get-Item -LiteralPath $Path
    try { $empty = !$key.ValueCount -and !$key.SubKeyCount } finally { $key.Close() }
    if ($empty) { [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKey($Path.Substring('HKCU:\'.Length), $false) }
}

try {
    Install-TestPackage
    if ($null -ne (Get-TestStartup)) { throw 'Installer enabled startup without consent' }
    if (!(Test-Path -LiteralPath $marker)) { [IO.File]::WriteAllText($marker, $TestId) }
    Set-TestStartup $login
    Set-ItemProperty -LiteralPath $entry -Name DisplayVersion -Value '0.0.0'
    [IO.File]::WriteAllText("$app\README.md", 'Previous test version')
    Install-TestPackage
    Assert-UserFile
    if ((Get-TestStartup) -cne $login) { throw 'Upgrade changed the startup choice' }
    Uninstall-TestPackage
    if ($null -ne (Get-TestStartup)) { throw 'Uninstall left its own startup entry' }

    # A running pet holds the program open. A cancelled update must not
    # leave the user's watcher disabled or overwrite the in-use executable.
    Install-TestPackage
    Set-TestStartup $watch
    $inUse = [IO.File]::Open($exe, 'Open', 'Read', 'Read')
    try { Invoke-TestSetup $Setup 4 } finally { $inUse.Dispose() }
    if ((Get-TestStartup) -cne $watch) { throw 'Cancelled upgrade lost the watcher' }
    Assert-UserFile

    # Refuse simultaneous installers before changing any files or login keys.
    $mutex = [Threading.Mutex]::new($false, "Local\DragonGirlRustSetup-$TestId")
    try { Invoke-TestSetup $Setup 9 } finally { $mutex.Dispose() }
    if ((Get-TestStartup) -cne $watch) { throw 'Concurrent upgrade changed the watcher' }

    # Simulate a failure halfway through committing the payload. Give the
    # old files distinct bytes so a partial upgrade cannot pass unnoticed.
    Set-ItemProperty -LiteralPath $entry -Name DisplayVersion -Value '0.0.0'
    [IO.File]::WriteAllText($exe, 'Previous test executable')
    [IO.File]::WriteAllText("$app\README.md", 'Earlier release')
    [IO.File]::WriteAllText("$app\Offline-Demo.cmd", 'REM Earlier release')
    $before = @{}
    foreach ($file in ($files + 'Uninstall.exe')) {
        $before[$file] = (Get-FileHash -LiteralPath (Join-Path $app $file) -Algorithm SHA256).Hash
    }
    $locked = [IO.File]::Open("$app\ASSETS.md", 'Open', 'Read', 'Read')
    try { Invoke-TestSetup $Setup 7 } finally { $locked.Dispose() }
    foreach ($file in $before.Keys) {
        if ((Get-FileHash -LiteralPath (Join-Path $app $file) -Algorithm SHA256).Hash -ne $before[$file]) {
            throw "Partial update after file lock: $file"
        }
    }
    if ((Get-ItemProperty -LiteralPath $entry).DisplayVersion -ne '0.0.0' -or (Get-TestStartup) -cne $watch) {
        throw 'Failed update changed installed version or watcher'
    }
    Assert-UserFile
    Install-TestPackage
    if ((Get-TestStartup) -cne $watch) { throw 'Upgrade lost the watcher' }
    Uninstall-TestPackage
    if ($null -ne (Get-TestStartup)) { throw 'Uninstall left the watcher registered' }

    Install-TestPackage
    Assert-UserFile
    Set-TestStartup $other
    Uninstall-TestPackage
    if ((Get-TestStartup) -cne $other) { throw 'Uninstall changed another installation startup entry' }
    "Isolated install, upgrade and uninstall passed for v$version ($TestId)"
} finally {
    if ((Get-TestStartup) -cin @($login, $watch, $other)) {
        Remove-ItemProperty -LiteralPath $run -Name $name
    }
    foreach ($path in @($run, $entry, $testKey)) { Remove-EmptyTestKey $path }
    if (!$hadBase) { Remove-EmptyTestKey $baseKey }
}
