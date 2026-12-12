$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

# 安装器契约测试（2026-12-13）：旧 perUser 版 `.sayall` 关联残留。
#
# 背景：perUser 版安装器把 `.sayall` 关联写在 HKCU；切到 perMachine 后正式关联
# 写在 HKLM。Explorer 解析双击时 HKCU 优先，旧命令指向已被删除的
# `%LOCALAPPDATA%\<产品名>\sayall-windows-app.exe`，双击文件毫无反应
# （2026-12-13 现场实证）。installer-hooks.nsh 的
# SayAllRemoveLegacyUserFileAssociation 只在打开命令逐字等于旧 perUser 路径时
# 清理；用户自定义关联和当前安装的关联一概不动。
#
# 本脚本用 makensis 把**真实的** installer-hooks.nsh 编进一个只执行该宏的小
# 安装器，对 HKCU 注册表夹具跑四种场景：
#   1. perMachine + 旧 perUser 残留  -> 删除
#   2. perMachine + 其他 App 的关联   -> 不动
#   3. perMachine + 没有任何关联      -> 空操作
#   4. currentUser 构建 + 旧路径关联 -> 不动（perUser 安装的有效关联）
# 另外静态断言清理宏已挂进 NSIS_HOOK_POSTINSTALL，且位于旧 perUser 清理之后。
#
# 夹具的 include/!define 顺序与真实 installer.nsi 一致（先 include 钩子，
# 后定义 PRODUCTNAME/INSTALLMODE 等）：钩子宏体内的 !if 必须延迟到插入期
# 求值，否则 perMachine 分支会静默消失、清理永远不执行。
#
# 脚本会保存并恢复当前用户的 HKCU\Software\Classes\.sayall 默认值；测试用的
# ProgID 使用随机名，不会碰用户的真实关联。

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$configPath = Join-Path $repositoryRoot "src-tauri/tauri.conf.json"
$hooksPath = Join-Path $repositoryRoot "src-tauri/windows/installer-hooks.nsh"
$config = [IO.File]::ReadAllText($configPath, [Text.Encoding]::UTF8) | ConvertFrom-Json
$productName = [string]$config.productName
if ([string]::IsNullOrWhiteSpace($productName)) {
    throw "tauri.conf.json 缺少 productName"
}

function Resolve-Makensis {
    $candidates = @()
    if ($env:SAYALL_MAKENSIS) { $candidates += $env:SAYALL_MAKENSIS }
    $candidates += @(
        (Join-Path $env:LOCALAPPDATA "tauri\NSIS\makensis.exe"),
        (Join-Path ${env:ProgramFiles(x86)} "NSIS\makensis.exe"),
        (Join-Path $env:ProgramFiles "NSIS\makensis.exe")
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            return $candidate
        }
    }
    $command = Get-Command makensis -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    throw "未找到 makensis.exe（可用 SAYALL_MAKENSIS 指定）"
}

function Test-RegistryKeyExists([string]$path) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($path)
    if ($null -eq $key) { return $false }
    $key.Close()
    return $true
}

function Get-SayallExtensionDefault {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes\.sayall")
    if ($null -eq $key) { return $null }
    try { return $key.GetValue("") } finally { $key.Close() }
}

function Get-AssociationCommand([string]$progId) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey(
        ("Software\Classes\" + $progId + "\shell\open\command"))
    if ($null -eq $key) { return $null }
    try { return $key.GetValue("") } finally { $key.Close() }
}

function Set-AssociationFixture([string]$progId, [string]$command) {
    $classes = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Software\Classes")
    try {
        $extension = $classes.CreateSubKey(".sayall")
        try {
            $extension.SetValue("", $progId, [Microsoft.Win32.RegistryValueKind]::String)
            $extension.SetValue(($progId + "_backup"), $progId, [Microsoft.Win32.RegistryValueKind]::String)
        } finally { $extension.Close() }
        $commandKey = $classes.CreateSubKey($progId + "\shell\open\command")
        try {
            $commandKey.SetValue("", $command, [Microsoft.Win32.RegistryValueKind]::String)
        } finally { $commandKey.Close() }
    } finally { $classes.Close() }
}

function Remove-AssociationFixture([string]$progId) {
    $extension = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes\.sayall", $true)
    if ($null -ne $extension) {
        try {
            try { $extension.DeleteValue("", $false) } catch { }
            try { $extension.DeleteValue(($progId + "_backup"), $false) } catch { }
        } finally { $extension.Close() }
    }
    $classes = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes", $true)
    if ($null -ne $classes) {
        try {
            try { $classes.DeleteSubKeyTree($progId, $false) } catch { }
        } finally { $classes.Close() }
    }
}

function Invoke-Harness([string]$executable) {
    $process = Start-Process -FilePath $executable -ArgumentList @("/S") -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "安装器夹具执行失败：$executable（exit=$($process.ExitCode)）"
    }
}

function New-Harness([string]$name, [string]$installMode) {
    $nsiPath = Join-Path $workDirectory ($name + ".nsi")
    $exePath = Join-Path $workDirectory ($name + ".exe")
    $hooksInclude = $hooksPath.Replace("/", "\")
    # 与 installer.nsi 一致：钩子先 include，!define 在后。宏体内的 !if 与
    # 变量必须在插入期解析，这个顺序把"定义期求值"的退化路径暴露成本用例失败。
    $lines = @(
        'Unicode true'
        '!include "LogicLib.nsh"'
        'Name "SayAllFileAssociationHarness"'
        ('OutFile "{0}"' -f $exePath)
        'InstallDir "$TEMP\SayAllFileAssociationHarness"'
        'RequestExecutionLevel user'
        'SilentInstall silent'
        ('!include "{0}"' -f $hooksInclude)
        ('!define PRODUCTNAME "{0}"' -f $productName)
        '!define MAINBINARYNAME "sayall-windows-app"'
        ('!define INSTALLMODE "{0}"' -f $installMode)
        '!define UNINSTKEY "Software\SayAllFileAssociationHarness\Uninstall"'
        '!define MANUKEY "Software\SayAllFileAssociationHarness"'
        '!define MANUPRODUCTKEY "Software\SayAllFileAssociationHarness\Product"'
        'Section "Main"'
        '  DetailPrint "SayAll file association harness"'
        '  !insertmacro SayAllRemoveLegacyUserFileAssociation'
        'SectionEnd'
    )
    $content = ($lines -join "`r`n") + "`r`n"
    [IO.File]::WriteAllText($nsiPath, $content, (New-Object System.Text.UTF8Encoding($true)))
    $stdoutPath = Join-Path $workDirectory ($name + ".stdout.log")
    $stderrPath = Join-Path $workDirectory ($name + ".stderr.log")
    # Start-Process 不自动给参数加引号：路径含空格时必须自己带引号。
    $process = Start-Process -FilePath $makensis `
        -ArgumentList @("/INPUTCHARSET", "UTF8", "/V2", ('"{0}"' -f $nsiPath)) `
        -Wait -PassThru -NoNewWindow `
        -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
    if ($process.ExitCode -ne 0) {
        if (Test-Path -LiteralPath $stdoutPath) { Get-Content -LiteralPath $stdoutPath | Write-Host }
        if (Test-Path -LiteralPath $stderrPath) { Get-Content -LiteralPath $stderrPath | Write-Host }
        throw "makensis 编译 $name 失败（exit=$($process.ExitCode)）"
    }
    return $exePath
}

$makensis = Resolve-Makensis
$workDirectory = Join-Path $env:TEMP ("sayall-file-association-test-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $workDirectory | Out-Null

$testProgId = "SayAll.AssocTest." + [guid]::NewGuid().ToString("N")
$otherProgId = "Other.App." + [guid]::NewGuid().ToString("N")
$unrelatedCommand = '"C:\Windows\notepad.exe" "%1"'
$legacyExecutable = Join-Path (Join-Path $env:LOCALAPPDATA $productName) "sayall-windows-app.exe"
$legacyCommand = '"' + $legacyExecutable + '" "%1"'

# 记录原状态：默认值（含类型）；其他值和子键一律不碰。
$extensionExistedBefore = Test-RegistryKeyExists "Software\Classes\.sayall"
$originalDefaultExists = $false
$originalDefaultData = $null
$originalDefaultKind = $null
if ($extensionExistedBefore) {
    $extensionKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes\.sayall")
    if ($null -ne $extensionKey) {
        try {
            if ($extensionKey.GetValueNames() -contains "") {
                $originalDefaultExists = $true
                $originalDefaultData = $extensionKey.GetValue("")
                $originalDefaultKind = $extensionKey.GetValueKind("")
            }
        } finally { $extensionKey.Close() }
    }
}

$failures = New-Object System.Collections.Generic.List[string]
function Assert([bool]$condition, [string]$message) {
    if ($condition) {
        Write-Host ("  PASS  " + $message)
    } else {
        Write-Host ("  FAIL  " + $message) -ForegroundColor Red
        $script:failures.Add($message)
    }
}

try {
    Write-Host "[1/6] 静态检查：清理宏已挂进 NSIS_HOOK_POSTINSTALL"
    $hooksText = [IO.File]::ReadAllText($hooksPath, [Text.Encoding]::UTF8)
    $postIndex = $hooksText.IndexOf("!macro NSIS_HOOK_POSTINSTALL")
    $postEnd = -1
    if ($postIndex -ge 0) { $postEnd = $hooksText.IndexOf("!macroend", $postIndex) }
    $postBody = ""
    if ($postEnd -gt $postIndex -and $postIndex -ge 0) {
        $postBody = $hooksText.Substring($postIndex, $postEnd - $postIndex)
    }
    Assert ($hooksText.Contains("!macro SayAllRemoveLegacyUserFileAssociation")) "installer-hooks.nsh 定义了清理宏"
    $legacyCallIndex = $postBody.IndexOf("!insertmacro SayAllRemoveLegacyPerUserInstall")
    $cleanupCallIndex = $postBody.IndexOf("!insertmacro SayAllRemoveLegacyUserFileAssociation")
    Assert ($cleanupCallIndex -ge 0) "POSTINSTALL 调用了清理宏"
    Assert ($legacyCallIndex -ge 0 -and $cleanupCallIndex -gt $legacyCallIndex) "清理排在旧 perUser 清理之后"

    Write-Host "[2/6] 编译安装器夹具（perMachine / currentUser）"
    $machineHarness = New-Harness "harness-permachine" "perMachine"
    $userHarness = New-Harness "harness-currentuser" "currentUser"
    Write-Host ("  编译通过：{0} / {1}" -f (Split-Path -Leaf $machineHarness), (Split-Path -Leaf $userHarness))

    Write-Host "[3/6] perMachine + 旧 perUser 残留 -> 应删除"
    Set-AssociationFixture $testProgId $legacyCommand
    Invoke-Harness $machineHarness
    Assert ($null -eq (Get-SayallExtensionDefault)) "HKCU .sayall 默认值已清除"
    Assert (-not (Test-RegistryKeyExists ("Software\Classes\" + $testProgId))) "旧 ProgID 键已删除"

    Write-Host "[4/6] perMachine + 其他 App 关联 -> 不动"
    Remove-AssociationFixture $testProgId
    Set-AssociationFixture $otherProgId $unrelatedCommand
    Invoke-Harness $machineHarness
    Assert ((Get-SayallExtensionDefault) -eq $otherProgId) "其他 App 的默认关联未被改动"
    Assert ((Get-AssociationCommand $otherProgId) -eq $unrelatedCommand) "其他 App 的打开命令未被改动"
    Remove-AssociationFixture $otherProgId

    Write-Host "[5/6] perMachine + 没有任何关联 -> 空操作"
    Invoke-Harness $machineHarness
    Assert ($null -eq (Get-SayallExtensionDefault)) "没有关联时保持无默认值"
    Assert (-not (Test-RegistryKeyExists ("Software\Classes\" + $testProgId))) "没有关联时不产生 ProgID"

    Write-Host "[6/6] currentUser 构建 + 旧路径关联 -> 不动"
    Set-AssociationFixture $testProgId $legacyCommand
    Invoke-Harness $userHarness
    Assert ((Get-SayallExtensionDefault) -eq $testProgId) "currentUser 构建不清理关联"
    Assert ((Get-AssociationCommand $testProgId) -eq $legacyCommand) "currentUser 构建不改动打开命令"
    Remove-AssociationFixture $testProgId
} finally {
    try { Remove-AssociationFixture $testProgId } catch { }
    try { Remove-AssociationFixture $otherProgId } catch { }
    try {
        $classes = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Software\Classes")
        try {
            if ($originalDefaultExists) {
                $extension = $classes.CreateSubKey(".sayall")
                try {
                    $extension.SetValue("", $originalDefaultData, $originalDefaultKind)
                } finally { $extension.Close() }
            } else {
                $extension = $classes.OpenSubKey(".sayall", $true)
                if ($null -ne $extension) {
                    try { $extension.DeleteValue("", $false) } finally { $extension.Close() }
                }
            }
            $leftover = $classes.OpenSubKey(".sayall")
            if ($null -ne $leftover) {
                $isEmpty = $false
                try {
                    $isEmpty = ($leftover.GetValueNames().Length -eq 0) -and
                        ($leftover.GetSubKeyNames().Length -eq 0)
                } finally { $leftover.Close() }
                if ((-not $extensionExistedBefore) -and $isEmpty) {
                    $classes.DeleteSubKeyTree(".sayall", $false)
                }
            }
        } finally { $classes.Close() }
    } catch { }
    if (Test-Path -LiteralPath $workDirectory) {
        Remove-Item -LiteralPath $workDirectory -Recurse -Force -ErrorAction SilentlyContinue
    }
}

if ($failures.Count -gt 0) {
    Write-Host ("FAIL: {0} 项断言未通过" -f $failures.Count) -ForegroundColor Red
    exit 1
}
Write-Host "PASS: .sayall 旧 perUser 关联清理（含 perUser 构建保护）"
exit 0
