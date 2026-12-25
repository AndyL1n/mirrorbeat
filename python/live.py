"""
即時對拍預覽：播放音樂時，照著剪輯設定即時換照片、套效果和文字，不必先試算整支影片。

畫格只算到螢幕顯示的大小，在背景依播放位置往前預先準備；
來不及算好時先留著上一格，不會卡住畫面。
"""
import os
import threading
from collections import OrderedDict
from concurrent.futures import ThreadPoolExecutor

import fx as FX
import pipeline as P


class LivePreview:
    AHEAD = 10                 # 往後預先準備幾張
    KEEP_BYTES = 160 << 20     # 快取上限

    def __init__(self):
        self._ex = None
        self._lock = threading.Lock()
        self._frames = OrderedDict()       # key -> BGR
        self._busy = {}                    # key -> Future
        self._bad = set()                  # 讀不到的照片，不要每格都重試
        self._want = set()                 # 目前還需要的 key，過時的工作直接跳過
        self.plan = None

    def set_plan(self, clips, spans, beats, fx, size, target, fill):
        """clips 與 spans 一一對應。內容沒變就什麼都不做。"""
        plan = (clips, spans, list(beats), fx, size, target, fill)
        if plan != self.plan:
            self.plan = plan
            self.tl = FX.Timeline(spans, beats, fx)

    def clear(self):
        self.plan = None
        with self._lock:
            self._frames.clear()
            self._bad.clear()
            self._want = set()

    def close(self):
        self.clear()
        if self._ex:
            self._ex.shutdown(wait=False, cancel_futures=True)
            self._ex = None

    # -------- 畫格

    def _key(self, i, view):
        clips, _, _, _, size, target, fill = self.plan
        c = clips[i]
        return (str(c.path), c.cx, c.cy, c.r, size, target, fill, view)

    def _make(self, key, native):
        with self._lock:
            if key not in self._want:
                self._busy.pop(key, None)
                return
        path, cx, cy, r, (W, H), (tx, ty, tr), fill, (w, h) = key
        frame = None
        try:
            k = min(w / W, h / H)
            # 只解碼到用得上的大小：JPEG 縮小解碼比讀整張快很多
            need = max(native) * P.place_scale(r, tr * k) if max(native) else 1600
            img, (iw, ih) = P.load_thumb(path, max(320, int(need * 1.1)))
            s = img.shape[1] / iw
            frame = P.make_frame(img, cx * s, cy * s, r * s, w, h, tx * k, ty * k, tr * k, fill)
        except Exception:
            pass                           # 讀不到就維持上一格；輸出時會明確報錯
        with self._lock:
            self._busy.pop(key, None)
            if frame is None:
                self._bad.add(key)
            else:
                self._frames[key] = frame
                size = sum(f.nbytes for f in self._frames.values())
                while size > self.KEEP_BYTES and len(self._frames) > 2:
                    size -= self._frames.popitem(last=False)[1].nbytes

    def request(self, t, view):
        """準備 t 附近的照片；view 是顯示用的 (寬, 高) 像素。"""
        if self._ex is None:
            self._ex = ThreadPoolExecutor(max(2, min(4, (os.cpu_count() or 4) // 2)))
        clips = self.plan[0]
        i = self.tl.index(t)
        near = [j for j in range(max(0, i - 1), min(len(self.tl.spans), i + self.AHEAD))]
        keys = [(self._key(j, view), clips[j].size) for j in near]
        with self._lock:
            self._want = {k for k, _ in keys}
            todo = [(k, s) for k, s in keys
                    if k not in self._frames and k not in self._busy and k not in self._bad]
            for k, _ in todo:
                self._busy[k] = True
        for k, s in todo:
            self._ex.submit(self._make, k, s)

    def _get(self, i, view):
        with self._lock:
            key = self._key(i, view)
            f = self._frames.get(key)
            if f is not None:
                self._frames.move_to_end(key)
            return f

    def frame(self, t, view):
        """回傳 (第幾張, 畫格)；還沒算好時畫格是 None。"""
        self.request(t, view)
        i, prev, mix, zoom, flash = self.tl.at(t)
        cur = self._get(i, view)
        if cur is None:
            return i, None
        old = self._get(prev, view) if prev is not None else None
        if old is None:
            mix = 1.0
        _, _, _, _, (W, H), (tx, ty, _), _ = self.plan
        return i, FX.compose(cur, old, mix, zoom, flash, self.tl.fx["trans"],
                             (tx * view[0] / W, ty * view[1] / H))
