[CmdletBinding()]
param(
    [string]$AdbPath,
    [ValidateRange(1, 2147483647)][int]$TransportId,
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../artifacts/diagnostics'),
    [switch]$Json
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'adb-common.ps1')
[Console]::OutputEncoding = New-Object Text.UTF8Encoding($false)

$adb = Find-VoksAdb $AdbPath
$selector = @()
if ($TransportId) { $selector = @('-t', [string]$TransportId) }
$report = [ordered]@{
    schemaVersion = 1
    source = 'adb'
    observedAtUtc = [DateTime]::UtcNow.ToString('o')
    adb = [ordered]@{ state = 'ADB_NOT_FOUND'; platformTools = $null }
    device = $null
    shell = [ordered]@{ uid = $null; permissions = (Read-VoksShellPermissions) }
    shizuku = [ordered]@{ status = 'NOT_TESTED'; version = $null; serverUid = $null }
    audioPolicy = Read-VoksAudioPolicy
    agent = [ordered]@{ status = 'NOT_TESTED'; report = $null }
    guidance = @()
}

function Invoke-Device([string[]]$Command) {
    Invoke-VoksAdb -Adb $adb -Arguments ($selector + $Command)
}

function Read-DeviceProperty([string]$Name) {
    $response = Invoke-Device @('shell', 'getprop', $Name)
    if ($response.Code -eq 0) {
        $value = $response.Out.Trim()
        if ($value -and $value.Length -le 160 -and $value -notmatch '[\x00-\x1f]') { return $value }
    }
    return $null
}

if ($adb) {
    try {
        $version = Invoke-VoksAdb -Adb $adb -Arguments @('version')
        $match = [regex]::Match($version.Out, '(?m)^Version ([a-z0-9.\-]+)\s*$')
        if ($match.Success) { $report.adb.platformTools = $match.Groups[1].Value }
        $report.adb.state = Get-VoksAdbState (Invoke-Device @('get-state'))
    } catch {
        $report.adb.state = 'ADB_ERROR'
    }
}

if ($report.adb.state -eq 'CONNECTED') {
    $properties = [ordered]@{
        manufacturer = 'ro.product.manufacturer'
        model = 'ro.product.model'
        androidRelease = 'ro.build.version.release'
        sdk = 'ro.build.version.sdk'
        firmware = 'ro.build.display.id'
        incremental = 'ro.build.version.incremental'
        abis = 'ro.product.cpu.abilist'
        soc = 'ro.soc.model'
        board = 'ro.board.platform'
        hios = 'ro.build.version.hios'
    }
    $report.device = [ordered]@{}
    foreach ($key in $properties.Keys) { $report.device[$key] = Read-DeviceProperty $properties[$key] }
    if ($report.device.sdk -match '^\d{1,3}$') { $report.device.sdk = [int]$report.device.sdk }
    if ($report.device.abis) { $report.device.abis = @($report.device.abis -split ',') }

    $uid = Invoke-Device @('shell', 'id', '-u')
    if ($uid.Code -eq 0 -and $uid.Out.Trim() -match '^\d{1,9}$') { $report.shell.uid = [int]$uid.Out.Trim() }
    $shellPackage = Invoke-Device @('shell', 'dumpsys', '-t', '4', 'package', 'com.android.shell')
    $report.shell.permissions = Read-VoksShellPermissions $shellPackage $report.shell.uid

    $shizukuPackage = Invoke-Device @('shell', 'dumpsys', '-t', '4', 'package', 'moe.shizuku.privileged.api')
    if ($shizukuPackage.Code -eq 0 -and $shizukuPackage.Out -match '(?m)^\s*versionName=([a-z0-9.\-+]+)\s*$') {
        $report.shizuku.status = 'SUPPORTED'
        $report.shizuku.version = $Matches[1]
        $processes = Invoke-Device @('shell', 'ps', '-A', '-o', 'UID,NAME')
        if ($processes.Out -match '(?m)^\s*(2000|0)[ \t]+shizuku_server[ \t]*\r?$') {
            $report.shizuku.serverUid = [int]$Matches[1]
        }
    } elseif ($shizukuPackage.Out -match '(?i)unable to find package|unknown package') {
        $report.shizuku.status = 'UNSUPPORTED'
    } elseif ($shizukuPackage.TimedOut -or $shizukuPackage.Code -ne 0) {
        $report.shizuku.status = 'ERROR'
    }

    $policy = Invoke-Device @('shell', 'dumpsys', '-t', '4', 'media.audio_policy')
    $report.audioPolicy = Read-VoksAudioPolicy $policy
    $agent = Invoke-Device @('exec-out', 'run-as', 'dev.voks.agent', 'cat', 'files/probe-report.json')
    $agentError = $agent.Err + $agent.Out
    if ($agent.TimedOut) {
        $report.agent.status = 'ERROR'
    } elseif ($agentError -match '(?im)(?:^|\n)(?:run-as|cat):.*(?:not debuggable|permission denied)') {
        $report.agent.status = 'PERMISSION_DENIED'
    } elseif ($agent.Code -eq 0 -and $agent.Out -match '^\s*\{' -and $agent.Out.Length -le 49152) {
        try {
            $parsed = $agent.Out | ConvertFrom-Json -ErrorAction Stop
            if ($parsed.schemaVersion -ne 1 -or $parsed.source -cne 'agent' -or !$parsed.observedAtUtc) { throw 'Unexpected report' }
            if ($parsed.observedAtUtc -is [DateTime]) {
                $parsed.observedAtUtc = $parsed.observedAtUtc.ToUniversalTime().ToString('o')
            }
            $report.agent.status = 'SUPPORTED'
            $report.agent.report = $parsed
        } catch { $report.agent.status = 'ERROR' }
    }
    if (!$report.agent.report) { $report.guidance += 'Open VOKS Agent Probe and run diagnostics to make its app report available.' }
    $report.guidance += 'Audio Policy matches describe declared routes. Use the Agent for privileged per-call checks.'
    $lastState = Get-VoksAdbState (Invoke-Device @('get-state'))
    if ($lastState -ne 'CONNECTED') {
        $report.adb.state = $lastState
        $report.guidance += 'The ADB connection changed during the probe. Reconnect and run the probe again.'
    }
} else {
    $report.guidance = @(switch ($report.adb.state) {
        'ADB_NOT_FOUND' { @('Install Android Platform Tools or pass -AdbPath to adb.exe.') }
        'UNAUTHORIZED' { @('Confirm debugging authorization on the phone and retry.') }
        'MULTIPLE_DEVICES' { @('Select an ADB transport with -TransportId or close other debugging sessions.') }
        'OFFLINE' { @('Reconnect the phone through Wireless debugging and retry.') }
        default { @('Enable Wireless debugging on the phone. Pair using adb pair, then reconnect using adb connect if needed.') }
    })
}

$directory = [IO.Directory]::CreateDirectory([IO.Path]::GetFullPath($OutputDirectory)).FullName
$stem = 'voks-adb-' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ') + '-' + [Guid]::NewGuid().ToString('N').Substring(0,8)
$report.files = [ordered]@{
    json = (Join-Path $directory ($stem + '.json'))
    text = (Join-Path $directory ($stem + '.txt'))
}
$lines = @('VOKS Stage 00 / ADB Probe', "UTC $($report.observedAtUtc)", "ADB $($report.adb.state) $($report.adb.platformTools)")
if ($report.device) {
    $deviceName = $report.device.model
    if ($report.device.manufacturer -and $deviceName -notlike "$($report.device.manufacturer)*") {
        $deviceName = "$($report.device.manufacturer) $deviceName"
    }
    $lines += "Device $deviceName"
    $lines += "Android $($report.device.androidRelease), SDK $($report.device.sdk), firmware $($report.device.firmware)"
    $lines += "ABIs $($report.device.abis -join ', '), SoC $($report.device.soc), board $($report.device.board)"
    $lines += "Shell UID $($report.shell.uid)"
    foreach ($name in $report.shell.permissions.Keys) { $lines += "  $name $($report.shell.permissions[$name])" }
    $lines += "Shizuku $($report.shizuku.status) $($report.shizuku.version), server UID $($report.shizuku.serverUid)"
    $lines += "Audio Policy $($report.audioPolicy.status), mode $($report.audioPolicy.phoneMode)"
    $lines += "  TELEPHONY_TX $($report.audioPolicy.telephonyTx.status) ($($report.audioPolicy.telephonyTx.matchingLines) matches)"
    $lines += "  TELEPHONY_RX $($report.audioPolicy.telephonyRx.status) ($($report.audioPolicy.telephonyRx.matchingLines) matches)"
    $lines += "Agent report $($report.agent.status)"
    if ($report.agent.report) {
        $lines += "  Observed at $($report.agent.report.observedAtUtc)"
        $lines += "  UserService $($report.agent.report.userService.status), UID $($report.agent.report.userService.uid)"
        $lines += "  Direct Telephony Routing $($report.agent.report.direct.status)"
        $lines += "  Call Redirection $($report.agent.report.redirection.status)"
    }
}
$lines += @($report.guidance)
$lines += "JSON $($report.files.json)"
$human = $lines -join [Environment]::NewLine
$data = $report | ConvertTo-Json -Depth 20
$utf8 = New-Object Text.UTF8Encoding($false)
[IO.File]::WriteAllText($report.files.json, $data + [Environment]::NewLine, $utf8)
[IO.File]::WriteAllText($report.files.text, $human + [Environment]::NewLine, $utf8)
if ($Json) { $data } else { $human }
