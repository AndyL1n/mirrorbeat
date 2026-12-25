"""對照 Rust 與 Python 的暫存清理和當機復原：認得彼此還在使用的資料夾，也能清掉、還原彼此留下的東西。

會真的強制結束行程來模擬當機。只用合成素材，暫存與備份都放在測試自己的資料夾。
"""

import ctypes
import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
import housekeeping as HK
import project as PR

WIN = os.name == "nt"
PROGRAM = ROOT / "target" / "release" / ("mirrorbeat.exe" if WIN else "mirrorbeat")
TMP = Path(tempfile.mkdtemp(prefix="mb_test_")).resolve()       # 專案檔記的是完整路徑，展開縮短的名稱才比得起來
root, backups = TMP / "temp folder", TMP / "recovery"
work = root / HK.WORK
root.mkdir()
HK.temp_root = HK.P.private_temp = lambda: root
running = []


def run(*args, ok=True):
    result = subprocess.run([PROGRAM, *map(str, args)], capture_output=True, encoding="utf-8", timeout=60)
    assert (result.returncode == 0) == ok, (args, result)
    return result.stdout.splitlines()


def rust_finds(place=root):
    return {Path(line.split("\t")[1]) for line in run("leftovers", place, backups)}


def shortened(path):
    """Windows 縮短過的寫法，例如 TEMPFO~1。使用者名稱較長時，系統給的暫存資料夾就是這樣。"""
    if not WIN:
        return path
    text = ctypes.create_unicode_buffer(1000)
    assert ctypes.windll.kernel32.GetShortPathNameW(str(path), text, 1000)
    return Path(text.value)


def rust_cleans():
    count, size = run("leftovers", "--clean", root, backups)[0].split("\t")
    return int(count), int(size)


def python_finds(place=root):
    return {path for path, _ in HK.find_leftovers(place)}


def start(*args, **options):
    process = subprocess.Popen(list(map(str, args)), stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8",
                               **options)
    running.append(process)
    return process


def start_rust(*args):
    process = start(PROGRAM, "hold-session", root, *args)
    folder = Path(process.stdout.readline().strip())
    assert folder.parent == work and folder.is_dir(), folder
    return process, folder


# 和真正的程式一樣：佔用解壓資料夾與工作資料夾、記下寫到一半的影片，並寫一份備份。
CODE = """
import json, sys
sys.path.insert(0, sys.argv[1])
from pathlib import Path
import housekeeping as H, project as PR
root, unpacked, backups, data = map(Path, sys.argv[2:6])
H.temp_root = H.P.private_temp = lambda: root
(unpacked / "assets").mkdir(parents=True)
(unpacked / "assets" / H.MARKER).write_text("x")
(unpacked / "big.bin").write_bytes(b"0" * 100000)
sys._MEIPASS = str(unpacked)
session = H.session()
part = root.parent / (unpacked.name + ".123.part.mp4")
part.write_bytes(b"0" * 5000)
session.note_part(part)
saver = H.Recovery(backups)
saver.save(lambda path: PR.dump(json.loads(data.read_text(encoding="utf-8")), path, bundle=False),
           root.parent / "python 的作品.mbproj")
print(session.dir, flush=True)
sys.stdin.read()
saver.clear()
H.close_session()
"""


def start_python(name, data):
    process = start(sys.executable, "-c", CODE, ROOT, root, root / name, backups, data)
    folder = Path(process.stdout.readline().strip())
    assert folder.parent == work, folder
    return process, folder


def kill(process):
    process.kill()
    process.wait()


def finish(process):
    process.stdin.close()
    assert process.wait(30) == 0


def until(what, check, seconds=30):
    limit = time.time() + seconds
    while not (result := check()):
        assert time.time() < limit, what
        time.sleep(0.05)
    return result


def link(path, target):
    """捷徑。Windows 的 junction 不需要系統管理員權限。"""
    if WIN:
        subprocess.run(["cmd", "/c", "mklink", "/J", str(path), str(target)], capture_output=True, check=True)
    else:
        path.symlink_to(target)


# ---------------------------------------------------------------- 素材

media = TMP / "素材"
media.mkdir()
photos = []
for i in range(3):
    pixels = np.random.default_rng(i).integers(0, 255, (48, 64, 3), np.uint8)
    photos.append(media / f"照片 {i}.png")
    Image.fromarray(pixels).save(photos[-1])
cache = root / "mirrorbeat_audio"                       # Python 版擷取好的片段放在共用的暫存
cache.mkdir()
clip, song = cache / "歌_1.00-9.00.wav", media / "整首 歌.mp3"
clip.write_bytes(os.urandom(4000)); song.write_bytes(os.urandom(9000))
DATA = {
    "output": {"w": 720, "h": 1280, "fill": "black", "fps": 24, "crf": 20, "target_frac": [0.4, 0.6, 0.3]},
    "plan": {"mode": 1, "beats_per_image": 3, "step": 0.75},
    "photos": [{"path": str(f), "name": f.name, "cx": 30.5 + i, "cy": 20.25, "r": 15.0, "conf": 0.75,
                "method": "manual", "beats": 4 if i else None, "skip": i == 2} for i, f in enumerate(photos)],
    "audio": {"path": str(clip), "source": str(song), "label": "歌  [1.00s → 9.00s]", "sel": [1.0, 9.0],
              "bpm": 120.0, "bpm_hint": 0.0, "duration": 8.0, "beats": [0.5 * i for i in range(16)]},
}
original, data = TMP / "作品.mbproj", TMP / "data.json"
PR.dump(DATA, original, bundle=False)
data.write_text(json.dumps(DATA), encoding="utf-8")
content = [f.read_bytes() for f in (*photos, clip, song)]


def check(path):
    """專案或備份的內容和原本的作品相同，而且素材都找得到。"""
    want, got = PR.load(original)[0], PR.load(path)
    assert not got[1], got[1]
    got = got[0]
    files = [Path(p["path"]) for p in got["photos"]] + [Path(got["audio"][key]) for key in ("path", "source")]
    assert [f.read_bytes() for f in files] == content
    for one in (want, got):
        one["photos"] = [{key: p[key] for key in ("name", "cx", "cy", "r", "conf", "beats", "skip")} for p in one["photos"]]
        one["audio"] = {key: one["audio"][key] for key in ("label", "sel", "bpm", "duration", "beats")}
    assert all(want[key] == got[key] for key in ("photos", "audio", "plan")), (want, got)
    return files


def pending():
    return HK.Recovery(backups).pending()


# ---------------------------------------------------------------- 執行中的不碰，正常結束不留東西

rust, rust_folder = start_rust(original, backups)
python, python_folder = start_python("_MEIone", data)
assert not rust_finds() and not python_finds(), "執行中的都不能清"
assert not run("backups", backups) and not pending(), "還在使用的備份不能搶走"
finish(rust); finish(python)
assert not list(work.iterdir()) and not list(backups.iterdir())
print("兩個版本認得彼此執行中的工作資料夾與備份，正常結束都不留東西")

# ---------------------------------------------------------------- Rust 當機，由 Python 清理與還原

rust, rust_folder = start_rust(original, backups)
python, python_folder = start_python("_MEItwo", data)
kill(rust)
assert python_finds() == {rust_folder} == rust_finds()
assert HK.clean_leftovers(root)[0] == 1 and not rust_folder.exists() and python_folder.exists()
(stem, path, project, when), = pending()
assert Path(project) == original and abs(time.time() - when) < 60
used = check(path)[3]                                   # 片段跟著備份走，工作資料夾清掉了也還在
assert used.is_relative_to(backups)
HK.Recovery(backups).discard(stem)                      # Python 還原之後繼續用那個片段，只刪掉備份本身
assert used.exists() and not rust_finds(), "Python 版的視窗還開著，片段可能正在用"
finish(python)
assert rust_finds() == {used.parent} and rust_cleans()[0] == 1 and not list(backups.iterdir())
print("Rust 當機後，Python 能清掉暫存並還原內容")

# ---------------------------------------------------------------- Python 當機，由 Rust 清理與還原

python, python_folder = start_python("_MEIthree", data)
alive, alive_folder = start_python("_MEIfour", data)
kill(python)
assert rust_finds() == {root / "_MEIthree", python_folder} == python_finds()
assert rust_finds(shortened(root)) == rust_finds(), "暫存資料夾是縮短的寫法時，結果也要一樣"
count, size = rust_cleans()
assert count == 2 and size >= 105000, (count, size)
assert not (TMP / "_MEIthree.123.part.mp4").exists() and (TMP / "_MEIfour.123.part.mp4").exists()
assert (root / "_MEIfour").exists() and alive_folder.exists() and clip.exists()
line, = run("backups", backups)
when, path, project = line.split("\t")
assert Path(project) == TMP / "python 的作品.mbproj" and time.strptime(when, "%Y-%m-%dT%H:%M:%S")
restored = TMP / "還原.mbproj"
assert run("restore-backup", root, backups, restored) == [f"5\t{sum(map(len, content))}"]
check(restored)
assert not run("backups", backups) and "沒有可以還原" in subprocess.run(
    [PROGRAM, "restore-backup", root, backups, TMP / "x.mbproj"], capture_output=True, encoding="utf-8").stderr
kill(alive)
assert rust_cleans()[0] == 2 and not list(work.iterdir())
print("Python 當機後，Rust 能清掉暫存並還原內容")

# 有素材找不到時先留著備份，之後還能再還原一次
photos[0].rename(TMP / "外接硬碟.png")
run("restore-backup", root, backups, TMP / "少一張.mbproj")
assert len(PR.load(TMP / "少一張.mbproj")[0]["photos"]) == 2 and len(run("backups", backups)) == 1
(TMP / "外接硬碟.png").rename(photos[0])
run("restore-backup", root, backups, TMP / "完整.mbproj")
check(TMP / "完整.mbproj")
assert not list(backups.iterdir())
print("素材暫時找不到時不會丟掉備份")

# ---------------------------------------------------------------- 輸出到一半當機

ffmpeg = shutil.which("ffmpeg")
if ffmpeg:
    videos = TMP / "影片"
    videos.mkdir()

    def interrupted(name):
        """輸出一支很長的影片，寫到一半時強制結束。回傳留在輸出位置旁邊的檔案。"""
        env = {**os.environ, "TMP": str(root), "TEMP": str(root), "TMPDIR": str(root)}
        process = start(PROGRAM, "render-stills", Path(ffmpeg).absolute(), videos / name, "720x1280", 30, 900,
                        photos[0], 30, 20, 15, env=env)
        part = until("開始寫影片", lambda: [f for f in videos.rglob("*.mp4") if f.stat().st_size])[0]
        assert part.parent.name.startswith(".mirrorbeat-export-") and not python_finds() and not rust_finds()
        kill(process)
        return part

    part = interrupted("一.mp4")
    until("Rust 清掉寫到一半的影片", lambda: rust_cleans()[0] == 1)    # FFmpeg 還要一會兒才放開檔案
    assert not list(videos.iterdir()) and not list(work.iterdir())
    part = interrupted("二.mp4")
    time.sleep(3)
    assert HK.clean_leftovers(root)[0] == 1 and not part.exists() and not list(work.iterdir())
    assert [f.name for f in videos.rglob("*")] == [part.parent.name], "Python 只認得影片，會留下空資料夾"
    print("輸出到一半當機，兩個版本都會刪掉寫到一半的影片")
else:
    print("略過輸出：找不到 FFmpeg")

# ---------------------------------------------------------------- 規則相同：隨機的資料夾，兩邊找到的一樣

shutil.rmtree(root)
rng = random.Random(20261225)
HOURS = (0, 0.1, 0.3, 0.9, 1.1, 23, 25, 9000)           # 分別落在 10 分鐘、1 小時、1 天的前後


lock = HK._lock(TMP / "sample.lock")
stale = (TMP / "sample.lock").read_text(encoding="utf-8").replace(str(os.getpid()), "999999", 1)    # 主人早就不在的鎖
lock.unlock()


def plant(place):
    """種出各種暫存資料夾，兩次的內容要一樣。回傳要一直持有的鎖。"""
    held = []
    letters = "abcdefghijklmnopqrstuvwxyz0123456789_"
    for index in range(400):
        text = lambda count, pool=letters: "".join(rng.choices(pool, k=count))
        kind = rng.choice(("work", "work", "trash", "_MEI", "_MEI", "legacy", "old", "other"))
        if kind == "work":
            folder = place / HK.WORK / f"{rng.randrange(1, 99999)}_{text(8, '0123456789abcdef')}"
        elif kind == "trash":
            folder = place / rng.choice(("", HK.WORK)) / f"{HK.TRASH}{text(10)}"
        elif kind == "old":
            folder = place / f"{rng.choice(('mirrorbeat_', 'mb_prev_'))}{text(rng.choice((7, 8, 8, 9)))}"
        elif kind == "other":
            folder = place / f"{rng.choice(('_ME', 'mirrorbeat', 'tmp', 'MB_'))}{text(8)}"
        else:
            folder = place / f"_MEI{index}"
        folder.mkdir(parents=True)
        (folder / "x").write_bytes(b"0" * rng.randrange(100))
        if kind == "_MEI" and rng.random() < 0.8:
            (folder / "assets").mkdir(); (folder / "assets" / HK.MARKER).write_text("x")
        if kind == "legacy":
            for part in ("PySide6", "cv2", "shiboken6"):
                if rng.random() < 0.9:
                    (folder / part).mkdir()
            if rng.random() < 0.9:
                (folder / "_pillow_heif.pyd").write_bytes(b"0")
        lock = rng.choice(("alive", "dead", "none")) if kind in ("work", "_MEI") else "none"
        if lock == "alive":
            held.append(HK._lock(folder / HK.LOCK))
        elif lock == "dead":
            (folder / HK.LOCK).write_text(stale, encoding="utf-8")
        if rng.random() < 0.1 and lock != "alive":
            (folder / HK.DEAD).touch()
        hours = rng.choice(HOURS)
        os.utime(folder, (time.time() - hours * 3600,) * 2)
    return held


state, found = rng.getstate(), []
for name, find in (("甲", python_finds), ("乙", rust_finds)):
    rng.setstate(state)
    place = TMP / name
    held = plant(place)
    first = {str(path.relative_to(place)) for path in find(place)}
    assert first == {str(path.relative_to(place)) for path in find(place)}, "只計算不刪，算幾次都一樣"
    found.append((first, held))
assert found[0][0] == found[1][0] and len(found[0][0]) > 80, found[0][0] ^ found[1][0]
for _, held in found:
    for lock in held:
        lock.unlock()
print(f"400 個隨機資料夾，兩邊都找出同樣的 {len(found[0][0])} 份殘留")

# 只有 Rust 才有的規則：測試版的工作資料夾也沒有鎖，放超過一天才算；不認得名稱的不碰
root.mkdir()
for name, old in (("mirrorbeat_rs_123", True), ("mirrorbeat_rs_123_4", True), ("mirrorbeat_rs_77", False),
                  ("mirrorbeat_rs_x1", True), (f"{HK.WORK}/備份", True)):
    folder = root / name
    folder.mkdir(parents=True)
    os.utime(folder, (1, 1) if old else None)
assert rust_finds() == {root / "mirrorbeat_rs_123", root / "mirrorbeat_rs_123_4"} and rust_cleans()[0] == 2

# 舊版單一執行檔還在執行：DLL 正被載入就不能清
if WIN:
    import ctypes
    import _ctypes
    busy = root / "_MEIbusy"
    for part in ("PySide6", "cv2", "shiboken6"):
        (busy / part).mkdir(parents=True)
    (busy / "_pillow_heif.pyd").write_bytes(b"0")
    shutil.copy2(Path(sys.base_prefix) / "python3.dll", busy / "python3.dll")
    os.utime(busy, (1, 1))
    library = ctypes.WinDLL(str(busy / "python3.dll"))
    assert not rust_finds() and rust_cleans() == (0, 0)
    _ctypes.FreeLibrary(library._handle)
    assert rust_finds() == {busy} and rust_cleans()[0] == 1 and not busy.exists()
print("舊版本留下的也認得，正在執行的不動")

# ---------------------------------------------------------------- 清單與捷徑不能指到別處

inside, outside = root / HK.WORK / "12_0123abcd", TMP / "使用者的資料夾"
(outside / "assets").mkdir(parents=True)
(outside / "assets" / HK.MARKER).write_text("x")
(outside / HK.DEAD).write_text("x")
kept = [outside / "assets" / HK.MARKER, outside / "照片.jpg", TMP / "影片.part.mp4", TMP / "影片.1.part.mov"]
staging = TMP / ".mirrorbeat-export-1-1"
staging.mkdir()
kept.append(staging / "照片.jpg")
for path in kept[1:]:
    path.write_text("使用者的檔案")
link(TMP / ".mirrorbeat-export-1-2", outside)
inside.mkdir(parents=True)
link(inside / "捷徑", outside)
link(root / "_MEIlink", outside)
link(root / HK.WORK / "13_0123abcd", outside)
link(root / f"{HK.TRASH}1", outside)
names = [*kept, staging, TMP / ".mirrorbeat-export-1-2", outside, outside / ".." / "影片.part.mp4",
         r"\\attacker.invalid\s\a.1.part.mp4", "//attacker.invalid/s/.mirrorbeat-export-1-1", 5, None, {}]
(inside / "parts.json").write_text(json.dumps([n if isinstance(n, (int, dict, type(None))) else str(n) for n in names]),
                                   encoding="utf-8")
(inside / HK.DEAD).touch()
assert rust_finds() == {inside} and rust_cleans()[0] == 1 and not inside.exists()
assert all(path.exists() for path in kept) and (root / "_MEIlink").exists()
real, moved = root / HK.WORK, TMP / "搬走的工作資料夾"
shutil.rmtree(real)
(moved / "14_0123abcd").mkdir(parents=True); (moved / "14_0123abcd" / HK.DEAD).touch()
link(real, moved)
assert not rust_finds() and rust_cleans() == (0, 0) and (moved / "14_0123abcd").exists()
print("被改過的清單和捷徑都不會讓清理動到別處的檔案")

for process in running:
    assert process.poll() is not None
shutil.rmtree(TMP, ignore_errors=True)
print("\n全部通過")
