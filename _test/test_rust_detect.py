"""用合成照片對照 Rust 與 Python 找到的主體圓，也確認結果和真正畫上去的圓相符。"""

import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import pipeline


def photo(size, circle, seed, hand=True, noise=6.0):
    """有明暗變化的球體、深色邊框、旁邊的膚色與有紋理的背景。"""
    width, height = size
    x0, y0, radius = circle
    rng = np.random.default_rng(seed)
    y, x = np.mgrid[0:height, 0:width].astype(np.float32)
    distance = np.hypot(x - x0, y - y0)
    image = np.stack([95 + 40 * np.sin(x / 41 + seed), 90 + 35 * np.cos(y / 37), 85 + 30 * np.sin((x + y) / 53)], -1)
    image[(y // 60 + x // 90) % 5 == 0] += 25
    if hand:
        side = (distance < radius * 1.5) & (x < x0 - radius * 0.2) & (y > y0)
        image[side] = (205, 150, 125)
    ball = 60 + 180 * np.clip(1 - np.hypot(x - x0 + radius * 0.3, y - y0 + radius * 0.35) / (1.3 * radius), 0, 1)
    inside = distance <= radius
    image[inside] = np.stack([ball, ball * 0.97, ball * 1.02], -1)[inside]
    image[(distance > radius) & (distance <= radius * 1.05)] = 25
    return Image.fromarray(np.clip(image + rng.normal(0, noise, image.shape), 0, 255).astype(np.uint8))


def run(binary, *args):
    result = subprocess.run([binary, *args], capture_output=True, encoding="utf-8")
    assert result.returncode == 0, result.stderr
    rows = [line.split("\t") for line in result.stdout.splitlines()]
    return [None if row == ["none"] else (*map(float, row[:4]), row[4]) for row in rows]


def same(got, want, name):
    assert max(abs(a - b) for a, b in zip(got[:3], want[:3])) < 1e-3 * want[2], (name, got, want)
    assert abs(got[3] - want[4]) < 1e-3, (name, got, want)
    assert got[4] == want[3].split("(")[0], (name, got, want)


def main(binary):
    scenes = [((1600, 1200), (820, 560, 300)), ((1200, 1600), (640, 700, 310)), ((900, 900), (430, 470, 215)),
              ((1920, 1080), (900, 520, 280)), ((700, 500), (330, 260, 130)), ((3000, 2000), (1400, 1050, 520))]
    with tempfile.TemporaryDirectory(prefix="mirrorbeat-rust-detect-") as tmp:
        paths = []
        for index, (size, circle) in enumerate(scenes):
            paths.append(Path(tmp) / f"主體 {index}.png")
            photo(size, circle, index, hand=index % 2 == 0).save(paths[-1], compress_level=1)
        blank = Path(tmp) / "空白.png"
        Image.new("RGB", (640, 480), (128, 128, 128)).save(blank)

        images = {path: pipeline.load_bgr(path) for path in [*paths, blank]}
        want, _ = pipeline.detect_set(images.items())
        found = run(binary, "detect", *images)
        assert found[-1] is None and want[blank] is None
        for path, got, (_, circle) in zip(paths, found, scenes):
            same(got, want[path], path.name)
            assert max(abs(a - b) for a, b in zip(got[:3], circle)) < 0.07 * circle[2], (path.name, got, circle)

        # 點選：點在主體裡、沒有預期半徑、點在邊角、點在什麼都沒有的地方。
        for path, (_, (x, y, radius)) in zip(paths, scenes):
            for px, py, hint in ((x + radius * 0.2, y - radius * 0.1, radius * 1.1), (x, y, None), (3, 3, radius)):
                got, = run(binary, "detect-near", path, str(px), str(py), *([str(hint)] if hint else []))
                same(got, pipeline.detect_near(images[path], px, py, hint), (path.name, px, py))
        got, = run(binary, "detect-near", blank, "300", "200", "90")
        assert got == (300, 200, 90, 0.6, "manual"), got
    print("Rust / Python 圓形偵測對照通過")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    name = "mirrorbeat.exe" if sys.platform == "win32" else "mirrorbeat"
    main(Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target" / "release" / name)
