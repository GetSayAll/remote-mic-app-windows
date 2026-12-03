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

    [DllImport("advapi32.dll")]
    static extern uint SetSecurityInfo(SafePipeHandle handle, int objectType, uint securityInfo,
        IntPtr owner, IntPtr group, IntPtr dacl, byte[] labelAcl);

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
        // Deny network logons and grant the approved desktop user data access without pipe-instance creation.
        // Medium integrity label allows a non-elevated client in the approved desktop session.
        var acl = new PipeSecurity();
        acl.SetSecurityDescriptorSddlForm($"D:P(D;;GA;;;NU)(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x3;;;{clientUser.Value})");
        var pipe = NamedPipeServerStreamAcl.Create($"SayAll.PhoneDoubao.v1.{Environment.ProcessId}",
            PipeDirection.InOut, 2, PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous | (first ? PipeOptions.FirstPipeInstance : PipeOptions.None),
            64, 64, acl, HandleInheritability.None, PipeAccessRights.TakeOwnership);
        try
        {
            // Setting just LABEL_SECURITY_INFORMATION requires WRITE_OWNER; attaching a
            // whole SACL at creation would require the audit privilege on an ordinary host.
            var label = new RawSecurityDescriptor("S:(ML;;NW;;;ME)").SystemAcl!;
            var bytes = new byte[label.BinaryLength];
            label.GetBinaryForm(bytes, 0);
            const int kernelObject = 6;
            const uint labelInformation = 0x10;
            uint error = SetSecurityInfo(pipe.SafePipeHandle, kernelObject, labelInformation,
                IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, bytes);
            if (error != 0) throw new Win32Exception((int)error);
            return pipe;
        }
        catch
        {
            pipe.Dispose();
            throw;
        }
    }
}
