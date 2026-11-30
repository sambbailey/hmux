#!/usr/bin/env python3
"""Derive the hmux QA icon set (blue bezel) from the dev set (amber bezel).

Pure standard library: reads src-tauri/icons-dev/*.png, turns the amber hues
blue (keeps alpha, shading and everything that is not amber), writes
src-tauri/icons-qa/*.png and builds icon.icns with macOS `iconutil`/`sips`.
Run from anywhere: python3 scripts/make-qa-icons.py
"""
import colorsys
import os
import struct
import subprocess
import sys
import tempfile
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "src-tauri", "icons-dev")
DST = os.path.join(ROOT, "src-tauri", "icons-qa")

AMBER = (15 / 360, 65 / 360)   # hue range recoloured
SHIFT = 175 / 360              # amber (~40deg) -> blue (~215deg)
MIN_SAT = 0.30


def read_png(path):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    pos, idat, ihdr = 8, b"", None
    while pos < len(data):
        n, typ = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        if typ == b"IHDR":
            ihdr = struct.unpack(">IIBBBBB", body)
        elif typ == b"IDAT":
            idat += body
        pos += 12 + n
    w, h, depth, ctype, _, _, interlace = ihdr
    assert depth == 8 and ctype in (2, 6) and interlace == 0, f"unsupported PNG {ihdr}"
    bpp = 4 if ctype == 6 else 3
    raw = zlib.decompress(idat)
    stride = w * bpp
    rows, prev = [], bytearray(stride)
    i = 0
    for _ in range(h):
        f = raw[i]
        line = bytearray(raw[i + 1:i + 1 + stride])
        i += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + ((a + b) >> 1)) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[x] = (line[x] + pr) & 255
        rows.append(line)
        prev = line
    return w, h, bpp, rows


def write_png(path, w, h, bpp, rows):
    raw = b"".join(b"\x00" + bytes(r) for r in rows)
    ctype = 6 if bpp == 4 else 2

    def chunk(t, b):
        return struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b) & 0xFFFFFFFF)

    out = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, ctype, 0, 0, 0))
    out += chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(out)


def recolour(rows, bpp):
    for line in rows:
        for x in range(0, len(line), bpp):
            if bpp == 4 and line[x + 3] == 0:
                continue
            r, g, b = line[x] / 255, line[x + 1] / 255, line[x + 2] / 255
            h, s, v = colorsys.rgb_to_hsv(r, g, b)
            if AMBER[0] <= h <= AMBER[1] and s >= MIN_SAT:
                nr, ng, nb = colorsys.hsv_to_rgb((h + SHIFT) % 1.0, s, v)
                line[x], line[x + 1], line[x + 2] = round(nr * 255), round(ng * 255), round(nb * 255)


def main():
    os.makedirs(DST, exist_ok=True)
    for name in sorted(os.listdir(SRC)):
        if not name.endswith(".png"):
            continue
        w, h, bpp, rows = read_png(os.path.join(SRC, name))
        recolour(rows, bpp)
        write_png(os.path.join(DST, name), w, h, bpp, rows)
        print("wrote", name)
    # icns from the 512px icon via an iconset (sips resizes, iconutil packs)
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "qa.iconset")
        os.makedirs(iconset)
        big = os.path.join(DST, "icon.png")
        for size, name in [(16, "icon_16x16"), (32, "icon_16x16@2x"), (32, "icon_32x32"), (64, "icon_32x32@2x"),
                           (128, "icon_128x128"), (256, "icon_128x128@2x"), (256, "icon_256x256"),
                           (512, "icon_256x256@2x"), (512, "icon_512x512"), (512, "icon_512x512@2x")]:
            subprocess.run(["sips", "-z", str(size), str(size), big, "--out", os.path.join(iconset, name + ".png")],
                           check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(DST, "icon.icns")], check=True)
        print("wrote icon.icns")


if __name__ == "__main__":
    sys.exit(main())
