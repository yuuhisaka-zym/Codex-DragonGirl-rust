# Build the current-user x64 installer. Only the build machine needs NSIS.
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$TestInstall,
    [string]$ToolsDir,
    [uri]$Proxy
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (!$ToolsDir) { $ToolsDir = Join-Path $root 'target\installer-tools' }
$tools = (New-Item -ItemType Directory -Force -Path $ToolsDir).FullName
$archive = Join-Path $tools 'nsis-3.13.zip'
$bootstrap = Join-Path $tools 'MicrosoftEdgeWebview2Setup.exe'
$http = @{TimeoutSec=120; UseBasicParsing=$true}
if ($Proxy) { $http.Proxy = $Proxy }

# Verify the Tauri-distributed archive, including plugins and compiler stubs.
if (!(Test-Path -LiteralPath $archive)) {
    Invoke-WebRequest @http -Uri 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip' -OutFile $archive
}
if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8') {
    throw "Unexpected NSIS archive. Check $archive"
}
if (!(Test-Path -LiteralPath $bootstrap)) {
    Invoke-WebRequest @http -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $bootstrap
}
$signature = Get-AuthenticodeSignature -LiteralPath $bootstrap
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|, )CN=Microsoft Corporation(,|$)') {
    throw 'The WebView2 bootstrapper must be signed by Microsoft.'
}

$package = & "$PSScriptRoot\Package-Windows.ps1" -NoZip -SkipBuild:$SkipBuild
$payload = $package.Directory
$version = $package.Version
if (!$package.NativeBackend -or $package.Files -ne 5 -or !$payload) { throw 'Incomplete payload' }
$size = [int][Math]::Ceiling($package.MiB * 1024)
$buildDate = Get-Date -Format 'yyyyMMdd'
$output = Join-Path $root "dist\DragonGirl-Rust-Setup-V$version-x64-$buildDate.exe"
$compilerRoot = Join-Path $root ('target\nsis-' + [guid]::NewGuid().ToString('N'))
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory($archive, $compilerRoot)
$compiler = Join-Path $compilerRoot 'nsis-3.13\Bin\makensis.exe'

function New-DragonInstaller([string]$Destination, [string[]]$Defines) {
    & $compiler /V2 /WX /INPUTCHARSET UTF8 "/DVERSION=$version" "/DSIZE_KB=$size" "/DOUTPUT=$Destination" "/DPAYLOAD=$payload" "/DBOOTSTRAP=$bootstrap" @Defines "$PSScriptRoot\Installer.nsi"
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $Destination -PathType Leaf)) {
        throw "NSIS failed with code $LASTEXITCODE"
    }
    if ((Get-Item -LiteralPath $Destination).VersionInfo.ProductVersion -ne $version) {
        throw 'Installer version mismatch'
    }
}
try {
    if ($TestInstall) {
        $testId = [guid]::NewGuid().ToString('N')
        $testRoot = (New-Item -ItemType Directory -Path "$root\target\installer-test-$testId").FullName
        $testSetup = Join-Path $testRoot 'TestSetup.exe'
        New-DragonInstaller $testSetup @("/DTEST_ID=$testId", "/DTEST_ROOT=$testRoot")
        & "$PSScriptRoot\Test-Installer.ps1" -Setup $testSetup -Payload $payload -TestRoot $testRoot -TestId $testId
        & "$PSScriptRoot\Test-OneClick.ps1" -Setup $testSetup -Payload $payload -TestRoot $testRoot -TestId $testId
    }
    New-DragonInstaller $output @()
    Get-FileHash -LiteralPath $output -Algorithm SHA256
} finally {
    # Only remove our own freshly extracted tool directory, never the cache.
    $resolved = (Resolve-Path -LiteralPath $compilerRoot).Path
    if ((Split-Path -Parent $resolved) -eq (Join-Path $root 'target') -and
        (Split-Path -Leaf $resolved) -match '^nsis-[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
