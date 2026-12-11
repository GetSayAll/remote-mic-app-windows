// M2 executor-side interlock: a console lock / logoff / system sleep aborts only the
// in-flight session (the hold is released by RelaySession.RunHold's finally), while the
// uplink to the holder and the hosting service stay alive. The gate is re-armed before
// the next session is accepted, so unlock recovery needs no user action.
internal sealed class SessionGate
{
    readonly object sync = new();
    CancellationTokenSource cts = new();

    public CancellationToken Token
    {
        get { lock (sync) return cts.Token; }
    }

    public void Abort()
    {
        lock (sync)
        {
            if (!cts.IsCancellationRequested) cts.Cancel();
        }
    }

    public void ResetIfAborted()
    {
        lock (sync)
        {
            if (cts.IsCancellationRequested)
            {
                cts.Dispose();
                cts = new CancellationTokenSource();
            }
        }
    }
}
