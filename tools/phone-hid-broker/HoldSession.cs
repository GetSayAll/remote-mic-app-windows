// The connection is the lease. EOF, cancellation and protocol errors all release it.
// The single-process server mode only ever submits the right Alt (the relay mode is
// the product path and carries the key selector).
internal static class HoldSession
{
    public static async Task RunAsync(Stream pipe, SemaphoreSlim slot, Action<byte, bool> setKey,
        CancellationToken stopping)
    {
        var buffer = new byte[1];
        async Task<int> ReadCommand()
        {
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(stopping);
            deadline.CancelAfter(TimeSpan.FromSeconds(10));
            return await pipe.ReadAsync(buffer, deadline.Token) == 1 ? buffer[0] : -1;
        }

        async Task Acknowledge()
        {
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(stopping);
            deadline.CancelAfter(TimeSpan.FromSeconds(10));
            await pipe.WriteAsync(buffer, deadline.Token);
        }

        if (await ReadCommand() != 'D' || !slot.Wait(0)) return;
        bool held = true;
        try
        {
            setKey(RelayProtocol.KeyRightAlt, true);
            await Acknowledge();
            while (true)
            {
                switch (await ReadCommand())
                {
                    case 'K':
                        await Acknowledge();
                        break;
                    case 'U':
                        setKey(RelayProtocol.KeyRightAlt, false);
                        held = false;
                        slot.Release();
                        await Acknowledge();
                        return;
                    default:
                        return;
                }
            }
        }
        finally
        {
            if (held)
            {
                setKey(RelayProtocol.KeyRightAlt, false);
                slot.Release();
            }
        }
    }
}
