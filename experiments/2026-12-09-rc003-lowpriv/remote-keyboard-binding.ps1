<#
.SYNOPSIS
  Experiment helper (branch exp/rc003-lowpriv-20261209). Not a product feature.

  Rebinds the keyboard collection of ONE device model to the inbox generic HID driver (input.inf),
  which stops Windows from turning its reports into keystrokes, or binds it back to the keyboard
  driver (keyboard.inf). Only keyboard collections whose hardware ID contains -Match are touched.

  Without -Apply nothing is changed: the script only prints what it found and what it would do.

  The instance IDs it prints can contain a Bluetooth address. Do not paste the output into
  public places or commit it.

.EXAMPLE
  # look, change nothing
  .\remote-keyboard-binding.ps1 -Action Status -Match 'VID&012717_PID&32b8'
  # dry run: prints what would be rebound
  .\remote-keyboard-binding.ps1 -Action Bind -Match 'VID&012717_PID&32b8'
  # really do it (elevated PowerShell)
  .\remote-keyboard-binding.ps1 -Action Bind -Match 'VID&012717_PID&32b8' -Apply
  # undo (elevated PowerShell)
  .\remote-keyboard-binding.ps1 -Action Restore -Match 'VID&012717_PID&32b8' -Apply
#>
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][ValidateSet('Status', 'Bind', 'Restore')][string]$Action,
  [Parameter(Mandatory = $true)][string]$Match,
  [switch]$Apply
)

$ErrorActionPreference = 'Stop'

# The match must name one device model: a vendor id AND a product id. A generic id such as
# HID_DEVICE_SYSTEM_KEYBOARD would hit every keyboard on the machine, so it is refused.
if ($Match -notmatch '(?i)VID[_&][0-9A-F]{4,6}.*PID[_&][0-9A-F]{4}') {
  Write-Output "REFUSED: -Match must contain both a vendor id and a product id (for example 'VID&012717_PID&32b8'). Got: $Match"
  exit 64
}

function Get-DeviceProperty($instanceId, $key) {
  try { return (Get-PnpDeviceProperty -InstanceId $instanceId -KeyName $key -ErrorAction Stop).Data } catch { return $null }
}

# Keyboard collections (HID children carrying HID_DEVICE_SYSTEM_KEYBOARD) whose hardware ids contain -Match.
function Get-Targets {
  $needle = $Match.ToUpperInvariant()
  $found = @()
  foreach ($device in (Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'HID\*' })) {
    $hardwareIds = @(Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_HardwareIds')
    if ($hardwareIds.Count -eq 0 -or $null -eq $hardwareIds[0]) { continue }
    $upper = @($hardwareIds | ForEach-Object { "$_".ToUpperInvariant() })
    $specific = @($hardwareIds | Where-Object { "$_".ToUpperInvariant().Contains($needle) })
    if ($specific.Count -eq 0) { continue }
    if ($upper -notcontains 'HID_DEVICE_SYSTEM_KEYBOARD') { continue }
    $found += [pscustomobject]@{
      InstanceId = $device.InstanceId
      Name       = $device.FriendlyName
      Present    = [bool]$device.Present
      Class      = $device.Class
      Service    = (Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_Service')
      Inf        = (Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_DriverInfPath')
      Status     = $device.Status
      Problem    = $device.Problem
      HardwareId = $specific[0]
    }
  }
  return , $found
}

function Show-Targets($label, $targets) {
  Write-Output "== $label =="
  if ($targets.Count -eq 0) { Write-Output '  (none)'; return }
  foreach ($target in $targets) {
    Write-Output ("  {0}" -f $target.InstanceId)
    Write-Output ("      name={0} present={1} class={2} service={3} inf={4} status={5} problem={6}" -f $target.Name, $target.Present, $target.Class, $target.Service, $target.Inf, $target.Status, $target.Problem)
    Write-Output ("      hardware id used = {0}" -f $target.HardwareId)
  }
}

$targets = Get-Targets
Show-Targets 'keyboard collections matching' $targets
if ($targets.Count -eq 0) {
  Write-Output 'No matching keyboard collection found. Is the device paired?'
  exit 2
}
if ($Action -eq 'Status') { exit 0 }

$infName = if ($Action -eq 'Bind') { 'input.inf' } else { 'keyboard.inf' }
$infPath = Join-Path $env:windir "INF\$infName"
$hardwareIdsToUpdate = @($targets | Where-Object { $_.Present } | ForEach-Object { $_.HardwareId } | Sort-Object -Unique)
if ($hardwareIdsToUpdate.Count -eq 0) {
  Write-Output 'Matching devices exist but none is present right now; nothing to do.'
  exit 2
}
Write-Output ("Plan: UpdateDriverForPlugAndPlayDevices(<hardware id>, {0}, FORCE) for: {1}" -f $infName, ($hardwareIdsToUpdate -join ', '))
if (-not $Apply) {
  Write-Output 'DRY RUN: nothing changed. Add -Apply to perform it.'
  exit 0
}

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  Write-Output 'REFUSED: -Apply needs an elevated PowerShell.'
  exit 5
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class SayAllExpNewDev
{
    [DllImport("newdev.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr hwnd, string hardwareId, string fullInfPath, uint installFlags, out bool rebootRequired);

    public static int Update(string hardwareId, string infPath, out bool rebootRequired)
    {
        // 1 = INSTALLFLAG_FORCE
        if (UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, hardwareId, infPath, 1, out rebootRequired)) return 0;
        int error = Marshal.GetLastWin32Error();
        return error == 0 ? -1 : error;
    }
}
'@

$failed = $false
foreach ($hardwareId in $hardwareIdsToUpdate) {
  if ("$hardwareId".ToUpperInvariant().StartsWith('HID_DEVICE')) {
    Write-Output "REFUSED: generic hardware id $hardwareId"
    $failed = $true
    continue
  }
  $reboot = $false
  $timer = [Diagnostics.Stopwatch]::StartNew()
  $code = [SayAllExpNewDev]::Update($hardwareId, $infPath, [ref]$reboot)
  Write-Output ("UpdateDriverForPlugAndPlayDevices({0}, {1}) -> code=0x{2:X8} reboot={3} in {4} ms" -f $hardwareId, $infName, $code, $reboot, $timer.ElapsedMilliseconds)
  if ($code -ne 0) { $failed = $true }
}

# The readback decides success, not the API return value.
Start-Sleep -Seconds 2
$after = Get-Targets
Show-Targets 'after' $after
$wrong = @($after | Where-Object { $_.Present -and ("$($_.Inf)" -ne $infName) })
if ($failed -or $wrong.Count -gt 0) {
  Write-Output "RESULT: FAILED - readback does not show $infName on every present target"
  exit 1
}
Write-Output "RESULT: OK - every present target now uses $infName"
exit 0
