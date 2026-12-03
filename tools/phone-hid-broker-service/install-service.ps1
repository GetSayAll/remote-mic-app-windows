# Install / upgrade / uninstall the internal phone-voice executor service (M2 form).
#
# One-time automation for the internal test tool (see Testing/WindowsPhoneDoubao.md):
#   - deploys the published service shim + broker to Program Files;
#   - provisions the 32-byte relay token under ProgramData with a SYSTEM/Administrators-
#     only ACL (token placement);
#   - registers the SYSTEM service with `--relay auto`, so it discovers the medium-
#     integrity holder pipe at start and reconnects after holder restarts;
#   - `-Upgrade` is the same path with the service already present (stop -> replace ->
#     start); rollback = re-run with an older -SourceDir.
#
# Usage (elevated):
#   install-service.ps1                # publish + install, or upgrade if present
#   install-service.ps1 -SourceDir <dir-with-service-and-broker-files>
#   install-service.ps1 -Uninstall [-PurgeData]
#   install-service.ps1 -Status
param(
    [string]$SourceDir = "",
    [string]$DotnetExe = "dotnet",
    [switch]$Uninstall,
    [switch]$PurgeData,
    [switch]$Status
)
$ErrorActionPreference = "Stop"
$serviceName = "SayAllPhoneVoiceTestSvc"
$installDir = Join-Path $env:ProgramFiles "SayAllPhoneVoiceTest"
$dataDir = Join-Path $env:ProgramData "SayAllPhoneVoiceTest"
$tokenPath = Join-Path $dataDir "relay.token"
$logPath = Join-Path $dataDir "service.log"
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

function Assert-Admin {
    $principal = New-Object Security.Principal.WindowsPrincipal(
        [Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw "Run this script from an elevated PowerShell."
    }
}

function Get-SayAllService {
    Get-Service -Name $serviceName -ErrorAction SilentlyContinue
}

function Stop-SayAllService {
    $svc = Get-SayAllService
    if ($svc -and $svc.Status -ne "Stopped") {
        Write-Host "[svc] stopping $serviceName"
        Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
        $deadline = (Get-Date).AddSeconds(20)
        while ((Get-SayAllService).Status -ne "Stopped" -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
    }
}

function Remove-SayAllService {
    Stop-SayAllService
    if (Get-SayAllService) {
        Write-Host "[svc] deleting $serviceName"
        & sc.exe delete $serviceName | Out-Null
        $deadline = (Get-Date).AddSeconds(20)
        while ((Get-SayAllService) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
    }
}

function Publish-DeploySource {
    $stage = Join-Path $env:TEMP "sayall-svc-deploy"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    $brokerOut = Join-Path $stage "broker"
    $serviceOut = Join-Path $stage "service"
    Write-Host "[build] publishing broker + service (self-contained win-x64)"
    & $DotnetExe publish (Join-Path $repoRoot "tools\phone-hid-broker") -c Release --self-contained true -r win-x64 -o $brokerOut | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "dotnet publish (broker) failed" }
    & $DotnetExe publish (Join-Path $repoRoot "tools\phone-hid-broker-service") -c Release --self-contained true -r win-x64 -o $serviceOut | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "dotnet publish (service) failed" }
    Copy-Item (Join-Path $brokerOut "*") $serviceOut -Recurse -Force
    return $serviceOut
}

function New-RelayToken {
    New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
    if (-not (Test-Path $tokenPath)) {
        Write-Host "[token] provisioning $tokenPath"
        $bytes = New-Object byte[] 32
        $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
        $rng.GetBytes($bytes)
        $hex = ([BitConverter]::ToString($bytes) -replace "-", "").ToLowerInvariant()
        [IO.File]::WriteAllText($tokenPath, $hex, [Text.Encoding]::ASCII)
    } else {
        Write-Host "[token] keeping existing $tokenPath"
    }
    # The token must stay readable by the desktop user: the medium-integrity holder
    # verifies the executor's hello with it. Writes stay with SYSTEM/Administrators.
    $desktopUser = "$env:USERDOMAIN\$env:USERNAME"
    $acl = Get-Acl -LiteralPath $tokenPath
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($rule in @($acl.Access)) { $acl.RemoveAccessRule($rule) | Out-Null }
    $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule(
        "SYSTEM", "FullControl", "Allow")))
    $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule(
        "BUILTIN\Administrators", "FullControl", "Allow")))
    $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule(
        $desktopUser, "Read", "Allow")))
    Set-Acl -LiteralPath $tokenPath -AclObject $acl
}

function Install-Service {
    Assert-Admin
    if (-not $SourceDir) { $SourceDir = Publish-DeploySource }
    if (-not (Test-Path (Join-Path $SourceDir "phone-hid-broker-service.exe"))) {
        throw "SourceDir has no phone-hid-broker-service.exe: $SourceDir"
    }
    if (-not (Test-Path (Join-Path $SourceDir "PhoneHidBroker.exe"))) {
        throw "SourceDir has no PhoneHidBroker.exe (deploy broker publish beside the service): $SourceDir"
    }

    Remove-SayAllService
    Write-Host "[deploy] copying to $installDir"
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    Copy-Item (Join-Path $SourceDir "*") $installDir -Recurse -Force

    New-RelayToken

    $binPath = '"' + (Join-Path $installDir "phone-hid-broker-service.exe") + '" --relay auto' +
        ' --token-file "' + $tokenPath + '" --log-file "' + $logPath + '" --service'
    Write-Host "[svc] registering $serviceName"
    New-Service -Name $serviceName -BinaryPathName $binPath -StartupType Automatic `
        -DisplayName "SayAll Phone Voice Test (internal)" | Out-Null
    Write-Host "[svc] starting"
    Start-Service -Name $serviceName
    Start-Sleep -Seconds 2
    $svc = Get-SayAllService
    Write-Host ("[svc] " + $serviceName + " = " + $svc.Status)
    if (Test-Path $logPath) { Get-Content -LiteralPath $logPath -Tail 5 }
    if ($svc.Status -ne "Running") { throw "service did not reach Running" }
}

function Uninstall-Service {
    Assert-Admin
    Remove-SayAllService
    Write-Host "[svc] $serviceName removed"
    if ($PurgeData) {
        foreach ($p in @($dataDir, $installDir)) {
            if (Test-Path $p) { Write-Host "[purge] $p"; Remove-Item -Recurse -Force $p -ErrorAction SilentlyContinue }
        }
    } else {
        Write-Host "[keep] $dataDir and $installDir left in place (use -PurgeData to remove)"
    }
}

if ($Status) {
    $svc = Get-SayAllService
    if (-not $svc) { Write-Host "$serviceName not installed" }
    else { Write-Host ("$serviceName = " + $svc.Status) }
    if (Test-Path $logPath) { Get-Content -LiteralPath $logPath -Tail 8 }
    return
}
if ($Uninstall) { Uninstall-Service; return }
Install-Service
