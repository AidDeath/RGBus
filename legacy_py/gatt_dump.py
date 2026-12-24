import asyncio
import sys
from bleak import BleakClient

ADDR = sys.argv[1]
TIMEOUT = float(sys.argv[2]) if len(sys.argv) > 2 else 15.0


async def main():
    print(f"Connecting to {ADDR} ...")
    async with BleakClient(ADDR, timeout=TIMEOUT) as client:
        print("Connected:", client.is_connected)
        try:
            # try generic device name reads
            for name in ("00002a00-0000-1000-8000-00805f9b34fb",):
                try:
                    v = await client.read_gatt_char(name)
                    print("Device Name:", v)
                except Exception:
                    pass
        except Exception:
            pass
        for svc in client.services:
            print(f"\nService {svc.uuid}  ({svc.description})")
            for ch in svc.characteristics:
                print(f"  Char {ch.uuid}  props={ch.properties}")
                for d in ch.descriptors:
                    print(f"    Desc {d.uuid}  {d.description}")
        print("\nServices discovered.")


asyncio.run(main())
