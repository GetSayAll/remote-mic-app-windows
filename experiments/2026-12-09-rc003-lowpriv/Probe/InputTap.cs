using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

/// <summary>Shared timeline: every observation (hook, Raw Input, HID read, stimulus) lands here with one clock.</summary>
internal static class Timeline
{
    public readonly record struct Ev(long Us, string Src, string Detail, uint Vk, bool Down, bool Ours);

    private static readonly List<Ev> s_events = new();
    private static readonly object s_gate = new();
    private static readonly long s_origin = Stopwatch.GetTimestamp();

    public static long NowUs() => (Stopwatch.GetTimestamp() - s_origin) * 1_000_000 / Stopwatch.Frequency;

    public static void Add(string src, string detail, uint vk = 0, bool down = false, bool ours = false)
    {
        lock (s_gate) s_events.Add(new Ev(NowUs(), src, detail, vk, down, ours));
    }

    public static int Mark() { lock (s_gate) return s_events.Count; }

    public static List<Ev> Since(int mark) { lock (s_gate) return s_events.GetRange(mark, s_events.Count - mark); }
}

/// <summary>WH_KEYBOARD_LL hook plus Raw Input sink on one message-loop thread.</summary>
internal static unsafe class InputTap
{
    private const int WH_KEYBOARD_LL = 13;
    private const uint WM_INPUT = 0x00FF, WM_QUIT = 0x0012;
    private const uint RIDEV_INPUTSINK = 0x00000100;
    private const uint RID_INPUT = 0x10000003, RIDI_DEVICENAME = 0x20000007;

    public static volatile bool SwallowEnabled;
    public static volatile string DeviceMarker = "";
    private static readonly HashSet<uint> s_swallow = new() { 0x0D, 0x25, 0x26, 0x27, 0x28, 0x24, 0x74 };

    private static Thread? s_thread;
    private static uint s_threadId;
    private static IntPtr s_hwnd;
    private static IntPtr s_hook;
    private static Native.HookProc? s_hookDelegate;
    private static Native.WndProc? s_wndDelegate;
    private static readonly Dictionary<IntPtr, string> s_names = new();
    private static readonly ManualResetEventSlim s_ready = new(false);
    private static string s_startError = "";

    public static bool Start(out string error)
    {
        s_thread = new Thread(Loop) { IsBackground = true, Name = "input-tap" };
        s_thread.Start();
        s_ready.Wait(TimeSpan.FromSeconds(10));
        error = s_startError;
        return error.Length == 0;
    }

    public static void Stop()
    {
        if (s_threadId != 0) Native.PostThreadMessageW(s_threadId, WM_QUIT, IntPtr.Zero, IntPtr.Zero);
        s_thread?.Join(3000);
    }

    /// <summary>Registers (or removes) this process's Raw Input interest in keyboard (1,6) and consumer (0x0C,1) collections.</summary>
    public static bool SetRawRegistration(bool enabled)
    {
        const uint RIDEV_REMOVE = 0x00000001;
        var devices = stackalloc Native.RAWINPUTDEVICE[2];
        devices[0] = new Native.RAWINPUTDEVICE { usUsagePage = 0x01, usUsage = 0x06, dwFlags = enabled ? RIDEV_INPUTSINK : RIDEV_REMOVE, hwndTarget = enabled ? s_hwnd : IntPtr.Zero };
        devices[1] = new Native.RAWINPUTDEVICE { usUsagePage = 0x0C, usUsage = 0x01, dwFlags = enabled ? RIDEV_INPUTSINK : RIDEV_REMOVE, hwndTarget = enabled ? s_hwnd : IntPtr.Zero };
        return Native.RegisterRawInputDevices(devices, 2, (uint)sizeof(Native.RAWINPUTDEVICE)) != 0;
    }

    private static void Loop()
    {
        try
        {
            s_threadId = Native.GetCurrentThreadId();
            IntPtr module = Native.GetModuleHandleW(null);
            s_wndDelegate = WndProc;
            IntPtr className = Marshal.StringToHGlobalUni("SayAllExpInputTap");
            var wc = new Native.WNDCLASSEXW
            {
                cbSize = (uint)sizeof(Native.WNDCLASSEXW),
                lpfnWndProc = Marshal.GetFunctionPointerForDelegate(s_wndDelegate),
                hInstance = module,
                lpszClassName = className,
            };
            if (Native.RegisterClassExW(ref wc) == 0)
            {
                s_startError = $"RegisterClassExW failed err={Marshal.GetLastWin32Error()}";
                return;
            }
            // HWND_MESSAGE (-3): message-only window, enough for RIDEV_INPUTSINK.
            IntPtr hwnd = Native.CreateWindowExW(0, className, "tap", 0, 0, 0, 0, 0, new IntPtr(-3), IntPtr.Zero, module, IntPtr.Zero);
            if (hwnd == IntPtr.Zero)
            {
                s_startError = $"CreateWindowExW failed err={Marshal.GetLastWin32Error()}";
                return;
            }
            s_hwnd = hwnd;
            if (!SetRawRegistration(true))
            {
                s_startError = $"RegisterRawInputDevices failed err={Marshal.GetLastWin32Error()}";
                return;
            }
            s_hookDelegate = OnHook;
            s_hook = Native.SetWindowsHookExW(WH_KEYBOARD_LL, Marshal.GetFunctionPointerForDelegate(s_hookDelegate), module, 0);
            if (s_hook == IntPtr.Zero)
            {
                s_startError = $"SetWindowsHookExW failed err={Marshal.GetLastWin32Error()}";
                return;
            }
        }
        catch (Exception e)
        {
            s_startError = "input tap start threw: " + e.Message;
            return;
        }
        finally
        {
            s_ready.Set();
        }
        while (Native.GetMessageW(out var msg, IntPtr.Zero, 0, 0) > 0)
        {
            Native.TranslateMessage(ref msg);
            Native.DispatchMessageW(ref msg);
        }
        Native.UnhookWindowsHookEx(s_hook);
    }

    private static IntPtr OnHook(int code, IntPtr wParam, IntPtr lParam)
    {
        if (code >= 0)
        {
            var k = (Native.KBDLLHOOKSTRUCT*)lParam;
            uint msg = (uint)wParam.ToInt64();
            bool down = msg == 0x100 || msg == 0x104;
            bool injected = (k->flags & 0x10) != 0;
            bool swallow = SwallowEnabled && !injected && s_swallow.Contains(k->vkCode);
            Timeline.Add("LL", $"vk=0x{k->vkCode:X2} sc=0x{k->scanCode:X2} flags=0x{k->flags:X2} {(down ? "down" : "up")} injected={injected} swallowed={swallow}", k->vkCode, down, !injected);
            if (swallow) return new IntPtr(1);
        }
        return Native.CallNextHookEx(s_hook, code, wParam, lParam);
    }

    private static IntPtr WndProc(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam)
    {
        if (msg == WM_INPUT)
        {
            try { OnRawInput(lParam); } catch (Exception e) { Timeline.Add("RAWERR", e.Message); }
        }
        return Native.DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    private static void OnRawInput(IntPtr hRawInput)
    {
        uint size = 0;
        Native.GetRawInputData(hRawInput, RID_INPUT, null, ref size, 24);
        if (size == 0 || size > 4096) return;
        byte[] managed = new byte[size];
        fixed (byte* buf = managed)
        {
            if (Native.GetRawInputData(hRawInput, RID_INPUT, buf, ref size, 24) == uint.MaxValue) return;
            uint type = *(uint*)buf;
            IntPtr device = *(IntPtr*)(buf + 8);
            string name = DeviceName(device);
            bool ours = DeviceMarker.Length > 0 && name.Contains(DeviceMarker, StringComparison.OrdinalIgnoreCase);
            if (type == 1)
            {
                ushort make = *(ushort*)(buf + 24);
                ushort flags = *(ushort*)(buf + 26);
                ushort vkey = *(ushort*)(buf + 30);
                bool down = (flags & 1) == 0;
                Timeline.Add("RAWKBD", $"vk=0x{vkey:X2} make=0x{make:X2} flags=0x{flags:X2} {(down ? "down" : "up")} ours={ours} dev={name}", vkey, down, ours);
            }
            else if (type == 2)
            {
                uint sizeHid = *(uint*)(buf + 24);
                uint count = *(uint*)(buf + 28);
                var hex = new StringBuilder();
                long total = Math.Min((long)sizeHid * count, size - 32);
                for (long i = 0; i < total; i++) hex.Append(buf[32 + i].ToString("X2")).Append(' ');
                Timeline.Add("RAWHID", $"sizeHid={sizeHid} count={count} data={hex.ToString().TrimEnd()} ours={ours} dev={name}", 0, false, ours);
            }
        }
    }

    private static string DeviceName(IntPtr device)
    {
        if (device == IntPtr.Zero) return "(null-device)";
        lock (s_names)
        {
            if (s_names.TryGetValue(device, out var cached)) return cached;
            uint chars = 0;
            Native.GetRawInputDeviceInfoW(device, RIDI_DEVICENAME, null, ref chars);
            string name = "(unknown)";
            if (chars > 0 && chars < 2048)
            {
                char[] buffer = new char[chars + 1];
                fixed (char* p = buffer)
                {
                    uint got = Native.GetRawInputDeviceInfoW(device, RIDI_DEVICENAME, p, ref chars);
                    if (got != uint.MaxValue && got > 0) name = new string(p).TrimEnd('\0');
                }
            }
            s_names[device] = name;
            return name;
        }
    }
}
