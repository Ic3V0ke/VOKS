[CmdletBinding()]
param([string]$AndroidSdkPath, [string]$JavaHome, [string]$AdbPath)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'adb-common.ps1')
$existing = Read-VoksTools
if (!$AndroidSdkPath) {
    foreach ($sdk in @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT, $existing.androidSdk, "$env:LOCALAPPDATA/Android/Sdk")) {
        if ($sdk -and (Test-Path -LiteralPath (Join-Path $sdk 'platforms/android-35/android.jar'))) {
            $AndroidSdkPath = $sdk
            break
        }
    }
}
if (!$JavaHome) {
    $javac = Get-Command javac.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    foreach ($jdk in @($env:JAVA_HOME, $existing.javaHome, $(if ($javac) { Split-Path (Split-Path $javac.Source -Parent) -Parent }))) {
        if ($jdk -and (Test-Path -LiteralPath (Join-Path $jdk 'bin/javac.exe'))) {
            $JavaHome = $jdk
            break
        }
    }
}
if (!$AndroidSdkPath -or !(Test-Path -LiteralPath (Join-Path $AndroidSdkPath 'platforms/android-35/android.jar'))) {
    throw 'Set -AndroidSdkPath to a working SDK and install platforms;android-35 with SDK Manager.'
}
if (!(Test-Path -LiteralPath (Join-Path $AndroidSdkPath 'build-tools/35.0.0/aapt2.exe'))) {
    throw 'Install build-tools;35.0.0 with Android SDK Manager.'
}
if (!$JavaHome -or !(Test-Path -LiteralPath (Join-Path $JavaHome 'bin/javac.exe'))) {
    throw 'Set -JavaHome to a JDK 17 installation.'
}
$jdkVersion = & (Join-Path $JavaHome 'bin/javac.exe') -version
if ("$jdkVersion" -notmatch '^javac 17(?:\.|$)') { throw 'Use JDK 17 for the pinned Gradle toolchain.' }

$AndroidSdkPath = (Resolve-Path -LiteralPath $AndroidSdkPath).Path
$JavaHome = (Resolve-Path -LiteralPath $JavaHome).Path
if (!$AdbPath) {
    $candidate = Join-Path $AndroidSdkPath 'platform-tools/adb.exe'
    if (Test-Path -LiteralPath $candidate) { $AdbPath = $candidate }
}
$adb = Find-VoksAdb $AdbPath
if (!$adb) { throw 'Install Android Platform Tools or specify -AdbPath.' }
$adbVersion = Invoke-VoksAdb -Adb $adb -Arguments @('version')
if ($adbVersion.Code -ne 0) { throw 'The selected adb.exe could not start.' }

foreach ($key in @('node.exe', 'npm.cmd', 'rustc.exe', 'cargo.exe')) {
    if (!(Get-Command $key -ErrorAction SilentlyContinue)) { throw "Required desktop tool is missing: $key" }
}
$vswhere = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
$msvc = if (Test-Path -LiteralPath $vswhere) {
    & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
}
if (!$msvc -and !(Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    throw 'Install Visual Studio Build Tools with Desktop development with C++ and Windows SDK.'
}

$configPath = Get-VoksToolsPath
[void][IO.Directory]::CreateDirectory((Split-Path -Parent $configPath))
$json = [ordered]@{ androidSdk = $AndroidSdkPath; javaHome = $JavaHome; adbPath = $adb } | ConvertTo-Json
$encoding = New-Object Text.UTF8Encoding($false)
[IO.File]::WriteAllText($configPath, $json, $encoding)
$localProperties = Join-Path $PSScriptRoot '../android/local.properties'
$sdkProperty = 'sdk.dir=' + $AndroidSdkPath.Replace('\', '/')
$properties = if (Test-Path -LiteralPath $localProperties) { @(Get-Content -LiteralPath $localProperties) } else { @() }
$properties = @($properties | Where-Object { $_ -notmatch '^\s*sdk\.dir\s*=' }) + $sdkProperty
[IO.File]::WriteAllLines([IO.Path]::GetFullPath($localProperties), [string[]]$properties, $encoding)

$env:JAVA_HOME = $JavaHome
$env:ANDROID_HOME = $AndroidSdkPath
"VOKS configuration saved to $configPath"
$jdkVersion
node.exe --version
rustc.exe --version
$adbVersion.Out -split '\r?\n' | Where-Object { $_ -match '^Version ' }
