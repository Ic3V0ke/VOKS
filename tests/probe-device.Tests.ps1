$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $root 'scripts/adb-common.ps1')

function Assert-Equal($Actual, $Expected, [string]$Label) {
    if ($Actual -cne $Expected) {
        throw "Expected $Expected for $Label, got $Actual"
    }
}

$testCount = 0
foreach ($test in @(
    @{ Report = @{ Code=0; Out="device"; Err='' }; Expected='CONNECTED' },
    @{ Report = @{ Code=1; Out=''; Err='error: no devices/emulators found' }; Expected='NO_DEVICE' },
    @{ Report = @{ Code=1; Out=''; Err="error: no device with transport id '42'" }; Expected='NO_DEVICE' },
    @{ Report = @{ Code=1; Out=''; Err='error: device unauthorized' }; Expected='UNAUTHORIZED' },
    @{ Report = @{ Code=1; Out=''; Err='error: more than one device/emulator' }; Expected='MULTIPLE_DEVICES' },
    @{ Report = @{ Code=-1; Out=''; Err=''; TimedOut=$true }; Expected='ADB_TIMEOUT' }
)) {
    Assert-Equal (Get-VoksAdbState $test.Report) $test.Expected 'ADB state'
    $testCount++
}

$policy = Read-VoksAudioPolicy @{ Code=0; Out=@'
AudioPolicyManager dump
  Phone state: AUDIO_MODE_IN_CALL
  type: AUDIO_DEVICE_OUT_TELEPHONY_TX
  type: 0x80000040
  Sources: primary output
  unrelated simulated data: PRIVATE-MARKER
'@; Err='' }
Assert-Equal $policy.phoneMode 'AUDIO_MODE_IN_CALL' 'phone mode'
Assert-Equal $policy.telephonyTx.status 'SUPPORTED' 'TX marker'
Assert-Equal $policy.telephonyRx.status 'SUPPORTED' 'RX marker'
if (($policy | ConvertTo-Json -Depth 6) -match 'PRIVATE-MARKER') { throw 'Raw Audio Policy leaked' }
$nullPolicy = Read-VoksAudioPolicy @{ Code=0; Out='AudioPolicyManager dump'; Err='' }
Assert-Equal $nullPolicy.telephonyTx.status 'NOT_TESTED' 'absent Audio Policy marker'
$deniedPolicy = Read-VoksAudioPolicy @{ Code=0; Out='Permission Denial'; Err='' }
Assert-Equal $deniedPolicy.status 'PERMISSION_DENIED' 'denied Audio Policy'
$testCount += 3

$dump = @{ Code=0; Out=@'
    android.permission.MODIFY_PHONE_STATE
    android.permission.CALL_AUDIO_INTERCEPTION: granted=true
    android.permission.CAPTURE_AUDIO_OUTPUT: granted=false
'@ }
$permissions = Read-VoksShellPermissions $dump 2000
Assert-Equal $permissions.CALL_AUDIO_INTERCEPTION 'SUPPORTED' 'explicit grant'
Assert-Equal $permissions.CAPTURE_AUDIO_OUTPUT 'PERMISSION_DENIED' 'explicit denial'
Assert-Equal $permissions.MODIFY_PHONE_STATE 'NOT_TESTED' 'listed permission without a grant'
Assert-Equal (Read-VoksShellPermissions $dump 0).CALL_AUDIO_INTERCEPTION 'NOT_TESTED' 'non-shell UID'
$testCount += 4

$scratch = Join-Path ([IO.Path]::GetTempPath()) ('voks-probe-test-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($scratch)
try {
    $json = & (Join-Path $root 'scripts/probe-device.ps1') -AdbPath (Join-Path $scratch 'missing-adb.exe') -OutputDirectory $scratch -Json
    $report = $json | ConvertFrom-Json
    Assert-Equal $report.adb.state 'ADB_NOT_FOUND' 'missing tool'
    Assert-Equal $report.audioPolicy.telephonyTx.status 'NOT_TESTED' 'no attached device'
    if ($report.device -or $report.guidance -isnot [array] -or
        ![IO.File]::Exists($report.files.json) -or ![IO.File]::Exists($report.files.text)) {
        throw 'Missing tool did not produce both diagnostic files'
    }
    $testCount++
} finally {
    Get-ChildItem -LiteralPath $scratch -File | Remove-Item
    Remove-Item -LiteralPath $scratch
}
"PASS $testCount diagnostic cases"
