# 目前的狀態

[← 回到 README](../README.md)

MirrorBeat 從 2.0.0 起全部以 Rust 寫成。要接手開發，先看 README 的[開發](../README.md#開發)一節和 [AGENTS.md](../AGENTS.md)。

- [驗證過的部分](#驗證過的部分)・[還沒驗證的部分](#還沒驗證的部分)・[已知的限制](#已知的限制)
- [改寫時的決定](#改寫時的決定)・[量測](#量測)
- [macOS 計畫](#macos-計畫)・[行動端核心與 `.xcframework`](#行動端核心與-xcframework)

## 驗證過的部分

每次推送到 `main` 與 pull request，[Tests 流程](../.github/workflows/tests.yml)都會在 Windows 上：

- 執行全部的 Rust 測試，包含[不開視窗的介面操作](../desktop/src/tests.rs)。
- 對工作區的所有目標執行 Clippy，並以 `ffi` feature 單獨測試純核心。
- 用九支[對照測試](../python/README.md#對照測試)和前一版比較，包含第 1 至 3 版的舊專案、受損的檔案、不可信任的路徑，以及兩個版本同時使用。
- 檢查[第三方授權清單](../THIRD_PARTY_NOTICES.md)、打包，再把壓縮檔解開執行自檢。

「明確偵測才對齊」的[合成素材回歸](../desktop/src/tests/alignment.rs)確認新素材未對齊、成功後才對齊、失敗與排隊後取消保持原狀，
以及復原／重做、專案與草稿保留設定、照片／影片預覽與輸出不受未啟用的目標圓影響。
[素材列與選單測試](../desktop/src/tests/photos.rs)另檢查四種檢視的可見節點範圍，避免無障礙操作點到下方按鈕。
[說明圖錄製](../desktop/src/tests/media.rs)全部使用 [`scripts/make_media.py`](../scripts/make_media.py) 產生的照片與音樂；
匯入教學保留未對齊狀態，對齊教學先明確按偵測按鈕。

## 還沒驗證的部分

自動測試不出聲、不開視窗，也不連線到 YouTube，GitHub 的電腦也沒有顯示卡編碼器。這些要靠人在實機上確認：

- 在[乾淨的 Windows 11](building.md#在乾淨的-windows-11-驗收) 與 Windows 10 上執行。
- 真正的播放與拖曳手感、多個不同縮放比例的螢幕。
- 從 YouTube 實際匯入：2.0.0 發行前在一台 Windows 11 上成功過一次。[自動測試](../tests/youtube.rs)使用假的 yt-dlp，所以每次發行前都要[再試一次](building.md#影音元件的下載位置)。
- 在需要代理伺服器的網路上一鍵安裝。[安裝](../tests/tools.rs)與[操作](../desktop/src/tests/setup.rs)的測試使用本機的伺服器；
  在一台 Windows 11 上已經從官方網站裝好過三個元件，CI 每次也會真的下載 FFmpeg。
- NVIDIA NVENC、AMD AMF 與 Intel Quick Sync。
- 手機直接拍攝的 HEIC 與影片。測試只用過合成的檔案。
- Windows 登出、關機與磁碟空間不足時的當機備份。

## 已知的限制

- 桌面新素材預設[未對齊](../README.md#1-加入照片與影片)，需主動按「偵測圓鏡」才啟用對齊。「原圖／未對齊」仍依既有畫布完整適配，不表示原始像素 1:1；舊專案的圓與手動設定照常保留。
- 沒有數位簽章，可能出現 [SmartScreen 或防毒軟體的提示](../README.md#防毒軟體跳出警告)。
- AVIF 不支援分塊儲存的檔案，影片不支援 Dolby Vision profile 5。
- 同時預覽兩支 4K 60 fps 的影片可能跟不上，輸出不受影響。每秒格數變化很大的影片，預覽最多差一格。
- 超過 20 分鐘的音樂只解開時間軸用到的部分與前後 30 秒。
- 選取片段的視窗會把整首歌解碼到記憶體，每小時的音樂約需 1 GB。
- 只有 64 位元的 Windows 版本，macOS [暫緩](#macos-計畫)。

## 改寫時的決定

- **不附帶 OpenCV、FFmpeg 與 yt-dlp。** 需要的影像運算自己寫，另外兩個和 Deno 一樣是獨立的程式，使用電腦上原有的，缺少時由使用者按一下[從官方網站安裝](../README.md#影音元件一鍵安裝)。
- **不使用 GPL 或 LGPL 的元件。** 前一版的 HEIC 解碼含有 x265，整包因此要依 GPL 散布；現在改用純 Rust 的解碼器，整包都是 MIT。
- **命令列以專案檔為主。** 前一版的 `mirror_beat.py all` 可以從照片一次做到影片，現在沒有對應的命令：先在視窗裡存好專案，再用
  [`render-project`](../README.md#命令列) 輸出。
- **數值以前一版為準。** 無法完全相同的地方，差異寫在對照測試裡：縮放後的像素最多差一階（滿分 255），模糊底圖與整支影片最多差兩階；
  文字由不同的程式庫繪製，字型、大小、粗細與位置相同，邊緣的像素略有不同。
- **中途變速的歌會跟著變**，前一版整首只用一個速度，見[拍點偵測](how-it-works.md#拍點偵測)。速度固定的歌只有兩種極端的結果不同，兩者都不足以剪輯：全靜音時找不到拍點（前一版會回報一個），短於約 0.35 秒時不再出錯。

改寫期間的順序與逐項進度保留在 Git 歷史裡：
[改寫計畫](https://github.com/AndyL1n/mirrorbeat/blob/d41bd1168b0f07873dd8f2399cb28e8508b759ac/docs/rust-roadmap.md)、
[交接文件](https://github.com/AndyL1n/mirrorbeat/blob/d41bd1168b0f07873dd8f2399cb28e8508b759ac/docs/windows-rust-handoff.md)。

## 量測

同一台電腦、程式產生的素材：

| 項目 | 前一版 | 現在 |
|---|---|---|
| 12 張 3024×4032 的照片，輸出 24 秒的 1080×1920 影片 | 15.0 秒 | 14.0 秒 |
| 同上，包含 FFmpeg 的記憶體峰值 | 2.8 GB | 1.4 GB |
| 偵測一張照片的主體 | 約 415 ms | 約 310 ms |

以 100 張 3024×4032 的照片操作桌面程式，開啟專案約 1.3 秒，期間介面最慢的一格約 4 ms；切換照片與即時預覽最慢的一格約 6 ms，記憶體約 390 MB。

可以重跑的量測：

```powershell
python python/tests/bench_render.py                 # 整支影片的輸出時間與檔案大小
python python/tests/test_rust_parity.py --bench     # 前一版的排程時間
cargo test --release --locked --test planner benchmark_planner -- --ignored --nocapture
cargo test --release --locked --test audio benchmark_sound -- --ignored --nocapture
```

中間兩個是一組：各排程 10,000 次為一輪，取七輪的中位數，輸入是 300 張照片與 1,201 個拍點。
最後一個量混音與波形：四首 5 分鐘、每一格都是最大聲的雜音疊在一起，是最花時間的情況。

## macOS 計畫

macOS 桌面版自 2026-12-24 起暫緩，維護者通知之後才恢復；[行動端核心與 `.xcframework`](#行動端核心與-xcframework)（`ffi` feature 與 C ABI）不受影響，可持續開發。屆時桌面版先支援 Apple Silicon，Intel Mac 依實測再決定。

1. **恢復自動測試。** macOS 的工作在 `tests.yml` 的[歷史版本](https://github.com/AndyL1n/mirrorbeat/blob/d41bd1168b0f07873dd8f2399cb28e8508b759ac/.github/workflows/tests.yml)裡，還沒有完整跑過一次。
   暫緩之前，只有最早的排程命令在 Apple Silicon 上執行過並通過對照，其他部分都還沒有在 Mac 上試過。
2. **補上只有 Windows 才有的部分。** 可以從原始碼裡的 `cfg(windows)` 找起，例如檔案鎖、在檔案總管中顯示，以及啟動時的保護。
3. **打包成 `MirrorBeat.app`。** 確認使用者資料的位置、簽章與[公證](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)。
4. **驗收。** 在沒有開發工具的 Mac 上從 Finder 啟動，完成匯入、預覽、存檔與輸出，並通過自檢。顯示卡編碼使用 VideoToolbox，不能用時改用處理器。

## 行動端核心與 `.xcframework`

桌面版與行動端共用同一份純 Rust 演算法（MIT）。透過 `default = ["desktop"]` feature 隔離影像解碼、字型與外部工具依賴後，純核心可在 `--no-default-features --features ffi --lib` 下只依賴 `rayon` 編譯並封裝成 `.xcframework`。

| 階段 | 內容 | 狀態 |
| --- | --- | --- |
| Core feature 拆分 | `Cargo.toml` 與 `src/lib.rs` 加入 `desktop`、`ffi` feature，桌面／CLI 測試標記 `required-features = ["desktop"]` | 已完成。CI 在 macOS 與 Windows 上測試純核心 |
| C ABI 與 Swift 封裝 | `src/ffi.rs`、`ffi/include/`、`ffi/swift/MirrorBeatCore.swift`（攔截 panic、零新增 crate） | 已完成。CI 在 macOS 上建置並測試純核心，再和 Swift 封裝連結一次，沒有在模擬器或實機上執行 |
| 自動建置與發布 | [iOS Core 流程](../.github/workflows/ios-core.yml)在 macOS 上建置 iOS 用的 `MirrorBeatCore.xcframework` | 從 2.1.0 起由 [Release 流程](../.github/workflows/release.yml)和 Swift 封裝一起發行，兩個檔案各附 SHA-256，並共用[建置來源證明](building.md#驗證來源證明) |
| 圓形偵測純緩衝介面 | `src/detect.rs` 提供原始像素偵測（`detect_bgr`、`detect_rgba`、`whole_bgr`、`candidates_bgr`、`near_bgr`），C ABI 暴露 `mb_detect_circle`／`mb_free_detect_result`，Swift 封裝提供 `MirrorBeatEngine.detectCircle` | 已實作 |

2.1.1 的拍點分析版本為 4。原生應用程式可讀取 [C 標頭](../ffi/include/mirrorbeat_core.h)的 `mb_beats_version()`
或 [Swift 封裝](../ffi/swift/MirrorBeatCore.swift)的 `MirrorBeatEngine.beatsVersion`，在版本不同時重新分析快取的拍點。
