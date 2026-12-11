# 本地测试包：静默安装 + 静态校验（哈希 / 修订号 / 行为标记）+ 启动截图 + 诊断日志尾部。
#
# 判据（全部用可观察副作用，而不是安装器退出码）：
# - 安装后的 app exe 与构建产物对齐；app exe 允许 3 字节 UNK→NSS 安装期补丁差；
# - -ExpectRevision 断言内嵌修订号 = 当前 HEAD（bundle 内嵌的是构建时的 git HEAD）；
# - -ExpectAppMarker 断言二进制里含指定行为标记字符串；
# - **彻底 frida-free**（2026-12-10）：安装目录不得存在 sayall-helper*.exe /
#   frida-gadget*.dll（verify-installed-payload-set.ps1 负向断言）；
#   同时保留 sayall-mcp 与 SayAllService/采集器载荷的正向校验。
#
# 前置：perMachine 安装（Program Files）需要管理员权限；同一版本重装会被安装器拒绝
# （exit 2），所以升级测试请让包版本高于已安装版本。本脚本会先请已安装实例优雅退出。
#
# 依赖一次成功构建的同仓库产物：target\release\sayall-windows-app.exe、
# src-tauri\sayall-mcp.exe（staging 落地）；phone-service 完整载荷可选。
#
# 用法（管理员 PowerShell）：
#   powershell -File scripts\verify-local-test-install.ps1 -ExpectRevision
#   powershell -File scripts\verify-local-test-install.ps1 -ExpectRevision -ExpectAppMarker voice_gate_sent
param(
    [string]$Setup = "",
    [switch]$ExpectRevision,
    [string[]]$ExpectAppMarker = @(),
    [int]$ScreenshotWidth = 1150,
    [int]$ScreenshotHeight = 1500,
    [switch]$NoLaunch
)

$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [System.Text.Encoding]::UTF8 } catch {}

$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo
$py = Join-Path $repo "scripts\verify-binary-markers.py"
$failures = @()
function Check([string]$Name, [bool]$Ok, [string]$Detail = "") {
    $tag = if ($Ok) { "PASS" } else { "FAIL"; $script:failures += $Name }
    Write-Host ("  [{0}] {1} {2}" -f $tag, $Name, $Detail)
}

# ---- 1. 找安装包与安装目录（perMachine：Program Files + 卸载表） ----
if (-not $Setup) {
    $setupDir = Join-Path $repo "target\release\bundle\nsis"
    $Setup = (Get-ChildItem $setupDir -Filter "*.exe" -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
}
if (-not $Setup -or -not (Test-Path $Setup)) { throw "找不到安装包：$Setup" }
Write-Host ("SETUP : " + $Setup)

$config = Get-Content -Raw -Encoding UTF8 (Join-Path $repo "src-tauri\tauri.conf.json") | ConvertFrom-Json
function Get-InstallLocationFromUninstallEntry {
    $roots = @(
        "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
        "HKCU:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
    )
    foreach ($root in $roots) {
        if (-not (Test-Path $root)) { continue }
        foreach ($key in Get-ChildItem $root -ErrorAction SilentlyContinue) {
            $entry = Get-ItemProperty $key.PSPath -ErrorAction SilentlyContinue
            if ($null -eq $entry) { continue }
            if ($entry.DisplayName -eq $config.productName -and $entry.Publisher -eq $config.bundle.publisher) {
                if ($entry.InstallLocation) {
                    return [IO.Path]::GetFullPath($entry.InstallLocation.Trim().Trim('"')).TrimEnd('\')
                }
            }
        }
    }
    $fallback = Join-Path $env:ProgramFiles $config.productName
    if (Test-Path (Join-Path $fallback "sayall-windows-app.exe")) { return $fallback }
    return $null
}

$appDir = Get-InstallLocationFromUninstallEntry
if (-not $appDir -or -not (Test-Path (Join-Path $appDir "sayall-windows-app.exe"))) {
    throw "找不到已安装的 SayAll（Program Files 或卸载表）"
}
Write-Host ("APPDIR: " + $appDir)

# ---- 2. 请已安装实例优雅退出后静默安装（同一版本重装会被拒绝） ----
$running = @(Get-CimInstance Win32_Process -Filter "Name='sayall-windows-app.exe'" -ErrorAction SilentlyContinue)
if ($running.Count -gt 0) {
    Write-Host "检测到正在运行的 SayAll，先请求优雅退出（安装器同名事件）…"
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class SayAllExitEvent {
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr OpenEvent(uint access, bool inherit, string name);
  [DllImport("kernel32.dll")] public static extern bool SetEvent(IntPtr handle);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
}
"@
    $evt = [SayAllExitEvent]::OpenEvent(0x0002, $false, "Local\SayAll-GracefulExit")
    if ($evt -ne [IntPtr]::Zero) {
        [void][SayAllExitEvent]::SetEvent($evt)
        [void][SayAllExitEvent]::CloseHandle($evt)
    }
    $deadline = (Get-Date).AddSeconds(20)
    while ((Get-Date) -lt $deadline -and @(Get-CimInstance Win32_Process -Filter "Name='sayall-windows-app.exe'" -ErrorAction SilentlyContinue).Count -gt 0) {
        Start-Sleep -Milliseconds 500
    }
    @(Get-CimInstance Win32_Process -Filter "Name='sayall-windows-app.exe'" -ErrorAction SilentlyContinue) | ForEach-Object {
        if ($_.ExecutablePath -like (Join-Path $appDir '*')) { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    }
}

$p = Start-Process -FilePath $Setup -ArgumentList "/S" -Wait -PassThru
Write-Host ("INSTALL_RC=" + $p.ExitCode + "（仅记录；成败以哈希判据为准）")
Start-Sleep -Seconds 6

$instExe = Join-Path $appDir "sayall-windows-app.exe"
$instMcp = Join-Path $appDir "sayall-mcp.exe"
$srcExe = Join-Path $repo "target\release\sayall-windows-app.exe"
# 以“出包时实际暂存”的文件为判据（出包机可能已清理 target\release，但包内仍携带 MCP）。
$srcMcp = Join-Path $repo "src-tauri\sayall-mcp.exe"

# ---- 3. 二进制对齐 ----
Write-Host "二进制对齐："
$diff = (& python $py diff $instExe $srcExe) | Out-String
Check "app exe 差 3 字节（UNK→NSS）" ($diff -match "differing_bytes=3") ($diff.Trim())
if (Test-Path $srcMcp) {
    $m1 = & python $py sha $instMcp
    $m2 = & python $py sha $srcMcp
    Check "sayall-mcp 哈希对齐" ($m1 -eq $m2) ("installed=" + $m1 + " staged=" + $m2)
} else {
    Check "sayall-mcp 未随包安装" (-not (Test-Path $instMcp)) "出包未暂存 sayall-mcp.exe，安装目录也不应有残留"
}

# ---- 3b. frida-free 与 D2 载荷集合（fresh install 与升级共用同一断言） ----
# 独立进程调用：子脚本失败退出码必须真实反映到这里，不依赖同会话 $LASTEXITCODE。
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "verify-installed-payload-set.ps1") -InstallDirectory $appDir
if ($LASTEXITCODE -ne 0) { $failures += "frida-free 载荷集合断言" }

# ---- 4. 修订号与行为标记 ----
if ($ExpectRevision) {
    $rev = (& git -C $repo rev-parse HEAD).Trim()
    $cnt = [int](& python $py count $instExe $rev)
    Check ("内嵌修订号 " + $rev.Substring(0, 8)) ($cnt -ge 1) ("count=" + $cnt)
}
foreach ($m in $ExpectAppMarker) {
    $cnt = [int](& python $py count $instExe $m)
    Check ("app 标记 " + $m) ($cnt -ge 1) ("count=" + $cnt)
}

# ---- 5. 启动 + 窗口截图（PrintWindow，不合成输入） ----
if (-not $NoLaunch) {
    $app = Start-Process -FilePath $instExe -PassThru
    Write-Host ("LAUNCH_PID=" + $app.Id)
    Start-Sleep -Seconds 14
    $app.Refresh()
    $h = $app.MainWindowHandle
    if (-not $h -or $h -eq 0) {
        $app = Get-Process -Id $app.Id -ErrorAction SilentlyContinue
        if ($app) { $app.Refresh(); $h = $app.MainWindowHandle }
    }
    Write-Host ("MAIN_WINDOW_HANDLE=" + $h)
    if ($h -and $h -ne 0) {
        Add-Type -AssemblyName System.Drawing
        Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class W32 {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int X, int Y, int cx, int cy, uint flags);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
        $r0 = New-Object 'W32+RECT'
        [void][W32]::GetWindowRect($h, [ref]$r0)
        # 临时拉高窗口让整页渲染（非输入注入），拍完还原原尺寸
        [void][W32]::SetWindowPos($h, [IntPtr]::Zero, 0, 0, $ScreenshotWidth, $ScreenshotHeight, 0x0046)
        Start-Sleep -Seconds 4
        $r = New-Object 'W32+RECT'
        [void][W32]::GetWindowRect($h, [ref]$r)
        $w = $r.Right - $r.Left; $ht = $r.Bottom - $r.Top
        $bmp = New-Object System.Drawing.Bitmap($w, $ht)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $g.GetHdc()
        $ok = [W32]::PrintWindow($h, $hdc, 2)
        $g.ReleaseHdc($hdc)
        $g.Dispose()
        $png = Join-Path $env:TEMP ("sayall-installed-" + (Get-Date -Format "HHmmss") + ".png")
        $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
        Check "窗口截图" ([bool]$ok -and (Test-Path $png)) ("-> " + $png)
        [void][W32]::SetWindowPos($h, [IntPtr]::Zero, $r0.Left, $r0.Top, ($r0.Right - $r0.Left), ($r0.Bottom - $r0.Top), 0x0044)
    } else {
        Check "窗口截图" $false "拿不到 MainWindowHandle"
    }
}

# ---- 6. 诊断日志尾部（运行修订号 / 关键链路现场） ----
$diag = Join-Path $env:LOCALAPPDATA "SayAll\Logs\sayall-diagnostic.log"
if (Test-Path $diag) {
    Write-Host "诊断日志尾部："
    Get-Content $diag -Tail 12 | ForEach-Object { Write-Host ("  " + $_) }
} else {
    Write-Host ("（未找到诊断日志：" + $diag + "）")
}

Write-Host ""
if ($failures.Count -gt 0) {
    Write-Host ("FAILED：" + ($failures -join "; ")) -ForegroundColor Red
    exit 1
}
Write-Host "PASS：安装校验全部通过（frida-free）"
exit 0
