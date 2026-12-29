# 无线麦 SayAll Windows 发布流程

本流程将参考仓库的发布不变量改写为 Windows 版本，适用于公开 Preview、Stable 及应用内更新资产。

## 发布不变量

- **出包/编译前置**：`src-tauri/tauri.conf.json` 的 `bundle.resources` 声明了
  `sayall-mcp.exe` 与 `phone-service/`，其中 MCP 可执行文件**不入库**（见 `.gitignore`）。
  tauri-build 在**编译期**就校验资源路径存在，所以任何会编译 `src-tauri` 的环境
  （本机出包、CI verify、发布流程）都必须先执行 `node scripts/stage-bundle-inputs.cjs`
  ——它构建 MCP 下线提示服务（sayall-mcp.exe 墓碑）并复用 `stage-bundle-resources.cjs` 落地。
  **2026-12-10 起安装包彻底 frida-free**：Frida Helper 增强轨
  （`sayall-helper*.exe` / `frida-gadget*.dll` / arm64 双载荷）已退役，
  `bundle.resources`、staging 与安装器都不得再引用或携带这些文件；
  `scripts/verify-windows-bundle.ps1` 与 `scripts/verify-installed-payload-set.ps1`
  都含负向断言（详见下方「彻底 frida-free」节）。
- **前端资源必须嵌入主程序**：出包后必须运行 `scripts/verify-frontend-embedded.ps1`
  （本机出包用 `-Executable` / `-FrontendDirectory` 指向实际产物与 `dist-build-*`；
  CI verify / installer / release 三个 workflow 已各自接入同一脚本）。补丁
  `build.frontendDist` 必须写**相对路径**（相对 `src-tauri`）；Windows 绝对路径
  （`D:/...`）会被 tauri 按 URL 解析成单字母 scheme（`d:`），资源被静默跳过嵌入，
  应用界面会变成目录列表，而哈希、签名、内嵌修订号全部正常（2026-10-03 本机实测）。
  该检查有阳性对照：对未嵌入的 exe 必须失败。
- 默认交付物是本地测试包。先在本机生成测试安装器，报告其路径和校验值，并完成与改动风险相称的本地安装、升级、启动和功能验证。
- **本地出包必须刷新服务载荷（2026-12-05 实测教训）**：本机快捷出包会一并把
  `src-tauri/phone-service/payload` 打进安装包；跳过 staging 会让**旧版手机语音服务 /
  ETW 采集器**入包（曾导致 ETW 派发回退到 1.3s：包里的采集器没有 100ms flush）。
  出包前先运行 `node scripts/stage-phone-service.cjs`（dotnet + cargo 产物 + 采集器），
  并用哈希核对：
  `Get-FileHash src-tauri/phone-service/payload/sayall-bth-etw-collector.exe` 与
  `target/release/sayall-bth-etw-collector.exe` 一致；服务侧改动还要确认
  `payload/phone-hid-broker-service.exe` 的时间戳晚于最后一次服务代码改动。
  CI 的 verify/installer/release 走完整 staging，不受此条影响——本条规定只针对本机
  快捷出包（`beforeBundleCommand` 置空的构建方式）。
- 本地验证通过后必须停在“可发布”状态；不得自行创建发布 Tag、GitHub Release、发布草稿或上传发布资产。只有用户在收到验证结果后明确要求“发布预览版”，才获得本次发布授权。“继续”“做完”“合入 main”等指令本身不构成发布授权。
- 发布源必须是已合入远端 `main` 的精确 SHA；开始前 `git fetch origin main`，发布 worktree 必须干净且与该 SHA 一致。
- 发布成功后，在本仓库根目录 `updates.json` 补充对应 `windows` 条目（`version` 和 `channel=preview|release`）；官网仓库随后汇总。该补充是发布后的记录，不阻塞构建或 Release；正式版晋升成功后补 `release` 条目。`sync-windows-cdn-after-release` 在 release 事件后用 `scripts/update-updates-json.mjs` 自动生成只改 `updates.json` 的 PR；`reconcile-windows-cdn` 每 30 分钟的巡检会在事件被抑制时补记录。只有仓库启用 auto-merge 且分支保护允许时才自动合入，否则保留 PR 待人工处理；若组织策略禁止 GitHub Actions 创建 PR，则保留 `automation/updates-json` 分支并输出 compare 链接，由人工一键创建 PR。
- `main` 不直接开发或 push，版本、Release Notes、脚本和文档均通过普通 PR 合入。
- Preview 的 CI 未签名 NSIS artifact 只能用于受限验收，不能宣称为公开可信安装包；公开分发需同时满足 Authenticode（若流程已启用）、updater minisign 签名、SHA-256 和来源元数据要求。
- Tag、Release Notes、资产和 `latest.json` 建立后视为不可变。内容变化回到普通 PR，使用新版本/Build；不得覆盖旧 Tag 或资产。

## 安装器许可页（2026-12-03）

- 图形安装器在欢迎页之后显示许可页；正文是 Mac PKG 安装器所用隐私政策的逐字快照
  （`src-tauri/windows/license/zh-Hans.txt`、`en.txt`），按安装器语言选择。用户必须勾选
  本语言的“我接受”复选框才能继续；未勾选时 `Next`/`安装` 保持禁用。许可页正文不手工改写。
- `src-tauri/windows/installer.nsi` 是 Tauri CLI 2.12.4 默认模板的逐字副本，唯一本地改动是
  许可页改用 `$(SAYALL_LICENSE)` 并启用 `MUI_LICENSEPAGE_CHECKBOX`。升级
  `@tauri-apps/cli` 时必须重新从对应 tag 同步该模板并重新应用这一处改动，否则会丢失
  上游模板修复或与新 CLI 生成逻辑脱节；`scripts/verify-windows-bundle.ps1` 会检查绑定。
- 正文快照的更新日期、来源提交和正文 SHA-256 固定在
  `src-tauri/windows/license/license.lock.json`。该哈希是去掉 UTF-8 BOM 后的正文字节；
  仓库内文件必须带 BOM，否则 NSIS `LicenseData` 会跳过许可页（2026-12-03 实测）。
  Mac 仓库政策更新后，重新同步两份快照、更新锁文件，并运行
  `scripts/verify-installer-license.ps1`；签名发布前还应按 Mac 的 `--remote` 流程核对
  官网当前政策与快照一致（Windows 侧尚未接线上校验，属发布前人工步骤）。
- 边界：`/S`、被动更新（`/P`）和命令行安装不会显示许可页，不能作为用户已同意的证据；
  许可页只在图形安装器中生效。

## 彻底 frida-free（2026-12-10）

- **交付形态**：主程序、安装器和更新通道仍是 **x64 单包单通道**（Windows 11 ARM64 以
  仿真运行）。安装包只携带主程序、MCP 下线提示服务（sayall-mcp.exe，仅返回删除提示）与 `phone-service/`；
  **不携带**任何 Frida Gadget、注入式助手或 arm64 双载荷。
- **普通键/三键/语音主路径**：D2（键盘子设备改绑 HIDClass + BthPort ETW +
  SayAllService/采集器）与 ATVV 语音链路；不再依赖 `WUDFHost` 内的 Frida 注入。
- **打包与校验**：
  - `src-tauri/tauri.conf.json` 的 `bundle.resources` 不得出现
    `sayall-helper*.exe` / `frida-gadget*.dll`；
  - `tauri.arm64-payload.conf.json` 已删除，`SAYALL_REQUIRE_ARM64_PAYLOAD`
    不再适用（设了会硬失败，防止旧流水线误用）；
  - `scripts/verify-windows-bundle.ps1` 对配置与暂存目录做负向断言；
  - `scripts/verify-installed-payload-set.ps1` 对安装目录做负向断言
    （fresh install 与旧 perMachine 覆盖升级共用），并正向校验 MCP 与
    SayAllService/采集器载荷。
- **升级/卸载清理（覆盖安装、应用内升级、卸载同一套）**：
  - 阶段一（PREINSTALL）：发现旧痕迹时写停用信号、`schtasks /end`、有界等待，
    再以提权 `taskkill` 兜底并删除 `SayAll RC003 Helper` 计划任务；
  - 阶段二（POSTINSTALL / PREUNINSTALL）：调用随包采集器
    `--cleanup-frida-host` 驱逐**仍映射 `frida-gadget*.dll` 的 WUDFHost**
    （只触碰真正加载过旧 Gadget 的宿主；结论写入
    `%ProgramData%\SayAllService\legacy-frida-cleanup.log`），随后删除运行目录
    （含历史 `rc003-helper.old` 墓碑）、`rc003-bridge.ini` 与退役信号，并删除
    `$INSTDIR` 下四个旧载荷；被占用的用 `Delete /REBOOTOK` 登记下次重启删除。
  - 新机器/已清理机器：宿主扫描零命中，文件删除全部空操作；不产生额外重启提示。
- **边界（deferred）**：Windows 11 ARM64 上的 D2 改绑/ETW 尚未真机验收；
  RC001/RC003 真机回归仍按 `Testing/` 下的用例逐型号记录。

## 版本号唯一来源（2026-09-30 收敛）

- 应用版本号**只写在** `src-tauri/tauri.conf.json` 的 `version`。安装包文件名、exe 的
  版本资源、关于页显示、更新器比较、诊断日志的 `app_version` 全部由它派生。
- 改版本号 = 改这一行。`Cargo.lock` 里的 crate 版本是占位 `0.0.0`，不随应用版本变化，
  因此发布只需一个文件的一行 diff。
- 不要在两处维护版本号：`Cargo.toml` 的 `[workspace.package] version` 是内部 crate 的
  占位值，`package.json` 不再带 `version`。把版本号写回这两处既不会改变产物，又会让
  安装包/关于页与仓库里的数字重新漂移。
- 守卫：`src-tauri` 的单元测试 `app_version_comes_from_tauri_config` 核对运行期
  `package_info().version` 与 config 一致（删掉 config 的 `version` 会同时丢掉 exe 的
  版本资源并让测试失败）；`generate-updater-manifest.ps1` 继续强制 Tag 与 config 版本一致。

## 官方完整包（私有组件二进制依赖）

公开仓可以单独从公开源码构建 `public-only` 版本（CI / 贡献者，无需任何私有权限）。
带私有组件的官方完整包不在公开仓编译私有源码：由公开仓 Release workflow 读取
`config/windows-private-dependency.json`（私有仓、私有 tag `windows-app-<version>`、
版本、`hostCommit`、资产名、ZIP SHA-256）：

1. 用 `SAYALL_PRIVATE_RELEASE_READ_TOKEN`（只读、仅私有平台仓）下载私有 Release
   资产 `SayAll-Windows-private-<version>.zip`；
2. `scripts/prepare-private-windows-artifact.ps1` 校验 pin、ZIP SHA-256、
   provenance（release/production、三项密钥与前端嵌入断言）、内嵌
   `source_revision=<hostCommit>`、全部前端资源键、`bundle-overrides.json` 仅含
   `bundle.fileAssociations`，并把 exe 放到 `target/release/sayall-windows-app.exe`；
   同时要求公开源码树相对 `hostCommit` 只改了发布元数据（版本、pin、文档、发布脚本）；
3. `pnpm tauri bundle --bundles nsis --ci --no-binary-patching --config target/private-windows-bundle-overrides.json`
   用正式 `TAURI_SIGNING_PRIVATE_KEY` 生成安装器与 `.sig`（不重新编译 exe，不改二进制）；
4. `generate-updater-manifest.ps1` 生成 `latest.json`/ASCII 资产，随后
   `scripts/verify-public-release-boundary.ps1` 校验上传面只有四个公开资产、exe 哈希
   未变、内嵌修订号与前端资源仍在、更新清单与签名一致；
5. 创建公开仓 Draft Release，人工核对后 Publish；更新检查与 CDN 同步沿用现有流程。

改动公开应用源码后必须重新从新的宿主提交构建并发布私有二进制；只改版本/pin/文档
时可直接沿用既有私有发布。发布顺序：私有仓先打 `windows-app-<version>` tag 并上传
4 个资产，公开仓再合入版本/pin PR 并推 `v<version>` tag。本机调试可在
`prepare-private-windows-artifact.ps1` 传 `-ArchivePath` 指向已打包 ZIP（仍校验 SHA）。

## Preview

1. 先完成本地测试包的构建和验证，并向用户报告结果；没有用户随后给出的明确预览发布指令时，到此停止。
2. 获得明确发布授权后，从最新 `origin/main` 建立发布分支，确认版本、Build 和说明已冻结。
3. 运行 `scripts/ci-preflight.ps1`；需要深度检查时运行 `-Full`。CI 必须记录 source SHA、构建通道和 artifact digest。
4. 运行 `scripts/verify-windows-bundle.ps1`，确认 NSIS、应用和元数据状态；未签名候选明确标记为 `unsigned-ci-preview-not-for-public-release`。
5. 运行 `scripts/verify-public-boundary.ps1`，确认公开清单、裸 exe 和待上传资产不含私有 crate、`x-sayall-proof` 或 Rust 中间产物；该脚本在 CI 和 Release workflow 中也会自动执行。
6. 在 Windows 主机按 [Testing/WindowsReleaseBranchLifecycle.md](Testing/WindowsReleaseBranchLifecycle.md) 完成安装、升级、卸载、启动和设置保留验证；按 [Testing/WindowsRC003Preview.md](Testing/WindowsRC003Preview.md) 执行硬件与第三方语音边界。
7. PR 描述分别列出自动化、安装器、真实 RC001/RC003、VB-CABLE 和第三方输入法结果；不可把 Mac 构建或模拟器结果写成 Windows 真机通过。

## Stable 与 updater 资产

- 正式 Release workflow 必须从精确 Tag/Commit 构建，缺少 `TAURI_SIGNING_PRIVATE_KEY` 或 Authenticode 发布凭据时 fail closed；CI 临时 updater key 只允许测试构建。
- `scripts/generate-updater-manifest.ps1` 生成 `latest.json`、ASCII 安装器名、`.sig` 和 `SHA256SUMS.txt`。清单中的签名是 `.sig` 内容，不是路径；下载地址必须为 HTTPS。
- **CDN 固定通道（2026-11-30）**：应用内更新优先读取 `https://download.sayall.app/windows/channels/stable/latest.json`；开启预览版时读取 `https://download.sayall.app/windows/channels/preview/latest.json`，失败才回退 GitHub。两份清单由官网私有仓库的 `sayall-download` Worker 从已发布 GitHub Release 生成，安装包 URL 改写为 `https://download.sayall.app/windows/releases/<tag>/SayAll-Windows-<version>-x64-setup.exe`，校验版本、`.sig` 内容与 GitHub 资产 SHA-256；客户端仍由 minisign 强制验签。构建入口：`apps/official-sites/sayall-app/scripts/prepare-windows-update-feeds.mjs`。
- **正式版更新灰度（2026-12-29，对齐 Mac Sparkle phased rollout）**：正式版 `latest.json` 默认写入 `phased_rollout_interval: 86400`（秒）。客户端对正式版**后台检查**（启动/每日自动检查、设置页信息查询）按 7 组逐组放量：组 0 在 `pub_date` 立即可见，每组间隔该秒数，约 6 天全量；手动“检查更新”绕过灰度立即看到，预览通道不参与。分组由本机随机标识（`<app_config>/update-rollout.json`，永不上传）与候选版本哈希取模，版本变化会重新分组；客户端对字段缺失、`0` 或非法值都按不灰度放行。`generate-updater-manifest.ps1 -PhasedRolloutInterval <秒>` 只接受 `0` 或 1–9007199254740991（JS 安全整数，feed 脚本 JSON 往返不丢精度），`0` 不写入字段；清单里出现字面 `0` 会被官网 feed 校验拒绝。`windows-release.yml` 解析 tag 注释：紧急全量版本打 annotated tag 时写一行 `Phased-Rollout-Interval: 0`（例如 `git tag -a v2.0.8 -m "Phased-Rollout-Interval: 0"`；普通轻量 tag/无该行 = 默认 `86400`），`workflow_dispatch` 输入 `phased_rollout_interval` 留空跟随注释、显式填写可覆盖（仅用于补发；打 tag 会自动触发一次，不能靠 dispatch 与自动 run 抢跑）。**生效版本**：已发布客户端不识别该字段、会直接更新；灰度从包含客户端识别逻辑的版本**之后**的正式版开始生效（第一版带识别逻辑的版本对老用户不灰度）。`pub_date` 是清单生成时间，正式版在预览多停留一天灰度窗口就短一天；已发布清单不可变，回滚只能回退正式版频道或发布下一个版本。
- **发布后同步 CDN**：Release Publish 后由 `sync-windows-cdn-after-release` 自动触发官网 `Sync Windows update feeds`（`expected_tag` = 本次 tag，`mode = sync`），并等待官网同步结果；监听 `published`、`prereleased`、`released` 三种动作。**1.9.19 实测**：自动 release run 确实启动过，但官网同步因 GitHub API releases 请求超时失败；手动重试成功。随后把 1.9.19 从 prerelease 转为正式版时没有产生新的同步 run，stable feed 仍停在 1.9.7。因此另有 `reconcile-windows-cdn`（每 30 分钟）同时比较最新预览版/正式版 Release 与 preview/stable 两个 feed，任一落后时补触发同步。失败时 Windows workflow 报错，可手动重跑同一 `workflow_dispatch`。需要 Windows 仓 Actions Secret `SAYALL_FEED_SYNC_TOKEN`（fine-grained PAT，目标仅 `GetSayAll/sayall-private-platform`，Actions: Read and write）。同步后核对 stable 清单指向本次正式版、preview 清单指向当前最高语义版本（可能是本次正式版或更新的预览版）、安装包 URL 为本域 CDN。未同步时旧清单仍可检查，但不会发现本次版本；GitHub 回退只在清单请求失败时生效，不用于修正陈旧清单。
- **旧版 bootstrap**：1.9.7/1.9.9 等旧版客户端不含 CDN updater，仍走 GitHub；发布 1.9.13+ 后，这些用户必须完成一次 GitHub 更新或手动安装 CDN 包才能接入固定通道。Release Notes/支持说明必须写明，不能把“feed 已上线”理解为旧版会自动改走 CDN。
- 发布前打印并核对待上传资产清单、大小和 SHA-256；删除或覆盖远端资产不属于正常重试流程。
- 应用内更新退出前必须显式断开 BLE、释放键态和停止音频；不能依赖 `Drop`，也不能强杀正在连接的旧进程。

## 失败与重试

- Runner、GitHub、网络或签名服务失败且尚无公开身份：在同一 SHA、版本、Build 和 artifact 身份上重试，不新建 rerun 分支、不升版本、不重签已成功字节。
- Release 已创建但验证失败：先只读核对 Tag、资产、digest 和 notes，只补缺失验证；发现字节或来源不一致立即停止并保留现场。
- 任何认证、权限、5xx、超时或无法判断的远端结果均 fail closed。

## 发布报告

报告 source SHA、Tag、版本/Build、workflow Run、artifact ID/digest、安装器签名状态、资产 SHA-256、安装生命周期矩阵、真实硬件/第三方工具结果及 `passed`、`failed`、`deferred` 边界。不得输出证书、私钥、密码、Token 或用户数据。
