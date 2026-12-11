using System.Diagnostics.Eventing.Reader;

// Console lock / logoff / system sleep => abort the in-flight relay session through the
// SessionGate (releases the held key, keeps the service and the uplink alive).
// Session-0 SystemEvents cannot deliver these reliably from a service (a probe service
// was stopped by an immediate spurious SessionSwitch on start), so the service form
// subscribes to the ETW channels directly, which works from the SYSTEM account.
internal sealed class SessionLockWatcher : IDisposable
{
    readonly List<EventLogWatcher> watchers = new();

    public SessionLockWatcher(Action<string>? note, Action onSuspend, Action onResume)
    {
        // 24 = session locked, 23 = session logoff (LocalSessionManager/Operational);
        // console lock never lands here on this machine (calibrated) but RDP does.
        TryWatch("Microsoft-Windows-TerminalServices-LocalSessionManager/Operational",
            "*[System[(EventID=24 or EventID=23)]]",
            _ => { note?.Invoke("session-lock state suspended reason=wts"); onSuspend(); },
            note, "wts-lock");
        // Sleep/resume (Kernel-Power): 42/107 = S3 style; 506/507 = modern standby
        // (calibrated: this laptop only logs 506/507, never 42/107).
        TryWatch("System",
            "*[System[Provider[@Name='Microsoft-Windows-Kernel-Power'] and (EventID=42 or EventID=107 or EventID=506 or EventID=507)]]",
            record =>
            {
                if (record?.Id is 107 or 507)
                {
                    note?.Invoke($"session-lock state resumed reason=power id={record?.Id}");
                    onResume();
                }
                else
                {
                    note?.Invoke($"session-lock state suspended reason=power id={record?.Id}");
                    onSuspend();
                }
            },
            note, "power");
    }

    void TryWatch(string logName, string query, Action<EventRecord?> handler,
        Action<string>? note, string reason)
    {
        try
        {
            var watcher = new EventLogWatcher(new EventLogQuery(logName, PathType.LogName, query));
            watcher.EventRecordWritten += (_, e) => handler(e.EventRecord);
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
