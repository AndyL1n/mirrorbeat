"""
輸出速度基準：全部使用程式產生的素材，任何人都能重跑比較。
    python _test/bench_render.py [張數，預設 40]
"""
import os
import sys
import tempfile
import time
import wave
from pathlib import Path
from types import SimpleNamespace

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import cv2
import numpy as np
from PySide6.QtWidgets import QApplication

app = QApplication([])
import encoders as E
import gui
import pipeline as P

N = int(sys.argv[1]) if len(sys.argv) > 1 else 40
W, H = 1080, 1920


def material(tmp):
    """帶顆粒的漸層背景加一顆球：細節量接近一般照片，壓縮後的大小才有參考價值。"""
    rng = np.random.default_rng(1)
    yy, xx = np.mgrid[0:2016, 0:1512].astype(np.float32)
    clips = []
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
        clips.append(SimpleNamespace(path=f, cx=cx, cy=cy, r=r))
    f = tmp / "bench.wav"
    with wave.open(str(f), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(44100)
        t = np.arange(44100 * N) / 44100
        w.writeframes((8000 * np.sin(2 * np.pi * 220 * t)).astype(np.int16).tobytes())
    return clips, f


with tempfile.TemporaryDirectory() as d:
    tmp = Path(d)
    ff = P.find_ffmpeg()
    clips, audio = material(tmp)
    spans = [(float(i), float(i + 1)) for i in range(N)]
    rep = E.detect(ff)
    print(f"{N} 張 1512x2016 -> {W}x{H}、{N} 秒、30 fps｜顯示卡編碼器：{rep.encoder.label if rep.encoder else '無'}")
    fx = {"on": True, "zoom": 4.0, "flash": 0.0, "when": "beat", "trans": "fade", "trans_len": .15}
    for name, effect in (("沒有效果", None), ("節拍放大＋淡化", fx)):
        for mode, fast, gpu in (("標準", False, False), ("快速輸出", True, False), ("顯示卡", False, True)):
            if gpu and not rep.encoder:
                continue
            out, err = tmp / "out.mp4", []
            w = gui.RenderWorker(clips, spans, {
                "size": (W, H), "target": (540, 960, 432), "fps": 30, "crf": 18, "fill": "blur",
                "fast": fast, "gpu": gpu, "report": rep, "fx": effect,
                "beats": [k / 2 for k in range(2 * N)]}, ff, out, audio)
            w.failed.connect(err.append)
            t0 = time.perf_counter()
            w.run()
            took = time.perf_counter() - t0
            print(f"  {name}｜{mode}：", err[0] if err else f"{took:.1f} 秒 / {out.stat().st_size / 1e6:.0f} MB")
gui.HK.close_session()
