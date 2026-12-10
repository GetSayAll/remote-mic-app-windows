using System.Diagnostics;
using System.Runtime.InteropServices;

/// <summary>
/// Measures real-time ETW delivery latency (EventWrite -> consumer callback) under different
/// session configurations. Uses a private user-mode provider; no Bluetooth involved.
/// </summary>
internal static unsafe class EtwLatency
{
    private static Guid s_provider = new("6f1e2a0c-5b7d-4c1e-9a3f-2d8b7c4e1a90");
    private const string SessionName = "SayAllExpEtwLatency";

    private const uint EVENT_TRACE_REAL_TIME_MODE = 0x00000100;
    private const uint EVENT_TRACE_USE_MS_FLUSH_TIMER = 0x00000010; // not in the public Logging Mode Constants page
    private const uint EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING = 0x10000000;
    private const uint WNODE_FLAG_TRACED_GUID = 0x00020000;
    private const uint CONTROL_QUERY = 0, CONTROL_STOP = 1, CONTROL_FLUSH = 3;
    private const int PropsSize = 120;
    private const int PropsTotal = PropsSize + 2 * 1024;

    private sealed record Config(string Name, int BufferKb, int FlushTimer, uint ExtraMode, int PeriodicFlushMs, bool OnDemandFlush);

    private static readonly Dictionary<long, long> s_arrival = new();
    private static readonly object s_gate = new();
    private static Native.EventRecordCallback? s_callback;

    public static int Run(TextWriter log)
    {
        Native.timeBeginPeriod(1);
        var configs = new[]
        {
            new Config("A_64k_timer1s_noflush", 64, 1, 0, 0, false),
            new Config("B_1k_timer1s_noflush", 1, 1, 0, 0, false),
            new Config("C_1k_periodic100ms(repo)", 1, 1, 0, 100, false),
            new Config("D_1k_periodic20ms", 1, 1, 0, 20, false),
            new Config("E_1k_periodic5ms", 1, 1, 0, 5, false),
            new Config("F_1k_ondemand", 1, 1, 0, 0, true),
            new Config("G_1k_ondemand_noperproc", 1, 1, EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING, 0, true),
            new Config("H_1k_mstimer10", 1, 10, EVENT_TRACE_USE_MS_FLUSH_TIMER, 0, false),
            new Config("I_1k_mstimer1", 1, 1, EVENT_TRACE_USE_MS_FLUSH_TIMER, 0, false),
            new Config("J_1k_mstimer1_noperproc", 1, 1, EVENT_TRACE_USE_MS_FLUSH_TIMER | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING, 0, false),
            new Config("K_1k_mstimer2", 1, 2, EVENT_TRACE_USE_MS_FLUSH_TIMER, 0, false),
            new Config("L_1k_mstimer5", 1, 5, EVENT_TRACE_USE_MS_FLUSH_TIMER, 0, false),
            new Config("M_1k_mstimer20", 1, 20, EVENT_TRACE_USE_MS_FLUSH_TIMER, 0, false),
            new Config("N_64k_mstimer10", 64, 10, EVENT_TRACE_USE_MS_FLUSH_TIMER, 0, false),
            new Config("O_1k_mstimer10_plus_periodic100ms", 1, 10, EVENT_TRACE_USE_MS_FLUSH_TIMER, 100, false),
        };
        uint rc = Native.EventRegister(ref s_provider, IntPtr.Zero, IntPtr.Zero, out ulong reg);
        log.WriteLine($"etw: EventRegister rc={rc}");
        if (rc != 0) return 1;
        foreach (var config in configs)
        {
            try { RunOne(config, reg, log); }
            catch (Exception e) { log.WriteLine($"etw[{config.Name}]: EXCEPTION {e.Message}"); }
            log.Flush();
        }
        Native.EventUnregister(reg);
        return 0;
    }

    private static IntPtr NewProps(Config? config)
    {
        IntPtr props = Marshal.AllocHGlobal(PropsTotal);
        new Span<byte>((void*)props, PropsTotal).Clear();
        Marshal.WriteInt32(props, 0, PropsTotal);          // Wnode.BufferSize
        Marshal.WriteInt32(props, 40, 1);                  // Wnode.ClientContext = QPC
        Marshal.WriteInt32(props, 44, unchecked((int)WNODE_FLAG_TRACED_GUID));
        Marshal.WriteInt32(props, 116, PropsSize);         // LoggerNameOffset
        if (config != null)
        {
            Marshal.WriteInt32(props, 48, config.BufferKb); // BufferSize (KB)
            Marshal.WriteInt32(props, 52, 4);              // MinimumBuffers
            Marshal.WriteInt32(props, 56, 16);             // MaximumBuffers
            Marshal.WriteInt32(props, 64, unchecked((int)(EVENT_TRACE_REAL_TIME_MODE | config.ExtraMode)));
            Marshal.WriteInt32(props, 68, config.FlushTimer);
        }
        return props;
    }

    private static void RunOne(Config config, ulong reg, TextWriter log)
    {
        lock (s_gate) s_arrival.Clear();
        IntPtr props = NewProps(config);
        uint rc = Native.StartTraceW(out ulong session, SessionName, props);
        if (rc == 183) // ERROR_ALREADY_EXISTS: stale session from an earlier config
        {
            IntPtr stop = NewProps(null);
            Native.ControlTraceW(0, SessionName, stop, CONTROL_STOP);
            Marshal.FreeHGlobal(stop);
            Marshal.FreeHGlobal(props);
            props = NewProps(config);
            rc = Native.StartTraceW(out session, SessionName, props);
        }
        if (rc != 0)
        {
            log.WriteLine($"etw[{config.Name}]: StartTrace rc={rc} (config rejected)");
            Marshal.FreeHGlobal(props);
            return;
        }
        // Read back what the kernel actually applied.
        int appliedBufferKb = Marshal.ReadInt32(props, 48), appliedMode = Marshal.ReadInt32(props, 64), appliedTimer = Marshal.ReadInt32(props, 68);
        rc = Native.EnableTraceEx2(session, ref s_provider, 1, 5, 0, 0, 0, IntPtr.Zero);
        if (rc != 0) log.WriteLine($"etw[{config.Name}]: EnableTraceEx2 rc={rc}");

        IntPtr logfile = Marshal.AllocHGlobal(448);
        new Span<byte>((void*)logfile, 448).Clear();
        IntPtr namePtr = Marshal.StringToHGlobalUni(SessionName);
        s_callback = OnEvent;
        Marshal.WriteIntPtr(logfile, 8, namePtr);                                   // LoggerName
        Marshal.WriteInt32(logfile, 28, unchecked((int)(0x00000100 | 0x10000000))); // REAL_TIME | EVENT_RECORD
        Marshal.WriteIntPtr(logfile, 424, Marshal.GetFunctionPointerForDelegate(s_callback));
        ulong trace = Native.OpenTraceW(logfile);
        if (trace == ulong.MaxValue || trace == 0)
        {
            log.WriteLine($"etw[{config.Name}]: OpenTrace failed err={Marshal.GetLastWin32Error()}");
            Native.ControlTraceW(session, null, props, CONTROL_STOP);
            return;
        }
        var consumer = new Thread(() =>
        {
            ulong handle = trace;
            Native.ProcessTrace(&handle, 1, IntPtr.Zero, IntPtr.Zero);
        }) { IsBackground = true, Name = "etw-consumer" };
        consumer.Start();

        using var stopFlush = new ManualResetEventSlim(false);
        Thread? flusher = null;
        int periodicFlushes = 0;
        if (config.PeriodicFlushMs > 0)
        {
            flusher = new Thread(() =>
            {
                IntPtr flushProps = NewProps(null);
                while (!stopFlush.Wait(config.PeriodicFlushMs))
                {
                    Marshal.WriteInt32(flushProps, 0, PropsTotal);
                    if (Native.ControlTraceW(session, null, flushProps, CONTROL_FLUSH) != 0) break;
                    periodicFlushes++;
                }
                Marshal.FreeHGlobal(flushProps);
            }) { IsBackground = true, Name = "etw-flush" };
            flusher.Start();
        }

        Thread.Sleep(600); // provider enable + consumer attach
        const int count = 40;
        var written = new long[count];
        var flushCallTicks = new long[count];
        var flushReturn = new long[count];
        var random = new Random(20261209);
        IntPtr demandProps = NewProps(null);
        var descriptor = new Native.EVENT_DESCRIPTOR { Id = 1, Level = 4, Keyword = 1 };
        long* payload = stackalloc long[2];
        for (int i = 0; i < count; i++)
        {
            payload[0] = i;
            payload[1] = Stopwatch.GetTimestamp();
            var data = new Native.EVENT_DATA_DESCRIPTOR { Ptr = (ulong)payload, Size = 16 };
            written[i] = payload[1];
            Native.EventWrite(reg, ref descriptor, 1, &data);
            if (config.OnDemandFlush)
            {
                long before = Stopwatch.GetTimestamp();
                Marshal.WriteInt32(demandProps, 0, PropsTotal);
                Native.ControlTraceW(session, null, demandProps, CONTROL_FLUSH);
                flushReturn[i] = Stopwatch.GetTimestamp();
                flushCallTicks[i] = flushReturn[i] - before;
            }
            Thread.Sleep(80 + random.Next(170));
        }
        Thread.Sleep(2500); // stragglers
        stopFlush.Set();
        flusher?.Join(2000);
        Marshal.FreeHGlobal(demandProps);

        // Session statistics before stop.
        IntPtr query = NewProps(null);
        Native.ControlTraceW(session, null, query, CONTROL_QUERY);
        int eventsLost = Marshal.ReadInt32(query, 88), buffersWritten = Marshal.ReadInt32(query, 92), rtLost = Marshal.ReadInt32(query, 100);
        Marshal.FreeHGlobal(query);

        IntPtr stopProps = NewProps(null);
        Native.ControlTraceW(session, null, stopProps, CONTROL_STOP);
        Marshal.FreeHGlobal(stopProps);
        consumer.Join(5000);
        Native.CloseTrace(trace);
        Marshal.FreeHGlobal(props);

        var latencies = new List<double>();
        var afterFlush = new List<double>();
        int missing = 0;
        lock (s_gate)
        {
            for (int i = 0; i < count; i++)
            {
                if (!s_arrival.TryGetValue(i, out long arrived)) { missing++; continue; }
                latencies.Add((arrived - written[i]) * 1000.0 / Stopwatch.Frequency);
                if (config.OnDemandFlush) afterFlush.Add((arrived - flushReturn[i]) * 1000.0 / Stopwatch.Frequency);
            }
        }
        log.WriteLine($"etw[{config.Name}]: applied bufferKb={appliedBufferKb} mode=0x{appliedMode:X8} flushTimer={appliedTimer} periodicFlushes={periodicFlushes} eventsLost={eventsLost} buffersWritten={buffersWritten} rtBuffersLost={rtLost} missing={missing}/{count}");
        log.WriteLine($"etw[{config.Name}]: write->callback ms {Stats(latencies)}");
        if (config.OnDemandFlush)
        {
            var calls = flushCallTicks.Select(t => t * 1000.0 / Stopwatch.Frequency).ToList();
            log.WriteLine($"etw[{config.Name}]: flush call duration ms {Stats(calls)}");
            log.WriteLine($"etw[{config.Name}]: flushReturn->callback ms {Stats(afterFlush)} (negative = callback ran before the flush call returned)");
        }
    }

    private static string Stats(List<double> values)
    {
        if (values.Count == 0) return "n=0";
        values.Sort();
        double P(double q) => values[(int)Math.Min(values.Count - 1, Math.Floor(q * values.Count))];
        return $"n={values.Count} min={values[0]:F2} p50={P(0.5):F2} p90={P(0.9):F2} max={values[^1]:F2}";
    }

    private static void OnEvent(IntPtr record)
    {
        long now = Stopwatch.GetTimestamp();
        byte* p = (byte*)record;
        if (*(Guid*)(p + 24) != s_provider) return;
        ushort length = *(ushort*)(p + 86);
        if (length < 16) return;
        long* data = (long*)*(IntPtr*)(p + 96);
        lock (s_gate) s_arrival[data[0]] = now;
    }
}
