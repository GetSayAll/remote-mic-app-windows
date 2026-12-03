using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

// M2 relay holder (medium integrity): owns the app-facing pipe and the relay pipe.
// The elevated executor connects OUT to the relay pipe (a HIGH-created pipe cannot be
// opened by medium clients, see Testing/WindowsPhoneDoubao.md), presents the shared
// session token, and serves framed sessions.
//
// Security model (replaces the operator's manual PID approval):
//   - every app connection is PID + executable-SHA256 + session verified against the
//     expected SayAll build hash passed on the command line;
//   - the executor must present the 32-byte token from the admin-provisioned token file
//     before any session frames are accepted.
internal static class Program
{
    const string Usage = "Usage: phone-hid-relay-holder <trusted SayAll executable SHA256> [--token-file <path>]";

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint pid);

    static async Task<int> Main(string[] args)
    {
        string? tokenFile = null;
        var positional = new List<string>();
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] == "--token-file" && i + 1 < args.Length)
                tokenFile = args[++i];
            else
                positional.Add(args[i]);
        }
        if (positional.Count != 1 || positional[0].Length != 64 || !positional[0].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine(Usage);
            return 2;
        }
        var expectedAppHash = positional[0];

        byte[] token;
        try
        {
            token = RelayProtocol.ReadToken(tokenFile);
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"holder=stopped error={error.GetType().Name} detail={error.Message}");
            return 2;
        }

        var sid = WindowsIdentity.GetCurrent().User
            ?? throw new InvalidOperationException("no user sid");
        const string sddl = "D:P(D;;GA;;;NU)(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x12019F;;;{0})";
        // 0x12019F grants the creator FILE_CREATE_PIPE_INSTANCE (required for the second
        // instance) plus data access, attributes, read control and synchronize.
        var acl = new PipeSecurity();
        acl.SetSecurityDescriptorSddlForm(string.Format(sddl, sid.Value));

        NamedPipeServerStream Make(string name, bool first) =>
            NamedPipeServerStreamAcl.Create(name, PipeDirection.InOut, 2, PipeTransmissionMode.Byte,
                PipeOptions.Asynchronous | (first ? PipeOptions.FirstPipeInstance : PipeOptions.None),
                64, 64, acl, HandleInheritability.None, (PipeAccessRights)0);

        var appName = RelayProtocol.AppPipePrefix + Environment.ProcessId;
        var relayName = RelayProtocol.RelayPipePrefix + Environment.ProcessId;
        using var app1 = Make(appName, true);
        using var app2 = Make(appName, false);
        using var relay1 = Make(relayName, true);
        using var relay2 = Make(relayName, false);
        Console.WriteLine($"holder=ready pid={Environment.ProcessId} app={appName} relay={relayName}");

        // Wait for the executor and authenticate its token hello.
        using var executorDeadline = new CancellationTokenSource(TimeSpan.FromMinutes(10));
        NamedPipeServerStream upstreamPipe;
        try
        {
            // The executor may land on either instance (e.g. a retry after the first
            // executor died leaves instance 1 occupied server-side); accept whichever
            // arrives first and use it as the upstream link.
            var t1 = relay1.WaitForConnectionAsync(executorDeadline.Token);
            var t2 = relay2.WaitForConnectionAsync(executorDeadline.Token);
            var winner = await Task.WhenAny(t1, t2);
            await winner; // propagate cancellation / errors
            upstreamPipe = winner == t1 ? relay1 : relay2;
        }
        catch (OperationCanceledException)
        {
            Console.Error.WriteLine("holder=no-executor");
            return 2;
        }
        if (!await VerifyHello(upstreamPipe, token, executorDeadline.Token))
        {
            Console.Error.WriteLine("holder=token-rejected");
            return 2;
        }
        Console.WriteLine("holder=upstream-connected");

        // Serialize upstream sessions; a second app connection queues instead of racing
        // the reconnect window (M2 holder-race fix).
        using var upstream = new SemaphoreSlim(1, 1);
        using var stopping = new CancellationTokenSource();
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; stopping.Cancel(); };

        async Task AcceptLoop(NamedPipeServerStream pipe)
        {
            var buffer = new byte[1];
            var echo = new byte[1];
            while (!stopping.IsCancellationRequested)
            {
                try
                {
                    await pipe.WaitForConnectionAsync(stopping.Token);
                }
                catch (Exception)
                {
                    return;
                }
                var approved = ValidatePeer(pipe, expectedAppHash);
                if (!approved)
                {
                    Console.WriteLine("session=peer-rejected");
                    pipe.Disconnect();
                    continue;
                }
                if (!await upstream.WaitAsync(TimeSpan.FromSeconds(15), stopping.Token))
                {
                    Console.WriteLine("session=busy-rejected");
                    pipe.Disconnect();
                    continue;
                }
                var sawU = false;
                var abnormal = false;
                try
                {
                    await upstreamPipe.WriteAsync(new[] { RelayProtocol.FrameStart }, stopping.Token);
                    while (true)
                    {
                        var n = await pipe.ReadAsync(buffer, stopping.Token);
                        if (n == 0)
                            break; // app disconnected
                        if (sawU)
                        {
                            abnormal = true; // protocol violation after U
                            break;
                        }
                        await upstreamPipe.WriteAsync(buffer.AsMemory(0, 1), stopping.Token);
                        var m = await upstreamPipe.ReadAsync(echo, stopping.Token);
                        if (m == 0)
                        {
                            // Executor vanished mid-session; nothing left to serve.
                            stopping.Cancel();
                            return;
                        }
                        await pipe.WriteAsync(echo.AsMemory(0, 1), stopping.Token);
                        if (buffer[0] == 'U')
                            sawU = true;
                    }
                }
                catch (Exception) when (!stopping.IsCancellationRequested)
                {
                    abnormal = true;
                }
                finally
                {
                    try
                    {
                        var frame = !abnormal && sawU
                            ? RelayProtocol.FrameEnd
                            : RelayProtocol.FrameAbort;
                        await upstreamPipe.WriteAsync(new[] { frame }, CancellationToken.None);
                    }
                    catch (Exception) { }
                    upstream.Release();
                    try { pipe.Disconnect(); } catch (Exception) { }
                }
                Console.WriteLine(abnormal || !sawU ? "session=aborted" : "session=end");
            }
        }

        try
        {
            await Task.WhenAll(AcceptLoop(app1), AcceptLoop(app2));
        }
        catch (OperationCanceledException) when (stopping.IsCancellationRequested) { }
        Console.WriteLine("holder=exit");
        return 0;
    }

    static async Task<bool> VerifyHello(NamedPipeServerStream pipe, byte[] token, CancellationToken cancel)
    {
        var hello = new byte[1 + RelayProtocol.TokenLength];
        var read = 0;
        while (read < hello.Length)
        {
            var n = await pipe.ReadAsync(hello.AsMemory(read), cancel);
            if (n == 0)
                return false;
            read += n;
        }
        return hello[0] == RelayProtocol.TokenHello
            && CryptographicOperations.FixedTimeEquals(
                hello.AsSpan(1, RelayProtocol.TokenLength), token);
    }

    static bool ValidatePeer(NamedPipeServerStream pipe, string expectedAppHash)
    {
        if (!GetNamedPipeClientProcessId(pipe.SafePipeHandle, out var pid))
            return false;
        try
        {
            using var peer = System.Diagnostics.Process.GetProcessById((int)pid);
            using var self = System.Diagnostics.Process.GetCurrentProcess();
            if (peer.SessionId != self.SessionId || peer.HasExited)
                return false;
            var path = peer.MainModule?.FileName;
            if (string.IsNullOrEmpty(path) || new Uri(path).IsUnc)
                return false;
            using var executable = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            return Convert.ToHexString(SHA256.HashData(executable))
                .Equals(expectedAppHash, StringComparison.OrdinalIgnoreCase);
        }
        catch (Exception)
        {
            return false;
        }
    }
}
