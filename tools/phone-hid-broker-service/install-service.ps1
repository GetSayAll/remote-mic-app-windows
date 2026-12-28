param(
    [string]$SourceDir = "",
    [string]$DotnetExe = "dotnet",
    [switch]$Uninstall,
    [switch]$PurgeData,
    [switch]$Status,
    [switch]$VerifyOnly,
    # Executable allowed to own the relay pipe (holder/app side). The executor refuses
    # to attach to any other process; the path+hash pair is written to relay.allow.
    [string]$RelayServerAllow = "",
    # Test-only: skip the USB/IP driver ensure step (fixtures have no driver payload).
    [switch]$SkipDriverCheck,
    # Test-only: fail right after activation to exercise the rollback path; the
    # real-machine matrix asserts the previous service registration is restored.
    [switch]$TestForceActivationFailure,
    # Optional service directory. The installer passes "$INSTDIR\service" when the
    # app is installed outside the default Program Files location, so the service
    # follows the user's chosen drive (2026-12-14). Empty keeps the legacy
    # "<Program Files>\SayAllService" location for every existing installation.
    [string]$ServiceDir = ""
)
$ErrorActionPreference = "Stop"
# 2026-12-09: service identity no longer "phone only" (voice + ETW capture + D2).
$serviceName = "SayAllService"
$legacyServiceName = "SayAllPhoneVoiceTestSvc"
# Host environments can be incomplete: in the NSIS installer's child PowerShell,
# ProgramW6432 may exist while ProgramFiles is WOW64-redirected to
# "C:\Program Files (x86)" (2026-12-04 real machine). Keep the service directory
# pinned to the non-localized 64-bit "C:\Program Files". NOTE: comments in this
# file must stay ASCII - PowerShell 5.1 reads BOM-less files as ANSI and
# multi-byte comment bytes can swallow the following line break (2026-12-04).
$programFilesRoot = $env:ProgramW6432
if (-not $programFilesRoot) { $programFilesRoot = $env:ProgramFiles }
if (-not $programFilesRoot) { $programFilesRoot = "C:\Program Files" }
$installDir = Join-Path $programFilesRoot "SayAllService"
$defaultInstallDir = $installDir
# NOTE: the parameter must NOT be named InstallDir: PowerShell variables are
# case-insensitive, so it would alias the $installDir default assigned above
# and be overwritten before use (2026-12-14, found by real-machine matrix).
if ($ServiceDir) {
    if (-not [IO.Path]::IsPathRooted($ServiceDir)) { throw "ServiceDir must be an absolute path: $ServiceDir" }
    $installDir = [IO.Path]::GetFullPath($ServiceDir).TrimEnd('\')
}
$dataDir = Join-Path $env:ProgramData "SayAllService"
$legacyInstallDir = Join-Path $programFilesRoot "SayAllPhoneVoiceTest"
$legacyDataDir = Join-Path $env:ProgramData "SayAllPhoneVoiceTest"
Write-Host ("[env] ProgramFiles={0} ProgramW6432={1} ProgramData={2} installDir={3} default_install_dir={4}" -f $env:ProgramFiles, $env:ProgramW6432, $env:ProgramData, $installDir, $defaultInstallDir)
$tokenPath = Join-Path $dataDir "relay.token"
$logPath = Join-Path $dataDir "service.log"
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
# Set while a deployment moves the service to a new directory; the old payload
# keeps serving until the new service is confirmed running (2026-12-14).
$script:PreviousServiceDir = $null
# Set while a staged payload directory exists and is not yet moved into place;
# the top-level catch removes it so a failed run never leaves ~150 MB behind.
$script:StagedLeftover = $null
# 2026-12-13: the installer's nsExec capture keeps only the first ~1 KB, so a
# crashed child lost its stack. This script keeps its own step log on disk.
$scriptLogPath = Join-Path $dataDir "install-service.log"
$script:Step = "init"
function Write-StepLog([string]$line) {
    try {
        $dir = Split-Path -Parent $scriptLogPath
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        $entry = (Get-Date).ToUniversalTime().ToString("o") + " " + $line + "`r`n"
        [IO.File]::AppendAllText($scriptLogPath, $entry, (New-Object Text.UTF8Encoding($false)))
    } catch { }
}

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
    try {
        if ($svc -and $svc.Status -ne "Stopped") {
            Write-Host "[svc] stopping $serviceName"
            if ($svc.Status -ne "StopPending") { $svc.Stop() }
            $svc.WaitForStatus([ServiceProcess.ServiceControllerStatus]::Stopped, [TimeSpan]::FromSeconds(30))
        }
    } finally { if ($svc) { $svc.Dispose() } }
    # Variable-presence guards keep the isolated fixtures working: they load
    # function definitions only (StrictMode) and never run the script top level.
    $previousDir = $null
    if (Test-Path -Path variable:script:PreviousServiceDir) { $previousDir = $script:PreviousServiceDir }
    $executorDirs = @($installDir)
    if ($previousDir -and $previousDir -ne $installDir) {
        $executorDirs += $previousDir
    }
    $remaining = @(Get-CimInstance Win32_Process -Filter "Name='PhoneHidBroker.exe'" |
        Where-Object {
            $dir = if ($_.ExecutablePath) { Split-Path -Parent $_.ExecutablePath } else { "" }
            $executorDirs -contains $dir
        })
    if ($remaining.Count) { throw "Executor remains alive after service stop; payload not replaced" }
}

function Start-SayAllService {
    $offset = if (Test-Path -LiteralPath $logPath) { (Get-Item -LiteralPath $logPath).Length } else { 0 }
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    $svc = Get-SayAllService
    try { $svc.Start() }
    catch { throw "Executor service failed to start: $($_.Exception.Message)" }
    finally { if ($svc) { $svc.Dispose() } }
    do {
        $svc = Get-SayAllService
        try {
            $appended = ""
            if (Test-Path -LiteralPath $logPath) {
                $stream = [IO.File]::Open($logPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
                $reader = New-Object IO.StreamReader($stream)
                try {
                    $null = $stream.Seek($offset, [IO.SeekOrigin]::Begin)
                    $appended = $reader.ReadToEnd()
                } finally { $reader.Dispose() }
            }
            # 2026-12-19: the broker child can crash immediately while the SCM host is
            # still rolling through its Stop() teardown (observed ~20s in the field).
            # Fail on the appended broker=stopped line instead of waiting out the
            # whole timeout; include the stage/native_error tokens for install.log.
            # Checked before the ready line: a broker that reaches ready and then
            # crashes inside the same 200ms poll window must still fail this attempt.
            $brokerStopped = [regex]::Match($appended, '(?m)^broker=stopped[^\r\n]*')
            if ($brokerStopped.Success) {
                throw ("Executor service stopped during startup: " + $brokerStopped.Value)
            }
            if ($svc -and $svc.Status -eq "Running" -and $appended -match "session-lock watchers=ready") {
                Write-Host "[svc] running executor_initialized=true"
                return
            }
            if (-not $svc -or $svc.Status -eq "Stopped" -or $svc.Status -eq "StopPending") {
                throw "Executor service stopped during startup"
            }
        } finally { if ($svc) { $svc.Dispose() } }
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Executor did not initialize within 20 seconds"
}

function Start-SayAllServiceWithRetry {
    # Bounded retry for transient startup failures (2026-12-19 field: a fresh
    # upgrade on a hiberbooted machine failed once, then the same deploy
    # succeeded after a full restart). One cleanup + retry inside the same
    # install run; persistent failures still surface after the second attempt.
    param([int]$Attempts = 2)
    if ($Attempts -lt 1) { $Attempts = 1 }
    for ($attempt = 1; $attempt -le $Attempts; $attempt++) {
        try {
            Start-SayAllService
            Write-StepLog ("service_start attempt={0} result=ok" -f $attempt)
            if ($attempt -gt 1) {
                Write-Host ("[svc] executor initialized after retry attempt={0}" -f $attempt)
            }
            return
        } catch {
            $message = $_.Exception.Message
            Write-StepLog ("service_start attempt={0} failed error={1}" -f $attempt, $message)
            Write-Host ("[svc] start attempt={0} failed: {1}" -f $attempt, $message)
            if ($attempt -ge $Attempts) { throw }
            try {
                Stop-SayAllService
            } catch {
                $cleanup = $_.Exception.Message
                Write-StepLog ("service_start retry_cleanup_failed error={0}" -f $cleanup)
                throw ("Executor start failed ({0}); retry cleanup failed: {1}" -f $message, $cleanup)
            }
        }
    }
}

function Remove-SayAllService {
    Stop-SayAllService
    $svc = Get-SayAllService
    if ($svc) {
        $svc.Dispose()
        Write-Host "[svc] deleting $serviceName"
        & sc.exe delete $serviceName | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "Service deletion failed" }
        $deadline = [DateTime]::UtcNow.AddSeconds(20)
        do {
            $remaining = Get-SayAllService
            if (-not $remaining) { return }
            $remaining.Dispose()
            Start-Sleep -Milliseconds 200
        } while ([DateTime]::UtcNow -lt $deadline)
        throw "Service deletion did not finish within 20 seconds"
    }
}

# 2026-12-09 rename migration: old "SayAllPhoneVoiceTest" service/dirs -> SayAllService.
function Remove-LegacyServiceRegistration {
    $legacy = Get-Service -Name $legacyServiceName -ErrorAction SilentlyContinue
    if (-not $legacy) { return }
    Write-Host "[legacy] stopping $legacyServiceName"
    try {
        if ($legacy.Status -ne "Stopped") {
            if ($legacy.Status -ne "StopPending") { $legacy.Stop() }
            $legacy.WaitForStatus([ServiceProcess.ServiceControllerStatus]::Stopped, [TimeSpan]::FromSeconds(40))
        }
    } finally {
        $legacy.Dispose()
    }
    Write-Host "[legacy] deleting $legacyServiceName"
    & sc.exe delete $legacyServiceName | Out-Host
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    while ([DateTime]::UtcNow -lt $deadline) {
        if (-not (Get-Service -Name $legacyServiceName -ErrorAction SilentlyContinue)) { return }
        Start-Sleep -Milliseconds 300
    }
    throw "Legacy service deletion did not finish"
}

function Remove-LegacyInstallDir {
    if (Test-Path -LiteralPath $legacyInstallDir) {
        Write-Host "[legacy] removing $legacyInstallDir"
        Remove-Item -LiteralPath $legacyInstallDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Migrate-LegacyData {
    if (-not (Test-Path -LiteralPath $legacyDataDir)) { return }
    $hadLegacyToken = Test-Path -LiteralPath (Join-Path $legacyDataDir "relay.token")
    $moved = $false
    if (-not (Test-Path -LiteralPath $dataDir)) {
        Write-Host "[legacy] moving data dir to $dataDir"
        try {
            Move-Item -LiteralPath $legacyDataDir -Destination $dataDir -ErrorAction Stop
            $moved = $true
        } catch {
            Write-Host ("[legacy] move failed (" + $_.Exception.Message + "); copying required files")
        }
    }
    if (-not $moved) {
        # New dir already exists (or move failed): carry over the files a fresh service needs.
        New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
        foreach ($name in @("relay.token", "relay.allow", "d2.state", "etw-reboot-pending")) {
            $source = Join-Path $legacyDataDir $name
            $target = Join-Path $dataDir $name
            if ((Test-Path -LiteralPath $source) -and -not (Test-Path -LiteralPath $target)) {
                Copy-Item -LiteralPath $source -Destination $target -Force -ErrorAction SilentlyContinue
            }
        }
    }
    # Pre-rename app builds still read the legacy token path; keep a copy of the
    # canonical token there so an older app (or a dev build left running) keeps
    # authenticating against the renamed service. Remove once supported app
    # versions all read the SayAllService path.
    if ($hadLegacyToken) {
        $canonical = Join-Path $dataDir "relay.token"
        if (Test-Path -LiteralPath $canonical) {
            New-Item -ItemType Directory -Force -Path $legacyDataDir | Out-Null
            Copy-Item -LiteralPath $canonical -Destination (Join-Path $legacyDataDir "relay.token") -Force
            Write-Host "[legacy] kept token compatibility copy at $legacyDataDir"
        }
    }
}

function Publish-DeploySource {
    $stage = Join-Path $env:TEMP ("sayall-svc-deploy-" + [Guid]::NewGuid().ToString("N"))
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

function Assert-DirectoryProtected([string]$Path) {
    # Service-binary protection (2026-12-04): non-administrators must not be able to
    # replace binaries in the application directory, otherwise they could swap the
    # SYSTEM executor payload. Fail on any Allow rule that grants write-family access
    # to a principal other than the exempt administrative identities.
    $exempt = @(
        "S-1-5-18",                                          # SYSTEM
        "S-1-5-32-544",                                      # BUILTIN\Administrators
        "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464", # TrustedInstaller
        "S-1-3-0",                                           # CREATOR OWNER (inherit-only; harmless without a create grant)
        "S-1-3-4"                                            # OWNER RIGHTS
    )
    $acl = Get-Acl -LiteralPath $Path
    foreach ($rule in $acl.Access) {
        if ($rule.AccessControlType -ne "Allow") { continue }
        $sid = $null
        try { $sid = $rule.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value } catch { $sid = $null }
        if ($sid -and ($exempt -contains $sid)) { continue }
        $rights = $rule.FileSystemRights
        # Exact write-family mask: WriteData|AppendData|
        # DeleteSubdirectoriesAndFiles|Delete|ChangePermissions|TakeOwnership. Matching whole
        # composite rights like Modify with -band would wrongly hit shared READ bits.
        # Metadata-only bits are NOT part of the mask: WriteAttributes (0x100) and
        # WriteExtendedAttributes (0x10) cannot create, replace or delete payload files.
        # A 2026-12-26 customer folder carried ALL APPLICATION PACKAGES with mask 0x20019
        # (ReadData|ReadExtendedAttributes|WriteExtendedAttributes|ReadPermissions) and
        # that harmless ACE blocked every service deployment.
        $writeMask = 0x2 -bor 0x4 -bor 0x40 -bor 0x10000 -bor 0x40000 -bor 0x80000
        $maskValue = [int]$rights
        if (($maskValue -band $writeMask) -ne 0) {
            throw ("Application directory is writable by non-administrators: {0} ({1} {2} mask=0x{3:x8})" -f $Path, $rule.IdentityReference, $rights, $maskValue)
        }
    }
}

function Protect-ServiceDirectory([string]$Path) {
    # Same ACL shape as the data directory: SYSTEM + Administrators full control,
    # built-in Users read-only, inheritance disabled. A service directory under a
    # user-chosen install folder must not rely on inherited rights (2026-12-14).
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($sid in @("S-1-5-18", "S-1-5-32-544")) {
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
            [Security.Principal.SecurityIdentifier]::new($sid), "FullControl", "ContainerInherit,ObjectInherit", "None", "Allow"))
    }
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        [Security.Principal.SecurityIdentifier]::new("S-1-5-32-545"), "ReadAndExecute", "ContainerInherit,ObjectInherit", "None", "Allow"))
    Set-Acl -LiteralPath $Path -AclObject $acl
}

function Initialize-ServiceDirectory([string]$Path) {
    # Validates the service location before anything is deployed: absolute path,
    # a real subdirectory (not a drive root), a fixed local drive (network and
    # removable volumes are unavailable at boot), no reparse points, and either
    # a protected existing directory or a parent that exists (a fresh directory
    # is created by the stage rename and protected from the staged ACL).
    $parent = Split-Path -Parent $Path
    $root = [IO.Path]::GetPathRoot($Path)
    if (-not $parent -or -not $root) { throw "Service directory must be an absolute path: $Path" }
    if ($parent.TrimEnd('\') -eq $root.TrimEnd('\')) { throw "Service directory must not be a drive root: $Path" }
    try { $drive = [IO.DriveInfo]::new($root) }
    catch { throw "Service directory must be on a fixed local drive: $Path" }
    if ($drive.DriveType -ne [IO.DriveType]::Fixed) {
        throw "Service directory must be on a fixed local drive: $Path"
    }
    if (-not (Test-Path -LiteralPath $parent -PathType Container)) { throw "Service directory parent is missing: $parent" }
    Assert-NoReparsePoint $parent
    if (Test-Path -LiteralPath $Path) {
        Assert-NoReparsePoint $Path
        Assert-DirectoryProtected $Path
    }
}

function Remove-PreviousServiceDirectory([string]$Path) {
    # Best effort only, and only for directories that look like ours: the new
    # service is already running, so a locked leftover must never fail the
    # deployment (it is reported for the next log pull instead).
    if (-not $Path -or $Path -eq $installDir) { return }
    $leaf = Split-Path -Leaf $Path
    if (@("SayAllService", "service") -notcontains $leaf) {
        Write-Warning ("[deploy] previous service directory left in place: " + $Path)
        return
    }
    if (-not (Test-Path -LiteralPath $Path)) { return }
    try {
        Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction Stop
        Write-Host "[deploy] previous service directory removed"
    } catch {
        Write-Warning ("[deploy] previous service directory cleanup incomplete: " + $_.Exception.Message)
    }
}

function Assert-NoReparsePoint([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    while ($item) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse points are not allowed in deployment paths" }
        $item = if ($item -is [IO.DirectoryInfo]) { $item.Parent } else { $item.Directory }
    }
}

function Assert-DeploySource([string]$Path) {
    Assert-NoReparsePoint $Path
    foreach ($item in Get-ChildItem -LiteralPath $Path -Force -Recurse) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse points are not allowed in the payload" }
    }
    foreach ($name in @(
        "PhoneHidBroker.exe", "PhoneHidBroker.dll", "PhoneHidBroker.deps.json", "PhoneHidBroker.runtimeconfig.json",
        "phone-hid-broker-service.exe", "phone-hid-broker-service.dll", "phone-hid-broker-service.deps.json",
        "phone-hid-broker-service.runtimeconfig.json", "HIDMaestro.Core.dll", "coreclr.dll", "hostfxr.dll",
        "hostpolicy.dll", "System.Private.CoreLib.dll", "profiles\keyboard.json", "licenses\LICENSE", "licenses\THIRD-PARTY-NOTICES.txt"
    )) {
        if (-not (Test-Path -LiteralPath (Join-Path $Path $name) -PathType Leaf)) { throw "Missing deployment file: $name" }
    }
    # RC003 ETW collector (Phase 2): the packaging script always bundles it;
    # older payloads only warn (the shim tolerates it; phone voice is unaffected).
    if (-not (Test-Path -LiteralPath (Join-Path $Path "sayall-bth-etw-collector.exe") -PathType Leaf)) {
        Write-Warning "payload has no sayall-bth-etw-collector.exe; RC003 ETW capture stays unavailable"
    }
    foreach ($name in @("PhoneHidBroker", "phone-hid-broker-service")) {
        $deps = Get-Content -LiteralPath (Join-Path $Path "$name.deps.json") -Raw | ConvertFrom-Json
        if ($deps.runtimeTarget.name -notmatch "/win-x64$") { throw "Expected self-contained win-x64 payload: $name" }
        foreach ($library in $deps.targets.PSObject.Properties[$deps.runtimeTarget.name].Value.PSObject.Properties) {
            foreach ($section in @("runtime", "native", "resources")) {
                $assets = $library.Value.PSObject.Properties[$section]
                if (-not $assets) { continue }
                foreach ($asset in $assets.Value.PSObject.Properties) {
                    $relative = Split-Path $asset.Name -Leaf
                    if ($relative -eq "_._") { continue }
                    if ($section -eq "resources") { $relative = Join-Path $asset.Value.locale $relative }
                    if (-not (Test-Path -LiteralPath (Join-Path $Path $relative) -PathType Leaf)) { throw "Missing runtime dependency: $relative" }
                }
            }
        }
    }
    & (Join-Path $PSScriptRoot "verify-driver-package.ps1") -SourceDir $Path
}

function New-RelayToken {
    if (Test-Path -LiteralPath $tokenPath) {
        Assert-NoReparsePoint $tokenPath
        $raw = [IO.File]::ReadAllBytes($tokenPath)
        if ($raw.Length -ne 32 -and [Text.Encoding]::ASCII.GetString($raw).Trim() -notmatch "\A[0-9a-fA-F]{64}\z") {
            throw "Existing relay token is invalid; it was not replaced"
        }
        Write-Host "[token] preserving existing content and ACL"
        return
    }
    New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
    Assert-NoReparsePoint $dataDir
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($sid in @("S-1-5-18", "S-1-5-32-544")) {
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
            [Security.Principal.SecurityIdentifier]::new($sid), "FullControl", "ContainerInherit,ObjectInherit", "None", "Allow"))
    }
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        [Security.Principal.WindowsIdentity]::GetCurrent().User, "ReadAndExecute", "ContainerInherit,ObjectInherit", "None", "Allow"))
    Set-Acl -LiteralPath $dataDir -AclObject $acl
    $bytes = New-Object byte[] 32
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
    $hex = ([BitConverter]::ToString($bytes) -replace "-", "").ToLowerInvariant()
    [IO.File]::WriteAllText($tokenPath, $hex, [Text.Encoding]::ASCII)
    Write-Host "[token] provisioned"
}

function Get-CommandExe([string]$CommandLine) {
    $text = $CommandLine.Trim()
    if ($text.StartsWith('"')) {
        $end = $text.IndexOf('"', 1)
        if ($end -gt 1) { return $text.Substring(1, $end - 1) }
    }
    return ($text -split '\s+')[0]
}

function Resolve-ServiceRegistration([string]$ExpectedPath) {
    # Returns $null when the existing registration already matches (or is gone
    # after an in-place re-register), a migration plan when only the service
    # directory moved, and throws for anything that is not ours.
    $registration = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
    if (-not $registration) { return $null }
    # Upgrade path: the previous uninstaller (maintenance uninstall and upgrade
    # share PREUNINSTALL) may have just marked the service for deletion; SCM keeps
    # returning a row with an empty StartName and State=StopPending until every
    # handle closes. Wait for it to vanish before judging a mismatch (2026-12-04).
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while ($registration -and (-not $registration.StartName -or $registration.State -eq "StopPending") -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 300
        $registration = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
    }
    if (-not $registration) { return $null }
    if ($registration.PathName -eq $ExpectedPath -and $registration.StartName -eq "LocalSystem") { return $null }
    # Same binary but changed service flags (e.g. a new --d2-guard argument):
    # treat as an upgrade, re-register instead of failing the install. Never
    # replace a registration that points at a different executable or account.
    $sameExe = $registration.StartName -eq "LocalSystem" -and
        ((Get-CommandExe $registration.PathName) -ieq (Get-CommandExe $ExpectedPath))
    if ($sameExe) {
        Write-Host "[svc] service flags changed; re-registering"
        Remove-SayAllService
        return $null
    }
    # The service directory moved (the installer now follows the app's drive, or
    # the app itself moved). Only our own broker is eligible: LocalSystem and the
    # well-known executable file name. Everything else stays fail-closed.
    $oldExe = Get-CommandExe $registration.PathName
    $oldLeaf = if ($oldExe) { Split-Path -Leaf $oldExe } else { "" }
    if ($registration.StartName -eq "LocalSystem" -and $oldLeaf -ieq "phone-hid-broker-service.exe") {
        Write-Host ("[svc] service directory moved; migrating from " + (Split-Path -Parent $oldExe))
        return [pscustomobject]@{
            PathName   = $registration.PathName
            Directory  = Split-Path -Parent $oldExe
            WasRunning = ($registration.State -ne "Stopped")
        }
    }
    throw "Existing service registration differs; no changes made"
}

function Invoke-DriverEnsure([string]$ExecutorExe) {
    # Headless ensure through the deployed broker: idempotent (the SDK skips an
    # already-current install under a machine-wide lock) and reports what it did.
    # 2026-12-13 field: on one Windows 10 machine the broker died with a CLR
    # "Fatal error." and the call operator kept only that first stderr line.
    # Redirect both streams to files and log them so the crash detail survives.
    $script:Step = "driver"
    $outFile = Join-Path $dataDir "driver-install.out.txt"
    $errFile = Join-Path $dataDir "driver-install.err.txt"
    Write-StepLog "driver_ensure start"
    $code = 1
    # A crash can leave the host-controller devnode registered with no driver;
    # HIDMaestro finishes such an interrupted install on the next run, so one
    # bounded retry is safe and may recover without a reboot (2026-12-13).
    $combined = ""
    for ($attempt = 1; $attempt -le 2; $attempt++) {
        Write-StepLog ("driver_ensure attempt=" + $attempt)
        try {
            $proc = Start-Process -FilePath $ExecutorExe -ArgumentList "--install-driver" -NoNewWindow -Wait -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
            $code = $proc.ExitCode
        } catch {
            Write-StepLog ("driver_ensure launch_failed error=" + $_.Exception.Message)
            throw ("USB/IP driver ensure failed to start: " + $_.Exception.Message)
        }
        # Persist each attempt's output immediately: the second run overwrites the
        # redirected files, so the first crash stack must already be in the log.
        $stdout = if (Test-Path -LiteralPath $outFile) { [IO.File]::ReadAllText($outFile) } else { "" }
        $stderr = if (Test-Path -LiteralPath $errFile) { [IO.File]::ReadAllText($errFile) } else { "" }
        Write-StepLog ("driver_ensure exit=" + $code + " attempt=" + $attempt)
        if ($stdout.Trim()) { Write-StepLog ("driver_stdout=" + $stdout.Trim() + " attempt=" + $attempt) }
        if ($stderr.Trim()) { Write-StepLog ("driver_stderr=" + $stderr.Trim() + " attempt=" + $attempt) }
        $combined = ($stdout + "`n" + $stderr).Trim()
        if ($code -eq 0) { break }
        if ($attempt -lt 2) { Start-Sleep -Seconds 2 }
    }
    $tail = (($combined -split "`n") | Where-Object { $_.Trim() } | Select-Object -Last 1)
    Write-Host ("[driver] " + $tail.Trim())
    if ($code -ne 0) { throw ("USB/IP driver ensure failed (exit {0}): {1}" -f $code, $combined) }
}

function Install-Service {
    Assert-Admin
    $script:Step = "preflight"
    if (-not $SourceDir) { $SourceDir = Publish-DeploySource }
    $SourceDir = (Get-Item -LiteralPath $SourceDir).FullName.TrimEnd('\')
    Assert-DeploySource $SourceDir
    # 2026-12-09 rename migration: stop/remove the old identity, carry data over.
    $script:Step = "legacy"
    Remove-LegacyServiceRegistration
    Remove-LegacyInstallDir
    Migrate-LegacyData
    $binPath = '"' + (Join-Path $installDir "phone-hid-broker-service.exe") + '" --relay auto' +
        ' --token-file "' + $tokenPath + '" --log-file "' + $logPath + '" --service --etw-child --d2-guard'
    $script:Step = "registration"
    $migration = Resolve-ServiceRegistration $binPath
    if ($migration) { $script:PreviousServiceDir = $migration.Directory }
    $hadDirectory = Test-Path -LiteralPath $installDir
    Initialize-ServiceDirectory $installDir
    $svc = Get-SayAllService
    $hadService = $null -ne $svc
    $wasRunning = if ($migration) { $migration.WasRunning } else { $hadService -and $svc.Status -ne "Stopped" }
    if ($svc) { $svc.Dispose() }
    $script:Step = "stage"
    $suffix = [Guid]::NewGuid().ToString("N")
    $stage = "$installDir.stage-$suffix"
    $backup = "$installDir.previous-$suffix"
    $failed = "$installDir.failed-$suffix"
    New-Item -ItemType Directory -Path $stage | Out-Null
    $script:StagedLeftover = $stage
    # The staged payload becomes the live directory by rename; apply the final
    # ACL up front so a user-writable parent cannot alter it in between.
    Protect-ServiceDirectory $stage
    foreach ($item in Get-ChildItem -LiteralPath $SourceDir -Force) {
        Copy-Item -LiteralPath $item.FullName -Destination $stage -Recurse -Force
    }
    $files = @(Get-ChildItem -LiteralPath $SourceDir -Recurse -File -Force)
    if ($files.Count -ne @(Get-ChildItem -LiteralPath $stage -Recurse -File -Force).Count) { throw "Staged file count mismatch" }
    foreach ($file in $files) {
        $relative = $file.FullName.Substring($SourceDir.Length + 1)
        if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath (Join-Path $stage $relative)).Hash) {
            throw "Staged payload hash mismatch: $relative"
        }
    }
    Assert-DeploySource $stage
    $script:Step = "token"
    New-RelayToken
    $script:Step = "allow"
    if ($RelayServerAllow) {
        if (-not (Test-Path -LiteralPath $RelayServerAllow -PathType Leaf)) { throw "RelayServerAllow executable not found: $RelayServerAllow" }
        Assert-NoReparsePoint $RelayServerAllow
        $allowPath = Join-Path $dataDir "relay.allow"
        $allowHash = (Get-FileHash -LiteralPath $RelayServerAllow -Algorithm SHA256).Hash.ToLowerInvariant()
        $allowExe = (Get-Item -LiteralPath $RelayServerAllow).FullName
        $content = "# installer-managed relay server allowlist`r`nsha256=$allowHash`r`npath=$allowExe`r`n"
        # UTF-8 without BOM: application paths may contain non-ASCII characters
        # (ASCII encoding turned e.g. Chinese directory names into '?', so the executor
        # rejected the real application at runtime).
        [IO.File]::WriteAllText($allowPath, $content, (New-Object Text.UTF8Encoding($false)))
        Write-Host "[allow] relay server pinned to $allowExe"
    } else {
        Write-Warning "[allow] no -RelayServerAllow given; relay.allow was not updated (executor will reject unpinned servers)"
    }
    if ($SkipDriverCheck) {
        Write-Host "[driver] ensure skipped (-SkipDriverCheck)"
    } else {
        # The staged (new) broker, not the one still active in $installDir: the first
        # rollout over an older deployment must not depend on the old binary knowing
        # --install-driver (2026-12-04 real machine: old broker rejected the flag and
        # aborted the whole deploy before activation).
        Invoke-DriverEnsure (Join-Path $stage "PhoneHidBroker.exe")
    }
    Write-Host "[deploy] staged files=$($files.Count) verified=true"
    $script:Step = "activate"
    Stop-SayAllService
    $movedOld = $false
    $activated = $false
    $createdService = $false
    $removedOldRegistration = $false
    try {
        if ($migration) {
            # Swap only the SCM registration here: the old payload stays on disk
            # until the new service is proven to start (fail-open rollback).
            Remove-SayAllService
            $removedOldRegistration = $true
        }
        if ($hadDirectory) { Move-Item -LiteralPath $installDir -Destination $backup; $movedOld = $true }
        Move-Item -LiteralPath $stage -Destination $installDir
        $script:StagedLeftover = $null
        $activated = $true
        # The directory is always our own freshly staged payload here, so re-applying
        # the canonical ACL is safe and recovers any ACE stamped onto the folder between
        # staging and activation (2026-12-26 customer: ALL APPLICATION PACKAGES
        # WriteExtendedAttributes broke every deployment before this self-heal).
        Protect-ServiceDirectory $installDir
        Assert-DirectoryProtected $installDir
        $forceFailure = $false
        if (Test-Path -Path variable:TestForceActivationFailure) { $forceFailure = [bool]$TestForceActivationFailure }
        if ($forceFailure) { throw "forced activation failure (test)" }
        if ((-not $hadService) -or $migration) {
            New-Service -Name $serviceName -BinaryPathName $binPath -StartupType Automatic `
                -DisplayName "SayAll Service (internal)" | Out-Null
            $createdService = $true
        }
        $script:Step = "start"
        Start-SayAllServiceWithRetry
        if ($migration) { Remove-PreviousServiceDirectory $migration.Directory }
        if ($movedOld -and (Test-Path -LiteralPath $backup)) {
            # The new service is proven running; the previous payload is only
            # clutter now (and would otherwise pile up inside the app folder of
            # a custom-location install).
            try { Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction Stop }
            catch { Write-Warning ("[deploy] previous payload cleanup incomplete: " + $_.Exception.Message) }
        }
        $script:Step = "done"
        Write-Host "[deploy] completed backup=$backup"
    } catch {
        $failure = $_
        try {
            if ($activated) { Stop-SayAllService }
            if ($createdService) { Remove-SayAllService }
            if ($activated) { Move-Item -LiteralPath $installDir -Destination $failed }
            if ($movedOld) { Move-Item -LiteralPath $backup -Destination $installDir }
            if ($migration) {
                if ($removedOldRegistration) {
                    New-Service -Name $serviceName -BinaryPathName $migration.PathName -StartupType Automatic `
                        -DisplayName "SayAll Service (internal)" | Out-Null
                    if ($migration.WasRunning) { Start-SayAllServiceWithRetry }
                    $script:PreviousServiceDir = $null
                    Write-Host "[deploy] old service directory restored as the active service"
                } elseif ($migration.WasRunning) {
                    $stillRegistered = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
                    if ($stillRegistered) {
                        Start-SayAllServiceWithRetry
                        $script:PreviousServiceDir = $null
                    }
                }
            } elseif ($wasRunning) {
                Start-SayAllServiceWithRetry
            }
            if ($activated -and (Test-Path -LiteralPath $failed)) {
                # Best effort: the rolled-back directory is our new payload only. Leaving
                # it piles up hundreds of MB per retry in Program Files (2026-12-26
                # customer: 24 failed attempts).
                try { Remove-Item -LiteralPath $failed -Recurse -Force -ErrorAction Stop }
                catch { Write-Warning ("[deploy] failed payload cleanup incomplete: " + $_.Exception.Message) }
            }
            Write-Host "[deploy] failed previous_state_restored=true"
        } catch {
            throw "Deployment failed; recovery failed. Previous payload: $backup. Deployment: $($failure.Exception.Message). Recovery: $($_.Exception.Message)"
        }
        throw $failure
    }
}

function Restore-D2Keyboard {
    $restoreExe = Join-Path $installDir "sayall-bth-etw-collector.exe"
    if (-not (Test-Path -LiteralPath $restoreExe -PathType Leaf)) {
        $restoreExe = Join-Path $legacyInstallDir "sayall-bth-etw-collector.exe"
    }
    $exit = 1
    if (Test-Path -LiteralPath $restoreExe -PathType Leaf) {
        & $restoreExe --d2-restore | Out-Host
        $exit = $LASTEXITCODE
        Write-Host ("[d2] keyboard restore exit=" + $exit)
    }
    if ($exit -eq 0) {
        if ($env:LOCALAPPDATA) {
            foreach ($name in @("d2.state", "d2.intent")) {
                $path = Join-Path $env:LOCALAPPDATA ("SayAll\" + $name)
                if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue }
            }
        }
    } else {
        # Device absent or restore failed: keep the marker so a later reinstall
        # still fail-open restores the keyboard when the remote reappears.
        Write-Warning "[d2] restore incomplete (exit $exit); state marker kept"
    }
}

function Uninstall-Service {
    Assert-Admin
    Remove-SayAllService
    Remove-LegacyServiceRegistration
    Remove-LegacyInstallDir
    Restore-D2Keyboard
    Write-Host "[svc] $serviceName removed"
    Write-Host "[driver] shared USB/IP driver left in place (other tools may use it)"
    if ($PurgeData) {
        foreach ($p in @($dataDir, $installDir, $legacyDataDir, $legacyInstallDir)) {
            if (Test-Path $p) { Write-Host "[purge] $p"; Remove-Item -Recurse -Force $p -ErrorAction SilentlyContinue }
        }
    } else {
        Write-Host "[keep] $dataDir and $installDir left in place (use -PurgeData to remove)"
    }
}

try {
    if ($Status) {
        $svc = Get-SayAllService
        if (-not $svc) { Write-Host "$serviceName not installed" }
        else { Write-Host ("$serviceName = " + $svc.Status) }
        if (Test-Path $logPath) { Get-Content -LiteralPath $logPath -Tail 8 }
        return
    }
    if ($VerifyOnly) {
        if (-not $SourceDir) { throw "VerifyOnly requires SourceDir" }
        Assert-DeploySource $SourceDir
        Write-Host "[deploy] preflight=passed system_changes=false"
        return
    }
    if ($Uninstall) {
        $script:Step = "uninstall"
        Uninstall-Service
        return
    }
    Install-Service
    Write-StepLog "result=ok step=done"
} catch {
    Write-StepLog ("result=failed step=" + $script:Step + " error=" + $_.Exception.Message)
    # A failure before the stage rename leaves the staged payload behind (~150 MB).
    # Tests dot-source functions only, so guard the script-scope variable.
    $leftover = $null
    if (Test-Path -Path variable:script:StagedLeftover) { $leftover = $script:StagedLeftover }
    if ($leftover -and (Test-Path -LiteralPath $leftover)) {
        try {
            Remove-Item -LiteralPath $leftover -Recurse -Force -ErrorAction Stop
            $script:StagedLeftover = $null
        } catch {
            Write-StepLog ("staged_cleanup_failed error=" + $_.Exception.Message)
        }
    }
    throw
}
