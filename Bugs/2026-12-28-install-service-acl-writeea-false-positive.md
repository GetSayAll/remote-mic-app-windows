# 服务目录保护校验把 WriteExtendedAttributes 当写权限，SayAllService 装不上、三键失效

- 发现日期：2026-12-26（客户诊断包）；2026-12-28 修复
- 状态：已修复（自动化 passed；客户机真机恢复 deferred，需含修复的新包）
- 影响范围：v1.9.95（`042a8630`）～ 2.0.5（`15d933fe`）及此前 main；Windows 10 1809（10.0.17763）；RC001；含预览通道自动更新
- 功能点：安装器 POSTINSTALL 服务部署（`install-service.ps1` `Assert-DirectoryProtected`）、三键 ETW 来源
- 现象：升级到含 SayAllService 的版本后，返回 / 音量+ / 音量− 三键完全无响应；连接页可见「服务尚未安装好」提示，「修复」点击多次仍失败。
- 复现条件：机器上 `C:\Program Files\SayAllService`（脚本刚暂存并收紧过 ACL 的目录）带一条
  `APPLICATION PACKAGE AUTHORITY\ALL APPLICATION PACKAGES` 的 Allow ACE，掩码 0x20019
  （ReadData | ReadExtendedAttributes | WriteExtendedAttributes | ReadPermissions），然后执行服务部署。
- 正常预期：这条 ACE 不含任何可创建、替换或删除载荷文件的权限位，部署应通过；服务注册并运行，三键由 BthPort ETW 提供。
- 证据（客户诊断包，UTC）：
  - `install-service.log`：23 次部署（07:14:19 → 14:26:34）全部
    `result=failed step=activate error=Application directory is writable by non-administrators:
    C:\Program Files\SayAllService (APPLICATION PACKAGE AUTHORITY\ALL APPLICATION PACKAGES
    ReadData, ReadExtendedAttributes, WriteExtendedAttributes, ReadPermissions)`；
    `install.log`：`phone-service setup exit=1 / service state=MISSING`、`[deploy] failed previous_state_restored=true`。
  - 应用日志（1.9.95）：`phone_voice_service installer_status="setup=failed exit=1 service=MISSING dir=programfiles"`、
    `three_key_owner from=disabled to=legacy epoch=0 reason=legacy_fallback`、
    `three_key_etw action=release reason=owner_legacy`；此后无任何 `three_key_etw bound`。
  - 升级前（1.9.19）三键由已退役的 rc003-helper 报告层提供：`targets:applied … report=0x0080,0x0081,0x00f1`、
    `enhanced_capture event=ownership_resumed usages=80,81,f1`；同一次升级的安装器在 07:14:11 执行
    `cleanup_frida_host … matched=1 killed=1` 清掉旧助手。旧版卸载后到新架构之间没有其他三键来源。
  - `service-state.txt`：`OpenService 失败 1060`（SayAllService 未安装）。
- 根因：
  1. `Assert-DirectoryProtected`（`tools/phone-hid-broker-service/install-service.ps1`）的写族掩码包含
     `WriteExtendedAttributes`（0x10）与 `WriteAttributes`（0x100）。两者只是元数据权限，不能让非管理员
     在服务目录创建、替换或删除可执行文件，却让上述 0x20019 ACE 触发 fail-closed，部署在 activate
     步骤（改名后复核 ACL）每次都失败，服务始终缺失。
  2. 0x20019 是注册表 KEY_READ 形态的掩码（非文件写权限）。客户机上该 ACE 从何而来未能确认：脚本在
     stage 步骤已用 `Protect-ServiceDirectory` 收紧为新 DACL，本机（Win11 PS 5.1）同流程无法复现；
     推断为机器上的安全/管理类软件对 Program Files 新目录打标或 1809 环境差异，属仍未知边界。
  3. 影响放大：Frida 助手退役后 `legacy` 只是空来源（`rc003_etw_pipeline.rs`），服务不可用时三键没有任何回退采集。
  4. 次生缺陷：每次失败回滚把新载荷改名为 `SayAllService.failed-<guid>` 且从不清理（载荷 284 个文件、约
     150 MB/次，客户机 23 次尝试 ≈ 3.4 GB 残留）；stage 改名前的早失败也会把 `*.stage-*` 原样留在
     Program Files。
- 修复（最小改动）：
  - 写族掩码移除 0x10 / 0x100（保留 WriteData|AppendData|DeleteSubdirectoriesAndFiles|Delete|ChangePermissions|TakeOwnership）；
    错误信息追加 `mask=0x%08x`，下次凭日志直接读出裸掩码。
  - activate 改名后先重施 `Protect-ServiceDirectory $installDir`（此处目录必为本脚本刚暂存的载荷）再做
    `Assert-DirectoryProtected`，自愈暂存与激活之间被打上的杂散 ACE。
  - 失败回滚末尾尽力删除 `$failed` 目录（失败只警告，不影响恢复结果）；顶层 catch 清理未激活的暂存目录
    （`$script:StagedLeftover`，失败写 `staged_cleanup_failed` 步骤日志）。
  - `test-install-dir-acl.ps1` 新增正例 `all-app-packages-meta-read`（S-1-15-2-1 + 0x20019，旧脚本必红）与反例 `all-app-packages-write`。
- 验证：
  - `test-install-dir-acl.ps1`：修改后 6/6 PASS；阳性对照——用 origin/main 旧脚本跑同一夹具，`all-app-packages-meta-read` FAIL。
  - `test-install-service.ps1`（25 例）：中等权限下受保护 stage ACL 拒绝 Copy-Item，基线与修复同为 11 FAIL/14 PASS
    （环境限制）；用同夹具将 `Protect-ServiceDirectory` 打桩为空操作后，基线与修复均 25/25 PASS，
    确认新增保护/清理不破坏回滚等既有断言。管理员环境（CI）原样运行 deferred。
  - 契约测试源码断言（`src-tauri/src/lib.rs` include_str 的必需 token 与纯 ASCII）人工核对保持满足；完整 Rust/前端 preflight 未在冷 worktree 跑（纯 PS 脚本改动）。
- 隐私检查：仅含系统目录路径与脱敏日志标记；不含用户身份、设备地址、个人路径或凭据。
