"""
產生 README 用的圖片與動圖：  python scripts/make_media.py [名稱 …]

照片、音樂和文字全部由程式產生，不使用任何人的素材。畫面則是真正的程式介面：
在背景開一個不顯示的視窗，用模擬的滑鼠操作它，再逐格擷取。介面改版後重跑一次就會更新。
"""
import math
import os
import random
import shutil
import subprocess
import sys
import tempfile
import time
import wave
from datetime import datetime, timedelta
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "media"
sys.path.insert(0, str(ROOT / "python"))      # 目前仍是操作前一版的視窗

import numpy as np
from PySide6.QtCore import QEvent, QPoint, QPointF, QRectF, QSettings, Qt
from PySide6.QtGui import (QBrush, QColor, QFont, QImage, QLinearGradient, QMouseEvent, QPainter,
                           QPainterPath, QPen, QPixmap, QPolygonF, QRadialGradient)
from PySide6.QtWidgets import QApplication

TMP = Path(tempfile.mkdtemp(prefix="mb_docs_"))
app = QApplication([])
import gui as G
import trimdialog as T
import housekeeping as HK

G.MusicPlayer.VOLUME = 0.0
G.QSettings = lambda *a: QSettings(str(TMP / "s.ini"), QSettings.Format.IniFormat)
HK.recovery_dir = lambda: TMP / "recovery"
G.A.cache_dir = lambda: TMP
BPM = 120.0


# ---------------------------------------------------------------- 素材

SCENES = [("#2b5876", "#f6b27a", "#33475b"), ("#4aa3df", "#d8f0ff", "#3c7a57"),
          ("#0f2027", "#5b7c99", "#16222a"), ("#ff9a76", "#ffe3b3", "#7a4b5a"),
          ("#7f7fd5", "#f3c4e0", "#4b4a7d"), ("#56ab91", "#e6f7c9", "#2f5d50"),
          ("#f7971e", "#ffe29a", "#8a4b16"), ("#355c7d", "#f67280", "#2d3250")]


def scenery(qp, W, H, colors, rng, kind):
    """幾何圖形組成的假風景：漸層天空、太陽，加上山、樓房或海浪。"""
    top, bottom, dark = map(QColor, colors)
    g = QLinearGradient(0, 0, 0, H * 0.75)
    g.setColorAt(0, top)
    g.setColorAt(1, bottom)
    qp.fillRect(QRectF(0, 0, W, H), g)
    qp.setPen(Qt.PenStyle.NoPen)
    qp.setBrush(QColor(255, 255, 255, 170))
    qp.drawEllipse(QPointF(W * rng.uniform(.15, .85), H * rng.uniform(.12, .3)), W * .07, W * .07)
    for layer in range(3):
        c = QColor(dark).lighter(170 - layer * 35)
        qp.setBrush(c)
        y0 = H * (.52 + layer * .13)
        if kind == 1:                                   # 樓房
            x = 0
            while x < W:
                bw = W * rng.uniform(.07, .14)
                bh = H * rng.uniform(.05, .24)
                qp.setBrush(c)
                qp.drawRect(QRectF(x, y0 - bh, bw + 1, H))
                qp.setBrush(QColor(255, 235, 170, 120))
                for r in range(int(bh / (H * .03))):
                    qp.drawRect(QRectF(x + bw * .25, y0 - bh + (r + .5) * H * .03, bw * .5, H * .01))
                x += bw
        else:                                           # 山或海浪
            path = QPainterPath(QPointF(0, H))
            f, p = rng.uniform(1.5, 3) * (2.5 if kind == 2 else 1), rng.uniform(0, 6)
            amp = H * (.012 if kind == 2 else .07)
            for k in range(81):
                x = k / 80
                path.lineTo(x * W, y0 + amp * (math.sin(f * 6.28 * x + p) + .4 * math.sin(f * 14 * x)))
            path.lineTo(W, H)
            qp.drawPath(path)


def photo(i):
    """一張「手持圓鏡」的示意照片。回傳 (路徑, 圓心 x, 圓心 y, 半徑)。"""
    rng = random.Random(40 + i)
    W, H = [(900, 1200), (1200, 900), (1000, 1250)][i % 3]
    r = min(W, H) * rng.uniform(.17, .30)
    cx, cy = W * rng.uniform(.36, .64), H * rng.uniform(.42, .62)
    img = QImage(W, H, QImage.Format.Format_RGB888)
    qp = QPainter(img)
    qp.setRenderHint(QPainter.RenderHint.Antialiasing)
    scenery(qp, W, H, SCENES[i], rng, i % 3)
    # 鏡子：外框、反射的另一個場景、上方高光
    qp.setPen(Qt.PenStyle.NoPen)
    qp.setBrush(QColor(0, 0, 0, 60))
    qp.drawEllipse(QPointF(cx + r * .06, cy + r * .1), r * 1.06, r * 1.06)
    qp.setBrush(QColor("#1c1c1f"))
    qp.drawEllipse(QPointF(cx, cy), r, r)
    inner = QPainterPath()
    inner.addEllipse(QPointF(cx, cy), r * .95, r * .95)
    qp.save()
    qp.setClipPath(inner)
    qp.translate(cx - r, cy - r)
    scenery(qp, 2 * r, 2 * r, SCENES[(i + 3) % 8], rng, (i + 1) % 3)
    qp.setBrush(QColor("#20242c"))                      # 簡化的人影
    qp.drawEllipse(QPointF(r, r * .95), r * .22, r * .26)
    qp.drawRoundedRect(QRectF(r * .56, r * 1.24, r * .88, r), r * .3, r * .3)
    qp.restore()
    g = QRadialGradient(QPointF(cx - r * .4, cy - r * .45), r * 1.5)
    g.setColorAt(0, QColor(255, 255, 255, 120))
    g.setColorAt(.35, QColor(255, 255, 255, 12))
    g.setColorAt(1, QColor(0, 0, 0, 90))
    qp.fillPath(inner, QBrush(g))
    qp.end()

    from PIL import Image
    arr = np.frombuffer(img.constBits(), np.uint8).reshape(H, img.bytesPerLine())[:, :W * 3]
    ex = Image.Exif()
    when = datetime(2030, 1, 1, 9, 0, 0) + timedelta(minutes=37 * i)
    ex.get_ifd(0x8769)[36867] = when.strftime("%Y:%m:%d %H:%M:%S")
    f = TMP / f"photo_{i + 1:02d}.jpg"
    Image.fromarray(arr.reshape(H, W, 3)).save(f, quality=93, exif=ex)
    return f, cx, cy, r


def song(seconds=24):
    """合成的鼓點與和弦，沒有任何版權素材。"""
    sr = 44100
    t = np.arange(int(sr * seconds)) / sr
    y = .10 * sum(np.sin(2 * np.pi * f * t) for f in (220, 277.2, 329.6)) * (.6 + .4 * np.sin(t * .8))
    for n in range(int(seconds * BPM / 60)):
        s = int(n * 60 / BPM * sr)
        L = int(.16 * sr)
        k = np.arange(L) / sr
        hit = np.sin(2 * np.pi * (60 + 90 * np.exp(-k * 40)) * k) * np.exp(-k * 22)
        y[s:s + L] += (1.0 if n % 4 == 0 else .6) * hit[:len(y[s:s + L])]
    y *= np.clip(np.minimum(t / 3, (seconds - t) / 3), .15, 1)
    f = TMP / "demo-song.wav"
    with wave.open(str(f), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(sr)
        w.writeframes((y / np.abs(y).max() * 30000).astype(np.int16).tobytes())
    return f


# ---------------------------------------------------------------- 錄製

def pump(sec=0.05):
    t = time.time()
    while True:
        app.processEvents()
        if time.time() - t >= sec:
            return
        time.sleep(.002)


class Reel:
    FPS = 12
    BAR = 44

    def __init__(self, name, window, crop=None):
        self.name, self.win, self.crop = name, window, crop
        self.dir = TMP / name
        self.dir.mkdir()
        self.n = 0
        self.cursor = None
        self.down = False
        self.text = ""
        self.over = None              # 疊在上面的對話框

    def shot(self, hold=1):
        app.processEvents()
        pix = self.win.grab()
        if self.over:
            qp = QPainter(pix)
            qp.fillRect(pix.rect(), QColor(0, 0, 0, 90))
            d = self.over.grab()
            x, y = (pix.width() - d.width()) // 2, (pix.height() - d.height()) // 2
            qp.drawPixmap(x, y, d)
            qp.setPen(QPen(QColor("#888"), 1))
            qp.drawRect(x, y, d.width() - 1, d.height() - 1)
            qp.end()
        ox = oy = 0
        if self.crop:
            pix = pix.copy(self.crop)
            ox, oy = self.crop.x(), self.crop.y()
        out = QPixmap(pix.width() // 2 * 2, (pix.height() + self.BAR) // 2 * 2)
        out.fill(QColor("#10151c"))
        qp = QPainter(out)
        qp.setRenderHint(QPainter.RenderHint.Antialiasing)
        qp.drawPixmap(0, self.BAR, pix)
        f = QFont()
        f.setPixelSize(20)
        f.setBold(True)
        qp.setFont(f)
        qp.setPen(QColor("#ffc44d"))
        qp.drawText(QRectF(16, 0, out.width() - 32, self.BAR),
                    Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft, self.text)
        if self.cursor:
            x, y = self.cursor[0] - ox, self.cursor[1] - oy + self.BAR
            if self.down:
                qp.setPen(QPen(QColor("#ffc44d"), 3))
                qp.setBrush(QColor(255, 196, 77, 70))
                qp.drawEllipse(QPointF(x, y), 15, 15)
            qp.setPen(QPen(QColor("black"), 1.2))
            qp.setBrush(QColor("white"))
            qp.drawPolygon(QPolygonF([QPointF(x + a * 1.35, y + b * 1.35) for a, b in (
                (0, 0), (0, 16), (3.8, 12.6), (6.4, 18.4), (9, 17.2), (6.4, 11.6), (11.4, 11.4))]))
        qp.end()
        for _ in range(hold):
            out.save(str(self.dir / f"{self.n:04d}.png"))
            self.n += 1

    def say(self, text, hold=8):
        self.text = text
        self.shot(hold)

    def pos(self, widget, x=None, y=None):
        """元件上的點換成視窗座標；沒給就是元件中心。"""
        p = QPoint(int(widget.width() / 2 if x is None else x),
                   int(widget.height() / 2 if y is None else y))
        base = self.over or self.win
        q = widget.mapTo(base, p)
        if self.over:
            q += QPoint((self.win.width() - base.width()) // 2, (self.win.height() - base.height()) // 2)
        return q.x(), q.y()

    def go(self, x, y, steps=7):
        x0, y0 = self.cursor or (x + 90, y + 70)
        for k in range(1, steps + 1):
            e = 1 - (1 - k / steps) ** 2
            self.cursor = (x0 + (x - x0) * e, y0 + (y - y0) * e)
            self.shot()

    def click(self, widget, act=None, x=None, y=None):
        self.go(*self.pos(widget, x, y))
        self.down = True
        self.shot(2)
        (act or widget.click)()
        self.down = False
        pump(.25)
        self.shot(4)

    def drag(self, w, points, steps=9):
        """在自繪元件上真的送出滑鼠事件。points 是元件座標。"""
        def ev(kind, x, y):
            btn = Qt.MouseButton.NoButton if kind == QEvent.Type.MouseMove else Qt.MouseButton.LeftButton
            held = Qt.MouseButton.NoButton if kind == QEvent.Type.MouseButtonRelease else Qt.MouseButton.LeftButton
            return QMouseEvent(kind, QPointF(x, y), QPointF(w.mapToGlobal(QPoint(int(x), int(y)))),
                               btn, held, Qt.KeyboardModifier.NoModifier)
        x, y = points[0]
        self.go(*self.pos(w, x, y))
        w.mousePressEvent(ev(QEvent.Type.MouseButtonPress, x, y))
        self.down = True
        self.shot(2)
        for nx, ny in points[1:]:
            for k in range(1, steps + 1):
                px, py = x + (nx - x) * k / steps, y + (ny - y) * k / steps
                w.mouseMoveEvent(ev(QEvent.Type.MouseMove, px, py))
                self.cursor = self.pos(w, px, py)
                pump(.06)
                self.shot()
            x, y = nx, ny
        w.mouseReleaseEvent(ev(QEvent.Type.MouseButtonRelease, x, y))
        self.down = False
        pump(.35)
        self.shot(5)

    def save(self, width=None, dither="bayer:bayer_scale=4"):
        OUT.mkdir(exist_ok=True)
        dst = OUT / f"{self.name}.gif"
        scale = f"scale={width}:-2:flags=lanczos," if width else ""
        subprocess.run([G.P.find_ffmpeg(), "-y", "-v", "error", "-framerate", str(self.FPS),
                        "-i", str(self.dir / "%04d.png"), "-vf",
                        f"{scale}split[a][b];[a]palettegen=max_colors=160:stats_mode=diff[p];"
                        f"[b][p]paletteuse=dither={dither}:diff_mode=rectangle",
                        str(dst)], check=True)
        print(f"{dst.name}  {self.n} 格  {dst.stat().st_size / 1e6:.2f} MB")


def tidy(w):
    """狀態列與紀錄會出現本機路徑，不能錄進文件裡。"""
    w.statusBar().clearMessage()
    w.log.clear()


def window(filled=True, music=True):
    w = G.Main()
    w.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
    w._refresh_status = lambda: None
    w.say = lambda *_: None
    w.resize(1000, 780)
    w.detect_all = lambda only=None: None
    w.show()
    pump(.2)
    w.show_library(True)
    w.split.setSizes([290, 710])
    if filled:
        w._add([str(p[0]) for p in PHOTOS])
        for c, (_, cx, cy, r) in zip(w.clips(), PHOTOS):
            c.cx, c.cy, c.r, c.conf = cx, cy, r, 1.0
        w._renumber()
        w.sp_w.setValue(720); w.sp_h.setValue(1280)
        w.center_target(.62)
        w.list.setCurrentRow(0)
    if music:
        w.audio, w.bpm, w.audio_dur = str(SONG), BPM, 16.0
        w.beat_times = np.arange(33) * 60 / BPM
        w.lb_audio.setText("demo-song.wav  [4.00s → 20.00s]")
        w.lb_beat.setText(f"<b>{BPM:.1f} BPM</b>　拍點 33 個　長度 16.0 秒")
        w._sync_music(); w._update_plan_hint()
    tidy(w)
    pump(.6)
    return w


def close(w):
    w._mark_clean()
    w.close()
    w.deleteLater()
    pump(.1)


def show_box(w, box):
    """把設定區捲到指定的區塊。"""
    w.page.verticalScrollBar().setValue(max(0, box.y() - 6))
    pump(.15)


# ---------------------------------------------------------------- 各段動圖

def add_photos():
    w = window(filled=False, music=False)
    reel = Reel("01-add-photos", w)
    reel.say("① 按「加入照片…」，或直接把照片拖進視窗", 10)
    b = next(x for x in w.left.findChildren(G.QPushButton) if x.text().startswith("加入照片"))
    reel.click(b, lambda: None)
    w._add([str(p[0]) for p in PHOTOS])
    w.sp_w.setValue(720); w.sp_h.setValue(1280); w.center_target(.62)
    w.list.setCurrentRow(0); tidy(w)
    reel.text = "② 自動依拍攝時間排序，並找出每張的圓形主體"
    for k, (c, (_, cx, cy, r)) in enumerate(zip(w.clips(), PHOTOS)):
        c.cx, c.cy, c.r, c.conf = cx, cy, r, .3 if k == 5 else 1.0
        w._renumber()
        if k == 0:
            w._draw_preview()
        pump(.12)
        reel.shot(3)
    pump(.4)
    reel.say("③ 信心偏低的會標 ⚠，按「下一張」（F3）直接跳過去檢查", 10)
    reel.click(w.b_next_bad)
    reel.shot(6)
    reel.click(w.b_ok)
    reel.say("③ 確認沒問題就按「✓ 沒問題」（F4）", 14)
    reel.save(); close(w)


def align():
    w = window()
    reel = Reel("02-align", w, None)
    c = w.clips()[0]
    s, o = w.src_view, w.out_view
    c.cx += c.r * .5; c.cy -= c.r * .35; c.r *= .8
    w._cur_img_key = None; w._draw_preview(); pump(.5)
    reel.say("① 左側紅圈是主體位置：圈內拖曳移動，拖圓周或滾輪縮放", 10)
    _, k = s._rect()
    _, cx, cy, r = PHOTOS[0]
    sc = s.img_w / c.size[0]
    x, y = s._to_widget(c.cx * sc, c.cy * sc)
    tx, ty = s._to_widget(cx * sc, cy * sc)
    reel.drag(s, [(x, y), (tx, ty)])
    e = s._to_widget(s.cx + s.r, s.cy)
    reel.drag(s, [e, (e[0] + (r - c.r) * sc * k, e[1])], 6)
    reel.say("② 右側青色圈決定成品裡主體的位置，每一張都會對齊到這裡", 10)
    a = o._to_widget(o.tcx, o.tcy)
    b = o._to_widget(o.out_w * .62, o.out_h * .66)
    reel.drag(o, [a, b])
    reel.text = "③ 靠近畫面中線會自動吸住（按住 Alt 不吸）"
    m = o._to_widget(o.out_w * .5 + 8, o.out_h * .5 + 10)
    reel.drag(o, [b, (m[0], b[1]), m], 7)
    reel.text = "④ 換到任何一張，主體都在同樣的位置、同樣的大小"
    for i in (1, 2, 3, 4):
        w.list.setCurrentRow(i); pump(.5); reel.shot(8)
    reel.save(); close(w)


def music():
    w = window(music=False)
    d = T.AudioTrimDialog(w, w.ffmpeg, source=str(SONG), need_n=8, need_step=1.0,
                          need_label="120.0 BPM × 2 拍")
    d.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
    d.setFixedSize(960, 440)              # 提示文字變長時視窗會自己變寬，錄影要固定大小
    d.show()
    t = time.time()
    while not d.wave.duration and time.time() - t < 20:
        pump(.05)
    pump(.3)
    reel = Reel("03-music", d)
    v = d.wave
    X = lambda sec: sec / v.duration * v.width()
    y = v.height() * .5
    reel.say("① 匯入音樂後，在波形上拖曳選出要用的片段", 10)
    reel.drag(v, [(X(3), y), (X(9), y)])
    reel.text = "② 拖曳選取區可以整段平移"
    reel.drag(v, [(X(6), y), (X(10), y)])
    reel.text = "③ 勾選「固定長度」，就剛好放得下所有照片"
    reel.click(d.cb_lock)
    reel.shot(14)
    reel.save()
    d.reject(); close(w)


def library():
    w = window(music=False)
    ff = w.ffmpeg
    raw = SONG.read_bytes()
    ids = {}
    for k, (title, clips) in enumerate((("Morning Drive", [("前奏", 0, 6)]), ("Night Lights", [("副歌", 8, 20)]),
                                        ("City Walk", [("開場", 0, 8), ("副歌", 4, 20)]))):
        f = TMP / f"{title}.wav"
        f.write_bytes(raw[:-2] + bytes([k, 0]))         # 內容要不同，素材庫才不會當成同一首
        tr = w.lib.add(f, ff)
        ids[title] = tr["id"]
        for name, a, b in clips:
            c = w.lib.save_clip(tr["id"], a, b, G.A.extract(f, a, b, TMP / "clip.wav", ff), name)
            w.lib.set_analysis(tr["id"], c["id"], (a, b), BPM, 0, np.arange(int((b - a) * 2) + 1) * .5, b - a)
    box = w.musicbox
    box.reload()
    w.page.verticalScrollBar().setValue(70)
    pump(.3)

    def row(top, i=None):
        it = next(x for x in box._tops() if x.text(0) == top)
        it = it if i is None else it.child(i)
        r = box.tree.visualItemRect(it)
        return it, r.x() + 50, r.center().y()
    reel = Reel("07-library", w)
    reel.say("① 匯入過的音樂都會存在「音樂」分頁，底下是剪好的片段", 8)
    bar = w.tabs.tabBar()
    r = bar.tabRect(1).center()
    reel.click(bar, lambda: w.tabs.setCurrentIndex(1), r.x(), r.y())
    reel.shot(10)
    reel.text = "② 雙擊片段就用在目前的專案，拍點不必重新分析"
    it, x, y = row("City Walk", 1)
    reel.click(box.tree.viewport(), lambda: (box.tree.setCurrentItem(it), box._activate(it), tidy(w)), x, y)
    reel.shot(14)
    reel.text = "③ 同一首歌可以再剪很多個片段"
    it, x, y = row("Night Lights")
    reel.click(box.tree.viewport(), lambda: box.tree.setCurrentItem(it), x, y)
    reel.click(box.b_new, lambda: None)
    tr = w.lib.track(ids["Night Lights"])
    d = T.AudioTrimDialog(w, ff, source=str(w.lib.source_path(tr)), title=tr["title"], lib=w.lib)
    d.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen)
    d.setFixedSize(900, 420)
    d.show()
    while not d.wave.duration:
        pump(.05)
    pump(.3)
    reel.over = d
    v = d.wave
    X = lambda sec: sec / v.duration * v.width()
    reel.drag(v, [(X(1), v.height() * .5), (X(7), v.height() * .5)], 7)
    d.ed_name.setText("安靜的段落")
    reel.shot(6)
    reel.click(d.b_store, lambda: None)
    d._finish(False)
    reel.over = None
    box.reload((tr["id"], d.saved["id"]))
    reel.text = "④ 之後隨時可以試聽、編輯、改名或刪除"
    reel.shot(18)
    reel.save(); close(w)


def live():
    w = window()
    w.fxbox.set_value({"on": True, "zoom": 8, "trans": "slide", "trans_len": .25})
    w.textbox.set_value({"title": {"on": True, "text": "CITY WALK", "size": 12.0, "secs": 0.0, "y": .14,
                                   "color": "#ffd166"}})
    w.cb_fit.setChecked(False); w.sp_bpi.setValue(2)
    w.page.verticalScrollBar().setValue(70)
    pump(.4)
    reel = Reel("04-live-preview", w)
    reel.say("① 按「▶ 播放」，右側會跟著音樂即時換照片", 8)
    clock = {"t": 0.0, "on": False}
    cls = type(w.music)
    keep = cls.playing, cls.position
    cls.playing = property(lambda s: clock["on"])
    cls.position = lambda s: clock["t"]

    def play():
        clock["on"] = True
        w.music.path = str(w.audio)
        w.music.changed.emit()
    reel.click(w.b_play, play)
    reel.text = "② 拍點放大、轉場、文字都看得到，不必先輸出影片"
    for k in range(int(7.0 * reel.FPS)):
        clock["t"] = k / reel.FPS
        for _ in range(60):
            w._live_last = None
            w._tick_beat()
            if not w.live._busy:
                break
            pump(.02)
        w._tick_beat()
        reel.shot()
    reel.text = "③ 在畫面上點一下就暫停，並選到那張照片"

    def pause():
        clock["on"] = False
        w.music.changed.emit()
    reel.click(w.out_view, pause)
    reel.shot(14)
    cls.playing, cls.position = keep
    w.music.path = None
    reel.save(); close(w)


def text():
    w = window()
    show_box(w, w.textbox)
    pump(.3)
    reel = Reel("05-text", w)
    t = w.textbox.r_title
    reel.say("① 開啟「標題」並輸入文字", 6)
    reel.click(t.cb)
    for k in range(1, len("CITY WALK") + 1):
        t.ed.setText("CITY WALK"[:k]); reel.shot(1)
    reel.shot(4)
    reel.text = "② 直接在預覽上拖曳位置，靠近中線會吸住"
    o = w.out_view
    p = lambda fx, fy: o._to_widget(fx * o.out_w, fy * o.out_h)
    reel.drag(o, [p(t.st["x"], t.st["y"]), p(.38, .30), p(.505, .13)], 8)
    reel.text = "③ 字型、大小、顏色都可以調整"
    for v in (9, 10, 11, 12, 13):
        t.sp_size.setValue(v); pump(.05); reel.shot(2)
    t._put("color", "#ffd166"); reel.shot(8)
    reel.text = "④ 拍攝日期會自動從照片帶入"
    reel.click(w.textbox.r_date.cb)
    w.textbox.r_date.sp_size.setValue(8)
    for i in (1, 2, 3):
        w.list.setCurrentRow(i); pump(.45); reel.shot(8)
    reel.save(); close(w)


def export():
    w = window()
    w.sp_w.setValue(1080); w.sp_h.setValue(1920)
    show_box(w, w.fxbox)
    w.page.verticalScrollBar().setValue(max(0, w.fxbox.y() - 190))
    pump(.3)
    reel = Reel("06-export", w)
    reel.say("① 可選「快速輸出」或「使用顯示卡編碼」", 8)
    reel.click(w.cb_fast)
    reel.text = "② 按「產生影片…」，選好存檔位置就開始"
    reel.click(w.b_render, lambda: None)
    done = []
    w._render_done = lambda p: done.append(p)
    w._render_failed = lambda m: done.append(m)
    show = G.ProgressDialog.open
    G.ProgressDialog.open = lambda s: (s.setAttribute(Qt.WidgetAttribute.WA_DontShowOnScreen), s.show())[1]
    clips, spans = w._prepare()
    w._start_render(clips, spans, preview=False, out=str(TMP / "my-video.mp4"))
    dlg = w._progress
    reel.over = dlg
    reel.cursor = None
    last = -1
    while not done:
        pump(.04)
        if w._progress and dlg.bar.value() - last >= 25:
            last = dlg.bar.value()
            reel.shot(1)
    G.ProgressDialog.open = show
    assert str(done[0]).endswith(".mp4"), done
    reel.over = None
    reel.say("③ 完成！取消或失敗都不會動到原本的檔案", 16)
    reel.save(); close(w)


def result():
    """成品示意：真的輸出一支影片，再轉成小動圖。"""
    w = window()
    w.fxbox.set_value({"on": True, "zoom": 7, "trans": "fade", "trans_len": .15})
    w.textbox.set_value({"title": {"on": True, "text": "CITY WALK", "size": 12.0, "secs": 0.0, "y": .12,
                                   "color": "#ffd166"}})
    w.cb_fit.setChecked(False); w.sp_bpi.setValue(1)
    done = []
    w._render_done = lambda p: done.append(p)
    w._render_failed = lambda m: done.append(m)
    G.ProgressDialog.open = lambda s: None
    clips, spans = w._prepare()
    w._start_render(clips, spans, preview=False, out=str(TMP / "result.mp4"))
    while not done:
        pump(.05)
    assert str(done[0]).endswith(".mp4"), done
    dst = OUT / "result.gif"
    subprocess.run([w.ffmpeg, "-y", "-v", "error", "-i", str(TMP / "result.mp4"), "-vf",
                    "fps=15,scale=270:-2:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];"
                    "[b][p]paletteuse=dither=bayer:bayer_scale=4", str(dst)], check=True)
    print(f"{dst.name}  {dst.stat().st_size / 1e6:.2f} MB")
    close(w)


def overview():
    w = window()
    w.textbox.set_value({"title": {"on": True, "text": "CITY WALK", "size": 11.0, "y": .17}})
    w._update_texts()
    w.resize(1180, 820); pump(.8)
    w.grab().save(str(OUT / "overview.png"))
    print("overview.png")
    close(w)


JOBS = [overview, result, add_photos, align, music, library, live, text, export]

if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    PHOTOS = [photo(i) for i in range(8)]
    SONG = song()
    pick = sys.argv[1:]
    try:
        for job in JOBS:
            if not pick or job.__name__ in pick:
                job()
    finally:
        HK.close_session()
        shutil.rmtree(TMP, ignore_errors=True)
