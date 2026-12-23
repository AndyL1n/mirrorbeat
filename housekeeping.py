"""
暫存與當機復原。

單一執行檔每次啟動都會解壓到系統暫存資料夾，正常結束會自己刪；被強制結束或當機時
就會留下來。這裡讓每次執行都持有一個鎖，下次啟動時把「鎖的主人已經不在」的清掉。
只碰帶有本程式標記的資料夾，不會動到其他程式的暫存。
"""
import atexit
import json
import os
import re
import shutil
import sys
import tempfile
import time
import uuid
from pathlib import Path

from PySide6.QtCore import QLockFile, QStandardPaths

import pipeline as P

MARKER = "mirrorbeat.marker"          # 打包時放進去，用來認出是自己解壓的資料夾
LOCK = "mirrorbeat.lock"
DEAD = "mirrorbeat.dead"
WORK = "mirrorbeat_work"
TRASH = "mirrorbeat_trash_"


def temp_root():
    return Path(tempfile.gettempdir())


def work_root():
    return (temp_root() if os.name == "nt" else P.private_temp()) / WORK


def recovery_dir():
    base = QStandardPaths.writableLocation(QStandardPaths.StandardLocation.GenericDataLocation)
    return Path(base) / "MirrorBeat" / "recovery"


def music_dir():
    """音樂素材庫。放在使用者資料夾而不是暫存，清快取或系統清暫存都不會動到。"""
    return recovery_dir().parent / "music"


def _lock(path):
    """取得鎖；主人還活著就回 None。行程已經不在的舊鎖，QLockFile 會自動接手。"""
    lk = QLockFile(str(path))
    lk.setStaleLockTime(0)            # 不以時間判斷過期：程式可能一開就是好幾天
    return lk if lk.tryLock(0) else None


class Session:
    """這一次執行。所有工作暫存都放在自己的資料夾，結束時整包刪掉。"""

    def __init__(self):
        self.id = f"{os.getpid()}_{uuid.uuid4().hex[:8]}"
        self.dir = work_root() / self.id
        self.dir.mkdir(parents=True, exist_ok=True)
        self._locks = [_lock(self.dir / LOCK)]
        mei = getattr(sys, "_MEIPASS", None)
        # 資料夾版不會解壓到暫存，不必上鎖
        if mei and Path(mei).name.startswith("_MEI") and (Path(mei) / "assets" / MARKER).exists():
            self._locks.append(_lock(Path(mei) / LOCK))

    def mkdtemp(self, prefix):
        self.dir.mkdir(parents=True, exist_ok=True)
        return Path(tempfile.mkdtemp(prefix=prefix, dir=self.dir))

    def note_part(self, path, add=True):
        """記住寫到一半的影片在哪；當機的話下次啟動才找得到並刪掉。"""
        f = self.dir / "parts.json"
        try:
            parts = set(json.loads(f.read_text(encoding="utf-8")))
        except (OSError, ValueError):
            parts = set()
        (parts.add if add else parts.discard)(str(path))
        try:
            f.write_text(json.dumps(sorted(parts)), encoding="utf-8")
        except OSError:
            pass

    def close(self):
        for lk in self._locks:
            if lk:
                lk.unlock()
        self._locks = []
        shutil.rmtree(self.dir, ignore_errors=True)


_session = None


def session():
    global _session
    if _session is None:
        _session = Session()
        atexit.register(close_session)
    return _session


def close_session():
    global _session
    if _session:
        _session.close()
        _session = None


# ---------------------------------------------------------------- 清理

def _size(d):
    n = 0
    for root, _, files in os.walk(d):
        for f in files:
            try:
                n += os.path.getsize(os.path.join(root, f))
            except OSError:
                pass
    return n


def _age(p):
    try:
        return time.time() - p.stat().st_mtime
    except OSError:
        return 0.0


def _real_dir(d):
    """真正的資料夾；捷徑（符號連結、junction）可能指到別處，一律不碰。"""
    link = d.is_symlink() or (sys.platform == "win32"
                              and getattr(os.lstat(d), "st_reparse_tag", 0) != 0) \
        if os.path.lexists(d) else False
    return not link and d.is_dir()


def _abandoned(d, grace):
    """資料夾的主人是否已經不在。沒有鎖檔的可能正在啟動，要放夠久才算。"""
    if (d / DEAD).exists():
        return True
    f = d / LOCK
    if not f.exists():
        return _age(d) > grace
    lk = _lock(f)
    if lk is None:
        return False
    # 放開鎖會連鎖檔一起刪掉，先留個記號，下次才知道已經確認過了
    try:
        (d / DEAD).touch()
    except OSError:
        pass
    lk.unlock()
    return True


def _legacy(d):
    """
    沒有標記檔的舊版本所解壓的資料夾：用打包進去的套件組合來認。
    舊版沒有鎖，只能看 DLL 是否正被載入，那是 Windows 才有的保護。
    """
    return (sys.platform == "win32" and (d / "PySide6").is_dir() and (d / "cv2").is_dir()
            and any(d.glob("_pillow_heif*")) and (d / "shiboken6").is_dir()
            and _age(d) > 3600)


def _remove(d):
    """
    先改名再刪。Windows 上只要裡面有檔案正在使用，改名就會失敗，
    等於多一道保險：絕不會把執行中的程式拆掉一半。
    """
    n = _size(d)
    trash = d if d.name.startswith(TRASH) else d.with_name(TRASH + uuid.uuid4().hex[:10])
    if trash != d:
        try:
            d.rename(trash)
        except OSError:
            return 0
    shutil.rmtree(trash, ignore_errors=True)
    return n if not trash.exists() else 0


def find_leftovers(root=None):
    """找出之前當機或被強制結束所留下的暫存：[(資料夾, 位元組)]。只找不刪。"""
    work = Path(root) / WORK if root else work_root()
    root = Path(root) if root else temp_root()
    own = {Path(getattr(sys, "_MEIPASS", root / "-")).resolve()}
    if _session:
        own.add(_session.dir.resolve())
    todo = []
    for d in root.glob("_MEI*"):
        if not _real_dir(d) or d.resolve() in own:
            continue
        if (d / "assets" / MARKER).exists():
            if _abandoned(d, 3600):
                todo.append(d)
        elif _legacy(d) and not _in_use(d):
            todo.append(d)
    if _real_dir(work):
        todo += [d for d in work.iterdir() if _real_dir(d) and d.resolve() not in own
                 and (d.name.startswith(TRASH) or _abandoned(d, 600))]
    # 舊版本輸出與預覽用的暫存，沒有鎖，放超過一天才算
    for pat in ("mirrorbeat_????????", "mb_prev_????????"):
        todo += [d for d in root.glob(pat) if _real_dir(d) and _age(d) > 86400]
    todo += [d for d in root.glob(TRASH + "*") if _real_dir(d)]
    return [(d, _size(d)) for d in todo]


def _in_use(d):
    """
    裡面有沒有執行中的程式（Windows）：載入中的 DLL 不能以寫入模式開啟。
    只試著開啟，不寫入也不搬動任何東西。
    """
    for f in d.iterdir():
        if f.suffix.lower() in (".dll", ".pyd"):
            try:
                with open(f, "r+b"):
                    pass
            except OSError:
                return True
    return False


def clean_leftovers(root=None):
    """刪除殘留的暫存。回傳 (清掉幾份, 位元組)。"""
    n = total = 0
    for d, _ in find_leftovers(root):
        _drop_parts(d)
        got = _remove(d)
        if got or not d.exists():
            n += 1
            total += got
    return n, total


def _drop_parts(d):
    try:
        parts = json.loads((d / "parts.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return
    for p in parts:
        # 只刪自己寫到一半的檔案（名稱含行程編號），也不碰網路路徑
        if re.search(r"\.\d+\.part\.mp4$", str(p)) and not str(p).startswith(("\\\\", "//")):
            try:
                Path(p).unlink(missing_ok=True)
            except OSError:
                pass


# ---------------------------------------------------------------- 當機復原

class Recovery:
    """定期把還沒存檔的編輯內容寫到系統資料夾；正常結束就刪掉。"""

    def __init__(self, folder=None):
        self.folder = Path(folder) if folder else recovery_dir()
        self.stem = uuid.uuid4().hex
        self._lk = None

    def _f(self, ext, stem=None):
        return self.folder / f"{stem or self.stem}{ext}"

    def save(self, write, project):
        """write(path) 負責寫出專案檔。先寫暫存再換名，寫到一半當機也不會壞掉。"""
        self.folder.mkdir(parents=True, exist_ok=True)
        if self._lk is None:
            self._lk = _lock(self._f(".lock"))
        tmp = self._f(".tmp")
        write(tmp)
        os.replace(tmp, self._f(".mbproj"))
        self._f(".json").write_text(json.dumps(
            {"project": str(project) if project else None, "time": time.time()}),
            encoding="utf-8")

    def clear(self):
        self.discard(self.stem)
        if self._lk:
            self._lk.unlock()
            self._lk = None

    def discard(self, stem):
        for ext in (".mbproj", ".json", ".tmp"):
            try:
                self._f(ext, stem).unlink(missing_ok=True)
            except OSError:
                pass

    def pending(self):
        """上次沒有正常結束而留下的，由新到舊：[(stem, 路徑, 原專案, 時間)]。"""
        out = []
        for f in self.folder.glob("*.mbproj") if self.folder.is_dir() else ():
            if f.stem == self.stem:
                continue
            lk = _lock(f.with_suffix(".lock"))
            if lk is None:
                continue                       # 另一個視窗還開著
            lk.unlock()
            try:
                meta = json.loads(f.with_suffix(".json").read_text(encoding="utf-8"))
            except (OSError, ValueError):
                meta = {}
            out.append((f.stem, f, meta.get("project"),
                        meta.get("time") or f.stat().st_mtime))
        return sorted(out, key=lambda x: -x[3])
