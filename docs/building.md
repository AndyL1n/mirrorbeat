# 打包與發行

[← 回到 README](../README.md)

## 快速打包

```powershell
python -m venv .venv-build
.venv-build\Scripts\python -m pip install -r requirements-build.txt
.venv-build\Scripts\python build_exe.py
```

[`requirements-build.txt`](../requirements-build.txt) 固定了每個套件的版本，讓不同時間打包的結果一致。產出：

| 檔案 | 說明 |
|---|---|
| `dist/MirrorBeat/` | 程式本體，`MirrorBeat.exe` 與 `_internal` 必須放在一起 |
| `dist/MirrorBeat-<版本>-<平台>.zip` | 發行用的壓縮檔 |
| `dist/MirrorBeat-<版本>-<平台>.zip.sha256` | 壓縮檔的雜湊值 |

版本號碼在 [`version.py`](../version.py)，會寫進執行檔的內容資訊。

| 選項 | 說明 |
|---|---|
| `--with-ffmpeg` | 內附 ffmpeg 與 ffprobe，使用者不必另外安裝。散布前請先看 [FFmpeg 的授權說明](https://ffmpeg.org/legal.html) |
| `--dist <資料夾>` | 指定輸出位置 |
| `--sign <指紋>` | 用 Windows 憑證存放區裡的憑證簽署，需要 [SignTool](https://learn.microsoft.com/windows/win32/seccrypto/signtool) |
| `--onefile` | 產生單一執行檔。容易被防毒誤判，被強制關閉時也會留下暫存檔，不建議發行 |

授權條款會自動收集到 `licenses` 資料夾，散布時請保留。執行檔內含採用 GPL 的元件，
整包依 GNU GPL 第 3 版散布，詳見[第三方元件](../THIRD_PARTY_NOTICES.md)。新增或更換套件時，請一併更新那份清單。

打包後請執行 `MirrorBeat.exe --selftest report.json`，確認 `ok` 是 `true`。

## 為什麼不用單一執行檔

PyInstaller 的單一執行檔每次啟動都要把上百個檔案解壓縮到暫存資料夾，再從那裡載入執行。
惡意程式也常用同樣的手法，所以防毒軟體會特別留意；啟動也比較慢。資料夾版沒有這個步驟。

## 自行編譯 bootloader

`MirrorBeat.exe` 的開頭是 PyInstaller 的 bootloader。套件內附的那一份全世界共用，
有人拿它包過惡意程式，部分防毒就會連帶懷疑所有使用者。自行編譯可以得到不同的檔案。

需要 C 編譯器，例如 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
或 [WinLibs](https://winlibs.com/)（把 `mingw64\bin` 加進 `PATH`）。在上面的虛擬環境裡執行：

```powershell
$env:PYINSTALLER_COMPILE_BOOTLOADER = "1"
.venv-build\Scripts\python -m pip install --force-reinstall --no-deps --no-cache-dir --no-binary pyinstaller pyinstaller==6.22.3
```

細節見 [PyInstaller 官方說明](https://pyinstaller.org/en/stable/bootloader-building.html)。

## 程式碼簽章

簽章是降低警告最有效的作法：它證明檔案來自誰、沒有被改過，信譽也能跨版本累積。

- [SignPath Foundation](https://signpath.org/)：為符合條件的開放原始碼專案免費簽署。
- [Azure Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/)（原名 Trusted Signing）：微軟的付費服務，有身分與地區限制。
- 向憑證機構購買 OV 或 EV 憑證。

剛開始簽署的程式仍可能短暫出現 SmartScreen 提示，要累積一定的下載量才會消失。

## 回報誤判

回報需要上傳檔案，請只上傳公開發行的版本，不要附上自己的專案或照片。

- [Microsoft 檔案提交](https://www.microsoft.com/wdsi/filesubmission)
- [Trend Micro 重新評估](https://www.trendmicro.com/en_us/about/legal/detection-reevaluation.html)

每次重新打包，檔案的雜湊值都會改變，沒有簽章的版本要重新累積信譽。

## 發行新版本

1. 更新 [`version.py`](../version.py)，並把 [`CHANGELOG.md`](../CHANGELOG.md) 的 `Unreleased` 內容移到新版本底下。
2. 介面有變動時，執行 `python docs/make_media.py` 更新圖片。
3. 在 GitHub 的 Actions 頁面手動執行一次 Release，下載產物在沒有安裝 Python 的電腦上試跑。
4. 推送標籤，例如 `git tag v1.2.0` 再 `git push origin v1.2.0`。

推送標籤後，[Release 流程](../.github/workflows/release.yml)會重新測試、編譯 bootloader、打包、自檢，
產生來源證明並建立 GitHub Release。標籤、`version.py` 與更新紀錄的版本不一致時會停止。
