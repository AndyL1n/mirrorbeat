"""
音樂來源處理：YouTube 下載、波形取樣、區間擷取。

播放預覽交給 Qt（gui.py），這裡只負責產生檔案與資料。
"""

import filecmp
import json
import os
import re
import shutil
import subprocess
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import numpy as np

import pipeline as P


def cache_dir():
    d = P.private_temp() / "mirrorbeat_audio"
    d.mkdir(parents=True, exist_ok=True)
    return d


def cache_stats():
    """回傳 (檔案數, 位元組)：下載與擷取出來的音訊暫存。"""
    d = cache_dir()
    files = [f for f in d.glob("*") if f.is_file()]
    return len(files), int(sum(f.stat().st_size for f in files))


def clear_cache(keep=()):
    """刪掉音訊暫存，回傳 (刪掉幾個, 釋放位元組, 刪不掉的檔名)。keep 是目前專案正在用的檔案。"""
    n = freed = 0
    stuck = []
    keep = {os.path.normcase(os.path.abspath(k)) for k in keep if k}
    for f in list(cache_dir().glob("*")):
        if not f.is_file() or os.path.normcase(os.path.abspath(f)) in keep:
            continue
        try:
            sz = f.stat().st_size
            f.unlink()
        except OSError:
            stuck.append(f.name)      # 還被播放器開著就會卡住，略過不當成錯誤
        else:
            n += 1
            freed += sz
    return n, freed, stuck


# ---------------------------------------------------------------- YouTube

YT_HOSTS = ("youtube.com", "youtu.be", "youtube-nocookie.com")


def looks_like_url(text):
    return bool(re.match(r"https?://", (text or "").strip(), re.I))


def is_youtube(text):
    """真的看主機名稱，不能只看網址裡有沒有出現 youtube.com 這串字。"""
    try:
        u = urlsplit((text or "").strip())
        host = (u.hostname or "").lower()
    except ValueError:
        return False
    return u.scheme in ("http", "https") and not u.username and \
        any(host == h or host.endswith("." + h) for h in YT_HOSTS)


def video_id(text):
    """YouTube 連結裡的影片代號；認不出來就回空字串。"""
    if not is_youtube(text):
        return ""
    u = urlsplit(text.strip())
    parts = [p for p in u.path.split("/") if p]
    if u.hostname.lower().endswith("youtu.be"):
        vid = parts[0] if parts else ""
    elif len(parts) > 1 and parts[0] in ("shorts", "embed", "live", "v"):
        vid = parts[1]
    else:
        vid = parse_qs(u.query).get("v", [""])[0]
    return vid if re.fullmatch(r"[\w-]{11}", vid) else ""


def work_name(title, a, b):
    """擷取片段在暫存區的檔名。"""
    stem = "".join(ch for ch in (title or "audio") if ch.isalnum() or ch in " -_")[:40].strip()
    return f"{stem or 'audio'}_{a:.2f}-{b:.2f}.wav"


def work_copy(src, name):
    """複製一份到暫存區給目前的專案用，之後素材庫的檔案改掉或刪掉都不影響專案。"""
    dst = cache_dir() / name
    try:
        same = dst.stat().st_size == Path(src).stat().st_size and filecmp.cmp(dst, src, shallow=False)
    except OSError:
        same = False
    if not same:
        shutil.copyfile(src, dst)
    return dst


def download_audio(url, ffmpeg=None, outdir=None, progress=None):
    """
    用 yt-dlp 抓最佳音訊軌，保留原本的編碼：不會再壓縮一次，檔案也只有 wav 的十分之一左右。
    回傳 (路徑, 標題, 長度秒數)。
    """
    if not is_youtube(url):
        raise ValueError("只支援 YouTube 的連結")
    os.environ["YTDLP_NO_PLUGINS"] = "1"        # 不載入使用者電腦上來路不明的外掛
    import yt_dlp

    outdir = Path(outdir or cache_dir())
    outdir.mkdir(parents=True, exist_ok=True)

    def hook(d):
        if not progress:
            return
        if d.get("status") == "downloading":
            total = d.get("total_bytes") or d.get("total_bytes_estimate")
            got = d.get("downloaded_bytes") or 0
            if total:
                progress(f"下載中… {got * 100 / total:.0f}%")
            else:
                progress(f"下載中… {got / 1e6:.1f} MB")
        elif d.get("status") == "finished":
            progress("下載完成，轉檔中…")

    opts = {
        "format": "bestaudio/best",
        "outtmpl": str(outdir / "%(id)s.%(ext)s"),
        "quiet": True,
        "no_warnings": True,
        "noprogress": True,
        "noplaylist": True,                      # 只要這一首，不要整個播放清單
        "allowed_extractors": ["youtube.*"],     # 轉址到別的網站時不跟過去
        "progress_hooks": [hook],
        "postprocessors": [{
            "key": "FFmpegExtractAudio",
            "preferredcodec": "best",
        }],
    }
    if ffmpeg:
        opts["ffmpeg_location"] = str(Path(ffmpeg).parent)

    # YouTube 會對「看起來不像瀏覽器」的連線回 403：格式列得出來，實際抓媒體就被擋。
    # 用 curl_cffi 模擬瀏覽器的 TLS/HTTP2 指紋就能正常下載；
    # 沒裝 curl_cffi 時退回原本的請求方式（可能會失敗，錯誤訊息會說明）。
    attempts = []
    try:
        from yt_dlp.networking.impersonate import ImpersonateTarget
        attempts = [{"impersonate": ImpersonateTarget("chrome")},
                    {"impersonate": ImpersonateTarget("safari")}]
    except Exception:
        pass
    attempts.append({})

    info = None
    last = None
    for extra in attempts:
        try:
            with yt_dlp.YoutubeDL({**opts, **extra}) as ydl:
                info = ydl.extract_info(url, download=True)
            break
        except P.Cancelled:
            raise
        except Exception as e:
            last = e
            if progress:
                progress("換個連線方式重試…")
    if info is None:
        raise RuntimeError(
            "下載失敗：" + str(last) +
            "\n\n若是 HTTP 403，通常是 YouTube 擋掉非瀏覽器連線，"
            "請確認已安裝 curl_cffi（pip install curl_cffi）。")

    if info.get("_type") == "playlist":
        info = info["entries"][0]
    vid = info["id"]
    title = info.get("title") or vid
    dur = float(info.get("duration") or 0.0)

    hits = sorted((f for f in outdir.iterdir() if f.stem == vid and f.suffix.lower() in P.AUDIO_EXT),
                  key=lambda f: -f.stat().st_mtime)
    if not hits:
        raise RuntimeError("下載後找不到音訊檔")
    return hits[0], title, dur


# ---------------------------------------------------------------- 波形

def waveform(path, ffmpeg="ffmpeg", buckets=2400, sr=8000):
    """
    回傳 (peaks, duration)。peaks 形狀 (buckets, 2)，每格為該區間的 (最小值, 最大值)。
    只用 8kHz 單聲道解碼，畫波形綽綽有餘又快。
    """
    cmd = [str(ffmpeg), "-v", "error", *P.ff_input(path),
           "-f", "f32le", "-acodec", "pcm_f32le", "-ac", "1", "-ar", str(sr), "-"]
    proc = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, **P._no_window())
    if proc.returncode != 0:
        raise RuntimeError("ffmpeg 解碼失敗: " + proc.stderr.decode("utf-8", "replace").strip())
    y = np.frombuffer(proc.stdout, dtype=np.float32)
    if y.size == 0:
        raise RuntimeError("音訊檔沒有可用的聲音資料")

    duration = y.size / sr
    n = min(buckets, y.size)
    edges = np.linspace(0, y.size, n + 1).astype(np.int64)
    peaks = np.zeros((n, 2), dtype=np.float32)
    for i in range(n):
        seg = y[edges[i]:edges[i + 1]]
        if seg.size:
            peaks[i] = (seg.min(), seg.max())
    m = float(np.abs(peaks).max()) or 1.0
    return peaks / m, duration


def probe_duration(path, ffmpeg="ffmpeg"):
    ffprobe = P.ffmpeg_sibling(ffmpeg, "ffprobe")
    if not ffprobe:
        return None
    out = subprocess.run([ffprobe, "-v", "error", "-show_entries", "format=duration",
                          "-of", "json", *P.ff_input(path)],
                         stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, **P._no_window())
    try:
        return float(json.loads(out.stdout.decode("utf-8"))["format"]["duration"])
    except Exception:
        return None


# ---------------------------------------------------------------- 擷取

def extract(src, start, end, out_path, ffmpeg="ffmpeg", fade=0.0):
    """
    擷取 [start, end) 區間成 wav。-ss 放在 -i 之前做快速 seek，
    再用 -t 控制長度；輸出 PCM 以免二次壓縮影響拍點分析。
    """
    dur = max(0.05, float(end) - float(start))
    cmd = [str(ffmpeg), "-y", "-v", "error",
           "-ss", f"{float(start):.3f}", *P.ff_input(src), "-t", f"{dur:.3f}"]
    if fade and fade > 0:
        f = min(fade, dur / 2)
        cmd += ["-af", f"afade=t=in:st=0:d={f:.3f},afade=t=out:st={dur - f:.3f}:d={f:.3f}"]
    cmd += ["-ac", "2", "-ar", "44100", "-c:a", "pcm_s16le", str(out_path)]
    proc = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, **P._no_window())
    if proc.returncode != 0:
        raise RuntimeError("擷取失敗: " + proc.stderr.decode("utf-8", "replace").strip())
    return Path(out_path)
