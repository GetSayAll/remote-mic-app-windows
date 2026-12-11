using System.Runtime.InteropServices;

// 同机 A/B：上游同款最小 ETW 实时消费者（EVENT_RECORD 回调 + 相同会话参数），
// 对每条 BthPort Event 402 计算「事件时间 → 回调」差值，判定 ~1.3s 延迟是
// 我们的 Rust EtwSession 实现问题还是环境固有。
internal static class Runner
{
    static readonly Guid Provider = new("8a1f9517-3a8c-4a9e-a018-4f17a200f277");
    const string LogPath = @"C:\Users\Public\Documents\etw-csharp-probe.log";
    static int lines;

    static void Note(string line)
    {
        try { File.AppendAllText(LogPath, line + "\n"); } catch { }
    }

    static void Main()
    {
        var session = "SayAllCSharpProbe" + Environment.ProcessId;
        File.WriteAllText(LogPath, DateTime.Now.ToString("o") + " start session=" + session + "\n");
        var propsSize = Marshal.SizeOf<Probe.EVENT_TRACE_PROPERTIES>();
        var nameBytes = (session.Length + 1) * 2;
        var total = propsSize + nameBytes + nameBytes; // logger name + file name slots
        var propsBuffer = Marshal.AllocHGlobal(total);
        try
        {
            for (var i = 0; i < total; i++) Marshal.WriteByte(propsBuffer, i, 0);
            var props = new Probe.EVENT_TRACE_PROPERTIES
            {
                Wnode = new Probe.WNODE_HEADER { BufferSize = (uint)total, Flags = 0x00020000 },
                BufferSize = 64,
                MinimumBuffers = 4,
                MaximumBuffers = 16,
                LogFileMode = 0x00000100, // EVENT_TRACE_REAL_TIME_MODE
                FlushTimer = 1,
                LoggerNameOffset = (uint)propsSize,
                LogFileNameOffset = (uint)(propsSize + nameBytes),
            };
            Marshal.StructureToPtr(props, propsBuffer, false);
            Marshal.Copy(session.ToCharArray(), 0, propsBuffer + propsSize, session.Length);

            var status = Probe.StartTraceW(out var handle, session, propsBuffer);
            Note("starttrace=" + status);
            if (status != 0) return;
            var guid = Provider;
            var enable = Probe.EnableTraceEx2(handle, ref guid, 1, 5, 0x8000000000000000, 0, 0, IntPtr.Zero);
            Note("enable=" + enable);

            var callback = new Probe.EventRecordCallback(OnRecord);
            var logfile = new Probe.EVENT_TRACE_LOGFILEW
            {
                LoggerName = Marshal.StringToHGlobalUni(session),
                LogFileMode = 0x10000000 | 0x00000100, // EVENT_RECORD | REAL_TIME
                EventRecordCallback = Marshal.GetFunctionPointerForDelegate(callback),
            };
            var logfileBuffer = Marshal.AllocHGlobal(Marshal.SizeOf<Probe.EVENT_TRACE_LOGFILEW>());
            Marshal.StructureToPtr(logfile, logfileBuffer, false);
            var trace = Probe.OpenTraceW(logfileBuffer);
            Note("opentrace=" + trace);
            if (trace == 0 || trace == ulong.MaxValue)
            {
                Probe.ControlTraceW(0, session, propsBuffer, 1);
                return;
            }
            var handles = new[] { trace };
            uint ptResult = 999;
            var worker = Task.Run(() => { ptResult = Probe.ProcessTrace(handles, 1, IntPtr.Zero, IntPtr.Zero); });
            var stopFlush = new CancellationTokenSource();
            var flusher = Task.Run(() =>
            {
                var flushSize = propsSize + nameBytes;
                var flushBuffer = Marshal.AllocHGlobal(flushSize);
                try
                {
                    var flushProps = new Probe.EVENT_TRACE_PROPERTIES
                    {
                        Wnode = new Probe.WNODE_HEADER { BufferSize = (uint)flushSize },
                        LoggerNameOffset = (uint)propsSize,
                    };
                    while (!stopFlush.Token.WaitHandle.WaitOne(100))
                    {
                        Marshal.StructureToPtr(flushProps, flushBuffer, false);
                        var flush = Probe.ControlTraceW(handle, null, flushBuffer, 3); // EVENT_TRACE_CONTROL_FLUSH
                        if (flush != 0) { Note("flush_err=" + flush); break; }
                    }
                }
                finally { Marshal.FreeHGlobal(flushBuffer); }
            });
            Thread.Sleep(90000);
            stopFlush.Cancel();
            Probe.ControlTraceW(0, session, propsBuffer, 1);
            GC.KeepAlive(callback);
            Note("done lines=" + lines + " processtrace_finished=" + worker.IsCompleted + " pt=" + ptResult + " flusher=" + flusher.IsCompleted);
        }
        finally
        {
            Marshal.FreeHGlobal(propsBuffer);
        }
    }

    static void OnRecord(IntPtr recordPtr)
    {
        try
        {
            var record = Marshal.PtrToStructure<Probe.EVENT_RECORD>(recordPtr);
            var n = Interlocked.Increment(ref lines);
            if (n <= 3) Note($"any provider={record.EventHeader.ProviderId} id={record.EventHeader.EventDescriptor.Id}");
            if (record.EventHeader.ProviderId != Provider) return;
            if (record.EventHeader.EventDescriptor.Id != 402) return;
            if (n > 400) return;
            var now = DateTime.UtcNow.ToFileTimeUtc();
            var deltaMs = (now - record.EventHeader.TimeStamp) / 10000;
            Note($"evt ver={record.EventHeader.EventDescriptor.Version} len={record.UserDataLength} delta_ms={deltaMs}");
        }
        catch
        {
        }
    }
}
