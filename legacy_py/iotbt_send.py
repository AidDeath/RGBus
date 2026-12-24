import asyncio
import sys
from bleak import BleakClient
from iotbt_frames import power_on, seg_color, state_query, wrap

ADDR = sys.argv[1]
CMD = sys.argv[2:]


async def main():
    frames = []
    if CMD[0] == "on":
        frames = [power_on()]
    elif CMD[0] == "color":
        r, g, b = map(int, CMD[1:4])
        frames = [power_on(), seg_color(r, g, b)]
    elif CMD[0] == "query":
        frames = [state_query()]
    elif CMD[0] == "raw":
        frames = [bytes.fromhex(x) for x in CMD[1:]]

    async with BleakClient(ADDR, timeout=15) as c:
        def cb(sender, data):
            print("NOTIFY", bytes(data).hex(" "))
        try:
            await c.start_notify("0000ff02-0000-1000-8000-00805f9b34fb", cb)
            await c.start_notify("0000ff22-0000-1000-8000-00805f9b34fb", cb)
        except Exception as e:
            print("notify err", e)
        for f in frames:
            try:
                await c.write_gatt_char("0000ff01-0000-1000-8000-00805f9b34fb", f, response=True)
                print("->", len(f), f[:20].hex(" "))
            except Exception as e:
                print("write err", e)
            await asyncio.sleep(0.4)
        await asyncio.sleep(2)


asyncio.run(main())
