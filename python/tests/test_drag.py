"""
素材庫拖曳排序測試：四種檢視方式都要能拖，順序正確、照片物件不變、可以復原。
offscreen 平台的拖曳是空實作，所以這支改用 minimal 平台（有真正的拖曳迴圈）。
"""
import os, sys, tempfile, time
os.environ["QT_QPA_PLATFORM"] = "minimal"
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
from PySide6.QtCore import QPoint, QPointF, QSettings, Qt, QTimer
from PySide6.QtGui import QDrag, QDragEnterEvent, QDragMoveEvent, QDropEvent
from PySide6.QtWidgets import QApplication
import gui as G

ini = Path(tempfile.mkdtemp(prefix="mb_test_")) / "s.ini"
G.QSettings = lambda *a: QSettings(str(ini), QSettings.Format.IniFormat)
G.HK.recovery_dir = lambda: ini.parent / "recovery"      # 音樂素材庫也在它旁邊
app = QApplication([])
w = G.Main()
w.resize(1500, 900); w.show()
w.detect_all = lambda *a, **k: None

def go(sec):
    t = time.time()
    while time.time() - t < sec:
        app.processEvents(); time.sleep(0.005)

w._add([str(p) for p in sorted((ROOT/"tests"/"photos").glob("*.jpg"))])
go(0.7); w._reset_history()

def drag(a, b, frac):
    """把第 a 張拖到第 b 張上，frac 是落點在該張裡的相對位置（0 前緣 ~ 1 後緣）。"""
    lst = w.list; vp = lst.viewport()
    lst.clearSelection(); lst.setCurrentRow(a); lst.item(a).setSelected(True)
    lst.scrollToTop(); go(0.05)
    r = lst.visualItemRect(lst.item(b))
    end = (QPoint(r.left() + int(r.width() * frac), r.center().y()) if lst.isWrapping()
           else QPoint(r.center().x(), r.top() + int(r.height() * frac)))
    md = lst.mimeData([lst.item(a)])
    src = []
    def drop():
        arg = (Qt.DropAction.MoveAction, md, Qt.MouseButton.LeftButton,
               Qt.KeyboardModifier.NoModifier)
        app.sendEvent(vp, QDragEnterEvent(end, *arg))
        app.sendEvent(vp, QDragMoveEvent(end, *arg))
        e = QDropEvent(QPointF(end), *arg)
        src.append(e.source() is lst)
        app.sendEvent(vp, e)
        QDrag.cancel()
    QTimer.singleShot(50, drop)
    lst.startDrag(Qt.DropAction.MoveAction)
    go(0.05)
    assert src == [True], "拖曳沒有真的啟動"

for i, view in enumerate(G.VIEWS):
    w.cb_view.setCurrentIndex(i); go(0.1)
    for a, b, frac, want in ((0, 1, .95, 1), (0, 2, .95, 2), (3, 1, .05, 1)):
        before = w.clips()
        exp = before[:]; exp.insert(want, exp.pop(a))
        drag(a, b, frac)
        got = w.clips()
        assert len(got) == len(exp) and all(x is y for x, y in zip(got, exp)), \
            (view[1], a, b, [c.name for c in got])
        assert all(w.list.item(k).text().startswith(f"{k + 1}. ") for k in range(len(got)))
        w.undo()
        assert all(x is y for x, y in zip(w.clips(), before)), "拖曳要能復原"
    print("拖曳排序 OK:", view[1])
w._mark_clean()
print("\n全部通過")
