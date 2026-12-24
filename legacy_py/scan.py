import asyncio
import sys
from bleak import BleakScanner

DURATION = float(sys.argv[1]) if len(sys.argv) > 1 else 12.0


def fmt(b: bytes) -> str:
    return b.hex(" ")


async def main():
    seen = {}

    def cb(dev, adv):
        key = dev.address
        if key not in seen:
            seen[key] = (dev, adv)
            name = adv.local_name or dev.name or ""
            print(f"{dev.address}  rssi={adv.rssi:4d}  name={name!r}")
            if adv.manufacturer_data:
                for cid, data in adv.manufacturer_data.items():
                    print(f"    mfr 0x{cid:04X}: {fmt(data)}")
            if adv.service_data:
                for uuid, data in adv.service_data.items():
                    print(f"    svcdata {uuid}: {fmt(data)}")
            if adv.service_uuids:
                print(f"    uuids: {adv.service_uuids}")

    scanner = BleakScanner(detection_callback=cb)
    await scanner.start()
    await asyncio.sleep(DURATION)
    await scanner.stop()
    print(f"\nTotal: {len(seen)}")


asyncio.run(main())
