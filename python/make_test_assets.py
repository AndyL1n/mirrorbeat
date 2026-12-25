"""產生測試素材：模擬凸面鏡自拍照 + 有明顯拍子的節拍音軌，用來驗證整條流程。"""
import math
from pathlib import Path

import numpy as np
from PIL import Image

OUT = Path(__file__).parent / "tests"
PH = OUT / "photos"
PH.mkdir(parents=True, exist_ok=True)

rng = np.random.default_rng(7)

# 第 i 張檔案的拍攝時間（刻意打亂，連拍用次秒區分）
from datetime import datetime, timedelta
_base = datetime(2026, 11, 8, 14, 3, 0)
_offsets = [71.5, 12.0, 40.25, 3.5, 55.0, 25.75, 8.0, 63.0]   # 秒
SHOOT_ORDER = [_base + timedelta(seconds=o) for o in _offsets]
sizes = [(4000, 3000), (3000, 4000), (2400, 2400), (1920, 1080), (3024, 4032)]

for i in range(8):
    W, H = sizes[i % len(sizes)]
    short = min(W, H)
    r = int(short * rng.uniform(0.18, 0.44))
    cx = int(W / 2 + rng.uniform(-0.12, 0.12) * W)
    cy = int(H / 2 + rng.uniform(-0.12, 0.12) * H)

    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    d = np.sqrt((xx - cx) ** 2 + (yy - cy) ** 2)

    bg = np.zeros((H, W, 3), np.float32)
    bg[..., 0] = 90 + 40 * np.sin(xx / 180.0)
    bg[..., 1] = 80 + 30 * np.cos(yy / 150.0)
    bg[..., 2] = 70 + 25 * np.sin((xx + yy) / 200.0)

    sphere = np.clip(1.0 - (d / r) ** 2, 0, 1)
    shade = 150 + 90 * np.sqrt(sphere)
    inside = d <= r
    for c in range(3):
        bg[..., c] = np.where(inside, shade * (0.75 + 0.1 * c), bg[..., c])
    rim = (d > r * 0.96) & (d <= r * 1.02)
    bg[rim] = 20.0

    img = Image.fromarray(np.clip(bg, 0, 255).astype(np.uint8))

    # 故意讓檔名順序 != 拍攝時間順序，用來驗證排序真的是看 EXIF
    taken = SHOOT_ORDER[i]
    exif = img.getexif()
    exif[274] = 1                                   # Orientation
    ifd = exif.get_ifd(0x8769)
    ifd[36867] = taken.strftime("%Y:%m:%d %H:%M:%S")   # DateTimeOriginal
    ifd[37521] = f"{taken.microsecond // 10000:02d}"   # SubSecTimeOriginal
    img.save(PH / f"IMG_{i+1:03d}.jpg", quality=92, exif=exif)
    print(f"IMG_{i+1:03d}.jpg  {W}x{H}  r={r}  拍攝={taken.strftime('%H:%M:%S.%f')[:-4]}")

# 120 BPM 節拍音軌，16 秒
sr, bpm, dur = 44100, 120.0, 16.0
t = np.arange(int(sr * dur)) / sr
audio = np.zeros_like(t)
period = 60.0 / bpm
for n in range(int(dur / period)):
    s = int(n * period * sr)
    env_len = int(0.09 * sr)
    env = np.exp(-np.linspace(0, 9, env_len))
    freq = 160.0 if n % 4 == 0 else 95.0
    click = np.sin(2 * np.pi * freq * np.arange(env_len) / sr) * env
    audio[s:s + env_len] += click * (1.0 if n % 4 == 0 else 0.65)
audio += 0.02 * np.sin(2 * np.pi * 220 * t)
audio = (audio / np.max(np.abs(audio)) * 0.9 * 32767).astype(np.int16)

import wave
with wave.open(str(OUT / "click.wav"), "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr)
    w.writeframes(audio.tobytes())
print(f"\nclick.wav  {dur}s @ {bpm} BPM  ->  {OUT}")
