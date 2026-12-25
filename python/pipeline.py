"""
核心處理：凸面鏡偵測、等比對齊、依拍點切段、ffmpeg 組片。
CLI (mirror_beat.py) 和 GUI (gui.py) 都呼叫這裡，邏輯只有一份。
"""

import math
import os
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

import numpy as np

import encoders as E

IMG_EXT = {".jpg", ".jpeg", ".png", ".webp", ".bmp", ".tif", ".tiff", ".heic", ".heif",
           ".jfif", ".avif"}
AUDIO_EXT = {".mp3", ".wav", ".m4a", ".aac", ".flac", ".ogg", ".opus", ".wma", ".mp4", ".mov",
             ".webm", ".mkv", ".mka", ".aif", ".aiff", ".m4b", ".caf", ".ac3", ".avi"}


# ---------------------------------------------------------------- ffmpeg

def _bundled_dir():
    """放 assets 的地方：打包後是 PyInstaller 的資源目錄，從原始碼執行時是 repo 的根目錄。"""
    if getattr(sys, "frozen", False):
        return Path(getattr(sys, "_MEIPASS", Path(sys.executable).parent))
    return Path(__file__).resolve().parent.parent


def _which(exe):
    """
    只在 PATH 的絕對路徑裡找執行檔。

    不用 shutil.which：Windows 上它會先找目前目錄，而雙擊專案檔時目前目錄就是專案所在的
    資料夾，等於下載來的資料夾裡放一個假的 ffmpeg.exe 就會被執行。
    """
    for d in os.environ.get("PATH", "").split(os.pathsep):
        d = d.strip('"')
        if d and os.path.isabs(d):
            f = Path(d) / exe
            if f.is_file() and os.access(f, os.X_OK):
                return str(f)
    return None


def ff_input(path):
    """
    ffmpeg 的輸入參數。限定只能讀本機檔案：媒體檔的內容可以是播放清單，
    不限制的話，偽裝成音樂的檔案能叫 ffmpeg 連到任意網址。
    """
    return ["-protocol_whitelist", "file,pipe", "-i", os.path.abspath(path)]


def find_ffmpeg():
    """依序找：隨附 -> PATH -> 各平台常見的安裝位置。找不到回傳 None。"""
    exe = "ffmpeg.exe" if os.name == "nt" else "ffmpeg"

    cand = _bundled_dir() / exe
    if cand.exists():
        return str(cand)

    w = _which(exe)
    if w:
        return w

    if os.name == "nt":
        base = Path(os.environ.get("LOCALAPPDATA", "")) / "Microsoft" / "WinGet" / "Packages"
        if base.exists():
            hits = sorted(base.glob("*FFmpeg*/**/bin/ffmpeg.exe"))
            if hits:
                return str(hits[-1])
    else:
        # 從桌面圖示啟動的程式拿不到終端機的 PATH，Homebrew 等位置要自己找
        for d in ("/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/snap/bin"):
            if (Path(d) / exe).exists():
                return str(Path(d) / exe)
    return None


def ffmpeg_sibling(ffmpeg_path, name):
    """由 ffmpeg 路徑推出同目錄的 ffprobe 等工具。"""
    if not ffmpeg_path:
        return None
    p = Path(ffmpeg_path).with_name(name + (".exe" if os.name == "nt" else ""))
    return str(p) if p.exists() else None


def _no_window():
    """Windows 上避免每次呼叫 ffmpeg 都閃出主控台視窗。"""
    if os.name == "nt":
        si = subprocess.STARTUPINFO()
        si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        return {"startupinfo": si, "creationflags": 0x08000000}
    return {}


def _kill(proc):
    """
    連同它啟動的程式一起結束。Chocolatey、Scoop 安裝的 ffmpeg 其實是轉接程式，
    只結束它的話，真正的 ffmpeg 會繼續在背景編碼，也佔著輸出檔不放。
    """
    if os.name == "nt":
        tool = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "taskkill.exe"
        try:
            subprocess.run([str(tool), "/T", "/F", "/PID", str(proc.pid)], stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10, **_no_window())
        except (OSError, subprocess.TimeoutExpired):
            pass
    proc.kill()


def private_temp():
    """
    只有自己能寫的暫存資料夾。Windows 和 macOS 的暫存本來就是每人一份；
    Linux 的 /tmp 是大家共用，要另外開一個並確認不是別人先放好的。
    """
    base = Path(tempfile.gettempdir())
    if os.name == "nt":
        return base
    d = base / f"mirrorbeat-{os.getuid()}"
    d.mkdir(mode=0o700, exist_ok=True)
    st = d.lstat()
    if d.is_symlink() or st.st_uid != os.getuid() or st.st_mode & 0o022:
        return Path(tempfile.mkdtemp(prefix="mirrorbeat_"))
    return d


# ---------------------------------------------------------------- 影像 I/O

def _to_srgb(im):
    """
    依照片內嵌的 ICC 描述檔轉成 sRGB，回傳 RGB 影像。

    iPhone 照片是 Display P3；不轉換就把數值當 sRGB 用，顏色會偏淡。
    沒有描述檔或本來就是 sRGB 時不做任何運算，像素原封不動。
    描述檔壞掉就退回不轉換：顏色略偏總比整張讀不進來好。
    """
    icc = im.info.get("icc_profile")
    if icc:
        import io
        from PIL import ImageCms
        try:
            prof = ImageCms.ImageCmsProfile(io.BytesIO(icc))
            if "srgb" not in ImageCms.getProfileDescription(prof).lower():
                src = im if im.mode in ("RGB", "L", "CMYK") else im.convert("RGB")
                return ImageCms.profileToProfile(
                    src, prof, ImageCms.createProfile("sRGB"),
                    renderingIntent=ImageCms.Intent.RELATIVE_COLORIMETRIC,
                    outputMode="RGB",
                    flags=ImageCms.Flags.BLACKPOINTCOMPENSATION)
        except (ImageCms.PyCMSError, OSError, ValueError, TypeError):
            pass
    return im.convert("RGB")


# 只開放照片會用到的格式。Pillow 是看內容而不是副檔名決定解碼器，
# 不限制的話，改名成 .jpg 的 EPS 會叫出系統上的 Ghostscript
_FORMATS = ("JPEG", "MPO", "PNG", "WEBP", "BMP", "TIFF", "HEIF", "AVIF")


def open_image(path):
    """開啟照片（還沒解碼）。所有讀照片的地方都要走這裡。"""
    from PIL import Image
    try:
        import pillow_heif
        pillow_heif.register_heif_opener()
    except Exception:
        pass
    Image.init()
    return Image.open(path, formats=[f for f in _FORMATS if f in Image.OPEN])


def load_bgr(path):
    """用 Pillow 讀檔（處理 EXIF 旋轉、色彩描述檔與非 ASCII 路徑），回傳 sRGB 的 BGR 陣列。"""
    from PIL import ImageOps
    with open_image(path) as im:
        im = _to_srgb(ImageOps.exif_transpose(im))
        arr = np.asarray(im)
    return arr[:, :, ::-1].copy()


def load_thumb(path, side=256):
    """
    只為了縮圖讀檔，回傳 (sRGB 的 BGR 縮圖, (原圖寬, 原圖高))，寬高已套用 EXIF 旋轉。
    JPEG 會直接用縮小的尺寸解碼，轉色也只轉縮圖，比讀整張快一個量級。
    """
    from PIL import Image, ImageOps
    with open_image(path) as im:
        w, h = im.size
        if im.getexif().get(274, 1) in (5, 6, 7, 8):
            w, h = h, w
        im.thumbnail((side, side), Image.Resampling.LANCZOS, reducing_gap=2.0)
        im = _to_srgb(ImageOps.exif_transpose(im))
        arr = np.asarray(im)
    return arr[:, :, ::-1].copy(), (w, h)


def save_bgr(path, img):
    import cv2
    path = Path(path)
    ok, buf = cv2.imencode(path.suffix or ".png", img)
    if not ok:
        raise RuntimeError(f"寫檔失敗: {path}")
    buf.tofile(str(path))


def capture_time(path):
    """
    取得照片的拍攝時間，依序嘗試：
      EXIF DateTimeOriginal (+ SubSecTimeOriginal) -> EXIF DateTime -> 檔案修改時間
    回傳 (datetime, 來源字串)。連拍照片靠 SubSec 才分得出先後。
    """
    from datetime import datetime
    try:
        with open_image(path) as im:
            exif = im.getexif()
            dt_str = None
            source = ""
            try:
                ifd = exif.get_ifd(0x8769)          # Exif IFD
                dt_str = ifd.get(36867)             # DateTimeOriginal
                subsec = ifd.get(37521)             # SubSecTimeOriginal
                if dt_str:
                    source = "EXIF 拍攝時間"
            except Exception:
                subsec = None
            if not dt_str:
                dt_str = exif.get(306)              # DateTime
                subsec = None
                if dt_str:
                    source = "EXIF 修改時間"
            if dt_str:
                dt = datetime.strptime(str(dt_str).strip(), "%Y:%m:%d %H:%M:%S")
                if subsec:
                    try:
                        frac = float("0." + str(subsec).strip())
                        dt = dt.replace(microsecond=int(frac * 1e6))
                    except ValueError:
                        pass
                return dt, source
    except Exception:
        pass

    return datetime.fromtimestamp(Path(path).stat().st_mtime), "檔案時間"


def list_images(folder):
    folder = Path(folder)
    files = [p for p in folder.iterdir() if p.is_file() and p.suffix.lower() in IMG_EXT]
    return sorted(files, key=lambda p: p.name.lower())


# ---------------------------------------------------------------- 圓形偵測

WORK = 900.0          # 偵測一律在這個尺度上做，和原圖解析度脫鉤


def _skin_mask(bgr):
    """YCrCb 膚色遮罩。手持鏡子時圓周外圍會有手指，是很強的線索。"""
    import cv2
    ycc = cv2.cvtColor(bgr, cv2.COLOR_BGR2YCrCb)
    cr = ycc[:, :, 1].astype(np.int16)
    cb = ycc[:, :, 2].astype(np.int16)
    m = ((cr >= 133) & (cr <= 175) & (cb >= 77) & (cb <= 128)).astype(np.uint8) * 255
    m = cv2.morphologyEx(m, cv2.MORPH_OPEN, np.ones((5, 5), np.uint8))
    return cv2.morphologyEx(m, cv2.MORPH_CLOSE, np.ones((11, 11), np.uint8))


def circle_candidates(img, min_frac=0.08, max_frac=0.45, limit=60):
    """
    產生候選圓並逐一評分。回傳 dict 清單（座標已換算回原圖）。

    刻意不使用 CLAHE：它會放大背景紋理的局部對比，
    讓鏡子邊緣在 Hough 累積器裡被淹沒。bilateral 則是保邊、抹平紋理。
    """
    import cv2

    h, w = img.shape[:2]
    s = min(WORK / max(h, w), 1.0)
    sm = cv2.resize(img, None, fx=s, fy=s, interpolation=cv2.INTER_AREA) if s < 1 else img
    gray = cv2.cvtColor(sm, cv2.COLOR_BGR2GRAY)
    smooth = cv2.bilateralFilter(gray, 9, 75, 75)
    blurred = cv2.medianBlur(gray, 5)
    skin = _skin_mask(sm)

    gh, gw = smooth.shape
    gshort = min(gh, gw)
    gx = cv2.Sobel(smooth, cv2.CV_32F, 1, 0, 3)
    gy = cv2.Sobel(smooth, cv2.CV_32F, 0, 1, 3)
    mag = cv2.magnitude(gx, gy)
    thr = np.percentile(mag, 75)

    rmin = max(int(min_frac * gshort), 8)
    rmax = max(int(max_frac * gshort), rmin + 10)

    N = 180
    th = np.linspace(0, 2 * np.pi, N, endpoint=False)
    C, S = np.cos(th), np.sin(th)
    # 只呼叫一次 Hough。低門檻的結果本來就是高門檻的超集合（且依票數排序），
    # 掃描多個門檻是多餘的重算。
    cc = cv2.HoughCircles(smooth, cv2.HOUGH_GRADIENT, dp=1.2, minDist=gshort * 0.08,
                          param1=130, param2=24, minRadius=rmin, maxRadius=rmax)
    out, seen = [], set()
    if cc is not None:
        for (cx, cy, r) in cc[0][:limit * 2]:
            key = (int(cx / 6), int(cy / 6), int(r / 6))
            if key in seen:
                continue
            seen.add(key)

            xs, ys = cx + r * C, cy + r * S
            ok = (xs >= 1) & (xs < gw - 1) & (ys >= 1) & (ys < gh - 1)
            if ok.sum() < N * 0.6:
                continue
            xi, yi = xs[ok].astype(np.int32), ys[ok].astype(np.int32)

            # 圓周上的梯度有多少是指向圓心的（真正的圓邊緣才會）
            radial = np.abs(gx[yi, xi] * C[ok] + gy[yi, xi] * S[ok])
            m = mag[yi, xi] + 1e-6
            cov = float(((radial > thr) & ((radial / m) > 0.5)).mean())

            # 圓外環帶的膚色比例
            xo, yo = cx + r * 1.22 * C, cy + r * 1.22 * S
            ok2 = (xo >= 0) & (xo < gw) & (yo >= 0) & (yo < gh)
            sk = (float((skin[yo[ok2].astype(np.int32), xo[ok2].astype(np.int32)] > 0).mean())
                  if ok2.sum() > 20 else 0.0)

            # 內部動態範圍：鏡面會同時有高光與暗部。
            # 只在外接矩形內算，不要對整張圖建遮罩（候選很多，全圖遮罩很貴）。
            rr = r * 0.85
            x0, x1 = max(0, int(cx - rr)), min(gw, int(cx + rr) + 1)
            y0, y1 = max(0, int(cy - rr)), min(gh, int(cy + rr) + 1)
            sub = blurred[y0:y1, x0:x1]
            if sub.size > 50:
                sy, sx = np.ogrid[y0:y1, x0:x1]
                v = sub[((sx - cx) ** 2 + (sy - cy) ** 2) <= rr * rr]
            else:
                v = sub.ravel()
            dyn = (float((np.percentile(v, 97) - np.percentile(v, 3)) / 255.0)
                   if v.size > 50 else 0.0)

            out.append({"cx": float(cx / s), "cy": float(cy / s), "r": float(r / s),
                        "nr": float(r / gshort), "cov": cov, "skin": sk, "dyn": dyn,
                        "p2": 24})
            if len(out) >= limit:
                break
    return out


def score_candidate(c, r_prior=None, sigma=0.22):
    """邊緣支持度 × 膚色加成 × 動態範圍，再乘上整組半徑先驗。"""
    s = c["cov"] * (1.0 + 1.6 * c["skin"]) * (0.35 + 0.8 * c["dyn"])
    if r_prior:
        s *= float(np.exp(-0.5 * (np.log(c["nr"] / r_prior) / sigma) ** 2))
    return s


def detect_circle(img, min_frac=0.08, max_frac=0.45, r_prior=None):
    """回傳 (cx, cy, r, method, confidence)。"""
    cands = circle_candidates(img, min_frac, max_frac)
    if not cands:
        h, w = img.shape[:2]
        return (w / 2.0, h / 2.0, min(h, w) * 0.2, "fallback", 0.0)
    best = max(cands, key=lambda c: score_candidate(c, r_prior))
    conf = min(1.0, score_candidate(best, r_prior))
    return (best["cx"], best["cy"], best["r"], f"scored(p2={best['p2']})", conf)


def detect_set(images, min_frac=0.08, max_frac=0.45, progress=None, rounds=4):
    """
    一次處理整組照片。同一次拍攝裡鏡子被手持的距離相近，半徑應該一致，
    所以先各自取候選，再用整組的半徑中位數當先驗重新挑選，互相校正。

    images: (識別碼, BGR 影像) 的序列。回傳 {識別碼: (cx, cy, r, method, conf)}。
    """
    cand_map = {}
    items = list(images)
    for n, (key, img) in enumerate(items, 1):
        if progress:
            progress(n, len(items), key)
        cand_map[key] = circle_candidates(img, min_frac, max_frac)

    r_prior = None
    for _ in range(rounds):
        picks = []
        for cands in cand_map.values():
            if cands:
                picks.append(max(cands, key=lambda c: score_candidate(c, r_prior))["nr"])
        if not picks:
            break
        new = float(np.median(picks))
        if r_prior is not None and abs(new - r_prior) < 1e-4:
            break
        r_prior = new

    res = {}
    for key, cands in cand_map.items():
        if not cands:
            res[key] = None
            continue
        best = max(cands, key=lambda c: score_candidate(c, r_prior))
        res[key] = (best["cx"], best["cy"], best["r"],
                    f"scored(p2={best['p2']})", min(1.0, score_candidate(best, r_prior)))
    return res, r_prior


def detect_near(img, px, py, r_hint=None):
    """
    使用者在照片上點一下指定鏡子位置後，就近找出鏡面圓。
    背景雜訊太強導致自動偵測失敗時用這個。

    作法是「在點擊處裁一小塊再找」：全圖搜尋時，背景的大圓票數會壓過鏡子，
    裁切後那些跨越整張圖的圓根本不存在，而且搜尋半徑可以用整組共識收窄。
    """
    h, w = img.shape[:2]
    r0 = float(r_hint) if r_hint else min(h, w) * 0.18

    # 裁切範圍取 2.2 倍先驗半徑，容得下 1.6 倍大小的圓
    pad = r0 * 2.2
    x0, x1 = int(max(0, px - pad)), int(min(w, px + pad))
    y0, y1 = int(max(0, py - pad)), int(min(h, py + pad))
    crop = img[y0:y1, x0:x1]

    if crop.size and min(crop.shape[:2]) > 40:
        cshort = min(crop.shape[:2])
        cands = circle_candidates(crop,
                                  min_frac=max(0.05, 0.55 * r0 / cshort),
                                  max_frac=min(0.49, 1.7 * r0 / cshort),
                                  limit=80)
        lx, ly = px - x0, py - y0
        inside = [(c, ((c["cx"] - lx) ** 2 + (c["cy"] - ly) ** 2) ** 0.5)
                  for c in cands]
        inside = [(c, d) for c, d in inside if d <= c["r"] * 0.9]
        if inside:
            prior_nr = r0 / cshort

            def key(item):
                c, d = item
                return (score_candidate(c, prior_nr, sigma=0.18)
                        * float(np.exp(-0.5 * (d / (c["r"] * 0.5)) ** 2)))

            best, _ = max(inside, key=key)
            # 半徑和整組共識差太多就不要信，寧可用點擊處 + 共識半徑
            if 0.6 * r0 <= best["r"] <= 1.7 * r0:
                return (best["cx"] + x0, best["cy"] + y0, best["r"], "clicked",
                        min(1.0, max(0.6, score_candidate(best, prior_nr))))

    return (float(px), float(py), r0, "manual", 0.6)


# ---------------------------------------------------------------- 對齊畫格

def place_scale(r, tr):
    """這張照片在成品裡的縮放倍率：1.0 = 原始像素，<1 縮小，>1 放大。"""
    return float(tr) / float(r)


def _scaled(img, s):
    """
    只做一次正確濾波的縮放。

    縮小用 INTER_AREA（面積平均，不會鋸齒、不會摩爾紋）；放大用 LANCZOS4。
    |s-1| < 0.1% 視為原始大小，直接回傳原圖 —— 完全不重取樣。
    注意：warpAffine 不支援 INTER_AREA（會退化成雙線性），所以縮放一定要用 resize 做。
    """
    import cv2
    h, w = img.shape[:2]
    if abs(s - 1.0) < 1e-3:
        return img, 1.0, 1.0
    nw, nh = max(1, int(round(w * s))), max(1, int(round(h * s)))
    out = cv2.resize(img, (nw, nh),
                     interpolation=cv2.INTER_AREA if s < 1 else cv2.INTER_LANCZOS4)
    return out, nw / w, nh / h


def make_frame(img, cx, cy, r, W, H, tcx=None, tcy=None, tr=None, fill="blur"):
    """
    等比縮放 + 平移，把來源的鏡面圓 (cx, cy, r) 對到輸出畫面上的目標圓 (tcx, tcy, tr)。

    做法是「正確濾波縮放一次 + 整數像素放置」：
      - x/y 共用同一個縮放係數，絕不變形；
      - 平移一律取整數像素，不做次像素位移（次像素位移等於再插值一次，會把畫面磨軟）；
      - 縮放倍率剛好 1.0 時，成品的鏡面就是原圖的像素，逐點相同。
    取整造成的位置誤差最多 0.5 個輸出像素，肉眼看不出來。
    目標圓省略時預設為畫面正中、直徑佔短邊 80%。
    """
    import cv2

    if tr is None:
        tr = 0.80 * min(W, H) / 2.0
    if tcx is None:
        tcx = W / 2.0
    if tcy is None:
        tcy = H / 2.0

    sm, sx, sy = _scaled(img, place_scale(r, tr))
    ox = int(round(float(tcx) - float(cx) * sx))
    oy = int(round(float(tcy) - float(cy) * sy))
    sh, sw = sm.shape[:2]

    if fill == "edge":
        # 超出原圖的部分延伸最外圈像素：用夾住的索引直接取，一樣不插值
        xs = np.clip(np.arange(W) - ox, 0, sw - 1)
        ys = np.clip(np.arange(H) - oy, 0, sh - 1)
        return np.ascontiguousarray(sm[ys[:, None], xs[None, :]])

    if fill == "blur":
        cover = max(W / img.shape[1], H / img.shape[0]) * 1.1
        bg = cv2.resize(img, None, fx=cover, fy=cover, interpolation=cv2.INTER_LINEAR)
        by = max(0, (bg.shape[0] - H) // 2)
        bx = max(0, (bg.shape[1] - W) // 2)
        bg = bg[by:by + H, bx:bx + W]
        if bg.shape[0] != H or bg.shape[1] != W:
            bg = cv2.resize(bg, (W, H), interpolation=cv2.INTER_LINEAR)
        # 在縮小後的尺度上模糊再放大，比直接在全尺寸上做 GaussianBlur 快一個量級
        small = cv2.resize(bg, (max(W // 8, 2), max(H // 8, 2)), interpolation=cv2.INTER_AREA)
        small = cv2.GaussianBlur(small, (0, 0), sigmaX=max(W, H) / 400.0)
        canvas = (cv2.resize(small, (W, H), interpolation=cv2.INTER_LINEAR) * 0.6).astype(np.uint8)
    else:
        canvas = np.zeros((H, W, 3), np.uint8)

    x0, y0 = max(0, ox), max(0, oy)
    x1, y1 = min(W, ox + sw), min(H, oy + sh)
    if x1 > x0 and y1 > y0:
        canvas[y0:y1, x0:x1] = sm[y0 - oy:y1 - oy, x0 - ox:x1 - ox]
    return canvas


# ---------------------------------------------------------------- 影像快取

class ImageCache:
    """
    LRU 影像快取。GUI 每次調整目標圓都要重畫預覽，重讀解碼會非常卡。

    full()    原尺寸，給偵測與最終輸出用
    preview() 縮到 max_side 的副本，附帶縮放係數，給即時預覽用
    """

    def __init__(self, max_full=6, max_preview=48):
        self._full = {}
        self._prev = {}
        self.max_full = max_full
        self.max_preview = max_preview

    @staticmethod
    def _key(path):
        p = Path(path)
        try:
            st = p.stat()
            return (str(p.resolve()), st.st_mtime_ns, st.st_size)
        except OSError:
            return (str(p), 0, 0)

    def _trim(self, d, n):
        while len(d) > n:
            d.pop(next(iter(d)))

    def full(self, path):
        k = self._key(path)
        if k in self._full:
            img = self._full.pop(k)
        else:
            img = load_bgr(path)
        self._full[k] = img
        self._trim(self._full, self.max_full)
        return img

    def preview(self, path, max_side=1100):
        """回傳 (縮小影像, scale)；原圖座標 × scale = 縮小影像座標。"""
        import cv2
        k = self._key(path) + (max_side,)
        if k in self._prev:
            v = self._prev.pop(k)
            self._prev[k] = v
            return v
        img = self.full(path)
        h, w = img.shape[:2]
        sc = min(max_side / max(h, w), 1.0)
        small = (cv2.resize(img, None, fx=sc, fy=sc, interpolation=cv2.INTER_AREA)
                 if sc < 1.0 else img.copy())
        self._prev[k] = (small, sc)
        self._trim(self._prev, self.max_preview)
        return small, sc

    def stats(self):
        """回傳 (原圖張數, 縮圖張數, 佔用位元組)。用來在設定視窗顯示快取狀況。"""
        nb = sum(v.nbytes for v in self._full.values())
        nb += sum(v[0].nbytes for v in self._prev.values())
        return len(self._full), len(self._prev), int(nb)

    def clear(self):
        self._full.clear()
        self._prev.clear()


CACHE = ImageCache()


# ---------------------------------------------------------------- 切段

def build_plan(beats, duration, n_images, beats_per_image=2, offset=0,
               fit=False, fill_audio=False, log=print, holds=None):
    """
    回傳每張圖的 (start, end) 秒。所有切點都落在拍點上。

    holds 是每張各自要停幾拍（None = 用 beats_per_image）。
    鋪滿整首時總長固定，所以改成按比例分配：停 4 拍的那張是 2 拍那張的兩倍長。
    """
    grid = [float(b) for b in list(beats)[offset:]]
    if len(grid) < 2:
        raise RuntimeError("偵測不到足夠的拍點")

    base = max(1, int(beats_per_image))
    cum = [0]                               # 到第 i 張為止累計幾拍
    for i in range(n_images):
        cum.append(cum[-1] + max(1, int((holds[i] if holds else None) or base)))
    last = len(grid) - 1

    if fit:
        if n_images <= last:
            idx = [round(c * last / cum[-1]) for c in cum]
            # 拍數差很多時，短的那幾張可能被擠成 0 拍；每張至少留一拍
            for i in range(1, n_images + 1):
                idx[i] = max(idx[i], idx[i - 1] + 1)
            for i in range(n_images, -1, -1):
                idx[i] = min(idx[i], last - (n_images - i))
        else:
            idx = list(range(len(grid)))
        cuts = [grid[j] for j in idx]
    else:
        cuts = [grid[c] for c in cum if c <= last]

    if len(cuts) < 2:
        raise RuntimeError("拍點太少，連一張照片都放不下。請減少「每張幾拍」或「略過前幾拍」")
    if len(cuts) < n_images + 1:
        have = max(0, len(cuts) - 1)
        log(f"警告: 拍點只夠切 {have} 段，但有 {n_images} 張照片。請加大「每張幾拍」或勾選「鋪滿整首」")
        if have > 0:
            n_images = have

    spans = [(cuts[i], cuts[i + 1]) for i in range(min(n_images, max(1, len(cuts) - 1)))]
    spans[0] = (0.0, spans[0][1])          # 第一張往前帶到 0 秒，涵蓋前奏

    if fill_audio or spans[-1][1] > duration:
        spans[-1] = (spans[-1][0], float(duration))
    return spans


def build_plan_uniform(duration, n_images, bpm=None, beats_per_image=2, step=None,
                       offset=0.0, fill_audio=False, log=print, holds=None):
    """
    固定節奏模式：每張照片的持續時間完全相同。

    step 直接指定每張秒數；沒給就用 60/bpm × 每張幾拍（例如 120 BPM、1 拍 = 0.5 秒）。
    這個模式不看個別拍點，只看速度，所以不會因為某幾拍抓偏而忽長忽短。
    holds 是每張各自要停幾拍（None = beats_per_image，也就是剛好一個 step）。
    """
    if n_images <= 0:
        raise RuntimeError("沒有照片")
    if step is None:
        if not bpm:
            raise RuntimeError("需要 BPM 或每張秒數")
        step = (60.0 / float(bpm)) * max(1, int(beats_per_image))
    step = max(0.05, float(step))
    off = max(0.0, float(offset))

    base = max(1, int(beats_per_image))
    cum = [0]
    for i in range(n_images):
        h = holds[i] if holds else None
        cum.append(cum[-1] + (h / base if h else 1))
    spans = [(off + cum[i] * step, off + cum[i + 1] * step) for i in range(n_images)]
    if off > 0:
        spans[0] = (0.0, spans[0][1])      # 前奏併進第一張，不留黑畫面
    total = spans[-1][1]
    if fill_audio or total > duration:
        spans[-1] = (spans[-1][0], float(duration))
    if total < duration - 0.05 and not fill_audio:
        log(f"提示: {n_images} 張共 {total:.2f} 秒，音樂有 {duration:.2f} 秒")
    elif total > duration + 0.05:
        log(f"警告: {n_images} 張共 {total:.2f} 秒，超過音樂長度 {duration:.2f} 秒")
    return spans


# ---------------------------------------------------------------- 組片

def _concat_line(p):
    """清單裡的單引號要跳脫，否則使用者名稱是 O'Brien 這類的就開不了檔。"""
    return "file '" + Path(p).resolve().as_posix().replace("'", "'\\''") + "'"


def write_concat(frame_paths, spans, concat_path):
    spans = list(spans)
    lines = []
    for p, (s, e) in zip(frame_paths, spans):
        lines.append(_concat_line(p))
        lines.append(f"duration {e - s:.6f}")
    lines.append(_concat_line(frame_paths[len(spans) - 1]))
    Path(concat_path).write_text("\n".join(lines) + "\n", encoding="utf-8")


COLOR_TAGS = ["-color_range", "tv", "-colorspace", "bt709",
              "-color_primaries", "bt709", "-color_trc", "bt709"]


# 指定 twoloop：ffmpeg 9.1 的新預設（nmr）遇到某些單聲道內容會無限迴圈，輸出永遠不會結束
AAC = ["-c:a", "aac", "-aac_coder", "twoloop", "-b:a", "192k"]


class Cancelled(Exception):
    """使用者中途取消輸出。"""


def fade_lengths(fade_in, fade_out, total):
    """淡入加淡出不能超過影片長度，超過就等比縮短。"""
    a, b = max(0.0, float(fade_in)), max(0.0, float(fade_out))
    k = min(1.0, total / (a + b)) if a + b > 0 else 1.0
    return a * k, b * k


def fade_gain(t, fade_in, fade_out, total):
    """時間 t 的音量倍率（0~1），與輸出時 ffmpeg afade 的直線淡化一致。"""
    a, b = fade_lengths(fade_in, fade_out, total)
    g = 1.0
    if a > 0:
        g = min(g, t / a)
    if b > 0:
        g = min(g, (total - t) / b)
    return max(0.0, min(1.0, g))


def run_ffmpeg(ffmpeg, video, audio, out_path, fps=30, crf=18, on_line=None,
               total_seconds=None, should_stop=None, encoder=None, fast=False,
               fade=None, size=None):
    """
    組成影片。video 是 concat 清單的路徑；或是逐格產生 BGR 陣列的 iterable
    （這時要給 size=(寬, 高)，畫格直接經由管線餵給 ffmpeg，不落地）。

    on_line(文字, 進度0~1 或 None) 會被逐行呼叫；should_stop() 回傳 True 時
    立刻結束 ffmpeg 並丟出 Cancelled。fade=(淡入秒, 淡出秒) 只作用在音樂上。
    """
    enc = encoder or E.CPU
    piped = not isinstance(video, (str, Path))
    if piped:
        src = ["-f", "rawvideo", "-pix_fmt", "bgr24", "-s", f"{size[0]}x{size[1]}",
               "-framerate", str(fps), "-i", "pipe:0"]
    else:
        src = ["-f", "concat", "-safe", "0", *ff_input(video)]
    af = []
    if fade and total_seconds:
        a, b = fade_lengths(*fade, total_seconds)
        if a > 0:
            af.append(f"afade=t=in:st=0:d={a:.3f}")
        if b > 0:
            af.append(f"afade=t=out:st={total_seconds - b:.3f}:d={b:.3f}")
    cmd = [
        str(ffmpeg), "-y", *enc.pre, *src, *ff_input(audio),
        "-map", "0:v:0", "-map", "1:a:0",
        "-vf", enc.filters(),
        "-fps_mode", "cfr", "-r", str(fps),
        *enc.args(crf, fps, fast), *COLOR_TAGS,
        *(["-af", ",".join(af)] if af else []),
        *AAC,
        # 清單的最後一格會被 ffmpeg 多留一陣子，明講總長才會準時結束
        *(["-t", f"{total_seconds:.6f}"] if total_seconds else []),
        "-shortest",
        "-progress", "pipe:1", "-nostats",
        str(out_path),
    ]
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE if piped else subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **_no_window())
    broken = []

    def feed():
        try:
            for fr in video:
                if should_stop and should_stop():
                    break
                proc.stdin.write(memoryview(np.ascontiguousarray(fr)).cast("B"))
        except (BrokenPipeError, OSError, ValueError):
            pass                         # ffmpeg 自己先結束了，原因在它的訊息裡
        except Exception as e:           # 算畫格時出錯：沒有必要繼續編碼
            broken.append(e)
            _kill(proc)
        finally:
            if hasattr(video, "close"):
                video.close()
            try:
                proc.stdin.close()
            except OSError:
                pass

    feeder = threading.Thread(target=feed, daemon=True) if piped else None
    if feeder:
        feeder.start()
    tail = []
    stopped = False
    best = 0.0                           # ffmpeg 回報的時間偶爾會倒退一點，進度只進不退
    for raw in proc.stdout:
        if should_stop and should_stop():
            stopped = True
            _kill(proc)
            break
        line = raw.decode("utf-8", "replace").strip()
        if not line:
            continue
        tail.append(line)
        del tail[:-40]
        frac = None
        if line.startswith("out_time_ms=") and total_seconds:
            try:
                frac = best = min(1.0, max(best, int(line.split("=")[1]) / 1e6 / total_seconds))
            except ValueError:
                frac = None
        if on_line:
            on_line(line, frac)
    proc.stdout.close()
    code = proc.wait()
    if feeder:
        feeder.join()
    if stopped or (should_stop and should_stop()):
        raise Cancelled()
    if broken:
        raise broken[0]
    if code != 0:
        raise RuntimeError("ffmpeg 失敗:\n" + "\n".join(tail[-15:]))
    return out_path
