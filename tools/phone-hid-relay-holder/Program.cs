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
//
// Executor link lifecycle (2026-12-03 wrap-up): the holder accepts hello-verified
// executors in a LOOP on both relay instances, so a service restart / executor crash
// re-attaches automatically. Only one executor may be active; a second verified
// executor is rejected with upstream=busy. When a session write/read fails mid-session
// the link is marked lost, the session ends as abnormal (ABORT), and the loop waits
// for the replacement executor.
internal static class Program
{
    const string Usage = "Usage: phone-hid-relay-holder <trusted SayAll executable SHA256> [--token-file <path>] [--allow-unprotected-app-dir]";

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint pid);

    sealed class UpstreamLink
    {
        public NamedPipeServerStream Pipe = null!;
        public CancellationTokenSource Lost = new();
    }

    static readonly object linkLock = new();
    static UpstreamLink? currentLink;

    static UpstreamLink? CurrentLink()
    {
        lock (linkLock) return currentLink;
    }

    static void MarkLost(UpstreamLink link)
    {
        lock (linkLock)
        {
            if (ReferenceEquals(currentLink, link)) currentLink = null;
            if (!link.Lost.IsCancellationRequested) link.Lost.Cancel();
        }
    }

    // Bounded relay hop (2026-12-04): every interaction on a session waits at most
    // HOP_TIMEOUT so an expired executor lease (missing keepalive echo) can never park
    // the holder forever on the upstream read. On expiry the link is marked lost: the
    // executor re-attaches on a FRESH pipe instance, which also discards any late echo
    // bytes so they cannot poison the next session's first reply.
    const int HopTimeoutSeconds = 10;

    static CancellationTokenSource LinkedHop(UpstreamLink link, CancellationToken stopping)
    {
        var cts = CancellationTokenSource.CreateLinkedTokenSource(stopping, link.Lost.Token);
        cts.CancelAfter(TimeSpan.FromSeconds(HopTimeoutSeconds));
        return cts;
    }

    static async Task<int> Main(string[] args)
    {
        string? tokenFile = null;
        // Internal test override: LOCALAPPDATA test packages live in a user-writable
        // directory; production requires the approved app to sit in an admin-protected
        // directory so the hash pin cannot be paired with a planted payload.
        var allowUnprotectedAppDir = false;
        var positional = new List<string>();
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] == "--token-file" && i + 1 < args.Length)
                tokenFile = args[++i];
            else if (args[i] == "--allow-unprotected-app-dir")
                allowUnprotectedAppDir = true;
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
        using var stopping = new CancellationTokenSource();
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; stopping.Cancel(); };
        using var upstream = new SemaphoreSlim(1, 1);
        Console.WriteLine($"holder=ready pid={Environment.ProcessId} app={appName} relay={relayName}");

        // One loop per relay instance: authenticate an executor, hand it the active slot,
        // keep it until the link is marked lost, then wait for the next one.
        async Task ExecutorLoop(NamedPipeServerStream instance)
        {
            while (!stopping.IsCancellationRequested)
            {
                try
                {
                    await instance.WaitForConnectionAsync(stopping.Token);
                }
                catch (Exception)
                {
                    return;
                }
                using var helloDeadline = CancellationTokenSource.CreateLinkedTokenSource(stopping.Token);
                helloDeadline.CancelAfter(TimeSpan.FromSeconds(15));
                bool verified;
                try
                {
                    verified = await VerifyHello(instance, token, helloDeadline.Token);
                }
                catch (Exception)
                {
                    verified = false;
                }
                if (!verified)
                {
                    Console.WriteLine("upstream=token-rejected");
                    try { instance.Disconnect(); } catch (Exception) { }
                    continue;
                }
                UpstreamLink link;
                lock (linkLock)
                {
                    if (currentLink is not null)
                    {
                        // Stale-slot probe: a dead executor leaves the slot occupied because
                        // an idle link sees no I/O, and buffered writes succeed against a
                        // dead client. Ask the kernel for the client pid and its liveness.
                        if (LinkAlive(currentLink))
                        {
                            Console.WriteLine("upstream=busy");
                            try { instance.Disconnect(); } catch (Exception) { }
                            continue;
                        }
                        MarkLost(currentLink);
                    }
                    link = new UpstreamLink { Pipe = instance };
                    currentLink = link;
                }
                Console.WriteLine("holder=upstream-connected");
                try { await Task.Delay(Timeout.Infinite, link.Lost.Token); }
                catch (OperationCanceledException) { }
                MarkLost(link);
                try { instance.Disconnect(); } catch (Exception) { }
                Console.WriteLine("holder=upstream-lost");
            }
        }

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
                var approved = ValidatePeer(pipe, expectedAppHash, allowUnprotectedAppDir);
                if (!approved)
                {
                    Console.WriteLine("session=peer-rejected");
                    pipe.Disconnect();
                    continue;
                }
                var link = CurrentLink();
                if (link is null)
                {
                    Console.WriteLine("session=no-executor");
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
                    using (var hop = LinkedHop(link, stopping.Token))
                        await link.Pipe.WriteAsync(new[] { RelayProtocol.FrameStart }, hop.Token);
                    while (true)
                    {
                        int n;
                        using (var hop = LinkedHop(link, stopping.Token))
                            n = await pipe.ReadAsync(buffer, hop.Token);
                        if (n == 0)
                            break; // app disconnected
                        if (sawU)
                        {
                            abnormal = true; // protocol violation after U
                            break;
                        }
                        using (var hop = LinkedHop(link, stopping.Token))
                            await link.Pipe.WriteAsync(buffer.AsMemory(0, 1), hop.Token);
                        int m;
                        using (var hop = LinkedHop(link, stopping.Token))
                            m = await link.Pipe.ReadAsync(echo, hop.Token);
                        if (m == 0)
                        {
                            MarkLost(link); // executor vanished mid-session
                            abnormal = true;
                            break;
                        }
                        using (var hop = LinkedHop(link, stopping.Token))
                            await pipe.WriteAsync(echo.AsMemory(0, 1), hop.Token);
                        if (buffer[0] == 'U')
                            sawU = true;
                    }
                }
                catch (Exception) when (!stopping.IsCancellationRequested)
                {
                    // Hop timeout (expired lease / missing echo) or upstream failure:
                    // recycle the link so late bytes cannot leak into the next session.
                    abnormal = true;
                    MarkLost(link);
                }
                finally
                {
                    // The end-of-session frame belongs to THIS session's link; a new
                    // executor may already own the active slot after an upstream loss.
                    if (!link.Lost.IsCancellationRequested)
                    {
                        try
                        {
                            var frame = !abnormal && sawU
                                ? RelayProtocol.FrameEnd
                                : RelayProtocol.FrameAbort;
                            await link.Pipe.WriteAsync(new[] { frame }, CancellationToken.None);
                        }
                        catch (Exception) { MarkLost(link); }
                    }
                    upstream.Release();
                    try { pipe.Disconnect(); } catch (Exception) { }
                }
                Console.WriteLine(abnormal || !sawU ? "session=aborted" : "session=end");
            }
        }

        try
        {
            await Task.WhenAll(
                AcceptLoop(app1), AcceptLoop(app2),
                ExecutorLoop(relay1), ExecutorLoop(relay2));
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

    static bool LinkAlive(UpstreamLink link)
    {
        try
        {
            if (!GetNamedPipeClientProcessId(link.Pipe.SafePipeHandle, out var clientPid))
                return false;
            using var client = System.Diagnostics.Process.GetProcessById((int)clientPid);
            return !client.HasExited;
        }
        catch (Exception)
        {
            return false;
        }
    }

    static readonly System.Collections.Concurrent.ConcurrentDictionary<string, bool> dirProtection =
        new(StringComparer.OrdinalIgnoreCase);

    // Admin-protected means a standard user cannot create files there (replace the pinned
    // executable or plant a DLL the app would load). Probed once per directory.
    static bool DirectoryIsProtected(string directory) => dirProtection.GetOrAdd(directory, dir =>
    {
        // ACL scan, not a write probe: the holder itself may run elevated (CI), in which
        // case every directory would look writable and a probe would reject the good case.
        // We ask instead whether the DACL grants write-family access to any non-admin
        // principal. CREATOR OWNER / OWNER RIGHTS inherit-only entries are exempt: they only
        // apply to files the principal itself creates, which requires a directory-level
        // create grant that is flagged on its own.
        try
        {
            var acl = new DirectoryInfo(dir).GetAccessControl(AccessControlSections.Access);
            const int writeMask = 0x2 | 0x4 | 0x10 | 0x100 | 0x40 | 0x10000 | 0x40000 | 0x80000;
            string[] exempt =
            {
                "S-1-5-18",          // SYSTEM
                "S-1-5-32-544",      // Administrators
                "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464", // TrustedInstaller
                "S-1-3-0",           // CREATOR OWNER
                "S-1-3-4",           // OWNER RIGHTS
            };
            foreach (FileSystemAccessRule rule in acl.GetAccessRules(true, true, typeof(SecurityIdentifier)))
            {
                if (rule.AccessControlType != AccessControlType.Allow) continue;
                var sid = rule.IdentityReference.Value;
                if (Array.IndexOf(exempt, sid) >= 0) continue;
                if (((int)rule.FileSystemRights & writeMask) != 0) return false;
            }
            return true;
        }
        catch (Exception)
        {
            return false;
        }
    });

    static bool ValidatePeer(NamedPipeServerStream pipe, string expectedAppHash, bool allowUnprotectedAppDir)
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
            if (!Convert.ToHexString(SHA256.HashData(executable))
                    .Equals(expectedAppHash, StringComparison.OrdinalIgnoreCase))
                return false;
            var directory = Path.GetDirectoryName(path);
            if (string.IsNullOrEmpty(directory))
                return false;
            if (!allowUnprotectedAppDir && !DirectoryIsProtected(directory))
            {
                Console.WriteLine("session=peer-rejected reason=app-dir-unprotected dir=" + directory);
                return false;
            }
            return true;
        }
        catch (Exception)
        {
            return false;
        }
    }
}
