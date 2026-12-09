using System.Runtime.InteropServices;

internal static unsafe class Native
{
    public const uint GENERIC_READ = 0x80000000;
    public const uint GENERIC_WRITE = 0x40000000;
    public const uint FILE_SHARE_READ = 1;
    public const uint FILE_SHARE_WRITE = 2;
    public const uint OPEN_EXISTING = 3;
    public const uint FILE_FLAG_OVERLAPPED = 0x40000000;
    public static readonly IntPtr INVALID_HANDLE_VALUE = new(-1);

    // ---- kernel32
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr CreateFileW(string name, uint access, uint share, IntPtr sa, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern int ReadFile(IntPtr h, byte* buffer, uint len, uint* read, NativeOverlapped* ov);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern int GetOverlappedResult(IntPtr h, NativeOverlapped* ov, uint* transferred, int wait);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern int CancelIoEx(IntPtr h, NativeOverlapped* ov);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern int CloseHandle(IntPtr h);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern IntPtr CreateEventW(IntPtr sa, int manual, int initial, IntPtr name);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll")]
    public static extern int ResetEvent(IntPtr h);
    [DllImport("kernel32.dll")]
    public static extern uint GetCurrentProcessId();
    [DllImport("kernel32.dll")]
    public static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll")]
    public static extern int ProcessIdToSessionId(uint pid, out uint session);
    [DllImport("kernel32.dll")]
    public static extern uint WTSGetActiveConsoleSessionId();
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr GetModuleHandleW(string? name);
    [DllImport("winmm.dll")]
    public static extern uint timeBeginPeriod(uint ms);

    // ---- hid
    [StructLayout(LayoutKind.Sequential)]
    public struct HIDD_ATTRIBUTES { public uint Size; public ushort VendorID; public ushort ProductID; public ushort VersionNumber; }
    [StructLayout(LayoutKind.Sequential)]
    public struct HIDP_CAPS
    {
        public ushort Usage, UsagePage, InputReportByteLength, OutputReportByteLength, FeatureReportByteLength;
        public fixed ushort Reserved[17];
        public ushort NumberLinkCollectionNodes, NumberInputButtonCaps, NumberInputValueCaps, NumberInputDataIndices,
            NumberOutputButtonCaps, NumberOutputValueCaps, NumberOutputDataIndices,
            NumberFeatureButtonCaps, NumberFeatureValueCaps, NumberFeatureDataIndices;
    }
    [DllImport("hid.dll")]
    public static extern void HidD_GetHidGuid(out Guid guid);
    [DllImport("hid.dll", SetLastError = true)]
    public static extern byte HidD_GetAttributes(IntPtr h, ref HIDD_ATTRIBUTES attr);
    [DllImport("hid.dll", SetLastError = true)]
    public static extern byte HidD_GetPreparsedData(IntPtr h, out IntPtr data);
    [DllImport("hid.dll")]
    public static extern byte HidD_FreePreparsedData(IntPtr data);
    [DllImport("hid.dll")]
    public static extern int HidP_GetCaps(IntPtr data, out HIDP_CAPS caps);

    // ---- setupapi / cfgmgr32 / newdev
    public const uint DIGCF_PRESENT = 0x2;
    public const uint DIGCF_DEVICEINTERFACE = 0x10;
    [StructLayout(LayoutKind.Sequential)]
    public struct SP_DEVICE_INTERFACE_DATA { public uint cbSize; public Guid InterfaceClassGuid; public uint Flags; public IntPtr Reserved; }
    [StructLayout(LayoutKind.Sequential)]
    public struct SP_DEVINFO_DATA { public uint cbSize; public Guid ClassGuid; public uint DevInst; public IntPtr Reserved; }
    [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr SetupDiGetClassDevsW(ref Guid classGuid, IntPtr enumerator, IntPtr hwnd, uint flags);
    [DllImport("setupapi.dll", SetLastError = true)]
    public static extern int SetupDiEnumDeviceInterfaces(IntPtr set, IntPtr devInfo, ref Guid ifGuid, uint index, ref SP_DEVICE_INTERFACE_DATA data);
    [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern int SetupDiGetDeviceInterfaceDetailW(IntPtr set, ref SP_DEVICE_INTERFACE_DATA ifData, IntPtr detail, uint detailSize, out uint required, ref SP_DEVINFO_DATA devInfo);
    [DllImport("setupapi.dll", SetLastError = true)]
    public static extern int SetupDiDestroyDeviceInfoList(IntPtr set);

    public const uint CM_DRP_DEVICEDESC = 1, CM_DRP_HARDWAREID = 2, CM_DRP_COMPATIBLEIDS = 3, CM_DRP_SERVICE = 5,
        CM_DRP_CLASS = 8, CM_DRP_DRIVER = 10, CM_DRP_MFG = 12, CM_DRP_FRIENDLYNAME = 13,
        CM_DRP_CAPABILITIES = 16, CM_DRP_UPPERFILTERS = 18, CM_DRP_LOWERFILTERS = 19;
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    public static extern uint CM_Locate_DevNodeW(out uint devInst, string id, uint flags);
    [DllImport("cfgmgr32.dll")]
    public static extern uint CM_Get_Parent(out uint parent, uint devInst, uint flags);
    [DllImport("cfgmgr32.dll")]
    public static extern uint CM_Get_Child(out uint child, uint devInst, uint flags);
    [DllImport("cfgmgr32.dll")]
    public static extern uint CM_Get_Sibling(out uint sibling, uint devInst, uint flags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    public static extern uint CM_Get_Device_IDW(uint devInst, char* buffer, uint len, uint flags);
    [DllImport("cfgmgr32.dll")]
    public static extern uint CM_Get_DevNode_Status(out uint status, out uint problem, uint devInst, uint flags);
    [DllImport("cfgmgr32.dll", CharSet = CharSet.Unicode)]
    public static extern uint CM_Get_DevNode_Registry_PropertyW(uint devInst, uint property, out uint regType, byte* buffer, ref uint length, uint flags);

    public const uint INSTALLFLAG_FORCE = 0x1;
    public const uint INSTALLFLAG_NONINTERACTIVE = 0x4;
    [DllImport("newdev.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern int UpdateDriverForPlugAndPlayDevicesW(IntPtr hwnd, string hardwareId, string fullInfPath, uint flags, out int reboot);

    // ---- user32
    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    public delegate IntPtr WndProc(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);
    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    public delegate IntPtr HookProc(int code, IntPtr wParam, IntPtr lParam);
    [StructLayout(LayoutKind.Sequential)]
    public struct MSG { public IntPtr hwnd; public uint message; public IntPtr wParam; public IntPtr lParam; public uint time; public int ptX; public int ptY; public uint lPrivate; }
    [StructLayout(LayoutKind.Sequential)]
    public struct WNDCLASSEXW
    {
        public uint cbSize; public uint style; public IntPtr lpfnWndProc; public int cbClsExtra; public int cbWndExtra;
        public IntPtr hInstance; public IntPtr hIcon; public IntPtr hCursor; public IntPtr hbrBackground;
        public IntPtr lpszMenuName; public IntPtr lpszClassName; public IntPtr hIconSm;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct RAWINPUTDEVICE { public ushort usUsagePage; public ushort usUsage; public uint dwFlags; public IntPtr hwndTarget; }
    [StructLayout(LayoutKind.Sequential)]
    public struct KBDLLHOOKSTRUCT { public uint vkCode; public uint scanCode; public uint flags; public uint time; public UIntPtr dwExtraInfo; }
    [DllImport("user32.dll", SetLastError = true)]
    public static extern ushort RegisterClassExW(ref WNDCLASSEXW wc);
    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr CreateWindowExW(uint exStyle, IntPtr className, string windowName, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll")]
    public static extern IntPtr DefWindowProcW(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")]
    public static extern int GetMessageW(out MSG msg, IntPtr hwnd, uint min, uint max);
    [DllImport("user32.dll")]
    public static extern int TranslateMessage(ref MSG msg);
    [DllImport("user32.dll")]
    public static extern IntPtr DispatchMessageW(ref MSG msg);
    [DllImport("user32.dll")]
    public static extern int PostThreadMessageW(uint threadId, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SetWindowsHookExW(int id, IntPtr proc, IntPtr module, uint threadId);
    [DllImport("user32.dll")]
    public static extern int UnhookWindowsHookEx(IntPtr hook);
    [DllImport("user32.dll")]
    public static extern IntPtr CallNextHookEx(IntPtr hook, int code, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern int RegisterRawInputDevices(RAWINPUTDEVICE* devices, uint count, uint size);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint GetRawInputData(IntPtr hRawInput, uint command, byte* data, ref uint size, uint headerSize);
    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern uint GetRawInputDeviceInfoW(IntPtr device, uint command, char* data, ref uint size);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint SendInput(uint count, byte* inputs, int size);

    // ---- restricted-token child launch (same mechanism as runas /trustlevel)
    [StructLayout(LayoutKind.Sequential)]
    public struct TOKEN_MANDATORY_LABEL { public IntPtr Sid; public uint Attributes; }
    [StructLayout(LayoutKind.Sequential)]
    public struct STARTUPINFOW
    {
        public uint cb; public IntPtr lpReserved, lpDesktop, lpTitle;
        public uint dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public ushort wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public uint dwProcessId, dwThreadId; }
    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern int SaferCreateLevel(uint scopeId, uint levelId, uint openFlags, out IntPtr level, IntPtr reserved);
    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern int SaferComputeTokenFromLevel(IntPtr level, IntPtr inToken, out IntPtr outToken, uint flags, IntPtr reserved);
    [DllImport("advapi32.dll")]
    public static extern int SaferCloseLevel(IntPtr level);
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern int ConvertStringSidToSidW(string sid, out IntPtr psid);
    [DllImport("advapi32.dll")]
    public static extern uint GetLengthSid(IntPtr sid);
    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern int SetTokenInformation(IntPtr token, int infoClass, void* info, uint length);
    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern int CreateProcessAsUserW(IntPtr token, string? app, System.Text.StringBuilder commandLine, IntPtr processAttributes, IntPtr threadAttributes,
        int inheritHandles, uint flags, IntPtr environment, string? currentDirectory, ref STARTUPINFOW startupInfo, out PROCESS_INFORMATION processInformation);
    [DllImport("kernel32.dll")]
    public static extern IntPtr LocalFree(IntPtr memory);

    // ---- advapi32 (ETW)
    [StructLayout(LayoutKind.Sequential)]
    public struct EVENT_DESCRIPTOR { public ushort Id; public byte Version; public byte Channel; public byte Level; public byte Opcode; public ushort Task; public ulong Keyword; }
    [StructLayout(LayoutKind.Sequential)]
    public struct EVENT_DATA_DESCRIPTOR { public ulong Ptr; public uint Size; public uint Reserved; }
    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    public delegate void EventRecordCallback(IntPtr record);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    public static extern uint StartTraceW(out ulong handle, string name, IntPtr props);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    public static extern uint ControlTraceW(ulong handle, string? name, IntPtr props, uint code);
    [DllImport("advapi32.dll")]
    public static extern uint EnableTraceEx2(ulong handle, ref Guid provider, uint controlCode, byte level, ulong matchAny, ulong matchAll, uint timeout, IntPtr enableParams);
    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern ulong OpenTraceW(IntPtr logfile);
    [DllImport("advapi32.dll")]
    public static extern uint ProcessTrace(ulong* handles, uint count, IntPtr start, IntPtr end);
    [DllImport("advapi32.dll")]
    public static extern uint CloseTrace(ulong handle);
    [DllImport("advapi32.dll")]
    public static extern uint EventRegister(ref Guid provider, IntPtr callback, IntPtr context, out ulong regHandle);
    [DllImport("advapi32.dll")]
    public static extern uint EventWrite(ulong regHandle, ref EVENT_DESCRIPTOR descriptor, uint count, EVENT_DATA_DESCRIPTOR* data);
    [DllImport("advapi32.dll")]
    public static extern uint EventUnregister(ulong regHandle);
}
