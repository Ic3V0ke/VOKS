function Get-VoksToolsPath {
    Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'VOKS/tools.json'
}

function Read-VoksTools {
    $path = Get-VoksToolsPath
    if ((Test-Path -LiteralPath $path -PathType Leaf) -and (Get-Item -LiteralPath $path).Length -lt 16384) {
        try { return (Get-Content -Raw -LiteralPath $path -Encoding UTF8 | ConvertFrom-Json -ErrorAction Stop) }
        catch { return [pscustomobject]@{} }
    }
    [pscustomobject]@{}
}

function Find-VoksAdb([string]$AdbPath) {
    if ($AdbPath) {
        if (Test-Path -LiteralPath $AdbPath -PathType Leaf) { return (Get-Item -LiteralPath $AdbPath).FullName }
        return $null
    }

    $tools = Read-VoksTools
    $command = Get-Command adb.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    $candidates = @($env:VOKS_ADB, $command.Source, $tools.adbPath)
    foreach ($sdk in @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT, $tools.androidSdk, "$env:LOCALAPPDATA/Android/Sdk")) {
        if ($sdk) { $candidates += Join-Path $sdk 'platform-tools/adb.exe' }
    }
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            return (Get-Item -LiteralPath $candidate).FullName
        }
    }
    return $null
}

function Invoke-VoksAdb {
    param([string]$Adb, [string[]]$Arguments, [int]$TimeoutMs = 7000)
    # All arguments here are fixed probe tokens or a numeric ADB transport ID.
    if (@($Arguments | Where-Object { $_ -notmatch '^[A-Za-z0-9._/,-]+$' }).Count) {
        throw 'Invalid ADB probe argument.'
    }
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $Adb
    $start.Arguments = $Arguments -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    $process = New-Object Diagnostics.Process
    $process.StartInfo = $start
    try {
        [void]$process.Start()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit($TimeoutMs)) {
            try { $process.Kill() } catch { }
            return @{ Code = -1; Out = ''; Err = ''; TimedOut = $true }
        }
        if (!$stdout.Wait(1000) -or !$stderr.Wait(1000)) {
            return @{ Code = -1; Out = ''; Err = ''; TimedOut = $true }
        }
        return @{ Code = $process.ExitCode; Out = $stdout.Result; Err = $stderr.Result; TimedOut = $false }
    } finally {
        $process.Dispose()
    }
}

function Get-VoksAdbState($Response) {
    if ($Response.TimedOut) { return 'ADB_TIMEOUT' }
    if ($Response.Code -eq 0 -and $Response.Out.Trim() -eq 'device') { return 'CONNECTED' }
    $message = $Response.Out + $Response.Err
    if ($message -match 'unauthorized') { return 'UNAUTHORIZED' }
    if ($message -match 'offline') { return 'OFFLINE' }
    if ($message -match 'more than one') { return 'MULTIPLE_DEVICES' }
    if ($message -match '\bno devices?\b|\bno emulators?\b|\bnot found\b') { return 'NO_DEVICE' }
    'ADB_ERROR'
}

function Read-VoksAudioPolicy($Response) {
    $result = [ordered]@{
        status = 'NOT_TESTED'
        phoneMode = $null
        telephonyTx = @{ status = 'NOT_TESTED'; matchingLines = 0 }
        telephonyRx = @{ status = 'NOT_TESTED'; matchingLines = 0 }
    }
    if ($null -eq $Response) { return $result }
    if (($Response.Out + $Response.Err) -match '(?im)permission denial|permission denied') {
        $result.status = 'PERMISSION_DENIED'
        return $result
    }
    if ($Response.Code -ne 0 -or $Response.Out -notmatch '(?i)audio\s*policy|AudioPolicyManager') {
        $result.status = 'ERROR'
        return $result
    }

    $result.status = 'SUPPORTED'
    $mode = [regex]::Match($Response.Out, '(?im)^\s*(?:phone state|phone mode)\s*[:=]\s*(AUDIO_MODE_[A-Z_]+|\d+)\b')
    if ($mode.Success) { $result.phoneMode = $mode.Groups[1].Value.ToUpperInvariant() }

    $patterns = [ordered]@{
        telephonyTx = '\b(?:AUDIO_DEVICE_OUT_TELEPHONY_TX|TELEPHONY[ _-]+TX)\b|^\s*type:\s*0x0*10000(?:\s|$)'
        telephonyRx = '\b(?:AUDIO_DEVICE_IN_TELEPHONY_RX|TELEPHONY[ _-]+RX)\b|^\s*type:\s*0x80000040(?:\s|$)'
    }
    foreach ($key in $patterns.Keys) {
        $count = @($Response.Out -split '\r?\n' | Where-Object { $_ -match $patterns[$key] }).Count
        $result[$key] = @{ status = $(if ($count) { 'SUPPORTED' } else { 'NOT_TESTED' }); matchingLines = $count }
    }
    $result
}

function Read-VoksShellPermissions($Response, [int]$Uid) {
    $result = [ordered]@{}
    foreach ($name in @('CALL_AUDIO_INTERCEPTION', 'CAPTURE_AUDIO_OUTPUT', 'MODIFY_AUDIO_ROUTING', 'MODIFY_PHONE_STATE', 'RECORD_AUDIO', 'READ_PHONE_STATE')) {
        $status = 'NOT_TESTED'
        if ($Uid -eq 2000 -and $Response -and $Response.Code -eq 0) {
            # Use explicit grants; requested permissions alone do not prove a grant.
            $pattern = '(?im)^\s*android\.permission\.' + $name + ':\s*granted=(true|false)\b'
            $rows = [regex]::Matches($Response.Out, $pattern)
            if ($rows.Count -gt 0) {
                $grants = @($rows | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
                if ($grants.Count -eq 1) {
                    $status = if ($grants[0] -eq 'true') { 'SUPPORTED' } else { 'PERMISSION_DENIED' }
                }
            }
        }
        $result[$name] = $status
    }
    $result
}
