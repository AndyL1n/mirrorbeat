"""音樂素材庫的介面：歌曲在上層，剪好的片段在下層，可以試聽、使用、編輯、改名與刪除。"""
import html
import threading
from pathlib import Path

from PySide6.QtCore import QEvent, Qt, QThread, QTimer, QUrl, Signal
from PySide6.QtGui import QBrush, QColor, QDesktopServices
from PySide6.QtWidgets import (QAbstractItemView, QFileDialog, QGridLayout, QHeaderView, QLabel, QLineEdit,
                               QMenu, QPushButton, QTreeWidget, QTreeWidgetItem, QVBoxLayout, QWidget)

import pipeline as P
from msgbox import QMessageBox

KEY = Qt.ItemDataRole.UserRole
ACCENT = "#00a5ba"                    # 目前專案正在用的片段，深淺色介面都看得清楚


def clock(t, tenths=False):
    t = max(0.0, float(t))
    if tenths:
        t = round(t, 1)
        return f"{int(t // 60)}:{t % 60:04.1f}"
    return f"{int(round(t)) // 60}:{int(round(t)) % 60:02d}"


class AddWorker(QThread):
    """在背景把音樂檔複製進素材庫。"""
    msg = Signal(str)
    done = Signal(object, list)           # 最後一首的代號、失敗訊息

    def __init__(self, lib, files, ffmpeg):
        super().__init__()
        self.lib, self.files, self.ffmpeg = lib, files, ffmpeg
        self.stop = threading.Event()

    def run(self):
        last, bad = None, []

        def step(_):
            if self.stop.is_set():
                raise P.Cancelled()
        for i, f in enumerate(self.files, 1):
            self.msg.emit(f"加入音樂 {i} / {len(self.files)}…")
            try:
                last = self.lib.add(f, self.ffmpeg, progress=step)["id"]
            except P.Cancelled:
                break
            except Exception as e:
                bad.append(f"{Path(f).name}：{e}")
        self.done.emit(last, bad)


class MusicPanel(QWidget):
    addFiles = Signal(list)
    addUrl = Signal()
    keepCurrent = Signal()
    trim = Signal(str, str)               # 歌曲、片段（空的＝新增片段）
    use = Signal(str, str)
    remove = Signal(str, str)             # 片段是空的＝整首

    def __init__(self, lib, player):
        super().__init__()
        self.lib, self.player = lib, player
        self._current = None              # 目前專案用的 (歌曲, 片段)
        self._worker = None
        self._fill = False
        v = QVBoxLayout(self)
        v.setContentsMargins(3, 6, 3, 3)
        self.lb = QLabel("")
        self.lb.setTextFormat(Qt.TextFormat.PlainText)
        self.lb.setWordWrap(True)
        v.addWidget(self.lb)
        self.ed = QLineEdit()
        self.ed.setPlaceholderText("搜尋曲名或片段")
        self.ed.setClearButtonEnabled(True)
        self.ed.textChanged.connect(self._filter)
        v.addWidget(self.ed)

        t = self.tree = QTreeWidget()
        t.setColumnCount(2)
        t.setHeaderHidden(True)
        t.setExpandsOnDoubleClick(False)
        t.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        t.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        t.header().setStretchLastSection(False)
        t.header().setMinimumSectionSize(20)
        t.header().setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        t.header().setSectionResizeMode(1, QHeaderView.ResizeMode.ResizeToContents)
        t.setContextMenuPolicy(Qt.ContextMenuPolicy.CustomContextMenu)
        t.customContextMenuRequested.connect(self._menu)
        t.currentItemChanged.connect(lambda *_: self._sync())
        t.itemDoubleClicked.connect(lambda it, _: self._activate(it))
        t.itemChanged.connect(self._renamed)
        t.installEventFilter(self)
        v.addWidget(t, 1)

        self.b_keep = QPushButton("＋ 收藏目前專案的音樂")
        self.b_keep.setToolTip("目前專案的音樂還不在素材庫裡，把整首和用到的片段存進來")
        self.b_keep.clicked.connect(lambda: self.keepCurrent.emit())
        v.addWidget(self.b_keep)
        self.b_keep.hide()

        g = QGridLayout()
        self.b_use = QPushButton("使用這段")
        self.b_use.setStyleSheet("font-weight:bold;")
        self.b_play = QPushButton("▶ 試聽")
        self.b_new = QPushButton("新增片段…")
        self.b_edit = QPushButton("編輯片段…")
        self.b_name = QPushButton("重新命名")
        self.b_del = QPushButton("刪除…")
        b_file = QPushButton("加入音樂檔…")
        b_url = QPushButton("從 YouTube…")
        for b, tip, fn in (
                (self.b_use, "把選取的片段用在目前的專案（也可以雙擊片段）", self._use),
                (self.b_play, "試聽選取的歌曲或片段", self.toggle),
                (self.b_new, "從這首歌再剪一個片段（也可以雙擊歌名）", lambda: self._trim(True)),
                (self.b_edit, "調整這個片段的起訖點或名稱，也可以另存一份", lambda: self._trim(False)),
                (self.b_name, "修改曲名或片段名稱（F2）", self._rename),
                (self.b_del, "從素材庫刪除（Delete）", self._remove),
                (b_file, "把整首音樂存進素材庫，可以一次選很多個", self._pick),
                (b_url, "下載後整首存進素材庫，再選取片段", self.addUrl.emit)):
            b.setToolTip(tip)
            b.setMinimumWidth(10)
            b.clicked.connect(lambda _=False, f=fn: f())
        for k, b in enumerate((self.b_use, self.b_play, self.b_new, self.b_edit,
                               self.b_name, self.b_del, b_file, b_url)):
            g.addWidget(b, k // 2, k % 2)
        v.addLayout(g)
        player.changed.connect(self._sync)
        self.reload()

    # -------- 內容

    def reload(self, select=None):
        """重新讀取素材庫。select = (歌曲, 片段) 會展開並選到它；沒給就維持原本的選取。"""
        if self._editing() and select is None:
            QTimer.singleShot(500, self, self.reload)      # 正在改名，重建清單會吃掉打到一半的字
            return
        select = select or self.selected()
        shut = {self._key(it)[0] for it in self._tops() if not it.isExpanded()}
        self._fill = True
        self.tree.clear()
        tracks = self.lib.tracks()
        hit = None
        for t in tracks:
            top = self._item((t["id"], ""), t["title"], clock(t["duration"]),
                             f"{t['title']}\n長度 {clock(t['duration'])}　{len(t['clips'])} 個片段"
                             + ("\n來源：YouTube" if t["yt"] else ""))
            self.tree.addTopLevelItem(top)
            for c in sorted(t["clips"], key=lambda c: (c["start"], c["end"])):
                key = (t["id"], c["id"])
                n = c["end"] - c["start"]
                it = self._item(key, c["name"], f"{clock(c['start'])}–{clock(c['end'])}",
                                f"{c['name']}\n{clock(c['start'], True)} → {clock(c['end'], True)}"
                                f"（{n:.1f} 秒）" + (f"\n{c['bpm']:.1f} BPM" if c["bpm"] else ""))
                top.addChild(it)
                hit = it if key == select else hit
            top.setExpanded(t["id"] not in shut or bool(select and select[0] == t["id"] and select[1]))
            if select and select[0] == t["id"] and hit is None:
                hit = top
        self._fill = False
        clips = sum(len(t["clips"]) for t in tracks)
        self.lb.setText(f"{len(tracks)} 首音樂、{clips} 個片段" if tracks else
                        "還沒有音樂。匯入的音樂檔和 YouTube 音樂都會自動存到這裡，之後可以重複使用。")
        self._filter()
        if hit:
            self.tree.setCurrentItem(hit)
            self.tree.scrollToItem(hit)
        self._mark()
        self._sync()

    @staticmethod
    def _item(key, name, info, tip):
        it = QTreeWidgetItem([name, info])
        it.setData(0, KEY, key)
        it.setFlags(it.flags() | Qt.ItemFlag.ItemIsEditable)
        it.setTextAlignment(1, Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        for col in (0, 1):                # 曲名可能來自網路，提示框會解讀 HTML，要先跳脫
            it.setToolTip(col, "<div>" + html.escape(tip).replace("\n", "<br>") + "</div>")
        return it

    def _tops(self):
        return [self.tree.topLevelItem(i) for i in range(self.tree.topLevelItemCount())]

    @staticmethod
    def _key(it):
        return tuple(it.data(0, KEY)) if it else None

    def selected(self):
        return self._key(self.tree.currentItem())

    def set_current(self, clip, has_source):
        """標出目前專案正在用的片段；專案的音樂不在素材庫時，出現收藏按鈕。"""
        self._current = tuple(clip) if clip else None
        self._mark()
        self.b_keep.setVisible(bool(has_source) and not self._in_library())

    def _in_library(self):
        return bool(self._current and self.lib.clip(*self._current))

    def _mark(self):
        if self._editing():
            QTimer.singleShot(500, self, self._mark)
            return
        self._fill = True
        for top in self._tops():
            for it in [top] + [top.child(i) for i in range(top.childCount())]:
                on = bool(self._current) and self._key(it) == self._current
                f = it.font(0)
                f.setBold(on)
                it.setFont(0, f)
                for col in (0, 1):
                    it.setForeground(col, QBrush(QColor(ACCENT)) if on else QBrush())
        self._fill = False

    def _filter(self, *_):
        words = self.ed.text().lower().split()
        for top in self._tops():
            kids = [top.child(i) for i in range(top.childCount())]
            title = top.text(0).lower()
            whole = all(w in title for w in words)
            for it in kids:
                it.setHidden(not whole and not all(w in f"{title} {it.text(0).lower()}" for w in words))
            top.setHidden(not whole and all(it.isHidden() for it in kids))

    def _sync(self):
        k = self.selected()
        self.b_use.setEnabled(bool(k and k[1]))
        self.b_edit.setEnabled(bool(k and k[1]))
        for b in (self.b_new, self.b_name, self.b_del):
            b.setEnabled(bool(k))
        self.b_play.setEnabled(bool(k) or self.player.playing)
        self.b_play.setText("■ 停止試聽" if self.player.playing else "▶ 試聽")

    # -------- 操作

    def _activate(self, it):
        k = self._key(it)
        (self.use if k[1] else self.trim).emit(*k)

    def _use(self):
        k = self.selected()
        if k and k[1]:
            self.use.emit(*k)

    def _trim(self, new):
        k = self.selected()
        if k:
            self.trim.emit(k[0], "" if new else k[1])

    def _remove(self):
        k = self.selected()
        if k:
            self.remove.emit(*k)

    def _rename(self):
        it = self.tree.currentItem()
        if it:
            self.tree.setFocus()
            self.tree.editItem(it, 0)

    def _renamed(self, it, col):
        if self._fill:
            return
        if col == 0:
            try:
                self.lib.rename(*self._key(it), it.text(0))
            except Exception as e:
                QMessageBox.critical(self, "無法重新命名", str(e))
        # 編輯器還沒收起來，等這次事件處理完再重建清單
        QTimer.singleShot(0, self, self.reload)

    def toggle(self):
        """試聽或停止。"""
        if self.player.playing:
            self.player.stop()
            return
        k = self.selected()
        t = self.lib.track(k[0]) if k else None
        if not t:
            return
        try:
            f = self.lib.clip_file(*k, P.find_ffmpeg()) if k[1] else self.lib.source_path(t)
        except Exception as e:
            QMessageBox.critical(self, "無法試聽", str(e))
            return
        self.player.stop()                # 一律從頭播
        self.player.toggle(f)

    def eventFilter(self, obj, ev):
        # 改名時按 Enter，按鍵會從輸入框再傳到清單，不能當成「使用這段」
        if ev.type() == QEvent.Type.KeyPress and not self._editing():
            fn = {Qt.Key.Key_Delete: self._remove, Qt.Key.Key_F2: self._rename,
                  Qt.Key.Key_Space: self.toggle, Qt.Key.Key_Return: self._enter,
                  Qt.Key.Key_Enter: self._enter}.get(ev.key())
            if fn and not ev.modifiers() & ~Qt.KeyboardModifier.KeypadModifier:
                fn()
                return True
        return super().eventFilter(obj, ev)

    def _editing(self):
        return self.tree.state() == QAbstractItemView.State.EditingState

    def _enter(self):
        it = self.tree.currentItem()
        if it:
            self._activate(it)

    def _menu(self, pos):
        it = self.tree.itemAt(pos)
        if not it:
            return
        self.tree.setCurrentItem(it)
        m = QMenu(self)
        for b in (self.b_use, self.b_play, self.b_new, self.b_edit, self.b_name, self.b_del):
            if b.isEnabled():
                m.addAction(b.text(), b.click)
        m.addSeparator()
        m.addAction("開啟檔案所在資料夾", self._open_folder)
        m.exec(self.tree.viewport().mapToGlobal(pos))

    def _open_folder(self):
        t = self.lib.track(self.selected()[0])
        if t:
            QDesktopServices.openUrl(QUrl.fromLocalFile(str(self.lib.source_path(t).parent)))

    # -------- 加入

    def _pick(self):
        exts = " ".join("*" + e for e in sorted(P.AUDIO_EXT))
        files, _ = QFileDialog.getOpenFileNames(self, "加入音樂到素材庫", "",
                                                f"音訊與影片檔 ({exts});;所有檔案 (*)")
        if files:
            self.addFiles.emit(files)

    def add(self, files, ffmpeg):
        if self._worker and self._worker.isRunning():
            QMessageBox.information(self, "請稍候", "還在加入上一批音樂")
            return
        if not ffmpeg:
            QMessageBox.warning(self, "缺少 ffmpeg", "請用「工具 → 設定 ffmpeg 路徑」指定")
            return
        self._worker = w = AddWorker(self.lib, files, ffmpeg)
        w.msg.connect(self.lb.setText)
        w.done.connect(self._added)
        w.start()

    def _added(self, last, bad):
        self.reload((last, "") if last else None)
        if bad:
            QMessageBox.warning(self, "有些音樂沒有加入", "\n".join(bad[:10]))

    def threads(self):
        """關閉程式前要等它停下來的背景工作。"""
        if self._worker and self._worker.isRunning():
            self._worker.stop.set()
            return [self._worker]
        return []
