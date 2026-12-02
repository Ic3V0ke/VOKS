[CmdletBinding(DefaultParameterSetName='Default')]
param(
    [string]$AdbPath,
    [Parameter(ParameterSetName='Transport')][ValidateRange(1,2147483647)][int]$TransportId,
    [Parameter(ParameterSetName='Wireless')][switch]$Wireless,
    [string]$ExpectedModel,
    [string]$ApkPath = (Join-Path $PSScriptRoot '../artifacts/VOKS-Agent-LAN-debug.apk'),
    [switch]$Launch
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'adb-common.ps1')
$adb = Find-VoksAdb $AdbPath
if (!$adb) { throw 'ADB was not found. Run setup.ps1 or specify -AdbPath.' }
$selector = @()
if ($TransportId) { $selector = @('-t', [string]$TransportId) }
if ($Wireless) { $selector = @('-e') }
$state = Get-VoksAdbState (Invoke-VoksAdb -Adb $adb -Arguments ($selector + 'get-state'))
if ($state -ne 'CONNECTED') { throw "ADB transport is not available ($state)." }
$model = Invoke-VoksAdb -Adb $adb -Arguments ($selector + @('shell','getprop','ro.product.model'))
if ($model.Code -ne 0 -or ($ExpectedModel -and $model.Out.Trim() -ne $ExpectedModel)) {
    throw 'The selected ADB transport does not match the requested device.'
}
$apk = (Resolve-Path -LiteralPath $ApkPath).Path
$installation = @(& $adb @selector install -r $apk 2>&1)
$exit = $LASTEXITCODE
if ($exit -ne 0 -or !($installation -match '^\s*Success\s*$')) {
    $text = $installation -join [Environment]::NewLine
    $reason = [regex]::Match($text, 'INSTALL_(?:FAILED|PARSE_FAILED)_[A-Z0-9_]+')
    if ($reason.Success) { throw "APK install failed ($($reason.Value))." }
    throw 'APK install failed. Check phone authorization and OEM install restrictions.'
}
$package = Invoke-VoksAdb -Adb $adb -Arguments ($selector + @('shell','pm','path','dev.voks.agent'))
if ($package.Code -ne 0 -or $package.Out -notmatch '(?m)^package:') { throw 'VOKS package verification failed.' }
"VOKS Agent installed on $($model.Out.Trim())."
if ($Launch) {
    $launchResult = Invoke-VoksAdb -Adb $adb -Arguments ($selector + @('shell','am','start','-n','dev.voks.agent/.MainActivity'))
    if ($launchResult.Code -ne 0 -or $launchResult.Out -match '(?im)^error') { throw 'Installed, but the activity could not be launched.' }
    'VOKS Agent activity launched.'
}
