$ErrorActionPreference = "Stop"

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$configPath = Join-Path $repositoryRoot "src-tauri/tauri.conf.json"
$compatibilitySourcePath = Join-Path $repositoryRoot "crates/sayall-windows/src/compatibility.rs"
$bundleDirectory = Join-Path $repositoryRoot "target/release/bundle/nsis"
$artifactDirectory = Join-Path $repositoryRoot "artifacts/windows-preview"
$applicationPath = Join-Path $repositoryRoot "target/release/sayall-windows-app.exe"

$config = Get-Content -Raw -Encoding UTF8 $configPath | ConvertFrom-Json
if ($config.productName -ne "无线麦 SayAll") {
    throw "Unexpected productName: $($config.productName)"
}
if ($config.identifier -ne "app.getsayall.remote-mic.windows") {
    throw "Unexpected application identifier: $($config.identifier)"
}
if ($config.bundle.publisher -ne "GetSayAll") {
    throw "Unexpected publisher: $($config.bundle.publisher)"
}
# perMachine 迁移（2026-12-04，PR #488）：安装目录固定 Program Files，配合应用
# 目录 ACL 保护；旧的"必须 currentUser"断言已随产品决策过期。
if ($config.bundle.windows.nsis.installMode -ne "perMachine") {
    throw "NSIS installer must remain a per-machine installation"
}
if ($config.bundle.windows.allowDowngrades -ne $false) {
    throw "Windows installer must reject downgrades"
}
$expectedInstallerHooks = "windows/installer-hooks.nsh"
if ($config.bundle.windows.nsis.installerHooks -ne $expectedInstallerHooks) {
    throw "NSIS installer must reference $expectedInstallerHooks"
}
$configuredResources = @($config.bundle.resources)
if ($configuredResources -notcontains "phone-service/") {
    throw "bundle.resources must carry phone-service/ (phone voice service payload)"
}
$installerHooksPath = Join-Path (Split-Path -Parent $configPath) $expectedInstallerHooks
if (-not (Test-Path -LiteralPath $installerHooksPath -PathType Leaf)) {
    throw "NSIS installer hooks file is missing: $installerHooksPath"
}
$installerHooks = Get-Content -Raw -Encoding UTF8 $installerHooksPath
if ($installerHooks -notmatch '(?m)^!define SAYALL_MINIMUM_WINDOWS_BUILD 17763\r?$') {
    throw "NSIS installer minimum Windows build must remain 17763"
}
if (
    $installerHooks -notmatch 'NSIS_HOOK_PREINSTALL' -or
    $installerHooks -notmatch 'AtLeastBuild' -or
    $installerHooks -notmatch 'SetErrorLevel 1633' -or
    $installerHooks -notmatch '(?m)^\s*Quit\s*$'
) {
    throw "NSIS installer must reject unsupported Windows versions before copying app files"
}
if (
    $installerHooks -notmatch '(?m)^!define SAYALL_DOWNGRADE_ERROR_LEVEL 1638\r?$' -or
    $installerHooks -notmatch 'ReadRegStr \$R8 SHCTX "\$\{UNINSTKEY\}" "DisplayVersion"' -or
    $installerHooks -notmatch 'nsis_tauri_utils::SemverCompare "\$\{VERSION\}" \$R8' -or
    $installerHooks -notmatch 'SetErrorLevel \$\{SAYALL_DOWNGRADE_ERROR_LEVEL\}'
) {
    throw "NSIS preinstall hook must reject silent downgrades before copying app files"
}
if (
    $installerHooks -notmatch 'NSIS_HOOK_POSTINSTALL' -or
    $installerHooks -notmatch 'SYSTEM\\CurrentControlSet\\Services\\VBAudioVACMME' -or
    $installerHooks -notmatch 'ReadRegStr \$R8 HKLM' -or
    $installerHooks -notmatch '\$\{IfNot\} \$\{Silent\}' -or
    $installerHooks -notmatch 'https://vb-audio\.com/Cable/' -or
    $installerHooks -notmatch 'ExecShell "open"'
) {
    throw "NSIS postinstall hook must detect VB-CABLE and offer its official page only in interactive installs"
}
$compatibilitySource = Get-Content -Raw -Encoding UTF8 $compatibilitySourcePath
if ($compatibilitySource -notmatch 'WindowsVersion::new\(10, 0, 17_763\)') {
    throw "Runtime and NSIS minimum Windows versions must both remain Windows 10 build 17763"
}

# ── 安装器许可页（2026-12-03）────────────────────────────────────────────
# 正文快照、语言绑定与强制勾选必须在安装包构建后仍成立。生成脚本存在时
# 一并核对模板渲染结果，避免自定义模板与 hooks 脱节。
$installerLicenseVerifier = Join-Path $PSScriptRoot "verify-installer-license.ps1"
$generatedInstallerNsi = Join-Path $repositoryRoot "target/release/nsis/x64/installer.nsi"
$installerLicenseArgs = @()
if (Test-Path -LiteralPath $generatedInstallerNsi -PathType Leaf) {
    $installerLicenseArgs = @("-GeneratedInstallerNsi", $generatedInstallerNsi)
}
& powershell -NoProfile -ExecutionPolicy Bypass -File $installerLicenseVerifier @installerLicenseArgs
if ($LASTEXITCODE -ne 0) {
    throw "Installer license page verification failed"
}

# ── 载荷集合一致性：彻底 frida-free（2026-12-10）────────────────────────
# Frida Helper 增强轨已退役：安装包只允许携带主程序、MCP 下线提示服务（墓碑）与
# phone-service 资源目录。这里同时做正向（mcp 已暂存）与负向（安装包声明与
# 暂存目录都不得出现 helper/gadget）断言——负向断言是发布门禁的核心。
$srcTauriDir = Split-Path -Parent $configPath
$retiredPayloadNames = @(
    "sayall-helper.exe",
    "sayall-helper-arm64.exe",
    "frida-gadget.dll",
    "frida-gadget-arm64.dll"
)
if ($env:SAYALL_REQUIRE_ARM64_PAYLOAD -eq "1") {
    throw "SAYALL_REQUIRE_ARM64_PAYLOAD is obsolete: the arm64 helper/gadget payloads were retired with the Frida Helper track"
}
foreach ($name in $retiredPayloadNames) {
    if ($configuredResources -contains $name) {
        throw "bundle.resources must not carry the retired Frida Helper payload: $name"
    }
    if (Test-Path -LiteralPath (Join-Path $srcTauriDir $name) -PathType Leaf) {
        throw "retired Frida Helper payload is still staged in src-tauri: $name"
    }
}
# 递归兜底：防止有人把旧载荷塞进 phone-service/ 等会被整目录打包的子目录。
foreach ($pattern in @("sayall-helper*", "frida-gadget*")) {
    foreach ($item in @(Get-ChildItem -LiteralPath $srcTauriDir -Filter $pattern -File -Recurse -ErrorAction SilentlyContinue)) {
        throw "retired Frida Helper payload is still staged under src-tauri: $($item.FullName)"
    }
}
if (-not (Test-Path -LiteralPath (Join-Path $srcTauriDir "sayall-mcp.exe") -PathType Leaf)) {
    throw "sayall-mcp.exe was not staged in src-tauri: $srcTauriDir"
}
if (-not (Test-Path -LiteralPath (Join-Path $srcTauriDir "phone-service") -PathType Container)) {
    throw "phone-service/ resource directory is missing in src-tauri: $srcTauriDir"
}
if (Test-Path -LiteralPath (Join-Path $srcTauriDir "tauri.arm64-payload.conf.json")) {
    throw "tauri.arm64-payload.conf.json is obsolete and must not exist"
}
# 生成版安装脚本（NSIS）是“安装包实际会写哪些文件”的直接证据：不得含旧载荷，
# 且必须包含 MCP。只在构建后存在（本机快速出包/CI 均会生成）。
if (Test-Path -LiteralPath $generatedInstallerNsi -PathType Leaf) {
    $generatedNsi = Get-Content -Raw -Encoding UTF8 $generatedInstallerNsi
    foreach ($name in $retiredPayloadNames) {
        if ($generatedNsi -match [regex]::Escape($name)) {
            throw "generated installer script still copies the retired payload: $name ($generatedInstallerNsi)"
        }
    }
    if ($generatedNsi -notmatch [regex]::Escape("sayall-mcp.exe")) {
        throw "generated installer script does not copy sayall-mcp.exe: $generatedInstallerNsi"
    }
} else {
    Write-Host "warn：未找到生成的 installer.nsi（构建前运行），跳过安装脚本载荷断言"
}
Write-Host "Verified frida-free bundle resources: $($configuredResources -join ', ')"

if (-not (Test-Path -LiteralPath $applicationPath -PathType Leaf)) {
    throw "Release application executable is missing: $applicationPath"
}
$applicationBytes = [System.IO.File]::ReadAllBytes($applicationPath)
if ($applicationBytes.Length -lt 0x100 -or $applicationBytes[0] -ne 0x4D -or $applicationBytes[1] -ne 0x5A) {
    throw "Release application is not a valid PE executable: $applicationPath"
}
$peOffset = [BitConverter]::ToInt32($applicationBytes, 0x3C)
if ($peOffset -lt 0 -or $peOffset + 0x5C -gt $applicationBytes.Length) {
    throw "Release application has an invalid PE header: $applicationPath"
}
if ($applicationBytes[$peOffset] -ne 0x50 -or $applicationBytes[$peOffset + 1] -ne 0x45 -or $applicationBytes[$peOffset + 2] -ne 0 -or $applicationBytes[$peOffset + 3] -ne 0) {
    throw "Release application is missing the PE signature: $applicationPath"
}
$optionalHeaderOffset = $peOffset + 24
$subsystem = [BitConverter]::ToUInt16($applicationBytes, $optionalHeaderOffset + 68)
if ($subsystem -ne 2) {
    throw "Release application must use the Windows GUI subsystem (2), observed $subsystem"
}
Write-Host "Verified Windows GUI subsystem for $([System.IO.Path]::GetFileName($applicationPath))"

$installers = @(Get-ChildItem -Path $bundleDirectory -Filter "*-setup.exe" -File)
if ($installers.Count -ne 1) {
    throw "Expected exactly one NSIS installer, found $($installers.Count)"
}
$installer = $installers[0]
if ($installer.Length -lt 1MB) {
    throw "NSIS installer is unexpectedly small: $($installer.Length) bytes"
}

$signature = Get-AuthenticodeSignature -FilePath $installer.FullName
if ($signature.Status -ne "NotSigned") {
    throw "CI preview must be explicitly unsigned; observed signature status $($signature.Status)"
}

New-Item -ItemType Directory -Force -Path $artifactDirectory | Out-Null
$copiedInstaller = Join-Path $artifactDirectory $installer.Name
Copy-Item -LiteralPath $installer.FullName -Destination $copiedInstaller -Force
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $copiedInstaller).Hash.ToLowerInvariant()
$checksumPath = Join-Path $artifactDirectory "SHA256SUMS.txt"
$utf8WithoutBom = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText($checksumPath, "$hash  $($installer.Name)`n", $utf8WithoutBom)

$metadata = [ordered]@{
    productName = $config.productName
    version = $config.version
    identifier = $config.identifier
    publisher = $config.bundle.publisher
    installer = $installer.Name
    sha256 = $hash
    signatureStatus = $signature.Status.ToString()
    sourceCommit = $env:GITHUB_SHA
    distributionStatus = "unsigned-ci-preview-not-for-public-release"
}
$metadata | ConvertTo-Json | Set-Content -Encoding UTF8 (Join-Path $artifactDirectory "build-metadata.json")

Write-Host "Verified unsigned NSIS preview: $($installer.Name)"
Write-Host "SHA-256: $hash"
