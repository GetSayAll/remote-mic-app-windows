using System.Diagnostics;
using System.ServiceProcess;

// M2 service shim: a real SCM-speaking host that runs PhoneHidBroker.exe as its child.
// The broker itself stays a plain console program (the SCM would otherwise kill a
// non-handshaking process about 30 seconds after start).
//
// Phase 2 (RC003 ETW, §5.6): with `--etw-child` in the service arguments the shim
// additionally runs `sayall-bth-etw-collector.exe` (SYSTEM): it discovers the app's
// `SayAll.BthPortEtwRelay.v1.<pid>` pipe, verifies the installer-pinned app image and
// forwards the BthPort ETW records. The collector is optional: a missing binary or a
// collector crash must never take the phone voice service down.
internal sealed class BrokerService : ServiceBase
{
    Process? child;
    Process? etwChild;

    public string[] ServiceArguments { get; set; } = [];

    protected override void OnStart(string[] args)
    {
        var arguments = ServiceArguments.ToList();
        var etwRequested = arguments.Remove("--etw-child");
        StartMainChild(arguments);
        if (etwRequested) StartEtwChild(arguments);
    }

    void StartMainChild(List<string> arguments)
    {
        var brokerExe = Path.Combine(AppContext.BaseDirectory, "PhoneHidBroker.exe");
        var startInfo = new ProcessStartInfo(brokerExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        foreach (var argument in arguments) startInfo.ArgumentList.Add(argument);
        child = Process.Start(startInfo)
            ?? throw new InvalidOperationException("failed to start PhoneHidBroker.exe");
        child.Exited += OnMainChildExited;
        child.EnableRaisingEvents = true;
    }

    /// Builds the collector arguments from the paired service flags. The collector
    /// writes its own log (`<log>-etw`) so the two children never interleave.
    static List<string> EtwArguments(List<string> arguments)
    {
        var etw = new List<string>();
        for (var i = 0; i < arguments.Count; i++)
        {
            switch (arguments[i])
            {
                case "--token-file":
                case "--allow-file":
                    if (i + 1 < arguments.Count)
                    {
                        etw.Add(arguments[i]);
                        etw.Add(arguments[++i]);
                    }
                    break;
                case "--log-file":
                    if (i + 1 < arguments.Count)
                    {
                        etw.Add("--log-file");
                        etw.Add(arguments[++i] + "-etw");
                    }
                    break;
            }
        }
        return etw;
    }

    void StartEtwChild(List<string> arguments)
    {
        var collectorExe = Path.Combine(AppContext.BaseDirectory, "sayall-bth-etw-collector.exe");
        if (!File.Exists(collectorExe))
        {
            Console.WriteLine("etw-child=missing (collector binary not staged)");
            return;
        }
        var startInfo = new ProcessStartInfo(collectorExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        foreach (var argument in EtwArguments(arguments)) startInfo.ArgumentList.Add(argument);
        try
        {
            etwChild = Process.Start(startInfo);
            if (etwChild is not null)
            {
                etwChild.Exited += OnEtwChildExited;
                etwChild.EnableRaisingEvents = true;
            }
        }
        catch (Exception error)
        {
            // Never let the optional collector block phone voice.
            Console.WriteLine($"etw-child=start-failed {error.GetType().Name}");
        }
    }

    void OnMainChildExited(object? sender, EventArgs args)
    {
        // Stop may wait for Exited callbacks, so it cannot run on the callback thread.
        ThreadPool.QueueUserWorkItem(_ => Stop());
    }

    void OnEtwChildExited(object? sender, EventArgs args)
    {
        // Optional child: log only; the service (and phone voice) keeps running.
        Console.WriteLine("etw-child=exited");
    }

    protected override void OnStop()
    {
        StopChild(ref etwChild, detach: OnEtwChildExited);
        StopChild(ref child, detach: OnMainChildExited);
    }

    static void StopChild(ref Process? slot, EventHandler detach)
    {
        var process = Interlocked.Exchange(ref slot, null);
        if (process is null) return;
        process.Exited -= detach;
        try
        {
            if (!process.HasExited)
            {
                process.Kill(entireProcessTree: true);
                process.WaitForExit(5000);
            }
        }
        finally { process.Dispose(); }
    }

    static void Main(string[] args)
    {
        var service = new BrokerService { ServiceArguments = args };
        if (!Environment.UserInteractive)
        {
            ServiceBase.Run(service);
            return;
        }
        // Interactive smoke test: behave like the service without the SCM.
        using var stopping = new CancellationTokenSource();
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; stopping.Cancel(); };
        var brokerExe = Path.Combine(AppContext.BaseDirectory, "PhoneHidBroker.exe");
        var startInfo = new ProcessStartInfo(brokerExe)
        {
            UseShellExecute = false,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        foreach (var argument in service.ServiceArguments) startInfo.ArgumentList.Add(argument);
        var child = Process.Start(startInfo) ?? throw new InvalidOperationException();
        child.WaitForExit();
    }
}
