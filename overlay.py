"""
疊加文字：片頭標題與拍攝日期。

大小以畫面短邊的百分比、位置以畫面比例儲存，換解析度時構圖不變。
編輯預覽、即時預覽和輸出都走 paint()，看到的就是輸出的樣子。
"""
import re
import threading

import numpy as np
from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QFont, QFontMetricsF, QImage, QPainter, QPainterPath, QPen

_TOKENS = {"yyyy": "%Y", "yy": "%y", "MM": "%m", "dd": "%d",
           "HH": "%H", "mm": "%M", "ss": "%S"}
# 一整串都是代碼、前後不接其他英文字母才算數，所以 summer 裡的 mm 不會被換掉
_TOKEN_RUN = re.compile(r"(?<![A-Za-z])(?:yyyy|yy|MM|dd|HH|mm|ss)+(?![A-Za-z])")


def format_time(template, when):
    """把 yyyy、MM、dd、HH、mm、ss 換成 when 的值，其他文字原樣保留。"""
    return _TOKEN_RUN.sub(
        lambda m: re.sub("yyyy|yy|MM|dd|HH|mm|ss",
                         lambda t: when.strftime(_TOKENS[t.group()]), m.group()), template)


BASE = {"on": False, "font": "", "size": 6.0, "color": "#ffffff", "bold": True, "x": 0.5}
DEFAULT = {
    "title": {**BASE, "text": "", "secs": 3.0, "size": 8.0, "y": 0.16},
    "date": {**BASE, "format": "yyyy.MM.dd", "size": 4.0, "y": 0.93},
}


def merged(texts):
    """補齊缺少的欄位（舊專案、或之後新增的參數）。"""
    return {k: {**v, **((texts or {}).get(k) or {})} for k, v in DEFAULT.items()}


def visible(texts, date_text, t):
    """時間 t 要畫的文字：[(代號, 內容, 樣式)]。t=None 表示編輯中，標題一律顯示。"""
    out = []
    ti = texts["title"]
    if ti["on"] and ti["text"].strip() and (t is None or not ti["secs"] or t < ti["secs"]):
        out.append(("title", ti["text"].strip(), ti))
    if texts["date"]["on"] and date_text:
        out.append(("date", date_text, texts["date"]))
    return out


def _font(style, short):
    f = QFont(style["font"]) if style["font"] else QFont()
    f.setPixelSize(max(4, int(round(short * style["size"] / 100))))
    f.setBold(bool(style["bold"]))
    return f


def bounds(text, style, W, H):
    """文字方塊（畫面像素），以 (x, y) 為中心。"""
    fm = QFontMetricsF(_font(style, min(W, H)))
    lines = text.splitlines() or [""]
    w = max(fm.horizontalAdvance(s) for s in lines)
    h = fm.lineSpacing() * len(lines)
    return QRectF(style["x"] * W - w / 2, style["y"] * H - h / 2, w, h)


def paint(qp, items, W, H):
    """
    在 W×H 的座標系上畫出 items。白字配深色描邊，亮暗背景都看得清楚。
    要畫小一點就先 qp.scale()：一律以輸出尺寸排版，預覽和成品的換行、字寬才會相同。
    """
    qp.setRenderHint(QPainter.RenderHint.Antialiasing)
    for _, text, style in items:
        f = _font(style, min(W, H))
        fm = QFontMetricsF(f)
        box = bounds(text, style, W, H)
        path = QPainterPath()
        path.setFillRule(Qt.FillRule.WindingFill)
        for n, line in enumerate(text.splitlines()):
            x = box.center().x() - fm.horizontalAdvance(line) / 2
            path.addText(QPointF(x, box.top() + fm.lineSpacing() * n + fm.ascent()), f, line)
        color = QColor(style["color"])
        edge = QColor(0, 0, 0, 150) if color.lightnessF() > 0.35 else QColor(255, 255, 255, 170)
        qp.setBrush(Qt.BrushStyle.NoBrush)
        qp.setPen(QPen(edge, max(1.0, f.pixelSize() * 0.11), Qt.PenStyle.SolidLine,
                       Qt.PenCapStyle.RoundCap, Qt.PenJoinStyle.RoundJoin))
        qp.drawPath(path)
        qp.fillPath(path, color)


class Layers:
    """
    把文字疊到 BGR 畫格上。同樣的文字只畫一次，之後每格只做混色；
    可以從多條執行緒呼叫。W、H 是輸出尺寸，畫格可以是等比縮小的（即時預覽）。
    """

    def __init__(self, W, H):
        self.W, self.H = W, H
        self._lock = threading.Lock()
        self._cache = {}

    def _render(self, items, w, h):
        img = QImage(w, h, QImage.Format.Format_ARGB32_Premultiplied)
        img.fill(0)
        qp = QPainter(img)
        qp.scale(w / self.W, h / self.H)
        paint(qp, items, self.W, self.H)
        qp.end()
        a = np.frombuffer(img.constBits(), np.uint8).reshape(h, img.bytesPerLine() // 4, 4)[:, :w]
        ys, xs = np.nonzero(a[:, :, 3])
        if not len(ys):
            return None
        y0, y1, x0, x1 = ys.min(), ys.max() + 1, xs.min(), xs.max() + 1
        a = a[y0:y1, x0:x1].astype(np.uint16)
        return y0, y1, x0, x1, a[:, :, :3].copy(), 255 - a[:, :, 3:4]

    def apply(self, frame, items):
        """回傳疊好文字的新畫格；沒有文字就回傳原本那格。"""
        if not items:
            return frame
        h, w = frame.shape[:2]
        key = (w, h, repr(items))
        with self._lock:
            if key not in self._cache:
                if len(self._cache) > 32:
                    self._cache.clear()
                self._cache[key] = self._render(items, w, h)
            lay = self._cache[key]
        if lay is None:
            return frame
        y0, y1, x0, x1, src, keep = lay
        out = frame.copy()
        roi = out[y0:y1, x0:x1]
        roi[:] = np.minimum(255, src + (roi * keep + 127) // 255)
        return out
