"""
輸出速度基準：全部使用程式產生的素材，任何人都能重跑比較。先執行 cargo build --release --locked。
    python _test/bench_render.py [張數，預設 40]
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import wave
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import cv2
import numpy as np

import pipeline as P

PROGRAM = ROOT / "target" / "release" / ("mirrorbeat.exe" if os.name == "nt" else "mirrorbeat")
N = int(sys.argv[1]) if len(sys.argv) > 1 else 40
W, H = 1080, 1920


def material(tmp):
    """帶顆粒的漸層背景加一顆球：細節量接近一般照片，壓縮後的大小才有參考價值。"""
    rng = np.random.default_rng(1)
    yy, xx = np.mgrid[0:2016, 0:1512].astype(np.float32)
    photos = []
    for i in range(N):
        cx, cy, r = 756 + rng.uniform(-150, 150), 1008 + rng.uniform(-200, 200), rng.uniform(380, 520)
        a, b, c = rng.uniform(60, 260, 3)
        img = np.dstack([110 + 50 * np.sin(xx / a), 120 + 50 * np.cos(yy / b),
                         110 + 50 * np.sin((xx + yy) / c)])
        inside = (xx - cx) ** 2 + (yy - cy) ** 2 <= r * r
        img[inside] = img[inside][:, ::-1] * .6 + 70
        grain = cv2.GaussianBlur(rng.normal(0, 22, img.shape).astype(np.float32), (0, 0), 1.2)
        f = tmp / f"bench_{i:03d}.jpg"
        P.save_bgr(f, np.clip(img + grain, 0, 255).astype(np.uint8))
        photos.append({"path": str(f), "name": f.name, "cx": cx, "cy": cy, "r": r, "conf": 1.0, "method": "manual"})
    f = tmp / "bench.wav"
    with wave.open(str(f), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(44100)
        t = np.arange(44100 * N) / 44100
        w.writeframes((8000 * np.sin(2 * np.pi * 220 * t)).astype(np.int16).tobytes())
    return photos, {"path": str(f), "bpm": 120, "duration": float(N), "beats": [k / 2 for k in range(2 * N + 1)]}


def render(options):
    """輸出一次，回傳使用的編碼器、秒數與檔案大小。"""
    out.unlink(missing_ok=True)
    t0 = time.perf_counter()
    done = subprocess.run([PROGRAM, "render-project", *options, ffmpeg, project, out],
                          capture_output=True, encoding="utf-8")
    took = time.perf_counter() - t0
    if done.returncode:
        sys.exit(done.stderr)
    encoder, frames = done.stdout.split()
    assert int(frames) == 30 * N, frames
    return encoder, took, out.stat().st_size / 1e6


with tempfile.TemporaryDirectory(prefix="mb_test_") as d:
    tmp = Path(d)
    ffmpeg, project, out = P.find_ffmpeg(), tmp / "bench.mbproj", tmp / "out.mp4"
    photos, audio = material(tmp)
    print(f"{N} 張 1512x2016 -> {W}x{H}、{N} 秒、30 fps")
    fx = {"on": True, "zoom": 4.0, "flash": 0.0, "when": "beat", "trans": "fade", "trans_len": .15}
    gpu = None
    for name, effect in (("沒有效果", {"on": False}), ("節拍放大＋淡化", fx)):
        project.write_text(json.dumps({
            "format": "mirror-beat-edit", "version": 4, "photos": photos, "audio": audio,
            "output": {"w": W, "h": H, "fill": "blur", "fps": 30, "crf": 18, "target_frac": [.5, .5, .4]},
            "plan": {"mode": 0, "beats_per_image": 2, "fit": False, "fx": effect}}), encoding="utf-8")
        # auto 每次都會重新試編各家的編碼器。桌面程式只試一次，所以先問出名稱，計時才不包含這一段。
        gpu = gpu or render(("--encoder", "auto"))[0]
        for mode, options in (("標準", ()), ("快速輸出", ("--fast",)), ("顯示卡", ("--encoder", gpu))):
            if mode == "顯示卡" and gpu == "x264":
                continue
            encoder, took, size = render(options)
            print(f"  {name}｜{mode}（{encoder}）：{took:.1f} 秒 / {size:.0f} MB")
