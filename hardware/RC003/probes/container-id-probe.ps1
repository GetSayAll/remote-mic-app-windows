param(
    [string]$Domain = "SayAll physical remote v1"
)

$ErrorActionPreference = "Stop"

function Get-ContainerHash([string]$Value) {
    if ([string]::IsNullOrWhiteSpace($Value)) { return $null }
    $canonical = $Value.Trim().Trim("{", "}").Replace("-", "").ToLowerInvariant()
    if ($canonical -notmatch "^[0-9a-f]{32}$") { return $null }
    if ($canonical -eq ("0" * 32)) { return $null }

    $bytes = New-Object System.Collections.Generic.List[byte]
    $prefix = [Text.Encoding]::ASCII.GetBytes($Domain + [char]0)
    $bytes.AddRange($prefix)
    for ($i = 0; $i -lt 32; $i += 2) {
        $bytes.Add([Convert]::ToByte($canonical.Substring($i, 2), 16))
    }

    $sha = [Security.Cryptography.SHA256]::Create()
    try { $digest = $sha.ComputeHash($bytes.ToArray()) }
    finally { $sha.Dispose() }
    return (($digest | ForEach-Object { $_.ToString("x2") }) -join "")
}

$remoteHashes = @{}
$root = "HKLM:\SYSTEM\CurrentControlSet\Enum\BTHLEDevice"
Get-ChildItem $root -Recurse -ErrorAction SilentlyContinue | ForEach-Object {
    $props = Get-ItemProperty -Path $_.PSPath -ErrorAction SilentlyContinue
    if ($null -eq $props) { return }
    $hw = ($props.HardwareID -join ",")
    if ($hw -notmatch "VID&012717" -or $hw -notmatch "PID&32b8") { return }
    $hash = Get-ContainerHash ([string]$props.ContainerID)
    if ($hash) { $remoteHashes[$hash] = $true }
}

$keyboardHashes = @{}
$keyboards = @(Get-PnpDevice -Class Keyboard -PresentOnly -ErrorAction SilentlyContinue)
foreach ($kb in $keyboards) {
    $prop = Get-PnpDeviceProperty -InstanceId $kb.InstanceId `
        -KeyName "DEVPKEY_Device_ContainerId" -ErrorAction SilentlyContinue
    if ($null -eq $prop -or $null -eq $prop.Data) { continue }
    $hash = Get-ContainerHash ([string]$prop.Data)
    if ($hash) { $keyboardHashes[$hash] = $true }
}

$remoteList = @($remoteHashes.Keys)
$keyboardList = @($keyboardHashes.Keys)
$remoteInKeyboard = @($remoteList | Where-Object { $keyboardHashes.ContainsKey($_) }).Count
$otherKeyboards = @($keyboardList | Where-Object { -not $remoteHashes.ContainsKey($_) }).Count

"remote_containers=$($remoteList.Count)"
"keyboard_containers=$($keyboardList.Count)"
"remote_in_keyboard_set=$remoteInKeyboard"
"other_keyboard_containers=$otherKeyboards"

if ($remoteList.Count -eq 0) {
    "verdict=remote_not_found"
    exit 2
}
if ($remoteList.Count -gt 1) {
    "verdict=multiple_remote_containers"
    exit 3
}
if ($remoteInKeyboard -ne 1) {
    "verdict=remote_not_exposed_as_keyboard"
    exit 4
}
if ($otherKeyboards -ge 1) {
    "verdict=remote_and_other_keyboard_distinct"
    exit 0
}
"verdict=remote_only_keyboard"
exit 0
