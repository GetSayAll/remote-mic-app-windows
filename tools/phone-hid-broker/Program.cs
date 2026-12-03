using System.Diagnostics;
using System.IO.Pipes;
using System.Security.Cryptography;
using System.Security.Principal;
using HIDMaestro;
using Microsoft.Win32;

internal static class Program
{
    // Interactive local test only. The operator pins a specific running desktop client.
    static async Task<int> Main(string[] args)
    {
        if (args.Length != 1 || args[0].Length != 64 || !args[0].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("Usage: PhoneHidBroker <trusted SayAll executable SHA256>");
            return 2;
        }

        using var me = WindowsIdentity.GetCurrent();
        if (!new WindowsPrincipal(me).IsInRole(WindowsBuiltInRole.Administrator))
        {
            Console.Error.WriteLine("Start the test broker in an elevated console.");
            return 2;
        }

        Console.WriteLine($"Set SAYALL_TEST_PHONE_HID_PID={Environment.ProcessId} in the standard user console and launch SayAll. Enter its PID:");
        if (!int.TryParse(Console.ReadLine(), out int pid) || pid <= 0) return 2;

        try
        {
            using var client = Process.GetProcessById(pid);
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

            using var context = new HMContext(HMBackend.Usbip);
            if (!context.IsDriverInstalled)
            {
                Console.WriteLine("Install the signed USB/IP host controller? Type INSTALL to continue.");
                if (Console.ReadLine() != "INSTALL") return 2;
                context.InstallDriver();
            }
            context.LoadProfilesFromDirectory(Path.Combine(AppContext.BaseDirectory, "profiles"));
            var profile = context.GetProfile("sayall-phone-voice") ?? throw new InvalidDataException();
            using var keyboard = context.CreateController(profile, "sayall-phone-voice", HMBackend.Usbip);
            // Process-lifetime token, also used by shutdown callbacks until process exit.
            var stopping = new CancellationTokenSource();
            using var slot = new SemaphoreSlim(1, 1);
            void SetKey(bool down)
            {
                try
                {
                    keyboard.SubmitKeyboard(down ? HMKeyModifiers.RightAlt : HMKeyModifiers.None, []);
                    Console.WriteLine(down ? "right_alt=down submitted" : "right_alt=up submitted");
                }
                catch
                {
                    stopping.Cancel();
                    throw;
                }
            }

            var clientUser = BrokerPipe.ClientUser(client);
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
                            if (!client.HasExited && BrokerPipe.IsPeer(pipe, pid))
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

            client.EnableRaisingEvents = true;
            client.Exited += (_, _) => stopping.Cancel();
            if (client.HasExited) return 2;
            Console.CancelKeyPress += (_, e) => { e.Cancel = true; stopping.Cancel(); };
            SystemEvents.SessionSwitch += (_, e) => {
                if (e.Reason is SessionSwitchReason.SessionLock or SessionSwitchReason.SessionLogoff
                    or SessionSwitchReason.ConsoleDisconnect or SessionSwitchReason.RemoteDisconnect) stopping.Cancel();
            };
            SystemEvents.PowerModeChanged += (_, e) => { if (e.Mode == PowerModes.Suspend) stopping.Cancel(); };
            Console.WriteLine("broker=ready");
            try { await Task.WhenAll(Serve(first), Serve(second)); }
            catch (OperationCanceledException) when (stopping.IsCancellationRequested) { }
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"broker=stopped error={error.GetType().Name} hresult={error.HResult:X8}");
            return 1;
        }
    }
}
