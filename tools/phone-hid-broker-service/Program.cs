using System.Diagnostics;
using System.ServiceProcess;

// M2 service shim: a real SCM-speaking host that runs PhoneHidBroker.exe as its child.
// The broker itself stays a plain console program (the SCM would otherwise kill a
// non-handshaking process about 30 seconds after start).
internal sealed class BrokerService : ServiceBase
{
    Process? child;

    public string[] ServiceArguments { get; set; } = [];

    protected override void OnStart(string[] args)
    {
        var brokerExe = Path.Combine(AppContext.BaseDirectory, "PhoneHidBroker.exe");
        var startInfo = new ProcessStartInfo(brokerExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        foreach (var argument in ServiceArguments) startInfo.ArgumentList.Add(argument);
        child = Process.Start(startInfo)
            ?? throw new InvalidOperationException("failed to start PhoneHidBroker.exe");
        child.Exited += OnChildExited;
        child.EnableRaisingEvents = true;
    }

    void OnChildExited(object? sender, EventArgs args)
    {
        // Stop may wait for Exited callbacks, so it cannot run on the callback thread.
        ThreadPool.QueueUserWorkItem(_ => Stop());
    }

    protected override void OnStop()
    {
        var process = Interlocked.Exchange(ref child, null);
        if (process is null) return;
        process.Exited -= OnChildExited;
        try
        {
            if (!process.HasExited)
            {
                process.Kill(entireProcessTree: true);
                if (!process.WaitForExit(5000)) throw new System.TimeoutException("Broker did not stop");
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
