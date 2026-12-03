using System.Text;

// Used by the Windows Rust interoperability test. This fixture has no HID adapter.
if (OperatingSystem.IsWindows() && args is ["--pipe", var expectedPid])
{
    using var slot = new SemaphoreSlim(1, 1);
    using var client = System.Diagnostics.Process.GetProcessById(int.Parse(expectedPid));
    using var pipe = BrokerPipe.Listen(BrokerPipe.ClientUser(client), first: true);
    using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(15));
    Console.WriteLine("ready");
    await pipe.WaitForConnectionAsync(deadline.Token);
    if (!BrokerPipe.IsPeer(pipe, int.Parse(expectedPid))) return 2;
    var edges = new List<bool>();
    await HoldSession.RunAsync(pipe, slot, edges.Add, deadline.Token);
    return edges.SequenceEqual([true, false]) ? 0 : 3;
}

foreach (var (commands, replies, expected) in new[] {
    ("DKU", "DKU", "down,up"), ("D", "D", "down,up"), ("U", "", ""), ("DX", "D", "down,up")
}) {
    using var slot = new SemaphoreSlim(1, 1);
    using var io = new ScriptedStream(commands);
    var events = new List<string>();
    await HoldSession.RunAsync(io, slot, down => events.Add(down ? "down" : "up"), CancellationToken.None);
    if (io.Replies != replies || string.Join(",", events) != expected || slot.CurrentCount != 1)
        throw new Exception("Unexpected outcome for " + commands);
}
using (var busy = new SemaphoreSlim(0, 1))
using (var io = new ScriptedStream("D")) {
    await HoldSession.RunAsync(io, busy, _ => throw new Exception("busy hold touched the keyboard"), CancellationToken.None);
    if (io.Replies.Length != 0) throw new Exception("busy press was acknowledged");
}
Console.WriteLine("Hold protocol tests passed");

// M2 relay framing: the holder prefixes sessions with S and terminates them with E
// (clean) or A (abnormal). Stray bytes between sessions must never leak into the next
// session; every session end must release the key.
var relayToken = Encoding.ASCII.GetBytes(new string('x', RelayProtocol.TokenLength));
var helloPrefix = "H" + new string('x', RelayProtocol.TokenLength);
foreach (var (frames, repliesTail, expected) in new[] {
    ("S" + "DKU", "DKU", "down,up"),
    ("SD" + "A", "D", "down,up"),
    ("SD" + "E", "D", "down,up"),
    ("SD", "D", "down,up"),
    ("DU", "", ""),
    ("SD" + "U" + "X" + "SD" + "U", "DUDU", "down,up,down,up"),
    ("SD" + "U" + "A" + "SD" + "U", "DUDU", "down,up,down,up"),
}) {
    using var slot = new SemaphoreSlim(1, 1);
    using var io = new ScriptedStream(frames);
    var events = new List<string>();
    await RelaySession.RunAsync(io, slot, down => events.Add(down ? "down" : "up"), relayToken, CancellationToken.None);
    if (io.Replies != helloPrefix + repliesTail || string.Join(",", events) != expected || slot.CurrentCount != 1)
        throw new Exception("Unexpected relay outcome for " + frames);
}
Console.WriteLine("Relay protocol tests passed");
return 0;

sealed class ScriptedStream(string commands) : MemoryStream(Encoding.ASCII.GetBytes(commands)) {
    readonly MemoryStream replies = new();
    public string Replies => Encoding.ASCII.GetString(replies.ToArray());
    public override ValueTask WriteAsync(ReadOnlyMemory<byte> bytes, CancellationToken token = default)
        => replies.WriteAsync(bytes, token);
}
