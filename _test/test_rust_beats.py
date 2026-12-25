"""用同一批合成 WAV 對照 Rust 與 Python 的拍點分析，並逐格核對實際影片的切點。"""

import math
import random
import shutil
import subprocess
import sys
import tempfile
import wave
from array import array
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import beats
import fx
import pipeline

RATE = 44100
FPS = 30
SIZE = (64, 96)
COLORS = [(230, 30, 30), (30, 220, 30), (30, 30, 230), (225, 225, 30), (30, 225, 225), (225, 30, 225)]


def song(bpm, seconds, fade=0.0, lead=0.0, rest=0.0, noise=0.01, rate=RATE):
    """大鼓與小鼓交替；lead、rest 是頭尾的靜音秒數。"""
    rng = random.Random(int(bpm * 10))
    data = [noise * rng.gauss(0, 1) for _ in range(int(seconds * rate))]
    length = int(0.12 * rate)
    beat = 0
    while (start := int(beat * 60 / bpm * rate)) + length < len(data):
        phase = 0.0
        for i in range(length):
            x = i / length
            phase += 2 * math.pi * (110 - 65 * x) / rate
            data[start + i] += (0.7 * rng.gauss(0, 1) * math.exp(-14 * x) if beat % 2
                                else math.sin(phase) * math.exp(-12 * x))
        beat += 1
    peak = max(map(abs, data))
    tail = int(fade * rate)
    for i in range(tail):
        data[len(data) - tail + i] *= 1 - i / tail
    return [0.0] * int(lead * rate) + [x / peak * 0.9 for x in data] + [0.0] * int(rest * rate)


def save(path, samples, rate=RATE):
    with wave.open(str(path), "wb") as out:
        out.setparams((1, 2, rate, 0, "NONE", "not compressed"))
        out.writeframes(array("h", (int(x * 32767) for x in samples)).tobytes())
    return path


def analyse(binary, ffmpeg, path, bpm=None):
    result = subprocess.run(
        [binary, "analyse-wave", *(["--bpm", str(bpm)] if bpm else []), ffmpeg, path],
        capture_output=True, encoding="utf-8")
    assert result.returncode == 0, (path.name, result.stderr)
    first, *times = result.stdout.splitlines()
    return (*map(float, first.split("\t")), list(map(float, times)))


def compare(binary, ffmpeg, path, bpm=None):
    want_bpm, want_beats, want_duration = beats.analyse(path, ffmpeg, bpm)
    got_bpm, got_duration, got_beats = analyse(binary, ffmpeg, path, bpm)
    assert math.isclose(got_bpm, want_bpm, rel_tol=1e-9), (path.name, got_bpm, want_bpm)
    assert math.isclose(got_duration, want_duration, abs_tol=1e-9), (path.name, got_duration, want_duration)
    assert len(got_beats) == len(want_beats), (path.name, len(got_beats), len(want_beats))
    assert all(math.isclose(a, b, abs_tol=1e-9) for a, b in zip(got_beats, want_beats)), path.name
    return got_bpm, got_duration, got_beats


def photos_in(ffmpeg, video):
    """逐格讀出畫面正中央的顏色，換算成是第幾張照片。"""
    raw = subprocess.check_output([ffmpeg, "-v", "error", "-i", video, "-vf", "crop=2:2",
                                   "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
    return [min(range(len(COLORS)), key=lambda c: sum(abs(a - b) for a, b in zip(raw[i:i + 3], COLORS[c])))
            for i in range(0, len(raw), 12)]


def check_video(binary, ffmpeg, root, audio, bpm=None):
    """Rust 影片的每一格都要和 Python 排程、Python 實際輸出的影片是同一張照片。"""
    photos = []
    for i, color in enumerate(COLORS):
        path = root / f"色塊 {i}.png"
        Image.new("RGB", SIZE, color).save(path)
        photos += [path, "32", "48", "25.6"]
    output = root / f"rust-{audio.stem}.mp4"
    subprocess.run([binary, "render-stills", "--audio", audio, *(["--bpm", str(bpm)] if bpm else []), ffmpeg,
                    output, "{}x{}".format(*SIZE), str(FPS), "beats", *photos], check=True)
    _, times, duration = beats.analyse(audio, ffmpeg, bpm)
    spans = pipeline.build_plan(times, duration, len(COLORS), 1, 0, True, True, log=lambda _: None)
    timeline = fx.Timeline(spans)
    count = max(1, round(duration * FPS))
    want = [timeline.index(i / FPS) for i in range(count)]
    assert photos_in(ffmpeg, output) == want, audio.name

    reference = root / f"python-{audio.stem}.mp4"
    frames = [bytes(reversed(color)) * (SIZE[0] * SIZE[1]) for color in COLORS]
    import numpy
    pipeline.run_ffmpeg(ffmpeg, (numpy.frombuffer(frames[i], numpy.uint8) for i in want), audio, reference,
                        FPS, total_seconds=duration, size=SIZE)
    assert photos_in(ffmpeg, reference) == want, audio.name
    # 影片裡的聲音要在音樂結束時結束，誤差不超過一格。
    sound = subprocess.check_output([ffmpeg, "-v", "error", "-i", output, "-map", "0:a", "-ac", "1",
                                     "-ar", str(RATE), "-f", "s16le", "-"])
    seconds = len(sound) / 2 / RATE
    assert abs(seconds - duration) <= 1 / FPS, (audio.name, seconds, duration)


def main(binary):
    ffmpeg = str(Path(shutil.which("ffmpeg") or sys.exit("需要 FFmpeg")).absolute())
    with tempfile.TemporaryDirectory(prefix="mirrorbeat-rust-beats-") as tmp:
        root = Path(tmp)
        cases = {f"{bpm} BPM": save(root / f"{bpm} 拍.wav", song(bpm, 14)) for bpm in (60, 75, 100, 128, 175, 230)}
        cases["淡出"] = save(root / "淡出.wav", song(110, 12, fade=5))
        cases["前後靜音"] = save(root / "前後靜音.wav", song(96, 9, lead=2.5, rest=3))
        cases["短音訊"] = save(root / "短音訊.wav", song(120, 2))
        cases["48 kHz"] = save(root / "48k.wav", song(126, 8, rate=48000), 48000)
        found = {name: compare(binary, ffmpeg, path) for name, path in cases.items()}

        # 大小鼓交替的歌會被估成半速，兩版一致；指定 BPM 後要回到正確的速度。
        half = found["128 BPM"][0]
        assert abs(half - 64) < 1, half
        bpm, duration, times = compare(binary, ffmpeg, cases["128 BPM"], 128)
        assert bpm == 128 and len(times) > 1.8 * len(found["128 BPM"][2])
        assert all(abs(t - round(t * 128 / 60) * 60 / 128) < 0.05 for t in times[1:-2]), times
        compare(binary, ffmpeg, cases["75 BPM"], 150)

        check_video(binary, ffmpeg, root, cases["淡出"])
        check_video(binary, ffmpeg, root, cases["前後靜音"])
        check_video(binary, ffmpeg, root, cases["128 BPM"], 128)

        # 沒有足夠拍點的音訊：兩版都不能排出影片，也不留下檔案。極短的音訊 Python 會直接出錯。
        photo = root / "色塊 0.png"
        for name, samples in (("靜音", [0.0] * RATE * 3), ("極短", song(120, 0.2)), ("只有一拍", song(120, 0.45))):
            path = save(root / f"{name}.wav", samples)
            assert len(analyse(binary, ffmpeg, path)[2]) < 2, name
            try:
                _, times, duration = beats.analyse(path, ffmpeg)
                pipeline.build_plan(times, duration, 1, fit=True)
                raise AssertionError(name)
            except (RuntimeError, ValueError):
                pass
            output = root / f"{name}.mp4"
            result = subprocess.run([binary, "render-stills", "--audio", path, ffmpeg, output, "64x96", "30",
                                     "beats", photo, "32", "48", "25.6"], capture_output=True)
            assert result.returncode and not output.exists(), name
        for value in ("0", "nan", "abc", "-5"):
            assert subprocess.run([binary, "analyse-wave", "--bpm", value, ffmpeg, cases["短音訊"]],
                                  capture_output=True).returncode, value
        assert not list(root.glob(".mirrorbeat-export-*"))
    print(f"Rust / Python 拍點對照通過（{len(cases) + 2} 段音訊、3 支影片逐格比對）")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    name = "mirrorbeat.exe" if sys.platform == "win32" else "mirrorbeat"
    main(Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target" / "release" / name)
