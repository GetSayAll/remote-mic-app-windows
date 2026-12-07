'use strict';
/*
 * rc003_agent.js —— RC003 增强捕获轨（路线 A）的 Gadget 侧 agent。
 *
 * 定位
 * ----
 * 由 Frida Gadget 以 `interaction.type = "script"` 的方式加载进承载 RC003 的
 * WUDFHost.exe。职责单一：在 `ntdll!NtDeviceIoControlFile` 的 UMDF 输出复制入口
 * **只拦截主程序动态下发的目标 usage**，把边沿通过 loopback TCP 上报给助手，
 * 未配置按键的报告一字节不动。语音键不在白名单内，继续由 ATVV 会话处理。
 *
 * 与既有实验探针（wudf_ioctl_write.js）的差别
 * -------------------------------------------
 * 1. **选择性**：探针会 `erase-all`；本 agent 只清主程序动态下发的已映射按键，
 *    未配置按键仍走 Windows 原生路径。
 * 2. **传输**：探针用 `send()`（需要 host 侧 frida 客户端）；本 agent 用
 *    loopback TCP，助手是纯 Rust 进程，**不需要 frida 客户端库**。
 * 3. **租约**：探针靠内建计划表；本 agent 靠助手每 500ms 的续约，
 *    续约一停就停止清键（fail-open）。
 *
 * Frida 17 Socket API 的实测语义（不要按直觉改）
 * ----------------------------------------------
 * 以下是 2026-09-23 在本机 frida 17.18.0 上逐条实测的结论，其中多条与直觉相反：
 *   - `Socket.listen/connect` 返回 **Promise**，不是连接对象。
 *   - 连接对象没有 `write`/`read`，只有 `.input` / `.output` 两个流。
 *   - `output.write()` **只接受 ArrayBuffer / TypedArray**；传字符串会被
 *     **静默丢弃**（不抛错、零字节送达）。
 *   - `output.write()` **返回 Promise，而且同一时刻只允许一个在飞**（2026-10-02 实测，
 *     `agent_selftest.py` 用例 F 钉住；探针输出见该用例注释）：上一次没 settle 时
 *     的第二次 write **既不抛错也不排队**，而是立刻以
 *     `Error: stream has outstanding operation` **reject** —— **零字节送达**。
 *     火并忘（fire-and-forget）的写法完全看不到这个 reject ⇒ **一次回调里连写多行，
 *     只有第一行到得了对端**。真机现象正是这一类：`targets_ack`、`targets:applied`、
 *     `synth_ack`、`synth:frame` 整类消失，而定时器每 tick 只写一行的 `hb` 一直正常。
 *     对策见 `sendLine` / `txPump`：出站队列 + 串行冲刷，由 Promise settle 驱动。
 *   - 对端关闭后继续 `output.write()` **不抛错**（实测 3/3），
 *     所以"写失败"**不能**用来检测助手死亡。
 *   - `Socket.connect` 到已关闭端口：1.5s 窗口内不 settle；延长观察后约 **2.2s**
 *     以 reject 结束（ECONNREFUSED）。结论不变——**太慢且语义依赖平台**，
 *     不适合当探活机制；租约（毫秒级、只看"续约有没有来"）才是正解。
 *     **补充（2026-09-23 真机）**：2.2s > 1s 心跳周期 ⇒ 助手缺席期间 connect 会累积，
 *     助手一回来就有 2~3 个 connect 同时成功、互相覆盖 `sock`，被覆盖的那些会被 GC
 *     终结并发出 RST。所以 `connectOnce` 必须有 `attemptSeq`/`connecting` 并发守卫。
 *   - 挂起的 `input.read()` 在对端关闭时**不会**以 EOF 结束（1.3s 内未 settle）。
 *   - `input.read(n)` 返回 Promise，有数据时 resolve 一个正好 n 字节以内的 buffer。
 * ⇒ 结论：数据通道双向可用，但**没有任何可靠的探活原语**。
 *   因此清键许可靠**租约**判定（`Date.now() - lastRenewAt < LEASE_MS`），
 *   而不是靠连接状态推断。助手死亡 ⇒ 续约停止 ⇒ 最迟 LEASE_MS 后自动停止清键。
 *
 * 安全感（任何一条不满足就绝不写目标缓冲区）
 * ----------------------------------------
 *   1. IoControlCode == 0x80018483
 *   2. InBufferLength == 8 且 out 长度 >= 9
 *   3. OutputBuffer 非空 且 out[0] == 0x01（键盘报告）
 *   4. in[4] == 0x02 且 in[5] == 0x01（operation / selector）
 *   5. 租约有效（助手续约未过期）
 *   6. mode == 'clear'（观察模式一个字节都不写）
 *   7. 累计清键次数 < MAX_CLEARS
 *   8. usage ∈ clearUsages（产品目标来自主程序；验收时可能多一个哨兵键；
 *      语音键 0x003E 是产品的 clear-only 目标，不上报边沿）
 * 只写偏移 3..8，绝不触碰 report_id / modifiers / reserved。
 *
 * ⚠️ 一个必须说明的可观测性缺口（2026-09-23）
 * ------------------------------------------
 *   RC003 的三键在 Windows 侧**本来就零事件**（kbdhid 丢掉了这三个 usage）。
 *   所以"清掉"与"不清"在外部看不出差别 —— 音量不变、也不会有字符。
 *   即以"无原生动作"为判据的验收在 RC003 上是**恒为真**的，没有分辨力。
 *   要证明清空真的作用到了报告上，必须清一个 Windows 本来可用的键：
 *   助手侧 `--canary-usage 0x4A`（主页）会通过 targets 命令把它加进 clearUsages。
 *   届时"按主页无反应 / 助手退出后恢复"才是"拦截生效 / fail-open"的**直接**证据。
 *
 * 协议（换行分隔的 JSON，纯 ASCII，两个方向都是）
 * ---------------------------------------------
 *   agent -> helper : {"type":"hello",...} / {"type":"hb",...} / {"type":"edge",...}
 *                     / {"type":"log","msg":"..."} / {"type":"bye"}
 *   helper -> agent : {"type":"renew"}                  续约（唯一必需的）
 *                     {"type":"disarm"} / {"type":"arm"}
 *                     {"type":"mode","clear":true|false}
 *                     {"type":"restore","on":true|false}
 *                     {"type":"targets","report":[...],"clear":[...]}
 *                       下发动态范围。report 必须是语义按键白名单的子集，clear
 *                       必须覆盖 report；空集合表示完全恢复原路径。
 */

/* ------------------------------------------------------------------ 常量 */

/* 脚本代次。**必须改了逻辑就改它**：助手把它与内嵌脚本里的值比对，不一致就打
   [AGENT-STALE]。没有它，"改了 agent 但宿主里跑的还是上一代"是完全静默的——
   握手正常、命令照发、日志漂亮，只有按键行为是旧的（2026-09-26 哨兵键那次
   就是这样白跑了一轮：以为在验新逻辑，其实接管的是旧实例）。 */
var AGENT_BUILD = '2026-12-02.source-binding';

var TARGET_IOCTL = 0x80018483;
/* 仅 report 白名单（会产生映射边沿）；语音键 0x003E 只作为 clear-only
   目标由 targets.clear 下发，绝不能在 report 里。 */
var TARGET_USAGES = [
  0x00F1, 0x0028, 0x0035, 0x004A, 0x004F, 0x0050, 0x0051,
  0x0052, 0x0065, 0x0066, 0x007F, 0x0080, 0x0081
];

/* 语音键热键合成（豆包支持，2026-09-28 白名单）。
 * from 只允许语音键 0x003E：ATVV 会话走 BLE 协议层不经过它；它在 Windows
 * 键盘层是 F5，产品路径默认作为 clear-only 目标清掉（2026-11-12），只有
 * 合成配置存在时才改为槽内替换。
 * to 只允许已实测映射的合成 usage（USAGE_TO_VK，见探针 wudf_ioctl_synth.py）：
 * 0x00E6 实测产出 VK_RMENU(0xA5)、0x00E2 实测产出 VK_LMENU(0xA4)。
 * 未实测的 usage 一律拒绝——替换 usage 必须逐键实测。 */
/* 语音键 usage：产品路径作为 clear-only 目标下发（不进入 report，不产生映射边沿），
   确保遥控器原生 F5 不会漏到桌面/前台应用；合成配置存在时仍优先槽内替换。 */
var VOICE_KEY_HID_USAGE = 0x003E;
var SYNTH_FROM_WHITELIST = [0x003E];
var SYNTH_TO_WHITELIST = [0x00E6, 0x00E2];
var TARGET_NAMES = {
  0x00F1: 'back', 0x0028: 'ok', 0x0035: 'tv', 0x004A: 'home',
  0x004F: 'right', 0x0050: 'left', 0x0051: 'down', 0x0052: 'up',
  0x0065: 'menu', 0x0066: 'power', 0x007F: 'volume_mute',
  0x0080: 'volume_up', 0x0081: 'volume_down'
};
var REPORT_ID = 0x01;
/* 遥控器 HID 报告长度（含 report_id）。RC001/RC003 共用同一 BLE HID 硬件串与描述符，
   2026-11-27 现场实测：遥控器缓冲区长度恒为 9（`ob=9`），同宿的 BLE 手柄恒为 17。
   报告层原先只要求 `outLen >= 9`，于是手柄 17 字节缓冲区里的数据字节会被当成遥控器
   usage（单帧命中 0x0066 → 触发「电源 → 打开抖音」宏）。
   这里按“报告长度 = 遥控器描述符长度”做设备类判别：不牺牲任何按键，也不需要宿主级取舍。 */
var REMOTE_REPORT_LEN = 9;

var LEASE_MS = 2000;          /* 超过此时间未收到续约就停止清键 */
var HB_MS = 500;              /* 所有权心跳周期；须显著短于 2s 租约 */
/* 按下帧呈现前的有界延迟（2026-10-03，见 Bugs/2026-10-03-first-press-lost-before-ime-switch.md）：
   应用在得知按下之后才切输入法（实测 ~53ms），而本替换在按下帧通过时立即生效——
   先于切换完成，目标输入法（豆包）收不到按下沿（第一按丢失）。应用在桥接握手声明
   能力（W 1）后由助手下发 gate 命令开启；初值 150ms（~2.8x 余量，真机数据后定稿）。
   释放帧不延迟；未开启或 sleep 不可用时行为不变（fail-open）。 */
var GATE_DELAY_MS = 150;
/* 语音键释放保持（2026-10-23 尾字丢失现场）：物理释放帧先保留这么久不放行，
   让应用把最后一段音频排空到虚拟声卡、豆包继续收音。释放帧本身不延迟应用
   的 ATVV 停止；只是让 OS 晚一点看到合成键的 UP。失败 fail-open。 */
var RELEASE_HOLD_MS = 200;
var CONNECT_TIMEOUT_MS = 3000;/* init() 最多阻塞宿主这么久 */
var RECONNECT_MS = 1000;
/*
 * 下行静默看门狗。**这是"重连"能不能真的工作所依赖的东西**。
 *
 * 为什么不靠读写报错：本机 frida 17.18.0 实测，对端关闭后继续 `output.write()`
 * **不抛错**（3/3），read 侧也没有可靠地给出"对端已关"的信号。也就是说
 * "助手退了/换了一个"这件事，在 socket 层**看不到**。
 * 但有一件事是确定的：助手每 500ms 发一次续约。**只要下行静默超过 RX_TIMEOUT_MS，
 * 就一定意味着对面不在了**——这条判据不依赖 frida 的错误语义。
 */
var RX_TIMEOUT_MS = 3000;
/* 连上了、hello 也发了，却一直没有收到续约 ⇒ 对面的令牌与我不同（我们被换代了）。
   这时继续每秒重连只会刷爆日志、并跟"应该被接管的那一个实例"抢连接。 */
var AUTH_TIMEOUT_MS = 4000;
/* 鉴权失败后的渐进退避（2026-10-21）。原来的固定 15s 只在"对面不认我们"时需要；
   但租约过期也会把 lastRenewAt 清零，旧判据于是把普通链路停顿误判成鉴权失败，
   一次抖动就要等 15s。现在第一次 2s、其后 4/8/15s 封顶；真正的令牌不符仍会
   逐步拉长，不会持续抢连接。 */
var AUTH_BACKOFF_MS = [2000, 4000, 8000, 15000];
function authBackoffMs(failures) {
  if (failures <= 0) return AUTH_BACKOFF_MS[0];
  return AUTH_BACKOFF_MS[Math.min(failures - 1, AUTH_BACKOFF_MS.length - 1)];
}
var MAX_CLEARS = 500000;
var MAX_LINE = 8192;

/* ------------------------------------------------------------------ 状态 */

var params = {};
var mode = 'clear';           /* clear | observe */
var restoreOnLeave = true;
var disarmed = false;

/* 语音键热键合成状态。槽内替换的电平语义：物理报告含 synthFrom → 槽位呈现
 * synthTo；物理释放 → 槽位自然回零。HID 报告是状态语义，usage 从报告中消失
 * 即 OS 收到该键的 UP。
 *
 * 2026-10-23 尾字丢失修正：释放帧不再立即放行。synthHeld 记住上一帧真的
 * 替换过合成键；下一帧不含语音键时先睡 RELEASE_HOLD_MS，让应用排空尾音，
 * 再让零报告通过。期间 OS 仍认为合成键按下，豆包继续收音。 */
var synthFrom = 0;
var synthTo = 0;
var synthHeld = false;        /* 上一次实际替换后，OS 仍认为合成键按下 */
var gateDelayMs = 0;          /* 0 = 门未开启；>0 = 按下帧改写前先睡这么久 */

var sock = null;
var connected = false;
var handshakeDone = false;
var rxBuffer = '';
var pumpRunning = false;

/* 出站队列状态（见下方「出站串行化」）。 */
var txQueue = [];
var txBusy = false;           /* 有一行在飞（等它的 Promise settle） */
var txSeq = 0;                /* 出站代次：只有最新一次的 settle 回调有权动状态 */
var txSince = 0;              /* 当前这行开始写的时刻（挂起兜底用） */

var lastRenewAt = 0;
var tConnect = 0;
var tLastRx = 0;              /* 最近一次收到下行数据的时刻（看门狗用） */
var everRenewed = false;      /* 本次连接是否收到过有效续约：鉴权判定不能用 lastRenewAt 代替 */
var authFailures = 0;         /* 连续鉴权失败次数（渐进退避） */
var lastPumpAt = 0;           /* 最近一次读泵真正读到数据的时刻（停顿探针） */
/* 最近一次看到**形状匹配的 HID 报告**的时刻（2026-11-15）。与 target_hits /
   synth_hits 的区别：它不看 usage、不看来源，只回答"宿主里还收得到报告吗"。
   现场首次语音后设备节点仍在、但所有 usage 计数都不动，这个时间戳是唯一能
   区分"用户没按键"与"报告流已经停了"的判据。 */
var lastReportAt = 0;
var lastHeartbeatAt = 0;      /* 上一次 heartbeat 执行的时刻（间隔探针） */
var lastStallLogAt = 0;       /* stall 日志限流 */
var retryNotBefore = 0;       /* 连接重试的最早时刻（鉴权失败后拉长退避） */
var connecting = false;       /* 有 connect 尚在飞行中（并发守卫，见 connectOnce） */
var attemptSeq = 0;           /* 尝试序号：只有最新一次尝试有权写 sock */
var tReady = Date.now();

var stat = {
  ioctl_calls: 0,
  /* 形状匹配（IOCTL + 8/9 字节 + report_id=0x01）的 HID 报告总数。
     不计 usage/来源，专门用于报告流活性（2026-11-15 现场）。 */
  reports_seen: 0,
  /* 形状匹配但**缓冲区长度不是遥控器报告长度**的报告数（2026-11-27：BLE 手柄 17 字节）。
     这些报告整类忽略：不清键、不报边沿，也不参与来源归属。 */
  len_rejected: 0,
  /* 来源白名单生效后，被忽略的异源报告数（键盘/鼠标/手柄等）。 */
  foreign_source_ignored: 0,
  /* 来源绑定（2026-12-02）：verified = 报告来源摘要与所选遥控器一致；
     unverified = 无法解析设备对象/ContainerID；mismatch = 解析到别的设备。 */
  source_verified: 0,
  source_unverified: 0,
  source_mismatch: 0,
  /* 异源/未认领报告里出现语音键（0x003E）的次数（2026-12-07）。
     现场：语音键按住偶尔无反应时，OS 侧只看到 F5 泄漏、helper 侧只有 mismatch
     总数，无法回答"漏掉的那份报告是不是语音键"。>0 即"遥控器报告被别的来源
     认领"或"来源解析失败"的直接物证（历史 369k 份异源报告里 0 次）。 */
  voice_unattributed: 0,
  target_hits: 0,
  /* 只含额外清空键（clearUsages 里不属于 reportUsages）的报告数。
     语音键 0x003E 是产品路径的 clear-only 目标，不算哨兵键。 */
  canary_hits: 0,
  /* 语音键 clear-only 命中数：证明 F5 在报告层被清掉（不是 synth 替换）。 */
  voice_clear_hits: 0,
  clears_ok: 0,
  clears_fail: 0,
  restores_ok: 0,
  restore_skipped: 0,
  kernel_changed: 0,
  edges_sent: 0,
  foreign_reports: 0,         /* 活动来源之外的、形状匹配的报告数（2026-11-12） */
  forced_releases: 0,         /* disarm/bye/来源关闭触发的强制 UP（2026-11-12） */
  write_fail: 0,              /* 写失败/被拒的行数（不含"未连接"的丢弃） */
  /* 出站串行化的观测面（2026-10-02）。修复前 `targets_ack`/`synth:frame` 整类丢失
     在计数里完全不可见：`write_fail` 不涨、没有日志、连接也没断。这四个字段让
     "上行有没有真的出去、一次回调连写了几行、有没有再撞上单飞互斥"从日志一眼可读。 */
  tx_lines: 0,                /* 真正写完的出站行数（Promise resolve 计数） */
  tx_pending_peak: 0,         /* 队列峰值深度：>1 = 一次回调里连写过多行 */
  tx_overflow: 0,             /* 队列满被丢弃的行数 */
  tx_busy_drop: 0,            /* 因 `stream has outstanding operation` 被拒的行数（修复前=静默丢失量） */
  tx_stall: 0,                /* 写挂起超过 TX_STALL_MS 而被强制放行的次数 */
  /* `send_dropped` 与 `cmd_rejected` 曾经共用一个 `discarded` 字段，
     导致真机日志里出现"discarded=11"却没人知道那是"没连接上时想上报的 11 条心跳"
     还是"11 条令牌不符的命令"——两者的安全含义完全不同：
     前者是正常的重连窗口，后者意味着有进程在冒充助手。现已拆开。 */
  send_dropped: 0,            /* 未连接时被丢掉的上行（心跳/边沿/日志） */
  cmd_rejected: 0,            /* 下行命令被拒（令牌不符或形状非法） */
  connect_raced: 0,           /* 竞争落败而主动关闭的多余连接（见 connectOnce） */
  targets_applied: 0,         /* 成功应用的 targets 命令数（清空范围被下发过几次） */
  targets_rejected: 0,        /* 被护栏拒掉的 targets 命令数（形状非法 / 试图改上报集合） */
  synth_applied: 0,           /* 成功应用的 synth 命令数（含 off） */
  synth_rejected: 0,          /* 被白名单拒掉的 synth 命令数 */
  synth_hits: 0,              /* 执行了语音键替换的帧数 */
  gate_delays: 0,             /* 按下帧执行了门内延迟的帧数（真的睡着过） */
  gate_fail: 0,               /* Thread.sleep 不可用/失败次数（fail-open，仅计数） */
  lease_expired: 0,
  rx_timeouts: 0,
  read_errors: 0,             /* 读失败导致的断线（此前这条路径不计数，见 pump） */
  auth_rejected: 0,
  stalls: 0,                  /* 心跳/读泵停顿探针触发次数（2026-10-21） */
  /* 来源画像自身抛异常的次数（只影响诊断，绝不影响清键/边沿）。 */
  diag_errors: 0,
  errors: 0
};

var pressed = {};             /* 当前按下的目标 usage（绝对状态） */

/* 2026-11-12 现场（共享 WUDFHost 内的另一台蓝牙设备）：
   `pressed` 原先是一份**全宿主共享**的状态，而 `NtDeviceIoControlFile` 的
   hook 会收到同一宿主里所有 HID 设备的报告。于是另一台设备发出的空报告/
   释放报告会把 `pressed` 清空，应用收到 UP，遥控器的长按就被提前结束。
   这里给报告加**设备来源**：只有产生当前 DOWN 的那个来源才能发出 UP；
   其它来源的报告一律不碰（也不清它的 usage，保持原生行为）。
   来源键优先用 `NtQueryObject(ObjectNameInformation)` 返回的设备对象名
   （同一设备的不同 TLC/句柄因此归并成一个来源），查询失败时退回句柄字符串。
   `NtClose` 关闭当前来源时补发一次释放，避免设备拔掉/重连留下粘键。 */
var activeSource = null;
var sourceKeys = {};           /* 句柄字符串 → 设备对象名（或句柄字符串） */
var ntQueryObject = null;      /* NativeFunction；测试桩/不可用时为 null */
var inCloseHook = false;       /* NtClose 内部重入 guards（发送路径也可能关闭句柄） */

/* -------------------------------------------------- 来源白名单（2026-11-27） */
/* 键盘宿主现场：同一宿主里 `src=1` 键盘 17 万份报告、`src=2` 遥控器（4 次语音键锚定）、
   `src=3` 另一设备，三者 9 字节同形但 `h/nm` 不同。于是“按使用频率让出按键”可以退役：
   用**语音键**给遥控器来源打标签，之后只接受该来源的目标用途边沿；其它来源整类忽略
   （不清键、不上报、不抢来源归属），保持它们的原生行为。
   未学到来源 / 来源关闭 / 宿主把成员塌陷成同一来源名时，行为回到原路径
   （长度门 + 助手下发的宿主策略），fail-open。
   语音键每按一次都会更新标签：若标签被别的设备偶然的 0x003E 带偏，用户下一次按语音键
   即自愈（现场 369k 份异源报告里 0 次 0x003E）。 */
var remoteSource = null;

/* -------------------------------------------------- 来源绑定（2026-12-02） */
/* 共享宿主里遥控器与物理键盘同 usage；只靠报告内容/对象名/句柄都无法证明
   “这份报告属于所选遥控器”。这里按参考实现（ZSTDJan/windows-remote-mic-app，
   GPL-3.0-only，见 ATTRIBUTION.md）的同一机制实现独立版本：
   DeviceIoControl 调用点 → UMDF 设备对象 → 实例注册表键 → ContainerID 摘要。
   来源无法验证时 fail-closed：不清键、不报边沿、不抢占来源。 */
var selectedSourceKey = null;       /* helper 下发的 64 位十六进制摘要 */
var sourceExclusive = false;        /* 独占宿主才允许“来源解析失败”跑兼容回退 */
var sourceMode = 'legacy';          /* legacy|device|exclusive|unverified|mismatch */
var SOURCE_BINDING_REVISION = 1;
var SOURCE_CONTAINER_DOMAIN = 'SayAll physical remote v1\0';
var sourceApi = null;
var sourceEntryStatus = 'not_checked';
var sourceFrames = new Map();
var sourceHandles = new Map();
var sourceCallsites = new Map();
var sourceVtables = new Map();

/* 对外状态口径：device 是内部来源分支，验收与心跳统一写成 verified。 */
function sourceBindingStatus(kind) {
  return kind === 'device' ? 'verified' : kind;
}

/* -------------------------------------------------- 异源报告形态（2026-12-07） */
/* 现场（RC001 按住语音键偶尔无反应）：应用侧只看到"F5 泄漏进 OS + 没有会话"，
   helper 侧只有 mismatch 总数——无法回答三件事：漏掉的报告里有没有语音键、
   是不是同一台设备、落在哪个 u16 槽。这里只读报告内容补形态字段（不改任何
   判定/清键/边沿行为），与 diag:src 的 `nm=` 同口径只落 FNV 摘要，不落
   ContainerID 原文或设备身份。 */
function sourceReportShape(args, outPtr, key) {
  var shape = { voice: 0, slot: -1, src_hash: '-' };
  try {
    if (key !== null && key !== undefined) shape.src_hash = diagHash(String(key));
    var bytes = new Uint8Array(outPtr.readByteArray(REMOTE_REPORT_LEN));
    if (hasVoiceKey(bytes)) {
      shape.voice = 1;
      shape.slot = firstMatchedSlot(bytes, [VOICE_KEY_HID_USAGE]);
    }
  } catch (e) {
    /* fail-open：诊断字段失败不得影响来源判定。 */
  }
  return shape;
}

/* 语音键出现在异源/未认领报告里 = "遥控器报告被别的来源认领了"的直接物证。
   前 10 次逐条落盘（现场级事件足够罕见），之后每 20 次一条防刷屏。 */
function noteVoiceUnattributed(kind, shape, handle) {
  stat.voice_unattributed++;
  if (stat.voice_unattributed <= 10 || stat.voice_unattributed % 20 === 0) {
    logLine('voice_key_unattributed n=' + stat.voice_unattributed
      + ' kind=' + kind
      + ' src_hash=' + shape.src_hash
      + ' slot=' + shape.slot
      + ' h=' + String(handle)
      + ' entry=' + sourceEntryStatus);
  }
}

function hasVoiceKey(bytes) {
  for (var i = 0; i < 3; i++) {
    var o = 3 + i * 2;
    if ((bytes[o] | (bytes[o + 1] << 8)) === VOICE_KEY_HID_USAGE) return true;
  }
  return false;
}

function noteVoiceSource(source) {
  if (source === remoteSource) return;
  var had = remoteSource !== null;
  remoteSource = source;
  logLine((had ? 'whitelist:switch' : 'whitelist:learn') + ' source_nm=' + diagHash(String(source)));
}

function noteSourceClosed(source) {
  if (remoteSource === null || source !== remoteSource) return;
  remoteSource = null;
  logLine('whitelist:clear reason=source_closed');
}

/* ---------------------------------------------------- 来源画像（只诊断） */
/* 2026-11-25 现场（RC001 在共享宿主里被另一台 8 ms 设备的字节触发「电源 → 宏」）：
   报告层按“形状 + 内容”认键，认不出设备。改判定之前必须先回答三条线索哪一条可用：
     1) FileHandle 身份：同一对象名之下是否仍有不同的句柄（现在按对象名归并）；
     2) 8 字节请求头：除 [4]/[5] 外是否带目标设备标识、是否每帧都在变；
     3) 报告实际长度：`IoStatusBlock.Information`（现有判定完全没用过它）。
   这里**只记录元数据**（句柄值、对象名哈希、请求头 8 字节、完成状态与长度、速率），
   **不记录报告内容**（报告里是按键语义，可能含用户输入的键码）；
   也不改变任何判定 / 清键 / 边沿行为；任何异常只计 `diag_errors`。
   判读要点：`h=` 不同而 `nm=` 相同 ⇒ 可用句柄做来源键；`in_chg=0` ⇒ 请求头是
   每来源常量；`len=` 只有一种取值 ⇒ 可用完成长度筛设备。 */
var DIAG = {
  enabled: true,
  flushMs: 5000,               /* 汇总落盘周期 */
  maxSources: 32,              /* 句柄可能churn，封顶防内存无界 */
  lastFlushAt: 0,
  seq: 0,
  overflow: 0,
  sources: {},                 /* 句柄字符串 → 画像记录 */
  byName: {},                  /* 对象名哈希 → 首个 id（用来看“名字是否同质”） */
  inbufSample: 4               /* 每来源最多记住多少个不同的请求头 */
};

function diagHash(text) {
  var h = 0x811c9dc5;
  for (var i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i) & 0xff;
    h = (h + ((h << 1) + (h << 4) + (h << 7) + (h << 8) + (h << 24))) >>> 0;
  }
  return ('0000000' + h.toString(16)).slice(-8);
}

function diagHex(bytes) {
  var out = '';
  for (var i = 0; i < bytes.length && i < 8; i++) {
    out += (bytes[i] < 16 ? '0' : '') + bytes[i].toString(16);
  }
  return out;
}

function diagHist(hist) {
  var parts = [];
  for (var k in hist) parts.push(k + ':' + hist[k]);
  if (parts.length === 0) return '-';
  if (parts.length > 4) return parts.slice(0, 4).join(',') + ',+';
  return parts.join(',');
}

/* 命中落在第几个 u16 槽（0/1/2）。遥控器的物理键通常固定落在某个槽位，
   别的设备的数据字节分布不同——这是第四条低成本线索。 */
function firstMatchedSlot(bytes, usages) {
  for (var i = 0; i < 3; i++) {
    var o = 3 + i * 2;
    var u = bytes[o] | (bytes[o + 1] << 8);
    if (u !== 0 && usages.indexOf(u) >= 0) return i;
  }
  return -1;
}

/* 每条形状匹配的报告都会经过这里：新来源登记一行，之后只累加计数。 */
function diagTouch(handle, inBytes, outLen) {
  if (!DIAG.enabled) return null;
  var hk = handle === null || handle === undefined ? 'null' : handle.toString();
  var now = Date.now();
  var rec = DIAG.sources[hk];
  if (rec === undefined) {
    if (DIAG.seq >= DIAG.maxSources) { DIAG.overflow++; return null; }
    var key = String(sourceKeyOf(handle));
    var hash = diagHash(key);
    rec = {
      id: ++DIAG.seq,
      handle: hk,
      nameHash: hash,
      /* 1 = NtQueryObject 没给出设备名、来源键退回句柄字符串（此时 nm 只是句柄的哈希，
         不能当成"设备名不同"）。 */
      nameFromHandle: key === hk,
      nameShared: DIAG.byName[hash] || 0,
      count: 0,
      windowStart: now,
      windowCount: 0,
      lastCount: 0,
      obHist: {},
      inbuf: '',
      inChanges: 0,
      inSeen: {},
      inList: [],
      inSamples: 0,
      lenHist: {},
      statusHist: {},
      edges: 0
    };
    DIAG.sources[hk] = rec;
    if (rec.nameShared === 0) DIAG.byName[hash] = rec.id;
    logLine('diag:src_new id=' + rec.id + ' h=' + rec.handle + ' nm=' + rec.nameHash
      + ' nmh=' + (rec.nameFromHandle ? 1 : 0)
      + (rec.nameShared ? ' nm_shared_with=' + rec.nameShared : '')
      + ' ob=' + outLen);
  }
  rec.count++;
  rec.windowCount++;
  var obKey = String(outLen);
  rec.obHist[obKey] = (rec.obHist[obKey] || 0) + 1;
  var ib = diagHex(inBytes);
  if (rec.inbuf !== ib) {
    if (rec.inbuf !== '') rec.inChanges++;
    rec.inbuf = ib;
    if (!Object.prototype.hasOwnProperty.call(rec.inSeen, ib)
        && rec.inSamples < DIAG.inbufSample) {
      rec.inSeen[ib] = true;
      rec.inSamples++;
      rec.inList.push(ib);
    }
  }
  return rec;
}

/* onLeave：读完成状态与 Information（真实报告长度）。IOSB 由调用方提供，
   可能是 STATUS_PENDING（st=0x103）——此时 len 无意义，靠 st 区分。 */
function diagComplete(rec, iosb, note) {
  if (rec === null || rec === undefined) return;
  var info = -1;
  var status = 'na';
  try {
    if (iosb !== null && iosb !== undefined && !iosb.isNull()) {
      status = '0x' + (iosb.readU32() >>> 0).toString(16);
      var infoPtr = iosb.add(Process.pointerSize);
      info = Process.pointerSize === 8
        ? infoPtr.readU64().toNumber()
        : infoPtr.readU32();
    }
  } catch (e) {
    info = -1;
    status = 'err';
  }
  var key = String(info);
  rec.lenHist[key] = (rec.lenHist[key] || 0) + 1;
  rec.statusHist[status] = (rec.statusHist[status] || 0) + 1;
  /* 真机事故里最需要的是“这条幽灵边沿来自哪个来源、多长、落在第几个槽”，
     所以边沿单独落一行。 */
  if (note !== null && note !== undefined) {
    rec.edges++;
    logLine('diag:edge src=' + note.src + ' u=' + note.u + ' slot=' + note.slot
      + ' len=' + key + ' st=' + status + ' in=' + rec.inbuf + ' n=' + rec.count);
  }
}

/* 心跳里调用：每来源最多一行/周期，且本周期没有新报告就不落。 */
function diagFlush(now) {
  if (!DIAG.enabled) return;
  if (now - DIAG.lastFlushAt < DIAG.flushMs) return;
  DIAG.lastFlushAt = now;
  for (var k in DIAG.sources) {
    var r = DIAG.sources[k];
    if (r.count === r.lastCount) continue;
    var dt = Math.max(1, now - r.windowStart);
    var rate = r.windowCount * 1000 / dt;
    logLine('diag:src id=' + r.id + ' h=' + r.handle + ' nm=' + r.nameHash
      + ' nmh=' + (r.nameFromHandle ? 1 : 0)
      + ' n=' + r.count + ' rate=' + rate.toFixed(1) + '/s'
      + ' len=' + diagHist(r.lenHist) + ' st=' + diagHist(r.statusHist)
      + ' ob=' + diagHist(r.obHist) + ' in=' + r.inbuf
      + ' in_n=' + r.inSamples + ' in_chg=' + r.inChanges
      + (r.inSamples > 1 ? ' smp=' + r.inList.join('|') : '')
      + ' edges=' + r.edges);
    r.lastCount = r.count;
    r.windowStart = now;
    r.windowCount = 0;
  }
  if (DIAG.overflow > 0) {
    logLine('diag:src_overflow cap=' + DIAG.maxSources + ' dropped=' + DIAG.overflow);
    DIAG.overflow = 0;
  }
}

/* 句柄关闭：落最后一行并释放槽位（句柄号会被复用，不能把新旧混在一起）。 */
function diagClose(handle) {
  if (!DIAG.enabled) return;
  var hk = handle === null || handle === undefined ? 'null' : handle.toString();
  var rec = DIAG.sources[hk];
  if (rec === undefined) return;
  logLine('diag:src_closed id=' + rec.id + ' h=' + rec.handle + ' n=' + rec.count
    + ' len=' + diagHist(rec.lenHist) + ' in_chg=' + rec.inChanges
    + ' edges=' + rec.edges);
  delete DIAG.sources[hk];
}

/* 两个集合必须分开，否则"哨兵键"会污染按键证据：
   - reportUsages：**上报**集合。由主程序动态下发，且只能取语义按键白名单的子集。
   - clearUsages ：**清空**集合。产品路径覆盖 reportUsages；验收时可追加哨兵键。
   哨兵键存在的理由：RC003 的三键在 Windows 侧本来就零事件，所以"清掉"与"不清"
   在外部看不出差别 —— 清一个本来可用的键（如主页 0x4A）才能让清空是否生效变得可见。 */
var reportUsages = [];
var clearUsages = [];
var targetGeneration = 0;

/* ------------------------------------------------------- 编解码与传输 */

/* 纯 ASCII 编解码：协议里不出现非 ASCII，避免依赖 QuickJS 是否带 TextEncoder。 */
function encodeAscii(text) {
  var ab = new ArrayBuffer(text.length);
  var view = new Uint8Array(ab);
  for (var i = 0; i < text.length; i++) view[i] = text.charCodeAt(i) & 0x7F;
  return view;
}

function decodeAscii(buf) {
  var u8 = new Uint8Array(buf);
  var out = '';
  for (var i = 0; i < u8.length; i++) out += String.fromCharCode(u8[i]);
  return out;
}

/* --------------------------------------------------------- 出站串行化 */

/* Frida 17 实测（2026-10-02，`agent_selftest.py` 用例 F 钉住，勿按直觉改）：
   `Socket.output.write()` 返回 **Promise**，而且**同一时刻只允许一个在飞**。
   上一次没 settle 时的第二次 write **不抛错、不排队**，而是立刻以
   `Error: stream has outstanding operation` **reject** —— 零字节送达。
   火并忘（fire-and-forget）的写法看不到这个 reject（无人处理它），于是
   「一次回调里连写多行」的上行只剩第一行到得了助手：真机上 `targets_ack`、
   `targets:applied`、`synth_ack`、`synth:frame` 就是这样整类消失的
   （定时器驱动的 `hb` 每 tick 只写一行，所以一直正常——这正是最难查的那种不对称）。

   修法：**所有**上行进同一队列，由 Promise 的 settle 驱动逐行发出：
   - FIFO ⇒ `targets_ack` 仍在 targets 应用**之后**发出，语义不提前；
   - 每行都在上一行 settle 之后才写 ⇒ 结构上不可能再撞上"单飞互斥"；
   - settle 回调带代次（txSeq）⇒ 断线/重连/挂起兜底后的迟到回调不得改写新状态。 */
var TX_QUEUE_MAX = 512;       /* 积压上限（≈4 分钟的 hb）；满了丢最新那条并计数 */
var TX_STALL_MS = 2000;       /* 单行写挂起超过这么久就强制放行队列 */

/* "stream has outstanding operation" 只做分类、不留原始文本（隐私红线）。 */
function isBusyWriteError(e) {
  return /outstanding operation/i.test(String(e));
}

/* 清空积压（换连接 / 断线）：这些都是"没发出去的上行"，如实计入 send_dropped。 */
function txDropAll() {
  if (txQueue.length > 0) {
    stat.send_dropped += txQueue.length;
    txQueue.length = 0;
  }
}

/* 队列 → socket 的唯一驱动。串行：一次只写一行，settle 后再写下一行。 */
function txPump() {
  if (txBusy || txQueue.length === 0) return;
  if (!connected || sock === null) { txDropAll(); return; }

  var mine = sock;
  var myTx = ++txSeq;
  var line = txQueue.shift();

  txBusy = true;
  txSince = Date.now();

  var p;
  try {
    p = mine.output.write(encodeAscii(line));
  } catch (e) {
    /* write 同步抛出（实测路径基本不可达）：这条丢了，并清空积压避免原地打转。 */
    if (myTx === txSeq) txBusy = false;
    stat.write_fail++;
    txDropAll();
    return;
  }

  if (!p || typeof p.then !== 'function') {
    /* 没有 Promise 的环境/桩（agent_logic_test.mjs 的桩就是这种）：按"已写完"处理。 */
    if (myTx !== txSeq) return;
    txBusy = false;
    stat.tx_lines++;
    txPump();
    return;
  }

  p.then(function () {
    if (myTx !== txSeq) return;        /* 已被更新的一代取代（断线/重连/兜底放行） */
    txBusy = false;
    stat.tx_lines++;
    txPump();
  }, function (e) {
    if (myTx !== txSeq) return;
    txBusy = false;
    if (isBusyWriteError(e)) stat.tx_busy_drop++;   /* 修复前每一行都死在这里且不留痕 */
    else stat.write_fail++;
    txPump();
  });
}

/* 入队 + 立即驱动。队列满就丢**最新**那条（保住已经排在前面的 ack/边沿顺序）。 */
function txEnqueue(line) {
  if (txQueue.length >= TX_QUEUE_MAX) { stat.tx_overflow++; return; }
  txQueue.push(line);
  if (txQueue.length > stat.tx_pending_peak) stat.tx_pending_peak = txQueue.length;
  txPump();
}

/* 挂起兜底：Promise 迟迟不 settle 时不让整个上行通道永久停摆。
   （仓库规则：后台机制的"偶发迟到"按必然事件设计——迟到回调不得污染新状态，
   所以这里推进代次，让旧回调回来后什么都不做。） */
function txCheckStall() {
  if (!txBusy) return;
  if (Date.now() - txSince < TX_STALL_MS) return;
  stat.tx_stall++;
  txSeq++;
  txBusy = false;
  logLine('tx:stall');                  /* 走队列，与其它上行同样串行 */
}

/* 唯一的上行出口。失败只计数，绝不抛出（抛出去会打断 Interceptor 回调）。
   只入队、不直接写：真正写入由 txPump 串行驱动（见上）。 */
function sendLine(obj) {
  if (!connected || sock === null) { stat.send_dropped++; return false; }
  var line;
  try { line = JSON.stringify(obj) + '\n'; } catch (e) { stat.write_fail++; return false; }
  txEnqueue(line);
  return true;
}

function logLine(msg) {
  sendLine({ type: 'log', t: Date.now(), msg: String(msg).slice(0, 400) });
}

/* 语音键帧轨迹（2026-10-02 排障新增）。真机出现"按了没反应"时，
   现有计数只能看到"最终有没有替换成功"，看不到卡在哪一步；这里在每帧
   语音键经过时打点，秒级限流防刷屏。 */
var SYNTH_TRACE = { window: 0, count: 0, maxPerSec: 8, dropped: 0 };
function synthTrace(msg) {
  var now = Date.now();
  if (now - SYNTH_TRACE.window >= 1000) { SYNTH_TRACE.window = now; SYNTH_TRACE.count = 0; }
  if (SYNTH_TRACE.count >= SYNTH_TRACE.maxPerSec) { SYNTH_TRACE.dropped++; return; }
  SYNTH_TRACE.count++;
  logLine('synth:frame ' + msg + (SYNTH_TRACE.dropped ? ' dropped=' + SYNTH_TRACE.dropped : ''));
  SYNTH_TRACE.dropped = 0;
}

/* ------------------------------------------------------------ 租约状态 */

/* 清键许可：助手在 LEASE_MS 内续过约，且未被显式解除。 */
function leaseOk() {
  if (disarmed || !connected) return false;
  if (lastRenewAt === 0) return false;   /* 还没收到第一次续约 ⇒ 从未武装 */
  return (Date.now() - lastRenewAt) <= LEASE_MS;
}

/* ------------------------------------------------------------ 命令处理 */

/* 校验下行给的 usage 数组：元素是 1..0xFFFF 的整数、无重复；允许空集。非法返回 null。
   usage 0 被拒绝：它在报告里表示"该槽为空"，不是一个可以按下的键。 */
function usageArrayOf(v) {
  if (!Array.isArray(v)) return null;
  var out = [];
  for (var i = 0; i < v.length; i++) {
    var n = v[i];
    if (typeof n !== 'number' || !isFinite(n)) return null;
    n = Math.floor(n);
    if (n <= 0 || n > 0xFFFF) return null;
    if (out.indexOf(n) >= 0) return null;
    out.push(n);
  }
  return out;
}

function sameUsageSet(a, b) {
  if (a.length !== b.length) return false;
  for (var i = 0; i < a.length; i++) if (a.indexOf(b[i]) < 0) return false;
  return true;
}

/* usage 列表 → 日志/上报用的十六进制串。 */
function usagesHex(us) {
  var out = [];
  for (var i = 0; i < us.length; i++) {
    var h = us[i].toString(16);
    while (h.length < 4) h = '0' + h;
    out.push('0x' + h);
  }
  return out.join(',');
}

function handleCommand(line) {
  tLastRx = Date.now();
  var cmd = null;
  try { cmd = JSON.parse(line); } catch (e) {
    /* 2026-09-29 run7 观察：targets/synth 的 ack 四轮全缺而 renew 正常——
       必须区分「字节没到 / 到了但损坏 / 处理了但 ack 没回」。parse 失败不再静默。 */
    logLine('cmd:parse_failed len=' + line.length + ' head=' + line.slice(0, 32));
    return;
  }
  if (!cmd || typeof cmd.type !== 'string') {
    logLine('cmd:bad_shape head=' + String(line).slice(0, 32));
    return;
  }
  /* 每条非 renew 下行都留痕：renew 500ms 一条太多，其余命令频次极低。 */
  if (cmd.type !== 'renew') logLine('cmd:' + cmd.type);

  /* 令牌校验：助手监听在 loopback，本地任意进程都能连上来冒充助手。
     带令牌时不匹配的命令一律忽略（尤其不能让伪造的 renew 把 agent 武装起来）。 */
  if (params.token) {
    if (cmd.token !== params.token) { stat.cmd_rejected++; return; }
  }

  if (cmd.type === 'renew') {
    if (!everRenewed) logLine('renew:first');                /* 本次连接首次续约 = 武装时刻 */
    lastRenewAt = Date.now();
    everRenewed = true;
    authFailures = 0;
    if (handshakeDone === false) handshakeDone = true;
    return;
  }
  if (cmd.type === 'arm') { disarmed = false; return; }
  if (cmd.type === 'disarm') { disarmed = true; lastRenewAt = 0; releaseEdges('disarm'); return; }
  if (cmd.type === 'mode') {
    mode = (cmd.clear === false) ? 'observe' : 'clear';
    logLine('mode:' + mode);
    return;
  }
  /* 下发动态捕获范围。两条护栏：report 只能来自语义按键白名单；clear 必须覆盖
     report，避免出现“已经上报但没有清掉原生边沿”的双触发。空集合是关闭增强捕获
     时的 fail-open 配置。clear 仍可额外带哨兵键供人工验收，以及语音键 0x003E
     作为产品 clear-only 目标（它不进 report，因此不产生映射边沿）。 */
  if (cmd.type === 'targets') {
    var rep = usageArrayOf(cmd.report);
    var clr = usageArrayOf(cmd.clear);
    if (rep === null || clr === null) {
      stat.cmd_rejected++; stat.targets_rejected++; logLine('targets:rejected_bad_array'); return;
    }
    for (var wi = 0; wi < rep.length; wi++) {
      if (TARGET_USAGES.indexOf(rep[wi]) < 0) {
        stat.cmd_rejected++; stat.targets_rejected++; logLine('targets:rejected_outside_whitelist'); return;
      }
    }
    var covers = true;
    for (var ti = 0; ti < rep.length; ti++) if (clr.indexOf(rep[ti]) < 0) covers = false;
    if (!covers) {
      stat.cmd_rejected++; stat.targets_rejected++; logLine('targets:rejected_clear_lacks_report'); return;
    }
    var nextGeneration = Number(cmd.generation);
    if (!isFinite(nextGeneration) || nextGeneration < 0) {
      stat.cmd_rejected++; stat.targets_rejected++; logLine('targets:rejected_bad_generation'); return;
    }
    var nextSourceKey = null;
    var nextSourceExclusive = false;
    if (cmd.source_key !== undefined) {
      var sourceKey = String(cmd.source_key).toLowerCase();
      var sourceRevision = Number(cmd.source_binding_revision);
      if (!/^[0-9a-f]{64}$/.test(sourceKey) ||
          sourceRevision !== SOURCE_BINDING_REVISION) {
        stat.cmd_rejected++; stat.targets_rejected++;
        logLine('targets:rejected_bad_source_key');
        return;
      }
      nextSourceKey = sourceKey;
      nextSourceExclusive = cmd.source_exclusive === true;
    }
    if (nextSourceKey !== selectedSourceKey || nextSourceExclusive !== sourceExclusive) {
      // 选择换代时先释放旧来源的按下状态，避免旧 activeSource 挡住新来源的报告
      // 或让应用继续以为某个键还按着。
      if (activeSource !== null || currentUsages().length > 0) {
        releaseEdges('source_selection_changed');
      }
      selectedSourceKey = nextSourceKey;
      sourceExclusive = nextSourceExclusive;
      sourceMode = selectedSourceKey === null ? 'legacy' : 'unverified';
      sourceFrames.clear();
      sourceHandles.clear();
      sourceCallsites.clear();
      sourceVtables.clear();
      logLine('source_binding:selected present=' +
        (selectedSourceKey === null ? 0 : 1) +
        ' exclusive=' + (sourceExclusive ? 1 : 0));
    }
    /* 先释放被移出目标集的按键，避免切换映射时留下旧 DOWN。 */
    var retained = [];
    var before = currentUsages();
    for (var ri = 0; ri < before.length; ri++) if (rep.indexOf(before[ri]) >= 0) retained.push(before[ri]);
    reportUsages = rep.slice();
    clearUsages = clr.slice();
    targetGeneration = Math.floor(nextGeneration);
    emitEdgesIfChanged(retained);
    stat.targets_applied++;
    sendLine({
      type: 'targets_ack', t: Date.now(), generation: targetGeneration,
      usages: reportUsages,
      source_key_present: selectedSourceKey !== null,
      source_binding: sourceMode
    });
    logLine('targets:applied generation=' + targetGeneration + ' report=' + usagesHex(reportUsages)
      + ' clear=' + usagesHex(clearUsages)
      + ' source=' + sourceMode);
    return;
  }
  /* 语音键热键合成配置。护栏：from 必须是语音键、to 必须是已实测映射的
     合成 usage（见 SYNTH_TO_WHITELIST 注释）。off 关闭并立即复位注入状态。 */
  if (cmd.type === 'gate') {
    /* 门内延迟开关（2026-10-03）：应用声明能力（W 1）后由助手下发；幂等。
       delay_ms 可覆盖常量（测试/调参），非法值回落 GATE_DELAY_MS。 */
    var gateOn = cmd.on !== false;
    var want = Number(cmd.delay_ms);
    gateDelayMs = gateOn ? ((want > 0 && want <= 2000) ? want : GATE_DELAY_MS) : 0;
    logLine('gate:' + (gateDelayMs > 0 ? 'on delay_ms=' + gateDelayMs : 'off'));
    return;
  }
  if (cmd.type === 'synth') {
    if (cmd.off === true) {
      synthFrom = 0; synthTo = 0;
      synthHeld = false;
      stat.synth_applied++;
      sendLine({ type: 'synth_ack', t: Date.now(), off: true });
      logLine('synth:off');
      return;
    }
    var sFrom = Number(cmd.from), sTo = Number(cmd.to);
    if (SYNTH_FROM_WHITELIST.indexOf(sFrom) < 0 || SYNTH_TO_WHITELIST.indexOf(sTo) < 0
        || sFrom === sTo) {
      stat.synth_rejected++;
      logLine('synth:rejected from=' + usagesHex([sFrom]) + ' to=' + usagesHex([sTo]));
      return;
    }
    synthFrom = sFrom; synthTo = sTo;
    stat.synth_applied++;
    sendLine({ type: 'synth_ack', t: Date.now(), from: synthFrom, to: synthTo });
    logLine('synth:applied from=' + usagesHex([synthFrom]) + ' to=' + usagesHex([synthTo]));
    return;
  }
  if (cmd.type === 'restore') { restoreOnLeave = (cmd.on !== false); return; }
  if (cmd.type === 'bye') { disarmed = true; lastRenewAt = 0; releaseEdges('bye'); return; }
}

function releaseEdges(reason) {
  var usages = [];
  for (var u in pressed) if (pressed[u]) usages.push(parseInt(u, 10));
  /* 即使当前没有按下，也要清掉活动来源：否则下一次异源报告会被挡住，
     而应用侧已经通过看门狗/断线释放了。 */
  activeSource = null;
  /* 强制释放/来源关闭后不再保持“合成键仍按下”的本地判断；否则下一帧
     会白等 200ms 的尾音排空，且状态与 OS 可能不一致。 */
  synthHeld = false;
  if (usages.length === 0) return;
  pressed = {};
  /* `edges_sent` 继续只表示“状态变化边沿”，保住 `target_hits × 2 == edges_sent`
     这条既有交叉校验；强制 UP 单独计数，日志/心跳仍能看出它发生过。 */
  stat.forced_releases++;
  sendLine({ type: 'edge', t: Date.now(), usages: [], released_all: true, reason: reason });
}

/* ------------------------------------------------------------ 读泵 */

function pump() {
  if (!connected || sock === null || pumpRunning) return;
  /* 记下"本次读属于哪条连接"。回调里必须核对，否则**旧连接的失败会误杀刚接上的
     新连接**（并发重连场景下这是真实可达的）。 */
  var mine = sock;
  pumpRunning = true;
  mine.input.read(4096).then(function (buf) {
    pumpRunning = false;
    if (!connected || sock !== mine) return;
    var len = 0;
    try { len = new Uint8Array(buf).length; } catch (e) { len = 0; }
    if (len === 0) { setTimeout(pump, 200); return; }
    rxBuffer += decodeAscii(buf);
    tLastRx = Date.now();                                 /* 看门狗：任何下行字节都算活着 */
    lastPumpAt = tLastRx;                                 /* 停顿探针：读泵真的处理了数据 */
    if (rxBuffer.length > MAX_LINE * 4) rxBuffer = '';   /* 异常保护 */
    var lines = rxBuffer.split('\n');
    rxBuffer = lines.pop();
    for (var i = 0; i < lines.length; i++) {
      if (lines[i].length > 0) handleCommand(lines[i]);
    }
    pump();
  }).catch(function () {
    pumpRunning = false;
    if (sock !== mine) return;     /* 已被更新的连接取代：别动它 */
    /* 读失败 = 这条连接死了。**必须走 dropConnection**：
       此前这里只写 `connected = false`，于是 retryNotBefore / sock / tLastRx 都不复位，
       而且"连接死过"这件事在统计里完全不可见。
       2026-09-23 自检台（用例 D）实测到后果：重连确实发生了，但 `rx_timeouts=0`、
       `auth_rejected=0`，任何计数器都读不出"连接断过一次"——排查时会被读成
       "看门狗从未触发"。 */
    stat.read_errors++;
    dropConnection('read_error', false);
  });
}

/* ------------------------------------------------------------ 连接 */

function connectOnce() {
  var port = params.port;
  if (!port) return Promise.reject(new Error('no port parameter'));

  /* 并发守卫：`Socket.connect` 到**没人监听**的端口要约 2.2s 才 reject
     （见文件头实测），而心跳周期是 1s —— 于是"启动新助手"的那一瞬间会同时有
     2~3 个 connect 在飞。全都成功之后，每个 `.then` 都写一次全局 `sock`：
     后写的赢，先写的那个 socket 变成无人引用的垃圾，被 JS GC 终结时发出 RST，
     在助手侧表现为 `10054/10053` + `[DISCONNECT] edges=0`。
     2026-09-23 真机接管轮实测：3 条连接、2 条被 RST，好在那一次"最新的一条"赢了；
     顺序反过来就会把好连接reset掉，接管路径变得看运气。

     修法：`attemptSeq` 决定谁有权写 `sock`（只有最新一次尝试），输家**主动 close**
     自己的 socket（主动关是 FIN，不会在助手侧变成 RST）。 */
  var myAttempt = ++attemptSeq;
  connecting = true;

  return Socket.connect({ family: 'ipv4', host: '127.0.0.1', port: port })
    .then(function (conn) {
      if (myAttempt === attemptSeq) connecting = false;
      if (connected || myAttempt !== attemptSeq) {
        stat.connect_raced++;
        try { if (typeof conn.close === 'function') conn.close(); } catch (e) { /* ignore */ }
        return false;
      }
      sock = conn;
      connected = true;
      rxBuffer = '';
      /* 新连接 = 新的鉴权判定代次：只有这条连接真的收到过 renew，才允许把
         "租约过期"当成链路问题（rx_silence）而不是令牌问题（auth_mismatch）。 */
      everRenewed = false;
      lastPumpAt = Date.now();
      /* 新连接 = 出站的新一代：旧队列属于上一条连接（连不上的那些上行），
         作废并如实计数；代次推进让旧连接的迟到 settle 回调什么也不做。 */
      txDropAll();
      txSeq++;
      txBusy = false;
      txSince = 0;
      try { if (typeof conn.setNoDelay === 'function') conn.setNoDelay(true); } catch (e) { /* 非关键 */ }
      tConnect = Date.now();
      tLastRx = Date.now();
      sendLine({
        type: 'hello',
        t: tConnect,
        token: params.token || '',
        agent: 'rc003_agent/1',
        build: AGENT_BUILD,
        pid: Process.id,
        arch: Process.arch,
        mode: mode,
        restore: restoreOnLeave,
        lease_ms: LEASE_MS,
        targets: reportUsages,
        target_generation: targetGeneration
      });
      pump();
      return true;
    }, function (err) {
      /* 失败的尝试也要归还 `connecting`（且只由最新那次尝试归还），
         否则一次 connect 超时就会把后面所有重连都挡在门外。 */
      if (myAttempt === attemptSeq) connecting = false;
      throw err;
    });
}

/* 断线后重连。**这条路径同时承担"助手重启但注入未重做"的情形**：
   DLL 已加载，LoadLibrary 不会重跑构造，agent 实例仍在，靠它连回新助手（令牌跨运行稳定）。

   但"断了"这件事在 socket 层看不到（写入不抛错，见文件头实测），所以断线判定放在
   heartbeat 里由**下行静默**给出，不在这里。 */
function ensureConnected() {
  if (connected) return;
  if (connecting) return;                       /* 已有一次在飞，别叠加（见 connectOnce） */
  if (Date.now() < retryNotBefore) return;      /* 鉴权失败后的慢速退避 */
  connectOnce().catch(function () { /* 下一轮再试 */ });
}

/* 把当前连接判死：关闭 socket、进入退避、等下一轮重连。
   `slow` = true 用于"连上了但一直没收到续约"（鉴权/换代），退避按连续失败次数
   逐步拉长；普通链路停顿（read_error / rx_silence）保持 1s，并清空鉴权失败计数。 */
function dropConnection(reason, slow) {
  logLine('dropped:' + reason);          /* 必须在置 connected=false **之前**发 */
  connected = false;
  if (slow) {
    authFailures++;
    retryNotBefore = Date.now() + authBackoffMs(authFailures);
  } else {
    authFailures = 0;
    retryNotBefore = Date.now() + RECONNECT_MS;
  }
  everRenewed = false;
  tConnect = 0;
  tLastRx = 0;
  pumpRunning = false;
  /* 出站队列属于这条已经判死的连接：推进代次、丢弃积压（迟到回调不得污染新连接）。
     `logLine('dropped:…')` 那一行已经在上面被发出（txPump 同步启动），不受这里影响。 */
  txSeq++;
  txBusy = false;
  txDropAll();
  try { if (sock !== null && typeof sock.close === 'function') sock.close(); } catch (e) { /* ignore */ }
  sock = null;
}

/* ------------------------------------------------------------ 报告处理 */

function targetSetIn(bytes) {
  var slots = [3, 5, 7];
  var found = [];
  for (var i = 0; i < slots.length; i++) {
    var o = slots[i];
    var u = bytes[o] | (bytes[o + 1] << 8);
    if (u === 0) continue;
    /* 用 reportUsages 而不是 clearUsages：额外哨兵键只清、不上报。 */
    if (reportUsages.indexOf(u) >= 0 && found.indexOf(u) < 0) found.push(u);
  }
  return found;
}

/* 清空集合视角。**与 targetSetIn 必须是两个函数**，这不是重复代码：
   2026-09-26 真机事故——canary（主页 0x004A）明明已下发（`targets:applied ... canary=1`），
   用户按主页键光标照常跳到行首。根因：onEnter 的早退门禁当时用的是 `targetSetIn()`
   （上报集合=三键），于是"只含哨兵键的报告"在门禁处就 return 了，下面那段用
   clearUsages 的清空循环**永远执行不到**——哨兵键从第一天起就是死代码。
   门禁必须问"这份报告有没有要清的东西"，而不是"有没有要上报的东西"。 */
function clearSetIn(bytes) {
  var slots = [3, 5, 7];
  var found = [];
  for (var i = 0; i < slots.length; i++) {
    var o = slots[i];
    var u = bytes[o] | (bytes[o + 1] << 8);
    if (u === 0) continue;
    if (clearUsages.indexOf(u) >= 0 && found.indexOf(u) < 0) found.push(u);
  }
  return found;
}

/* 合成视角：这份报告里有没有语音键（等待被替换）。门禁必须三类合一
   （上报 ∪ 清空 ∪ 合成）——2026-09-26 canary 死代码事故的同款坑：
   只含语音键的报告若在门禁处早退，替换逻辑永远执行不到。 */
function synthSetIn(bytes) {
  if (synthFrom === 0) return false;
  var slots = [3, 5, 7];
  for (var i = 0; i < slots.length; i++) {
    var o = slots[i];
    var u = bytes[o] | (bytes[o + 1] << 8);
    if (u === synthFrom) return true;
  }
  return false;
}

/* 唯一门禁。抽成函数是为了能被 `agent_logic_test.mjs` 直接调用（见同目录），
   把这次缺陷钉成回归项——纯静态的"源码里有没有这行"拦不住下一个人改回去。 */
function shouldTouchReport(bytes) {
  return targetSetIn(bytes).length > 0 || clearSetIn(bytes).length > 0
    || synthSetIn(bytes);
}

function sameSet(a, b) {
  if (a.length !== b.length) return false;
  for (var i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function currentUsages() {
  var out = [];
  for (var u in pressed) if (pressed[u]) out.push(parseInt(u, 10));
  out.sort(function (x, y) { return x - y; });
  return out;
}

/* 报告来源键。`NtQueryObject` 是只读查询，不触发设备 IOCTL，因此可以安全地
   在报告 hook 内对**首次见到的句柄**调用一次；之后按句柄缓存。查询失败不是
   错误路径：退回句柄字符串仍然能隔离不同设备，只是同一设备换句柄时可能
   被当成新来源（下一次 `NtClose` 会清掉旧缓存）。 */
function sourceKeyOf(handle) {
  var raw = handle.toString();
  if (Object.prototype.hasOwnProperty.call(sourceKeys, raw)) return sourceKeys[raw];
  var key = raw;
  if (ntQueryObject !== null) {
    try {
      var buf = Memory.alloc(512);
      var ret = Memory.alloc(4);
      /* ObjectNameInformation = 1；返回 OBJECT_NAME_INFORMATION:
         UNICODE_STRING { USHORT Length; USHORT MaximumLength; [pad]; PWSTR Buffer; } */
      var status = ntQueryObject(handle, 1, buf, 512, ret);
      if (status === 0) {
        var len = buf.readU16();
        var namePtr = buf.add(Process.pointerSize === 8 ? 8 : 4).readPointer();
        if (!namePtr.isNull() && len > 0 && len <= 512) {
          var name = namePtr.readUtf16String(len / 2);
          if (name && name.length > 0) key = name;
        }
      }
    } catch (e) {
      /* fail-open：保持句柄键，不因为查询失败而丢掉来源隔离。 */
    }
  }
  sourceKeys[raw] = key;
  return key;
}

/* ---------------------------------------------------------- 来源绑定实现 */
/* 机制与参考实现一致；本文件是独立集成版本，常量/命名按本仓库口径。
   参考：ZSTDJan/windows-remote-mic-app 提交 1e6b1d2，
   apps/windows/rc003/src/ovb_rc003/frida_hid_tap_runtime.py（GPL-3.0-only）。 */

function findAgentModule(name) {
  try {
    if (typeof Process.findModuleByName === 'function') return Process.findModuleByName(name);
    if (typeof Process.getModuleByName === 'function') return Process.getModuleByName(name);
  } catch (e) { /* module absent */ }
  return null;
}

function bufferHex(ptrValue, length) {
  var bytes = new Uint8Array(ptrValue.readByteArray(length));
  var out = '';
  for (var i = 0; i < bytes.length; i++) {
    out += (bytes[i] < 16 ? '0' : '') + bytes[i].toString(16);
  }
  return out;
}

function initializeSourceApi() {
  if (Process.arch !== 'x64') return;
  if (typeof NativeFunction !== 'function' || typeof Memory === 'undefined') return;
  try {
    var kernel = findAgentModule('kernel32.dll');
    if (kernel === null) return;
    var getSystemDirectory = new NativeFunction(
      kernel.getExportByName('GetSystemDirectoryW'), 'uint', ['pointer', 'uint']);
    var directory = Memory.alloc(65536);
    var count = getSystemDirectory(directory, 32768);
    if (!count || count >= 32768) return;
    var prefix = directory.readUtf16String(count) + '\\';
    var registry = Module.load(prefix + 'advapi32.dll');
    var crypto = Module.load(prefix + 'bcrypt.dll');
    var ntdll = findAgentModule('ntdll.dll');
    if (registry === null || crypto === null || ntdll === null) return;
    var api = {
      query: new NativeFunction(registry.getExportByName('RegQueryValueExW'), 'long',
        ['pointer', 'pointer', 'pointer', 'pointer', 'pointer', 'pointer']),
      regOpen: new NativeFunction(registry.getExportByName('RegOpenKeyExW'), 'long',
        ['pointer', 'pointer', 'uint', 'uint', 'pointer']),
      regClose: new NativeFunction(registry.getExportByName('RegCloseKey'), 'long',
        ['pointer']),
      queryKey: new NativeFunction(ntdll.getExportByName('NtQueryKey'), 'int',
        ['pointer', 'int', 'pointer', 'uint', 'pointer']),
      lookup: new NativeFunction(ntdll.getExportByName('RtlLookupFunctionEntry'), 'pointer',
        ['pointer', 'pointer', 'pointer']),
      hash: new NativeFunction(crypto.getExportByName('BCryptHash'), 'int',
        ['pointer', 'pointer', 'uint', 'pointer', 'uint', 'pointer', 'uint']),
      containerName: Memory.allocUtf16String('ContainerID')
    };
    var open = new NativeFunction(crypto.getExportByName('BCryptOpenAlgorithmProvider'), 'int',
      ['pointer', 'pointer', 'pointer', 'uint']);
    var algorithm = Memory.alloc(Process.pointerSize);
    if (open(algorithm, Memory.allocUtf16String('SHA256'), ptr(0), 0) !== 0) return;
    api.algorithm = algorithm.readPointer();
    sourceApi = api;
  } catch (e) {
    sourceApi = null;
  }
}

function containerSourceKey(key) {
  if (sourceApi === null || key === null || key.isNull()) return null;
  try {
    var size = Memory.alloc(4), type = Memory.alloc(4), value = Memory.alloc(80);
    type.writeU32(0);
    size.writeU32(80);
    var status = sourceApi.query(key, sourceApi.containerName, ptr(0), type, value, size);
    if (status !== 0 || type.readU32() !== 1) return null;
    var bytes = size.readU32();
    if (bytes === 0 || bytes > 160 || bytes % 2 !== 0) return null;
    var count = bytes / 2;
    if (value.add((count - 1) * 2).readU16() !== 0) return null;
    var text = value.readUtf16String(count - 1);
    var canonical = text.trim().replace(/^\{/, '').replace(/\}$/, '')
      .replace(/-/g, '').toLowerCase();
    if (!/^[0-9a-f]{32}$/.test(canonical) || /^0{32}$/.test(canonical)) return null;
    var data = Memory.alloc(SOURCE_CONTAINER_DOMAIN.length + 16);
    for (var i = 0; i < SOURCE_CONTAINER_DOMAIN.length; i++) {
      data.add(i).writeU8(SOURCE_CONTAINER_DOMAIN.charCodeAt(i) & 0xff);
    }
    for (var j = 0; j < 16; j++) {
      data.add(SOURCE_CONTAINER_DOMAIN.length + j)
        .writeU8(parseInt(canonical.slice(j * 2, j * 2 + 2), 16));
    }
    var digest = Memory.alloc(32);
    if (sourceApi.hash(sourceApi.algorithm, ptr(0), 0, data,
        SOURCE_CONTAINER_DOMAIN.length + 16, digest, 32) !== 0) return null;
    return bufferHex(digest, 32);
  } catch (e) {
    return null;
  }
}

function instanceSourceKey(key) {
  if (sourceApi === null || key === null || key.isNull()) return null;
  try {
    var buffer = Memory.alloc(8192), needed = Memory.alloc(4);
    var status = sourceApi.queryKey(key, 3, buffer, 8192, needed);
    if (status !== 0) return null;
    var length = buffer.readU32();
    if (length === 0 || length > 8188 || length % 2 !== 0) return null;
    var name = buffer.add(4).readUtf16String(length / 2);
    if (name.length * 2 !== length) return null;
    var parts = name.split('\\'), lower = parts.map(function (part) {
      return part.toLowerCase();
    });
    var index = 5;
    if (lower.slice(0, 4).join('\\') !== '\\registry\\machine\\system' ||
        !/^(currentcontrolset|controlset[0-9]{3})$/.test(lower[4]) ||
        lower[index] !== 'enum' || parts.length < index + 4 ||
        parts.slice(4).some(function (part) { return !part || part.indexOf('\0') >= 0; })) {
      return null;
    }
    var tail = lower.slice(index + 4);
    if (tail.length > 1 ||
        (tail.length === 1 && tail[0] !== 'device parameters')) return null;
    if (tail.length === 0) return containerSourceKey(key);
    var root = Memory.alloc(Process.pointerSize);
    var opened = sourceApi.regOpen(ptr('0xffffffff80000002'),
      Memory.allocUtf16String(parts.slice(3, index + 4).join('\\')), 0, 1, root);
    if (opened !== 0) return null;
    try {
      return containerSourceKey(root.readPointer());
    } finally {
      sourceApi.regClose(root.readPointer());
    }
  } catch (e) {
    return null;
  }
}

function pointerLoad(instruction, register) {
  var ops = instruction.operands;
  if (instruction.mnemonic !== 'mov' || ops.length !== 2 || ops[0].type !== 'reg' ||
      ops[0].value !== register || ops[1].type !== 'mem' || ops[1].size !== 8) return null;
  var mem = ops[1].value;
  if (mem.index || mem.segment || !Number.isInteger(mem.disp) ||
      mem.disp <= 0 || mem.disp > 4096) return null;
  return mem;
}

/* 从 DeviceIoControl 调用点反汇编出 UMDF 设备栈对象（rcx = [rbp/rbx/... + disp]）。
   这是参考实现验证过的 ABI；任何一步不成立都返回 null，由调用方 fail-closed。 */
function deviceStackLoad(module, returnAddress) {
  if (sourceApi === null || typeof Instruction === 'undefined' ||
      typeof Instruction.parse !== 'function') return null;
  if (returnAddress.compare(module.base) < 0 ||
      returnAddress.compare(module.base.add(module.size)) > 0) return null;
  var cacheKey = returnAddress.toString();
  if (sourceCallsites.has(cacheKey)) return sourceCallsites.get(cacheKey);
  var result = null;
  try {
    var imageBase = Memory.alloc(8);
    var entry = sourceApi.lookup(returnAddress.sub(1), imageBase, ptr(0));
    if (entry.isNull() || !imageBase.readPointer().equals(module.base)) return null;
    var cursor = module.base.add(entry.readU32());
    var end = module.base.add(entry.add(4).readU32());
    if (cursor.compare(module.base) < 0 ||
        cursor.compare(module.base.add(module.size)) >= 0 ||
        returnAddress.compare(end) > 0 ||
        returnAddress.sub(cursor).toUInt32() > 8192) return null;
    var candidate = null;
    while (cursor.compare(returnAddress) < 0) {
      var instruction = Instruction.parse(cursor);
      var next = instruction.next;
      if (next.compare(returnAddress) > 0) break;
      var load = pointerLoad(instruction, 'rcx');
      if (load && /^(rbx|rbp|rsi|rdi|r12|r13|r14|r15)$/.test(load.base)) {
        candidate = { base: load.base, disp: load.disp };
      } else if (instruction.mnemonic === 'call' && next.equals(returnAddress)) {
        result = candidate;
      } else if (!/^(mov|lea|nop)$/.test(instruction.mnemonic) ||
                 (instruction.operands[0] && instruction.operands[0].type === 'reg' &&
                  !/^(rax|eax|r8|r8d|r9|r9d|rdx|edx)$/.test(
                    instruction.operands[0].value))) {
        candidate = null;
      }
      cursor = next;
    }
  } catch (e) {
    result = null;
  }
  if (sourceCallsites.size < 64) sourceCallsites.set(cacheKey, result);
  return result;
}

/* 校验 QueryInterface 的 IID 两半，确认对象确实是 UMDF 设备栈接口；不调用
   未知 C++ 方法、不依赖 RTTI。 */
function deviceStackInterface(module, queryInterface) {
  if (sourceApi === null || typeof Instruction === 'undefined' ||
      typeof Instruction.parse !== 'function') return false;
  if (queryInterface.compare(module.base) < 0 ||
      queryInterface.compare(module.base.add(module.size)) >= 0) return false;
  try {
    var imageBase = Memory.alloc(8);
    var entry = sourceApi.lookup(queryInterface, imageBase, ptr(0));
    if (entry.isNull() || !imageBase.readPointer().equals(module.base) ||
        !module.base.add(entry.readU32()).equals(queryInterface)) return false;
    var end = module.base.add(entry.add(4).readU32());
    if (end.sub(1).compare(module.base) < 0 ||
        end.compare(module.base.add(module.size)) > 0 ||
        end.sub(queryInterface).toUInt32() > 512) return false;
    var iid = [0x7a, 0x2d, 0xfa, 0x5b, 0x66, 0xf7, 0xd3, 0x4a,
               0x95, 0x9e, 0xd8, 0xfe, 0x0f, 0x0e, 0x83, 0xe1];
    var cursor = queryInterface, previous = null, low = false, high = false;
    while (cursor.compare(end) < 0) {
      var instruction = Instruction.parse(cursor), ops = instruction.operands;
      if (instruction.next.compare(end) > 0) return false;
      if (previous && /^(sub|cmp)$/.test(instruction.mnemonic) && ops.length === 2 &&
          ops[0].type === 'reg' && ops[0].value === 'rax' &&
          ops[1].type === 'mem' && ops[1].size === 8 && ops[1].value.base === 'rip') {
        var before = previous.operands;
        if (previous.mnemonic === 'mov' && before.length === 2 && before[0].type === 'reg' &&
            before[0].value === 'rax' && before[1].type === 'mem' && before[1].size === 8 &&
            before[1].value.base === 'rdx' && !before[1].value.index) {
          var half = before[1].value.disp;
          var address = instruction.next.add(ops[1].value.disp).sub(half);
          if ((half === 0 || half === 8) &&
              address.compare(module.base) >= 0 &&
              address.add(16).compare(module.base.add(module.size)) <= 0) {
            var matches = true;
            for (var i = 0; i < 16; i++) {
              if (address.add(i).readU8() !== iid[i]) { matches = false; break; }
            }
            if (matches) {
              if (half === 0) low = true; else high = true;
            }
          }
        }
      }
      previous = instruction;
      cursor = instruction.next;
    }
    return low && high;
  } catch (e) {
    return false;
  }
}

/* UMDF 设备对象 → 设备实例注册表键。第 31 槽是已验证的纯字段 getter。 */
function deviceRegistryKey(module, object) {
  try {
    var vtable = object.readPointer();
    if (vtable.compare(module.base) < 0 ||
        vtable.add(32 * 8).compare(module.base.add(module.size)) > 0) return null;
    var cachedOffset = sourceVtables.get(vtable.toString());
    if (cachedOffset !== undefined) return object.add(cachedOffset).readPointer();
    if (!deviceStackInterface(module, vtable.readPointer())) return null;
    var getter = vtable.add(31 * 8).readPointer();
    if (getter.compare(module.base) < 0 ||
        getter.add(16).compare(module.base.add(module.size)) > 0) return null;
    var instruction = Instruction.parse(getter);
    var field = pointerLoad(instruction, 'rax');
    if (field === null || field.base !== 'rcx' ||
        Instruction.parse(instruction.next).mnemonic !== 'ret') return null;
    if (sourceVtables.size < 64) sourceVtables.set(vtable.toString(), field.disp);
    return object.add(field.disp).readPointer();
  } catch (e) {
    return null;
  }
}

function resolveCopyDevice(context, returnAddress, handle) {
  try {
    var module = Process.findModuleByAddress(returnAddress);
    if (module === null || module.name.toLowerCase() !== 'wudfhost.exe') return null;
    var load = deviceStackLoad(module, returnAddress);
    if (load === null) return null;
    var object = context[load.base];
    if (!object || object.isNull() ||
        !object.add(load.disp).readPointer().equals(handle)) return null;
    var registryKey = deviceRegistryKey(module, object);
    if (registryKey === null || registryKey.isNull()) return null;
    var handleKey = handle.toString();
    var cached = sourceHandles.get(handleKey);
    if (cached && cached.object.equals(object) &&
        cached.registryKey.equals(registryKey)) return cached.key;
    var key = instanceSourceKey(registryKey);
    if (key !== null && sourceHandles.size < 64) {
      sourceHandles.set(handleKey, { object: object, registryKey: registryKey, key: key });
    }
    return key;
  } catch (e) {
    return null;
  }
}

/* 内层复制入口读取线程栈里最近一次外层 DeviceIoControl frame；只有同一
   handle/缓冲区/长度才认。共享宿主不能借用独占回退。 */
function copySource(args) {
  if (selectedSourceKey === null) return null;
  try {
    var frames = sourceFrames.get(Process.getCurrentThreadId());
    var frame = frames && frames[frames.length - 1];
    if (frame && frame.handle.equals(args[0]) && frame.metadata.equals(args[6]) &&
        frame.buffer.equals(args[8]) && frame.inputLength === args[7].toUInt32() &&
        frame.outputLength === args[9].toUInt32()) {
      if (frame.key !== null && frame.key !== undefined) {
        return frame.key === selectedSourceKey
          ? { kind: 'device', key: frame.key }
          : { kind: 'other', key: frame.key };
      }
      if (sourceExclusive) return { kind: 'exclusive', key: null };
    }
    if (sourceExclusive) return { kind: 'exclusive', key: null };
  } catch (e) { /* fall through */ }
  return null;
}

/* 读 WUDFHost 的实际 PE 导入槽。Frida 的 getExportByName 可能返回相邻槽；
   直接解析 IAT，避免挂错函数。 */
function deviceIoControlImportSlot(module) {
  function span(rva, size) {
    if (!Number.isInteger(rva) || rva < 0 || !Number.isInteger(size) || size < 1 ||
        rva > module.size - size) throw new Error('invalid import range');
    return module.base.add(rva);
  }
  function nameAt(rva) {
    var name = '';
    for (var i = 0; i < 256; i++) {
      var ch = span(rva + i, 1).readU8();
      if (ch === 0) return name;
      name += String.fromCharCode(ch);
    }
    throw new Error('unterminated import name');
  }
  sourceEntryStatus = 'invalid_import_table';
  if (span(0, 64).readU16() !== 0x5a4d) return null;
  var ntRva = module.base.add(0x3c).readU32(), nt = span(ntRva, 24);
  if (nt.readU32() !== 0x4550 || nt.add(4).readU16() !== 0x8664 ||
      nt.add(20).readU16() < 128) return null;
  var optional = span(ntRva + 24, nt.add(20).readU16());
  if (optional.readU16() !== 0x20b || optional.add(56).readU32() !== module.size ||
      optional.add(108).readU32() < 2) return null;
  var directoryRva = optional.add(120).readU32();
  var directorySize = optional.add(124).readU32();
  if (directoryRva === 0 || directorySize < 20) return null;
  span(directoryRva, directorySize);
  var found = null;
  for (var index = 0; index < Math.min(1024, Math.floor(directorySize / 20)); index++) {
    var descriptor = span(directoryRva + index * 20, 20);
    var lookup = descriptor.readU32(), table = descriptor.add(16).readU32();
    var dllName = descriptor.add(12).readU32();
    if ((lookup | table | dllName | descriptor.add(4).readU32() |
         descriptor.add(8).readU32()) === 0) {
      sourceEntryStatus = found === null ? 'import_missing' : 'target_unverified';
      return found;
    }
    if (lookup === 0 || table === 0 || dllName === 0 || nameAt(dllName).length === 0) return null;
    var terminated = false;
    for (var entry = 0; entry < 4096; entry++) {
      var name = span(lookup + entry * 8, 8).readU64();
      if (name.compare(uint64(0)) === 0) { terminated = true; break; }
      var slot = span(table + entry * 8, 8);
      if (name.and(uint64('0x8000000000000000')).compare(uint64(0)) !== 0) continue;
      if (name.compare(uint64(0xffffffff)) > 0) return null;
      var nameRva = name.toNumber();
      span(nameRva, 3);
      if (nameAt(nameRva + 2) !== 'DeviceIoControl') continue;
      if (found !== null) { sourceEntryStatus = 'import_ambiguous'; return null; }
      found = slot;
    }
    if (!terminated) return null;
  }
  return null;
}

function deviceIoControlEntry(module) {
  try {
    var slot = deviceIoControlImportSlot(module);
    if (slot === null) return null;
    var target = slot.readPointer();
    if (target.isNull()) return null;
    for (var i = 0; i < 2; i++) {
      var owner = findAgentModule(i === 0 ? 'kernel32.dll' : 'kernelbase.dll');
      if (owner === null) continue;
      var resolved = owner.findExportByName('DeviceIoControl');
      if (resolved !== null && target.equals(resolved)) {
        sourceEntryStatus = 'verified';
        return target;
      }
      var exported = owner.enumerateExports().find(function (item) {
        return item.name === 'DeviceIoControl' && item.type === 'function';
      });
      if (exported && target.equals(exported.address)) {
        sourceEntryStatus = 'verified';
        return target;
      }
    }
    sourceEntryStatus = 'target_unverified';
    return null;
  } catch (e) {
    sourceEntryStatus = 'entry_exception';
    return null;
  }
}

function installSourceHook() {
  initializeSourceApi();
  if (sourceApi === null) {
    sourceEntryStatus = 'api_unavailable';
    logLine('source:entry status=api_unavailable');
    return;
  }
  if (typeof Instruction === 'undefined' || typeof Instruction.parse !== 'function') {
    sourceEntryStatus = 'instruction_unavailable';
    logLine('source:entry status=instruction_unavailable');
    return;
  }
  var host = findAgentModule('WUDFHost.exe');
  if (host === null) {
    sourceEntryStatus = 'host_missing';
    logLine('source:entry status=host_missing');
    return;
  }
  var target = deviceIoControlEntry(host);
  if (target === null) {
    logLine('source:entry status=' + sourceEntryStatus);
    return;
  }
  try {
    Interceptor.attach(target, {
      onEnter: function (args) {
        this.sourceFrame = null;
        if (selectedSourceKey === null) return;
        var frame = {
          handle: args[0],
          metadata: args[2],
          inputLength: args[3].toUInt32(),
          buffer: args[4],
          outputLength: args[5].toUInt32(),
          key: null
        };
        if (args[1].toUInt32() === TARGET_IOCTL &&
            frame.inputLength === 8 && frame.outputLength === 9) {
          frame.key = resolveCopyDevice(this.context, this.returnAddress, args[0]);
        }
        var thread = Process.getCurrentThreadId();
        var frames = sourceFrames.get(thread) || [];
        frames.push(frame);
        sourceFrames.set(thread, frames);
        this.sourceFrame = frame;
        this.sourceThread = thread;
      },
      onLeave: function () {
        if (this.sourceFrame === null) return;
        var frames = sourceFrames.get(this.sourceThread);
        if (!frames) return;
        if (frames.pop() !== this.sourceFrame || frames.length === 0) {
          sourceFrames.delete(this.sourceThread);
        }
      }
    });
    sourceEntryStatus = 'verified';
    logLine('source:entry status=verified');
  } catch (e) {
    sourceEntryStatus = 'hook_exception';
    logLine('source:entry status=hook_exception');
  }
}

function emitEdgesIfChanged(found, source, rec) {
  var sorted = found.slice().sort(function (x, y) { return x - y; });
  /* 防御性第二道：onEnter 已对异源报告早退，这里再保证一次“异源不能改状态”。
     只有“当前按下来源”的空报告才是真正的 UP；异源空报告只计数。 */
  if (source !== undefined && activeSource !== null && source !== activeSource) {
    stat.foreign_reports++;
    return null;
  }
  if (source !== undefined && activeSource === null && sorted.length > 0) {
    activeSource = source;
  }
  if (sameSet(sorted, currentUsages())) return null;
  pressed = {};
  for (var i = 0; i < sorted.length; i++) pressed[sorted[i]] = true;
  /* 无按下状态就没有“当前来源”可归属；目标集合变更把它清空时也一样。
     否则异源报告会被一个已经不存在的按下状态长期挡住。 */
  if (sorted.length === 0) activeSource = null;
  stat.edges_sent++;
  sendLine({
    type: 'edge',
    t: Date.now(),
    usages: sorted,
    buttons: sorted.map(function (u) { return TARGET_NAMES[u] || ('0x' + u.toString(16)); }),
    n: sorted.length,
    /* 来源画像（2026-11-25）：只加诊断字段，助手按字段名取值，多一个键不影响解析。 */
    src: rec === null || rec === undefined ? 0 : rec.id,
    /* 状态变化也有 reason：否则日志里会打出一条空的 `reason=`，
       而 `reason` 存在的意义就是区分“正常状态变化”与“被强制释放”。 */
    reason: 'state'
  });
  return sorted;
}

function writeReport(ptr, bytes) {
  var buf = new Uint8Array(bytes.length);
  for (var i = 0; i < bytes.length; i++) buf[i] = bytes[i];
  try {
    ptr.writeByteArray(buf.buffer);
    return { ok: true, path: 'direct' };
  } catch (e1) {
    try {
      Memory.protect(ptr, bytes.length, 'rw-');
      ptr.writeByteArray(buf.buffer);
      return { ok: true, path: 'protect' };
    } catch (e2) {
      return { ok: false, path: 'none', err: String(e1) + ' / ' + String(e2) };
    }
  }
}

function installHook() {
  var ntdll = Process.getModuleByName('ntdll.dll');
  /* 设备来源查询只读、无设备 IOCTL；Node 逻辑台没有 NativeFunction，保持 null，
     此时 sourceKeyOf 退回句柄字符串（回归台仍能验证来源隔离）。 */
  try {
    if (typeof NativeFunction === 'function') {
      var query = ntdll.getExportByName('NtQueryObject');
      if (query !== null && !query.isNull()) {
        ntQueryObject = new NativeFunction(query, 'int',
          ['pointer', 'int', 'pointer', 'uint', 'pointer']);
      }
    }
  } catch (e) {
    ntQueryObject = null;
  }

  /* 外层 DeviceIoControl 来源归因必须先于内层复制 hook 安装：内层回调只读
     当前线程栈上的 frame。来源 API 不可用时这里只记状态，不阻塞旧路径。 */
  installSourceHook();

  var fn = ntdll.getExportByName('NtDeviceIoControlFile');
  if (fn === null || fn.isNull()) {
    logLine('hook:export_missing');
    return false;
  }

  Interceptor.attach(fn, {
    onEnter: function (args) {
      this.hit = false;
      try {
        stat.ioctl_calls++;
        if (args[5].toUInt32() !== TARGET_IOCTL) return;

        var inLen = args[7].toUInt32();
        var outLen = args[9].toUInt32();
        if (inLen !== 8 || outLen < 9) return;

        var outPtr = args[8];
        if (outPtr === null || outPtr.isNull()) return;

        var inPtr = args[6];
        if (inPtr === null || inPtr.isNull()) return;
        var inBytes = new Uint8Array(inPtr.readByteArray(8));
        if (inBytes[4] !== 0x02 || inBytes[5] !== 0x01) return;

        if (outPtr.readU8() !== REPORT_ID) return;
        if (args[0] === null || args[0].isNull()) return;

        /* 2026-11-15：报告流活性先于来源/usage 判定——只看“宿主还收得到这份报告吗”。
           设备节点在位、心跳与租约全绿，但这里不涨，就是报告流断了。 */
        lastReportAt = Date.now();
        stat.reports_seen++;

        /* 2026-11-12：先按来源归属。活动来源（产生当前 DOWN 的那台设备）之外
           的报告一律不碰——尤其不能让它的一帧空报告/释放报告结束遥控器的长按。
           这里必须在 `this.hit = true` 之前早退：onLeave 只负责恢复我们改过的
           缓冲区，异源报告我们一个字节都没动。 */
        var source;
        if (selectedSourceKey !== null) {
          /* 2026-12-02：来源绑定。只有外层 DeviceIoControl 调用点解析出的
             UMDF 设备对象 ContainerID 与 helper 下发的所选遥控器摘要一致，
             才允许继续。共享宿主里解析失败/解析到别的设备一律 fail-closed：
             不清键、不报边沿、不抢来源——物理键盘不会被当成遥控器。 */
          var boundSource = copySource(args);
          if (boundSource === null) {
            stat.source_unverified++;
            var unverifiedShape = sourceReportShape(args, outPtr, null);
            if (stat.source_unverified === 1 || stat.source_unverified % 100 === 0) {
              logLine('source_binding unverified n=' + stat.source_unverified
                + ' voice=' + unverifiedShape.voice
                + ' slot=' + unverifiedShape.slot
                + ' h=' + String(args[0])
                + ' entry=' + sourceEntryStatus);
            }
            if (unverifiedShape.voice) {
              noteVoiceUnattributed('unverified', unverifiedShape, args[0]);
            }
            return;
          }
          if (boundSource.kind === 'other') {
            stat.source_mismatch++;
            var mismatchShape = sourceReportShape(args, outPtr, boundSource.key);
            if (stat.source_mismatch === 1 || stat.source_mismatch % 100 === 0) {
              logLine('source_binding mismatch n=' + stat.source_mismatch
                + ' src_hash=' + mismatchShape.src_hash
                + ' sel_hash=' + diagHash(String(selectedSourceKey))
                + ' voice=' + mismatchShape.voice
                + ' slot=' + mismatchShape.slot
                + ' h=' + String(args[0])
                + ' entry=' + sourceEntryStatus);
            }
            if (mismatchShape.voice) {
              noteVoiceUnattributed('mismatch', mismatchShape, args[0]);
            }
            return;
          }
          if (boundSource.kind === 'exclusive' && !sourceExclusive) {
            stat.source_unverified++;
            logLine('source_binding exclusive_rejected');
            return;
          }
          source = boundSource.kind + ':' + (boundSource.key || 'exclusive');
          /* 对外的状态口径固定为 verified / exclusive / unverified / mismatch：
             device 与 exclusive 是内部分支，不能直接当心跳状态（否则验收按
             `source_binding=verified` 找不到证据）。 */
          sourceMode = sourceBindingStatus(boundSource.kind);
          stat.source_verified++;
        } else {
          source = sourceKeyOf(args[0]);
          sourceMode = 'legacy';
        }
        /* 来源画像（2026-11-25，只诊断）：必须在异源早退之前记录——异源报告正是
           要观察的对象。只读元数据，任何异常都不得影响清键与边沿（fail-open）。 */
        this.diag = null;
        this.iosb = args[4];
        try {
          this.diag = diagTouch(args[0], inBytes, outLen);
        } catch (e) {
          stat.diag_errors++;
        }
        /* 2026-11-27 现场（RC001 + BLE 手柄共宿）：手柄以 ~124 份/秒持续上报，17 字节
           缓冲区里的数据字节被当成遥控器 usage，单帧命中 0x0066 → 触发「电源 → 宏」。
           遥控器的报告固定 9 字节（同一硬件串/描述符）。这里按报告长度做设备类判别：
           非遥控器长度的报告整类忽略——不清键、不报边沿、不抢来源归属。
           这是“按设备类排除”，不是“按宿主让出按键”，所以不牺牲任何按键、无 60ms 窗口代价。 */
        if (outLen !== REMOTE_REPORT_LEN) {
          stat.len_rejected++;
          if (stat.len_rejected === 1 || stat.len_rejected % 1000 === 0) {
            logLine('len_reject out_len=' + outLen + ' expected=' + REMOTE_REPORT_LEN
              + ' n=' + stat.len_rejected);
          }
          return;
        }
        /* 来源白名单：先只读判断这一帧是否含语音键（不改内容），用它给遥控器来源打标签；
           已学到来源后，其它来源整类忽略——不清键、不上报、不抢来源归属。 */
        var probe = null;
        try {
          probe = new Uint8Array(outPtr.readByteArray(9));
        } catch (e) {
          probe = null;
        }
        if (selectedSourceKey === null) {
          if (probe !== null && hasVoiceKey(probe)) {
            noteVoiceSource(source);
          }
          if (remoteSource !== null && source !== remoteSource) {
            stat.foreign_source_ignored++;
            if (stat.foreign_source_ignored === 1 || stat.foreign_source_ignored % 1000 === 0) {
              logLine('source_ignored n=' + stat.foreign_source_ignored);
            }
            return;
          }
        }
        if (activeSource !== null && source !== activeSource) {
          stat.foreign_reports++;
          if (stat.foreign_reports <= 5 || stat.foreign_reports % 100 === 0) {
            logLine('source:foreign n=' + stat.foreign_reports);
          }
          return;
        }

        this.hit = true;
        this.outPtr = outPtr;
        this.outLen = outLen;
        this.cleared = false;
        this.restored = false;

        var bytes = probe !== null ? probe : new Uint8Array(outPtr.readByteArray(9));
        var found = targetSetIn(bytes);      /* 主程序动态上报集合 */
        var toClear = clearSetIn(bytes);     /* 上报集合 + 哨兵键（如有） */
        var synthSeen = synthSetIn(bytes);
        /* 没有活动来源时，只有这份报告真的含目标键/哨兵键/语音键才认领来源；
           异源设备的普通空报告不能抢占归属。 */
        if (activeSource === null && (found.length > 0 || toClear.length > 0 || synthSeen)) {
          activeSource = source;
        }
        this.orig = bytes;

        /* 边沿上报必须早于/独立于清键：即使租约过期不上报也要如实反映状态 */
        var emitted = emitEdgesIfChanged(found, source, this.diag);
        if (emitted !== null && this.diag !== null) {
          this.edgeNote = {
            src: this.diag.id,
            u: usagesHex(emitted),
            slot: firstMatchedSlot(bytes, emitted)
          };
        }

        /* 语音键释放保持（2026-10-23 尾字丢失）：上一帧真的替换过合成键，
           这一帧不含语音键 = 物理释放。先睡 RELEASE_HOLD_MS 再让零报告通过；
           期间 OS 仍认为合成键按下，豆包继续收音，应用把尾音排空到声卡。
           释放帧可能不含任何目标键，所以这段必须在 shouldTouchReport 早退之前。 */
        if (!synthSeen && synthHeld && leaseOk() && mode === 'clear') {
          try {
            Thread.sleep(RELEASE_HOLD_MS / 1000);
            synthTrace('release hold_ms=' + RELEASE_HOLD_MS);
          } catch (e) {
            logLine('synth:release hold fail=' + String(e).slice(0, 80));
          }
          synthHeld = false;
        }

        /* 语音键/哨兵键不写 `pressed`，因此上面的 `emitEdgesIfChanged` 会因为
           “空集 == 空集”提前返回。若这份报告已经没有按下的目标键、也不是语音
           按下帧，就把来源归属清掉——否则一次 F5/哨兵键会把 `activeSource`
           永久钉在错误的设备上，之后遥控器的按键全被当成异源忽略。 */
        if (!synthSeen && !synthHeld && activeSource === source
            && currentUsages().length === 0) {
          activeSource = null;
        }

        /* 门禁走 `shouldTouchReport`（= 上报 ∪ 清空），**不能**只走 found：
           只含哨兵键的报告会被漏掉，哨兵键就永远清不掉（2026-09-26 真机）。 */
        if (!shouldTouchReport(bytes)) return;

        if (found.length > 0) stat.target_hits++;
        /* 哨兵键命中单独计数：它不上报边沿，若混进 target_hits，
           "target_hits × 2 == edges_sent"这条交叉校验就再也读不懂了。 */
        for (var ci = 0; ci < toClear.length; ci++) {
          /* 语音键是产品 clear-only 目标，不是哨兵键；计入 canary 会让
             “哨兵键是否生效”这一诊断判据被每次语音按压污染。 */
          if (toClear[ci] === VOICE_KEY_HID_USAGE) continue;
          if (reportUsages.indexOf(toClear[ci]) < 0) { stat.canary_hits++; break; }
        }

        if (synthSeen) {
          /* 来源画像：语音键只可能来自遥控器（用户按下）——这里带上来源 id，
             现场据此把 `diag:src` 里的某一条直接认定为"遥控器"，不必靠时间猜。 */
          synthTrace('seen mode=' + mode + ' lease=' + (leaseOk() ? 1 : 0)
            + ' disarmed=' + (disarmed ? 1 : 0) + ' connected=' + (connected ? 1 : 0)
            + ' clears_ok=' + stat.clears_ok
            + ' src=' + (this.diag === null || this.diag === undefined ? 0 : this.diag.id));
        }

        if (!leaseOk()) { stat.lease_expired++; if (synthSeen) synthTrace('skip reason=lease'); return; }
        if (mode !== 'clear') { if (synthSeen) synthTrace('skip reason=mode_' + mode); return; }
        if (stat.clears_ok >= MAX_CLEARS) { if (synthSeen) synthTrace('skip reason=clear_cap'); return; }

        /* 门内延迟（2026-10-03）：把语音键按下帧的呈现推迟到应用的输入法切换完成
           之后（见 GATE_DELAY_MS）。只作用于按下帧（synthSeen）；释放帧不经过这里
           ⇒ 呈现成对性不变。任何异常 fail-open（不延迟 = 现状），只计数 + 记日志。 */
        if (synthSeen && gateDelayMs > 0) {
          try {
            Thread.sleep(gateDelayMs / 1000); // Frida 接收秒，gate 协议与日志使用毫秒。
            stat.gate_delays++;
            logLine('synth:gate delay_ms=' + gateDelayMs);
          } catch (e) {
            stat.gate_fail++;
            logLine('synth:gate fail=' + String(e).slice(0, 80));
          }
        }

        /* 只清目标 usage 所在的两个字节，其余一字节不动。
           语音键合成（synthFrom !== 0 时）在同一循环里做槽内替换：
           物理报告含语音键 → 该槽呈现合成 usage；物理释放 → 报告自然回零，
           合成键随之消失（HID 状态语义 = UP），粘键在结构上不可能。 */
        var patched = bytes.slice();
        var changed = false;
        var synthChanged = false;
        var voiceClearChanged = false;
        for (var i = 0; i < 3; i++) {
          var o = 3 + i * 2;
          var u = bytes[o] | (bytes[o + 1] << 8);
          if (u === 0) continue;
          if (synthFrom !== 0 && u === synthFrom) {
            patched[o] = synthTo & 0xff;
            patched[o + 1] = (synthTo >> 8) & 0xff;
            changed = true;
            synthChanged = true;
            continue;
          }
          /* 用 clearUsages：产品路径覆盖动态目标；验收时可能多一个哨兵键。 */
          if (clearUsages.indexOf(u) < 0) continue;
          patched[o] = 0;
          patched[o + 1] = 0;
          changed = true;
          if (u === VOICE_KEY_HID_USAGE) voiceClearChanged = true;
        }
        if (!changed) { if (synthSeen) synthTrace('skip reason=nochange'); return; }

        var res = writeReport(outPtr, patched);
        if (!res.ok) { stat.clears_fail++; if (synthSeen) synthTrace('skip reason=write_fail'); return; }

        var back = new Uint8Array(outPtr.readByteArray(9));
        if (back[0] === patched[0] && back[3] === patched[3] &&
            back[4] === patched[4] && back[5] === patched[5] &&
            back[6] === patched[6] && back[7] === patched[7] &&
            back[8] === patched[8]) {
          stat.clears_ok++;
          if (synthChanged) {
            stat.synth_hits++;
            synthTrace('replace ok to=0x' + synthTo.toString(16));
            synthHeld = true;
          }
          if (voiceClearChanged) {
            stat.voice_clear_hits++;
            /* 只记首条与每 20 条：证明 clear-only 路径真的生效，又不刷爆日志。 */
            if (stat.voice_clear_hits === 1 || stat.voice_clear_hits % 20 === 0) {
              logLine('voice:clear n=' + stat.voice_clear_hits + ' mode=clear');
            }
          }
          this.cleared = true;
        } else {
          stat.clears_fail++;
          if (synthSeen) synthTrace('skip reason=verify_mismatch');
        }
      } catch (e) {
        stat.errors++;
      }
    },

    onLeave: function (retval) {
      /* 来源画像：先记录完成状态/长度（异源报告同样要观察），再做原有的回写。 */
      try {
        if (this.diag) diagComplete(this.diag, this.iosb, this.edgeNote);
      } catch (e) {
        stat.diag_errors++;
      }
      if (!this.hit || !this.cleared || !restoreOnLeave) return;
      try {
        var cur = new Uint8Array(this.outPtr.readByteArray(9));
        /* 内核若在调用期间改写过缓冲区，就放弃回写并如实计数 */
        if (cur[0] !== this.orig[0] || cur[3] !== 0 || cur[4] !== 0 ||
            cur[5] !== 0 || cur[6] !== 0 || cur[7] !== 0 || cur[8] !== 0) {
          stat.kernel_changed++;
          return;
        }
        var res = writeReport(this.outPtr, this.orig);
        if (!res.ok) { stat.restore_skipped++; return; }
        stat.restores_ok++;
      } catch (e) {
        stat.errors++;
      }
    }
  });

  /* 设备拔掉/重连时宿主会关闭该设备的句柄；若它正是当前按下来源，
     必须补发一次 UP，否则应用会一直等高亮/连发（fail-open 的成对性）。
     `NtClose` 是高频路径，只做一次缓存查表；发送路径自身若关闭句柄，
     用 `inCloseHook` 防止重入。 */
  try {
    var closeFn = ntdll.getExportByName('NtClose');
    if (closeFn !== null && !closeFn.isNull()) {
      Interceptor.attach(closeFn, {
        onEnter: function (args) {
          if (inCloseHook) return;
          /* 来源画像：句柄关闭落地一行并释放槽位（句柄号会复用）。 */
          try { diagClose(args[0]); } catch (e) { stat.diag_errors++; }
          var raw = args[0].toString();
          /* 来源绑定缓存按句柄保存；句柄关闭即失效，防止复用时继承旧设备身份。 */
          try { sourceHandles.delete(raw); } catch (e) { /* ignore */ }
          if (!Object.prototype.hasOwnProperty.call(sourceKeys, raw)) return;
          var key = sourceKeys[raw];
          delete sourceKeys[raw];
          /* 同一设备对象可能有多个句柄（不同 TLC/重复句柄）。只有最后一个
             句柄关闭才算设备离开；关掉其中一个不能提前发 UP，也不能提前清白名单。 */
          var stillOpen = false;
          for (var h in sourceKeys) {
            if (sourceKeys[h] === key) { stillOpen = true; break; }
          }
          if (!stillOpen) {
            noteSourceClosed(key);
            if (activeSource !== null && key === activeSource) {
              inCloseHook = true;
              try { releaseEdges('source_closed'); } catch (e) { /* fail-open */ }
              inCloseHook = false;
            }
          }
        }
      });
    }
  } catch (e) {
    /* 没有 NtClose 导出/attach 失败：来源关闭时退化为“等下一帧同源报告”，
       不影响其它路径。 */
  }

  return true;
}

/* ------------------------------------------------------------ 生命周期 */

function heartbeat() {
  var now = Date.now();
  var hbGap = lastHeartbeatAt === 0 ? 0 : now - lastHeartbeatAt;
  lastHeartbeatAt = now;
  var pumpAge = lastPumpAt === 0 ? -1 : now - lastPumpAt;
  /* 停顿探针（2026-10-21）：hb 间隔或读泵年龄超过 1.5s，说明 JS 线程/读路径
     被卡住；限流落一条事件，并计入 stat.stalls 供 30s 心跳趋势判读。
     这条日志本身也走队列，若上行同时堵住，它可能晚到——所以计数是主判据。 */
  if (connected
      && (hbGap > 1500 || (pumpAge >= 0 && pumpAge > 1500))
      && (now - lastStallLogAt > 5000)) {
    lastStallLogAt = now;
    stat.stalls++;
    logLine('stall hb_gap_ms=' + hbGap + ' pump_age_ms=' + pumpAge
      + ' lease=' + (leaseOk() ? 1 : 0) + ' connected=' + (connected ? 1 : 0));
  }

  /* 连接健康判定（顺序有意义：先判"对面不认我们"，再判"对面不在了"）。
     注意：不能用 `lastRenewAt === 0` 判断"从未收到续约"——租约过期时它也会被
     清零，于是长连接上的普通停顿会被误判成鉴权失败并等 15s（2026-10-21 现场）。
     只有本次连接**真的没收到过** renew，才走 slow 鉴权退避。 */
  if (connected && tConnect !== 0 && !everRenewed && (now - tConnect) > AUTH_TIMEOUT_MS) {
    stat.auth_rejected++;
    dropConnection('auth_mismatch', true);
  } else if (connected && tLastRx !== 0 && (now - tLastRx) > RX_TIMEOUT_MS) {
    /* 下行静默超过看门狗窗口 ⇒ 助手不在了（或被换代）。这是唯一可靠的断线判据。 */
    stat.rx_timeouts++;
    dropConnection('rx_silence', false);
  }

  ensureConnected();
  /* 出站兜底：队列里若有积压（例如上一次 txPump 因未连接而早退），每个心跳周期推一次；
     同时检查是否有单行写挂起（迟到回调按必然事件处理）。 */
  txCheckStall();
  txPump();
  /* 来源画像周期汇总（5 s 一次/来源；只在本周期有新报告时落一行）。 */
  try { diagFlush(Date.now()); } catch (e) { stat.diag_errors++; }
  var leaseNow = leaseOk();
  if (!leaseNow && lastRenewAt !== 0 && connected && !disarmed) {
    /* 租约刚过期：停止清键，并释放可能仍被记为按下的状态 */
    releaseEdges('lease_expired');
    lastRenewAt = 0;
  }
  sendLine({
    type: 'hb',
    t: Date.now(),
    up: Math.round((Date.now() - tReady) / 1000),
    connected: connected,
    handshake: handshakeDone,
    mode: mode,
    /* 上报两个集合：验收时一眼能看出"清空范围到底是不是我以为的那个"。
       此前这只能靠助手侧推断，agent 实际用的是什么都没人知道。 */
    report_usages: usagesHex(reportUsages),
    clear_usages: usagesHex(clearUsages),
    synth_from: synthFrom,
    synth_to: synthTo,
    gate_delay_ms: gateDelayMs,
    target_generation: targetGeneration,
    restore: restoreOnLeave,
    disarmed: disarmed,
    lease_ok: leaseOk(),
    since_renew_ms: lastRenewAt === 0 ? -1 : (Date.now() - lastRenewAt),
    /* 停顿探针（2026-10-21）：0/-1 = 尚无样本；>1500 表示对应路径被卡住。 */
    hb_gap_ms: hbGap,
    pump_age_ms: pumpAge,
    ever_renewed: everRenewed,
    /* 报告流活性（2026-11-15）：reports_seen=0 时 age 无意义（写 0）。
       两者必须一起读：age 很小但 reports_seen 不涨 = 一直在看同一份旧报告。 */
    last_report_age_ms: lastReportAt === 0 ? 0 : (Date.now() - lastReportAt),
    stat: {
      ioctl_calls: stat.ioctl_calls,
      reports_seen: stat.reports_seen,
      len_rejected: stat.len_rejected,
      remote_report_len: REMOTE_REPORT_LEN,
      foreign_source_ignored: stat.foreign_source_ignored,
      remote_source_nm: remoteSource === null ? '-' : diagHash(String(remoteSource)),
      source_binding: selectedSourceKey === null ? 'legacy' : sourceMode,
      source_entry: sourceEntryStatus,
      source_verified: stat.source_verified,
      source_unverified: stat.source_unverified,
      source_mismatch: stat.source_mismatch,
      target_hits: stat.target_hits,
      canary_hits: stat.canary_hits,
      voice_clear_hits: stat.voice_clear_hits,
      clears_ok: stat.clears_ok,
      clears_fail: stat.clears_fail,
      restores_ok: stat.restores_ok,
      kernel_changed: stat.kernel_changed,
      edges_sent: stat.edges_sent,
      foreign_reports: stat.foreign_reports,
      forced_releases: stat.forced_releases,
      write_fail: stat.write_fail,
      /* 出站串行化的观测面：tx_lines 不涨 = 上行根本没出去；
         tx_busy_drop>0 = 又撞上了 write 单飞互斥（修复回归）。 */
      tx_lines: stat.tx_lines,
      tx_pending_peak: stat.tx_pending_peak,
      tx_overflow: stat.tx_overflow,
      tx_busy_drop: stat.tx_busy_drop,
      tx_stall: stat.tx_stall,
      send_dropped: stat.send_dropped,
      cmd_rejected: stat.cmd_rejected,
      connect_raced: stat.connect_raced,
      targets_applied: stat.targets_applied,
      targets_rejected: stat.targets_rejected,
      /* synth 三兄弟此前漏在 hb 上报里（stat 对象在计数、日志永远看不到）——
         2026-09-29 run8 排查时踩到：clears_ok 在涨却无法确认是 synth 在干活。 */
      synth_applied: stat.synth_applied,
      synth_rejected: stat.synth_rejected,
      synth_hits: stat.synth_hits,
      gate_delays: stat.gate_delays,
      gate_fail: stat.gate_fail,
      read_errors: stat.read_errors,
      lease_expired: stat.lease_expired,
      rx_timeouts: stat.rx_timeouts,
      auth_rejected: stat.auth_rejected,
      stalls: stat.stalls,
      diag_errors: stat.diag_errors,
      errors: stat.errors
    }
  });
}

rpc.exports = {
  /* Gadget 会等这个 Promise settle 之后才放行宿主 entrypoint。
     绝不能让它无限等待：助手不在时 Socket.connect 永不 settle（实测），
     那样会把 HID 宿主永久挂住。所以用超时兜底，连接改为后台继续。 */
  init: function (stage, parameters) {
    params = parameters || {};
    if (params.leaseMs) LEASE_MS = params.leaseMs;
    if (params.mode) mode = params.mode;
    if (params.restore === false) restoreOnLeave = params.restore;

  logLine('agent:load build=' + AGENT_BUILD);
    var hookOk = installHook();

    var connectAttempt = connectOnce().then(function () { return 'connected'; })
      .catch(function (e) { return 'connect_failed:' + String(e).slice(0, 80); });

    var hostGate = new Promise(function (resolve) {
      setTimeout(function () { resolve('timeout'); }, CONNECT_TIMEOUT_MS);
    });

    setInterval(heartbeat, HB_MS);

    return Promise.race([connectAttempt, hostGate]).then(function (why) {
      return { stage: stage, hook: hookOk, gate: why, pid: Process.id };
    });
  },

  /* 助手主动卸载 / Gadget 被卸载时调用：立刻停止清键。 */
  dispose: function () {
    disarmed = true;
    lastRenewAt = 0;
    releaseEdges('dispose');
    sendLine({ type: 'bye', t: Date.now(), stat: stat });
    connected = false;
    /* 卸载是"最后一次说话"：bye 已在上面交给 txPump 启动（同步发出），
       其余积压随连接作废，如实计入 send_dropped。 */
    txSeq++;
    txBusy = false;
    txDropAll();
    try { if (sock !== null && typeof sock.close === 'function') sock.close(); } catch (e) { /* ignore */ }
    sock = null;
    return true;
  }
};
