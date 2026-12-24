"""Quick raw-write helper: python send.py ADDR CHAR_UUID HEX [HEX ...]"""
import asyncio
import sys
import re
from bleak import BleakClient

ADDR = sys.argv[1]
CHAR = sys.argv[2]
FRAMES = sys.argv[3:]
FULL = lambda u: u if len(u) == 36 else f"0000{u.lower()}-0000-1000-8000-00805f9b34fb"


def parse(h: str) -> bytes:
    h = re.sub(r"[^0-9a-fA-F]", "", h)
    return bytes.fromhex(h)


async def main():
    async with BleakClient(ADDR, timeout=15) as c:
        for f in FRAMES:
            data = parse(f)
            try:
                await c.write_gatt_char(FULL(CHAR), data, response=False)
            except Exception as e:
                print(f"wwo failed ({e}), retry with response")
                await c.write_gatt_char(FULL(CHAR), data, response=True)
            print(f"-> {CHAR} {data.hex(' ')}")
            await asyncio.sleep(0.15)
        await asyncio.sleep(0.4)


asyncio.run(main())
