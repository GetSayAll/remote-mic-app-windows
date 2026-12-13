// M2 relay protocol shared by the elevated executor (tools/phone-hid-broker --relay)
// and the medium-integrity holder (tools/phone-hid-relay-holder).
//
// Upstream link direction: the MEDIUM holder owns the pipe server (a HIGH-created pipe
// carries a mandatory HIGH label that medium clients cannot open), and the elevated
// executor connects OUT to it as a client. The holder frames every app session on the
// upstream link so an abnormal app disconnect can never leak command bytes into the
// next session:
//   hello  : 'H' + 32-byte session token   (executor -> holder, once per connection)
//   start  : 'S'                            (holder -> executor, session begins)
//   key    : 'X' + selector                 (optional, holder -> executor, 1B)
//   end    : 'E'                            (holder -> executor, clean session end)
//   abort  : 'A'                            (holder -> executor, abnormal session end)
// Inside a session the app's request/response bytes are relayed verbatim.
internal static class RelayProtocol
{
    public const byte TokenHello = (byte)'H';
    public const byte FrameStart = (byte)'S';
    public const byte FrameEnd = (byte)'E';
    public const byte FrameAbort = (byte)'A';
    /// <summary>
    /// 1B key selection: 'X' followed by a selector byte opens a session for the
    /// chosen device-level key. Right Alt needs no 'X' (old clients/executors stay
    /// compatible); an executor that does not know 'X' treats it as a protocol
    /// violation and releases immediately, so the client times out and falls back.
    /// </summary>
    public const byte FrameKey = (byte)'X';
    public const byte KeyLeftAlt = 1;
    public const byte KeyRightAlt = 2;
    public const int TokenLength = 32;

    public const string AppPipePrefix = "SayAll.PhoneDoubao.v1.";
    public const string RelayPipePrefix = "SayAll.PhoneDoubaoRelay.v1.";
    /// <summary>
    /// 动作注入通道（D2 × UIPI，2026-12-13）：应用侧创建
    /// <c>SayAll.ActionInject.v1.&lt;pid&gt;</c>，SYSTEM 侧按 relay.allow 校验属主后
    /// 反连并用虚拟 HID 键盘提交映射动作（管理员窗口前台时不受 UIPI 限制）。
    /// </summary>
    public const string ActionInjectPipePrefix = "SayAll.ActionInject.v1.";
    public const string DefaultTokenDirectory = @"C:\ProgramData\SayAllService";
    public const string DefaultTokenFileName = "relay.token";

    public static string DefaultTokenPath =>
        Path.Combine(DefaultTokenDirectory, DefaultTokenFileName);

    public const string DefaultAllowFileName = "relay.allow";

    public static string DefaultAllowPath =>
        Path.Combine(DefaultTokenDirectory, DefaultAllowFileName);

    /// <summary>
    /// Installer-managed allowlist for the relay server direction: the executor only
    /// attaches to a discovered relay pipe whose owning process matches this pinned
    /// executable path AND SHA-256. Without it any same-user medium process could squat
    /// the relay pipe name and drive the SYSTEM executor's key submission.
    /// </summary>
    public static (string Sha256, string Executable) ReadRelayServerAllow(string? path)
    {
        var resolved = string.IsNullOrWhiteSpace(path) ? DefaultAllowPath : path;
        if (!File.Exists(resolved))
            throw new FileNotFoundException($"relay server allowlist missing: {resolved}", resolved);
        string? hash = null;
        string? executable = null;
        foreach (var line in File.ReadAllLines(resolved))
        {
            var trimmed = line.Trim();
            if (trimmed.Length == 0 || trimmed.StartsWith('#')) continue;
            var idx = trimmed.IndexOf('=');
            if (idx <= 0) continue;
            var key = trimmed[..idx].Trim();
            var value = trimmed[(idx + 1)..].Trim();
            if (key.Equals("sha256", StringComparison.OrdinalIgnoreCase)) hash = value;
            else if (key.Equals("path", StringComparison.OrdinalIgnoreCase)) executable = value;
        }
        if (hash is null || hash.Length != 64 || !hash.All(Uri.IsHexDigit) || string.IsNullOrEmpty(executable))
            throw new InvalidDataException(
                "relay server allowlist must contain sha256=<64 hex> and path=<absolute exe path>");
        return (hash.ToLowerInvariant(), executable);
    }

    /// <summary>0 = verified; otherwise a stable rejection reason for logs.</summary>
    public static (bool Ok, string Reason) VerifyRelayServer(int pid, string? allowPath)
    {
        string pinnedHash;
        string pinnedExe;
        try
        {
            (pinnedHash, pinnedExe) = ReadRelayServerAllow(allowPath);
        }
        catch (Exception error)
        {
            return (false, "auth-config:" + error.GetType().Name);
        }
        try
        {
            using var process = System.Diagnostics.Process.GetProcessById(pid);
            var actual = process.MainModule?.FileName;
            if (string.IsNullOrEmpty(actual))
                return (false, "identity-unknown");
            if (!string.Equals(Path.GetFullPath(actual), Path.GetFullPath(pinnedExe),
                    StringComparison.OrdinalIgnoreCase))
                return (false, "path-mismatch");
            using var file = File.Open(actual, FileMode.Open, FileAccess.Read, FileShare.Read);
            var digest = Convert.ToHexString(
                System.Security.Cryptography.SHA256.HashData(file)).ToLowerInvariant();
            return digest == pinnedHash ? (true, "ok") : (false, "hash-mismatch");
        }
        catch (Exception error)
        {
            return (false, "verify-error:" + error.GetType().Name);
        }
    }

    /// <summary>
    /// Relay pipes currently present; returns the newest holder pid (highest) or 0.
    /// Used by the executor's `--relay auto` discovery so the service survives holder
    /// restarts without re-registration.
    /// </summary>
    public static int DiscoverHolderPid() => DiscoverPipePid(RelayPipePrefix);

    /// <summary>按管道前缀发现最新（pid 最大）的持有者；0 = 无。</summary>
    public static int DiscoverPipePid(string prefix)
    {
        try
        {
            var best = 0;
            foreach (var path in Directory.GetFiles(@"\\.\pipe\"))
            {
                var name = Path.GetFileName(path);
                if (!name.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
                    continue;
                if (int.TryParse(name.AsSpan(prefix.Length), out var pid) && pid > best)
                    best = pid;
            }
            return best;
        }
        catch (Exception)
        {
            return 0;
        }
    }


    /// <summary>Token file: 32 raw bytes or 64 hex characters.</summary>
    public static byte[] ReadToken(string? path)
    {
        var resolved = string.IsNullOrWhiteSpace(path) ? DefaultTokenPath : path;
        if (!File.Exists(resolved))
            throw new FileNotFoundException(
                $"relay token missing: {resolved} (provision 32 random bytes, admin-writable dir)",
                resolved);
        var raw = File.ReadAllBytes(resolved);
        if (raw.Length == TokenLength)
            return raw;
        var text = System.Text.Encoding.ASCII.GetString(raw).Trim();
        if (text.Length == TokenLength * 2 && text.All(Uri.IsHexDigit))
            return Convert.FromHexString(text);
        throw new InvalidDataException(
            "relay token must be 32 raw bytes or 64 hex characters");
    }
}
