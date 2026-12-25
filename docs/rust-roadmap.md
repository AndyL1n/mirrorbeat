# MirrorBeat Rust 改寫計畫

Rust 版的日常操作不需要 Python 環境。第一個正式交付是 **Windows 11 x64 的 `MirrorBeat.exe` 資料夾版**。

> 2026-12-24 起 macOS 暫緩：先只開發與驗證 Windows，macOS 的建置、測試與發行等維護者通知再恢復。下文的 macOS 內容是恢復後的計畫。

macOS 從共用核心階段就持續建置與測試，桌面發行先驗收 Apple Silicon 的 `MirrorBeat.app`，再依 Intel Mac 實測決定支援範圍。

## 全面改寫的完成條件

MirrorBeat 自有的桌面介面、命令列、媒體管線、專案與設定、素材庫及發行版自檢全部由 Rust 實作。Windows 和 macOS 的正式發行包從 Rust 入口啟動，匯入素材、預覽、儲存、重開與輸出都能在沒有 Python 的乾淨系統完成。Python 版在移植期間提供行為與效能基準。

OpenCV 與 FFmpeg 是影像運算和編碼的第三方元件，跨平台整合由 Rust 負責。是否替換個別元件，由效能量測、畫質、部署成本與授權決定。

## 改寫順序

| 階段 | 工作 | 驗收條件 |
| --- | --- | --- |
| 1. Rust 入口與排程 | 建立原生 CLI，移植拍點對齊與固定節奏兩種模式。 | 在 Windows x64 和 Apple Silicon 各自編譯並執行，與現行 Python 對照切點、每張停留拍數、片頭與片尾。 |
| 2. 找出瓶頸 | 用生成照片與測試用靜音、拍點資料，比較冷啟動、縮圖、圓形偵測、畫格、預覽與編碼。記錄中位數、尾端延遲與記憶體峰值。 | 固定素材、輸出規格、編碼器與硬體，留下可重跑的基準。拍點偵測另外以可合法使用的測試音源驗證。 |
| 3. 移植媒體管線 | 依量測移植影像 I/O、偵測、畫格合成、音訊分析及 FFmpeg 編碼控制。共用合成器給預覽和輸出。 | 驗證圓心與半徑、100% 比例像素、單次縮放、ICC 到 sRGB、BT.709、精確片長、背景進度、取消與軟體編碼備援。每次效能改動都保留前後數字。 |
| 4. 專案與音樂庫 | 移植專案讀寫、設定、音樂庫、當機復原與快取清理。 | 既有專案可開啟，媒體副本逐位元一致，完整音樂與剪輯區間可重用，寫入可在中斷後復原。不可信路徑先驗證。 |
| 5. Rust 桌面程式 | 用驗證原型挑選桌面 UI 工具。先驗證雙預覽、快速拖曳、音訊同步及背景輸出，再移植設定、復原與重做、素材庫及其他操作。 | 使用者可在 Rust 桌面程式完成匯入、校正、預覽、儲存、重開與輸出，並用同一套素材與現有版本對照。 |
| 6. Windows 優先發行 | 先打包 x64 的 `MirrorBeat.exe` 與隨附元件，沿用資料夾版和 [Windows 簽章流程](building.md#程式碼簽章)。 | 在沒有 Python 或開發工具的乾淨 Windows 11 上，從檔案總管啟動，驗證預覽、儲存、匯出、硬體編碼與 CPU 備援，並通過 `MirrorBeat.exe --selftest report.json`。 |
| 7. macOS 發行 | 打包 Apple Silicon 的 `MirrorBeat.app`，確認內附元件、使用者資料位置、簽章與公證。 | 在乾淨的 Apple Silicon Mac 上從 Finder 啟動，完成相同的桌面流程與自我檢查，驗證 VideoToolbox 與 CPU 備援。 |

## 目前進度

- Rust 排程 CLI 已在 Apple Silicon 直接執行。兩種排程模式通過 [Python 對照測試](../_test/test_rust_parity.py)。
- Windows x64 已通過 Rust CLI 編譯、執行與 360 組排程對照。[Windows CI](https://github.com/AndyL1n/mirrorbeat/actions/runs/51552148316)
- Rust 已接上 [原始畫格編碼](../README.md#rust-原始畫格輸出)。[共用輸出](../src/export.rs)提供進度、取消、[節拍效果](../src/fx.rs)、[文字](../src/overlay.rs)、音樂淡化與[硬體編碼](../src/encoders.rs)，失敗時改用處理器。
- [桌面程式](../desktop/src/app.rs)已接上 Python 版的全部功能，並有[不開視窗的操作測試](../desktop/src/tests.rs)，待使用者在實機驗收。
  以 100 張 3024×4032 的合成照片量測，開啟專案約 1.3 秒，期間介面最慢的一格約 4 ms；切換照片與即時預覽最慢的一格約 6 ms，記憶體約 390 MB。
- [音樂素材庫](../src/library.rs)和 Python 版共用同一個資料夾、索引格式與鎖。[對照測試](../_test/test_rust_library.py)
  輪流並同時讀寫，另以 400 個被改過的索引確認兩版採用相同的內容。
- [當機復原與暫存清理](../src/housekeeping.rs)沿用 Python 版的資料夾、鎖與備份格式。[對照測試](../_test/test_rust_recovery.py)
  會真的強制結束兩個版本，並比對 400 個隨機資料夾的判斷結果。
- [輸出規則](../src/job.rs)由桌面程式與 CLI 共用。[整片輸出對照](../_test/test_rust_effects.py)涵蓋 17 種沒有文字的設定，
  影格數相同，每個像素最多差 2（滿分 255）；12 種字型、102 種寫法的文字範圍內平均差約 1。
  12 張 3024×4032 照片輸出 24 秒的 1080×1920 影片，一般品質 14.0 秒、含 FFmpeg 的記憶體峰值 1.4 GB，
  同機 Python 15.0 秒、2.8 GB。
- [YouTube 匯入](../src/youtube.rs)交給獨立的 yt-dlp，發行包不隨附。連結只取出影片代號再重新組合，
  不讀使用者的 yt-dlp 設定與外掛。[下載測試](../tests/youtube.rs)使用假的 yt-dlp，不連網路；真的從 YouTube 下載待人工驗收。
- FFmpeg、yt-dlp 與 Deno 由程式[一鍵安裝](../README.md#影音元件一鍵安裝)：從官方發行頁[下載](../src/tools.rs)，SHA-256 相符才解開與執行，
  確定能執行才換掉舊版。[安裝測試](../tests/tools.rs)與[操作測試](../desktop/src/tests/setup.rs)用本機的伺服器涵蓋內容不符、
  中斷、取消、同時安裝與使用中的舊版。在 Windows 11 實機從官方網站安裝三個元件共約 30 秒，下載 165 MB、占用 371 MB。
- [打包](building.md#rust-版)、授權清單、`--selftest` 自檢與 CI 產物已完成。連結進去的 196 個元件沒有採用 GPL 或 LGPL 的套件，
  執行檔只依賴 Windows 內建的 DLL。乾淨 Windows 11 的驗收步驟寫在打包文件，待人工執行。
- [專案檔](../src/project.rs)沿用 Python 版的 `.mbproj` 第 4 版格式，桌面程式與 CLI 都已接上。[專案對照測試](../_test/test_rust_project.py)
  確認兩版互相開啟的內容一致、素材逐位元相同，並涵蓋第 1 至 3 版的舊專案、300 份受損檔案與不可信的路徑。
  寫入順序是先複製素材、再以暫存檔替換專案檔、最後才清掉不用的素材，中途中斷時舊專案仍然完整。
  `_assets` 裡已有的檔案保留原本的名稱，同名照片調換順序時不會互相覆寫。
- [共用時間軸](../src/timeline.rs)已可把照片排程轉成逐格時間與照片索引，供後續預覽與輸出接用。
- [對齊幾何與畫格合成](../src/alignment.rs)已接上面積平均縮小、Lanczos4 放大、整數像素定位，以及 BGR24 模糊、黑底和邊緣延展，只計算畫面裡看得到的範圍。1200 萬像素的合成畫格縮到 1080×1920 時，縮放約需 14 ms，先前約 75 ms，同機 OpenCV 含合成約 34 ms。[照片解碼](../src/photo/mod.rs)已支援 JPEG、PNG、WebP、BMP、TIFF、HEIC 與 AVIF。HEIC 和 AVIF 使用純 Rust 解碼器，發行包因此不再含有 GPL 授權的 x265。[像素對照測試](../_test/test_rust_pixels.py) 確認縮放、定位、EXIF 與 ICC 和 Python 相差不超過一階，100% 時逐點相同。模糊底圖相差不超過兩階。
- [圓形偵測](../src/detect.rs)以 Rust 重寫 OpenCV 的對應演算法，不需要連結 OpenCV。[偵測對照測試](../_test/test_rust_detect.py)與
  真實照片抽驗的圓心、半徑都和 Python 相同；單張約 310 ms，同機 Python 約 415 ms。
- `render-stills` 串接照片匯入、固定節奏、對齊與編碼。它以目前的照片畫格餵入編碼器，省去原始畫格中間檔。
- `render-stills --audio` 可加入本機 WAV 並維持影格排定的片長。
- `analyse-wave` 已串接 WAV 解碼、[mel 頻譜 onset](../src/onset.rs)、[速度估計與逐拍追蹤](../src/tempo.rs)，並由 `render-stills` 的拍點模式使用。
  [拍點對照測試](../_test/test_rust_beats.py) 以 12 段合成音訊確認 BPM、拍點與片長和 Python 相同，並逐格比對 3 支影片的切點。
  測試涵蓋淡出、頭尾靜音、短音訊、半速誤判與指定 BPM。兩版的差異只有兩處：全靜音時 Rust 回傳零個拍點（Python 回傳一個，
  兩者都無法排程），以及短於約 0.35 秒的音訊在 Python 會直接出錯。
- 已建立靜態影片的分段基準。這組短片最耗時的是編碼，其次是畫格合成。下一個媒體里程碑先建立 Rust 畫格輸出並量測記憶體傳輸、PNG 中間檔和編碼各自的成本，再決定輸出策略。

## Windows 優先驗證

後續 Windows 媒體管線實作從 Windows CI 通過後開始。對 Rust 分支手動執行 [Tests](../.github/workflows/tests.yml)
並啟用 `windows_rust_only`，可在 Windows x64 runner 編譯 release 執行檔、直接執行 CLI 測試，
並與 Python 排程對照。這次驗證涵蓋目前的 Rust CLI，正式桌面版另走第 6 階段的驗收。

## 效能與相容性

- 優先在 Windows 11 x64 比較目前 Python 發行版與 Rust release build。兩個平台分開記錄啟動、畫格運算、FFmpeg 編碼與整體輸出時間。
- 以使用者可感知的項目作為驗收指標。第一階段只量測排程，數字不能推估桌面啟動或影片輸出的改善。
- 專案相容性、原始素材的保存方式與 UI 互動依照 [專案規則](../AGENTS.md)。在完成同等流程驗收前，Python 版本仍是桌面發行版本。
- Rust 的編譯目標見 [Windows MSVC](https://doc.rust-lang.org/rustc/platform-support/windows-msvc.html) 與 [macOS](https://doc.rust-lang.org/rustc/platform-support/apple-darwin.html)。最低系統版本以桌面套件和媒體元件實測決定。macOS 散布流程參考 [Apple 公證文件](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)。

### 重跑排程量測

同一組生成資料包含 300 張照片的停留拍數與 1,201 個拍點。兩邊各以 10,000 次排程為一輪，
取七輪的中位數。計時範圍只包含記憶體中的拍點對齊排程。

```sh
python _test/test_rust_parity.py --bench
cargo test --release --locked --test planner benchmark_planner -- --ignored --nocapture
```

### 重跑影片基準

[影片管線基準](../_test/bench_pipeline_baseline.py) 使用八張合成照片與靜音，在同一個暫存資料夾
輸出 1080×1920、30 fps、4 秒的影片。它分開記錄縮圖、解碼、圓形偵測、畫格合成、PNG 寫檔
和 CPU 編碼，硬體編碼器通過試編時也會另外計時。兩種編碼器的品質設定各有自己的尺度。
這組素材用於找出接下來要優化的階段，實際照片與效果另做驗證。

```sh
python _test/bench_pipeline_baseline.py
```
