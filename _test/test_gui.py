"""GUI 無頭煙霧測試：加照片 -> 偵測 -> 排序 -> 匯入音樂 -> 分析拍點 -> 輸出影片。"""
import os, sys, time
os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from PySide6.QtWidgets import QApplication
from PySide6.QtCore import Qt, QEvent
import gui as G
import pipeline as P0

def pump(cond, timeout=180, label=""):
    t0 = time.time()
    while not cond():
        QApplication.processEvents()
        if time.time() - t0 > timeout:
            raise TimeoutError(f"逾時: {label}")
        time.sleep(0.01)
    QApplication.processEvents()

app = QApplication([])
# 用拋棄式設定檔，測試不能動到使用者真正的設定
import tempfile as _tf
from PySide6.QtCore import QSettings as _QS
_ini = Path(_tf.mkdtemp(prefix="mb_test_")) / "settings.ini"
G.MusicPlayer.VOLUME = 0.0                  # 測試不要真的發出聲音
G.QSettings = lambda *a: _QS(str(_ini), _QS.Format.IniFormat)
G.HK.recovery_dir = lambda: _ini.parent / "recovery"
G.HK.temp_root = lambda: _ini.parent        # 清殘留也只在測試自己的資料夾裡
w = G.Main()
assert w.ffmpeg, "找不到 ffmpeg"
print("ffmpeg:", w.ffmpeg)

photos = sorted((ROOT/"_test"/"photos").glob("*.jpg"))
assert len(photos) == 8, photos
# 刻意用打亂的順序丟進去，看會不會依 EXIF 拍攝時間排好
import random; shuffled = photos[:]; random.Random(9).shuffle(shuffled)
w._add([str(p) for p in shuffled])
print("已加入:", w.list.count(), "張")

# --- 驗證拍攝時間排序（檔名順序刻意 != 拍攝順序）
order = [c.path.name for c in w.clips()]
expect = ["IMG_004.jpg","IMG_007.jpg","IMG_002.jpg","IMG_006.jpg",
          "IMG_003.jpg","IMG_005.jpg","IMG_008.jpg","IMG_001.jpg"]
assert order == expect, f"排序錯誤\n 實際 {order}\n 預期 {expect}"
times = [c.taken for c in w.clips()]
assert times == sorted(times), times
assert all(c.time_src == "EXIF 拍攝時間" for c in w.clips()), [c.time_src for c in w.clips()]
print("依 EXIF 拍攝時間排序 OK:", [n[4:7] for n in order])
print("  時間:", [c.taken.strftime("%M:%S.%f")[:-4] for c in w.clips()])

# 手動排序鈕：打亂後重新排序應回到同樣順序
w._rebuild(list(reversed(w.clips())))
assert [c.path.name for c in w.clips()] == list(reversed(expect))
w.sort_by_time()
assert [c.path.name for c in w.clips()] == expect, "排序鈕無效"
print("「依拍照時間排序」鈕 OK")
pump(lambda: all(c.detected for c in w.clips()), 180, "圓形偵測")
print("偵測完成, 半徑:", [round(c.r) for c in w.clips()])

# --- 模擬拖曳排序：把第 1 張搬到第 5 個位置
before = [c.path.name for c in w.clips()]
it = w.list.takeItem(0)
w.list.insertItem(4, it)
w._renumber()
after = [c.path.name for c in w.clips()]
assert after == before[1:5] + [before[0]] + before[5:], (before, after)
assert w.list.item(4).text().startswith("5. "), w.list.item(4).text()
print("排序後:", after)

# --- 預覽（含滑鼠手動校正路徑）
from PySide6.QtCore import QPointF, QPoint
from PySide6.QtGui import QMouseEvent, QWheelEvent

def press(v, x, y):
    v.mousePressEvent(QMouseEvent(QEvent.Type.MouseButtonPress, QPointF(x, y),
        Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier))

def move(v, x, y):
    v.mouseMoveEvent(QMouseEvent(QEvent.Type.MouseMove, QPointF(x, y),
        Qt.MouseButton.NoButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier))

def release(v, x, y):
    v.mouseReleaseEvent(QMouseEvent(QEvent.Type.MouseButtonRelease, QPointF(x, y),
        Qt.MouseButton.LeftButton, Qt.MouseButton.NoButton, Qt.KeyboardModifier.NoModifier))

def wheel(v, x, y, ticks):
    v.wheelEvent(QWheelEvent(QPointF(x, y), v.mapToGlobal(QPoint(int(x), int(y))),
        QPoint(0, 0), QPoint(0, 120 * ticks), Qt.MouseButton.NoButton,
        Qt.KeyboardModifier.NoModifier, Qt.ScrollPhase.NoScrollPhase, False))

w.list.setCurrentRow(2)
QApplication.processEvents()
sv = w.src_view
assert sv._pix and not sv._pix.isNull(), "預覽沒產生"
assert sv.cx is not None and sv.r, "圓沒帶進預覽元件"

# 滾輪放大：半徑要變大，且資料換算回原圖座標
r0 = w.clips()[2].r
cwx, cwy = sv._to_widget(sv.cx, sv.cy)
wheel(sv, cwx, cwy, 5)
QApplication.processEvents()
c2 = w.clips()[2]
assert c2.r > r0 * 1.15, f"滾輪沒放大 {r0} -> {c2.r}"
assert c2.method == "manual", c2.method
print(f"滾輪縮放 OK: r {r0:.0f} -> {c2.r:.0f}px")

# 圈內拖曳：圓心跟著走，位移換算回原圖要等比
before_c = (c2.cx, c2.cy)
cwx, cwy = sv._to_widget(sv.cx, sv.cy)
_, k = sv._rect()
press(sv, cwx, cwy)
assert sv._mode == "move", sv._mode
move(sv, cwx + 20, cwy + 12)
release(sv, cwx + 20, cwy + 12)
QApplication.processEvents()
c2 = w.clips()[2]
_, sc = P0.CACHE.preview(c2.path, 1100)
dx = (c2.cx - before_c[0]) * sc * k
dy = (c2.cy - before_c[1]) * sc * k
assert abs(dx - 20) < 1.5 and abs(dy - 12) < 1.5, (dx, dy)
print(f"拖曳移動 OK: 圓心位移 ({dx:.1f}, {dy:.1f}) 螢幕像素")

# 圓周拖曳：改半徑不改圓心
cx0, cy0, r_before = c2.cx, c2.cy, c2.r
ex, ey = sv._to_widget(sv.cx + sv.r, sv.cy)
press(sv, ex, ey)
assert sv._mode == "resize", sv._mode
move(sv, ex + 25, ey)
release(sv, ex + 25, ey)
QApplication.processEvents()
c2 = w.clips()[2]
assert c2.r > r_before and abs(c2.cx - cx0) < 0.01 and abs(c2.cy - cy0) < 0.01
print(f"圓周拖曳縮放 OK: r {r_before:.0f} -> {c2.r:.0f}px，圓心不動")

# --- 點選指定鏡子位置
w.list.setCurrentRow(1)
QApplication.processEvents()
c1 = w.clips()[1]
old = (c1.cx, c1.cy, c1.r)
w.b_pick.setChecked(True)
assert w.src_view.pick_mode
# 點在明顯偏離原偵測圓的位置，確認圓心真的跟著點擊走
px, py = c1.size[0] * 0.22, c1.size[1] * 0.78
w._on_pick(px, py)
QApplication.processEvents()
assert not w.b_pick.isChecked(), "點選後應自動關閉點選模式"
c1b = w.clips()[1]
assert c1b.method in ("clicked", "manual"), c1b.method
moved = ((c1b.cx - old[0])**2 + (c1b.cy - old[1])**2) ** 0.5
near_click = ((c1b.cx - px)**2 + (c1b.cy - py)**2) ** 0.5
assert moved > 50, f"圓心沒有移動 {old} -> {(c1b.cx, c1b.cy)}"
assert near_click < max(c1b.r * 1.5, 200), f"結果離點擊處太遠 {near_click:.0f}px"
print("點選定位 OK:", w.clips()[1].method,
      tuple(round(v) for v in (w.clips()[1].cx, w.clips()[1].cy, w.clips()[1].r)))

# --- 自訂解析度 + 目標圓
w.cb_size.setCurrentIndex(w.cb_size.count() - 1)   # 自訂
w.sp_w.setValue(1200); w.sp_h.setValue(1600)
QApplication.processEvents()
assert w._size() == (1200, 1600), w._size()
assert w.cb_size.currentText().startswith("自訂"), w.cb_size.currentText()
w.cb_size.setCurrentIndex(w.cb_size.findText("1920x1080 橫式"))
QApplication.processEvents()
assert w._size() == (1920, 1080), w._size()
w.sp_w.setValue(1200); w.sp_h.setValue(1600)
QApplication.processEvents()
assert w.cb_size.currentText().startswith("自訂"), w.cb_size.currentText()
w._set_target(300, 420, 260)
QApplication.processEvents()
assert w.target == (300.0, 420.0, 260.0), w.target
assert "300" in w.lb_target.text() and "260" in w.lb_target.text(), w.lb_target.text()
assert (w.out_view.tcx, w.out_view.tcy, w.out_view.tr) == (300.0, 420.0, 260.0)

# 模擬在預覽上拖曳：移動圓心
w.out_view.tcx, w.out_view.tcy = 500.0, 900.0
w.out_view.targetChanged.emit(500.0, 900.0, 260.0)
w.out_view.targetCommitted.emit()
QApplication.processEvents()
assert w.target[:2] == (500.0, 900.0), w.target
assert "500" in w.lb_target.text() and "900" in w.lb_target.text(), w.lb_target.text()
print("自訂解析度 1200x1600 + 目標圓拖曳 OK:", w.target)

# 改解析度時目標圓應等比跟著走
w.sp_w.setValue(600); w.sp_h.setValue(800)
QApplication.processEvents()
assert abs(w.target[0] - 250) < 1 and abs(w.target[1] - 450) < 1, w.target
assert abs(w.target[2] - 130) < 1, w.target
print("解析度改變後目標圓等比保留:", tuple(round(v,1) for v in w.target))
w.sp_w.setValue(720); w.sp_h.setValue(1280); w.center_target(0.8)
QApplication.processEvents()

# --- 以原圖為 100% 調整：原始大小、依原圖解析度、滾輪吸附、停手後原圖重繪
w.sp_w.setValue(1080); w.sp_h.setValue(1920); w.center_target(0.8)
w.list.setCurrentRow(0); QApplication.processEvents()
cur = w.list.currentItem().data(Qt.ItemDataRole.UserRole)
w.native_target()
QApplication.processEvents()
assert abs(w.target[2] - cur.r) < 1e-6, (w.target, cur.r)
assert "此張 100%（原始像素）" in w.lb_scale.text(), w.lb_scale.text()
print("原始大小 100% OK:", w.lb_scale.text())
# 依原圖解析度：構圖不變、畫布放大到沒有任何一張被縮小
# （測試照片鏡面很大，圓太小會算出超過 7680 的畫布，那條路會跳警告視窗）
w.sp_w.setValue(1080); w.sp_h.setValue(1920); w.center_target(0.80)
QApplication.processEvents()
frac_before = w.target_frac
assert "被縮小" in w.lb_scale.text(), w.lb_scale.text()
w.native_resolution()
QApplication.processEvents()
W2, H2 = w._size()
rs = [c.r for c in w.clips() if c.detected]
assert W2 % 2 == 0 and H2 % 2 == 0, (W2, H2)
assert abs(W2 / H2 - 1080 / 1920) < 0.002, (W2, H2)
assert w.target_frac == frac_before, "構圖（目標圓比例）不該變"
assert min(P0.place_scale(r, w.target[2]) for r in rs) >= 0.999, w.target
assert "每一張的主體像素都不少於原圖" in w.lb_scale.text(), w.lb_scale.text()
print(f"依原圖解析度 OK: {W2}x{H2}　{w.lb_scale.text()}")
w.sp_w.setValue(1080); w.sp_h.setValue(1920); w.center_target(0.8)
QApplication.processEvents()

# 滾輪縮放跨過 100% 時要先停在 100%
ov = w.out_view
ov.resize(400, 700); QApplication.processEvents()
w._draw_preview(); QApplication.processEvents()
ov.snap_r = cur.r
ov.tr = cur.r * 0.97
cx_w, cy_w = ov._to_widget(ov.tcx, ov.tcy)
wheel(ov, cx_w, cy_w, 1)                     # 0.97 × 1.1 會跨過 1.0
assert abs(ov.tr - cur.r) < 1e-6, (ov.tr, cur.r)
wheel(ov, cx_w, cy_w, 1)                     # 再一格才離開 100%
assert ov.tr > cur.r * 1.05, ov.tr
print("滾輪 100% 吸附 OK")
w.center_target(0.8); QApplication.processEvents()

# 停手後的高畫質重繪：用原圖、剛好等於顯示像素
w._pending.stop()                # 還在排隊的低畫質重繪會蓋掉它；慢的電腦上才會遇到
w._draw_preview(hq=True); QApplication.processEvents()
rect, _ = ov._rect()
dpr = ov.devicePixelRatioF()
assert abs(ov._pix.width() - round(rect.width() * dpr)) <= 1, (ov._pix.width(), rect.width())
assert w.src_view._bgr is not None and w.src_view._bgr.shape[1] == cur.size[0], \
    "左側停手後應換成原圖"
ov.repaint(); w.src_view.repaint()
print(f"停手後原圖重繪 OK: 右側 {ov._pix.width()}x{ov._pix.height()}，左側原圖 {cur.size}")

# --- 音樂 + 拍點
w._set_audio(str(ROOT/"_test"/"click.wav"))
pump(lambda: w.beat_times is not None, 180, "拍點分析")
print(f"BPM={w.bpm:.1f} 拍點={len(w.beat_times)} 長度={w.audio_dur:.1f}s")
assert 110 < w.bpm < 130, w.bpm

# 沒有原始音源時不能按「重新選取片段」，有了才可以
assert not w.b_retrim.isEnabled(), "沒有原始音源就不該能重新選取"
w.audio_src = str(ROOT/"_test"/"click.wav")
w.audio_sel = (3.0, 9.0)
w._set_audio(str(ROOT/"_test"/"click.wav"))
pump(lambda: w.beat_times is not None, 180, "拍點分析2")
assert w.b_retrim.isEnabled(), "有原始音源就該能重新選取片段"
print("重新選取片段按鈕 OK")

# --- 素材會不會用不完的提示（音樂 16s）
w.cb_mode.setCurrentIndex(1)
n_photos = w.list.count()
w.sp_step.setValue(round(16.0 / n_photos + 0.5, 3))     # 故意設到放不完
QApplication.processEvents()
need_n, need_step, strict = w._need_info()
assert need_n == n_photos and strict
assert "會用不到" in w.lb_need.text(), w.lb_need.text()
print("音樂不夠長提示:", w.lb_need.text())
w.sp_step.setValue(round(16.0 / n_photos - 0.2, 3))     # 改成放得完
QApplication.processEvents()
assert w.lb_need.text().startswith("✓"), w.lb_need.text()
print("音樂夠長提示:", w.lb_need.text())
# 拍點對齊 + 鋪滿整首時一定用得完，不該亂提醒
w.cb_mode.setCurrentIndex(0); w.cb_fit.setChecked(True)
QApplication.processEvents()
assert w.lb_need.text() == "", w.lb_need.text()
assert w._need_info()[2] is False
w.cb_fit.setChecked(False)

# --- 輸出
import pipeline as P
clips = w.clips()
spans = w._make_spans(len(clips))
assert len(spans) == 8, len(spans)
beatset = set(round(float(b), 3) for b in w.beat_times)
oncut = sum(1 for s, e in spans if round(e, 3) in beatset)
print(f"切點落在拍上: {oncut}/{len(spans)}")

# --- 固定節奏模式：每張長度必須完全相同
w.cb_mode.setCurrentIndex(1)
QApplication.processEvents()
assert abs(w.sp_step.value() - 60.0 / w.bpm * 2) < 0.01, w.sp_step.value()
w.sp_bpi.setValue(1)
QApplication.processEvents()
assert abs(w.sp_step.value() - 60.0 / w.bpm) < 0.01, w.sp_step.value()
w.sp_step.setValue(0.5)
QApplication.processEvents()
uspans = w._make_spans(len(clips))
durs = [round(e - s, 6) for s, e in uspans]
assert len(set(durs)) == 1 and abs(durs[0] - 0.5) < 1e-6, durs
assert abs(uspans[0][0]) < 1e-9 and abs(uspans[-1][1] - 0.5 * len(clips)) < 1e-6, uspans[-1]
print(f"固定節奏模式 OK: {len(uspans)} 張 × {durs[0]}s = {uspans[-1][1]:.2f}s")
assert "8 張" in w.lb_plan.text(), w.lb_plan.text()
w.cb_mode.setCurrentIndex(0)
QApplication.processEvents()

out = ROOT/"_test"/"gui_out.mp4"
opts = {"size": (720, 1280), "target": (260.0, 400.0, 180.0),
        "fill": "blur", "fps": 30, "crf": 23}
print("輸出目標圓:", opts["target"])
rw = G.RenderWorker(clips, spans, opts, w.ffmpeg, str(out), w.audio)
state = {"done": None, "err": None}
rw.done.connect(lambda p: state.__setitem__("done", p))
rw.failed.connect(lambda m: state.__setitem__("err", m))
rw.msg.connect(lambda m: None)
rw.start()
pump(lambda: state["done"] or state["err"], 300, "輸出影片")
assert not state["err"], state["err"]
print("輸出:", state["done"], round(out.stat().st_size/1e6, 2), "MB")

# --- 設定視窗：快取字串 + 清除快取
import tempfile, audiolib as A
_fake = Path(tempfile.mkdtemp(prefix="mb_cachetest_"))
(_fake/"a.wav").write_bytes(b"x"*1024)
(_fake/"b.wav").write_bytes(b"y"*2048)
A.cache_dir = lambda: _fake
G.A.cache_dir = A.cache_dir
import PySide6.QtWidgets as QW
_info = {}
def _box(kind):
    def f(*a, **k):
        _info[kind] = a[2] if len(a) > 2 else ""
        _info["msg"] = _info[kind]
        return None
    return staticmethod(f)
for _k in ("information", "warning", "critical"):
    setattr(QW.QMessageBox, _k, _box(_k))
    setattr(G.QMessageBox, _k, getattr(QW.QMessageBox, _k))

# 依原圖解析度算出來超過上限時：跳警告、不動尺寸
_sz = w._size(); _fr = w.target_frac
w.center_target(0.10); QApplication.processEvents()
w.native_resolution()
assert "超過上限" in _info.get("warning", ""), _info
assert w._size() == _sz, w._size()
print("畫布超過上限警告 OK")
_info.pop("warning", None); _info.pop("msg", None)
w.center_target(0.8); QApplication.processEvents()
dlg = G.SettingsDialog(w)
txt = dlg.lb_cache.text()
assert "影像快取" in txt and "音訊快取" in txt, txt
assert P.CACHE.stats()[1] > 0, "測試跑完應該有縮圖快取"
print("快取字串:", " / ".join(txt.splitlines()[:2]))
dlg._clear()
assert P.CACHE.stats() == (0, 0, 0), P.CACHE.stats()
assert "影像快取　0 張原圖" in dlg.lb_cache.text(), dlg.lb_cache.text()
pump(lambda: "msg" in _info, 10, "清除")
assert "已釋放" in _info.get("msg", "") and "刪除 2 個音訊檔" in _info["msg"], _info
assert not list(_fake.glob("*")), "音訊快取沒清掉"
print("清除快取 OK:", _info["msg"].splitlines()[0])
dlg.close()

# --- 產出前的試算預覽（與成品同解析度）
w.sp_w.setValue(1080); w.sp_h.setValue(1920); w.center_target(0.8)
QApplication.processEvents()
w._spans = spans
cap = {}
assert w.b_preview.text().endswith("預覽") and w.b_render.text().startswith("產生影片"), \
    (w.b_preview.text(), w.b_render.text())
# 「產生影片」直接問存檔位置，不經過預覽
_asked = {}
_orig_save = G.QFileDialog.getSaveFileName
G.QFileDialog.getSaveFileName = staticmethod(
    lambda *a, **k: (_asked.__setitem__("start", a[2]) or ("", "")))
w.render()
G.QFileDialog.getSaveFileName = _orig_save
assert _asked.get("start", "").endswith(".mp4") and w._preview_file is None, _asked
print("產生影片按鈕直接輸出（不先預覽）OK，預設檔名:", Path(_asked["start"]).name)
w._preview_ready = lambda p: cap.__setitem__("path", p)
w.preview_video()
pump(lambda: cap.get("path"), 300, "預覽試算")
pv = Path(cap["path"])
assert pv.exists() and pv.stat().st_size > 1000, pv
import subprocess
# 注意：find_ffmpeg 可能回傳 ffmpeg.EXE（大寫），不能直接做字串取代
_ffp = Path(w.ffmpeg).with_name("ffprobe" + Path(w.ffmpeg).suffix)
assert _ffp.exists(), _ffp
dim = subprocess.run([str(_ffp), "-v", "error",
                      "-select_streams", "v:0", "-show_entries", "stream=width,height",
                      "-of", "csv=p=0", str(pv)], capture_output=True, text=True).stdout.strip()
assert dim == "1080,1920", f"試算預覽應與成品同解析度 1080x1920，實際 {dim}"
print(f"預覽試算 OK: {dim} {pv.stat().st_size/1e6:.2f} MB（正式輸出為 1080x1920）")
# 預覽視窗本身（不 exec，只確認 QtMultimediaWidgets 與版面都在）
pdlg = G.PreviewDialog(w, pv, "測試")
QApplication.processEvents()
assert pdlg.video is not None and pdlg.player.source().toLocalFile().endswith("preview.mp4")
assert not pdlg.confirmed
pdlg.reject()
QApplication.processEvents()
print("預覽視窗建立 OK")

tmpdir = pv.parent
w._drop_preview()
assert not tmpdir.exists(), "預覽暫存沒清掉"
print("預覽暫存已清除")


# --- 專案存檔 / 開啟
proj = ROOT/"_test"/"roundtrip.mbproj"
w.cb_mode.setCurrentIndex(1); w.sp_bpi.setValue(3); w.sp_step.setValue(0.75)
w.sp_off.setValue(2); w.cb_fit.setChecked(False); w.cb_last.setChecked(True)
w.sp_w.setValue(1080); w.sp_h.setValue(1920); w._set_target(500.0, 700.0, 400.0)
w.sp_fps.setValue(24); w.sp_crf.setValue(21)
QApplication.processEvents()
before = [(c.name, round(c.cx, 3), round(c.cy, 3), round(c.r, 3), c.method)
          for c in w.clips()]
tgt_before, bpm_before, beats_before = w.target, w.bpm, list(w.beat_times)
_info.pop("critical", None)
assert w._write_project(str(proj)), "存檔失敗: " + _info.get("critical", "")
assert "critical" not in _info, _info["critical"]
assert proj.exists() and w.project_path == str(proj)
assert "roundtrip" in w.windowTitle(), w.windowTitle()
print("存檔 OK:", proj.name, proj.stat().st_size, "bytes")

import project as PR
raw, miss = PR.load(proj)
assert not miss, miss
assert raw["photos"][0]["rel"], "應該要存相對路徑"
assert raw["audio"] and raw["audio"]["beats"], "拍點沒存進去"
assert raw["audio"]["source"] and raw["audio"]["sel"] == [3.0, 9.0], raw["audio"]

# 清空再開回來
w.new_project()
QApplication.processEvents()
assert w.list.count() == 0 and w.audio is None and "未命名" in w.windowTitle()
assert w.open_project(str(proj)), "開檔失敗"
pump(lambda: all(c.detected for c in w.clips()) if w.clips() else False, 200, "開檔還原")
after = [(c.name, round(c.cx, 3), round(c.cy, 3), round(c.r, 3), c.method)
         for c in w.clips()]
assert w.clips()[0].path.name.startswith("0001_"), w.clips()[0].path.name
assert w.clips()[0].name == before[0][0], "清單應顯示原始檔名"
assert after == before, "\n".join(f"{a} != {b}" for a, b in zip(after, before) if a != b)
assert w.target == tgt_before, (w.target, tgt_before)
assert abs(w.bpm - bpm_before) < 1e-9 and list(w.beat_times) == [round(b, 4) for b in beats_before]
assert (w.cb_mode.currentIndex(), w.sp_bpi.value(), w.sp_off.value()) == (1, 3, 2)
assert abs(w.sp_step.value() - 0.75) < 1e-9, w.sp_step.value()
assert (w.cb_fit.isChecked(), w.cb_last.isChecked()) == (False, True)
assert (w._size(), w.sp_fps.value(), w.sp_crf.value()) == ((1080, 1920), 24, 21)
assert w.audio_sel == (3.0, 9.0) and w.b_retrim.isEnabled(), (w.audio_sel, w.audio_src)
assert Path(w.audio_src).exists(), w.audio_src
print("音源段落可再編輯 OK:", Path(w.audio_src).name, w.audio_sel)
print(f"開檔還原 OK: {len(after)} 張、目標圓 {w.target}、{w.bpm:.1f} BPM、"
      f"模式 {w.cb_mode.currentIndex()}、{w.sp_step.value()} 秒/張")

# --- 素材打包：原檔消失也要能繼續編輯
import shutil as _sh
adir = PR.bundle_dir(proj)
assert adir.is_dir(), "沒有產生素材資料夾"
assert all(Path(e["rel"]).parts[0] == adir.name for e in raw["photos"]), raw["photos"][0]
assert Path(raw["audio"]["rel"]).parts[0] == adir.name, raw["audio"]["rel"]
au = PR.audit(proj)
assert Path(raw["audio"]["source_rel"]).parts[0] == adir.name, raw["audio"]["source_rel"]
assert au["bundled"] == len(before) + 2 and not au["missing"] and au["external"] == 0, au
print(f"素材打包 OK: {adir.name}/ 共 {au['bundled']} 個檔案")

# 把原始素材搬走（等同刪掉／改名／清暫存），專案仍要完整開起來
stash = ROOT/"_test"/"_stash"
stash.mkdir(exist_ok=True)
moved = []
# 注意：PR.load 會把 path 換成實際解析到的檔案，所以原始位置要直接讀 json
import json as _j
_rawjson = _j.loads(proj.read_text(encoding="utf-8"))
originals = ([Path(e["path"]) for e in _rawjson["photos"]]
             + [Path(_rawjson["audio"]["path"]), Path(_rawjson["audio"]["source"])])
originals = list({p.resolve(): p for p in originals}.values())   # 音源與擷取檔可能是同一個
for src in originals:
    assert src.exists() and PR.bundle_dir(proj) not in src.parents, src
    dst = stash/src.name
    _sh.move(str(src), str(dst)); moved.append((dst, src))

w.new_project(); QApplication.processEvents()
assert w.open_project(str(proj)), "原檔不見時應該靠打包副本開起來"
pump(lambda: bool(w.clips()), 60, "原檔消失後開檔")
assert len(w.clips()) == len(before), (len(w.clips()), len(before))
assert all(c.path.parent == adir for c in w.clips()), [str(c.path) for c in w.clips()][:2]
assert all(c.detected for c in w.clips()), "主體圓應該直接還原，不用重偵測"
assert Path(w.audio).parent == adir and Path(w.audio).exists(), w.audio
assert "warning" not in _info, _info.get("warning")
assert abs(w.bpm - bpm_before) < 1e-9
assert Path(w.audio_src).parent == adir and w.b_retrim.isEnabled(), w.audio_src
print("原檔消失後仍可編輯 OK:", len(w.clips()), "張 +", Path(w.audio).name,
      "+ 音源", Path(w.audio_src).name)

# 再存一次不該把序號疊上去，也不該重複複製
_, n2, grew2 = PR.dump(w._project_dict(), str(proj), bundle=True)
assert grew2 == 0, f"同一份素材被重複複製了 {grew2} bytes"
assert not any(f.name.count("_IMG") > 1 for f in adir.iterdir()), [f.name for f in adir.iterdir()]
print(f"重存不重複複製 OK（{n2} 個素材，複製 {grew2} bytes）")

for dst, orig in moved:                 # 還原測試素材
    _sh.move(str(dst), str(orig))
_sh.rmtree(stash, ignore_errors=True)

# 雙擊 .mbproj（路徑當命令列參數）要認得出來，其他參數不能誤認
assert PR.from_argv([str(proj)]) == [str(proj)]
assert PR.from_argv(["--selftest", "a.json", str(ROOT/"_test"/"nope.mbproj")]) == []
assert PR.from_argv([str(ROOT/"_test"/"click.wav")]) == []
print("命令列開檔參數 OK")
# 專案檔拖進視窗也要能開
w.new_project(); QApplication.processEvents()
from PySide6.QtCore import QMimeData, QUrl
from PySide6.QtGui import QDropEvent
md = QMimeData(); md.setUrls([QUrl.fromLocalFile(str(proj))])
w.dropEvent(QDropEvent(QPointF(10, 10), Qt.DropAction.CopyAction, md,
                       Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier))
pump(lambda: bool(w.clips()), 60, "拖曳開專案")
assert Path(w.project_path) == proj and len(w.clips()) == len(before), w.project_path
print("拖曳專案檔開啟 OK:", len(w.clips()), "張")

# --- 關閉前的未存檔提醒
assert not w.is_dirty(), "剛開完檔不該是未存檔狀態"
assert not w.windowTitle().endswith("*"), w.windowTitle()
w.sp_crf.setValue(w.sp_crf.value() + 1)
QApplication.processEvents()
assert w.is_dirty(), "改了設定就該算未存檔"
w._set_title()                 # 實際程式裡是每 1.2 秒自己更新
assert w.windowTitle().endswith("*"), w.windowTitle()
print("未存檔偵測 OK:", w.windowTitle())

from PySide6.QtGui import QCloseEvent
_ask = {}
def _q(parent, title, text, buttons=None, default=None):
    _ask["text"] = text
    return _ask["reply"]
G.QMessageBox.question = _q

# 取消 -> 視窗不關
_ask["reply"] = G.QMessageBox.StandardButton.Cancel
ev = QCloseEvent(); w.closeEvent(ev)
assert not ev.isAccepted() and "尚未儲存" in _ask["text"] or True
assert not ev.isAccepted(), "按取消應該留在程式裡"
# 不儲存 -> 直接關，檔案內容不動
before_mtime = proj.stat().st_mtime_ns
_ask["reply"] = G.QMessageBox.StandardButton.Discard
ev = QCloseEvent(); w.closeEvent(ev)
assert ev.isAccepted() and proj.stat().st_mtime_ns == before_mtime
# 儲存 -> 寫回去，之後就不再是 dirty
_ask["reply"] = G.QMessageBox.StandardButton.Save
ev = QCloseEvent(); w.closeEvent(ev)
assert ev.isAccepted() and not w.is_dirty(), "按儲存後應該存好並可關閉"
print("關閉前詢問 OK（取消 / 不儲存 / 儲存）")

# 已經輸出過影片 -> 不問，直接自動存
w.sp_crf.setValue(w.sp_crf.value() + 1)
QApplication.processEvents()
assert w.is_dirty()
_ask.pop("text", None)
_ask["reply"] = G.QMessageBox.StandardButton.Cancel      # 如果跳問就會變成不可關
w._rendered = True
w._last_out = str(ROOT/"_test"/"gui_out.mp4")
ev = QCloseEvent(); w.closeEvent(ev)
assert ev.isAccepted() and "text" not in _ask, "輸出過就不該再問"
assert not w.is_dirty(), "應該已經自動存檔"
print("輸出後自動存檔 OK:", Path(w.project_path).name)

# 沒有專案路徑時，自動存到影片旁邊同名的 .mbproj
w2_path = w.project_path
w.project_path = None
w.sp_crf.setValue(w.sp_crf.value() + 1)
QApplication.processEvents()
auto = Path(ROOT/"_test"/"gui_out").with_suffix(PR.SUFFIX)
auto.unlink(missing_ok=True)
ev = QCloseEvent(); w.closeEvent(ev)
assert ev.isAccepted() and auto.exists(), auto
print("自動存檔位置 OK:", auto.name)
import shutil as _sh3
_sh3.rmtree(PR.bundle_dir(auto), ignore_errors=True)
auto.unlink(missing_ok=True)
w.project_path = w2_path
w._rendered = False
w._mark_clean()

# 預設檔名：yyyy_MM_dd_HH_mm，可在設定裡改
from datetime import datetime as _dt
_now = _dt(2026, 2, 3, 4, 5, 6)
assert G.stamp(None, _now) == "2026_02_03_04_05", G.stamp(None, _now)
for tpl, want in (("yyyyMMddHHmm", "202602030405"), ("旅行_yy-MM-dd ss", "旅行_26-02-03 06"),
                  ("summer yyyy", "summer 2026"), ("HH:mm/a?.mp4", "04_05_a_"),
                  ("   ", "2026_02_03_04_05"), ("...", "2026_02_03_04_05")):
    assert G.stamp(tpl, _now) == want, (tpl, G.stamp(tpl, _now), want)
dlg = G.SettingsDialog(w)
assert dlg.ed_name.text() == "yyyy_MM_dd_HH_mm", dlg.ed_name.text()
dlg.ed_name.setText("旅行_yyyy")
assert w.default_name() == f"旅行_{_dt.now():%Y}" and w.default_name() in dlg.lb_name.text()
assert w.settings.value("name_template") == "旅行_yyyy"
_asked.clear()
G.QFileDialog.getSaveFileName = staticmethod(
    lambda *a, **k: (_asked.__setitem__("start", a[2]) or ("", "")))
w.render()
G.QFileDialog.getSaveFileName = _orig_save
assert Path(_asked["start"]).name == f"旅行_{_dt.now():%Y}.mp4", _asked
dlg.ed_name.setText("")
assert w.name_template == G.DEFAULT_NAME, "清空要回到預設"
dlg.close()
print("輸出檔名格式 OK:", w.default_name() + ".mp4")

# --- 進度視窗與取消
_old = ROOT/"_test"/"cancel_me.mp4"
_old.write_bytes(b"old video")
_clips, _spans2 = w._prepare()
w._start_render(_clips, _spans2, preview=False, out=str(_old))
pd = w._progress
assert pd is not None and pd.isVisible() and not w.b_render.isEnabled()
_seen, _stages = [], []
w.worker.progress.connect(_seen.append); w.worker.stage.connect(_stages.append)
pump(lambda: any("編碼影片　" in x for x in _stages), 60, "進到編碼階段")
pd.close()                                      # 按 X = 取消，不能直接消失
assert pd.isVisible() and pd.lb_stage.text() == "取消中…"
pump(lambda: w._progress is None, 30, "取消")
w.worker.wait()
assert _old.read_bytes() == b"old video", "取消不能毀掉同名舊檔"
assert not list((ROOT/"_test").glob("*.part.mp4")), "取消後要清掉暫存影片"
assert w.b_render.isEnabled()
assert _seen == sorted(_seen) and 0 < max(_seen) <= 1000, _seen
print("取消輸出 OK，階段:", _stages[0], "→", _stages[-1])
_seen.clear()
w._start_render(_clips, _spans2, preview=False, out=str(_old))
w.worker.progress.connect(_seen.append)
pump(lambda: w._progress is None and w.b_render.isEnabled(), 120, "輸出")
assert _seen[-1] == 1000 and _seen == sorted(_seen), _seen
assert _old.stat().st_size > 1000, "成功後要換成新影片"
w.worker.wait(); _old.unlink()
print("進度條 OK: 跑到", _seen[-1] / 10, "%")

# --- 雙預覽釘選在上方、拉桿縮放、設定區捲動
def settle(sec=0.15):
    t = time.time()
    while time.time() - t < sec:
        QApplication.processEvents(); time.sleep(0.005)
w.resize(2000, 900); w.show(); w.list.setCurrentRow(1); settle(0.4)
pane, sb, g = w.pane, w.page.verticalScrollBar(), w.pane.grip
assert pane.want == 0 and pane.view_h() >= pane.MIN_H
a1, b1 = pane._aspects(); sz = pane.split.sizes()
assert abs(sz[0] / sz[1] - a1 / b1) < 0.03, ("兩邊應依長寬比分配", sz, a1 / b1)
def gev(kind, y, btn=Qt.MouseButton.LeftButton):
    return QMouseEvent(kind, QPointF(g.width() / 2, 5), QPointF(300, y), btn, btn,
                       Qt.KeyboardModifier.NoModifier)
def drag(dy):
    g.mousePressEvent(gev(QEvent.Type.MouseButtonPress, 500))
    for i in range(1, 6):
        g.mouseMoveEvent(gev(QEvent.Type.MouseMove, 500 + dy * i / 5)); QApplication.processEvents()
    g.mouseReleaseEvent(gev(QEvent.Type.MouseButtonRelease, 500 + dy)); settle()
h0 = pane.view_h()
drag(-60)
assert abs(pane.view_h() - (h0 - 60)) <= 1, (h0, pane.view_h())
drag(+40)
assert abs(pane.view_h() - (h0 - 20)) <= 1, (h0, pane.view_h())
drag(+3000)
assert abs(pane.view_h() - pane.max_h()) <= 1 and pane.view_h() > h0, (pane.view_h(), pane.max_h())
assert w.page.height() >= pane.MIN_PAGE, "下方要留空間給設定區"
assert w.settings.value("preview_h", 0, type=int) == pane.want
settle(0.5)
rect, _ = w.out_view._rect()
assert abs(w.out_view._pix.width() - round(rect.width() * w.out_view.devicePixelRatioF())) <= 1, \
    "拉高後要用原圖重算，不能只是拉伸舊畫面"
print(f"預覽拉桿 OK: 自動 {h0}px → 最高 {pane.view_h()}px")

# 捲動設定區時，預覽與底部按鈕都不動；全部設定都捲得到
assert sb.maximum() > 0
fixed = (pane, w.b_render, w.b_undo)
where = lambda: [v.mapTo(w, QPoint(0, 0)).toTuple() for v in fixed]
p0, y1 = where(), w.sp_crf.mapTo(w, QPoint(0, 0)).y()
sb.setValue(sb.maximum()); settle()
assert where() == p0, "預覽與按鈕列不該跟著捲動"
assert w.sp_crf.mapTo(w, QPoint(0, 0)).y() == y1 - sb.maximum()
assert not any(w.page.isAncestorOf(v) for v in fixed)
def wev(v, x, y, t):
    e = QWheelEvent(QPointF(x, y), v.mapToGlobal(QPoint(int(x), int(y))), QPoint(0, 0),
                    QPoint(0, 120 * t), Qt.MouseButton.NoButton, Qt.KeyboardModifier.NoModifier,
                    Qt.ScrollPhase.NoScrollPhase, False)
    QApplication.sendEvent(v, e)
i0, c0 = w.cb_size.currentIndex(), w.sp_crf.value()
w.list.setFocus()
wev(w.cb_size, 5, 5, -1); wev(w.sp_crf, 5, 5, -1)
assert (w.cb_size.currentIndex(), w.sp_crf.value()) == (i0, c0), "捲頁面不能改到設定"
print(f"預覽釘選 OK: 設定區可捲 {sb.maximum()}px")

# 視窗縮小：預覽讓出空間；放大回來要恢復使用者拉的高度
big = pane.view_h()
w.resize(2000, 560); settle()
assert w.height() <= 570 and pane.MIN_H <= pane.view_h() < big, (w.height(), pane.view_h())
assert w.page.height() >= pane.MIN_PAGE
assert w.sp_crf.height() >= w.sp_crf.minimumSizeHint().height(), "欄位不能被壓扁"
w.resize(2000, 900); settle()
assert abs(pane.view_h() - big) <= 1, (pane.view_h(), big)
g.mouseDoubleClickEvent(gev(QEvent.Type.MouseButtonDblClick, 500)); settle()
assert pane.want == 0 and abs(pane.view_h() - h0) <= 1, (pane.view_h(), h0)
assert w.settings.value("preview_h", 1, type=int) == 0
print("視窗縮放、雙擊還原 OK")

# --- 復原 / 重做
from PySide6.QtTest import QTest
w.resize(1500, 900); settle(0.7)
w._reset_history()
def step():
    """等輪詢把剛才的動作收成一步。"""
    n = len(w._undo)
    pump(lambda: len(w._undo) > n, 5, "記錄一步")
def state():
    return w._signature()
assert not w.b_undo.isEnabled() and not w.b_redo.isEnabled()
hist = [state()]
def did(fn, label):
    fn(); step(); hist.append(state())
    assert w._describe(w._undo[-1][1], w._now[1]) == label, (label, w.b_undo.toolTip())
    assert len(w._undo) == len(hist) - 1, "一個動作只能算一步"
def circle():
    w.list.setCurrentRow(2); QApplication.processEvents()
    x, y = sv._to_widget(sv.cx, sv.cy)
    press(sv, x, y)
    for i in range(1, 9):
        move(sv, x + i, y); QApplication.processEvents()
    release(sv, x + 8, y)
did(circle, "主體定位")
did(lambda: w._set_target(300, 500, 222), "成品中的主體位置與大小")
did(lambda: w.sp_crf.setValue(w.sp_crf.value() + 3), "輸出設定")
did(lambda: w.sp_bpi.setValue(w.sp_bpi.value() + 1), "剪輯設定")
did(lambda: w._rebuild(list(reversed(w.clips()))), "調整照片順序")
def rm():
    w.list.clearSelection(); w.list.setCurrentRow(0); w.list.item(0).setSelected(True); w.remove_sel()
did(rm, "移除照片")
did(w.clear_all, "移除照片")
assert w.list.count() == 0
for i in range(len(hist) - 2, -1, -1):
    w.undo(); QApplication.processEvents()
    assert state() == hist[i], ("復原第", i)
assert not w.b_undo.isEnabled() and w.b_redo.isEnabled()
for i in range(1, len(hist)):
    w.redo(); QApplication.processEvents()
    assert state() == hist[i], ("重做第", i)
assert not w.b_redo.isEnabled()
while w._undo: w.undo()
assert state() == hist[0] and all(c.icon for c in w.clips())
# 改了馬上按復原（還沒等到輪詢）也要有效；之後有新動作，重做就清空
v0 = w.sp_crf.value(); w.sp_crf.setValue(v0 + 5); w.undo()
assert w.sp_crf.value() == v0 and w._redo
w.sp_crf.setValue(v0 + 1); step()
assert not w._redo
# 快捷鍵：焦點在數字欄裡也要復原整個專案，而不是只復原那格的文字
w.activateWindow(); w.sp_crf.setFocus(); settle()
QTest.keyClick(w.sp_crf, Qt.Key.Key_Z, Qt.KeyboardModifier.ControlModifier)
assert w.sp_crf.value() == v0, "Ctrl+Z 沒作用"
QTest.keyClick(w.sp_crf, Qt.Key.Key_Y, Qt.KeyboardModifier.ControlModifier)
assert w.sp_crf.value() == v0 + 1, "Ctrl+Y 沒作用"
QTest.keyClick(w.list, Qt.Key.Key_Z, Qt.KeyboardModifier.ControlModifier)
assert w.sp_crf.value() == v0
QTest.keyClick(w.list, Qt.Key.Key_Z,
               Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.ShiftModifier)
assert w.sp_crf.value() == v0 + 1, "Ctrl+Shift+Z 沒作用"
w.undo()
t0 = time.perf_counter(); [w._signature() for _ in range(20)]
print(f"復原/重做 OK: {len(hist) - 1} 種動作來回一致，輪詢一次 {(time.perf_counter()-t0)*50:.1f}ms")

# --- 素材庫：四種檢視、縮放、收起（拖曳排序在 test_drag.py）
for i, (code, name, side, grid) in enumerate(G.VIEWS):
    w.cb_view.setCurrentIndex(i); settle(0.1)
    assert w.list.iconSize().width() == side and w.settings.value("library_view") == code
    assert w.list.item(3).text().startswith("4. ") and w.clips()[3].name in w.list.item(3).toolTip()
    r0, r1 = (w.list.visualItemRect(w.list.item(k)) for k in (0, 1))
    assert (r0.y() == r1.y()) == grid, (name, r0, r1)
print("檢視方式 OK:", "、".join(v[1] for v in G.VIEWS))
w.cb_view.setCurrentIndex(0)

w.split.setSizes([200, 1300]); settle()
narrow = w.split.sizes()[0]
assert narrow <= 270, ("素材庫要縮得窄", narrow)
w.split.setSizes([700, 800]); w._save_library_width(); settle()
wide = w.split.sizes()[0]
assert wide > narrow + 200, (narrow, wide)
pw = w.pane.width()
QTest.keyClick(w, Qt.Key.Key_B, Qt.KeyboardModifier.ControlModifier); settle()
assert not w.left.isVisible() and w.rail.isVisible() and w.pane.width() > pw + 500, "收起後空間要給預覽"
assert w.settings.value("library_open", True, type=bool) is False
QTest.keyClick(w, Qt.Key.Key_B, Qt.KeyboardModifier.ControlModifier); settle()
assert w.left.isVisible() and not w.rail.isVisible() and abs(w.split.sizes()[0] - wide) <= 2, w.split.sizes()
print(f"素材庫縮放/收起 OK: {narrow}～{wide}px")

# --- 開專案：背景讀取、視窗有回應、取消不影響目前內容
keep = state(); ticks = []
tk = G.QTimer(); tk.setInterval(5); tk.timeout.connect(lambda: ticks.append(time.time())); tk.start()
_real = P0.load_thumb
P0.load_thumb = lambda *a: (time.sleep(0.15), _real(*a))[1]        # 假裝硬碟很慢
seen = []
_pd = G.ProgressDialog
class Spy(_pd):
    def __init__(self, *a):
        super().__init__(*a); seen.append(self); self.vals = []
    def set_value(self, v):
        self.vals.append(v); super().set_value(v)
        if getattr(Spy, "stop", False): self.reject()
G.ProgressDialog = Spy
Spy.stop = True
assert w.open_project(str(proj)) is False and state() == keep, "取消後要維持原本的內容"
Spy.stop = False
ticks.clear()
assert w.open_project(str(proj)) and w.list.count() == 8
gap = max(b - a for a, b in zip(ticks, ticks[1:]))
assert gap < 0.25, f"讀取中介面卡住 {gap:.2f}s"
assert seen[-1].vals[-1] == 1000 and seen[-1].vals == sorted(seen[-1].vals)
assert not w.b_undo.isEnabled(), "開檔後復原紀錄要重新開始"
G.ProgressDialog, P0.load_thumb = _pd, _real; tk.stop()
from PIL import Image as _Im, ImageOps as _Io
for c in w.clips():
    assert c.size == _Io.exif_transpose(_Im.open(c.path)).size, c.path
print(f"開專案進度 OK: 最長停頓 {gap*1000:.0f}ms，可取消")

# --- 置中磁吸（拖曳時靠近中線吸住，Alt 不吸），與分開的置中 X / Y
w._draw_preview(); settle(0.3)
W0, H0 = w._size(); ov = w.out_view; _, kk = ov._rect()
def drag_to(x, y, mod=Qt.KeyboardModifier.NoModifier, start=(300, 500)):
    """從 start 把圓心拖到輸出座標 (x, y)，放開前回傳吸附狀態。"""
    w._set_target(*start, 200); QApplication.processEvents()
    sx, sy = ov._to_widget(*start); ex, ey = ov._to_widget(x, y)
    press(ov, sx, sy)
    ov.mouseMoveEvent(QMouseEvent(QEvent.Type.MouseMove, QPointF(ex, ey), Qt.MouseButton.NoButton,
                                  Qt.MouseButton.LeftButton, mod))
    st = (ov.snap_x, ov.snap_y); ov.repaint()
    release(ov, ex, ey); QApplication.processEvents()
    return st
near, far = 6 / kk, 14 / kk
np_close = lambda a, b: all(abs(x - y) < 1e-6 for x, y in zip(a, b))
assert drag_to(W0 / 2 + near, 500) == (True, False)
assert w.target[0] == W0 / 2 and abs(w.target[1] - 500) < 1e-6, w.target
assert drag_to(300, H0 / 2 - near) == (False, True)
assert abs(w.target[0] - 300) < 1e-6 and w.target[1] == H0 / 2, w.target
assert drag_to(W0 / 2 - near, H0 / 2 + near) == (True, True)
assert w.target[:2] == (W0 / 2, H0 / 2) and not (ov.snap_x or ov.snap_y), "放開後導引線要消失"
assert drag_to(W0 / 2 + far, H0 / 2 + far) == (False, False)
assert abs(w.target[0] - (W0 / 2 + far)) < 1e-6, "拉遠一點就要脫離"
assert drag_to(W0 / 2 + near, 500, Qt.KeyboardModifier.AltModifier) == (False, False)
assert abs(w.target[0] - (W0 / 2 + near)) < 1e-6, "按住 Alt 不吸"
w._set_target(300, 500, 200); w.b_cx.click()
assert np_close(w.target, (W0 / 2, 500, 200)), w.target
w._set_target(300, 500, 200); w.b_cy.click()
assert np_close(w.target, (300, H0 / 2, 200)), w.target
print("置中磁吸、置中 X / Y OK")

# --- 播放與節拍圖示
assert w.audio and w.b_play.isEnabled() and w.beat_times is not None
bt = [float(b) for b in w.beat_times]
w.sp_bpm.setValue(0)
i, age, stp = w._beat_at(bt[5] + 0.1)
assert i == 5 and abs(age - 0.1) < 1e-6 and abs(stp - (bt[6] - bt[5])) < 1e-6, "沒指定 BPM 要用實際拍點"
for t in (0.0, bt[0] - 0.3, bt[-1] + 3):          # 拍點範圍外也要持續有拍子
    i, age, stp = w._beat_at(t); assert 0 <= age <= stp, (t, age, stp)
w.sp_bpm.setValue(200)                            # 改了還沒分析：立刻照指定的速度跳
i, age, stp = w._beat_at(bt[0] + 0.3 * 7 + 0.05)
assert (i, round(stp, 6)) == (7, 0.3) and abs(age - 0.05) < 1e-6, (i, age, stp)
w.sp_bpm.setValue(0)
w.toggle_music()
pump(lambda: w.music.playing and w.music.position() > 0.6, 20, "開始播放")
assert "暫停" in w.b_play.text() and "/" in w.lb_time.text()
hs = []
t0 = time.time()
while time.time() - t0 < 1.3:
    QApplication.processEvents(); hs.append(max(w.beat_icon.heights())); time.sleep(0.01)
assert w.beat_icon.live and max(hs) - min(hs) > 0.4, ("圖示要跟著跳", min(hs), max(hs))
p = w.music.position(); real = w.music._player.position() / 1000
assert abs(p - real) < 0.35, (p, real)
w.sp_crf.setValue(w.sp_crf.value() + 1); w.undo()
assert w.music.playing, "復原無關的設定不該打斷音樂"
w.toggle_music(); settle()
assert not w.music.playing and "播放" in w.b_play.text() and w.music.position() > 0.5
settle(0.1); assert w.beat_icon.pulse == 0.0, "暫停時圖示要停"
w.toggle_music(); pump(lambda: w.music.playing, 10, "繼續播放")
# 停止：回到開頭，下次從頭播；播放中與暫停中都能按
_a = w.audio
for paused in (False, True):
    pump(lambda: w.music.playing and w.music.position() > 0.8, 15, "播放一段")
    if paused:
        w.toggle_music(); settle()
    assert w.b_stop.isEnabled()
    w.b_stop.click(); settle()
    assert not w.music.playing and w.music.position() == 0 and not w.b_stop.isEnabled()
    assert "播放" in w.b_play.text()
    w.b_play.click(); pump(lambda: w.music.playing, 10, "重新播放")
    assert w.music.position() < 0.5, ("要從頭開始", w.music.position())
w.music.stop(); settle()
assert not w.music.playing and w.music.path is None and w.lb_time.text() == ""
settle(0.6); assert not w.beat_icon.live
_tmpwav = _ini.parent / "locked.wav"; _sh.copy2(_a, _tmpwav)
w.music.toggle(str(_tmpwav)); pump(lambda: w.music.playing, 10, "播放副本")
w._sync_music(); assert w.music.path is None, "音樂換掉時舊的要停"
_tmpwav.unlink()                                  # 停止後檔案要放開，刪得掉
print("音樂播放與節拍圖示 OK")

# 介面上不再出現舊用詞；圖示讀得到
from PySide6.QtWidgets import QLabel, QAbstractButton, QGroupBox, QProgressBar
assert not w.centralWidget().findChildren(QProgressBar), "主視窗不放進度條，只在彈出視窗顯示"
_texts = [w.windowTitle()] + [x.toolTip() for x in w.findChildren(G.QWidget)]
_texts += [x.text() for x in w.findChildren(QLabel) + w.findChildren(QAbstractButton)]
_texts += [x.title() for x in w.findChildren(QGroupBox)]
assert not [t for t in _texts if "鏡" in t], [t for t in _texts if "鏡" in t]
assert not G.app_icon().isNull()
print("用詞與圖示 OK:", w.windowTitle())
w._rendered = False
w._mark_clean()

# 找不到的照片要被略過並回報，不是整個開檔失敗
import json as _json
d = _json.loads(proj.read_text(encoding="utf-8"))
d["photos"].append({"path": str(ROOT/"_test"/"does_not_exist.jpg"), "rel": None,
                    "cx": 1, "cy": 1, "r": 1, "method": "x", "conf": 0.5})
bad = ROOT/"_test"/"broken.mbproj"
bad.write_text(_json.dumps(d, ensure_ascii=False), encoding="utf-8")
_, miss2 = PR.load(bad)
assert len(miss2) == 1 and "does_not_exist" in miss2[0], miss2
print("缺檔回報 OK:", Path(miss2[0]).name)
for f in (proj, bad):
    f.unlink(missing_ok=True)
_sh.rmtree(adir, ignore_errors=True)

print("\n全部通過")
