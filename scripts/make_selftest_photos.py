"""產生自檢用的 HEIC 與 AVIF（assets/selftest.*）：  python scripts/make_selftest_photos.py

程式只有這兩種格式的解碼器，樣本要先做好放進執行檔；其他格式在自檢時當場產生。
內容是四塊純色加上 Display P3 描述檔，和手機照片一樣需要轉色。
改了顏色就要把印出的 sRGB 值寫回 desktop/src/selftest.rs。
"""

import struct
from pathlib import Path

import numpy as np
import pillow_heif
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent

PATCHES = [(200, 100, 80), (90, 170, 100), (70, 90, 180), (210, 180, 150)]


def display_p3():
    """以矩陣與曲線組成的 Display P3 描述檔，和手機照片內嵌的相同原理。"""
    def tag_xyz(values):
        return b"XYZ \0\0\0\0" + b"".join(struct.pack(">i", round(v * 65536)) for v in values)

    curve = b"para\0\0\0\0\0\3\0\0" + b"".join(
        struct.pack(">i", round(v * 65536)) for v in (2.4, 1 / 1.055, 0.055 / 1.055, 1 / 12.92, 0.04045))
    name = "Display P3".encode("utf-16-be")
    text = b"mluc\0\0\0\0" + struct.pack(">II", 1, 12) + b"enUS" + struct.pack(">II", len(name), 28) + name
    tags = {b"desc": text, b"wtpt": tag_xyz((0.9642, 1.0, 0.8249)), b"rXYZ": tag_xyz((0.51512, 0.2412, -0.00105)),
            b"gXYZ": tag_xyz((0.29198, 0.69225, 0.04189)), b"bXYZ": tag_xyz((0.1571, 0.06657, 0.78407)),
            b"rTRC": curve, b"gTRC": curve, b"bTRC": curve}
    table, body, offset = struct.pack(">I", len(tags)), b"", 132 + 12 * len(tags)
    for key, data in tags.items():
        table += key + struct.pack(">II", offset + len(body), len(data))
        body += data + bytes(-len(data) % 4)
    size = 128 + len(table) + len(body)
    head = struct.pack(">I4sI4s4s4s", size, b"\0\0\0\0", 0x04000000, b"mntr", b"RGB ", b"XYZ ")
    head += bytes(12) + b"acsp" + bytes(28) + struct.pack(">iii", 63190, 65536, 54061) + bytes(48)
    return head + table + body


def p3_to_srgb(color):
    """用公式獨立計算，不經過任何色彩管理函式庫。"""
    value = np.asarray(color) / 255
    linear = np.where(value <= 0.04045, value / 12.92, ((value + 0.055) / 1.055) ** 2.4)
    linear = np.array([[1.2249401, -0.2249402, 0.0], [-0.0420570, 1.0420571, 0.0],
                       [-0.0196376, -0.0786361, 1.0982736]]) @ linear
    return 255 * np.where(linear <= 0.0031308, linear * 12.92, 1.055 * linear ** (1 / 2.4) - 0.055)


if __name__ == "__main__":
    pillow_heif.register_heif_opener()
    pixels = np.repeat(np.array(PATCHES, np.uint8), 128, axis=0)
    picture = Image.fromarray(np.repeat(pixels[None], 128, axis=0))
    for suffix in ("heic", "avif"):
        path = ROOT / "assets" / f"selftest.{suffix}"
        picture.save(path, quality=90, icc_profile=display_p3())
        print(path.name, path.stat().st_size, "位元組")
    print("sRGB：", [tuple(p3_to_srgb(color).round().astype(int).tolist()) for color in PATCHES])
