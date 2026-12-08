# Temporary experiment script (branch exp/rc003-lowpriv-20261209).
# Prints facts about the inbox HID / Bluetooth LE HID drivers on this machine.
# Only directive lines are printed, never whole Microsoft INF files.

$ErrorActionPreference = 'Continue'

function Section($title) { Write-Output ""; Write-Output "===== $title =====" }

Section 'os'
$cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
Write-Output ("product={0} display={1} build={2}.{3} edition={4}" -f $cv.ProductName, $cv.DisplayVersion, $cv.CurrentBuild, $cv.UBR, $cv.EditionID)
Write-Output ("process_session={0} interactive={1}" -f (Get-Process -Id $PID).SessionId, [Environment]::UserInteractive)
try { query session 2>&1 | ForEach-Object { "session| $_" } } catch { Write-Output "query session unavailable: $_" }

Section 'code integrity / boot'
try { Write-Output ("secure_boot={0}" -f (Confirm-SecureBootUEFI)) } catch { Write-Output "secure_boot=unknown ($($_.Exception.Message))" }
try {
  bcdedit /enum '{current}' 2>&1 | Select-String -Pattern 'testsigning|nointegritychecks|hypervisorlaunchtype' | ForEach-Object { "bcd| $($_.Line.Trim())" }
} catch { Write-Output "bcdedit unavailable: $_" }
try {
  $dg = Get-CimInstance -Namespace root\Microsoft\Windows\DeviceGuard -ClassName Win32_DeviceGuard -ErrorAction Stop
  Write-Output ("deviceguard: vbs_status={0} services_running=[{1}] ci_policy={2} umci_policy={3}" -f $dg.VirtualizationBasedSecurityStatus, ($dg.SecurityServicesRunning -join ','), $dg.CodeIntegrityPolicyEnforcementStatus, $dg.UsermodeCodeIntegrityPolicyEnforcementStatus)
} catch { Write-Output "deviceguard unavailable: $($_.Exception.Message)" }

$patterns = 'Umdf|DriverCLSID|ServiceBinary|AddService|HID_DEVICE|^\s*Include|^\s*Needs|UpperFilters|LowerFilters|WUDFRd|mshidumdf|DriverVer|ExcludeFromSelect|BTHLEDevice|ClassGuid|^\s*Class\s*='

function Show-Inf($name) {
  Section "inf: $name"
  $path = Join-Path $env:windir "INF\$name"
  if (-not (Test-Path $path)) {
    $candidate = Get-ChildItem "$env:windir\System32\DriverStore\FileRepository" -Directory -Filter "$name*" -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($candidate) { $path = Join-Path $candidate.FullName $name }
  }
  if (-not (Test-Path $path)) { Write-Output "not present"; return }
  Write-Output "path=$path"
  Get-Content $path | Select-String -Pattern $patterns | ForEach-Object { "{0,5}: {1}" -f $_.LineNumber, $_.Line.Trim() } | Select-Object -First 160
}

Show-Inf 'hidbthle.inf'
Show-Inf 'hidbth.inf'
Show-Inf 'input.inf'
Show-Inf 'keyboard.inf'
Show-Inf 'bthleenum.inf'
Show-Inf 'hidi2c.inf'

Section 'input.inf: sections that install a raw (no function driver) HID collection'
$inputInf = Join-Path $env:windir 'INF\input.inf'
if (Test-Path $inputInf) {
  $lines = Get-Content $inputInf
  for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match '^\[HID_Raw_Inst[^\]]*\]') {
      $end = [Math]::Min($i + 6, $lines.Count - 1)
      $lines[$i..$end] | ForEach-Object { "raw| $_" }
    }
  }
}

Section 'binaries'
$names = 'Microsoft.Bluetooth.Profiles.HidOverGatt.dll', 'mshidumdf.sys', 'WUDFRd.sys', 'hidclass.sys', 'kbdhid.sys', 'kbdclass.sys', 'hidparse.sys', 'BthLEEnum.sys', 'hidbth.sys', 'WUDFx02000.dll', 'WUDFx.dll', 'WUDFHost.exe'
$roots = "$env:windir\System32\drivers", "$env:windir\System32\drivers\UMDF", "$env:windir\System32"
foreach ($n in $names) {
  $hit = $null
  foreach ($r in $roots) { $p = Join-Path $r $n; if (Test-Path $p) { $hit = $p; break } }
  if (-not $hit) {
    $hit = Get-ChildItem "$env:windir\System32\DriverStore\FileRepository" -Recurse -Filter $n -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
  }
  if ($hit) {
    $v = (Get-Item $hit).VersionInfo
    Write-Output ("{0}: version={1} path={2}" -f $n, $v.FileVersion, $hit)
  } else { Write-Output "${n}: not present" }
}

Section 'HidOverGatt driver: referenced module names (ASCII strings ending in .dll/.sys inside the binary)'
$hog = Get-ChildItem "$env:windir\System32\drivers\UMDF", "$env:windir\System32\DriverStore\FileRepository" -Recurse -Filter 'Microsoft.Bluetooth.Profiles.HidOverGatt.dll' -ErrorAction SilentlyContinue | Select-Object -First 1
if ($hog) {
  $bytes = [IO.File]::ReadAllBytes($hog.FullName)
  $text = [Text.Encoding]::GetEncoding(28591).GetString($bytes)
  [regex]::Matches($text, '[A-Za-z0-9_\-\.]{2,60}\.(dll|sys)', 'IgnoreCase') | ForEach-Object { $_.Value.ToLowerInvariant() } | Sort-Object -Unique | ForEach-Object { "module| $_" }
  $wide = [Text.Encoding]::Unicode.GetString($bytes)
  [regex]::Matches($wide, 'Wdf[A-Za-z0-9_]{3,40}|Umdf[A-Za-z0-9_]{3,40}') | ForEach-Object { $_.Value } | Sort-Object -Unique | Select-Object -First 40 | ForEach-Object { "wide| $_" }
} else { Write-Output 'HidOverGatt driver binary not present on this image' }

Section 'keyboard-class devices present'
Get-PnpDevice -Class Keyboard -ErrorAction SilentlyContinue | ForEach-Object { "kbd| status={0} name={1} id={2}" -f $_.Status, $_.FriendlyName, $_.InstanceId }
Get-PnpDevice -Class HIDClass -ErrorAction SilentlyContinue | Select-Object -First 30 | ForEach-Object { "hid| status={0} name={1} id={2}" -f $_.Status, $_.FriendlyName, $_.InstanceId }

Section 'wdk / driver build tools on this image'
Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\Include' -Directory -ErrorAction SilentlyContinue | ForEach-Object {
  "kit| {0} um={1} wdf_umdf={2} km={3}" -f $_.Name, (Test-Path (Join-Path $_.FullName 'um')), (Test-Path (Join-Path $_.FullName 'wdf\umdf')), (Test-Path (Join-Path $_.FullName 'km'))
}
Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\Include\wdf\umdf' -Directory -ErrorAction SilentlyContinue | ForEach-Object { "umdf_headers| $($_.Name)" }
Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\Lib\wdf\umdf\x64' -Directory -ErrorAction SilentlyContinue | ForEach-Object { "umdf_libs| $($_.Name)" }
Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Recurse -Include 'inf2cat.exe', 'stampinf.exe', 'signtool.exe', 'devcon.exe' -ErrorAction SilentlyContinue | Select-Object -First 12 | ForEach-Object { "tool| $($_.FullName)" }

# Native tools above (query, bcdedit) may leave a non-zero exit code; this script only reports.
exit 0
