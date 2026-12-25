"""
節拍動態效果：依時間算出「這一刻要畫什麼」，再合成畫面。
即時預覽和正式輸出共用同一份程式，看到的就是輸出的樣子。
"""
import bisect
import math
import os
from collections import deque
from concurrent.futures import ThreadPoolExecutor

import numpy as np

DEFAULT = {"on": False, "zoom": 4.0, "flash": 0.0, "when": "beat",
           "trans": "none", "trans_len": 0.15}
# 閃光最快每秒 3 次以下，避免對光敏感的觀眾造成不適（WCAG 2.3.1）
FLASH_GAP = 0.34


class Timeline:
    """spans：每張照片的 (起, 訖)；beats：拍點秒數；fx：效果參數。"""

    def __init__(self, spans, beats=(), fx=None):
        self.spans = [(float(a), float(b)) for a, b in spans]
        self.starts = [a for a, _ in self.spans]
        self.total = self.spans[-1][1]
        self.fx = {**DEFAULT, **(fx or {})}
        cuts = self.starts[1:]
        src = cuts if self.fx["when"] == "cut" else [float(b) for b in beats]
        self.hits = [t for t in src if 0 <= t < self.total]
        self.flashes = []
        for t in self.hits:
            if not self.flashes or t - self.flashes[-1] >= FLASH_GAP:
                self.flashes.append(t)

    def index(self, t):
        return max(0, min(len(self.spans) - 1, bisect.bisect_right(self.starts, t + 1e-6) - 1))

    @staticmethod
    def _decay(hits, t, tau):
        i = bisect.bisect_right(hits, t + 1e-6) - 1
        if i < 0:
            return 0.0
        v = math.exp(-(t - hits[i]) / tau)
        return v if v > 0.02 else 0.0

    def at(self, t):
        """
        回傳 (第幾張, 前一張或 None, 轉場進度 0~1, 放大倍率, 閃光強度 0~1)。
        效果關閉或已經衰減完時是 (i, None, 1.0, 1.0, 0.0)，畫面就是原本那張、不重新取樣。
        """
        i = self.index(t)
        fx = self.fx
        if not fx["on"]:
            return i, None, 1.0, 1.0, 0.0
        prev, mix = None, 1.0
        if fx["trans"] != "none" and i > 0:
            a, b = self.spans[i]
            length = min(float(fx["trans_len"]), (b - a) / 2)
            if length > 0 and t - a < length:
                prev, mix = i - 1, max(0.0, (t - a) / length)
        zoom = 1.0 + float(fx["zoom"]) / 100 * self._decay(self.hits, t, 0.12) \
            if fx["zoom"] else 1.0
        flash = float(fx["flash"]) / 100 * self._decay(self.flashes, t, 0.08) \
            if fx["flash"] else 0.0
        return i, prev, mix, zoom, flash


def compose(cur, prev, mix, zoom, flash, kind, center):
    """
    合成一格。center 是放大的中心（主體圓心，畫格像素），主體才不會跟著跑掉。
    沒有任何效果時直接回傳 cur 本身。
    """
    import cv2
    out = cur
    h, w = cur.shape[:2]
    if prev is not None and mix < 1.0:
        if kind == "slide":
            e = 1 - (1 - mix) ** 3               # 先快後慢
            k = int(round(w * e))
            out = np.empty_like(cur)
            out[:, :w - k] = prev[:, k:]
            out[:, w - k:] = cur[:, :k]
        else:
            out = cv2.addWeighted(cur, mix, prev, 1 - mix, 0)
    if zoom > 1.0005:
        cx, cy = center
        m = np.float32([[zoom, 0, cx * (1 - zoom)], [0, zoom, cy * (1 - zoom)]])
        out = cv2.warpAffine(out, m, (w, h), flags=cv2.INTER_LINEAR,
                             borderMode=cv2.BORDER_REPLICATE)
    if flash > 0.004:
        out = cv2.convertScaleAbs(out, alpha=1 - flash, beta=255 * flash)
    return out


def active(fx):
    """開關打開而且真的有東西要做，才需要逐格合成。"""
    return bool(fx and fx.get("on") and (fx.get("zoom") or fx.get("flash")
                                         or fx.get("trans", "none") != "none"))


def stream(tl, fps, make, finish, center, workers=None):
    """
    依序產生整支影片的畫格。

    make(i) 算第 i 張照片的完整畫格；finish(畫格, i, t) 疊上文字之類的收尾。
    照片先算好幾張放著，合成也同時做好幾格，但交出去的順序固定。
    """
    workers = workers or max(2, min(8, os.cpu_count() or 4))
    n = max(1, int(round(tl.total * fps)))
    photos = ThreadPoolExecutor(workers)
    mixer = ThreadPoolExecutor(workers)
    ready, queue = {}, deque()

    def one(cur, prev, i, mix, zoom, flash, t):
        img = compose(cur.result(), prev.result() if prev else None, mix, zoom, flash,
                      tl.fx["trans"], center)
        return finish(img, i, t)

    try:
        for k in range(n):
            t = k / fps
            i, prev, mix, zoom, flash = tl.at(t)
            for j in range(i if prev is None else prev, min(len(tl.spans), i + workers)):
                if j not in ready:
                    ready[j] = photos.submit(make, j)
            for j in [j for j in ready if j < i - 1]:
                del ready[j]
            queue.append(mixer.submit(one, ready[i], None if prev is None else ready[prev],
                                      i, mix, zoom, flash, t))
            if len(queue) >= workers * 2:
                yield queue.popleft().result()
        while queue:
            yield queue.popleft().result()
    finally:
        mixer.shutdown(wait=False, cancel_futures=True)
        photos.shutdown(wait=False, cancel_futures=True)
