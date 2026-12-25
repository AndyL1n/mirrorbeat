# 前一版（Python）

[← 回到 README](../README.md)

MirrorBeat 原本用 Python 寫成，最後的發行版是 [v1.1.0](https://github.com/AndyL1n/mirrorbeat/releases/tag/v1.1.0)，不會再更新。
原始碼留在這個資料夾，當作[對照測試](#對照測試)的基準，所以請不要改變它的計算結果。

- [執行](#執行)
- [對照測試](#對照測試)
- [它自己的測試](#它自己的測試)
- [打包](#打包)

下面的指令都從 repo 的根目錄執行。

## 執行

需要 [Python](https://www.python.org/downloads/) 3.12 以上和 [FFmpeg](https://ffmpeg.org/download.html)。

```powershell
python -m pip install -r python/requirements.txt
python python/gui.py
```

專案檔、音樂素材庫和當機備份都和目前的程式共用。操作方式見 [1.1.0 的說明](https://github.com/AndyL1n/mirrorbeat/blob/v1.1.0/README.md)。

## 對照測試

九支腳本把同一份輸入交給兩個版本，再比較結果。先安裝上面的套件，並編譯目前的程式：

```powershell
cargo build --workspace --release --locked
python python/tests/test_rust_parity.py       # 照片的排程
python python/tests/test_rust_pixels.py       # 縮放、補邊、色彩與照片格式
python python/tests/test_rust_detect.py       # 圓形主體的偵測
python python/tests/test_rust_beats.py        # 速度、拍點與影片的切點
python python/tests/test_rust_encode.py       # 影片的長度與色彩標記
python python/tests/test_rust_effects.py      # 整支影片：效果、文字與聲音
python python/tests/test_rust_project.py      # 專案檔，包含受損與不可信任的檔案
python python/tests/test_rust_library.py      # 音樂素材庫，包含兩個版本同時使用
python python/tests/test_rust_recovery.py     # 當機備份與暫存清理
```

- 素材全部由程式產生，不會動到你的設定、專案和音樂素材庫，也不會播放聲音或顯示視窗。
- 腳本執行的是 `target/release` 裡的 `mirrorbeat.exe`。設定了 `CARGO_TARGET_DIR` 時，改到那裡找。
- [Tests 流程](../.github/workflows/tests.yml)每次都會執行這九支。新增腳本時，在流程裡也要加上一個步驟。

[`bench_render.py`](tests/bench_render.py) 測量目前的程式輸出整支影片要多久、檔案多大。另外三支 `bench_*.py` 測量前一版各個階段的時間。

## 它自己的測試

```powershell
python python/make_test_assets.py          # 第一次先產生素材
python python/tests/test_features.py       # 編碼器、效果、文字、即時預覽、當機復原、暫存清理
python python/tests/test_security.py       # 不可信任的專案檔、媒體、網址與暫存檔
python python/tests/test_gui.py            # 圖形介面端對端流程
python python/tests/test_trim.py           # 音樂取樣視窗
python python/tests/test_music.py          # 音樂素材庫
python python/tests/test_drag.py           # 素材庫拖曳排序
python python/tests/test_beats.py          # 拍點準確度，和 librosa 比較
```

`test_beats.py` 另外需要 [librosa](https://librosa.org/)。其他六支在 GitHub 上[需要時才手動執行](../.github/workflows/python.yml)。

## 打包

[`build_exe.py`](build_exe.py) 用 [PyInstaller](https://pyinstaller.org/) 打包到 `python/dist`，用法寫在腳本開頭。發行時用的是
[`requirements-build.txt`](requirements-build.txt) 裡固定的版本。完整的說明在 [v1.1.0 的打包文件](https://github.com/AndyL1n/mirrorbeat/blob/v1.1.0/docs/building.md)。

原始碼和整個專案一樣是 [MIT 授權](../LICENSE)，但打包好的檔案含有採用 GPL 的元件，要依 GNU GPL 第 3 版散布，見[第三方元件](THIRD_PARTY_NOTICES.md)。
