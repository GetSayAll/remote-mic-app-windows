# 校验 Windows 安装器许可页：正文快照、NSIS 模板与语言绑定。
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify-installer-license.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\verify-installer-license.ps1 -GeneratedInstallerNsi target\release\nsis\x64\installer.nsi
param(
    [string]$GeneratedInstallerNsi = ""
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$licenseDir = Join-Path $repo 'src-tauri\windows\license'
$lockPath = Join-Path $licenseDir 'license.lock.json'
$configPath = Join-Path $repo 'src-tauri\tauri.conf.json'
$hooksPath = Join-Path $repo 'src-tauri\windows\installer-hooks.nsh'
$templatePath = Join-Path $repo 'src-tauri\windows\installer.nsi'

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) { throw $Message }
}

function Get-BodySha256 {
    param([string]$Path)
    $bytes = [IO.File]::ReadAllBytes($Path)
    Assert-True ($bytes.Length -ge 3) "$Path 为空或过短"
    Assert-True ($bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) `
        "$Path 缺少 UTF-8 BOM；NSIS LicenseData 会跳过无 BOM 的 UTF-8 正文"
    $body = New-Object byte[] ($bytes.Length - 3)
    [Array]::Copy($bytes, 3, $body, 0, $body.Length)
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $hash = $sha.ComputeHash($body)
    } finally {
        $sha.Dispose()
    }
    return (($hash | ForEach-Object { $_.ToString('x2') }) -join '')
}

Assert-True (Test-Path $lockPath) "缺少许可快照锁文件：$lockPath"
$lock = Get-Content $lockPath -Raw -Encoding UTF8 | ConvertFrom-Json
Assert-True ($lock.schema -eq 1) "不支持的 license.lock.json schema：$($lock.schema)"
Assert-True ([string]$lock.updated -match '^\d{4}-\d{2}-\d{2}$') "license.lock.json 的 updated 格式无效"

foreach ($name in @('zh-Hans', 'en')) {
    $entry = $lock.languages.$name
    Assert-True ($null -ne $entry) "license.lock.json 缺少语言：$name"
    $file = Join-Path $licenseDir $entry.file
    Assert-True (Test-Path $file) "缺少许可正文：$file"
    $actual = Get-BodySha256 $file
    Assert-True ($actual -eq ([string]$entry.sha256).ToLowerInvariant()) `
        "$name 正文 SHA-256 不匹配：期望 $($entry.sha256)，实际 $actual"
    Write-Host "PASS license $name body-sha256=$actual"
}

$config = Get-Content $configPath -Raw -Encoding UTF8 | ConvertFrom-Json
$nsis = $config.bundle.windows.nsis
Assert-True ($null -ne $nsis) "tauri.conf.json 缺少 bundle.windows.nsis"
Assert-True ($nsis.template -eq 'windows/installer.nsi') `
    "bundle.windows.nsis.template 必须指向 windows/installer.nsi，实际：$($nsis.template)"
Assert-True ($nsis.installerHooks -eq 'windows/installer-hooks.nsh') `
    "bundle.windows.nsis.installerHooks 必须指向 windows/installer-hooks.nsh，实际：$($nsis.installerHooks)"
Write-Host "PASS tauri.conf.json nsis template/hooks"

$hooks = Get-Content $hooksPath -Raw -Encoding UTF8
foreach ($pattern in @(
        'LicenseLangString\s+SAYALL_LICENSE\s+2052\s+"\$\{SAYALL_LICENSE_ZH\}"',
        'LicenseLangString\s+SAYALL_LICENSE\s+1033\s+"\$\{SAYALL_LICENSE_EN\}"',
        'SAYALL_LICENSE_ZH\s+"\$\{__FILEDIR__\}\\license\\zh-Hans\.txt"',
        'SAYALL_LICENSE_EN\s+"\$\{__FILEDIR__\}\\license\\en\.txt"'
    )) {
    Assert-True ($hooks -match $pattern) "installer-hooks.nsh 缺少许可语言绑定：$pattern"
}
Write-Host "PASS installer-hooks.nsh language bindings"

$template = Get-Content $templatePath -Raw -Encoding UTF8
foreach ($pattern in @(
        'MUI_LICENSEPAGE_CHECKBOX',
        'MUI_PAGE_CUSTOMFUNCTION_PRE\s+SkipIfPassive',
        'MUI_PAGE_LICENSE\s+"\$\(SAYALL_LICENSE\)"'
    )) {
    Assert-True ($template -match $pattern) "src-tauri/windows/installer.nsi 缺少许可页约束：$pattern"
}
Write-Host "PASS installer.nsi license gate"

if ($GeneratedInstallerNsi) {
    Assert-True (Test-Path $GeneratedInstallerNsi) "找不到生成的 installer.nsi：$GeneratedInstallerNsi"
    $generated = Get-Content $GeneratedInstallerNsi -Raw -Encoding UTF8
    foreach ($pattern in @(
            'MUI_LICENSEPAGE_CHECKBOX',
            'MUI_PAGE_LICENSE\s+"\$\(SAYALL_LICENSE\)"',
            'installer-hooks\.nsh'
        )) {
        Assert-True ($generated -match $pattern) "生成的 installer.nsi 缺少许可页内容：$pattern"
    }
    Write-Host "PASS generated installer.nsi license page"
}

Write-Host "OK 安装器许可页校验通过"
