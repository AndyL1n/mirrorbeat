"""
對拍剪輯器 — 圖形介面。

功能：加入照片、拖曳排序、逐張校正主體圓、匯入音樂自動分析拍點、輸出對拍影片。
"""

import html
import json
import math
import os
import re
import sys
import tempfile
import threading
import time
from datetime import datetime
from pathlib import Path

import numpy as np
from PySide6.QtCore import (Qt, QEvent, QEventLoop, QObject, QThread, Signal, QSize, QSettings, QTimer,
                            QPointF, QRectF, QUrl)
from PySide6.QtGui import QPainter, QPen, QColor, QBrush, QDesktopServices
from PySide6.QtGui import QPixmap, QImage, QIcon, QAction, QActionGroup, QKeySequence
from PySide6.QtWidgets import (
    QApplication, QMainWindow, QWidget, QVBoxLayout, QHBoxLayout, QGridLayout,
    QPushButton, QLabel, QListWidget, QListWidgetItem, QAbstractItemView,
    QFileDialog, QGroupBox, QSpinBox, QDoubleSpinBox, QComboBox, QCheckBox,
    QProgressBar, QPlainTextEdit, QSplitter, QStatusBar, QSlider,
    QDialog, QInputDialog, QDialogButtonBox, QFrame, QLineEdit, QScrollArea,
    QAbstractSpinBox, QSizePolicy, QStyledItemDelegate, QStyleOptionViewItem,
    QTabWidget, QToolButton,
)

import audiolib as A
import beats as B
import encoders as E
import fx as FX
import housekeeping as HK
import musiclib as ML
import overlay as OV
import pipeline as P
import project as PR
from live import LivePreview
from msgbox import QMessageBox
from musicpanel import MusicPanel
from panels import EffectsBox, TextBox
from trimdialog import AudioTrimDialog

THUMB = 256          # 縮圖實際存的大小，各種檢視方式再縮到需要的尺寸
# 素材庫的檢視方式：(代號, 名稱, 縮圖大小, 是否格狀)
VIEWS = (("list", "詳細清單", 110, False), ("compact", "精簡清單", 34, False),
         ("grid_s", "小縮圖", 84, True), ("grid_l", "大縮圖", 150, True))


APP_NAME = "對拍剪輯器"
DEFAULT_NAME = "yyyy_MM_dd_HH_mm"


def stamp(template=None, now=None):
    """
    依範本產生預設檔名（不含副檔名），例如 yyyy_MM_dd_HH_mm -> 2026_12_23_22_50。
    檔名不能用的字元會換成底線；範本是空的就用預設範本。
    """
    now = now or datetime.now()

    def fill(t):
        t = re.sub(r"\.mp4$", "", t.strip(), flags=re.I)
        return re.sub(r'[<>:"/\\|?*\x00-\x1f]', "_", OV.format_time(t, now)).strip(" .")

    return fill(template or "") or fill(DEFAULT_NAME)


def app_icon():
    """視窗圖示；打包後從 exe 內附的資源讀。"""
    f = P._bundled_dir() / "assets" / "icon.ico"
    return QIcon(str(f)) if f.exists() else QIcon()


# ============================================================ 資料

class Clip:
    def __init__(self, path):
        self.path = Path(path)
        self.cx = self.cy = self.r = None
        self.method = ""
        self.conf = 0.0
        self.size = (0, 0)
        self.taken = None          # 拍攝時間 datetime
        self.time_src = ""         # 時間來源：EXIF 拍攝時間 / EXIF 修改時間 / 檔案時間
        self.icon = None
        # 打包進專案後實際用的是 0001_xxx.jpg，清單仍顯示原始檔名比較好認
        self.orig_name = None
        self.beats = None          # 這張要停幾拍，None = 跟著「每張幾拍」
        self.skip = False          # 暫時不輸出，但留在清單裡

    def __getstate__(self):
        # 在清單裡拖曳時 Qt 會把項目資料序列化，QIcon 不能序列化，要排除
        return {**self.__dict__, "icon": None}

    @property
    def name(self):
        return self.orig_name or self.path.name

    @property
    def detected(self):
        return self.r is not None

    @property
    def needs_review(self):
        return self.detected and self.conf < 0.5 and not self.skip

    def when(self):
        if not self.taken:
            return "時間未知"
        tag = "" if self.time_src == "EXIF 拍攝時間" else f"（{self.time_src}）"
        return self.taken.strftime("%Y-%m-%d %H:%M:%S") + tag

    def label(self):
        if not self.detected:
            return f"{self.name}\n{self.when()}\n（尚未偵測）{self._extra()}"
        mark = "✓" if self.conf >= 0.5 else "⚠ 請檢查"
        return f"{self.name}\n{self.when()}\nr={self.r:.0f}px  {mark}{self._extra()}"

    def _extra(self):
        return (f"  停 {self.beats} 拍" if self.beats else "") + ("  不輸出" if self.skip else "")

    def mark(self):
        return ("…" if not self.detected else "✓" if self.conf >= 0.5 else "⚠") + self._extra()


def bgr_to_pixmap(img, max_side=None):
    import cv2
    if max_side:
        h, w = img.shape[:2]
        s = max_side / max(h, w)
        if s < 1:
            img = cv2.resize(img, None, fx=s, fy=s, interpolation=cv2.INTER_AREA)
    img = np.ascontiguousarray(img[:, :, ::-1])
    h, w, _ = img.shape
    return QPixmap.fromImage(QImage(img.data, w, h, 3 * w, QImage.Format.Format_RGB888).copy())


def fit_pixmap(bgr, w, h):
    """
    把 BGR 影像縮到剛好 w×h 裝置像素再轉成 pixmap。
    交給 QPainter 硬拉伸會鋸齒或發糊；這裡縮小用 INTER_AREA、放大用 LANCZOS4，
    看起來才會跟用看圖軟體單獨打開時一樣清楚。
    """
    import cv2
    w, h = max(1, int(w)), max(1, int(h))
    ih, iw = bgr.shape[:2]
    if (iw, ih) != (w, h):
        interp = cv2.INTER_AREA if w < iw else cv2.INTER_LANCZOS4
        bgr = cv2.resize(bgr, (w, h), interpolation=interp)
    return bgr_to_pixmap(bgr)


def draw_sharp(widget, qp, rect, pix, bgr=None):
    """
    在 rect 裡畫影像，並快取「剛好等於螢幕像素」的版本（含高 DPI 縮放）。
    有原始 BGR 就從原始資料重新縮，沒有就用 Qt 的平滑縮放。
    """
    dpr = widget.devicePixelRatioF()
    dw, dh = max(1, int(round(rect.width() * dpr))), max(1, int(round(rect.height() * dpr)))
    src = id(bgr) if bgr is not None else pix.cacheKey()
    key = (src, dw, dh)
    if getattr(widget, "_disp_key", None) != key:
        if bgr is not None:
            disp = fit_pixmap(bgr, dw, dh)
        elif (pix.width(), pix.height()) == (dw, dh):
            disp = pix
        else:
            disp = pix.scaled(dw, dh, Qt.AspectRatioMode.IgnoreAspectRatio,
                              Qt.TransformationMode.SmoothTransformation)
        disp.setDevicePixelRatio(dpr)
        widget._disp, widget._disp_key = disp, key
    qp.drawPixmap(rect.topLeft(), widget._disp)


# ============================================================ 來源預覽（可點選指定主體）

class SourceView(QWidget):
    """
    顯示原圖與主體圓，直接用滑鼠定位：
      圈內拖曳 = 移動　／　靠近圓周拖曳或滾輪 = 縮放　／　點選模式按一下 = 自動吸附

    自繪而非每次用 OpenCV 重畫，所以拖曳時只是重繪，不會卡。
    """

    circleChanged = Signal(float, float, float)   # 原圖座標
    committed = Signal()
    picked = Signal(float, float)

    def __init__(self):
        super().__init__()
        self.setMinimumWidth(220)
        self.setCursor(Qt.CursorShape.OpenHandCursor)
        self._pix = None
        self._bgr = None
        self.img_w = self.img_h = 0
        self.cx = self.cy = self.r = None
        self.pick_mode = False
        self._mode = None
        self._grab = (0.0, 0.0)
        self._hint = ""

    def set_image(self, pix, img_w, img_h, bgr=None):
        """
        img_w/img_h 決定座標系（圓的座標用這個尺度）；
        bgr 是要顯示的高解析度原圖，可以比座標系大，畫的時候才縮到螢幕像素。
        """
        self._pix = pix
        self._bgr = bgr
        self._disp_key = None
        self.img_w, self.img_h = img_w, img_h
        self.update()

    def set_circle(self, cx, cy, r):
        self.cx, self.cy, self.r = (None, None, None) if cx is None else (
            float(cx), float(cy), float(max(4.0, r)))
        self.update()

    def set_pick_mode(self, on):
        self.pick_mode = on
        self.setCursor(Qt.CursorShape.CrossCursor if on else Qt.CursorShape.OpenHandCursor)
        self.update()

    def set_hint(self, text):
        self._hint = text
        self.update()

    # -------- 座標

    def _rect(self):
        w, h = self.width(), self.height()
        if not self.img_w or not self.img_h:
            return QRectF(0, 0, w, h), 1.0
        k = min(w / self.img_w, h / self.img_h)
        dw, dh = self.img_w * k, self.img_h * k
        return QRectF((w - dw) / 2, (h - dh) / 2, dw, dh), k

    def _to_widget(self, x, y):
        r, k = self._rect()
        return r.x() + x * k, r.y() + y * k

    def _to_img(self, x, y):
        r, k = self._rect()
        if k <= 0:
            return 0.0, 0.0
        return (x - r.x()) / k, (y - r.y()) / k

    # -------- 繪製

    def paintEvent(self, ev):
        qp = QPainter(self)
        qp.setRenderHint(QPainter.RenderHint.Antialiasing)
        qp.fillRect(self.rect(), QColor("#141414"))
        if self._pix is None or self._pix.isNull():
            qp.setPen(QColor("#777"))
            qp.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter, "選一張照片")
            return

        r, k = self._rect()
        draw_sharp(self, qp, r, self._pix, self._bgr)

        if self.r is not None:
            cx, cy = self._to_widget(self.cx, self.cy)
            rad = self.r * k
            qp.setPen(QPen(QColor("#ff3b30"), 2))
            qp.setBrush(Qt.BrushStyle.NoBrush)
            qp.drawEllipse(QPointF(cx, cy), rad, rad)
            qp.setPen(QPen(QColor("#32d74b"), 2))
            qp.drawLine(int(cx - 10), int(cy), int(cx + 10), int(cy))
            qp.drawLine(int(cx), int(cy - 10), int(cx), int(cy + 10))
            qp.setPen(Qt.PenStyle.NoPen)
            qp.setBrush(QBrush(QColor("#ff3b30")))
            for px, py in ((cx + rad, cy), (cx - rad, cy), (cx, cy + rad), (cx, cy - rad)):
                qp.drawEllipse(QPointF(px, py), 3.5, 3.5)

        label = "點一下主體中心（自動吸附）" if self.pick_mode else self._hint
        if label:
            qp.setPen(QColor(255, 255, 255, 215))
            qp.drawText(int(r.x()) + 6, int(r.y()) + 16, label)

    # -------- 滑鼠

    def _hit(self, pos):
        if self.r is None:
            return None
        cx, cy = self._to_widget(self.cx, self.cy)
        _, k = self._rect()
        rad = self.r * k
        d = ((pos.x() - cx) ** 2 + (pos.y() - cy) ** 2) ** 0.5
        if abs(d - rad) <= max(9.0, rad * 0.14):
            return "resize"
        if d < rad:
            return "move"
        return None

    def mousePressEvent(self, ev):
        if self._pix is None:
            return
        x, y = self._to_img(ev.position().x(), ev.position().y())
        if self.pick_mode:
            self.picked.emit(x, y)
            return
        if self.r is None:
            return
        self._mode = self._hit(ev.position()) or "move"
        self._grab = (self.cx - x, self.cy - y)
        self.setCursor(Qt.CursorShape.ClosedHandCursor if self._mode == "move"
                       else Qt.CursorShape.SizeFDiagCursor)

    def mouseMoveEvent(self, ev):
        if self._pix is None or self.r is None:
            return
        if self._mode is None:
            if not self.pick_mode:
                hit = self._hit(ev.position())
                self.setCursor(Qt.CursorShape.SizeFDiagCursor if hit == "resize"
                               else Qt.CursorShape.OpenHandCursor)
            return
        x, y = self._to_img(ev.position().x(), ev.position().y())
        if self._mode == "move":
            self.cx, self.cy = x + self._grab[0], y + self._grab[1]
        else:
            self.r = max(4.0, ((x - self.cx) ** 2 + (y - self.cy) ** 2) ** 0.5)
        self.update()
        self.circleChanged.emit(self.cx, self.cy, self.r)

    def mouseReleaseEvent(self, ev):
        if self._mode:
            self._mode = None
            self.setCursor(Qt.CursorShape.OpenHandCursor)
            self.committed.emit()

    def wheelEvent(self, ev):
        ticks = ev.angleDelta().y() / 120.0
        if not ticks or self.r is None:
            return
        self.r = max(4.0, self.r * (1.06 ** ticks))
        self.update()
        self.circleChanged.emit(self.cx, self.cy, self.r)
        self.committed.emit()


# ============================================================ 互動式輸出預覽

class OutputPreview(QWidget):
    """
    顯示輸出畫格，並讓使用者直接拖曳「目標圓」來決定成品裡主體的位置與大小。

    圈內拖曳 = 移動；靠近圓周拖曳或滾輪 = 縮放。
    移動時圓心靠近畫面的水平或垂直中線會吸住並顯示導引線，按住 Alt 可暫時不吸。
    座標一律以輸出畫面的像素為準，與實際解析度無關。
    """

    textMoved = Signal(str, float, float)         # 哪段文字、中心位置（畫面比例）
    liveClicked = Signal()                        # 即時預覽播放中被點了一下

    SNAP_PX = 9               # 吸附距離，以螢幕像素計，預覽放大縮小時手感才一致

    targetChanged = Signal(float, float, float)   # tcx, tcy, tr（輸出像素）
    targetCommitted = Signal()                    # 放開滑鼠
    resized = Signal()                            # 元件大小變了，要重算剛好等於螢幕像素的畫格

    def __init__(self):
        super().__init__()
        self.setMinimumWidth(180)
        self.setMouseTracking(True)           # 沒按著也要知道指到哪段文字
        self.setCursor(Qt.CursorShape.OpenHandCursor)
        self._pix = None
        self.out_w, self.out_h = 1080, 1920
        self.tcx, self.tcy, self.tr = 540.0, 960.0, 432.0
        self._mode = None
        self._grab_dx = self._grab_dy = 0.0
        self.snap_x = self.snap_y = False     # 拖曳中是否正吸在垂直／水平中線上
        self.texts = []           # 疊加文字 [(代號, 內容, 樣式)]，見 overlay.visible
        self._tkey = None         # 正在拖曳或滑鼠指著的那段文字
        self._live = None         # 播放中的即時畫面；有的時候蓋過編輯畫面
        self.snap_r = None        # 這個半徑 = 目前這張以原始像素呈現（100%），縮放時會吸附
        self.note = ""

    def resizeEvent(self, ev):
        super().resizeEvent(ev)
        self.resized.emit()

    def set_frame(self, pix, out_w, out_h):
        self._pix = pix
        self._disp_key = None
        self.out_w, self.out_h = out_w, out_h
        self.update()

    def set_target(self, tcx, tcy, tr):
        self.tcx, self.tcy, self.tr = float(tcx), float(tcy), float(tr)
        self.update()

    def set_texts(self, items):
        if items != self.texts:
            self.texts = items
            self.update()

    def set_live(self, pix):
        """播放時顯示這張畫面；None = 回到編輯。"""
        if pix is None and self._live is None:
            return
        self._live = pix
        self._mode = None
        self.setCursor(Qt.CursorShape.PointingHandCursor if pix is not None
                       else Qt.CursorShape.OpenHandCursor)
        self.update()

    @property
    def live(self):
        return self._live is not None

    def view_px(self):
        """畫面實際佔多少螢幕像素 (寬, 高)，不超過輸出尺寸。"""
        rect, _ = self._rect()
        dpr = self.devicePixelRatioF()
        k = min(rect.width() * dpr / self.out_w, rect.height() * dpr / self.out_h, 1.0)
        return max(2, int(round(self.out_w * k))), max(2, int(round(self.out_h * k)))

    # -------- 座標轉換：輸出像素 <-> 元件像素

    def _rect(self):
        w, h = self.width(), self.height()
        if self.out_w <= 0 or self.out_h <= 0:
            return QRectF(0, 0, w, h), 1.0
        k = min(w / self.out_w, h / self.out_h)
        dw, dh = self.out_w * k, self.out_h * k
        return QRectF((w - dw) / 2, (h - dh) / 2, dw, dh), k

    def _to_widget(self, x, y):
        r, k = self._rect()
        return r.x() + x * k, r.y() + y * k

    def _to_out(self, x, y):
        r, k = self._rect()
        if k <= 0:
            return 0.0, 0.0
        return (x - r.x()) / k, (y - r.y()) / k

    # -------- 繪製

    def paintEvent(self, ev):
        qp = QPainter(self)
        qp.setRenderHint(QPainter.RenderHint.Antialiasing)
        qp.fillRect(self.rect(), QColor("#141414"))
        r, k = self._rect()

        if self._live is not None:
            qp.drawPixmap(r, self._live, QRectF(self._live.rect()))
            return
        if self._pix is not None and not self._pix.isNull():
            draw_sharp(self, qp, r, self._pix)
        else:
            qp.setPen(QColor("#777"))
            qp.drawText(self.rect(), Qt.AlignmentFlag.AlignCenter,
                        "加入照片後，在這裡拖曳調整主體的位置與大小")
            return

        if self.texts:
            qp.save()
            qp.setClipRect(r)
            qp.translate(r.topLeft())
            qp.scale(k, k)
            OV.paint(qp, self.texts, self.out_w, self.out_h)
            for key, text, style in self.texts:
                if key == self._tkey:
                    pen = QPen(QColor("#ffc44d"), 1.2, Qt.PenStyle.DashLine)
                    pen.setCosmetic(True)
                    qp.setPen(pen)
                    qp.setBrush(Qt.BrushStyle.NoBrush)
                    qp.drawRect(OV.bounds(text, style, self.out_w, self.out_h))
            qp.restore()

        qp.setBrush(Qt.BrushStyle.NoBrush)
        qp.setPen(QPen(QColor(255, 255, 255, 70), 1))
        qp.drawRect(r)

        if self._mode in ("move", "text"):    # 中線導引：平常淡淡的，吸住時變實線
            faint = QPen(QColor(255, 255, 255, 60), 1, Qt.PenStyle.DashLine)
            hot = QPen(QColor("#ff4fa3"), 1.5)
            mx, my = r.center().x(), r.center().y()
            qp.setPen(hot if self.snap_x else faint)
            qp.drawLine(QPointF(mx, r.top()), QPointF(mx, r.bottom()))
            qp.setPen(hot if self.snap_y else faint)
            qp.drawLine(QPointF(r.left(), my), QPointF(r.right(), my))

        cx, cy = self._to_widget(self.tcx, self.tcy)
        rad = self.tr * k

        pen = QPen(QColor("#00e5ff"), 2, Qt.PenStyle.DashLine)
        qp.setPen(pen)
        qp.setBrush(Qt.BrushStyle.NoBrush)
        qp.drawEllipse(QPointF(cx, cy), rad, rad)

        qp.setPen(QPen(QColor("#00e5ff"), 1))
        qp.drawLine(int(cx - 9), int(cy), int(cx + 9), int(cy))
        qp.drawLine(int(cx), int(cy - 9), int(cx), int(cy + 9))

        # 圓周上的縮放把手
        qp.setBrush(QBrush(QColor("#00e5ff")))
        for px, py in ((cx + rad, cy), (cx - rad, cy), (cx, cy + rad), (cx, cy - rad)):
            qp.drawEllipse(QPointF(px, py), 3.5, 3.5)

        qp.setPen(QColor(255, 255, 255, 200))
        qp.drawText(int(r.x()) + 6, int(r.y()) + 16,
                    f"{self.out_w}×{self.out_h}　圓心({self.tcx:.0f}, {self.tcy:.0f})　半徑{self.tr:.0f}px")
        if self.note:
            up = self.snap_r and self.tr > self.snap_r * 1.001
            qp.setPen(QColor("#ffb300") if up else QColor("#8bc34a"))
            qp.drawText(int(r.x()) + 6, int(r.y()) + 34, self.note)

    # -------- 滑鼠

    def _hit(self, pos):
        cx, cy = self._to_widget(self.tcx, self.tcy)
        _, k = self._rect()
        rad = self.tr * k
        d = ((pos.x() - cx) ** 2 + (pos.y() - cy) ** 2) ** 0.5
        if abs(d - rad) <= max(9.0, rad * 0.12):
            return "resize"
        if d < rad:
            return "move"
        return None

    def _text_at(self, pos):
        x, y = self._to_out(pos.x(), pos.y())
        for item in reversed(self.texts):
            if OV.bounds(item[1], item[2], self.out_w, self.out_h).contains(QPointF(x, y)):
                return item
        return None

    def _hover_text(self, key):
        if key != self._tkey:
            self._tkey = key
            self.update()

    def leaveEvent(self, ev):
        if self._mode is None:
            self._hover_text(None)

    def mousePressEvent(self, ev):
        if self._live is not None:
            self.liveClicked.emit()
            return
        if self._pix is None:
            return
        ox, oy = self._to_out(ev.position().x(), ev.position().y())
        hit = self._text_at(ev.position())
        if hit:                               # 文字疊在主體上面，優先
            self._mode = "text"
            self._hover_text(hit[0])
            self._grab_dx = hit[2]["x"] * self.out_w - ox
            self._grab_dy = hit[2]["y"] * self.out_h - oy
            self.setCursor(Qt.CursorShape.SizeAllCursor)
            return
        self._mode = self._hit(ev.position()) or "move"
        self._grab_dx, self._grab_dy = self.tcx - ox, self.tcy - oy
        self.setCursor(Qt.CursorShape.ClosedHandCursor if self._mode == "move"
                       else Qt.CursorShape.SizeFDiagCursor)

    def mouseMoveEvent(self, ev):
        if self._pix is None or self._live is not None:
            return
        if self._mode is None:
            text = self._text_at(ev.position())
            self._hover_text(text[0] if text else None)
            hit = self._hit(ev.position())
            self.setCursor(Qt.CursorShape.SizeAllCursor if text
                           else Qt.CursorShape.SizeFDiagCursor if hit == "resize"
                           else Qt.CursorShape.OpenHandCursor)
            return
        ox, oy = self._to_out(ev.position().x(), ev.position().y())
        if self._mode in ("move", "text"):
            x, y = ox + self._grab_dx, oy + self._grab_dy
            _, k = self._rect()
            near = 0.0 if ev.modifiers() & Qt.KeyboardModifier.AltModifier else self.SNAP_PX / k
            mx, my = self.out_w / 2.0, self.out_h / 2.0
            self.snap_x, self.snap_y = abs(x - mx) < near, abs(y - my) < near
            x, y = mx if self.snap_x else x, my if self.snap_y else y
            if self._mode == "text":
                self.textMoved.emit(self._tkey, min(1.0, max(0.0, x / self.out_w)),
                                    min(1.0, max(0.0, y / self.out_h)))
                self.update()
                return
            self.tcx, self.tcy = x, y
        else:
            tr = max(8.0, ((ox - self.tcx) ** 2 + (oy - self.tcy) ** 2) ** 0.5)
            # 拖到原始大小附近（±1.5%）就吸住，方便剛好停在 100%
            if self.snap_r and abs(tr - self.snap_r) <= self.snap_r * 0.015:
                tr = self.snap_r
            self.tr = tr
        self.update()
        self.targetChanged.emit(self.tcx, self.tcy, self.tr)

    def mouseReleaseEvent(self, ev):
        if self._mode:
            text, self._mode = self._mode == "text", None
            self.snap_x = self.snap_y = False
            self.update()
            self.setCursor(Qt.CursorShape.OpenHandCursor)
            if not text:
                self.targetCommitted.emit()

    def wheelEvent(self, ev):
        ticks = ev.angleDelta().y() / 120.0
        if not ticks or self._pix is None or self._live is not None:
            return
        old = self.tr
        new = max(8.0, old * (1.1 ** ticks))
        # 滾過原始大小（100%）時先停在 100%，再滾一格才繼續
        if self.snap_r and (old - self.snap_r) * (new - self.snap_r) < 0:
            new = self.snap_r
        self.tr = new
        self.update()
        self.targetChanged.emit(self.tcx, self.tcy, self.tr)
        self.targetCommitted.emit()


# ============================================================ 音樂播放與節拍圖示

class MusicPlayer(QObject):
    """播放目前選用的音樂片段。第一次播放才建立播放器，停止時放開檔案。"""

    VOLUME = 0.9
    changed = Signal()             # 播放／暫停／停止

    def __init__(self, parent=None):
        super().__init__(parent)
        self.path = None           # 目前載入的檔案
        self._player = self._out = None
        self._pos, self._at = 0.0, 0.0

    @property
    def playing(self):
        if self._player is None:
            return False
        from PySide6.QtMultimedia import QMediaPlayer
        return self._player.playbackState() == QMediaPlayer.PlaybackState.PlayingState

    def toggle(self, path):
        if self._player is None:
            from PySide6.QtMultimedia import QMediaPlayer, QAudioOutput
            self._out = QAudioOutput(self)
            self._out.setVolume(self.VOLUME)
            self._player = QMediaPlayer(self)
            self._player.setAudioOutput(self._out)
            self._player.positionChanged.connect(self._on_pos)
            self._player.playbackStateChanged.connect(self._on_state)
        if self.playing:
            self._player.pause()
            return
        if self.path != str(path):
            self.path = str(path)
            self._pos = 0.0
            self._player.setSource(QUrl.fromLocalFile(str(Path(path).resolve())))
        self._player.play()

    def stop(self):
        """停止並放開檔案，之後才能刪除或覆蓋它。"""
        if self._player is not None and self.path:
            self.path = None               # 先清掉，下面觸發的狀態通知才看得到「已停止」
            self._player.stop()
            self._player.setSource(QUrl())
        self.path = None
        self._pos = 0.0
        self.changed.emit()

    def set_gain(self, g):
        """音量倍率 0~1，用來即時呈現淡入淡出。"""
        if self._out is not None and abs(self._out.volume() - self.VOLUME * g) > 1e-3:
            self._out.setVolume(self.VOLUME * g)

    def _on_pos(self, ms):
        self._pos, self._at = ms / 1000.0, time.monotonic()

    def _on_state(self, *_):
        self._at = time.monotonic()
        self.changed.emit()

    def position(self):
        """播放器隔一陣子才回報一次位置，中間用時鐘補上，動畫才跟得上拍子。"""
        if self.playing:
            return self._pos + min(time.monotonic() - self._at, 0.5)
        return self._pos


class BeatIcon(QWidget):
    """
    音波圖示：每到一拍就彈起、再衰減。
    pulse 是距離上一拍的強度（1 = 正在拍點上，往 0 衰減），由外部每格更新。
    """

    SHAPE = (0.40, 0.72, 1.0, 0.80, 0.55, 0.34)

    def __init__(self):
        super().__init__()
        self.setFixedSize(52, 34)
        self.pulse, self.beat, self.live = 0.0, 0, False

    def set_beat(self, pulse, beat, live):
        if (pulse, beat, live) != (self.pulse, self.beat, self.live):
            self.pulse, self.beat, self.live = pulse, beat, live
            self.update()

    def heights(self):
        """每條長條的高度（0~1）。奇偶拍左右鏡射，連續的拍子看起來才有變化。"""
        amp = (0.78 if self.live else 0.34) * self.pulse
        shape = self.SHAPE if self.beat % 2 == 0 else self.SHAPE[::-1]
        return [min(1.0, 0.16 + 0.10 * v + amp * v) for v in shape]

    def paintEvent(self, ev):
        qp = QPainter(self)
        qp.setRenderHint(QPainter.RenderHint.Antialiasing)
        qp.setPen(Qt.PenStyle.NoPen)
        qp.setBrush(QColor("#ffc44d") if self.live else QColor("#8a8a8a"))
        hs = self.heights()
        step = self.width() / len(hs)
        for i, h in enumerate(hs):
            bh = h * (self.height() - 2)
            qp.drawRoundedRect(QRectF((i + 0.5) * step - 2.4, (self.height() - bh) / 2, 4.8, bh),
                               2.4, 2.4)


# ============================================================ 素材庫

SPLIT_CSS = ("QSplitter::handle:horizontal { background:rgba(128,128,128,70); border-radius:2px;"
             " margin:0px 2px; }"
             "QSplitter::handle:horizontal:hover { background:#00a5b8; }")


class ThumbDelegate(QStyledItemDelegate):
    """
    格狀檢視時把縮圖畫在文字上方。
    不用 QListView 的 IconMode：那個模式拖曳只會移動圖示位置，不會真的改變順序。
    """

    grid = False

    def initStyleOption(self, opt, index):
        super().initStyleOption(opt, index)
        if self.grid:
            opt.decorationPosition = QStyleOptionViewItem.Position.Top
            opt.decorationAlignment = Qt.AlignmentFlag.AlignCenter
            opt.displayAlignment = Qt.AlignmentFlag.AlignHCenter | Qt.AlignmentFlag.AlignTop

    def sizeHint(self, opt, index):
        side = opt.decorationSize.width()
        if not self.grid:
            hint = super().sizeHint(opt, index)
            if side < 60:                 # 精簡清單：原生樣式的列距太鬆
                hint.setHeight(side + 6)
            return hint
        return QSize(side + 12, side + opt.fontMetrics.height() + 14)


class UndoKeys(QObject):
    """數字欄與文字框會自己吃掉 Ctrl+Z／Ctrl+Y；攔下來讓給整個專案的復原。"""

    def eventFilter(self, obj, ev):
        if ev.type() == QEvent.Type.ShortcutOverride and (
                ev.matches(QKeySequence.StandardKey.Undo)
                or ev.matches(QKeySequence.StandardKey.Redo)
                or (ev.key() == Qt.Key.Key_Z and ev.modifiers() ==
                    Qt.KeyboardModifier.ControlModifier | Qt.KeyboardModifier.ShiftModifier)):
            ev.ignore()
            return True
        return False


# ============================================================ 釘選的雙預覽 / 可捲動的設定區

class PageScroll(QScrollArea):
    """
    預覽下方的設定區，只做垂直捲動：內容不會被壓扁，放不下就捲。
    捲軸固定顯示，免得它忽隱忽現時欄位跟著左右跳。
    """

    def __init__(self, page):
        super().__init__()
        self.setWidgetResizable(True)
        self.setFrameShape(QFrame.Shape.NoFrame)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOn)
        self.setWidget(page)
        page.installEventFilter(self)
        self._fit_width()

    def _fit_width(self):
        need = self.widget().minimumSizeHint().width() + self.verticalScrollBar().sizeHint().width()
        if need != self.minimumWidth():
            self.setMinimumWidth(need)

    def guard_wheel(self):
        """捲頁面時游標掃過欄位，不能順手改掉設定：下拉選單一律不吃滾輪，數字欄要先點進去。"""
        for cls in (QComboBox, QAbstractSpinBox):
            for w in self.widget().findChildren(cls):
                w.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
                w.installEventFilter(self)

    def eventFilter(self, obj, ev):
        t = ev.type()
        if t == QEvent.Type.Wheel and isinstance(obj, (QComboBox, QAbstractSpinBox)):
            if isinstance(obj, QComboBox) or not obj.hasFocus():
                ev.ignore()
                return True
        elif t == QEvent.Type.LayoutRequest and obj is self.widget():
            self._fit_width()
        return super().eventFilter(obj, ev)


class Grip(QWidget):
    """預覽下緣的拉桿：上下拖曳改高度，雙擊恢復自動。"""

    pressed = Signal(int)
    moved = Signal(int)
    released = Signal()
    reset = Signal()

    def __init__(self):
        super().__init__()
        self.setFixedHeight(18)
        self.setCursor(Qt.CursorShape.SizeVerCursor)
        self.setToolTip("上下拖曳可放大／縮小預覽，雙擊恢復自動高度")
        self._down = False

    def paintEvent(self, ev):
        qp = QPainter(self)
        qp.setRenderHint(QPainter.RenderHint.Antialiasing)
        hot = self._down or self.underMouse()
        qp.setPen(Qt.PenStyle.NoPen)
        qp.setBrush(QColor("#00a5b8") if hot else QColor("#8a8a8a"))
        qp.drawRoundedRect(QRectF(self.width() / 2 - 36, self.height() / 2 - 2.5, 72, 5), 2.5, 2.5)

    def enterEvent(self, ev):
        self.update()

    def leaveEvent(self, ev):
        self.update()

    def mousePressEvent(self, ev):
        if ev.button() == Qt.MouseButton.LeftButton:
            self._down = True
            self.pressed.emit(int(ev.globalPosition().y()))

    def mouseMoveEvent(self, ev):
        if self._down:
            self.moved.emit(int(ev.globalPosition().y()))

    def mouseReleaseEvent(self, ev):
        if self._down:
            self._down = False
            self.update()
            self.released.emit()

    def mouseDoubleClickEvent(self, ev):
        self._down = False
        self.reset.emit()


class PreviewPane(QWidget):
    """
    左右兩個預覽 + 下緣拉桿，釘選在頁面上方，不隨設定區捲動。

    高度：want=0 是自動；拖過拉桿就記住使用者要的高度。實際高度還受限於
      1. 寬度 —— 再高也只會多出黑邊；
      2. 視窗 —— 下方至少留 MIN_PAGE 給設定區捲動。
      視窗變小時只是暫時縮小，want 不變，放大視窗就會恢復。
    寬度：依兩邊影像的長寬比分配，兩張圖才會一樣高、都放到最大；
      使用者自己拖過中間分隔線就以使用者的為準。
    """

    MIN_H = 180
    MIN_PAGE = 110
    heightChanged = Signal(int)      # 放開拉桿時的高度，0 = 自動
    limitHit = Signal(str)           # 拉到上限了，附說明

    def __init__(self, src, out):
        super().__init__()
        self.src, self.out = src, out
        self.host = self.page = None     # 由 PinnedPage 設定
        self.want = 0
        self._manual = False
        self._limited = False
        v = QVBoxLayout(self)
        v.setContentsMargins(0, 0, 0, 0)
        v.setSpacing(0)
        self.split = QSplitter(Qt.Orientation.Horizontal)
        self.split.setChildrenCollapsible(False)
        self.split.addWidget(src)
        self.split.addWidget(out)
        self.split.splitterMoved.connect(self._on_split)
        v.addWidget(self.split, 1)
        self.grip = Grip()
        self.grip.pressed.connect(self._begin)
        self.grip.moved.connect(self._move)
        self.grip.released.connect(lambda: self.heightChanged.emit(self.want))
        self.grip.reset.connect(self.reset)
        v.addWidget(self.grip)
        self.setMinimumHeight(self.MIN_H + self.grip.height())

    # -------- 尺寸

    def _aspects(self):
        a = self.src.img_w / self.src.img_h if self.src.img_w and self.src.img_h else 0.75
        b = self.out.out_w / self.out.out_h if self.out.out_h else 0.5625
        return a, b

    def width_max(self):
        a, b = self._aspects()
        if self._manual:
            return int(max(self.src.width() / a, self.out.width() / b))
        return int((self.width() - self.split.handleWidth()) / (a + b))

    def room(self):
        """視窗裡能給預覽的高度（已扣掉拉桿與設定區最少要留的）。"""
        if self.host is None:
            return 16777215
        return self.host.height() - self.grip.height() - self.MIN_PAGE - self.host.layout().spacing()

    def max_h(self):
        return max(self.MIN_H, min(self.width_max(), self.room()))

    def auto_h(self):
        """自動高度：設定區放完剩下的都給預覽，但至少佔可用空間的 55%。"""
        if self.host is None:
            return self.MIN_H
        room = self.room()
        left = room + self.MIN_PAGE - self.page.widget().minimumSizeHint().height()
        return max(left, int(room * 0.55))

    def view_h(self):
        return self.split.height()

    def set_want(self, h):
        self.want = max(self.MIN_H, int(h)) if h else 0
        self._apply()

    def _apply(self):
        # 只設上限（下限維持 MIN_H），視窗才縮得回來
        h = max(self.MIN_H, min(self.want or self.auto_h(), self.max_h())) + self.grip.height()
        if self.maximumHeight() != h:
            self.setMaximumHeight(h)

    def balance(self):
        """把寬度依長寬比分給兩邊。"""
        if not self._manual:
            a, b = self._aspects()
            total = self.width() - self.split.handleWidth()
            left = int(round(total * a / (a + b)))
            if total > 0 and abs(self.split.sizes()[0] - left) > 2:
                self.split.setSizes([left, total - left])
        self._apply()

    def resizeEvent(self, ev):
        super().resizeEvent(ev)
        self.balance()

    def _on_split(self, *_):
        self._manual = True
        self._apply()

    def reset(self):
        self._manual = False
        self.want = 0
        self.balance()
        self.heightChanged.emit(0)

    # -------- 拖曳

    def _begin(self, y):
        self._h0, self._y0 = self.view_h(), y
        self._limited = False

    def _move(self, y):
        want, top = self._h0 + y - self._y0, self.max_h()
        if want > top and not self._limited:
            self._limited = True
            self.limitHit.emit(
                "預覽已經佔滿寬度；把左側照片清單拉窄或放大視窗，還能再拉高"
                if self.width_max() <= self.room() else "預覽已經佔滿視窗高度；放大視窗還能再拉高")
        self.set_want(min(want, top))


class PinnedPage(QWidget):
    """上面是釘選的預覽，下面是可捲動的設定區。"""

    def __init__(self, pane, page):
        super().__init__()
        self.pane = pane
        v = QVBoxLayout(self)
        v.setContentsMargins(0, 0, 0, 0)
        v.setSpacing(2)
        page.setMinimumHeight(pane.MIN_PAGE)
        v.addWidget(pane, 1000)          # 先給預覽到它的上限，其餘才歸設定區
        v.addWidget(page, 1)
        pane.host, pane.page = self, page

    def resizeEvent(self, ev):
        super().resizeEvent(ev)
        self.pane._apply()


# ============================================================ 設定 / 預覽視窗

def human(nbytes):
    v = float(nbytes)
    for unit in ("B", "KB", "MB", "GB"):
        if v < 1024 or unit == "GB":
            return f"{v:.0f} {unit}" if unit == "B" else f"{v:.1f} {unit}"
        v /= 1024


NVIDIA_DRIVERS = "https://www.nvidia.com/Download/index.aspx"


class SettingsDialog(QDialog):
    """設定視窗：輸出檔名、專案存檔、顯示卡編碼、快取。之後要加的設定都往這裡放。"""

    def __init__(self, parent):
        super().__init__(parent)
        self.setWindowTitle("設定")
        self.setMinimumWidth(460)
        v = QVBoxLayout(self)

        gn = QGroupBox("輸出檔名")
        gnv = QVBoxLayout(gn)
        nrow = QHBoxLayout()
        self.ed_name = QLineEdit(parent.name_template)
        self.ed_name.setPlaceholderText(DEFAULT_NAME)
        self.ed_name.textChanged.connect(self._set_name)
        nrow.addWidget(self.ed_name, 1)
        b_def = QPushButton("還原預設")
        b_def.setAutoDefault(False)
        b_def.clicked.connect(lambda: self.ed_name.setText(DEFAULT_NAME))
        nrow.addWidget(b_def)
        gnv.addLayout(nrow)
        self.lb_name = QLabel("")
        gnv.addWidget(self.lb_name)
        tip = QLabel("yyyy 年　MM 月　dd 日　HH 時　mm 分　ss 秒，其他文字會原樣保留，\n"
                     "例如「旅行_yyyyMMdd」。儲存專案時的預設檔名也用同一個格式。")
        tip.setStyleSheet("color:#888;")
        gnv.addWidget(tip)
        v.addWidget(gn)
        self._set_name(self.ed_name.text())

        g0 = QGroupBox("專案存檔")
        g0v = QVBoxLayout(g0)
        self.cb_bundle = QCheckBox("存檔時把照片與音訊原檔複製進 <專案名>_assets/")
        self.cb_bundle.setChecked(parent.bundle_assets)
        self.cb_bundle.toggled.connect(self._set_bundle)
        g0v.addWidget(self.cb_bundle)
        hint = QLabel("打開（建議）：原始素材日後被搬走、改名、刪除，或暫存被清掉，\n"
                      "　　　　　　　專案照樣開得起來、可以繼續編輯。\n"
                      "關閉：專案檔只記路徑，不佔空間，但素材一動就開不回來。")
        hint.setStyleSheet("color:#888;")
        g0v.addWidget(hint)
        v.addWidget(g0)

        gg = QGroupBox("顯示卡編碼")
        ggv = QVBoxLayout(gg)
        self.lb_gpu = QLabel("")
        self.lb_gpu.setWordWrap(True)
        self.lb_gpu.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        ggv.addWidget(self.lb_gpu)
        grow = QHBoxLayout()
        self.b_probe = QPushButton("重新檢查")
        self.b_probe.setAutoDefault(False)
        self.b_probe.clicked.connect(lambda: parent.detect_encoders(force=True))
        grow.addWidget(self.b_probe)
        self.b_driver = QPushButton("更新 NVIDIA 驅動…")
        self.b_driver.setAutoDefault(False)
        self.b_driver.setToolTip("開啟 NVIDIA 官方下載頁。更新完重新開機，再按「重新檢查」")
        self.b_driver.clicked.connect(lambda: QDesktopServices.openUrl(QUrl(NVIDIA_DRIVERS)))
        grow.addWidget(self.b_driver)
        grow.addStretch(1)
        ggv.addLayout(grow)
        v.addWidget(gg)
        parent.encodersChanged.connect(self._show_gpu)
        parent.detect_encoders()
        self._show_gpu()

        g = QGroupBox("快取與暫存")
        gv = QVBoxLayout(g)
        self._left = None               # 殘留暫存 (份數, 位元組)，None = 計算中
        self._left_job = None
        self.lb_cache = QLabel("—")
        self.lb_cache.setWordWrap(True)
        self.lb_cache.setStyleSheet("font-family:monospace;")
        gv.addWidget(self.lb_cache)
        row = QHBoxLayout()
        self.b_clear = QPushButton("清除快取與殘留")
        self.b_clear.setToolTip("清掉影像與音訊快取，以及程式之前被強制關閉時留下的解壓資料夾。\n"
                                "執行中的程式正在用的、目前專案的音樂和音樂素材庫都不會動到")
        self.b_clear.clicked.connect(self._clear)
        row.addWidget(self.b_clear); row.addStretch(1)
        gv.addLayout(row)
        v.addWidget(g)
        v.addStretch(1)

        box = QDialogButtonBox(QDialogButtonBox.StandardButton.Close)
        box.button(QDialogButtonBox.StandardButton.Close).setText("關閉")
        box.rejected.connect(self.reject)
        v.addWidget(box)
        self._refresh()
        self._scan(False, self._scanned)

    def _scan(self, clean, slot):
        self._left_job = w = LeftoverWorker(clean)
        w.done.connect(slot)
        w.start()

    def _scanned(self, n, size):
        self._left = (n, size)
        self._refresh()

    def done(self, r):
        if self._left_job:
            self._left_job.wait()
        super().done(r)

    def _show_gpu(self):
        rep = self.parent().encoders
        self.b_probe.setEnabled(not self.parent().probing())
        self.b_driver.setVisible(bool(rep and rep.driver_need))
        if rep is None:
            self.lb_gpu.setText("檢查中…" if self.parent().probing() else "找不到 ffmpeg，無法檢查")
            return
        names = {e.name: e.label for e in E.GPU}
        lines = [f"✓ 可以使用 <b>{html.escape(rep.encoder.label)}</b>" if rep.encoder
                 else "這台電腦沒有可用的顯示卡編碼器，會改用處理器編碼。"]
        if rep.driver_need:
            lines.append(f"NVENC 需要 {rep.driver_need} 以上的 NVIDIA 驅動，目前的版本太舊；"
                         "更新後會自動改用它。")
        elif not rep.encoder:
            lines.append("更新顯示卡驅動後可以再檢查一次。")
        self.lb_gpu.setText("<br>".join(lines))
        self.lb_gpu.setToolTip("\n\n".join(f"{names[k]}：{v[:300]}" for k, v in rep.errors.items()))

    def _set_name(self, text):
        main = self.parent()
        main.name_template = text.strip() or DEFAULT_NAME
        main.settings.setValue("name_template", main.name_template)
        self.lb_name.setText(f"現在輸出會叫：<b>{html.escape(main.default_name())}.mp4</b>")

    def _set_bundle(self, on):
        self.parent().bundle_assets = bool(on)
        self.parent().settings.setValue("bundle_assets", bool(on))

    def _refresh(self):
        nf, np_, nb = P.CACHE.stats()
        na, ab = A.cache_stats()
        lt, lc, lb = self.parent().lib.stats()
        self.lb_cache.setText(
            f"影像快取　{nf} 張原圖 + {np_} 張縮圖　共 {human(nb)}（記憶體）\n"
            f"音訊快取　{na} 個檔案　共 {human(ab)}\n"
            f"　　　　　{A.cache_dir()}\n"
            f"音樂素材庫　{lt} 首、{lc} 個片段　共 {human(lb)}（不會被清除）\n"
            + ("殘留暫存　計算中…" if self._left is None else
               f"殘留暫存　{self._left[0]} 份　共 {human(self._left[1])}（上次沒有正常關閉所留下）"
               if self._left[0] else "殘留暫存　沒有"))
        # 行數會變，視窗要跟著長高，不然最後幾行會被切掉
        self.lb_cache.setMinimumHeight(self.lb_cache.heightForWidth(max(400, self.lb_cache.width())))
        self.adjustSize()

    def _clear(self):
        self.parent().music.stop()          # 播放中的檔案刪不掉
        _, _, nb = P.CACHE.stats()
        P.CACHE.clear()
        n, freed, stuck = A.clear_cache(self.parent().audio_in_use())
        self.b_clear.setEnabled(False)
        self._left = None
        self._refresh()
        if self._left_job:
            self._left_job.wait()
        self._scan(True, lambda k, size: self._cleared(nb, n, freed, stuck, k, size))

    def _cleared(self, nb, n, freed, stuck, k, size):
        self._left = (0, 0)
        self.b_clear.setEnabled(True)
        self._refresh()
        msg = (f"已釋放影像快取 {human(nb)}，刪除 {n} 個音訊檔（{human(freed)}）、"
               f"{k} 份殘留暫存（{human(size)}）。")
        if stuck:
            msg += f"\n\n以下檔案正在使用中，沒有刪除：\n" + "\n".join(stuck[:8])
        QMessageBox.information(self, "清除快取", msg)


# Windows 11 原生樣式的進度條只有一條細線，幾乎看不出來，所以自己畫粗一點
BAR_CSS = ("QProgressBar { border:1px solid rgba(128,128,128,120); border-radius:5px;"
           " background:rgba(128,128,128,40); text-align:center; min-height:26px; }"
           "QProgressBar::chunk { background:#00899b; border-radius:4px; }")


def mmss(sec):
    sec = max(0, int(round(sec)))
    return f"{sec // 60}:{sec % 60:02d}"


class ProgressDialog(QDialog):
    """產生影片時的進度視窗：階段、百分比、已用／剩餘時間，可以取消。"""

    cancelRequested = Signal()

    def __init__(self, parent, title, target):
        super().__init__(parent)
        self.setWindowTitle(title)
        self.setMinimumWidth(460)
        self.setWindowModality(Qt.WindowModality.WindowModal)
        self._t0 = time.monotonic()
        self._v = 0
        self._finished = False
        v = QVBoxLayout(self)
        v.setSpacing(10)
        lb = QLabel(target)
        lb.setWordWrap(True)
        v.addWidget(lb)
        self.lb_stage = QLabel("準備中…")
        self.lb_stage.setStyleSheet("font-weight:bold;")
        v.addWidget(self.lb_stage)
        self.bar = QProgressBar()
        self.bar.setRange(0, 1000)
        self.bar.setStyleSheet(BAR_CSS)
        v.addWidget(self.bar)
        row = QHBoxLayout()
        self.lb_time = QLabel("")
        self.lb_time.setStyleSheet("color:#777;")
        row.addWidget(self.lb_time, 1)
        self.b_cancel = QPushButton("取消")
        self.b_cancel.setAutoDefault(False)
        self.b_cancel.clicked.connect(self.reject)
        row.addWidget(self.b_cancel)
        v.addLayout(row)
        self._timer = QTimer(self)
        self._timer.setInterval(500)
        self._timer.timeout.connect(self._show_time)
        self._timer.start()
        self._show_time()

    def set_stage(self, text):
        if self.b_cancel.isEnabled():
            self.lb_stage.setText(text)

    def set_value(self, v):
        self._v = v
        self.bar.setValue(v)

    def _show_time(self):
        used = time.monotonic() - self._t0
        text = f"已用 {mmss(used)}"
        if self._v >= 30 and used >= 2:           # 太早估會亂跳
            text += f"　剩餘約 {mmss(used * (1000 - self._v) / self._v)}"
        self.lb_time.setText(text)

    def reject(self):
        """取消鈕、Esc、視窗的 X 都走這裡：先請背景工作停下，停好了才真的關。"""
        if self._finished:
            super().reject()
        elif self.b_cancel.isEnabled():
            self.lb_stage.setText("取消中…")
            self.b_cancel.setEnabled(False)
            self.cancelRequested.emit()

    def closeEvent(self, ev):
        if self._finished:
            ev.accept()
        else:
            ev.ignore()
            self.reject()

    def finish(self):
        self._finished = True
        self._timer.stop()
        self.accept()
        self.deleteLater()


class PreviewDialog(QDialog):
    """預覽視窗：播放與成品同解析度的試算檔；看完可以直接按「產生影片…」。"""

    def __init__(self, parent, path, info):
        super().__init__(parent)
        from PySide6.QtMultimedia import QMediaPlayer, QAudioOutput
        from PySide6.QtMultimediaWidgets import QVideoWidget
        from PySide6.QtCore import QUrl
        self.setWindowTitle("預覽（試算，與成品同解析度）")
        self.resize(560, 820)
        self.confirmed = False

        v = QVBoxLayout(self)
        lb = QLabel(info)
        lb.setWordWrap(True)
        v.addWidget(lb)

        self.video = QVideoWidget()
        self.video.setMinimumHeight(360)
        v.addWidget(self.video, 1)

        self._out = QAudioOutput(); self._out.setVolume(0.9)
        self.player = QMediaPlayer()
        self.player.setAudioOutput(self._out)
        self.player.setVideoOutput(self.video)
        self.player.setSource(QUrl.fromLocalFile(str(Path(path).resolve())))
        self.player.mediaStatusChanged.connect(self._on_status)

        row = QHBoxLayout()
        self.b_play = QPushButton("⏸ 暫停")
        self.b_play.clicked.connect(self._toggle)
        self.b_again = QPushButton("↺ 重播")
        self.b_again.clicked.connect(self._replay)
        self.cb_loop = QCheckBox("循環播放"); self.cb_loop.setChecked(True)
        row.addWidget(self.b_play); row.addWidget(self.b_again)
        row.addWidget(self.cb_loop); row.addStretch(1)
        v.addLayout(row)

        box = QDialogButtonBox()
        ok = box.addButton("產生影片…", QDialogButtonBox.ButtonRole.AcceptRole)
        box.addButton("關閉", QDialogButtonBox.ButtonRole.RejectRole)
        ok.setStyleSheet("font-weight:bold; padding:6px 14px;")
        box.accepted.connect(self._accept)
        box.rejected.connect(self.reject)
        v.addWidget(box)
        self.player.play()

    def _toggle(self):
        from PySide6.QtMultimedia import QMediaPlayer
        if self.player.playbackState() == QMediaPlayer.PlaybackState.PlayingState:
            self.player.pause(); self.b_play.setText("▶ 播放")
        else:
            self.player.play(); self.b_play.setText("⏸ 暫停")

    def _replay(self):
        self.player.setPosition(0)
        self.player.play()
        self.b_play.setText("⏸ 暫停")

    def _on_status(self, st):
        from PySide6.QtMultimedia import QMediaPlayer
        if st == QMediaPlayer.MediaStatus.EndOfMedia and self.cb_loop.isChecked():
            self._replay()

    def _accept(self):
        self.confirmed = True
        self.accept()

    def done(self, r):
        self.player.stop()
        self.player.setSource(QUrl())       # 放開檔案，之後才刪得掉
        super().done(r)


# ============================================================ 背景工作

class LoadWorker(QThread):
    """
    背景讀取照片（縮圖、尺寸、拍攝時間），可以連專案檔一起讀。
    結果放在 self.items，順序與輸入相同；讀不到的那格是例外物件。
    """

    stage = Signal(str)
    progress = Signal(int)         # 0~1000

    def __init__(self, paths=(), project=None):
        super().__init__()
        self.paths, self.project = list(paths), project
        self.data = self.audit = self.error = None
        self.missing = []
        self.items = []
        self._stop = threading.Event()

    def cancel(self):
        self._stop.set()

    @property
    def cancelled(self):
        return self._stop.is_set()

    def _one(self, i):
        if self._stop.is_set():
            return i, None
        try:
            thumb, size = P.load_thumb(self.paths[i], THUMB)
            return i, (thumb, size, *P.capture_time(self.paths[i]))
        except Exception as e:
            return i, e

    def run(self):
        from concurrent.futures import ThreadPoolExecutor, as_completed
        try:
            if self.project:
                self.stage.emit("讀取專案檔")
                self.data, self.missing = PR.load(self.project)
                try:
                    self.audit = PR.audit(self.project)
                except Exception:
                    pass
                self.paths = [e["path"] for e in self.data["photos"]]
            n = len(self.paths)
            self.items = [None] * n
            with ThreadPoolExecutor(max_workers=max(1, min(n, 8))) as ex:
                futs = [ex.submit(self._one, i) for i in range(n)]
                for k, f in enumerate(as_completed(futs), 1):
                    i, v = f.result()
                    self.items[i] = v
                    if not self._stop.is_set():
                        self.stage.emit(f"讀取照片　{k} / {n} 張")
                        self.progress.emit(int(1000 * k / n))
        except Exception as e:
            self.error = e


class DetectWorker(QThread):
    progress = Signal(int, int, str)
    one = Signal(int, object)
    done = Signal(float)
    failed = Signal(str)

    def __init__(self, clips, indices):
        super().__init__()
        self.clips, self.indices = clips, indices

    def run(self):
        """
        整組一起偵測：同一次拍攝裡鏡子被手持的距離相近，半徑應該一致，
        所以用整組的半徑中位數當先驗互相校正，單張容易被背景雜訊騙走。

        序列處理是刻意的 —— HoughCircles 內部已經用滿所有核心，用執行緒
        同時跑多張反而因記憶體頻寬競爭而變慢。
        """
        try:
            imgs = []
            for i in self.indices:
                imgs.append((i, P.CACHE.full(self.clips[i].path)))

            def prog(n, total, key):
                self.progress.emit(n, total, self.clips[key].path.name)

            res, prior = P.detect_set(imgs, progress=prog)
            for i, _ in imgs:
                v = res.get(i)
                if v is None:
                    continue
                img = P.CACHE.full(self.clips[i].path)
                self.one.emit(i, (v[0], v[1], v[2], v[3], v[4], img.shape[1], img.shape[0]))
            self.done.emit(prior or 0.0)
        except Exception as e:
            self.failed.emit(str(e))


class BeatWorker(QThread):
    msg = Signal(str)
    done = Signal(float, object, float)
    failed = Signal(str)

    def __init__(self, audio, ffmpeg, bpm_hint=None):
        super().__init__()
        self.audio, self.ffmpeg, self.bpm_hint = audio, ffmpeg, bpm_hint

    def run(self):
        try:
            bpm, times, dur = B.analyse(self.audio, self.ffmpeg, self.bpm_hint,
                                        progress=self.msg.emit)
            self.done.emit(bpm, times, dur)
        except Exception as e:
            self.failed.emit(str(e))


class RenderWorker(QThread):
    msg = Signal(str)
    stage = Signal(str)            # 給進度視窗看的目前階段
    progress = Signal(int)         # 0~1000
    done = Signal(str)
    failed = Signal(str)
    cancelled = Signal()

    def __init__(self, clips, spans, opts, ffmpeg, out_path, audio):
        super().__init__()
        self.clips, self.spans, self.opts = clips, spans, opts
        self.ffmpeg, self.out_path, self.audio = ffmpeg, Path(out_path), audio
        self._stop = threading.Event()

    def cancel(self):
        self._stop.set()

    def _encoder(self):
        """決定用哪個編碼器；還沒檢查過顯示卡就現在檢查。"""
        if not self.opts.get("gpu"):
            return E.CPU
        rep = self.opts.get("report")
        if rep is None:
            self.stage.emit("檢查顯示卡編碼器")
            rep = E.detect(self.ffmpeg, self._stop.is_set)
        if rep.encoder is None:
            self.msg.emit("這台電腦沒有可用的顯示卡編碼器，改用處理器編碼")
        return rep.encoder or E.CPU

    def run(self):
        import shutil
        o = self.opts
        tmp = None
        # 先寫到旁邊的暫存檔，成功才換成正式檔名：取消或失敗都不會毀掉同名的舊影片
        part = self.out_path.with_name(f"{self.out_path.stem}.{os.getpid()}.part.mp4")
        try:
            tmp = HK.session().mkdtemp("render_")
            HK.session().note_part(part)
            W, HH = o["size"]
            tcx, tcy, tr = o["target"]
            fps, fast = o["fps"], bool(o.get("fast"))
            total = self.spans[-1][1]
            texts = OV.merged(o.get("texts"))
            dates = o.get("dates") or [""] * len(self.clips)
            layers = OV.Layers(W, HH)
            fx = o.get("fx")
            enc = self._encoder()

            def make(i):
                if self._stop.is_set():
                    raise P.Cancelled()
                c = self.clips[i]
                img = P.load_bgr(c.path)          # 各執行緒各自讀，不碰共用快取
                return P.make_frame(img, c.cx, c.cy, c.r, W, HH, tcx, tcy, tr, o["fill"])

            def finish(img, i, t):
                return layers.apply(img, OV.visible(texts, dates[i], t))

            if FX.active(fx):
                # 每格都不一樣，直接在記憶體裡合成後餵給 ffmpeg
                head = 0
                tl = FX.Timeline(self.spans, o.get("beats") or (), fx)
                source = lambda: FX.stream(tl, fps, make, finish, (tcx, tcy))
            else:
                head = 480 if enc.gpu else 350 if fast else 180
                concat = self._stills(tmp, make, finish, texts, head)
                source = lambda: concat

            def encode(enc):
                self.msg.emit(f"編碼影片…（{enc.label}）")
                self.stage.emit("編碼影片")

                def on_line(line, frac):
                    if frac is not None:
                        self.stage.emit(f"編碼影片　{mmss(frac * total)} / {mmss(total)}"
                                        f"　{enc.label}")
                        self.progress.emit(head + int((1000 - head) * frac))

                # 逐格都在動時，固定量化的編碼器要跟 x264 一樣放寬一點，檔案才不會暴增
                crf = min(51, o["crf"] + (5 if enc.const_qp and FX.active(fx) else 0))
                P.run_ffmpeg(self.ffmpeg, source(), self.audio, part, fps, crf, on_line,
                             total, self._stop.is_set, enc, fast, o.get("fade"), (W, HH))

            try:
                encode(enc)
            except RuntimeError as e:
                # 試編過關但這支編不動：畫面超過硬體上限、顯示記憶體不足、驅動重啟……
                if not enc.gpu or self._stop.is_set():
                    raise
                self.msg.emit(f"{enc.label} 編碼失敗，改用處理器重新編碼。\n{e}")
                encode(E.CPU)
            try:
                os.replace(part, self.out_path)
            except PermissionError:
                raise RuntimeError(f"無法覆蓋 {self.out_path.name}，"
                                   "可能正在被播放器開啟。關掉它或換個檔名再試一次。")
            self.progress.emit(1000)
            self.done.emit(str(self.out_path))
        except P.Cancelled:
            self.cancelled.emit()
        except Exception as e:
            self.failed.emit(str(e))
        finally:
            if tmp:
                shutil.rmtree(tmp, ignore_errors=True)
            for _ in range(20):
                try:
                    part.unlink(missing_ok=True)
                    HK.session().note_part(part, add=False)
                    break
                except OSError:
                    time.sleep(0.1)               # ffmpeg 剛被結束，系統還沒放開檔案

    def _stills(self, tmp, make, finish, texts, head):
        """沒有動態效果時每張只要一個畫格，存成 PNG 交給 ffmpeg 照時間排列。回傳清單路徑。"""
        from concurrent.futures import ThreadPoolExecutor, as_completed
        ti = texts["title"]
        cut = ti["secs"] if ti["on"] and ti["text"].strip() else 0
        parts = []                          # 每張照片的時間段；標題在中途消失就切成兩段
        for s, e in self.spans:
            parts.append([(s, cut), (cut, e)] if s + 0.02 < cut < e - 0.02 else [(s, e)])
        n = len(parts)

        def job(i):
            if self._stop.is_set():
                return i, []
            img = make(i)
            out = []
            for k, (s, _) in enumerate(parts[i]):
                f = tmp / f"{i + 1:04d}_{k}.png"
                P.save_bgr(f, finish(img, i, s))
                out.append(f)
            return i, out

        # PNG 編碼是單執行緒且佔大宗，所以這裡平行有效。
        # 超過 8 條之後沒有更快
        files = [None] * n
        with ThreadPoolExecutor(max_workers=max(1, min(n, 8))) as ex:
            futs = [ex.submit(job, i) for i in range(n)]
            for k, f in enumerate(as_completed(futs), 1):
                i, files[i] = f.result()
                if self._stop.is_set():
                    continue
                self.msg.emit(f"產生畫格 {k}/{n}：{self.clips[i].path.name}")
                self.stage.emit(f"產生畫格　{k} / {n} 張")
                self.progress.emit(int(head * k / n))
        if self._stop.is_set():
            raise P.Cancelled()
        concat = tmp / "concat.txt"
        P.write_concat([f for fs in files for f in fs], [s for ps in parts for s in ps], concat)
        return concat


class EncoderWorker(QThread):
    """在背景實際試編，看這台電腦有哪個顯示卡編碼器能用。"""

    done = Signal(object)

    def __init__(self, ffmpeg):
        super().__init__()
        self.ffmpeg = ffmpeg

    def run(self):
        self.done.emit(E.detect(self.ffmpeg))


class LeftoverWorker(QThread):
    """計算（clean=True 時連同刪除）殘留的暫存；檔案很多，放背景才不會卡住視窗。"""

    done = Signal(int, object)          # 份數, 位元組（可能超過 2GB，不能用 int）

    def __init__(self, clean=False):
        super().__init__()
        self.clean = clean

    def run(self):
        try:
            if self.clean:
                self.done.emit(*HK.clean_leftovers())
            else:
                got = HK.find_leftovers()
                self.done.emit(len(got), sum(s for _, s in got))
        except Exception:
            self.done.emit(0, 0)


class CleanWorker(QThread):
    """啟動時清掉上次當機或被強制結束所留下的暫存。"""

    msg = Signal(str)

    def run(self):
        try:
            n, size = HK.clean_leftovers()
            if n:
                self.msg.emit(f"已清除上次沒有正常結束而殘留的暫存 {n} 份（{human(size)}）")
        except Exception as e:
            self.msg.emit(f"清除殘留暫存時出錯：{e}")


# ============================================================ 主視窗

BACKUP_SECS = 60              # 多久自動備份一次還沒存檔的內容


class Main(QMainWindow):
    encodersChanged = Signal()

    def __init__(self):
        super().__init__()
        self.setWindowTitle(APP_NAME)
        self.setWindowIcon(app_icon())
        self.resize(1180, 780)
        self.setAcceptDrops(True)

        self.settings = QSettings("mirror-beat-edit", "MirrorBeat")
        saved = self.settings.value("ffmpeg", "")
        self.ffmpeg = saved if saved and Path(saved).exists() else P.find_ffmpeg()
        self.audio = None             # 擷取出來、實際拿去算拍點與組片的 wav
        self.audio_src = None         # 原始音源（整首），重新選取片段時要用
        self.audio_sel = None         # 上次選的 (起, 訖) 秒
        self.audio_clip = None        # 對應素材庫的 (歌曲, 片段) 代號，不是從那裡來的就是 None
        self.lib = ML.MusicLibrary(HK.music_dir())
        self._trims = []              # 開過的取樣視窗；取消下載後執行緒要過一會兒才會停
        self.bpm = None
        self.beat_times = None
        self.audio_dur = 0.0
        self.worker = None
        self._spans = None
        self._clips_for_render = None
        self._preview_file = None
        self.project_path = None
        self._clean_sig = None        # 上次存檔／開檔當下的內容快照，用來判斷有沒有變動
        self._rendered = False        # 這次開著期間有沒有成功輸出過影片
        self._last_out = None
        self.bundle_assets = self.settings.value("bundle_assets", True, type=bool)
        self.name_template = self.settings.value("name_template", DEFAULT_NAME, type=str)
        self.fast = self.settings.value("fast_output", False, type=bool)
        self.gpu = self.settings.value("gpu_output", False, type=bool)
        self.encoders = None          # 顯示卡編碼器的檢查結果（encoders.Report）
        self._probe = None
        self.recovery = HK.Recovery()
        self._backup_sig = None       # 上次自動備份的內容
        self.live = LivePreview()     # 播放音樂時的即時畫面
        self._live_i = None           # 即時預覽正在顯示第幾張
        self._live_at = 0.0           # 上次重排即時預覽時間表的時刻
        self._live_last = None
        self._layers = None
        self._progress = None         # 輸出中的進度視窗
        self._loading = False         # 正在讀專案或照片
        self._undo, self._redo = [], []   # 編輯狀態快照
        self._now = None              # 目前這一步的 (簽章, 快照)
        self._seen_sig = None         # 上次輪詢看到的簽章，連續兩次相同才算停手
        self._undo_keys = UndoKeys(self)
        self.music = MusicPlayer(self)
        self.music.changed.connect(self._music_changed)
        self.audition = MusicPlayer(self)         # 素材庫試聽用，和專案的播放分開
        self._r_prior = None
        self.target = None            # (tcx, tcy, tr)，輸出像素（由 target_frac 推導）
        self.target_frac = None       # (fx, fy, fr) 相對比例，才是真正的儲存值
        self._pending = QTimer(self)
        self._pending.setSingleShot(True)
        self._pending.setInterval(45)          # 合併連續的拖曳事件
        self._pending.timeout.connect(self._draw_preview)
        # 停手後再用原圖算一張「剛好等於螢幕像素」的清楚版本
        self._hq = QTimer(self)
        self._hq.setSingleShot(True)
        self._hq.setInterval(180)
        self._hq.timeout.connect(lambda: self._draw_preview(hq=True))

        self._build()
        self._menu()
        self._refresh_status()
        self._mark_clean()
        self._reset_history()
        # 改動來源太多（拖曳、滾輪、偵測、清單順序…），用輪詢抓「停手後的狀態」最不會漏；
        # 一次拖曳期間不會記錄，所以一個動作就是一步
        self._hist_timer = QTimer(self)
        self._hist_timer.setInterval(250)
        self._hist_timer.timeout.connect(self._poll_history)
        self._hist_timer.start()
        # 標題上的「*」：改動來自太多地方（拖曳、偵測、清單順序…），定時檢查最省事
        self._dirty_timer = QTimer(self)
        self._dirty_timer.setInterval(1200)
        self._dirty_timer.timeout.connect(self._set_title)
        self._dirty_timer.start()
        self._backup_timer = QTimer(self)
        self._backup_timer.setInterval(BACKUP_SECS * 1000)
        self._backup_timer.timeout.connect(self._backup)
        self._backup_timer.start()

    # ---------------------------------------------------------- UI

    def _build(self):
        split = QSplitter(Qt.Orientation.Horizontal)
        split.setHandleWidth(9)
        split.setChildrenCollapsible(False)
        split.setStyleSheet(SPLIT_CSS)
        self.split = split

        # ---- 左：素材庫
        left = self.left = QWidget()
        outer_l = QVBoxLayout(left)
        outer_l.setContentsMargins(6, 6, 0, 6)
        self.tabs = QTabWidget()
        self.tabs.setDocumentMode(True)
        outer_l.addWidget(self.tabs)
        photos = QWidget()
        lv = QVBoxLayout(photos)
        lv.setContentsMargins(3, 6, 3, 3)         # 分頁多一層外框，邊距縮小才放得下一樣多的照片
        self.tabs.addTab(photos, "照片")
        head = QHBoxLayout()
        self.lb_photos = QLabel("<b>照片</b>")
        self.lb_photos.setToolTip("在清單裡拖曳照片可以調整順序")
        # 面板拉窄時讓這行字先被切掉，不要卡住寬度
        self.lb_photos.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        head.addWidget(self.lb_photos, 1)
        self.cb_view = QComboBox()
        self.cb_view.addItems([v[1] for v in VIEWS])
        self.cb_view.setToolTip("素材庫的檢視方式")
        self.cb_view.currentIndexChanged.connect(self.set_view)
        head.addWidget(self.cb_view)
        b_hide = QToolButton()
        b_hide.setText("«")
        b_hide.setToolTip("收起素材庫（Ctrl+B）")
        b_hide.clicked.connect(lambda: self.show_library(False))
        self.tabs.setCornerWidget(b_hide)
        lv.addLayout(head)

        self.list = QListWidget()
        self.list.setDragDropMode(QAbstractItemView.DragDropMode.InternalMove)
        self.list.setDefaultDropAction(Qt.DropAction.MoveAction)
        self.list.setSelectionMode(QAbstractItemView.SelectionMode.ExtendedSelection)
        self.list.setResizeMode(QListWidget.ResizeMode.Adjust)
        self.list.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.list.setVerticalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
        self.list.setSpacing(2)
        self._delegate = ThumbDelegate(self.list)
        self.list.setItemDelegate(self._delegate)
        self.list.currentItemChanged.connect(self._on_select)
        self.list.model().rowsMoved.connect(self._renumber)
        self.list.itemSelectionChanged.connect(self._sync_photo_row)

        # 有信心偏低的照片時才出現
        self.review = QWidget()
        rvh = QHBoxLayout(self.review)
        rvh.setContentsMargins(0, 0, 0, 0)
        self.b_review = QPushButton("")
        self.b_review.setCheckable(True)
        self.b_review.setToolTip("只列出自動偵測信心偏低、需要看一下的照片")
        self.b_review.toggled.connect(self._update_review)
        self.b_next_bad = QPushButton("下一張")
        self.b_next_bad.setToolTip("跳到下一張需檢查的照片（F3）")
        self.b_next_bad.clicked.connect(lambda: self.next_review())
        self.b_ok = QPushButton("✓ 沒問題")
        self.b_ok.setToolTip("目前這張的圓沒問題，標記後跳到下一張（F4）")
        self.b_ok.clicked.connect(lambda: self.mark_ok())
        for b in (self.b_review, self.b_next_bad, self.b_ok):
            b.setMinimumWidth(10)
            rvh.addWidget(b, 1)
        lv.addWidget(self.review)
        lv.addWidget(self.list, 1)

        # 選取的照片各自的設定
        ph = QHBoxLayout()
        ph.addWidget(QLabel("選取的照片"))
        self.sp_hold = QSpinBox()
        self.sp_hold.setRange(0, 64)
        self.sp_hold.setSpecialValueText("預設拍數")
        self.sp_hold.setPrefix("停 ")
        self.sp_hold.setSuffix(" 拍")
        self.sp_hold.setToolTip("這幾張各停幾拍；調到最小就是跟著「每張幾拍」。\n"
                                "勾選「鋪滿整首」時會依比例分配：停 4 拍是停 2 拍的兩倍長")
        self.sp_hold.valueChanged.connect(lambda v: self._set_photo(beats=v or None))
        ph.addWidget(self.sp_hold, 1)
        self.cb_skip = QCheckBox("不輸出")
        self.cb_skip.setToolTip("暫時排除，不會出現在影片裡，但照片和定位都留著")
        self.cb_skip.toggled.connect(lambda v: self._set_photo(skip=v))
        ph.addWidget(self.cb_skip)
        lv.addLayout(ph)

        # 排成兩欄，面板才縮得窄
        grid = QGridLayout()
        for k, (text, fn) in enumerate((("加入照片…", self.add_images),
                                        ("全部重新偵測", self.detect_all),
                                        ("移除", self.remove_sel), ("清空", self.clear_all),
                                        ("依拍照時間排序", self.sort_by_time))):
            b = QPushButton(text)
            b.clicked.connect(lambda _=False, f=fn: f())
            grid.addWidget(b, k // 2, k % 2)
        self.cb_autosort = QCheckBox("加入時排序")
        self.cb_autosort.setToolTip("加入照片時自動依拍照時間排序")
        self.cb_autosort.setChecked(True)
        grid.addWidget(self.cb_autosort, 2, 1)
        lv.addLayout(grid)

        self.musicbox = MusicPanel(self.lib, self.audition)
        self.musicbox.addFiles.connect(self.add_music)
        self.musicbox.addUrl.connect(self.pick_youtube)
        self.musicbox.keepCurrent.connect(self.keep_current_music)
        self.musicbox.trim.connect(self.trim_track)
        self.musicbox.use.connect(self.use_clip)
        self.musicbox.remove.connect(self.remove_music)
        self.audition.changed.connect(self._audition_changed)
        self.tabs.addTab(self.musicbox, "音樂")
        split.addWidget(left)

        # ---- 右：預覽 + 設定
        right = QWidget()
        rv = QVBoxLayout(right)

        self.src_view = SourceView()
        self.src_view.picked.connect(self._on_pick)
        self.src_view.circleChanged.connect(self._on_circle_drag)
        self.src_view.committed.connect(self._on_circle_done)
        self.out_view = OutputPreview()
        self.out_view.targetChanged.connect(self._on_target_drag)
        self.out_view.targetCommitted.connect(self._sync_target_spins)
        self.out_view.resized.connect(self._hq.start)
        self.out_view.textMoved.connect(lambda k, x, y: self.textbox.set_pos(k, x, y))
        self.out_view.liveClicked.connect(lambda: self.toggle_music())
        self.pane = PreviewPane(self.src_view, self.out_view)
        self.pane.set_want(self.settings.value("preview_h", 0, type=int))
        self.pane.heightChanged.connect(lambda h: self.settings.setValue("preview_h", h))
        self.pane.split.setHandleWidth(9)
        self.pane.limitHit.connect(lambda t: self.statusBar().showMessage(t, 6000))

        # 圓形微調（純滑鼠操作）
        g = QGroupBox("主體定位")
        gl = QHBoxLayout(g)
        tip = QLabel("在左側照片上：<b>圈內拖曳</b>移動　<b>圓周拖曳或滾輪</b>縮放")
        tip.setWordWrap(True)                 # 面板窄時換行，不要撐寬整個視窗
        gl.addWidget(tip, 1)
        self.lb_circle = QLabel("—")
        self.lb_circle.setStyleSheet("font-family:monospace; color:#666;")
        gl.addWidget(self.lb_circle)
        b = QPushButton("重新偵測這張"); b.clicked.connect(self.detect_current)
        gl.addWidget(b)
        self.b_pick = QPushButton("點選主體位置")
        self.b_pick.setCheckable(True)
        self.b_pick.setToolTip("按下後在左側照片點一下主體中心，會自動吸附到圓形邊緣")
        self.b_pick.toggled.connect(self.src_view.set_pick_mode)
        gl.addWidget(self.b_pick)
        rv.addWidget(g)

        # 音樂
        g2 = QGroupBox("音樂")
        g2l = QGridLayout(g2)
        self.lb_audio = QLabel("尚未選擇音樂")
        self.lb_audio.setTextFormat(Qt.TextFormat.PlainText)      # 曲名來自檔案或網路，不當 HTML 解讀
        self.lb_audio.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        b_audio = QPushButton("音樂檔…"); b_audio.clicked.connect(self.pick_audio)
        b_yt = QPushButton("從 YouTube…"); b_yt.clicked.connect(self.pick_youtube)
        b_yt.setToolTip("貼上 YouTube 連結，下載後可在波形上拖曳選取要用的片段")
        self.b_lib = QPushButton("素材庫…")
        self.b_lib.setToolTip("從音樂素材庫挑選用過的音樂或片段（Ctrl+M）")
        self.b_lib.clicked.connect(lambda: self.show_music_library())
        self.lb_beat = QLabel("—")
        self.sp_bpm = QDoubleSpinBox(); self.sp_bpm.setRange(0, 400); self.sp_bpm.setDecimals(1)
        self.sp_bpm.setSpecialValueText("自動"); self.sp_bpm.setValue(0)
        b_an = QPushButton("分析拍點"); b_an.clicked.connect(self.analyse_beats)
        b_x2 = QPushButton("BPM ×2"); b_x2.clicked.connect(lambda: self._scale_bpm(2))
        b_d2 = QPushButton("BPM ÷2"); b_d2.clicked.connect(lambda: self._scale_bpm(0.5))
        self.b_retrim = QPushButton("重新選取片段…")
        self.b_retrim.setToolTip("用同一個音源重新框選要用的段落，不必重新匯入")
        self.b_retrim.setEnabled(False)
        self.b_retrim.clicked.connect(self.retrim_audio)
        self.lb_need = QLabel("")
        self.lb_need.setWordWrap(True)
        g2l.addWidget(b_audio, 0, 0); g2l.addWidget(b_yt, 0, 1)
        g2l.addWidget(self.b_lib, 0, 2)
        g2l.addWidget(self.lb_audio, 0, 3, 1, 2)
        g2l.addWidget(QLabel("指定 BPM"), 1, 0); g2l.addWidget(self.sp_bpm, 1, 1)
        g2l.addWidget(b_x2, 1, 2); g2l.addWidget(b_d2, 1, 3); g2l.addWidget(b_an, 1, 4)
        self.b_play = QPushButton("▶ 播放")
        self.b_play.setToolTip("播放目前選用的片段，右側會跟著音樂即時換照片；\n"
                               "在畫面上點一下就暫停，並跳到那張照片")
        self.b_play.setEnabled(False)
        self.b_play.clicked.connect(lambda: self.toggle_music())
        self.b_stop = QPushButton("■ 停止")
        self.b_stop.setToolTip("停止並回到開頭，下次播放從頭開始")
        self.b_stop.setEnabled(False)
        self.b_stop.clicked.connect(lambda: self.music.stop())
        self.beat_icon = BeatIcon()
        self.lb_time = QLabel("")
        self.lb_time.setStyleSheet("color:#888;")
        play = QHBoxLayout()
        play.addWidget(self.b_play)
        play.addWidget(self.b_stop)
        play.addWidget(self.beat_icon)
        play.addWidget(self.lb_time)
        play.addSpacing(8)
        play.addWidget(self.lb_beat, 1)
        self._beat_timer = QTimer(self)
        self._beat_timer.setInterval(33)
        self._beat_timer.timeout.connect(self._tick_beat)
        self._beat_timer.start()
        g2l.addLayout(play, 2, 0, 1, 4)
        g2l.addWidget(self.b_retrim, 2, 4)
        g2l.addWidget(self.lb_need, 3, 0, 1, 5)
        rv.addWidget(g2)

        # 目標圓：成品裡主體的位置與大小（純滑鼠操作）
        g4 = QGroupBox("成品中的主體位置與大小")
        g4l = QHBoxLayout(g4)
        tip = QLabel("在右側畫布上：<b>圈內拖曳</b>移動　<b>圓周拖曳或滾輪</b>縮放")
        tip.setWordWrap(True)                 # 面板窄時換行，不要撐寬整個視窗
        g4l.addWidget(tip, 1)
        g4.setToolTip("移動時靠近畫面中線會自動吸住，按住 Alt 可以暫時不吸")
        self.lb_target = QLabel("—")
        self.lb_target.setStyleSheet("font-family:monospace; color:#666;")
        g4l.addWidget(self.lb_target)
        self.b_cx = QPushButton("置中 X")
        self.b_cx.setToolTip("左右置中，上下位置不變")
        self.b_cx.clicked.connect(lambda: self.center_axis("x"))
        self.b_cy = QPushButton("置中 Y")
        self.b_cy.setToolTip("上下置中，左右位置不變")
        self.b_cy.clicked.connect(lambda: self.center_axis("y"))
        b_f = QPushButton("填滿 80%"); b_f.clicked.connect(lambda: self.center_target(0.80))
        b_1 = QPushButton("原始大小 100%")
        b_1.setToolTip("讓目前這張以原始像素呈現（不縮放、不重新取樣）")
        b_1.clicked.connect(lambda: self.native_target())
        g4l.addWidget(self.b_cx); g4l.addWidget(self.b_cy); g4l.addWidget(b_f); g4l.addWidget(b_1)
        self.lb_scale = QLabel("")
        self.lb_scale.setWordWrap(True)
        self.lb_scale.setSizePolicy(QSizePolicy.Policy.Preferred, QSizePolicy.Policy.Maximum)
        rv.addWidget(g4)
        rv.addWidget(self.lb_scale)

        self.fxbox = EffectsBox()
        self.textbox = TextBox()
        self.textbox.changed.connect(self._update_texts)

        # 剪輯 + 輸出
        g3 = QGroupBox("剪輯與輸出")
        g3l = QGridLayout(g3)
        self.cb_mode = QComboBox()
        self.cb_mode.addItems(["拍點對齊（切點落在每個拍點上）",
                               "固定節奏（每張等長）"])
        self.cb_mode.currentIndexChanged.connect(self._on_mode)
        self.sp_bpi = QSpinBox(); self.sp_bpi.setRange(1, 32); self.sp_bpi.setValue(2)
        self.sp_bpi.valueChanged.connect(self._sync_step)
        self.sp_off = QSpinBox(); self.sp_off.setRange(0, 512)
        self.cb_fit = QCheckBox("鋪滿整首"); self.cb_fit.setChecked(True)
        self.cb_last = QCheckBox("最後一張撐到結尾")
        self.cb_fit.toggled.connect(lambda *_: self._update_plan_hint())
        self.sp_step = QDoubleSpinBox()
        self.sp_step.setRange(0.05, 10.0); self.sp_step.setDecimals(3)
        self.sp_step.setSingleStep(0.05); self.sp_step.setValue(0.500)
        self.sp_step.setSuffix(" 秒/張")
        self.sp_step.valueChanged.connect(lambda *_: self._update_plan_hint())
        self.lb_plan = QLabel("—")
        self.lb_plan.setStyleSheet("color:#666;")
        self.cb_size = QComboBox()
        self.cb_size.addItems(["1080x1920 直式", "1440x2560 2K 直式", "1920x1080 橫式",
                               "1080x1080 方形", "720x1280 直式", "2160x3840 4K 直式", "自訂"])
        self.b_native_res = QPushButton("依原圖解析度")
        self.b_native_res.setToolTip(
            "維持目前構圖，把輸出畫布放大到剛好每一張都不必縮小——成品的主體像素不少於原圖")
        self.b_native_res.clicked.connect(lambda: self.native_resolution())
        self.cb_size.currentIndexChanged.connect(self._on_preset)
        self.sp_w = QSpinBox(); self.sp_w.setRange(64, 7680); self.sp_w.setValue(1080)
        self.sp_h = QSpinBox(); self.sp_h.setRange(64, 7680); self.sp_h.setValue(1920)
        for sp in (self.sp_w, self.sp_h):
            sp.setSingleStep(2)
            sp.valueChanged.connect(self._on_size_changed)
        self.cb_fill = QComboBox(); self.cb_fill.addItems(["blur 模糊底圖", "black 黑邊", "edge 邊緣延伸"])
        self.cb_fill.currentIndexChanged.connect(lambda *_: self._schedule_preview())
        self.sp_fps = QSpinBox(); self.sp_fps.setRange(10, 60); self.sp_fps.setValue(30)
        self.sp_crf = QSpinBox(); self.sp_crf.setRange(0, 51); self.sp_crf.setValue(18)

        # 第 0~1 列是「怎麼切」，第 2~3 列是「輸出成什麼樣」，分開比較好找
        g3l.addWidget(QLabel("節奏模式"), 0, 0); g3l.addWidget(self.cb_mode, 0, 1, 1, 3)
        g3l.addWidget(self.cb_fit, 0, 4); g3l.addWidget(self.cb_last, 0, 5)
        g3l.addWidget(QLabel("每張幾拍"), 1, 0); g3l.addWidget(self.sp_bpi, 1, 1)
        g3l.addWidget(QLabel("略過前幾拍"), 1, 2); g3l.addWidget(self.sp_off, 1, 3)
        g3l.addWidget(self.sp_step, 1, 4); g3l.addWidget(self.lb_plan, 1, 5)

        line = QFrame(); line.setFrameShape(QFrame.Shape.HLine)
        line.setStyleSheet("color:#444;")
        g3l.addWidget(line, 2, 0, 1, 6)

        g3l.addWidget(QLabel("解析度"), 3, 0); g3l.addWidget(self.cb_size, 3, 1)
        wh = QHBoxLayout(); wh.setContentsMargins(0, 0, 0, 0)
        wh.addWidget(self.sp_w); wh.addWidget(QLabel("×")); wh.addWidget(self.sp_h)
        whw = QWidget(); whw.setLayout(wh)
        g3l.addWidget(whw, 3, 2, 1, 2)
        g3l.addWidget(QLabel("補邊"), 3, 4); g3l.addWidget(self.cb_fill, 3, 5)
        g3l.addWidget(QLabel("FPS"), 4, 0); g3l.addWidget(self.sp_fps, 4, 1)
        g3l.addWidget(QLabel("CRF 畫質"), 4, 2); g3l.addWidget(self.sp_crf, 4, 3)
        g3l.addWidget(self.b_native_res, 4, 4, 1, 2)
        self.cb_fast = QCheckBox("快速輸出")
        self.cb_fast.setToolTip("改用較快的編碼設定，時間約省一半，畫質略低一點點")
        self.cb_fast.setChecked(self.fast)
        self.cb_fast.toggled.connect(self._set_fast)
        self.cb_gpu = QCheckBox("使用顯示卡編碼")
        self.cb_gpu.setToolTip("用顯示卡的編碼器輸出，比處理器快，檔案會大一些。\n"
                               "編不動時會自動改回處理器，不會輸出失敗")
        self.cb_gpu.setChecked(self.gpu)
        self.cb_gpu.toggled.connect(self._set_gpu)
        self.lb_gpu = QLabel("")
        self.lb_gpu.setStyleSheet("color:#888;")
        self.lb_gpu.setWordWrap(True)
        g3l.addWidget(self.cb_fast, 5, 0, 1, 2)
        g3l.addWidget(self.cb_gpu, 5, 2, 1, 2)
        g3l.addWidget(self.lb_gpu, 5, 4, 1, 2)
        self.encodersChanged.connect(self._show_gpu)
        rv.addWidget(g3)
        rv.addWidget(self.fxbox)
        rv.addWidget(self.textbox)

        # 設定區有多的空間就給紀錄欄
        self.log = QPlainTextEdit(); self.log.setReadOnly(True); self.log.setMinimumHeight(110)
        self.log.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Ignored)
        rv.addWidget(self.log, 1)

        self.page = PageScroll(right)
        self.page.guard_wheel()

        # 上：釘選的預覽　中：可捲動的設定區　下：固定的設定、復原與產出按鈕
        outer = QWidget()
        ov = QVBoxLayout(outer)
        ov.setContentsMargins(0, 0, 0, 0)
        ov.addWidget(PinnedPage(self.pane, self.page), 1)
        bottom = QHBoxLayout()
        self.b_settings = QPushButton("⚙ 設定…")
        self.b_settings.clicked.connect(self.open_settings)
        bottom.addWidget(self.b_settings)
        self.b_undo = QPushButton("↶ 復原")
        self.b_undo.clicked.connect(lambda: self.undo())
        bottom.addWidget(self.b_undo)
        self.b_redo = QPushButton("↷ 重做")
        self.b_redo.clicked.connect(lambda: self.redo())
        bottom.addWidget(self.b_redo)
        bottom.addStretch(1)
        self.b_preview = QPushButton("▶ 預覽")
        self.b_preview.setToolTip("用較快的編碼試算整支影片播給你看，不會存檔")
        self.b_preview.setStyleSheet("padding:10px 22px; font-size:15px;")
        self.b_preview.clicked.connect(self.preview_video)
        bottom.addWidget(self.b_preview)
        self.b_render = QPushButton("產生影片…")
        self.b_render.setStyleSheet("font-weight:bold; padding:10px 26px; font-size:15px;")
        self.b_render.clicked.connect(self.render)
        bottom.addWidget(self.b_render)
        ov.addLayout(bottom)

        split.addWidget(outer)
        split.setStretchFactor(0, 0)          # 視窗變寬時多的空間都給預覽
        split.setStretchFactor(1, 1)
        split.splitterMoved.connect(self._save_library_width)

        # 收起素材庫後，左緣留一條細欄放展開鈕
        self.rail = QWidget()
        rl = QVBoxLayout(self.rail)
        rl.setContentsMargins(4, 9, 0, 0)
        b_show = QToolButton()
        b_show.setText("»")
        b_show.setToolTip("展開素材庫（Ctrl+B）")
        b_show.clicked.connect(lambda: self.show_library(True))
        rl.addWidget(b_show)
        rl.addStretch(1)
        center = QWidget()
        ch = QHBoxLayout(center)
        ch.setContentsMargins(0, 0, 0, 0)
        ch.setSpacing(0)
        ch.addWidget(self.rail)
        ch.addWidget(split, 1)
        self.setCentralWidget(center)

        for sp in self.findChildren(QAbstractSpinBox):
            sp.installEventFilter(self._undo_keys)
        for ed in self.textbox.findChildren(QLineEdit):
            ed.installEventFilter(self._undo_keys)
        self.log.installEventFilter(self._undo_keys)

        codes = [v[0] for v in VIEWS]
        code = self.settings.value("library_view", "list", type=str)
        self.cb_view.setCurrentIndex(codes.index(code) if code in codes else 0)
        self.set_view(self.cb_view.currentIndex())
        self.show_library(self.settings.value("library_open", True, type=bool))
        self.setStatusBar(QStatusBar())
        self._on_mode()
        self._set_title()

    def _menu(self):
        f = self.menuBar().addMenu("專案")
        for text, slot, key in (("開新專案", self.ask_new, "Ctrl+N"),
                                ("開啟專案…", self.ask_open, "Ctrl+O"),
                                ("儲存專案", self.save_project, "Ctrl+S"),
                                ("另存新檔…", self.save_project_as, "Ctrl+Shift+S")):
            a = QAction(text, self)
            a.setShortcut(key)
            a.triggered.connect(lambda _=False, fn=slot: fn())
            f.addAction(a)

        e = self.menuBar().addMenu("編輯")
        self.a_undo = QAction("復原", self)
        self.a_undo.setShortcut("Ctrl+Z")
        self.a_undo.triggered.connect(lambda: self.undo())
        self.a_redo = QAction("重做", self)
        self.a_redo.setShortcuts([QKeySequence("Ctrl+Y"), QKeySequence("Ctrl+Shift+Z")])
        self.a_redo.triggered.connect(lambda: self.redo())
        e.addAction(self.a_undo)
        e.addAction(self.a_redo)
        e.addSeparator()
        for text, key, fn in (("下一張需檢查的照片", "F3", self.next_review),
                              ("這張偵測沒問題", "F4", self.mark_ok)):
            a = QAction(text, self)
            a.setShortcut(key)
            a.triggered.connect(lambda _=False, f=fn: f())
            e.addAction(a)

        vm = self.menuBar().addMenu("檢視")
        self.a_lib = QAction("顯示素材庫", self)
        self.a_lib.setCheckable(True)
        self.a_lib.setChecked(self.library_open)
        self.a_lib.setShortcut("Ctrl+B")
        self.a_lib.triggered.connect(self.show_library)
        vm.addAction(self.a_lib)
        a = QAction("音樂素材庫", self)
        a.setShortcut("Ctrl+M")
        a.triggered.connect(lambda: self.show_music_library())
        vm.addAction(a)
        vm.addSeparator()
        grp = QActionGroup(self)
        self.a_views = []
        for i, v in enumerate(VIEWS):
            a = QAction(v[1], self)
            a.setCheckable(True)
            a.setChecked(i == self.cb_view.currentIndex())
            a.setShortcut(f"Ctrl+{i + 1}")
            a.triggered.connect(lambda _=False, i=i: self.cb_view.setCurrentIndex(i))
            grp.addAction(a)
            vm.addAction(a)
            self.a_views.append(a)

        m = self.menuBar().addMenu("工具")
        a = QAction("設定 ffmpeg 路徑…", self)
        a.triggered.connect(self.pick_ffmpeg)
        m.addAction(a)

    def pick_ffmpeg(self):
        f, _ = QFileDialog.getOpenFileName(
            self, "選擇 ffmpeg 執行檔", "",
            "ffmpeg (ffmpeg.exe);;所有檔案 (*)" if os.name == "nt" else "所有檔案 (*)")
        if f:
            self.ffmpeg = f
            self.settings.setValue("ffmpeg", f)
            self.say(f"ffmpeg 設定為：{f}")
            self._refresh_status()
            self.detect_encoders(force=True)

    # ---------------------------------------------------------- 編碼器

    def _set_fast(self, on):
        self.fast = bool(on)
        self.settings.setValue("fast_output", self.fast)

    def _set_gpu(self, on):
        self.gpu = bool(on)
        self.settings.setValue("gpu_output", self.gpu)
        self._show_gpu()
        if on:
            self.detect_encoders()

    def probing(self):
        return bool(self._probe and self._probe.isRunning())

    def detect_encoders(self, force=False):
        """在背景檢查顯示卡編碼器；結果只記在記憶體，每次開程式重新確認。"""
        if self.probing() or not self.ffmpeg or (self.encoders and not force):
            return
        self.encoders = None
        self._probe = w = EncoderWorker(self.ffmpeg)
        w.done.connect(self._encoders_found)
        w.finished.connect(self.encodersChanged)
        w.start()
        self.encodersChanged.emit()

    def _encoders_found(self, rep):
        self.encoders = rep
        if self.gpu:
            self.say(f"顯示卡編碼器：{rep.encoder.label if rep.encoder else '沒有可用的，會用處理器'}")
            if rep.driver_need:
                self.say(f"　NVENC 需要 {rep.driver_need} 以上的 NVIDIA 驅動，可以在「設定」裡更新")

    def _show_gpu(self):
        rep = self.encoders
        self.lb_gpu.setText(
            "" if not self.gpu else "檢查中…" if self.probing() or rep is None
            else f"✓ {rep.encoder.label}" if rep.encoder else "⚠ 沒有可用的，會用處理器")
        self.lb_gpu.setToolTip(
            f"更新 NVIDIA 驅動到 {rep.driver_need} 以上就能用 NVENC（在「設定」裡）"
            if rep and rep.driver_need else "")

    # ---------------------------------------------------------- 工具

    def default_name(self):
        """依設定的格式產生現在的預設檔名（不含副檔名）。"""
        return stamp(self.name_template)

    def say(self, text):
        self.log.appendPlainText(text)
        self.log.verticalScrollBar().setValue(self.log.verticalScrollBar().maximum())

    def _refresh_status(self):
        if self.ffmpeg:
            self.statusBar().showMessage(f"ffmpeg: {self.ffmpeg}")
        else:
            self.statusBar().showMessage("找不到 ffmpeg — 請用「工具 → 設定 ffmpeg 路徑」指定")

    def clips(self):
        return [self.list.item(i).data(Qt.ItemDataRole.UserRole)
                for i in range(self.list.count())]

    def active(self):
        """會出現在影片裡的照片（扣掉標了「不輸出」的）。"""
        return [c for c in self.clips() if not c.skip]

    def current(self):
        it = self.list.currentItem()
        return it.data(Qt.ItemDataRole.UserRole) if it else None

    def _renumber(self, *a):
        for i in range(self.list.count()):
            self._set_item_text(self.list.item(i), i)
        n = self.list.count()
        off = n - len(self.active())
        self.lb_photos.setText((f"<b>照片</b>　{n} 張" if n else "<b>照片</b>")
                               + (f"（{off} 張不輸出）" if off else ""))
        self._update_plan_hint()
        self._update_review()
        self._sync_photo_row()

    def _set_item_text(self, it, row=None):
        c = it.data(Qt.ItemDataRole.UserRole)
        num = (self.list.row(it) if row is None else row) + 1
        view = VIEWS[self.cb_view.currentIndex()][0]
        text = {"list": c.label(), "compact": f"{c.name}  {c.mark()}",
                "grid_s": c.mark(), "grid_l": f"{c.name}  {c.mark()}"}[view]
        it.setText(f"{num}. {text}")
        it.setToolTip("<qt>" + html.escape(f"{num}. {c.label()}").replace("\n", "<br>") + "</qt>")
        it.setData(Qt.ItemDataRole.ForegroundRole, QBrush(QColor("#8a8a8a")) if c.skip else None)

    # ---------------------------------------------------------- 個別照片設定

    def _sync_photo_row(self):
        """欄位顯示目前選取的照片；選了多張就顯示第一張，一改就全部套用。"""
        if not hasattr(self, "sp_hold"):
            return
        sel = [it.data(Qt.ItemDataRole.UserRole) for it in self.list.selectedItems()]
        for wdg in (self.sp_hold, self.cb_skip):
            wdg.setEnabled(bool(sel))
            wdg.blockSignals(True)
        self.sp_hold.setValue((sel[0].beats or 0) if sel else 0)
        self.cb_skip.setChecked(bool(sel) and all(c.skip for c in sel))
        for wdg in (self.sp_hold, self.cb_skip):
            wdg.blockSignals(False)

    def _set_photo(self, **kw):
        for it in self.list.selectedItems():
            for k, v in kw.items():
                setattr(it.data(Qt.ItemDataRole.UserRole), k, v)
        self._renumber()
        self._update_scale_hint()

    # ---------------------------------------------------------- 檢查偵測結果

    def _update_review(self, *_):
        """更新「需檢查」的張數與篩選。正在看的那張先不藏，免得改到一半消失。"""
        if not hasattr(self, "review"):
            return
        clips = self.clips()
        bad = sum(c.needs_review for c in clips)
        if not bad and self.b_review.isChecked():
            self.b_review.blockSignals(True)
            self.b_review.setChecked(False)
            self.b_review.blockSignals(False)
            if clips:
                self.statusBar().showMessage("需檢查的照片都看完了", 5000)
        only = self.b_review.isChecked()
        self.review.setVisible(bad > 0)
        self.b_review.setText(f"⚠ 需檢查 {bad} 張")
        cur = self.current()
        self.b_ok.setEnabled(bool(cur and cur.needs_review))
        for i, c in enumerate(clips):
            self.list.setRowHidden(i, only and not c.needs_review and c is not cur)
        # 藏起一部分時看不出真正的前後順序，先不給拖曳排序
        self.list.setDragDropMode(QAbstractItemView.DragDropMode.NoDragDrop if only
                                  else QAbstractItemView.DragDropMode.InternalMove)

    def next_review(self):
        clips, row = self.clips(), self.list.currentRow()
        n = len(clips)
        for k in range(1, n + 1):
            i = (row + k) % n
            if clips[i].needs_review:
                self.list.setCurrentRow(i)
                self.list.scrollToItem(self.list.item(i))
                return True
        if n:
            self.statusBar().showMessage("沒有需檢查的照片", 4000)
        return False

    def mark_ok(self):
        c = self.current()
        if c is None or not c.needs_review:
            return
        c.conf = 1.0
        self._set_item_text(self.list.currentItem())
        if not self.next_review():
            self._update_review()

    # ---------------------------------------------------------- 素材庫面板

    def set_view(self, i):
        """切換檢視方式。一律用 ListMode，格狀只是改成由左到右換行，拖曳排序才有效。"""
        code, _, side, grid = VIEWS[i]
        self._delegate.grid = grid
        self.list.setIconSize(QSize(side, side))
        self.list.setFlow(QListWidget.Flow.LeftToRight if grid else QListWidget.Flow.TopToBottom)
        self.list.setWrapping(grid)
        self._renumber()
        self.list.scheduleDelayedItemsLayout()
        cur = self.list.currentItem()
        if cur:
            QTimer.singleShot(0, lambda: self.list.scrollToItem(self.list.currentItem()))
        if hasattr(self, "a_views"):
            self.a_views[i].setChecked(True)
        self.settings.setValue("library_view", code)

    def show_library(self, on):
        """收起或展開左側素材庫；展開時回到原本的寬度。"""
        self.library_open = bool(on)
        self.left.setVisible(self.library_open)
        self.rail.setVisible(not self.library_open)
        if self.library_open:
            self._restore_library_width()
        if hasattr(self, "a_lib"):
            self.a_lib.setChecked(self.library_open)
        self.settings.setValue("library_open", self.library_open)

    def _save_library_width(self, *_):
        if self.library_open:
            self.settings.setValue("library_w", self.split.sizes()[0])

    def _restore_library_width(self):
        w, total = self.settings.value("library_w", 380, type=int), sum(self.split.sizes())
        if total > 0:
            self.split.setSizes([w, max(1, total - w)])

    def showEvent(self, ev):
        super().showEvent(ev)
        if not getattr(self, "_shown", False):
            self._shown = True
            self.centralWidget().layout().activate()
            self._restore_library_width()

    # ---------------------------------------------------------- 復原 / 重做

    def _busy(self):
        return self._loading or bool(self.worker and self.worker.isRunning())

    def _snapshot(self):
        """
        目前的編輯狀態。照片直接留著 Clip 物件（縮圖、尺寸都在裡面），
        只另外記會變的欄位，所以復原不必重讀檔案。
        """
        d = self._project_dict()
        return {"output": d["output"], "plan": d["plan"],
                "clips": [(c, c.cx, c.cy, c.r, c.method, c.conf, c.beats, c.skip)
                          for c in self.clips()],
                "audio": {"audio": self.audio, "audio_src": self.audio_src,
                          "audio_sel": self.audio_sel, "audio_clip": self.audio_clip,
                          "bpm": self.bpm,
                          "beat_times": self.beat_times, "audio_dur": self.audio_dur},
                "audio_label": self.lb_audio.text(), "beat_label": self.lb_beat.text(),
                "bpm_hint": self.sp_bpm.value()}

    def _reset_history(self):
        """開新專案或開舊檔後，復原紀錄從這裡重新開始。"""
        self._undo.clear()
        self._redo.clear()
        self._rebase_history()

    def _rebase_history(self):
        """把現在的樣子當成目前這一步，不新增紀錄。"""
        sig = self._signature()
        self._now, self._seen_sig = (sig, self._snapshot()), sig
        self._update_undo_buttons()

    def _poll_history(self):
        # 滑鼠還按著、偵測或分析還在跑，都還不算完成一個動作
        if self._busy() or QApplication.mouseButtons() != Qt.MouseButton.NoButton:
            return
        sig = self._signature()
        if sig != self._now[0] and sig == self._seen_sig:
            self._commit_history(sig)
        self._seen_sig = sig

    def _commit_history(self, sig=None):
        sig = sig or self._signature()
        if sig == self._now[0]:
            return
        self._undo.append(self._now)
        del self._undo[:-100]
        self._redo.clear()
        self._now, self._seen_sig = (sig, self._snapshot()), sig
        self._update_undo_buttons()

    @staticmethod
    def _describe(a, b):
        """兩個快照之間做了什麼，給按鈕提示與狀態列用。"""
        ca, cb = [x[0] for x in a["clips"]], [x[0] for x in b["clips"]]
        if len(ca) != len(cb):
            return "加入照片" if len(cb) > len(ca) else "移除照片"
        if ca != cb:
            return "調整照片順序"
        if [x[:6] for x in a["clips"]] != [x[:6] for x in b["clips"]]:
            return "主體定位"
        if a["clips"] != b["clips"]:
            return "個別照片設定"
        if a["audio"]["audio"] != b["audio"]["audio"] or a["audio"]["bpm"] != b["audio"]["bpm"]:
            return "音樂"
        if a["output"]["target_frac"] != b["output"]["target_frac"]:
            return "成品中的主體位置與大小"
        if a["output"]["texts"] != b["output"]["texts"]:
            return "文字"
        if any(a["plan"][k] != b["plan"][k] for k in ("fx", "fade")):
            return "節拍效果與音樂淡化"
        return "剪輯設定" if a["plan"] != b["plan"] else "輸出設定"

    def _update_undo_buttons(self):
        for btn, act, stack, name, keys in (
                (self.b_undo, self.a_undo, self._undo, "復原", "Ctrl+Z"),
                (self.b_redo, self.a_redo, self._redo, "重做", "Ctrl+Y")):
            text = name
            if stack:
                pair = (stack[-1][1], self._now[1])
                text += "：" + self._describe(*(pair if stack is self._undo else pair[::-1]))
            btn.setEnabled(bool(stack))
            btn.setToolTip(f"{text}（{keys}）")
            act.setEnabled(bool(stack))
            act.setText(text)

    def undo(self):
        self._step(self._undo, self._redo, "復原")

    def redo(self):
        self._step(self._redo, self._undo, "重做")

    def _step(self, src, dst, name):
        if self._busy():
            self.statusBar().showMessage(f"還有工作在進行中，完成後才能{name}", 4000)
            return
        self._commit_history()            # 剛改完還沒記錄到的，先算成一步
        if not src:
            return
        old, new = self._now, src.pop()
        dst.append(old)
        what = self._describe(*((new[1], old[1]) if name == "復原" else (old[1], new[1])))
        self._restore(old[1], new[1])
        # 用還原後實際的樣子當基準，免得數字欄四捨五入造成多一筆紀錄
        self._rebase_history()
        self._set_title()
        self.statusBar().showMessage(f"已{name}：{what}", 4000)

    def _restore(self, old, st):
        row = self.list.currentRow()
        what = lambda x: x[1:4] + x[6:]
        before = {id(x[0]): what(x) for x in old["clips"]}
        moved = [x[0] for x in st["clips"] if before.get(id(x[0]), what(x)) != what(x)]
        for c, *vals in st["clips"]:
            c.cx, c.cy, c.r, c.method, c.conf, c.beats, c.skip = vals
        clips = [x[0] for x in st["clips"]]
        if clips != self.clips():
            self._rebuild(clips)
        else:
            self._renumber()

        self._apply_settings(st["output"], st["plan"])
        for k, v in st["audio"].items():
            setattr(self, k, v)
        self.lb_audio.setText(st["audio_label"])
        self.lb_beat.setText(st["beat_label"])
        self.sp_bpm.setValue(st["bpm_hint"])
        self._finish_settings(st["plan"])

        if not clips:
            self._clear_views()
            return
        if len(moved) == 1:               # 只動到一張時跳到那張，才看得到復原了什麼
            self.list.setCurrentItem(self._item_for(moved[0]))
        elif self.list.currentRow() < 0:
            self.list.setCurrentRow(min(max(row, 0), len(clips) - 1))
        self._draw_preview()

    def _item_for(self, clip):
        for i in range(self.list.count()):
            if self.list.item(i).data(Qt.ItemDataRole.UserRole) is clip:
                return self.list.item(i)
        return None

    # ---------------------------------------------------------- 照片

    def dragEnterEvent(self, e):
        if e.mimeData().hasUrls():
            e.acceptProposedAction()

    def dragEnterEvent(self, e):
        if e.mimeData().hasUrls() or e.mimeData().hasText():
            e.acceptProposedAction()

    def dropEvent(self, e):
        md = e.mimeData()
        if md.hasText() and A.looks_like_url(md.text()) and not md.hasUrls():
            self.open_trim(url=md.text().strip())
            return
        paths = [u.toLocalFile() for u in md.urls() if u.isLocalFile()]
        projs = [p for p in paths if Path(p).suffix.lower() == PR.SUFFIX]
        if projs:
            self.ask_open(projs[0])
            return
        imgs = [p for p in paths if Path(p).suffix.lower() in P.IMG_EXT]
        auds = [p for p in paths if Path(p).suffix.lower() in P.AUDIO_EXT]
        if imgs:
            self._add(imgs)
        if len(auds) > 1:
            self.add_music(auds)
        elif auds:
            self.open_trim(source=auds[0])

    def add_images(self):
        files, _ = QFileDialog.getOpenFileNames(
            self, "選擇照片", "",
            "影像檔 (*.jpg *.jpeg *.png *.webp *.bmp *.tif *.tiff *.heic *.heif);;所有檔案 (*)")
        if files:
            self._add(files)

    def _add(self, paths):
        existing = {str(c.path) for c in self.clips()}
        paths = [p for p in dict.fromkeys(str(Path(p)) for p in paths) if p not in existing]
        if not paths:
            return
        w = self._load("加入照片", f"{len(paths)} 張照片", paths=paths)
        if w is None:
            return
        new = self._make_clips(paths, w.items)
        if not new:
            return
        clips = self.clips() + new
        self.tabs.setCurrentIndex(0)
        self.say(f"加入 {len(new)} 張照片")
        n_exif = sum(1 for c in new if c.time_src == "EXIF 拍攝時間")
        if n_exif < len(new):
            self.say(f"　其中 {len(new) - n_exif} 張沒有 EXIF 拍攝時間，改用檔案時間")

        if self.target is None:
            self.center_target(0.80)
        if self.cb_autosort.isChecked():
            clips = self._by_time(clips)
            self.say("已依拍攝時間排序")
        self._rebuild(clips)
        self.detect_all(only=[i for i, c in enumerate(clips) if not c.detected])

    def _load(self, title, target, paths=(), project=None):
        """
        在背景讀檔並顯示進度，讀完才返回；期間視窗照常回應。
        取消回傳 None，讀專案檔失敗會丟出原本的例外。
        """
        w = LoadWorker(paths, project)
        dlg = ProgressDialog(self, title, html.escape(target))
        loop = QEventLoop()
        w.stage.connect(dlg.set_stage)
        w.progress.connect(dlg.set_value)
        w.finished.connect(loop.quit)
        dlg.cancelRequested.connect(w.cancel)
        self._loading = True
        try:
            w.start()
            dlg.open()
            loop.exec()
            w.wait()
        finally:
            self._loading = False
            dlg.finish()
        if w.error:
            raise w.error
        if w.cancelled:
            self.say(f"已取消{title}")
            return None
        return w

    def _make_clips(self, paths, items):
        """把背景讀到的結果做成 Clip；讀不到的記一筆，該格回傳時略過。"""
        out = []
        for p, v in zip(paths, items):
            if v is None or isinstance(v, Exception):
                self.say(f"讀取失敗 {Path(p).name}: {v}")
                continue
            c = Clip(p)
            thumb, c.size, c.taken, c.time_src = v
            c.icon = QIcon(bgr_to_pixmap(thumb))
            out.append(c)
        return out

    @staticmethod
    def _by_time(clips):
        from datetime import datetime
        return sorted(clips, key=lambda c: (c.taken or datetime.max, c.name.lower()))

    def _rebuild(self, clips):
        """用給定順序重建清單（保留縮圖與偵測結果）。"""
        cur = self.list.currentItem()
        cur_clip = cur.data(Qt.ItemDataRole.UserRole) if cur else None
        self.list.blockSignals(True)
        self.list.clear()
        for c in clips:
            it = QListWidgetItem()
            it.setData(Qt.ItemDataRole.UserRole, c)
            if c.icon:
                it.setIcon(c.icon)
            self.list.addItem(it)
        self.list.blockSignals(False)
        self._renumber()
        if cur_clip is not None:
            it = self._item_for(cur_clip)
            if it:
                self.list.setCurrentItem(it)

    def sort_by_time(self):
        clips = self.clips()
        if not clips:
            return
        self._rebuild(self._by_time(clips))
        self.say("已依拍攝時間排序")

    def remove_sel(self):
        for it in self.list.selectedItems():
            self.list.takeItem(self.list.row(it))
        self._renumber()
        if not self.list.count():
            self._clear_views()

    def clear_all(self):
        self.list.clear()
        self._clear_views()
        self._renumber()

    def _clear_views(self):
        self._cur_img_key = None
        self.src_view.set_image(None, 0, 0)
        self.src_view.set_circle(None, None, None)
        self.src_view.set_hint("選一張照片以預覽主體偵測結果")
        self.out_view.set_frame(None, *self._size())
        self.lb_circle.setText("—")
        self._update_scale_hint()

    # ---------------------------------------------------------- 偵測

    def detect_all(self, only=None):
        clips = self.clips()
        idx = list(only) if only else list(range(len(clips)))
        if not idx:
            return
        self._run_detect(clips, idx)

    def detect_current(self):
        i = self.list.currentRow()
        if i >= 0:
            self._run_detect(self.clips(), [i])

    def _run_detect(self, clips, idx):
        if self.worker and self.worker.isRunning():
            QMessageBox.information(self, "請稍候", "還有工作在進行中")
            return
        self._enable_output(False)
        w = DetectWorker(clips, idx)
        w.progress.connect(lambda n, t, name: self.statusBar().showMessage(f"偵測 {n}/{t}：{name}"))
        w.one.connect(self._detect_one)
        w.done.connect(self._detect_done)
        w.failed.connect(lambda m: (self.say("偵測失敗: " + m), self._detect_done(0.0)))
        self.worker = w
        w.start()

    def _detect_one(self, i, res):
        cx, cy, r, m, conf, w, h = res
        clips = self.clips()
        if i >= len(clips):
            return
        c = clips[i]
        c.cx, c.cy, c.r, c.method, c.conf, c.size = cx, cy, r, m, conf, (w, h)
        it = self._item_for(c)
        if it:
            self._set_item_text(it)
        if self.list.currentRow() == i:
            self._on_select(it, None)

    def _detect_done(self, prior=0.0):
        if prior:
            self._r_prior = prior
            self.say(f"整組共識：主體半徑約佔畫面短邊 {prior*100:.1f}%")
        self._enable_output(True)
        self._refresh_status()
        self._update_review()
        bad = sum(c.needs_review for c in self.clips())
        if bad:
            self.say(f"有 {bad} 張信心偏低，按 F3 逐張檢查，沒問題就按 F4")

    # ---------------------------------------------------------- 預覽

    def _on_select(self, cur, prev):
        if cur is None:
            return
        self._cur_img_key = None          # 強制重載左側影像
        self._draw_preview()
        self._update_review()

    def _on_circle_drag(self, cx, cy, r):
        """拖曳中：更新資料並排程右側輸出預覽重算（左側由元件自己即時重繪）。"""
        it = self.list.currentItem()
        if not it:
            return
        c = it.data(Qt.ItemDataRole.UserRole)
        try:
            _, sc = P.CACHE.preview(c.path, 1100)
        except Exception:
            sc = 1.0
        sc = sc or 1.0
        c.cx, c.cy, c.r = float(cx) / sc, float(cy) / sc, float(max(4.0, r)) / sc
        c.method, c.conf = "manual", 1.0
        self.lb_circle.setText(f"圓心 ({c.cx:.0f}, {c.cy:.0f})　半徑 {c.r:.0f}px")
        self._schedule_preview()

    def _on_circle_done(self):
        it = self.list.currentItem()
        if it:
            self._set_item_text(it)
            self._update_review()

    def _draw_preview(self, hq=False):
        """
        兩段式預覽：
          拖曳中 —— 在 1100px 縮圖上算約 560px 的畫格，跟得上滑鼠；
          停手後 —— 用原圖重算一張剛好等於螢幕像素的畫格（hq），清晰度跟成品一致。
        兩者的比例與目標圓位置完全等價，只差在取樣精細度。
        """
        it = self.list.currentItem()
        if not it:
            return
        c = it.data(Qt.ItemDataRole.UserRole)
        self._update_texts()
        W, H = self._size()
        if self.target is None:
            self.center_target(0.80)
            return

        try:
            small, sc = P.CACHE.preview(c.path, 1100)
            full = P.CACHE.full(c.path) if hq else None
        except Exception as e:
            self.src_view.set_hint(f"無法讀取：{e}")
            return

        # 左側：原圖。座標系固定用縮圖尺度，顯示用的影像停手後換成原圖
        cur_key = getattr(self, "_cur_img_key", None)
        same_photo = cur_key is not None and cur_key[0] == str(c.path)
        if (hq and cur_key != (str(c.path), True)) or not same_photo:
            # 換照片時先放縮圖（立刻有畫面），停手後才換成原圖；同一張不會被降回縮圖
            self._cur_img_key = (str(c.path), hq)
            self.src_view.set_image(bgr_to_pixmap(small), small.shape[1], small.shape[0],
                                    bgr=full if hq else small)
        self.src_view.set_circle(
            *( (c.cx * sc, c.cy * sc, c.r * sc) if c.detected else (None, None, None) ))
        if c.detected:
            self.lb_circle.setText(f"圓心 ({c.cx:.0f}, {c.cy:.0f})　半徑 {c.r:.0f}px")
            self.src_view.set_hint("")
        else:
            self.lb_circle.setText("尚未偵測")
            self.src_view.set_hint("偵測中…")
        self._update_scale_hint()

        if not c.detected:
            self.out_view.set_frame(None, W, H)
            self.pane.balance()
            return
        tcx, tcy, tr = self.target
        if hq:
            rect, _ = self.out_view._rect()
            dpr = self.out_view.devicePixelRatioF()
            k = min(rect.width() * dpr / W, rect.height() * dpr / H, 1.0)
            pw_i, ph_i = max(2, int(round(W * k))), max(2, int(round(H * k)))
            frame = P.make_frame(full, c.cx, c.cy, c.r, pw_i, ph_i,
                                 tcx * k, tcy * k, tr * k, self._fill())
        else:
            ph = 560.0
            k = min(ph / H, ph / W, 1.0) if max(W, H) > ph else 1.0
            pw_i, ph_i = max(2, int(W * k)), max(2, int(H * k))
            frame = P.make_frame(small, c.cx * sc, c.cy * sc, c.r * sc,
                                 pw_i, ph_i, tcx * k, tcy * k, tr * k, self._fill())
            self._hq.start()
        self.out_view.set_frame(bgr_to_pixmap(frame), W, H)
        self.pane.balance()

    def _scale_stats(self):
        """回傳 (此張倍率, 全部最小, 全部最大, 被放大的張數)；倍率 1.0 = 原始像素。"""
        if self.target is None:
            return None
        tr = self.target[2]
        rs = [c.r for c in self.active() if c.detected and c.r]
        if not rs:
            return None
        it = self.list.currentItem()
        cur = it.data(Qt.ItemDataRole.UserRole) if it else None
        here = P.place_scale(cur.r, tr) if cur is not None and cur.detected else None
        ss = [P.place_scale(r, tr) for r in rs]
        return here, min(ss), max(ss), sum(1 for v in ss if v > 1.001)

    def _update_scale_hint(self):
        """以「原圖的幾 %」表示縮放，100% = 原始像素、不重新取樣。"""
        st = self._scale_stats()
        it = self.list.currentItem()
        cur = it.data(Qt.ItemDataRole.UserRole) if it else None
        self.out_view.snap_r = cur.r if cur is not None and cur.detected else None
        if not st:
            self.lb_scale.setText("")
            self.out_view.note = ""
            self.out_view.update()
            return
        here, lo, hi, up = st
        rs = [c.r for c in self.active() if c.detected and c.r]
        down = sum(1 for r in rs if P.place_scale(r, self.target[2]) < 0.999)
        here_t = f"此張 {here * 100:.0f}%" if here is not None else "此張 —"
        if here is not None and abs(here - 1) < 1e-3:
            here_t += "（原始像素）"
        self.out_view.note = here_t
        self.out_view.update()
        msg = f"縮放（原圖 = 100%）：{here_t}　｜　全部 {lo * 100:.0f}%～{hi * 100:.0f}%"
        if down:
            self.lb_scale.setStyleSheet("color:#c77700;")
            msg += (f"　⚠ {down} 張被縮小，成品細節比原圖少"
                    f"（按「依原圖解析度」放大畫布即可保留）")
        else:
            self.lb_scale.setStyleSheet("color:#4a7a1f;")
            msg += "　✓ 每一張的主體像素都不少於原圖"
        self.lb_scale.setText(msg)

    def native_target(self):
        """目標圓半徑設成這張在原圖裡的主體半徑：此張以原始像素呈現（100%）。"""
        if self.target is None:
            return
        it = self.list.currentItem()
        c = it.data(Qt.ItemDataRole.UserRole) if it else None
        if c is None or not c.detected:
            return
        tcx, tcy, _ = self.target
        self._set_target(tcx, tcy, c.r)
        self.say(f"目標圓半徑設為 {c.r:.0f}px（此張原始大小）")

    def native_resolution(self):
        """
        維持構圖（目標圓佔畫面的比例不變），把畫布放大到「主體最大的那張」也剛好 100%。
        這樣沒有任何一張被縮小，成品的主體像素一定不少於原圖。
        """
        rs = [c.r for c in self.active() if c.detected and c.r]
        if not rs or self.target_frac is None:
            QMessageBox.information(self, "還不能計算", "請先加入照片並完成偵測")
            return
        W, H = self._size()
        fr = self.target_frac[2]
        k = max(rs) / (fr * min(W, H))
        W2 = int(math.ceil(W * k / 2)) * 2
        H2 = int(math.ceil(H * k / 2)) * 2
        top = self.sp_w.maximum()
        if max(W2, H2) > top:
            QMessageBox.warning(
                self, "畫布太大",
                f"要保留原圖解析度需要 {W2}×{H2}，超過上限 {top}。\n"
                f"可以先把成品中的主體調大一點（佔畫面比例越大，需要的畫布越小）。")
            return
        for sp, v in ((self.sp_w, W2), (self.sp_h, H2)):
            sp.blockSignals(True); sp.setValue(v); sp.blockSignals(False)
        self._on_size_changed()
        self.say(f"輸出解析度設為 {W2}×{H2}：主體最大的那張剛好 100%，"
                 f"其餘 {len(rs) - 1} 張都 ≥ 100%，沒有任何一張被縮小")

    def _on_pick(self, x, y):
        it = self.list.currentItem()
        if not it:
            return
        c = it.data(Qt.ItemDataRole.UserRole)
        QApplication.setOverrideCursor(Qt.CursorShape.WaitCursor)
        try:
            img = P.CACHE.full(c.path)
            hint = self._r_prior * min(img.shape[:2]) if self._r_prior else (c.r if c.detected else None)
            cx, cy, r, m, conf = P.detect_near(img, x, y, hint)
            c.cx, c.cy, c.r, c.method, c.conf = cx, cy, r, m, max(conf, 0.6)
            c.size = (img.shape[1], img.shape[0])
        except Exception as e:
            self.say(f"點選偵測失敗: {e}")
            return
        finally:
            QApplication.restoreOverrideCursor()
        self._set_item_text(it)
        self._update_review()
        self.b_pick.setChecked(False)
        self._draw_preview()
        self.say(f"已依點選位置重新定位 {c.name}：圓心({cx:.0f},{cy:.0f}) 半徑{r:.0f}")

    # ---------------------------------------------------------- 音樂

    def pick_audio(self):
        f, _ = QFileDialog.getOpenFileName(
            self, "選擇音樂", "",
            "音訊檔 (*.mp3 *.wav *.m4a *.aac *.flac *.ogg *.opus);;所有檔案 (*)")
        if f:
            self.open_trim(source=f)

    def pick_youtube(self):
        url, ok = QInputDialog.getText(self, "從 YouTube 匯入", "貼上 YouTube 連結：")
        if ok and url.strip():
            self.open_trim(url=url.strip())

    # -------- 播放

    def toggle_music(self):
        if not self.audio:
            return
        if not Path(self.audio).exists():
            QMessageBox.warning(self, "找不到音樂檔", f"檔案已經不在了：\n{self.audio}")
            return
        self.music.toggle(self.audio)

    def _sync_music(self):
        """音樂換掉或清空時，停掉舊的並更新按鈕。"""
        if self.music.path and self.music.path != str(self.audio):
            self.music.stop()
        self.b_play.setEnabled(bool(self.audio))
        self.b_retrim.setEnabled(bool(self.audio_src and Path(self.audio_src).exists()))
        self.musicbox.set_current(self.audio_clip, self.b_retrim.isEnabled())

    def _music_changed(self):
        if hasattr(self, "b_play"):
            self.b_play.setText("❚❚ 暫停" if self.music.playing else "▶ 播放")
            self.b_stop.setEnabled(bool(self.music.path))      # 暫停中也能停止
            self._beat_timer.setInterval(16 if self.music.playing else 33)
            if self.music.playing:
                self.audition.stop()
                self._live_at = 0.0
            else:
                self._end_live(jump=self.music.path is not None)

    # -------- 即時對拍預覽

    def _date_text(self, c):
        """疊在畫面上的拍攝日期。只用相機寫進 EXIF 的拍攝時間，檔案時間多半不準，不拿來充數。"""
        if c is None or not c.taken or c.time_src != "EXIF 拍攝時間":
            return ""
        return OV.format_time(self.textbox.r_date.st["format"], c.taken)

    def _update_texts(self):
        if not hasattr(self, "textbox"):
            return
        texts, c = self.textbox.value(), self.current()
        self.out_view.set_texts(OV.visible(texts, self._date_text(c), None) if c else [])
        hint = ""
        if texts["date"]["on"]:
            none = sum(not self._date_text(c) for c in self.active())
            if none:
                hint = f"有 {none} 張沒有相機寫入的拍攝時間，不會顯示日期"
        elif texts["title"]["on"] and not texts["title"]["text"].strip():
            hint = "輸入標題後，可以直接在右側預覽上拖曳位置"
        self.textbox.hint.setText(hint)
        self.textbox.hint.setVisible(bool(hint))

    def _fx_beats(self, total):
        """節拍效果要踩的拍點。固定節奏時從切點推，才會和換照片的時刻一致。"""
        if self.cb_mode.currentIndex() == 1:
            step = self.sp_step.value() / max(1, self.sp_bpi.value())
            return [i * step for i in range(int(total / step) + 1)]
        return [float(b) for b in self.beat_times]

    def _plan_live(self):
        """照目前的設定排好即時預覽；條件不足（沒照片、沒拍點）就回 False。"""
        clips = [c for c in self.active() if c.detected]
        if not clips or self.beat_times is None or self.target is None:
            return False
        try:
            spans = self._make_spans(len(clips), clips, log=lambda *_: None)
        except Exception:
            return False
        size = self._size()
        self.live.set_plan(clips[:len(spans)], spans, self._fx_beats(spans[-1][1]),
                           self.fxbox.fx(), size, self.target, self._fill())
        if self._layers is None or (self._layers.W, self._layers.H) != size:
            self._layers = OV.Layers(*size)
        return True

    def _tick_live(self):
        if not self.music.playing:
            return
        t, now = self.music.position(), time.monotonic()
        if now - self._live_at > 0.25:            # 播放中改設定也要跟上，但不必每格重排
            self._live_at = now
            self._live_on = self._plan_live()
        fade = self.fxbox.fade()
        end = self.live.tl.total if self._live_on else self.audio_dur
        self.music.set_gain(P.fade_gain(t, fade["in"], fade["out"], end) if fade["on"] else 1.0)
        if not self._live_on or t >= end:
            self.out_view.set_live(None)          # 影片到這裡就結束了，後面只剩音樂
            self._live_i = None
            return
        i, frame = self.live.frame(t, self.out_view.view_px())
        self._live_i = i
        if frame is None:
            return                                # 還沒算好，先留著上一格
        c = self.live.plan[0][i]
        items = OV.visible(self.textbox.value(), self._date_text(c), t)
        same = self._live_last
        if self.out_view.live and same and same[0] is frame and same[1] == items:
            return
        self._live_last = (frame, items)
        self.out_view.set_live(bgr_to_pixmap(self._layers.apply(frame, items)))

    def _end_live(self, jump):
        """回到編輯畫面；暫停時順便選到剛才那張，方便直接調整。"""
        i, self._live_i = self._live_i, None
        self._live_last = None
        self.music.set_gain(1.0)
        self.out_view.set_live(None)
        if jump and i is not None and self.live.plan:
            it = self._item_for(self.live.plan[0][i])
            if it and it is not self.list.currentItem():
                self.list.setCurrentItem(it)
        if not jump:
            self.live.clear()

    def _beat_at(self, t):
        """
        時間 t 落在第幾拍、距離那一拍多少秒、一拍多長。沒有 BPM 時回傳 None。

        指定的 BPM 就是分析時用的那個（或沒指定）→ 用實際偵測到的拍點；
        改了 BPM 還沒重新分析 → 直接照指定的 BPM 等距打拍，馬上聽得出合不合。
        """
        want = float(self.sp_bpm.value())
        beats = self.beat_times
        tracked = beats is not None and len(beats) > 1
        if tracked and (not want or abs(want - self.bpm) < 0.06):
            i = int(np.searchsorted(beats, t, side="right")) - 1
            if 0 <= i < len(beats) - 1:
                return i, t - float(beats[i]), float(beats[i + 1]) - float(beats[i])
        bpm = want or self.bpm
        if not bpm:
            return None
        step = 60.0 / float(bpm)
        # 拍點範圍以外接著等距延伸；t 在第一拍之前時 i 是負的，一樣成立
        base = 0.0 if not tracked else float(beats[-1] if t > beats[-1] else beats[0])
        i = int((t - base) // step)
        return i, (t - base) - i * step, step

    def _tick_beat(self):
        self._tick_live()
        live = self.music.playing
        t = self.music.position() if self.music.path else time.monotonic()
        # 沒在播放時以較小的灰色幅度示意速度；暫停就停在原地
        hit = self._beat_at(t) if self.audio and (live or not self.music.path) else None
        if hit:
            i, age, step = hit
            self.beat_icon.set_beat(math.exp(-4.0 * age / step), i, live)
        else:
            self.beat_icon.set_beat(0.0, 0, live)
        text = f"{mmss(self.music.position())} / {mmss(self.audio_dur)}" if self.music.path else ""
        if text != self.lb_time.text():
            self.lb_time.setText(text)

    # -------- 音樂素材庫

    def show_music_library(self):
        self.show_library(True)
        self.tabs.setCurrentWidget(self.musicbox)

    def _audition_changed(self):
        if self.audition.playing and self.music.path:
            self.music.stop()

    def audio_in_use(self):
        """目前專案和復原紀錄還會用到的音訊檔，清快取時要留著。"""
        states = [s for _, s in self._undo + self._redo + ([self._now] if self._now else [])]
        return {p for a in [s["audio"] for s in states] for p in (a["audio"], a["audio_src"]) if p} \
            | {p for p in (self.audio, self.audio_src) if p}

    def add_music(self, files):
        """一次把很多音樂檔放進素材庫，不剪片段。"""
        self.show_music_library()
        self.musicbox.add(files, self.ffmpeg)

    def trim_track(self, tid, cid):
        """為素材庫的歌曲新增片段；有給 cid 就是編輯那個片段。"""
        t = self.lib.track(tid)
        if not t:
            self.musicbox.reload()
            return
        c = self.lib.clip(tid, cid) if cid else None
        self.open_trim(source=str(self.lib.source_path(t)), title=t["title"],
                       sel=(c["start"], c["end"]) if c else None,
                       clip={**c, "replace": True} if c else None)

    def use_clip(self, tid, cid):
        """把素材庫的片段用在目前的專案。"""
        if self._loading:
            return
        self.audition.stop()
        self.music.stop()
        try:
            f = self.lib.clip_file(tid, cid, self.ffmpeg)
            t, c = self.lib.track(tid), self.lib.clip(tid, cid)
            work = A.work_copy(f, A.work_name(t["title"], c["start"], c["end"]))
        except Exception as e:
            QMessageBox.critical(self, "無法使用這個片段", str(e))
            self.musicbox.reload()
            return
        self.audio_src = str(self.lib.source_path(t))
        self.audio_sel, self.audio_clip = (c["start"], c["end"]), (tid, cid)
        self.audio_label = f"{t['title']}  [{c['start']:.2f}s → {c['end']:.2f}s]"
        self.sp_bpm.setValue(c["bpm_hint"])       # 指定的 BPM 是跟著歌的，不沿用上一首的
        self._set_audio(str(work), c if c["beats"] else None)

    def remove_music(self, tid, cid):
        """刪除素材庫的歌曲（cid 是空的）或片段。"""
        t = self.lib.track(tid)
        c = self.lib.clip(tid, cid) if cid else None
        if not t or (cid and not c):
            self.musicbox.reload()
            return
        ask = f"要從素材庫刪除片段「{c['name']}」嗎？\n原始的整首音樂會留著。" if c else \
            f"要從素材庫刪除「{t['title']}」嗎？\n整首音樂和底下 {len(t['clips'])} 個片段都會刪掉。"
        if QMessageBox.question(
                self, "刪除音樂", ask + "\n\n目前的專案和已經存檔的專案不受影響。這個動作無法復原。",
                QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
                QMessageBox.StandardButton.No) != QMessageBox.StandardButton.Yes:
            return
        self.audition.stop()
        try:
            if c:
                self.lib.remove_clip(tid, cid)
            else:
                self._keep_source(tid)
                self.lib.remove(tid)
        except Exception as e:
            QMessageBox.critical(self, "刪除失敗", f"檔案可能正在使用中，請稍後再試。\n{e}")
        self.musicbox.reload()

    def _keep_source(self, tid):
        """專案正在用的原始音源要被刪掉了：先搬一份到暫存區，之後還能重新選取、一起存進專案。"""
        old = [p for p in self.audio_in_use() if self.lib.owner(p) == tid]
        if not old:
            return
        clean = not self.is_dirty()
        new = {p: str(A.work_copy(p, f"{tid}{Path(p).suffix}")) for p in old}
        self.audio_src = new.get(self.audio_src, self.audio_src)
        for _, s in self._undo + self._redo + ([self._now] if self._now else []):
            s["audio"]["audio_src"] = new.get(s["audio"]["audio_src"], s["audio"]["audio_src"])
        if self._now:
            self._rebase_history()                # 換了位置不算一步編輯
        if clean:
            self._clean_sig = self._signature()

    def keep_current_music(self):
        """把目前專案的音樂（例如從舊專案開啟的）收進素材庫。"""
        if not self.audio_src or not Path(self.audio_src).exists():
            return
        title = self.lb_audio.text().rsplit("  [", 1)[0]
        QApplication.setOverrideCursor(Qt.CursorShape.WaitCursor)
        try:
            t = self.lib.add(self.audio_src, self.ffmpeg, title)
            if self.audio and self.audio_sel and Path(self.audio).exists():
                c = self.lib.save_clip(t["id"], *self.audio_sel, self.audio)
                self.audio_clip = (t["id"], c["id"])
                if self.beat_times is not None:
                    self.lib.set_analysis(*self.audio_clip, self.audio_sel, self.bpm, self.sp_bpm.value(),
                                          self.beat_times, self.audio_dur)
        except Exception as e:
            QMessageBox.critical(self, "無法加入素材庫", str(e))
        finally:
            QApplication.restoreOverrideCursor()
        self.musicbox.reload(self.audio_clip)
        self._sync_music()

    def open_trim(self, source=None, url=None, sel=None, title=None, clip=None):
        """開啟取樣視窗：波形上拖曳選取 -> 試聽 -> 確認後才送去分析拍點。"""
        if not self.ffmpeg:
            QMessageBox.warning(self, "缺少 ffmpeg", "請用「工具 → 設定 ffmpeg 路徑」指定")
            return
        self.music.stop()                   # 取樣視窗有自己的試聽，不要疊在一起
        self.audition.stop()
        n, step, _ = self._need_info()
        dlg = AudioTrimDialog(self, self.ffmpeg, source=source, url=url, sel=sel,
                              need_n=n, need_step=step, need_label=self._need_label(),
                              lib=self.lib, title=title, clip=clip)
        ok = dlg.exec() == QDialog.DialogCode.Accepted
        for d in self._trims:
            if not d.threads():
                d.deleteLater()
        self._trims = [d for d in self._trims if d.threads()] + [dlg]
        picked = (dlg.track_id, dlg.saved["id"]) if dlg.saved else None
        if dlg.track_id:
            self.musicbox.reload(picked or (dlg.track_id, ""))
        if ok and dlg.use and dlg.result_path:
            a, b = dlg.wave.sel
            self.audio_clip = picked
            self.audio_src = str(dlg.src)
            self.audio_sel = (float(a), float(b))
            self.audio_label = f"{dlg.title}  [{a:.2f}s → {b:.2f}s]"
            self._set_audio(str(dlg.result_path))

    def retrim_audio(self):
        """用同一個音源重新框選段落（原始整首還在，所以不用重新下載或重新選檔）。"""
        if not self.audio_src or not Path(self.audio_src).exists():
            QMessageBox.information(
                self, "找不到原始音源",
                "這個專案沒有留下完整音源，請用「音樂檔…」或「從 YouTube…」重新匯入。")
            return
        c = self.lib.clip(*self.audio_clip) if self.audio_clip else None
        self.open_trim(source=self.audio_src, sel=self.audio_sel,
                       title=self.lb_audio.text().rsplit("  [", 1)[0],
                       clip={**c, "replace": False} if c else None)

    def _set_audio(self, f, known=None):
        """換音樂。known 是素材庫裡記著的分析結果，有的話就不必重新分析。"""
        self.audio = f
        self._sync_music()
        label = getattr(self, "audio_label", None) or Path(f).name
        self.lb_audio.setText(label)
        self.say(f"音樂：{label}")
        self.audio_label = None
        if known:
            self._beats_done(known["bpm"], known["beats"], known["duration"])
        else:
            self.analyse_beats()

    def analyse_beats(self):
        if not self.audio:
            QMessageBox.information(self, "尚未選擇音樂", "請先匯入音樂檔")
            return
        if not self.ffmpeg:
            QMessageBox.warning(self, "缺少 ffmpeg", "找不到 ffmpeg。請用「工具 → 設定 ffmpeg 路徑」指定")
            return
        hint = self.sp_bpm.value() or None
        w = BeatWorker(self.audio, self.ffmpeg, hint)
        w.msg.connect(self.say)
        w.clip, w.sel = self.audio_clip, self.audio_sel
        w.done.connect(self._beats_ready)
        w.failed.connect(lambda m: self.say("拍點分析失敗: " + m))
        # 連續換音樂時，前一個還沒跑完的要留著參考，不然執行中的執行緒會被銷毀
        self._old = [x for x in getattr(self, "_old", []) + [self.worker] if x and x.isRunning()]
        self.worker = w
        w.start()

    def _beats_ready(self, bpm, times, dur):
        w = self.sender()
        if w.audio != self.audio:
            return                                # 分析到一半就換了別的音樂
        self._beats_done(bpm, times, dur)
        if w.clip:
            try:
                self.lib.set_analysis(*w.clip, w.sel, bpm, w.bpm_hint, times, dur)
                self.musicbox.reload()
            except Exception:
                pass                              # 片段剛好被刪掉；只是下次要重新分析

    def _beats_done(self, bpm, times, dur):
        self.bpm, self.beat_times, self.audio_dur = bpm, times, dur
        self.lb_beat.setText(
            f"<b>{bpm:.1f} BPM</b>　拍點 {len(times)} 個　長度 {dur:.1f} 秒")
        self.say(f"拍點分析完成：{bpm:.1f} BPM，{len(times)} 個拍點")
        self._sync_step()

    def _scale_bpm(self, k):
        if not self.bpm:
            QMessageBox.information(self, "尚未分析", "請先分析拍點")
            return
        self.sp_bpm.setValue(round(self.bpm * k, 1))
        self.analyse_beats()

    # ---------------------------------------------------------- 輸出

    def _on_mode(self, *_):
        """切換模式：固定節奏時只看速度，拍點偏移與鋪滿整首就沒意義了。"""
        uni = self.cb_mode.currentIndex() == 1
        self.sp_step.setVisible(uni)
        self.sp_off.setEnabled(not uni)
        self.cb_fit.setEnabled(not uni)
        self._sync_step()

    def _sync_step(self, *_):
        """由 BPM × 每張幾拍推出每張秒數（使用者仍可自行覆寫）。"""
        if self.bpm and self.cb_mode.currentIndex() == 1:
            self.sp_step.blockSignals(True)
            self.sp_step.setValue(round(60.0 / self.bpm * self.sp_bpi.value(), 3))
            self.sp_step.blockSignals(False)
        self._update_plan_hint()

    def _need_info(self):
        """
        回傳 (張數, 平均每張秒數, 會不會有照片用不到)。

        固定節奏看「秒/張」，拍點對齊用 BPM × 每張幾拍換算；
        拍點對齊又勾了「鋪滿整首」時所有照片一定都會用到，不需要提醒。
        """
        clips = self.active()
        n = len(clips)
        if not n:
            return 0, 0.0, False
        if self.cb_mode.currentIndex() == 1:
            step = float(self.sp_step.value())
        elif self.bpm:
            step = 60.0 / float(self.bpm) * self.sp_bpi.value()
        else:
            return n, 0.0, False
        strict = not (self.cb_mode.currentIndex() == 0 and self.cb_fit.isChecked())
        return n, step * sum(self._weights(clips)) / n, strict

    def _weights(self, clips):
        """每張佔幾個「每張幾拍」；沒有個別設定的就是 1。"""
        return [(c.beats or self.sp_bpi.value()) / self.sp_bpi.value() for c in clips]

    def _need_label(self):
        if self.cb_mode.currentIndex() == 1:
            return "固定節奏"
        return f"{self.bpm:.1f} BPM × {self.sp_bpi.value()} 拍" if self.bpm else ""

    def _update_plan_hint(self):
        if not hasattr(self, "lb_plan"):
            return
        n, step, _ = self._need_info()
        if self.cb_mode.currentIndex() == 1 and n:
            total = n * step
            tail = f"／音樂 {self.audio_dur:.1f}s" if self.audio_dur else ""
            self.lb_plan.setText(f"{n} 張 → {total:.2f}s{tail}")
        else:
            self.lb_plan.setText("")
        self._update_need_hint()

    def _update_need_hint(self):
        """音樂不夠長、照片會用不到時，在音樂區塊直接講清楚差多少。"""
        if not hasattr(self, "lb_need"):
            return
        n, step, strict = self._need_info()
        if not n or step <= 0 or not self.audio_dur or not strict:
            self.lb_need.setText("")
            return
        need = n * step
        weights = self._weights(self.active())
        unit, end, fits = need / sum(weights), 0.0, 0
        for k in weights:
            end += k * unit
            if end > self.audio_dur + 1e-6:
                break
            fits += 1
        if fits < n:
            self.lb_need.setStyleSheet("color:#c77700;")
            self.lb_need.setText(
                f"⚠ 音樂只有 {self.audio_dur:.2f} 秒，放得下 {fits} 張，"
                f"剩下 {n - fits} 張會用不到（需要 {need:.2f} 秒）。"
                f"按「重新選取片段…」勾選「固定長度」就能用推薦長度框選。")
        else:
            self.lb_need.setStyleSheet("color:#4a7a1f;")
            extra = self.audio_dur - need
            tail = f"，尾巴多 {extra:.2f} 秒" if extra > 0.05 else ""
            self.lb_need.setText(f"✓ 音樂 {self.audio_dur:.2f} 秒夠放完 {n} 張"
                                 f"（需要 {need:.2f} 秒{tail}）")


    def _make_spans(self, n, clips=None, log=None):
        """排出前 n 張的時間；clips 有給的話會套用各自的拍數。"""
        log = log or self.say
        holds = [c.beats for c in clips] if clips else None
        if holds and not any(holds):
            holds = None
        if self.cb_mode.currentIndex() == 1:
            return P.build_plan_uniform(self.audio_dur, n, bpm=self.bpm,
                                        beats_per_image=self.sp_bpi.value(),
                                        step=self.sp_step.value(),
                                        fill_audio=self.cb_last.isChecked(),
                                        log=log, holds=holds)
        return P.build_plan(self.beat_times, self.audio_dur, n,
                            self.sp_bpi.value(), self.sp_off.value(),
                            self.cb_fit.isChecked(), self.cb_last.isChecked(),
                            log=log, holds=holds)

    def _size(self):
        return self.sp_w.value(), self.sp_h.value()

    def _on_preset(self, idx):
        txt = self.cb_size.currentText()
        if txt.startswith("自訂"):
            return
        w, h = (int(x) for x in txt.split()[0].split("x"))
        for sp, v in ((self.sp_w, w), (self.sp_h, h)):
            sp.blockSignals(True); sp.setValue(v); sp.blockSignals(False)
        self._on_size_changed()

    def _sync_size_combo(self):
        """寬高被改成與預設不符時，下拉要跟著顯示「自訂」。"""
        W, H = self._size()
        want = f"{W}x{H}"
        for i in range(self.cb_size.count()):
            txt = self.cb_size.itemText(i)
            if not txt.startswith("自訂") and txt.split()[0] == want:
                if self.cb_size.currentIndex() != i:
                    self.cb_size.blockSignals(True)
                    self.cb_size.setCurrentIndex(i)
                    self.cb_size.blockSignals(False)
                return
        idx = self.cb_size.count() - 1
        if self.cb_size.currentIndex() != idx:
            self.cb_size.blockSignals(True)
            self.cb_size.setCurrentIndex(idx)
            self.cb_size.blockSignals(False)

    def _on_size_changed(self, *a):
        """
        目標圓以相對比例儲存，所以解析度改變時直接換算即可。
        （若改存絕對像素，寬與高各觸發一次 valueChanged 會讓半徑被縮放兩次。）
        """
        self._sync_size_combo()
        if self.target_frac is None:
            self.center_target(0.80)
        else:
            self._apply_target()

    def center_target(self, frac=None):
        fr = frac if frac else (self.target_frac[2] if self.target_frac else 0.80)
        self.target_frac = (0.5, 0.5, fr / 2.0 if frac else fr)
        self._apply_target()

    def center_axis(self, axis):
        """只在一個方向置中，另一個方向與大小都不動。"""
        if self.target_frac is None:
            return
        fx, fy, fr = self.target_frac
        self.target_frac = (0.5, fy, fr) if axis == "x" else (fx, 0.5, fr)
        self._apply_target()

    def _set_target(self, tcx, tcy, tr):
        if not hasattr(self, "sp_w"):
            return
        W, H = self._size()
        self.target_frac = (tcx / max(W, 1), tcy / max(H, 1), tr / max(min(W, H), 1))
        self._apply_target()

    def _apply_target(self):
        W, H = self._size()
        fx, fy, fr = self.target_frac
        self.target = (fx * W, fy * H, max(4.0, fr * min(W, H)))
        self.out_view.set_target(*self.target)
        self._sync_target_spins(redraw=False)
        if hasattr(self, "lb_scale"):
            self._update_scale_hint()
        self._schedule_preview()

    def _sync_target_spins(self, redraw=True):
        """目標圓改變後更新顯示（名稱沿用，呼叫點很多）。"""
        if self.target is None:
            return
        tcx, tcy, tr = self.target
        self.lb_target.setText(f"圓心 ({tcx:.0f}, {tcy:.0f})　半徑 {tr:.0f}px")
        if redraw:
            self._schedule_preview()

    def _on_target_drag(self, tcx, tcy, tr):
        """拖曳中：更新數值並排程重繪；圓圈本身由預覽元件即時重畫，不等重算。"""
        W, H = self._size()
        self.target_frac = (tcx / max(W, 1), tcy / max(H, 1),
                            max(4.0, tr) / max(min(W, H), 1))
        self.target = (tcx, tcy, max(4.0, tr))
        self.lb_target.setText(f"圓心 ({tcx:.0f}, {tcy:.0f})　半徑 {max(4.0, tr):.0f}px")
        self._update_scale_hint()
        self._schedule_preview()

    def _schedule_preview(self):
        self._pending.start()

    def _fill(self):
        return self.cb_fill.currentText().split()[0]

    # ---------------------------------------------------------- 專案存檔

    def _project_dict(self):
        W, H = self._size()
        fx, fy, fr = self.target_frac or (0.5, 0.5, 0.40)
        d = {
            "output": {"w": W, "h": H, "fill": self._fill(),
                       "fps": self.sp_fps.value(), "crf": self.sp_crf.value(),
                       "target_frac": [float(fx), float(fy), float(fr)],
                       "texts": self.textbox.value()},
            "plan": {"mode": self.cb_mode.currentIndex(),
                     "beats_per_image": self.sp_bpi.value(),
                     "offset": self.sp_off.value(),
                     "step": self.sp_step.value(),
                     "fit": self.cb_fit.isChecked(),
                     "fill_audio": self.cb_last.isChecked(),
                     "fx": self.fxbox.fx(), "fade": self.fxbox.fade()},
            "audio": None,
            "photos": [{"path": str(c.path), "name": c.name,
                        "cx": float(c.cx) if c.cx is not None else None,
                        "cy": float(c.cy) if c.cy is not None else None,
                        "r": float(c.r) if c.r is not None else None,
                        "method": c.method, "conf": float(c.conf),
                        "beats": c.beats, "skip": c.skip}
                       for c in self.clips()],
        }
        if self.audio:
            d["audio"] = {"path": str(self.audio),
                          "label": self.lb_audio.text(),
                          # 原始整首 + 選的區段，之後才能回去改同一個音源
                          "source": str(self.audio_src) if self.audio_src else None,
                          "sel": [float(self.audio_sel[0]), float(self.audio_sel[1])]
                                 if self.audio_sel else None,
                          # 這些可能是 numpy 型別，json 不吃，一律轉成 python float
                          "bpm": float(self.bpm) if self.bpm else None,
                          "duration": float(self.audio_dur),
                          "bpm_hint": float(self.sp_bpm.value()),
                          # beat_times 是 numpy array，不能用 `or []` 判斷空值
                          "beats": [round(float(b), 4) for b in
                                    (self.beat_times if self.beat_times is not None else [])]}
        return d

    def _signature(self):
        """把目前的編輯內容轉成可比對的字串；算不出來就回 None（當作沒變動）。"""
        try:
            return json.dumps(self._project_dict(), ensure_ascii=False,
                              sort_keys=True, default=str)
        except Exception:
            return None

    def _mark_clean(self):
        self._clean_sig = self._signature()
        self._drop_backup()

    # -------- 當機保護

    def _drop_backup(self):
        """內容已經安全存好（或使用者決定不要），自動備份就不需要了。"""
        self._backup_sig = None
        self.recovery.clear()

    def _backup(self):
        """有還沒存檔的變動就寫一份備份；正常存檔或關閉時會刪掉。"""
        if self._busy() or not self.is_dirty() or not self.list.count():
            return False
        sig = self._signature()
        if sig == self._backup_sig:
            return False
        try:
            self.recovery.save(lambda p: PR.dump(self._project_dict(), p, bundle=False),
                               self.project_path)
        except Exception as e:
            self.say(f"自動備份失敗：{e}")
            return False
        self._backup_sig = sig
        return True

    def startup(self, opens=()):
        """視窗出現之後才做的事：清殘留、檢查顯示卡、詢問要不要還原、開啟雙擊的專案。"""
        self._cleaner = CleanWorker()
        self._cleaner.msg.connect(self.say)
        self._cleaner.start()
        if self.gpu:
            self.detect_encoders()
        if not self._offer_recovery(opens[0] if opens else None) and opens:
            self.open_project(opens[0])

    def _offer_recovery(self, opening=None):
        """
        上次沒有正常結束的話，問要不要還原。有還原就回 True。
        正要開啟某個專案時只問那個專案的備份，其他的留到下次。
        """
        same = lambda a, b: a and b and os.path.normcase(os.path.abspath(a)) == \
            os.path.normcase(os.path.abspath(b))
        for stem, path, project, when in self.recovery.pending():
            if opening and not same(project, opening):
                self.say("另外還有一份沒存檔的自動備份，直接開啟程式時會詢問是否還原")
                continue
            ans = self._ask_recovery(project, when)
            if ans == "discard":
                self.recovery.discard(stem)
                continue
            if ans != "restore":
                return False
            if not self.open_project(str(path)):
                return False
            self.project_path = project
            self._clean_sig = ""              # 備份的內容還沒存進專案，當作有變動
            self._set_title()
            if self._backup():                # 先有新的備份，才刪掉舊的
                self.recovery.discard(stem)
            self.say("已還原自動備份，確認沒問題後記得存檔")
            return True
        return False

    def _ask_recovery(self, project, when):
        name = Path(project).name if project else "未命名專案"
        box = QMessageBox(self)
        box.setIcon(QMessageBox.Icon.Question)
        box.setWindowTitle("還原上次的內容")
        box.setText(f"上次沒有正常結束，留有一份還沒存檔的自動備份：\n\n{name}\n"
                    f"{datetime.fromtimestamp(when):%Y-%m-%d %H:%M}")
        yes = box.addButton("還原", QMessageBox.ButtonRole.AcceptRole)
        no = box.addButton("捨棄", QMessageBox.ButtonRole.DestructiveRole)
        later = box.addButton("稍後再說", QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(yes)
        box.setEscapeButton(later)
        box.exec()
        return {yes: "restore", no: "discard"}.get(box.clickedButton(), "later")

    def is_dirty(self):
        sig = self._signature()
        return sig is not None and sig != self._clean_sig

    def _set_title(self):
        name = Path(self.project_path).name if self.project_path else "未命名專案"
        mark = "*" if self.is_dirty() else ""
        self.setWindowTitle(f"{APP_NAME} — {name}{mark}")

    def _auto_save(self):
        """已經輸出過影片的話，離開這個專案時不囉嗦，直接把草稿存起來。"""
        path = self.project_path
        if not path:
            if not self._last_out:
                return False
            path = str(Path(self._last_out).with_suffix(PR.SUFFIX))
        self.say("已輸出過影片，自動儲存草稿")
        return self._write_project(path)

    def closeEvent(self, ev):
        self.music.stop()
        ev.setAccepted(self._may_leave())
        if ev.isAccepted():
            self._backup_timer.stop()
            self._drop_backup()
            self.live.close()
            self.audition.stop()
            for w in [self._probe, getattr(self, "_cleaner", None), *self.musicbox.threads(),
                      *(x for d in self._trims for x in d.threads())]:
                if w:
                    w.wait(5000)

    def _may_leave(self):
        """要離開目前的專案（關閉、開新、開別的）之前呼叫；有沒存的變動會先問，取消就回 False。"""
        if not self.is_dirty() or (self._rendered and self._auto_save()):
            return True
        b = QMessageBox.question(
            self, "尚未儲存",
            "這個專案有變動還沒存檔。\n要先儲存草稿嗎？（照片與音樂會一起打包）",
            QMessageBox.StandardButton.Save | QMessageBox.StandardButton.Discard
            | QMessageBox.StandardButton.Cancel,
            QMessageBox.StandardButton.Save)
        if b == QMessageBox.StandardButton.Save:
            return bool(self.save_project())
        return b == QMessageBox.StandardButton.Discard

    def ask_new(self):
        if self._busy():
            QMessageBox.information(self, "請稍候", "還有工作在進行中")
        elif self._may_leave():
            self.new_project()

    def ask_open(self, path=None):
        if self._busy():
            QMessageBox.information(self, "請稍候", "還有工作在進行中")
        elif self._may_leave():
            self.open_project(path)

    def new_project(self):
        self.clear_all()
        self.audio = self.bpm = self.beat_times = None
        self.audio_src = self.audio_sel = self.audio_clip = None
        self._sync_music()
        self.audio_dur = 0.0
        self.lb_audio.setText("尚未選擇音樂")
        self.lb_beat.setText("—")
        self.lb_need.setText("")
        self.textbox.r_title.ed.clear()         # 標題是這支影片的內容，樣式則沿用
        self.project_path = None
        self._rendered = False
        self._last_out = None
        self._mark_clean()
        self._reset_history()
        self._set_title()
        self.say("已開新專案")

    def save_project(self):
        if not self.project_path:
            return self.save_project_as()
        return self._write_project(self.project_path)

    def save_project_as(self):
        start = str(self.project_path) if self.project_path else self.default_name() + PR.SUFFIX
        f, _ = QFileDialog.getSaveFileName(self, "儲存專案", start,
                                           f"專案檔 (*{PR.SUFFIX});;所有檔案 (*)")
        if not f:
            return False
        if not f.lower().endswith(PR.SUFFIX):
            f += PR.SUFFIX
        return self._write_project(f)

    def _write_project(self, path):
        QApplication.setOverrideCursor(Qt.CursorShape.WaitCursor)
        try:
            if not self.bundle_assets:
                self._keep_audio(path)          # 至少把暫存音訊救出來
            _, n, grew = PR.dump(self._project_dict(), path,
                                 bundle=self.bundle_assets, progress=self.say)
        except Exception as e:
            QMessageBox.critical(self, "儲存失敗", str(e))
            return False
        finally:
            QApplication.restoreOverrideCursor()
        self.project_path = str(path)
        self._mark_clean()
        if self._now and self._now[1]["audio"]["audio"] != self.audio:
            self._rebase_history()        # 存檔把暫存音訊搬到專案旁，不算一步編輯
        self._set_title()
        self.say(f"已儲存專案：{path}")
        if self.bundle_assets:
            self.say(f"　素材已打包 {n} 個檔案到 {PR.bundle_dir(path).name}/"
                     f"（本次複製 {human(grew)}）")
        return True

    def _keep_audio(self, path):
        """
        擷取出來的音訊原本躺在 %TEMP%，清快取或系統清暫存就沒了。
        存專案時把它複製到專案檔旁邊，之後才開得回來。
        """
        if not self.audio:
            return
        src = Path(self.audio)
        try:
            if A.cache_dir().resolve() not in src.resolve().parents:
                return                      # 使用者自己的音樂檔，不要亂複製
        except OSError:
            return
        dst = Path(path).with_suffix("")
        dst = dst.with_name(dst.name + "_audio" + src.suffix)
        if dst.resolve() == src.resolve():
            return
        import shutil
        shutil.copy2(src, dst)
        self.audio = str(dst)
        self.say(f"音訊已複製到專案旁：{dst.name}")

    def open_project(self, path=None):
        if not path:
            path, _ = QFileDialog.getOpenFileName(self, "開啟專案", "",
                                                  f"專案檔 (*{PR.SUFFIX});;所有檔案 (*)")
            if not path:
                return False
        if self._busy():
            QMessageBox.information(self, "請稍候", "還有工作在進行中")
            return False
        try:
            # 全部讀完才動到目前的內容，所以取消或失敗都會停在原本的專案
            w = self._load("開啟專案", Path(path).name, project=path)
        except Exception as e:
            QMessageBox.critical(self, "開啟失敗", str(e))
            return False
        if w is None:
            return False
        missing = w.missing
        self._apply_project(w.data, w.items)
        self.project_path = str(path)
        self._rendered = False
        self._last_out = None
        self._mark_clean()
        self._reset_history()
        self._set_title()
        self.say(f"已開啟專案：{path}（{self.list.count()} 張照片）")
        au = w.audit
        if au:
            self.say(f"　素材 {au['total']} 個：打包 {au['bundled']}、"
                     f"外部路徑 {au['external']}、遺失 {len(au['missing'])}")
            if au["external"] and not missing:
                self.say("　提示：有素材還指向外部路徑，建議再存一次讓它一起打包")
        if missing:
            QMessageBox.warning(
                self, "有素材找不到",
                f"以下 {len(missing)} 個檔案不存在，已略過：\n"
                + "\n".join(missing[:12])
                + "\n\n（存檔時打開「複製素材」就不會發生這種事）")
        return True

    def _apply_settings(self, o, pl):
        """把輸出與剪輯設定填回欄位。目標圓與節奏要等照片、音樂都就位，由 _finish_settings 收尾。"""
        # 先關掉會互相觸發的訊號，最後再一次套用目標圓
        for wdg in (self.sp_w, self.sp_h, self.cb_size, self.cb_mode,
                    self.sp_bpi, self.sp_step, self.cb_fill):
            wdg.blockSignals(True)
        self.sp_w.setValue(int(o["w"])); self.sp_h.setValue(int(o["h"]))
        self.sp_fps.setValue(int(o["fps"])); self.sp_crf.setValue(int(o["crf"]))
        for i in range(self.cb_fill.count()):
            if self.cb_fill.itemText(i).startswith(o["fill"]):
                self.cb_fill.setCurrentIndex(i)
        self.cb_mode.setCurrentIndex(int(pl["mode"]))
        self.sp_bpi.setValue(int(pl["beats_per_image"]))
        self.sp_off.setValue(int(pl["offset"]))
        self.sp_step.setValue(float(pl["step"]))
        self.cb_fit.setChecked(bool(pl["fit"]))
        self.cb_last.setChecked(bool(pl["fill_audio"]))
        for wdg in (self.sp_w, self.sp_h, self.cb_size, self.cb_mode,
                    self.sp_bpi, self.sp_step, self.cb_fill):
            wdg.blockSignals(False)
        self._sync_size_combo()
        tf = o.get("target_frac")
        self.target_frac = tuple(float(v) for v in tf) if tf else (0.5, 0.5, 0.40)
        self.fxbox.set_value(pl.get("fx"), pl.get("fade"))
        self.textbox.set_value(o.get("texts"))

    def _finish_settings(self, pl):
        # _on_mode 會依 BPM 重算每張秒數，但存下來的是使用者當下的值，要蓋回去
        self._on_mode()
        self.sp_step.blockSignals(True)
        self.sp_step.setValue(float(pl["step"]))
        self.sp_step.blockSignals(False)
        self._update_plan_hint()
        self._sync_music()
        self._apply_target()

    def _apply_project(self, d, items):
        """
        套用專案內容；items 是 LoadWorker 讀好的照片，順序同 d["photos"]。
        偵測結果直接還原，所以不會再跑一次偵測。
        """
        self.clear_all()
        o, pl = d["output"], d["plan"]
        self._apply_settings(o, pl)

        clips = []
        for e, v in zip(d["photos"], items):
            made = self._make_clips([e["path"]], [v])
            if not made:
                continue
            c = made[0]
            c.orig_name = e.get("name") or c.path.name
            if e.get("r"):
                c.cx, c.cy, c.r = float(e["cx"]), float(e["cy"]), float(e["r"])
                c.method, c.conf = e.get("method", ""), float(e.get("conf") or 0.0)
            c.beats, c.skip = e.get("beats") or None, bool(e.get("skip"))
            clips.append(c)
        self._rebuild(clips)

        au = d.get("audio")
        self.audio = self.bpm = self.beat_times = None
        self.audio_src = self.audio_sel = self.audio_clip = None
        self.audio_dur = 0.0
        self.lb_audio.setText("尚未選擇音樂")
        self.lb_beat.setText("—")
        self.lb_need.setText("")
        if au:
            self.audio = au["path"]
            self.lb_audio.setText(au.get("label") or Path(au["path"]).name)
            if au.get("source"):
                self.audio_src = au["source"]
            sel = au.get("sel")
            self.audio_sel = (float(sel[0]), float(sel[1])) if sel else None
            self.sp_bpm.setValue(float(au.get("bpm_hint") or 0))
            if au.get("beats"):
                self._beats_done(float(au["bpm"]), [float(b) for b in au["beats"]],
                                 float(au["duration"]))
            else:
                self.say("專案裡沒有存拍點，請按「分析拍點」")
        self._finish_settings(pl)
        if au and not self.b_retrim.isEnabled():
            self.say("　提示：專案裡沒有完整音源，無法重新選取片段（重新存檔即可帶上）")

        todo = [i for i, c in enumerate(clips) if not c.detected]
        if todo:
            self.say(f"{len(todo)} 張沒有存到主體圓，重新偵測")
            self.detect_all(only=todo)
        if self.list.count():
            self.list.setCurrentRow(0)

    def open_settings(self):
        SettingsDialog(self).exec()

    # ---------------------------------------------------------- 產出流程
    #
    # 兩段式：先用快速編碼試算整支影片（與成品同解析度）讓使用者看過，確認了才做正式輸出。
    # 試算用同一條產線（同樣的 spans、同樣的目標圓按比例縮小），
    # 所以看到的節奏與構圖跟成品一致，只是畫質低、算得快。

    def _enable_output(self, on):
        self.b_render.setEnabled(on)
        if hasattr(self, "b_preview"):
            self.b_preview.setEnabled(on)

    def _prepare(self):
        """檢查能不能輸出並排好每張的時間；不行就回 None（已經跳過提示）。"""
        clips = self.active()
        if not clips:
            QMessageBox.information(self, "沒有照片", "每一張都標了「不輸出」" if self.list.count()
                                    else "請先加入照片"); return None
        missing = [c.name for c in clips if not c.detected]
        if missing:
            QMessageBox.warning(self, "尚未偵測完成",
                                "這些照片還沒有主體圓：\n" + "\n".join(missing[:10])); return None
        if self.beat_times is None:
            QMessageBox.information(self, "尚未分析拍點", "請先匯入音樂並分析拍點"); return None
        if not self.ffmpeg:
            QMessageBox.warning(self, "缺少 ffmpeg", "請用「工具 → 設定 ffmpeg 路徑」指定"); return None
        try:
            spans = self._make_spans(len(clips), clips)
        except Exception as e:
            QMessageBox.warning(self, "無法排程", str(e)); return None

        self.say(f"共 {len(spans)} 段，總長 {spans[-1][1]:.2f}s")
        for i, (st, en) in enumerate(spans[:200]):
            self.say(f"  {i+1:3d}  {st:7.3f} → {en:7.3f}  ({en-st:.3f}s)  {clips[i].name}")
        self._spans = spans
        self._clips_for_render = clips
        return clips, spans

    def preview_video(self):
        """只試算預覽，不存檔。"""
        prep = self._prepare()
        if prep:
            self._start_render(*prep, preview=True)

    def render(self):
        """直接產生成品（不先預覽）。"""
        prep = self._prepare()
        if prep:
            self._ask_and_render(*prep)

    def _ask_and_render(self, clips, spans):
        # 預設檔名依「設定 → 輸出檔名」的格式，預設是時間戳，連拍幾支也不會互相蓋掉
        start = self.default_name() + ".mp4"
        if self.project_path:
            start = str(Path(self.project_path).with_name(start))
        out, _ = QFileDialog.getSaveFileName(self, "輸出影片", start, "MP4 (*.mp4)")
        if not out:
            self.say("未選擇輸出檔案")
            return
        self._start_render(clips, spans, preview=False, out=out)

    def _start_render(self, clips, spans, preview, out=None):
        self.music.stop()
        W, H = self._size()
        tcx, tcy, tr = self.target
        if preview:
            # 試算用跟成品「同一個解析度」，才看得出真正的清晰度；
            # 只把編碼換成 veryfast。
            # 只有超過 1080 短邊（例如 4K）才縮到 1080，免得試算太久。
            k = min(1.0, 1080.0 / min(W, H))
            W = max(2, int(round(W * k / 2)) * 2)      # 偶數寬高，H.264 要求
            H = max(2, int(round(H * k / 2)) * 2)
            tcx, tcy, tr = tcx * k, tcy * k, tr * k
            crf, fps, fast = 20, self.sp_fps.value(), True
            self._preview_file = HK.session().mkdtemp("preview_") / "preview.mp4"
            out = self._preview_file
            self.say(f"試算預覽 {W}x{H} …")
        else:
            crf, fps, fast = self.sp_crf.value(), self.sp_fps.value(), self.fast
            self.say(f"正式輸出 {W}x{H} → {out}")

        fade = self.fxbox.fade()
        opts = {"size": (W, H), "target": (tcx, tcy, tr),
                "fill": self._fill(), "fps": fps, "crf": crf, "fast": fast,
                "gpu": self.gpu, "report": self.encoders,
                "fx": self.fxbox.fx(), "beats": self._fx_beats(spans[-1][1]),
                "texts": self.textbox.value(), "dates": [self._date_text(c) for c in clips],
                "fade": (fade["in"], fade["out"]) if fade["on"] else None}
        self._clips_for_render = clips
        self._enable_output(False)
        w = RenderWorker(clips, spans, opts, self.ffmpeg, out, self.audio)
        w.msg.connect(self.say)
        w.done.connect(self._close_progress)       # 要排在結果視窗之前
        w.done.connect(self._preview_ready if preview else self._render_done)
        w.failed.connect(self._render_failed)
        w.cancelled.connect(self._render_cancelled)
        name = "試算預覽（不會存檔）" if preview else Path(out).name
        dlg = ProgressDialog(self, "試算預覽" if preview else "產生影片",
                             f"{html.escape(name)}　{W}×{H}　{len(spans)} 張　{mmss(spans[-1][1])}")
        w.stage.connect(dlg.set_stage)
        w.progress.connect(dlg.set_value)
        dlg.cancelRequested.connect(w.cancel)
        self._progress = dlg
        self.worker = w
        w.start()
        dlg.open()

    def _close_progress(self, *_):
        dlg, self._progress = self._progress, None
        if dlg:
            dlg.finish()

    def _render_cancelled(self):
        self._close_progress()
        self._enable_output(True)
        self._drop_preview()
        self.say("已取消，沒有寫出任何檔案")

    def _preview_ready(self, path):
        self._enable_output(True)
        W, H = self._size()
        spans = self._spans
        mode = self.cb_mode.currentText().split("（")[0]
        info = (f"{len(spans)} 張　總長 {spans[-1][1]:.2f} 秒　{mode}"
                f"　{self.bpm:.1f} BPM<br>"
                f"成品將輸出 <b>{W}×{H}</b>，FPS {self.sp_fps.value()}，"
                f"CRF {self.sp_crf.value()}（這支預覽與成品同解析度，只是用較快的編碼）")
        dlg = PreviewDialog(self, path, info)
        dlg.exec()
        ok = dlg.confirmed
        self._drop_preview()
        if ok:
            self._ask_and_render(self._clips_for_render, self._spans)

    def _drop_preview(self):
        f = getattr(self, "_preview_file", None)
        if f:
            import shutil
            shutil.rmtree(Path(f).parent, ignore_errors=True)
            self._preview_file = None

    def _render_done(self, path):
        self._enable_output(True)
        self._rendered = True
        self._last_out = str(path)
        self.say(f"完成：{path}")
        QMessageBox.information(self, "完成", f"影片已輸出：\n{path}")

    def _render_failed(self, msg):
        self._close_progress()
        self._enable_output(True)
        self._drop_preview()
        self.say("輸出失敗: " + msg)
        QMessageBox.critical(self, "輸出失敗", msg)


def _p3_icc():
    """組一份最小的 Display P3 描述檔（D50 適應後的原色 + sRGB 曲線），供 selftest 使用。"""
    import struct
    s15 = lambda *v: b"".join(struct.pack(">i", round(x * 65536)) for x in v)
    xyz = lambda *v: b"XYZ \0\0\0\0" + s15(*v)
    text = "Test Display P3".encode("utf-16-be")
    mluc = (b"mluc\0\0\0\0" + struct.pack(">II", 1, 12) + b"enUS"
            + struct.pack(">II", len(text), 28) + text)
    curve = (b"para\0\0\0\0" + struct.pack(">HH", 3, 0)
             + s15(2.4, 1 / 1.055, 0.055 / 1.055, 1 / 12.92, 0.04045))
    tags = [(b"desc", mluc), (b"cprt", mluc), (b"wtpt", xyz(0.9642, 1.0, 0.8249)),
            (b"rXYZ", xyz(0.51512, 0.24120, -0.00105)),
            (b"gXYZ", xyz(0.29198, 0.69225, 0.04189)),
            (b"bXYZ", xyz(0.15710, 0.06657, 0.78407)),
            (b"rTRC", curve), (b"gTRC", curve), (b"bTRC", curve)]
    pos = 128 + 4 + 12 * len(tags)
    table, body = struct.pack(">I", len(tags)), b""
    for sig, data in tags:
        table += sig + struct.pack(">II", pos + len(body), len(data))
        body += data + b"\0" * (-len(data) % 4)
    head = (struct.pack(">I", pos + len(body)) + b"\0" * 4 + b"\x04\0\0\0" + b"mntrRGB XYZ "
            + struct.pack(">6H", 2024, 1, 1, 0, 0, 0) + b"acsp" + b"\0" * 28
            + s15(0.9642, 1.0, 0.8249))
    return head.ljust(128, b"\0") + table + body


def _p3_to_srgb(rgb):
    """用公式獨立算出 Display P3 -> sRGB 的 8 位元值，當作 selftest 的標準答案。"""
    v = np.asarray(rgb, float) / 255
    lin = np.where(v <= 0.04045, v / 12.92, ((v + 0.055) / 1.055) ** 2.4)
    m = np.array([[1.2249401, -0.2249402, 0.0], [-0.0420570, 1.0420571, 0.0],
                  [-0.0196376, -0.0786361, 1.0982736]])
    lin = np.clip(m @ lin, 0, 1)
    return 255 * np.where(lin <= 0.0031308, lin * 12.92, 1.055 * lin ** (1 / 2.4) - 0.055)


def _check_color(tmp, ff, wav):
    """P3 照片 -> 畫格 -> 影片，全程顏色要對；沒有描述檔的照片一個像素都不能動。"""
    import subprocess
    from PIL import Image
    patches = [(200, 100, 80), (90, 170, 100), (70, 90, 180), (210, 180, 150)]
    arr = np.zeros((128, 512, 3), np.uint8)
    for i, c in enumerate(patches):
        arr[:, i * 128:(i + 1) * 128] = c
    want = np.array([_p3_to_srgb(c) for c in patches])
    mids = lambda bgr: np.array([bgr[40:88, i * 128 + 40:i * 128 + 88, ::-1].mean((0, 1))
                                 for i in range(4)])
    p3, plain, vid = tmp / "p3.png", tmp / "plain.png", tmp / "color.mp4"
    Image.fromarray(arr).save(p3, icc_profile=_p3_icc())
    Image.fromarray(arr).save(plain)
    if not np.array_equal(P.load_bgr(plain)[:, :, ::-1], arr):
        raise RuntimeError("沒有描述檔的照片不該被改動顏色")
    got = P.load_bgr(p3)
    e_img = float(np.abs(mids(got) - want).max())
    if e_img > 1.5:
        raise RuntimeError(f"P3 轉 sRGB 不正確，最大誤差 {e_img:.1f}")

    fp, lst = tmp / "color_frame.png", tmp / "color.txt"
    P.save_bgr(fp, got)
    P.write_concat([fp], [(0.0, 1.0)], lst)
    P.run_ffmpeg(ff, lst, wav, vid, 30, 12)
    info = subprocess.run([ff, "-hide_banner", "-i", str(vid)], capture_output=True,
                          **P._no_window()).stderr.decode("utf-8", "replace")
    if "yuv420p(tv, bt709" not in info:
        raise RuntimeError("影片沒有 BT.709 色彩標記:\n" + info[-600:])
    raw = subprocess.run([ff, "-loglevel", "error", "-i", str(vid), "-frames:v", "1",
                          "-vf", "scale=in_color_matrix=bt709:in_range=tv:out_range=pc",
                          "-f", "rawvideo", "-pix_fmt", "bgr24", "-"],
                         capture_output=True, **P._no_window()).stdout
    e_vid = float(np.abs(mids(np.frombuffer(raw, np.uint8).reshape(arr.shape)) - want).max())
    if e_vid > 4:
        raise RuntimeError(f"影片顏色偏移，最大誤差 {e_vid:.1f}")
    return {"P3轉sRGB最大誤差": round(e_img, 2), "影片最大誤差": round(e_vid, 2),
            "標記": "bt709"}


def selftest(report_path, yt_url=None):
    """打包後的自檢：就地產生素材，跑完偵測 -> 對齊 -> 解碼 -> 拍點 -> 組片。
    結果寫成 JSON，因為 --windowed 的執行檔沒有主控台可印。"""
    import json, wave, traceback, tempfile, shutil
    rep = {"ok": False, "steps": {}}
    tmp = Path(tempfile.mkdtemp(prefix="mb_selftest_"))
    try:
        import cv2
        rep["steps"]["import cv2"] = cv2.__version__
        from PIL import Image
        rep["steps"]["import PIL"] = Image.__version__
        rep["steps"]["numpy"] = np.__version__
        # 預覽視窗要用到，而且是函式內 import，特別確認打包有收進去
        from PySide6.QtMultimediaWidgets import QVideoWidget
        from PySide6.QtMultimedia import QMediaPlayer
        rep["steps"]["QtMultimedia"] = "ok"

        ff = P.find_ffmpeg()
        rep["steps"]["ffmpeg"] = ff or "NOT FOUND"
        if not ff:
            raise RuntimeError("找不到 ffmpeg")

        # 合成一張「凸面鏡」照片
        W, H, R, CX, CY = 1600, 1200, 380, 900, 540
        yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
        d = np.sqrt((xx - CX) ** 2 + (yy - CY) ** 2)
        img = np.full((H, W, 3), 70, np.float32)
        img[..., 1] += 30 * np.sin(xx / 120.0)
        sph = np.clip(1 - (d / R) ** 2, 0, 1)
        img[d <= R] = (150 + 90 * np.sqrt(sph))[d <= R][:, None]
        img[(d > R * 0.96) & (d <= R * 1.02)] = 15
        img = np.clip(img, 0, 255).astype(np.uint8)
        src = tmp / "a.png"
        P.save_bgr(src, img)
        rep["steps"]["save/load 影像"] = "ok"

        loaded = P.load_bgr(src)
        cx, cy, r, method, conf = P.detect_circle(loaded)
        rep["steps"]["detect_circle"] = {"cx": round(cx), "cy": round(cy), "r": round(r),
                                         "method": method,
                                         "真實": {"cx": CX, "cy": CY, "r": R}}
        if abs(r - R) / R > 0.10:
            raise RuntimeError(f"圓形偵測誤差過大: r={r:.0f} 應為 {R}")

        # 刻意用一個偏離中心的目標圓，確認對齊邏輯正確
        OW, OH, TCX, TCY, TR = 540, 960, 200, 300, 150
        frames = []
        for i in range(4):
            canvas = P.make_frame(loaded, cx, cy, r, OW, OH, TCX, TCY, TR, "blur")
            fp = tmp / f"{i+1:04d}.png"
            P.save_bgr(fp, canvas)
            frames.append(fp)

        # 直接量 make_frame 的成品：把來源鏡面做成白色圓盤、其餘全黑，
        # 用同一個函式畫出來，再用影像矩量質心與等效半徑 —— 量的就是實際輸出。
        yy, xx = np.mgrid[0:loaded.shape[0], 0:loaded.shape[1]]
        disc = (((xx - cx) ** 2 + (yy - cy) ** 2) <= r * r).astype(np.uint8) * 255
        disc3 = np.dstack([disc] * 3)
        got = P.make_frame(disc3, cx, cy, r, OW, OH, TCX, TCY, TR, "black")[:, :, 0]
        mom = cv2.moments((got > 127).astype(np.uint8), binaryImage=True)
        gx, gy = mom["m10"] / mom["m00"], mom["m01"] / mom["m00"]
        geo_r = (mom["m00"] / np.pi) ** 0.5
        rep["steps"]["make_frame"] = {
            "輸出": f"{OW}x{OH}", "目標圓": [TCX, TCY, TR],
            "實測質心": [round(gx, 2), round(gy, 2)], "實測半徑": round(geo_r, 2)}
        if abs(gx - TCX) > 1.0 or abs(gy - TCY) > 1.0 or abs(geo_r - TR) > 1.0:
            raise RuntimeError(f"目標圓對齊誤差: 質心({gx:.2f},{gy:.2f}) r={geo_r:.2f}"
                               f" 應為 ({TCX},{TCY}) r={TR}")

        # 100% 時成品的鏡面必須逐像素等於原圖（完全不重新取樣）
        one = P.make_frame(loaded, cx, cy, r, OW, OH, TCX + 0.37, TCY - 0.41, r, "black")
        ox, oy = int(round(TCX + 0.37 - cx)), int(round(TCY - 0.41 - cy))
        y0, x0 = max(0, oy), max(0, ox)
        y1, x1 = min(OH, oy + loaded.shape[0]), min(OW, ox + loaded.shape[1])
        if not np.array_equal(one[y0:y1, x0:x1], loaded[y0 - oy:y1 - oy, x0 - ox:x1 - ox]):
            raise RuntimeError("100% 時沒有逐像素保留原圖")
        rep["steps"]["make_frame"]["100%逐像素相同"] = True

        # 120 BPM 節拍音軌
        sr, dur = 44100, 8.0
        t = np.arange(int(sr * dur)) / sr
        a = np.zeros_like(t)
        for n in range(int(dur / 0.5)):
            st = int(n * 0.5 * sr); L = int(0.09 * sr)
            a[st:st + L] += np.sin(2 * np.pi * 150 * np.arange(L) / sr) * np.exp(-np.linspace(0, 9, L))
        a = (a / np.max(np.abs(a)) * 0.9 * 32767).astype(np.int16)
        wav = tmp / "c.wav"
        with wave.open(str(wav), "wb") as w:
            w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr); w.writeframes(a.tobytes())

        bpm, times, adur = B.analyse(wav, ff)
        rep["steps"]["beat_track"] = {"bpm": round(float(bpm), 1), "拍點數": len(times),
                                      "長度": round(adur, 2)}
        if not (100 < bpm < 140):
            raise RuntimeError(f"BPM 偏離: {bpm:.1f}（應接近 120）")

        # 音樂素材庫：整首入庫、剪片段、檔案不見了能重剪
        lib = ML.MusicLibrary(tmp / "music")
        tr = lib.add(wav, ff)
        cl = lib.save_clip(tr["id"], 1, 3, A.extract(wav, 1, 3, tmp / "seg.wav", ff))
        lib.clip_file(tr["id"], cl["id"], ff).unlink()
        if abs((A.probe_duration(lib.clip_file(tr["id"], cl["id"], ff), ff) or 0) - 2) > 0.05:
            raise RuntimeError("音樂素材庫的片段長度不對")
        rep["steps"]["music_library"] = lib.stats()[:2]

        # 固定節奏模式：每段長度必須完全一致
        us = P.build_plan_uniform(adur, len(frames), bpm=bpm, beats_per_image=1,
                                  log=lambda m: None)
        ud = sorted({round(e - b, 6) for b, e in us})
        if len(ud) != 1:
            raise RuntimeError(f"固定節奏模式長度不一致: {ud}")
        rep["steps"]["plan_uniform"] = {"每張秒數": ud[0], "段數": len(us)}

        # 專案檔讀寫
        # 用拋棄式副本測「原檔不見了」，不要動到後面還要用的素材
        scratch = tmp / "orig"
        scratch.mkdir()
        _sh2 = __import__("shutil")
        src2 = scratch / src.name; _sh2.copy2(src, src2)
        wav2 = scratch / wav.name; _sh2.copy2(wav, wav2)
        full2 = scratch / "full.wav"; _sh2.copy2(wav, full2)   # 假裝這是完整原始音源

        proj = tmp / ("p" + PR.SUFFIX)
        _, n_assets, copied = PR.dump({"output": {"w": OW, "h": OH, "fill": "blur", "fps": 30, "crf": 20,
                            "target_frac": [0.37, 0.31, 0.28]},
                 "plan": {"mode": 1, "beats_per_image": 1, "offset": 0,
                          "step": 0.5, "fit": True, "fill_audio": False},
                 "audio": {"path": str(wav2), "bpm": float(bpm),
                           "source": str(full2), "sel": [0.5, 2.5],
                           "duration": float(adur), "bpm_hint": 0.0,
                           "beats": [round(float(b), 4) for b in times]},
                 "photos": [{"path": str(src2), "cx": cx, "cy": cy, "r": r,
                             "method": method, "conf": conf}]}, proj, bundle=True)
        back, miss = PR.load(proj)
        if miss:
            raise RuntimeError(f"專案檔有找不到的素材: {miss}")
        if (abs(back["photos"][0]["r"] - r) > 1e-6
                or len(back["audio"]["beats"]) != len(times)):
            raise RuntimeError("專案檔內容對不起來")

        # 關鍵保證：原始素材不見了，專案仍要靠打包副本開得起來
        _sh2.rmtree(scratch)
        back2, miss2 = PR.load(proj)
        if miss2:
            raise RuntimeError(f"原檔刪除後素材就找不到了: {miss2}")
        if not Path(back2["photos"][0]["path"]).exists():
            raise RuntimeError("打包副本不存在")
        au = PR.audit(proj)
        if not Path(back2["audio"]["source"] or "").exists():
            raise RuntimeError("原始音源的打包副本不存在，之後沒辦法重新選取片段")
        if back2["audio"]["sel"] != [0.5, 2.5]:
            raise RuntimeError(f"音樂區段沒存對: {back2['audio'].get('sel')}")
        if au["bundled"] != 3 or au["missing"]:
            raise RuntimeError(f"素材打包狀態不對: {au}")
        P.load_bgr(back2["photos"][0]["path"])      # 副本真的讀得出來
        rep["steps"]["project"] = {"大小": proj.stat().st_size,
                                   "照片": len(back["photos"]),
                                   "拍點": len(back["audio"]["beats"]),
                                   "打包": au["bundled"], "複製位元組": copied,
                                   "原檔刪除後仍可開啟": True,
                                   "音源段落可再編輯": True}

        spans = P.build_plan(times, adur, len(frames), 2, 0, True, False, log=lambda m: None)
        concat = tmp / "c.txt"
        P.write_concat(frames, spans, concat)
        out = tmp / "o.mp4"
        P.run_ffmpeg(ff, concat, wav, out, 30, 28)
        rep["steps"]["render"] = {"檔案大小": out.stat().st_size,
                                  "段數": len(spans),
                                  "總長": round(spans[-1][1], 2)}
        if out.stat().st_size < 1000:
            raise RuntimeError("輸出影片過小")
        rep["steps"]["color"] = _check_color(tmp, ff, wav)

        # 逐格合成（效果 + 文字）直接餵給 ffmpeg，以及顯示卡編碼器的檢查
        if getattr(sys, "frozen", False) and not (P._bundled_dir() / "assets" / HK.MARKER).exists():
            raise RuntimeError("打包時漏了標記檔，殘留的解壓資料夾會認不出來")
        app = QApplication.instance() or QApplication(["selftest", "-platform", "offscreen"])
        texts = OV.merged({"title": {"on": True, "text": "標題 Title"}})
        layers = OV.Layers(OW, OH)
        still = P.load_bgr(frames[0])
        gpu = E.detect(ff)
        rep["steps"]["encoders"] = {"可用": gpu.encoder.label if gpu.encoder else None,
                                    "NVENC需要驅動": gpu.driver_need}
        for enc in filter(None, (E.CPU, gpu.encoder)):
            tl = FX.Timeline(spans[:2], times, {"on": True, "flash": 30, "trans": "fade"})
            src = FX.stream(tl, 30, lambda i: still,
                            lambda f, i, t: layers.apply(f, OV.visible(texts, "", t)), (TCX, TCY))
            P.run_ffmpeg(ff, src, wav, out, 30, 24, total_seconds=tl.total, encoder=enc,
                         fade=(0.5, 0.5), size=(OW, OH))
            got = A.probe_duration(out, ff) or 0
            if abs(got - tl.total) > 0.1:
                raise RuntimeError(f"{enc.label} 輸出長度不對: {got:.2f}，應為 {tl.total:.2f}")
        rep["steps"]["effects"] = "ok"
        del app
        # 選用：驗證打包後的 YouTube 下載路徑（curl_cffi 指紋模擬）
        if yt_url:
            rep["steps"]["yt_url"] = yt_url
            ypath, ytitle, ydur = A.download_audio(yt_url, ff)
            peaks, wdur = A.waveform(ypath, ff)
            seg = A.extract(ypath, 10.0, 22.0, tmp / "yt_seg.wav", ff)
            ybpm, ytimes, ysdur = B.analyse(seg, ff)
            rep["steps"]["youtube"] = {
                "標題": ytitle, "長度": round(ydur, 1),
                "下載大小MB": round(ypath.stat().st_size / 1e6, 1),
                "波形": list(peaks.shape), "波形長度": round(wdur, 2),
                "擷取10-22s": round(A.probe_duration(seg, ff) or 0, 3),
                "片段BPM": round(float(ybpm), 1), "片段拍點數": len(ytimes)}
            if abs((A.probe_duration(seg, ff) or 0) - 12.0) > 0.05:
                raise RuntimeError("YouTube 片段擷取長度不符")

        rep["ok"] = True
    except Exception:
        rep["error"] = traceback.format_exc()
    finally:
        import shutil as _sh
        _sh.rmtree(tmp, ignore_errors=True)
    Path(report_path).write_text(json.dumps(rep, ensure_ascii=False, indent=2), encoding="utf-8")
    return 0 if rep["ok"] else 1


def main():
    if "--selftest" in sys.argv:
        i = sys.argv.index("--selftest")
        target = sys.argv[i + 1] if len(sys.argv) > i + 1 else "selftest.json"
        yt = None
        if "--yt" in sys.argv:
            j = sys.argv.index("--yt")
            yt = sys.argv[j + 1] if len(sys.argv) > j + 1 else None
        sys.exit(selftest(target, yt))
    # 雙擊 .mbproj 時，Windows 會把專案所在的資料夾當成目前目錄。那裡可能是下載來的，
    # 先記下完整路徑再離開，免得任何元件從那裡載入或執行東西
    opens = [os.path.abspath(p) for p in PR.from_argv(sys.argv[1:])]
    os.environ["NoDefaultCurrentDirectoryInExePath"] = "1"
    os.chdir(Path.home())
    app = QApplication(sys.argv)
    app.setApplicationName(APP_NAME)
    app.setWindowIcon(app_icon())
    HK.session()
    win = Main()
    win.show()
    # 等視窗畫出來再載入
    QTimer.singleShot(0, lambda: win.startup(opens))
    code = app.exec()
    HK.close_session()
    sys.exit(code)


if __name__ == "__main__":
    main()
