[CmdletBinding()]
param(
    [switch]$SkipTests,
    [ValidatePattern('^[0-9]{2}(\.[0-9]+)?$')][string]$Stage = '04',
    [ValidatePattern('^[A-Za-z0-9._-]+\.zip$')][string]$ArchiveName = 'VOKS-Desktop-Stage04-win-x64.zip',
    [ValidatePattern('^[A-Za-z0-9._-]+\.exe$')][string]$InstallerName
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$desktop = Join-Path $root 'desktop'
$target = 'x86_64-pc-windows-msvc'
$targetPath = Join-Path $desktop 'src-tauri/target'
$oldTargetPath = $env:CARGO_TARGET_DIR
$oldRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_TARGET_DIR = $targetPath
if ($InstallerName) {
    $paths = @{ $root = '/_/voks'; $env:USERPROFILE = '/_/user' }
    $flags = @(if ($oldRustFlags) { $oldRustFlags -split [char]31 })
    foreach ($path in $paths.Keys) {
        $prefix = $paths[$path]
        $slash = $path.Replace('\', '/')
        $flags += "--remap-path-prefix=$path=$prefix"
        if ($slash -ne $path) { $flags += "--remap-path-prefix=$slash=$prefix" }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
}

Push-Location $desktop
try {
    npm.cmd ci --no-audit --fund=false
    if ($LASTEXITCODE -ne 0) { throw 'npm ci failed.' }
    $mode = if ($InstallerName) { @('--bundles', 'nsis') } else { @('--no-bundle') }
    npm.cmd run tauri build -- @mode --target $target --ci -- --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tauri build failed.' }
    if (!$SkipTests) {
        cargo test --locked --manifest-path 'src-tauri/Cargo.toml' --target $target --release
        if ($LASTEXITCODE -ne 0) { throw 'Rust tests failed.' }
    }

    $artifacts = Join-Path $root 'artifacts'
    $version = (Get-Content -Raw -LiteralPath 'package.json' | ConvertFrom-Json).version
    if ($InstallerName) {
        $installer = Get-ChildItem -LiteralPath (Join-Path $targetPath "$target/release/bundle/nsis") -File |
            Where-Object Name -like "*_${version}_x64-setup.exe" | Select-Object -First 1
        if (!$installer) { throw 'Tauri NSIS installer was not generated.' }
        Copy-Item -LiteralPath $installer.FullName -Destination (Join-Path $artifacts $InstallerName) -Force
    }
    $exe = Join-Path $targetPath "$target/release/voks-desktop.exe"
    $hash = (Get-FileHash -LiteralPath $exe).Hash
    $portable = Join-Path $artifacts "VOKS-Desktop-Stage$Stage-$version"
    $destination = Join-Path $portable 'VOKS.exe'
    if ((Test-Path -LiteralPath $destination) -and (Get-FileHash -LiteralPath $destination).Hash -ne $hash) {
        $portable += '-' + $hash.Substring(0, 12).ToLowerInvariant()
        $destination = Join-Path $portable 'VOKS.exe'
    }
    $resources = Join-Path $portable 'scripts'
    [void][IO.Directory]::CreateDirectory($resources)
    if (!(Test-Path -LiteralPath $destination) -or (Get-FileHash -LiteralPath $destination).Hash -ne $hash) {
        Copy-Item -LiteralPath $exe -Destination $destination -Force
    }
    foreach ($script in @('probe-device.ps1', 'adb-common.ps1')) {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $script) -Destination (Join-Path $resources $script) -Force
    }
    $componentLicenses = Join-Path $portable 'third_party/licenses'
    [void][IO.Directory]::CreateDirectory($componentLicenses)
    Get-ChildItem -LiteralPath (Join-Path $root 'third_party/licenses') -File |
        Copy-Item -Destination $componentLicenses -Force
    $runtimeNotices = Join-Path $root 'third_party/WINDOWS_RUNTIME_NOTICES.txt'
    if (Test-Path -LiteralPath $runtimeNotices) {
        Copy-Item -LiteralPath $runtimeNotices -Destination (Join-Path $portable 'third_party') -Force
    }
    foreach ($notice in @('LICENSE', 'THIRD_PARTY_NOTICES.md')) {
        if (Test-Path -LiteralPath (Join-Path $root $notice)) {
            Copy-Item -LiteralPath (Join-Path $root $notice) -Destination $portable -Force
        }
    }
    $soundSource = Join-Path $desktop 'sounds'
    if (Test-Path -LiteralPath (Join-Path $soundSource 'README.md')) {
        $sounds = Join-Path $portable 'sounds'
        [void][IO.Directory]::CreateDirectory($sounds)
        foreach ($file in @('README.md', 'catalog.rs', 'SHA256SUMS')) {
            Copy-Item -LiteralPath (Join-Path $soundSource $file) -Destination $sounds -Force
        }
        foreach ($pack in @('kenney-interface', 'kenney-ui', 'kde-ocean')) {
            $licenses = Join-Path $sounds $pack
            [void][IO.Directory]::CreateDirectory($licenses)
            Get-ChildItem -LiteralPath (Join-Path $soundSource $pack) -File | Where-Object Extension -in @('.txt', '.license') |
                Copy-Item -Destination $licenses -Force
        }
    }
    $zip = Join-Path $artifacts $ArchiveName
    Compress-Archive -LiteralPath $portable -DestinationPath $zip -Force
    "Desktop executable $destination"
    "Desktop artifact $zip"
} finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $oldTargetPath
    $env:CARGO_ENCODED_RUSTFLAGS = $oldRustFlags
}
