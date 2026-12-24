"""逐像素對照 Rust 與 Python（OpenCV）的照片解碼、縮放與對齊。只用合成影像。"""

import struct
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageCms

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import pipeline

# 整數與浮點運算的進位方式不同，相差一階以內視為相同。
ROUNDING = 1


def pattern(width, height, kind, seed=5):
    if kind == "雜訊":
        return np.random.default_rng(seed).integers(0, 256, (height, width, 3), np.uint8)
    y, x = np.mgrid[0:height, 0:width]
    return np.stack([x * 255 / width, y * 255 / height, 127 + 120 * np.sin(x / 9) * np.cos(y / 7)],
                    -1).astype(np.uint8)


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


def align(binary, path, canvas, circle, fill):
    result = subprocess.run([binary, "align-photo", path, "{}x{}".format(*canvas), *map(str, circle), fill],
                            capture_output=True)
    assert result.returncode == 0, (path.name, result.stderr.decode("utf-8", "replace"))
    return np.frombuffer(result.stdout, np.uint8).reshape(canvas[1], canvas[0], 3)


def check(name, binary, path, canvas, circle, fill, limit=ROUNDING):
    want = pipeline.make_frame(pipeline.load_bgr(path), *circle, *canvas, fill=fill)
    difference = np.abs(align(binary, path, canvas, circle, fill).astype(int) - want)
    assert difference.max() <= limit, (name, fill, int(difference.max()), float(difference.mean()))
    return difference.max()


def check_geometry(binary, root):
    """原尺寸、縮小、放大、超出畫面。主體目標半徑是短邊的 40%，由來源半徑決定倍率。"""
    canvas = (540, 960)
    cases = {
        "原尺寸": ((400, 300), (190.0, 140.0, 216.0)),
        "接近原尺寸": ((400, 300), (190.3, 140.7, 216.1)),
        "一半": ((400, 300), (190.3, 140.7, 432.0)),
        "縮小": ((1200, 900), (600.2, 433.3, 301.7)),
        "大幅縮小": ((1500, 2000), (700.0, 900.5, 1890.0)),
        "放大": ((400, 300), (190.0, 140.0, 120.0)),
        "放大且偏到邊緣": ((400, 300), (20.0, 10.0, 57.3)),
    }
    path = root / "幾何 測試.png"
    for name, (size, circle) in cases.items():
        for kind in ("雜訊", "漸層"):
            Image.fromarray(pattern(*size, kind)).save(path, compress_level=1)
            for fill in ("black", "edge"):
                worst = check(f"{name}・{kind}", binary, path, canvas, circle, fill)
                assert "原尺寸" not in name or worst == 0, name
    # 100% 時主體的像素必須和原圖逐點相同。
    source = pattern(400, 300, "雜訊")
    Image.fromarray(source).save(path)
    frame = align(binary, path, canvas, (200, 150, 216.0), "black")
    assert np.array_equal(frame[330:630, 70:470], source[:, :, ::-1])


def check_decoding(binary, root):
    """EXIF 的八種方向、ICC 轉色、灰階與 JPEG。"""
    pixels = Image.fromarray(pattern(60, 40, "漸層"))
    for orientation in range(1, 9):
        exif = Image.Exif()
        exif[274] = orientation
        for suffix in ("png", "jpg"):
            path = root / f"方向 {orientation}.{suffix}"
            pixels.save(path, exif=exif, quality=95)
            size = (60, 40) if orientation < 5 else (40, 60)
            circle = (size[0] / 2, size[1] / 2, min(size) * 0.4)
            # JPEG 解碼器的反離散餘弦與色度內插各有進位方式，容許少量誤差。
            check(f"方向 {orientation}", binary, path, size, circle, "black", 0 if suffix == "png" else 4)

    p3, srgb = display_p3(), ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
    gray = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
    noise = Image.fromarray(pattern(60, 40, "雜訊"))
    profiles = {"Display P3": (noise, p3, 1), "sRGB": (noise, srgb, 0), "損壞": (noise, p3[:200], 0),
                "不是描述檔": (noise, b"not a profile", 0), "灰階": (noise.convert("L"), None, 0),
                "灰階配彩色描述檔": (noise.convert("L"), gray, 0), "透明": (noise.convert("RGBA"), p3, 1),
                "索引色": (noise.quantize(16), None, 0)}
    for name, (image, profile, limit) in profiles.items():
        path = root / f"{name}.png"
        image.save(path, **({"icc_profile": profile} if profile else {}))
        check(name, binary, path, (60, 40), (30, 20, 16.0), "black", limit)
    # 真的有轉色，不是兩邊都沒做。
    converted = align(binary, root / "Display P3.png", (60, 40), (30, 20, 16.0), "black")
    assert np.abs(converted.astype(int) - np.asarray(noise)[:, :, ::-1]).max() > 10


def main(binary):
    with tempfile.TemporaryDirectory(prefix="mirrorbeat-rust-pixels-") as tmp:
        check_geometry(binary, Path(tmp))
        check_decoding(binary, Path(tmp))
    print("Rust / Python 像素對照通過")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    name = "mirrorbeat.exe" if sys.platform == "win32" else "mirrorbeat"
    main(Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target" / "release" / name)
