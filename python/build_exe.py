"""
打包前一版（Python）的執行檔：  python python/build_exe.py　（現在的程式用 scripts/build.py 打包）
產出：python/dist/MirrorBeat/（整個資料夾）與 python/dist/MirrorBeat-<版本>-<平台>.zip、.sha256

預設是資料夾版。單一執行檔每次啟動都要把上百個 DLL 解壓到暫存再執行，
防毒軟體會把這種行為當成來路不明的安裝程式，被強制關閉時還會留下殘骸。

選項
  --with-ffmpeg    連 ffmpeg、ffprobe 一起放進去，完全免安裝（注意 ffmpeg 自己的授權）
  --onefile        仍要單一執行檔時使用（容易被防毒誤判，不建議拿來發行）
  --dist <資料夾>   換個輸出位置
  --sign <指紋>    用 Windows 憑證存放區裡的程式碼簽章憑證簽署（需要 signtool）
"""
import hashlib
import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path

from version import __version__

ROOT = Path(__file__).resolve().parent
REPO = ROOT.parent
NAME = "MirrorBeat"
WIN = sys.platform == "win32"


def opt(name):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else None


ONEFILE = "--onefile" in sys.argv
DIST = (ROOT / (opt("--dist") or "dist")).resolve()
BUILD = ROOT / "build"

# 用不到的模組：縮小體積，也少掉防毒看了會緊張的東西
# （例如 sqlite3 在這裡唯一的用途是 yt-dlp 讀取瀏覽器 cookie，本程式不使用那個功能）
EXCLUDES = [
    "librosa", "numba", "llvmlite", "scipy", "sklearn", "matplotlib", "pandas", "tkinter",
    "soundfile", "audioread", "resampy", "IPython", "pytest", "setuptools", "pip", "pydoc",
    "sqlite3", "cryptography", "PIL.ImageTk", "PIL._tkinter_finder",
    # PySide6 只需要 Core/Gui/Widgets/Multimedia（QtNetwork 是 Multimedia 的相依）
    "PySide6.QtQml", "PySide6.QtQuick", "PySide6.QtWebEngineCore", "PySide6.QtWebEngineWidgets",
    "PySide6.Qt3DCore", "PySide6.QtCharts", "PySide6.QtDataVisualization", "PySide6.QtOpenGL",
    "PySide6.QtPdf", "PySide6.QtSql", "PySide6.QtTest", "PySide6.QtDesigner",
]
# 模組排除了，但外掛的相依還是會把這些檔案帶進來
DROP = [r"opencv_videoio_ffmpeg", r"opengl32sw", r"Qt6(Pdf|Quick|Qml|VirtualKeyboard)",
        r"plugins[\\/]platforminputcontexts", r"qpdf\.", r"PySide6[\\/]translations"]

SPEC = '''# 由 build_exe.py 產生，不要直接修改
import re
from PyInstaller.utils.hooks import collect_all, collect_submodules
datas = [({assets!r} + "/icon.ico", "assets"), ({root!r} + "/mirrorbeat.marker", "assets")]
binaries = {extra!r}
hidden = collect_submodules("yt_dlp")
d, b, h = collect_all("curl_cffi")
datas += d; binaries += b; hidden += h
a = Analysis([{entry!r}], pathex=[{root!r}], binaries=binaries, datas=datas, hiddenimports=hidden,
             excludes={excludes!r}, noarchive=False)
drop = re.compile("|".join({drop!r}), re.I)
a.binaries = [x for x in a.binaries if not drop.search(x[0])]
a.datas = [x for x in a.datas if not drop.search(x[0])]
pyz = PYZ(a.pure)
common = dict(name={name!r}, console=False, upx=False, strip=False, icon={icon!r}, version={version!r})
if {onefile!r}:
    exe = EXE(pyz, a.scripts, a.binaries, a.datas, [], **common)
else:
    exe = EXE(pyz, a.scripts, [], exclude_binaries=True, **common)
    COLLECT(exe, a.binaries, a.datas, name={name!r}, upx=False, strip=False)
'''

VERSION_INFO = '''VSVersionInfo(
  ffi=FixedFileInfo(filevers={t}, prodvers={t}, mask=0x3f, flags=0, OS=0x40004, fileType=1, subtype=0),
  kids=[StringFileInfo([StringTable("040404B0", [
      StringStruct("CompanyName", "mirror-beat-edit"),
      StringStruct("FileDescription", "MirrorBeat - beat-synced photo video editor"),
      StringStruct("FileVersion", "{v}"), StringStruct("InternalName", "{n}"),
      StringStruct("OriginalFilename", "{n}.exe"), StringStruct("ProductName", "{n}"),
      StringStruct("ProductVersion", "{v}")])]),
    VarFileInfo([VarStruct("Translation", [0x0404, 1200])])])
'''


def ffmpeg_files():
    sys.path.insert(0, str(ROOT))
    import pipeline as P
    ff = P.find_ffmpeg()
    if not ff:
        sys.exit("找不到 ffmpeg，無法內附")
    files = [ff, P.ffmpeg_sibling(ff, "ffprobe")]
    print("內附：", *filter(None, files))
    return [(f, ".") for f in files if f]


def add_licenses(dst):
    """附上本專案與所有內含套件的授權條款；散布執行檔時必須一起提供。"""
    from importlib.metadata import distributions
    shutil.copytree(ROOT / "licenses", dst)
    for f in (REPO / "LICENSE", ROOT / "THIRD_PARTY_NOTICES.md"):
        shutil.copy2(f, dst)
    for p in (Path(sys.base_prefix) / "LICENSE.txt", Path(sys.base_prefix) / "LICENSE"):
        if p.is_file():
            shutil.copy2(p, dst / "Python.txt")
    for d in distributions():
        name = d.metadata["Name"]
        if name.lower() in ("pip", "setuptools", "wheel"):
            continue
        for f in d.files or ():
            if ".dist-info" in str(f) and re.match(r"(licen[sc]e|copying|notice)", f.name, re.I) \
                    and "Commercial" not in f.name and f.locate().is_file():
                sub = str(f).replace("\\", "/").split(".dist-info/", 1)[1].removeprefix("licenses/")
                out = dst / name / sub
                out.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(f.locate(), out)


def sign(path, thumb):
    tool = shutil.which("signtool")
    if not tool:
        sys.exit("找不到 signtool（Windows SDK 內附）")
    subprocess.run([tool, "sign", "/sha1", thumb, "/fd", "SHA256", "/td", "SHA256",
                    "/tr", "http://timestamp.digicert.com", str(path)], check=True)


def main():
    BUILD.mkdir(exist_ok=True)
    version = None
    if WIN:
        nums = tuple((list(map(int, __version__.split("."))) + [0, 0, 0])[:4])
        version = BUILD / "version_info.txt"
        version.write_text(VERSION_INFO.format(t=nums, v=__version__, n=NAME), encoding="utf-8")
    spec = BUILD / f"{NAME}.spec"
    spec.write_text(SPEC.format(
        assets=(REPO / "assets").as_posix(), entry=str(ROOT / "gui.py"), root=str(ROOT),
        extra=ffmpeg_files() if "--with-ffmpeg" in sys.argv else [], excludes=EXCLUDES, drop=DROP,
        name=NAME, icon=str(REPO / "assets" / "icon.ico"), onefile=ONEFILE,
        version=str(version) if version else None), encoding="utf-8")
    code = subprocess.call([sys.executable, "-m", "PyInstaller", "--noconfirm", "--clean",
                            "--distpath", str(DIST), "--workpath", str(BUILD), str(spec)], cwd=ROOT)
    if code:
        return code

    exe = NAME + (".exe" if WIN else "")
    out = DIST / exe if ONEFILE else DIST / NAME / exe
    if not ONEFILE:
        add_licenses(DIST / NAME / "licenses")
    if opt("--sign"):
        sign(out, opt("--sign"))
    if not ONEFILE:
        plat = {"win32": "windows", "darwin": "macos"}.get(sys.platform, sys.platform)
        pack = shutil.make_archive(str(DIST / f"{NAME}-{__version__}-{plat}-{platform.machine().lower()}"), "zip", DIST, NAME)
        digest = hashlib.sha256(Path(pack).read_bytes()).hexdigest()
        Path(pack + ".sha256").write_text(f"{digest}  {Path(pack).name}\n", encoding="ascii", newline="\n")
        print(f"{pack}\nSHA-256 {digest}")
    print(out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
