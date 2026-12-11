param(
    [Parameter(Mandatory = $true)][string]$SourceDir,
    [switch]$VerifyKernelSignature,
    [string]$SignTool = ""
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$payloadHashes = @{
    "HIDMaestro.Core.dll" = "9A2E32CCC4CC186098C47073E10396003B6A12DBD479ACC351D9576F568135A8"
    "licenses\LICENSE" = "FBA8DB4FFF568AC6A91E4C3100D1BE32D83DAE713D924EECB291182FFC11D885"
    "licenses\THIRD-PARTY-NOTICES.txt" = "B9EB2BF5DB5E1AF8CF2BBBE97CEB9F590F28AFDB2E306BEC30635219AAC8BE3D"
}
foreach ($name in $payloadHashes.Keys) {
    $path = Join-Path $SourceDir $name
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing pinned payload: $name" }
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $payloadHashes[$name]) {
        throw "Pinned HIDMaestro 2.3.0 payload mismatch: $name"
    }
}
$driverHashes = @{
    "usbip2_ude.inf" = "1AE9E8DC497929DE1A6BE1291AE1DCA6A19E7FD6C0351E8C266F65DD91F15073"
    "usbip2_ude.sys" = "ABD4FC43DCE40E027E4ACC884CBFE92433E026206F6565C5EE5284A39441169A"
    "usbip2_ude.cat" = "84DD6CC5985857ADF1514A9EE202210FF3EE1384C9BE40FD49D6810E23E25F3A"
}
$assembly = [AppDomain]::CurrentDomain.ReflectionOnlyGetAssemblies() | Where-Object { $_.GetName().Name -eq "HIDMaestro.Core" } | Select-Object -First 1
if (-not $assembly) { $assembly = [Reflection.Assembly]::ReflectionOnlyLoad([IO.File]::ReadAllBytes((Join-Path $SourceDir "HIDMaestro.Core.dll"))) }
$directory = Join-Path $env:TEMP ("sayall-driver-verification-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $directory | Out-Null
foreach ($name in $driverHashes.Keys) {
    $stream = $assembly.GetManifestResourceStream("HIDMaestro.Usbip.x64.$name")
    if ($null -eq $stream) { throw "Missing x64 USB/IP driver resource: $name" }
    $file = [IO.File]::Create((Join-Path $directory $name))
    try { $stream.CopyTo($file) } finally { $file.Dispose(); $stream.Dispose() }
    if ((Get-FileHash -LiteralPath (Join-Path $directory $name) -Algorithm SHA256).Hash -ne $driverHashes[$name]) {
        throw "Pinned USB/IP 0.9.8.1 driver mismatch: $name"
    }
}
$catalog = Join-Path $directory "usbip2_ude.cat"
$signature = Get-AuthenticodeSignature -LiteralPath $catalog
if ($signature.Status -ne "Valid" -or $signature.SignerCertificate.Subject -ne "CN=Microsoft Windows Hardware Compatibility Publisher, O=Microsoft Corporation, L=Redmond, S=Washington, C=US") {
    throw "USB/IP catalog does not have a valid Microsoft hardware publisher signature"
}
if ($VerifyKernelSignature) {
    if (-not $SignTool) {
        $candidates = @(Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" | Sort-Object FullName -Descending)
        if (-not $candidates.Count) { throw "Windows SDK signtool is required for kernel-policy verification" }
        $SignTool = $candidates[0].FullName
    }
    foreach ($name in @("usbip2_ude.sys", "usbip2_ude.inf")) {
        & $SignTool verify /kp /c $catalog (Join-Path $directory $name) | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Kernel-policy verification failed: $name" }
    }
}
Write-Host "[driver] PASS HIDMaestro=2.3.0 usbip=0.9.8.1 arch=x64 pinned=true microsoft_catalog=valid kernel_policy=$([bool]$VerifyKernelSignature)"
