// Phase 0 spike probe: connect to the RC003 over BLE, enumerate GATT, and subscribe
// to the vendor ATT attribute (0x0064) that carries the Back / Volume+ / Volume-
// keyboard reports. Running this client also generates the outbound ATT traffic the
// ETW trace needs for ACL-handle binding verification.
//
//   BthPortGattProbe --address C05D39C2D9DB [--seconds 120] [--handle 0064]
//
// Device address comes from the PnP instance id (..._VID&012717_PID&32B8_..._<ADDR>).
using Windows.Devices.Bluetooth;
using Windows.Devices.Bluetooth.GenericAttributeProfile;
using Windows.Storage.Streams;

internal static class Program
{
    static async Task<int> Main(string[] args)
    {
        ulong address = 0;
        var seconds = 120;
        ushort handle = 0x0064;
        for (var i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--address": address = Convert.ToUInt64(args[++i], 16); break;
                case "--seconds": seconds = int.Parse(args[++i]); break;
                case "--handle": handle = Convert.ToUInt16(args[++i], 16); break;
                default:
                    Console.Error.WriteLine("usage: --address <hex> [--seconds N] [--handle 0064]");
                    return 2;
            }
        }
        if (address == 0)
        {
            Console.Error.WriteLine("usage: --address <hex> [--seconds N] [--handle 0064]");
            return 2;
        }

        using var device = await BluetoothLEDevice.FromBluetoothAddressAsync(address);
        if (device is null)
        {
            Console.Error.WriteLine("device not found");
            return 1;
        }
        Console.WriteLine($"device=\"{device.Name}\" status={device.ConnectionStatus} addr=0x{address:X12}");
        device.ConnectionStatusChanged += (_, _) =>
            Console.WriteLine($"connection={device.ConnectionStatus}");

        var services = await device.GetGattServicesAsync(BluetoothCacheMode.Uncached);
        Console.WriteLine($"services status={services.Status} count={services.Services.Count}");
        if (services.Status != GattCommunicationStatus.Success) return 3;

        var subscribed = false;
        foreach (var service in services.Services)
        {
            var characteristics = await service.GetCharacteristicsAsync(BluetoothCacheMode.Uncached);
            if (characteristics.Status != GattCommunicationStatus.Success) continue;
            foreach (var characteristic in characteristics.Characteristics)
            {
                Console.WriteLine(
                    $"char svc={service.Uuid} uuid={characteristic.Uuid} " +
                    $"handle=0x{characteristic.AttributeHandle:X4} props={characteristic.CharacteristicProperties}");
                if (characteristic.AttributeHandle != handle) continue;
                var value = characteristic.CharacteristicProperties.HasFlag(GattCharacteristicProperties.Notify)
                    ? GattClientCharacteristicConfigurationDescriptorValue.Notify
                    : GattClientCharacteristicConfigurationDescriptorValue.Indicate;
                var result = await characteristic.WriteClientCharacteristicConfigurationDescriptorWithResultAsync(value);
                Console.WriteLine($"subscribe handle=0x{handle:X4} mode={value} status={result.Status}");
                if (result.Status != GattCommunicationStatus.Success) return 4;
                characteristic.ValueChanged += (_, eventArgs) =>
                {
                    var bytes = new byte[eventArgs.CharacteristicValue.Length];
                    using var reader = DataReader.FromBuffer(eventArgs.CharacteristicValue);
                    reader.ReadBytes(bytes);
                    Console.WriteLine(
                        $"notify {DateTime.Now:HH:mm:ss.fff} len={bytes.Length} hex={Convert.ToHexString(bytes)}");
                };
                subscribed = true;
            }
        }
        if (!subscribed)
        {
            Console.WriteLine($"no characteristic with handle 0x{handle:X4}; staying connected for binding test");
        }
        Console.WriteLine($"subscribed={subscribed}; staying connected {seconds}s (press keys during capture)...");
        await Task.Delay(TimeSpan.FromSeconds(seconds));
        return subscribed ? 0 : 0;
    }
}
