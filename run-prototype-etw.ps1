$ErrorActionPreference = 'Stop'
$exe = 'D:\SayAll\src\GetSayAll\remote-mic-app-windows\target\debug\sayall-windows-app.exe'
if (-not (Test-Path $exe)) { throw "debug exe not found: $exe" }
$running = @(Get-Process sayall-windows-app -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path -ne $exe })
if ($running.Count -gt 0) {
    Write-Host 'The installed SayAll is still running. Exit it from the tray first, then rerun this script.'
    $running | Select-Object Id, Path | Format-Table -AutoSize
    exit 1
}
$env:SAYALL_RC003_ETW = 'service'
$env:SAYALL_RC003_ETW_ORDINARY = '1'
Start-Process -FilePath $exe -WorkingDirectory (Split-Path -Parent $exe)
Write-Host 'Prototype started with SAYALL_RC003_ETW=service and SAYALL_RC003_ETW_ORDINARY=1.'
Write-Host 'Wait for the app/ETW to settle, then change the RC003 keyboard child to HID-compliant device.'
