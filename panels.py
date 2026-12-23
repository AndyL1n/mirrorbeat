"""設定區裡的「節拍效果與音樂淡化」和「文字」兩塊。"""
from PySide6.QtCore import Signal
from PySide6.QtGui import QColor, QFont
from PySide6.QtWidgets import (
    QCheckBox, QColorDialog, QComboBox, QDoubleSpinBox, QFontComboBox, QGridLayout,
    QGroupBox, QHBoxLayout, QLabel, QLineEdit, QPushButton, QSizePolicy, QToolButton, QWidget,
)

import fx as FX
import overlay as OV

FADE = {"on": False, "in": 0.5, "out": 1.5}


def _spin(lo, hi, step, dec, suffix, tip=""):
    sp = QDoubleSpinBox()
    sp.setRange(lo, hi)
    sp.setSingleStep(step)
    sp.setDecimals(dec)
    sp.setSuffix(suffix)
    sp.setToolTip(tip)
    return sp


class EffectsBox(QGroupBox):
    """節拍動態效果與音樂淡入淡出，各有開關；關掉時參數仍然保留。"""

    changed = Signal()
    WHEN = (("beat", "每一拍"), ("cut", "換照片時"))
    TRANS = (("none", "無（直接切）"), ("fade", "淡化"), ("slide", "滑動"))

    def __init__(self):
        super().__init__("節拍效果與音樂淡化")
        g = QGridLayout(self)
        self.cb_fx = QCheckBox("節拍效果")
        self.sp_zoom = _spin(0, 30, 1, 1, " %", "踩到拍點時放大多少再縮回，以主體為中心；0 = 不縮放")
        self.sp_flash = _spin(0, 80, 5, 0, " %", "踩到拍點時的閃光強度；0 = 不閃。\n"
                              "為了避免造成光敏感觀眾不適，每秒最多閃不到 3 次")
        self.cb_when = QComboBox()
        self.cb_when.addItems([n for _, n in self.WHEN])
        self.cb_trans = QComboBox()
        self.cb_trans.addItems([n for _, n in self.TRANS])
        self.sp_len = _spin(0.03, 2, 0.05, 2, " 秒", "轉場長度；最長不超過該張照片時間的一半")
        self.cb_fade = QCheckBox("音樂淡入淡出")
        self.sp_in = _spin(0, 20, 0.5, 1, " 秒")
        self.sp_out = _spin(0, 20, 0.5, 1, " 秒")

        def row(r, items):
            for c, w in enumerate(items):
                g.addWidget(QLabel(w) if isinstance(w, str) else w, r, c)

        row(0, [self.cb_fx, "拍點放大", self.sp_zoom, "閃光", self.sp_flash, "時機", self.cb_when])
        row(1, ["", "轉場", self.cb_trans, "長度", self.sp_len])
        row(2, [self.cb_fade, "淡入", self.sp_in, "淡出", self.sp_out])
        for c in (2, 4, 6):
            g.setColumnStretch(c, 1)
        self._fx = (self.sp_zoom, self.sp_flash, self.cb_when, self.cb_trans, self.sp_len)
        self._fade = (self.sp_in, self.sp_out)
        self._loading = False
        for w in (self.cb_fx, self.cb_fade):
            w.toggled.connect(self._edited)
        for w in (self.sp_zoom, self.sp_flash, self.sp_len, self.sp_in, self.sp_out):
            w.valueChanged.connect(self._edited)
        for w in (self.cb_when, self.cb_trans):
            w.currentIndexChanged.connect(self._edited)
        self.set_value()

    def _edited(self, *_):
        for w in self._fx:
            w.setEnabled(self.cb_fx.isChecked())
        self.sp_len.setEnabled(self.cb_fx.isChecked() and self.cb_trans.currentIndex() > 0)
        for w in self._fade:
            w.setEnabled(self.cb_fade.isChecked())
        if not self._loading:
            self.changed.emit()

    def fx(self):
        return {"on": self.cb_fx.isChecked(), "zoom": self.sp_zoom.value(),
                "flash": self.sp_flash.value(), "when": self.WHEN[self.cb_when.currentIndex()][0],
                "trans": self.TRANS[self.cb_trans.currentIndex()][0],
                "trans_len": self.sp_len.value()}

    def fade(self):
        return {"on": self.cb_fade.isChecked(), "in": self.sp_in.value(), "out": self.sp_out.value()}

    def set_value(self, fx=None, fade=None):
        fx, fade = {**FX.DEFAULT, **(fx or {})}, {**FADE, **(fade or {})}
        pick = lambda table, code: next((i for i, v in enumerate(table) if v[0] == code), 0)
        self._loading = True
        self.cb_fx.setChecked(bool(fx["on"]))
        self.sp_zoom.setValue(fx["zoom"])
        self.sp_flash.setValue(fx["flash"])
        self.cb_when.setCurrentIndex(pick(self.WHEN, fx["when"]))
        self.cb_trans.setCurrentIndex(pick(self.TRANS, fx["trans"]))
        self.sp_len.setValue(fx["trans_len"])
        self.cb_fade.setChecked(bool(fade["on"]))
        self.sp_in.setValue(fade["in"])
        self.sp_out.setValue(fade["out"])
        self._edited()
        self._loading = False


class TextRow(QWidget):
    """一段文字的內容與樣式。self.st 才是真正的值，欄位只是顯示與修改它。"""

    changed = Signal()

    def __init__(self, key, title, field, hint):
        super().__init__()
        self.key, self.field = key, field          # field：內容放在哪個欄位
        self.st = dict(OV.DEFAULT[key])
        self._loading = False
        g = QGridLayout(self)
        g.setContentsMargins(0, 0, 0, 0)
        self.cb = QCheckBox(title)
        self.cb.setMinimumWidth(78)
        self.ed = QLineEdit()
        self.ed.setPlaceholderText(hint)
        top = QHBoxLayout()
        top.addWidget(self.ed, 1)
        self.sp_secs = None
        if key == "title":
            self.sp_secs = _spin(0, 600, 0.5, 1, " 秒", "從影片開頭顯示幾秒")
            self.sp_secs.setSpecialValueText("整支影片")
            top.addWidget(QLabel("顯示"))
            top.addWidget(self.sp_secs)
        g.addWidget(self.cb, 0, 0)
        g.addLayout(top, 0, 1)

        self.font_box = QFontComboBox()
        self.font_box.setToolTip("字型")
        self.font_box.setMinimumContentsLength(8)
        self.font_box.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Fixed)
        self.font_box.setMinimumWidth(110)
        self.sp_size = _spin(1, 40, 0.5, 1, " %", "文字大小，以畫面短邊的百分比計算，換解析度比例不變")
        self.b_bold = QToolButton()
        self.b_bold.setText("B")
        self.b_bold.setStyleSheet("font-weight:bold;")
        self.b_bold.setCheckable(True)
        self.b_bold.setToolTip("粗體")
        self.b_color = QPushButton()
        self.b_color.setFixedWidth(34)
        self.b_color.setToolTip("文字顏色")
        self.b_color.clicked.connect(self._pick_color)
        self.sp_x = _spin(0, 100, 1, 1, " %", "文字中心的水平位置，50% 是正中央")
        self.sp_y = _spin(0, 100, 1, 1, " %", "文字中心的垂直位置，50% 是正中央")
        row = QHBoxLayout()
        row.addWidget(self.font_box, 1)
        row.addWidget(self.sp_size)
        row.addWidget(self.b_bold)
        row.addWidget(self.b_color)
        for name, sp in (("X", self.sp_x), ("Y", self.sp_y)):
            row.addWidget(QLabel(name))
            row.addWidget(sp)
        g.addLayout(row, 1, 1)
        g.setColumnStretch(1, 1)

        self.cb.toggled.connect(lambda v: self._put("on", bool(v)))
        self.ed.textChanged.connect(lambda v: self._put(self.field, v))
        if self.sp_secs:
            self.sp_secs.valueChanged.connect(lambda v: self._put("secs", v))
        self.font_box.currentFontChanged.connect(lambda f: self._put("font", f.family()))
        self.sp_size.valueChanged.connect(lambda v: self._put("size", v))
        self.b_bold.toggled.connect(lambda v: self._put("bold", bool(v)))
        self.sp_x.valueChanged.connect(lambda v: self._put("x", v / 100))
        self.sp_y.valueChanged.connect(lambda v: self._put("y", v / 100))
        self.set_value(self.st)

    def _put(self, k, v):
        if self._loading or self.st.get(k) == v:
            return
        self.st[k] = v
        self._show()
        self.changed.emit()

    def _pick_color(self):
        c = QColorDialog.getColor(QColor(self.st["color"]), self, "文字顏色")
        if c.isValid():
            self._put("color", c.name())

    def _show(self):
        self.b_color.setStyleSheet(
            f"background:{QColor(self.st['color']).name()}; border:1px solid #888;"
            " border-radius:4px; min-height:20px;")
        for w in (self.ed, self.sp_secs, self.font_box, self.sp_size, self.b_bold,
                  self.b_color, self.sp_x, self.sp_y):
            if w is not None:
                w.setEnabled(bool(self.st["on"]))

    def set_value(self, st):
        self._loading = True
        self.st = dict(st)
        self.cb.setChecked(bool(st["on"]))
        if self.ed.text() != st[self.field]:
            self.ed.setText(st[self.field])
        if self.sp_secs:
            self.sp_secs.setValue(st["secs"])
        self.font_box.setCurrentFont(QFont(st["font"]) if st["font"] else QFont())
        self.sp_size.setValue(st["size"])
        self.b_bold.setChecked(bool(st["bold"]))
        self.sp_x.setValue(st["x"] * 100)
        self.sp_y.setValue(st["y"] * 100)
        self._loading = False
        self._show()

    def set_pos(self, x, y):
        """在預覽上拖曳時用；保留完整精度，欄位只顯示到小數一位。"""
        self.set_value({**self.st, "x": round(x, 5), "y": round(y, 5)})
        self.changed.emit()


class TextBox(QGroupBox):
    """疊加文字：片頭標題與拍攝日期。"""

    changed = Signal()

    def __init__(self):
        super().__init__("文字")
        g = QGridLayout(self)
        self.r_title = TextRow("title", "標題", "text", "要顯示的標題文字")
        self.r_date = TextRow("date", "拍攝日期", "format", "yyyy.MM.dd")
        self.r_date.ed.setToolTip("yyyy 年　MM 月　dd 日　HH 時　mm 分　ss 秒，其他文字原樣保留")
        g.addWidget(self.r_title, 0, 0)
        g.addWidget(self.r_date, 1, 0)
        self.hint = QLabel("")
        self.hint.setWordWrap(True)
        self.hint.setStyleSheet("color:#888;")
        g.addWidget(self.hint, 2, 0)
        for r in (self.r_title, self.r_date):
            r.changed.connect(self.changed)

    def value(self):
        return {"title": dict(self.r_title.st), "date": dict(self.r_date.st)}

    def set_value(self, texts=None):
        t = OV.merged(texts)
        self.r_title.set_value(t["title"])
        self.r_date.set_value(t["date"])

    def set_pos(self, key, x, y):
        {"title": self.r_title, "date": self.r_date}[key].set_pos(x, y)
