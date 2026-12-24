"""
新功能測試：編碼器、殘留清理、當機復原、檢查偵測、個別照片、節拍效果、淡化、文字、即時預覽。
只用合成素材，不碰使用者的設定、暫存與檔案。
"""
import json, os, random, subprocess, sys, tempfile, time, wave
os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
for _s in (sys.stdout, sys.stderr):
    _s.reconfigure(encoding="utf-8", errors="replace")
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
TMP = Path(tempfile.mkdtemp(prefix="mb_test_")).resolve()      # 展開 Windows 的縮短路徑，前後才比對得起來

import cv2
import numpy as np
from PySide6.QtCore import QEvent, QPointF, QSettings, Qt
from PySide6.QtGui import QMouseEvent
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QMessageBox

import encoders as E
import fx as FX
import housekeeping as HK
import overlay as OV
import pipeline as P
import project as PR

app = QApplication([])
FF = P.find_ffmpeg()
quiet = lambda *_: None


def pump(cond, timeout=60, label=""):
    t0 = time.time()
    while not cond():
        QApplication.processEvents()
        if time.time() - t0 > timeout:
            raise TimeoutError(label)
        time.sleep(0.004)
    QApplication.processEvents()


def settle(sec=0.2):
    t0 = time.time()
    while time.time() - t0 < sec:
        QApplication.processEvents(); time.sleep(0.004)


def frames(path, w, h):
    raw = subprocess.run([FF, "-loglevel", "error", "-i", str(path), "-vf",
                          "scale=in_color_matrix=bt709:in_range=tv:out_range=pc", "-f", "rawvideo",
                          "-pix_fmt", "bgr24", "-"], capture_output=True, **P._no_window()).stdout
    return np.frombuffer(raw, np.uint8).reshape(-1, h, w, 3)


# ---------------------------------------------------------------- 拍數分配
rng = random.Random(1)
for _ in range(3000):
    n, last = rng.randint(1, 40), rng.randint(2, 200)
    grid = [i * 0.5 for i in range(last + 1)]
    holds = [rng.choice([None, 1, 3, 16]) for _ in range(n)]
    for fit in (False, True):
        try:
            sp = P.build_plan(grid, last * 0.5, n, 2, 0, fit, False, quiet, holds)
        except RuntimeError:
            continue
        assert all(b > a for a, b in sp) and all(x[1] == y[0] for x, y in zip(sp, sp[1:])), (n, last, holds, sp)
        assert all(b in grid for _, b in sp)
        if fit and n <= last:
            assert len(sp) == n and sp[-1][1] == grid[-1], "鋪滿整首：每張都要用到，也要到結尾"
        if not fit:
            assert all(abs(b - a - (h or 2) * 0.5) < 1e-9 for (a, b), h in zip(sp, holds))
sp = P.build_plan_uniform(60, 3, beats_per_image=2, step=1.0, holds=[None, 4, 1], log=quiet)
assert sp == [(0, 1), (1, 3), (3, 3.5)], sp
print("個別拍數分配 OK")

# ---------------------------------------------------------------- 效果時間表
tl = FX.Timeline([(0, 1), (1, 2), (2, 3)], [i * 0.25 for i in range(12)],
                 {"on": True, "zoom": 10, "flash": 50, "when": "beat", "trans": "fade", "trans_len": 0.2})
assert all(b - a >= FX.FLASH_GAP for a, b in zip(tl.flashes, tl.flashes[1:])), "閃光不能太密"
i, prev, mix, zoom, flash = tl.at(1.1)
assert (i, prev) == (1, 0) and abs(mix - 0.5) < 1e-6 and 1 < zoom < 1.1
assert abs(tl.at(0.5)[3] - 1.10) < 1e-6, "正踩在拍點上要放到最大"
assert FX.Timeline([(0, 1), (1, 2)], [0, .5], None).at(1.0) == (1, None, 1.0, 1.0, 0.0)
a, b = np.zeros((40, 60, 3), np.uint8), np.full((40, 60, 3), 200, np.uint8)
assert FX.compose(a, None, 1.0, 1.0, 0.0, "none", (30, 20)) is a, "沒效果時不能動到像素"
assert abs(int(FX.compose(b, a, 0.5, 1, 0, "fade", (0, 0))[5, 5, 0]) - 100) <= 1
s = FX.compose(b, a, 0.3, 1, 0, "slide", (0, 0)); assert s[5, 0, 0] == 0 and s[5, -1, 0] == 200
dot = a.copy(); dot[10:13, 20:23] = 255
z = FX.compose(dot, None, 1, 1.3, 0, "none", (21, 11))[:, :, 0]
ys, xs = np.nonzero(z > 127); assert abs(xs.mean() - 21) < 0.6 and abs(ys.mean() - 11) < 0.6, "放大要以主體為中心"
order = [f[0, 0, 0] for f in FX.stream(FX.Timeline([(k * .1, k * .1 + .1) for k in range(20)]), 30,
         lambda i: (time.sleep(rng.random() * .01), np.full((2, 2, 3), i, np.uint8))[1], lambda f, i, t: f, (1, 1))]
assert order == [min(19, int(k / 3 + 1e-6)) for k in range(60)], order
print("節拍效果 OK")

# ---------------------------------------------------------------- 文字
import datetime as dt
assert OV.format_time("yyyy.MM.dd HH:mm summer", dt.datetime(2026, 1, 2, 3, 4)) == "2026.01.02 03:04 summer"
T = OV.merged({"title": {"on": True, "text": "標題 Ab", "secs": 1.0, "x": 0.3, "y": 0.7}})
item = OV.visible(T, "", 0.5)
assert item and not OV.visible(T, "", 1.0) and OV.visible(T, "", None)
gray = np.full((800, 600, 3), 90, np.uint8)
lay = OV.Layers(600, 800); done = lay.apply(gray, item)
assert (gray == 90).all(), "不能改到原本的畫格"
ys, xs = np.nonzero((done != 90).any(2)); assert abs(xs.mean() / 600 - .3) < .03 and abs(ys.mean() / 800 - .7) < .03
half = lay.apply(np.full((400, 300, 3), 90, np.uint8), item)
diff = np.abs(cv2.resize(done, (300, 400), interpolation=cv2.INTER_AREA).astype(int) - half).mean()
assert diff < 1.0, ("小圖預覽要和成品一致", diff)
print("文字 OK")

# ---------------------------------------------------------------- 素材
SR, DUR = 44100, 6.0
wav = TMP / "a.wav"
with wave.open(str(wav), "wb") as f:
    f.setnchannels(1); f.setsampwidth(2); f.setframerate(SR)
    f.writeframes((np.sin(np.arange(int(SR * DUR)) * 2 * np.pi * 440 / SR) * 20000).astype(np.int16).tobytes())
from PIL import Image
pics = []
for k in range(5):
    im = np.zeros((600, 800, 3), np.uint8); im[:] = (40 + 40 * k, 60, 220 - 40 * k)
    ex = Image.Exif(); ex.get_ifd(0x8769)[36867] = f"2025:03:0{k + 1} 10:00:00"
    pics.append(TMP / f"p{k}.jpg"); Image.fromarray(im).save(pics[-1], exif=ex if k < 4 else Image.Exif(), quality=95)

import gui as G
G.MusicPlayer.VOLUME = 0.0
G.QSettings = lambda *a: QSettings(str(TMP / "s.ini"), QSettings.Format.IniFormat)
HK.recovery_dir = lambda: TMP / "recovery"


def window(photos=pics):
    w = G.Main(); w.resize(1300, 900); w.show()
    w.cb_autosort.setChecked(False)
    w.detect_all = lambda only=None: None
    if photos:
        w._add([str(p) for p in photos])
        for c in w.clips():
            c.cx, c.cy, c.r, c.conf = 400.0, 300.0, 150.0, 1.0
        w._renumber()
        w.audio, w.bpm, w.beat_times, w.audio_dur = str(wav), 120.0, np.arange(12) * 0.5, DUR
        w.sp_w.setValue(360); w.sp_h.setValue(640); w.cb_fit.setChecked(False)
        w._sync_music(); w.list.setCurrentRow(0); settle()
    return w


def render(w, name, **over):
    prep = w._prepare(); assert prep
    out = TMP / name
    res = {}
    for k, v in over.items():
        setattr(w, k, v)
    w._render_done = lambda p: res.update(ok=p); w._render_failed = lambda m: res.update(err=m)
    w._start_render(*prep, preview=False, out=str(out))
    pump(lambda: res, 120, "輸出"); w.worker.wait(); w._close_progress(); w._enable_output(True)
    assert "ok" in res, res
    return out, prep[1]


w = window()
# ---------------------------------------------------------------- 個別照片
w.list.clearSelection(); w.list.item(1).setSelected(True); w.list.item(2).setSelected(True)
w.sp_hold.setValue(3)
assert [c.beats for c in w.clips()] == [None, 3, 3, None, None] and "停 3 拍" in w.list.item(1).text()
w.list.clearSelection(); w.list.setCurrentRow(3); assert w.sp_hold.value() == 0
w.cb_skip.click()
assert len(w.active()) == 4 and "1 張不輸出" in w.lb_photos.text() and "不輸出" in w.list.item(3).text()
clips, spans = w._prepare()
assert [c.path.name for c in clips] == ["p0.jpg", "p1.jpg", "p2.jpg", "p4.jpg"]
assert [round(b - a, 3) for a, b in spans] == [1.0, 1.5, 1.5, 1.0], spans
assert w._need_info()[0] == 4 and "需要 5.00 秒" in w.lb_need.text(), w.lb_need.text()
w._reset_history(); w.cb_skip.click(); w._commit_history()
assert w._describe(w._undo[-1][1], w._now[1]) == "個別照片設定"
w.undo(); assert w.clips()[3].skip and w.cb_skip.isChecked()
print("個別照片設定 OK")

# ---------------------------------------------------------------- 檢查偵測結果
assert w.review.isHidden()
for k in (1, 3, 4): w.clips()[k].conf = 0.2           # 第 4 張不輸出，不必檢查
w._renumber(); assert not w.review.isHidden() and "2 張" in w.b_review.text()
w.list.setCurrentRow(0); w.b_review.click()
hid = lambda: [w.list.isRowHidden(i) for i in range(5)]
assert hid() == [False, False, True, True, False], hid()
w.next_review(); assert w.list.currentRow() == 1 and hid() == [True, False, True, True, False]
w.mark_ok(); assert w.list.currentRow() == 4 and hid() == [True, True, True, True, False]
w.mark_ok(); assert not any(hid()) and w.review.isHidden() and not w.b_review.isChecked()
assert w.list.dragDropMode() == w.list.DragDropMode.InternalMove
print("檢查偵測結果 OK")

# ---------------------------------------------------------------- 文字：拖曳、日期、存檔還原
tr = w.textbox.r_title
tr.cb.setChecked(True); tr.ed.setText("測試"); tr.sp_secs.setValue(1.5); w.textbox.r_date.cb.setChecked(True)
w.list.setCurrentRow(0); settle(0.4)
assert [t[1] for t in w.out_view.texts] == ["測試", "2025.03.01"], w.out_view.texts
assert "1 張" in w.textbox.hint.text(), w.textbox.hint.text()
ov, tgt = w.out_view, w.target
def mouse(kind, x, y, mod=Qt.KeyboardModifier.NoModifier):
    t = {"d": QEvent.Type.MouseButtonPress, "m": QEvent.Type.MouseMove, "u": QEvent.Type.MouseButtonRelease}[kind]
    ev = QMouseEvent(t, QPointF(x, y), QPointF(x, y), Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton, mod)
    {"d": ov.mousePressEvent, "m": ov.mouseMoveEvent, "u": ov.mouseReleaseEvent}[kind](ev)
st = tr.st; x0, y0 = ov._to_widget(st["x"] * 360, st["y"] * 640); _, kk = ov._rect()
mouse("d", x0, y0); mouse("m", x0 + 60, y0 + 40); mouse("u", x0 + 60, y0 + 40)
assert abs(tr.st["x"] - (0.5 + 60 / kk / 360)) < 1e-3 and w.target == tgt, "拖文字不能動到主體"
x1, y1 = ov._to_widget(tr.st["x"] * 360, tr.st["y"] * 640)
mouse("d", x1, y1); mouse("m", x0 + 3, y1); assert ov.snap_x; mouse("u", x0 + 3, y1)
assert tr.st["x"] == 0.5 and tr.sp_x.value() == 50, "靠近中線要吸住"
w.fxbox.cb_fade.setChecked(True); w.fxbox.sp_in.setValue(1); w.fxbox.sp_out.setValue(2)
proj = TMP / "x.mbproj"; w.bundle_assets = False; assert w._write_project(str(proj))
sig = w._signature(); d = json.loads(proj.read_text(encoding="utf-8"))
assert d["version"] == PR.VERSION and not list(TMP.glob("*.tmp"))
w.textbox.set_value(); w.fxbox.set_value(); w.clear_all(); assert w.open_project(str(proj))
assert w._signature() == sig, "存檔再開要完全一樣"
for ph in d["photos"]: ph.pop("beats"); ph.pop("skip")          # 舊版專案沒有這些欄位
d["output"].pop("texts"); d["plan"].pop("fx"); d["plan"].pop("fade"); d["version"] = 3
old = TMP / "old.mbproj"; old.write_text(json.dumps(d), encoding="utf-8"); assert w.open_project(str(old))
assert not w.textbox.r_title.st["on"] and not w.fxbox.fx()["on"] and len(w.active()) == 5
assert w.open_project(str(proj))
# 開新專案、開啟專案、拖進專案檔：有沒存的變動都要先問
def leave(act, reply, rendered=False):
    asked.clear(); w._rendered = rendered; w.open_project(str(proj)); w._rendered = rendered
    w.sp_crf.setValue(34 if rendered else 33); assert w.is_dirty()
    G.QMessageBox.question = staticmethod(lambda *a: (asked.append(a[2]), reply)[1])
    act()
    return w.sp_crf.value(), w.list.count()
asked, SB, n = [], G.QMessageBox.StandardButton, w.list.count()
keep_q, saved = G.QMessageBox.question, proj.read_bytes()
class Drop:
    def mimeData(self):
        from PySide6.QtCore import QMimeData, QUrl
        self.m = QMimeData(); self.m.setUrls([QUrl.fromLocalFile(str(old))]); return self.m
for act in (w.ask_new, lambda: w.ask_open(str(old)), lambda: w.dropEvent(Drop())):
    assert leave(act, SB.Cancel) == (33, n) and len(asked) == 1 and w.is_dirty(), "取消要留在原本的專案"
    assert leave(act, SB.Discard) != (33, n) or w.project_path == str(old)
    assert proj.read_bytes() == saved, "不儲存就不能動到檔案"
leave(w.ask_new, SB.Save); assert w.list.count() == 0 and PR.load(proj)[0]["output"]["crf"] == 33
leave(w.ask_new, SB.Cancel, rendered=True); assert not asked and w.list.count() == 0, "輸出過影片就直接存"
w.ask_new(); assert not asked, "沒有變動就不用問"
proj.write_bytes(saved); G.QMessageBox.question = keep_q
assert w.open_project(str(proj)); w._rendered = False
print("離開專案前先詢問 OK")
print("文字拖曳與專案存取 OK（含舊版專案）")

# ---------------------------------------------------------------- 輸出：文字切段、淡化
w.sp_crf.setValue(12)
out, spans = render(w, "plain.mp4")
fr = frames(out, 360, 640); total = spans[-1][1]
assert abs(len(fr) - total * 30) <= 2, (len(fr), total)
s = tr.st; roi = lambda f: f[int((s["y"] - .04) * 640):int((s["y"] + .04) * 640), 150:210].astype(int)
assert roi(fr[40]).max() > 235 and roi(fr[50]).max() < 235, "標題要在 1.5 秒後消失"
pcm = np.frombuffer(subprocess.run([FF, "-loglevel", "error", "-i", str(out), "-f", "s16le", "-ac", "1", "-ar",
      "44100", "-"], capture_output=True, **P._no_window()).stdout, np.int16).astype(float)
rms = lambda t: np.sqrt((pcm[int((t - .05) * SR):int((t + .05) * SR)] ** 2).mean())
for t in (0.25, 0.5, 2.5, total - 1, total - .5):
    want = P.fade_gain(t, 1, 2, total); assert abs(rms(t) / rms(2.5) - want) < 0.06, (t, rms(t) / rms(2.5), want)
print("靜態輸出 + 文字 + 淡入淡出 OK")

# ---------------------------------------------------------------- 輸出：節拍效果，和即時預覽對照
w.fxbox.set_value({"on": True, "zoom": 12, "flash": 40, "trans": "slide", "trans_len": 0.3}, w.fxbox.fade())
out, spans = render(w, "fx.mp4")
fr = frames(out, 360, 640); assert abs(len(fr) - total * 30) <= 1, len(fr)
assert w._plan_live(); worst = 0
for k in (0, 3, 30, 33, 36, 60, 75, 80, 110, 140):
    t = k / 30; f = None; t0 = time.time()
    while f is None and time.time() - t0 < 10: i, f = w.live.frame(t, (360, 640)); time.sleep(.01)
    pump(lambda: not w.live._busy, 10); i, f = w.live.frame(t, (360, 640))
    f = w._layers.apply(f, OV.visible(w.textbox.value(), w._date_text(w.live.plan[0][i]), t))
    worst = max(worst, np.abs(f.astype(int) - fr[k]).mean())
assert worst < 4, ("即時預覽要和成品一致", worst)
print(f"節拍效果輸出 OK，即時預覽與成品平均差 {worst:.2f}/255")

# ---------------------------------------------------------------- 顯示卡編碼與自動退回
rep = E.detect(FF); print("  顯示卡：", rep.encoder and rep.encoder.label, "需要驅動", rep.driver_need)
w.fxbox.set_value(); w.gpu = True
if rep.encoder:
    out, _ = render(w, "gpu.mp4", encoders=rep)
    assert np.abs(frames(out, 360, 640)[60].astype(int) - frames(TMP / "plain.mp4", 360, 640)[60]).mean() < 3
    assert "bt709" in subprocess.run([FF, "-i", str(out)], capture_output=True, **P._no_window()).stderr.decode("utf8", "replace")
bad = E.Encoder("nope", "壞掉的編碼器", lambda *a: ["-c:v", "no_such_encoder"])
render(w, "fallback.mp4", encoders=E.Report(bad)); assert "改用處理器" in w.log.toPlainText()
r2 = E.Report(None, {"h264_nvenc": "x\nThe minimum required Nvidia driver for nvenc is 610.00 or newer"})
assert r2.driver_need == "610.00"
w.gpu = False
print("顯示卡編碼 OK，失敗會自動改用處理器")

# ---------------------------------------------------------------- 即時預覽
w.fxbox.set_value(None, {"on": True, "in": 1.0, "out": 1.0}); w.list.setCurrentRow(0); settle()
seen = set(); w.toggle_music(); t0 = time.time()
while time.time() - t0 < 25 and w.music.position() < 3.2:
    QApplication.processEvents(); time.sleep(.004)
    if w.out_view.live: seen.add(w._live_i)
assert seen >= {0, 1, 2}, ("要跟著換照片", seen)
pos = w.music.position(); want = w.live.tl.index(pos)
mouse("d", 50, 50); settle()                                     # 點一下 = 暫停並選到那張
assert not w.music.playing and not w.out_view.live
assert abs(w.active().index(w.current()) - want) <= 1, (w.list.currentRow(), want)
w.toggle_music(); pump(lambda: w.out_view.live, 10, "繼續"); row = w.list.currentRow()
w.b_stop.click(); settle(); assert not w.out_view.live and w.list.currentRow() == row
print("即時對拍預覽 OK，看到第", sorted(i + 1 for i in seen), "張")

# ---------------------------------------------------------------- 當機復原
assert not list((TMP / "recovery").glob("*.mbproj")), "存過檔就不該留備份"
w.sp_crf.setValue(33); assert w._backup() and not w._backup(), "內容沒變不重寫"
sig = w._signature()
assert w.recovery.pending() == []
w2 = window([]); assert w2.recovery.pending() == [], "另一個視窗還開著，不能搶走它的備份"
w.recovery._lk.unlock()                                          # 模擬當機：鎖沒了，檔案還在
stem = w.recovery.stem; w.recovery = HK.Recovery()
assert [p[0] for p in w2.recovery.pending()] == [stem]
w2._ask_recovery = lambda *a: "later"; assert not w2._offer_recovery() and w2.recovery.pending()
assert not w2._offer_recovery(str(TMP / "other.mbproj")), "開別的專案時不問"
w2._ask_recovery = lambda *a: "restore"; assert w2._offer_recovery(str(proj))
assert w2._signature() == sig and w2.is_dirty() and w2.project_path == str(proj)
left = list((TMP / "recovery").glob("*.mbproj")); assert [f.stem for f in left] == [w2.recovery.stem]
w2.bundle_assets = False; w2.save_project(); assert not list((TMP / "recovery").glob("*.mbproj"))
print("當機復原 OK")

# ---------------------------------------------------------------- 取消輸出：ffmpeg 是轉接程式時也要真的停下來
if os.name == "nt":
    shim = TMP / "shim.bat"; shim.write_text(f'@"{FF}" %*\n')
    part = TMP / "cancel.part.mp4"; t0 = time.time()
    hush = TMP / "hush.wav"
    with wave.open(str(hush), "wb") as h:
        h.setnchannels(1); h.setsampwidth(1); h.setframerate(8000); h.writeframes(b"\x80" * 8000 * 3000)
    noise = np.random.default_rng(0).integers(0, 255, (640, 360, 3), np.uint8)
    try:
        P.run_ffmpeg(shim, (noise for _ in range(100000)), hush, part, total_seconds=3000, size=(360, 640),
                     should_stop=lambda: time.time() - t0 > 2)
        raise SystemExit("應該要取消")
    except P.Cancelled:
        pass
    pump(lambda: not part.exists() or not part.unlink(), 3, "取消後檔案還被佔用")
    print("取消輸出 OK，沒有留下背景的 ffmpeg")

# ---------------------------------------------------------------- 殘留清理：真的強制結束一個行程
root = TMP / "temp"; root.mkdir()
code = ("import sys,time;sys.path.insert(0,sys.argv[1]);from pathlib import Path;import housekeeping as H\n"
        "r=Path(sys.argv[2]);H.temp_root=H.P.private_temp=lambda:r;m=r/sys.argv[3];(m/'assets').mkdir(parents=True)\n"
        "(m/'assets'/H.MARKER).write_text('x');(m/'big.bin').write_bytes(b'0'*100000);sys._MEIPASS=str(m)\n"
        "s=H.session();p=r/(sys.argv[3]+'.123.part.mp4');p.write_text('x');s.note_part(p);print('ok',flush=True);time.sleep(60)")
def spawn(name):
    p = subprocess.Popen([sys.executable, "-c", code, str(ROOT), str(root), name], stdout=subprocess.PIPE)
    assert p.stdout.readline().strip() == b"ok"; return p
dead, alive = spawn("_MEIdead"), spawn("_MEIalive")
other = root / "_MEIother"; other.mkdir(); (other / "x").write_text("別人的程式"); os.utime(other, (1, 1))
young = root / "_MEIyoung"; (young / "assets").mkdir(parents=True); (young / "assets" / HK.MARKER).write_text("x")
keep = root / "mirrorbeat_audio"; keep.mkdir()
old = root / "_MEIold1"                                          # 沒有標記檔的舊版本
for x in ("PySide6", "cv2", "shiboken6"): (old / x).mkdir(parents=True)
(old / "_pillow_heif.pyd").write_bytes(b"0" * 5000); os.utime(old, (1, 1))
busy = root / "_MEIold2"
if os.name == "nt":                                                # 真的載入一個 DLL，模擬舊版本還在執行中
    import ctypes, _ctypes, shutil
    shutil.copytree(old, busy)
    shutil.copy2(Path(sys.base_prefix) / "python3.dll", busy / "python3.dll"); os.utime(busy, (1, 1))
    hold = ctypes.WinDLL(str(busy / "python3.dll"))
dead.kill(); dead.wait()
found = HK.find_leftovers(root); again = HK.find_leftovers(root)   # 只計算不刪；算幾次都一樣
assert {d.name for d, _ in found} == {d.name for d, _ in again} and len(found) == 2 + (os.name == "nt"), (found, again)
WIN = os.name == "nt"                                             # 舊版本只認得 Windows 的
assert old.exists() and sum(s for _, s in found) > 100000
n, size = HK.clean_leftovers(root)
names = {p.name for p in root.iterdir()}
assert n == 2 + WIN and size > 100000 and ("_MEIold1" in names) == (not WIN) and ("_MEIold2" in names) == (os.name == "nt"), (n, size, names)
assert "_MEIdead" not in names and "_MEIdead.123.part.mp4" not in names
assert {"_MEIalive", "_MEIalive.123.part.mp4", "_MEIother", "_MEIyoung", "mirrorbeat_audio"} <= names, names
assert len(list((root / HK.WORK).iterdir())) == 1
if os.name == "nt":
    _ctypes.FreeLibrary(hold._handle); os.utime(busy, (1, 1)); assert HK.clean_leftovers(root)[0] == 1
alive.kill(); alive.wait(); assert HK.clean_leftovers(root)[0] == 2
print("殘留清理 OK：只清掉已經不在的，執行中的、別人的、剛解壓的都不動")

# 設定視窗：算得到，也清得掉
root2 = TMP / "temp2"; root2.mkdir(); HK.temp_root = lambda: root2
G.A.cache_dir = lambda: TMP; G.A.cache_stats = lambda: (0, 0); G.A.clear_cache = lambda keep=(): (0, 0, [])
m = root2 / "_MEIx"; (m / "assets").mkdir(parents=True); (m / "assets" / HK.MARKER).write_text("x")
(m / "big").write_bytes(b"0" * 3_000_000); os.utime(m, (1, 1))
dlg = G.SettingsDialog(w); pump(lambda: dlg._left is not None, 10)
assert "1 份" in dlg.lb_cache.text() and "2.9 MB" in dlg.lb_cache.text(), dlg.lb_cache.text()
said = []; G.QMessageBox.information = lambda p, t, m, *a: said.append(m)
dlg.b_clear.click(); pump(lambda: said, 10)
assert "1 份殘留暫存（2.9 MB）" in said[0] and not m.exists() and "沒有" in dlg.lb_cache.text(), said
dlg.reject(); print("設定裡計算並清除殘留 OK")

# ffmpeg 9.1 的預設 AAC 演算法遇到「靜音後接低音」的單聲道會無限迴圈
hum = "aevalsrc='if(gte(t,1),0.9*sin(2*PI*50*(t-1)),0)':s=44100:d=3"
subprocess.run([FF, "-v", "error", "-f", "lavfi", "-i", hum, *P.AAC, "-f", "null", "-"], check=True, timeout=30,
               stdin=subprocess.DEVNULL, **P._no_window())
print("單聲道低音不會讓輸出卡住 OK")

for x in (w, w2):
    x._mark_clean(); x.close()
HK.close_session()
import shutil; shutil.rmtree(TMP, ignore_errors=True)
print("\n全部通過")
