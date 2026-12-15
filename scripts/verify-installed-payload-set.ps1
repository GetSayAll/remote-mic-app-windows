param(
    [Parameter(Mandatory = $true)][string]$InstallDirectory,
    [string]$StagedDirectory = (Join-Path (Split-Path -Parent $PSScriptRoot) "src-tauri")
)

# 安装目录载荷集合断言：彻底 frida-free（2026-12-10）
#
# 判据：全新安装与旧 perMachine 覆盖升级后，安装目录都不得存在任何
# frida-gadget*.dll / sayall-helper*.exe（安装器在升级路径显式删除旧载荷，
# 被占用的用 Delete /REBOOTOK 登记重启删除）。同时正向校验：
#   * 本次出包暂存了 sayall-mcp.exe → 安装目录里必须有且哈希一致；
#   * SayAllService/collector 载荷（phone-service/payload）必须随包安装。
#
# 用法（CI 的安装矩阵与本地出包测试调用它）：
#   powershell -File scripts/verify-installed-payload-set.ps1 -InstallDirectory "<安装目录>"
# 失败时抛出异常（独立运行即退出码非零）。
$retiredNames = @(
    "sayall-helper.exe",
    "sayall-helper-arm64.exe",
    "frida-gadget.dll",
    "frida-gadget-arm64.dll"
)
$failures = New-Object System.Collections.Generic.List[string]

foreach ($name in $retiredNames) {
    if (Test-Path -LiteralPath (Join-Path $InstallDirectory $name)) {
        $failures.Add("退役载荷仍在安装目录：$name")
    }
}
# 递归兜底：防止改名/子目录漏检（例如 sayall-helper-v2.exe / frida-gadget-*.dll）。
foreach ($pattern in @("sayall-helper*", "frida-gadget*")) {
    foreach ($item in @(Get-ChildItem -LiteralPath $InstallDirectory -Filter $pattern -File -Recurse -ErrorAction SilentlyContinue)) {
        $failures.Add("退役载荷仍在安装目录：$($item.FullName)")
    }
}

# MCP 下线提示服务（墓碑）：出包暂存了才校验（本机快捷构建可能缺 target/release 产物，
# 但正式出包/CI 一定先跑 stage-bundle-inputs）。
$stagedMcp = Join-Path $StagedDirectory "sayall-mcp.exe"
if (Test-Path -LiteralPath $stagedMcp -PathType Leaf) {
    $installedMcp = Join-Path $InstallDirectory "sayall-mcp.exe"
    if (-not (Test-Path -LiteralPath $installedMcp -PathType Leaf)) {
        $failures.Add("缺少 sayall-mcp.exe：出包暂存了它，安装目录里却没有")
    } else {
        $stagedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $stagedMcp).Hash
        $installedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $installedMcp).Hash
        if ($stagedHash -ne $installedHash) {
            $failures.Add("sayall-mcp.exe 哈希不符：暂存 $stagedHash，安装 $installedHash")
        } else {
            Write-Host "OK：sayall-mcp.exe（SHA-256 一致）"
        }
    }
} else {
    Write-Host "skip：sayall-mcp.exe 本次未暂存（本机快捷构建），跳过哈希比对"
}

# 运行时残留：旧 Helper 进程 / 计划任务 / 运行目录 / 已注入宿主。
# 只删文件不够——旧版注入到 WUDFHost 的 Frida Gadget 必须已被驱逐。
$helperProcesses = @(Get-Process -Name "sayall-helper", "sayall-helper-arm64" -ErrorAction SilentlyContinue)
if ($helperProcesses.Count -gt 0) {
    $failures.Add("旧 Helper 进程仍在运行（PID: $($helperProcesses.Id -join ', ')）")
}
if (Test-Path -LiteralPath "$env:WINDIR\System32\Tasks\SayAll RC003 Helper") {
    $failures.Add("旧 Helper 计划任务仍在：$env:WINDIR\System32\Tasks\SayAll RC003 Helper")
}
foreach ($legacyDir in @(
    "$env:ProgramData\SayAll\rc003-helper",
    "$env:ProgramData\SayAll\rc003-helper.old"
)) {
    if (Test-Path -LiteralPath $legacyDir) {
        $failures.Add("旧 Helper 运行目录仍在：$legacyDir")
    }
}
if (Test-Path -LiteralPath "$env:LOCALAPPDATA\SayAll\rc003-bridge.ini") {
    $failures.Add("旧 Helper 桥接描述文件仍在：$env:LOCALAPPDATA\SayAll\rc003-bridge.ini")
}
$fridaHosts = New-Object System.Collections.Generic.List[string]
foreach ($hostProcess in @(Get-Process -Name "WUDFHost" -ErrorAction SilentlyContinue)) {
    try {
        foreach ($module in @($hostProcess.Modules)) {
            if ($module.ModuleName -match '(?i)^frida-gadget.*\.dll$') {
                $fridaHosts.Add("PID $($hostProcess.Id): $($module.ModuleName)")
            }
        }
    } catch {
        Write-Host "warn：无法读取 WUDFHost（PID $($hostProcess.Id)）的模块列表，无法确认 Frida 是否已驱逐"
    }
}
if ($fridaHosts.Count -gt 0) {
    $failures.Add("WUDFHost 仍加载 Frida Gadget：$($fridaHosts -join '; ')")
}

# SayAllService / ETW 采集器载荷：出包暂存了完整载荷才要求安装目录逐件在场。
$stagedBroker = Join-Path $StagedDirectory "phone-service\payload\PhoneHidBroker.exe"
if (Test-Path -LiteralPath $stagedBroker -PathType Leaf) {
    foreach ($relative in @(
        "phone-service\payload\PhoneHidBroker.exe",
        "phone-service\payload\sayall-bth-etw-collector.exe",
        "phone-service\install-service.ps1"
    )) {
        $path = Join-Path $InstallDirectory $relative
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            $failures.Add("缺少 SayAllService/采集器载荷：$relative")
        }
    }
} else {
    Write-Host "skip：phone-service 本次只有占位（本机快捷构建），跳过服务载荷断言"
}

if ($failures.Count -gt 0) {
    foreach ($item in $failures) { Write-Host "FAIL：$item" }
    throw "安装目录载荷集合不符（$($failures.Count) 项）——安装目录必须彻底 frida-free 且保留 D2 服务载荷"
}
Write-Host "载荷集合断言通过：无 frida/helper 残留，MCP 与 SayAllService 载荷在场"
