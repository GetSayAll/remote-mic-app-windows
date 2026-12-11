using System.Runtime.InteropServices;
using System.Text;

// RC003 D2 keyboard-child rebinding, ported from the verified spike
// (C:\ProgramData\SayAll\etw-spike scripts, 2026-12-09). Only the remote's own
// device node is touched: instances are matched by the shared Xiaomi VID/PID
// marker and every SetupAPI call is per-device (DiInstallDevice), never a
// class-wide driver update. Physical keyboards are not affected.
internal static class D2Binding
{
    public const string InstanceMarker = "VID&012717_PID&32B8";

    public readonly record struct InstallResult(bool Ok, int Error, bool NeedReboot);

    [StructLayout(LayoutKind.Sequential)]
    struct FILETIME
    {
        public uint dwLowDateTime;
        public uint dwHighDateTime;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct SP_DEVINFO_DATA
    {
        public int cbSize;
        public Guid ClassGuid;
        public uint DevInst;
        public IntPtr Reserved;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct SP_DRVINFO_DATA_W
    {
        public int cbSize;
        public int DriverType;
        public IntPtr Reserved;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string Description;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string MfgName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string ProviderName;
        public FILETIME DriverDate;
        public ulong DriverVersion;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct SP_DRVINFO_DETAIL_DATA_W
    {
        public int cbSize;
        public FILETIME InfDate;
        public int CompatIDsOffset;
        public int CompatIDsLength;
        public IntPtr Reserved;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string SectionName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string InfFileName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string DrvDescription;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 1)] public string HardwareID;
    }

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr SetupDiGetClassDevsW(IntPtr classGuid, string? enumerator, IntPtr hwndParent, int flags);

    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiEnumDeviceInfo(IntPtr deviceInfoSet, int memberIndex, ref SP_DEVINFO_DATA deviceInfoData);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiGetDeviceInstanceIdW(IntPtr deviceInfoSet, ref SP_DEVINFO_DATA deviceInfoData,
        StringBuilder deviceInstanceId, int deviceInstanceIdSize, out int requiredSize);

    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiBuildDriverInfoList(IntPtr deviceInfoSet, ref SP_DEVINFO_DATA deviceInfoData, int driverType);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiEnumDriverInfoW(IntPtr deviceInfoSet, ref SP_DEVINFO_DATA deviceInfoData,
        int driverType, int memberIndex, ref SP_DRVINFO_DATA_W driverInfoData);

    [DllImport("setupapi.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool SetupDiGetDriverInfoDetailW(IntPtr deviceInfoSet, ref SP_DEVINFO_DATA deviceInfoData,
        ref SP_DRVINFO_DATA_W driverInfoData, IntPtr driverInfoDetailData, int driverInfoDetailDataSize,
        out int requiredSize);

    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiDestroyDeviceInfoList(IntPtr deviceInfoSet);

    [DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool DiInstallDevice(IntPtr hwndParent, IntPtr deviceInfoSet, ref SP_DEVINFO_DATA deviceInfoData,
        ref SP_DRVINFO_DATA_W driverInfoData, int flags, out int needReboot);

    const int DIGCF_PRESENT = 0x2;
    const int DIGCF_ALLCLASSES = 0x4;
    // Measured on the target machine: 2 = class driver list (keyboard.inf +
    // input.inf); the compatible list (1) is empty for this device.
    const int SPDIT_CLASSDRIVER = 2;

    /// <summary>First present device whose instance id carries the remote marker.</summary>
    /// <summary>找键盘子设备；address = 遥控器 BLE 地址（低 48 位）时只匹配该设备
    /// （多台小米遥控器共享同一 VID/PID，不能取第一个匹配）。</summary>
    public static string? FindKeyboardInstance(ulong? address = null)
    {
        IntPtr set = SetupDiGetClassDevsW(IntPtr.Zero, null, IntPtr.Zero, DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if (set == IntPtr.Zero || set == new IntPtr(-1)) return null;
        var needle = address is ulong target ? "_" + target.ToString("X12") : null;
        try
        {
            for (int index = 0; ; index++)
            {
                var current = new SP_DEVINFO_DATA { cbSize = Marshal.SizeOf(typeof(SP_DEVINFO_DATA)) };
                if (!SetupDiEnumDeviceInfo(set, index, ref current)) break;
                var id = new StringBuilder(1024);
                if (!SetupDiGetDeviceInstanceIdW(set, ref current, id, id.Capacity, out _)) continue;
                var text = id.ToString();
                // 只认 HID 子设备：BTHLEDEVICE 服务实例本来就属 HIDClass，装驱动等于
                // 空操作，会把真正的键盘子设备漏掉（RC001 真机实证）。
                if (!text.StartsWith("HID\\", StringComparison.OrdinalIgnoreCase)) continue;
                if (!text.Contains(InstanceMarker, StringComparison.OrdinalIgnoreCase)) continue;
                if (needle is not null && !text.Contains(needle, StringComparison.OrdinalIgnoreCase)) continue;
                return text;
            }
            return null;
        }
        finally
        {
            SetupDiDestroyDeviceInfoList(set);
        }
    }

    public static InstallResult Install(string instanceId, bool generic)
    {
        if (!TryOpenDevice(instanceId, out IntPtr set, out var devInfo))
        {
            return new InstallResult(false, 1168, false); // ERROR_NOT_FOUND
        }
        try
        {
            if (!SetupDiBuildDriverInfoList(set, ref devInfo, SPDIT_CLASSDRIVER))
            {
                return new InstallResult(false, Marshal.GetLastWin32Error(), false);
            }
            for (int index = 0; ; index++)
            {
                var data = new SP_DRVINFO_DATA_W { cbSize = Marshal.SizeOf(typeof(SP_DRVINFO_DATA_W)) };
                if (!SetupDiEnumDriverInfoW(set, ref devInfo, SPDIT_CLASSDRIVER, index, ref data)) break;
                GetDriverDetail(set, ref devInfo, ref data, out string inf, out string drv);
                bool isGeneric = inf.EndsWith("input.inf", StringComparison.OrdinalIgnoreCase)
                    || drv.Contains("HID-compliant device", StringComparison.OrdinalIgnoreCase)
                    || data.Description.Contains("HID-compliant device", StringComparison.OrdinalIgnoreCase);
                bool isKeyboard = inf.EndsWith("keyboard.inf", StringComparison.OrdinalIgnoreCase)
                    || drv.Contains("HID Keyboard Device", StringComparison.OrdinalIgnoreCase)
                    || data.Description.Contains("HID Keyboard Device", StringComparison.OrdinalIgnoreCase);
                if ((generic && isGeneric) || (!generic && isKeyboard))
                {
                    bool ok = DiInstallDevice(IntPtr.Zero, set, ref devInfo, ref data, 0, out int needReboot);
                    return new InstallResult(ok, ok ? 0 : Marshal.GetLastWin32Error(), needReboot != 0);
                }
            }
            return new InstallResult(false, 1168, false);
        }
        finally
        {
            SetupDiDestroyDeviceInfoList(set);
        }
    }

    static bool TryOpenDevice(string instanceId, out IntPtr set, out SP_DEVINFO_DATA devInfo)
    {
        set = SetupDiGetClassDevsW(IntPtr.Zero, null, IntPtr.Zero, DIGCF_ALLCLASSES | DIGCF_PRESENT);
        devInfo = new SP_DEVINFO_DATA { cbSize = Marshal.SizeOf(typeof(SP_DEVINFO_DATA)) };
        if (set == IntPtr.Zero || set == new IntPtr(-1)) return false;
        for (int index = 0; ; index++)
        {
            var current = new SP_DEVINFO_DATA { cbSize = Marshal.SizeOf(typeof(SP_DEVINFO_DATA)) };
            if (!SetupDiEnumDeviceInfo(set, index, ref current)) break;
            var id = new StringBuilder(1024);
            if (SetupDiGetDeviceInstanceIdW(set, ref current, id, id.Capacity, out _) &&
                string.Equals(id.ToString(), instanceId, StringComparison.OrdinalIgnoreCase))
            {
                devInfo = current;
                return true;
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        return false;
    }

    static void GetDriverDetail(IntPtr set, ref SP_DEVINFO_DATA devInfo,
        ref SP_DRVINFO_DATA_W data, out string inf, out string drv)
    {
        inf = "";
        drv = "";
        SetupDiGetDriverInfoDetailW(set, ref devInfo, ref data, IntPtr.Zero, 0, out int required);
        if (required <= 0) return;
        IntPtr buffer = Marshal.AllocHGlobal(required);
        try
        {
            var detail = new SP_DRVINFO_DETAIL_DATA_W
            {
                cbSize = Marshal.SizeOf(typeof(SP_DRVINFO_DETAIL_DATA_W)),
            };
            Marshal.StructureToPtr(detail, buffer, false);
            if (SetupDiGetDriverInfoDetailW(set, ref devInfo, ref data, buffer, required, out _))
            {
                detail = (SP_DRVINFO_DETAIL_DATA_W)Marshal.PtrToStructure(buffer, typeof(SP_DRVINFO_DETAIL_DATA_W))!;
                inf = detail.InfFileName ?? "";
                drv = detail.DrvDescription ?? "";
            }
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }
}
