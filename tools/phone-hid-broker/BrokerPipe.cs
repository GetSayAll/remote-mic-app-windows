using System.IO.Pipes;
using System.ComponentModel;
using System.Diagnostics;
using System.Security.Principal;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Security.AccessControl;
using Microsoft.Win32.SafeHandles;

[SupportedOSPlatform("windows")]
internal static class BrokerPipe
{
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint pid);

    public static bool IsPeer(NamedPipeServerStream pipe, int expectedPid) =>
        GetNamedPipeClientProcessId(pipe.SafePipeHandle, out var pid) && pid == expectedPid;

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern bool OpenProcessToken(SafeProcessHandle process, TokenAccessLevels access,
        out SafeAccessTokenHandle token);

    public static SecurityIdentifier ClientUser(Process process)
    {
        if (!OpenProcessToken(process.SafeHandle, TokenAccessLevels.Query, out var token))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        using (token)
        using (var identity = new WindowsIdentity(token.DangerousGetHandle()))
            return identity.User ?? throw new InvalidOperationException("Client has no user SID.");
    }

    public static NamedPipeServerStream Listen(SecurityIdentifier clientUser, bool first)
    {
        // 2026-12-03 Windows 真机实证（10 轮提权二分定位）：
        // 1) 追加管道实例携带 WRITE_OWNER(TakeOwnership) 创建会被内核固定拒绝
        //    （ACCESS_DENIED）。原「首实例创建取所有权 → 创建后单独设完整性标签」
        //    方案因此建不出第二个实例，助手在真机直接退出。
        // 2) 提权进程创建的管道默认带 HIGH 强制标签（NO_WRITE_UP），中等权限客户端
        //    连接固定被拒；创建时附 SACL、创建后 SetSecurityInfo 改标签均无法改变
        //    （首实例可设标签仍连不上，追加实例连标签都设不了）。
        // 结论：助手与 SayAll 必须运行在同一管理员桌面会话（见 Testing/WindowsPhoneDoubao.md）。
        // 管道只设 DACL：拒绝网络登录、仅授权目标用户数据访问，不含实例创建权；
        // 不再请求 WRITE_OWNER，也不再设置完整性标签。标准用户边界属于后续工作
        // （需把管道持有下沉到中等权限进程，或调整驱动设备对象 ACL）。
        var acl = new PipeSecurity();
        acl.SetSecurityDescriptorSddlForm($"D:P(D;;GA;;;NU)(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x3;;;{clientUser.Value})");
        return NamedPipeServerStreamAcl.Create($"SayAll.PhoneDoubao.v1.{Environment.ProcessId}",
            PipeDirection.InOut, 2, PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous | (first ? PipeOptions.FirstPipeInstance : PipeOptions.None),
            64, 64, acl, HandleInheritability.None, (PipeAccessRights)0);
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern SafePipeHandle CreateFileW(string name, uint access, uint share,
        IntPtr sa, uint disposition, uint flags, IntPtr template);

    /// <summary>
    /// M2 relay executor side: connect to the medium-integrity holder's relay pipe.
    /// The holder must be PID-verified so we never relay key material to a squatter.
    /// </summary>
    public static NamedPipeClientStream OpenRelayClient(int holderPid) =>
        OpenClient($@"\\.\pipe\{RelayProtocol.RelayPipePrefix}{holderPid}", holderPid);

    /// <summary>
    /// 动作注入通道（D2 × UIPI）：连接应用创建的 <c>SayAll.ActionInject.v1.&lt;pid&gt;</c>，
    /// 同样按服务端 pid 校验防蹲名——只有校验过 relay.allow 的应用会被连接。
    /// </summary>
    public static NamedPipeClientStream OpenActionInjectClient(int pid) =>
        OpenClient($@"\\.\pipe\{RelayProtocol.ActionInjectPipePrefix}{pid}", pid);

    static NamedPipeClientStream OpenClient(string name, int expectedPid)
    {
        // Same client shape as the app: data access only, no sharing, overlapped + anonymous SQOS.
        var handle = CreateFileW(name, 0x3, 0, IntPtr.Zero, 3, 0x40100000, IntPtr.Zero);
        if (handle.IsInvalid)
            throw new Win32Exception(Marshal.GetLastWin32Error(), "relay_connect_failed");
        if (!GetNamedPipeServerProcessId(handle, out var actual) || actual != expectedPid)
        {
            handle.Dispose();
            throw new Win32Exception(0, "relay_server_identity_mismatch");
        }
        return new NamedPipeClientStream(PipeDirection.InOut, true, true, handle);
    }
}
