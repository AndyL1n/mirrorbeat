"""逐像素對照 Rust 與 Python（OpenCV）的照片解碼、縮放與對齊。只用合成影像。"""

import struct
import subprocess
import sys
import tempfile
from datetime import datetime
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
    assert difference.max() <= limit and difference.mean() < 0.6, (name, fill, int(difference.max()), float(difference.mean()))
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
            for fill in ("black", "edge", "blur"):
                # OpenCV 的雙線性內插使用定點數，模糊底圖在兩次內插後可差兩階。
                worst = check(f"{name}・{kind}", binary, path, canvas, circle, fill, 2 if fill == "blur" else 1)
                assert "原尺寸" not in name or fill == "blur" or worst == 0, name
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


def check_formats(binary, root):
    """其他既有格式：和 Pillow、libheif、libavif 的解碼結果相同，並套用容器裡的旋轉。"""
    import pillow_heif
    pillow_heif.register_heif_opener()
    noise, smooth = Image.fromarray(pattern(60, 40, "雜訊")), Image.fromarray(pattern(320, 200, "漸層"))
    p3 = display_p3()
    # 轉色會放大解碼器在暗部的一階誤差，所以有損又轉色的檔案容許較大的最大值，平均值另外限制。
    files = {
        "無損.webp": (noise, dict(lossless=True), 0), "有損.webp": (smooth, dict(quality=90), 4),
        "點陣.bmp": (noise, {}, 0), "未壓縮.tif": (noise, {}, 0),
        "LZW.tiff": (noise, dict(compression="tiff_lzw"), 0),
        "轉色.webp": (noise, dict(lossless=True, icc_profile=p3), 1),
        "轉色.tif": (noise, dict(icc_profile=p3), 1),
        "相片.heic": (smooth, dict(quality=90), 1), "相片.heif": (smooth, dict(quality=60, icc_profile=p3), 24),
        "全色度.heic": (smooth, dict(quality=90, chroma=444), 1),
        "奇數尺寸.heic": (smooth.crop((0, 0, 201, 131)), dict(quality=90), 1),
        "灰階.heic": (smooth.convert("L"), dict(quality=90), 1),
        "相片.avif": (smooth, dict(quality=90), 2), "全色度.avif": (smooth, dict(quality=90, subsampling="4:4:4"), 1),
        "奇數尺寸.avif": (smooth.crop((0, 0, 201, 131)), dict(quality=90), 8),
        "轉色.avif": (smooth, dict(quality=90, icc_profile=p3), 24),
        "內容是 PNG.jpg": (noise, dict(format="PNG"), 0),
    }
    for name, (image, options, limit) in files.items():
        path = root / name
        image.save(path, **options)
        size = image.size
        check(name, binary, path, size, (size[0] / 2, size[1] / 2, min(size) * 0.4), "black", limit)
    for orientation in range(1, 9):
        exif = Image.Exif()
        exif[274] = orientation
        path = root / f"方向 {orientation}.avif"
        smooth.save(path, quality=90, exif=exif)
        size = pipeline.load_bgr(path).shape[1::-1]
        check(path.name, binary, path, size, (size[0] / 2, size[1] / 2, min(size) * 0.4), "black", 2)


def photo_info(binary, path):
    result = subprocess.run([binary, "photo-info", path], capture_output=True, encoding="utf-8")
    assert result.returncode == 0, (path.name, result.stderr)
    return result.stdout.strip().split("\t")


def check_capture_time(binary, root):
    """拍攝時間、次秒與備援順序。"""
    image = Image.fromarray(pattern(60, 40, "漸層"))
    original = {36867: "2026:03:04 05:06:07"}
    cases = [("次秒", {**original, 37521: "25"}, None), ("整秒", original, None),
             ("只有修改時間", {}, "2025:01:02 03:04:05"), ("日期無效", {36867: "0000:00:00 00:00:00"}, None),
             ("兩者都有", original, "2025:01:02 03:04:05"), ("沒有資料", {}, None)]
    for name, detail, edited in cases:
        for suffix in ("jpg", "png", "webp", "tif", "heic", "avif"):
            exif = Image.Exif()
            exif.get_ifd(0x8769).update(detail)
            if edited:
                exif[306] = edited
            path = root / f"時間 {name}.{suffix}"
            image.save(path, exif=exif)
            want, source = pipeline.capture_time(path)
            _, got, label = photo_info(binary, path)
            assert label == source, (path.name, label, source)
            assert abs((datetime.fromisoformat(got) - want).total_seconds()) < 1e-3, (path.name, got, want)


def check_untrusted(binary, root):
    """截斷、偽裝與宣告尺寸離譜的檔案要明確拒絕，不能當掉。"""
    image = Image.fromarray(pattern(320, 200, "雜訊"))
    for suffix in ("jpg", "png", "webp", "tif", "heic", "avif", "bmp"):
        whole = root / f"完整.{suffix}"
        image.save(whole)
        data = whole.read_bytes()
        broken = root / f"截斷.{suffix}"
        for size in (0, 3, 12, 40, len(data) // 3):
            broken.write_bytes(data[:size])
            result = subprocess.run([binary, "photo-info", broken], capture_output=True, timeout=30)
            assert result.returncode == 1 and result.stderr, (suffix, size, result)
        rng = np.random.default_rng(1)
        for _ in range(12):                     # 隨機改壞的內容可以讀成功，但不能當掉或卡住
            damaged = bytearray(data)
            for position in rng.integers(0, len(data), 8):
                damaged[position] = rng.integers(0, 256)
            broken.write_bytes(damaged)
            result = subprocess.run([binary, "photo-info", broken], capture_output=True, timeout=30)
            assert result.returncode in (0, 1), (suffix, result.returncode, result.stderr[-300:])
    fake = root / "偽裝.jpg"
    fake.write_bytes(b"GIF89a" + bytes(64))
    assert subprocess.run([binary, "photo-info", fake], capture_output=True).returncode == 1
    huge = bytearray((root / "完整.bmp").read_bytes())
    huge[18:26] = struct.pack("<ii", 60000, 60000)
    fake.write_bytes(huge)
    assert subprocess.run([binary, "photo-info", fake], capture_output=True).returncode == 1


def main(binary):
    with tempfile.TemporaryDirectory(prefix="mirrorbeat-rust-pixels-") as tmp:
        check_geometry(binary, Path(tmp))
        check_decoding(binary, Path(tmp))
        check_formats(binary, Path(tmp))
        check_capture_time(binary, Path(tmp))
        check_untrusted(binary, Path(tmp))
    print("Rust / Python 像素對照通過")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    name = "mirrorbeat.exe" if sys.platform == "win32" else "mirrorbeat"
    main(Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target" / "release" / name)
