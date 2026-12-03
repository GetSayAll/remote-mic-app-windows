using System.Diagnostics;
using System.ServiceProcess;

// M2 service shim: a real SCM-speaking host that runs PhoneHidBroker.exe as its child.
// The broker itself stays a plain console program (the SCM would otherwise kill a
// non-handshaking process about 30 seconds after start).
internal sealed class BrokerService : ServiceBase
{
    Process? child;

    public string ServiceArguments { get; set; } = "";

    protected override void OnStart(string[] args)
    {
        var brokerExe = Path.Combine(AppContext.BaseDirectory, "PhoneHidBroker.exe");
        var startInfo = new ProcessStartInfo(brokerExe)
        {
            Arguments = ServiceArguments,
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        child = Process.Start(startInfo)
            ?? throw new InvalidOperationException("failed to start PhoneHidBroker.exe");
        child.EnableRaisingEvents = true;
        child.Exited += (_, _) => Stop();
    }

    protected override void OnStop()
    {
        try
        {
            if (child is { HasExited: false })
            {
                child.Kill(entireProcessTree: true);
                child.WaitForExit(5000);
            }
        }
        catch (Exception) { }
        child?.Dispose();
        child = null;
    }

    static void Main(string[] args)
    {
        var service = new BrokerService { ServiceArguments = string.Join(' ', args) };
        if (!Environment.UserInteractive)
        {
            ServiceBase.Run(service);
            return;
        }
        // Interactive smoke test: behave like the service without the SCM.
        service.ServiceArguments = string.Join(' ', args);
        using var stopping = new CancellationTokenSource();
        Console.CancelKeyPress += (_, e) => { e.Cancel = true; stopping.Cancel(); };
        var brokerExe = Path.Combine(AppContext.BaseDirectory, "PhoneHidBroker.exe");
        var startInfo = new ProcessStartInfo(brokerExe)
        {
            Arguments = service.ServiceArguments,
            UseShellExecute = false,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        var child = Process.Start(startInfo) ?? throw new InvalidOperationException();
        child.WaitForExit();
    }
}
