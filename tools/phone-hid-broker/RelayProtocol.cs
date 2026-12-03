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
//   end    : 'E'                            (holder -> executor, clean session end)
//   abort  : 'A'                            (holder -> executor, abnormal session end)
// Inside a session the app's request/response bytes are relayed verbatim.
internal static class RelayProtocol
{
    public const byte TokenHello = (byte)'H';
    public const byte FrameStart = (byte)'S';
    public const byte FrameEnd = (byte)'E';
    public const byte FrameAbort = (byte)'A';
    public const int TokenLength = 32;

    public const string AppPipePrefix = "SayAll.PhoneDoubao.v1.";
    public const string RelayPipePrefix = "SayAll.PhoneDoubaoRelay.v1.";
    public const string DefaultTokenDirectory = @"C:\ProgramData\SayAllPhoneVoiceTest";
    public const string DefaultTokenFileName = "relay.token";

    public static string DefaultTokenPath =>
        Path.Combine(DefaultTokenDirectory, DefaultTokenFileName);

    /// <summary>
    /// Relay pipes currently present; returns the newest holder pid (highest) or 0.
    /// Used by the executor's `--relay auto` discovery so the service survives holder
    /// restarts without re-registration.
    /// </summary>
    public static int DiscoverHolderPid()
    {
        try
        {
            var best = 0;
            foreach (var path in Directory.GetFiles(@"\\.\pipe\"))
            {
                var name = Path.GetFileName(path);
                if (!name.StartsWith(RelayPipePrefix, StringComparison.OrdinalIgnoreCase))
                    continue;
                if (int.TryParse(name.AsSpan(RelayPipePrefix.Length), out var pid) && pid > best)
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
