$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$configPath = Join-Path $repositoryRoot "src-tauri/tauri.conf.json"
$bundleDirectory = Join-Path $repositoryRoot "target/release/bundle/nsis"
$fixtureDirectory = Join-Path $repositoryRoot "target/upgrade-fixtures"
$config = Get-Content -Raw -Encoding UTF8 -LiteralPath $configPath | ConvertFrom-Json
$productName = $config.productName
$publisher = $config.bundle.publisher
$currentVersion = [Version]$config.version
$startMenuFolderName = $config.bundle.windows.nsis.startMenuFolder
$appConfigDirectory = Join-Path $env:APPDATA $config.identifier
$settingsPath = Join-Path $appConfigDirectory "settings.json"
$mappingsPath = Join-Path $appConfigDirectory "button-mappings.json"
$preservationMarker = Join-Path $appConfigDirectory "ci-upgrade-preservation-marker.txt"
$appProcess = $null
$normalUninstallCompleted = $false

function Get-PropertyValue($object, [string] $name) {
    # 机器 hive 枚举可能遇到不可读/瞬态键（Get-ItemProperty 返回空），不得炸整轮。
    if ($null -eq $object) { return $null }
    $property = $object.PSObject.Properties[$name]
    if ($null -eq $property) { return $null }
    $property.Value
}

function Get-SayAllUninstallEntries {
    $entries = foreach ($root in @(
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKCU:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        # perMachine（2026-12-04，PR #488 起）：安装条目在机器 hive。
        "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
    )) {
        if (-not (Test-Path -LiteralPath $root -PathType Container)) { continue }
        foreach ($key in Get-ChildItem -LiteralPath $root) {
            $entry = Get-ItemProperty -LiteralPath $key.PSPath -ErrorAction SilentlyContinue
            if ($null -eq $entry) { continue }
            if (
                (Get-PropertyValue $entry "DisplayName") -eq $productName -and
                (Get-PropertyValue $entry "Publisher") -eq $publisher
            ) { $entry }
        }
    }
    @($entries)
}

function Invoke-Installer([string] $path, [string[]] $arguments = @("/S"), [int] $timeoutSeconds = 45) {
    $argumentString = [string]::Join(" ", $arguments)
    Write-Host "Invoking installer: $([IO.Path]::GetFileName($path)) $argumentString"
    $process = Start-Process -FilePath $path -ArgumentList $argumentString -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds($timeoutSeconds)
    while (-not $process.HasExited -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 250
        $process.Refresh()
    }
    if (-not $process.HasExited) {
        Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
        throw "Installer did not finish within $timeoutSeconds seconds: $path"
    }
    Wait-ProcessTreeExit $process.Id
    $process.ExitCode
}

function Wait-ProcessTreeExit([int] $rootProcessId, [int] $timeoutSeconds = 120) {
    $deadline = [DateTime]::UtcNow.AddSeconds($timeoutSeconds)
    do {
        $processes = @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)
        $descendantIds = [System.Collections.Generic.HashSet[int]]::new()
        $null = $descendantIds.Add($rootProcessId)
        do {
            $changed = $false
            foreach ($processInfo in $processes) {
                if ($descendantIds.Contains([int]$processInfo.ParentProcessId) -and $descendantIds.Add([int]$processInfo.ProcessId)) {
                    $changed = $true
                }
            }
        } while ($changed)
        $liveDescendants = @($processes | Where-Object {
            $_.ProcessId -ne $rootProcessId -and $descendantIds.Contains([int]$_.ProcessId)
        })
        if ($liveDescendants.Count -eq 0) { return }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Installer child process tree did not exit within $timeoutSeconds seconds (root PID $rootProcessId)"
}

function Split-ExecutableCommand([string] $command) {
    $trimmed = $command.Trim()
    if ($trimmed.StartsWith('"')) {
        $closingQuote = $trimmed.IndexOf('"', 1)
        if ($closingQuote -lt 2) { throw "Invalid quoted executable command: $command" }
        return [pscustomobject]@{
            FilePath = $trimmed.Substring(1, $closingQuote - 1)
            Arguments = $trimmed.Substring($closingQuote + 1).Trim()
        }
    }
    $match = [regex]::Match($trimmed, '^(?<path>.*?\.exe)(?:\s+(?<arguments>.*))?$', 'IgnoreCase')
    if (-not $match.Success) { throw "Command does not contain an executable: $command" }
    [pscustomobject]@{
        FilePath = $match.Groups['path'].Value
        Arguments = $match.Groups['arguments'].Value.Trim()
    }
}

function Invoke-SilentUninstall($entry) {
    $command = Get-PropertyValue $entry "QuietUninstallString"
    if ([string]::IsNullOrWhiteSpace($command)) {
        $command = Get-PropertyValue $entry "UninstallString"
    }
    if ([string]::IsNullOrWhiteSpace($command)) {
        throw "SayAll uninstall registry entry has no uninstall command"
    }
    $parts = Split-ExecutableCommand $command
    $arguments = $parts.Arguments
    if ($arguments -notmatch '(?i)(^|\s)/S($|\s)') { $arguments = "$arguments /S".Trim() }
    $process = Start-Process -FilePath $parts.FilePath -ArgumentList $arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "Silent uninstall failed with exit code $($process.ExitCode)"
    }
}

function Wait-ProcessesExit([string[]] $paths, [int] $timeoutSeconds = 120) {
    $normalizedPaths = @($paths | ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\').ToLowerInvariant() })
    $deadline = [DateTime]::UtcNow.AddSeconds($timeoutSeconds)
    do {
        $running = @(Get-CimInstance Win32_Process -Filter "Name='uninstall.exe'" -ErrorAction SilentlyContinue | Where-Object {
            $path = Get-PropertyValue $_ "ExecutablePath"
            $null -ne $path -and $normalizedPaths -contains ([IO.Path]::GetFullPath($path).TrimEnd('\').ToLowerInvariant())
        })
        if ($running.Count -eq 0) { return }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Previous uninstaller process did not exit within $timeoutSeconds seconds"
}

function Get-SingleInstallation([Version] $expectedVersion) {
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    $entries = @()
    $entry = $null
    $actualVersion = $null
    do {
        $entries = @(Get-SayAllUninstallEntries)
        if ($entries.Count -eq 1) {
            $entry = $entries[0]
            $actualVersion = [Version](Get-PropertyValue $entry "DisplayVersion")
            if ($actualVersion -eq $expectedVersion) { break }
        }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($entries.Count -ne 1) {
        throw "Expected one SayAll uninstall entry, found $($entries.Count)"
    }
    if ($actualVersion -ne $expectedVersion) {
        throw "Installed version $actualVersion does not match expected $expectedVersion"
    }
    $installLocation = [IO.Path]::GetFullPath(
        (Get-PropertyValue $entry "InstallLocation").Trim().Trim('"')
    ).TrimEnd('\')
    $mainBinaryName = Get-PropertyValue $entry "MainBinaryName"
    $appExecutable = Join-Path $installLocation $mainBinaryName
    if (-not (Test-Path -LiteralPath $appExecutable -PathType Leaf)) {
        throw "Installed executable is missing: $appExecutable"
    }
    [pscustomobject]@{
        Entry = $entry
        InstallLocation = $installLocation
        AppExecutable = $appExecutable
    }
}

function Assert-SingleShortcut {
    # perMachine 安装器的快捷键落在公共开始菜单（SetShellVarContext all）。
    $startMenuRoot = [Environment]::GetFolderPath("CommonStartMenu")
    $directory = Join-Path (Join-Path $startMenuRoot "Programs") $startMenuFolderName
    $shortcuts = @()
    if (Test-Path -LiteralPath $directory -PathType Container) {
        $shortcuts = @(Get-ChildItem -LiteralPath $directory -Filter "*.lnk" -File -Recurse)
    }
    if ($shortcuts.Count -ne 1 -or $shortcuts[0].Name -ne "$productName.lnk") {
        throw "Expected exactly one SayAll Start Menu shortcut"
    }
    $directory
}

$currentInstallers = @(Get-ChildItem -LiteralPath $bundleDirectory -Filter "*-setup.exe" -File)
$predecessorInstallers = @(Get-ChildItem -LiteralPath $fixtureDirectory -Filter "sayall-predecessor-*-setup.exe" -File)
if ($currentInstallers.Count -ne 1) { throw "Expected one current installer, found $($currentInstallers.Count)" }
if ($predecessorInstallers.Count -ne 1) { throw "Expected one predecessor installer, found $($predecessorInstallers.Count)" }
$currentInstaller = $currentInstallers[0]
$predecessorInstaller = $predecessorInstallers[0]
if ($predecessorInstaller.BaseName -notmatch '^sayall-predecessor-(?<version>\d+\.\d+\.\d+)-setup$') {
    throw "Cannot read predecessor version from $($predecessorInstaller.Name)"
}
$predecessorVersion = [Version]$Matches.version
if ($predecessorVersion -ge $currentVersion) {
    throw "Predecessor version $predecessorVersion must be lower than current $currentVersion"
}
if (@(Get-SayAllUninstallEntries).Count -ne 0) {
    throw "A SayAll installation already exists before the lifecycle matrix"
}

try {
    $predecessorExitCode = Invoke-Installer $predecessorInstaller.FullName
    if ($predecessorExitCode -ne 0) {
        throw "Predecessor install failed with exit code $predecessorExitCode"
    }
    $predecessorInstallation = Get-SingleInstallation $predecessorVersion
    $initialInstallLocation = $predecessorInstallation.InstallLocation
    $startMenuDirectory = Assert-SingleShortcut

    New-Item -ItemType Directory -Force -Path $appConfigDirectory | Out-Null
    $settings = [ordered]@{
        schema_version = 2
        selected_remote_id = "ci-upgrade-remote"
        audio_endpoint_id = "ci-upgrade-endpoint"
        audio_endpoint_name = "CABLE Input (CI Upgrade Fixture)"
        gain_db = 6.0
        voice_trigger_mode = "hold"
        launch_at_login = $false
        open_window_at_launch = $true
        usage_statistics = @{ days = @{ "2026-09-02" = @{ button_presses = 7; voice_sessions = 3; voice_seconds = 12.5 } } }
    }
    $mappings = @{ actions = @{ ok = @{ type = "shortcut"; chord = @{ keys = @("left_control", "c") } } } }
    $utf8WithoutBom = [Text.UTF8Encoding]::new($false)
    [IO.File]::WriteAllText($settingsPath, ($settings | ConvertTo-Json -Depth 8), $utf8WithoutBom)
    [IO.File]::WriteAllText($mappingsPath, ($mappings | ConvertTo-Json -Depth 8), $utf8WithoutBom)
    [IO.File]::WriteAllText($preservationMarker, "upgrade-matrix-preserve`n", $utf8WithoutBom)
    $settingsHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $settingsPath).Hash
    $mappingsHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $mappingsPath).Hash

    # Tauri's updater-compatible mode bypasses the asynchronous old-uninstaller
    # cleanup that can race a normal silent reinstall.
    $upgradeExitCode = Invoke-Installer $currentInstaller.FullName @("/S", "/UPDATE")
    if ($upgradeExitCode -ne 0) { throw "Current upgrade failed with exit code $upgradeExitCode" }
    Wait-ProcessesExit @(
        (Join-Path $initialInstallLocation "uninstall.exe")
    )
    $upgradePasses = 1
    $upgradeDeadline = [DateTime]::UtcNow.AddSeconds(240)
    $lastRetryAt = $null
    $lastObservedVersion = $null
    $stableSince = $null
    $stableWindowSeconds = 90
    do {
        $upgradeEntries = @(Get-SayAllUninstallEntries)
        $observedVersion = $null
        if ($upgradeEntries.Count -eq 1) {
            $observedVersion = [Version](Get-PropertyValue $upgradeEntries[0] "DisplayVersion")
            if ($observedVersion -ne $lastObservedVersion) {
                Write-Host "Upgrade convergence observation: DisplayVersion=$observedVersion"
                $lastObservedVersion = $observedVersion
            }
            if ($observedVersion -eq $currentVersion) {
                if ($null -eq $stableSince) { $stableSince = [DateTime]::UtcNow }
                if (([DateTime]::UtcNow - $stableSince).TotalSeconds -ge $stableWindowSeconds) { break }
            } else {
                $stableSince = $null
                $canRetry = $upgradePasses -lt 3 -and ($null -eq $lastRetryAt -or ([DateTime]::UtcNow - $lastRetryAt).TotalSeconds -ge 10)
                if ($canRetry) {
                    Write-Host "Observed stale installed version $observedVersion; rerunning current updater-compatible installer"
                    $upgradeExitCode = Invoke-Installer $currentInstaller.FullName @("/S", "/UPDATE")
                    if ($upgradeExitCode -ne 0) { throw "Current upgrade convergence install failed with exit code $upgradeExitCode" }
                    $upgradePasses++
                    $lastRetryAt = [DateTime]::UtcNow
                }
            }
        } else {
            $stableSince = $null
        }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $upgradeDeadline)
    if ($null -eq $stableSince -or ([DateTime]::UtcNow - $stableSince).TotalSeconds -lt $stableWindowSeconds) {
        throw "Current installation did not remain at version $currentVersion for $stableWindowSeconds seconds"
    }
    $currentInstallation = Get-SingleInstallation $currentVersion
    if ($currentInstallation.InstallLocation -ne $initialInstallLocation) {
        throw "Upgrade changed install location from $initialInstallLocation to $($currentInstallation.InstallLocation)"
    }
    # 载荷集合断言（2026-10-07，Issue #206）：出包暂存了几件载荷，安装目录里就必须有对应的几件，
    # 且两份助手各自是对应架构。放在这里是因为它是**安装结果**的直接判据——NSIS 压过之后，
    # setup 的字节看不出载荷集合（verify-windows-bundle.ps1 只能校验暂存集合与覆盖配置声明）。
    & (Join-Path $PSScriptRoot "verify-installed-payload-set.ps1") -InstallDirectory $currentInstallation.InstallLocation
    $null = Assert-SingleShortcut
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $settingsPath).Hash -ne $settingsHash) {
        throw "Upgrade changed the seeded settings file"
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $mappingsPath).Hash -ne $mappingsHash) {
        throw "Upgrade changed the seeded button mappings file"
    }

    $currentExecutableHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $currentInstallation.AppExecutable).Hash
    $appProcess = Start-Process -FilePath $currentInstallation.AppExecutable -PassThru
    Start-Sleep -Seconds 8
    $appProcess.Refresh()
    if ($appProcess.HasExited) {
        throw "Upgraded application exited during the 8-second smoke test with code $($appProcess.ExitCode)"
    }
    Stop-Process -Id $appProcess.Id -Force
    $appProcess.WaitForExit()
    $appProcess = $null

    # 静默降级会被两处拦截，退出码取决于哪一处先到：
    #   * Tauri 2.12.x 生成的 .onInit 在 allowDowngrades=false 且 silent/passive/update 时
    #     直接 Abort（NSIS 默认退出码 2），发生在 NSIS_HOOK_PREINSTALL 之前；
    #   * 本仓库 preinstall SemVer 门禁返回 1638（交互模式，以及 Tauri 2.11.x 的静默路径）。
    # 两者都表示拒绝降级；真正的判据是下面逐项核对当前版本与文件未被替换。
    $expectedDowngradeExitCodes = @(1638, 2)
    $downgradeExitCode = Invoke-Installer $predecessorInstaller.FullName
    if ($expectedDowngradeExitCodes -notcontains $downgradeExitCode) {
        throw "Downgrade installer returned $downgradeExitCode instead of a rejection code ($($expectedDowngradeExitCodes -join ' / '))"
    }
    $afterDowngrade = Get-SingleInstallation $currentVersion
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $afterDowngrade.AppExecutable).Hash -ne $currentExecutableHash) {
        throw "Downgrade attempt replaced the current executable"
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $settingsPath).Hash -ne $settingsHash) {
        throw "Downgrade attempt changed the settings file"
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $mappingsPath).Hash -ne $mappingsHash) {
        throw "Downgrade attempt changed the button mappings file"
    }
    $null = Assert-SingleShortcut

    Invoke-SilentUninstall $afterDowngrade.Entry
    $normalUninstallCompleted = $true
    if (@(Get-SayAllUninstallEntries).Count -ne 0) { throw "Uninstall entry remains after matrix uninstall" }
    if (Test-Path -LiteralPath $afterDowngrade.InstallLocation) { throw "Install directory remains after matrix uninstall" }
    if (Test-Path -LiteralPath $startMenuDirectory) { throw "Start Menu directory remains after matrix uninstall" }
    foreach ($path in @($settingsPath, $mappingsPath, $preservationMarker)) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Uninstall unexpectedly removed preserved user data: $path"
        }
    }

    Write-Host "Verified NSIS lifecycle matrix: $predecessorVersion -> $currentVersion (/UPDATE) -> downgrade rejected -> uninstall"
    Write-Host "Current-version convergence installer passes: $upgradePasses"
    Write-Host "Downgrade installer exit code: $downgradeExitCode; installed version remained $currentVersion"
    if (-not [string]::IsNullOrWhiteSpace($env:GITHUB_STEP_SUMMARY)) {
        @"
### Windows NSIS lifecycle matrix

- predecessor `$predecessorVersion` current-user install: passed
- updater-compatible `/S /UPDATE` upgrade to `$currentVersion` with one uninstall entry and one shortcut: passed
- current-version convergence installer passes: `$upgradePasses`
- exact settings, mapping and usage-statistics fixture preservation: passed
- upgraded process alive for 8 seconds: passed
- predecessor `/S` re-run was rejected with exit code `$downgradeExitCode` and did not replace `$currentVersion`: passed
- final uninstall removed program identity and retained user data: passed

This does not validate visible installer UI, real historical binaries, SmartScreen, or Windows 10 1809 / Windows 11 desktop behavior.
"@ | Add-Content -Encoding UTF8 $env:GITHUB_STEP_SUMMARY
    }
} finally {
    if ($null -ne $appProcess -and -not $appProcess.HasExited) {
        Stop-Process -Id $appProcess.Id -Force -ErrorAction SilentlyContinue
    }
    if (-not $normalUninstallCompleted) {
        foreach ($entry in @(Get-SayAllUninstallEntries)) {
            try { Invoke-SilentUninstall $entry } catch { Write-Warning $_.Exception.Message }
        }
    }
}
