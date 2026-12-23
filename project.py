"""
專案存檔（.mbproj，內容是 JSON）。

存兩種東西：
  1. 編輯結果 —— 每張照片量到的鏡面圓、目標圓、輸出參數、音樂片段與已分析好的拍點。
     所以開舊檔不用重跑偵測，也不用重新分析音樂。
  2. 素材本身 —— 預設會把照片、擷取出來的音訊，以及**完整的原始音源**（讓你之後還能回去
     重新框選段落）原檔複製到 `<專案名>_assets/` 裡（逐位元組複製，
     不轉檔不壓縮）。原始檔之後被搬走、改名、刪掉，或暫存目錄被清掉，專案仍然開得起來。

路徑同時記錄打包後的相對路徑與原始絕對路徑：開檔時先找打包副本，沒有才退回原始位置。
"""
import json
import math
import os
import re
import shutil
from datetime import datetime
from pathlib import Path, PureWindowsPath

from fx import DEFAULT as FX_DEFAULT
from overlay import DEFAULT as TEXT_DEFAULT
from pipeline import AUDIO_EXT, IMG_EXT

FORMAT = "mirror-beat-edit"
VERSION = 4
SUFFIX = ".mbproj"
ASSETS = "_assets"
MAX_SIZE = 64 << 20          # 正常的專案檔不到 1 MB


def from_argv(argv):
    """命令列裡的專案檔（雙擊 .mbproj 時 Windows 會把路徑丟進來）。"""
    from pathlib import Path as _P
    return [a for a in argv
            if not a.startswith("-") and a.lower().endswith(SUFFIX) and _P(a).exists()]


def bundle_dir(path):
    """素材資料夾：foo.mbproj -> foo_assets/"""
    path = Path(path)
    return path.with_name(path.stem + ASSETS)


def _rel(p, base):
    try:
        return Path(p).resolve().relative_to(base).as_posix()
    except (ValueError, OSError):
        return None


def _same_file(a, b):
    try:
        sa, sb = a.stat(), b.stat()
    except OSError:
        return False
    return sa.st_size == sb.st_size and int(sa.st_mtime) == int(sb.st_mtime)


def _copy_in(src, dst_dir, name):
    """複製到素材資料夾；已經是同一份就不重複複製。回傳 (目的路徑, 這次複製了幾個位元組)。"""
    dst = dst_dir / name
    if dst.exists() and _same_file(Path(src), dst):
        return dst, 0
    dst_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)
    return dst, dst.stat().st_size


_SEQ = re.compile(r"^\d{4}_")
_OURS = re.compile(r"^(\d{4}_.+|(audio|source)\.\w+)$")


def _safe_name(i, src):
    """照片用序號開頭，排序一目了然，也避免不同資料夾的同名檔互相蓋掉。"""
    stem = "".join(ch for ch in Path(src).stem if ch not in '<>:"/\\|?*').strip() or "file"
    stem = _SEQ.sub("", stem)      # 重存已打包的素材時不要再疊一層序號
    return f"{i:04d}_{stem}{Path(src).suffix.lower()}"


def _allowed(p, base):
    """
    專案檔可能是別人給的，裡面的路徑不能照單全收：光是檢查 \\\\主機\\分享 存不存在，
    Windows 就會向對方送出登入憑證。只有專案本身就放在同一台主機上時才接受網路路徑。
    """
    s = str(p).replace("/", "\\")
    if not s.startswith("\\\\"):
        return True
    if s[2:4] in ("?\\", ".\\"):
        return False
    host = lambda x: x.replace("/", "\\")[2:].split("\\")[0].lower()
    b = str(base).replace("/", "\\")
    return b.startswith("\\\\") and host(b) == host(s)


def _resolve(entry, base, exts):
    """
    打包副本優先（原檔搬家或刪掉也還在），找不到才退回存檔當下的絕對路徑。
    打包副本一定要在專案資料夾裡；兩者都只接受 exts 這些副檔名，存檔時才不會把
    專案檔指到的其他私人檔案一起打包進去。
    """
    rel, ap = entry.get("rel"), entry.get("path")
    if isinstance(rel, str) and rel:
        r = PureWindowsPath(rel)            # 兩種斜線都認得，在任何平台都用同一套規則檢查
        if not (r.drive or r.root or rel.startswith("/") or ".." in r.parts) \
                and r.suffix.lower() in exts and (base / rel).exists():
            return base / rel
    if isinstance(ap, str) and ap and _allowed(ap, base) \
            and Path(ap).suffix.lower() in exts and Path(ap).exists():
        return Path(ap)
    return None


# ---------------------------------------------------------------- 檢查專案檔內容

def _num(v, lo, hi, default):
    """數字夾在合理範圍內；不是有限的數字就用預設值。"""
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        return default
    return max(lo, min(hi, v))


def _int(v, lo, hi, default):
    v = _num(v, lo, hi, default)
    return int(v) if v is not None else None


def _dict(v):
    return v if isinstance(v, dict) else {}


def _str(v, n, default=""):
    return v[:n] if isinstance(v, str) else default


def _pick(v, options, default):
    return v if v in options else default


def _clean_photo(e):
    e = dict(e)
    circle = [_num(e.get(k), -1e6, 1e6, None) for k in ("cx", "cy", "r")]
    if None in circle or circle[2] < 1:      # 圓不合理就當作沒偵測過，開檔後會重新偵測
        circle = [None] * 3
    e["cx"], e["cy"], e["r"] = circle
    e["name"] = _str(e.get("name"), 255) or None
    e["method"] = _str(e.get("method"), 40)
    e["conf"] = _num(e.get("conf"), 0, 1, 0.0)
    e["beats"] = _int(e.get("beats"), 0, 64, None) or None
    e["skip"] = bool(e.get("skip"))
    return e


def _clean_audio(e):
    e = dict(e)
    e["label"] = _str(e.get("label"), 500)
    e["bpm"] = _num(e.get("bpm"), 1, 1000, None)
    e["bpm_hint"] = _num(e.get("bpm_hint"), 0, 400, 0.0)
    e["duration"] = _num(e.get("duration"), 0, 86400, 0.0)
    sel = e.get("sel")
    ok = isinstance(sel, list) and len(sel) == 2 and None not in [_num(v, 0, 86400, None) for v in sel]
    e["sel"] = sel if ok else None
    beats = e.get("beats")
    beats = [_num(b, 0, 86400, None) for b in beats[:200000]] if isinstance(beats, list) else []
    if None in beats or beats != sorted(beats) or not e["bpm"] or not e["duration"]:
        beats = []                           # 開檔後會提示重新分析
    e["beats"] = beats
    return e


def _clean_text(e, base):
    return {**base, "on": bool(e.get("on")), "bold": bool(e.get("bold", base["bold"])),
            "font": _str(e.get("font"), 100), "size": _num(e.get("size"), 1, 40, base["size"]),
            "color": e["color"] if re.fullmatch(r"#[0-9a-fA-F]{6}", _str(e.get("color"), 9))
            else base["color"],
            "x": _num(e.get("x"), 0, 1, base["x"]), "y": _num(e.get("y"), 0, 1, base["y"]),
            **({"text": _str(e.get("text"), 500), "secs": _num(e.get("secs"), 0, 600, base["secs"])}
               if "text" in base else
               {"format": _str(e.get("format"), 100, base["format"])})}


def _clean_output(o):
    tf = o.get("target_frac")
    tf = [_num(v, -10, 10, None) for v in tf] if isinstance(tf, list) and len(tf) == 3 else [None]
    texts = _dict(o.get("texts"))
    return {"w": _int(o.get("w"), 64, 7680, 1080), "h": _int(o.get("h"), 64, 7680, 1920),
            "fill": _pick(o.get("fill"), ("blur", "black", "edge"), "blur"),
            "fps": _int(o.get("fps"), 10, 60, 30), "crf": _int(o.get("crf"), 0, 51, 18),
            "target_frac": None if None in tf or tf[2] <= 0.001 else tf,
            "texts": {k: _clean_text(_dict(texts.get(k)), v) for k, v in TEXT_DEFAULT.items()}}


def _clean_plan(p):
    fx, fade = _dict(p.get("fx")), _dict(p.get("fade"))
    return {"mode": _pick(p.get("mode"), (0, 1), 0),
            "beats_per_image": _int(p.get("beats_per_image"), 1, 32, 2),
            "offset": _int(p.get("offset"), 0, 512, 0), "step": _num(p.get("step"), 0.05, 10, 0.5),
            "fit": bool(p.get("fit", True)), "fill_audio": bool(p.get("fill_audio")),
            "fx": {"on": bool(fx.get("on")),
                   "zoom": _num(fx.get("zoom"), 0, 30, FX_DEFAULT["zoom"]),
                   "flash": _num(fx.get("flash"), 0, 80, FX_DEFAULT["flash"]),
                   "when": _pick(fx.get("when"), ("beat", "cut"), FX_DEFAULT["when"]),
                   "trans": _pick(fx.get("trans"), ("none", "fade", "slide"), "none"),
                   "trans_len": _num(fx.get("trans_len"), 0.03, 2, FX_DEFAULT["trans_len"])},
            "fade": {"on": bool(fade.get("on")), "in": _num(fade.get("in"), 0, 20, 0.5),
                     "out": _num(fade.get("out"), 0, 20, 1.5)}}


def _read(path):
    """讀出 JSON 並確認是本程式的專案檔；內容不對一律丟 ValueError。"""
    if path.stat().st_size > MAX_SIZE:
        raise ValueError("專案檔大得不合理，可能已經損壞")
    try:
        d = json.loads(path.read_text(encoding="utf-8"))
    except (RecursionError, UnicodeDecodeError, json.JSONDecodeError) as e:
        raise ValueError("專案檔損壞，讀不出內容") from e
    if not isinstance(d, dict) or d.get("format") != FORMAT:
        raise ValueError("不是本程式的專案檔")
    if _int(d.get("version"), 0, 10**9, 0) > VERSION:
        raise ValueError(f"專案檔版本 {d.get('version')} 比程式新，請更新程式")
    photos = d.get("photos")
    d["photos"] = [e for e in photos if isinstance(e, dict)] if isinstance(photos, list) else []
    d["audio"] = d["audio"] if isinstance(d.get("audio"), dict) else None
    return d


def dump(data, path, bundle=True, progress=None):
    """
    寫出專案。bundle=True 時把素材原檔複製進 <專案名>_assets/。

    回傳 (專案路徑, 打包檔數, 這次複製的位元組數)。
    """
    path = Path(path)
    base = path.resolve().parent
    adir = bundle_dir(path)
    copied = n_assets = 0
    keep = set()

    def take(src, name):
        """回傳這個素材要寫進 json 的 rel。"""
        nonlocal copied, n_assets
        src = Path(src)
        if not bundle or not src.exists():
            return _rel(src, base)
        dst, grew = _copy_in(src, adir, name)
        copied += grew
        n_assets += 1
        keep.add(dst.name)
        if progress:
            progress(f"打包素材 {n_assets}：{dst.name}")
        return _rel(dst, base)

    out = {
        "format": FORMAT,
        "version": VERSION,
        "saved": datetime.now().isoformat(timespec="seconds"),
        "bundled": bool(bundle),
        "output": data["output"],
        "plan": data["plan"],
        "audio": None,
        "photos": [],
    }

    for i, ph in enumerate(data["photos"], 1):
        e = dict(ph)
        src = Path(ph["path"])
        e["path"] = str(src.resolve()) if src.exists() else str(src)
        e["rel"] = take(src, _safe_name(i, src))
        out["photos"].append(e)

    au = data.get("audio")
    if au and au.get("path"):
        e = dict(au)
        src = Path(au["path"])
        e["path"] = str(src.resolve()) if src.exists() else str(src)
        e["rel"] = take(src, "audio" + src.suffix.lower())
        # 連「整首原始音源」一起打包，之後才能回去重新框選段落
        if au.get("source"):
            ssrc = Path(au["source"])
            e["source"] = str(ssrc.resolve()) if ssrc.exists() else str(ssrc)
            e["source_rel"] = take(ssrc, "source" + ssrc.suffix.lower()) if ssrc.exists() else None
        out["audio"] = e

    # 清掉上次打包、這次已經用不到的素材，免得資料夾無限長大
    if bundle and adir.exists():
        for f in adir.iterdir():
            # 只清自己命名的檔案：資料夾剛好同名時，裡面可能有使用者自己的東西
            if f.is_file() and f.name not in keep and _OURS.match(f.name):
                try:
                    f.unlink()
                except OSError:
                    pass

    # 先寫到旁邊再換名：寫到一半當機或磁碟滿了，也不會毀掉原本的專案檔
    tmp = path.with_name(path.name + ".tmp")
    try:
        tmp.write_text(json.dumps(out, ensure_ascii=False, indent=2), encoding="utf-8")
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)
    return path, n_assets, copied


def load(path):
    """
    回傳 (資料, 找不到的檔案清單)。路徑已解析成實際存在的那一份，
    數值也都夾在程式接受的範圍內，之後不必再檢查。
    """
    path = Path(path)
    base = path.resolve().parent
    d = _read(path)
    d["output"], d["plan"] = _clean_output(_dict(d.get("output"))), _clean_plan(_dict(d.get("plan")))

    missing = []
    name = lambda e: _str(e.get("path"), 500) or _str(e.get("rel"), 500) or "?"
    photos = []
    for e in d["photos"]:
        p = _resolve(e, base, IMG_EXT)
        if p is None:
            missing.append(name(e))
            continue
        photos.append({**_clean_photo(e), "path": str(p)})
    d["photos"] = photos

    au = d["audio"]
    if au:
        p = _resolve(au, base, AUDIO_EXT)
        if p is None:
            missing.append(name(au))
            d["audio"] = None
        else:
            sp = _resolve({"rel": au.get("source_rel"), "path": au.get("source")}, base, AUDIO_EXT)
            d["audio"] = {**_clean_audio(au), "path": str(p), "source": str(sp) if sp else None}
    return d, missing


def audit(path):
    """
    檢查一個專案檔的素材是否都還在，不實際載入。
    回傳 {"total", "bundled", "external", "missing": [...]}。
    """
    path = Path(path)
    base = path.resolve().parent
    d = _read(path)
    rep = {"total": 0, "bundled": 0, "external": 0, "missing": []}
    entries = [(e, IMG_EXT) for e in d["photos"]]
    au = d["audio"]
    if au:
        entries.append((au, AUDIO_EXT))
        if au.get("source") or au.get("source_rel"):
            entries.append(({"rel": au.get("source_rel"), "path": au.get("source")}, AUDIO_EXT))
    for e, exts in entries:
        rep["total"] += 1
        p = _resolve(e, base, exts)
        if p is None:
            rep["missing"].append(_str(e.get("path"), 500) or _str(e.get("rel"), 500) or "?")
            continue
        rel = _rel(p, base)
        rep["bundled" if rel and Path(rel).parts[0].endswith(ASSETS) else "external"] += 1
    return rep
