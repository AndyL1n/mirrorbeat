"""
音樂素材庫：每首歌保存完整的原始檔，底下可以有很多個剪好的片段，跨專案重複使用。

    <素材庫>/<歌曲代號>/track.json      曲名、來源、各片段的起訖點與分析好的拍點
                      /source.mp3      原始檔，不轉檔
                      /clip_xxxx.wav   剪好的片段；不見了可以從原始檔重新剪出來

每首歌各有自己的 track.json：一個檔案壞掉只影響那一首，不會整個素材庫都打不開。
這裡不含介面，介面在 musicpanel.py。
"""
import hashlib
import json
import os
import re
import shutil
import subprocess
import time
import uuid
from contextlib import contextmanager
from pathlib import Path

from PySide6.QtCore import QLockFile

import audiolib as A
import housekeeping as HK
import pipeline as P
import project as PR

VERSION = 1
INDEX = "track.json"
VIDEO_EXT = {".mp4", ".mov", ".mkv", ".webm", ".avi"}      # 只留聲音，不把整支影片搬進來
_ID = re.compile(r"(f|yt)_[0-9a-f]{24}")
_CLIP_ID = re.compile(r"[0-9a-f]{8}")
_SOURCE = re.compile(r"source\.\w{1,5}")
_CLIP = re.compile(r"clip_[0-9a-f]{8}\.wav")


def _tid(kind, digest):
    return f"{kind}_{digest[:24]}"


def _clean_clip(e):
    a, b = (PR._num(e.get(k), 0, 86400, None) for k in ("start", "end"))
    if not _CLIP_ID.fullmatch(PR._str(e.get("id"), 20)) or a is None or b is None or b <= a:
        return None
    f = PR._str(e.get("file"), 40)
    au = PR._clean_audio(e)
    return {"id": e["id"], "name": PR._str(e.get("name"), 200) or "片段", "start": a, "end": b,
            "file": f if _CLIP.fullmatch(f) else "", "added": PR._num(e.get("added"), 0, 1e12, 0),
            **{k: au[k] for k in ("bpm", "bpm_hint", "beats", "duration")}}


class MusicLibrary:
    def __init__(self, root):
        self.root = Path(root)

    # -------- 讀寫

    def _dir(self, tid):
        if not _ID.fullmatch(tid):
            raise ValueError("素材庫的歌曲代號不正確")
        return self.root / tid

    def _read(self, tid):
        """讀出一首；檔案壞掉、來源檔不見或由更新的版本寫成就回 None。"""
        d = self._dir(tid)
        try:
            if (d / INDEX).stat().st_size > PR.MAX_SIZE:
                return None
            t = json.loads((d / INDEX).read_text(encoding="utf-8"))
        except (OSError, ValueError, RecursionError):
            return None
        if not isinstance(t, dict) or PR._int(t.get("version"), 0, 10**9, 0) > VERSION:
            return None
        f = PR._str(t.get("file"), 40)
        if not _SOURCE.fullmatch(f) or not (d / f).is_file():
            return None
        clips = t.get("clips") if isinstance(t.get("clips"), list) else []
        return {"id": tid, "title": PR._str(t.get("title"), 300) or "未命名", "file": f,
                "yt": PR._str(t.get("yt"), 20), "added": PR._num(t.get("added"), 0, 1e12, 0),
                "duration": PR._num(t.get("duration"), 0, 86400, 0.0),
                "clips": [c for c in (_clean_clip(e) for e in clips if isinstance(e, dict)) if c]}

    def _write(self, t):
        d = self._dir(t["id"])
        tmp = d / (INDEX + ".tmp")
        try:
            tmp.write_text(json.dumps({"version": VERSION, **t}, ensure_ascii=False, indent=1),
                           encoding="utf-8")
            os.replace(tmp, d / INDEX)
        finally:
            tmp.unlink(missing_ok=True)

    @contextmanager
    def _locked(self):
        """同時開兩個程式時，避免互相蓋掉對方剛存的片段。"""
        self.root.mkdir(parents=True, exist_ok=True)
        lk = QLockFile(str(self.root / "library.lock"))
        if not lk.tryLock(5000):
            raise RuntimeError("音樂素材庫正由另一個視窗使用，請稍後再試")
        try:
            yield
        finally:
            lk.unlock()

    @contextmanager
    def _edit(self, tid):
        with self._locked():
            t = self._read(tid)
            if t is None:
                raise RuntimeError("這首歌已經不在素材庫裡")
            yield t
            self._write(t)

    # -------- 查詢

    def tracks(self):
        """全部歌曲，新加入的在前面。"""
        try:
            ids = [d.name for d in self.root.iterdir() if _ID.fullmatch(d.name)]
        except OSError:
            return []
        return sorted(filter(None, map(self._read, ids)), key=lambda t: -t["added"])

    def track(self, tid):
        return self._read(tid)

    def clip(self, tid, cid):
        t = self._read(tid)
        return next((c for c in t["clips"] if c["id"] == cid), None) if t else None

    def source_path(self, t):
        return self._dir(t["id"]) / t["file"]

    def find_youtube(self, vid):
        return self._read(_tid("yt", hashlib.sha256(vid.encode()).hexdigest())) if vid else None

    def owner(self, path):
        """path 是素材庫裡哪一首的檔案；不是就回 None。"""
        try:
            rel = Path(path).resolve().relative_to(self.root.resolve())
        except (ValueError, OSError):
            return None
        return rel.parts[0] if len(rel.parts) == 2 and _ID.fullmatch(rel.parts[0]) else None

    def stats(self):
        """回傳 (歌曲數, 片段數, 位元組)。"""
        ts = self.tracks()
        return len(ts), sum(len(t["clips"]) for t in ts), sum(HK._size(self._dir(t["id"])) for t in ts)

    # -------- 歌曲

    def add(self, path, ffmpeg, title=None, yt=None, progress=None):
        """
        把完整的音樂檔複製進素材庫，回傳歌曲。同一首（內容相同或同一支 YouTube 影片）
        只留一份，已經有了就直接回傳原本那首。progress 可以丟出 P.Cancelled 來中止。
        """
        path, step = Path(path), progress or (lambda _: None)
        if path.suffix.lower() not in P.AUDIO_EXT:
            raise ValueError(f"不支援的音樂格式：{path.name}")
        own = self.owner(path)
        if own and self._read(own):
            return self._read(own)
        if yt:
            tid = _tid("yt", hashlib.sha256(yt.encode()).hexdigest())
        else:
            h = hashlib.sha256()
            with open(path, "rb") as f:
                while block := f.read(1 << 20):
                    h.update(block)
                    step("讀取音樂檔…")
            tid = _tid("f", h.hexdigest())
        if self._read(tid):
            return self._read(tid)

        step("加入音樂素材庫…")
        d = self._dir(tid)
        video = path.suffix.lower() in VIDEO_EXT
        name = "source" + (".mka" if video else path.suffix.lower())
        tmp = d / f"source.{uuid.uuid4().hex[:5]}.tmp"
        d.mkdir(parents=True, exist_ok=True)
        try:
            # 複製大檔案時不佔著鎖，介面才能同時存別首歌的片段
            if video:
                self._audio_only(path, tmp, ffmpeg)
            else:
                with open(path, "rb") as src, open(tmp, "wb") as dst:
                    while block := src.read(1 << 20):
                        dst.write(block)
                        step("加入音樂素材庫…")
            dur = A.probe_duration(tmp, ffmpeg) or A.waveform(tmp, ffmpeg)[1]
            with self._locked():
                if self._read(tid):               # 另一個視窗剛好先加好了
                    tmp.unlink()
                    return self._read(tid)
                os.replace(tmp, d / name)
                t = {"id": tid, "title": (title or path.stem)[:300], "file": name, "yt": yt or "",
                     "added": time.time(), "duration": dur, "clips": []}
                self._write(t)
        except BaseException:
            tmp.unlink(missing_ok=True)
            try:
                d.rmdir()                         # 還是空的才刪得掉
            except OSError:
                pass
            raise
        return t

    @staticmethod
    def _audio_only(src, dst, ffmpeg):
        """影片只取出音軌，原樣搬過來不重新壓縮。"""
        r = subprocess.run([str(ffmpeg), "-y", "-v", "error", *P.ff_input(src), "-map", "0:a:0", "-vn",
                            "-c:a", "copy", "-f", "matroska", str(dst)], stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, **P._no_window())
        if r.returncode:
            raise RuntimeError("這支影片沒有可用的聲音：" + r.stderr.decode("utf-8", "replace").strip()[-300:])

    def rename(self, tid, cid, name):
        name = " ".join(name.split())[:200]
        if not name:
            return
        with self._edit(tid) as t:
            for x in ([t] if not cid else [c for c in t["clips"] if c["id"] == cid]):
                x["name" if cid else "title"] = name

    @staticmethod
    def _wipe(d):
        """刪掉一首的資料夾。只刪自己命名的檔案，也不跟著連結跑到別處。"""
        if not HK._real_dir(d):
            return
        mine = [f for f in d.iterdir() if f.name in (INDEX, INDEX + ".tmp") or _SOURCE.fullmatch(f.name)
                or _CLIP.fullmatch(f.name) or re.fullmatch(r"source\.\w+\.tmp", f.name)]
        # 索引最後才刪：原始檔正被播放而刪不掉時，這首歌還完整留在素材庫
        for f in sorted(mine, key=lambda f: (f.name == INDEX, not f.name.startswith("source"))):
            f.unlink()
        try:
            d.rmdir()
        except OSError:
            pass                              # 裡面有使用者自己放的東西

    def remove(self, tid):
        """刪掉整首歌，包含所有片段。"""
        with self._locked():
            d = self._dir(tid)
            if d.exists():
                self._wipe(d)

    # -------- 片段

    def save_clip(self, tid, start, end, wav, name="", replace=None):
        """
        存一個片段；replace 是要覆蓋的片段代號。起訖點一樣的已經有了就不重複存。
        wav 是剪好的檔案，複製一份進素材庫。
        """
        start, end = round(float(start), 3), round(float(end), 3)
        name = " ".join((name or "").split())[:200]
        with self._edit(tid) as t:
            same = next((c for c in t["clips"] if abs(c["start"] - start) < .005
                         and abs(c["end"] - end) < .005), None)
            if replace is None and same:
                same["name"] = name or same["name"]
                return same
            d = self._dir(tid)
            f = f"clip_{uuid.uuid4().hex[:8]}.wav"
            shutil.copyfile(wav, d / f)
            old = next((c for c in t["clips"] if c["id"] == replace), None)
            if old is None:
                used = {c["name"] for c in t["clips"]}
                n = next(i for i in range(1, 10**6) if f"片段 {i}" not in used)
                old = {"id": uuid.uuid4().hex[:8], "name": f"片段 {n}", "added": time.time(), "file": ""}
                t["clips"].append(old)
            gone, moved = old["file"], (old.get("start"), old.get("end")) != (start, end)
            old.update(name=name or old["name"], start=start, end=end, file=f)
            if moved:                         # 段落變了，原本的拍點就不能用了
                old.update(bpm=None, bpm_hint=0.0, beats=[], duration=0.0)
            self._drop(d, gone)
            return old

    @staticmethod
    def _drop(d, name):
        if name and _CLIP.fullmatch(name):
            try:
                (d / name).unlink(missing_ok=True)
            except OSError:
                pass

    def remove_clip(self, tid, cid):
        with self._edit(tid) as t:
            for c in [c for c in t["clips"] if c["id"] == cid]:
                t["clips"].remove(c)
                self._drop(self._dir(tid), c["file"])

    def clip_file(self, tid, cid, ffmpeg):
        """片段的音訊檔；不見了就從原始檔重新剪一份。"""
        t = self._read(tid)
        c = self.clip(tid, cid)
        if not c:
            raise RuntimeError("這個片段已經不在素材庫裡")
        d = self._dir(tid)
        if c["file"] and (d / c["file"]).is_file():
            return d / c["file"]
        f = f"clip_{uuid.uuid4().hex[:8]}.wav"
        A.extract(self.source_path(t), c["start"], c["end"], d / f, ffmpeg)
        with self._edit(tid) as t:
            for x in t["clips"]:
                if x["id"] == cid:
                    x["file"] = f
        return d / f

    def set_analysis(self, tid, cid, sel, bpm, hint, beats, duration):
        """記住分析好的拍點，下次使用就不必重新分析。sel 對不上代表片段已經改過，不寫入。"""
        with self._edit(tid) as t:
            for c in t["clips"]:
                if c["id"] == cid and abs(c["start"] - sel[0]) < .005 and abs(c["end"] - sel[1]) < .005:
                    c.update(bpm=float(bpm), bpm_hint=float(hint or 0), duration=float(duration),
                             beats=[round(float(b), 4) for b in beats])
