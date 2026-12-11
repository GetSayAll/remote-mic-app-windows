using System.Runtime.InteropServices;

// Console lock detection for the SYSTEM service. Calibrated on this machine:
//   - ETW LocalSessionManager writes NO event 24 for console locks (channel only logs 59);
//   - WTSSessionInfoEx SessionFlags stay 0 in BOTH states (no usable transition).
// Reliable signal: LogonUI.exe appears in the console session exactly while locked
// (measured: locked -> present, unlocked -> absent). Poll 1 s; transitions drive:
//   locked   -> abort the in-flight session (release key, keep service alive)
//   unlocked -> submit a redundant key-up: edges sent while locked go to the secure
//               desktop and are invisible to user-session hooks (Doubao would keep the
//               voice bar stuck), so the release must be re-sent after unlock.
internal sealed class SessionStateWatcher : IDisposable
{
    const uint WTS_CURRENT_SERVER_HANDLE = 0;
    const int WTSSessionInfoEx = 25;

    [DllImport("wtsapi32.dll", SetLastError = true)]
    static extern bool WTSQuerySessionInformationW(IntPtr server, uint sessionId, int infoClass,
        out IntPtr buffer, out int bytesReturned);

    [DllImport("wtsapi32.dll")]
    static extern void WTSFreeMemory(IntPtr memory);

    [DllImport("kernel32.dll")]
    static extern uint WTSGetActiveConsoleSessionId();

    readonly CancellationTokenSource stop = new();
    readonly Task poll;

    public SessionStateWatcher(Action<string> note, Action onLocked, Action onUnlocked)
    {
        poll = Task.Run(async () =>
        {
            bool? locked = null;
            while (!stop.IsCancellationRequested)
            {
                var (ok, current, raw) = QueryLocked();
                if (ok && locked is null)
                {
                    // Baseline reading only: startup must not emit a spurious release.
                    locked = current;
                    note($"session-lock state locked={current} logonui={raw} initial=true");
                }
                else if (ok && current != locked)
                {
                    locked = current;
                    note($"session-lock state locked={current} logonui={raw}");
                    if (current) onLocked();
                    else onUnlocked();
                }
                try { await Task.Delay(TimeSpan.FromSeconds(1), stop.Token); }
                catch (OperationCanceledException) { return; }
            }
        });
    }

    static (bool ok, bool locked, int raw) QueryLocked()
    {
        var console = WTSGetActiveConsoleSessionId();
        if (console == 0xFFFFFFFF)
            return (false, false, 0);
        try
        {
            var present = 0;
            foreach (var process in System.Diagnostics.Process.GetProcessesByName("LogonUI"))
            {
                using (process)
                {
                    if (process.SessionId == (int)console) present++;
                }
            }
            return (true, present > 0, present);
        }
        catch (Exception)
        {
            return (false, false, 0);
        }
    }

    public void Dispose()
    {
        stop.Cancel();
        try { poll.Wait(TimeSpan.FromSeconds(3)); } catch (Exception) { }
        stop.Dispose();
    }
}
