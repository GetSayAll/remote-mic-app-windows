param([string]$Installer = (Join-Path $PSScriptRoot "install-service.ps1"))
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$tokens = $null
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($Installer, [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw $errors[0] }
$definitions = $ast.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] }, $false)
$root = Join-Path $env:TEMP ("sayall-service-tests-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $root | Out-Null
$results = @()
foreach ($case in @("missing-exe", "missing-dll", "upgrade", "repeat", "rollback", "copy-failure", "start-failure", "start-retry-success", "fresh-start-retry-success", "stop-timeout", "invalid-token", "rollback-start-failure", "fresh-start-failure", "unprotected-dir", "allow-pinned", "driver-fail")) {
    try {
        & {
            foreach ($definition in $definitions) { . ([scriptblock]::Create($definition.Extent.Text)) }
            $caseDir = Join-Path $root $case
            $SourceDir = Join-Path $caseDir "source"
            $installDir = Join-Path $caseDir "installed"
            $dataDir = Join-Path $caseDir "data"
            $scriptLogPath = Join-Path $dataDir "install-service.log"
            $tokenPath = Join-Path $dataDir "relay.token"
            $logPath = Join-Path $dataDir "service.log"
            $serviceName = "SayAllInstallerFixture"
            # 2026-12-09 rename migration fixtures: legacy identity must exist as
            # variables for dot-sourced installer functions (no-op paths here).
            # Fixture-only name: never touch a real legacy service on a dev machine.
            $legacyServiceName = "SayAllInstallerLegacyFixture"
            $legacyInstallDir = Join-Path $caseDir "legacy-installed"
            $legacyDataDir = Join-Path $caseDir "legacy-data"
            $RelayServerAllow = ""
            $SkipDriverCheck = $false
            $DotnetExe = "unused"
            $state = @{ Present = $true; Running = $true; Stops = 0; Starts = 0; Deletes = 0; Creates = 0; DriverEnsured = 0 }
            foreach ($directory in @($SourceDir, $installDir, $dataDir)) { New-Item -ItemType Directory -Path $directory | Out-Null }
            $required = @("PhoneHidBroker.exe", "PhoneHidBroker.dll", "phone-hid-broker-service.exe", "phone-hid-broker-service.dll")
            foreach ($name in $required) {
                [IO.File]::WriteAllText((Join-Path $SourceDir $name), "B")
                [IO.File]::WriteAllText((Join-Path $installDir $name), "A")
            }
            [IO.File]::WriteAllText($tokenPath, ("ab" * 32))
            [IO.File]::WriteAllText((Join-Path $installDir "old-only.txt"), "old")
            $tokenHash = (Get-FileHash -LiteralPath $tokenPath).Hash
            $tokenAcl = (Get-Acl -LiteralPath $tokenPath).Sddl
            function Assert-Admin { }
            function Assert-ServiceRegistration { }
            function Assert-DirectoryProtected([string]$Path) {
                if ($case -eq "unprotected-dir") { throw "fixture: application directory writable by non-administrators" }
            }
            function Invoke-DriverEnsure([string]$ExecutorExe) {
                if ($case -eq "driver-fail") { throw "fixture: driver ensure failure" }
                $state.DriverEnsured++
            }
            function Assert-DeploySource([string]$Path) {
                foreach ($name in $required) {
                    if (-not (Test-Path -LiteralPath (Join-Path $Path $name) -PathType Leaf)) { throw "Missing payload: $name" }
                }
            }
            function Get-SayAllService {
                if ($state.Present) {
                    $controller = [pscustomobject]@{ Status = $(if ($state.Running) { "Running" } else { "Stopped" }) }
                    $controller | Add-Member ScriptMethod Dispose { }
                    $controller
                }
            }
            function Stop-SayAllService {
                $state.Stops++
                if ($case -eq "stop-timeout") { $state.Running = $false; throw "fixture stop timeout" }
                $state.Running = $false
            }
            function Remove-SayAllService { $state.Deletes++; $state.Present = $false; $state.Running = $false }
            function New-Service { $state.Creates++; $state.Present = $true }
            function Start-SayAllService {
                $state.Starts++
                $fail = $false
                switch ($case) {
                    # Activation start fails twice; rollback start (third call) succeeds.
                    "start-failure" { $fail = ($state.Starts -le 2) }
                    "fresh-start-failure" { $fail = $true }
                    "rollback-start-failure" { $fail = $true }
                    "start-retry-success" { $fail = ($state.Starts -eq 1) }
                    "fresh-start-retry-success" { $fail = ($state.Starts -eq 1) }
                }
                if ($fail) { throw "fixture start failure" }
                $state.Running = $true
            }
            function Start-Service { Start-SayAllService }
            function New-RelayToken {
                if ([IO.File]::ReadAllText($tokenPath) -eq "invalid") { throw "fixture invalid token" }
            }
            function Copy-Item {
                if ($case -eq "copy-failure") { throw "fixture copy failure" }
                Microsoft.PowerShell.Management\Copy-Item @args
            }
            function Start-Sleep { }
            switch ($case) {
                "allow-pinned" {
                    $server = Join-Path $caseDir "relay-server.exe"
                    [IO.File]::WriteAllText($server, "S")
                    $RelayServerAllow = $server
                }
                "missing-exe" { Move-Item (Join-Path $SourceDir "PhoneHidBroker.exe") (Join-Path $caseDir "removed-exe") }
                "missing-dll" { Move-Item (Join-Path $SourceDir "PhoneHidBroker.dll") (Join-Path $caseDir "removed-dll") }
                "invalid-token" { [IO.File]::WriteAllText($tokenPath, "invalid"); $tokenHash = (Get-FileHash -LiteralPath $tokenPath).Hash }
                "fresh-start-failure" { $state.Present = $false; $state.Running = $false; Move-Item $installDir (Join-Path $caseDir "unused-old") }
                "fresh-start-retry-success" { $state.Present = $false; $state.Running = $false; Move-Item $installDir (Join-Path $caseDir "unused-old") }
            }
            $failure = $null
            try { Install-Service } catch { $failure = $_ }
            $expectedFailure = $case -notin @("upgrade", "repeat", "rollback", "allow-pinned", "start-retry-success", "fresh-start-retry-success")
            if ($expectedFailure -ne ($null -ne $failure)) { throw "Unexpected failure state: $failure" }
            if ($case -in @("repeat", "rollback", "allow-pinned")) {
                foreach ($name in $required) { [IO.File]::WriteAllText((Join-Path $SourceDir $name), $(if ($case -eq "rollback") { "A" } else { "B" })) }
                Install-Service
            }
            if ($case -in @("fresh-start-failure", "fresh-start-retry-success")) {
                if ($case -eq "fresh-start-failure") {
                    if ($state.Present) { throw "Failed fresh service was not removed" }
                } else {
                    if (-not $state.Present -or -not $state.Running) { throw "Fresh retry did not leave the service running" }
                    if ($state.Creates -ne 1 -or $state.Deletes -ne 0) { throw "Fresh retry changed the service registration" }
                    foreach ($name in $required) {
                        if ([IO.File]::ReadAllText((Join-Path $installDir $name)) -ne "B") { throw "Fresh retry payload mismatch: $name" }
                    }
                }
            } else {
                $expected = if ($expectedFailure -or $case -eq "rollback") { "A" } else { "B" }
                foreach ($name in $required) {
                    if ([IO.File]::ReadAllText((Join-Path $installDir $name)) -ne $expected) { throw "Old deployment was damaged: $name" }
                }
                if ($state.Deletes -ne 0 -or $state.Creates -ne 0) { throw "Existing service registration was replaced" }
                if ($case -notin @("rollback-start-failure", "stop-timeout") -and -not $state.Running) { throw "Original running state was lost" }
                if ($case -eq "stop-timeout" -and $state.Starts -ne 0) { throw "Timed-out stop restarted an uncertain executor" }
            }
            $expectedStarts = switch ($case) {
                "start-retry-success" { 2 }
                "fresh-start-retry-success" { 2 }
                "start-failure" { 3 }
                "fresh-start-failure" { 2 }
                "rollback-start-failure" { 4 }
                default { $null }
            }
            if ($null -ne $expectedStarts -and $state.Starts -ne $expectedStarts) { throw "Start count $($state.Starts), expected $expectedStarts for $case" }
            if ($case -in @("start-retry-success", "fresh-start-retry-success", "start-failure", "fresh-start-failure")) {
                $scriptLog = [IO.File]::ReadAllText($scriptLogPath)
                if ($scriptLog -notmatch "service_start attempt=1 failed error=fixture start failure") { throw "Start failure attempt was not logged for $case" }
            }
            if ($case -in @("start-retry-success", "fresh-start-retry-success")) {
                $scriptLog = [IO.File]::ReadAllText($scriptLogPath)
                if ($scriptLog -notmatch "service_start attempt=2 result=ok") { throw "Retry success was not logged for $case" }
            }
            if (-not $expectedFailure -and (Test-Path -LiteralPath (Join-Path $installDir "old-only.txt"))) { throw "Stale payload survived replacement" }
            if ($case -in @("missing-exe", "missing-dll", "copy-failure", "invalid-token") -and $state.Stops -ne 0) { throw "Preflight failure stopped the existing service" }
            if ($case -eq "rollback-start-failure" -and $failure.Exception.Message -notmatch "recovery failed") { throw "Recovery failure was hidden" }
            if ($case -eq "unprotected-dir" -and $failure.Exception.Message -notmatch "non-administrators") { throw "Unprotected-directory failure was not surfaced" }
            if ($case -eq "driver-fail" -and $failure.Exception.Message -notmatch "driver ensure") { throw "Driver-ensure failure was not surfaced" }
            $expectedDriverEnsures = if ($case -in @("missing-exe", "missing-dll", "copy-failure", "invalid-token", "unprotected-dir", "driver-fail")) {
                0
            } elseif ($case -in @("repeat", "rollback", "allow-pinned")) {
                2
            } else {
                1
            }
            if ($state.DriverEnsured -ne $expectedDriverEnsures) { throw "Driver ensure count $($state.DriverEnsured), expected $expectedDriverEnsures for $case" }
            if ($case -eq "allow-pinned") {
                $pinned = Join-Path $dataDir "relay.allow"
                if (-not (Test-Path -LiteralPath $pinned)) { throw "relay.allow was not written" }
                $text = [IO.File]::ReadAllText($pinned)
                $expectedHash = (Get-FileHash -LiteralPath (Join-Path $caseDir "relay-server.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($text -notmatch [regex]::Escape("sha256=$expectedHash")) { throw "relay.allow hash mismatch" }
                if ($text -notmatch "path=") { throw "relay.allow path missing" }
            }
            if ((Get-FileHash -LiteralPath $tokenPath).Hash -ne $tokenHash -or (Get-Acl -LiteralPath $tokenPath).Sddl -ne $tokenAcl) { throw "Token content or ACL changed" }
        }
        $results += [pscustomobject]@{ Case = $case; Result = "PASS" }
    } catch {
        $results += [pscustomobject]@{ Case = $case; Result = "FAIL"; Error = $_.Exception.Message }
    }
}
foreach ($case in @("start-ready", "start-request-failure", "start-stale-log", "start-broker-crash", "start-ready-then-crash", "start-stop-pending", "orphan-executor", "stop-clean")) {
    try {
        & {
            foreach ($definition in $definitions) { . ([scriptblock]::Create($definition.Extent.Text)) }
            $installDir = Join-Path $root $case
            New-Item -ItemType Directory -Path $installDir | Out-Null
            $logPath = Join-Path $installDir "service.log"
            if ($case -eq "start-broker-crash") {
                [IO.File]::WriteAllText($logPath, "broker=stopped error=OldStale hresult=00000000`n")
            } else {
                [IO.File]::WriteAllText($logPath, "session-lock watchers=ready`n")
            }
            $state = @{ Gets = 0; Starts = 0; Status = "Stopped" }
            function Get-SayAllService {
                $state.Gets++
                if ($case -eq "start-stale-log" -and $state.Gets -ge 3) { $state.Status = "Stopped" }
                if ($case -eq "start-stop-pending" -and $state.Gets -ge 3) { $state.Status = "StopPending" }
                $controller = [pscustomobject]@{ Status = $state.Status }
                $controller | Add-Member ScriptMethod Dispose { }
                $controller | Add-Member ScriptMethod Start {
                    $state.Starts++
                    if ($case -eq "start-request-failure") { throw "fixture SCM start failure" }
                    $state.Status = "Running"
                    if ($case -eq "start-ready") { [IO.File]::AppendAllText($logPath, "session-lock watchers=ready`n") }
                    if ($case -eq "start-broker-crash") {
                        [IO.File]::AppendAllText($logPath, "broker=stage name=controller`nbroker=stopped error=Win32Exception hresult=80004005 stage=controller native_error=5`n")
                    }
                    if ($case -eq "start-ready-then-crash") {
                        [IO.File]::AppendAllText($logPath, "session-lock watchers=ready`nbroker=stopped error=Win32Exception hresult=80004005 stage=relay native_error=32`n")
                    }
                }
                return $controller
            }
            function Start-Service { throw "Unbounded Start-Service cmdlet must not be used" }
            function Start-Sleep { }
            function Get-CimInstance {
                if ($case -eq "orphan-executor") { [pscustomobject]@{ ExecutablePath = (Join-Path $installDir "PhoneHidBroker.exe") } }
            }
            $failure = $null
            try {
                if ($case -like "start-*") { Start-SayAllService } else { Stop-SayAllService }
            } catch { $failure = $_ }
            $expected = switch ($case) {
                "start-request-failure" { "Executor service failed to start" }
                "start-stale-log" { "Executor service stopped during startup" }
                "start-stop-pending" { "Executor service stopped during startup" }
                "start-broker-crash" { "Executor service stopped during startup: broker=stopped error=Win32Exception hresult=80004005 stage=controller native_error=5" }
                "start-ready-then-crash" { "Executor service stopped during startup: broker=stopped error=Win32Exception hresult=80004005 stage=relay native_error=32" }
                "orphan-executor" { "Executor remains alive" }
                default { "" }
            }
            if ($expected) {
                if (-not $failure -or $failure.Exception.Message -notmatch [regex]::Escape($expected)) { throw "Expected $expected; received $failure" }
            } elseif ($failure) { throw $failure }
            if ($case -eq "start-broker-crash" -and $failure.Exception.Message -match "OldStale") { throw "Stale broker=stopped line before offset was reused" }
            if ($case -like "start-*" -and $state.Starts -ne 1) { throw "Expected exactly one SCM start request" }
            if ($case -eq "start-broker-crash" -and $state.Gets -gt 3) { throw "Broker crash was not detected on the first polls (gets=$($state.Gets))" }
        }
        $results += [pscustomobject]@{ Case = $case; Result = "PASS" }
    } catch {
        $results += [pscustomobject]@{ Case = $case; Result = "FAIL"; Error = $_.Exception.Message }
    }
}
foreach ($case in @("retry-cleanup-failure")) {
    try {
        & {
            foreach ($definition in $definitions) { . ([scriptblock]::Create($definition.Extent.Text)) }
            $scriptLogPath = Join-Path $root ("wrapper-" + $case + ".log")
            $state = @{ Starts = 0; Stops = 0 }
            function Start-SayAllService {
                $state.Starts++
                throw "fixture start failure"
            }
            function Stop-SayAllService {
                $state.Stops++
                throw "fixture cleanup failure"
            }
            $failure = $null
            try { Start-SayAllServiceWithRetry } catch { $failure = $_ }
            if (-not $failure -or $failure.Exception.Message -notmatch "retry cleanup failed") { throw "Cleanup failure was not surfaced: $failure" }
            if ($state.Starts -ne 1) { throw "Retry ran after cleanup failure (starts=$($state.Starts))" }
            if ($state.Stops -ne 1) { throw "Retry cleanup was not attempted (stops=$($state.Stops))" }
        }
        $results += [pscustomobject]@{ Case = $case; Result = "PASS" }
    } catch {
        $results += [pscustomobject]@{ Case = $case; Result = "FAIL"; Error = $_.Exception.Message }
    }
}
$results | ConvertTo-Json
if (@($results | Where-Object Result -eq "FAIL").Count) { exit 1 }
Write-Host "PASS: $($results.Count) isolated installer cases; no SCM or driver changes."
