"""資安回歸測試：惡意專案檔、偽裝的媒體檔、目前目錄裡的假執行檔、標籤注入。只用合成資料。"""
import json, os, shutil, subprocess, sys, tempfile
os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
for _s in (sys.stdout, sys.stderr):
    _s.reconfigure(encoding="utf-8", errors="replace")
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
TMP = Path(tempfile.mkdtemp(prefix="mb_test_"))

import numpy as np
import audiolib as A
import housekeeping as HK
import overlay as OV
import pipeline as P
import project as PR

bad = []


def check(name, ok, info=""):
    print(("  OK   " if ok else "  FAIL ") + name, "" if ok else str(info)[:300])
    if not ok:
        bad.append(name)


FF = P.find_ffmpeg()
exe = "ffmpeg.exe" if os.name == "nt" else "ffmpeg"

# 1. 目前目錄裡的假 ffmpeg 不能被選到（雙擊專案檔時，目前目錄就是專案所在的資料夾）
trap = TMP / "trap"; trap.mkdir(); (trap / exe).write_bytes(b"MZ"); os.chmod(trap / exe, 0o755)
cwd, path = os.getcwd(), os.environ["PATH"]
os.chdir(trap)
os.environ["PATH"] = os.pathsep.join([".", "", path])
got = P.find_ffmpeg()
os.chdir(cwd); os.environ["PATH"] = path
check("不執行目前目錄裡的 ffmpeg", got and Path(got).is_absolute() and not Path(got).samefile(trap / exe), got)

# 2. 專案檔：路徑跳脫、網路路徑、不是媒體的檔案、離譜的數值
proj = TMP / "p" / "x.mbproj"; proj.parent.mkdir()
secret = TMP / "secret.jpg"; secret.write_bytes(b"x")
text = TMP / "id_rsa.txt"; text.write_text("private")
touched = []
real = Path.exists
Path.exists = lambda self, **k: (touched.append(str(self)), real(self, **k))[1]


def load(**over):
    d = {"format": PR.FORMAT, "version": PR.VERSION, "photos": [], "audio": None,
         "output": {"w": 1080, "h": 1920, "fill": "blur", "fps": 30, "crf": 18},
         "plan": {"mode": 0, "beats_per_image": 2, "offset": 0, "step": .5, "fit": True, "fill_audio": False}}
    d.update(over)
    proj.write_text(json.dumps(d), encoding="utf-8")
    out = PR.load(proj)[0]
    PR.audit(proj)
    return out


check("相對路徑不能跳出專案資料夾", not load(photos=[{"rel": "../secret.jpg"}])["photos"])
check("相對路徑不能是絕對路徑", not load(photos=[{"rel": str(secret)}])["photos"])
touched.clear()
r = load(photos=[{"path": r"\\attacker.example\s\a.jpg"}, {"path": "//attacker.example/s/a.jpg"},
                 {"rel": r"\\attacker.example\s\a.jpg"}, {"path": r"\\?\UNC\attacker.example\s\a.jpg"}],
         audio={"path": r"\\attacker.example\s\a.wav", "source": r"\\attacker.example\s\b.wav"})
check("不連線到專案指定的網路位置", not r["photos"] and not [t for t in touched if "attacker" in t], touched)
Path.exists = real
check("只接受媒體檔", load(audio={"path": str(text)})["audio"] is None)
wav = TMP / "a.wav"; wav.write_bytes(b"RIFF")
r = load(audio={"path": str(wav), "source": str(text), "bpm": 1e999, "duration": -5, "beats": ["x", None]})
check("音源不能夾帶別的檔案", r["audio"] and not r["audio"].get("source"), r["audio"])
check("壞掉的拍點會被丟掉", not r["audio"].get("beats"), r["audio"])
r = load(photos=[{"path": str(secret), "cx": 1, "cy": 1, "r": 1e-9}, {"path": str(secret), "cx": float("nan"), "cy": 1, "r": 9},
                 {"path": str(secret), "cx": 1, "cy": 1, "r": 50, "beats": 10**9, "conf": "x"}],
         output={"w": 10**9, "h": -4, "fps": "abc", "crf": 1e400, "fill": "<b>", "target_frac": [0, 0, 1e30],
                 "texts": {"title": {"on": True, "text": "x" * 10**6, "size": 1e9, "x": float("inf"), "color": "url(x)"}}},
         plan={"beats_per_image": 0, "fx": {"zoom": 1e9, "trans": "evil", "trans_len": None}, "fade": {"in": -1}})
check("離譜的圓會重新偵測", [p.get("r") for p in r["photos"]] == [None, None, 50.0], r["photos"])
o, pl, t = r["output"], r["plan"], r["output"]["texts"]["title"]
check("輸出數值有上下限", 64 <= o["w"] <= 7680 and 64 <= o["h"] <= 7680 and o["fps"] == 30 and 0 <= o["crf"] <= 51
      and o["fill"] == "blur" and o["target_frac"][2] <= 10, o)
check("文字與效果有上下限", t["size"] <= 40 and 0 <= t["x"] <= 1 and len(t["text"]) <= 500 and t["color"] == "#ffffff"
      and pl["beats_per_image"] == 1 and pl["fx"]["zoom"] <= 30 and pl["fx"]["trans"] == "none" and pl["fade"]["in"] >= 0, (t, pl))
for junk in ("[]", "{}", '{"format":"mirror-beat-edit","photos":5}', "[" * 100000):
    proj.write_text(junk)
    try:
        PR.load(proj); ok = '"photos":5' in junk
    except ValueError:
        ok = True
    except Exception as e:
        ok = False; print("   ", type(e))
    check(f"格式錯誤的專案檔會被拒絕 {junk[:12]}", ok)

# 3. 存檔不能刪掉 _assets 資料夾裡不是本程式放的檔案
ad = proj.with_name("x_assets"); ad.mkdir()
(ad / "我的筆記.txt").write_text("x"); (ad / "0009_old.jpg").write_text("x")
PR.dump({"output": {}, "plan": {}, "photos": []}, proj)
check("存檔不會誤刪別人的檔案", (ad / "我的筆記.txt").exists() and not (ad / "0009_old.jpg").exists())

# 4. 偽裝成照片的其他格式（EPS 會叫出 Ghostscript）
eps = TMP / "evil.jpg"
eps.write_bytes(b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 9 9\n%%EndComments\n(x) print\n%%EOF\n")
from PIL import Image
opened = []
Image.init(); fac = Image.OPEN["EPS"][0]
Image.OPEN["EPS"] = (lambda *a: (opened.append(1), fac(*a))[1], Image.OPEN["EPS"][1])
try:
    P.load_bgr(eps); ok = False
except Exception:
    ok = not opened
check("不用 EPS 解碼器開啟偽裝的照片", ok)
for fmt, ext in (("JPEG", "jpg"), ("PNG", "png"), ("WEBP", "webp"), ("BMP", "bmp"), ("TIFF", "tif"), ("HEIF", "heic")):
    f = TMP / f"ok.{ext}"; Image.new("RGB", (64, 48), (10, 200, 30)).save(f, format=fmt)
    check(f"正常的 {fmt} 仍然讀得到", P.load_bgr(f).shape == (48, 64, 3) and P.load_thumb(f)[1] == (64, 48))

# 5. ffmpeg：偽裝成音樂的播放清單不能連網；檔名有引號也能輸出
m3u = TMP / "song.mp3"
m3u.write_text("#EXTM3U\n#EXT-X-TARGETDURATION:9\n#EXTINF:9,\nhttp://127.0.0.1:9/x.ts\n#EXT-X-ENDLIST\n")
import socket, threading, time
srv = socket.socket(); srv.bind(("127.0.0.1", 0)); srv.listen(1); srv.settimeout(4); hits = []
def listen():
    try:
        c, _ = srv.accept(); hits.append(1); c.close()
    except OSError:
        pass
th = threading.Thread(target=listen); th.start()
m3u.write_text(m3u.read_text().replace(":9/x", f":{srv.getsockname()[1]}/x"))
for fn in (lambda: A.waveform(m3u, FF), lambda: A.extract(m3u, 0, 1, TMP / "o.wav", FF), lambda: A.probe_duration(m3u, FF)):
    try: fn()
    except RuntimeError: pass
srv.close(); th.join()
check("偽裝成音樂的播放清單不會連網", not hits)
q = TMP / "O'Brien"; q.mkdir(); fr = q / "a'b.png"; P.save_bgr(fr, np.zeros((64, 64, 3), np.uint8))
subprocess.run([FF, "-v", "error", "-f", "lavfi", "-i", "sine=d=1", str(q / "s.wav")], **P._no_window())
P.write_concat([fr], [(0, 1)], q / "c.txt")
try:
    P.run_ffmpeg(FF, q / "c.txt", q / "s.wav", q / "o.mp4", 30, 30, total_seconds=1); ok = True
except RuntimeError as e:
    ok = False; print(e)
check("路徑有單引號也能輸出", ok)

# 6. 網址
for u, want in (("https://www.youtube.com/watch?v=abc", True), ("https://youtu.be/abc", True), ("https://music.youtube.com/x", True),
                ("https://evil.example/youtube.com/x", False), ("https://youtube.com.evil.example/", False),
                ("https://youtube.com@evil.example/", False), ("http://127.0.0.1/", False), ("file:///c:/x", False)):
    check(f"網址 {u}", A.is_youtube(u) == want)
try:
    A.download_audio("http://127.0.0.1:9/x", FF); ok = False
except ValueError:
    ok = True
check("不是 YouTube 的網址直接拒絕", ok)

# 7. 介面不把外來文字當 HTML（<img src="\\server\x"> 會讓 Windows 送出登入憑證）
from PySide6.QtWidgets import QApplication, QLabel, QListWidgetItem
from PySide6.QtCore import QSettings, Qt
app = QApplication([])
import gui as G
G.QSettings = lambda *a: QSettings(str(TMP / "s.ini"), QSettings.Format.IniFormat)
HK.recovery_dir = lambda: TMP / "rec"
evil = '<img src="//attacker.example/x.png">'
w = G.Main()
check("音樂名稱以純文字顯示", w.lb_audio.textFormat() == Qt.TextFormat.PlainText)
c = G.Clip(secret); c.orig_name = evil
it = QListWidgetItem(); it.setData(Qt.ItemDataRole.UserRole, c); w.list.addItem(it); w._renumber()
check("提示框的檔名有跳脫", "<img" not in it.toolTip(), it.toolTip())
from trimdialog import AudioTrimDialog
import trimdialog as T
check("取樣視窗與主視窗用同一個安全的訊息框", T.QMessageBox is G.QMessageBox)
seen = []
G.QMessageBox.exec = lambda self: (seen.append(self.textFormat()), 0)[1]
G.QMessageBox.warning(None, "t", evil)
check("訊息框以純文字顯示", seen == [Qt.TextFormat.PlainText], seen)
w._mark_clean(); w.close()

# 8. 清理：不跟著連結走，也不刪清單裡指到別處的檔案
root = TMP / "temp"; (root / HK.WORK / "s1").mkdir(parents=True)
vict = TMP / "important.part.mp4"; vict.write_text("x")
(root / HK.WORK / "s1" / "parts.json").write_text(json.dumps([str(vict), r"\\attacker.example\s\a.1.part.mp4"]))
os.utime(root / HK.WORK / "s1", (1, 1))
target = TMP / "target"; (target / "assets").mkdir(parents=True); (target / "assets" / HK.MARKER).write_text("x"); (target / "keep").write_text("x")
link = root / "_MEIlink"
made = subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(target)], capture_output=True).returncode == 0 if os.name == "nt" \
    else (os.symlink(target, link), True)[1]
os.utime(target, (1, 1))
HK.clean_leftovers(root)
check("不刪名稱不符的影片", vict.exists())
check("不跟著連結刪到別處", made and (target / "keep").exists() and link.exists())

# 9. 音樂素材庫：索引檔被改過也不能讀到或刪到別處
import musiclib as ML
lib = ML.MusicLibrary(TMP / "music")
tid = "f_" + "a" * 24
d = lib.root / tid; d.mkdir(parents=True)
outside = TMP / "outside.wav"; outside.write_bytes(b"x"); (d / "source.wav").write_bytes(b"x"); (d / "mine.txt").write_text("x")
idx = lambda **k: (d / "track.json").write_text(json.dumps({"version": 1, "title": "t", "file": "source.wav", **k}))
idx(file="../../outside.wav"); check("索引不能指到素材庫外的檔案", lib.tracks() == [])
idx(clips=[{"id": "bbbbbbbb", "start": 0, "end": 1, "file": "../../outside.wav"}, {"id": "../x", "start": 0, "end": 1},
           {"id": "cccccccc", "start": 5, "end": 1}, "junk"])
c = lib.tracks()[0]["clips"]
check("片段的檔名與起訖點都有檢查", [(x["id"], x["file"]) for x in c] == [("bbbbbbbb", "")], c)
lib.remove_clip(tid, "bbbbbbbb"); check("刪除片段不影響別處的檔案", outside.exists())
lib.remove(tid); check("刪除歌曲只刪自己的檔案", (d / "mine.txt").exists() and not (d / "source.wav").exists())
try:
    lib.remove("../temp"); ok = False
except ValueError:
    ok = True
check("歌曲代號不能是路徑", ok)
real = TMP / "real"; real.mkdir(); (real / "source.wav").write_bytes(b"x")
lnk = lib.root / ("f_" + "b" * 24)
made = subprocess.run(["cmd", "/c", "mklink", "/J", str(lnk), str(real)], capture_output=True).returncode == 0 if os.name == "nt" \
    else (os.symlink(real, lnk), True)[1]
lib.remove(lnk.name); check("刪除時不跟著連結走", made and (real / "source.wav").exists())

HK.close_session(); shutil.rmtree(TMP, ignore_errors=True)
print("\n" + ("全部通過" if not bad else f"{len(bad)} 項失敗：{bad}"))
sys.exit(bool(bad))
