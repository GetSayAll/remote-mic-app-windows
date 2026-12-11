using System.Globalization;
using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;

// SYSTEM-side D2 owner. The user-session collector decides when the device may
// be rebound (app relay + intent pipe) and sends REBIND/RESTORE over this pipe;
// the driver operations themselves run here with the service's SYSTEM token,
// so an admin install is the only UAC. The controller also fail-open restores
// the keyboard at service start (marker present, e.g. after reboot) and at
// service stop / shutdown.
internal sealed class D2Controller : IDisposable
{
    public const string PipeName = "SayAllService.D2Control.v1";

    readonly string markerPath;
    readonly Action<string> log;
    readonly object gate = new();
    volatile bool stopping;
    volatile bool intendedGeneric;
    Thread? acceptThread;
    Thread? watchdogThread;
    int disposed;

    public D2Controller(string dataDir, Action<string> log)
    {
        markerPath = Path.Combine(dataDir, "d2.state");
        this.log = log;
    }

    public void Start()
    {
        stopping = false;
        if (File.Exists(markerPath)) log("d2-control=start marker=pending");
        acceptThread = new Thread(AcceptLoop) { IsBackground = true, Name = "d2-control" };
        acceptThread.Start();
        watchdogThread = new Thread(WatchdogLoop) { IsBackground = true, Name = "d2-watchdog" };
        watchdogThread.Start();
        log("d2-control=started");
    }

    void AcceptLoop()
    {
        while (!stopping)
        {
            try
            {
                using var server = CreateServer();
                using var wait = new CancellationTokenSource(1000);
                try
                {
                    server.WaitForConnectionAsync(wait.Token).GetAwaiter().GetResult();
                }
                catch (OperationCanceledException)
                {
                    continue;
                }
                using var reader = new StreamReader(server, Encoding.ASCII);
                using var writer = new StreamWriter(server, Encoding.ASCII) { AutoFlush = true };
                string reply = Handle(reader.ReadLine());
                writer.WriteLine(reply);
            }
            catch (Exception error)
            {
                if (!stopping)
                {
                    log($"d2-control=error detail={error.Message}");
                    Thread.Sleep(500);
                }
            }
        }
    }

    static NamedPipeServerStream CreateServer()
    {
        var security = new PipeSecurity();
        security.AddAccessRule(new PipeAccessRule(
            new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null),
            PipeAccessRights.FullControl, AccessControlType.Allow));
        security.AddAccessRule(new PipeAccessRule(
            new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null),
            PipeAccessRights.FullControl, AccessControlType.Allow));
        return NamedPipeServerStreamAcl.Create(PipeName, PipeDirection.InOut, 1,
            PipeTransmissionMode.Byte, PipeOptions.None, 0, 0, security);
    }

    string Handle(string? command)
    {
        var text = (command ?? "").Trim();
        if (text.Equals("STATUS", StringComparison.OrdinalIgnoreCase))
        {
            lock (gate) return File.Exists(markerPath) ? "OK generic" : "OK native";
        }
        if (text.Equals("REBIND", StringComparison.OrdinalIgnoreCase)) return Rebind(null);
        if (text.StartsWith("REBIND ", StringComparison.OrdinalIgnoreCase))
        {
            var value = text.Substring("REBIND ".Length).Trim();
            return ulong.TryParse(value, NumberStyles.HexNumber, CultureInfo.InvariantCulture,
                out var address)
                ? Rebind(address & 0xFFFF_FFFF_FFFF)
                : "ERR bad_command";
        }
        if (text.Equals("RESTORE", StringComparison.OrdinalIgnoreCase)) return Restore("request");
        return "ERR bad_command";
    }

    /// 标记内容：旧版 "1"（首个匹配）或 "addr=<12 位 HEX>"（定向）。
    ulong? ReadMarkerAddress()
    {
        try
        {
            var text = File.ReadAllText(markerPath).Trim();
            if (text.StartsWith("addr=", StringComparison.OrdinalIgnoreCase) &&
                ulong.TryParse(text.AsSpan("addr=".Length), NumberStyles.HexNumber,
                    CultureInfo.InvariantCulture, out var value))
            {
                return value & 0xFFFF_FFFF_FFFF;
            }
        }
        catch (Exception)
        {
        }
        return null;
    }

    string Rebind(ulong? address)
    {
        lock (gate)
        {
            if (File.Exists(markerPath))
            {
                var bound = ReadMarkerAddress();
                if (bound == address)
                {
                    intendedGeneric = true;
                    return "OK";
                }
                // 应用切换了连接的遥控器：先把旧设备恢复，再定向绑新目标。
                RestoreInternal("switch");
            }
            intendedGeneric = true;
            string? instance = D2Binding.FindKeyboardInstance(address);
            if (instance is null) return "ERR device_missing";
            Directory.CreateDirectory(Path.GetDirectoryName(markerPath)!);
            File.WriteAllText(markerPath, address is ulong target ? $"addr={target:X12}" : "1");
            var result = D2Binding.Install(instance, true);
            if (!result.Ok)
            {
                log($"d2-control=rebind result=err error={result.Error}");
                return $"ERR install_{result.Error}";
            }
            log("d2-control=rebind result=ok");
            return result.NeedReboot ? "OK need_reboot" : "OK";
        }
    }

    string Restore(string reason)
    {
        lock (gate) return RestoreInternal(reason);
    }

    string RestoreInternal(string reason)
    {
        intendedGeneric = false;
        if (!File.Exists(markerPath)) return "OK";
        var bound = ReadMarkerAddress();
        string? instance = D2Binding.FindKeyboardInstance(bound);
        if (instance is null)
        {
            log($"d2-control=restore reason={reason} result=deferred device_missing");
            return "ERR device_missing";
        }
        var result = D2Binding.Install(instance, false);
        if (!result.Ok)
        {
            log($"d2-control=restore result=err error={result.Error}");
            return $"ERR install_{result.Error}";
        }
        TryDeleteMarker();
        log($"d2-control=restore reason={reason} result=ok");
        return result.NeedReboot ? "OK need_reboot" : "OK";
    }

    /// <summary>采集器已不在（注销/会话终止杀掉会话进程，或长时间拉不起来）：
    /// 服务不能再假定 D2 意图，按标记 fail-open 恢复键盘。设备不在场时保留标记，
    /// 由 watchdog 每 5s 继续重试。只应在采集器已死时调用（否则会与采集器
    /// 本地守卫的改绑状态不一致，原生键与 ETW 帧同时下发）。</summary>
    public void CollectorLost(string reason)
    {
        lock (gate) intendedGeneric = false;
        log($"d2-control=collector_lost reason={reason}");
        try
        {
            Restore(reason);
        }
        catch (Exception error)
        {
            log($"d2-control=collector_lost reason={reason} error={error.Message}");
        }
    }

    /// <summary>D2 生命周期相关事件写同一日志（如锁屏暂停置位/复位）。</summary>
    public void LogEvent(string line) => log(line);

    void WatchdogLoop()
    {
        while (!stopping)
        {
            Thread.Sleep(5000);
            if (stopping) break;
            try
            {
                bool pending;
                lock (gate) pending = !intendedGeneric && File.Exists(markerPath);
                if (pending) Restore("fail_open");
            }
            catch (Exception error)
            {
                log($"d2-control=watchdog error={error.Message}");
            }
        }
    }

    public void Stop()
    {
        stopping = true;
        acceptThread?.Join(TimeSpan.FromSeconds(2));
        watchdogThread?.Join(TimeSpan.FromSeconds(1));
        try
        {
            Restore("stop");
        }
        catch (Exception error)
        {
            log($"d2-control=stop error={error.Message}");
        }
        log("d2-control=stopped");
    }

    void TryDeleteMarker()
    {
        try
        {
            if (File.Exists(markerPath)) File.Delete(markerPath);
        }
        catch (Exception error)
        {
            log($"d2-control=marker error={error.Message}");
        }
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        Stop();
    }
}
