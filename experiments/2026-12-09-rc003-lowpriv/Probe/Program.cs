using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using HIDMaestro;

/// <summary>
/// Temporary experiment harness (branch exp/rc003-lowpriv-20261209), not part of the product build.
/// Everything here runs against a VIRTUAL keyboard on a CI runner: no real remote, no Bluetooth.
/// </summary>
internal static class Program
{
    private const ushort Vid = 0xFFFF, Pid = 0x0E01;
    private static TextWriter s_log = Console.Out;
    private static string s_outDir = ".";

    private static int Main(string[] args)
    {
        if (args.Length == 0)
        {
            Console.Error.WriteLine("usage: Probe env | etw [--out file] | run --backend umdf2|usbip [--out dir] | hidread --seconds N --out file");
            return 2;
        }
        string Arg(string name, string fallback)
        {
            int i = Array.IndexOf(args, name);
            return i >= 0 && i + 1 < args.Length ? args[i + 1] : fallback;
        }
        try
        {
            switch (args[0])
            {
                case "env":
                    PrintEnvironment(Console.Out);
                    return 0;
                case "etw":
                {
                    using var tee = new Tee(Arg("--out", ""));
                    s_log = tee;
                    return Guarded(() =>
                    {
                        PrintEnvironment(tee);
                        return EtwLatency.Run(tee);
                    });
                }
                case "hidread":
                    return HidReadChild(int.Parse(Arg("--seconds", "5")), Arg("--out", "hidread.txt"));
                case "run":
                {
                    s_outDir = Path.GetFullPath(Arg("--out", "out"));
                    Directory.CreateDirectory(s_outDir);
                    using var tee = new Tee(Path.Combine(s_outDir, "run.log"));
                    s_log = tee;
                    return Guarded(() => Run(Arg("--backend", "umdf2")));
                }
                default:
                    Console.Error.WriteLine("unknown command " + args[0]);
                    return 2;
            }
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("FATAL " + e);
            return 1;
        }
    }

    /// <summary>Runs a phase set and writes any exception to the log while the log file is still open.</summary>
    private static int Guarded(Func<int> body)
    {
        try
        {
            return body();
        }
        catch (Exception e)
        {
            s_log.WriteLine("FATAL " + e);
            s_log.Flush();
            return 1;
        }
    }

    private static void PrintEnvironment(TextWriter log)
    {
        using var identity = WindowsIdentity.GetCurrent();
        bool admin = new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
        Native.ProcessIdToSessionId(Native.GetCurrentProcessId(), out uint session);
        log.WriteLine($"env: os={Environment.OSVersion.VersionString} 64bit={Environment.Is64BitProcess} cpus={Environment.ProcessorCount}");
        log.WriteLine($"env: user_is_admin={admin} is_system={identity.IsSystem} process_session={session} console_session={Native.WTSGetActiveConsoleSessionId()} interactive={Environment.UserInteractive}");
    }

    // ------------------------------------------------------------------ run

    private static HMController? s_keyboard;

    private static void Send(byte usage, bool down)
    {
        Timeline.Add("SEND", $"usage=0x{usage:X2} {(down ? "down" : "up")}");
        try
        {
            if (down) s_keyboard!.SubmitKeyboard(HMKeyModifiers.None, new[] { (HMKey)usage });
            else s_keyboard!.SubmitKeyboard(HMKeyModifiers.None, Array.Empty<HMKey>());
        }
        catch (Exception e)
        {
            Timeline.Add("SENDERR", e.GetType().Name + ": " + e.Message);
        }
    }

    private sealed record TapResult(byte Usage, int LlDown, int LlUp, int RawDownOurs, int RawUpOurs, int RawOther, int RawHid, int HidRead, int SendErrors, long FirstLlUs, long FirstRawUs, long FirstRawHidUs, long FirstHidUs, string Vks);

    private static TapResult Tap(byte usage, int holdMs = 80, int settleMs = 420)
    {
        int mark = Timeline.Mark();
        long start = Timeline.NowUs();
        Send(usage, true);
        Thread.Sleep(holdMs);
        Send(usage, false);
        Thread.Sleep(settleMs);
        var events = Timeline.Since(mark);
        long First(string src) => events.Where(e => e.Src == src).Select(e => e.Us - start).DefaultIfEmpty(-1).First();
        var result = new TapResult(
            usage,
            events.Count(e => e.Src == "LL" && e.Down && e.Ours),
            events.Count(e => e.Src == "LL" && !e.Down && e.Ours),
            events.Count(e => e.Src == "RAWKBD" && e.Down && e.Ours),
            events.Count(e => e.Src == "RAWKBD" && !e.Down && e.Ours),
            events.Count(e => e.Src == "RAWKBD" && !e.Ours),
            events.Count(e => e.Src == "RAWHID"),
            events.Count(e => e.Src == "HIDREAD"),
            events.Count(e => e.Src == "SENDERR"),
            First("LL"), First("RAWKBD"), First("RAWHID"), First("HIDREAD"),
            string.Join(",", events.Where(e => e.Src == "LL").Select(e => $"0x{e.Vk:X2}").Distinct()));
        s_log.WriteLine($"  tap usage=0x{usage:X2}: LL down/up={result.LlDown}/{result.LlUp} vks=[{result.Vks}] RAWKBD(ours) down/up={result.RawDownOurs}/{result.RawUpOurs} RAWKBD(other)={result.RawOther} RAWHID={result.RawHid} HIDREAD={result.HidRead} senderr={result.SendErrors} first_us LL={result.FirstLlUs} RAWKBD={result.FirstRawUs} RAWHID={result.FirstRawHidUs} HIDREAD={result.FirstHidUs}");
        foreach (var e in events.Where(e => e.Src is "RAWHID" or "HIDREAD" or "HIDREADERR" or "RAWERR" or "SENDERR"))
            s_log.WriteLine($"      {e.Us,10} {e.Src} {e.Detail}");
        return result;
    }

    private static void Phase(string title)
    {
        s_log.WriteLine();
        s_log.WriteLine($"===== {title} =====");
        s_log.Flush();
    }

    private static HidInterface? WaitForKeyboardInterface(int timeoutMs)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < timeoutMs)
        {
            var all = HidAccess.Find(Vid, Pid);
            var keyboard = all.FirstOrDefault(i => i.UsagePage == 1 && i.Usage == 6) ?? all.FirstOrDefault();
            if (keyboard != null)
            {
                s_log.WriteLine($"  hid interface found after {sw.ElapsedMilliseconds} ms: usagePage=0x{keyboard.UsagePage:X} usage=0x{keyboard.Usage:X} inputLen={keyboard.InputLength} total_matching={all.Count}");
                return keyboard;
            }
            Thread.Sleep(250);
        }
        return null;
    }

    private static void Inventory(string label, string childId)
    {
        s_log.WriteLine($"  [{label}] child:");
        s_log.WriteLine(Pnp.Describe(childId));
        string? parent = Pnp.Parent(childId);
        if (parent != null)
        {
            s_log.WriteLine($"  [{label}] parent:");
            s_log.WriteLine(Pnp.Describe(parent));
            string? grand = Pnp.Parent(parent);
            if (grand != null) s_log.WriteLine($"  [{label}] grandparent instance = {grand}");
        }
    }

    private static int Tool(string exe, string arguments)
    {
        var sw = Stopwatch.StartNew();
        var (exit, output) = Pnp.Run(exe, arguments);
        s_log.WriteLine($"  {exe} {arguments} -> exit={exit} in {sw.ElapsedMilliseconds} ms");
        foreach (var line in output.Split('\n').Select(l => l.TrimEnd()).Where(l => l.Length > 0).Take(40))
            s_log.WriteLine("      | " + line);
        return exit;
    }

    private static bool Retarget(string hardwareId, string infName)
    {
        string inf = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "INF", infName);
        var sw = Stopwatch.StartNew();
        int ok = Native.UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, hardwareId, inf, Native.INSTALLFLAG_FORCE, out int reboot);
        int error = ok != 0 ? 0 : Marshal.GetLastWin32Error();
        s_log.WriteLine($"  UpdateDriverForPlugAndPlayDevices(hwid={hardwareId}, inf={infName}, FORCE) -> ok={ok != 0} err=0x{error:X8} reboot={reboot} in {sw.ElapsedMilliseconds} ms");
        return ok != 0;
    }

    // ------------------------------------------------- children with other tokens

    private static (bool Ok, string Detail) LaunchRestricted(string commandLine)
    {
        var (ok, detail) = RestrictedLauncher.Launch(commandLine);
        if (ok) return (true, "safer-token " + detail);
        // Fallback: the stock tool that wraps the same Safer API.
        var (exit, output) = Pnp.Run("runas.exe", $"/trustlevel:0x20000 \"{commandLine}\"", 20_000);
        return (exit == 0, $"safer-token failed ({detail}); runas exit={exit} {output}");
    }

    private static (bool Ok, string Detail) LaunchSystem(string commandLine)
    {
        const string task = "SayAllExpHidRead";
        if (commandLine.Length > 250) return (false, "command line too long for schtasks /tr");
        int create = Tool("schtasks.exe", $"/create /tn {task} /tr \"{commandLine}\" /sc once /st 00:00 /ru SYSTEM /f");
        if (create != 0) return (false, "schtasks /create failed");
        int run = Tool("schtasks.exe", $"/run /tn {task}");
        return (run == 0, "scheduled task as SYSTEM");
    }

    /// <summary>Starts `hidread` under another token, sends a few keys once it reports ready, prints what it saw.</summary>
    private static void ChildRead(string label, string tag, Func<string, (bool Ok, string Detail)> launch, byte[] keys)
    {
        string exe = Environment.ProcessPath!;
        string childOut = Path.Combine(s_outDir, tag + ".txt");
        if (exe.Contains(' ') || childOut.Contains(' '))
        {
            s_log.WriteLine($"  [{label}] skipped: paths with spaces are not supported by this harness");
            return;
        }
        var (ok, detail) = launch($"{exe} hidread --seconds 8 --out {childOut}");
        s_log.WriteLine($"  [{label}] launch ok={ok} {detail}");
        if (!ok) return;
        var sw = Stopwatch.StartNew();
        while (!File.Exists(childOut + ".ready") && !File.Exists(childOut) && sw.ElapsedMilliseconds < 25_000) Thread.Sleep(200);
        s_log.WriteLine($"  [{label}] child ready after {sw.ElapsedMilliseconds} ms (ready_file={File.Exists(childOut + ".ready")})");
        Thread.Sleep(300);
        foreach (byte usage in keys) Tap(usage);
        sw.Restart();
        while (!File.Exists(childOut) && sw.ElapsedMilliseconds < 20_000) Thread.Sleep(250);
        Thread.Sleep(300);
        if (File.Exists(childOut))
            foreach (var line in File.ReadAllLines(childOut)) s_log.WriteLine($"      {tag}| {line}");
        else
            s_log.WriteLine($"  RESULT [{label}]: child produced no output file");
    }

    // --------------------------------------------------------------- phases

    private static int Run(string backendName)
    {
        Native.timeBeginPeriod(1);
        HMBackend backend = backendName.Equals("usbip", StringComparison.OrdinalIgnoreCase) ? HMBackend.Usbip : HMBackend.Umdf2;
        Phase($"P0 environment (backend={backend})");
        PrintEnvironment(s_log);

        Phase("P1 create virtual keyboard");
        using var context = new HMContext(backend);
        s_log.WriteLine($"  driver installed before: {context.IsDriverInstalled}");
        var installTimer = Stopwatch.StartNew();
        context.InstallDriver();
        s_log.WriteLine($"  InstallDriver done in {installTimer.ElapsedMilliseconds} ms; installed now: {context.IsDriverInstalled}");
        context.LoadProfilesFromDirectory(Path.Combine(AppContext.BaseDirectory, "profiles"));
        var profile = context.GetProfile("exp-remote-keyboard") ?? throw new InvalidDataException("experiment profile missing");
        using var keyboard = context.CreateController(profile, "exp-remote-keyboard", backend);
        s_keyboard = keyboard;
        s_log.WriteLine("  controller created");

        var itf = WaitForKeyboardInterface(30_000);
        if (itf == null)
        {
            s_log.WriteLine("  RESULT P1: FAILED - no HID interface with the experiment VID/PID appeared");
            return 1;
        }
        string childId = itf.InstanceId;
        string childHwid = Pnp.FirstHardwareId(childId);
        s_log.WriteLine($"  child instance = {childId}");
        s_log.WriteLine($"  child first hwid = {childHwid}");
        s_log.WriteLine($"  interface path = {itf.Path}");
        Inventory("baseline", childId);
        InputTap.DeviceMarker = childId.Replace('\\', '#');

        if (!InputTap.Start(out string tapError))
        {
            // Keep going: HID opens and direct reads do not need the hook or Raw Input.
            s_log.WriteLine("  input tap failed: " + tapError + " (continuing; hook / Raw Input counts will read zero)");
        }
        Thread.Sleep(1500);

        // Usages mirror the RC003 keyboard report: OK / arrows / Home / F5 / Menu plus the three keys Windows drops.
        byte[] ordinary = { 0x28, 0x4F, 0x50, 0x4A, 0x3E, 0x65 };
        byte[] dropped = { 0xF1, 0x80, 0x81 };
        byte[] sample = { 0x28, 0x4F, 0xF1 };

        Phase("P2 baseline: kbdhid bound, hook observes only");
        var baseline = ordinary.Concat(dropped).Select(u => Tap(u)).ToList();
        bool control = baseline.Take(ordinary.Length).All(r => r.LlDown >= 1 && r.RawDownOurs >= 1);
        s_log.WriteLine($"  RESULT P2: control(ordinary keys reach LL hook and Raw Input with device identity)={control}");
        s_log.WriteLine($"  RESULT P2: dropped usages reach LL/Raw = {string.Join(", ", baseline.Skip(ordinary.Length).Select(r => $"0x{r.Usage:X2}:LL{r.LlDown}/RAW{r.RawDownOurs}"))}");
        s_log.WriteLine($"  RESULT P2: hook-before-raw ordering (first LL us <= first RAWKBD us) = {string.Join(", ", baseline.Take(ordinary.Length).Select(r => $"{r.FirstLlUs}<={r.FirstRawUs}:{r.FirstLlUs <= r.FirstRawUs}"))}");

        Phase("P2b baseline: hook swallows");
        InputTap.SwallowEnabled = true;
        var swallowed = new[] { (byte)0x28, (byte)0x4F }.Select(u => Tap(u)).ToList();
        InputTap.SwallowEnabled = false;
        s_log.WriteLine($"  RESULT P2b: swallowed keys seen by hook={swallowed.All(r => r.LlDown >= 1)} and absent from Raw Input={swallowed.All(r => r.RawDownOurs == 0 && r.RawUpOurs == 0)}");

        Phase("P3 baseline: user-mode HID open while kbdhid owns the collection");
        s_log.WriteLine($"  open matrix (elevated admin): {HidAccess.OpenMatrix(itf.Path)}");
        ChildRead("P3 SYSTEM, kbdhid bound", "p3-system", LaunchSystem, sample);

        Phase("P4 disable only the keyboard child devnode");
        Tool("pnputil.exe", $"/disable-device \"{childId}\"");
        Thread.Sleep(2500);
        Inventory("child disabled", childId);
        var disabled = ordinary.Take(3).Select(u => Tap(u)).ToList();
        s_log.WriteLine($"  RESULT P4: keys reaching OS while child disabled = {disabled.Sum(r => r.LlDown + r.RawDownOurs)} (expect 0); send errors = {disabled.Sum(r => r.SendErrors)}");
        s_log.WriteLine($"  hid interfaces present while disabled: {HidAccess.Find(Vid, Pid).Count}");
        Tool("pnputil.exe", $"/enable-device \"{childId}\"");
        Thread.Sleep(3500);
        var reenabled = ordinary.Take(3).Select(u => Tap(u)).ToList();
        s_log.WriteLine($"  RESULT P4: keys back after re-enable = {reenabled.All(r => r.LlDown >= 1 && r.RawDownOurs >= 1)}");

        Phase("P5 retarget the keyboard child to the inbox raw HID driver (input.inf)");
        bool retargeted = Retarget(childHwid, "input.inf");
        Thread.Sleep(3500);
        Inventory("after retarget", childId);
        var rawItf = WaitForKeyboardInterface(15_000);
        if (rawItf == null)
        {
            s_log.WriteLine("  RESULT P5: no HID interface after retarget");
        }
        else
        {
            s_log.WriteLine($"  interface path = {rawItf.Path}");
            s_log.WriteLine($"  open matrix (elevated admin, Raw Input registered for keyboards): {HidAccess.OpenMatrix(rawItf.Path)}");

            Phase("P5a no reader: do retargeted keys still reach the OS / Raw Input?");
            var noReader = ordinary.Concat(dropped).Select(u => Tap(u)).ToList();
            s_log.WriteLine($"  RESULT P5a: retargeted={retargeted} native keys reaching OS = {noReader.Sum(r => r.LlDown + r.RawDownOurs)} (expect 0); Raw Input HID-type messages = {noReader.Sum(r => r.RawHid)}; send errors = {noReader.Sum(r => r.SendErrors)}");

            Phase("P5b elevated reader via CreateFile/ReadFile");
            using (var readerB = HidReader.TryStart(rawItf, out int readErrorB))
            {
                s_log.WriteLine($"  elevated read handle: {(readerB != null ? "ok" : "err" + readErrorB)}");
                var raw = ordinary.Concat(dropped).Select(u => Tap(u)).ToList();
                s_log.WriteLine($"  RESULT P5b: native keys reaching OS = {raw.Sum(r => r.LlDown + r.RawDownOurs)} (expect 0)");
                s_log.WriteLine($"  RESULT P5b: reports read in user mode per tap = {string.Join(", ", raw.Select(r => $"0x{r.Usage:X2}:{r.HidRead}"))} (expect 2 each: press + release)");
                s_log.WriteLine($"  RESULT P5b: Raw Input HID-type messages = {raw.Sum(r => r.RawHid)}; read latency us (send->ReadFile) = {string.Join(",", raw.Select(r => r.FirstHidUs))}");
            }

            Phase("P5c reader with Raw Input registration removed (isolates RIM from hidclass policy)");
            s_log.WriteLine($"  raw input unregistered: {InputTap.SetRawRegistration(false)}");
            Thread.Sleep(500);
            s_log.WriteLine($"  open matrix (elevated admin, no Raw Input registration in this process): {HidAccess.OpenMatrix(rawItf.Path)}");
            using (var readerC = HidReader.TryStart(rawItf, out int readErrorC))
            {
                s_log.WriteLine($"  elevated read handle: {(readerC != null ? "ok" : "err" + readErrorC)}");
                var rawC = sample.Select(u => Tap(u)).ToList();
                s_log.WriteLine($"  RESULT P5c: reports per tap = {string.Join(", ", rawC.Select(r => $"0x{r.Usage:X2}:{r.HidRead}"))}");
            }
            s_log.WriteLine($"  raw input re-registered: {InputTap.SetRawRegistration(true)}");
            Thread.Sleep(500);

            Phase("P5d reduced-privilege child (admin group deny-only, medium integrity)");
            ChildRead("P5d restricted", "p5d-restricted", LaunchRestricted, sample);

            Phase("P5e SYSTEM child");
            ChildRead("P5e SYSTEM", "p5e-system", LaunchSystem, sample);

            Phase("P5f revert to keyboard.inf");
            Retarget(childHwid, "keyboard.inf");
            Thread.Sleep(3500);
            Inventory("after revert", childId);
            var reverted = ordinary.Take(3).Select(u => Tap(u)).ToList();
            s_log.WriteLine($"  RESULT P5f: keys back after revert = {reverted.All(r => r.LlDown >= 1 && r.RawDownOurs >= 1)}");

            Phase("P6 persistence: retarget again, restart the parent device, check binding");
            Retarget(childHwid, "input.inf");
            Thread.Sleep(3000);
            string? parentId = Pnp.Parent(childId);
            if (parentId != null)
            {
                Tool("pnputil.exe", $"/restart-device \"{parentId}\"");
                Thread.Sleep(5000);
                Inventory("after parent restart", childId);
                var again = WaitForKeyboardInterface(10_000);
                if (again != null)
                {
                    s_log.WriteLine($"  open matrix after parent restart: {HidAccess.OpenMatrix(again.Path)}");
                    using var readerP6 = HidReader.TryStart(again, out int readErrorP6);
                    s_log.WriteLine($"  read handle after parent restart: {(readerP6 != null ? "ok" : "err" + readErrorP6)}");
                    var after = sample.Select(u => Tap(u)).ToList();
                    s_log.WriteLine($"  RESULT P6: after parent restart native={after.Sum(r => r.LlDown + r.RawDownOurs)} reports={after.Sum(r => r.HidRead)} senderr={after.Sum(r => r.SendErrors)} (stimulus may be lost if the virtual device link did not survive the restart)");
                }
                else s_log.WriteLine("  RESULT P6: no HID interface after parent restart");
            }
            Retarget(childHwid, "keyboard.inf");
        }

        Phase("P7 timeline dump");
        string timeline = Path.Combine(s_outDir, "timeline.txt");
        File.WriteAllLines(timeline, Timeline.Since(0).Select(e => $"{e.Us,12} {e.Src,-10} {e.Detail}"));
        s_log.WriteLine($"  timeline written: {timeline}");
        Tool("schtasks.exe", "/delete /tn SayAllExpHidRead /f");
        InputTap.Stop();
        s_log.WriteLine("DONE");
        return 0;
    }

    // ------------------------------------------------------------- hidread

    private static int HidReadChild(int seconds, string outFile)
    {
        var lines = new List<string>();
        try
        {
            using var identity = WindowsIdentity.GetCurrent();
            bool admin = new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
            Native.ProcessIdToSessionId(Native.GetCurrentProcessId(), out uint session);
            lines.Add($"identity: admin_enabled={admin} is_system={identity.IsSystem} session={session}");
            var (_, groups) = Pnp.Run("whoami.exe", "/groups /fo csv /nh", 15_000);
            foreach (var line in groups.Split('\n').Where(l => l.Contains("Mandatory Label") || l.Contains("S-1-5-32-544")))
                lines.Add("whoami: " + line.Trim());
            var all = HidAccess.Find(Vid, Pid);
            lines.Add($"matching interfaces: {all.Count}");
            var itf = all.FirstOrDefault(i => i.UsagePage == 1 && i.Usage == 6) ?? all.FirstOrDefault();
            if (itf == null)
            {
                lines.Add("RESULT child: no interface visible");
            }
            else
            {
                lines.Add($"open matrix: {HidAccess.OpenMatrix(itf.Path)}");
                using var reader = HidReader.TryStart(itf, out int error);
                if (reader == null)
                {
                    lines.Add($"RESULT child: read open failed err={error}");
                }
                else
                {
                    File.WriteAllText(outFile + ".ready", "ready");
                    Thread.Sleep(seconds * 1000);
                    lock (reader.Seen)
                    {
                        lines.Add($"RESULT child: reports={reader.Reports} lastError={reader.LastError}");
                        foreach (var report in reader.Seen.Take(20)) lines.Add("  report " + report);
                    }
                }
            }
        }
        catch (Exception e)
        {
            lines.Add("child exception: " + e);
        }
        File.WriteAllLines(outFile, lines);
        return 0;
    }
}

/// <summary>Starts a process with a "normal user" token derived from the current one (admin group deny-only, medium integrity).</summary>
internal static unsafe class RestrictedLauncher
{
    public static (bool Ok, string Detail) Launch(string commandLine)
    {
        const uint SAFER_SCOPEID_USER = 2, SAFER_LEVELID_NORMALUSER = 0x20000, SAFER_LEVEL_OPEN = 1;
        if (Native.SaferCreateLevel(SAFER_SCOPEID_USER, SAFER_LEVELID_NORMALUSER, SAFER_LEVEL_OPEN, out IntPtr level, IntPtr.Zero) == 0)
            return (false, "SaferCreateLevel err=" + Marshal.GetLastWin32Error());
        try
        {
            if (Native.SaferComputeTokenFromLevel(level, IntPtr.Zero, out IntPtr token, 0, IntPtr.Zero) == 0)
                return (false, "SaferComputeTokenFromLevel err=" + Marshal.GetLastWin32Error());
            try
            {
                string note = "";
                if (Native.ConvertStringSidToSidW("S-1-16-8192", out IntPtr mediumSid) != 0)
                {
                    var label = new Native.TOKEN_MANDATORY_LABEL { Sid = mediumSid, Attributes = 0x20 };
                    uint size = (uint)sizeof(Native.TOKEN_MANDATORY_LABEL) + Native.GetLengthSid(mediumSid);
                    if (Native.SetTokenInformation(token, 25, &label, size) == 0) note = $"SetTokenInformation(integrity) err={Marshal.GetLastWin32Error()} ";
                    Native.LocalFree(mediumSid);
                }
                var startup = new Native.STARTUPINFOW { cb = (uint)sizeof(Native.STARTUPINFOW) };
                var mutableCommandLine = new StringBuilder(commandLine);
                const uint CREATE_NO_WINDOW = 0x08000000;
                if (Native.CreateProcessAsUserW(token, null, mutableCommandLine, IntPtr.Zero, IntPtr.Zero, 0, CREATE_NO_WINDOW, IntPtr.Zero, null, ref startup, out var info) == 0)
                    return (false, note + "CreateProcessAsUserW err=" + Marshal.GetLastWin32Error());
                Native.CloseHandle(info.hThread);
                Native.CloseHandle(info.hProcess);
                return (true, note + "pid=" + info.dwProcessId);
            }
            finally { Native.CloseHandle(token); }
        }
        finally { Native.SaferCloseLevel(level); }
    }
}

/// <summary>Writes to the console and to a file.</summary>
internal sealed class Tee : TextWriter
{
    private readonly StreamWriter? _file;
    public Tee(string path) { _file = string.IsNullOrEmpty(path) ? null : new StreamWriter(path, false, new UTF8Encoding(false)) { AutoFlush = true }; }
    public override Encoding Encoding => Encoding.UTF8;
    public override void Write(char value) { Console.Out.Write(value); _file?.Write(value); }
    public override void Write(string? value) { Console.Out.Write(value); _file?.Write(value); }
    public override void WriteLine(string? value) { Console.Out.WriteLine(value); _file?.WriteLine(value); }
    public override void Flush() { Console.Out.Flush(); _file?.Flush(); }
    protected override void Dispose(bool disposing) { if (disposing) _file?.Dispose(); base.Dispose(disposing); }
}
