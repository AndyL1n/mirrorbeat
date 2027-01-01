"""
打包桌面程式：  python scripts/build.py
產出：dist/MirrorBeat/（整個資料夾）與 dist/MirrorBeat-<版本>-windows-<架構>.zip、.sha256

有 Microsoft 的 C++ 建置工具就用它，否則用目前的 GNU 工具鏈。壓縮檔會先解開並執行自檢，通過了才放進 dist。
只覆寫自己產生的檔案；資料夾裡的其他東西（例如自己放的 ffmpeg.exe）不會動到。

選項
  --dist <資料夾>    換個輸出位置
  --target <目標>    指定 Rust 的編譯目標，例如 x86_64-pc-windows-gnu
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import tomllib
import zipfile
from pathlib import Path

import licenses

ROOT = Path(__file__).resolve().parent.parent
NAME = "MirrorBeat"

# 每一台 Windows 10 與 11 都有的 DLL。出現清單以外的名稱時，先確認它是 Windows 內建的再加進來；
# vcruntime140、libgcc 這類要另外安裝的不行。
WINDOWS_DLLS = set("""
    advapi32 avrt bcrypt bcryptprimitives cfgmgr32 combase comctl32 comdlg32 crypt32 d3d11 d3d12 d3dcompiler_47 dbghelp
    dwmapi dwrite dxgi gdi32 imm32 iphlpapi kernel32 mmdevapi msvcrt ncrypt ntdll ole32 oleaut32 opengl32 propsys psapi
    rpcrt4 secur32 setupapi shcore shell32 shlwapi user32 userenv uxtheme version winhttp winmm ws2_32
""".split())

README = """MirrorBeat {version}

把多張照片裡的圓形主體對齊，依音樂的拍點剪成影片。

【開始使用】
1. 執行 MirrorBeat.exe。整個資料夾可以放在任何位置，不必安裝。
2. 第一次開啟時會詢問要不要安裝 FFmpeg，按「一鍵安裝」就好。讀取音樂和輸出影片都靠它。
3. 從 YouTube 匯入音樂需要的 yt-dlp 與 Deno，會在第一次下載時一起裝好。
4. 新素材預設完整放進畫面，不自動對齊；選取片段後按「偵測圓鏡」，成功才對齊。
這些免費程式都從官方的發行頁下載，沒有包在這個資料夾裡。

需要 64 位元的 Windows；目前只在 Windows 11 測試過。

【檢查這台電腦能不能正常使用】
在這個資料夾開啟命令提示字元，執行：
    start /wait MirrorBeat.exe --selftest report.json
report.json 開頭的 ok 是 true 就代表通過。過程中不會開視窗，也不會動到你的設定。

【資料放在哪裡】
設定、音樂素材庫與還沒存檔的備份放在 %LOCALAPPDATA%\\MirrorBeat，更新或移除程式都不會動到。
一鍵安裝的程式在裡面的 tools 資料夾，可以單獨刪掉，需要時再安裝一次。
更新時把新版解壓縮到新的資料夾，再刪掉舊的那個資料夾就好。

說明與原始碼：https://github.com/AndyL1n/mirrorbeat
本程式採用 MIT 授權（LICENSE.txt），第三方元件的授權在 licenses 資料夾。
"""


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def pick_target():
    """回傳編譯目標，以及它是不是工具鏈的預設。預設的不指定，才能沿用已經編好的檔案。"""
    host = re.search(r"^host: (\S+)", run("rustc", "-vV"), re.M)[1]
    msvc = host.replace("-gnu", "-msvc")
    if msvc != host and Path(run("rustc", "--print", "target-libdir", "--target", msvc).strip()).is_dir():
        finder = Path(os.environ.get("ProgramFiles(x86)", "")) / "Microsoft Visual Studio/Installer/vswhere.exe"
        if finder.is_file() and run(finder, "-products", "*", "-property", "installationPath", "-requires",
                                    "Microsoft.VisualStudio.Component.VC.Tools.x86.x64").strip():
            return msvc, False
    return host, True


def build(target, default):
    """編譯並回傳執行檔的位置。"""
    command = ["cargo", "build", "--workspace", "--release", "--locked", "--message-format=json-render-diagnostics"]
    lines = run(*command, *([] if default else ["--target", target])).splitlines()
    messages = (json.loads(line) for line in lines if line.startswith("{"))
    return next(Path(message["executable"]) for message in messages
                if message.get("executable") and message["target"]["name"] == "mirrorbeat-desktop")


def imports(data):
    """執行檔需要的 DLL，包含延後載入的。"""
    header = struct.unpack_from("<I", data, 0x3C)[0]
    count, size = struct.unpack_from("<H12xH", data, header + 6)
    optional = header + 24
    directories = optional + (112 if data[optional:optional + 2] == b"\x0b\x02" else 96)
    sections = [struct.unpack_from("<4I", data, optional + size + 40 * index + 8) for index in range(count)]

    def offset(address):
        return next(raw + address - start for length, start, _, raw in sections if start <= address < start + length)

    names = set()
    # 一般的每筆 20 位元組，名稱在第 12；延後載入的每筆 32 位元組，名稱在第 4。
    for index, length, field in ((1, 20, 12), (13, 32, 4)):
        entry = struct.unpack_from("<I", data, directories + 8 * index)[0]
        while entry and (name := struct.unpack_from("<I", data, offset(entry) + field)[0]):
            start = offset(name)
            names.add(data[start:data.index(b"\0", start)].decode("ascii").lower())
            entry += length
    return names


def check_imports(data):
    names = imports(data)
    if "kernel32.dll" not in names:
        sys.exit("讀不出執行檔需要哪些 DLL")
    known = lambda name: name.startswith("api-ms-win-") or name.removesuffix(".dll") in WINDOWS_DLLS
    if foreign := sorted(name for name in names if not known(name)):
        sys.exit(f"執行檔需要不是 Windows 內建的 DLL：{', '.join(foreign)}")
    print(f"只依賴 Windows 內建的 {len(names)} 個 DLL")


def check_privacy(data):
    """Rust 會把原始碼的位置寫進執行檔。套件通常放在使用者資料夾，路徑裡就有使用者名稱。"""
    home = str(Path.home())
    if not os.environ.get("CI") and any(path.encode() in data for path in (home, home.replace("\\", "/"))):
        print("注意：執行檔裡有這台電腦的使用者名稱。要公開發行時，請用 CI 打包的版本")


def license_texts(target):
    """授權全文。GNU 工具鏈另外要附上 MinGW-w64 執行階段的聲明。"""
    text, filled = licenses.full_text(target)
    print(f"用標準文本補上授權的套件：{', '.join(filled) or '沒有'}")
    toolchain = Path(run("rustc", "--print", "sysroot").strip())
    files = {
        "licenses/third-party.txt": text.encode(),
        "licenses/rust-standard-library.html": (toolchain / "share/doc/rust/COPYRIGHT-library.html").read_bytes(),
    }
    if target.endswith("-gnu"):
        notice = Path(shutil.which("gcc") or "gcc").resolve().parent.parent / "COPYING.MinGW-w64-runtime.txt"
        if not notice.is_file():
            sys.exit(f"找不到 MinGW-w64 執行階段的授權全文：{notice}")
        files["licenses/mingw-w64-runtime.txt"] = notice.read_bytes()
    return files


def pack(files, path):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name, data in files.items():
            archive.writestr(zipfile.ZipInfo(f"{NAME}/{name}"), data, zipfile.ZIP_DEFLATED)


def selftest(program, work, version):
    """執行打包好的那一份。它有自己的暫存資料夾，結束後裡面不能留下東西。"""
    temp, report = work / "temp", work / "selftest.json"
    temp.mkdir()
    for attempt in range(10):
        try:
            code = subprocess.run([program, "--selftest", report], cwd=work, timeout=900,
                                  env={**os.environ, "TEMP": str(temp), "TMP": str(temp)}).returncode
            break
        except PermissionError:  # 防毒軟體檢查新的執行檔時，會有一段時間不讓它啟動。
            print("執行檔還不能啟動，稍後再試")
            time.sleep(3)
    else:
        sys.exit("執行檔無法啟動，可能被防毒軟體擋住")
    result = json.loads(report.read_text("utf-8"))
    if code or not result["ok"] or result["version"] != version:
        sys.exit(f"自檢沒有通過（結束碼 {code}）：\n{json.dumps(result, ensure_ascii=False, indent=2)}")
    if left := [path.name for path in temp.iterdir() if "mirrorbeat" in path.name.lower()]:
        sys.exit(f"自檢留下了暫存檔：{left}")


def check_folder(program):
    """輸出位置能不能放。前一版（Python）以前也打包到這個資料夾，兩個版本不能混在一起。"""
    if (program.parent / "_internal").exists():
        sys.exit(f"{program.parent} 裡是前一版（Python）。請先把它移走，或用 --dist 換個輸出位置")
    try:
        if program.exists():
            program.open("r+b").close()
    except PermissionError:
        sys.exit(f"{program} 正在執行。請先關閉它，或用 --dist 換個輸出位置")


def main():
    parser = argparse.ArgumentParser(description="打包桌面程式")
    parser.add_argument("--dist", type=Path, default=ROOT / "dist", help="輸出位置")
    parser.add_argument("--target", help="Rust 的編譯目標")
    chosen = parser.parse_args()
    dist, program = chosen.dist.resolve(), chosen.dist.resolve() / NAME / "MirrorBeat.exe"
    check_folder(program)

    target, default = pick_target()
    if chosen.target:
        target, default = chosen.target, chosen.target == target and default
    print(f"編譯目標：{target}")
    data = build(target, default).read_bytes()
    check_imports(data)
    check_privacy(data)
    version = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    files = {
        "MirrorBeat.exe": data,
        "README.txt": README.format(version=version).replace("\n", "\r\n").encode("utf-8-sig"),
        "LICENSE.txt": (ROOT / "LICENSE").read_bytes(),
        **license_texts(target),
    }
    machine = {"x86_64": "x64", "aarch64": "arm64"}.get(target.split("-")[0], target.split("-")[0])
    archive = f"{NAME}-{version}-windows-{machine}.zip"

    dist.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix=".mirrorbeat-package-", dir=dist))
    try:
        pack(files, work / archive)
        with zipfile.ZipFile(work / archive) as packed:
            packed.extractall(work / "解壓縮")
        selftest(work / "解壓縮" / NAME / "MirrorBeat.exe", work, version)
        digest = hashlib.sha256((work / archive).read_bytes()).hexdigest()
        (work / f"{archive}.sha256").write_text(f"{digest}  {archive}\n", encoding="ascii", newline="\n")
        check_folder(program)
        for name in files:
            (dist / NAME / name).parent.mkdir(parents=True, exist_ok=True)
            os.replace(work / "解壓縮" / NAME / name, dist / NAME / name)
        for name in (archive, f"{archive}.sha256"):
            os.replace(work / name, dist / name)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(f"{program}　{len(data) / 1e6:.1f} MB\n{dist / archive}　{(dist / archive).stat().st_size / 1e6:.1f} MB")
    print(f"SHA-256 {digest}")


if __name__ == "__main__":
    main()
