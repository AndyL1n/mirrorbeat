"""
音樂素材庫測試：入庫、重複使用、多個片段、編輯、改名、刪除、與專案的關係。
只用合成素材，素材庫也放在測試自己的資料夾。
"""
import json, os, shutil, subprocess, sys, tempfile, time, wave
os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
for _s in (sys.stdout, sys.stderr):
    _s.reconfigure(encoding="utf-8", errors="replace")
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
TMP = Path(tempfile.mkdtemp(prefix="mb_test_"))

import numpy as np
from PySide6.QtCore import QSettings, Qt, QTimer
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QDialog

app = QApplication([])
import gui as G
import trimdialog as T
import musiclib as ML
A, P, PR, HK = G.A, G.P, G.PR, G.HK
FF = P.find_ffmpeg()
G.MusicPlayer.VOLUME = 0.0
G.QSettings = lambda *a: QSettings(str(TMP / "s.ini"), QSettings.Format.IniFormat)
HK.recovery_dir = lambda: TMP / "data" / "recovery"
cache = TMP / "cache"; cache.mkdir()
A.cache_dir = lambda: cache


def pump(cond, timeout=60, label=""):
    t0 = time.time()
    while not cond():
        QApplication.processEvents()
        if time.time() - t0 > timeout:
            raise TimeoutError(label)
        time.sleep(0.005)
    QApplication.processEvents()


def song(name, freq, secs=20, bpm=120):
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


one, two = song("one.wav", 220), song("two.wav", 330, bpm=100)

# ---------------------------------------------------------------- 資料層
lib = ML.MusicLibrary(HK.music_dir())
assert lib.tracks() == [] and lib.stats() == (0, 0, 0)
t = lib.add(one, FF)
assert t["title"] == "one" and abs(t["duration"] - 20) < .05
assert lib.source_path(t).read_bytes() == one.read_bytes(), "要保存完整的原始檔"
copy = TMP / "renamed.wav"; shutil.copy(one, copy)
assert lib.add(copy, FF)["id"] == t["id"] and len(lib.tracks()) == 1, "內容相同不重複存"
assert lib.add(lib.source_path(t), FF)["id"] == t["id"]

seg = A.extract(one, 2, 8, TMP / "seg.wav", FF)
c1 = lib.save_clip(t["id"], 2, 8, seg)
c2 = lib.save_clip(t["id"], 4, 8, seg, "副歌")
assert (c1["name"], c2["name"]) == ("片段 1", "副歌") and len(lib.track(t["id"])["clips"]) == 2
assert lib.save_clip(t["id"], 2, 8, seg)["id"] == c1["id"], "同一段不重複存"
lib.set_analysis(t["id"], c1["id"], (2, 8), 120, 0, np.arange(12) * .5, 6.0)
assert len(lib.clip(t["id"], c1["id"])["beats"]) == 12
lib.set_analysis(t["id"], c1["id"], (0, 5), 99, 0, [1], 5.0)
assert lib.clip(t["id"], c1["id"])["bpm"] == 120, "段落對不上的分析結果不能寫入"
old = lib.clip_file(t["id"], c1["id"], FF)
e = lib.save_clip(t["id"], 1, 9, A.extract(one, 1, 9, TMP / "seg2.wav", FF), "改過", replace=c1["id"])
assert e["id"] == c1["id"] and (e["start"], e["end"], e["name"], e["beats"]) == (1, 9, "改過", []) and not old.exists()
f = lib.clip_file(t["id"], c1["id"], FF); f.unlink()
f = lib.clip_file(t["id"], c1["id"], FF)
assert abs(A.probe_duration(f, FF) - 8) < .05, "片段檔不見了要能從原始檔重剪"
lib.rename(t["id"], "", "  新  曲名 "); lib.rename(t["id"], c2["id"], "")
assert lib.track(t["id"])["title"] == "新 曲名" and lib.clip(t["id"], c2["id"])["name"] == "副歌"

# 影片只留聲音、壞檔案不留殘骸、一首壞掉不影響其他首
mp4 = TMP / "clip.mp4"
subprocess.run([FF, "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=3", "-i", str(two), "-t", "3",
                "-c:a", "aac", str(mp4)], check=True, **P._no_window())
v = lib.add(mp4, FF)
assert v["file"] == "source.mka" and abs(v["duration"] - 3) < .2
bad = TMP / "bad.mp3"; bad.write_bytes(b"not audio" * 100)
n = len(list(HK.music_dir().iterdir()))
try:
    lib.add(bad, FF); raise SystemExit("壞檔案應該要失敗")
except RuntimeError:
    pass
assert len(list(HK.music_dir().iterdir())) == n, "失敗後不能留下空資料夾"


def cancel(_):
    raise P.Cancelled()


try:
    lib.add(two, FF, progress=cancel); raise SystemExit("應該要中止")
except P.Cancelled:
    pass
(HK.music_dir() / v["id"] / "track.json").write_text("{broken")
assert [x["id"] for x in lib.tracks()] == [t["id"]]
assert lib.add(mp4, FF)["id"] == v["id"], "重新加入就能修復"
lib.remove(v["id"]); assert not (HK.music_dir() / v["id"]).exists()

# YouTube：認得各種網址；下載過的不再下載
for u in ("https://www.youtube.com/watch?v=abcdefghijk&t=3", "https://youtu.be/abcdefghijk?si=x",
          "https://m.youtube.com/shorts/abcdefghijk", "https://www.youtube.com/live/abcdefghijk"):
    assert A.video_id(u) == "abcdefghijk", u
assert A.video_id("https://example.com/watch?v=abcdefghijk") == "" == A.video_id("https://youtu.be/")
print("素材庫資料 OK")

# ---------------------------------------------------------------- 介面
said = []
for k in ("information", "warning", "critical"):
    setattr(G.QMessageBox, k, staticmethod(lambda p, title, m, *a: said.append(m)))
answer = [G.QMessageBox.StandardButton.Yes]
G.QMessageBox.question = staticmethod(lambda *a: (said.append(a[2]), answer[0])[1])
w = G.Main(); w.show()
box = w.musicbox
assert box.tree.topLevelItemCount() == 1 and "1 首" in box.lb.text()


def in_dialog(act, url=None, **kw):
    """開取樣視窗並在載入完成後執行 act(視窗)。"""
    seen, err = [], []

    def step():
        d = next((x for x in QApplication.topLevelWidgets() if isinstance(x, T.AudioTrimDialog) and x.isVisible()), None)
        if d and d.b_play.isEnabled():
            timer.stop(); seen.append(d)
            try:
                act(d)
            except BaseException as e:
                err.append(e); d.reject()
    timer = QTimer(); timer.timeout.connect(step); timer.start(20)
    kw.pop("call", w.open_trim)(**({"url": url} if url else {}), **kw)
    if err:
        raise err[0]
    assert seen, "視窗沒有載入完成"


def analysed():
    pump(lambda: not w._busy() and w.beat_times is not None, 60, "拍點分析")


# 從檔案匯入：整首和片段都入庫，並且用在專案
def pick(d):
    d.wave.set_selection(3, 11); d.ed_name.setText("主歌"); d.accept()


in_dialog(pick, source=str(two))
analysed()
tid, cid = w.audio_clip
t2 = lib.track(tid)
assert t2["title"] == "two" and [c["name"] for c in t2["clips"]] == ["主歌"] and w.audio_sel == (3.0, 11.0)
assert lib.owner(w.audio_src) == tid and lib.owner(w.audio) is None, "專案用的是自己的一份片段"
assert box.selected() == (tid, cid) and not box.b_keep.isVisibleTo(box)
pump(lambda: lib.clip(tid, cid)["beats"], 5, "記住拍點")

# 取消也會留下整首；只存到素材庫不影響專案
three = song("three.wav", 440)
in_dialog(lambda d: d.reject(), source=str(three))
assert len(lib.tracks()) == 3 and w.audio_clip == (tid, cid)
before = w.audio
in_dialog(lambda d: (d.wave.set_selection(12, 18), d.b_store.click()), call=w.trim_track, tid=tid, cid="")
assert len(lib.track(tid)["clips"]) == 2 and w.audio == before and w.audio_clip == (tid, cid)

# 編輯片段：預設覆蓋；取消勾選就另存一份
def edit(d):
    assert d.cb_replace.isChecked() and d.ed_name.text() == "主歌" and tuple(d.wave.sel) == (3, 11), (d.cb_replace.isChecked(), d.ed_name.text(), d.wave.sel)
    d.wave.set_selection(4, 10); d.b_store.click()


in_dialog(edit, call=w.trim_track, tid=tid, cid=cid)
assert (lib.clip(tid, cid)["start"], lib.clip(tid, cid)["name"], len(lib.track(tid)["clips"])) == (4, "主歌", 2)
assert Path(w.audio).exists() and w.audio_sel == (3.0, 11.0), "改素材庫的片段不影響專案"
in_dialog(lambda d: (d.cb_replace.setChecked(False), d.wave.set_selection(0, 5), d.b_store.click()),
          call=w.trim_track, tid=tid, cid=cid)
assert len(lib.track(tid)["clips"]) == 3 and lib.clip(tid, cid)["start"] == 4

# 重複使用：有記住拍點就不必重新分析，BPM 設定跟著片段
one_c = next(c for c in lib.track(t["id"])["clips"] if c["name"] == "副歌")
w.sp_bpm.setValue(77)
w.use_clip(t["id"], one_c["id"]); analysed()
assert w.sp_bpm.value() == 0 and w.audio_sel == (4, 8) and "新 曲名" in w.lb_audio.text()
pump(lambda: lib.clip(t["id"], one_c["id"])["beats"], 5)
runs = []; real = w.analyse_beats
w.analyse_beats = lambda: runs.append(1)
w.use_clip(t["id"], one_c["id"])
assert not runs and len(w.beat_times) == len(lib.clip(t["id"], one_c["id"])["beats"])
w.analyse_beats = real
w._commit_history()
# 分析到一半換歌，舊結果不能蓋掉新的
w.use_clip(tid, cid); w.use_clip(t["id"], one_c["id"]); want = list(w.beat_times)
t0 = time.time()
while time.time() - t0 < 2.5: QApplication.processEvents(); time.sleep(.01)
assert list(w.beat_times) == want and w.audio_clip == (t["id"], one_c["id"])
print("匯入、編輯、重複使用 OK")

# YouTube：第二次貼同一個連結直接用素材庫的
calls = []


def fake(url, ffmpeg=None, outdir=None, progress=None):
    calls.append(url); progress("下載中… 50%")
    f = cache / "abcdefghijk.wav"; shutil.copy(song("yt.wav", 550), f)
    return f, "<b>網路歌曲</b>", 20.0


A.download_audio = fake
in_dialog(lambda d: d.reject(), url="https://youtu.be/abcdefghijk")
in_dialog(lambda d: d.reject(), url="https://www.youtube.com/watch?v=abcdefghijk")
yt = lib.find_youtube("abcdefghijk")
assert len(calls) == 1 and yt["title"] == "<b>網路歌曲</b>" and not (cache / "abcdefghijk.wav").exists()
it = next(x for x in box._tops() if box._key(x)[0] == yt["id"])
assert it.text(0) == yt["title"] and "<b>" not in it.toolTip(0), "曲名不能當成 HTML"

# 下載到一半取消：不入庫
import threading
gate = threading.Event()


def slow(url, ffmpeg=None, outdir=None, progress=None):
    gate.wait(10); progress("下載中…"); raise AssertionError("取消後不該繼續")


A.download_audio = slow
QTimer.singleShot(200, lambda: next(x for x in QApplication.topLevelWidgets()
                                    if isinstance(x, T.AudioTrimDialog) and x.isVisible()).reject())
n_err = len(said)
w.open_trim(url="https://youtu.be/zzzzzzzzzzz")
assert w._trims[-1].threads(); gate.set()
pump(lambda: not w._trims[-1].threads(), 10)
assert lib.find_youtube("zzzzzzzzzzz") is None and len(said) == n_err
print("YouTube 入庫與取消 OK")

# 搜尋、改名、一次加入多首
w.show_music_library(); w.activateWindow()
box.ed.setText("主歌")
assert [x.text(0) for x in box._tops() if not x.isHidden()] == ["two"]
assert sum(not box._tops()[i].isHidden() for i in range(4)) == 1
box.ed.clear()
box.reload((tid, cid)); box.tree.setFocus(); box._rename()
ed = box.tree.findChild(G.QLineEdit); ed.setText("新名字"); QTest.keyClick(ed, Qt.Key.Key_Return)
pump(lambda: lib.clip(tid, cid)["name"] == "新名字" and box.selected() == (tid, cid), 5)
assert w.audio_clip == (t["id"], one_c["id"]), "按 Enter 確認改名不能順便換掉專案的音樂"
many = [song(f"m{i}.wav", 600 + i * 50, 3) for i in range(3)]
w.add_music([str(x) for x in many] + [str(bad)])
pump(lambda: not box._worker.isRunning() and said and "bad.mp3" in said[-1], 20)
assert len(lib.tracks()) == 7

# 復原會連片段的標示一起還原；清快取不會刪掉使用中的音訊，也不碰素材庫
w.use_clip(tid, cid); analysed(); w._commit_history()
stay = {Path(w.audio), *(Path(p) for p in w.audio_in_use())}
(cache / "junk.wav").write_bytes(b"x")
size = lib.stats()
A.clear_cache(w.audio_in_use())
assert not (cache / "junk.wav").exists() and all(p.exists() for p in stay) and lib.stats() == size
w.undo(); assert w.audio_clip == (t["id"], one_c["id"]); w.redo(); assert w.audio_clip == (tid, cid)

# 刪除：回答「否」不動；刪掉使用中的整首，專案仍能重新選取並完整存檔
answer[0] = G.QMessageBox.StandardButton.No
w.remove_music(tid, ""); assert lib.track(tid)
answer[0] = G.QMessageBox.StandardButton.Yes
w._mark_clean(); steps = len(w._undo)
w.remove_music(t["id"], one_c["id"]); assert lib.clip(t["id"], one_c["id"]) is None and lib.track(t["id"])
w.remove_music(tid, "")
assert lib.track(tid) is None and not w.is_dirty() and len(w._undo) == steps, said[-1]
assert Path(w.audio_src).exists() and Path(w.audio).exists() and w.b_retrim.isEnabled()
proj = TMP / "p.mbproj"
assert w._write_project(proj), said[-1]
d, miss = PR.load(proj)
assert not miss and d["audio"]["source"] and Path(d["audio"]["source"]).read_bytes() == two.read_bytes()

# 舊專案的音樂可以收藏進來
w.new_project(); w.open_project(str(proj))
assert w.audio_clip is None and box.b_keep.isVisibleTo(box)
box.b_keep.click()
assert w.audio_clip and lib.track(w.audio_clip[0])["title"] == "two" and not box.b_keep.isVisibleTo(box)
assert lib.clip(*w.audio_clip)["beats"]
print("刪除、收藏與專案 OK")

# 試聽與專案播放不會疊在一起
box.reload((yt["id"], "")); box.toggle()
pump(lambda: w.audition.playing, 10, "試聽")
w.toggle_music(); pump(lambda: w.music.playing and not w.audition.playing, 10)
box.toggle(); pump(lambda: w.audition.playing and not w.music.playing, 10)
box.toggle(); assert not w.audition.playing
w.remove_music(yt["id"], ""); assert lib.track(yt["id"]) is None, "試聽過的要刪得掉"
w._mark_clean(); w.close()
HK.close_session(); shutil.rmtree(TMP, ignore_errors=True)
print("\n全部通過")
