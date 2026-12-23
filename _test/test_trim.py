"""音樂取樣對話框測試：波形載入 -> 拖曳選取 -> 擷取 -> 拍點分析。"""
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
from PySide6.QtCore import Qt, QPointF
from PySide6.QtGui import QMouseEvent
import audiolib as A, pipeline as P, beats as B
from trimdialog import AudioTrimDialog, WaveformView

def pump(cond, t=120, label=""):
    t0=time.time()
    while not cond():
        QApplication.processEvents(); time.sleep(0.01)
        if time.time()-t0>t: raise TimeoutError(label)
    QApplication.processEvents()

app = QApplication([])
ff = P.find_ffmpeg(); assert ff, "找不到 ffmpeg"
src = ROOT/"_test"/"click.wav"          # 16s, 120 BPM

dlg = AudioTrimDialog(None, ff, source=str(src))
pump(lambda: dlg.wave.peaks is not None, 120, "波形載入")
print(f"波形: {dlg.wave.peaks.shape}  長度={dlg.wave.duration:.2f}s")
assert abs(dlg.wave.duration - 16.0) < 0.05
assert dlg.wave.sel == [0.0, dlg.wave.duration], dlg.wave.sel

# --- 模擬在波形上拖曳選取 4s ~ 12s
dlg.wave.resize(800, 180)
QApplication.processEvents()
def press(x):
    dlg.wave.mousePressEvent(QMouseEvent(QMouseEvent.Type.MouseButtonPress, QPointF(x,90),
        Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier))
def move(x):
    dlg.wave.mouseMoveEvent(QMouseEvent(QMouseEvent.Type.MouseMove, QPointF(x,90),
        Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier))
def release(x):
    dlg.wave.mouseReleaseEvent(QMouseEvent(QMouseEvent.Type.MouseButtonRelease, QPointF(x,90),
        Qt.MouseButton.LeftButton, Qt.MouseButton.NoButton, Qt.KeyboardModifier.NoModifier))

W = dlg.wave.width()
x1, x2 = W*4/16.0, W*12/16.0
press(x1); move(x2); release(x2)
QApplication.processEvents()
a, b = dlg.wave.sel
print(f"拖曳選取 -> {a:.2f}s ~ {b:.2f}s")
assert abs(a-4.0) < 0.15 and abs(b-12.0) < 0.15, (a, b)
assert abs(dlg.sp_a.value()-a) < 1e-6 and abs(dlg.sp_b.value()-b) < 1e-6, "數值欄沒同步"

# --- 拖曳右邊把手縮短到 10s
xb = dlg.wave._x(b)
press(xb); move(W*10/16.0); release(W*10/16.0)
QApplication.processEvents()
a2, b2 = dlg.wave.sel
print(f"拖把手 -> {a2:.2f}s ~ {b2:.2f}s")
assert abs(a2-4.0) < 0.15 and abs(b2-10.0) < 0.15, (a2, b2)

# --- 區間內拖曳整段平移
inside = (dlg.wave._x(a2)+dlg.wave._x(b2))/2
press(inside); move(inside + W*2/16.0); release(inside + W*2/16.0)
QApplication.processEvents()
a3, b3 = dlg.wave.sel
print(f"整段平移 -> {a3:.2f}s ~ {b3:.2f}s")
assert abs((b3-a3)-(b2-a2)) < 0.05, "平移時長度應不變"
assert abs(a3-6.0) < 0.2, a3

# --- 數值欄反向同步
dlg.sp_a.setValue(2.5); dlg.sp_b.setValue(11.5)
QApplication.processEvents()
assert abs(dlg.wave.sel[0]-2.5)<1e-6 and abs(dlg.wave.sel[1]-11.5)<1e-6, dlg.wave.sel

# --- 確認擷取
dlg.accept()
out = dlg.result_path
assert out and Path(out).exists(), "沒有產生擷取檔"
dur = A.probe_duration(out, ff)
print(f"擷取檔: {Path(out).name}  長度={dur:.3f}s （預期 9.000）")
assert abs(dur-9.0) < 0.02, dur

# --- 擷取後的片段餵進拍點分析
bpm, times, d = B.analyse(out, ff)
print(f"拍點分析: {bpm:.1f} BPM, {len(times)} 個拍點, {d:.2f}s")
assert 110 < bpm < 130, bpm
assert abs(d-9.0) < 0.05, d

# --- 繪製不會炸（offscreen 下仍會走完 paintEvent）
dlg.wave.playhead = 5.0
dlg.wave.repaint()
print("波形繪製 OK")

# --- 設為起點 / 設為終點（模擬播放游標停在某處）
assert not dlg.b_in.isEnabled() or dlg.wave.playhead is not None
dlg.wave.set_selection(2.0, 14.0); dlg._on_sel(2.0, 14.0)
dlg.wave.playhead = 5.0
dlg._sync_marks()
assert dlg.b_in.isEnabled() and dlg.b_out.isEnabled(), "有游標時標記鈕應可按"
dlg.mark_in()
QApplication.processEvents()
assert abs(dlg.wave.sel[0] - 5.0) < 1e-6 and abs(dlg.wave.sel[1] - 14.0) < 1e-6, dlg.wave.sel
assert abs(dlg.sp_a.value() - 5.0) < 1e-6, dlg.sp_a.value()
dlg.wave.playhead = 9.5
dlg.mark_out()
QApplication.processEvents()
assert abs(dlg.wave.sel[0] - 5.0) < 1e-6 and abs(dlg.wave.sel[1] - 9.5) < 1e-6, dlg.wave.sel
print(f"設為起點/終點 OK -> {dlg.wave.sel[0]:.2f}s ~ {dlg.wave.sel[1]:.2f}s")

# 終點標在起點之前時，起點要退回曲首（反之亦然），不能產生倒反區間
dlg.wave.playhead = 1.0
dlg.mark_out()
assert tuple(dlg.wave.sel) == (0.0, 1.0), dlg.wave.sel
dlg.wave.set_selection(3.0, 6.0); dlg._on_sel(3.0, 6.0)
dlg.wave.playhead = 11.0
dlg.mark_in()
assert abs(dlg.wave.sel[0] - 11.0) < 1e-6 and abs(dlg.wave.sel[1] - dlg.wave.duration) < 1e-6, dlg.wave.sel
print("越界標記自動補到曲首/曲末 OK:", tuple(round(v, 2) for v in dlg.wave.sel))

# 試聽全曲模式不應在選取結尾停下
dlg.wave.set_selection(2.0, 4.0); dlg._on_sel(2.0, 4.0)
dlg._scan = True
dlg._on_pos(9000)
assert abs(dlg.wave.playhead - 9.0) < 1e-6, dlg.wave.playhead
print("試聽全曲游標 OK:", dlg.wave.playhead)

# --- 滾輪縮放：以游標處為中心放大，波形密度變細
dlg.wave.zoom_all()
assert dlg.wave.view == [0.0, dlg.wave.duration], dlg.wave.view
from PySide6.QtGui import QWheelEvent
from PySide6.QtCore import QPoint
def wheel(x, dy):
    dlg.wave.wheelEvent(QWheelEvent(
        QPointF(x, 90), dlg.wave.mapToGlobal(QPointF(x, 90)), QPoint(0, 0), QPoint(0, dy),
        Qt.MouseButton.NoButton, Qt.KeyboardModifier.NoModifier,
        Qt.ScrollPhase.NoScrollPhase, False))
pivot = dlg.wave._t(W * 8 / 16.0)
wheel(W * 8 / 16.0, 360)                       # 往上滾 3 格 = 放大
span = dlg.wave.span()
print(f"滾輪放大 -> 檢視 {dlg.wave.view[0]:.2f}s ~ {dlg.wave.view[1]:.2f}s（{span:.2f}s）")
assert span < dlg.wave.duration * 0.55, span
assert abs(dlg.wave._t(W * 8 / 16.0) - pivot) < 0.25, "放大後游標底下的時間點應該不動"
assert dlg.scroll.maximum() > 0, "放大後應該出現捲動範圍"
wheel(W * 8 / 16.0, -360)                      # 滾回去
assert dlg.wave.span() > span * 1.5, dlg.wave.span()

# 放大後波形仍然畫得出來（索引換算不能越界）
dlg.wave.set_view(3.0, 4.0)
dlg.wave.repaint()
assert abs(dlg.wave.span() - 1.0) < 1e-6, dlg.wave.view
# 捲軸與檢視範圍雙向同步
dlg._on_scroll(int(7.0 * 100))
assert abs(dlg.wave.view[0] - 7.0) < 0.02, dlg.wave.view
# 放大後可用 Shift 拖曳平移
v0 = dlg.wave.view[0]
dlg.wave.mousePressEvent(QMouseEvent(QMouseEvent.Type.MouseButtonPress, QPointF(W/2, 90),
    Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.ShiftModifier))
assert dlg.wave._mode == "pan", dlg.wave._mode
move(W/2 - 100); release(W/2 - 100)
assert dlg.wave.view[0] > v0, (v0, dlg.wave.view)
print(f"平移 OK -> {dlg.wave.view[0]:.2f}s ~ {dlg.wave.view[1]:.2f}s")
dlg.wave.zoom_all()

# --- 固定長度：依張數 × 每張秒數算出推薦長度，拖曳只改開始位置
dlg2 = AudioTrimDialog(None, ff, source=str(src), sel=(2.0, 6.0),
                       need_n=12, need_step=0.5, need_label="120.0 BPM × 1 拍")
pump(lambda: dlg2.wave.peaks is not None, 120, "波形載入2")
assert abs(dlg2.wave.sel[0] - 2.0) < 1e-6 and abs(dlg2.wave.sel[1] - 6.0) < 1e-6, dlg2.wave.sel
print("帶回上次選取 OK:", tuple(round(v, 2) for v in dlg2.wave.sel))
assert "剩下" in dlg2.lb_need.text() and "6.00 秒" in dlg2.lb_need.text(), dlg2.lb_need.text()
print("不足提示:", dlg2.lb_need.text())
assert dlg2.need_seconds() == 6.0
dlg2.wave.resize(800, 180); QApplication.processEvents()
dlg2.cb_lock.setChecked(True)
QApplication.processEvents()
assert dlg2.wave.lock_len == 6.0, dlg2.wave.lock_len
assert abs((dlg2.wave.sel[1] - dlg2.wave.sel[0]) - 6.0) < 1e-6, dlg2.wave.sel
assert "✓" in dlg2.lb_need.text(), dlg2.lb_need.text()
W2 = dlg2.wave.width()
def press2(x):
    dlg2.wave.mousePressEvent(QMouseEvent(QMouseEvent.Type.MouseButtonPress, QPointF(x,90),
        Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier))
def move2(x):
    dlg2.wave.mouseMoveEvent(QMouseEvent(QMouseEvent.Type.MouseMove, QPointF(x,90),
        Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier))
press2(W2 * 9 / 16.0); move2(W2 * 9 / 16.0)
QApplication.processEvents()
a4, b4 = dlg2.wave.sel
print(f"固定長度拖曳 -> {a4:.2f}s ~ {b4:.2f}s")
assert abs(a4 - 9.0) < 0.2, a4
assert abs((b4 - a4) - 6.0) < 1e-6, (a4, b4)
# 拖到曲末要自動往回靠，不能超出
move2(W2 * 15.5 / 16.0)
a5, b5 = dlg2.wave.sel
assert abs(b5 - dlg2.wave.duration) < 1e-6 and abs((b5 - a5) - 6.0) < 1e-6, (a5, b5)
print(f"撞到曲末自動靠齊 OK -> {a5:.2f}s ~ {b5:.2f}s")
dlg2.cb_lock.setChecked(False)
assert dlg2.wave.lock_len is None
dlg2.reject()

print("\n全部通過")
