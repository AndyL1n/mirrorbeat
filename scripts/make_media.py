"""
產生 README 用的圖片與動圖：  python scripts/make_media.py [名稱 …]

照片、音樂和文字全部由程式產生，不使用任何人的素材。畫面則是真正的程式介面：
desktop/src/tests/media.rs 在不顯示的視窗裡用模擬的滑鼠操作，逐格存下來，這裡再加上說明文字、做成動圖。
介面改版後重跑一次就會更新。需要 Rust、FFmpeg，以及 python/requirements.txt 的套件。
"""
import math
import os
import random
import shutil
import subprocess
import sys
import tempfile
import wave
from datetime import datetime, timedelta
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont
from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import (QBrush, QColor, QGuiApplication, QImage, QLinearGradient, QPainter,
                           QPainterPath, QRadialGradient)

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "media"
TMP = Path(tempfile.mkdtemp(prefix="mb_docs_"))
FFMPEG = shutil.which("ffmpeg")
FPS = 12                    # 和 media.rs 的一樣
BAR = 44
BPM = 120.0
app = QGuiApplication(["", "-platform", "offscreen"])


# ---------------------------------------------------------------- 素材

SCENES = [("#2b5876", "#f6b27a", "#33475b"), ("#4aa3df", "#d8f0ff", "#3c7a57"),
          ("#0f2027", "#5b7c99", "#16222a"), ("#ff9a76", "#ffe3b3", "#7a4b5a"),
          ("#7f7fd5", "#f3c4e0", "#4b4a7d"), ("#56ab91", "#e6f7c9", "#2f5d50"),
          ("#f7971e", "#ffe29a", "#8a4b16"), ("#355c7d", "#f67280", "#2d3250")]


def scenery(qp, W, H, colors, rng, kind):
    """幾何圖形組成的假風景：漸層天空、太陽，加上山、樓房或海浪。"""
    top, bottom, dark = map(QColor, colors)
    g = QLinearGradient(0, 0, 0, H * 0.75)
    g.setColorAt(0, top)
    g.setColorAt(1, bottom)
    qp.fillRect(QRectF(0, 0, W, H), g)
    qp.setPen(Qt.PenStyle.NoPen)
    qp.setBrush(QColor(255, 255, 255, 170))
    qp.drawEllipse(QPointF(W * rng.uniform(.15, .85), H * rng.uniform(.12, .3)), W * .07, W * .07)
    for layer in range(3):
        c = QColor(dark).lighter(170 - layer * 35)
        qp.setBrush(c)
        y0 = H * (.52 + layer * .13)
        if kind == 1:                                   # 樓房
            x = 0
            while x < W:
                bw = W * rng.uniform(.07, .14)
                bh = H * rng.uniform(.05, .24)
                qp.setBrush(c)
                qp.drawRect(QRectF(x, y0 - bh, bw + 1, H))
                qp.setBrush(QColor(255, 235, 170, 120))
                for r in range(int(bh / (H * .03))):
                    qp.drawRect(QRectF(x + bw * .25, y0 - bh + (r + .5) * H * .03, bw * .5, H * .01))
                x += bw
        else:                                           # 山或海浪
            path = QPainterPath(QPointF(0, H))
            f, p = rng.uniform(1.5, 3) * (2.5 if kind == 2 else 1), rng.uniform(0, 6)
            amp = H * (.012 if kind == 2 else .07)
            for k in range(81):
                x = k / 80
                path.lineTo(x * W, y0 + amp * (math.sin(f * 6.28 * x + p) + .4 * math.sin(f * 14 * x)))
            path.lineTo(W, H)
            qp.drawPath(path)


def photo(i):
    """一張「手持圓鏡」的示意照片。回傳 (路徑, 圓心 x, 圓心 y, 半徑)。"""
    rng = random.Random(40 + i)
    W, H = [(900, 1200), (1200, 900), (1000, 1250)][i % 3]
    r = min(W, H) * rng.uniform(.17, .30)
    cx, cy = W * rng.uniform(.36, .64), H * rng.uniform(.42, .62)
    img = QImage(W, H, QImage.Format.Format_RGB888)
    qp = QPainter(img)
    qp.setRenderHint(QPainter.RenderHint.Antialiasing)
    scenery(qp, W, H, SCENES[i], rng, i % 3)
    # 鏡子：外框、反射的另一個場景、上方高光
    qp.setPen(Qt.PenStyle.NoPen)
    qp.setBrush(QColor(0, 0, 0, 60))
    qp.drawEllipse(QPointF(cx + r * .06, cy + r * .1), r * 1.06, r * 1.06)
    qp.setBrush(QColor("#1c1c1f"))
    qp.drawEllipse(QPointF(cx, cy), r, r)
    inner = QPainterPath()
    inner.addEllipse(QPointF(cx, cy), r * .95, r * .95)
    qp.save()
    qp.setClipPath(inner)
    qp.translate(cx - r, cy - r)
    scenery(qp, 2 * r, 2 * r, SCENES[(i + 3) % 8], rng, (i + 1) % 3)
    qp.setBrush(QColor("#20242c"))                      # 簡化的人影
    qp.drawEllipse(QPointF(r, r * .95), r * .22, r * .26)
    qp.drawRoundedRect(QRectF(r * .56, r * 1.24, r * .88, r), r * .3, r * .3)
    qp.restore()
    g = QRadialGradient(QPointF(cx - r * .4, cy - r * .45), r * 1.5)
    g.setColorAt(0, QColor(255, 255, 255, 120))
    g.setColorAt(.35, QColor(255, 255, 255, 12))
    g.setColorAt(1, QColor(0, 0, 0, 90))
    qp.fillPath(inner, QBrush(g))
    qp.end()

    arr = np.frombuffer(img.constBits(), np.uint8).reshape(H, img.bytesPerLine())[:, :W * 3]
    ex = Image.Exif()
    when = datetime(2030, 1, 1, 9, 0, 0) + timedelta(minutes=37 * i)
    ex.get_ifd(0x8769)[36867] = when.strftime("%Y:%m:%d %H:%M:%S")
    f = TMP / f"photo_{i + 1:02d}.jpg"
    Image.fromarray(arr.reshape(H, W, 3)).save(f, quality=93, exif=ex)
    return f, cx, cy, r


def song(seconds=24):
    """合成的鼓點與和弦，沒有任何版權素材。"""
    sr = 44100
    t = np.arange(int(sr * seconds)) / sr
    y = .10 * sum(np.sin(2 * np.pi * f * t) for f in (220, 277.2, 329.6)) * (.6 + .4 * np.sin(t * .8))
    for n in range(int(seconds * BPM / 60)):
        s = int(n * 60 / BPM * sr)
        L = int(.16 * sr)
        k = np.arange(L) / sr
        hit = np.sin(2 * np.pi * (60 + 90 * np.exp(-k * 40)) * k) * np.exp(-k * 22)
        y[s:s + L] += (1.0 if n % 4 == 0 else .6) * hit[:len(y[s:s + L])]
    y *= np.clip(np.minimum(t / 3, (seconds - t) / 3), .15, 1)
    f = TMP / "demo-song.wav"
    with wave.open(str(f), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr)
        w.writeframes((y / np.abs(y).max() * 30000).astype(np.int16).tobytes())
    return f


# ---------------------------------------------------------------- 動圖

def gif(source, target, filters, colors):
    subprocess.run([FFMPEG, "-y", "-v", "error", *source, "-vf",
                    f"{filters}split[a][b];[a]palettegen=max_colors={colors}:stats_mode=diff[p];"
                    "[b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle", str(target)], check=True)
    print(f"{target.name}  {target.stat().st_size / 1e6:.2f} MB")


def assemble(folder):
    """在每一格上方加上說明，依停留的格數重複。"""
    font = ImageFont.truetype("msjhbd.ttc", 22)
    out = folder / "out"
    out.mkdir()
    count = 0
    for index, line in enumerate((folder / "frames.tsv").read_text(encoding="utf-8").splitlines()):
        hold, text = line.split("\t")
        shot = Image.open(folder / f"{index:04d}.png").convert("RGB")
        page = Image.new("RGB", (shot.width, shot.height + BAR), "#10151c")
        page.paste(shot, (0, BAR))
        ImageDraw.Draw(page).text((16, BAR // 2), text, "#ffc44d", font, anchor="lm")
        for _ in range(int(hold)):
            page.save(out / f"{count:04d}.png", compress_level=1)
            count += 1
    gif(["-framerate", str(FPS), "-i", str(out / "%04d.png")], OUT / f"{folder.name}.gif",
        "scale=960:-2:flags=lanczos,", 256)


def main():
    OUT.mkdir(exist_ok=True)
    for index in range(8):
        photo(index)
    song()
    env = {**os.environ, "MIRRORBEAT_MEDIA": str(TMP), "MIRRORBEAT_ONLY": ",".join(sys.argv[1:])}
    subprocess.run(["cargo", "test", "--release", "--locked", "-p", "mirrorbeat-desktop", "--bin", "mirrorbeat-desktop",
                    "--", "--ignored", "--nocapture", "record_the_documentation"], cwd=ROOT, env=env, check=True)
    for folder in sorted(path for path in TMP.iterdir() if path.is_dir()):
        if folder.name == "overview":
            last = sorted(folder.glob("*.png"))[-1]
            Image.open(last).convert("RGB").save(OUT / "overview.png", optimize=True)
        elif folder.name == "result":
            gif(["-i", str(folder / "result.mp4")], OUT / "result.gif", "fps=15,scale=270:-2:flags=lanczos,", 128)
        else:
            assemble(folder)


if __name__ == "__main__":
    try:
        main()
    finally:
        shutil.rmtree(TMP, ignore_errors=True)
