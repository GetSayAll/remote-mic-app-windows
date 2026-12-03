using System.IO.Pipes;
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

    public static NamedPipeServerStream Listen(bool first)
    {
        // Deny network logons and grant local users data access without pipe-instance creation.
        // Medium integrity label allows a non-elevated client in the approved desktop session.
        var acl = new PipeSecurity();
        acl.SetSecurityDescriptorSddlForm("D:P(D;;GA;;;NU)(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x12019b;;;AU)S:(ML;;NW;;;ME)");
        return NamedPipeServerStreamAcl.Create($"SayAll.PhoneDoubao.v1.{Environment.ProcessId}",
            PipeDirection.InOut, 2, PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous | (first ? PipeOptions.FirstPipeInstance : PipeOptions.None),
            64, 64, acl);
    }
}
