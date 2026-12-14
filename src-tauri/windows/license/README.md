# 安装器许可页正文

`zh-Hans.txt` 与 `en.txt` 是 Mac PKG 安装器许可页所用隐私政策的逐字快照，
来源为 `HD838A/remote-mic-app` 的 `origin/main`（快照提交、路径和 SHA-256 见
`license.lock.json`）。安装器根据语言选择对应文件；正文不要在 Windows 仓库手工改写。

## 为什么文件带 UTF-8 BOM

NSIS 的 `LicenseData` 在 Unicode 安装器中无法可靠识别无 BOM 的 UTF-8 正文
（2026-12-03 用测试安装器实测：无 BOM 的中文正文会使许可页被跳过）。因此仓库内
两份快照都以 UTF-8 BOM 保存；`license.lock.json` 里的 `sha256` 是**去掉 BOM 后**
的正文字节哈希，与 Mac 仓库锁文件一致。校验脚本会先剥离 BOM 再比对。

## 更新流程

Mac 仓库更新 `packaging/virtual-mic-driver/distribution/Resources/{zh-Hans,en}.lproj/License.txt`
后，在 Windows 仓库重新同步两份快照、更新 `license.lock.json` 的 `updated`、`source_commit`
和哈希，然后运行：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/verify-installer-license.ps1
```

许可页只在图形安装器中显示；`/S`、被动更新和命令行安装会跳过该页，不能作为
用户已同意的证据。
