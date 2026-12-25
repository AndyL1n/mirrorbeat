"""對照 Rust 與 Python 的音樂素材庫：同一個資料夾兩邊都讀得到、寫得進去、用得了。只用合成素材。"""

import json
import random
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import wave
from pathlib import Path

import numpy as np
from PySide6.QtCore import QLockFile

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import audiolib as A
import musiclib as ML
import pipeline as P
from rust_program import PROGRAM

FF = P.find_ffmpeg()
TMP = Path(tempfile.mkdtemp(prefix="mb_test_"))


def run(*args):
    return subprocess.run([PROGRAM, *map(str, args)], capture_output=True, encoding="utf-8", timeout=60)


def call(*args):
    result = run(*args)
    assert result.returncode == 0, result.stderr
    return result.stdout.strip()


def close(a, b):
    """數值容許 JSON 往返的誤差；1 和 1.0 算相同。"""
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(close(a[k], b[k]) for k in a)
    if isinstance(a, (list, tuple)):
        return len(a) == len(b) and all(map(close, a, b))
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= 1e-9 * max(1, abs(a))
    return a == b


def compare(lib):
    """兩邊各讀一次，內容和順序都要一樣。"""
    want, got = lib.tracks(), json.loads(call("library-info", lib.root))
    assert [t["id"] for t in want] == [t["id"] for t in got], (want, got)
    for a, b in zip(want, got):
        assert b.pop("version") == ML.VERSION
        for clip in a["clips"]:
            if not clip["beats"]:                  # 沒有可用的拍點時，Rust 不留下用不到的其他數值
                clip.update(bpm=None, duration=0.0)
        assert close(a, b), (a, b)
    return want


def song(name, freq, secs=12, bpm=120):
    sr = 22050
    t = np.arange(sr * secs) / sr
    y = .1 * np.sin(2 * np.pi * freq * t)
    for n in range(int(secs * bpm / 60)):
        s = int(n * 60 / bpm * sr); L = sr // 10
        y[s:s + L] += np.sin(2 * np.pi * 150 * np.arange(L) / sr) * np.exp(-np.linspace(0, 9, L))
    f = TMP / name
    with wave.open(str(f), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr)
        w.writeframes((y / np.abs(y).max() * 28000).astype(np.int16).tobytes())
    return f


def convert(src, name, *args):
    out = TMP / name
    subprocess.run([FF, "-y", "-v", "error", *args, "-i", str(src), "-t", "6", str(out)], check=True, **P._no_window())
    return out


# ---------------------------------------------------------------- Python 建的，Rust 讀

lib = ML.MusicLibrary(TMP / "素材庫 & 100%")
assert call("library-info", lib.root) == "[]", "還沒有素材庫"
one, two = song("一首 歌.wav", 220), song("two.wav", 330, bpm=100)
mp3 = convert(two, "two.mp3")
t1 = lib.add(one, FF)
t2 = lib.add(mp3, FF, "網路 <b>歌曲</b>", "abcdefghijk")
seg = A.extract(one, 2, 8, TMP / "seg.wav", FF)
c1 = lib.save_clip(t1["id"], 2, 8, seg)
c2 = lib.save_clip(t1["id"], 4.1234, 8, seg, "副歌 “引號”")
lib.set_analysis(t1["id"], c1["id"], (2, 8), 120, 60, np.arange(12) * .5, 6.0)
got = compare(lib)
assert [t["title"] for t in got] == ["網路 <b>歌曲</b>", "一首 歌"] and len(got[1]["clips"][0]["beats"]) == 12
print("Python 建的素材庫，Rust 讀到的內容一致")

# ---------------------------------------------------------------- Rust 加的，Python 讀

for path, tid in ((one, t1["id"]), (lib.source_path(t1), t1["id"]), (mp3, None)):
    n = len(lib.tracks())
    new = call("library-add", FF, lib.root, path)
    assert tid in (None, new) and len(lib.tracks()) == n + (tid is None)
assert new.startswith("f_") and lib.add(mp3, FF)["id"] == new, "代號的算法要一樣，才不會重複存"
assert call("library-add", "--youtube", "abcdefghijk", FF, lib.root, one) == t2["id"]
m4a = convert(two, "聲音.M4A", "-ss", "1")
tid = call("library-add", "--title", "  新  曲名 ", "--youtube", "zzzzzzzzzzz", FF, lib.root, m4a)
t = lib.find_youtube("zzzzzzzzzzz")
assert t["id"] == tid and (t["title"], t["file"], t["yt"]) == ("新 曲名", "source.m4a", "zzzzzzzzzzz")
assert lib.source_path(t).read_bytes() == m4a.read_bytes(), "要保存完整的原始檔"
assert abs(t["duration"] - A.waveform(m4a, FF)[1]) < .1
mp4 = TMP / "影片.mp4"
subprocess.run([FF, "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=3", "-i", str(two), "-t", "3",
                "-c:a", "aac", str(mp4)], check=True, **P._no_window())
v = lib.track(call("library-add", FF, lib.root, mp4))
assert v["file"] == "source.mka" and abs(v["duration"] - 3) < .2 and lib.add(mp4, FF)["id"] == v["id"]
bad = TMP / "bad.mp3"
bad.write_bytes(b"not audio" * 100)
n = len(list(lib.root.iterdir()))
assert run("library-add", FF, lib.root, bad).returncode == 1 and len(list(lib.root.iterdir())) == n
compare(lib)

cid = call("library-clip", "--name", "主歌", FF, lib.root, t1["id"], 3, "9.5")
c = lib.clip(t1["id"], cid)
f = lib.clip_file(t1["id"], cid, FF)
assert (c["name"], c["start"], c["end"], f.name) == ("主歌", 3, 9.5, c["file"])
# 前一版剪單聲道的音樂時會變成立體聲，音量也少了 3 dB。
with wave.open(str(f)) as ours, wave.open(str(A.extract(one, 3, 9.5, TMP / "same.wav", FF))) as theirs:
    assert (ours.getnchannels(), theirs.getnchannels()) == (1, 2) and ours.getframerate() == theirs.getframerate()
    ours, theirs = (np.frombuffer(sound.readframes(sound.getnframes()), "<i2") for sound in (ours, theirs))
assert len(ours) == len(theirs) // 2 and np.abs(ours / 2 ** .5 - theirs[::2]).max() <= 2, "剪出來的片段要一樣"
assert abs(c["bpm"] - 120) < 3 and abs(c["duration"] - 6.5) < .02 and len(c["beats"]) > 8
assert lib.save_clip(t1["id"], 3, 9.5, f)["id"] == cid, "同一段不重複存"
f.unlink()
f = lib.clip_file(t1["id"], cid, FF)
assert abs(A.waveform(f, FF)[1] - 6.5) < .05, "Python 也能重剪 Rust 存的片段"
again = call("library-clip", "--replace", cid, FF, lib.root, t1["id"], 4, 10)
c = lib.clip(t1["id"], cid)
assert again == cid and (c["name"], c["start"], c["end"]) == ("主歌", 4, 10) and not f.exists()
lib.rename(t1["id"], cid, "改過")
lib.remove_clip(t1["id"], c2["id"])
assert [c["name"] for c in compare(lib)[-1]["clips"]] == ["片段 1", "改過"]
print("Rust 加入的歌曲和片段，Python 讀得到也用得了")

# ---------------------------------------------------------------- 同時寫入

lock = QLockFile(str(lib.root / "library.lock"))
assert lock.tryLock(1000)
began = time.time()
result = run("library-add", FF, lib.root, song("three.wav", 440, 3))
assert result.returncode == 1 and "另一個視窗" in result.stderr and time.time() - began > 4, result.stderr
timer = threading.Timer(1, lock.unlock)
timer.start()
call("library-add", FF, lib.root, TMP / "three.wav")
timer.join()
n = len(lib.track(t1["id"])["clips"])
jobs = [subprocess.Popen([PROGRAM, "library-clip", FF, str(lib.root), t1["id"], str(i), str(i + 2.5)],
                         stdout=subprocess.DEVNULL) for i in range(5)]
for i in range(5):
    lib.save_clip(t1["id"], i, i + 4.5, seg)
assert not any(job.wait(60) for job in jobs)
assert len(lib.track(t1["id"])["clips"]) == n + 10, "同時寫入時不能蓋掉對方剛存的片段"
assert not (lib.root / "library.lock").exists() and not list(lib.root.rglob("*.tmp"))
compare(lib)
lib.remove(t1["id"])
assert not (lib.root / t1["id"]).exists(), "Rust 存的檔案，Python 刪除時也認得"
print("兩個版本同時寫入時會互相等待")

# ---------------------------------------------------------------- 被改過的索引

rnd = random.Random(5)
odd = ML.MusicLibrary(TMP / "改過的索引")
strings = ["", "x", "歌", "a" * 400, "../../outside.wav", "clip_0123abcd.wav", "source.wav", "bbbbbbbb", "BBBBBBBB", "0", " 空白 "]
values = [None, True, False, 0, 1, -1, 2, 0.5, 1e9, 1e300, 10**25, -5, [], {}, [1, 2], ["x"], *strings]
beats = [[0.5, 1.0, 1.5], [1, 1], [2, 1], [], [0, "x"], [None], [-1, 5], [True], 5]


def clip():
    e = {"id": rnd.choice(["bbbbbbbb", "0123abcd", "xyz", "../x"]), "name": rnd.choice(strings), "start": rnd.choice([0, 1.5, -2]),
         "end": rnd.choice([1, 2.5, 1e9]), "file": rnd.choice(strings), "added": 5, "bpm": rnd.choice([120, 0.1, 5000, None]),
         "bpm_hint": rnd.choice([0, 99.5, 1e6]), "beats": rnd.choice(beats), "duration": rnd.choice([0, 3.5, -1, 1e9])}
    for key in rnd.sample(sorted(e), rnd.choice([0, 0, 1, 3])):
        if rnd.random() < .3:
            del e[key]
        else:
            e[key] = rnd.choice(values)
    return e


for i in range(400):
    d = odd.root / f"f_{i:024x}"
    d.mkdir(parents=True)
    (d / "source.wav").write_bytes(b"x")
    data = {"version": 1, "id": "../別的", "title": rnd.choice(strings), "file": "source.wav", "yt": rnd.choice(strings),
            "added": rnd.randrange(10**6), "duration": rnd.choice([0, 12.5, -3, 1e9]),
            "clips": [rnd.choice([clip(), clip(), rnd.choice(values)]) for _ in range(rnd.randrange(4))]}
    for key in rnd.sample(sorted(data), rnd.choice([0, 0, 0, 1, 2])):
        data[key] = rnd.choice(values)
    text = json.dumps(data if i % 50 else rnd.choice(values), ensure_ascii=False)
    (d / "track.json").write_text(text if i % 40 else text[:-1], encoding="utf-8")
read = compare(odd)
clips = [c for t in read for c in t["clips"]]
assert 200 < len(read) < 400 and len(clips) > 100 and any(c["beats"] for c in clips) and {c["file"] for c in clips} == {"", "clip_0123abcd.wav"}
print(f"400 個被改過的索引，兩邊都只採用相同的 {len(read)} 首、{len(clips)} 個片段")

shutil.rmtree(TMP, ignore_errors=True)
print("\n全部通過")
