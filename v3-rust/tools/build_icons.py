"""EXE 아이콘과 트레이 아이콘을 그린다. 표준 라이브러리만 쓴다.

모양은 LAN 포트와 링크 LED다. 24px 이하에서는 핀이 뭉개지므로 두 개만 남긴다.

사용법: python3 build_icons.py <출력 폴더>
"""

import struct
import sys
import zlib
from pathlib import Path

INK, PORT = (0x16, 0x19, 0x1B), (0xEC, 0xEF, 0xF0)
LED_ON, LED_OFF = (0x35, 0xD0, 0x7F), (0x7C, 0x86, 0x8B)
PORT_RECTS = [(52, 112, 204, 204), (84, 84, 172, 112), (106, 58, 150, 84)]
PINS = [(80, 164, 92, 204), (108, 164, 120, 204), (136, 164, 148, 204), (164, 164, 176, 204)]
PINS_SMALL = [(92, 156, 112, 204), (144, 156, 164, 204)]


def inside(rects, x, y):
    return any(x0 <= x < x1 and y0 <= y < y1 for x0, y0, x1, y1 in rects)


def sample(x, y, small, led):
    radius, cx, cy = 52, min(max(x, 60), 196), min(max(y, 60), 196)
    if (x - cx) ** 2 + (y - cy) ** 2 > radius**2:
        return None
    if (x - 204) ** 2 + (y - 54) ** 2 <= (28 if small else 20) ** 2:
        return led
    if inside(PORT_RECTS, x, y) and not inside(PINS_SMALL if small else PINS, x, y):
        return PORT
    return INK


def render(size, led):
    grid, small, rows = 8, size <= 24, bytearray()
    step = 256 / size / grid
    for py in range(size):
        rows.append(0)
        for px in range(size):
            hits = [
                c
                for sy in range(grid)
                for sx in range(grid)
                if (c := sample((px * grid + sx + 0.5) * step, (py * grid + sy + 0.5) * step, small, led))
            ]
            count = len(hits) or 1
            rows += bytes(round(sum(c[i] for c in hits) / count) for i in range(3))
            rows.append(round(255 * len(hits) / grid**2))

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")
    )


def ico(images):
    offset, head, body = 6 + 16 * len(images), struct.pack("<HHH", 0, 1, len(images)), b""
    for size, png in images:
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), offset + len(body))
        body += png
    return head + body


if __name__ == "__main__":
    out = Path(sys.argv[1])
    sizes = [16, 20, 24, 32, 40, 48, 64, 256]
    images = [(s, render(s, LED_ON)) for s in sizes]
    (out / "icon.ico").write_bytes(ico(images))
    (out / "icon.png").write_bytes(images[-1][1])
    (out / "tray-up.png").write_bytes(render(32, LED_ON))
    (out / "tray-down.png").write_bytes(render(32, LED_OFF))
    if "--preview" in sys.argv:
        (out / "icon16.png").write_bytes(images[0][1])
