# BthPort ETW spike (Phase 0): check / enable / capture / dump the RC003
# three-key ATT reports carried in BthPort ETW Event 402 (HCIRAW keyword).
#
# Reference facts (docs/plan/2026-11-27-remote-buddy-architecture-transition.md §5,
# upstream remote-buddy-windows b05f38b):
#   - provider GUID 8a1f9517-3a8c-4a9e-a018-4f17a200f277 (Microsoft-Windows-Bth-BTHPORT)
#   - Event 402, keyword mask 0x8000000000000000 (HCIRAW)
#   - payload properties BIP_Type / BIP_Data / BIP_DataLen; raw fallback layout
#     kind at byte 3, length at bytes 4..8, packet at bytes 8..
#   - HKLM\SYSTEM\CurrentControlSet\Services\BthPort\Parameters
#       EtwLogSensitiveData = 1, MaxEtwBytes >= 1024, EtwDropLargeEvents = 0
#
# Modes (combine freely):
#   -Status   read-only registry report (no admin)
#   -Enable   write the three values after explicit confirmation (admin);
#             backs up the previous values to ProgramData and prints restore steps
#   -Restore <path>  restore values from a backup JSON, only when the current
#             values still equal what the spike wrote
#   -Capture  start a real-time trace, wait $Seconds, stop it (admin)
#   -Dump <etl>  decode a captured .etl into readable event-402 rows
#
# This is a diagnostics/spike tool only; the product implementation
# (crates/sayall-windows/src/bthport_etw.rs) comes after the spike passes.

param(
    [switch]$Status,
    [switch]$Enable,
    [string]$Restore = "",
    [switch]$Capture,
    [int]$Seconds = 60,
    [string]$Out = "",
    [string]$Dump = "",
    [switch]$ConfirmMachineWideLogging
)

$ErrorActionPreference = 'Stop'
$ProviderGuid = '{8a1f9517-3a8c-4a9e-a018-4f17a200f277}'
$KeywordHciRaw = '0x8000000000000000'
$SessionName = 'SayAllBthEtwSpike'
$ParamsKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\BthPort\Parameters'
$BackupDir = Join-Path $env:ProgramData 'SayAll\etw-spike'

function Test-Admin {
    $principal = New-Object Security.Principal.WindowsPrincipal(
        [Security.Principal.WindowsIdentity]::GetCurrent())
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Read-BthPortValues {
    $values = [ordered]@{}
    if (-not (Test-Path $ParamsKey)) {
        throw "BthPort parameters key not found: $ParamsKey"
    }
    foreach ($name in 'EtwLogSensitiveData', 'MaxEtwBytes', 'EtwDropLargeEvents') {
        $values[$name] = (Get-ItemProperty -Path $ParamsKey -Name $name -ErrorAction SilentlyContinue).$name
    }
    return $values
}

function Write-BthPortValues([UInt32]$Sensitive, [UInt32]$MaxBytes, [UInt32]$DropLarge) {
    New-ItemProperty -Path $ParamsKey -Name 'EtwLogSensitiveData' -PropertyType DWord `
        -Value $Sensitive -Force | Out-Null
    New-ItemProperty -Path $ParamsKey -Name 'MaxEtwBytes' -PropertyType DWord `
        -Value $MaxBytes -Force | Out-Null
    New-ItemProperty -Path $ParamsKey -Name 'EtwDropLargeEvents' -PropertyType DWord `
        -Value $DropLarge -Force | Out-Null
}

function Test-Configured($values) {
    $sensitiveOk = ($values['EtwLogSensitiveData'] -eq 1)
    $maxOk = ($null -ne $values['MaxEtwBytes'] -and [UInt32]$values['MaxEtwBytes'] -ge 1024)
    $dropOk = ($values['EtwDropLargeEvents'] -eq 0)
    return ($sensitiveOk -and $maxOk -and $dropOk)
}

function Invoke-Status {
    $values = Read-BthPortValues
    Write-Host "BthPort ETW registry ($ParamsKey):"
    foreach ($name in $values.Keys) {
        $value = $values[$name]
        if ($null -eq $value) { $value = '<missing>' }
        Write-Host ("  {0} = {1}" -f $name, $value)
    }
    Write-Host ("configured = {0}" -f (Test-Configured $values))
}

function Invoke-Enable {
    if (-not (Test-Admin)) { throw 'Enable requires an elevated PowerShell (admin).' }
    if (-not $ConfirmMachineWideLogging) {
        Write-Host 'This enables machine-wide sensitive BLE ETW logging for the BthPort'
        Write-Host 'driver (all BLE traffic through the adapter is affected). Re-run with'
        Write-Host '-Enable -ConfirmMachineWideLogging after the product owner agrees.'
        return
    }
    $before = Read-BthPortValues
    New-Item -Path $BackupDir -ItemType Directory -Force | Out-Null
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $backupPath = Join-Path $BackupDir "backup-$stamp.json"
    $backup = [ordered]@{
        writtenAt = (Get-Date).ToString('o')
        previous  = $before
        written   = [ordered]@{ EtwLogSensitiveData = 1; MaxEtwBytes = 1024; EtwDropLargeEvents = 0 }
    }
    $backup | ConvertTo-Json -Depth 4 | Set-Content -Path $backupPath -Encoding UTF8
    Write-BthPortValues -Sensitive 1 -MaxBytes 1024 -DropLarge 0
    Write-Host ("backup saved: {0}" -f $backupPath)
    Write-Host 'written: EtwLogSensitiveData=1 MaxEtwBytes=1024 EtwDropLargeEvents=0'
    Write-Host 'If no Event 402 payload appears, cycle the Bluetooth radio or reboot;'
    Write-Host 'BthPort applies these values when the driver/adapter restarts.'
}

function Invoke-Restore([string]$path) {
    if (-not (Test-Admin)) { throw 'Restore requires an elevated PowerShell (admin).' }
    if (-not (Test-Path $path)) { throw "backup not found: $path" }
    $backup = Get-Content -Path $path -Raw | ConvertFrom-Json
    $current = Read-BthPortValues
    $written = $backup.written
    foreach ($name in 'EtwLogSensitiveData', 'MaxEtwBytes', 'EtwDropLargeEvents') {
        if ($current[$name] -ne $written.$name) {
            throw ("current {0}={1} no longer equals the spike-written value {2}; " +
                'refusing to overwrite a third-party change') -f $name, $current[$name], $written.$name
        }
    }
    $previous = $backup.previous
    foreach ($name in 'EtwLogSensitiveData', 'MaxEtwBytes', 'EtwDropLargeEvents') {
        $value = $previous.$name
        if ($null -eq $value) {
            Remove-ItemProperty -Path $ParamsKey -Name $name -ErrorAction SilentlyContinue
        } else {
            New-ItemProperty -Path $ParamsKey -Name $name -PropertyType DWord `
                -Value ([UInt32]$value) -Force | Out-Null
        }
    }
    Write-Host 'restored previous BthPort ETW values (adapter cycle/reboot to apply).'
}

function Invoke-Capture {
    if (-not (Test-Admin)) { throw 'Capture requires an elevated PowerShell (admin).' }
    $values = Read-BthPortValues
    if (-not (Test-Configured $values)) {
        Write-Host 'warning: BthPort ETW registry is not configured (see -Status).'
        Write-Host 'Payloads may be redacted until -Enable is applied and the adapter restarts.'
    }
    if ([string]::IsNullOrWhiteSpace($Out)) {
        $Out = Join-Path $env:ProgramData "SayAll\etw-spike\bth-etw-$(Get-Date -Format 'yyyyMMdd-HHmmss').etl"
    }
    New-Item -Path (Split-Path -Parent $Out) -ItemType Directory -Force | Out-Null
    Write-Host ("capture: provider {0} keyword {1} -> {2}" -f $ProviderGuid, $KeywordHciRaw, $Out)
    Write-Host 'Press RC003 Back / Volume+ / Volume- a few times during the capture window.'
    & logman start $SessionName -p $ProviderGuid $KeywordHciRaw 0xFF -o $Out -ets | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "logman start failed (exit $LASTEXITCODE)" }
    try {
        Start-Sleep -Seconds $Seconds
    } finally {
        & logman stop $SessionName -ets | Out-Host
    }
    Write-Host 'capture stopped.'
    Invoke-Dump $Out
}

function Invoke-Dump([string]$etl) {
    if (-not (Test-Path $etl)) { throw "etl not found: $etl" }
    $xml = [System.IO.Path]::ChangeExtension($etl, '.events.xml')
    & tracerpt $etl -of XML -o $xml -y | Out-Null
    if (-not (Test-Path $xml)) { throw 'tracerpt did not produce XML output' }
    [xml]$doc = Get-Content -Path $xml
    $events = @($doc.Events.Event | Where-Object { [int]$_.System.EventID -eq 402 })
    if ($events.Count -eq 0) {
        Write-Host 'no Event 402 records found in the trace.'
        return
    }
    Write-Host ("Event 402 records: {0}" -f $events.Count)
    $index = 0
    foreach ($event in $events) {
        $index++
        $type = $null; $length = $null; $data = $null
        foreach ($item in $event.EventData.Data) {
            switch ($item.Name) {
                'BIP_Type' { $type = $item.'#text' }
                'BIP_Data' { $data = $item.'#text' }
                'BIP_DataLen' { $length = $item.'#text' }
            }
        }
        $time = $event.System.TimeCreated.SystemTime
        $display = if ($data) { $data } else { '<none>' }
        Write-Host ("[{0}] t={1} type={2} len={3}" -f $index, $time, $type, $length)
        Write-Host ("    data={0}" -f $display)
    }
    Write-Host ("xml: {0}" -f $xml)
}

if (-not ($Status -or $Enable -or $Restore -or $Capture -or $Dump)) {
    Write-Host 'usage: -Status | -Enable -ConfirmMachineWideLogging | -Restore <backup.json> |'
    Write-Host '       -Capture [-Seconds N] [-Out file.etl] | -Dump <file.etl>'
    exit 2
}
if ($Status) { Invoke-Status }
if ($Enable) { Invoke-Enable }
if ($Restore) { Invoke-Restore $Restore }
if ($Capture) { Invoke-Capture }
elseif ($Dump) { Invoke-Dump $Dump }
