using System.Text;
using System.Threading.Channels;

if (args.FirstOrDefault() == "--service-fixture")
{
    if (args is not [_, var marker, var mode] || mode is not ("once" or "hold")) return 9;
    File.WriteAllText(marker, $"ready pid={Environment.ProcessId}");
    if (mode == "hold")
    {
        var deadline = DateTime.UtcNow.AddSeconds(45);
        while (!File.Exists(marker + ".exit") && DateTime.UtcNow < deadline)
            await Task.Delay(100);
        File.AppendAllText(marker, "\nexited");
    }
    return 0;
}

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
    await HoldSession.RunAsync(pipe, slot, (_, down) => edges.Add(down), deadline.Token);
    return edges.SequenceEqual([true, false]) ? 0 : 3;
}

foreach (var (commands, replies, expected) in new[] {
    ("DKU", "DKU", "down,up"), ("D", "D", "down,up"), ("U", "", ""), ("DX", "D", "down,up")
}) {
    using var slot = new SemaphoreSlim(1, 1);
    using var io = new ScriptedStream(commands);
    var events = new List<string>();
    await HoldSession.RunAsync(io, slot, (_, down) => events.Add(down ? "down" : "up"), CancellationToken.None);
    if (io.Replies != replies || string.Join(",", events) != expected || slot.CurrentCount != 1)
        throw new Exception("Unexpected outcome for " + commands);
}
using (var busy = new SemaphoreSlim(0, 1))
using (var io = new ScriptedStream("D")) {
    await HoldSession.RunAsync(io, busy, (_, _) => throw new Exception("busy hold touched the keyboard"), CancellationToken.None);
    if (io.Replies.Length != 0) throw new Exception("busy press was acknowledged");
}
Console.WriteLine("Hold protocol tests passed");

// M2 relay framing: the holder prefixes sessions with S and terminates them with E
// (clean) or A (abnormal). Stray bytes between sessions must never leak into the next
// session; every session end must release the key.
// 1B key selection: 'X' + selector (1 = left Alt, 2 = right Alt) opens the session for
// that key; a bare 'D' keeps the right Alt default (old clients); an unknown selector is
// not acknowledged and releases immediately (fail-closed).
var relayToken = Encoding.ASCII.GetBytes(new string('x', RelayProtocol.TokenLength));
var helloPrefix = "H" + new string('x', RelayProtocol.TokenLength);
foreach (var (frames, repliesTail, expected) in new[] {
    ("S" + "DKU", "DKU", "2:down,2:up"),
    ("SD" + "A", "D", "2:down,2:up"),
    ("SD" + "E", "D", "2:down,2:up"),
    ("SD", "D", "2:down,2:up"),
    ("SX\u0001DKU", "X\u0001DKU", "1:down,1:up"),
    ("SX\u0002DKU", "X\u0002DKU", "2:down,2:up"),
    ("SX\u0009D", "X", ""),
    ("DU", "", ""),
    ("SD" + "U" + "X" + "SD" + "U", "DUDU", "2:down,2:up,2:down,2:up"),
    ("SD" + "U" + "A" + "SD" + "U", "DUDU", "2:down,2:up,2:down,2:up"),
}) {
    using var slot = new SemaphoreSlim(1, 1);
    using var io = new ScriptedStream(frames);
    var events = new List<string>();
    await RelaySession.RunAsync(io, slot,
        (key, down) => events.Add($"{key}:{(down ? "down" : "up")}"),
        relayToken, CancellationToken.None);
    if (io.Replies != helloPrefix + repliesTail || string.Join(",", events) != expected || slot.CurrentCount != 1)
        throw new Exception("Unexpected relay outcome for " + frames);
}
Console.WriteLine("Relay protocol tests passed");

// D2 × UIPI 动作注入通道（2026-12-13）：请求 = T/D/M + 字段；成功回 K、
// busy 回 B（保持链路）、违规回 E；提交保持 slot 串行，finally 必须释放。
{
    var tap = "T" + "\u0001" + "\u0028" + "\u0001" + "\u0017";
    using var slot = new SemaphoreSlim(1, 1);
    using var io = new ScriptedStream(tap);
    var events = new List<string>();
    var outcome = await ActionInjection.ServeAsync(io, slot,
        (request, release) => events.Add(release
            ? "up"
            : $"down:mods=0x{request.Modifiers:X2}:usages={string.Join("+", request.Usages.Select(u => u.ToString("X2")))}:hold={request.HoldMs}"),
        CancellationToken.None, _ => { });
    if (outcome != "upstream" || io.Replies != "K" || slot.CurrentCount != 1)
        throw new Exception($"inject tap outcome: {outcome} replies={io.Replies}");
    if (string.Join(",", events) != "down:mods=0x01:usages=17:hold=40,up")
        throw new Exception("inject tap events: " + string.Join(",", events));

    using (var busy = new SemaphoreSlim(0, 1))
    using (var io2 = new ScriptedStream(tap)) {
        var touched = false;
        var busyOutcome = await ActionInjection.ServeAsync(io2, busy,
            (_, _) => touched = true, CancellationToken.None, _ => { });
        if (busyOutcome != "upstream" || io2.Replies != "B" || touched)
            throw new Exception("inject busy was not rejected: " + io2.Replies);
    }

    foreach (var (commands, expectedOutcome, expectedReplies) in new[] {
        ("Z", "protocol", "E"),
        ("T" + "\u0000" + "\u0028" + "\u0007", "protocol", "E"),
        ("T" + "\u0000" + "\u0028" + "\u0000", "protocol", "E"),
    }) {
        using var slot3 = new SemaphoreSlim(1, 1);
        using var io3 = new ScriptedStream(commands);
        var submitCalls = 0;
        var violation = await ActionInjection.ServeAsync(io3, slot3,
            (_, _) => submitCalls++, CancellationToken.None, _ => { });
        if (violation != expectedOutcome || io3.Replies != expectedReplies || submitCalls != 0)
            throw new Exception($"inject violation outcome for {commands}: {violation} {io3.Replies}");
    }

    // 仅修饰键（RightAlt）也是合法 tap：mods=0x40、usages 为空。
    using (var slot4 = new SemaphoreSlim(1, 1))
    using (var io4 = new ScriptedStream("T" + "\u0040" + "\u0028" + "\u0000")) {
        var mods = 0;
        var count = -1;
        await ActionInjection.ServeAsync(io4, slot4,
            (request, release) => { if (!release) { mods = request.Modifiers; count = request.Usages.Length; } },
            CancellationToken.None, _ => { });
        if (io4.Replies != "K" || mods != 0x40 || count != 0)
            throw new Exception("inject modifier-only tap failed");
    }

    // 提交抛错：必须回 E 且始终释放（虚拟键盘绝不停在按下态）、槽位归还。
    using (var slot5 = new SemaphoreSlim(1, 1))
    using (var io5 = new ScriptedStream(tap)) {
        var calls = new List<bool>();
        var failureOutcome = await ActionInjection.ServeAsync(io5, slot5,
            (_, release) => { calls.Add(release); if (!release) throw new InvalidOperationException("boom"); },
            CancellationToken.None, _ => { });
        if (failureOutcome != "upstream" || io5.Replies != "E" || slot5.CurrentCount != 1)
            throw new Exception($"inject failure path ack/slot wrong: {failureOutcome} {io5.Replies}");
        if (calls.Count < 2 || calls[0] || !calls[1])
            throw new Exception("inject failure path did not release the key");
    }

    // 按住（D）/ 保活（K）/ 按住期间的 T（读完负载回 B，不打断按住）/ 释放（U）。
    {
        var hDown = "D" + "	" + "" + "";
        using var hSlot = new SemaphoreSlim(1, 1);
        using var hIo = new ScriptedStream(hDown + "K" + tap + "U");
        var hEvents = new List<string>();
        var hOutcome = await ActionInjection.ServeAsync(hIo, hSlot,
            (request, release) => hEvents.Add(release
                ? "up"
                : $"down:mods=0x{request.Modifiers:X2}:usages={string.Join("+", request.Usages.Select(u => u.ToString("X2")))}:hold={request.HoldMs}"),
            CancellationToken.None, _ => { });
        if (hOutcome != "upstream" || hIo.Replies != "KKBK" || hSlot.CurrentCount != 1)
            throw new Exception($"inject hold outcome: {hOutcome} replies={hIo.Replies}");
        if (string.Join(",", hEvents) != "down:mods=0x09:usages=17:hold=0,up")
            throw new Exception("inject hold events: " + string.Join(",", hEvents));
    }

    // 按住期间断链：finally 必须释放并归还槽位。
    {
        var hDown = "D" + "	" + "" + "";
        using var hSlot = new SemaphoreSlim(1, 1);
        using var hIo = new ScriptedStream(hDown);
        var hEvents = new List<bool>();
        var hOutcome = await ActionInjection.ServeAsync(hIo, hSlot,
            (_, release) => hEvents.Add(release), CancellationToken.None, _ => { });
        if (hOutcome != "upstream" || hIo.Replies != "K" || hSlot.CurrentCount != 1)
            throw new Exception($"inject hold eof: {hOutcome} replies={hIo.Replies}");
        if (!hEvents.SequenceEqual([false, true]))
            throw new Exception("inject hold eof did not release");
    }

    // 槽位被占：按住回 busy（B）且不提交；空闲时的 K/U 幂等回 K。
    using (var hBusy = new SemaphoreSlim(0, 1))
    using (var hIo2 = new ScriptedStream("D" + "	" + "" + "")) {
        var hTouched = false;
        await ActionInjection.ServeAsync(hIo2, hBusy, (_, _) => hTouched = true,
            CancellationToken.None, _ => { });
        if (hIo2.Replies != "B" || hTouched)
            throw new Exception("inject hold busy: " + hIo2.Replies);
    }
    using (var hSlot2 = new SemaphoreSlim(1, 1))
    using (var hIo3 = new ScriptedStream("UK")) {
        var hEvents = new List<bool>();
        await ActionInjection.ServeAsync(hIo3, hSlot2, (_, release) => hEvents.Add(release),
            CancellationToken.None, _ => { });
        if (hIo3.Replies != "KK" || hEvents.Count != 0 || hSlot2.CurrentCount != 1)
            throw new Exception("idle keepalive/release not idempotent: " + hIo3.Replies);
    }

    // 按住期间再发 D：协议违规回 E 并断开，已按住的键必须释放。
    {
        var hDown = "D" + "	" + "" + "";
        using var hSlot3 = new SemaphoreSlim(1, 1);
        using var hIo4 = new ScriptedStream(hDown + hDown);
        var hEvents = new List<bool>();
        var hOutcome = await ActionInjection.ServeAsync(hIo4, hSlot3,
            (_, release) => hEvents.Add(release), CancellationToken.None, _ => { });
        if (hOutcome != "protocol" || hIo4.Replies != "KE" || hSlot3.CurrentCount != 1)
            throw new Exception($"inject hold violation: {hOutcome} replies={hIo4.Replies}");
        if (!hEvents.SequenceEqual([false, true]))
            throw new Exception("inject hold violation did not release");
    }

    // 锁屏中止按住：释放按键并归还槽位，链路继续。
    {
        var hDown = "D" + "	" + "" + "";
        using var hSlot4 = new SemaphoreSlim(1, 1);
        var hGate = new SessionGate();
        var hIo5 = new BlockingStream(hDown);
        var hEvents = new List<string>();
        var hRun = ActionInjection.ServeAsync(hIo5, hSlot4,
            (_, release) => { lock (hEvents) hEvents.Add(release ? "up" : "down"); },
            CancellationToken.None, _ => { }, hGate);
        var hDeadline = DateTime.UtcNow.AddSeconds(5);
        while (true) {
            lock (hEvents) { if (hEvents.Count >= 1) break; }
            if (DateTime.UtcNow > hDeadline) throw new Exception("inject hold gate: never engaged");
            await Task.Delay(20);
        }
        hGate.Abort();
        hDeadline = DateTime.UtcNow.AddSeconds(5);
        while (true) {
            lock (hEvents) { if (hEvents.Count >= 2) break; }
            if (DateTime.UtcNow > hDeadline) throw new Exception("inject hold gate: never released");
            await Task.Delay(20);
        }
        hIo5.Complete();
        await hRun.WaitAsync(TimeSpan.FromSeconds(6));
        string hJoined;
        lock (hEvents) hJoined = string.Join(",", hEvents);
        if (hJoined != "down,up" || hSlot4.CurrentCount != 1 || hIo5.Replies != "KE")
            throw new Exception($"inject hold gate outcome: {hJoined} replies={hIo5.Replies}");
        if (hGate.Token.IsCancellationRequested)
            throw new Exception("inject hold gate was not re-armed");
    }

    // 按住期间叠加点按（M 帧，应用切换器 Alt 按住 + Tab）：合成 → 恢复基和弦，
    // 按住不释放；U 才真正抬起。
    {
        var hDown = "D" + "" + " ";
        var hMerged = "M" + "" + "(" + "" + "+";
        using var hSlot5 = new SemaphoreSlim(1, 1);
        using var hIo6 = new ScriptedStream(hDown + hMerged + "U");
        var hEvents = new List<string>();
        var hOutcome = await ActionInjection.ServeAsync(hIo6, hSlot5,
            (request, release) => hEvents.Add(release
                ? "up"
                : $"down:mods=0x{request.Modifiers:X2}:usages={string.Join("+", request.Usages.Select(u => u.ToString("X2")))}:hold={request.HoldMs}"),
            CancellationToken.None, _ => { });
        if (hOutcome != "upstream" || hIo6.Replies != "KKK" || hSlot5.CurrentCount != 1)
            throw new Exception($"inject merged outcome: {hOutcome} replies={hIo6.Replies}");
        if (string.Join(",", hEvents) != "down:mods=0x04:usages=:hold=0,down:mods=0x06:usages=2B:hold=40,down:mods=0x04:usages=:hold=0,up")
            throw new Exception("inject merged events: " + string.Join(",", hEvents));
    }
    // Ctrl/Shift 按住释放会触发 Windows 输入法切换：先单独提交去掉普通键、
    // 保留修饰键的报告，再清空报告；普通修饰组合不增加额外报告。
    {
        var down = "D" + "\u0003" + "\u0001" + "\u000E";
        using var gSlot = new SemaphoreSlim(1, 1);
        using var gIo = new ScriptedStream(down + "U");
        var gEvents = new List<string>();
        var gOutcome = await ActionInjection.ServeAsync(gIo, gSlot,
            (request, release) => gEvents.Add(release
                ? "up"
                : $"down:mods=0x{request.Modifiers:X2}:usages={string.Join("+", request.Usages.Select(u => u.ToString("X2")))}"),
            CancellationToken.None, _ => { });
        if (gOutcome != "upstream" || gIo.Replies != "KK" || gSlot.CurrentCount != 1)
            throw new Exception($"inject guard hold outcome: {gOutcome} replies={gIo.Replies}");
        if (string.Join(",", gEvents) != "down:mods=0x03:usages=0E,down:mods=0x03:usages=,down:mods=0x03:usages=73,down:mods=0x03:usages=,up")
            throw new Exception("inject guard hold events: " + string.Join(",", gEvents));
    }
    {
        var tapGuard = "T" + "\u0003" + "\u0028" + "\u0001" + "\u0017";
        using var gSlot = new SemaphoreSlim(1, 1);
        using var gIo = new ScriptedStream(tapGuard);
        var gEvents = new List<string>();
        var gOutcome = await ActionInjection.ServeAsync(gIo, gSlot,
            (request, release) => gEvents.Add(release
                ? "up"
                : $"down:mods=0x{request.Modifiers:X2}:usages={string.Join("+", request.Usages.Select(u => u.ToString("X2")))}"),
            CancellationToken.None, _ => { });
        if (gOutcome != "upstream" || gIo.Replies != "K" || gSlot.CurrentCount != 1)
            throw new Exception($"inject guard tap outcome: {gOutcome} replies={gIo.Replies}");
        if (string.Join(",", gEvents) != "down:mods=0x03:usages=17,down:mods=0x03:usages=,down:mods=0x03:usages=73,down:mods=0x03:usages=,up")
            throw new Exception("inject guard tap events: " + string.Join(",", gEvents));
    }
    // Consumer 页分流：音量/静音 usage（≥0xE0）走 SubmitConsumer，其余走键盘页。
    {
        var (k, c) = ActionInjection.PartitionUsages([0x17, 0xCD, 0xB5, 0xB6, 0xE9, 0xEA, 0xE2]);
        if (string.Join(",", k.Select(b => b.ToString("X2"))) != "17" ||
            string.Join(",", c.Select(u => u.ToString("X2"))) != "CD,B5,B6,E9,EA,E2")
            throw new Exception("partition usages failed");
    }
    Console.WriteLine("Action injection protocol tests passed");
}

// Lock/sleep interlock: aborting the SessionGate mid-hold must release the key and free
// the slot, then the SAME link keeps serving the next session (gate re-arms).
{
    using var slot = new SemaphoreSlim(1, 1);
    var gate = new SessionGate();
    var io = new BlockingStream("SDK");
    var events = new List<string>();
    var run = RelaySession.RunAsync(io, slot,
        (_, down) => { lock (events) events.Add(down ? "down" : "up"); },
        relayToken, CancellationToken.None, gate);
    var deadline = DateTime.UtcNow.AddSeconds(5);
    while (true) {
        lock (events) { if (events.Count >= 1) break; }
        if (DateTime.UtcNow > deadline) throw new Exception("gate test: hold did not engage");
        await Task.Delay(20);
    }
    gate.Abort();
    await Task.Delay(150); // let the abort unwind and the gate re-arm
    io.Feed("SDU");
    io.Complete();
    await run.WaitAsync(TimeSpan.FromSeconds(6));
    string joined;
    lock (events) joined = string.Join(",", events);
    if (joined != "down,up,down,up" || slot.CurrentCount != 1)
        throw new Exception("gate abort outcome: " + joined);
    if (!io.Replies.StartsWith(helloPrefix) || !io.Replies.EndsWith("DKDU"))
        throw new Exception("gate abort replies: " + io.Replies);
    Console.WriteLine("Session gate tests passed");
}

// Relay server-direction authentication (2026-12-04): the executor only attaches to a
// relay pipe owned by the installer-pinned executable. Verify the allowlist pins the
// exact path AND hash, and any mismatch/missing config is rejected.
{
    var selfPath = System.Diagnostics.Process.GetCurrentProcess().MainModule!.FileName;
    var selfHash = Convert.ToHexString(
        System.Security.Cryptography.SHA256.HashData(File.ReadAllBytes(selfPath))).ToLowerInvariant();
    var allow = Path.Combine(Path.GetTempPath(), "relay-allow-" + Guid.NewGuid().ToString("N") + ".txt");
    try
    {
        File.WriteAllText(allow, "sha256=" + selfHash + "\npath=" + selfPath + "\n");
        if (!RelayProtocol.VerifyRelayServer(Environment.ProcessId, allow).Ok)
            throw new Exception("auth: pinned server was rejected");
        File.WriteAllText(allow, "sha256=" + new string('0', 64) + "\npath=" + selfPath + "\n");
        var bad = RelayProtocol.VerifyRelayServer(Environment.ProcessId, allow);
        if (bad.Ok || bad.Reason != "hash-mismatch")
            throw new Exception("auth: hash mismatch was not rejected: " + bad.Reason);
        File.WriteAllText(allow, "sha256=" + selfHash + "\npath=" + selfPath + ".other\n");
        var badPath = RelayProtocol.VerifyRelayServer(Environment.ProcessId, allow);
        if (badPath.Ok || badPath.Reason != "path-mismatch")
            throw new Exception("auth: path mismatch was not rejected: " + badPath.Reason);
        File.Delete(allow);
        var missing = RelayProtocol.VerifyRelayServer(Environment.ProcessId, allow);
        if (missing.Ok || !missing.Reason.StartsWith("auth-config:"))
            throw new Exception("auth: missing allowlist was not rejected: " + missing.Reason);
    }
    finally
    {
        if (File.Exists(allow)) File.Delete(allow);
    }
    Console.WriteLine("Relay server auth tests passed");
}

// 设备级提交串行化（2026-12-14 客户现场）：语音按住/松开、动作注入与锁屏
// 恢复补发来自不同线程；并发提交会让 HID 报告交错，极端时以"按下"收尾，
// 留下粘住的 Alt（键盘字母全部变成 Alt 组合）。闸门必须保证提交不重叠。
{
    var gate = new SubmitGate();
    var inside = 0;
    var overlapped = false;
    var workers = Enumerable.Range(0, 8).Select(_ => Task.Run(() =>
    {
        for (var i = 0; i < 100; i++)
        {
            gate.Run(() =>
            {
                inside++;
                if (inside != 1) overlapped = true;
                Thread.Sleep(1);
                inside--;
            });
        }
    })).ToArray();
    await Task.WhenAll(workers);
    if (overlapped) throw new Exception("submit gate: concurrent submits overlapped");
    Console.WriteLine("Submit gate serialization tests passed");
}

// 启动失败诊断（2026-12-19 笔记本客户现场）：service.log 原只有
// `broker=stopped error=Win32Exception hresult=80004005`，Win32Exception 的 HResult
// 固定是 E_FAIL，真实 Win32 错误码丢失。失败行必须带启动阶段与 NativeErrorCode，
// 且不得回显异常 Message（可能含设备路径/身份）。
{
    var win32 = new System.ComponentModel.Win32Exception(5, @"CreateFile('\\?\HID#secret') failed.");
    var stopped = BrokerStartupLog.Stopped("controller", win32);
    var expectedWin32 =
        $"broker=stopped error=Win32Exception hresult={win32.HResult:X8} stage=controller native_error=5";
    if (stopped != expectedWin32)
        throw new Exception($"broker startup log mismatch: {stopped}");
    if (stopped.Contains("CreateFile") || stopped.Contains("HID#secret"))
        throw new Exception($"broker startup log leaked exception message: {stopped}");

    var other = new InvalidOperationException(@"failed on C:\Users\secret\file");
    var stoppedOther = BrokerStartupLog.Stopped("profiles", other);
    var expectedOther =
        $"broker=stopped error=InvalidOperationException hresult={other.HResult:X8} stage=profiles";
    if (stoppedOther != expectedOther)
        throw new Exception($"broker startup log without native code: {stoppedOther}");
    if (stoppedOther.Contains("native_error=") || stoppedOther.Contains("secret"))
        throw new Exception($"broker startup log emitted unexpected detail: {stoppedOther}");

    if (BrokerStartupLog.StageLine("controller") != "broker=stage name=controller")
        throw new Exception("broker stage line mismatch: " + BrokerStartupLog.StageLine("controller"));
    Console.WriteLine("Broker startup logging tests passed");
}

// ETW collector token fallback policy (issue #603): two rapid exits on SYSTEM token flip
// supervision to the user token, two rapid user-token exits flip back, long-lived runs
// reset the streaks, and repeated rapid exits back off up to 60s.
{
    var policy = new EtwTokenPolicy();
    if (!policy.UseSystemToken || policy.ConsecutiveRapidExits != 0 || policy.RetryDelay() != TimeSpan.Zero)
        throw new Exception("etw policy initial state");
    if (policy.ObserveExit(true, 5000) is not null || !policy.UseSystemToken)
        throw new Exception("first rapid system exit must not flip");
    if (policy.RetryDelay() != TimeSpan.FromSeconds(5))
        throw new Exception("etw policy first backoff: " + policy.RetryDelay());
    policy.ObserveAlive(5000);
    if (policy.ConsecutiveRapidExits != 1)
        throw new Exception("alive below observation window reset the streak");
    if (policy.ObserveExit(true, 200) != "system_token_rapid_exit" || policy.UseSystemToken)
        throw new Exception("second rapid system exit must flip to user token");
    if (policy.RetryDelay() != TimeSpan.FromSeconds(10))
        throw new Exception("etw policy second backoff: " + policy.RetryDelay());
    if (policy.ObserveExit(false, 300) is not null || policy.UseSystemToken)
        throw new Exception("single rapid user exit must not flip");
    if (policy.RetryDelay() != TimeSpan.FromSeconds(20))
        throw new Exception("etw policy third backoff: " + policy.RetryDelay());
    if (policy.ObserveExit(false, 300) != "user_token_rapid_exit" || !policy.UseSystemToken)
        throw new Exception("second rapid user exit must flip back to system token");
    if (policy.RetryDelay() != TimeSpan.FromSeconds(40))
        throw new Exception("etw policy fourth backoff: " + policy.RetryDelay());
    if (policy.ObserveExit(true, 100) is not null || policy.RetryDelay() != TimeSpan.FromSeconds(60))
        throw new Exception("etw policy backoff cap");
    if (policy.ObserveExit(true, 100) != "system_token_rapid_exit" || policy.UseSystemToken)
        throw new Exception("etw policy must flip again at the cap");
    if (policy.RetryDelay() != TimeSpan.FromSeconds(60))
        throw new Exception("etw policy capped backoff changed: " + policy.RetryDelay());

    var settled = new EtwTokenPolicy();
    settled.ObserveExit(true, 100);
    settled.ObserveExit(true, 100);
    settled.ObserveAlive(EtwTokenPolicy.RapidExitMs);
    if (settled.UseSystemToken || settled.ConsecutiveRapidExits != 0 || settled.RetryDelay() != TimeSpan.Zero)
        throw new Exception("alive past observation window must clear streaks and keep user token");
    if (settled.ObserveExit(false, 60_000) is not null || settled.UseSystemToken)
        throw new Exception("long-lived user-token exit must reset without flipping back");
    if (settled.ObserveExit(false, 100) is not null)
        throw new Exception("user-token streak must restart after a long-lived run");
    if (settled.ObserveExit(false, 100) != "user_token_rapid_exit" || !settled.UseSystemToken)
        throw new Exception("two rapid user-token exits must flip back after reset");
    Console.WriteLine("Etw token policy tests passed");
}
return 0;

sealed class ScriptedStream(string commands) : MemoryStream(Encoding.ASCII.GetBytes(commands)) {
    readonly MemoryStream replies = new();
    public string Replies => Encoding.ASCII.GetString(replies.ToArray());
    public override ValueTask WriteAsync(ReadOnlyMemory<byte> bytes, CancellationToken token = default)
        => replies.WriteAsync(bytes, token);
}

// Token-aware stream for the lock-abort scenario: initial bytes are readable, then reads
// block until more bytes are fed (or completion / cancellation).
sealed class BlockingStream : Stream {
    readonly Channel<byte> channel = Channel.CreateUnbounded<byte>();
    readonly StringBuilder replies = new();
    public BlockingStream(string initial) { foreach (var b in Encoding.ASCII.GetBytes(initial)) channel.Writer.TryWrite(b); }
    public string Replies => replies.ToString();
    public void Feed(string more) { foreach (var b in Encoding.ASCII.GetBytes(more)) channel.Writer.TryWrite(b); }
    public void Complete() => channel.Writer.TryComplete();
    public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken token = default) {
        try {
            var value = await channel.Reader.ReadAsync(token);
            buffer.Span[0] = value;
            return 1;
        } catch (ChannelClosedException) { return 0; }
    }
    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken token = default) {
        foreach (var b in buffer.Span) replies.Append((char)b);
        return ValueTask.CompletedTask;
    }
    public override bool CanRead => true;
    public override bool CanWrite => true;
    public override bool CanSeek => false;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
    public override void Flush() { }
    public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
}
