// M2 executor side: frame-aware session loop over the persistent upstream link to the
// medium-integrity holder. Replaces the one-connection-per-hold assumption of
// HoldSession (which stays untouched for the single-process server mode).
internal static class RelaySession
{
    public static async Task RunAsync(Stream stream, SemaphoreSlim slot, Action<bool> setRightAlt,
        byte[] token, CancellationToken stopping)
    {
        var buffer = new byte[1];

        async Task<int> ReadByte(CancellationToken outer)
        {
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(outer);
            deadline.CancelAfter(TimeSpan.FromSeconds(10));
            return await stream.ReadAsync(buffer, deadline.Token) == 1 ? buffer[0] : -1;
        }

        async Task Ack(byte value, CancellationToken outer)
        {
            buffer[0] = value;
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(outer);
            deadline.CancelAfter(TimeSpan.FromSeconds(10));
            await stream.WriteAsync(buffer, deadline.Token);
        }

        // Token handshake: one hello frame, executor -> holder.
        var hello = new byte[1 + RelayProtocol.TokenLength];
        hello[0] = RelayProtocol.TokenHello;
        token.CopyTo(hello, 1);
        using (var deadline = CancellationTokenSource.CreateLinkedTokenSource(stopping))
        {
            deadline.CancelAfter(TimeSpan.FromSeconds(10));
            await stream.WriteAsync(hello, deadline.Token);
        }

        // Hold sub-loop for one framed session. 0 = session finished, keep the link;
        // -1 = upstream closed, stop.
        async Task<int> RunHold()
        {
            if (await ReadByte(stopping) != 'D' || !slot.Wait(0))
                return 0; // defensive: session did not open with D
            var held = true;
            try
            {
                setRightAlt(true);
                await Ack((byte)'D', stopping);
                while (true)
                {
                    int command;
                    try
                    {
                        command = await ReadByte(stopping);
                    }
                    catch (OperationCanceledException) when (!stopping.IsCancellationRequested)
                    {
                        // Lease expired inside a session: release and keep the link.
                        return 0;
                    }
                    switch (command)
                    {
                        case 'K':
                            await Ack((byte)'K', stopping);
                            break;
                        case 'U':
                            setRightAlt(false);
                            held = false;
                            slot.Release();
                            await Ack((byte)'U', stopping);
                            return 0;
                        case RelayProtocol.FrameEnd:
                        case RelayProtocol.FrameAbort:
                        case -1:
                            return command == -1 ? -1 : 0;
                        default:
                            return 0; // protocol violation: release via finally
                    }
                }
            }
            finally
            {
                if (held)
                {
                    setRightAlt(false);
                    slot.Release();
                }
            }
        }

        while (!stopping.IsCancellationRequested)
        {
            int frame;
            try
            {
                frame = await ReadByte(stopping);
            }
            catch (OperationCanceledException) when (!stopping.IsCancellationRequested)
            {
                continue; // idle between sessions
            }
            if (frame == -1)
                return; // upstream closed

            if (frame == RelayProtocol.FrameStart)
            {
                if (await RunHold() < 0)
                    return;
            }
            // END/ABORT (or stray bytes) outside a session are ignored.
        }
    }
}
