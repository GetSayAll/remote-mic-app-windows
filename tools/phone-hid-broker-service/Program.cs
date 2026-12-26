using System.Diagnostics;
using System.Security.AccessControl;
using System.Security.Principal;
using System.ServiceProcess;

// M2 service shim: a real SCM-speaking host that runs PhoneHidBroker.exe as its child.
// The broker itself stays a plain console program (the SCM would otherwise kill a
// non-handshaking process about 30 seconds after start).
//
// Phase 2 (RC003 ETW, §5.6): with `--etw-child` in the service arguments the shim
// additionally runs `sayall-bth-etw-collector.exe` (SYSTEM): it discovers the app's
// `SayAll.BthPortEtwRelay.v1.<pid>` pipe, verifies the installer-pinned app image and
// forwards the BthPort ETW records. The collector is optional: a missing binary or a
// collector crash must never take the phone voice service down.
internal sealed class BrokerService : ServiceBase
{
    Process? child;

    int etwChildPid;

    // 采集器所在的用户会话：注销后该会话不再有已登录用户，用它判定 fail-open。
    int etwChildSession;

    readonly object etwLock = new();

    Thread? etwSupervisor;

    CancellationTokenSource? etwStop;

    // D2 改绑守卫的停机事件：OnStop 先置位，让采集器在被打死前恢复键盘。
    EventWaitHandle? d2Stop;

    // 锁屏暂停事件：WTS_SESSION_LOCK 置位（恢复键盘、暂停帧转发），解锁复位。
    EventWaitHandle? d2Pause;

    // SYSTEM 侧 D2 owner：改绑/恢复/状态标记在这里执行（安装外零 UAC）。
    D2Controller? d2;

    int shutdownDone;

    public BrokerService()
    {
        // 订阅会话锁屏/解锁事件（用于 D2 暂停与恢复）。
        CanHandleSessionChangeEvent = true;
    }

    public string[] ServiceArguments { get; set; } = [];

    protected override void OnStart(string[] args)
    {
        var arguments = ServiceArguments.ToList();
        var etwRequested = arguments.Remove("--etw-child");
        var d2GuardRequested = arguments.Remove("--d2-guard");
        var dataDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
            "SayAllService");
        if (d2GuardRequested)
        {
            // SCM 下 Console 输出不可见：D2 生命周期同时落盘（无设备身份）。
            var d2Log = Path.Combine(dataDir, "d2.log");
            void LogD2(string line)
            {
                try
                {
                    File.AppendAllText(d2Log, DateTime.Now.ToString("o") + " " + line + Environment.NewLine);
                }
                catch (Exception) { /* 日志失败不影响改绑 */ }
                Console.WriteLine(line);
            }
            d2 = new D2Controller(dataDir, LogD2);
            d2.Start();
        }
        StartMainChild(arguments);
        if (etwRequested) StartEtwChild(arguments, d2GuardRequested);
    }

    void StartMainChild(List<string> arguments)
    {
        var brokerExe = Path.Combine(AppContext.BaseDirectory, "PhoneHidBroker.exe");
        var startInfo = new ProcessStartInfo(brokerExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        foreach (var argument in arguments) startInfo.ArgumentList.Add(argument);
        child = Process.Start(startInfo)
            ?? throw new InvalidOperationException("failed to start PhoneHidBroker.exe");
        child.Exited += OnMainChildExited;
        child.EnableRaisingEvents = true;
    }

    /// Builds the collector arguments from the paired service flags. The collector
    /// writes its own log (`<log>-etw`) so the two children never interleave.
    static List<string> EtwArguments(List<string> arguments, bool d2Guard)
    {
        var etw = new List<string>();
        var hasAllow = false;
        for (var i = 0; i < arguments.Count; i++)
        {
            switch (arguments[i])
            {
                case "--token-file":
                case "--allow-file":
                    if (arguments[i] == "--allow-file") hasAllow = true;
                    if (i + 1 < arguments.Count)
                    {
                        etw.Add(arguments[i]);
                        etw.Add(arguments[++i]);
                    }
                    break;
                case "--log-file":
                    if (i + 1 < arguments.Count)
                    {
                        _ = arguments[++i];
                        // 用户会话内 ProgramData 只读：采集器日志放公共可写目录。
                        etw.Add("--log-file");
                        etw.Add(Path.Combine(
                            Environment.GetFolderPath(Environment.SpecialFolder.CommonDocuments),
                            "sayall-bth-etw.log"));
                    }
                    break;
            }
        }
        // 服务注册只用 --token-file/--log-file（allow 走默认路径）；采集器需要显式
        // allow 参数，缺省时补上 RelayProtocol 的默认路径。
        var dataDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
            "SayAllService");
        if (!hasAllow)
        {
            etw.Add("--allow-file");
            etw.Add(Path.Combine(dataDir, "relay.allow"));
        }
        if (d2Guard)
        {
            // 采集器继承用户环境块：意图/状态文件由它按 %LOCALAPPDATA%\SayAll
            // 解析；服务只传开关与跨会话停机事件。
            etw.Add("--d2-guard");
            etw.Add("--d2-stop-event");
            etw.Add(@"Global\SayAll.Rc003D2Stop");
            // 锁屏暂停事件：解锁后采集器先重绑再恢复帧转发。
            etw.Add("--d2-pause-event");
            etw.Add(@"Global\SayAll.Rc003D2LockPause");
        }
        // 服务崩溃/强杀时采集器要能自查并恢复后退出（避免无主消费者）。
        etw.Add("--parent-pid");
        etw.Add(Environment.ProcessId.ToString());
        return etw;
    }

    /// 跨会话停机事件：认证用户只需 SYNCHRONIZE，服务自己保留置位权限。
    static EventWaitHandle? CreateD2StopEvent()
    {
        try
        {
            var handle = new EventWaitHandle(false, EventResetMode.ManualReset,
                @"Global\SayAll.Rc003D2Stop", out _);
            var security = new EventWaitHandleSecurity();
            security.AddAccessRule(new EventWaitHandleAccessRule(
                new SecurityIdentifier(WellKnownSidType.AuthenticatedUserSid, null),
                EventWaitHandleRights.Synchronize,
                AccessControlType.Allow));
            handle.SetAccessControl(security);
            return handle;
        }
        catch (Exception error)
        {
            Console.WriteLine($"d2-guard=event-failed detail={error.Message}");
            return null;
        }
    }

    /// 锁屏暂停事件：服务在锁屏会话变更时置位/复位，采集器只读等待。
    static EventWaitHandle? CreateD2PauseEvent()
    {
        try
        {
            var handle = new EventWaitHandle(false, EventResetMode.ManualReset,
                @"Global\SayAll.Rc003D2LockPause", out _);
            var security = new EventWaitHandleSecurity();
            security.AddAccessRule(new EventWaitHandleAccessRule(
                new SecurityIdentifier(WellKnownSidType.AuthenticatedUserSid, null),
                EventWaitHandleRights.Synchronize,
                AccessControlType.Allow));
            handle.SetAccessControl(security);
            return handle;
        }
        catch (Exception error)
        {
            Console.WriteLine($"d2-lock=event-failed detail={error.Message}");
            return null;
        }
    }

    protected override void OnSessionChange(SessionChangeDescription changeDescription)
    {
        // 锁屏：恢复键盘并暂停帧转发（登录屏需要原生键）；解锁：采集器重绑后
        // 恢复转发。只处理采集器所在的会话（快速用户切换的其他会话不影响 D2）。
        var reason = changeDescription.Reason;
        if (reason is SessionChangeReason.SessionLock or SessionChangeReason.SessionUnlock)
        {
            var session = 0;
            lock (etwLock) session = etwChildSession;
            var pause = d2Pause;
            if (session != 0 && changeDescription.SessionId == session && pause is not null)
            {
                try
                {
                    if (reason == SessionChangeReason.SessionLock) pause.Set();
                    else pause.Reset();
                    d2?.LogEvent($"d2-lock={(reason == SessionChangeReason.SessionLock ? "set" : "reset")} session={session}");
                }
                catch (Exception error)
                {
                    d2?.LogEvent($"d2-lock=error detail={error.Message}");
                }
            }
        }
        else if (reason == SessionChangeReason.SessionLogon && d2Pause is not null)
        {
            // 锁定期间重启服务后直接注销再登录：登录会话不清暂停会一直不重绑。
            var active = UserSessionLauncher.ActiveConsoleSession();
            if (active != 0 && changeDescription.SessionId == active)
            {
                try
                {
                    d2Pause.Reset();
                    d2?.LogEvent($"d2-lock=logon-reset session={active}");
                }
                catch (Exception error)
                {
                    d2?.LogEvent($"d2-lock=error detail={error.Message}");
                }
            }
        }
        base.OnSessionChange(changeDescription);
    }

    void StartEtwChild(List<string> arguments, bool d2Guard)
    {
        var collectorExe = Path.Combine(AppContext.BaseDirectory, "sayall-bth-etw-collector.exe");
        if (!File.Exists(collectorExe))
        {
            Console.WriteLine("etw-child=missing (collector binary not staged)");
            return;
        }
        d2Stop = d2Guard ? CreateD2StopEvent() : null;
        d2Pause = d2Guard ? CreateD2PauseEvent() : null;
        if (d2Pause is not null)
        {
            // 服务在会话已锁定时重启（安装/升级）：恢复暂停态，避免采集器按
            // 意图把键盘改绑到登录屏不可用。登录屏没有用户令牌，不会误判。
            var initialSession = UserSessionLauncher.ActiveConsoleSession();
            var locked = UserSessionLauncher.IsSessionLocked(initialSession);
            if (locked) d2Pause.Set();
            d2?.LogEvent($"d2-lock=initial locked={(locked ? 1 : 0)} session={initialSession}");
        }
        // 会话 0 的 SYSTEM 消费者有 ~1.3s ETW 投递延迟（2026-12-05 真机定位）；
        // 采集器默认用服务自身的 SYSTEM 令牌启动到活动控制台会话：标准账号
        // 没有提权令牌，ETW 会话由 SYSTEM 建立即可（启动失败回落用户令牌）。
        //
        // 2026-12-05 真机：服务随开机电启动时用户尚未登录，WTSQueryUserToken 失败
        // （err=1008）——一次失败后旧实现不再重试，整轮开机会话都没有采集器。
        // 改为常驻看守：失败/退出后每 15s 重试，直到拿到用户会话或服务停止。
        var etwArgs = EtwArguments(arguments, d2Guard);
        etwStop = new CancellationTokenSource();
        var token = etwStop.Token;
        etwSupervisor = new Thread(() => EtwSupervisorLoop(collectorExe, etwArgs, token))
        {
            IsBackground = true,
            Name = "etw-child-supervisor",
        };
        etwSupervisor.Start();
    }

    void EtwSupervisorLoop(string collectorExe, List<string> arguments, CancellationToken token)
    {
        string? lastFailure = null;
        var failures = 0;
        var tokenPolicy = new EtwTokenPolicy();
        var clock = Stopwatch.StartNew();
        var childSystemToken = tokenPolicy.UseSystemToken;
        long childStartMs = 0;
        while (!token.IsCancellationRequested)
        {
            var pid = 0;
            var session = 0;
            lock (etwLock)
            {
                pid = etwChildPid;
                session = etwChildSession;
            }
            if (pid != 0)
            {
                var alive = false;
                int? exitCode = null;
                try
                {
                    using var process = Process.GetProcessById(pid);
                    alive = !process.HasExited;
                    if (!alive)
                    {
                        try { exitCode = process.ExitCode; }
                        catch (Exception) { }
                    }
                }
                catch (Exception) { }
                if (alive)
                {
                    tokenPolicy.ObserveAlive(clock.ElapsedMilliseconds - childStartMs);
                    token.WaitHandle.WaitOne(TimeSpan.FromSeconds(5));
                    continue;
                }
                lock (etwLock) { etwChildPid = 0; etwChildSession = 0; }
                Console.WriteLine("etw-child=exited (will retry)");
                var livedMs = Math.Max(0, clock.ElapsedMilliseconds - childStartMs);
                UserSessionLauncher.Note(
                    $"child-exit pid={pid} session={session} token={(childSystemToken ? "system" : "user")} " +
                    $"code={(exitCode.HasValue ? exitCode.Value.ToString() : "unknown")} lived_ms={livedMs}");
                var switched = tokenPolicy.ObserveExit(childSystemToken, livedMs);
                if (switched is not null)
                {
                    UserSessionLauncher.Note(
                        $"switch reason={switched} token={(tokenPolicy.UseSystemToken ? "system" : "user")}");
                }
                // 会话里已没有登录用户 = 注销/会话终止（采集器被会话一起杀掉，
                // 来不及自行恢复键盘）：按标记 fail-open 恢复，登录屏也能按键。
                // 普通崩溃（用户仍在）只重启采集器，D2 状态与中继自动续上。
                if (!UserSessionLauncher.HasLoggedOnUser(session))
                {
                    Console.WriteLine($"etw-child=gone session={session} (user session ended)");
                    try { d2?.CollectorLost("session_ended"); }
                    catch (Exception error)
                    {
                        Console.WriteLine($"d2=fail_open error={error.Message}");
                    }
                }
                // 连续秒退的退避（issue #603）：避免每 5s 无限重试写爆 launcher 日志。
                var backoff = tokenPolicy.RetryDelay();
                if (backoff > TimeSpan.Zero)
                {
                    token.WaitHandle.WaitOne(backoff);
                    if (token.IsCancellationRequested) break;
                }
            }
            var useSystemToken = tokenPolicy.UseSystemToken;
            pid = UserSessionLauncher.TryStart(collectorExe, arguments, AppContext.BaseDirectory,
                out var launchedSession, out var startedWithSystemToken, useSystemToken);
            if (pid == 0)
            {
                failures += 1;
                // 开机到登录之间会连续失败：首次与每 40 次（约 10 分钟）记一条。
                if (lastFailure is null || failures % 40 == 0)
                {
                    Console.WriteLine($"etw-child=session-launch-failed attempts={failures} (retrying)");
                }
                // 长时间拉不起采集器（如登录屏拿不到可启动会话）而有改绑标记：
                // 服务侧兜底恢复，避免键盘一直停在改绑态。
                if (failures == 4 || failures % 40 == 0)
                {
                    try { d2?.CollectorLost("launch_failed"); }
                    catch (Exception error)
                    {
                        Console.WriteLine($"d2=fail_open error={error.Message}");
                    }
                }
                lastFailure = "launch";
                token.WaitHandle.WaitOne(TimeSpan.FromSeconds(15));
                continue;
            }
            lock (etwLock) { etwChildPid = pid; etwChildSession = launchedSession; }
            childSystemToken = startedWithSystemToken;
            childStartMs = clock.ElapsedMilliseconds;
            failures = 0;
            lastFailure = null;
            Console.WriteLine($"etw-child=started pid={pid} session={launchedSession}");
            token.WaitHandle.WaitOne(TimeSpan.FromSeconds(5));
        }
        int stopPid;
        lock (etwLock) { stopPid = etwChildPid; etwChildPid = 0; etwChildSession = 0; }
        if (stopPid != 0)
        {
            try
            {
                var process = Process.GetProcessById(stopPid);
                // D2 守卫：停机事件已置位，等采集器恢复键盘后再兜底强杀。
                if (d2Stop is not null) process.WaitForExit(6000);
                if (!process.HasExited) process.Kill(entireProcessTree: true);
            }
            catch (Exception) { /* already exited */ }
        }
    }

    void OnMainChildExited(object? sender, EventArgs args)
    {
        // Stop may wait for Exited callbacks, so it cannot run on the callback thread.
        ThreadPool.QueueUserWorkItem(_ => Stop());
    }

    protected override void OnStop() => ShutdownCore();

    // System shutdown does not call OnStop; run the same fail-open path.
    protected override void OnShutdown() => ShutdownCore();

    void ShutdownCore()
    {
        if (Interlocked.Exchange(ref shutdownDone, 1) != 0) return;
        // 先让采集器收尾（D2 改绑不会留到关机）；它每 500ms 检查一次。
        try { d2Stop?.Set(); }
        catch (Exception) { /* 事件已失效时继续正常停机 */ }
        var stop = Interlocked.Exchange(ref etwStop, null);
        if (stop is not null)
        {
            stop.Cancel();
            etwSupervisor?.Join(TimeSpan.FromSeconds(8));
            etwSupervisor = null;
        }
        StopChild(ref child, detach: OnMainChildExited);
        // 采集器已停；若它被强杀/卡在停止路径，兜底清掉实时 ETW 会话（SYSTEM 权限）。
        StopOrphanEtwSession();
        // 服务侧兜底恢复（采集器已被强杀/未响应时也生效）；设备不在场时保留
        // 状态标记，下次启动 watchdog 或卸载器 --d2-restore 继续。
        d2?.Dispose();
        d2 = null;
        d2Stop?.Dispose();
        d2Stop = null;
        d2Pause?.Dispose();
        d2Pause = null;
    }

    /// 强杀采集器会留下实时会话（kernel 对象不随进程退出）：用 logman 停掉同名
    /// 会话。固定会话名，无用户输入；失败只记录，不阻塞停机。
    static void StopOrphanEtwSession()
    {
        try
        {
            var psi = new ProcessStartInfo("logman.exe", "stop SayAllBthPortEtw -ets")
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
            };
            using var process = Process.Start(psi);
            if (process is null) return;
            if (!process.WaitForExit(5000))
            {
                try { process.Kill(entireProcessTree: true); } catch (Exception) { }
            }
            var dir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
                "SayAllService");
            try
            {
                File.AppendAllText(Path.Combine(dir, "etw-session-stop.log"),
                    DateTime.Now.ToString("o") + $" exit={process.ExitCode}\n");
            }
            catch (Exception) { }
        }
        catch (Exception error)
        {
            try
            {
                var dir = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
                    "SayAllService");
                File.AppendAllText(Path.Combine(dir, "etw-session-stop.log"),
                    DateTime.Now.ToString("o") + " error=" + error.Message + "\n");
            }
            catch (Exception) { }
        }
    }

    static void StopChild(ref Process? slot, EventHandler detach)
    {
        var process = Interlocked.Exchange(ref slot, null);
        if (process is null) return;
        process.Exited -= detach;
        try
        {
            if (!process.HasExited)
            {
                process.Kill(entireProcessTree: true);
                process.WaitForExit(5000);
            }
        }
        finally { process.Dispose(); }
    }

    static void Main(string[] args)
    {
        var service = new BrokerService { ServiceArguments = args };
        if (!Environment.UserInteractive)
        {
            ServiceBase.Run(service);
            return;
        }
        // Interactive smoke test: behave like the service without the SCM.
        using var stopping = new CancellationTokenSource();
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; stopping.Cancel(); };
        var brokerExe = Path.Combine(AppContext.BaseDirectory, "PhoneHidBroker.exe");
        var startInfo = new ProcessStartInfo(brokerExe)
        {
            UseShellExecute = false,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        foreach (var argument in service.ServiceArguments) startInfo.ArgumentList.Add(argument);
        var child = Process.Start(startInfo) ?? throw new InvalidOperationException();
        child.WaitForExit();
    }
}
