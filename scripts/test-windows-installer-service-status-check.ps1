param(
    [string]$ServiceName = "EventLog"
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

# 安装器契约测试（2026-12-22）：服务运行状态复查不得依赖 PATH。
#
# 背景：2.0.1 应用内升级现场。安装器 POSTINSTALL 的 SayAllEnsurePhoneService
# 原先用裸命令 `cmd /c sc.exe query SayAllService | find "RUNNING"` 复查服务状态，
# 其中 cmd / sc / find 都走 PATH 查找。安装器进程继承的 PATH 被第三方工具改写
# （2026-12-22 现场：Git/MSYS 的 find.exe 排在 System32 前面）时，find 报错退出 1，
# 正在运行的服务被写成 service=STOPPED / setup=failed，新版应用据此误报
# 「上次安装没有完成」。
#
# 本脚本用 makensis 把真实的 installer-hooks.nsh 编进一个只执行
# SayAllQueryPhoneServiceRunning 的最小安装器，并对一台正在运行的服务复查：
#   1. 正常 PATH -> RUNNING（基线）；
#   2. PATH 最前面放三个永远 exit 1 的假 cmd.exe / sc.exe / find.exe -> 仍 RUNNING，
#      证明复查只用 $SYSDIR 绝对路径，完全不受 PATH 影响。
# 另做静态断言：复查宏只用 $SYSDIR 绝对路径，且 SayAllEnsurePhoneService 已挂接。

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

function Invoke-Makensis([string]$nsiPath) {
    $baseName = [IO.Path]::GetFileNameWithoutExtension($nsiPath)
    $stdoutPath = Join-Path $workDirectory ($baseName + ".stdout.log")
    $stderrPath = Join-Path $workDirectory ($baseName + ".stderr.log")
    # Start-Process 不自动给参数加引号：路径含空格时必须自己带引号。
    $process = Start-Process -FilePath $makensis `
        -ArgumentList @("/INPUTCHARSET", "UTF8", "/V2", ('"{0}"' -f $nsiPath)) `
        -Wait -PassThru -NoNewWindow `
        -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
    if ($process.ExitCode -ne 0) {
        if (Test-Path -LiteralPath $stdoutPath) { Get-Content -LiteralPath $stdoutPath | Write-Host }
        if (Test-Path -LiteralPath $stderrPath) { Get-Content -LiteralPath $stderrPath | Write-Host }
        throw "makensis 编译 $baseName 失败（exit=$($process.ExitCode)）"
    }
}

function New-NsiFile([string]$path, [string[]]$lines) {
    $content = ($lines -join "`r`n") + "`r`n"
    [IO.File]::WriteAllText($path, $content, (New-Object System.Text.UTF8Encoding($true)))
}

function Invoke-Harness([string]$executable, [string]$pathPrefix) {
    $savedPath = $env:PATH
    try {
        if ($pathPrefix) { $env:PATH = $pathPrefix + ";" + $savedPath }
        $process = Start-Process -FilePath $executable -ArgumentList @("/S") -Wait -PassThru
        if ($process.ExitCode -ne 0) {
            throw "安装器夹具执行失败：$executable（exit=$($process.ExitCode)）"
        }
    } finally {
        $env:PATH = $savedPath
    }
}

function Read-HarnessResult([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) {
        throw "安装器夹具未写出复查结果：$path"
    }
    $values = @{}
    foreach ($line in (Get-Content -LiteralPath $path)) {
        $separator = $line.IndexOf("=")
        if ($separator -gt 0) {
            $values[$line.Substring(0, $separator)] = $line.Substring($separator + 1)
        }
    }
    return $values
}

$makensis = Resolve-Makensis
$workDirectory = Join-Path $env:TEMP ("sayall-service-status-test-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $workDirectory | Out-Null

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
    Write-Host "[1/6] 静态检查：复查宏只用 `$SYSDIR 绝对路径且已挂进服务部署宏"
    $hooksText = [IO.File]::ReadAllText($hooksPath, [Text.Encoding]::UTF8)
    $macroStart = $hooksText.IndexOf("!macro SayAllQueryPhoneServiceRunning")
    $macroBody = ""
    if ($macroStart -ge 0) {
        $macroEnd = $hooksText.IndexOf("!macroend", $macroStart)
        if ($macroEnd -gt $macroStart) {
            $macroBody = $hooksText.Substring($macroStart, $macroEnd - $macroStart)
        }
    }
    $ensureStart = $hooksText.IndexOf("!macro SayAllEnsurePhoneService")
    $ensureBody = ""
    if ($ensureStart -ge 0) {
        $ensureEnd = $hooksText.IndexOf("!macroend", $ensureStart)
        if ($ensureEnd -gt $ensureStart) {
            $ensureBody = $hooksText.Substring($ensureStart, $ensureEnd - $ensureStart)
        }
    }
    Assert ($macroStart -ge 0) "installer-hooks.nsh 定义了 SayAllQueryPhoneServiceRunning"
    Assert ($macroBody.Contains('"$SYSDIR\cmd.exe" /c')) "复查用绝对路径调用 cmd.exe"
    Assert ($macroBody.Contains('"$SYSDIR\sc.exe" query')) "复查用绝对路径调用 sc.exe"
    Assert ($macroBody.Contains('"$SYSDIR\find.exe" "RUNNING"')) "复查用绝对路径调用 find.exe"
    Assert (-not $macroBody.Contains("'cmd /c sc.exe")) "复查不含依赖 PATH 的裸 cmd / sc 命令"
    Assert ($ensureBody.Contains('!insertmacro SayAllQueryPhoneServiceRunning "SayAllService"')) "SayAllEnsurePhoneService 挂接了复查宏"

    Write-Host "[2/6] 编译坏 PATH 夹具（cmd.exe / sc.exe / find.exe 恒 exit 1）"
    $stubNsi = Join-Path $workDirectory "poison-stub.nsi"
    $stubExe = Join-Path $workDirectory "poison-stub.exe"
    New-NsiFile $stubNsi @(
        'Unicode true'
        'Name "SayAllPoisonStub"'
        ('OutFile "{0}"' -f $stubExe)
        'InstallDir "$TEMP\SayAllPoisonStub"'
        'RequestExecutionLevel user'
        'SilentInstall silent'
        'Function .onInit'
        '  SetErrorLevel 1'
        '  Quit'
        'FunctionEnd'
        'Section'
        'SectionEnd'
    )
    Invoke-Makensis $stubNsi
    $poisonDirectory = Join-Path $workDirectory "poison-bin"
    New-Item -ItemType Directory -Force -Path $poisonDirectory | Out-Null
    foreach ($name in @("cmd.exe", "sc.exe", "find.exe")) {
        Copy-Item -LiteralPath $stubExe -Destination (Join-Path $poisonDirectory $name) -Force
    }
    $stubCheck = Start-Process -FilePath (Join-Path $poisonDirectory "find.exe") -ArgumentList @('/S', 'RUNNING') -Wait -PassThru
    if ($stubCheck.ExitCode -ne 1) {
        throw "坏 PATH 夹具没有按预期 exit 1（exit=$($stubCheck.ExitCode)）"
    }
    Write-Host "  坏 PATH 夹具就绪"

    Write-Host "[3/6] 确认被测服务正在运行"
    $service = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
    if ($null -eq $service -or $service.Status -ne "Running") {
        throw "夹具需要一台正在运行的服务做对照：$ServiceName"
    }
    Write-Host ("  使用服务：{0}（{1}）" -f $ServiceName, $service.Status)

    Write-Host "[4/6] 编译复查夹具（真实 installer-hooks.nsh）"
    $resultPath = Join-Path $workDirectory "result.txt"
    $harnessNsi = Join-Path $workDirectory "service-status-harness.nsi"
    $harnessExe = Join-Path $workDirectory "service-status-harness.exe"
    $hooksInclude = $hooksPath.Replace("/", "\")
    # 与 installer.nsi 一致：钩子先 include，!define 在后。
    New-NsiFile $harnessNsi @(
        'Unicode true'
        '!include "LogicLib.nsh"'
        'Name "SayAllServiceStatusHarness"'
        ('OutFile "{0}"' -f $harnessExe)
        'InstallDir "$TEMP\SayAllServiceStatusHarness"'
        'RequestExecutionLevel user'
        'SilentInstall silent'
        ('!include "{0}"' -f $hooksInclude)
        ('!define PRODUCTNAME "{0}"' -f $productName)
        '!define MAINBINARYNAME "sayall-windows-app"'
        '!define INSTALLMODE "perMachine"'
        '!define UNINSTKEY "Software\SayAllServiceStatusHarness\Uninstall"'
        '!define MANUKEY "Software\SayAllServiceStatusHarness"'
        '!define MANUPRODUCTKEY "Software\SayAllServiceStatusHarness\Product"'
        'Section "Main"'
        ('  !insertmacro SayAllQueryPhoneServiceRunning "{0}"' -f $ServiceName)
        ('  FileOpen $0 "{0}" w' -f $resultPath)
        '  FileWrite $0 "running=$R7$\r$\n"'
        '  FileWrite $0 "state=$R8$\r$\n"'
        '  FileClose $0'
        'SectionEnd'
    )
    Invoke-Makensis $harnessNsi
    Write-Host "  编译通过：service-status-harness.exe"

    Write-Host "[5/6] 正常 PATH -> RUNNING（基线）"
    Invoke-Harness $harnessExe ""
    $baseline = Read-HarnessResult $resultPath
    Assert ($baseline["running"] -eq "1") "基线复查判定服务在运行（running=$($baseline["running"])）"
    Assert ($baseline["state"] -eq "RUNNING") "基线复查状态为 RUNNING（state=$($baseline["state"])）"

    Write-Host "[6/6] PATH 首位是恒失败的假 cmd/sc/find -> 仍 RUNNING"
    Remove-Item -LiteralPath $resultPath -Force -ErrorAction SilentlyContinue
    Invoke-Harness $harnessExe $poisonDirectory
    $poisoned = Read-HarnessResult $resultPath
    Assert ($poisoned["running"] -eq "1") "坏 PATH 下复查仍判定服务在运行（running=$($poisoned["running"])）"
    Assert ($poisoned["state"] -eq "RUNNING") "坏 PATH 下复查状态仍为 RUNNING（state=$($poisoned["state"])）"
} finally {
    if (Test-Path -LiteralPath $workDirectory) {
        Remove-Item -LiteralPath $workDirectory -Recurse -Force -ErrorAction SilentlyContinue
    }
}

if ($failures.Count -gt 0) {
    Write-Host ("FAIL: {0} 项断言未通过" -f $failures.Count) -ForegroundColor Red
    exit 1
}
Write-Host "PASS: 服务运行状态复查不依赖 PATH"
exit 0
