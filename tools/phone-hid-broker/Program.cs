using System.Diagnostics;
using System.IO.Pipes;
using System.Security.Cryptography;
using System.Security.Principal;
using HIDMaestro;
using Microsoft.Win32;

internal static class Program
{
    // Modes:
    //   PhoneHidBroker <trusted SayAll executable SHA256>
    //     Single-process internal test tool (elevated): owns the app pipes and the HID device.
    //   PhoneHidBroker --relay <holderPid> [--token-file <path>]
    //     M2 relay executor (elevated): the medium-integrity holder
    //     (tools/phone-hid-relay-holder) owns the app pipes; this process connects OUT as
    //     a client to the holder's relay pipe, presents the shared session token and
    //     submits HID edges per framed session. See RelayProtocol for the frame layout.
    static async Task<int> Main(string[] args)
    {
        // --service: the executor runs as the NT AUTHORITY\SYSTEM service account, which is
        // not a member of BUILTIN\Administrators; the HID device ACL grants SYSTEM full
        // access on its own. Only meaningful together with --relay.
        // Headless driver modes for the installer: probe or ensure the signed USB/IP host
        // controller without any interactive prompt.
        var driverMode = args.Length == 1 && (args[0] == "--driver-status" || args[0] == "--install-driver");
        var serviceMode = args.Contains("--service");
        var effective = args.Where(a => a != "--service").ToArray();
        var autoHolder = effective.Length >= 2 && effective[0] == "--relay"
            && string.Equals(effective[1], "auto", StringComparison.OrdinalIgnoreCase);
        var relayMode = autoHolder || effective.Length >= 2 && effective[0] == "--relay"
            && int.TryParse(effective[1], out _);
        if (serviceMode && !relayMode)
        {
            Console.Error.WriteLine("--service is only valid with --relay");
            return 2;
        }
        string? tokenFile = null;
        string? logFile = null;
        string? allowFile = null;
        if (relayMode)
        {
            for (var i = 2; i < effective.Length; i += 2)
            {
                if (i + 1 < effective.Length && effective[i] == "--token-file")
                    tokenFile = effective[i + 1];
                else if (i + 1 < effective.Length && effective[i] == "--log-file")
                    logFile = effective[i + 1];
                else if (i + 1 < effective.Length && effective[i] == "--allow-file")
                    allowFile = effective[i + 1];
                else
                {
                    Console.Error.WriteLine("Usage: PhoneHidBroker --relay <holderPid|auto> [--token-file <path>] [--log-file <path>] [--allow-file <path>] [--service]");
                    return 2;
                }
            }
        }
        else if (!driverMode && (effective.Length != 1 || effective[0].Length != 64 || !effective[0].All(Uri.IsHexDigit)))
        {
            Console.Error.WriteLine("Usage: PhoneHidBroker <trusted SayAll executable SHA256>");
            Console.Error.WriteLine("       PhoneHidBroker --driver-status | --install-driver");
            Console.Error.WriteLine("       PhoneHidBroker --relay <holderPid|auto> [--token-file <path>] [--log-file <path>] [--allow-file <path>] [--service]");
            return 2;
        }
        if (!string.IsNullOrEmpty(logFile))
        {
            var writer = new StreamWriter(logFile, append: true) { AutoFlush = true };
            Console.SetOut(writer);
            Console.SetError(writer);
        }

        using var me = WindowsIdentity.GetCurrent();
        if (!serviceMode && !new WindowsPrincipal(me).IsInRole(WindowsBuiltInRole.Administrator))
        {
            Console.Error.WriteLine("Start the test broker in an elevated console.");
            return 2;
        }

        if (driverMode)
        {
            using var driverContext = new HMContext(HMBackend.Usbip);
            var present = driverContext.IsDriverInstalled;
            if (args[0] == "--driver-status")
            {
                Console.WriteLine($"driver={(present ? "present" : "missing")}");
                return present ? 0 : 3;
            }
            if (present)
            {
                Console.WriteLine("driver=present action=skip");
                return 0;
            }
            driverContext.InstallDriver();
            present = driverContext.IsDriverInstalled;
            Console.WriteLine($"driver={(present ? "present" : "missing")} action={(present ? "installed" : "failed")}");
            return present ? 0 : 1;
        }

        var holderPid = relayMode && !autoHolder ? int.Parse(effective[1]) : 0;
        var pid = 0;
        if (!relayMode)
        {
            Console.WriteLine($"Set SAYALL_TEST_PHONE_HID_PID={Environment.ProcessId} in the standard user console and launch SayAll. Enter its PID:");
            if (!int.TryParse(Console.ReadLine(), out pid) || pid <= 0) return 2;
        }

        var stage = "init";
        void EnterStage(string name)
        {
            stage = name;
            Console.WriteLine(BrokerStartupLog.StageLine(name));
        }

        try
        {
            Process? client = null;
            if (!relayMode)
            {
                EnterStage("client");
                client = Process.GetProcessById(pid);
                // Keep a handle to the original process object throughout the approval.
                _ = client.SafeHandle;
                using var self = Process.GetCurrentProcess();
                if (client.SessionId != self.SessionId || client.HasExited) return 2;
                var path = client.MainModule?.FileName ?? throw new InvalidOperationException();
                if (new Uri(path).IsUnc) return 2;
                using var executable = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                if (!Convert.ToHexString(SHA256.HashData(executable)).Equals(args[0], StringComparison.OrdinalIgnoreCase))
                {
                    Console.Error.WriteLine("Client hash mismatch.");
                    return 2;
                }
            }

            EnterStage("context");
            using var context = new HMContext(HMBackend.Usbip);
            if (!context.IsDriverInstalled)
            {
                if (serviceMode)
                {
                    // The service installer ensures the driver before starting; a missing
                    // driver here must stop the service instead of waiting on stdin.
                    Console.Error.WriteLine("driver=missing service=stop error=driver_not_installed");
                    return 2;
                }
                Console.WriteLine("Install the signed USB/IP host controller? Type INSTALL to continue.");
                if (Console.ReadLine() != "INSTALL") return 2;
                context.InstallDriver();
            }
            EnterStage("profiles");
            context.LoadProfilesFromDirectory(Path.Combine(AppContext.BaseDirectory, "profiles"));
            var profile = context.GetProfile("sayall-phone-voice") ?? throw new InvalidDataException();
            EnterStage("controller");
            using var keyboard = context.CreateController(profile, "sayall-phone-voice", HMBackend.Usbip);
            EnterStage("runtime");
            // Process-lifetime token, also used by shutdown callbacks until process exit.
            var stopping = new CancellationTokenSource();
            using var slot = new SemaphoreSlim(1, 1);
            // 2026-12-14：语音按住/松开、动作注入与锁屏恢复补发分布在不同线程上，
            // 并发 SubmitKeyboard 会让 HID 报告交错（极端时以"按下"收尾，键盘字母
            // 全部变成 Alt 组合）。所有提交统一经过串行闸门。
            var submitGate = new SubmitGate();
            void SubmitKeyboardSerialized(HMKeyModifiers modifiers, HMKey[] keys)
            {
                submitGate.Run(() => keyboard.SubmitKeyboard(modifiers, keys));
            }
            // Consumer 页（媒体/音量键）：描述符里声明了 Report ID 2 的
            // Consumer Control 集合；SubmitConsumer 按 HIDMaestro 约定填数组报告。
            void SubmitConsumerSerialized(ushort[] usages)
            {
                submitGate.Run(() => keyboard.SubmitConsumer(usages));
            }
            // Key of the most recent hold; ResumeRelease re-sends the matching key-up
            // after unlock/resume (right Alt default, 'X' selector may switch to left).
            byte lastKey = RelayProtocol.KeyRightAlt;
            void SetKey(byte key, bool down)
            {
                try
                {
                    var modifiers = down
                        ? (key == RelayProtocol.KeyLeftAlt ? HMKeyModifiers.LeftAlt : HMKeyModifiers.RightAlt)
                        : HMKeyModifiers.None;
                    if (down) lastKey = key;
                    SubmitKeyboardSerialized(modifiers, []);
                    var name = key == RelayProtocol.KeyLeftAlt ? "left_alt" : "right_alt";
                    Console.WriteLine(down ? $"{name}=down submitted" : $"{name}=up submitted");
                }
                catch
                {
                    stopping.Cancel();
                    throw;
                }
            }

            Console.CancelKeyPress += (_, e) => { e.Cancel = true; stopping.Cancel(); };
            if (!serviceMode)
            {
                // SystemEvents semantics in session 0 are unreliable (the probe service was
                // stopped by an immediate SessionSwitch on start); the service form will get
                // its lock/sleep handling via a session-aware design in M2 follow-up.
                SystemEvents.SessionSwitch += (_, e) => {
                    if (e.Reason is SessionSwitchReason.SessionLock or SessionSwitchReason.SessionLogoff
                        or SessionSwitchReason.ConsoleDisconnect or SessionSwitchReason.RemoteDisconnect) stopping.Cancel();
                };
                SystemEvents.PowerModeChanged += (_, e) => { if (e.Mode == PowerModes.Suspend) stopping.Cancel(); };
            }

            if (relayMode)
            {
                EnterStage("token");
                var token = RelayProtocol.ReadToken(tokenFile);
                // Service form: console lock / logoff / sleep aborts only the in-flight
                // session (releases the key); the service and the uplink stay alive.
                var gate = serviceMode ? new SessionGate() : null;
                // D2 × UIPI（2026-12-13）：动作注入通道与语音中继并行。应用创建
                // `SayAll.ActionInject.v1.<pid>` 后按 relay.allow 校验属主并反连；
                // 管理员窗口前台的映射动作/语音快捷键经虚拟 HID 提交（不受 UIPI）。
                _ = ActionInjection.RunAsync(
                    (request, release) =>
                    {
                        if (release)
                        {
                            SubmitKeyboardSerialized(HMKeyModifiers.None, []);
                            SubmitConsumerSerialized([]);
                            return;
                        }
                        // usage ≥ 0x80 为 Consumer 页（音量/静音 0xE2/0xE9/0xEA、媒体 0xCD/0xB5/0xB6），
                        // 其余按 Keyboard/Keypad 页处理（与 Rust service_inject 约定一致）。
                        var (keyboardUsages, consumer) =
                            ActionInjection.PartitionUsages(request.Usages);
                        var keys = keyboardUsages
                            .Select(usage => (HMKey)usage)
                            .ToArray();
                        if (consumer.Length > 0)
                        {
                            SubmitConsumerSerialized(consumer);
                        }
                        if (keys.Length > 0 || request.Modifiers != 0)
                        {
                            SubmitKeyboardSerialized((HMKeyModifiers)request.Modifiers, keys);
                        }
                    },
                    slot,
                    token,
                    allowFile,
                    stopping.Token,
                    Console.WriteLine,
                    gate);
                // Break the ACTIVE uplink on console lock so the holder ends the in-flight
                // app session as aborted instead of jamming on a muted executor; the auto
                // loop reconnects right after and the unlock release clears the stuck bar.
                var activeLinkAbort = new CancellationTokenSource?[1];
                void SuspendAbort()
                {
                    // Abort the in-flight session, release the key and break the uplink so
                    // the holder ends the app session as aborted instead of jamming; the
                    // auto loop reconnects after wake/unlock and Release clears the bar.
                    Console.WriteLine("session-lock action=abort");
                    gate!.Abort();
                    try { activeLinkAbort[0]?.Cancel(); } catch (Exception) { }
                }
                void ResumeRelease()
                {
                    // Edges submitted while locked/asleep only reach the secure desktop or a
                    // suspended HID device; re-send a key-up so user-session hooks end the
                    // voice bar right after unlock/resume.
                    Console.WriteLine("session-lock action=release");
                    try { SetKey(lastKey, false); } catch (Exception) { }
                }
                EnterStage("watchers");
                using var lockWatcher = gate is null
                    ? null
                    : new SessionLockWatcher(Console.WriteLine, SuspendAbort, ResumeRelease);
                using var stateWatcher = gate is null
                    ? null
                    : new SessionStateWatcher(Console.WriteLine, SuspendAbort, ResumeRelease);
                if (gate is not null) Console.WriteLine("session-lock watchers=ready");

                EnterStage("relay");
                if (autoHolder)
                {
                    // Discovery reconnect loop: the service stays RUNNING across holder
                    // restarts (install the service once; per session the operator only
                    // starts the medium-integrity holder and the app).
                    var waiting = false;
                    string? lastRejectReason = null;
                    while (!stopping.IsCancellationRequested)
                    {
                        var candidate = RelayProtocol.DiscoverHolderPid();
                        if (candidate > 0)
                        {
                            // Server-direction authentication: only attach to a relay pipe
                            // owned by the installer-pinned executable; otherwise any
                            // same-user medium process could squat the pipe name and drive
                            // the SYSTEM executor's key submission.
                            var (serverOk, serverReason) = RelayProtocol.VerifyRelayServer(candidate, allowFile);
                            if (!serverOk)
                            {
                                if (lastRejectReason != serverReason + ":" + candidate)
                                {
                                    lastRejectReason = serverReason + ":" + candidate;
                                    Console.WriteLine($"relay=server-rejected reason={serverReason} pid={candidate}");
                                }
                                try { await Task.Delay(TimeSpan.FromSeconds(1), stopping.Token); }
                                catch (OperationCanceledException) { break; }
                                continue;
                            }
                            waiting = false;
                            using var linkAbort = new CancellationTokenSource();
                            activeLinkAbort[0] = linkAbort;
                            using var linkStop = CancellationTokenSource.CreateLinkedTokenSource(stopping.Token, linkAbort.Token);
                            try
                            {
                                using var link = BrokerPipe.OpenRelayClient(candidate);
                                Console.WriteLine($"relay-client=ready holder={candidate}");
                                await RelaySession.RunAsync(link, slot, SetKey, token, linkStop.Token, gate);
                                Console.WriteLine("relay=closed");
                            }
                            catch (OperationCanceledException) when (!stopping.IsCancellationRequested)
                            {
                                Console.WriteLine("relay=lock-reconnect");
                            }
                            catch (OperationCanceledException) when (stopping.IsCancellationRequested)
                            {
                                break;
                            }
                            catch (Exception error)
                            {
                                Console.WriteLine($"relay=closed error={error.GetType().Name}");
                            }
                            finally { activeLinkAbort[0] = null; }
                            gate?.ResetIfAborted();
                        }
                        else if (!waiting)
                        {
                            waiting = true;
                            Console.WriteLine("relay=waiting no holder pipe");
                        }
                        try { await Task.Delay(TimeSpan.FromSeconds(1), stopping.Token); }
                        catch (OperationCanceledException) { break; }
                    }
                    Console.WriteLine("relay=stopped");
                    return 0;
                }

                var (fixedOk, fixedReason) = RelayProtocol.VerifyRelayServer(holderPid, allowFile);
                if (!fixedOk)
                {
                    Console.Error.WriteLine($"relay=server-rejected reason={fixedReason} pid={holderPid}");
                    return 1;
                }
                using var uplink = BrokerPipe.OpenRelayClient(holderPid);
                Console.WriteLine($"relay-client=ready holder={holderPid}");
                try
                {
                    await RelaySession.RunAsync(uplink, slot, SetKey, token, stopping.Token, gate);
                    Console.WriteLine("relay=loop-exit");
                }
                catch (IOException)
                {
                    Console.WriteLine("relay=closed");
                }
                catch (OperationCanceledException)
                {
                    Console.WriteLine("relay=stopped");
                }
                return 0;
            }

            EnterStage("serving");
            var clientUser = BrokerPipe.ClientUser(client!);
            using var first = BrokerPipe.Listen(clientUser, first: true);
            using var second = BrokerPipe.Listen(clientUser, first: false);
            async Task Serve(NamedPipeServerStream pipe)
            {
                try
                {
                    while (!stopping.IsCancellationRequested)
                    {
                        await pipe.WaitForConnectionAsync(stopping.Token);
                        try
                        {
                            if (!client!.HasExited && BrokerPipe.IsPeer(pipe, pid))
                                await HoldSession.RunAsync(pipe, slot, SetKey, stopping.Token);
                        }
                        catch (IOException) when (!stopping.IsCancellationRequested) { /* Client disconnected. */ }
                        catch (OperationCanceledException) when (!stopping.IsCancellationRequested)
                        { Console.WriteLine("lease=expired"); }
                        finally { pipe.Disconnect(); }
                    }
                }
                finally { stopping.Cancel(); }
            }

            client!.EnableRaisingEvents = true;
            client.Exited += (_, _) => stopping.Cancel();
            if (client.HasExited) return 2;
            Console.WriteLine("broker=ready");
            try { await Task.WhenAll(Serve(first), Serve(second)); }
            catch (OperationCanceledException) when (stopping.IsCancellationRequested) { }
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(BrokerStartupLog.Stopped(stage, error));
            return 1;
        }
    }
}
