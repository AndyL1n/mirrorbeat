# 改寫成 Rust 的紀錄

[← 回到 README](../README.md)

MirrorBeat 從 2.0.0 起全部以 Rust 寫成，日常使用不需要 Python。這裡記錄改寫的結果、量測，以及之後的 macOS 計畫。
哪些地方驗證過、哪些還沒有，見[目前的狀態](windows-rust-handoff.md)。

改寫期間的順序與逐項進度保留在 Git 歷史裡：
[改寫計畫](https://github.com/AndyL1n/mirrorbeat/blob/d41bd1168b0f07873dd8f2399cb28e8508b759ac/docs/rust-roadmap.md)、
[交接文件](https://github.com/AndyL1n/mirrorbeat/blob/d41bd1168b0f07873dd8f2399cb28e8508b759ac/docs/windows-rust-handoff.md)。

## 結果

| 階段 | 狀態 |
|---|---|
| 排程、照片、偵測、音樂與輸出 | 完成，九支[對照測試](../python/README.md#對照測試)確認和前一版一致 |
| 專案檔、音樂素材庫與當機復原 | 完成，和前一版共用同一種格式與同一個資料夾 |
| 桌面程式與命令列 | 完成，前一版視窗裡的功能都在 |
| Windows 打包、自檢與發行流程 | 完成，見[打包說明](building.md) |
| 在乾淨的 Windows 11 上驗收 | 等待人工執行，見[步驟](building.md#在乾淨的-windows-11-驗收) |
| macOS | 2026-12-24 起暫緩，見[下面的計畫](#macos-計畫) |

改寫時決定的事：

- **不附帶 OpenCV、FFmpeg 與 yt-dlp。** 需要的影像運算自己寫，另外兩個使用電腦上安裝的。
- **不使用 GPL 或 LGPL 的元件。** 前一版的 HEIC 解碼含有 x265，整包因此要依 GPL 散布；現在改用純 Rust 的解碼器，整包都是 MIT。
- **命令列以專案檔為主。** 前一版的 `mirror_beat.py all` 可以從照片一次做到影片，現在沒有對應的命令：先在視窗裡存好專案，再用
  [`render-project`](../README.md#命令列) 輸出。
- **數值以前一版為準。** 無法完全相同的地方，差異寫在對照測試裡：縮放後的像素最多差一階（滿分 255），模糊底圖與整支影片最多差兩階；
  文字由不同的程式庫繪製，字型、大小、粗細與位置相同，邊緣的像素略有不同。
- **只有兩種極端的音樂結果不同**，兩者都不足以剪輯：全靜音時找不到拍點（前一版會回報一個），短於約 0.35 秒時不再出錯。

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
```

後兩個是一組：各排程 10,000 次為一輪，取七輪的中位數，輸入是 300 張照片與 1,201 個拍點。

## macOS 計畫

維護者通知之後才恢復。屆時先支援 Apple Silicon，Intel Mac 依實測再決定。

1. **恢復自動測試。** macOS 的工作在 `tests.yml` 的[歷史版本](https://github.com/AndyL1n/mirrorbeat/blob/d41bd1168b0f07873dd8f2399cb28e8508b759ac/.github/workflows/tests.yml)裡，還沒有完整跑過一次。
   暫緩之前，只有最早的排程命令在 Apple Silicon 上執行過並通過對照，其他部分都還沒有在 Mac 上試過。
2. **補上只有 Windows 才有的部分。** 可以從原始碼裡的 `cfg(windows)` 找起，例如檔案鎖、在檔案總管中顯示，以及啟動時的保護。
3. **打包成 `MirrorBeat.app`。** 確認使用者資料的位置、簽章與[公證](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)。
4. **驗收。** 在沒有開發工具的 Mac 上從 Finder 啟動，完成匯入、預覽、存檔與輸出，並通過自檢。顯示卡編碼使用 VideoToolbox，不能用時改用處理器。
