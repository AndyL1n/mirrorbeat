# MirrorBeat Rust 改寫交接給 Windows worker

## 交接基線與完成條件

- GitHub repo 為 `AndyL1n/mirrorbeat`，工作分支為 `refactor/rust-rewrite`。最新通過 Windows CI 的程式碼基線是 `aec350ed8e2c6a53e8cc8e2c1e2545ad5150db06`，包含 CLI 與桌面程式的 MSVC 建置。接手時應 checkout 遠端分支最新版本，這個 SHA 用於核對驗證紀錄。[基線 CI](https://github.com/AndyL1n/mirrorbeat/actions/runs/51608166264)
- 這個分支在全面以 Rust 改寫既有 Python/PySide6 MirrorBeat。桌面介面、CLI、媒體管線、專案、設定、素材庫、自檢都在範圍內。OpenCV、FFmpeg 和其他第三方元件可以由 Rust 整合；正式發行包的日常使用不能依賴 Python。
- 第一個正式交付是 **Windows 11 x64 的 `MirrorBeat.exe` 資料夾版**。先完成 Windows 桌面功能、打包及乾淨 Windows 11 測試，macOS 自 2026-12-24 起暫緩，等維護者通知再恢復。完整驗收條件見 [Rust roadmap](rust-roadmap.md) 與 [AGENTS.md](../AGENTS.md)。
- 每個功能以獨立 Conventional Commit 提交與推送至本分支，依變更執行 Windows CI；commit 採英文 subject 和英、繁中雙語內文。合併、發行與推送 `v*` tag 另由維護者決定。

## 已實作與已驗證

| 範圍 | Rust 程式與目前能力 | 重要邊界 |
| --- | --- | --- |
| 排程 | [planner](../src/planner.rs) 與 [timeline](../src/timeline.rs) 提供固定節奏、拍點切段及逐格照片索引。 | 現有 360 組對照測試只對照排程，測試輸入已有拍點。 |
| 照片 | [photo](../src/photo/mod.rs) 依內容辨識 JPEG、PNG、WebP、BMP、TIFF、HEIC、AVIF，處理 EXIF 方向、拍攝時間及內嵌 ICC。 [alignment](../src/alignment.rs) 與 [resample](../src/resample.rs) 做等比縮放、整數像素定位、模糊底圖、黑底和邊緣延展。 | [detect](../src/detect.rs) 自動找出主體圓，結果與 Python 相同，尚未接到 `render-stills`。HEIC 只用合成檔驗證過，手機直接拍攝的分塊檔案待測；AVIF 尚不支援分塊檔案。[像素對照](../_test/test_rust_pixels.py)涵蓋縮放、定位、EXIF 與 ICC。 |
| 音訊 | [onset](../src/onset.rs)、[tempo](../src/tempo.rs) 與 `analyse-wave` 串接 WAV 解碼、mel onset、BPM 與拍點追蹤。 | 測試涵蓋靜音、單一瞬態的數值波形、週期 onset 強度序列；[拍點對照](../_test/test_rust_beats.py)另以 12 段合成音訊與 3 支影片逐格比對 Python。 |
| 匯出 | [encode](../src/encode.rs) 與 [CLI](../src/main.rs) 可把 JPEG/PNG 序列依固定秒數或偵測到的拍點送進 FFmpeg，以 CPU x264 輸出 BT.709 MP4。可選本機 WAV，依實際影格數裁切或補靜音。 | 目前以支援硬連結的檔案系統（例如 NTFS）交付輸出。背景進度、取消、硬體編碼及處理器備援已接上 [export](../src/export.rs)，桌面版使用同一個入口；沒有硬連結的檔案系統改用只建立新檔的複製。[整片輸出對照](../_test/test_rust_effects.py)逐格比較兩版的效果、文字、聲音與 MP4；NVENC、AMF 與 Quick Sync 沒有實機可測。 |
| 專案 | [project](../src/project.rs) 讀寫與 Python 相同的 `.mbproj`，含第 1 至 3 版舊專案、素材副本、受損檔與不可信路徑的檢查。[lock](../src/lock.rs) 與 Qt 的 `QLockFile` 相容，兩版可以同時執行。 | [專案對照](../_test/test_rust_project.py)全部使用合成素材，使用者的實際專案待驗收。 |
| 桌面 | [desktop](../desktop/src/app.rs) 可匯入、偵測、選段、雙預覽、復原、存檔、重開與輸出，照片面板、選單、快捷鍵與設定和 Python 版一致，[不開視窗的測試](../desktop/src/tests.rs)涵蓋完整流程。 | 自動測試不出聲、不開視窗；真正的播放、拖曳手感與多螢幕縮放待人工驗收。 |
| 音樂素材庫 | [library](../src/library.rs) 保存完整的歌曲與剪好的片段，資料夾、索引與鎖都和 Python 版相同，兩版可以同時使用。 | [素材庫對照](../_test/test_rust_library.py)會輪流並同時讀寫。選段視窗把整首歌解碼到記憶體，每小時約 1 GB。 |
| 當機復原 | [housekeeping](../src/housekeeping.rs) 每分鐘備份還沒存的變動，下次啟動詢問是否還原，並清掉殘留的暫存。 | [對照測試](../_test/test_rust_recovery.py)會強制結束兩個版本；Windows 登出、關機與磁碟滿時待人工驗收。 |
| 打包 | [build_rust.py](../build_rust.py) 產生資料夾版、壓縮檔與授權全文，壓縮檔會先解開並通過 `--selftest` 才交付。[CI](../.github/workflows/tests.yml) 用 MSVC 打包並保留產物 14 天。 | 乾淨 Windows 11 的[驗收步驟](building.md#在乾淨的-windows-11-驗收)待人工執行，沒有數位簽章。 |
| YouTube | [youtube](../src/youtube.rs) 透過 yt-dlp 下載單一影片的聲音，可取消並回報進度。由我們安裝的 yt-dlp 太舊時會更新並再試一次。 | [測試](../tests/youtube.rs)使用假的 yt-dlp。官方的 yt-dlp、Deno 與 FFmpeg 已在實機安裝並連上 YouTube，真的匯入一支影片待人工驗收，[方法見打包文件](building.md#影音元件的下載位置)。 |
| 影音元件 | [tools](../src/tools.rs) 從官方發行頁安裝 FFmpeg、yt-dlp 與 Deno，核對 SHA-256，失敗時保留舊版。[桌面版](../desktop/src/app/setup.rs)在缺少時一鍵安裝，命令列用 `install-tools`。 | [核心](../tests/tools.rs)與[桌面](../desktop/src/tests/setup.rs)的測試都用本機的伺服器。只支援 Windows；需要代理伺服器的網路與乾淨的電腦待人工驗收。 |

[Windows CI](https://github.com/AndyL1n/mirrorbeat/actions/runs/51709983043) 執行全部 Rust 測試與九組 Python 對照，再用 MSVC 打包、解開並通過自檢。runner 沒有顯示卡編碼器，也不出聲。

## 接手順序

第 1 至 4 項已完成，內容留作參考。目前在第 5 項：CI 打包的版本已可下載，等待在實機與乾淨的 Windows 11 驗收。

1. **先補拍點與畫質的成功案例。** 用同一份可合法使用的測試 WAV 比較 [Python 音訊分析](../beats.py) 與 Rust 的 BPM、拍點秒數、片長及實際影片切點。納入靜音、短音訊、淡出、半速或倍速誤判、拍點不足和指定 WAV 時的片尾。照片使用合成素材驗證原尺寸像素、縮小／放大及 EXIF／ICC。效能取樣依 [roadmap](rust-roadmap.md#效能與相容性) 記錄兩版同設定的結果。
2. **完成媒體管線。** 以 [Python pipeline](../pipeline.py)、[效果](../fx.py)、[文字疊圖](../overlay.py)、[編碼器](../encoders.py) 為參照，補圓形自動偵測、其他既有格式、模糊、效果、淡化、文字與日期。將 [main.rs](../src/main.rs) 的照片序列匯出拆出可供 CLI 與桌面共用的入口，再接進度、取消、硬體能力試編與 CPU 備援。保留安全的本機媒體解析和輸出防覆寫。
3. **移植舊專案與素材庫。** 參照 [project.py](../project.py)、[musiclib.py](../musiclib.py) 與 [housekeeping.py](../housekeeping.py)。支援既有 `.mbproj` 與配套 `_assets`，先驗證資料與路徑再存取，完整保留素材副本、原始音訊及選取區間，驗證舊版本、原檔搬移、受損檔、當機復原及中斷寫入。每個安全修正依 repo 規則補 [安全測試](../_test/test_security.py)。
4. **完成 Windows Rust 桌面入口。** 先驗證雙預覽、拖曳、音訊同步與背景輸出，再依 [現有 GUI](../gui.py) 與 [專案 UI 規則](../AGENTS.md#7-ui-decisions) 補設定、復原／重做、素材庫、存檔與重開。保留 Windows 優先驗收與 macOS 可重用的核心邊界。
5. **打包並驗收。** 在乾淨 Windows 11 x64 從檔案總管啟動資料夾版，實測匯入、偵測、預覽、編輯、存檔、重開、輸出、取消與硬體／CPU 備援，執行 `MirrorBeat.exe --selftest report.json`。包內應有正確第三方授權與可追溯的版本資訊，依 [打包文件](building.md) 規劃簽章與發行。macOS 桌面版暫緩。

## Windows 開始指令

已有乾淨 checkout 時，在 repo 根目錄執行下列 PowerShell 指令。有未提交改動時，先保留現場，改用獨立 checkout。

```powershell
git status --short --branch
git fetch origin
git switch refactor/rust-rewrite
git pull --ff-only origin refactor/rust-rewrite
git rev-parse HEAD
Get-Content docs/windows-rust-handoff.md
```

第一次 checkout 可用 `git clone --branch refactor/rust-rewrite https://github.com/AndyL1n/mirrorbeat.git`。

確認 Windows 有 Rust 1.90 以上、MSVC C 編譯工具、FFmpeg（含 libx264）、FFprobe，以及裝有 NumPy／Pillow 的 Python 測試環境。Python 僅供對照測試。

```powershell
cargo test --release --locked
cargo build --release --locked
.\target\release\mirrorbeat.exe --help
python _test/test_rust_parity.py
python _test/test_rust_pixels.py
python _test/test_rust_encode.py
python _test/test_rust_beats.py
```

推送單一功能 commit 後，可在有 repo 寫入權限的帳號執行：

```powershell
gh workflow run tests.yml --ref refactor/rust-rewrite -f windows_rust_only=true
gh run list --workflow tests.yml --branch refactor/rust-rewrite --limit 3
gh run watch <run-id> --exit-status
```

回報時記錄實際測試的 commit SHA、CI 連結、桌面與硬體測試環境及未覆蓋項目；暫存產物依確切路徑清理，保留仍使用的檔案與必要驗收證據。
