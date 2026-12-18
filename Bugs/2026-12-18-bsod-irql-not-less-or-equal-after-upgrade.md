# 升级 1.9.95 后连续蓝屏（IRQL_NOT_LESS_OR_EQUAL）——根因为第三方网银控件驱动 PECKP_x64.SYS

- 发现日期：2026-12-18
- 状态：已定位根因（非无线麦；无需产品代码修复；客户侧处理待复测）
- 影响范围：客户机 Windows 10 22H2（build 19045）；无线麦 1.9.7 → 1.9.95 升级夜暴露；
  实际故障从 2026-11-14 起已存在；无线麦 1.9.95 安装的 SayAllService / usbip-win2 /
  BthPort ETW 与崩溃无关
- 功能点：第三方内核驱动 `PECKP_x64.SYS`（服务名 `PECKbdProtector`，网银/支付
  密码键盘安全输入控件，POWERENTER / CSII，文件日期 2017-11-09）
- 现象：系统反复蓝屏 `IRQL_NOT_LESS_OR_EQUAL`（0x0000000A）与
  `SYSTEM_THREAD_EXCEPTION_NOT_HANDLED`（0x0000007E）
- 复现条件：开机后 `PECKbdProtector` 驱动初始化时调用
  `IoAttachDeviceToDeviceStack` 传入无效设备对象指针；每次开机约 15–20 秒或
  数分钟后崩溃，形成重启-再崩循环
- 正常预期：系统稳定，不蓝屏
- 证据（客户 2026-12-18 22:22 本地通过 `sayall-bsod-tool.zip` 收集）：
  - 5 个 minidump（`C:\Windows\Minidump`，2026-12-18 22:13:07 / 22:13:51 /
    22:14:36 / 22:17:24 / 22:18:13 本地，系统 uptime 15 s–4 min）经 cdb
    `!analyze -v` + `k` 分析，5/5 同一堆栈：
    - `nt!KeBugCheckEx` ← `nt!KiBugPageFault`（0x0A，Arg2=2 DISPATCH_LEVEL，
      Arg3=0 读）← `nt!IoGetAttachedDevice+0xc`（`mov rax,[rax+18h]` 读到
      0x6a0080 等无效地址）← `nt!IopAttachDeviceToDeviceStackSafe+0x63` ←
      `nt!IoAttachDeviceToDeviceStack+0xc` ← `PECKP_x64+0x3a17` ← `PECKP_x64+0x3b20`
    - WER 失败桶：`AV_PECKP_x64!unknown_function`（5/5 一致）
  - `driverquery /v`：`PECKbdProtector` / `PECKbdProtector`，Kernel，Auto，
    Running，文件日期 2017/11/9，路径 `\??\C:\Windows\system32\drivers\PECKP_x64.SYS`。
  - System 事件日志（12-18 前保留区间）：2026-11-14 至 12-18 共 25 次
    WER-SystemErrorReporting 1001（22×0x0A + 3×0x7E），全部为同一指令偏移签名
    （`...3efc` / `...c646`，与 5 个 dump 的崩溃点一致）；其中 11-14（5 次）、11-16（8 次）、
    12-11（2 次）、12-12（4 次）、12-13（2 次）均早于 12-18 21:42 的 1.9.95 安装。
  - 12-18 22:13–22:18 的 5 次蓝屏发生时无线麦应用未运行（应用日志止于 14:03:07Z
    `window_close hide_to_tray`，之后无 `process_start`；d2.log 显示部分重启在
    SayAllService 写出 `d2-control=started` 前已崩溃）。
  - 无线麦 1.9.95 安装器 12-18 21:42 首次写入 BthPort 敏感 ETW 配置并部署
    SayAllService（含 `--relay auto --service --etw-child --d2-guard`）与 usbip-win2
    驱动（`install.log`: `driver=present action=installed`）；D2 改绑全程未激活
    （`three_key_owner to=legacy`、`sayall-bth-etw.log` 中 `d2_intent target=none`）。
- 根因：第三方驱动 `PECKP_x64.SYS` 自身缺陷——初始化阶段调用
  `IoAttachDeviceToDeviceStack` 时传入了无效/不可访问的设备对象指针，内核
  `IoGetAttachedDevice` 在 DISPATCH_LEVEL 解引用失败触发 0x0A；该驱动与无线麦
  无调用关系，也不在无线麦的任何堆栈中。公开案例（Microsoft Q&A）同样将同类
  蓝屏归因于该网银安全输入控件驱动，建议卸载对应软件并删除驱动文件。
- 结论修正（保留证据链）：仅凭应用诊断日志时曾怀疑 1.9.95 新装的 usbip-win2
  虚拟 HID 或 BthPort 敏感 ETW；客户 minidump 与 11 月以来的事件日志否证了该假设
  （12-13 及更早已有同签名崩溃，且 22:13–22:18 崩溃时应用未运行）。
- 修复：无产品代码修改。客户侧处理建议：
  1. 在“设置 → 应用”或“控制面板 → 卸载程序”卸载网银/支付安全控件
     （可能名称：XX 网银安全控件、密码键盘控件、PowerEnter 等，安装时间约在
     11 月中旬前）；
  2. 若找不到或卸不干净：管理员执行 `sc.exe config PECKbdProtector start= disabled`
     → 重启 → 删除 `C:\Windows\System32\drivers\PECKP_x64.SYS`（占用时在安全模式删除），
     或使用 Autoruns 禁用 `PECKbdProtector` 服务；
  3. 重启后观察不再蓝屏；无线麦无需回退或更改。
- 验证：客户执行卸载/禁用后观察是否仍蓝屏（deferred，待客户复测）；
  无线麦侧无需构建/测试。
- 隐私检查：仅含 UTC/本地时间戳、版本号、通用 Windows 路径与驱动名；
  无蓝牙地址、语音内容、个人路径或凭据。
