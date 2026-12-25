"""比對自製拍點偵測 vs librosa vs 真實節拍（ground truth）。"""
import sys, wave, subprocess
from pathlib import Path
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import beats as B
import pipeline as P

FF = P.find_ffmpeg()
OUT = Path(__file__).resolve().parent / "beats_audio"
OUT.mkdir(exist_ok=True)
rng = np.random.default_rng(3)


def make_track(bpm, dur, path, style="band"):
    """做一段有鼓組感的音軌：kick + snare + hat + 和聲 pad + 雜訊。"""
    sr = 44100
    t = np.arange(int(sr * dur)) / sr
    y = np.zeros_like(t)
    period = 60.0 / bpm
    truth = []
    n_beats = int(dur / period)
    for n in range(n_beats):
        bt = n * period
        truth.append(bt)
        s = int(bt * sr)

        # kick: 1、3 拍
        if n % 4 in (0, 2):
            L = int(0.12 * sr)
            env = np.exp(-np.linspace(0, 12, L))
            f = np.linspace(110, 45, L)
            y[s:s + L] += 1.0 * np.sin(2 * np.pi * np.cumsum(f) / sr) * env
        # snare: 2、4 拍
        if n % 4 in (1, 3):
            L = int(0.10 * sr)
            env = np.exp(-np.linspace(0, 14, L))
            y[s:s + L] += 0.7 * rng.normal(0, 1, L) * env
        # hat: 每拍 + 八分音
        for off in (0.0, 0.5):
            hs = int((bt + off * period) * sr)
            L = int(0.03 * sr)
            if hs + L < len(y):
                env = np.exp(-np.linspace(0, 20, L))
                y[hs:hs + L] += 0.22 * rng.normal(0, 1, L) * env

    if style == "band":
        # 和聲 pad，每兩拍換一個和弦（製造非拍點上的頻譜變化來干擾）
        for n in range(0, n_beats, 2):
            s = int(n * period * sr)
            L = int(2 * period * sr)
            seg = t[:L] if s + L <= len(t) else t[:len(t) - s]
            root = [220.0, 246.9, 196.0, 261.6][(n // 2) % 4]
            pad = sum(0.09 * np.sin(2 * np.pi * root * m * seg) for m in (1, 1.5, 2))
            fade = np.minimum(1.0, np.linspace(0, 6, len(seg)))
            y[s:s + len(seg)] += pad * fade

    y += 0.015 * rng.normal(0, 1, len(y))
    y = (y / np.max(np.abs(y)) * 0.89 * 32767).astype(np.int16)
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr)
        w.writeframes(y.tobytes())
    return np.array(truth)


def score(est, truth, tol):
    """F-measure：每個真實拍點在 tol 秒內是否有估計拍點對上。"""
    if len(est) == 0:
        return 0.0, 0.0, 0.0
    used = set()
    hit = 0
    for g in truth:
        d = np.abs(est - g)
        order = np.argsort(d)
        for i in order:
            if d[i] <= tol and i not in used:
                used.add(int(i)); hit += 1; break
    p = hit / len(est)
    r = hit / len(truth)
    f = 2 * p * r / (p + r) if p + r > 0 else 0.0
    return p, r, f


print(f"{'BPM':>6} {'偵測BPM':>9} {'F':>6} {'中位誤差ms':>11}   | {'librosaBPM':>10} {'F':>6}")
print("-" * 62)
rows = []
for bpm in (90.0, 110.0, 128.0, 140.0, 175.0):
    wav = OUT / f"t{int(bpm)}.wav"
    truth = make_track(bpm, 24.0, wav)
    tol = 0.07 * (60.0 / bpm) * 4   # 容許誤差 = 一拍的 7%（換算成 Ellis 常用的 ±70ms 級距）
    tol = min(tol, 0.12)

    est_bpm, est, dur = B.analyse(wav, ffmpeg=FF)
    p, r, f = score(est, truth, tol)
    err = np.median([np.min(np.abs(est - g)) for g in truth]) * 1000

    try:
        import librosa
        y, sr = librosa.load(str(wav), mono=True)
        lb, lbeats = librosa.beat.beat_track(y=y, sr=sr, units="time", trim=False)
        lb = float(np.atleast_1d(lb)[0])
        _, _, lf = score(np.asarray(lbeats), truth, tol)
    except Exception as e:
        lb, lf = float("nan"), float("nan")

    rows.append(f)
    print(f"{bpm:6.0f} {est_bpm:9.1f} {f:6.3f} {err:11.1f}   | {lb:10.1f} {lf:6.3f}")

print("-" * 62)
print(f"平均 F = {np.mean(rows):.3f}")
