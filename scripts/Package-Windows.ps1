# Build a standalone x64 folder. Tauri embeds the UI and the audio in the EXE.
[CmdletBinding()]
param([switch]$SkipBuild,
      [switch]$NoZip)
$ErrorActionPreference='Stop'
$root = Split-Path $PSScriptRoot -Parent

function Assert-X64Executable([string]$Path) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        $reader.BaseStream.Position = 60
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw "Expected a Windows x64 executable: $Path"
        }
    } finally { $reader.Dispose() }
}

function Get-AssetNotices {
    # Validate the manifest embedded in the pet UI without executing JavaScript.
    $manifest = Get-Content -Raw -Encoding UTF8 -LiteralPath 'web/src/shared/audio-library.js'
    $origin = [regex]::Match($manifest, "provenanceUrl:\s*'(https://github.com/[^']+/PROVENANCE.md)'")
    $pattern = "(?s)sourceFile:\s*'([A-Za-z0-9_.-]+)'.*?sourceUrl:\s*'(https://raw.githubusercontent.com/[^']+)'.*?sha256:\s*'([a-f0-9]{64})'.*?localFile:\s*'([a-f0-9]{32}\.(?:wav|mp3))'"
    $records = [regex]::Matches($manifest, $pattern)
    $audio = Get-ChildItem -LiteralPath 'web/assets/audio' -File
    $clips = @(Get-ChildItem -LiteralPath 'web' -Recurse -File | Where-Object { $_.Extension -in '.mp3','.wav','.ogg','.flac','.aac','.m4a' })
    if (!$origin.Success -or $records.Count -ne 9 -or $audio.Count -ne $records.Count -or $clips.Count -ne 10) {
        throw 'Unexpected built-in audio manifest'
    }
    '# Asset credits'
    ''
    'The pet assets and interface are adapted from https://github.com/InhamiRei/Codex-DragonGirl.'
    ''
    '## Original sound effects'
    ''
    'Source: DeepSeek Balance Whale Widget by MeteorNOX. See the original [provenance notice](' + $origin.Groups[1].Value + ').'
    'The audio is outside the source project''s MIT code license. No sublicense is granted. Rights remain with the original rights holders.'
    ''
    '| Source file | SHA-256 |'
    '| --- | --- |'
    $seen = @{}
    foreach ($record in $records) {
        $file = $record.Groups[4].Value
        $hash = $record.Groups[3].Value
        if ($seen[$file] -or (Get-FileHash -Algorithm SHA256 -LiteralPath "web/assets/audio/$file").Hash -ne $hash) {
            throw "Duplicate or damaged audio file: $file"
        }
        $seen[$file] = $true
        '| [' + $record.Groups[1].Value + '](' + $record.Groups[2].Value + ') | ' + $hash + ' |'
    }

    # The tenth selectable clip has separate provenance and checksum.
    $chime = 'web/assets/chimes/update.wav'
    $chimeHash = 'ccdd117507dde03053e84d0544afa35149d73b1e332491e7396ac9fa6ad050fa'
    if (!(Test-Path -LiteralPath $chime -PathType Leaf) -or
        (Get-FileHash -Algorithm SHA256 -LiteralPath $chime).Hash -ne $chimeHash) {
        throw "Missing or damaged update chime: $chime"
    }
    ''
    '## Update notification (tenth selectable clip)'
    ''
    '[Wind Chime Gentle.mp3](https://freesound.org/people/_natiKatz/sounds/530603/) by _natiKatz on Freesound, released under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/).'
    'Two short excerpts were slowed, filtered and mixed with soft reflections and a gentle fade.'
    ''
    '- `' + $chime + '` SHA-256: `' + $chimeHash + '`'
}

function Build-DistributionBinaries {
    # Keep user paths out of Rust panic locations, including Cargo registry sources.
    $previous = $env:CARGO_ENCODED_RUSTFLAGS
    $flags = @()
    if ($previous) { $flags += $previous -split [char]31 }
    elseif ($env:RUSTFLAGS) { $flags += $env:RUSTFLAGS.Trim() -split '\s+' }
    if ($env:USERPROFILE) { $flags += "--remap-path-prefix=$env:USERPROFILE=build" }
    if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=cargo" }
    if ($env:RUSTUP_HOME) { $flags += "--remap-path-prefix=$env:RUSTUP_HOME=rustup" }
    $flags += "--remap-path-prefix=$root=project"
    try {
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        cargo build --locked --release --bin dragon-girl-rust --bin import-legacy
        if ($LASTEXITCODE) { throw 'Release build failed' }
    } finally {
        $env:CARGO_ENCODED_RUSTFLAGS = $previous
    }
}

function Assert-NoLocalProfile([string]$File) {
    if (!$env:USERPROFILE) { return }
    # Latin-1 preserves each byte, even for unaligned UTF-16 strings in a PE file.
    $raw = [Text.Encoding]::GetEncoding(28591)
    $data = $raw.GetString([IO.File]::ReadAllBytes($File))
    foreach ($path in @($env:USERPROFILE, $env:USERPROFILE.Replace('\', '/'))) {
        foreach ($encoding in @([Text.Encoding]::UTF8, [Text.Encoding]::Unicode)) {
            $needle = $raw.GetString($encoding.GetBytes($path))
            if ($data.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw 'An executable contains the local profile path. Rebuild before packaging.'
            }
        }
    }
}

Push-Location -LiteralPath $root
try {
    $assets = Get-AssetNotices
    if (!$SkipBuild) { Build-DistributionBinaries }
    Assert-X64Executable (Join-Path $root 'target/release/dragon-girl-rust.exe')
    Assert-X64Executable (Join-Path $root 'target/release/import-legacy.exe')
    Assert-NoLocalProfile (Join-Path $root 'target/release/dragon-girl-rust.exe')
    Assert-NoLocalProfile (Join-Path $root 'target/release/import-legacy.exe')
    $version = (Get-Content -LiteralPath 'tauri.conf.json' -Raw -Encoding UTF8 | ConvertFrom-Json).version
    $cargo = Get-Content -LiteralPath 'Cargo.toml' -Raw -Encoding UTF8
    $manifestVersion = [regex]::Match($cargo, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    $binaryVersion = (Get-Item -LiteralPath 'target/release/dragon-girl-rust.exe').VersionInfo.ProductVersion
    if ($version -notmatch '^\d+\.\d+\.\d+$' -or $version -ne $manifestVersion -or $version -ne $binaryVersion) {
        throw "Version mismatch. Cargo=$manifestVersion Tauri=$version executable=$binaryVersion"
    }
    $build = "DragonGirl-Rust-win-x64-v$version-" + (Get-Date -Format 'yyyyMMdd-HHmmss')
    $dest = Join-Path $root "dist/$build"
    if(Test-Path -LiteralPath $dest){throw 'Build output already exists'}
    New-Item -ItemType Directory -Path $dest | Out-Null
    Copy-Item -LiteralPath 'target/release/dragon-girl-rust.exe' -Destination "$dest/DragonGirl-Rust.exe"
    Copy-Item -LiteralPath 'target/release/import-legacy.exe' -Destination "$dest/import-legacy.exe"
    $assets | Set-Content -LiteralPath "$dest/ASSETS.md" -Encoding UTF8
    Copy-Item -LiteralPath 'docs/Windows.md' -Destination "$dest/README.md"
    # Both rendering modes use the main executable. The demo stays isolated.
    @('@echo off','setlocal','start "" "%~dp0DragonGirl-Rust.exe" --demo') |
        Set-Content -LiteralPath "$dest/Offline-Demo.cmd" -Encoding ASCII
    $files = Get-ChildItem -File -Recurse -LiteralPath $dest
    $bytes=($files | Measure-Object -Property Length -Sum).Sum
    [pscustomobject]@{Directory=$dest;Version=$version;NativeBackend=$true;Files=$files.Count;MiB=[Math]::Round($bytes/1MB,2)}
    if (!$NoZip) {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::CreateFromDirectory($dest,"$dest.zip",[IO.Compression.CompressionLevel]::Optimal,$true)
        Get-FileHash -LiteralPath "$dest.zip" -Algorithm SHA256 | Format-List
    }
} finally {
    Pop-Location
}
