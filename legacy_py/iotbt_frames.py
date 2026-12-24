"""Build SurpLife/Zengge IOTBT transport frames."""
import colorsys


def wrap(payload: bytes, family: int = 0x0B, seq: int = 1) -> bytes:
    n = len(payload)
    return bytes([0x00, seq & 0xFF, 0x80, 0x00, (n >> 8) & 0xFF, n & 0xFF, (n + 1) & 0xFF, family]) + payload


def hs(r, g, b):
    hf, sf, vf = colorsys.rgb_to_hsv(r / 255.0, g / 255.0, b / 255.0)
    h = int(hf * 360 + 0.5) & 0x1FF
    s = max(0, min(100, int(sf * 100 + 0.5)))
    return ((h << 7) | s) >> 8 & 0xFF, ((h << 7) | s) & 0xFF, int(vf * 100 + 0.5)


def power_on(delay=50):
    raw = bytearray([0x3B, 0x23, 0, 0, 0, 0, 0, (delay >> 16) & 0xFF, (delay >> 8) & 0xFF, delay & 0xFF, 0, 0])
    raw.append(sum(raw) & 0xFF)
    return wrap(bytes(raw))


def seg_color(r, g, b, brightness=100, segments=20):
    hi, lo, v = hs(r, g, b)
    raw = bytearray([0xE1, 0x03, 0x00, 0x14, 0x00, 0x00, segments])
    for _ in range(segments):
        raw += bytes([0xA1, hi, lo, max(1, min(100, int(brightness * v / 100 + 0.5)))])
    return wrap(bytes(raw))


def state_query():
    return wrap(bytes([0xEA, 0x81, 0x8A, 0x8B]), family=0x0A)
