"""音樂取樣對話框：波形上拖曳選取區間，試聽確認後再送去分析拍點。"""

import threading
from pathlib import Path

import numpy as np
from PySide6.QtCore import Qt, QThread, Signal, QUrl, QTimer, QRectF, QPointF
from PySide6.QtGui import QPainter, QPen, QColor, QBrush, QFont
from PySide6.QtWidgets import (
    QDialog, QVBoxLayout, QHBoxLayout, QWidget, QLabel, QPushButton,
    QDoubleSpinBox, QDialogButtonBox, QProgressBar, QApplication,
    QCheckBox, QLineEdit, QScrollBar,
)

import audiolib as A
import pipeline as P
from msgbox import QMessageBox

HANDLE_PX = 7


def fmt(t):
    t = max(0.0, float(t))
    return f"{int(t // 60):d}:{t % 60:06.3f}"


# ============================================================ 波形元件

class WaveformView(QWidget):
    """
    波形 + 可拖曳的選取區間，支援滾輪縮放。

    空白處拖曳 = 畫出新區間；區間內拖曳 = 整段平移；
    邊緣把手拖曳 = 調整單邊；按一下 = 移動播放游標；
    滾輪 = 以游標位置為中心放大／縮小時間軸（把波形拉開來微調）；
    Shift 或中鍵拖曳 = 放大後左右平移。

    鎖定長度（lock_len）時區間長度固定，拖曳只會改變起點。
    """

    selectionChanged = Signal(float, float)
    seeked = Signal(float)
    viewChanged = Signal(float, float)

    MIN_SPAN = 0.25            # 最細可以放大到 0.25 秒滿版

    def __init__(self):
        super().__init__()
        self.setMinimumHeight(170)
        self.setMouseTracking(True)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.peaks = None
        self.duration = 0.0
        self.sel = [0.0, 0.0]
        self.view = [0.0, 0.0]      # 目前畫面顯示的時間範圍
        self.lock_len = None        # 不是 None 就固定這個長度
        self.playhead = None
        self._mode = None
        self._anchor = 0.0

    def set_audio(self, peaks, duration):
        self.peaks = peaks
        self.duration = float(duration)
        self.sel = [0.0, self.duration]
        self.view = [0.0, self.duration]
        self.playhead = None
        self.update()
        self.viewChanged.emit(*self.view)
        self.selectionChanged.emit(*self.sel)

    # -------- 選取

    def set_lock(self, length):
        """固定選取長度（None = 解除）。長度超過整首就退回整首。"""
        if length:
            length = min(float(length), self.duration or float(length))
            self.lock_len = max(0.05, length)
            self.set_selection(self.sel[0], self.sel[0] + self.lock_len)
        else:
            self.lock_len = None
        self.update()

    def set_selection(self, a, b):
        a = max(0.0, min(float(a), self.duration))
        b = max(0.0, min(float(b), self.duration))
        a, b = sorted((a, b))
        if self.lock_len:
            # 長度固定，只認起點；撞到曲末就往回推
            a = min(a, max(0.0, self.duration - self.lock_len))
            b = min(self.duration, a + self.lock_len)
            a = max(0.0, b - self.lock_len)
        elif b - a < 0.05:
            b = min(self.duration, a + 0.05)
            a = max(0.0, b - 0.05)
        self.sel = [a, b]
        self.update()

    # -------- 檢視範圍（縮放／平移）

    def span(self):
        return self.view[1] - self.view[0]

    def set_view(self, a, b):
        if self.duration <= 0:
            return
        span = max(self.MIN_SPAN, min(float(b) - float(a), self.duration))
        a = max(0.0, min(float(a), self.duration - span))
        self.view = [a, a + span]
        self.update()
        self.viewChanged.emit(*self.view)

    def zoom(self, factor, pivot=None):
        """以 pivot（秒，預設畫面中央）為中心縮放。factor < 1 = 放大。"""
        if self.duration <= 0:
            return
        if pivot is None:
            pivot = (self.view[0] + self.view[1]) / 2
        span = max(self.MIN_SPAN, min(self.span() * float(factor), self.duration))
        frac = 0.5 if self.span() <= 0 else (pivot - self.view[0]) / self.span()
        self.set_view(pivot - frac * span, pivot - frac * span + span)

    def zoom_all(self):
        self.set_view(0.0, self.duration)

    def ensure_visible(self, t):
        """播放游標跑出畫面時自動捲動。"""
        if self.duration <= 0 or self.span() >= self.duration:
            return
        if t < self.view[0] or t > self.view[1]:
            self.set_view(t - self.span() * 0.1, t - self.span() * 0.1 + self.span())

    def wheelEvent(self, ev):
        if self.peaks is None or self.duration <= 0:
            return
        ticks = ev.angleDelta().y() / 120.0
        if not ticks:
            return
        self.zoom(0.8 ** ticks, self._t(ev.position().x()))
        ev.accept()

    # -------- 座標轉換

    def _plot(self):
        return QRectF(0, 18, self.width(), self.height() - 30)

    def _x(self, t):
        r = self._plot()
        sp = self.span()
        if sp <= 0:
            return r.x()
        return r.x() + (t - self.view[0]) / sp * r.width()

    def _t(self, x):
        r = self._plot()
        if r.width() <= 0:
            return 0.0
        t = self.view[0] + (x - r.x()) / r.width() * self.span()
        return min(self.duration, max(0.0, t))

    # -------- 繪製

    def paintEvent(self, ev):
        qp = QPainter(self)
        qp.setRenderHint(QPainter.RenderHint.Antialiasing, False)
        qp.fillRect(self.rect(), QColor("#121212"))
        r = self._plot()

        if self.peaks is None:
            qp.setPen(QColor("#777"))
            qp.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, "尚未載入音訊")
            return

        a, b = self.sel
        xa = max(r.x() - 2, min(self._x(a), r.right() + 2))
        xb = max(r.x() - 2, min(self._x(b), r.right() + 2))

        # 未選取的部分壓暗
        qp.fillRect(QRectF(r.x(), r.y(), xa - r.x(), r.height()), QColor(0, 0, 0, 120))
        qp.fillRect(QRectF(xb, r.y(), r.right() - xb, r.height()), QColor(0, 0, 0, 120))
        qp.fillRect(QRectF(xa, r.y(), xb - xa, r.height()),
                    QColor(255, 193, 7, 30) if self.lock_len else QColor(0, 229, 255, 26))

        # 波形：只畫目前檢視範圍，所以放大後密度會變細
        n = self.peaks.shape[0]
        mid = r.y() + r.height() / 2
        half = r.height() / 2 - 2
        w = int(r.width())
        if w > 0 and self.duration > 0:
            i0 = n * self.view[0] / self.duration
            i1 = n * self.view[1] / self.duration
            idx = np.clip(np.linspace(i0, i1 - 1, w), 0, n - 1).astype(np.int32)
            lo = self.peaks[idx, 0] * half
            hi = self.peaks[idx, 1] * half
            inside_col = QColor("#ffc107") if self.lock_len else QColor("#4dd0e1")
            for i in range(w):
                x = r.x() + i
                qp.setPen(inside_col if xa <= x <= xb else QColor("#4a4a4a"))
                y1, y2 = mid - hi[i], mid - lo[i]
                if y2 - y1 < 1:
                    y1, y2 = mid - 0.5, mid + 0.5
                qp.drawLine(int(x), int(y1), int(x), int(y2))

        # 選取邊界與把手
        edge = QColor("#ffc107") if self.lock_len else QColor("#00e5ff")
        for x in (xa, xb):
            qp.setPen(QPen(edge, 2))
            qp.drawLine(int(x), int(r.y()), int(x), int(r.bottom()))
            if not self.lock_len:
                qp.setBrush(QBrush(edge))
                qp.setPen(Qt.PenStyle.NoPen)
                qp.drawRect(QRectF(x - 3, r.y(), 6, 14))
                qp.drawRect(QRectF(x - 3, r.bottom() - 14, 6, 14))

        # 播放游標
        if self.playhead is not None and self.view[0] <= self.playhead <= self.view[1]:
            qp.setPen(QPen(QColor("#ffeb3b"), 2))
            qp.drawLine(int(self._x(self.playhead)), int(r.y()),
                        int(self._x(self.playhead)), int(r.bottom()))

        # 時間刻度：跟著縮放換單位
        qp.setPen(QColor("#999"))
        f = QFont(); f.setPointSize(8); qp.setFont(f)
        sp = self.span()
        if sp > 0:
            for cand in (0.1, 0.25, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600):
                step = cand
                if sp / cand <= 12:
                    break
            t = step * int(self.view[0] / step)
            while t <= self.view[1]:
                if t >= 0:
                    x = self._x(t)
                    qp.drawLine(int(x), 12, int(x), 17)
                    lab = (f"{int(t)//60}:{int(t)%60:02d}" if step >= 1
                           else f"{int(t)//60}:{t % 60:04.1f}")
                    qp.drawText(int(x) + 3, 11, lab)
                t += step
            if sp < self.duration - 0.01:
                qp.setPen(QColor("#ffeb3b"))
                qp.drawText(int(r.right()) - 150, 11,
                            f"放大 {self.duration / sp:.1f}×（滾輪縮放）")

    # -------- 滑鼠

    def _hit(self, x):
        xa, xb = self._x(self.sel[0]), self._x(self.sel[1])
        if self.lock_len:
            return "move" if xa <= x <= xb else "place"
        if abs(x - xa) <= HANDLE_PX:
            return "a"
        if abs(x - xb) <= HANDLE_PX:
            return "b"
        # 選取涵蓋幾乎整首時（例如剛載入的預設全選），圈內拖曳應該是「畫新區間」，
        # 否則使用者永遠沒辦法用拖曳重新框選。
        if self.duration > 0 and (self.sel[1] - self.sel[0]) >= 0.95 * self.span():
            return None
        if xa < x < xb:
            return "move"
        return None

    def mousePressEvent(self, ev):
        if self.peaks is None:
            return
        x = ev.position().x()
        t = self._t(x)
        panning = (ev.button() == Qt.MouseButton.MiddleButton
                   or ev.modifiers() & Qt.KeyboardModifier.ShiftModifier)
        if panning and self.span() < self.duration:
            self._mode = "pan"
            self._anchor = t
            self.setCursor(Qt.CursorShape.ClosedHandCursor)
            return
        self._mode = self._hit(x)
        if self._mode == "place":              # 鎖定長度：按哪裡就從哪裡開始
            self.set_selection(t, t + self.lock_len)
            self._mode = "move"
            self._anchor = t - self.sel[0]
            self.selectionChanged.emit(*self.sel)
        elif self._mode is None:
            self._mode = "new"
            self._anchor = t
            self.set_selection(t, t + 0.05)
        elif self._mode == "move":
            self._anchor = t - self.sel[0]
        self.playhead = self.sel[0]
        self.update()

    def mouseMoveEvent(self, ev):
        x = ev.position().x()
        if self._mode is None:
            hit = self._hit(x)
            self.setCursor(Qt.CursorShape.SizeHorCursor if hit in ("a", "b")
                           else (Qt.CursorShape.OpenHandCursor if hit in ("move", "place")
                                 else Qt.CursorShape.IBeamCursor))
            return
        if self._mode == "pan":
            # 拖曳時 _t() 會被檢視範圍影響，所以直接用像素換算時間
            r = self._plot()
            if r.width() > 0:
                dt = (x - r.x()) / r.width() * self.span()
                self.set_view(self._anchor - dt, self._anchor - dt + self.span())
            return
        t = self._t(x)
        if self._mode == "new":
            self.set_selection(min(self._anchor, t), max(self._anchor, t))
        elif self._mode == "a":
            self.set_selection(min(t, self.sel[1] - 0.05), self.sel[1])
        elif self._mode == "b":
            self.set_selection(self.sel[0], max(t, self.sel[0] + 0.05))
        else:
            length = self.sel[1] - self.sel[0]
            a = min(max(0.0, t - self._anchor), max(0.0, self.duration - length))
            self.set_selection(a, a + length)
        self.selectionChanged.emit(*self.sel)

    def mouseReleaseEvent(self, ev):
        if self._mode == "pan":
            self._mode = None
            self.setCursor(Qt.CursorShape.IBeamCursor)
            return
        if self._mode:
            self._mode = None
            self.selectionChanged.emit(*self.sel)
            self.seeked.emit(self.sel[0])


# ============================================================ 下載執行緒

class SourceWorker(QThread):
    msg = Signal(str)
    done = Signal(object, str, str)      # 檔案、曲名、素材庫代號（沒存進去是空的）
    failed = Signal(str)
    warn = Signal(str)

    def __init__(self, ffmpeg, url=None, source=None, title=None, lib=None):
        super().__init__()
        self.ffmpeg, self.url, self.source, self.title, self.lib = ffmpeg, url, source, title, lib
        self.stop = threading.Event()

    def _step(self, text):
        if self.stop.is_set():
            raise P.Cancelled()
        self.msg.emit(text)

    def run(self):
        try:
            path, title, vid = self.source, self.title, ""
            if self.url:
                vid = A.video_id(self.url)
                have = self.lib.find_youtube(vid) if self.lib else None
                if have:                          # 之前下載過，直接用素材庫裡的
                    self.done.emit(self.lib.source_path(have), have["title"], have["id"])
                    return
                path, title, _ = A.download_audio(self.url, self.ffmpeg, progress=self._step)
            self._step("加入音樂素材庫…")
            tid = ""
            if self.lib:
                try:
                    t = self.lib.add(path, self.ffmpeg, title, vid, self._step)
                    if self.url:
                        Path(path).unlink(missing_ok=True)       # 素材庫已經有一份了
                    path, title, tid = self.lib.source_path(t), t["title"], t["id"]
                except P.Cancelled:
                    raise
                except Exception as e:            # 磁碟滿了之類：音樂照樣能用，只是沒存進素材庫
                    self.warn.emit(str(e))
            self.done.emit(path, title or Path(path).name, tid)
        except P.Cancelled:
            pass
        except Exception as e:
            self.failed.emit(str(e))


class PeaksWorker(QThread):
    done = Signal(object, float)
    failed = Signal(str)

    def __init__(self, path, ffmpeg):
        super().__init__()
        self.path, self.ffmpeg = path, ffmpeg

    def run(self):
        try:
            peaks, dur = A.waveform(self.path, self.ffmpeg)
            self.done.emit(peaks, dur)
        except Exception as e:
            self.failed.emit(str(e))


# ============================================================ 對話框

class AudioTrimDialog(QDialog):
    """載入音訊 -> 波形上拖曳選取 -> 試聽 -> 確認後擷取成 wav。"""

    def __init__(self, parent, ffmpeg, source=None, url=None,
                 sel=None, need_n=0, need_step=0.0, need_label="",
                 lib=None, title=None, clip=None):
        """
        lib        = 音樂素材庫；有給的話，音樂一載入就會存進去，選好的片段也會。
        clip       = 正在編輯的素材庫片段（{"id", "name", "replace"}），可以選擇覆蓋它或另存一份，
                     replace 是預設要不要覆蓋。
        sel        = 重新編輯時帶回上次選的 (起, 訖)，讓使用者接著調整同一個音源。
        need_n/step= 目前的照片張數與每張秒數，用來算「推薦長度」並提醒素材會不會用不完。
        need_label = 顯示用的節奏說明，例如「120.0 BPM × 2 拍」。
        """
        super().__init__(parent)
        self.setWindowTitle("音樂取樣")
        self.resize(980, 480)
        self.ffmpeg = ffmpeg
        self.src = Path(source) if source else None
        self.title = title or (self.src.name if self.src else "")
        self.lib, self.clip = lib, clip
        self.track_id = ""            # 這首在素材庫裡的代號；沒存進去就是空的
        self.saved = None             # 這次存進素材庫的片段
        self.use = False              # 按的是「使用這段」，不是「只存到素材庫」
        self.result_path = None
        self.worker = None
        self._player = None
        self._out = None
        self._scan = False
        self._closed = False
        self._prev = None
        self._init_sel = tuple(sel) if sel else None
        self.need_n = int(need_n or 0)
        self.need_step = float(need_step or 0.0)
        self.need_label = need_label

        v = QVBoxLayout(self)
        self.lb_title = QLabel("載入中…")
        self.lb_title.setTextFormat(Qt.TextFormat.PlainText)      # 標題來自網路，不當 HTML 解讀
        self.lb_title.setStyleSheet("font-weight:600;")
        v.addWidget(self.lb_title)

        self.bar = QProgressBar()
        self.bar.setRange(0, 0)
        v.addWidget(self.bar)

        self.wave = WaveformView()
        self.wave.selectionChanged.connect(self._on_sel)
        self.wave.seeked.connect(self._seek)
        self.wave.viewChanged.connect(self._on_view)
        v.addWidget(self.wave, 1)

        zrow = QHBoxLayout()
        self.scroll = QScrollBar(Qt.Orientation.Horizontal)
        self.scroll.setRange(0, 0)
        self.scroll.valueChanged.connect(self._on_scroll)
        self.scroll.setToolTip("放大後左右捲動（也可以按住 Shift 或中鍵拖曳波形）")
        b_zo = QPushButton("－"); b_zo.setFixedWidth(34)
        b_zo.setToolTip("縮小時間軸")
        b_zo.clicked.connect(lambda: self.wave.zoom(1.6))
        b_zi = QPushButton("＋"); b_zi.setFixedWidth(34)
        b_zi.setToolTip("放大時間軸（也可以直接用滑鼠滾輪）")
        b_zi.clicked.connect(lambda: self.wave.zoom(1 / 1.6))
        b_za = QPushButton("全部顯示")
        b_za.clicked.connect(self.wave.zoom_all)
        zrow.addWidget(self.scroll, 1)
        zrow.addWidget(b_zo); zrow.addWidget(b_zi); zrow.addWidget(b_za)
        v.addLayout(zrow)

        nrow = QHBoxLayout()
        self.cb_lock = QCheckBox("固定長度")
        self.cb_lock.setToolTip("鎖住長度後，拖曳波形只會改變開始位置，長度維持剛好夠放所有照片")
        self.cb_lock.toggled.connect(self._on_lock)
        self.lb_need = QLabel("")
        self.lb_need.setWordWrap(True)
        nrow.addWidget(self.cb_lock)
        nrow.addWidget(self.lb_need, 1)
        v.addLayout(nrow)

        row = QHBoxLayout()
        self.b_play = QPushButton("▶ 試聽選取")
        self.b_play.setToolTip("只播選取範圍（空白鍵）")
        self.b_play.clicked.connect(self.toggle_play)
        self.b_scan = QPushButton("▶ 試聽全曲")
        self.b_scan.setToolTip("從播放游標一路往下播，用來找起訖點")
        self.b_scan.clicked.connect(self.toggle_scan)
        self.b_all = QPushButton("全選")
        self.b_all.clicked.connect(lambda: (self.wave.set_selection(0, self.wave.duration),
                                            self._on_sel(0, self.wave.duration)))
        row.addWidget(self.b_play); row.addWidget(self.b_scan); row.addWidget(self.b_all)
        row.addSpacing(14)
        self.b_in = QPushButton("[ 設為起點")
        self.b_in.setToolTip("把播放游標的位置當成起點（I）")
        self.b_in.clicked.connect(self.mark_in)
        self.b_out = QPushButton("設為終點 ]")
        self.b_out.setToolTip("把播放游標的位置當成終點（O）")
        self.b_out.clicked.connect(self.mark_out)
        for b in (self.b_in, self.b_out):
            b.setEnabled(False)       # 要先有播放游標才有意義
        row.addWidget(self.b_in); row.addWidget(self.b_out)
        row.addSpacing(14)
        self.sp_a = QDoubleSpinBox(); self.sp_b = QDoubleSpinBox()
        for sp in (self.sp_a, self.sp_b):
            sp.setDecimals(3); sp.setSingleStep(0.1); sp.setRange(0, 86400)
            sp.setSuffix(" 秒")
            sp.valueChanged.connect(self._on_spin)
        row.addWidget(QLabel("起點")); row.addWidget(self.sp_a)
        row.addWidget(QLabel("終點")); row.addWidget(self.sp_b)
        self.lb_len = QLabel("—")
        row.addWidget(self.lb_len); row.addStretch(1)
        v.addLayout(row)

        self.box = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok |
                                    QDialogButtonBox.StandardButton.Cancel)
        self.box.button(QDialogButtonBox.StandardButton.Ok).setText("使用這段")
        self.box.button(QDialogButtonBox.StandardButton.Cancel).setText("取消")
        self.box.accepted.connect(self.accept)
        self.box.rejected.connect(self.reject)
        last = QHBoxLayout()
        self.ed_name = QLineEdit()
        self.ed_name.setPlaceholderText("片段名稱（可留空）")
        self.ed_name.setMaxLength(200)
        self.cb_replace = QCheckBox("覆蓋原本的片段")
        self.cb_replace.setToolTip("不勾選就另外存成一個新片段，原本的保留")
        self.b_store = QPushButton("只存到素材庫")
        self.b_store.setToolTip("把這段存起來以後用，目前專案的音樂不變")
        self.b_store.setAutoDefault(False)
        self.b_store.clicked.connect(lambda: self._finish(False))
        if clip and clip.get("replace"):
            self.cb_replace.setChecked(True)
            self.ed_name.setText(clip["name"])
        for x in (self.ed_name, self.cb_replace, self.b_store):
            x.setVisible(lib is not None)
        self.cb_replace.setVisible(bool(lib and clip))
        self.cb_replace.toggled.connect(self._on_replace)
        last.addWidget(self.ed_name, 1)
        last.addWidget(self.cb_replace)
        last.addStretch(0 if lib else 1)
        last.addWidget(self.b_store)
        last.addWidget(self.box)
        v.addLayout(last)

        # DAW 習慣的快捷鍵
        from PySide6.QtGui import QShortcut, QKeySequence
        for key, fn in (("I", self.mark_in), ("O", self.mark_out),
                        ("Space", self.toggle_play), ("Shift+Space", self.toggle_scan)):
            QShortcut(QKeySequence(key), self, activated=fn)

        self._enable(False)

        if url or (self.src and lib):
            self.lb_title.setText(f"正在下載：{url}" if url else "讀取音樂檔…")
            self.worker = SourceWorker(ffmpeg, url, self.src, title or (self.src and self.src.stem), lib)
            self.worker.msg.connect(self.lb_title.setText)
            self.worker.done.connect(self._loaded)
            self.worker.failed.connect(self._fail)
            self.worker.warn.connect(self._not_stored)
            self.worker.start()
        elif self.src:
            self._load_peaks()

    # -------- 載入

    def _enable(self, on):
        self.cb_lock.setEnabled(on and self.need_n > 0 and self.need_step > 0)
        self.scroll.setEnabled(on)
        self.b_play.setEnabled(on)
        self.b_scan.setEnabled(on)
        self.b_all.setEnabled(on)
        self.sp_a.setEnabled(on)
        self.sp_b.setEnabled(on)
        self.box.button(QDialogButtonBox.StandardButton.Ok).setEnabled(on)
        self.b_store.setEnabled(on and bool(self.track_id))
        self.cb_replace.setEnabled(on)
        self.bar.setVisible(not on)
        if not on:
            self.b_in.setEnabled(False)
            self.b_out.setEnabled(False)

    def _not_stored(self, why):
        QMessageBox.warning(self, "沒有存進素材庫",
                            f"這首音樂可以照常使用，但沒有存進音樂素材庫：\n{why}")

    def _on_replace(self, on):
        """另存新片段時不要沿用舊名字，免得兩個片段分不清楚。"""
        name = self.ed_name.text()
        if on and not name:
            self.ed_name.setText(self.clip["name"])
        elif not on and name == self.clip["name"]:
            self.ed_name.clear()

    def _loaded(self, path, title, tid):
        if self._closed:
            return
        self._prev, self.worker = self.worker, None       # 執行緒收尾前先留著參考
        self.src, self.track_id = Path(path), tid
        self.title = title
        self.lb_title.setText(f"{title}　—　分析波形中…")
        self._load_peaks()

    def _load_peaks(self):
        self.worker = PeaksWorker(self.src, self.ffmpeg)
        self.worker.done.connect(self._peaks_ready)
        self.worker.failed.connect(self._fail)
        self.worker.start()

    def _peaks_ready(self, peaks, dur):
        self.wave.set_audio(peaks, dur)
        for sp in (self.sp_a, self.sp_b):
            sp.setRange(0, dur)
        self.lb_title.setText(f"{self.title}　—　長度 {fmt(dur)}　"
                              f"（拖曳選取片段，滾輪可放大時間軸微調）")
        self._enable(True)
        if self._init_sel:
            a, b = self._init_sel
            self.wave.set_selection(a, b)
        self._on_sel(*self.wave.sel)

    def _fail(self, msg):
        if self._closed:
            return
        self.bar.setVisible(False)
        QMessageBox.critical(self, "音訊載入失敗", msg)
        self.reject()

    # -------- 選取同步

    def _on_sel(self, a, b):
        for sp, val in ((self.sp_a, a), (self.sp_b, b)):
            sp.blockSignals(True); sp.setValue(val); sp.blockSignals(False)
        self.lb_len.setText(f"長度 {fmt(b - a)}")
        self._sync_marks()
        self._sync_need()

    def _sync_marks(self):
        on = self.wave.playhead is not None and self.wave.peaks is not None
        self.b_in.setEnabled(on)
        self.b_out.setEnabled(on)
        if on:
            self.b_in.setText(f"[ 設為起點 {fmt(self.wave.playhead)}")
            self.b_out.setText(f"設為終點 {fmt(self.wave.playhead)} ]")
        else:
            self.b_in.setText("[ 設為起點")
            self.b_out.setText("設為終點 ]")

    # -------- 推薦長度與素材夠不夠

    def need_seconds(self):
        """目前設定要放完所有照片需要的秒數。"""
        if self.need_n <= 0 or self.need_step <= 0:
            return 0.0
        return self.need_n * self.need_step

    def _sync_need(self):
        need = self.need_seconds()
        if need <= 0:
            self.lb_need.setText("")
            return
        got = self.wave.sel[1] - self.wave.sel[0]
        fits = int(got / self.need_step + 1e-6)
        tag = f"（{self.need_n} 張 × {self.need_step:.3f} 秒"
        tag += f"，{self.need_label}）" if self.need_label else "）"
        if fits < self.need_n:
            self.lb_need.setStyleSheet("color:#ffb300;")
            self.lb_need.setText(
                f"⚠ 這段只有 {got:.2f} 秒，放得下 {fits} 張，"
                f"剩下 {self.need_n - fits} 張會用不到。"
                f"建議長度 {need:.2f} 秒 {tag}")
        else:
            self.lb_need.setStyleSheet("color:#8bc34a;")
            extra = got - need
            tail = f"，多出 {extra:.2f} 秒" if extra > 0.05 else ""
            self.lb_need.setText(f"✓ 這段 {got:.2f} 秒夠放完 {self.need_n} 張"
                                 f"{tail}　建議長度 {need:.2f} 秒 {tag}")
        self.cb_lock.setText(f"固定長度 {min(need, self.wave.duration or need):.2f} 秒")

    def _on_lock(self, on):
        """鎖定長度：長度固定成剛好放完所有照片，拖曳只改開始位置。"""
        need = self.need_seconds()
        if on and need > 0:
            if self.wave.duration and need > self.wave.duration:
                QMessageBox.information(
                    self, "音樂不夠長",
                    f"整首只有 {self.wave.duration:.2f} 秒，"
                    f"放完 {self.need_n} 張需要 {need:.2f} 秒。\n"
                    f"請減少照片、調快節奏，或換一首長一點的音樂。")
            self.wave.set_lock(need)
        else:
            self.wave.set_lock(None)
        self._on_sel(*self.wave.sel)

    # -------- 縮放捲動

    def _on_view(self, a, b):
        span = b - a
        dur = self.wave.duration
        if dur <= 0 or span >= dur:
            self.scroll.blockSignals(True)
            self.scroll.setRange(0, 0)
            self.scroll.blockSignals(False)
            return
        self.scroll.blockSignals(True)
        self.scroll.setRange(0, int((dur - span) * 100))
        self.scroll.setPageStep(int(span * 100))
        self.scroll.setValue(int(a * 100))
        self.scroll.blockSignals(False)

    def _on_scroll(self, v):
        a = v / 100.0
        self.wave.set_view(a, a + self.wave.span())

    def _on_spin(self):
        a, b = self.sp_a.value(), self.sp_b.value()
        if b <= a:
            b = a + 0.05
        self.wave.set_selection(a, b)
        self.lb_len.setText(f"長度 {fmt(b - a)}")

    # -------- 試聽

    def _ensure_player(self):
        if self._player is not None:
            return self._player
        from PySide6.QtMultimedia import QMediaPlayer, QAudioOutput
        self._audio_out = QAudioOutput()
        self._audio_out.setVolume(0.9)
        self._player = QMediaPlayer()
        self._player.setAudioOutput(self._audio_out)
        self._player.setSource(QUrl.fromLocalFile(str(Path(self.src).resolve())))
        self._player.positionChanged.connect(self._on_pos)
        return self._player

    def toggle_play(self):
        from PySide6.QtMultimedia import QMediaPlayer
        p = self._ensure_player()
        if p.playbackState() == QMediaPlayer.PlaybackState.PlayingState:
            self.stop()
            return
        self._scan = False
        p.setPosition(int(self.wave.sel[0] * 1000))
        p.play()
        self.b_play.setText("■ 停止")

    def toggle_scan(self):
        """從現在的播放游標往下播，播到哪就能在哪按「設為起點／終點」。"""
        from PySide6.QtMultimedia import QMediaPlayer
        p = self._ensure_player()
        if p.playbackState() == QMediaPlayer.PlaybackState.PlayingState:
            self.stop()
            return
        self._scan = True
        t = self.wave.playhead
        if t is None or t >= self.wave.duration - 0.05:
            t = 0.0
        p.setPosition(int(t * 1000))
        p.play()
        self.b_scan.setText("■ 停止")

    def mark_in(self):
        """游標處設為起點；若已越過終點，終點順勢推到曲末。"""
        t = self.wave.playhead
        if t is None:
            return
        a = max(0.0, min(float(t), self.wave.duration - 0.05))
        b = self.wave.sel[1]
        if b <= a + 0.05:
            b = self.wave.duration
        self.wave.set_selection(a, b)
        self._on_sel(a, b)

    def mark_out(self):
        """游標處設為終點；若已落在起點之前，起點退回曲首。"""
        t = self.wave.playhead
        if t is None:
            return
        b = max(0.05, min(float(t), self.wave.duration))
        a = self.wave.sel[0]
        if b <= a + 0.05:
            a = 0.0
        self.wave.set_selection(a, b)
        self._on_sel(a, b)

    def stop(self):
        if self._player:
            self._player.stop()
        self.b_play.setText("▶ 試聽選取")
        self.b_scan.setText("▶ 試聽全曲")
        if not self._scan:
            self.wave.playhead = self.wave.sel[0]
        self.wave.update()
        self._sync_marks()

    def _seek(self, t):
        if self._player:
            self._player.setPosition(int(t * 1000))

    def _on_pos(self, ms):
        t = ms / 1000.0
        self.wave.playhead = t
        self.wave.ensure_visible(t)
        self.wave.update()
        self._sync_marks()
        if not self._scan and t >= self.wave.sel[1]:   # 試聽選取時播到結尾就停
            self.stop()

    # -------- 結果

    def accept(self):
        self._finish(True)

    def _finish(self, use):
        self.stop()
        a, b = self.wave.sel
        if b - a < 0.5:
            QMessageBox.information(self, "片段太短", "請選擇至少 0.5 秒的片段")
            return
        try:
            QApplication.setOverrideCursor(Qt.CursorShape.WaitCursor)
            out = A.cache_dir() / A.work_name(self.title, a, b)
            self.result_path = A.extract(self.src, a, b, out, self.ffmpeg)
        except Exception as e:
            QMessageBox.critical(self, "擷取失敗", str(e))
            return
        finally:
            QApplication.restoreOverrideCursor()
        if self.track_id:
            try:
                self.saved = self.lib.save_clip(
                    self.track_id, a, b, self.result_path, self.ed_name.text(),
                    self.clip["id"] if self.clip and self.cb_replace.isChecked() else None)
            except Exception as e:
                if not use:
                    QMessageBox.critical(self, "儲存失敗", str(e))
                    return
                self._not_stored(str(e))
        self.use = use
        super().accept()

    def reject(self):
        self.stop()
        super().reject()

    def threads(self):
        """還在跑的背景工作。取消下載後它要過一會兒才停得下來。"""
        return [w for w in (self.worker, self._prev) if w and w.isRunning()]

    def done(self, r):
        self._closed = True
        if isinstance(self.worker, SourceWorker):
            self.worker.stop.set()
        if self._player:
            self._player.setSource(QUrl())        # 放開檔案，之後才能從素材庫刪除
        super().done(r)
