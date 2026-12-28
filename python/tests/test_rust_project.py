"""對照 Rust 與 Python 的專案檔：前一版存的檔案，兩邊讀出來要一樣。只用合成素材。

第 5 版起可以有好幾段音樂與好幾個標題，舊的內容換成新的寫法再比；前一版打不開第 5 版以後的檔案。
"""

import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import project as PR
from rust_program import PROGRAM

TMP = Path(tempfile.mkdtemp(prefix="mb_test_"))
METHODS = ("clicked", "manual")
MISSING = object()


def run(*args):
    return subprocess.run([PROGRAM, *map(str, args)], capture_output=True, encoding="utf-8", timeout=60)


def rust(path):
    result = run("project-info", path)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def same_path(a, b):
    return a == b if a is None or b is None else Path(a).samefile(b)


def close(a, b):
    """數值容許 JSON 往返的誤差；1 和 1.0 算相同。"""
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(close(a[k], b[k]) for k in a)
    if isinstance(a, (list, tuple)):
        return len(a) == len(b) and all(map(close, a, b))
    if isinstance(a, (int, float)) and isinstance(b, (int, float)) and not isinstance(a, bool):
        return abs(a - b) <= 1e-9 * max(1, abs(a))
    return a == b


def compare(path):
    """兩邊各讀一次，回傳 Rust 讀到的內容。"""
    want, missing = PR.load(path)
    got = rust(path)
    out = want["output"]
    out["w"], out["h"] = out["w"] & ~1, out["h"] & ~1          # 編碼器只接受偶數
    out["target_frac"] = out["target_frac"] or [0.5, 0.5, 0.4]  # 沒有就用預設構圖
    for text in out["texts"].values():
        text["color"] = text["color"].lower()
    title = out["texts"].pop("title")
    out["texts"]["titles"] = [{**title, "at": 0}] if title["text"].strip() else []      # 沒有打字就當作沒有
    assert close(want["output"], got["output"]), (want["output"], got["output"])
    effects = want["plan"]["fx"]
    effects["trans_on"] = effects["on"] and effects["trans"] != "none"                  # 轉場現在有自己的開關
    want["plan"]["beat_track"] = None                                                   # 前一版只有一首音樂，沒有得選
    assert close(want["plan"], got["plan"]), (want["plan"], got["plan"])
    assert missing == got["missing"], (missing, got["missing"])
    assert len(want["photos"]) == len(got["photos"])
    for a, b in zip(want["photos"], got["photos"]):
        assert same_path(a["path"], b["path"])
        assert (a["name"] or Path(a["path"]).name) == b["name"]
        keys = ["cx", "cy", "r", "beats", "skip"] + (["conf"] if a["r"] else [])
        if a["beats"] == 64 and b["beats"] > 64:                      # 上限放寬了，前一版最多 64 拍
            b = {**b, "beats": 64}
        assert all(close(a[k], b[k]) for k in keys), (a, b)
        assert not a["r"] or b["method"] == (a["method"] if a["method"] in METHODS else "scored")
    a = want["audio"]
    assert len(got["music"]) == bool(a)
    if a:
        b, = got["music"]
        sel = [min(86400, max(0, v)) for v in a["sel"] or (0, 0)]     # Python 只檢查型別，沒有夾住範圍
        if a["source"] and sel[0] < sel[1]:                           # 改用完整的音源，拍點也以整首計時
            path, start = a["source"], sel[0]
            assert close(sel, b["sel"]), (a["sel"], b["sel"])
        else:
            path, start = a["path"], 0
            assert b["sel"][0] == 0 and (not a["beats"] or close(a["duration"], b["sel"][1])), (a, b)
        assert same_path(path, b["path"]) and close(a["bpm_hint"], b["bpm_hint"]), (a, b)
        assert (b["at"], b["track"], b["volume"], b["mute"], b["leads"]) == (0, 0, 1, False, True)
        assert len(a["beats"]) == len(b.get("beats") or ()), (a, b)
        assert not a["beats"] or (close(a["bpm"], b["bpm"]) and np.allclose(np.add(a["beats"], start), b["beats"], atol=1e-6))
    return got


# ---------------------------------------------------------------- 素材與完整的專案

def picture(path, seed, size=(64, 48)):
    path.parent.mkdir(parents=True, exist_ok=True)
    data = np.random.default_rng(seed).integers(0, 255, (size[1], size[0], 3), np.uint8)
    Image.fromarray(data).save(path)
    return path


media = TMP / "原始素材"
photos = [picture(media / "甲" / "同名.png", 1), picture(media / "乙" / "同名.png", 2),
          picture(media / "O'Brien & 50%.JPG", 3), picture(media / "0007_已有序號.png", 4)]
clip, song = media / "片段.wav", media / "整首 歌.mp3"
clip.write_bytes(os.urandom(4000)); song.write_bytes(os.urandom(9000))
beats = [round(0.31 + 0.5 * i, 4) for i in range(40)]
FULL = {
    "output": {"w": 1440, "h": 2560, "fill": "edge", "fps": 60, "crf": 15, "target_frac": [0.41, 0.62, 0.37],
               "texts": {"title": {"on": True, "font": "Arial", "size": 9.5, "color": "#ffC44d", "bold": False,
                                   "x": 0.25, "y": 0.75, "text": "標題 <b>", "secs": 2.5},
                         "date": {"on": True, "font": "", "size": 4.0, "color": "#010203", "bold": True,
                                  "x": 0.5, "y": 0.9, "format": "yyyy/MM/dd HH:mm"}}},
    "plan": {"mode": 1, "beats_per_image": 3, "offset": 4, "step": 0.75, "fit": False, "fill_audio": True,
             "fx": {"on": True, "zoom": 6.0, "flash": 12.0, "when": "cut", "trans": "slide", "trans_len": 0.2},
             "fade": {"on": True, "in": 1.0, "out": 2.0}},
    "photos": [{"path": str(f), "name": f.name, "cx": 30.5 + i, "cy": 20.25, "r": 15.125, "conf": 0.75,
                "method": ("scored(p2=30)", "clicked", "manual", "fallback")[i], "beats": (None, 4)[i % 2],
                "skip": i == 2} for i, f in enumerate(photos)],
    "audio": {"path": str(clip), "source": str(song), "label": "我的歌  [3.00s → 9.00s]", "sel": [3.0, 9.0],
              "bpm": 120.0, "bpm_hint": 60.0, "duration": 21.5, "beats": beats},
}

work = TMP / "作品"
work.mkdir()
saved = work / "py.mbproj"
PR.dump(FULL, saved)
got = compare(saved)
assert got["outside"] == 0 and got["music"][0]["title"] == "我的歌"
assert [p["name"] for p in got["photos"]] == [f.name for f in photos]

# 沒有複製素材的專案，路徑指向外面
loose = work / "loose.mbproj"
PR.dump(FULL, loose, bundle=False)
assert compare(loose)["outside"] == 5
print("Python 存的專案，Rust 讀到的內容相同")

# ---------------------------------------------------------------- 舊版本與異常內容

document = json.loads(saved.read_text(encoding="utf-8"))
target = work / "case.mbproj"


def write(data):
    target.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    return target


old = json.loads(json.dumps(document))
for version, strip in ((3, ("beats", "skip")), (2, ("name", "conf")), (1, ("method",))):
    old["version"] = version
    for photo in old["photos"]:
        for key in strip:
            photo.pop(key)
    if version == 3:
        old["output"].pop("texts"); old["plan"].pop("fx"); old["plan"].pop("fade")
    if version == 2:
        for key in ("source", "source_rel", "sel", "bpm_hint"):
            old["audio"].pop(key)
    if version == 1:
        old["output"].pop("target_frac"); old["audio"].pop("beats"); old.pop("bundled")
    compare(write(old))
compare(write({"format": PR.FORMAT}))

rng = random.Random(20261224)
FLAGS = {"on", "bold", "fit", "fill_audio", "skip"}


def damage(value, key=None):
    """隨機弄壞一些值；開關只會缺少或相反，其餘可能是任何型別。"""
    if isinstance(value, dict):
        changed = {k: damage(v, k) for k, v in value.items()}
        return {k: v for k, v in changed.items() if v is not MISSING}
    if key in ("path", "rel", "source", "source_rel", "format", "version") or rng.random() > 0.3:
        if isinstance(value, list) and len(value) < 9:
            return [v for v in (damage(v, key) for v in value) if v is not MISSING]
        return value
    if key in FLAGS:
        return rng.choice([True, False, MISSING])
    return rng.choice([MISSING, None, "", "文字" * 400, "#12345g", -1, 0, 1, 0.5, 3.7, 99, 1e30, -1e30, [], [1, 2],
                       [5, 1], [0.1, 0.2, 0.3], [1, "x"], {}, {"on": True}])


for _ in range(300):
    broken = damage(document)
    for key in ("output", "plan", "audio"):
        if rng.random() < 0.05:
            broken[key] = rng.choice([None, [], 3, "x"])
    broken["format"], broken["version"] = PR.FORMAT, rng.choice([1, 2, 3, 4, "4", None])
    compare(write(broken))
print("舊版本與 300 份異常內容，兩邊檢查後的結果相同")

for text in ("[]", "{}", "", "null", '{"format":"mirror-beat-edit","version":11}', "[" * 100000, '{"format":"other"}',
             '{"format":"mirror-beat-edit"', "\ufeff" + json.dumps(document)):
    target.write_text(text, encoding="utf-8")
    result = run("project-info", target)
    assert result.returncode == 1 and result.stderr.strip() and not result.stdout, (text[:20], result)
    try:
        PR.load(target); raise SystemExit(f"Python 應該也要拒絕 {text[:20]}")
    except ValueError:
        pass
with open(target, "wb") as f:
    f.truncate(PR.MAX_SIZE + 1)
assert run("project-info", target).returncode == 1
print("不是專案檔、太新或損壞的檔案會被拒絕")

# ---------------------------------------------------------------- 路徑防護

secret, note = TMP / "secret.png", TMP / "id_rsa.txt"
shutil.copy(photos[0], secret); note.write_text("private")
for entry in ({"rel": "../secret.png"}, {"rel": "..\\secret.png"}, {"rel": str(secret)}, {"rel": "./../secret.png"},
              {"rel": "py_assets/../../secret.png"}, {"path": "secret.png"}, {"path": str(note)}, {"rel": "C:secret.png"},
              {"path": r"\\attacker.invalid\s\a.png"}, {"path": "//attacker.invalid/s/a.png"},
              {"rel": r"\\attacker.invalid\s\a.png"}, {"path": rf"\\?\{secret}"}, {"path": rf"\\.\{secret}"},
              {"path": r"\\?\UNC\attacker.invalid\s\a.png"}, {"path": str(TMP)}, {"path": 5}, {}):
    data = rust(write({"format": PR.FORMAT, "photos": [entry]}))
    assert not data["photos"] and len(data["missing"]) == 1, (entry, data)
data = rust(write({"format": PR.FORMAT, "photos": [{"path": str(secret), "rel": "../x.png"}],
                   "audio": {"path": str(clip), "source": str(note)}}))
assert data["photos"] and same_path(data["music"][0]["path"], clip), "音源不能夾帶別的檔案"
print("跳出資料夾、網路位置與不是媒體的路徑都不會使用")

# ---------------------------------------------------------------- Rust 存的專案

copied = work / "rust 版.mbproj"
result = run("project-copy", saved, copied)
assert result.returncode == 0 and result.stdout.startswith("5\t"), result
assert run("project-copy", saved, copied).returncode == 1, "不能蓋掉已經有的專案"
folder = PR.bundle_dir(copied)
shutil.rmtree(PR.bundle_dir(saved)); saved.unlink()
moved = TMP / "搬到別處"
work.rename(moved); media.rename(TMP / "原始檔不見了")
copied, folder = moved / copied.name, moved / folder.name
again = rust(copied)
first = [Path(p["path"]).read_bytes() for p in again["photos"]]
origin = [Path(str(f).replace(str(media), str(TMP / "原始檔不見了"))) for f in (*photos, clip, song)]
assert first == [f.read_bytes() for f in origin[:4]], "照片要逐位元組相同，順序也要對"
assert Path(again["music"][0]["path"]).read_bytes() == origin[5].read_bytes()
for key in ("output", "plan"):
    assert close(got[key], again[key]), key
assert np.allclose(got["music"][0]["beats"], again["music"][0]["beats"], atol=1e-4) and again["outside"] == 0
assert not again["missing"] and not list(moved.glob("*.tmp"))
try:
    PR.load(copied); raise SystemExit("前一版應該要說檔案比較新")
except ValueError as error:
    assert "請更新程式" in str(error)
print("Rust 存的專案搬走後仍完整，前一版會請使用者更新")

shutil.rmtree(TMP, ignore_errors=True)
print("\n全部通過")
