[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$Release,
    [ValidatePattern('^[A-Za-z0-9._-]+\.apk$')][string]$ArtifactName = 'VOKS-Agent-LAN-debug.apk'
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'adb-common.ps1')
$tools = Read-VoksTools
$jdk = if ($env:JAVA_HOME) { $env:JAVA_HOME } else { $tools.javaHome }
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { $tools.androidSdk }
if (!$jdk -or !$sdk) { throw 'Run scripts/setup.ps1 to find JDK 17 and Android SDK.' }

$oldJdk = $env:JAVA_HOME
$oldSdk = $env:ANDROID_HOME
$env:JAVA_HOME = $jdk
$env:ANDROID_HOME = $sdk
$root = Split-Path -Parent $PSScriptRoot
$tasks = @(if ($Release) { ':app:assembleRelease' } else { ':app:assembleDebug' })
if (!$SkipTests) { $tasks += ':app:testDebugUnitTest' }
Push-Location (Join-Path $root 'android')
try {
    & '.\gradlew.bat' '--no-daemon' '--max-workers=3' @tasks
    if ($LASTEXITCODE -ne 0) { throw "Android build failed with exit code $LASTEXITCODE." }
    $artifacts = Join-Path $root 'artifacts'
    [void][IO.Directory]::CreateDirectory($artifacts)
    $destination = Join-Path $artifacts $ArtifactName
    $built = if ($Release) { 'app/build/outputs/apk/release/app-release-unsigned.apk' } else { 'app/build/outputs/apk/debug/app-debug.apk' }
    Copy-Item -LiteralPath $built -Destination $destination -Force
    "Android artifact $destination"
} finally {
    Pop-Location
    $env:JAVA_HOME = $oldJdk
    $env:ANDROID_HOME = $oldSdk
}
