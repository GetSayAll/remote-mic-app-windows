using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

internal sealed record HidInterface(string Path, string InstanceId, uint DevInst, ushort UsagePage, ushort Usage, ushort InputLength);

internal static unsafe class HidAccess
{
    /// <summary>Every present HID device interface whose attributes match vid/pid (zero-access open, allowed even for keyboards).</summary>
    public static List<HidInterface> Find(ushort vid, ushort pid)
    {
        var found = new List<HidInterface>();
        Native.HidD_GetHidGuid(out Guid hidGuid);
        IntPtr set = Native.SetupDiGetClassDevsW(ref hidGuid, IntPtr.Zero, IntPtr.Zero, Native.DIGCF_PRESENT | Native.DIGCF_DEVICEINTERFACE);
        if (set == Native.INVALID_HANDLE_VALUE) return found;
        try
        {
            for (uint index = 0; ; index++)
            {
                var ifData = new Native.SP_DEVICE_INTERFACE_DATA { cbSize = (uint)sizeof(Native.SP_DEVICE_INTERFACE_DATA) };
                if (Native.SetupDiEnumDeviceInterfaces(set, IntPtr.Zero, ref hidGuid, index, ref ifData) == 0) break;
                var devInfo = new Native.SP_DEVINFO_DATA { cbSize = (uint)sizeof(Native.SP_DEVINFO_DATA) };
                Native.SetupDiGetDeviceInterfaceDetailW(set, ref ifData, IntPtr.Zero, 0, out uint required, ref devInfo);
                if (required == 0) continue;
                IntPtr detail = Marshal.AllocHGlobal((int)required);
                try
                {
                    Marshal.WriteInt32(detail, 8); // sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W) on x64
                    devInfo = new Native.SP_DEVINFO_DATA { cbSize = (uint)sizeof(Native.SP_DEVINFO_DATA) };
                    if (Native.SetupDiGetDeviceInterfaceDetailW(set, ref ifData, detail, required, out _, ref devInfo) == 0) continue;
                    string path = Marshal.PtrToStringUni(detail + 4) ?? "";
                    IntPtr handle = Native.CreateFileW(path, 0, Native.FILE_SHARE_READ | Native.FILE_SHARE_WRITE, IntPtr.Zero, Native.OPEN_EXISTING, 0, IntPtr.Zero);
                    if (handle == Native.INVALID_HANDLE_VALUE) continue;
                    try
                    {
                        var attr = new Native.HIDD_ATTRIBUTES { Size = (uint)sizeof(Native.HIDD_ATTRIBUTES) };
                        if (Native.HidD_GetAttributes(handle, ref attr) == 0) continue;
                        if (attr.VendorID != vid || attr.ProductID != pid) continue;
                        ushort usagePage = 0, usage = 0, inputLength = 0;
                        if (Native.HidD_GetPreparsedData(handle, out IntPtr preparsed) != 0)
                        {
                            if (Native.HidP_GetCaps(preparsed, out var caps) == 0x00110000)
                            {
                                usagePage = caps.UsagePage; usage = caps.Usage; inputLength = caps.InputReportByteLength;
                            }
                            Native.HidD_FreePreparsedData(preparsed);
                        }
                        found.Add(new HidInterface(path, Pnp.DeviceId(devInfo.DevInst), devInfo.DevInst, usagePage, usage, inputLength));
                    }
                    finally { Native.CloseHandle(handle); }
                }
                finally { Marshal.FreeHGlobal(detail); }
            }
        }
        finally { Native.SetupDiDestroyDeviceInfoList(set); }
        return found;
    }

    public static (IntPtr Handle, int Error) Open(string path, uint access, uint share, bool overlapped)
    {
        IntPtr handle = Native.CreateFileW(path, access, share, IntPtr.Zero, Native.OPEN_EXISTING, overlapped ? Native.FILE_FLAG_OVERLAPPED : 0, IntPtr.Zero);
        int error = handle == Native.INVALID_HANDLE_VALUE ? Marshal.GetLastWin32Error() : 0;
        return (handle, error);
    }

    /// <summary>Open attempts with read+write, read-only and zero access, all with full sharing.</summary>
    public static string OpenMatrix(string path)
    {
        var sb = new StringBuilder();
        foreach (var (label, access) in new[] { ("RW", Native.GENERIC_READ | Native.GENERIC_WRITE), ("R", Native.GENERIC_READ), ("none", 0u) })
        {
            var (handle, error) = Open(path, access, Native.FILE_SHARE_READ | Native.FILE_SHARE_WRITE, false);
            sb.Append($"{label}={(error == 0 ? "ok" : "err" + error)} ");
            if (error == 0) Native.CloseHandle(handle);
        }
        return sb.ToString().TrimEnd();
    }
}

/// <summary>Background overlapped reader of input reports on one HID interface.</summary>
internal sealed unsafe class HidReader : IDisposable
{
    private readonly IntPtr _handle;
    private readonly int _length;
    private readonly Thread _thread;
    private volatile bool _stop;
    public int Reports;
    public int LastError;
    public readonly List<string> Seen = new();

    private HidReader(IntPtr handle, int length)
    {
        _handle = handle;
        _length = Math.Max(length, 16);
        _thread = new Thread(Loop) { IsBackground = true, Name = "hid-reader" };
        _thread.Start();
    }

    public static HidReader? TryStart(HidInterface itf, out int error)
    {
        var (handle, err) = HidAccess.Open(itf.Path, Native.GENERIC_READ, Native.FILE_SHARE_READ | Native.FILE_SHARE_WRITE, true);
        error = err;
        return err == 0 ? new HidReader(handle, itf.InputLength) : null;
    }

    private void Loop()
    {
        IntPtr evt = Native.CreateEventW(IntPtr.Zero, 1, 0, IntPtr.Zero);
        byte[] buffer = new byte[_length];
        var ov = new NativeOverlapped();
        fixed (byte* p = buffer)
        {
            while (!_stop)
            {
                ov = new NativeOverlapped { EventHandle = evt };
                Native.ResetEvent(evt);
                uint read = 0;
                int ok = Native.ReadFile(_handle, p, (uint)buffer.Length, &read, &ov);
                if (ok == 0)
                {
                    int err = Marshal.GetLastWin32Error();
                    if (err != 997) // ERROR_IO_PENDING
                    {
                        LastError = err;
                        Timeline.Add("HIDREADERR", $"ReadFile err={err}");
                        Thread.Sleep(200);
                        continue;
                    }
                    bool done = false;
                    while (!_stop)
                    {
                        if (Native.WaitForSingleObject(evt, 100) == 0) { done = true; break; }
                    }
                    if (!done)
                    {
                        Native.CancelIoEx(_handle, &ov);
                        Native.GetOverlappedResult(_handle, &ov, &read, 1);
                        break;
                    }
                    if (Native.GetOverlappedResult(_handle, &ov, &read, 0) == 0)
                    {
                        LastError = Marshal.GetLastWin32Error();
                        Timeline.Add("HIDREADERR", $"GetOverlappedResult err={LastError}");
                        Thread.Sleep(200);
                        continue;
                    }
                }
                var hex = new StringBuilder();
                for (int i = 0; i < read; i++) hex.Append(buffer[i].ToString("X2")).Append(' ');
                string text = hex.ToString().TrimEnd();
                Interlocked.Increment(ref Reports);
                lock (Seen) Seen.Add(text);
                Timeline.Add("HIDREAD", $"len={read} data={text}", 0, false, true);
            }
        }
        Native.CloseHandle(evt);
    }

    public void Dispose()
    {
        _stop = true;
        _thread.Join(2000);
        Native.CloseHandle(_handle);
    }
}

internal static unsafe class Pnp
{
    public static string DeviceId(uint devInst)
    {
        char* buffer = stackalloc char[512];
        return Native.CM_Get_Device_IDW(devInst, buffer, 512, 0) == 0 ? new string(buffer) : "";
    }

    public static uint Locate(string instanceId)
    {
        // CM_LOCATE_DEVNODE_PHANTOM (1): also finds disabled / not-started nodes.
        return Native.CM_Locate_DevNodeW(out uint devInst, instanceId, 1) == 0 ? devInst : 0;
    }

    public static string? Parent(string instanceId)
    {
        uint dev = Locate(instanceId);
        if (dev == 0 || Native.CM_Get_Parent(out uint parent, dev, 0) != 0) return null;
        return DeviceId(parent);
    }

    public static List<string> Children(string instanceId)
    {
        var list = new List<string>();
        uint dev = Locate(instanceId);
        if (dev == 0 || Native.CM_Get_Child(out uint child, dev, 0) != 0) return list;
        list.Add(DeviceId(child));
        while (Native.CM_Get_Sibling(out uint sibling, child, 0) == 0)
        {
            list.Add(DeviceId(sibling));
            child = sibling;
        }
        return list;
    }

    public static string Property(uint devInst, uint property)
    {
        byte[] buffer = new byte[4096];
        uint length = (uint)buffer.Length;
        fixed (byte* p = buffer)
        {
            if (Native.CM_Get_DevNode_Registry_PropertyW(devInst, property, out uint type, p, ref length, 0) != 0) return "";
            string raw = Encoding.Unicode.GetString(buffer, 0, (int)Math.Min(length, (uint)buffer.Length));
            // REG_MULTI_SZ (7) -> join with " | "
            return string.Join(" | ", raw.Split('\0', StringSplitOptions.RemoveEmptyEntries));
        }
    }

    /// <summary>CM_DRP_CAPABILITIES of a devnode (0x40 = CM_DEVCAP_RAWDEVICEOK), or -1 when unavailable.</summary>
    public static long Capabilities(uint devInst)
    {
        uint value = 0;
        uint length = 4;
        return Native.CM_Get_DevNode_Registry_PropertyW(devInst, Native.CM_DRP_CAPABILITIES, out _, (byte*)&value, ref length, 0) == 0 ? value : -1;
    }

    public static string FirstHardwareId(string instanceId)
    {
        uint dev = Locate(instanceId);
        if (dev == 0) return "";
        string all = Property(dev, Native.CM_DRP_HARDWAREID);
        int cut = all.IndexOf(" | ", StringComparison.Ordinal);
        return cut < 0 ? all : all[..cut];
    }

    public static string Describe(string instanceId)
    {
        uint dev = Locate(instanceId);
        if (dev == 0) return $"{instanceId}: NOT FOUND";
        Native.CM_Get_DevNode_Status(out uint status, out uint problem, dev, 0);
        var sb = new StringBuilder();
        sb.AppendLine($"  instance   = {instanceId}");
        sb.AppendLine($"  desc       = {Property(dev, Native.CM_DRP_DEVICEDESC)}");
        sb.AppendLine($"  class      = {Property(dev, Native.CM_DRP_CLASS)}");
        sb.AppendLine($"  service    = {Property(dev, Native.CM_DRP_SERVICE)}");
        sb.AppendLine($"  driverkey  = {Property(dev, Native.CM_DRP_DRIVER)}");
        sb.AppendLine($"  hwids      = {Property(dev, Native.CM_DRP_HARDWAREID)}");
        sb.AppendLine($"  compatids  = {Property(dev, Native.CM_DRP_COMPATIBLEIDS)}");
        sb.AppendLine($"  upper      = {Property(dev, Native.CM_DRP_UPPERFILTERS)}");
        sb.AppendLine($"  lower      = {Property(dev, Native.CM_DRP_LOWERFILTERS)}");
        long caps = Capabilities(dev);
        string capsText = caps < 0 ? "n/a" : "0x" + caps.ToString("X");
        string rawOk = caps < 0 ? "n/a" : ((caps & 0x40) != 0).ToString();
        sb.AppendLine($"  caps       = {capsText} raw_device_ok={rawOk}");
        // 0x8 = DN_STARTED, 0x2 = DN_DRIVER_LOADED, 0x2000 = DN_DISABLEABLE, 0x400 = DN_HAS_PROBLEM
        sb.Append($"  status     = 0x{status:X8} started={(status & 0x8) != 0} disableable={(status & 0x2000) != 0} problem={problem}");
        return sb.ToString();
    }

    public static (int Exit, string Output) Run(string exe, string args, int timeoutMs = 60_000)
    {
        var psi = new ProcessStartInfo(exe, args)
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        using var process = Process.Start(psi)!;
        var stdout = process.StandardOutput.ReadToEndAsync();
        var stderr = process.StandardError.ReadToEndAsync();
        if (!process.WaitForExit(timeoutMs))
        {
            try { process.Kill(true); } catch { }
            return (-1, "TIMEOUT");
        }
        return (process.ExitCode, (stdout.Result + stderr.Result).Trim());
    }
}
