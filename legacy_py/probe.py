import asyncio
import sys
from bleak import BleakClient

ADDR = sys.argv[1]
DURATION = float(sys.argv[2]) if len(sys.argv) > 2 else 5.0


async def main():
    def on_notify(sender, data: bytearray):
        print(f"  NOTIFY {sender.uuid}: {data.hex(' ')}  {bytes(data)!r}")

    async with BleakClient(ADDR, timeout=15) as c:
        print(f"== {ADDR} connected={c.is_connected}")
        for svc in c.services:
            print(f"Service {svc.uuid}")
            for ch in svc.characteristics:
                print(f"  char {ch.uuid} {ch.properties}")
                if "read" in ch.properties:
                    try:
                        v = await c.read_gatt_char(ch)
                        print(f"    READ: {v.hex(' ')}  {bytes(v)!r}")
                    except Exception as e:
                        print(f"    READ failed: {e}")
                if "notify" in ch.properties or "indicate" in ch.properties:
                    try:
                        await c.start_notify(ch, on_notify)
                        print("    notify enabled")
                    except Exception as e:
                        print(f"    notify failed: {e}")
        await asyncio.sleep(DURATION)
        print("done")


asyncio.run(main())
