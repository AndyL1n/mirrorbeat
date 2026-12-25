# 打包與發行

[← 回到 README](../README.md)

目前發行的是 Python 版。開發中的 Rust 版用另一支腳本打包，見 [Rust 版](#rust-版)。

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

## Rust 版

```powershell
python build_rust.py
```

[`build_rust.py`](../build_rust.py) 只用到 Python 標準函式庫。需要：

- [Rust](https://www.rust-lang.org/tools/install) 1.95 以上與 [Python](https://www.python.org/downloads/) 3.11 以上。
- C 編譯器。有 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) 的「使用 C++ 的桌面開發」時用 MSVC，
  否則用 Rust 的 GNU 工具鏈與 `PATH` 裡的 MinGW-w64，例如 [w64devkit](https://github.com/skeeto/w64devkit)。
- [FFmpeg](https://ffmpeg.org/download.html)，自檢時使用，不會包進發行檔。放在 `PATH` 裡的，
  或用 [`mirrorbeat install-tools ffmpeg`](../README.md#rust-專案工具) 裝好的都可以。

| 檔案 | 說明 |
|---|---|
| `dist/MirrorBeat-rust/` | 程式本體 `MirrorBeat.exe`、使用說明、授權條款與 `licenses` 資料夾，散布時請一起保留 |
| `dist/MirrorBeat-rust-<版本>-windows-x64.zip` | 發行用的壓縮檔 |
| `dist/MirrorBeat-rust-<版本>-windows-x64.zip.sha256` | 壓縮檔的雜湊值 |

| 選項 | 說明 |
|---|---|
| `--dist <資料夾>` | 指定輸出位置 |
| `--target <編譯目標>` | 指定 [Rust 的編譯目標](https://doc.rust-lang.org/rustc/platform-support.html)，不自動選擇 |

版本號碼在 [`Cargo.toml`](../Cargo.toml) 的 `[workspace.package]`，會寫進執行檔的內容資訊與壓縮檔名稱。

腳本會確認執行檔只需要 Windows 內建的 DLL，再把壓縮檔解開，用裡面的程式執行一次自檢。
任何一步沒有通過就停止，上一次的產出不會被換掉。輸出資料夾裡不是它產生的檔案也不會更動。

Rust 會把原始碼的位置寫進執行檔，自己打包的版本因此可能含有使用者名稱，腳本發現時會提醒。
要公開發行時，請用[下面 CI 打包的版本](#下載-ci-打包的版本)。

### 授權清單

增加、更換或升級套件後，執行 [`python rust_licenses.py`](../rust_licenses.py) 更新[第三方元件](../THIRD_PARTY_NOTICES.md)的清單。
CI 用 `--check` 檢查清單有沒有過期。

遇到還沒確認過的授權時，腳本會停止。先確認它能和 MIT 一起散布，再加進腳本的 `ACCEPTED`，有條件的寫進第三方元件的說明。
套件沒有附上的聲明與標準文本放在 [`licenses/rust`](../licenses/rust)。

### 自檢與結束碼

`MirrorBeat.exe --selftest report.json` 用當場產生的照片與音樂，實際跑過解碼、主體偵測、拍點、音樂素材庫、專案存檔、輸出、取消、字型與顯示卡。
過程不開視窗、不出聲，也不讀取使用者的設定。報告裡的使用者名稱會換成 `%USERNAME%` 之類的寫法。

| 結束碼 | 意思 |
|---|---|
| 0 | 必要的項目都通過。找不到能用的顯示卡編碼器不算失敗 |
| 1 | 有必要的項目沒有通過，原因在報告的 `error` |
| 2 | 沒有指定報告的檔名，或報告寫不進去 |

視窗程式在主控台會立刻返回，要這樣等它結束：

| 環境 | 指令 |
|---|---|
| PowerShell | `$p = Start-Process .\MirrorBeat.exe '--selftest report.json' -Wait -PassThru; $p.ExitCode` |
| 命令提示字元 | `start /wait MirrorBeat.exe --selftest report.json`，再執行 `echo %errorlevel%` |
| 批次檔、Git Bash | 直接執行就會等待 |

`MirrorBeat.exe --version` 會印出版本。

### 影音元件的下載位置

[一鍵安裝](../README.md#影音元件一鍵安裝)從哪裡下載，寫在 [`src/tools.rs`](../src/tools.rs) 的 `Tool::source`。
yt-dlp 與 Deno 永遠下載最新版；FFmpeg 固定在測試過的版本，要換新版時一起改網址、SHA-256、大小與 `Tool::page`，
再更新 README 與[第三方元件](../THIRD_PARTY_NOTICES.md#downloaded-on-request--使用者要求時才下載)的說明。
CI 也用 `install-tools` 安裝 FFmpeg，固定的網址或檢查碼失效時會馬上發現。

自動測試用本機的伺服器和假的程式，不連網路。發行前可以指定一支有權使用的影片，真的走一遍第一次使用的流程：
從官方網站安裝三個元件、檢查顯示卡編碼、更新，再匯入這支影片。不開視窗，只使用暫存資料夾，會下載約 165 MB：

```powershell
$env:MIRRORBEAT_LINK = 'https://www.youtube.com/watch?v=<影片代號>'
cargo test --release --locked -p mirrorbeat-desktop -- --ignored --nocapture official_sites
```

### 下載 CI 打包的版本

[Tests 流程](../.github/workflows/tests.yml)的 Windows 工作通過所有測試後，會用 MSVC 打包、自檢，
再上傳 `MirrorBeat-rust-windows-x64`，保留 14 天。在 GitHub 的 Actions 頁面打開那次執行，從最下方的 Artifacts 下載，需要登入 GitHub。

推送到 `main` 或開 pull request 時會自動執行。其他分支要手動執行：在 Actions 選 Tests → Run workflow，
選好分支，並勾選只跑 Windows Rust 版的選項。

### 在乾淨的 Windows 11 驗收

用沒有裝過 Rust、Python 與 [Visual C++ 可轉散發套件](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist)的 Windows 11 x64，
例如虛擬機器或 [Windows 沙箱](https://learn.microsoft.com/windows/security/application-security/application-isolation/windows-sandbox/)。
沙箱需要專業版、企業版或教育版，第一次要用系統管理員權限開啟功能並重新開機；每次關閉都會清空，很適合重複驗收。

1. 核對雜湊值，要和 `.sha256` 檔案裡的一樣：`(Get-FileHash .\MirrorBeat-rust-<版本>-windows-x64.zip).Hash`
2. 解壓縮到名稱含中文與空白的資料夾。執行檔的圖示要正確，「內容 → 詳細資料」裡要有版本。
3. 從檔案總管雙擊開啟。視窗與文字要清楚，移到不同縮放比例的螢幕時也一樣。
4. 一開始就要詢問要不要安裝 FFmpeg。按「一鍵安裝」，裝好之後不必重新開啟就能匯入音樂；
   過程中不能出現系統管理員的提示或其他視窗。先中斷網路再按一次的話，要說明連不上，恢復連線後按「再試一次」就能完成。
5. 執行上面的自檢，結束碼要是 0。沙箱與虛擬機器可能改用軟體繪圖，實際用到的顯示卡寫在報告的 `adapter`。
6. 匯入 JPEG、PNG、HEIC 照片與一首音樂，確認偵測、播放、選段、文字與效果。
7. 複製一支有權使用的 YouTube 影片的連結，按「從 YouTube…」。視窗要列出還缺少的 yt-dlp 與 Deno，
   按「安裝並下載」後一次完成，接著可以選取片段。再開啟一次，按鈕要變成「下載」。
8. 「設定」的「影音元件」要看得到三個元件的版本與大小，按「更新」要說不需要更新。
9. 輸出影片並播放檢查。再輸出一次並中途取消，不能留下檔案。
10. 存檔後關閉程式，把整個專案資料夾搬到別處，再把專案檔拖到 `MirrorBeat.exe` 上，內容要完整。
    先前匯入的音樂也要留在音樂素材庫，可以直接再用。
11. 記下 Windows 版本、顯示卡、commit SHA 與自檢報告。

沒有簽章的版本可能出現 SmartScreen 提示，請一併記錄，不要為了測試關閉防毒軟體。
