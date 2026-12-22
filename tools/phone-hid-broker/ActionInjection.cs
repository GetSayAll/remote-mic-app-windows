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
//   App → 服务：T mods:1 hold_ms:1 count:1 usages[count]:1   （点按）
//               D mods:1 count:1 usages[count]:1             （按住，直到 U）
//               M mods:1 hold_ms:1 count:1 usages[count]:1   （按住期间叠加点按）
//               K                                            （按住保活）
//               U                                            （释放按住）
//   服务 → App：K（成功）、B（busy：槽位被占用，链路保持）、E（失败/违规，断开）
//
// 与语音 hold 共用 slot：注入期间独占键盘控制器；语音正按住时最多等 400ms，
// 拿不到槽位立即回 B（不排队、不打断语音）。按住期间下一次 D 视为违规并释放；
// T 会被读完负载后回 B（保持按住，不打断语音）。按住空闲读带 10s 上限，客户端
// 每 2s 发 K 保活；断链/取消/锁屏时 finally 必须释放虚拟键盘。
[SupportedOSPlatform("windows")]
internal static class ActionInjection
{
    public const byte FrameTap = (byte)'T';
    public const byte FrameDown = (byte)'D';
    public const byte FrameKeepalive = (byte)'K';
    public const byte FrameUp = (byte)'U';
    /// <summary>按住期间与基和弦合成的点按（应用切换器：Alt 按住 + Tab 点按）。</summary>
    public const byte FrameMergedTap = (byte)'M';
    public const byte AckOk = (byte)'K';
    public const byte AckBusy = (byte)'B';
    public const byte AckErr = (byte)'E';
    public const int MaxUsages = 6;
    /// <summary>usage ≥ 该值为 Consumer 页（音量/静音 0xE9/0xEA/0xE2），其余走键盘页。</summary>
    public const byte ConsumerUsageMin = 0x80;
    public const byte MaxHoldMs = 200;
    public const byte MinHoldMs = 10;
    /// <summary>F24：普通功能键，避免与输入法/应用快捷键冲突。</summary>
    public const byte ImeSwitchGuardUsage = 0x73;
    public const int ImeSwitchGuardGapMs = 80;

    /// <summary>一条注入请求：HID 修饰位 + 按住时长 + Keyboard/Keypad usage 列表。</summary>
    public sealed record TapRequest(byte Modifiers, byte HoldMs, byte[] Usages);

    /// <summary>槽位等待上限：与语音 hold 互斥，超时按 busy 拒绝。</summary>
    public static readonly TimeSpan SlotWait = TimeSpan.FromMilliseconds(400);

    /// <summary>
    /// 反连循环：发现应用管道 → 校验属主 → 连接 → 出示 token → 逐条提交。
    /// 链路断开后 1s 重试；外层兜底捕获意外异常（服务子进程内不许静默丢任务）。
    /// </summary>
    public static async Task RunAsync(Action<TapRequest, bool> submit, SemaphoreSlim slot,
        byte[] token, string? allowFile, CancellationToken stopping, Action<string> log,
        SessionGate? gate = null)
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
                        await ServeAsync(link, slot, submit, stopping, log, gate);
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
        Action<TapRequest, bool> submit, CancellationToken stopping, Action<string> log,
        SessionGate? gate = null)
    {
        var buffer = new byte[1];

        async Task<int> ReadKindAsync(CancellationToken token)
        {
            try
            {
                return await stream.ReadAsync(buffer, token) == 1 ? buffer[0] : -1;
            }
            catch (IOException) when (!stopping.IsCancellationRequested)
            {
                return -1;
            }
        }

        // 按住期间的空闲读取：10s 保活上限 + 跟随锁屏/睡眠取消。
        async Task<(int Kind, bool Cancelled)> ReadHoldKindAsync()
        {
            using var linked = gate is null
                ? CancellationTokenSource.CreateLinkedTokenSource(stopping)
                : CancellationTokenSource.CreateLinkedTokenSource(stopping, gate.Token);
            linked.CancelAfter(TimeSpan.FromSeconds(10));
            try
            {
                return (await ReadKindAsync(linked.Token), false);
            }
            catch (OperationCanceledException) when (!stopping.IsCancellationRequested)
            {
                return (-2, true);
            }
        }

        // 读完当前帧的修饰位/计数/usages；EOF → ("upstream")，违规已回 E → ("protocol")。
        async Task<(TapRequest? Request, string? Failure)> ReadRequestAsync(
            bool withHoldMs, CancellationToken token)
        {
            var headLength = withHoldMs ? 3 : 2;
            var header = new byte[headLength];
            if (!await ReadExactAsync(stream, header, token))
                return (null, "upstream");
            var modifiers = header[0];
            var holdMs = withHoldMs ? header[1] : (byte)0;
            var count = header[headLength - 1];
            if (count > MaxUsages)
            {
                await TryAckAsync(stream, AckErr, token);
                log($"inject=protocol-violation reason=usages count={count}");
                return (null, "protocol");
            }
            var usages = new byte[count];
            if (count > 0 && !await ReadExactAsync(stream, usages, token))
                return (null, "upstream");
            if (count == 0 && modifiers == 0)
            {
                await TryAckAsync(stream, AckErr, token);
                log("inject=protocol-violation reason=empty");
                return (null, "protocol");
            }
            var hold = withHoldMs ? Math.Clamp(holdMs, MinHoldMs, MaxHoldMs) : (byte)0;
            return (new TapRequest(modifiers, hold, usages), null);
        }

        while (!stopping.IsCancellationRequested)
        {
            var kind = await ReadKindAsync(stopping);
            if (kind == -1) return "upstream";

            if (kind == FrameTap)
            {
                var (request, failure) = await ReadRequestAsync(true, stopping);
                if (request is null) return failure!;
                if (!slot.Wait(SlotWait))
                {
                    await TryAckAsync(stream, AckBusy, stopping);
                    log($"inject=busy mods=0x{request.Modifiers:X2} count={request.Usages.Length}");
                    continue;
                }
                var released = false;
                try
                {
                    submit(request, false);
                    try { await Task.Delay(request.HoldMs, stopping); }
                    finally
                    {
                        ReleaseWithImeSwitchGuard(submit, request);
                        released = true;
                    }
                    await TryAckAsync(stream, AckOk, stopping);
                    log($"inject=ok mods=0x{request.Modifiers:X2} count={request.Usages.Length} hold_ms={request.HoldMs}");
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
                continue;
            }

            if (kind == FrameDown)
            {
                var (request, failure) = await ReadRequestAsync(false, stopping);
                if (request is null) return failure!;
                if (!slot.Wait(SlotWait))
                {
                    await TryAckAsync(stream, AckBusy, stopping);
                    log($"inject=busy reason=hold mods=0x{request.Modifiers:X2} count={request.Usages.Length}");
                    continue;
                }
                var released = false;
                var abnormalRelease = false;
                try
                {
                    submit(request, false);
                    await TryAckAsync(stream, AckOk, stopping);
                    log($"inject=hold-down mods=0x{request.Modifiers:X2} count={request.Usages.Length}");
                    while (true)
                    {
                        var (next, readCancelled) = await ReadHoldKindAsync();
                        if (readCancelled)
                        {
                            var isLock = gate is not null && gate.Token.IsCancellationRequested;
                            log(isLock
                                ? "inject=hold-release reason=session_lock"
                                : "inject=hold-release reason=idle_timeout");
                            if (isLock) gate!.ResetIfAborted();
                            await TryAckAsync(stream, AckErr, stopping);
                            abnormalRelease = true;
                            break;
                        }
                        if (next == -1) return "upstream";
                        if (next == FrameUp) break;
                        if (next == FrameKeepalive)
                        {
                            await TryAckAsync(stream, AckOk, stopping);
                            continue;
                        }
                        if (next == FrameTap)
                        {
                            // 语音按住期间映射动作：读完负载回 busy，不打断按住。
                            var (ignored, tapFailure) = await ReadRequestAsync(true, stopping);
                            if (ignored is null) return tapFailure!;
                            await TryAckAsync(stream, AckBusy, stopping);
                            log("inject=busy reason=hold_active");
                            continue;
                        }
                        if (next == FrameMergedTap)
                        {
                            // 按住基和弦期间叠加一次点按（如 Alt 按住 + Tab）：提交
                            // 合并报告 → 保持 tap 时长 → 恢复基和弦报告，按住不释放。
                            var (tap, tapFailure) = await ReadRequestAsync(true, stopping);
                            if (tap is null) return tapFailure!;
                            var combinedCount = request.Usages.Length + tap.Usages.Length;
                            if (combinedCount > MaxUsages)
                            {
                                await TryAckAsync(stream, AckErr, stopping);
                                log($"inject=protocol-violation reason=merged_usages count={combinedCount}");
                                return "protocol";
                            }
                            var combinedModifiers = (byte)(request.Modifiers | tap.Modifiers);
                            var combinedUsages = new byte[combinedCount];
                            request.Usages.CopyTo(combinedUsages, 0);
                            tap.Usages.CopyTo(combinedUsages, request.Usages.Length);
                            var combined = new TapRequest(combinedModifiers, tap.HoldMs, combinedUsages);
                            submit(combined, false);
                            try { await Task.Delay(tap.HoldMs, stopping); }
                            finally { submit(request, false); }
                            await TryAckAsync(stream, AckOk, stopping);
                            log($"inject=merged mods=0x{combinedModifiers:X2} count={combinedCount} hold_ms={tap.HoldMs}");
                            continue;
                        }
                        await TryAckAsync(stream, AckErr, stopping);
                        log($"inject=protocol-violation kind=0x{next:X2}");
                        return "protocol";
                    }
                    if (abnormalRelease)
                    {
                        submit(request, true);
                    }
                    else
                    {
                        ReleaseWithImeSwitchGuard(submit, request);
                    }
                    released = true;
                    slot.Release();
                    if (!abnormalRelease)
                    {
                        await TryAckAsync(stream, AckOk, stopping);
                        log($"inject=hold-up mods=0x{request.Modifiers:X2} count={request.Usages.Length}");
                    }
                }
                catch (OperationCanceledException) when (stopping.IsCancellationRequested)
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
                    if (!released)
                    {
                        try { ReleaseWithImeSwitchGuard(submit, request); } catch (Exception) { }
                        slot.Release();
                    }
                }
                continue;
            }

            // 空闲时的保活/释放帧：锁屏自动释放后客户端仍可能补发，幂等回 K。
            if (kind == FrameKeepalive || kind == FrameUp)
            {
                await TryAckAsync(stream, AckOk, stopping);
                continue;
            }

            await TryAckAsync(stream, AckErr, stopping);
            log($"inject=protocol-violation kind=0x{kind:X2}");
            return "protocol";
        }
        return "upstream";
    }

    /// <summary>Shift + Ctrl/Alt 松开会被 Windows 当成输入法切换热键（如 Ctrl+Shift）。</summary>
    public static bool NeedsImeSwitchGuard(byte modifiers)
    {
        var shift = (modifiers & 0x22) != 0;
        var ctrlOrAlt = (modifiers & 0x55) != 0;
        return shift && ctrlOrAlt;
    }

    /// <summary>
    /// Shift + Ctrl/Alt 组合若含被输入法消费的快捷键（如 Ctrl+Shift+K），系统可能
    /// 只看到修饰键而把释放当成输入法切换。先单独提交去掉普通键、保留修饰键的报告，
    /// 再用按住的修饰键点一次中性键 F24 重置切换序列，最后清空报告；
    /// 守卫失败也必须继续最终释放。
    /// </summary>
    /// <summary>
    /// 按页拆分 usage：≥ <see cref="ConsumerUsageMin"/> 为 Consumer 页（音量/静音/媒体播放键，
    /// 由 HIDMaestro SubmitConsumer 提交），其余为 Keyboard/Keypad 页。
    /// </summary>
    public static (byte[] Keyboard, ushort[] Consumer) PartitionUsages(byte[] usages)
    {
        var keyboard = new List<byte>();
        var consumer = new List<ushort>();
        foreach (var usage in usages)
        {
            if (usage >= ConsumerUsageMin) consumer.Add(usage);
            else keyboard.Add(usage);
        }
        return (keyboard.ToArray(), consumer.ToArray());
    }

    static void ReleaseWithImeSwitchGuard(Action<TapRequest, bool> submit, TapRequest request)
    {
        if (NeedsImeSwitchGuard(request.Modifiers))
        {
            var modsOnly = new TapRequest(request.Modifiers, 0, Array.Empty<byte>());
            var neutral = new TapRequest(request.Modifiers, 0, new[] { ImeSwitchGuardUsage });
            try
            {
                if (request.Usages.Length > 0)
                {
                    submit(modsOnly, false);
                    Thread.Sleep(ImeSwitchGuardGapMs);
                }
                submit(neutral, false);
                Thread.Sleep(ImeSwitchGuardGapMs);
                submit(modsOnly, false);
                Thread.Sleep(ImeSwitchGuardGapMs);
            }
            catch (Exception)
            {
                // 守卫只负责规避输入法切换，失败也必须继续最终释放。
            }
        }
        submit(request, true);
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
