using System.Diagnostics.Eventing.Reader;

// Console lock / logoff / system sleep => abort the in-flight relay session through the
// SessionGate (releases the held key, keeps the service and the uplink alive).
// Session-0 SystemEvents cannot deliver these reliably from a service (a probe service
// was stopped by an immediate spurious SessionSwitch on start), so the service form
// subscribes to the ETW channels directly, which works from the SYSTEM account.
internal sealed class SessionLockWatcher : IDisposable
{
    readonly List<EventLogWatcher> watchers = new();

    public SessionLockWatcher(SessionGate gate, Action<string>? note = null)
    {
        // 24 = session locked, 23 = session logoff (LocalSessionManager/Operational).
        TryWatch("Microsoft-Windows-TerminalServices-LocalSessionManager/Operational",
            "*[System[(EventID=24 or EventID=23)]]", gate, note, "wts-lock");
        // 42 = entering sleep (Kernel-Power).
        TryWatch("System",
            "*[System[Provider[@Name='Microsoft-Windows-Kernel-Power'] and (EventID=42)]]",
            gate, note, "power-sleep");
    }

    void TryWatch(string logName, string query, SessionGate gate, Action<string>? note, string reason)
    {
        try
        {
            var watcher = new EventLogWatcher(new EventLogQuery(logName, PathType.LogName, query));
            watcher.EventRecordWritten += (_, _) =>
            {
                note?.Invoke($"session-lock action=abort reason={reason}");
                gate.Abort();
            };
            watcher.Enabled = true;
            watchers.Add(watcher);
        }
        catch (Exception error)
        {
            note?.Invoke($"session-lock watcher=unavailable reason={reason} error={error.GetType().Name}");
        }
    }

    public void Dispose()
    {
        foreach (var watcher in watchers)
        {
            try { watcher.Enabled = false; } catch (Exception) { }
            watcher.Dispose();
        }
    }
}
