// M2 executor side: frame-aware session loop over the persistent upstream link to the
// medium-integrity holder. Replaces the one-connection-per-hold assumption of
// HoldSession (which stays untouched for the single-process server mode).
//
// `gate` (optional) is the console-lock / sleep interlock: cancelling it aborts only the
// in-flight session — RunHold's finally releases the key and frees the slot — and the
// loop stays on the same uplink for the next session after the gate is re-armed.
internal static class RelaySession
{
    public static async Task RunAsync(Stream stream, SemaphoreSlim slot, Action<bool> setRightAlt,
        byte[] token, CancellationToken stopping, SessionGate? gate = null)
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
        async Task<int> RunHold(CancellationToken outer)
        {
            if (await ReadByte(outer) != 'D' || !slot.Wait(0))
                return 0; // defensive: session did not open with D
            var held = true;
            try
            {
                setRightAlt(true);
                await Ack((byte)'D', outer);
                while (true)
                {
                    int command;
                    command = await ReadByte(outer);
                    switch (command)
                    {
                        case 'K':
                            await Ack((byte)'K', outer);
                            break;
                        case 'U':
                            setRightAlt(false);
                            held = false;
                            slot.Release();
                            await Ack((byte)'U', outer);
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
            using var linked = gate is null
                ? CancellationTokenSource.CreateLinkedTokenSource(stopping)
                : CancellationTokenSource.CreateLinkedTokenSource(stopping, gate.Token);
            try
            {
                var frame = await ReadByte(linked.Token);
                if (frame == -1)
                    return; // upstream closed

                if (frame == RelayProtocol.FrameStart)
                {
                    if (await RunHold(linked.Token) < 0)
                        return;
                }
                // END/ABORT (or stray bytes) outside a session are ignored.
            }
            catch (OperationCanceledException) when (!stopping.IsCancellationRequested)
            {
                // Idle read expiry or a lock/sleep abort; RunHold already released the
                // key in its finally. Re-arm the gate and continue on the same link.
                gate?.ResetIfAborted();
            }
        }
    }
}
