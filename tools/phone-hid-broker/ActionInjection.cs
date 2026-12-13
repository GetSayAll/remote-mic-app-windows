using System.IO.Pipes;
using System.Runtime.Versioning;

// D2 × UIPI 动作注入通道（2026-12-13）。
//
// 应用（medium 完整性）创建 `SayAll.ActionInject.v1.<pid>`；本进程（SYSTEM 服务
// 的执行器）发现后按 relay.allow（路径 + SHA-256）校验属主、反连、出示
// `H` + 32 字节 relay.token hello，然后逐条把“按下 → 保持 → 释放”的键盘和弦
// 提交到 HIDMaestro 虚拟键盘。虚拟 HID 走内核 HID 栈，与物理键盘等价：
// 不受 UIPI 限制（管理员窗口前台时 SendInput 会被静默丢弃，见调查文档
// docs/investigations/2026-12-13-d2-uipi-action-injection-service.md）。
//
// 线协议（字节流）：
//   App → 服务：T mods:1 hold_ms:1 count:1 usages[count]:1
//   服务 → App：K（成功）或 E（失败：busy / 协议违规 / 驱动错误）
//
// 与语音 hold 共用 slot：注入期间独占键盘控制器；语音正按住时最多等 400ms，
// 拿不到槽位立即回 E（不排队、不打断语音）。
[SupportedOSPlatform("windows")]
internal static class ActionInjection
{
    public const byte FrameTap = (byte)'T';
    public const byte AckOk = (byte)'K';
    public const byte AckErr = (byte)'E';
    public const int MaxUsages = 6;
    public const byte MaxHoldMs = 200;
    public const byte MinHoldMs = 10;

    /// <summary>一条注入请求：HID 修饰位 + 按住时长 + Keyboard/Keypad usage 列表。</summary>
    public sealed record TapRequest(byte Modifiers, byte HoldMs, byte[] Usages);

    /// <summary>槽位等待上限：与语音 hold 互斥，超时按 busy 拒绝。</summary>
    public static readonly TimeSpan SlotWait = TimeSpan.FromMilliseconds(400);

    /// <summary>
    /// 反连循环：发现应用管道 → 校验属主 → 连接 → 出示 token → 逐条提交。
    /// 链路断开后 1s 重试；外层兜底捕获意外异常（服务子进程内不许静默丢任务）。
    /// </summary>
    public static async Task RunAsync(Action<TapRequest, bool> submit, SemaphoreSlim slot,
        byte[] token, string? allowFile, CancellationToken stopping, Action<string> log)
    {
        try
        {
            var waiting = false;
            string? lastReject = null;
            while (!stopping.IsCancellationRequested)
            {
                var pid = RelayProtocol.DiscoverPipePid(RelayProtocol.ActionInjectPipePrefix);
                if (pid > 0)
                {
                    var (verified, reason) = RelayProtocol.VerifyRelayServer(pid, allowFile);
                    if (!verified)
                    {
                        if (lastReject != reason + ":" + pid)
                        {
                            lastReject = reason + ":" + pid;
                            log($"inject=server-rejected reason={reason} pid={pid}");
                        }
                        try { await Task.Delay(TimeSpan.FromSeconds(1), stopping); }
                        catch (OperationCanceledException) { break; }
                        continue;
                    }
                    waiting = false;
                    try
                    {
                        using var link = BrokerPipe.OpenActionInjectClient(pid);
                        var hello = new byte[1 + RelayProtocol.TokenLength];
                        hello[0] = RelayProtocol.TokenHello;
                        token.CopyTo(hello, 1);
                        using (var deadline = CancellationTokenSource.CreateLinkedTokenSource(stopping))
                        {
                            deadline.CancelAfter(TimeSpan.FromSeconds(10));
                            await link.WriteAsync(hello, deadline.Token);
                        }
                        log($"inject=attached pid={pid}");
                        await ServeAsync(link, slot, submit, stopping, log);
                        log("inject=closed");
                    }
                    catch (OperationCanceledException) when (stopping.IsCancellationRequested)
                    {
                        break;
                    }
                    catch (Exception error)
                    {
                        log($"inject=closed error={error.GetType().Name}");
                    }
                }
                else if (!waiting)
                {
                    waiting = true;
                    log("inject=waiting no app pipe");
                }
                try { await Task.Delay(TimeSpan.FromSeconds(1), stopping); }
                catch (OperationCanceledException) { break; }
            }
            log("inject=stopped");
        }
        catch (OperationCanceledException) when (stopping.IsCancellationRequested)
        {
            log("inject=stopped");
        }
        catch (Exception error)
        {
            log($"inject=fatal error={error.GetType().Name}");
        }
    }

    /// <summary>
    /// 单条链路：读请求、提交、应答。契约与测试共用（ScriptedStream 驱动）。
    /// 返回原因：upstream（对端关闭）/ protocol（违规已回 E 并断开）。
    /// </summary>
    public static async Task<string> ServeAsync(Stream stream, SemaphoreSlim slot,
        Action<TapRequest, bool> submit, CancellationToken stopping, Action<string> log)
    {
        var buffer = new byte[1];
        while (!stopping.IsCancellationRequested)
        {
            int kind;
            try
            {
                kind = await stream.ReadAsync(buffer, stopping) == 1 ? buffer[0] : -1;
            }
            catch (IOException) when (!stopping.IsCancellationRequested)
            {
                return "upstream";
            }
            if (kind == -1) return "upstream";
            if (kind != FrameTap)
            {
                await TryAckAsync(stream, AckErr, stopping);
                log($"inject=protocol-violation kind=0x{kind:X2}");
                return "protocol";
            }

            var header = new byte[3];
            if (!await ReadExactAsync(stream, header, stopping))
                return "upstream";
            var modifiers = header[0];
            var holdMs = header[1];
            var count = header[2];
            if (count > MaxUsages)
            {
                await TryAckAsync(stream, AckErr, stopping);
                log($"inject=protocol-violation reason=usages count={count}");
                return "protocol";
            }
            var usages = new byte[count];
            if (count > 0 && !await ReadExactAsync(stream, usages, stopping))
                return "upstream";
            if (count == 0 && modifiers == 0)
            {
                await TryAckAsync(stream, AckErr, stopping);
                log("inject=protocol-violation reason=empty");
                return "protocol";
            }
            var hold = Math.Clamp(holdMs, MinHoldMs, MaxHoldMs);
            var request = new TapRequest(modifiers, hold, usages);

            if (!slot.Wait(SlotWait))
            {
                await TryAckAsync(stream, AckErr, stopping);
                log($"inject=busy mods=0x{modifiers:X2} count={count}");
                continue;
            }
            var released = false;
            try
            {
                submit(request, false);
                try { await Task.Delay(hold, stopping); }
                finally
                {
                    submit(request, true);
                    released = true;
                }
                await TryAckAsync(stream, AckOk, stopping);
                log($"inject=ok mods=0x{modifiers:X2} count={count} hold_ms={hold}");
            }
            catch (OperationCanceledException)
            {
                return "upstream";
            }
            catch (Exception error)
            {
                await TryAckAsync(stream, AckErr, stopping);
                log($"inject=err reason={error.GetType().Name}");
            }
            finally
            {
                // 提交失败也必须释放：绝不让虚拟键盘停在按下态。
                if (!released)
                {
                    try { submit(request, true); } catch (Exception) { }
                }
                slot.Release();
            }
        }
        return "upstream";
    }

    static async Task<bool> ReadExactAsync(Stream stream, byte[] buffer, CancellationToken stopping)
    {
        var offset = 0;
        while (offset < buffer.Length)
        {
            int read;
            try
            {
                read = await stream.ReadAsync(buffer.AsMemory(offset), stopping);
            }
            catch (IOException) when (!stopping.IsCancellationRequested)
            {
                return false;
            }
            if (read <= 0) return false;
            offset += read;
        }
        return true;
    }

    static async Task TryAckAsync(Stream stream, byte ack, CancellationToken stopping)
    {
        try
        {
            await stream.WriteAsync(new[] { ack }, stopping);
            await stream.FlushAsync(stopping);
        }
        catch (Exception)
        {
            // 对端断开：应答失败不升级为错误，循环下一拍会自然结束。
        }
    }
}
