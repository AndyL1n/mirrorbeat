"""產生桌面版自檢用的 HEIC 與 AVIF（assets/selftest.*）。

Rust 版只有這兩種格式的解碼器，樣本要先做好放進執行檔；其他格式在自檢時當場產生。
內容是四塊純色加上 Display P3 描述檔，和手機照片一樣需要轉色。
改了顏色就要把印出的 sRGB 值寫回 desktop/src/selftest.rs。
"""

import numpy as np
import pillow_heif
from PIL import Image

from test_rust_pixels import ROOT, display_p3

PATCHES = [(200, 100, 80), (90, 170, 100), (70, 90, 180), (210, 180, 150)]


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
