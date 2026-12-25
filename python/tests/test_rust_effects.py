"""
對照 Rust 與 Python 的整片輸出：同一個專案檔，兩版的每一格、文字與聲音都要一致。

Python 走主視窗真正的輸出流程（不顯示視窗、不出聲、不碰使用者的設定），Rust 走命令列。
先比沒有壓縮的畫格，編碼誤差才不會蓋掉問題；再比真正輸出的 MP4。只用合成素材。
"""
import copy
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import wave
from pathlib import Path

WINDOWS = os.name == "nt"
# Windows 的 offscreen 沒有任何字型，要用一般的平台才量得到真正的文字；全程不呼叫 show()。
os.environ["QT_QPA_PLATFORM"] = "windows" if WINDOWS else "offscreen"
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
for stream in (sys.stdout, sys.stderr):
    stream.reconfigure(encoding="utf-8", errors="replace")

import cv2
import numpy as np
from PIL import Image
from PySide6.QtCore import QSettings
from PySide6.QtGui import QFontDatabase, QFontMetricsF, QTextLayout
from PySide6.QtWidgets import QApplication

import encoders as E
import fx as FX
import housekeeping as HK
import overlay as OV
import pipeline as P
import project as PR
from rust_program import PROGRAM

app = QApplication([])
import gui as G

TMP = Path(tempfile.mkdtemp(prefix="mb_test_")).resolve()
FF = P.find_ffmpeg()
G.QSettings = lambda *a: QSettings(str(TMP / "s.ini"), QSettings.Format.IniFormat)
HK.recovery_dir = lambda: TMP / "recovery"
G.A.cache_dir = lambda: TMP / "cache"
G.MusicPlayer.VOLUME = 0.0
G.ProgressDialog.open = lambda self: None


def unexpected(*args, **_):
    raise AssertionError([text for text in args if isinstance(text, str)])


for name in ("information", "warning", "critical", "question"):
    setattr(G.QMessageBox, name, staticmethod(unexpected))


# ---------------------------------------------------------------- 合成素材
def song(path, seconds):
    t = np.arange(int(44100 * seconds)) / 44100
    with wave.open(str(path), "wb") as f:
        f.setnchannels(1), f.setsampwidth(2), f.setframerate(44100)
        f.writeframes((np.sin(t * 2 * np.pi * 440) * 20000).astype(np.int16).tobytes())
    return path


def photo(k, taken=None):
    """有條紋、格子和一顆球的照片；每張顏色不同，看得出切換。"""
    w, h = 640, 480
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    image = np.stack([90 + 60 * np.sin(x / (31 + 7 * k)) + 20 * np.cos(y / 13), 120 + 70 * np.cos(y / (23 + 5 * k)),
                      60 + 30 * k + 50 * np.sin((x + y) / 41)], -1)
    image[(x // 20 + y // 20) % 2 == 0] *= 0.8
    cx, cy, r = w * 0.45 + 9 * k, h * 0.5 + 5 * k, h * 0.28
    away = np.hypot(x - cx, y - cy)
    image[away < r] = image[away < r][:, ::-1] * 0.6 + 70
    exif = Image.Exif()
    if taken:
        exif[0x8769] = {36867: taken}
    path = TMP / f"照片 {k}.png"
    Image.fromarray(np.clip(image, 0, 255).astype(np.uint8)).save(path, exif=exif)
    return {"path": str(path), "name": path.name, "cx": cx, "cy": cy, "r": r, "conf": 1.0,
            "method": "scored(p2=24)", "beats": None, "skip": False}


# 有兩張沒有拍攝時間，日期只該出現在其他張。
PHOTOS = [photo(k, None if k in (2, 4) else f"2026:03:0{k + 1} 14:05:06") for k in range(6)]
AUDIO = {"path": str(song(TMP / "歌.wav", 6)), "source": None, "label": "歌", "sel": None, "bpm": 121.7, "bpm_hint": 0,
         "duration": 6.0, "beats": [round(0.37 + 0.493 * k, 3) for k in range(12)]}


def project(output=None, plan=None, texts=None, photos=PHOTOS, audio=AUDIO):
    data = {"photos": copy.deepcopy(photos), "audio": audio,
            "output": {"w": 180, "h": 320, "fill": "blur", "fps": 30, "crf": 12, "target_frac": [0.5, 0.45, 0.36],
                       "texts": OV.merged(texts), **(output or {})},
            "plan": {"mode": 0, "beats_per_image": 1, "offset": 0, "step": 1.0, "fit": False, "fill_audio": False,
                     **(plan or {})}}
    data["plan"]["fx"] = {**FX.DEFAULT, **data["plan"].get("fx", {})}
    data["plan"]["fade"] = {"on": False, "in": 0.5, "out": 1.5, **data["plan"].get("fade", {})}
    path = TMP / "對照.mbproj"
    PR.dump(data, path, bundle=False)
    return path


# ---------------------------------------------------------------- 兩版的輸出
window = G.Main()
window.detect_all = lambda only=None: None


def python(path, output, capture=None, **options):
    """走主視窗的輸出流程，回傳排程。有 capture 時不編碼，把要送進 FFmpeg 的畫格交給它。"""
    assert window.open_project(str(path))
    prepared, result, encode = window._prepare(), {}, P.run_ffmpeg
    for name, value in {"gpu": False, "fast": False, **options}.items():
        setattr(window, name, value)
    window._render_done = lambda done: result.update(done=done)
    window._render_failed = lambda message: result.update(failed=message)

    def fake(ffmpeg, video, audio, out, fps, crf, on_line, total, *_):
        capture(video, fps, total)
        Path(out).write_bytes(b"x")

    if capture:
        P.run_ffmpeg = lambda *args, **more: fake(*args)
    try:
        window._start_render(*prepared, preview=False, out=str(output))
        deadline = time.time() + 300
        while not result:
            app.processEvents()
            assert time.time() < deadline, "Python 版輸出逾時"
            time.sleep(0.003)
        window.worker.wait()
        window._close_progress()
        window._enable_output(True)
        window._mark_clean()
    finally:
        P.run_ffmpeg = encode
    assert "done" in result, result
    return prepared[1]


def run(*args):
    return subprocess.run([PROGRAM, *map(str, args)], capture_output=True, encoding="utf-8", timeout=300)


def rust(path, output, *options):
    """輸出 MP4，回傳實際使用的編碼器與影格數。"""
    output.unlink(missing_ok=True)
    result = run("render-project", *options, FF, path, output)
    assert result.returncode == 0, result.stderr
    encoder, frames = result.stdout.split()
    return encoder, int(frames), result.stderr


def rust_frames(path, w, h):
    """不編碼，直接取得合成好的每一格。"""
    result = subprocess.run([PROGRAM, "project-frames", path], capture_output=True, timeout=300)
    assert result.returncode == 0, result.stderr.decode("utf-8")
    return np.frombuffer(result.stdout, np.uint8).reshape(-1, h, w, 3)


def held(listing, fps, total):
    """Python 的靜態影片是一份圖片清單；照清單上的時間展開成每一格。"""
    lines, shots, start = Path(listing).read_text(encoding="utf-8").splitlines(), [], 0.0
    for file, duration in zip(lines[:-1:2], lines[1::2]):
        image = cv2.imdecode(np.fromfile(file[6:-1].replace("'\\''", "'"), np.uint8), cv2.IMREAD_COLOR)
        shots.append((start, image))
        start += float(duration.split()[1])
    for k in range(max(1, round(total * fps))):
        yield next(image for begin, image in reversed(shots) if begin <= k / fps + 1e-6)


def drawn_width(font, text):
    """Qt 真正畫出來的寬度。Python 置中時用的是另一組字寬，兩者有時差幾個像素。"""
    layout = QTextLayout(text, font)
    option = layout.textOption()
    option.setUseDesignMetrics(True)
    layout.setTextOption(option)
    layout.beginLayout()
    line = layout.createLine()
    layout.endLayout()
    return line.naturalTextWidth()


class DrawnMetrics(QFontMetricsF):
    """用真正畫出來的寬度置中。小畫面上差一個像素就蓋過字形的差異，差多少又隨系統字型而不同。"""

    def __init__(self, font):
        super().__init__(font)
        self.font = font

    def horizontalAdvance(self, text):
        return drawn_width(self.font, text)


def compare(name, output=None, plan=None, texts=None, photos=PHOTOS, limit=3):
    """逐格比較沒有壓縮的畫面。只有四捨五入的差異才算相同；有文字時容許字緣的反鋸齒不同。"""
    path = project(output, plan, texts, photos)
    out = json.loads(path.read_text(encoding="utf-8"))["output"]
    ours, seen = rust_frames(path, out["w"], out["h"]), []

    def capture(video, fps, total):
        frames = held(video, fps, total) if isinstance(video, (str, Path)) else video
        for k, theirs in enumerate(frames):
            assert k < len(ours), f"{name}：Rust 只有 {len(ours)} 格"
            gap = np.abs(theirs.astype(np.int16) - ours[k]).max(2)
            seen.append((int(gap.max()), float(gap.mean()), float((gap > 64).mean())))

    OV.QFontMetricsF = DrawnMetrics
    try:
        spans = python(path, TMP / "py.mp4", capture)
    finally:
        OV.QFontMetricsF = QFontMetricsF
    assert len(seen) == len(ours), f"{name}：影格數 {len(seen)}/{len(ours)}"
    worst, mean, edges = (max(row[k] for row in seen) for k in range(3))
    if texts:
        assert mean < 0.5 and edges < 0.001, (name, worst, mean, edges, app.font().family())
    else:
        assert worst <= limit, (name, worst, mean)
    print(f"  {name}：{len(spans)} 張、{len(seen)} 格，最大差 {worst}、平均差最高 {mean:.3f}")
    return ours, spans


# ---------------------------------------------------------------- 沒有壓縮的畫格
print("逐格比較沒有壓縮的畫面")
ON = {"on": True, "zoom": 0.0}
for fill in ("blur", "black", "edge"):
    compare(f"靜態、{fill} 補邊", {"fill": fill})
for name, effect in {
    "節拍放大": {"zoom": 6.0}, "只在換照片時放大": {"zoom": 6.0, "when": "cut"}, "閃光": {"flash": 40.0},
    "淡化轉場": {"trans": "fade", "trans_len": 0.3}, "推入轉場": {"trans": "slide", "trans_len": 0.3},
}.items():
    compare(name, plan={"fx": {**ON, **effect}})
ALL = {"on": True, "zoom": 6.0, "flash": 30.0, "trans": "slide", "trans_len": 0.2}
for fps in (24, 25, 60):
    compare(f"全部效果、{fps} fps", {"fps": fps, "fill": "edge"}, {"fx": ALL})
compare("橫式", {"w": 320, "h": 180}, {"fx": ALL})
compare("固定節奏", plan={"mode": 1, "step": 0.37, "beats_per_image": 2, "fx": ALL})
compare("鋪滿整首", plan={"fit": True, "fx": ALL})
compare("補到音樂結尾、從第二拍開始", plan={"fill_audio": True, "offset": 1, "fx": ALL})
picky = copy.deepcopy(PHOTOS)
picky[1]["beats"], picky[2]["skip"], picky[4]["beats"] = 3, True, 2
_, spans = compare("個別停留拍數與不輸出的照片", plan={"fx": ALL}, photos=picky)
assert len(spans) == 5 and round(spans[1][1] - spans[1][0], 3) == round(3 * 0.493, 3), spans
_, spans = compare("拍點不夠時的張數", plan={"beats_per_image": 4, "fx": ALL})
assert len(spans) < len(PHOTOS)

TITLE = {"on": True, "text": "旅行 Trip", "secs": 1.3}
DATE = {"on": True, "format": "yyyy.MM.dd HH:mm"}
timed, _ = compare("限時標題與拍攝日期", texts={"title": TITLE, "date": DATE})
compare("整片標題加上效果", plan={"fx": ALL}, texts={"title": {**TITLE, "secs": 0.0, "color": "#ffd24d"}})
bare = rust_frames(project(), 180, 320)
top = [k for k in range(len(bare)) if (timed[k][:120] != bare[k][:120]).any()]
assert top == list(range(39)), "標題應該顯示 1.3 秒"
bottom = [(timed[k][240:] != bare[k][240:]).any() for k in range(len(bare))]
cuts = [0] + [k for k in range(1, len(bare)) if (bare[k] != bare[k - 1]).any()] + [len(bare)]
dated = [any(bottom[a:b]) for a, b in zip(cuts, cuts[1:])]
assert dated == [True, True, False, True, False, True], (dated, "沒有拍攝時間的照片不該出現日期")


# ---------------------------------------------------------------- 文字
def ink(image):
    rows, columns = np.nonzero((image != 90).any(2))
    return np.array([columns.min(), rows.min(), columns.max() + 1, rows.max() + 1])


def compare_text(text, font="", bold=True, size=8.0, color="#ffffff", w=1080, h=1920):
    """在灰底上各畫一次，比較位置、大小、筆畫粗細、外框與顏色。回傳（平均差、明顯不同的比例、置中誤差）。"""
    style = {"on": True, "secs": 0, "text": text, "font": font, "bold": bold, "size": size, "color": color}
    path = project({"w": w, "h": h, "fps": 1, "fill": "edge"}, texts={"title": style}, photos=[GREY],
                   audio={**AUDIO, "beats": [0, 1, 2]})
    ours = rust_frames(path, w, h)[0]
    items = OV.visible(PR.load(path)[0]["output"]["texts"], "", 0)
    fonts = OV._font(items[0][2], min(w, h))
    shift = (QFontMetricsF(fonts).horizontalAdvance(text) - drawn_width(fonts, text)) / 2
    items[0][2]["x"] += shift / w                       # 扣掉 Python 的置中誤差，才比得出字形
    theirs = OV.Layers(w, h).apply(np.full((h, w, 3), 90, np.uint8), items)
    label = (text, font, bold, size, color)
    a, b = ink(theirs), ink(ours)
    assert np.abs(a - b).max() <= 3, (label, "位置或大小不同", a, b)
    area = tuple(slice(min(a[k], b[k]), max(a[k + 2], b[k + 2])) for k in (1, 0))
    gap = np.abs(theirs[area].astype(np.int16) - ours[area]).max(2)
    letter = np.array([int(color[k:k + 2], 16) for k in (5, 3, 1)])
    bright = max(letter) / 2 + min(letter) / 2 > 0.35 * 255
    border = np.array([90 * 105 / 255] * 3 if bright else [255 * 170 / 255 + 90 * 85 / 255] * 3)
    for part, value in (("文字", letter), ("外框", border)):
        count = [int((np.abs(image[area] - value).max(2) <= 8).sum()) for image in (theirs, ours)]
        assert min(count) > 0.92 * max(count) - 40, (label, part, "的顏色不同", count)
    for sign in (1, -1):                                # 連同字緣半透明的像素一起加總，筆畫或外框粗一點就看得出來
        total = [int(np.clip(sign * (image[area].astype(np.int32) - 90), 0, None).sum()) for image in (theirs, ours)]
        assert min(total) > 0.97 * max(total) - 9000, (label, "筆畫或外框的粗細不同", total)
    return float(gap.mean()), float((gap > 64).mean()), abs(shift)


print("比較文字")
path = TMP / "灰底.png"
Image.new("RGB", (640, 480), (90, 90, 90)).save(path)
GREY = {**PHOTOS[0], "path": str(path), "name": path.name}
if WINDOWS:
    installed, rows = set(QFontDatabase.families()), []
    # 有粗體、沒有粗體、只有粗體、靠微調指令成形、舊式名稱，以及不存在的字型
    wanted = ["", "Segoe UI", "Arial", "Times New Roman", "Impact", "Arial Black", "Segoe UI Light", "Microsoft JhengHei",
              "PMingLiU", "DFKai-SB", "Calibri", "這個字型不存在"]
    names = [name for name in wanted if not name or name in installed or name == wanted[-1]]
    for font in names:
        for bold in (True, False):
            for text in ("Trip 2025", "AVATAR Type", "台北旅行 Trip 1", "カメラ ★"):
                if font == "" and not all(QFontMetricsF(OV._font({"font": "", "size": 8, "bold": bold}, 1080)).inFont(c) for c in text):
                    continue                            # 系統字型缺的字，Rust 刻意選比較好看的字型補
                rows.append((*compare_text(text, font, bold), font, bold, text))
    for more in ({"size": 3.0}, {"size": 20.0}, {"color": "#102a66"}, {"color": "#ff3355"}, {"w": 1280, "h": 720}):
        rows.append((*compare_text("旅行 Trip", "Arial", **more), "Arial", True, str(more)))
    if "Segoe UI Variable Display Light" in installed:      # 可變字型的樣式沒有粗體時，拿檔案預設的樣式加粗
        rows.append((*compare_text("Trip 2025", "Segoe UI Variable Display Light"), "可變字型", True, ""))
    worst = max(rows)
    assert worst[0] < 4 and max(row[1] for row in rows) < 0.01, worst
    print(f"  {len(names)} 種字型、{len(rows)} 種寫法：文字範圍內平均差 {np.mean([row[0] for row in rows]):.2f}（最高 {worst[0]:.2f}），"
          f"差超過 64 的像素最多 {100 * max(row[1] for row in rows):.2f}%；Python 的置中誤差最多 {max(row[2] for row in rows):.1f} 像素")
else:
    print("  其他系統的字型引擎不同，只檢查得到文字")
    assert (rust_frames(project(texts={"title": TITLE}), 180, 320)[0] != bare[0]).any()


# ---------------------------------------------------------------- 真正輸出的影片
def decode(path, w, h):
    raw = subprocess.run([FF, "-v", "error", "-i", str(path), "-vf", "scale=in_color_matrix=bt709:in_range=tv:out_range=pc",
                          "-f", "rawvideo", "-pix_fmt", "bgr24", "-"], capture_output=True, check=True).stdout
    return np.frombuffer(raw, np.uint8).reshape(-1, h, w, 3)


def loudness(path, step=400):
    """每 0.05 秒的音量，以原本的音樂為 1。"""
    raw = subprocess.run([FF, "-v", "error", "-i", str(path), "-vn", "-ac", "1", "-ar", "8000", "-f", "s16le", "-"],
                         capture_output=True, check=True).stdout
    data = np.frombuffer(raw, np.int16).astype(float)
    return np.sqrt((data[:len(data) // step * step].reshape(-1, step) ** 2).mean(1)) / (20000 / 2 ** 0.5), len(data) / 8000


def streams(path):
    """影音規格；位元率與大小會隨內容變動，不比較。"""
    text = subprocess.run([FF, "-hide_banner", "-i", str(path)], capture_output=True, encoding="utf-8", errors="replace").stderr
    lines = [line.strip() for line in text.splitlines() if "Stream #" in line]
    return [re.sub(r"\d+ kb/s", "", line) for line in lines]


def psnr(a, b):
    return 10 * np.log10(65025 / np.maximum(1e-3, ((a.astype(np.float32) - b) ** 2).mean((1, 2, 3))))


def switches(video):
    return [k for k in range(1, len(video)) if np.abs(video[k].astype(np.int16) - video[k - 1]).mean() > 6]


print("比較輸出的 MP4")
FADE = {"on": True, "in": 0.5, "out": 1.5}
theirs_file, ours_file = TMP / "py.mp4", TMP / "rs.mp4"
for name, output, plan, texts in (
    ("靜態、24 fps", {"fps": 24}, {}, None),
    ("靜態、60 fps、限時標題", {"fps": 60}, {"fade": FADE}, {"title": TITLE}),
    ("全部效果、30 fps", {}, {"fx": ALL, "fade": FADE}, {"title": {**TITLE, "secs": 0.0}, "date": DATE}),
):
    path, still = project(output, plan, texts), "fx" not in plan
    spans = python(path, theirs_file)
    encoder, frames, _ = rust(path, ours_file)
    a, b, raw = decode(theirs_file, 180, 320), decode(ours_file, 180, 320), rust_frames(path, 180, 320)
    fps, total = output.get("fps", 30), spans[-1][1]
    assert (encoder, frames) == ("x264", round(total * fps)) and len(b) == len(raw) == frames, (encoder, len(b), frames)
    # Python 用秒數截斷，片長不是整數格時會少最後一格；靜態影片的切點也由 FFmpeg 換算，會差一格。
    assert frames - 1 <= len(a) <= frames, (len(a), frames)
    # 聲音現在一律混成 48 kHz 立體聲，前一版照原本的取樣率。
    assert streams(theirs_file)[0] == streams(ours_file)[0], (streams(theirs_file), streams(ours_file))
    assert "aac" in streams(ours_file)[1] and "48000 Hz, stereo" in streams(ours_file)[1], streams(ours_file)
    assert all(tag in streams(ours_file)[0] for tag in ("h264", "yuv420p(tv, bt709", f"{fps} fps"))
    own = psnr(b, raw)
    assert own.min() > 33, (name, own.min())
    agree = np.ones(min(len(a), frames), bool)
    if still:
        # 切點是第一個不早於拍點的影格。
        planned = [int(np.ceil(end * fps - 1e-6)) for _, end in spans[:-1]]
        assert switches(b) == planned, (switches(b), planned)
        assert len(switches(a)) == len(planned) and np.abs(np.subtract(switches(a), planned)).max() <= 1, (switches(a), planned)
        for k in planned:
            agree[max(0, k - 1):k + 1] = False
    # 小字的反鋸齒差異比編碼誤差大，文字已經在沒有壓縮的畫格比過，這裡只看標題和日期以外的部分。
    rows = slice(100, 240) if texts else slice(None)
    both = psnr(a[:len(agree), rows], b[:len(agree), rows])[agree]
    assert both.min() > 36, (name, both.min())
    (va, sa), (vb, sb) = loudness(theirs_file), loudness(ours_file)
    n = min(len(va), len(vb)) - 1
    fade = (FADE["in"], FADE["out"]) if "fade" in plan else (0, 0)
    gain = np.array([P.fade_gain((k + 0.5) * 0.05, *fade, total) for k in range(n)])
    assert abs(sa - sb) < 0.06 and abs(sb - total) < 0.06, (sa, sb, total)
    # 前一版是單聲道，現在是立體聲，壓縮的誤差不同。
    assert np.abs(vb[1:n] - gain[1:]).max() < 0.03 and np.abs(va[1:n] - vb[1:n]).max() < 0.03, name
    print(f"  {name}：{frames} 格，兩版的 PSNR 最低 {both.min():.1f} dB，音量和淡化曲線最多差 {np.abs(vb[1:n] - gain[1:]).max():.3f}")


# ---------------------------------------------------------------- 顯示卡編碼
print("顯示卡編碼")
path = project({"w": 360, "h": 640, "crf": 18}, {"fx": ALL, "fade": FADE})
raw = rust_frames(path, 360, 640)
rust(path, ours_file)
cpu, tags = decode(ours_file, 360, 640), streams(ours_file)
report = E.detect(FF)
chosen = report.encoder and next(arg for arg in report.encoder.args(18, 30, False) if arg.startswith("h264_"))[5:]
for name in ("auto", "nvenc", "amf", "qsv", "videotoolbox", "vulkan"):
    used, frames, log = rust(path, ours_file, "--encoder", name)
    video = decode(ours_file, 360, 640)
    assert len(video) == frames == len(raw) and streams(ours_file) == tags, (name, streams(ours_file), tags)
    if name == "auto":
        assert used == (chosen or "x264"), (used, chosen, "兩版應該選到同一個編碼器")
    elif used != name:
        assert used == "x264" and "改用處理器" in log and np.array_equal(video, cpu), (name, used, log)
        print(f"  {name}：這台電腦不能用，自動改用處理器，畫面和直接用 x264 相同")
        continue
    assert psnr(video, raw).min() > psnr(cpu, raw).min() - 4, name
    print(f"  {name}：使用 {used}，和原始畫格的 PSNR 最低 {psnr(video, raw).min():.1f} dB（x264 {psnr(cpu, raw).min():.1f} dB）")


# ---------------------------------------------------------------- 不能輸出的專案
def refuses(reason, path, output=TMP / "不該出現.mp4", *options):
    result = run("render-project", *options, FF, path, output)
    assert result.returncode and reason in result.stderr and not result.stdout, (reason, result.stderr)


lost = copy.deepcopy(PHOTOS)
lost[1]["path"] = str(TMP / "不見了.png")
refuses("不見了.png", project(photos=lost))
blank = copy.deepcopy(PHOTOS)
for key in ("cx", "cy", "r", "conf", "method"):
    blank[2].pop(key)
refuses(f"主體圓：\n{blank[2]['name']}", project(photos=blank))
refuses("拍點", project(audio={**AUDIO, "beats": []}))
silent = TMP / "沒有音樂.mp4"
result = run("render-project", FF, project(audio=None), silent)
assert result.returncode == 0 and len(streams(silent)) == 1, "現在沒有音樂也能輸出，只有畫面"
refuses("沒有要輸出的照片", project(photos=[{**one, "skip": True} for one in PHOTOS]))
refuses("沒有這種編碼器", project(), TMP / "不該出現.mp4", "--encoder", "nope")
ours_file.write_bytes(b"keep")
refuses("已存在", project(), ours_file)
assert ours_file.read_bytes() == b"keep"
assert not list(TMP.glob("不該出現*")) and not list(TMP.glob(".mirrorbeat-export-*")), "失敗後留下了檔案"
print("缺素材、沒有主體圓、沒有拍點都會說明原因，不覆寫既有檔案")

assert not window.isVisible()
window._mark_clean()
window.close()
HK.close_session()
shutil.rmtree(TMP, ignore_errors=True)
print("\n全部通過")
